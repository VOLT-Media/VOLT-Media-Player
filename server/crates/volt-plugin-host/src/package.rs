//! Reads and checks a plugin's zip.

use std::io::{Cursor, Read};

use anyhow::{Context, Result, bail};
use url::Url;
use volt_plugin_api::package::{PACKAGE_FORMAT, PackageManifest};
use zip::ZipArchive;

pub const MAX_PACKAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_CODE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
const MANIFEST: &str = "plugin.json";
const CODE: &str = "plugin.wasm";
const MAX_PAGES: usize = 10;
const MAX_TEXT: usize = 2000;
const MAX_NAME: usize = 80;

/// How often a plugin can do background work, in seconds.
const INTERVALS: std::ops::RangeInclusive<u32> = 10..=86_400;

#[derive(Debug, Clone)]
pub struct Package {
    pub manifest: PackageManifest,
    pub code: Vec<u8>,
}

/// The error is a sentence for the owner.
pub fn read(bytes: &[u8]) -> Result<Package> {
    if bytes.len() > MAX_PACKAGE_BYTES {
        bail!("That file is too large for a plugin.");
    }
    let mut zip = ZipArchive::new(Cursor::new(bytes))
        .ok()
        .context("That isn’t a zip file.")?;
    let folder = folder(&zip)?;
    let manifest = entry(&mut zip, &format!("{folder}{MANIFEST}"), MAX_MANIFEST_BYTES)?;
    let format = serde_json::from_slice::<serde_json::Value>(&manifest)
        .ok()
        .and_then(|manifest| manifest["plugin"].as_u64())
        .context("This plugin’s description, plugin.json, can’t be read.")?;
    if format != u64::from(PACKAGE_FORMAT) {
        bail!("This plugin needs a newer version of VOLT.");
    }
    let manifest: PackageManifest = serde_json::from_slice(&manifest).map_err(|error| {
        anyhow::anyhow!("This plugin’s description, plugin.json, has a mistake: {error}")
    })?;
    check(&manifest)?;
    let code = entry(&mut zip, &format!("{folder}{CODE}"), MAX_CODE_BYTES)?;
    Ok(Package { manifest, code })
}

/// Zips made by hand or by GitHub often hold everything in one folder.
fn folder(zip: &ZipArchive<Cursor<&[u8]>>) -> Result<String> {
    zip.file_names()
        .filter_map(|name| name.ok()?.strip_suffix(MANIFEST).map(str::to_string))
        .filter(|folder| folder.is_empty() || folder.ends_with('/') && folder.matches('/').count() == 1)
        .min_by_key(|folder| folder.len())
        .context("That zip isn’t a VOLT plugin: it has no plugin.json.")
}

fn entry(zip: &mut ZipArchive<Cursor<&[u8]>>, name: &str, limit: u64) -> Result<Vec<u8>> {
    let file = zip
        .by_name(name)
        .ok()
        .with_context(|| format!("This plugin is incomplete: {name} is missing."))?;
    let mut read = Vec::new();
    // What the zip says about the size can be wrong, so the limit counts what comes out.
    file.take(limit + 1)
        .read_to_end(&mut read)
        .with_context(|| format!("{name} in this zip is damaged."))?;
    if read.len() as u64 > limit {
        bail!("{name} in this zip is too large.");
    }
    Ok(read)
}

fn is_id(id: &str) -> bool {
    (2..=64).contains(&id.len())
        && id.starts_with(|first: char| first.is_ascii_lowercase())
        && id.bytes().all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.'))
}

