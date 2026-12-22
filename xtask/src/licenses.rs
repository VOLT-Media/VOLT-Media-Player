//! Writes THIRD-PARTY-NOTICES.txt: every third-party component in the VOLT server
//! and web apps, where its source is, and its full licence text.
//!
//! Rust crates come from `cargo metadata`, web packages from the npm lockfiles, and
//! everything else (emulator, Meilisearch, fonts) from packaging/licenses/components.json.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::Value;

pub const NOTICES_FILE: &str = "THIRD-PARTY-NOTICES.txt";
const SHIPPED_CRATES: [&str; 2] = ["volt", "volt-client-wasm"];
const WEB_APPS: [&str; 2] = ["web", "server-web"];
const RULE: &str =
    "================================================================================";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Component {
    name: String,
    version: String,
    license: String,
    source: String,
    note: Option<String>,
    texts: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct BundledComponent {
    name: String,
    version: String,
    license: String,
    source: String,
    note: Option<String>,
    texts: Vec<String>,
}

pub fn write_notices(workspace_root: &Path, destinations: &[PathBuf]) -> Result<()> {
    let mut components = bundled_components(workspace_root)?;
    components.extend(rust_components(workspace_root)?);
    components.extend(npm_components(workspace_root)?);
    let notices = render(&components);
    for directory in destinations {
        fs::create_dir_all(directory)?;
        let path = directory.join(NOTICES_FILE);
        fs::write(&path, &notices)
            .with_context(|| format!("failed to write {}", path.display()))?;
        println!("wrote {} components to {}", components.len(), path.display());
    }
    Ok(())
}

fn bundled_components(workspace_root: &Path) -> Result<Vec<Component>> {
    let folder = workspace_root.join("packaging").join("licenses");
    let entries: Vec<BundledComponent> =
        serde_json::from_str(&read(&folder.join("components.json"))?)?;
    entries
        .into_iter()
        .map(|entry| {
            let texts = entry
                .texts
                .iter()
                .map(|file| read(&folder.join("texts").join(file)))
                .collect::<Result<Vec<_>>>()?;
            ensure!(!texts.is_empty(), "{} has no licence text", entry.name);
            Ok(Component {
                name: entry.name,
                version: entry.version,
                license: entry.license,
                source: entry.source,
                note: entry.note,
                texts,
            })
        })
        .collect()
}

fn rust_components(workspace_root: &Path) -> Result<Vec<Component>> {
    let output = Command::new("cargo")
        .args(["metadata", "--format-version", "1", "--locked"])
        .current_dir(workspace_root)
        .output()
        .context("failed to run cargo metadata")?;
    if !output.status.success() {
        bail!("cargo metadata failed: {}", String::from_utf8_lossy(&output.stderr));
    }
    let metadata: Value = serde_json::from_slice(&output.stdout)?;
    let packages = by_id(&metadata["packages"]);
    let nodes = by_id(&metadata["resolve"]["nodes"]);

    let mut pending = packages
        .iter()
        .filter(|(_, package)| SHIPPED_CRATES.contains(&text(&package["name"])))
        .map(|(id, _)| *id)
        .collect::<Vec<_>>();
    ensure!(pending.len() == SHIPPED_CRATES.len(), "a shipped crate is missing from the workspace");
    let mut linked = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !linked.insert(id) {
            continue;
        }
        // Build scripts' and tests' own dependencies are not part of the product.
        let normal = |dependency: &&Value| {
            list(&dependency["dep_kinds"]).iter().any(|kind| kind["kind"].is_null())
        };
        pending.extend(
            list(&nodes[id]["deps"]).iter().filter(normal).map(|dependency| text(&dependency["pkg"])),
        );
    }

    linked
        .into_iter()
        .map(|id| packages[id])
        // Workspace members have no source: they are VOLT itself.
        .filter(|package| !package["source"].is_null())
        .map(|package| {
            let name = text(&package["name"]);
            let version = text(&package["version"]);
            let manifest = Path::new(text(&package["manifest_path"]));
            let source = package["repository"]
                .as_str()
                .map_or_else(|| format!("https://crates.io/crates/{name}/{version}"), str::to_string);
            component(workspace_root, manifest.parent(), name, version, text(&package["license"]), source)
        })
        .collect()
}

fn npm_components(workspace_root: &Path) -> Result<Vec<Component>> {
    let mut components = BTreeSet::new();
    for app in WEB_APPS {
        let app_dir = workspace_root.join("client").join("apps").join(app);
        let lock: Value = serde_json::from_str(&read(&app_dir.join("package-lock.json"))?)?;
        let packages = lock["packages"].as_object().context("package-lock.json has no packages")?;
        for (path, package) in packages {
            if path.is_empty() || package["dev"] == true {
                continue;
            }
            let folder = app_dir.join(path);
            if !folder.is_dir() && package["optional"] == true {
                continue;
            }
            ensure!(folder.is_dir(), "{} is not installed; run npm ci in {app}", folder.display());
            let name = path.rsplit("node_modules/").next().unwrap_or(path);
            let version = text(&package["version"]);
            components.insert(component(
                workspace_root,
                Some(&folder),
                name,
                version,
                text(&package["license"]),
                format!("https://www.npmjs.com/package/{name}/v/{version}"),
            )?);
        }
    }
    Ok(components.into_iter().collect())
}

