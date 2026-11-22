use super::arrangement::Arrangement;
use super::effects::TrackEffectsConfig;
use super::midi::MidiClip;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Waveform {
    Sine,
    Saw,
    Square,
    Triangle,
    Noise,
}

impl Waveform {
    pub const ALL: [Waveform; 5] = [
        Waveform::Sine,
        Waveform::Saw,
        Waveform::Square,
        Waveform::Triangle,
        Waveform::Noise,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Waveform::Sine => "Sine",
            Waveform::Saw => "Sawtooth",
            Waveform::Square => "Square",
            Waveform::Triangle => "Triangle",
            Waveform::Noise => "White Noise",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackSource {
    ToneGenerator,
    Clip,
    MidiSynth,
    All,
}

/// Commands sent from UI (Producer) to the real-time Audio Thread (Consumer).
#[allow(dead_code)]
#[derive(Clone)]
pub enum AudioCommand {
    Play,
    Pause,
    Stop,
    Seek(usize),
    SetVolume(f32),
    SetFrequency(f32),
    SetWaveform(Waveform),
    SetPlaybackSource(PlaybackSource),
    SetLooping(bool),
    Mute(bool),
    SetBpm(f64),
    SetTimeSignature {
        num: u32,
        den: u32,
    },
    SetMetronome(bool),
    SetMetronomeVolume(f32),

    // Audio Clip
    LoadClip {
        samples: Arc<[f32]>,
        frames: usize,
    },
    UnloadClip,

    // MIDI & Synthesizer
    LiveNoteOn {
        pitch: u8,
        velocity: u8,
    },
    LiveNoteOff {
        pitch: u8,
    },
    LoadMidiClip(Arc<MidiClip>),
    UnloadMidiClip,
    SetSynthParams {
        waveform: Waveform,
        attack: f32,
        decay: f32,
        sustain: f32,
        release: f32,
        cutoff: f32,
    },

    // Multi-Track Mixer
    SetTrackVolume {
        track_idx: usize,
        volume: f32,
    },
    SetTrackPan {
        track_idx: usize,
        pan: f32,
    },
    SetTrackMute {
        track_idx: usize,
        muted: bool,
    },
    SetTrackSolo {
        track_idx: usize,
        soloed: bool,
    },
    SetTrackEffects {
        track_idx: usize,
        config: TrackEffectsConfig,
    },

    // Multi-Lane Arrangement (Phase 8)
    UpdateArrangement(Arc<Arrangement>),
    SetArrangementActive(bool),
}

/// Telemetry metrics sent from the real-time Audio Thread (Producer) to the UI (Consumer).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, Default)]
pub struct AudioTelemetry {
    pub peak_l: f32,
    pub peak_r: f32,
    pub is_playing: bool,
    pub sample_rate: u32,
    pub buffer_frames: usize,
    pub playhead_frame: usize,
    pub clip_frames: usize,
    pub is_looping: bool,

    // Musical Transport Telemetry
    pub bpm: f64,
    pub bar: u32,
    pub beat: u32,
    pub sixteenth: u32,
    pub total_beats: f64,
    pub is_downbeat: bool,

    // MIDI info
    pub active_voices: usize,

    // Multi-Track Metering
    pub track_peaks: [(f32, f32); 4],
}
