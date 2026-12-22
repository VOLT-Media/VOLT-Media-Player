use serde::Serialize;
use volt_plugin_api::package::{PackageManifest, PageHome};

/// A plugin as the Plugins page shows it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPlugin {
    pub manifest: PackageManifest,
    pub enabled: bool,
    /// What went wrong the last time it ran.
    pub problem: Option<String>,
    pub installed_at_ms: i64,
    pub updated_at_ms: i64,
}

/// What a zip holds, before the owner decides.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfferedPlugin {
    pub manifest: PackageManifest,
    /// The version that installing it would replace.
    pub installed_version: Option<String>,
}

/// A page of a plugin that somebody can open, in their language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenablePage {
    pub plugin: String,
    pub page: String,
    #[serde(rename = "where")]
    pub home: PageHome,
    pub title: String,
    pub search_text: Option<String>,
    pub search_button: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginRepository {
    pub name: Option<String>,
    pub url: Option<String>,
    pub enabled: bool,
}

/// How somebody looks at a plugin's page.
#[derive(Debug, Clone)]
pub struct PageVisit {
    pub language: String,
    pub television: bool,
}
