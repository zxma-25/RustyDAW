use super::arrangement::Arrangement;
use super::effects::TrackEffectsConfig;
use super::flux::FluxSamplerState;
use super::synth::{InstrumentSample, MidiEvent};
use super::track::MAX_TRACKS;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackSource {
    #[default]
    #[serde(alias = "ToneGenerator", alias = "Clip", alias = "All")]
    Playlist,
    #[serde(alias = "MidiSynth")]
    Pattern,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MidiBypassTarget {
    PlaylistLane(usize),
    PatternPart { pattern_id: u64, part_idx: usize },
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
    PreviewSample {
        samples: Arc<[f32]>,
        sample_rate: u32,
        frames: usize,
    },
    StopSamplePreview,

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
    SetMasterEffects(TrackEffectsConfig),
    // Multi-Lane Arrangement (Phase 8)
    UpdateArrangement(Arc<Arrangement>),
    UpdatePatternArrangement(Arc<Arrangement>),
    UpdateMidiEvents {
        source: PlaybackSource,
        events: Arc<[MidiEvent]>,
    },
    BypassMidiSource(MidiBypassTarget),
    UpdateInstrumentSamples(Arc<[InstrumentSample]>),
    UpdateFluxSamplers(Arc<[FluxSamplerState]>),
    PreviewFluxSlice {
        flux_id: u64,
        slice_idx: usize,
    },
    StopFluxPreview,

    // Live MIDI Input (hardware MIDI / virtual PC keyboard)
    LiveNoteOn {
        note: u8,
        velocity: u8,
        track_idx: usize,
    },
    LiveNoteOff {
        note: u8,
        track_idx: usize,
    },
    AllLiveNotesOff,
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
    pub sample_preview_playing: bool,

    // Musical Transport Telemetry
    pub bpm: f64,
    pub bar: u32,
    pub beat: u32,
    pub sixteenth: u32,
    pub total_beats: f64,
    pub is_downbeat: bool,

    // Multi-Track Metering
    pub track_peaks: [(f32, f32); MAX_TRACKS],

    // Real-Time 8-Band Activity Metering
    pub eq_spectrum: [f32; 8],
}

#[cfg(test)]
mod tests {
    use super::PlaybackSource;

    #[test]
    fn legacy_project_playback_sources_migrate_to_supported_targets() {
        assert_eq!(
            serde_json::from_str::<PlaybackSource>("\"All\"").unwrap(),
            PlaybackSource::Playlist
        );
        assert_eq!(
            serde_json::from_str::<PlaybackSource>("\"MidiSynth\"").unwrap(),
            PlaybackSource::Pattern
        );
    }
}
