use crate::registry::PluginRegistry;

#[derive(Debug, Default)]
pub struct PluginHost {
    registry: PluginRegistry,
}

impl PluginHost {
    pub fn register_manifest(&mut self, manifest: volt_plugin_api::manifest::PluginManifest) {
        self.registry.register(manifest);
    }

    pub fn manifests(&self) -> &[volt_plugin_api::manifest::PluginManifest] {
        self.registry.manifests()
    }
}
