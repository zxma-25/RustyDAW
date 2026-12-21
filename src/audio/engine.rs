use super::callback::AudioProcessor;
use super::messages::{AudioCommand, AudioTelemetry};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, Stream, StreamConfig, SupportedBufferSize};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::Arc;

pub struct AudioEngineHandle {
    pub _stream: Stream,
    pub _input_stream: Option<Stream>,
    pub cmd_producer: Producer<AudioCommand>,
    pub telemetry_consumer: Consumer<AudioTelemetry>,
    pub disposal_consumer: Consumer<Arc<[f32]>>,
    pub plugin_manager: super::vst_host::ExternalPluginManager,
    pub device_name: String,
    pub sample_rate: u32,
    pub channels: u16,
}

pub struct AudioEngine;

impl AudioEngine {
    pub fn init() -> Result<AudioEngineHandle, Box<dyn std::error::Error>> {
        Self::init_with_devices(None, None, None)
    }

    pub fn available_input_devices() -> Result<Vec<String>, Box<dyn std::error::Error>> {
        let host = cpal::default_host();
        Ok(host
            .input_devices()?
            .filter_map(|device| device.name().ok())
            .collect())
    }

    pub fn available_output_devices() -> Result<Vec<String>, Box<dyn std::error::Error>> {
        let host = cpal::default_host();
        Ok(host
            .output_devices()?
            .filter_map(|device| device.name().ok())
            .collect())
    }

    pub fn init_with_output_device(
        output_name: Option<&str>,
        plugin_manager: Option<super::vst_host::ExternalPluginManager>,
    ) -> Result<AudioEngineHandle, Box<dyn std::error::Error>> {
        Self::init_with_devices(None, output_name, plugin_manager)
    }

    pub fn init_with_devices(
        input_name: Option<&str>,
        output_name: Option<&str>,
        plugin_manager: Option<super::vst_host::ExternalPluginManager>,
    ) -> Result<AudioEngineHandle, Box<dyn std::error::Error>> {
        let host = cpal::default_host();
        let input_device = if let Some(input_name) = input_name {
            Some(
                host.input_devices()?
                    .find(|device| device.name().is_ok_and(|name| name == input_name))
                    .ok_or("Selected audio input device is unavailable")?,
            )
        } else {
            None
        };
        let device = if let Some(output_name) = output_name {
            host.output_devices()?
                .find(|device| device.name().is_ok_and(|name| name == output_name))
                .ok_or("Selected audio output device is unavailable")?
        } else {
            host.default_output_device()
                .ok_or("No default audio output device found")?
        };

        let device_name = device
            .name()
            .unwrap_or_else(|_| "Unknown Device".to_string());
        let default_config = device.default_output_config()?;

        let sample_rate = default_config.sample_rate().0;
        let channels = default_config.channels();
        let sample_format = default_config.sample_format();

        let mut stream_config: StreamConfig = default_config.clone().into();
        if matches!(
            default_config.buffer_size(),
            SupportedBufferSize::Range { min, max }
                if *min <= super::vst_host::EXTERNAL_PLUGIN_BLOCK_SIZE as u32
                    && *max >= super::vst_host::EXTERNAL_PLUGIN_BLOCK_SIZE as u32
        ) {
            stream_config.buffer_size =
                BufferSize::Fixed(super::vst_host::EXTERNAL_PLUGIN_BLOCK_SIZE as u32);
        }

        // Lock-free ringbuffers
        let (cmd_producer, cmd_consumer) = RingBuffer::<AudioCommand>::new(512);
        let (telemetry_producer, telemetry_consumer) = RingBuffer::<AudioTelemetry>::new(256);
        let (disposal_producer, disposal_consumer) = RingBuffer::<Arc<[f32]>>::new(32);

        let mut processor = AudioProcessor::new(
            sample_rate as f32,
            channels as usize,
            cmd_consumer,
            telemetry_producer,
            disposal_producer,
        );

        let err_fn = |err| eprintln!("Audio stream error: {err}");

        let plugin_manager = plugin_manager.unwrap_or_default();
        processor.set_plugin_manager(plugin_manager.clone());

        let stream = match sample_format {
            SampleFormat::F32 => device.build_output_stream(
                &stream_config,
                move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    processor.process_buffer(data);
                },
                err_fn,
                None,
            )?,
            SampleFormat::I16 => {
                let mut scratch = vec![0.0f32; (channels as usize).max(1) * 8192];
                device.build_output_stream(
                    &stream_config,
                    move |data: &mut [i16], _: &cpal::OutputCallbackInfo| {
                        let capacity = scratch.len();
                        for chunk in data.chunks_mut(capacity) {
                            let buf = &mut scratch[..chunk.len()];
                            processor.process_buffer(buf);
                            for (out, &s) in chunk.iter_mut().zip(buf.iter()) {
                                *out = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                            }
                        }
                    },
                    err_fn,
                    None,
                )?
            }
            SampleFormat::U16 => {
                let mut scratch = vec![0.0f32; (channels as usize).max(1) * 8192];
                device.build_output_stream(
                    &stream_config,
                    move |data: &mut [u16], _: &cpal::OutputCallbackInfo| {
                        let capacity = scratch.len();
                        for chunk in data.chunks_mut(capacity) {
                            let buf = &mut scratch[..chunk.len()];
                            processor.process_buffer(buf);
                            for (out, &s) in chunk.iter_mut().zip(buf.iter()) {
                                let normalized = (s.clamp(-1.0, 1.0) + 1.0) * 0.5;
                                *out = (normalized * u16::MAX as f32) as u16;
                            }
                        }
                    },
                    err_fn,
                    None,
                )?
            }
            _ => return Err("Unsupported audio sample format".into()),
        };

        stream.play()?;
        let input_stream = if let Some(input_device) = input_device {
            let input_config = input_device.default_input_config()?;
            let input_stream_config: StreamConfig = input_config.clone().into();
            let input_stream = match input_config.sample_format() {
                SampleFormat::F32 => input_device.build_input_stream(
                    &input_stream_config,
                    |_: &[f32], _: &cpal::InputCallbackInfo| {},
                    err_fn,
                    None,
                )?,
                SampleFormat::I16 => input_device.build_input_stream(
                    &input_stream_config,
                    |_: &[i16], _: &cpal::InputCallbackInfo| {},
                    err_fn,
                    None,
                )?,
                SampleFormat::U16 => input_device.build_input_stream(
                    &input_stream_config,
                    |_: &[u16], _: &cpal::InputCallbackInfo| {},
                    err_fn,
                    None,
                )?,
                _ => return Err("Unsupported audio input sample format".into()),
            };
            input_stream.play()?;
            Some(input_stream)
        } else {
            None
        };

        Ok(AudioEngineHandle {
            _stream: stream,
            _input_stream: input_stream,
            cmd_producer,
            telemetry_consumer,
            disposal_consumer,
            plugin_manager,
            device_name,
            sample_rate,
            channels,
        })
    }
}
