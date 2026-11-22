use super::arrangement::Arrangement;
use super::callback::AudioProcessor;
use super::clip::AudioClip;
use super::effects::TrackEffectsConfig;
use super::messages::{AudioCommand, AudioTelemetry, PlaybackSource, Waveform};
use super::midi::MidiClip;
use super::track::{MAX_TRACKS, TrackChannelStrip};
use rtrb::RingBuffer;
use std::path::Path;
use std::sync::Arc;

pub const WAV_SAMPLE_RATE: u32 = 44_100;
const RENDER_BLOCK_FRAMES: usize = 2048;
const EFFECT_TAIL_SECONDS: usize = 3;

#[derive(Clone)]
pub struct OfflineRenderConfig {
    pub bpm: f64,
    pub time_signature: [u32; 2],
    pub master_volume: f32,
    pub master_muted: bool,
    pub synth: SynthRenderConfig,
    pub active_midi_clip: MidiClip,
    pub active_audio_clip: Option<AudioClip>,
    pub tracks: [TrackChannelStrip; MAX_TRACKS],
    pub effects: [TrackEffectsConfig; MAX_TRACKS],
    pub arrangement: Arrangement,
}

#[derive(Clone, Copy)]
pub struct SynthRenderConfig {
    pub waveform: Waveform,
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    pub cutoff: f32,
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
    for (name, value, min, max) in [
        ("synth attack", config.synth.attack, 0.001, 5.0),
        ("synth decay", config.synth.decay, 0.001, 5.0),
        ("synth sustain", config.synth.sustain, 0.0, 1.0),
        ("synth release", config.synth.release, 0.001, 5.0),
        ("synth cutoff", config.synth.cutoff, 100.0, 20_000.0),
    ] {
        if !value.is_finite() || !(min..=max).contains(&value) {
            return Err(format!("Project {name} is outside its supported range."));
        }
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
    let total_frames = song_frames as u64 + (sample_rate as u64 * EFFECT_TAIL_SECONDS as u64);
    if total_frames > max_wav_frames {
        return Err("Arrangement and effect tail exceed the standard WAV file size limit.".into());
    }

    let spec = hound::WavSpec {
        channels: 2,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec)
        .map_err(|error| format!("Could not create {}: {error}", path.display()))?;

    let (mut cmd_producer, cmd_consumer) = RingBuffer::<AudioCommand>::new(64);
    let (telemetry_producer, _telemetry_consumer) = RingBuffer::<AudioTelemetry>::new(8);
    let (disposal_producer, _disposal_consumer) = RingBuffer::<Arc<[f32]>>::new(8);
    let mut processor = AudioProcessor::new(
        sample_rate as f32,
        2,
        cmd_consumer,
        telemetry_producer,
        disposal_producer,
    );

    let mut commands = vec![
        AudioCommand::SetBpm(config.bpm),
        AudioCommand::SetTimeSignature {
            num: config.time_signature[0],
            den: config.time_signature[1],
        },
        AudioCommand::SetVolume(config.master_volume),
        AudioCommand::Mute(config.master_muted),
        AudioCommand::SetLooping(false),
        AudioCommand::SetPlaybackSource(PlaybackSource::All),
        AudioCommand::SetSynthParams {
            waveform: config.synth.waveform,
            attack: config.synth.attack,
            decay: config.synth.decay,
            sustain: config.synth.sustain,
            release: config.synth.release,
            cutoff: config.synth.cutoff,
        },
        AudioCommand::LoadMidiClip(Arc::new(config.active_midi_clip)),
        AudioCommand::UpdateArrangement(Arc::new(config.arrangement)),
        AudioCommand::SetArrangementActive(true),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::arrangement::ArrangementClip;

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
            synth: SynthRenderConfig {
                waveform: Waveform::Saw,
                attack: 0.01,
                decay: 0.15,
                sustain: 0.6,
                release: 0.25,
                cutoff: 4500.0,
            },
            active_midi_clip: MidiClip::new("Test MIDI", 4.0),
            active_audio_clip: None,
            tracks: std::array::from_fn(|_| TrackChannelStrip::default()),
            effects: [TrackEffectsConfig::default(); MAX_TRACKS],
            arrangement,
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
    fn offline_render_includes_arrangement_midi() {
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
}
