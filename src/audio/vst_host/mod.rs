pub mod adapter;
pub mod clap_adapter;
pub mod manager;
pub mod scanner;
pub mod vst2_adapter;
pub mod vst3_adapter;

#[cfg(test)]
mod tests;

pub use adapter::{HostedMidiEvent, HostedPluginInstance, MockHostedPlugin, PluginParameter};
pub use clap_adapter::ClapHostedPlugin;
pub use manager::{EXTERNAL_PLUGIN_BLOCK_SIZE, ExternalPluginManager, HostedPluginSlot};
pub use scanner::{DiscoveredPlugin, ExternalPluginType, PluginFormat, PluginScanner};
pub use vst2_adapter::Vst2HostedPlugin;
pub use vst3_adapter::Vst3HostedPlugin;

/// Factory function to instantiate an external plugin (VST2, VST3, CLAP, or mock fallback).
pub fn load_hosted_plugin(
    descriptor: DiscoveredPlugin,
    sample_rate: f64,
    max_block_size: usize,
) -> Result<Box<dyn HostedPluginInstance>, String> {
    #[cfg(test)]
    if !descriptor.path.exists() {
        return Ok(Box::new(MockHostedPlugin::new(descriptor)));
    }

    match descriptor.format {
        PluginFormat::Vst2 => Vst2HostedPlugin::load(descriptor)
            .map(|plugin| Box::new(plugin) as Box<dyn HostedPluginInstance>),
        PluginFormat::Vst3 => Vst3HostedPlugin::load(descriptor, sample_rate, max_block_size)
            .map(|plugin| Box::new(plugin) as Box<dyn HostedPluginInstance>),
        PluginFormat::Clap => ClapHostedPlugin::load(descriptor)
            .map(|plugin| Box::new(plugin) as Box<dyn HostedPluginInstance>),
    }
}
