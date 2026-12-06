use anyhow::Result;

use crate::registry::PluginRegistry;
use crate::runtime::PluginRuntime;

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

    pub fn invoke(
        &self,
        runtime: &dyn PluginRuntime,
        call: volt_plugin_api::protocol::HostCall,
    ) -> Result<volt_plugin_api::protocol::GuestCall> {
        runtime.call(call)
    }
}
