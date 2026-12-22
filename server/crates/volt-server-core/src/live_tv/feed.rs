//! One way to read a channel for watching and recording: a direct MPEG-TS
//! stream, or an HLS playlist whose MPEG-TS segments are joined back together.
//! Every address, including redirects and segments, passes the same checks as the
//! channel itself, so a playlist cannot reach other devices on the network.
use super::{network, stream::StreamUnavailable};
use anyhow::{Context, Result, bail};
use bytes::Bytes;
use reqwest::Response;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use url::Url;

const MAX_REDIRECTS: usize = 5;
const MAX_PLAYLIST_BYTES: usize = 1024 * 1024;
/// A live playlist that adds nothing for this long has stopped.
const PLAYLIST_STALL: Duration = Duration::from_secs(30);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(12);
const UNSUPPORTED: &str = "This channel uses a stream format VOLT cannot read yet. Choose the MPEG-TS version of this channel if your provider offers one.";

/// Request an address, following redirects only to places the source may use.
pub(super) async fn request(address: &str, source: &str) -> Result<(Url, Response)> {
    let mut address = address.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        let (candidate, base) = (address.clone(), source.to_owned());
        let (url, addresses) =
            tokio::task::spawn_blocking(move || network::channel_endpoint(&candidate, &base))
                .await??;
        let response = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(8))
            .resolve_to_addrs(
                url.host_str().context("Address needs a hostname")?,
                &addresses,
            )
            .build()?
            .get(url.clone())
            .send()
            .await
            .map_err(|e| e.without_url())?;
        match network::redirect_target(&url, response.status(), response.headers())? {
            Some(next) => address = next,
            None => return Ok((url, response)),
        }
    }
    bail!("The channel address redirects too many times")
}

pub(super) enum Feed {
    Direct(Response),
    Hls(Box<Hls>),
}
pub(super) struct Hls {
    source: String,
    playlist: Url,
    next: Option<u64>,
    queue: VecDeque<Url>,
    segment: Option<Response>,
    ended: bool,
    refresh_at: tokio::time::Instant,
    last_new: Instant,
}
impl Feed {
    /// `response` is the successful answer for the channel address `url`.
    pub(super) async fn new(url: Url, response: Response, source: &str) -> Result<Self> {
        let content = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !content.contains("mpegurl") && !url.path().to_ascii_lowercase().ends_with(".m3u8") {
            if content.starts_with("text/") || content.contains("json") {
                bail!(StreamUnavailable(
                    "The channel address returned a web page instead of video.".into()
                ));
            }
            return Ok(Self::Direct(response));
        }
        let mut url = url;
        let mut body = playlist_text(response).await?;
        if body.contains("#EXT-X-STREAM-INF") {
            let best = variant(&body).context(StreamUnavailable(UNSUPPORTED.into()))?;
            let next = url.join(&best)?;
            let (resolved, response) =
                tokio::time::timeout(REQUEST_TIMEOUT, request(next.as_str(), source))
                    .await
                    .context("The channel did not respond in time")??;
            anyhow::ensure!(
                response.status().is_success(),
                "The channel returned HTTP {}",
                response.status().as_u16()
            );
            url = resolved;
            body = playlist_text(response).await?;
        }
        let mut feed = Hls {
            source: source.into(),
            playlist: url,
            next: None,
            queue: VecDeque::new(),
            segment: None,
            ended: false,
            refresh_at: tokio::time::Instant::now(),
            last_new: Instant::now(),
        };
        feed.accept(&body)?;
        Ok(Self::Hls(Box::new(feed)))
    }
    pub(super) async fn chunk(&mut self) -> Result<Option<Bytes>> {
        match self {
            Self::Direct(response) => Ok(response.chunk().await.map_err(|e| e.without_url())?),
            Self::Hls(feed) => feed.chunk().await,
        }
    }
}
impl Hls {
    fn accept(&mut self, body: &str) -> Result<()> {
        let list = media_playlist(body)?;
        let mut first = list.sequence;
        let count = list.segments.len() as u64;
        let end = list.sequence.saturating_add(count);
        match self.next {
            // Join a few segments behind the newest, as players do.
            None if !list.ended => first = first.max(end.saturating_sub(3)),
            // A slightly older copy from another cache adds nothing; a range far
            // below what was read means the provider restarted its numbering.
            Some(next) if end.saturating_add(count) >= next => first = first.max(next),
            _ => {}
        }
        for (index, uri) in list.segments.iter().enumerate() {
            if list.sequence + index as u64 >= first {
                self.queue.push_back(self.playlist.join(uri)?);
                self.last_new = Instant::now();
            }
        }
        self.next = Some(first.max(end));
        self.ended = list.ended;
        self.refresh_at = tokio::time::Instant::now()
            + Duration::from_millis((list.target * 500).clamp(1_000, 6_000));
        Ok(())
    }
    async fn chunk(&mut self) -> Result<Option<Bytes>> {
        loop {
            if let Some(segment) = &mut self.segment {
                if let Some(bytes) = segment.chunk().await.map_err(|e| e.without_url())? {
                    return Ok(Some(bytes));
                }
                self.segment = None;
            }
            if let Some(url) = self.queue.pop_front() {
                let (_, response) =
                    tokio::time::timeout(REQUEST_TIMEOUT, request(url.as_str(), &self.source))
                        .await
                        .context("The channel did not respond in time")??;
                // One expired segment is a skip, not the end of the channel.
                if response.status().is_success() {
                    self.segment = Some(response);
                }
                continue;
            }
            if self.ended {
                return Ok(None);
            }
            if self.last_new.elapsed() > PLAYLIST_STALL {
                bail!("The channel stopped adding video");
            }
            tokio::time::sleep_until(self.refresh_at).await;
            self.refresh_at = tokio::time::Instant::now() + Duration::from_secs(2);
            let answer = tokio::time::timeout(
                REQUEST_TIMEOUT,
                request(self.playlist.as_str(), &self.source),
            )
            .await;
            // A failed refresh is retried until the stall limit.
            if let Ok(Ok((_, response))) = answer
                && response.status().is_success()
            {
                let body = playlist_text(response).await?;
                self.accept(&body)?;
            }
        }
    }
}

