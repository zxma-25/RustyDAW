use super::{
    DiscoveredPlugin, HostedMidiEvent, HostedPluginInstance, PluginParameter, load_hosted_plugin,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub const EXTERNAL_PLUGIN_BLOCK_SIZE: usize = 1024;

/// Descriptor of an active external plugin slot.
#[derive(Clone)]
pub struct HostedPluginSlot {
    pub slot_id: u64,
    pub descriptor: DiscoveredPlugin,
    pub instance: Arc<Mutex<Box<dyn HostedPluginInstance>>>,
    pub track_idx: Option<usize>, // None if on Master
    pub is_instrument: bool,
    pub is_effect: bool,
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
        let mut plugin = load_hosted_plugin(
            descriptor.clone(),
            sample_rate,
            EXTERNAL_PLUGIN_BLOCK_SIZE,
        )?;
        plugin.initialize(sample_rate, EXTERNAL_PLUGIN_BLOCK_SIZE)?;
        let is_effect = descriptor.plugin_type.is_effect();

        let mut id_lock = self.next_id.lock().map_err(|e| e.to_string())?;
        let id = *id_lock;
        *id_lock += 1;

        let slot = HostedPluginSlot {
            slot_id: id,
            descriptor,
            instance: Arc::new(Mutex::new(plugin)),
            track_idx,
            is_instrument,
            is_effect,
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

    pub fn set_track(&self, slot_id: u64, track_idx: Option<usize>) -> Result<(), String> {
        let mut slots = self.slots.lock().map_err(|error| error.to_string())?;
        let slot = slots
            .get_mut(&slot_id)
            .ok_or_else(|| format!("Plugin slot {slot_id} not found"))?;
        slot.track_idx = track_idx;
        if track_idx.is_some() {
            slot.is_instrument = false;
        }
        Ok(())
    }

    pub fn list_effect_slots(&self) -> Vec<(u64, DiscoveredPlugin, Option<usize>)> {
        self.slots
            .lock()
            .map(|slots| {
                let mut effect_slots: Vec<_> = slots
                    .values()
                    .filter(|slot| slot.is_effect && !slot.is_instrument)
                    .map(|slot| (slot.slot_id, slot.descriptor.clone(), slot.track_idx))
                    .collect();
                effect_slots.sort_by_key(|(slot_id, _, _)| *slot_id);
                effect_slots
            })
            .unwrap_or_default()
    }

    pub fn try_update_audio_routes(
        &self,
        instruments: &mut Vec<(u64, Option<usize>)>,
        effects: &mut Vec<(u64, Option<usize>)>,
    ) -> bool {
        let Ok(slots) = self.slots.try_lock() else {
            return false;
        };

        instruments.clear();
        effects.clear();
        for slot in slots.values() {
            if slot.is_instrument {
                instruments.push((slot.slot_id, slot.track_idx));
            }
            if slot.is_effect && !slot.is_instrument {
                effects.push((slot.slot_id, slot.track_idx));
            }
        }
        instruments.sort_unstable_by_key(|(slot_id, _)| *slot_id);
        effects.sort_unstable_by_key(|(slot_id, _)| *slot_id);
        true
    }

    pub fn clone_for_offline_render(
        &self,
        slot_ids: &[u64],
        sample_rate: f64,
    ) -> Result<Self, String> {
        let mut snapshots = Vec::with_capacity(slot_ids.len());
        {
            let slots = self.slots.lock().map_err(|error| error.to_string())?;
            for slot_id in slot_ids {
                let slot = slots
                    .get(slot_id)
                    .ok_or_else(|| format!("External plugin slot {slot_id} is not loaded."))?;
                if !slot.is_instrument {
                    return Err(format!(
                        "External plugin slot {slot_id} is assigned as an effect, not an instrument."
                    ));
                }
                let instance = slot.instance.lock().map_err(|error| error.to_string())?;
                let state = if instance.format() == super::scanner::PluginFormat::Clap {
                    None
                } else {
                    Some(instance.get_state()?)
                };
                snapshots.push((slot.clone(), state, instance.parameters()));
            }
        }

        let offline_manager = Self::new();
        let mut next_id = 1;
        for (slot, state, parameters) in snapshots {
            let mut instance = load_hosted_plugin(
                slot.descriptor.clone(),
                sample_rate,
                EXTERNAL_PLUGIN_BLOCK_SIZE,
            )?;
            instance.initialize(sample_rate, EXTERNAL_PLUGIN_BLOCK_SIZE)?;
            if let Some(state) = state {
                instance.set_state(&state)?;
            } else {
                for parameter in parameters {
                    instance.set_parameter(parameter.id, parameter.value)?;
                }
            }
            next_id = next_id.max(slot.slot_id.saturating_add(1));
            offline_manager
                .slots
                .lock()
                .map_err(|error| error.to_string())?
                .insert(
                    slot.slot_id,
                    HostedPluginSlot {
                        instance: Arc::new(Mutex::new(instance)),
                        ..slot
                    },
                );
        }
        *offline_manager
            .next_id
            .lock()
            .map_err(|error| error.to_string())? = next_id;
        Ok(offline_manager)
    }

    pub fn vst3_plugin_handle(
        &self,
        slot_id: u64,
    ) -> Result<Arc<Mutex<vst3_host::plugin::Plugin>>, String> {
        let slots = self.slots.lock().map_err(|error| error.to_string())?;
        let slot = slots
            .get(&slot_id)
            .ok_or_else(|| format!("Plugin slot {slot_id} not found"))?;
        let instance = slot.instance.lock().map_err(|error| error.to_string())?;
        instance
            .vst3_plugin_handle()
            .ok_or_else(|| format!("Plugin slot {slot_id} is not a VST3 plugin"))
    }

    pub fn service_plugin_ui(&self, slot_id: u64) -> Result<(), String> {
        let slots = match self.slots.try_lock() {
            Ok(slots) => slots,
            Err(std::sync::TryLockError::WouldBlock) => return Ok(()),
            Err(std::sync::TryLockError::Poisoned(error)) => {
                return Err(error.to_string());
            }
        };
        let slot = slots
            .get(&slot_id)
            .ok_or_else(|| format!("Plugin slot {slot_id} not found"))?;
        let mut instance = match slot.instance.try_lock() {
            Ok(instance) => instance,
            Err(std::sync::TryLockError::WouldBlock) => return Ok(()),
            Err(std::sync::TryLockError::Poisoned(error)) => {
                return Err(error.to_string());
            }
        };
        instance.service_ui()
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

    /// Return the loaded plugin's display name for `slot_id`, if present.
    pub fn slot_name(&self, slot_id: u64) -> Option<String> {
        self.slots
            .lock()
            .ok()
            .and_then(|slots| slots.get(&slot_id).map(|slot| slot.descriptor.name.clone()))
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
