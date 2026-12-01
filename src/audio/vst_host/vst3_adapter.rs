use super::adapter::{HostedMidiEvent, HostedPluginInstance, PluginParameter};
use super::scanner::{DiscoveredPlugin, PluginFormat};
use vst3_host::audio::AudioBuffers;
use vst3_host::host::Vst3Host;
use vst3_host::plugin::Plugin as Vst3Plugin;

/// VST3 hosted plugin instance using `vst3-host`.
pub struct Vst3HostedPlugin {
    descriptor: DiscoveredPlugin,
    instance: Vst3Plugin,
    sample_rate: f64,
    block_size: usize,
}

impl Vst3HostedPlugin {
    pub fn load(descriptor: DiscoveredPlugin) -> Result<Self, String> {
        let mut host = Vst3Host::builder()
            .sample_rate(44100.0)
            .block_size(512)
            .build()
            .map_err(|e| format!("Failed to create Vst3Host: {:?}", e))?;

        let instance = host
            .load_plugin(&descriptor.path)
            .map_err(|e| format!("Failed to load VST3 plugin at {:?}: {:?}", descriptor.path, e))?;

        Ok(Self {
            descriptor,
            instance,
            sample_rate: 44100.0,
            block_size: 512,
        })
    }
}

impl HostedPluginInstance for Vst3HostedPlugin {
    fn format(&self) -> PluginFormat {
        PluginFormat::Vst3
    }

    fn descriptor(&self) -> &DiscoveredPlugin {
        &self.descriptor
    }

    fn initialize(&mut self, sample_rate: f64, max_block_size: usize) -> Result<(), String> {
        self.sample_rate = sample_rate;
        self.block_size = max_block_size;
        let _ = self.instance.start_processing();
        Ok(())
    }

    fn process(
        &mut self,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
        midi_events: &[HostedMidiEvent],
    ) -> Result<(), String> {
        for ev in midi_events {
            if ev.status == 0x90 {
                let _ = self.instance.send_midi_note(ev.data1, ev.data2, vst3_host::midi::MidiChannel::Ch1);
            } else if ev.status == 0x80 {
                let _ = self.instance.send_midi_note(ev.data1, 0, vst3_host::midi::MidiChannel::Ch1);
            }
        }

        let num_out = outputs.len();
        let frames = if num_out > 0 { outputs[0].len() } else { 0 };

        if frames == 0 {
            return Ok(());
        }

        let in_channels = inputs.len().max(2);
        let out_channels = num_out.max(2);
        let mut audio_buffers = AudioBuffers::new(in_channels, out_channels, frames, self.sample_rate);

        for (ch, inp) in inputs.iter().enumerate() {
            if ch < audio_buffers.inputs.len() {
                let copy_len = inp.len().min(frames);
                audio_buffers.inputs[ch][..copy_len].copy_from_slice(&inp[..copy_len]);
            }
        }

        let _ = self.instance.process_audio(&mut audio_buffers);

        for ch in 0..num_out {
            if ch < audio_buffers.outputs.len() {
                let copy_len = outputs[ch].len().min(audio_buffers.outputs[ch].len());
                outputs[ch][..copy_len].copy_from_slice(&audio_buffers.outputs[ch][..copy_len]);
            }
        }

        Ok(())
    }

    fn parameters(&self) -> Vec<PluginParameter> {
        if let Ok(params) = self.instance.get_parameters() {
            params
                .into_iter()
                .map(|p| PluginParameter {
                    id: p.id,
                    name: p.name.clone(),
                    value: p.value as f32,
                    min: p.min as f32,
                    max: p.max as f32,
                    default_value: p.default as f32,
                    label: p.unit.clone(),
                })
                .collect()
        } else {
            Vec::new()
        }
    }

    fn set_parameter(&mut self, param_id: u32, value: f32) -> Result<(), String> {
        self.instance
            .set_parameter(param_id, value as f64)
            .map_err(|e| format!("Failed to set VST3 parameter: {:?}", e))
    }

    fn get_parameter(&self, param_id: u32) -> Option<f32> {
        self.instance.get_parameter(param_id).ok().map(|v| v as f32)
    }

    fn get_state(&self) -> Result<Vec<u8>, String> {
        self.instance.save_state().map_err(|e| format!("VST3 save_state failed: {:?}", e))
    }

    fn set_state(&mut self, state: &[u8]) -> Result<(), String> {
        self.instance.load_state(state).map_err(|e| format!("VST3 load_state failed: {:?}", e))
    }
}
