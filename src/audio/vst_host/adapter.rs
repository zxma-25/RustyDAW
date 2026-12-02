use serde::{Deserialize, Serialize};
use super::scanner::{DiscoveredPlugin, PluginFormat};
use std::sync::{Arc, Mutex};

/// A parameter exposed by a hosted plugin.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PluginParameter {
    pub id: u32,
    pub name: String,
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub default_value: f32,
    pub label: String,
}

/// Generic trait representing an instantiated hosted plugin (VST2, VST3, CLAP, or mock).
pub trait HostedPluginInstance: Send + 'static {
    fn vst3_plugin_handle(
        &self,
    ) -> Option<Arc<Mutex<vst3_host::plugin::Plugin>>> {
        None
    }

    fn service_ui(&mut self) -> Result<(), String> {
        Ok(())
    }

    /// Plugin format
    fn format(&self) -> PluginFormat;

    /// Discovered plugin info
    fn descriptor(&self) -> &DiscoveredPlugin;

    /// Reset/initialize DSP state with sample rate and max block size
    fn initialize(&mut self, sample_rate: f64, max_block_size: usize) -> Result<(), String>;

    /// Process in-place or from input buffers to output buffers
    fn process(
        &mut self,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
        midi_events: &[HostedMidiEvent],
    ) -> Result<(), String>;

    /// Query exposed parameters
    fn parameters(&self) -> Vec<PluginParameter>;

    /// Set parameter by id
    fn set_parameter(&mut self, param_id: u32, value: f32) -> Result<(), String>;

    /// Get parameter value by id
    fn get_parameter(&self, param_id: u32) -> Option<f32>;

    /// Serialize state chunk / preset data
    fn get_state(&self) -> Result<Vec<u8>, String>;

    /// Restore state chunk / preset data
    fn set_state(&mut self, state: &[u8]) -> Result<(), String>;
}

/// MIDI event representation for hosted plugins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostedMidiEvent {
    pub delta_frames: usize,
    pub status: u8,
    pub data1: u8,
    pub data2: u8,
}

impl HostedMidiEvent {
    pub fn note_on(delta_frames: usize, note: u8, velocity: u8) -> Self {
        Self {
            delta_frames,
            status: 0x90,
            data1: note,
            data2: velocity,
        }
    }

    pub fn note_off(delta_frames: usize, note: u8) -> Self {
        Self {
            delta_frames,
            status: 0x80,
            data1: note,
            data2: 0,
        }
    }
}

/// Mock plugin instance useful for tests, headless environments, and missing native binary fallbacks.
#[derive(Debug, Clone)]
pub struct MockHostedPlugin {
    pub descriptor: DiscoveredPlugin,
    pub sample_rate: f64,
    pub parameters: Vec<PluginParameter>,
    pub gain: f32,
    pub state_data: Vec<u8>,
}

impl MockHostedPlugin {
    pub fn new(descriptor: DiscoveredPlugin) -> Self {
        let params = vec![
            PluginParameter {
                id: 0,
                name: "Gain".to_string(),
                value: 1.0,
                min: 0.0,
                max: 2.0,
                default_value: 1.0,
                label: "".to_string(),
            },
            PluginParameter {
                id: 1,
                name: "Dry/Wet".to_string(),
                value: 1.0,
                min: 0.0,
                max: 1.0,
                default_value: 1.0,
                label: "%".to_string(),
            },
        ];

        Self {
            descriptor,
            sample_rate: 44100.0,
            parameters: params,
            gain: 1.0,
            state_data: Vec::new(),
        }
    }
}

impl HostedPluginInstance for MockHostedPlugin {
    fn format(&self) -> PluginFormat {
        self.descriptor.format
    }

    fn descriptor(&self) -> &DiscoveredPlugin {
        &self.descriptor
    }

    fn initialize(&mut self, sample_rate: f64, _max_block_size: usize) -> Result<(), String> {
        self.sample_rate = sample_rate;
        Ok(())
    }

    fn process(
        &mut self,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
        _midi_events: &[HostedMidiEvent],
    ) -> Result<(), String> {
        let num_out_channels = outputs.len();
        let num_in_channels = inputs.len();

        for ch in 0..num_out_channels {
            let out_buf = &mut outputs[ch];
            if ch < num_in_channels {
                let in_buf = inputs[ch];
                let count = in_buf.len().min(out_buf.len());
                for i in 0..count {
                    out_buf[i] = in_buf[i] * self.gain;
                }
            } else if num_in_channels > 0 {
                let in_buf = inputs[0];
                let count = in_buf.len().min(out_buf.len());
                for i in 0..count {
                    out_buf[i] = in_buf[i] * self.gain;
                }
            } else {
                for sample in out_buf.iter_mut() {
                    *sample = 0.0;
                }
            }
        }
        Ok(())
    }

    fn parameters(&self) -> Vec<PluginParameter> {
        self.parameters.clone()
    }

    fn set_parameter(&mut self, param_id: u32, value: f32) -> Result<(), String> {
        if let Some(param) = self.parameters.iter_mut().find(|p| p.id == param_id) {
            param.value = value.clamp(param.min, param.max);
            if param_id == 0 {
                self.gain = param.value;
            }
            Ok(())
        } else {
            Err(format!("Unknown parameter {param_id}"))
        }
    }

    fn get_parameter(&self, param_id: u32) -> Option<f32> {
        self.parameters.iter().find(|p| p.id == param_id).map(|p| p.value)
    }

    fn get_state(&self) -> Result<Vec<u8>, String> {
        let serialized = serde_json::to_vec(&self.parameters).map_err(|e| e.to_string())?;
        Ok(serialized)
    }

    fn set_state(&mut self, state: &[u8]) -> Result<(), String> {
        if let Ok(params) = serde_json::from_slice::<Vec<PluginParameter>>(state) {
            for p in params {
                let _ = self.set_parameter(p.id, p.value);
            }
        }
        self.state_data = state.to_vec();
        Ok(())
    }
}
