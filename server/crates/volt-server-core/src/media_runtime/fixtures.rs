use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use volt_model::media_runtime::{HardwareDecodeProfileKey, TranscodeRequirements};

const FIXTURE_MANIFEST_FILE: &str = "manifest.json";

#[derive(Debug, Clone)]
pub struct MediaFixtureBundle {
    pub schema_version: u32,
    pub bundle_version: String,
    pub bundle_digest: String,
    pub fixtures: BTreeMap<HardwareDecodeProfileKey, MediaFixture>,
}

#[derive(Debug, Clone)]
pub struct MediaFixture {
    pub manifest: MediaFixtureManifestEntry,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct MediaFixtureManifest {
    pub schema_version: u32,
    pub bundle_version: String,
    pub bundle_digest: String,
    pub fixtures: Vec<MediaFixtureManifestEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct MediaFixtureManifestEntry {
    pub key: HardwareDecodeProfileKey,
    pub relative_path: String,
    pub codec: String,
    pub profile: String,
    pub bit_depth: u32,
    pub container: String,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub file_size_bytes: u64,
    pub sha256: String,
    pub audio_codec: Option<String>,
}

pub fn load_fixture_bundle(root: &Path) -> Result<Option<MediaFixtureBundle>> {
    // FFmpeg reads these files from its own working folder, where a relative path fails.
    let root = std::path::absolute(root)
        .with_context(|| format!("failed to resolve {}", root.display()))?;
    let manifest_path = root.join(FIXTURE_MANIFEST_FILE);
    if !manifest_path.is_file() {
        return Ok(None);
    }

    let manifest_json = fs::read_to_string(&manifest_path)
        .with_context(|| format!("failed to read {}", manifest_path.display()))?;
    let manifest: MediaFixtureManifest = serde_json::from_str(&manifest_json)
        .with_context(|| format!("failed to parse {}", manifest_path.display()))?;

    let mut fixtures = BTreeMap::new();
    for entry in &manifest.fixtures {
        let path = root.join(&entry.relative_path);
        let bytes =
            fs::read(&path).with_context(|| format!("failed to read {}", path.display()))?;
        let file_size_bytes =
            u64::try_from(bytes.len()).context("fixture file size does not fit into u64")?;
        if file_size_bytes != entry.file_size_bytes {
            bail!(
                "fixture {} expected {} bytes but found {} at {}",
                entry.key.as_str(),
                entry.file_size_bytes,
                file_size_bytes,
                path.display()
            );
        }
        let sha256 = sha256_hex(&bytes);
        if sha256 != entry.sha256 {
            bail!(
                "fixture {} expected sha256 {} but found {} at {}",
                entry.key.as_str(),
                entry.sha256,
                sha256,
                path.display()
            );
        }
        fixtures.insert(
            entry.key,
            MediaFixture {
                manifest: entry.clone(),
                path,
            },
        );
    }

    let computed_bundle_digest = compute_bundle_digest(
        manifest.schema_version,
        &manifest.bundle_version,
        manifest.fixtures.iter(),
    );
    if computed_bundle_digest != manifest.bundle_digest {
        bail!(
            "fixture bundle digest mismatch: manifest declared {} but computed {}",
            manifest.bundle_digest,
            computed_bundle_digest
        );
    }

    Ok(Some(MediaFixtureBundle {
        schema_version: manifest.schema_version,
        bundle_version: manifest.bundle_version,
        bundle_digest: manifest.bundle_digest,
        fixtures,
    }))
}

pub fn decode_profile_for_requirements(
    requirements: &TranscodeRequirements,
) -> Option<HardwareDecodeProfileKey> {
    let codec = requirements
        .source_video_codec
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_ascii_lowercase();
    let bit_depth = requirements.source_bit_depth.unwrap_or(8);
    match codec.as_str() {
        "h264" if bit_depth <= 8 => Some(HardwareDecodeProfileKey::H2648Bit),
        "hevc" | "h265" if bit_depth > 8 => Some(HardwareDecodeProfileKey::Hevc10Bit),
        "hevc" | "h265" => Some(HardwareDecodeProfileKey::Hevc8Bit),
        "vp9" if bit_depth <= 8 => Some(HardwareDecodeProfileKey::Vp9Profile08Bit),
        "av1" if bit_depth <= 8 => Some(HardwareDecodeProfileKey::Av1Main8Bit),
        _ => None,
    }
}

pub fn compute_bundle_digest<'a>(
    schema_version: u32,
    bundle_version: &str,
    fixtures: impl IntoIterator<Item = &'a MediaFixtureManifestEntry>,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("schema_version={schema_version}\n"));
    hasher.update(format!("bundle_version={bundle_version}\n"));

    let mut ordered = fixtures.into_iter().collect::<Vec<_>>();
    ordered.sort_by_key(|entry| entry.key.as_str());
    for entry in ordered {
        hasher.update(entry.key.as_str());
        hasher.update("\n");
        hasher.update(&entry.relative_path);
        hasher.update("\n");
        hasher.update(&entry.codec);
        hasher.update("\n");
        hasher.update(&entry.profile);
        hasher.update("\n");
        hasher.update(entry.bit_depth.to_string());
        hasher.update("\n");
        hasher.update(&entry.container);
        hasher.update("\n");
        hasher.update(entry.duration_ms.to_string());
        hasher.update("\n");
        hasher.update(entry.width.to_string());
        hasher.update("x");
        hasher.update(entry.height.to_string());
        hasher.update("\n");
        hasher.update(entry.file_size_bytes.to_string());
        hasher.update("\n");
        hasher.update(&entry.sha256);
        hasher.update("\n");
        hasher.update(entry.audio_codec.as_deref().unwrap_or(""));
        hasher.update("\n");
    }
    hex_encode(hasher.finalize())
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex_encode(Sha256::digest(bytes))
}

fn hex_encode(bytes: impl AsRef<[u8]>) -> String {
    bytes
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use super::*;

    #[test]
    fn loads_shipped_fixture_bundle_and_preserves_stored_profile_keys() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../resources/media-fixtures");
        let bundle = load_fixture_bundle(&root)
            .expect("valid shipped bundle")
            .expect("shipped manifest");
        assert_eq!(bundle.fixtures.len(), HardwareDecodeProfileKey::all().len());
        for key in HardwareDecodeProfileKey::all() {
            assert!(bundle.fixtures.contains_key(&key));
            let stored = serde_json::to_string(&key).expect("stored profile");
            assert_eq!(
                serde_json::from_str::<HardwareDecodeProfileKey>(&stored).unwrap(),
                key
            );
            assert_eq!(
                serde_json::from_value::<HardwareDecodeProfileKey>(serde_json::json!(key.as_str()))
                    .unwrap(),
                key
            );
        }
    }

