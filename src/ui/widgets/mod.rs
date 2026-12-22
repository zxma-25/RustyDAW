pub mod arrangement;
pub mod eq;
pub mod flux_sampler;
pub mod fx_ui;
pub mod meter;
pub mod mixer;
pub mod piano_roll;
pub mod synth_ui;
pub mod timeline;

use crate::audio::{EffectPluginKind, PluginKind};
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub enum SidebarDragPayload {
    AudioSample { path: PathBuf, name: String },
    Pattern(u64),
    Instrument(PluginKind),
    Effect(EffectPluginKind),
    ExternalPlugin(u64),
}

#[allow(unused_imports)]
pub use arrangement::{ArrangementOutput, ArrangementState, ArrangementWidget};
pub use eq::ParametricEqView;
pub use meter::PeakMeter;
#[allow(unused_imports)]
pub use mixer::{MixerAction, MixerConsole};
pub use piano_roll::{PianoRollState, PianoRollWidget};
pub use synth_ui::{serum_adsr_screen, serum_filter_screen, serum_knob, serum_wave_screen};
pub use timeline::TimelineView;
