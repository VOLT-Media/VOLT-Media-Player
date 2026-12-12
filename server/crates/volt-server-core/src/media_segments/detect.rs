//! Intro and credits detection.
//!
//! Two sources, best first:
//! 1. Chapter names ("Intro", "Opening", "Credits", "Recap", ...) when the file
//!    has them.
//! 2. Audio fingerprints compared between episodes of the same season: the
//!    longest stretch of near-identical audio near the start is the intro, and
//!    one near the end is the credits. This is the approach Jellyfin's Intro
//!    Skipper plugin uses, with a Haitsma–Kalker style 32-bit sub-fingerprint
//!    computed here instead of Chromaprint.

use std::f32::consts::PI;

/// Mono sample rate audio is decoded at for fingerprinting.
pub const SAMPLE_RATE: u32 = 8_000;
const FRAME: usize = 2_048;
const HOP: usize = 512;
const BANDS: usize = 33;
const MIN_HZ: f32 = 300.0;
const MAX_HZ: f32 = 2_000.0;
/// Bits (of 32) that may differ for two sub-fingerprints to count as equal.
const MAX_BIT_ERRORS: u32 = 8;
/// Gaps of unmatched frames bridged inside one matching region (~1 s).
const MAX_GAP_FRAMES: usize = 16;

pub const MIN_INTRO_MS: u64 = 15_000;
pub const MAX_INTRO_MS: u64 = 150_000;
pub const MIN_CREDITS_MS: u64 = 15_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentType {
    Unknown,
    Commercial,
    Preview,
    Recap,
    Outro,
    Intro,
}

impl SegmentType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "Unknown",
            Self::Commercial => "Commercial",
            Self::Preview => "Preview",
            Self::Recap => "Recap",
            Self::Outro => "Outro",
            Self::Intro => "Intro",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [
            Self::Unknown,
            Self::Commercial,
            Self::Preview,
            Self::Recap,
            Self::Outro,
            Self::Intro,
        ]
        .into_iter()
        .find(|kind| kind.as_str().eq_ignore_ascii_case(value))
    }

    /// Jellyfin's numeric `MediaSegmentType`.
    pub fn from_index(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::Unknown,
            1 => Self::Commercial,
            2 => Self::Preview,
            3 => Self::Recap,
            4 => Self::Outro,
            5 => Self::Intro,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetectedSegment {
    pub kind: SegmentType,
    pub start_ms: u64,
    pub end_ms: u64,
}

/// Segments named by chapters. A chapter without an end runs to the next one
/// (or to `duration_ms` for the last).
pub fn chapter_segments(
    chapters: &[(Option<String>, u64, Option<u64>)],
    duration_ms: Option<u64>,
) -> Vec<DetectedSegment> {
    let mut segments = Vec::new();
    for (index, (title, start, end)) in chapters.iter().enumerate() {
        let Some(kind) = title.as_deref().and_then(chapter_kind) else {
            continue;
        };
        let end = end
            .or_else(|| chapters.get(index + 1).map(|next| next.1))
            .or(duration_ms);
        if let Some(end) = end
            && end > *start
        {
            segments.push(DetectedSegment {
                kind,
                start_ms: *start,
                end_ms: end,
            });
        }
    }
    segments
}

fn chapter_kind(title: &str) -> Option<SegmentType> {
    let title = title.trim().to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| title.contains(word));
    if has(&["intro", "opening", "theme song", "main title"]) && !has(&["introduction to"]) {
        return Some(SegmentType::Intro);
    }
    if title == "op" || title == "oped" {
        return Some(SegmentType::Intro);
    }
    if has(&["recap", "previously on", "previously"]) {
        return Some(SegmentType::Recap);
    }
    if has(&["credits", "ending", "outro", "end title"]) || title == "ed" {
        return Some(SegmentType::Outro);
    }
    if has(&["preview", "next episode", "next time"]) {
        return Some(SegmentType::Preview);
    }
    if has(&["commercial", "advert"]) {
        return Some(SegmentType::Commercial);
    }
    None
}

/// Milliseconds covered by one fingerprint frame step.
pub fn frame_ms() -> f64 {
    HOP as f64 * 1000.0 / f64::from(SAMPLE_RATE)
}

/// 32-bit sub-fingerprints for mono PCM at [`SAMPLE_RATE`].
pub fn fingerprint(samples: &[i16]) -> Vec<u32> {
    if samples.len() < FRAME {
        return Vec::new();
    }
    let window: Vec<f32> = (0..FRAME)
        .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / (FRAME - 1) as f32).cos())
        .collect();
    let edges: Vec<usize> = (0..=BANDS)
        .map(|band| {
            let hz = MIN_HZ * (MAX_HZ / MIN_HZ).powf(band as f32 / BANDS as f32);
            ((hz * FRAME as f32 / SAMPLE_RATE as f32).round() as usize).min(FRAME / 2)
        })
        .collect();
    let mut previous: Option<[f32; BANDS]> = None;
    let mut out = Vec::with_capacity(samples.len() / HOP);
    let mut re = vec![0f32; FRAME];
    let mut im = vec![0f32; FRAME];
    let mut start = 0;
    while start + FRAME <= samples.len() {
        for i in 0..FRAME {
            re[i] = f32::from(samples[start + i]) * window[i];
            im[i] = 0.0;
        }
        fft(&mut re, &mut im);
        let mut energy = [0f32; BANDS];
        for band in 0..BANDS {
            let (lo, hi) = (edges[band], edges[band + 1].max(edges[band] + 1));
            energy[band] = (lo..hi).map(|k| re[k] * re[k] + im[k] * im[k]).sum();
        }
        if let Some(prev) = previous {
            let mut bits = 0u32;
            for band in 0..BANDS - 1 {
                let now = energy[band] - energy[band + 1];
                let before = prev[band] - prev[band + 1];
                if now - before > 0.0 {
                    bits |= 1 << band;
                }
            }
            out.push(bits);
        }
        previous = Some(energy);
        start += HOP;
    }
    out
}

