use super::adapter::{HostedMidiEvent, HostedPluginInstance, PluginParameter};
use super::scanner::{DiscoveredPlugin, PluginFormat};
use std::sync::{Arc, Mutex};
use vst3_host::audio::{AudioBusBuffer, BusAudioBuffers};
use vst3_host::host::Vst3Host;
use vst3_host::midi::{MidiChannel, MidiEvent};
use vst3_host::plugin::Plugin as Vst3Plugin;

fn copy_primary_output_bus_to_channels(buses: &[AudioBusBuffer], outputs: &mut [&mut [f32]]) {
    let Some(bus) = buses.iter().find(|bus| bus.active) else {
        return;
    };
    let Some(left) = bus.channels.first() else {
        return;
    };

    let copy_len = outputs[0].len().min(left.len());
    outputs[0][..copy_len].copy_from_slice(&left[..copy_len]);
    if outputs.len() > 1 {
        let right = bus.channels.get(1).unwrap_or(left);
        let copy_len = outputs[1].len().min(right.len());
        outputs[1][..copy_len].copy_from_slice(&right[..copy_len]);
    }
}

/// VST3 hosted plugin instance using `vst3-host`.
pub struct Vst3HostedPlugin {
    descriptor: DiscoveredPlugin,
    instance: Arc<Mutex<Vst3Plugin>>,
    block_size: usize,
    audio_buffers: Option<BusAudioBuffers>,
}

impl Vst3HostedPlugin {
    pub fn load(
        descriptor: DiscoveredPlugin,
        sample_rate: f64,
        block_size: usize,
    ) -> Result<Self, String> {
        let mut host = Vst3Host::builder()
            .sample_rate(sample_rate)
            .block_size(block_size)
            .build()
            .map_err(|e| format!("Failed to create Vst3Host: {:?}", e))?;

        let instance = host
            .load_plugin(&descriptor.path)
            .map_err(|e| format!("Failed to load VST3 plugin at {:?}: {:?}", descriptor.path, e))?;

        Ok(Self {
            descriptor,
            instance: Arc::new(Mutex::new(instance)),
            block_size,
            audio_buffers: None,
        })
    }
}

impl HostedPluginInstance for Vst3HostedPlugin {
    fn vst3_plugin_handle(&self) -> Option<Arc<Mutex<Vst3Plugin>>> {
        Some(Arc::clone(&self.instance))
    }

    fn service_ui(&mut self) -> Result<(), String> {
        self.instance
            .lock()
            .map_err(|error| error.to_string())?
            .service_run_loop();
        Ok(())
    }

    fn format(&self) -> PluginFormat {
        PluginFormat::Vst3
    }

    fn descriptor(&self) -> &DiscoveredPlugin {
        &self.descriptor
    }

    fn initialize(&mut self, _sample_rate: f64, max_block_size: usize) -> Result<(), String> {
        self.block_size = max_block_size;
        let mut instance = self.instance
            .lock()
            .map_err(|error| error.to_string())?;
        instance.start_processing()
            .map_err(|e| format!("Failed to start VST3 processing: {:?}", e))?;
        self.audio_buffers = Some(
            instance
                .create_bus_audio_buffers(max_block_size)
                .map_err(|e| format!("Failed to create VST3 audio buffers: {e}"))?,
        );
        Ok(())
    }

