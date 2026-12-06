#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPlugin {
    pub id: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginRepository {
    pub name: Option<String>,
    pub url: Option<String>,
    pub enabled: bool,
}