fn component(
    workspace_root: &Path,
    folder: Option<&Path>,
    name: &str,
    version: &str,
    license: &str,
    source: String,
) -> Result<Component> {
    let mut texts = folder.map(license_files).transpose()?.unwrap_or_default();
    if texts.is_empty() {
        // The package names its licence but ships no copy, so use the standard text.
        let standard = ["MIT", "Apache-2.0", "BSD-2-Clause"]
            .into_iter()
            .find(|id| license.contains(id))
            .with_context(|| {
                format!(
                    "{name} {version} ({license:?}) ships no licence file. Add the text to \
                     packaging/licenses/texts and to the list in xtask/src/licenses.rs"
                )
            })?;
        texts.push(read(
            &workspace_root
                .join("packaging/licenses/texts")
                .join(format!("{standard}.txt")),
        )?);
    }
    Ok(Component {
        name: name.to_string(),
        version: version.to_string(),
        license: license.to_string(),
        source,
        note: None,
        texts,
    })
}

fn license_files(folder: &Path) -> Result<Vec<String>> {
    let mut paths = fs::read_dir(folder)
        .with_context(|| format!("failed to list {}", folder.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && is_license_file(path))
        .collect::<Vec<_>>();
    paths.sort();
    paths.iter().map(|path| read(path)).collect()
}

fn is_license_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    ["license", "licence", "copying", "copyright", "notice", "unlicense"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// Lists every component, then prints each distinct licence text once.
fn render(components: &[Component]) -> String {
    let mut numbers = BTreeMap::new();
    let mut texts: Vec<(&str, Vec<String>)> = Vec::new();
    let mut listing = String::new();
    for component in components {
        let title = format!("{} {}", component.name, component.version).trim_end().to_string();
        let mut references = Vec::new();
        for text in &component.texts {
            let number = *numbers.entry(comparable(text)).or_insert_with(|| {
                texts.push((text, Vec::new()));
                texts.len()
            });
            if !references.contains(&number) {
                references.push(number);
                texts[number - 1].1.push(title.clone());
            }
        }
        let references = references.iter().map(|number| format!("[{number}]")).collect::<String>();
        listing.push_str(&format!(
            "{title}\n  Licence: {} {references}\n  Source: {}\n",
            component.license, component.source
        ));
        if let Some(note) = &component.note {
            listing.push_str(&format!("  Note: {note}\n"));
        }
        listing.push('\n');
    }

    let mut output = format!(
        "VOLT third-party notices\n\n\
         VOLT includes the components below. Each one stays under its own licence. The\n\
         number after a licence points to its full text in the second part of this file.\n\
         \"Source\" is where to get that component's source code.\n\n{listing}"
    );
    for (index, (text, users)) in texts.iter().enumerate() {
        output.push_str(&format!(
            "{RULE}\n[{}] Used by: {}\n{RULE}\n\n{}\n\n",
            index + 1,
            users.join(", "),
            text.replace("\r\n", "\n").trim_matches('\n').trim_end()
        ));
    }
    output
}

/// Licence copies often differ only in line wrapping.
fn comparable(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn by_id(items: &Value) -> BTreeMap<&str, &Value> {
    list(items).iter().map(|item| (text(&item["id"]), item)).collect()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn read(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("failed to read {}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
    }

    fn sample(name: &str, text: &str) -> Component {
        Component {
            name: name.into(),
            version: "1.0".into(),
            license: "MIT".into(),
            source: "https://example.com".into(),
            note: None,
            texts: vec![text.into()],
        }
    }

    #[test]
    fn prints_a_shared_licence_text_once() {
        let output = render(&[
            sample("one", "Same\nlicence text"),
            sample("two", "Same licence\r\ntext"),
            sample("three", "Another text"),
        ]);
        assert!(output.contains("[1] Used by: one 1.0, two 1.0\n"));
        assert!(output.contains("[2] Used by: three 1.0\n"));
        assert!(!output.contains("[3]"));
    }

    #[test]
    fn every_bundled_emulator_core_and_meilisearch_is_listed_at_its_pinned_version() {
        let root = root();
        let listed: Vec<Value> =
            serde_json::from_str(&read(&root.join("packaging/licenses/components.json")).unwrap())
                .unwrap();
        let script = read(&root.join("client/apps/web/scripts/fetch-emulator.mjs")).unwrap();
        let version = script
            .split("const VERSION = \"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap();
        let fetched = script
            .split("\"core-")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .collect::<BTreeSet<_>>();
        let cores = listed
            .iter()
            .filter(|entry| entry["emulator_core"].is_string())
            .inspect(|entry| assert!(text(&entry["version"]).contains(version)))
            .map(|entry| text(&entry["emulator_core"]))
            .collect::<BTreeSet<_>>();
        assert!(!fetched.is_empty());
        assert_eq!(cores, fetched);

        let find = |name: &str| listed.iter().find(|entry| text(&entry["name"]).starts_with(name)).unwrap();
        assert_eq!(text(&find("EmulatorJS")["version"]), version);
        let pin: Value =
            serde_json::from_str(&read(&root.join("tools/meilisearch/pin.json")).unwrap()).unwrap();
        assert_eq!(find("Meilisearch")["version"], pin["version"]);
    }

    #[test]
    fn every_listed_licence_text_exists() {
        assert!(!bundled_components(&root()).unwrap().is_empty());
    }
}