    fn process(
        &mut self,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
        midi_events: &[HostedMidiEvent],
    ) -> Result<(), String> {
        outputs.iter_mut().for_each(|output| output.fill(0.0));
        let frames = outputs.first().map_or(0, |output| output.len());
        if frames == 0 {
            return Ok(());
        }
        if frames > self.block_size {
            return Err(format!(
                "VST3 block size {frames} exceeds configured maximum {}",
                self.block_size
            ));
        }

        let mut instance = self
            .instance
            .lock()
            .map_err(|error| error.to_string())?;
        for ev in midi_events {
            let midi_event = match ev.status & 0xf0 {
                0x90 if ev.data2 > 0 => Some(MidiEvent::NoteOn {
                    channel: MidiChannel::Ch1,
                    note: ev.data1,
                    velocity: ev.data2,
                }),
                0x80 | 0x90 => Some(MidiEvent::NoteOff {
                    channel: MidiChannel::Ch1,
                    note: ev.data1,
                    velocity: ev.data2,
                }),
                _ => None,
            };
            if let Some(midi_event) = midi_event {
                instance
                    .send_midi_event_at(midi_event, ev.delta_frames as i32)
                    .map_err(|error| format!("Failed to send VST3 MIDI event: {error}"))?;
            }
        }

        let audio_buffers = self
            .audio_buffers
            .as_mut()
            .ok_or_else(|| "VST3 audio buffers were not initialized".to_string())?;
        audio_buffers.block_size = frames;

        let mut input_channel = 0;
        for bus in &mut audio_buffers.inputs {
            for channel in &mut bus.channels {
                channel.resize(frames, 0.0);
                channel.fill(0.0);
                if bus.active {
                    if let Some(input) = inputs.get(input_channel) {
                        let copy_len = input.len().min(frames);
                        channel[..copy_len].copy_from_slice(&input[..copy_len]);
                    }
                    input_channel += 1;
                }
            }
        }

        for bus in &mut audio_buffers.outputs {
            for channel in &mut bus.channels {
                channel.resize(frames, 0.0);
                channel.fill(0.0);
            }
        }

        instance
            .process_bus_audio(audio_buffers)
            .map_err(|e| format!("Failed to process VST3 audio: {:?}", e))?;

        copy_primary_output_bus_to_channels(&audio_buffers.outputs, outputs);

        Ok(())
    }

    fn parameters(&self) -> Vec<PluginParameter> {
        if let Ok(instance) = self.instance.lock()
            && let Ok(params) = instance.get_parameters()
        {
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
            .lock()
            .map_err(|error| error.to_string())?
            .set_parameter(param_id, value as f64)
            .map_err(|e| format!("Failed to set VST3 parameter: {:?}", e))
    }

    fn get_parameter(&self, param_id: u32) -> Option<f32> {
        self.instance
            .lock()
            .ok()
            .and_then(|instance| instance.get_parameter(param_id).ok())
            .map(|value| value as f32)
    }

    fn get_state(&self) -> Result<Vec<u8>, String> {
        self.instance
            .lock()
            .map_err(|error| error.to_string())?
            .save_state()
            .map_err(|e| format!("VST3 save_state failed: {:?}", e))
    }

    fn set_state(&mut self, state: &[u8]) -> Result<(), String> {
        self.instance
            .lock()
            .map_err(|error| error.to_string())?
            .load_state(state)
            .map_err(|e| format!("VST3 load_state failed: {:?}", e))
    }
}

#[cfg(test)]
mod tests {
    use super::copy_primary_output_bus_to_channels;
    use vst3_host::audio::AudioBusBuffer;

    #[test]
    fn stereo_output_uses_first_active_bus_and_ignores_auxiliary_buses() {
        let buses = [
            AudioBusBuffer::new(2, 2, false),
            AudioBusBuffer {
                active: true,
                channels: vec![vec![0.1, 0.2], vec![0.3, 0.4]],
            },
            AudioBusBuffer {
                active: true,
                channels: vec![vec![0.9, 0.9], vec![0.9, 0.9]],
            },
        ];
        let mut left = [0.0; 2];
        let mut right = [0.0; 2];
        let mut outputs: [&mut [f32]; 2] = [&mut left, &mut right];

        copy_primary_output_bus_to_channels(&buses, &mut outputs);

        assert_eq!(left, [0.1, 0.2]);
        assert_eq!(right, [0.3, 0.4]);
    }

    #[test]
    fn mono_output_bus_is_copied_to_both_stereo_channels() {
        let buses = [AudioBusBuffer {
            active: true,
            channels: vec![vec![0.2, 0.4]],
        }];
        let mut left = [0.0; 2];
        let mut right = [0.0; 2];
        let mut outputs: [&mut [f32]; 2] = [&mut left, &mut right];

        copy_primary_output_bus_to_channels(&buses, &mut outputs);

        assert_eq!(left, [0.2, 0.4]);
        assert_eq!(right, [0.2, 0.4]);
    }
}
