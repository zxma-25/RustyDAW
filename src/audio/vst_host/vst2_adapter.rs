#![allow(deprecated)]
use std::sync::{Arc, Mutex};
use std::path::PathBuf;
use super::adapter::{HostedMidiEvent, HostedPluginInstance, PluginParameter};
use super::scanner::{DiscoveredPlugin, PluginFormat};
use vst::host::{Host, PluginLoader, PluginInstance};
use vst::plugin::Plugin;
use vst::plugin::PluginParameters;

struct SimpleVst2Host;

impl Host for SimpleVst2Host {
    fn automate(&self, _index: i32, _value: f32) {}

    fn get_plugin_id(&self) -> i32 {
        0
    }
}

/// VST2 hosted plugin instance using `vst` crate (`vst-rs`).
pub struct Vst2HostedPlugin {
    descriptor: DiscoveredPlugin,
    instance: PluginInstance,
    params: Arc<dyn PluginParameters>,
    sample_rate: f64,
    block_size: usize,
}

// Safety: `PluginInstance` communicates with the C VST entry point and is safe to send to audio thread
unsafe impl Send for Vst2HostedPlugin {}

impl Vst2HostedPlugin {
    pub fn load(descriptor: DiscoveredPlugin) -> Result<Self, String> {
        let host = Arc::new(Mutex::new(SimpleVst2Host));
        let library_path = if descriptor
            .path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("vst"))
            && descriptor.path.is_dir()
        {
            let executable_dir = descriptor.path.join("Contents/MacOS");
            let executable = std::fs::read_dir(&executable_dir)
                .map_err(|error| {
                    format!(
                        "Failed to read VST2 bundle at {:?}: {error}",
                        descriptor.path
                    )
                })?
                .flatten()
                .map(|entry| entry.path())
                .find(|path| path.is_file())
                .ok_or_else(|| {
                    format!(
                        "No VST2 binary found in bundle at {:?}",
                        descriptor.path
                    )
                })?;
            executable
        } else {
            PathBuf::from(&descriptor.path)
        };

        let mut loader = PluginLoader::load(&library_path, host)
            .map_err(|e| format!("Failed to load VST2 plugin at {:?}: {:?}", descriptor.path, e))?;

        let mut instance = loader
            .instance()
            .map_err(|e| format!("Failed to instantiate VST2 plugin: {:?}", e))?;

        instance.init();

        let params = instance.get_parameter_object();

        Ok(Self {
            descriptor,
            instance,
            params,
            sample_rate: 44100.0,
            block_size: 512,
        })
    }
}

impl HostedPluginInstance for Vst2HostedPlugin {
    fn format(&self) -> PluginFormat {
        PluginFormat::Vst2
    }

    fn descriptor(&self) -> &DiscoveredPlugin {
        &self.descriptor
    }

    fn initialize(&mut self, sample_rate: f64, max_block_size: usize) -> Result<(), String> {
        self.sample_rate = sample_rate;
        self.block_size = max_block_size;
        self.instance.set_sample_rate(sample_rate as f32);
        self.instance.set_block_size(max_block_size as i64);
        self.instance.resume();
        Ok(())
    }

    fn process(
        &mut self,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
        midi_events: &[HostedMidiEvent],
    ) -> Result<(), String> {
        if !midi_events.is_empty() {
            let mut native_events: [Option<vst::api::MidiEvent>; 2] =
                std::array::from_fn(|index| {
                    midi_events.get(index).map(|event| vst::api::MidiEvent {
                        event_type: vst::api::EventType::Midi,
                        byte_size: std::mem::size_of::<vst::api::MidiEvent>() as i32,
                        delta_frames: event.delta_frames as i32,
                        flags: 0,
                        note_length: 0,
                        note_offset: 0,
                        midi_data: [event.status, event.data1, event.data2],
                        _midi_reserved: 0,
                        detune: 0,
                        note_off_velocity: 0,
                        _reserved1: 0,
                        _reserved2: 0,
                    })
                });
            let num_events = native_events.iter().filter(|event| event.is_some()).count();
            let mut api_events = vst::api::Events {
                num_events: num_events as i32,
                _reserved: 0,
                events: [std::ptr::null_mut(); 2],
            };
            for (index, event) in native_events.iter_mut().take(num_events).enumerate() {
                if let Some(event) = event {
                    api_events.events[index] =
                        event as *mut vst::api::MidiEvent as *mut vst::api::Event;
                }
            }
            self.instance.process_events(&mut api_events);
        }

        let num_in = inputs.len();
        let num_out = outputs.len();
        let frames = if num_out > 0 { outputs[0].len() } else { 0 };

        if frames > 0 {
            let input_ptrs: Vec<*const f32> = inputs.iter().map(|ch| ch.as_ptr()).collect();
            let mut output_ptrs: Vec<*mut f32> = outputs.iter_mut().map(|ch| ch.as_mut_ptr()).collect();

            unsafe {
                let mut audio_buf = vst::buffer::AudioBuffer::from_raw(
                    num_in,
                    num_out,
                    input_ptrs.as_ptr(),
                    output_ptrs.as_mut_ptr(),
                    frames,
                );
                self.instance.process(&mut audio_buf);
            }
        }

        Ok(())
    }

    fn parameters(&self) -> Vec<PluginParameter> {
        let info = self.instance.get_info();
        let num_params = info.parameters;
        let mut params = Vec::with_capacity(num_params as usize);

        for i in 0..num_params {
            params.push(PluginParameter {
                id: i as u32,
                name: self.params.get_parameter_name(i),
                value: self.params.get_parameter(i),
                min: 0.0,
                max: 1.0,
                default_value: 0.0,
                label: self.params.get_parameter_label(i),
            });
        }
        params
    }

    fn set_parameter(&mut self, param_id: u32, value: f32) -> Result<(), String> {
        self.params.set_parameter(param_id as i32, value);
        Ok(())
    }

    fn get_parameter(&self, param_id: u32) -> Option<f32> {
        Some(self.params.get_parameter(param_id as i32))
    }

    fn get_state(&self) -> Result<Vec<u8>, String> {
        Ok(self.params.get_preset_data())
    }

    fn set_state(&mut self, state: &[u8]) -> Result<(), String> {
        self.params.load_preset_data(state);
        Ok(())
    }
}