async fn playlist_text(mut response: Response) -> Result<String> {
    let mut body = Vec::new();
    while let Some(bytes) = tokio::time::timeout(REQUEST_TIMEOUT, response.chunk())
        .await
        .context("The channel did not respond in time")?
        .map_err(|e| e.without_url())?
    {
        body.extend_from_slice(&bytes);
        if body.len() > MAX_PLAYLIST_BYTES {
            bail!("The channel playlist is too large");
        }
    }
    let text = String::from_utf8_lossy(&body);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if !text.starts_with("#EXTM3U") {
        bail!("The channel did not return a valid playlist");
    }
    Ok(text.to_owned())
}

/// Value of one attribute in an HLS tag, with commas inside quotes respected.
fn tag_value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = tag.split_once(':')?.1;
    while let Some((key, value)) = rest.split_once('=') {
        let (value, tail) = if let Some(quoted) = value.strip_prefix('"') {
            let (value, tail) = quoted.split_once('"')?;
            (value, tail.trim_start_matches(','))
        } else {
            value.split_once(',').unwrap_or((value, ""))
        };
        if key.trim() == name {
            return Some(value);
        }
        rest = tail;
    }
    None
}

/// The best variant that carries its own sound, up to 1080 lines when possible.
fn variant(body: &str) -> Option<String> {
    let separate_audio: Vec<_> = body
        .lines()
        .filter(|l| l.starts_with("#EXT-X-MEDIA:") && tag_value(l, "TYPE") == Some("AUDIO"))
        .filter(|l| tag_value(l, "URI").is_some())
        .filter_map(|l| tag_value(l, "GROUP-ID"))
        .collect();
    let mut best: Option<((bool, u64), &str)> = None;
    let mut lines = body.lines().map(str::trim);
    while let Some(line) = lines.next() {
        if !line.starts_with("#EXT-X-STREAM-INF:") {
            continue;
        }
        let Some(uri) = lines
            .by_ref()
            .find(|l| !l.is_empty() && !l.starts_with('#'))
        else {
            break;
        };
        if tag_value(line, "AUDIO").is_some_and(|group| separate_audio.contains(&group)) {
            continue;
        }
        let height = tag_value(line, "RESOLUTION")
            .and_then(|v| v.split_once('x'))
            .and_then(|(_, h)| h.parse::<u64>().ok())
            .unwrap_or(0);
        let bandwidth = tag_value(line, "BANDWIDTH")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let rank = (height <= 1080, bandwidth);
        if best.as_ref().is_none_or(|(current, _)| rank > *current) {
            best = Some((rank, uri));
        }
    }
    best.map(|(_, uri)| uri.to_owned())
}

