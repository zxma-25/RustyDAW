use super::adapter::{HostedMidiEvent, HostedPluginInstance, PluginParameter};
use super::scanner::{DiscoveredPlugin, PluginFormat};
use clack_host::prelude::*;
use clack_host::process::{
    PluginAudioConfiguration, StartedPluginAudioProcessor,
};
use clack_host::entry::PluginEntry;
use clack_host::plugin::PluginInstance;
use clap_sys::events::{
    clap_event_header, clap_event_midi, clap_input_events, CLAP_CORE_EVENT_SPACE_ID,
    CLAP_EVENT_MIDI,
};
use clap_sys::process::{clap_process, CLAP_PROCESS_CONTINUE, CLAP_PROCESS_SLEEP};
use clap_sys::audio_buffer::clap_audio_buffer;
use std::ffi::c_void;
use std::sync::{Arc, Mutex};

struct ClackShared {
    parameter_changes: Arc<Mutex<Vec<(u32, f32)>>>,
}

impl<'a> SharedHandler<'a> for ClackShared {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {}
}

struct ClackMain;

impl<'a> MainThreadHandler<'a> for ClackMain {}

struct ClackAudio;

impl<'a> AudioProcessorHandler<'a> for ClackAudio {}

struct ClackHostHandler;

impl HostHandlers for ClackHostHandler {
    type Shared<'a> = ClackShared;
    type MainThread<'a> = ClackMain;
    type AudioProcessor<'a> = ClackAudio;
}

pub struct ClapHostedPlugin {
    descriptor: DiscoveredPlugin,
    instance: Option<PluginInstance<ClackHostHandler>>,
    audio_processor: Option<StartedPluginAudioProcessor<ClackHostHandler>>,
    sample_rate: f64,
    block_size: usize,
    parameters: Vec<PluginParameter>,
    parameter_changes: Arc<Mutex<Vec<(u32, f32)>>>,
    steady_time: u64,
    _entry: PluginEntry,
}

unsafe impl Send for ClapHostedPlugin {}

impl ClapHostedPlugin {
    pub fn load(descriptor: DiscoveredPlugin) -> Result<Self, String> {
        let entry = unsafe {
            PluginEntry::load(&descriptor.path)
                .map_err(|e| format!("Failed to load CLAP library at {:?}: {:?}", descriptor.path, e))?
        };

        let host_info = HostInfo::new("Oxide", "zxma-25", "https://github.com/zxma-25/RustyDAW", "0.1.0")
            .map_err(|e| format!("Failed to create HostInfo: {:?}", e))?;

        let factory = entry
            .get_plugin_factory()
            .ok_or_else(|| "CLAP plugin factory not found".to_string())?;

        let plugin_desc = factory
            .plugin_descriptors()
            .next()
            .ok_or_else(|| "No plugins found in CLAP bundle".to_string())?;

        let plugin_id = plugin_desc.id().ok_or_else(|| "Missing CLAP plugin ID".to_string())?;

        let parameter_changes = Arc::new(Mutex::new(Vec::new()));
        let shared = ClackShared {
            parameter_changes: parameter_changes.clone(),
        };

        let instance = PluginInstance::<ClackHostHandler>::new(
            |_| shared,
            |_| ClackMain,
            &entry,
            plugin_id,
            &host_info,
        ).map_err(|e| format!("Failed to create CLAP plugin instance: {:?}", e))?;

        Ok(Self {
            descriptor,
            instance: Some(instance),
            audio_processor: None,
            sample_rate: 44100.0,
            block_size: 512,
            parameters: Vec::new(),
            parameter_changes,
            steady_time: 0,
            _entry: entry,
        })
    }
}

unsafe extern "C" fn midi_event_count(events: *const clap_input_events) -> u32 {
    let Some(events) = (unsafe { events.as_ref() }) else {
        return 0;
    };
    let midi_events = unsafe { &*(events.ctx as *const Vec<clap_event_midi>) };
    midi_events.len() as u32
}

unsafe extern "C" fn midi_event_at(
    events: *const clap_input_events,
    index: u32,
) -> *const clap_event_header {
    let Some(events) = (unsafe { events.as_ref() }) else {
        return std::ptr::null();
    };
    let midi_events = unsafe { &*(events.ctx as *const Vec<clap_event_midi>) };
    midi_events
        .get(index as usize)
        .map_or(std::ptr::null(), |event| &event.header)
}

impl HostedPluginInstance for ClapHostedPlugin {
    fn format(&self) -> PluginFormat {
        PluginFormat::Clap
    }

    fn descriptor(&self) -> &DiscoveredPlugin {
        &self.descriptor
    }

