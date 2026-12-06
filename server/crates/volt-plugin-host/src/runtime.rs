use anyhow::Result;

pub trait PluginRuntime: Send + Sync {
    fn call(
        &self,
        call: volt_plugin_api::protocol::HostCall,
    ) -> Result<volt_plugin_api::protocol::GuestCall>;
}
