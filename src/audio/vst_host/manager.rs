use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use super::{
    load_hosted_plugin, DiscoveredPlugin, HostedMidiEvent, HostedPluginInstance, PluginParameter,
};

/// Descriptor of an active external plugin slot.
#[derive(Clone)]
pub struct HostedPluginSlot {
    pub slot_id: u64,
    pub descriptor: DiscoveredPlugin,
    pub instance: Arc<Mutex<Box<dyn HostedPluginInstance>>>,
    pub track_idx: Option<usize>, // None if on Master
    pub is_instrument: bool,
}

/// Thread-safe registry that holds instantiated VST2, VST3, and CLAP plugins
/// and provides safe audio processing without allocating or blocking.
#[derive(Clone, Default)]
pub struct ExternalPluginManager {
    slots: Arc<Mutex<HashMap<u64, HostedPluginSlot>>>,
    next_id: Arc<Mutex<u64>>,
}

impl ExternalPluginManager {
    pub fn new() -> Self {
        Self {
            slots: Arc::new(Mutex::new(HashMap::new())),
            next_id: Arc::new(Mutex::new(1)),
        }
    }

    /// Load and instantiate an external plugin (VST2, VST3, CLAP, or mock).
    pub fn load_plugin(
        &self,
        descriptor: DiscoveredPlugin,
        track_idx: Option<usize>,
        sample_rate: f64,
    ) -> Result<u64, String> {
        let is_instrument = descriptor.plugin_type.is_generative();
        let mut plugin = load_hosted_plugin(descriptor.clone())?;
        plugin.initialize(sample_rate, 512)?;

        let mut id_lock = self.next_id.lock().map_err(|e| e.to_string())?;
        let id = *id_lock;
        *id_lock += 1;

        let slot = HostedPluginSlot {
            slot_id: id,
            descriptor,
            instance: Arc::new(Mutex::new(plugin)),
            track_idx,
            is_instrument,
        };

        let mut slots = self.slots.lock().map_err(|e| e.to_string())?;
        slots.insert(id, slot);
        Ok(id)
    }

    /// Unload and release resources of a plugin.
    pub fn unload_plugin(&self, slot_id: u64) -> bool {
        if let Ok(mut slots) = self.slots.lock() {
            slots.remove(&slot_id).is_some()
        } else {
            false
        }
    }

    /// Process audio through an effect plugin slot.
    pub fn process_effect(
        &self,
        slot_id: u64,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
    ) -> Result<(), String> {
        if let Ok(slots) = self.slots.try_lock() {
            if let Some(slot) = slots.get(&slot_id) {
                if let Ok(mut inst) = slot.instance.try_lock() {
                    return inst.process(inputs, outputs, &[]);
                }
            }
        }
        Ok(())
    }

    /// Process audio & MIDI through an instrument plugin slot.
    pub fn process_instrument(
        &self,
        slot_id: u64,
        outputs: &mut [&mut [f32]],
        midi_events: &[HostedMidiEvent],
    ) -> Result<(), String> {
        if let Ok(slots) = self.slots.try_lock() {
            if let Some(slot) = slots.get(&slot_id) {
                if let Ok(mut inst) = slot.instance.try_lock() {
                    return inst.process(&[], outputs, midi_events);
                }
            }
        }
        Ok(())
    }

    /// Query parameters of a loaded plugin.
    pub fn get_parameters(&self, slot_id: u64) -> Vec<PluginParameter> {
        if let Ok(slots) = self.slots.lock() {
            if let Some(slot) = slots.get(&slot_id) {
                if let Ok(inst) = slot.instance.lock() {
                    return inst.parameters();
                }
            }
        }
        Vec::new()
    }

    /// Set a parameter on a loaded plugin.
    pub fn set_parameter(&self, slot_id: u64, param_id: u32, value: f32) -> Result<(), String> {
        if let Ok(slots) = self.slots.lock() {
            if let Some(slot) = slots.get(&slot_id) {
                if let Ok(mut inst) = slot.instance.lock() {
                    return inst.set_parameter(param_id, value);
                }
            }
        }
        Err("Plugin slot not found or busy".to_string())
    }

    /// Save state of a loaded plugin.
    pub fn get_state(&self, slot_id: u64) -> Result<Vec<u8>, String> {
        if let Ok(slots) = self.slots.lock() {
            if let Some(slot) = slots.get(&slot_id) {
                if let Ok(inst) = slot.instance.lock() {
                    return inst.get_state();
                }
            }
        }
        Err("Plugin slot not found".to_string())
    }

    /// Restore state of a loaded plugin.
    pub fn set_state(&self, slot_id: u64, state: &[u8]) -> Result<(), String> {
        if let Ok(slots) = self.slots.lock() {
            if let Some(slot) = slots.get(&slot_id) {
                if let Ok(mut inst) = slot.instance.lock() {
                    return inst.set_state(state);
                }
            }
        }
        Err("Plugin slot not found".to_string())
    }

    /// List all loaded slots.
    pub fn list_slots(&self) -> Vec<(u64, DiscoveredPlugin, Option<usize>, bool)> {
        if let Ok(slots) = self.slots.lock() {
            slots
                .values()
                .map(|s| (s.slot_id, s.descriptor.clone(), s.track_idx, s.is_instrument))
                .collect()
        } else {
            Vec::new()
        }
    }
}
