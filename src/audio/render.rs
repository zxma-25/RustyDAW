use super::arrangement::Arrangement;
use super::callback::AudioProcessor;
use super::clip::AudioClip;
use super::effects::TrackEffectsConfig;
use super::messages::{AudioCommand, AudioTelemetry, PlaybackSource};
use super::pattern::MidiPattern;
use super::flux::FluxSamplerState;
use super::synth::{InstrumentSample, PluginKind, compile_midi_events};
use super::track::{MAX_TRACKS, TrackChannelStrip};
use super::vst_host::ExternalPluginManager;
use rtrb::RingBuffer;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub const WAV_SAMPLE_RATE: u32 = 44_100;
const RENDER_BLOCK_FRAMES: usize = 2048;
const EFFECT_TAIL_SECONDS: usize = 3;

#[derive(Clone)]
pub struct OfflineRenderConfig {
    pub bpm: f64,
    pub time_signature: [u32; 2],
    pub master_volume: f32,
    pub master_muted: bool,
    pub master_effects: TrackEffectsConfig,
    pub active_audio_clip: Option<AudioClip>,
    pub tracks: [TrackChannelStrip; MAX_TRACKS],
    pub effects: [TrackEffectsConfig; MAX_TRACKS],
    pub arrangement: Arrangement,
    pub patterns: Vec<MidiPattern>,
    pub instrument_samples: Vec<InstrumentSample>,
    #[allow(dead_code)]
    pub flux_samplers: Vec<FluxSamplerState>,
    pub plugin_manager: Option<ExternalPluginManager>,
}