    fn initialize(&mut self, sample_rate: f64, max_block_size: usize) -> Result<(), String> {
        self.sample_rate = sample_rate;
        self.block_size = max_block_size;

        if let Some(mut instance) = self.instance.take() {
            let audio_config = PluginAudioConfiguration {
                sample_rate: sample_rate as f64,
                min_frames_count: 1,
                max_frames_count: max_block_size as u32,
            };

            let stopped_processor = instance.activate(|_, _| ClackAudio, audio_config)
                .map_err(|e| format!("Failed to activate CLAP plugin: {:?}", e))?;

            let started_processor = stopped_processor.start_processing()
                .map_err(|e| format!("Failed to start CLAP plugin processing: {:?}", e))?;

            self.audio_processor = Some(started_processor);
        }

        Ok(())
    }

    fn process(
        &mut self,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
        midi_events: &[HostedMidiEvent],
    ) -> Result<(), String> {
        let processor = self
            .audio_processor
            .as_mut()
            .ok_or("CLAP plugin is not initialized")?;

        let num_out = outputs.len();
        let frames = if num_out > 0 { outputs[0].len() } else { 0 };

        if frames == 0 {
            return Ok(());
        }

        let mut input_ptrs: Vec<*mut f32> = inputs
            .iter()
            .map(|channel| channel.as_ptr() as *mut f32)
            .collect();
        let mut output_ptrs: Vec<*mut f32> =
            outputs.iter_mut().map(|channel| channel.as_mut_ptr()).collect();
        let input_channels = input_ptrs.len();
        let output_channels = output_ptrs.len();
        let mut audio_in = clap_audio_buffer {
            data32: input_ptrs.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: input_channels as u32,
            latency: 0,
            constant_mask: 0,
        };

        let mut audio_out = clap_audio_buffer {
            data32: output_ptrs.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: output_channels as u32,
            latency: 0,
            constant_mask: 0,
        };

        let midi_buffer: Vec<_> = midi_events
            .iter()
            .map(|event| clap_event_midi {
                header: clap_event_header {
                    size: std::mem::size_of::<clap_event_midi>() as u32,
                    time: event.delta_frames.min(frames.saturating_sub(1)) as u32,
                    space_id: CLAP_CORE_EVENT_SPACE_ID,
                    type_: CLAP_EVENT_MIDI,
                    flags: 0,
                },
                port_index: 0,
                data: [event.status, event.data1, event.data2],
            })
            .collect();
        let input_events = clap_input_events {
            ctx: (&midi_buffer as *const Vec<clap_event_midi>).cast_mut().cast::<c_void>(),
            size: Some(midi_event_count),
            get: Some(midi_event_at),
        };
        let plugin = processor.plugin_handle();
        let raw_plugin = plugin.as_raw();
        let process = raw_plugin
            .process
            .ok_or_else(|| "CLAP plugin has no process function".to_string())?;
        let process_context = clap_process {
            steady_time: self.steady_time.min(i64::MAX as u64) as i64,
            frames_count: frames as u32,
            transport: std::ptr::null(),
            audio_inputs: if input_channels > 0 {
                &mut audio_in as *mut _
            } else {
                std::ptr::null()
            },
            audio_outputs: &mut audio_out as *mut _,
            audio_inputs_count: u32::from(input_channels > 0),
            audio_outputs_count: u32::from(output_channels > 0),
            in_events: &input_events,
            out_events: std::ptr::null(),
        };

        let status = unsafe { process(raw_plugin, &process_context) };

        if status != CLAP_PROCESS_CONTINUE && status != CLAP_PROCESS_SLEEP {
            return Err(format!("CLAP process returned error status: {}", status));
        }

        self.steady_time = self.steady_time.saturating_add(frames as u64);
        if let Ok(mut changes) = self.parameter_changes.lock() {
            changes.clear();
        }

        Ok(())
    }

    fn parameters(&self) -> Vec<PluginParameter> {
        self.parameters.clone()
    }

    fn set_parameter(&mut self, _param_id: u32, _value: f32) -> Result<(), String> {
        Err("Parameter setting not fully implemented for CLAP".to_string())
    }

    fn get_parameter(&self, param_id: u32) -> Option<f32> {
        self.parameters.iter().find(|p| p.id == param_id).map(|p| p.value)
    }

    fn get_state(&self) -> Result<Vec<u8>, String> {
        Ok(Vec::new())
    }

    fn set_state(&mut self, _state: &[u8]) -> Result<(), String> {
        Err("State loading not fully implemented for CLAP".to_string())
    }
}