    #[test]
    fn fixture_paths_are_absolute_when_the_folder_is_relative() {
        // Tests run in the crate folder.
        let bundle = load_fixture_bundle(Path::new("../../../resources/media-fixtures"))
            .expect("valid shipped bundle")
            .expect("shipped manifest");
        assert!(bundle.fixtures.values().all(|fixture| fixture.path.is_absolute()));
    }

    #[test]
    fn maps_transcode_requirements_to_fixture_profile_keys() {
        let key = decode_profile_for_requirements(&TranscodeRequirements {
            source_video_codec: Some("hevc".to_string()),
            source_width: Some(1920),
            source_height: Some(1080),
            source_bit_depth: Some(10),
            source_profile: None,
            source_pixel_format: None,
            needs_resize: false,
            needs_burn_in: false,
            needs_tonemap: false,
            needs_deinterlace: false,
            target_video_codec: "h264".to_string(),
        });

        assert_eq!(key, Some(HardwareDecodeProfileKey::Hevc10Bit));
    }

    #[test]
    fn load_fixture_bundle_rejects_hash_mismatch() {
        let temp = tempdir().expect("tempdir");
        let fixture_root = temp.path();
        let fixture_path = fixture_root.join("h264_8bit.mp4");
        fs::write(&fixture_path, b"fixture-bytes").expect("fixture file");
        fs::write(
            fixture_root.join("manifest.json"),
            r#"{
  "schema_version": 1,
  "bundle_version": "test",
  "bundle_digest": "e95e90de8dfad9f7b86db1a2410c0db59a8bbf8a31f04fdc6b83499ea8f6b902",
  "fixtures": [
    {
      "key": "h264_8bit",
      "relative_path": "h264_8bit.mp4",
      "codec": "h264",
      "profile": "high",
      "bit_depth": 8,
      "container": "mp4",
      "duration_ms": 1000,
      "width": 320,
      "height": 180,
      "file_size_bytes": 13,
      "sha256": "0000000000000000000000000000000000000000000000000000000000000000",
      "audio_codec": "aac"
    }
  ]
}"#,
        )
        .expect("manifest");

        let error = load_fixture_bundle(fixture_root).unwrap_err().to_string();
        assert!(
            error.contains("expected sha256") && error.contains("but found"),
            "{error}"
        );
    }
}
