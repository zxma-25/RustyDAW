pub mod arrangement;
pub mod callback;
pub mod clip;
pub mod clock;
pub mod effects;
pub mod engine;
pub mod flux;
pub mod messages;
pub mod midi;
pub mod pattern;
pub mod project;
pub mod render;
pub mod settings;
pub mod synth;
pub mod track;
pub mod vst_host;

#[allow(unused_imports)]
pub use arrangement::{Arrangement, ArrangementClip, ArrangementClipKind, SnapGrid};
pub use clip::AudioClip;
#[allow(unused_imports)]
pub use clock::{MusicalTime, TransportClock};
#[allow(unused_imports)]
pub use effects::{EffectPluginKind, OxideLimiterConfig, TrackEffectsConfig};
pub use engine::{AudioEngine, AudioEngineHandle};
pub use flux::FluxSamplerState;
pub use messages::{AudioCommand, AudioTelemetry, MidiBypassTarget, PlaybackSource};
pub use midi::{MidiClip, MidiNote};
pub use settings::DawSettings;
#[allow(unused_imports)]
pub use synth::{
    DawPlugin, FilterType, InstrumentConfig, InstrumentSample, PluginCategory, PluginKind,
    SamplePlaybackMode, Waveform, compile_midi_events,
};
#[allow(unused_imports)]
pub use track::{MAX_TRACKS, TrackChannelStrip, TrackMetadata, TrackType, is_track_active};
