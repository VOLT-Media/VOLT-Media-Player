use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value};

use crate::authz::model::ActorContext;

use super::App;

#[derive(Debug)]
pub struct BrandingSplashscreenAsset {
    pub contents: Vec<u8>,
    pub content_type: &'static str,
}

#[derive(Debug, thiserror::Error)]
pub enum BrandingSplashscreenError {
    #[error("incorrect ContentType")]
    InvalidContentType,
    #[error("invalid base64 image data")]
    InvalidImageData,
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
    #[error("splashscreen storage error: {0}")]
    Storage(#[from] std::io::Error),
}

impl App {
    pub fn configuration_override(
        &self,
        actor: &ActorContext,
        section_key: &str,
    ) -> Result<Option<Value>> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        if section_key.starts_with(crate::live_tv::SECTION)
            || section_key == super::administration::SERVER_LINKS_SECTION
            || section_key == super::setup_guide::SETUP_GUIDE_SECTION
        {
            self.authz.can_manage_configuration(actor).map_err(|e| anyhow!(e.to_string()))?;
        }
        self.configuration.override_value(section_key)
    }

    pub fn save_configuration_override(
        &self,
        actor: &ActorContext,
        section_key: &str,
        value: Value,
    ) -> Result<Value> {
        let action_context = self.system_action_context();
        self.ensure_authorized(
            &action_context,
            actor,
            "save_configuration_override",
            self.authz.can_manage_configuration(actor),
        )?;
        anyhow::ensure!(section_key != crate::backups::SETTINGS_SECTION, "Use the backup settings to change backups");
        anyhow::ensure!(section_key != "volt-live-tv-recordings", "Use the DVR recording operations to manage recordings");
        self.configuration.save_override(section_key, value)
    }

    pub fn branding_splashscreen(&self) -> Result<Option<BrandingSplashscreenAsset>> {
        let Some(Value::Object(body)) = self.configuration.override_value("branding")? else {
            return Ok(None);
        };
        if !body
            .get("SplashscreenEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Ok(None);
        }
        let Some(path) = body
            .get("SplashscreenLocation")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
        else {
            return Ok(None);
        };
        let Some(path) = self.managed_branding_path(&path) else {
            return Ok(None);
        };
        let Some(content_type) = splashscreen_content_type(&path) else {
            return Ok(None);
        };
        match fs::read(&path) {
            Ok(contents) => Ok(Some(BrandingSplashscreenAsset {
                contents,
                content_type,
            })),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub fn save_branding_splashscreen(
        &self,
        actor: &ActorContext,
        content_type: &str,
        encoded_contents: &[u8],
    ) -> std::result::Result<(), BrandingSplashscreenError> {
        let extension = image_extension_from_content_type(content_type)
            .ok_or(BrandingSplashscreenError::InvalidContentType)?;
        let contents = decode_base64_image(encoded_contents)
            .ok_or(BrandingSplashscreenError::InvalidImageData)?;
        let action_context = self.system_action_context();
        self.ensure_authorized(
            &action_context,
            actor,
            "save_branding_splashscreen",
            self.authz.can_manage_configuration(actor),
        )?;

        let directory = self.branding_assets_dir();
        fs::create_dir_all(&directory)?;
        let path = directory.join(format!("splashscreen-upload.{extension}"));
        let mut body = self.branding_configuration_body()?;
        remove_previous_splashscreen(&body, &path, |previous| self.managed_branding_path(previous))?;
        fs::write(&path, contents)?;
        body.insert(
            "SplashscreenLocation".to_string(),
            Value::String(path.to_string_lossy().into_owned()),
        );
        self.configuration
            .save_override("branding", Value::Object(body))?;
        Ok(())
    }

    pub fn delete_branding_splashscreen(
        &self,
        actor: &ActorContext,
    ) -> std::result::Result<(), BrandingSplashscreenError> {
        let action_context = self.system_action_context();
        self.ensure_authorized(
            &action_context,
            actor,
            "delete_branding_splashscreen",
            self.authz.can_manage_configuration(actor),
        )?;

        let mut body = self.branding_configuration_body()?;
        if let Some(path) = body
            .remove("SplashscreenLocation")
            .and_then(|value| value.as_str().map(PathBuf::from))
            .and_then(|path| self.managed_branding_path(&path))
            .filter(|path| path.exists())
        {
            fs::remove_file(path)?;
        }
        self.configuration
            .save_override("branding", Value::Object(body))?;
        Ok(())
    }

    /// `path` resolved, if it is a file directly inside the managed branding folder.
    /// The stored location is admin-editable JSON, so never read or delete anything
    /// else through it.
    fn managed_branding_path(&self, path: &Path) -> Option<PathBuf> {
        let directory = fs::canonicalize(self.branding_assets_dir()).ok()?;
        let resolved = fs::canonicalize(path).ok()?;
        (resolved.parent() == Some(directory.as_path())).then_some(resolved)
    }

    fn branding_assets_dir(&self) -> PathBuf {
        self.config
            .database_path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .join("branding")
    }

    fn branding_configuration_body(
        &self,
    ) -> std::result::Result<Map<String, Value>, BrandingSplashscreenError> {
        Ok(match self.configuration.override_value("branding")? {
            Some(Value::Object(body)) => body,
            _ => Map::new(),
        })
    }
}

fn image_extension_from_content_type(content_type: &str) -> Option<&'static str> {
    match content_type
        .split(';')
        .next()
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_ascii_lowercase()
        .as_str()
    {
        "image/bmp" => Some("bmp"),
        "image/gif" => Some("gif"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/png" => Some("png"),
        // SVG can carry script, so uploaded images must be raster formats.
        "image/webp" => Some("webp"),
        "image/x-icon" | "image/vnd.microsoft.icon" => Some("ico"),
        _ => None,
    }
}

fn splashscreen_content_type(path: &Path) -> Option<&'static str> {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)?
        .as_str()
    {
        "bmp" => Some("image/bmp"),
        "gif" => Some("image/gif"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "webp" => Some("image/webp"),
        "ico" => Some("image/x-icon"),
        _ => None,
    }
}

fn decode_base64_image(encoded_contents: &[u8]) -> Option<Vec<u8>> {
    let compact = encoded_contents
        .iter()
        .copied()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect::<Vec<_>>();
    STANDARD.decode(compact).ok()
}

fn remove_previous_splashscreen(
    body: &Map<String, Value>,
    next_path: &Path,
    managed: impl Fn(&Path) -> Option<PathBuf>,
) -> std::result::Result<(), BrandingSplashscreenError> {
    let Some(previous_path) = body
        .get("SplashscreenLocation")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
    else {
        return Ok(());
    };
    let Some(previous_path) = managed(&previous_path) else {
        return Ok(());
    };
    let next_path = fs::canonicalize(next_path).unwrap_or_else(|_| next_path.to_path_buf());
    if previous_path != next_path && previous_path.exists() {
        fs::remove_file(previous_path)?;
    }
    Ok(())
}