struct MediaPlaylist {
    sequence: u64,
    target: u64,
    ended: bool,
    segments: Vec<String>,
}
fn media_playlist(body: &str) -> Result<MediaPlaylist> {
    let mut list = MediaPlaylist {
        sequence: 0,
        target: 6,
        ended: false,
        segments: Vec::new(),
    };
    for line in body.lines().map(str::trim) {
        if let Some(value) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            list.sequence = value.trim().parse().unwrap_or(0);
        } else if let Some(value) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            list.target = value.trim().parse().unwrap_or(6);
        } else if line == "#EXT-X-ENDLIST" {
            list.ended = true;
        } else if line.starts_with("#EXT-X-KEY:") && tag_value(line, "METHOD") != Some("NONE") {
            bail!(StreamUnavailable(
                "This channel is encrypted, so VOLT cannot play it.".into()
            ));
        } else if line.starts_with("#EXT-X-MAP:") || line.starts_with("#EXT-X-BYTERANGE:") {
            bail!(StreamUnavailable(UNSUPPORTED.into()));
        } else if !line.is_empty() && !line.starts_with('#') {
            list.segments.push(line.to_owned());
        }
    }
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn feed() -> Hls {
        Hls {
            source: "http://127.0.0.1/list.m3u".into(),
            playlist: Url::parse("http://127.0.0.1/live/index.m3u8").unwrap(),
            next: None,
            queue: VecDeque::new(),
            segment: None,
            ended: false,
            refresh_at: tokio::time::Instant::now(),
            last_new: Instant::now(),
        }
    }
    fn names(feed: &mut Hls) -> Vec<String> {
        feed.queue
            .drain(..)
            .map(|u| u.path_segments().unwrap().next_back().unwrap().to_owned())
            .collect()
    }
    fn playlist(sequence: u64, segments: std::ops::Range<u64>) -> String {
        let mut body =
            format!("#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:{sequence}\n");
        for n in segments {
            body += &format!("#EXTINF:4,\nseg{n}.ts\n");
        }
        body
    }
    #[tokio::test]
    async fn live_playlists_join_near_the_edge_and_never_repeat_a_segment() {
        let mut feed = feed();
        feed.accept(&playlist(10, 10..16)).unwrap();
        assert_eq!(names(&mut feed), ["seg13.ts", "seg14.ts", "seg15.ts"]);
        feed.accept(&playlist(10, 10..16)).unwrap();
        assert!(names(&mut feed).is_empty());
        feed.accept(&playlist(9, 9..15)).unwrap();
        assert!(names(&mut feed).is_empty());
        feed.accept(&playlist(12, 12..18)).unwrap();
        assert_eq!(names(&mut feed), ["seg16.ts", "seg17.ts"]);
        // The provider restarted and counts from zero again.
        feed.accept(&playlist(0, 0..2)).unwrap();
        assert_eq!(names(&mut feed), ["seg0.ts", "seg1.ts"]);
    }
    #[test]
    fn variants_prefer_full_hd_with_sound_included() {
        let body = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"x, y\",URI=\"a.m3u8\"\n\
            #EXT-X-STREAM-INF:BANDWIDTH=9000,RESOLUTION=3840x2160,CODECS=\"hvc1,mp4a\"\nuhd.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=5000,RESOLUTION=1920x1080,CODECS=\"avc1,mp4a\"\nhd.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=6000,RESOLUTION=1920x1080,AUDIO=\"a\"\nsilent.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=2000,RESOLUTION=1280x720\nsd.m3u8\n";
        assert_eq!(variant(body).as_deref(), Some("hd.m3u8"));
    }
    #[test]
    fn protected_and_fragmented_playlists_are_explained() {
        for tag in [
            "#EXT-X-KEY:METHOD=AES-128,URI=\"k\"",
            "#EXT-X-MAP:URI=\"init.mp4\"",
        ] {
            let error = media_playlist(&format!("#EXTM3U\n{tag}\n#EXTINF:4,\na\n"))
                .err()
                .unwrap();
            assert!(error.downcast_ref::<StreamUnavailable>().is_some());
        }
        assert!(media_playlist("#EXTM3U\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:4,\na.ts\n").is_ok());
    }
}