pub fn render_to_wav(config: OfflineRenderConfig, path: impl AsRef<Path>) -> Result<(), String> {
    let path = path.as_ref();
    if !config.bpm.is_finite() || !(20.0..=400.0).contains(&config.bpm) {
        return Err("Project tempo must be between 20 and 400 BPM.".into());
    }
    if !(1..=32).contains(&config.time_signature[0])
        || !matches!(config.time_signature[1], 1 | 2 | 4 | 8 | 16 | 32)
    {
        return Err("Project time signature is invalid.".into());
    }
    if !config.master_volume.is_finite() || !(0.0..=1.0).contains(&config.master_volume) {
        return Err("Master volume must be between 0 and 1.".into());
    }
    let sample_rate = WAV_SAMPLE_RATE;
    let frames_per_beat = 60.0 * sample_rate as f64 / config.bpm;
    let song_frames =
        (config.arrangement.total_bars as f64 * config.time_signature[0] as f64 * frames_per_beat)
            .ceil();
    let max_wav_frames = (u32::MAX as u64 - 44) / 4;
    if !song_frames.is_finite() || song_frames < 1.0 || song_frames > max_wav_frames as f64 {
        return Err("Arrangement is too long to export as a standard WAV file.".into());
    }
    let midi_events = compile_midi_events(&config.arrangement, &config.patterns);
    let external_plugin_ids = external_plugin_ids(&midi_events);
    let offline_plugin_manager = if external_plugin_ids.is_empty() {
        None
    } else {
        Some(
            config
                .plugin_manager
                .as_ref()
                .ok_or_else(|| {
                    "Pattern uses an external instrument, but no plugin host is available."
                        .to_string()
                })?
                .clone_for_offline_render(&external_plugin_ids, sample_rate as f64)?,
        )
    };
    let sample_tail_frames = midi_events
        .iter()
        .filter(|event| event.instrument.plugin == PluginKind::AudioSampler)
        .filter_map(|event| {
            let sample = config
                .instrument_samples
                .iter()
                .find(|sample| Some(sample.id) == event.instrument.sample_id)?;
            if sample.sample_rate == 0 {
                return None;
            }
            let playback_rate = sample.sample_rate as f64 / sample_rate as f64
                * 2.0_f64.powf((event.pitch as f64 - 60.0) / 12.0);
            let frames = (sample.samples.len() / 2) as f64 / playback_rate;
            frames.is_finite().then_some(frames.ceil() as u64)
        })
        .max()
        .unwrap_or(0);
    let flux_tail_frames = midi_events
        .iter()
        .filter(|event| event.instrument.plugin == PluginKind::FluxSampler)
        .filter_map(|event| {
            let flux = config
                .flux_samplers
                .iter()
                .find(|f| Some(f.id) == event.instrument.flux_id)?;
            let sample = flux.sample.as_ref()?;
            let slice_idx = flux.slice_index_for_pitch(event.pitch)?;
            let slice = flux.slices.get(slice_idx)?;
            if sample.sample_rate == 0 {
                return None;
            }
            let total_semitones = f64::from(flux.global_pitch_semitones)
                + f64::from(slice.pitch_semitones)
                + f64::from(flux.fine_tune_cents) / 100.0;
            let tempo_mult = if flux.tempo_sync && flux.original_bpm > 0.0 {
                (config.bpm / flux.original_bpm).clamp(0.25, 4.0)
            } else {
                1.0
            };
            let playback_rate = (sample.sample_rate as f64 / sample_rate as f64)
                * 2.0_f64.powf(total_semitones / 12.0)
                * tempo_mult;
            let frames = slice.len_frames() as f64 / playback_rate.max(0.01);
            frames.is_finite().then_some(frames.ceil() as u64)
        })
        .max()
        .unwrap_or(0);
    let total_frames = (song_frames as u64)
        .checked_add(sample_tail_frames.max(flux_tail_frames))
        .and_then(|frames| frames.checked_add(sample_rate as u64 * EFFECT_TAIL_SECONDS as u64))
        .ok_or_else(|| {
            "Arrangement and instrument tails exceed the standard WAV file size limit.".to_string()
        })?;
    if total_frames > max_wav_frames {
        return Err(
            "Arrangement, instrument, and effect tails exceed the standard WAV file size limit."
                .into(),
        );
    }

    let spec = hound::WavSpec {
        channels: 2,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec)
        .map_err(|error| format!("Could not create {}: {error}", path.display()))?;

    let (mut cmd_producer, cmd_consumer) = RingBuffer::<AudioCommand>::new(128);
    let (telemetry_producer, _telemetry_consumer) = RingBuffer::<AudioTelemetry>::new(8);
    let (disposal_producer, _disposal_consumer) = RingBuffer::<Arc<[f32]>>::new(8);
    let mut processor = AudioProcessor::new(
        sample_rate as f32,
        2,
        cmd_consumer,
        telemetry_producer,
        disposal_producer,
    );
    if let Some(manager) = offline_plugin_manager {
        processor.set_plugin_manager(manager);
    }

    let mut commands = vec![
        AudioCommand::SetBpm(config.bpm),
        AudioCommand::SetTimeSignature {
            num: config.time_signature[0],
            den: config.time_signature[1],
        },
        AudioCommand::SetVolume(config.master_volume),
        AudioCommand::Mute(config.master_muted),
        AudioCommand::SetLooping(false),
        AudioCommand::SetPlaybackSource(PlaybackSource::Playlist),
        AudioCommand::UpdateArrangement(Arc::new(config.arrangement)),
        AudioCommand::UpdateMidiEvents {
            source: PlaybackSource::Playlist,
            events: Arc::from(midi_events),
        },
        AudioCommand::UpdateInstrumentSamples(Arc::from(config.instrument_samples.clone())),
        AudioCommand::UpdateFluxSamplers(Arc::from(config.flux_samplers.clone())),
    ];
    if let Some(clip) = config.active_audio_clip {
        commands.push(AudioCommand::LoadClip {
            frames: clip.frames,
            samples: Arc::clone(&clip.samples),
        });
    } else {
        commands.push(AudioCommand::UnloadClip);
    }
    for (track_idx, track) in config.tracks.into_iter().enumerate() {
        commands.extend([
            AudioCommand::SetTrackVolume {
                track_idx,
                volume: track.volume,
            },
            AudioCommand::SetTrackPan {
                track_idx,
                pan: track.pan,
            },
            AudioCommand::SetTrackMute {
                track_idx,
                muted: track.muted,
            },
            AudioCommand::SetTrackSolo {
                track_idx,
                soloed: track.soloed,
            },
            AudioCommand::SetTrackEffects {
                track_idx,
                config: config.effects[track_idx],
            },
        ]);
    }
    commands.push(AudioCommand::SetMasterEffects(config.master_effects));
    commands.push(AudioCommand::Play);
    for command in commands {
        cmd_producer
            .push(command)
            .map_err(|_| "Could not initialize offline audio rendering.".to_string())?;
    }

    let mut buffer = vec![0.0f32; RENDER_BLOCK_FRAMES * 2];
    let mut remaining = total_frames;
    while remaining > 0 {
        let frames = remaining.min(RENDER_BLOCK_FRAMES as u64) as usize;
        let samples = &mut buffer[..frames * 2];
        processor.process_buffer(samples);
        for &sample in samples.iter() {
            let pcm = (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
            writer
                .write_sample(pcm)
                .map_err(|error| format!("Could not write {}: {error}", path.display()))?;
        }
        remaining -= frames as u64;
    }
    writer
        .finalize()
        .map_err(|error| format!("Could not finish {}: {error}", path.display()))
}

pub fn render_to_mp3(config: OfflineRenderConfig, path: impl AsRef<Path>) -> Result<(), String> {
    static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);
    let path = path.as_ref();
    let temp_path = std::env::temp_dir().join(format!(
        "oxide-mp3-export-{}-{}.wav",
        std::process::id(),
        NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let _temp_file = TempAudioFile(temp_path.clone());
    render_to_wav(config, &temp_path)?;

    let mut reader = hound::WavReader::open(&temp_path)
        .map_err(|error| format!("Could not read temporary WAV: {error}"))?;
    let mut encoder = chelys_mp3::Encoder::new(chelys_mp3::Config::new(
        WAV_SAMPLE_RATE,
        chelys_mp3::ChannelMode::Stereo,
        chelys_mp3::Rate::Constant { kbps: 192 },
    ))
    .map_err(|error| format!("Could not initialize MP3 encoder: {error}"))?;
    let samples_per_chunk = encoder.samples_per_frame() * 2 * 4;
    let mut pcm = Vec::with_capacity(samples_per_chunk);
    let mut encoded = Vec::new();
    let mut file = std::fs::File::create(path)
        .map_err(|error| format!("Could not create {}: {error}", path.display()))?;

    for sample in reader.samples::<i16>() {
        let sample = sample.map_err(|error| format!("Could not read temporary WAV: {error}"))?;
        pcm.push(sample as f32 / i16::MAX as f32);
        if pcm.len() == samples_per_chunk {
            encoder
                .encode_interleaved(&pcm, &mut encoded)
                .map_err(|error| format!("Could not encode MP3 audio: {error}"))?;
            file.write_all(&encoded)
                .map_err(|error| format!("Could not write {}: {error}", path.display()))?;
            encoded.clear();
            pcm.clear();
        }
    }
    if !pcm.is_empty() {
        encoder
            .encode_interleaved(&pcm, &mut encoded)
            .map_err(|error| format!("Could not encode MP3 audio: {error}"))?;
        file.write_all(&encoded)
            .map_err(|error| format!("Could not write {}: {error}", path.display()))?;
    }
    encoder.finish(&mut encoded);
    file.write_all(&encoded)
        .map_err(|error| format!("Could not finish {}: {error}", path.display()))
}

fn external_plugin_ids(events: &[super::synth::MidiEvent]) -> Vec<u64> {
    let mut ids = events
        .iter()
        .filter_map(|event| match event.instrument.plugin {
            PluginKind::ExternalVst2(slot_id)
            | PluginKind::ExternalVst3(slot_id)
            | PluginKind::ExternalClap(slot_id) => Some(slot_id),
            _ => None,
        })
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();
    ids
}

struct TempAudioFile(PathBuf);

impl Drop for TempAudioFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::arrangement::ArrangementClip;
    use crate::audio::{InstrumentSample, MidiClip, PluginKind};

    fn test_config() -> OfflineRenderConfig {
        let mut arrangement = Arrangement::new(4);
        arrangement.loop_enabled = false;
        let samples = (0..2205).flat_map(|_| [0.5, -0.5]).collect();
        let clip = AudioClip::from_stereo_samples("Test tone", WAV_SAMPLE_RATE, samples).unwrap();
        arrangement.add_clip(ArrangementClip::new_audio(
            0,
            "Test tone",
            0,
            0.0,
            1.0,
            Arc::new(clip),
            (255, 120, 40),
        ));
        OfflineRenderConfig {
            bpm: 400.0,
            time_signature: [1, 4],
            master_volume: 0.5,
            master_muted: false,
            master_effects: TrackEffectsConfig::default(),
            active_audio_clip: None,
            tracks: std::array::from_fn(|_| TrackChannelStrip::default()),
            effects: [TrackEffectsConfig::default(); MAX_TRACKS],
            arrangement,
            patterns: Vec::new(),
            instrument_samples: Vec::new(),
            flux_samplers: Vec::new(),
            plugin_manager: None,
        }
    }

    #[test]
    fn offline_render_writes_stereo_pcm_and_effect_tail() {
        let path =
            std::env::temp_dir().join(format!("oxide-offline-render-{}.wav", std::process::id()));
        render_to_wav(test_config(), &path).unwrap();
        let mut reader = hound::WavReader::open(&path).unwrap();
        assert_eq!(
            reader.spec(),
            hound::WavSpec {
                channels: 2,
                sample_rate: WAV_SAMPLE_RATE,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            }
        );
        assert_eq!(
            reader.duration(),
            WAV_SAMPLE_RATE * EFFECT_TAIL_SECONDS as u32 + 4 * 6615
        );
        assert!(reader.samples::<i16>().any(|sample| sample.unwrap() != 0));
        drop(reader);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn offline_render_plays_midi_through_the_builtin_synth() {
        let path = std::env::temp_dir().join(format!(
            "oxide-offline-midi-render-{}.wav",
            std::process::id()
        ));
        let mut config = test_config();
        config.arrangement.clips.clear();
        let mut midi = MidiClip::new("Lead", 4.0);
        midi.add_note(69, 0.0, 1.0, 110);
        config.arrangement.add_clip(ArrangementClip::new_midi(
            0,
            "Lead",
            1,
            0.0,
            midi,
            (30, 200, 220),
        ));
        render_to_wav(config, &path).unwrap();
        let mut reader = hound::WavReader::open(&path).unwrap();
        assert!(reader.samples::<i16>().any(|sample| sample.unwrap() != 0));
        drop(reader);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn offline_render_plays_pattern_audio_sampler_samples() {
        let path = std::env::temp_dir().join(format!(
            "oxide-offline-sampler-render-{}.wav",
            std::process::id()
        ));
        let mut config = test_config();
        config.arrangement.clips.clear();
        let mut pattern = MidiPattern::new(1, "Sampled");
        let mut midi = MidiClip::new("Sample", 4.0);
        midi.add_note(60, 0.0, 0.1, 127);
        pattern.add_part(0, midi).unwrap();
        pattern.parts[0].instrument.plugin = PluginKind::AudioSampler;
        pattern.parts[0].instrument.sample_id = Some(42);
        pattern
            .place_as_clip(&mut config.arrangement, 0.0, 4)
            .unwrap();
        config.patterns.push(pattern);
        config.instrument_samples.push(InstrumentSample {
            id: 42,
            name: "Test sample".into(),
            sample_rate: WAV_SAMPLE_RATE,
            samples: Arc::from(vec![0.4f32; WAV_SAMPLE_RATE as usize * 2]),
        });

        render_to_wav(config, &path).unwrap();
        let mut reader = hound::WavReader::open(&path).unwrap();
        let samples = reader
            .samples::<i16>()
            .map(Result::unwrap)
            .collect::<Vec<_>>();
        let after_arrangement = (WAV_SAMPLE_RATE as usize * 8 / 10) * 2;
        assert!(
            samples[after_arrangement..]
                .iter()
                .any(|sample| *sample != 0)
        );
        drop(reader);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn offline_render_bypasses_disabled_lanes_and_pattern_parts() {
        let lane_path = std::env::temp_dir().join(format!(
            "oxide-offline-muted-lane-{}.wav",
            std::process::id()
        ));
        let mut lane_config = test_config();
        lane_config.arrangement.set_lane_enabled(0, false);
        render_to_wav(lane_config, &lane_path).unwrap();
        let mut lane_reader = hound::WavReader::open(&lane_path).unwrap();
        assert!(
            lane_reader
                .samples::<i16>()
                .all(|sample| sample.unwrap() == 0)
        );
        drop(lane_reader);
        std::fs::remove_file(lane_path).unwrap();

        let pattern_path = std::env::temp_dir().join(format!(
            "oxide-offline-muted-pattern-part-{}.wav",
            std::process::id()
        ));
        let mut pattern_config = test_config();
        pattern_config.arrangement.clips.clear();
        let mut pattern = MidiPattern::new(1, "Muted part");
        let mut midi = MidiClip::new("Silent", 4.0);
        midi.add_note(69, 0.0, 1.0, 110);
        pattern.add_part(0, midi).unwrap();
        pattern.parts[0].enabled = false;
        pattern
            .place_as_clip(&mut pattern_config.arrangement, 0.0, 4)
            .unwrap();
        pattern_config.patterns.push(pattern);
        render_to_wav(pattern_config, &pattern_path).unwrap();
        let mut pattern_reader = hound::WavReader::open(&pattern_path).unwrap();
        assert!(
            pattern_reader
                .samples::<i16>()
                .all(|sample| sample.unwrap() == 0)
        );
        drop(pattern_reader);
        std::fs::remove_file(pattern_path).unwrap();
    }

    #[test]
    fn offline_render_encodes_pattern_audio_as_mp3() {
        let path = std::env::temp_dir().join(format!(
            "oxide-offline-mp3-render-{}.mp3",
            std::process::id()
        ));
        let mut config = test_config();
        config.arrangement.clips.clear();
        let mut pattern = MidiPattern::new(1, "MP3 synth");
        let mut midi = MidiClip::new("Lead", 1.0);
        midi.add_note(69, 0.0, 0.75, 110);
        pattern.add_part(1, midi).unwrap();
        pattern
            .place_as_clip(&mut config.arrangement, 0.0, 4)
            .unwrap();
        config.patterns.push(pattern);

        render_to_mp3(config, &path).unwrap();
        let decoded = AudioClip::from_audio_file(&path).unwrap();
        assert_eq!(decoded.sample_rate, WAV_SAMPLE_RATE);
        assert!(decoded.samples.iter().any(|sample| sample.abs() > 0.01));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn offline_render_rejects_invalid_tempo_before_creating_output() {
        let path = std::env::temp_dir().join(format!(
            "oxide-offline-render-invalid-{}.wav",
            std::process::id()
        ));
        let mut config = test_config();
        config.bpm = f64::NAN;
        assert!(render_to_wav(config, &path).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn offline_render_plays_flux_sampler_chops() {
        use crate::audio::flux::{DEFAULT_FLUX_ROOT_NOTE, FluxSamplerState, FluxSlice};

        let path = std::env::temp_dir().join(format!(
            "oxide-offline-flux-render-{}.wav",
            std::process::id()
        ));
        let mut config = test_config();
        config.arrangement.clips.clear();

        let mut flux = FluxSamplerState::new(11);
        let frames = 2048usize;
        let samples = vec![0.4f32; frames * 2];
        flux.set_sample(InstrumentSample {
            id: 55,
            name: "ChopSample".into(),
            sample_rate: WAV_SAMPLE_RATE,
            samples: Arc::from(samples),
        });
        flux.slices = Arc::from(vec![
            FluxSlice::new(0, 1024),
            FluxSlice::new(1024, 2048),
        ]);
        config.flux_samplers.push(flux);

        let mut pattern = MidiPattern::new(1, "Flux Chops");
        let mut midi = MidiClip::new("Flux", 1.0);
        midi.add_note(DEFAULT_FLUX_ROOT_NOTE + 1, 0.0, 0.5, 110);
        pattern.add_part(1, midi).unwrap();
        pattern.parts[0].instrument.plugin = PluginKind::FluxSampler;
        pattern.parts[0].instrument.flux_id = Some(11);
        pattern
            .place_as_clip(&mut config.arrangement, 0.0, 4)
            .unwrap();
        config.patterns.push(pattern);

        render_to_wav(config, &path).unwrap();
        let mut reader = hound::WavReader::open(&path).unwrap();
        assert!(reader.samples::<i16>().any(|sample| sample.unwrap().abs() > 100));
        drop(reader);
        std::fs::remove_file(path).unwrap();
    }
}
