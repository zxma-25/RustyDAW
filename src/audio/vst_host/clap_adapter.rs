use super::adapter::{HostedMidiEvent, HostedPluginInstance, PluginParameter};
use super::scanner::{DiscoveredPlugin, PluginFormat};
use clack_host::prelude::*;
use clack_host::process::{
    PluginAudioConfiguration, StartedPluginAudioProcessor,
};
use clack_host::plugin::PluginInstance;
use clap_sys::process::{clap_process, CLAP_PROCESS_CONTINUE, CLAP_PROCESS_SLEEP};
use clap_sys::audio_buffer::clap_audio_buffer;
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
        })
    }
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
        _midi_events: &[HostedMidiEvent],
    ) -> Result<(), String> {
        let _ = self.audio_processor.as_mut().ok_or("Plugin not initialized")?;

        let num_out = outputs.len();
        let frames = if num_out > 0 { outputs[0].len() } else { 0 };

        if frames == 0 {
            return Ok(());
        }

        let in_channels = inputs.len().max(1);
        let out_channels = num_out.max(1);

        let mut input_ptrs: Vec<*const f32> = Vec::with_capacity(in_channels);
        let mut output_ptrs: Vec<*mut f32> = Vec::with_capacity(out_channels);

        for ch in 0..in_channels {
            if ch < inputs.len() {
                input_ptrs.push(inputs[ch].as_ptr());
            } else if !inputs.is_empty() {
                input_ptrs.push(inputs[0].as_ptr());
            } else {
                input_ptrs.push(std::ptr::null());
            }
        }

        for ch in 0..out_channels {
            if ch < outputs.len() {
                output_ptrs.push(outputs[ch].as_mut_ptr());
            } else if !outputs.is_empty() {
                output_ptrs.push(outputs[0].as_mut_ptr());
            } else {
                output_ptrs.push(std::ptr::null_mut());
            }
        }

        let plugin = self.instance.as_ref().ok_or("Plugin instance missing")?;
        let raw_plugin = plugin.raw_instance();

        let process_fn = (*raw_plugin).process;
        if process_fn.is_none() {
            return Err("Plugin has no process function".to_string());
        }

        let process = process_fn.unwrap();

        let mut audio_in = clap_audio_buffer {
            data32: input_ptrs.as_mut_ptr() as *mut *mut f32,
            data64: std::ptr::null_mut(),
            channel_count: in_channels as u32,
            latency: 0,
            constant_mask: 0,
        };

        let mut audio_out = clap_audio_buffer {
            data32: output_ptrs.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: out_channels as u32,
            latency: 0,
            constant_mask: 0,
        };

        let process_context = clap_process {
            steady_time: 0,
            frames_count: frames as u32,
            transport: std::ptr::null(),
            audio_inputs: &mut audio_in as *mut _,
            audio_outputs: &mut audio_out as *mut _,
            audio_inputs_count: in_channels as u32,
            audio_outputs_count: out_channels as u32,
            in_events: std::ptr::null(),
            out_events: std::ptr::null(),
        };

        let status = unsafe { process(raw_plugin, &process_context) };

        if status != CLAP_PROCESS_CONTINUE && status != CLAP_PROCESS_SLEEP {
            return Err(format!("CLAP process returned error status: {}", status));
        }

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