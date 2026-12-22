//! Dynamic wordmark checks. Unknown language or unsuitable pixels mean text fallback.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::artwork_cache::ProviderArtwork;

pub const VALIDATION_VERSION: u8 = 2;

pub fn language_matches(actual: &str, requested: &str) -> bool {
    fn key(value: &str) -> String {
        let value = value.trim().to_ascii_lowercase().replace('_', "-");
        match value.as_str() {
            "en" | "eng" | "en-gb" | "en-us" => "eng".into(),
            "fr" | "fra" | "fre" => "fra".into(),
            "de" | "deu" | "ger" => "deu".into(),
            "pt" | "por" => "por".into(),
            "es" | "spa" => "spa".into(),
            "it" | "ita" => "ita".into(),
            "ja" | "jpn" => "jpn".into(),
            _ => value,
        }
    }
    let actual = key(actual);
    !actual.is_empty() && !matches!(actual.as_str(), "und" | "zxx" | "unknown") && actual == key(requested)
}

pub fn candidates<'a>(artworks: &'a [ProviderArtwork], language: &str, kind: &str, id: i32) -> Vec<&'a ProviderArtwork> {
    let mut result = artworks.iter().filter(|art| {
        if !language_matches(art.language.as_deref().unwrap_or_default(), language) { return false; }
        if art.width.is_some_and(|width| width > 0 && width < 320) || art.height.is_some_and(|height| height > 0 && height < 60) { return false; }
        let Ok(url) = reqwest::Url::parse(&art.url) else { return false; };
        if url.scheme() != "https" { return false; }
        match url.host_str() {
            // Artwork kinds from SMG are currently inconsistent. Only a genuine
            // wordmark path for this exact title qualifies, never /icons/.
            Some("artworks.thetvdb.com") => matches!(kind, "movie" | "series") && id > 0
                && url.path().starts_with(&format!("/banners/v4/{kind}/{id}/clearlogo/")),
            // TMDB image paths are opaque; require the explicit logo kind in
            // the artwork list scoped to the matched movie/series response.
            Some("image.tmdb.org") => matches!(art.kind.as_str(), "logo" | "clearlogo" | "clear_logo")
                && url.path().starts_with("/t/p/"),
            _ => false,
        }
    }).collect::<Vec<_>>();
    // Prefer adequate resolution; preserve provider order for ties.
    result.sort_by_key(|art| std::cmp::Reverse(art.width.unwrap_or_default().min(1600)));
    result.dedup_by(|a, b| a.url == b.url);
    result
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogoQuality {
    pub version: u8,
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub transparent_fraction: f64,
    pub content_transparent_fraction: f64,
}

/// Inspect FFmpeg's bounded RGBA PAM output, including real transparent pixels.
pub fn inspect_pam(bytes: &[u8]) -> Result<LogoQuality> {
    let end = bytes.windows(7).position(|window| window == b"ENDHDR\n").context("missing PAM header")? + 7;
    let header = std::str::from_utf8(&bytes[..end])?;
    if !header.starts_with("P7\n") { bail!("invalid PAM format"); }
    let number = |name: &str| -> Result<u32> {
        header.lines().find_map(|line| line.strip_prefix(name)).context("missing PAM field")?.trim().parse().context("invalid PAM number")
    };
    let width = number("WIDTH ")?;
    let height = number("HEIGHT ")?;
    if width == 0 || height == 0 || width > 1600 || height > 800 || number("DEPTH ")? != 4 || number("MAXVAL ")? != 255 {
        bail!("unsupported logo pixel layout");
    }
    let pixels = &bytes[end..];
    let total = width as usize * height as usize;
    if pixels.len() != total * 4 { bail!("truncated logo pixels"); }
    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    let (mut transparent, mut visible) = (0usize, 0usize);
    for (index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
        if pixel[3] <= 8 { transparent += 1; }
        if pixel[3] >= 32 {
            visible += 1;
            let (x, y) = (index as u32 % width, index as u32 / width);
            left = left.min(x); top = top.min(y); right = right.max(x); bottom = bottom.max(y);
        }
    }
    let transparent_fraction = transparent as f64 / total as f64;
    if visible < total / 100 || transparent_fraction < 0.1 || left >= right || top >= bottom {
        bail!("logo must contain visible artwork on a transparent background");
    }
    let content_width = right - left + 1;
    let content_height = bottom - top + 1;
    let aspect = content_width as f64 / content_height as f64;
    if content_width < 320 || content_height < 60 || !(1.5..=12.0).contains(&aspect) {
        bail!("logo content is too small or not a landscape wordmark");
    }
    let content_transparent = (top..=bottom).flat_map(|y| (left..=right).map(move |x| (y * width + x) as usize))
        .filter(|index| pixels[index * 4 + 3] <= 8).count();
    let content_transparent_fraction = content_transparent as f64 / (content_width as f64 * content_height as f64);
    if content_transparent_fraction < 0.03 { bail!("opaque artwork with empty padding is not a transparent wordmark"); }
    Ok(LogoQuality { version: VALIDATION_VERSION, canvas_width: width, canvas_height: height,
        x: left, y: top, width: content_width, height: content_height, transparent_fraction, content_transparent_fraction })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_rejects_foreign_missing_language_icons_and_wrong_title() {
        let art = |kind: &str, path: &str, language: Option<&str>| ProviderArtwork {
            kind: kind.into(), url: format!("https://artworks.thetvdb.com/banners/v4/{path}"),
            language: language.map(str::to_string), width: Some(800), height: Some(310),
        };
        let entries = vec![
            art("clearlogo", "movie/795/icons/a.png", Some("eng")),
            art("unknown", "movie/795/clearlogo/a.png", Some("por")),
            art("unknown", "movie/795/clearlogo/b.png", None),
            art("unknown", "movie/377/clearlogo/c.png", Some("eng")),
            art("unknown", "movie/795/clearlogo/d.png", Some("eng")),
        ];
        let selected = candidates(&entries, "en-GB", "movie", 795);
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].url, entries[4].url);
        assert!(candidates(&entries[..4], "eng", "movie", 795).is_empty());
    }

    fn pam(width: u32, height: u32, opaque_background: bool) -> Vec<u8> {
        let mut data = format!("P7\nWIDTH {width}\nHEIGHT {height}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n").into_bytes();
        for y in 0..height { for x in 0..width {
            data.extend_from_slice(&[255, 255, 255, if opaque_background || (x >= 40 && x < width-40 && y >= 40 && y < height-40 && x % 50 < 35) { 255 } else { 0 }]);
        }}
        data
    }

    #[test]
    fn pixels_require_actual_transparency_and_usable_content_dimensions() {
        let quality = inspect_pam(&pam(800, 310, false)).unwrap();
        assert_eq!((quality.x, quality.y, quality.width, quality.height), (50, 40, 710, 230));
        assert!(inspect_pam(&pam(800, 310, true)).is_err());
        assert!(inspect_pam(&pam(300, 150, false)).is_err());
        assert!(inspect_pam(&pam(800, 800, false)).is_err());
        let mut padded_rectangle = pam(800, 310, false);
        let offset = padded_rectangle.windows(7).position(|window| window == b"ENDHDR\n").unwrap() + 7;
        for y in 40..270 { for x in 40..760 { padded_rectangle[offset + (y * 800 + x) * 4 + 3] = 255; } }
        assert!(inspect_pam(&padded_rectangle).is_err());
        let mut truncated = pam(800, 310, false); truncated.pop();
        assert!(inspect_pam(&truncated).is_err());
    }
}
