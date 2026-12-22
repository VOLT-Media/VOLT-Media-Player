use super::{Channel, Program, Source};
use anyhow::{Context, Result, bail};
use reqwest::blocking::Client;
use serde_json::Value;
use std::{
    io::Read,
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    time::Duration,
};
use url::Url;

/// Resolve once and pin connections. Redirects, credentials and non-HTTP schemes
/// cannot turn imported playlists into access to unrelated local services.
pub fn endpoint(raw: &str) -> Result<(Url, Vec<SocketAddr>)> {
    let url = Url::parse(raw.trim()).context("Enter an http:// or https:// tuner address")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || raw.len() > 2048
    {
        bail!("Use an HTTP address without embedded usernames or passwords");
    }
    let host = url.host_str().context("Address needs a hostname")?;
    let port = url
        .port_or_known_default()
        .context("Address needs a port")?;
    let addresses: Vec<_> = (host.trim_matches(['[', ']']), port)
        .to_socket_addrs()
        .context("Could not find the tuner address")?
        .collect();
    if addresses.is_empty() || addresses.iter().any(|a| forbidden_ip(a.ip())) {
        bail!("That address is not a supported tuner or guide address");
    }
    // An internet hostname must stay on the internet: if its DNS answer later
    // points at this server or the home network, refuse rather than connect.
    if internet_hostname(&url) && addresses.iter().any(|a| local(a.ip())) {
        bail!("That internet address now points to a private device");
    }
    Ok((url, addresses))
}
/// A DNS name that is not a home-network name: tuners on the LAN are reached by IP
/// address, a single-label name, or a local suffix such as `.local` or `.lan`.
fn internet_hostname(url: &Url) -> bool {
    let Some(url::Host::Domain(host)) = url.host() else {
        return false;
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    const LOCAL_SUFFIXES: [&str; 7] = [
        ".local",
        ".lan",
        ".home",
        ".home.arpa",
        ".internal",
        ".localdomain",
        ".localhost",
    ];
    host.contains('.')
        && host != "localhost"
        && !LOCAL_SUFFIXES.iter().any(|suffix| host.ends_with(suffix))
}
fn forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() || ip.is_link_local()
        }
        IpAddr::V6(ip) => {
            ip.is_unspecified()
                || ip.is_multicast()
                || ip.is_unicast_link_local()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|v| forbidden_ip(IpAddr::V4(v)))
        }
    }
}
fn local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_loopback(),
        IpAddr::V6(v) => {
            v.is_loopback()
                || v.is_unique_local()
                || v.to_ipv4_mapped().is_some_and(|v| local(IpAddr::V4(v)))
        }
    }
}
pub fn channel_endpoint(raw: &str, source: &str) -> Result<(Url, Vec<SocketAddr>)> {
    let (url, addresses) = endpoint(raw)?;
    let base = Url::parse(source)?;
    if url.host_str() != base.host_str() && addresses.iter().any(|a| local(a.ip())) {
        bail!("A playlist cannot point to another private device");
    }
    Ok((url, addresses))
}
fn get(raw: &str, limit: u64) -> Result<String> {
    get_with_timeout(raw, limit, Duration::from_secs(15))
}
fn get_with_timeout(raw: &str, limit: u64, timeout: Duration) -> Result<String> {
    let (url, addresses) = endpoint(raw)?;
    let http = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .resolve_to_addrs(url.host_str().unwrap(), &addresses)
        .build()?;
    let response = http.get(url).send().map_err(|_| {
        anyhow::anyhow!("Cannot reach the tuner or guide. Check its address and connection.")
    })?;
    if !response.status().is_success() {
        bail!(
            "The tuner or guide returned HTTP {}",
            response.status().as_u16()
        );
    }
    let mut body = Vec::new();
    response.take(limit + 1).read_to_end(&mut body)?;
    if body.len() as u64 > limit {
        bail!("The tuner or guide response is too large");
    }
    Ok(String::from_utf8(body).context("Tuner data must be UTF-8")?)
}
fn channel_id(source: &str, key: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(format!("{source}:{key}").as_bytes()))
}
fn attribute(line: &str, name: &str) -> String {
    line.split_once(&format!("{name}=\""))
        .and_then(|(_, v)| v.split_once('"'))
        .map(|(v, _)| v.to_string())
        .unwrap_or_default()
}
pub fn parse_m3u(body: &str, source: &Source) -> Result<Vec<Channel>> {
    if !body
        .trim_start_matches('\u{feff}')
        .trim_start()
        .starts_with("#EXTM3U")
        || body.contains("#EXT-X-TARGETDURATION")
    {
        bail!("Use a channel-list M3U from your network tuner, not a video playlist");
    }
    let mut pending = None;
    let mut channels = Vec::new();
    for line in body.lines().map(str::trim) {
        if line.starts_with("#EXTINF:") {
            pending = Some(line);
        } else if !line.is_empty() && !line.starts_with('#') {
            if let Some(info) = pending.take() {
                if channels.len() >= 2000 {
                    bail!("A source can contain at most 2,000 channels");
                }
                let parsed = Url::parse(line)?;
                if !matches!(parsed.scheme(), "http" | "https")
                    || !parsed.username().is_empty()
                    || parsed.password().is_some()
                    || line.len() > 2048
                {
                    bail!("Channel streams must use HTTP or HTTPS without embedded credentials");
                }
                let name = info.rsplit_once(',').map(|(_, n)| n.trim()).unwrap_or("");
                let number = attribute(info, "tvg-chno");
                let mut guide_id = attribute(info, "tvg-id");
                if guide_id.is_empty() {
                    guide_id = if number.is_empty() {
                        name.into()
                    } else {
                        number.clone()
                    };
                }
                if !name.is_empty() {
                    channels.push(Channel {
                        id: channel_id(&source.id, &guide_id),
                        guide_id,
                        name: name.chars().take(160).collect(),
                        number,
                        group: attribute(info, "group-title"),
                        url: line.into(),
                    });
                }
            }
        }
    }
    channels.sort_by(|a, b| a.id.cmp(&b.id));
    channels.dedup_by(|a, b| a.id == b.id);
    Ok(channels)
}
pub fn parse_lineup(body: &str, source: &Source) -> Result<Vec<Channel>> {
    let entries: Vec<Value> = serde_json::from_str(body)
        .context("This device did not return an HDHomeRun channel list")?;
    if entries.len() > 2000 {
        bail!("The channel list is too large");
    }
    let mut channels = Vec::new();
    for e in entries {
        let tags = e["Tags"].as_str().unwrap_or("").to_ascii_lowercase();
        if e["DRM"].as_i64().unwrap_or(0) != 0
            || e["DRM"].as_bool() == Some(true)
            || tags.split(',').any(|t| t.trim() == "drm")
        {
            continue;
        }
        let Some(url) = e["URL"].as_str() else {
            continue;
        };
        let mut parsed = Url::parse(url)?;
        let base = Url::parse(&source.url)?;
        if !matches!(parsed.scheme(), "http" | "https")
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            continue;
        }
        if parsed.host_str() != base.host_str() {
            // HDHomeRun can return its numeric IP when configured by .local name.
            // Accept only an IP belonging to that device, then retain its configured host.
            let address = match parsed.host() {
                Some(url::Host::Ipv4(ip)) => IpAddr::V4(ip),
                Some(url::Host::Ipv6(ip)) => IpAddr::V6(ip),
                _ => continue,
            };
            if !endpoint(&source.url)?.1.iter().any(|a| a.ip() == address) {
                continue;
            }
            parsed.set_host(base.host_str())?;
        }
        let number = e["GuideNumber"].as_str().unwrap_or("").to_string();
        let name = e["GuideName"].as_str().unwrap_or(&number).to_string();
        if !number.is_empty() {
            channels.push(Channel {
                id: channel_id(&source.id, &number),
                guide_id: number.clone(),
                name,
                number,
                group: String::new(),
                url: parsed.into(),
            });
        }
    }
    Ok(channels)
}
pub fn parse_xmltv(body: &str, channels: &[Channel], now: i64) -> Result<Vec<Program>> {
    if body.contains("<!ENTITY") {
        bail!("XMLTV entity declarations are not supported");
    }
    // XMLTV commonly declares an external xmltv.dtd. roxmltree only tokenizes
    // its identifier (it performs no I/O). Reject internal subsets entirely so
    // accepting the normal header never enables custom entity expansion.
    for (offset, _) in body.match_indices("<!DOCTYPE") {
        let mut quote = None;
        for c in body[offset + 9..].chars() {
            match (quote, c) {
                (Some(q), c) if q == c => quote = None,
                (None, '\'' | '"') => quote = Some(c),
                (None, '[') => bail!("XMLTV internal document types are not supported"),
                (None, '>') => break,
                _ => {}
            }
        }
    }
    let document = roxmltree::Document::parse_with_options(
        body,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            nodes_limit: 1_000_000,
        },
    )?;
    let mut aliases = std::collections::HashMap::new();
    for c in channels {
        aliases.insert(c.guide_id.clone(), c.id.clone());
        if !c.number.is_empty() {
            aliases
                .entry(c.number.clone())
                .or_insert_with(|| c.id.clone());
        }
    }
    // HDHomeRun uses its own XMLTV IDs; map display-name channel numbers too.
    for node in document.descendants().filter(|n| n.has_tag_name("channel")) {
        if let Some(id) = node.attribute("id") {
            if let Some(found) = node
                .children()
                .filter(|n| n.has_tag_name("display-name"))
                .filter_map(|n| n.text())
                .find_map(|n| aliases.get(n.trim()).cloned())
            {
                aliases.entry(id.into()).or_insert(found);
            }
        }
    }
    let time = |s: &str| {
        chrono::DateTime::parse_from_str(s.trim(), "%Y%m%d%H%M%S %z").map(|t| t.timestamp_millis())
    };
    let mut programs = Vec::new();
    for node in document
        .descendants()
        .filter(|n| n.has_tag_name("programme"))
    {
        let Some(id) = node.attribute("channel").and_then(|id| aliases.get(id)) else {
            continue;
        };
        let (Ok(start), Ok(end)) = (
            time(node.attribute("start").unwrap_or("")),
            time(node.attribute("stop").unwrap_or("")),
        ) else {
            continue;
        };
        if end <= now || start > now + 7 * 24 * 3600 * 1000 || end <= start {
            continue;
        }
        let text = |tag: &str, max: usize| {
            node.children()
                .find(|n| n.has_tag_name(tag))
                .and_then(|n| n.text())
                .unwrap_or("")
                .chars()
                .take(max)
                .collect::<String>()
        };
        programs.push(Program {
            channel_id: id.clone(),
            title: text("title", 240),
            description: text("desc", 1000),
            category: text("category", 120),
            is_new: node.children().any(|child| child.has_tag_name("new")),
            starts_at: start,
            ends_at: end,
        });
        if programs.len() >= 50_000 {
            break;
        }
    }
    programs.sort_by_key(|p| p.starts_at);
    Ok(programs)
}
pub fn kodi_item_id(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn manage_kodi(source: &Source, action: &str, value: &str) -> Result<Value> {
    if !matches!(
        action,
        "state"
            | "add"
            | "remove"
            | "enable"
            | "disable"
            | "refresh"
            | "install"
            | "update"
            | "show"
            | "hide"
            | "home-on"
            | "home-off"
    ) || value.len() > if action == "add" { 1_400_000 } else { 120 }
    {
        bail!("Invalid Kodi repository request");
    }
    let url = Url::parse(&source.url)?.join("manage")?;
    if url.host_str() != Some("127.0.0.1") || url.scheme() != "http" {
        bail!("Repository management requires the local Volt plug-in host");
    }
    let response = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()?
        .post(url)
        .json(&serde_json::json!({"action":action,"value":value}))
        .send()
        .map_err(|_| anyhow::anyhow!("Could not reach the Kodi repository manager"))?;
    let status = response.status();
    let mut bytes = Vec::new();
    response.take(2_000_001).read_to_end(&mut bytes)?;
    if bytes.len() > 2_000_000 {
        bail!("Kodi catalogue is too large");
    }
    let result: Value = serde_json::from_slice(&bytes)
        .context("The Volt plug-in host returned an invalid response")?;
    if !status.is_success() {
        bail!(
            "{}",
            result["error"]
                .as_str()
                .unwrap_or("Kodi repository request failed")
        );
    }
    Ok(result)
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KodiEntry {
    pub id: String,
    pub name: String,
    pub folder: bool,
    /// Home rows name the add-on each entry came from and its top menu.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
}

pub fn kodi_menu(source: &Source, folder: &str) -> Result<Vec<KodiEntry>> {
    let id = folder.strip_prefix("cached-").unwrap_or(folder);
    if folder != "live" && folder != "home" && id != "root" && !kodi_item_id(id) {
        bail!("Invalid Kodi folder");
    }
    let url = Url::parse(&source.url)?.join(&format!("menu/{folder}"))?;
    let entries: Vec<KodiEntry> = serde_json::from_str(&get_with_timeout(
        url.as_str(),
        2 * 1024 * 1024,
        Duration::from_secs(45),
    )?)?;
    if entries.len() > 2000
        || entries.iter().any(|e| {
            !kodi_item_id(&e.id)
                || e.name.len() > 960
                || e.group.as_ref().is_some_and(|g| g.len() > 960)
                || e.group_id.as_ref().is_some_and(|g| !kodi_item_id(g))
        })
    {
        bail!("Invalid Kodi menu response");
    }
    Ok(entries)
}

fn lineup(source: &Source) -> Result<(Source, Option<String>)> {
    let mut result = source.clone();
    let mut device_auth = None;
    if source.kind == "kodi" {
        result.refreshed_at = chrono::Utc::now().timestamp_millis();
        return Ok((result, None));
    } else if source.kind == "hdhomerun" {
        let base = Url::parse(&source.url)?;
        let discovery: Value =
            serde_json::from_str(&get(base.join("/discover.json")?.as_str(), 1024 * 1024)?)?;
        result.tuner_count = discovery["TunerCount"].as_u64().unwrap_or(1).clamp(1, 16) as usize;
        device_auth = discovery["DeviceAuth"].as_str().map(str::to_string);
        result.channels = parse_lineup(
            &get(base.join("/lineup.json")?.as_str(), 4 * 1024 * 1024)?,
            source,
        )?;
    } else {
        let playlist = get(&source.url, 4 * 1024 * 1024)?;
        result.channels = parse_m3u(&playlist, source)?;
        if result
            .guide_url
            .as_ref()
            .is_none_or(|s| s.trim().is_empty())
        {
            if let Some(header) = playlist.lines().find(|line| line.starts_with("#EXTM3U")) {
                let declared = ["url-tvg", "x-tvg-url"]
                    .into_iter()
                    .map(|key| attribute(header, key))
                    .find(|v| !v.is_empty());
                if let Some(url) = declared {
                    let url = Url::parse(&source.url)?.join(&url)?;
                    // A playlist may reference its own device or a public guide,
                    // but cannot redirect guide fetching to another private host.
                    channel_endpoint(url.as_str(), &source.url)?;
                    result.guide_url = Some(url.into());
                }
            }
        }
    }
    if result.channels.is_empty() {
        bail!(
            "No playable channels were found. Scan channels in your tuner first; protected channels are not supported."
        );
    }
    result.refreshed_at = chrono::Utc::now().timestamp_millis();
    Ok((result, device_auth))
}
pub fn refresh_channels(source: &Source) -> Result<Source> {
    Ok(lineup(source)?.0)
}
pub fn refresh(source: &Source) -> Result<Source> {
    let (mut result, device_auth) = lineup(source)?;
    let guide = result
        .guide_url
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            if !source.device_guide {
                return None;
            }
            device_auth.map(|auth| {
                let mut url = Url::parse("https://api.hdhomerun.com/api/xmltv").unwrap();
                url.query_pairs_mut().append_pair("DeviceAuth", &auth);
                url.into()
            })
        });
    result.guide_message = None;
    if let Some(url) = guide {
        match get(&url, 24 * 1024 * 1024).and_then(|xml| {
            parse_xmltv(
                &xml,
                &result.channels,
                chrono::Utc::now().timestamp_millis(),
            )
        }) {
            Ok(programs) => result.programs = programs,
            Err(error) => {
                tracing::warn!(source = %source.id, error = %error, "Live TV programme guide could not be read");
                result.guide_message=Some("Channels are ready. Guide data could not be updated; check your XMLTV address or HDHomeRun guide access.".into());
            }
        }
    }
    result.guide_checked_at = chrono::Utc::now().timestamp_millis();
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn source() -> Source {
        Source {
            id: "test".into(),
            name: "Fixture tuner".into(),
            kind: "hdhomerun".into(),
            url: "http://127.0.0.1:34567".into(),
            guide_url: None,
            device_guide: false,
            tuner_count: 2,
            channels: vec![],
            programs: vec![],
            refreshed_at: 0,
            guide_checked_at: 0,
            guide_message: None,
        }
    }
    #[test]
    fn lineup_excludes_drm_and_unrelated_hosts() {
        let channels=parse_lineup(r#"[{"GuideNumber":"1","GuideName":"News","URL":"http://127.0.0.1:5004/auto/v1"},{"GuideNumber":"2","GuideName":"DRM","DRM":1,"URL":"http://127.0.0.1:5004/auto/v2"},{"GuideNumber":"3","Tags":"favorite, drm","URL":"http://127.0.0.1:5004/auto/v3"},{"GuideNumber":"4","URL":"http://192.168.1.8/private"}]"#,&source()).unwrap();
        assert_eq!(channels.len(), 1);
        assert_eq!(channels[0].name, "News");
    }
    #[test]
    fn lineup_accepts_the_configured_devices_numeric_address() {
        let mut configured = source();
        configured.url = "http://localhost/".into();
        let channels = parse_lineup(
            r#"[{"GuideNumber":"1","URL":"http://127.0.0.1:5004/auto/v1"}]"#,
            &configured,
        )
        .unwrap();
        assert_eq!(channels[0].url, "http://localhost:5004/auto/v1");
    }
    #[test]
    fn m3u_import_preserves_names_ids_and_rejects_video_manifests() {
        let list = "#EXTM3U\n#EXTINF:-1 tvg-id=\"news.uk\" tvg-chno=\"101\" group-title=\"News\",Local News\nhttp://127.0.0.1:34567/news.ts\n";
        let c = parse_m3u(list, &source()).unwrap();
        assert_eq!(c[0].number, "101");
        assert_eq!(c[0].guide_id, "news.uk");
        assert_eq!(c[0].group, "News");
        assert_eq!(parse_m3u(list, &source()).unwrap()[0].id, c[0].id);
        assert!(parse_m3u("#EXTM3U\n#EXT-X-TARGETDURATION:6", &source()).is_err());
        assert!(parse_m3u("#EXTM3U\n#EXTINF:-1,Bad\nfile:///private", &source()).is_err());
    }
    #[test]
    fn xmltv_handles_timezone_aliases_and_rejects_entities() {
        let channels = parse_lineup(
            r#"[{"GuideNumber":"101","GuideName":"News","URL":"http://127.0.0.1:5004/auto/v101"}]"#,
            &source(),
        )
        .unwrap();
        let xml = r#"<tv><channel id="I1"><display-name>101</display-name></channel><programme channel="I1" start="20260929160000 +0100" stop="20260929170000 +0100"><title>News &amp; Weather</title><desc>Local headlines</desc></programme><programme channel="I1" start="invalid" stop="invalid"><title>Skip</title></programme></tv>"#;
        let now = chrono::DateTime::parse_from_rfc3339("2026-09-29T15:10:00Z")
            .unwrap()
            .timestamp_millis();
        let guide = parse_xmltv(xml, &channels, now).unwrap();
        assert_eq!(guide.len(), 1);
        assert_eq!(guide[0].title, "News & Weather");
        assert_eq!(guide[0].channel_id, channels[0].id);
        assert_eq!(guide[0].ends_at - guide[0].starts_at, 3600000);
        assert!(
            parse_xmltv(
                "<!DOCTYPE tv [<!ENTITY x SYSTEM 'file:///private'>]><tv/>",
                &channels,
                now
            )
            .is_err()
        );
    }
    #[test]
    fn network_scope_blocks_metadata_addresses_and_playlist_pivots() {
        for url in [
            "file:///secret",
            "ftp://example.com/a",
            "http://169.254.169.254/latest/meta-data",
            "http://user:password@127.0.0.1",
            "http://[::ffff:169.254.169.254]/",
            "http://0.0.0.0/",
        ] {
            assert!(endpoint(url).is_err(), "{url}");
        }
        assert!(channel_endpoint("http://192.168.1.2/private", "http://127.0.0.1:34567").is_err());
        assert!(
            channel_endpoint("http://127.0.0.1:5004/auto/v1", "http://127.0.0.1:34567").is_ok()
        );
    }

    #[test]
    fn standard_xmltv_document_types_do_not_resolve_external_entities() {
        let channels = parse_lineup(
            r#"[{"GuideNumber":"1","URL":"http://127.0.0.1:5004/auto/v1"}]"#,
            &source(),
        )
        .unwrap();
        let now = chrono::DateTime::parse_from_rfc3339("2026-09-30T12:00:00Z")
            .unwrap()
            .timestamp_millis();
        for header in [
            r#"<!DOCTYPE tv SYSTEM "xmltv.dtd">"#,
            r#"<!DOCTYPE tv PUBLIC "-//XMLTV//DTD XMLTV//EN" "http://127.0.0.1:1/never-fetch.dtd">"#,
        ] {
            let xml = format!(
                r#"<?xml version="1.0"?>{header}<tv><programme channel="1" start="20260930130000 +0100" stop="20260930140000 +0100"><title>News &amp; Weather</title><desc>Today's headlines</desc></programme></tv>"#
            );
            let parsed = parse_xmltv(&xml, &channels, now).unwrap();
            assert_eq!(parsed.len(), 1);
            assert_eq!(parsed[0].starts_at, now);
            assert_eq!(parsed[0].title, "News & Weather");
            assert_eq!(parsed[0].description, "Today's headlines");
            assert!(
                parse_xmltv(
                    &xml.replace("News &amp; Weather", "&external;"),
                    &channels,
                    now
                )
                .is_err()
            );
        }
        assert!(parse_xmltv("<!DOCTYPE tv [<!ELEMENT tv ANY>]><tv/>", &channels, now).is_err());
    }

    #[test]
    fn explicit_guide_id_wins_over_ambiguous_display_name() {
        let channels = parse_m3u("#EXTM3U\n#EXTINF:-1 tvg-id=\"one\" tvg-chno=\"1\",First\nhttp://127.0.0.1/one\n#EXTINF:-1 tvg-id=\"two\" tvg-chno=\"2\",Second\nhttp://127.0.0.1/two",&source()).unwrap();
        let now = chrono::DateTime::parse_from_rfc3339("2026-09-30T12:00:00Z")
            .unwrap()
            .timestamp_millis();
        let xml = r#"<tv><channel id="one"><display-name>2</display-name></channel><programme channel="one" start="20260930120000 +0000" stop="20260930130000 +0000"><title>First programme</title></programme></tv>"#;
        let parsed = parse_xmltv(xml, &channels, now).unwrap();
        assert_eq!(
            parsed[0].channel_id,
            channels.iter().find(|c| c.guide_id == "one").unwrap().id
        );
    }

    // Optional local regression against a real tuner export, kept outside the
    // repository. Normal CI covers the format with the synthetic cases above.
    #[test]
    fn connected_xmltv_export_when_provided() {
        let Ok(path) = std::env::var("VOLT_TEST_XMLTV_DIRECTORY") else {
            return;
        };
        let root = std::path::Path::new(&path);
        let mut configured = source();
        configured.kind = "m3u".into();
        let channels = parse_m3u(
            &std::fs::read_to_string(root.join("connected-playlist.m3u")).unwrap(),
            &configured,
        )
        .unwrap();
        let now = chrono::DateTime::parse_from_rfc3339("2026-09-30T12:00:00Z")
            .unwrap()
            .timestamp_millis();
        let guide = parse_xmltv(
            &std::fs::read_to_string(root.join("connected-guide.xml")).unwrap(),
            &channels,
            now,
        )
        .unwrap();
        assert_eq!(channels.len(), 1200);
        assert!(
            guide.len() > 10_000,
            "only {} programmes parsed",
            guide.len()
        );
        eprintln!(
            "Connected XMLTV export: {} programmes for {} channels",
            guide.len(),
            guide
                .iter()
                .map(|p| &p.channel_id)
                .collect::<std::collections::HashSet<_>>()
                .len()
        );
    }
}
