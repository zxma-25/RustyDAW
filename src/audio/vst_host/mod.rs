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
pub use manager::{ExternalPluginManager, HostedPluginSlot};
pub use scanner::{DiscoveredPlugin, ExternalPluginType, PluginFormat, PluginScanner};
pub use vst2_adapter::Vst2HostedPlugin;
pub use vst3_adapter::Vst3HostedPlugin;

/// Factory function to instantiate an external plugin (VST2, VST3, CLAP, or mock fallback).
pub fn load_hosted_plugin(
    descriptor: DiscoveredPlugin,
) -> Result<Box<dyn HostedPluginInstance>, String> {
    if !descriptor.path.exists() {
        return Ok(Box::new(MockHostedPlugin::new(descriptor)));
    }

    match descriptor.format {
        PluginFormat::Vst2 => match Vst2HostedPlugin::load(descriptor.clone()) {
            Ok(p) => Ok(Box::new(p)),
            Err(_) => Ok(Box::new(MockHostedPlugin::new(descriptor))),
        },
        PluginFormat::Vst3 => match Vst3HostedPlugin::load(descriptor.clone()) {
            Ok(p) => Ok(Box::new(p)),
            Err(_) => Ok(Box::new(MockHostedPlugin::new(descriptor))),
        },
        PluginFormat::Clap => match ClapHostedPlugin::load(descriptor.clone()) {
            Ok(p) => Ok(Box::new(p)),
            Err(_) => Ok(Box::new(MockHostedPlugin::new(descriptor))),
        },
    }
}