fn check(manifest: &PackageManifest) -> Result<()> {
    if !is_id(&manifest.id) {
        bail!("This plugin’s id has to be 2 to 64 lowercase letters, digits, dots or dashes.");
    }
    let named = |text: &volt_plugin_api::package::PluginText, limit: usize| {
        let texts = text.all();
        !texts.is_empty()
            && texts.iter().all(|text| !text.trim().is_empty() && text.chars().count() <= limit)
    };
    if !named(&manifest.name, MAX_NAME) {
        bail!("This plugin has no usable name.");
    }
    let version = &manifest.version;
    if version.is_empty()
        || version.len() > 40
        || !version.bytes().all(|byte| byte.is_ascii_alphanumeric() || b".-+".contains(&byte))
    {
        bail!("This plugin has no usable version number.");
    }
    if manifest.description.all().iter().any(|text| text.chars().count() > MAX_TEXT)
        || manifest.author.chars().count() > MAX_NAME
    {
        bail!("This plugin’s description is too long.");
    }
    if let Some(website) = &manifest.website
        && !Url::parse(website).is_ok_and(|url| url.scheme() == "https")
    {
        bail!("This plugin’s website has to start with https://.");
    }
    if manifest.pages.len() > MAX_PAGES {
        bail!("This plugin has too many pages.");
    }
    for (index, page) in manifest.pages.iter().enumerate() {
        if !is_id(&page.id)
            || !named(&page.title, MAX_NAME)
            || manifest.pages[..index].iter().any(|other| other.id == page.id)
        {
            bail!("One of this plugin’s pages has no usable id or title.");
        }
        if let Some(offer) = &page.search
            && !(named(&offer.text, MAX_NAME) && named(&offer.button, MAX_NAME))
        {
            bail!("This plugin’s offer on the search page has no usable words.");
        }
    }
    if manifest.every_seconds.is_some_and(|seconds| !INTERVALS.contains(&seconds)) {
        bail!("This plugin wants to run too often or too rarely.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use serde_json::{Value, json};
    use zip::write::SimpleFileOptions;

    use super::*;

    fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in files {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(content).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn manifest(change: Value) -> Vec<u8> {
        let mut manifest = json!({ "plugin": 1, "id": "demo", "name": "Demo", "version": "1.0.0" });
        for (key, value) in change.as_object().unwrap() {
            manifest[key] = value.clone();
        }
        manifest.to_string().into_bytes()
    }

    #[test]
    fn a_plugin_can_sit_at_the_top_or_in_one_folder() {
        for folder in ["", "demo-1.0.0/"] {
            let zip = zipped(&[
                (&format!("{folder}plugin.json"), &manifest(json!({}))),
                (&format!("{folder}plugin.wasm"), b"code"),
            ]);
            let package = read(&zip).unwrap();
            assert_eq!((package.manifest.id.as_str(), package.code.as_slice()), ("demo", b"code".as_slice()));
        }
    }

    #[test]
    fn other_files_are_refused_with_a_reason() {
        let refused = |zip: &[u8]| read(zip).unwrap_err().to_string();
        assert_eq!(refused(b"hello"), "That isn’t a zip file.");
        assert!(refused(&zipped(&[("readme.txt", b"hi")])).contains("no plugin.json"));
        assert!(refused(&zipped(&[("a/b/plugin.json", &manifest(json!({})))])).contains("no plugin.json"));
        assert!(refused(&zipped(&[("plugin.json", &manifest(json!({})))])).contains("plugin.wasm is missing"));
        for (change, reason) in [
            (json!({ "plugin": 2 }), "newer version of VOLT"),
            (json!({ "id": "../etc" }), "id has to be"),
            (json!({ "name": " " }), "name"),
            (json!({ "version": "1 0" }), "version number"),
            (json!({ "website": "javascript:alert(1)" }), "https://"),
            (json!({ "permissions": ["everything"] }), "mistake"),
            (json!({ "every_seconds": 1 }), "too often"),
            (json!({ "pages": [{ "id": "a", "where": "player", "title": "A" }] }), "pages"),
        ] {
            let zip = zipped(&[("plugin.json", &manifest(change)), ("plugin.wasm", b"")]);
            assert!(refused(&zip).contains(reason), "{reason}: {}", refused(&zip));
        }
    }

    #[test]
    fn a_small_zip_cannot_unpack_into_a_huge_file() {
        let bomb = vec![0; usize::try_from(MAX_CODE_BYTES).unwrap() + 1];
        let zip = zipped(&[("plugin.json", &manifest(json!({}))), ("plugin.wasm", &bomb)]);
        assert!(zip.len() < 100_000);
        assert!(read(&zip).unwrap_err().to_string().contains("too large"));
    }
}
