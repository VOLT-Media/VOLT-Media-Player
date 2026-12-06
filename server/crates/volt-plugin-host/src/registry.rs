#[derive(Debug, Default)]
pub struct PluginRegistry {
    manifests: Vec<volt_plugin_api::manifest::PluginManifest>,
}

impl PluginRegistry {
    pub fn register(&mut self, manifest: volt_plugin_api::manifest::PluginManifest) {
        self.manifests.push(manifest);
    }

    pub fn manifests(&self) -> &[volt_plugin_api::manifest::PluginManifest] {
        &self.manifests
    }
}