/// In-place radix-2 FFT; `re.len()` must be a power of two.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -2.0 * PI / len as f32;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (sin, cos) = (angle * k as f32).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * cos - im[b] * sin;
                let ti = re[b] * sin + im[b] * cos;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

/// Matching frame ranges `(a_start, a_end, b_start, b_end)` (end exclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharedRegion {
    pub a_start: usize,
    pub a_end: usize,
    pub b_start: usize,
    pub b_end: usize,
}

impl SharedRegion {
    pub fn len(&self) -> usize {
        self.a_end - self.a_start
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The longest run of near-identical sub-fingerprints between `a` and `b` at
/// any alignment, bridging short gaps.
pub fn longest_shared_region(a: &[u32], b: &[u32]) -> Option<SharedRegion> {
    if a.is_empty() || b.is_empty() {
        return None;
    }
    let mut best: Option<SharedRegion> = None;
    // offset = index_in_b - index_in_a
    let min_offset = -(a.len() as isize) + 1;
    let max_offset = b.len() as isize - 1;
    for offset in min_offset..=max_offset {
        let a_from = (-offset).max(0) as usize;
        let a_to = a.len().min((b.len() as isize - offset) as usize);
        if a_to <= a_from {
            continue;
        }
        let mut run_start: Option<usize> = None;
        let mut last_match = 0usize;
        for i in a_from..a_to {
            let j = (i as isize + offset) as usize;
            let matched = (a[i] ^ b[j]).count_ones() <= MAX_BIT_ERRORS;
            if matched {
                if run_start.is_none() {
                    run_start = Some(i);
                }
                last_match = i;
            } else if let Some(start) = run_start
                && i - last_match > MAX_GAP_FRAMES
            {
                consider(&mut best, start, last_match + 1, offset);
                run_start = None;
            }
        }
        if let Some(start) = run_start {
            consider(&mut best, start, last_match + 1, offset);
        }
    }
    best
}

fn consider(best: &mut Option<SharedRegion>, a_start: usize, a_end: usize, offset: isize) {
    let region = SharedRegion {
        a_start,
        a_end,
        b_start: (a_start as isize + offset) as usize,
        b_end: (a_end as isize + offset) as usize,
    };
    if best.is_none_or(|current| region.len() > current.len()) {
        *best = Some(region);
    }
}

pub fn frames_to_ms(frames: usize) -> u64 {
    (frames as f64 * frame_ms()).round() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic noise-like "music" so different seeds sound different.
    fn tone(seed: u32, seconds: f32) -> Vec<i16> {
        let mut state = seed.wrapping_mul(2_654_435_761).max(1);
        let n = (seconds * SAMPLE_RATE as f32) as usize;
        let mut out = Vec::with_capacity(n);
        let mut phase = [0f32; 4];
        let mut freqs = [440f32; 4];
        for i in 0..n {
            if i % 2_000 == 0 {
                for f in &mut freqs {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    *f = 300.0 + (state % 1_700) as f32;
                }
            }
            let mut v = 0.0;
            for k in 0..4 {
                phase[k] += 2.0 * PI * freqs[k] / SAMPLE_RATE as f32;
                v += phase[k].sin();
            }
            out.push((v * 6_000.0) as i16);
        }
        out
    }

    #[test]
    fn finds_shared_intro_at_different_positions() {
        let intro = tone(7, 40.0);
        let mut a = tone(1, 30.0);
        a.extend_from_slice(&intro);
        a.extend(tone(2, 60.0));
        let mut b = tone(3, 90.0);
        b.extend_from_slice(&intro);
        b.extend(tone(4, 30.0));

        let region = longest_shared_region(&fingerprint(&a), &fingerprint(&b)).unwrap();
        let start_a = frames_to_ms(region.a_start);
        let start_b = frames_to_ms(region.b_start);
        let length = frames_to_ms(region.len());
        assert!((29_000..=31_500).contains(&start_a), "{start_a}");
        assert!((89_000..=91_500).contains(&start_b), "{start_b}");
        assert!((38_000..=41_500).contains(&length), "{length}");
    }

    #[test]
    fn unrelated_audio_has_no_long_shared_region() {
        let a = fingerprint(&tone(11, 60.0));
        let b = fingerprint(&tone(12, 60.0));
        let longest = longest_shared_region(&a, &b).map_or(0, |r| frames_to_ms(r.len()));
        assert!(longest < MIN_INTRO_MS, "{longest}");
    }

    #[test]
    fn chapters_name_intros_and_credits() {
        let chapters = vec![
            (Some("Previously on".to_string()), 0, None),
            (Some("Opening".to_string()), 45_000, None),
            (Some("Chapter 2".to_string()), 120_000, None),
            (Some("End Credits".to_string()), 1_200_000, None),
        ];
        let segments = chapter_segments(&chapters, Some(1_300_000));
        assert_eq!(
            segments,
            vec![
                DetectedSegment {
                    kind: SegmentType::Recap,
                    start_ms: 0,
                    end_ms: 45_000
                },
                DetectedSegment {
                    kind: SegmentType::Intro,
                    start_ms: 45_000,
                    end_ms: 120_000
                },
                DetectedSegment {
                    kind: SegmentType::Outro,
                    start_ms: 1_200_000,
                    end_ms: 1_300_000
                },
            ]
        );
    }
}
