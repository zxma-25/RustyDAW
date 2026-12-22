use super::arrangement::{Arrangement, ArrangementClipKind};
use super::effects::EffectPluginKind;
use super::midi::MidiNote;
use super::pattern::MidiPattern;
use super::track::MAX_TRACKS;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginCategory {
    Generative,
    Effect,
}

#[allow(dead_code)]
impl PluginCategory {
    pub const ALL: [Self; 2] = [Self::Generative, Self::Effect];

    pub fn label(self) -> &'static str {
        match self {
            Self::Generative => "Generative",
            Self::Effect => "Effect",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Generative => {
                "Generates audio from MIDI notes, synthesis waveforms, or sample playback"
            }
            Self::Effect => {
                "Processes and shapes audio signals on mixer track inserts and the master bus"
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DawPlugin {
    Generative(PluginKind),
    Effect(EffectPluginKind),
}

#[allow(dead_code)]
impl DawPlugin {
    pub const ALL_GENERATIVE: [DawPlugin; 3] = [
        DawPlugin::Generative(PluginKind::OxideSynth),
        DawPlugin::Generative(PluginKind::AudioSampler),
        DawPlugin::Generative(PluginKind::FluxSampler),
    ];

    pub const ALL_EFFECTS: [DawPlugin; 5] = [
        DawPlugin::Effect(EffectPluginKind::OxideLimiter),
        DawPlugin::Effect(EffectPluginKind::ParametricEq),
        DawPlugin::Effect(EffectPluginKind::StereoDelay),
        DawPlugin::Effect(EffectPluginKind::Reverb),
        DawPlugin::Effect(EffectPluginKind::Compressor),
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Generative(g) => g.label(),
            Self::Effect(e) => e.label(),
        }
    }

    pub fn category(self) -> PluginCategory {
        match self {
            Self::Generative(g) => g.category(),
            Self::Effect(e) => e.category(),
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Generative(g) => g.description(),
            Self::Effect(e) => e.description(),
        }
    }

    pub fn is_generative(self) -> bool {
        matches!(self.category(), PluginCategory::Generative)
    }

    pub fn is_effect(self) -> bool {
        matches!(self.category(), PluginCategory::Effect)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Waveform {
    #[default]
    Sine,
    Triangle,
    Saw,
    Square,
    Pulse,
}

impl Waveform {
    pub const ALL: [Self; 5] = [Self::Sine, Self::Triangle, Self::Saw, Self::Square, Self::Pulse];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sine => "Sine",
            Self::Triangle => "Triangle",
            Self::Saw => "Saw",
            Self::Square => "Square",
            Self::Pulse => "Pulse",
        }
    }

    #[inline]
    fn poly_blep(t: f32, dt: f32) -> f32 {
        if dt <= 0.0 {
            return 0.0;
        }
        if t < dt {
            let t_norm = t / dt;
            t_norm + t_norm - t_norm * t_norm - 1.0
        } else if t > 1.0 - dt {
            let t_norm = (t - 1.0) / dt;
            t_norm * t_norm + t_norm + t_norm + 1.0
        } else {
            0.0
        }
    }

    #[inline]
    pub fn sample_blep(self, phase: f32, dt: f32) -> f32 {
        let p = phase.fract();
        match self {
            Self::Sine => (p * std::f32::consts::TAU).sin(),
            Self::Triangle => {
                // Integrated PolyBLEP square or smooth triangle
                1.0 - 4.0 * (p - 0.5).abs()
            }
            Self::Saw => {
                let naive = 2.0 * p - 1.0;
                naive - Self::poly_blep(p, dt)
            }
            Self::Square => {
                let naive = if p < 0.5 { 1.0 } else { -1.0 };
                naive + Self::poly_blep(p, dt) - Self::poly_blep((p + 0.5).fract(), dt)
            }
            Self::Pulse => {
                let width = 0.25;
                let naive = if p < width { 1.0 } else { -1.0 };
                naive + Self::poly_blep(p, dt) - Self::poly_blep((p + 1.0 - width).fract(), dt)
            }
        }
    }

    #[inline]
    #[allow(dead_code)]
    pub fn sample(self, phase: f32) -> f32 {
        self.sample_blep(phase, 0.01)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FilterType {
    #[default]
    LowPass,
    HighPass,
    BandPass,
}

impl FilterType {
    pub const ALL: [Self; 3] = [Self::LowPass, Self::HighPass, Self::BandPass];

    pub fn label(self) -> &'static str {
        match self {
            Self::LowPass => "Low-Pass (12dB)",
            Self::HighPass => "High-Pass (12dB)",
            Self::BandPass => "Band-Pass",
        }
    }
}

/// Configuration for the stateful resonant State Variable Filter (SVF).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FilterConfig {
    /// Whether filter processing is enabled.
    pub enabled: bool,
    /// Selected filter mode (Low-Pass 12dB, High-Pass 12dB, or Band-Pass).
    pub filter_type: FilterType,
    /// Cutoff frequency in Hz (clamped between 20 Hz and 20 kHz).
    pub cutoff_hz: f32,
    /// Resonance Q-factor (0.5 to 10.0).
    pub resonance: f32,
    /// Envelope modulation amount on cutoff (-1.0 to 1.0).
    pub env_amount: f32,
    /// Keyboard pitch tracking modulation (0.0 to 1.0).
    pub key_tracking: f32,
}

impl Default for FilterConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            filter_type: FilterType::LowPass,
            cutoff_hz: 3500.0,
            resonance: 1.0,
            env_amount: 0.4,
            key_tracking: 0.5,
        }
    }
}

/// Standard Attack-Decay-Sustain-Release (ADSR) envelope generator configuration.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AdsrConfig {
    /// Attack duration in milliseconds.
    pub attack_ms: f32,
    /// Decay duration in milliseconds.
    pub decay_ms: f32,
    /// Sustain gain level (0.0 to 1.0).
    pub sustain: f32,
    /// Release duration in milliseconds.
    pub release_ms: f32,
}

impl Default for AdsrConfig {
    fn default() -> Self {
        Self {
            attack_ms: 10.0,
            decay_ms: 120.0,
            sustain: 0.75,
            release_ms: 150.0,
        }
    }
}

/// Configuration for an individual synth oscillator with anti-aliasing and unison spread.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OscillatorConfig {
    /// Selected waveform generator.
    pub waveform: Waveform,
    /// Coarse semitone offset (-24 to +24).
    pub semitones: i8,
    /// Output level (0.0 to 1.0).
    pub level: f32,
    /// Fine pitch detuning in cents (-100.0 to +100.0).
    #[serde(default)]
    pub detune_cents: f32,
    /// Number of unison voice copies (1 to 4).
    #[serde(default = "default_unison_voices")]
    pub unison_voices: u8,
    /// Detune spread between unison voices in cents (0.0 to 50.0).
    #[serde(default = "default_unison_detune")]
    pub unison_detune: f32,
    /// Stereo panning spread for unison voice distribution (0.0 to 1.0).
    #[serde(default = "default_stereo_spread")]
    pub stereo_spread: f32,
}

fn default_unison_voices() -> u8 {
    1
}

fn default_unison_detune() -> f32 {
    10.0
}

fn default_stereo_spread() -> f32 {
    0.3
}

impl Default for OscillatorConfig {
    fn default() -> Self {
        Self {
            waveform: Waveform::Saw,
            semitones: 0,
            level: 0.5,
            detune_cents: 0.0,
            unison_voices: 1,
            unison_detune: 10.0,
            stereo_spread: 0.3,
        }
    }
}

/// Complete voice and engine configuration for the OxyGen synthesizer.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SynthConfig {
    /// Global enable flag for synth generation.
    pub enabled: bool,
    /// 3 main oscillators with independent waveform, pitch, level, and unison.
    pub oscillators: [OscillatorConfig; 3],
    /// Dedicated sub/bass oscillator.
    pub bass: OscillatorConfig,
    /// Amplitude envelope generator.
    #[serde(default)]
    pub amp_adsr: AdsrConfig,
    /// Filter envelope generator.
    #[serde(default = "default_filter_adsr")]
    pub filter_adsr: AdsrConfig,
    /// Stateful resonant SVF filter configuration.
    #[serde(default)]
    pub filter: FilterConfig,
    /// Nonlinear saturation drive amount (0.0 to 1.0).
    #[serde(default = "default_synth_drive")]
    pub drive: f32,
    /// Portamento / pitch glide time in milliseconds (0.0 to 500.0 ms).
    #[serde(default = "default_glide_ms")]
    pub glide_ms: f32,
}

fn default_filter_adsr() -> AdsrConfig {
    AdsrConfig {
        attack_ms: 15.0,
        decay_ms: 250.0,
        sustain: 0.2,
        release_ms: 200.0,
    }
}

fn default_synth_drive() -> f32 {
    0.0
}

fn default_glide_ms() -> f32 {
    0.0
}

impl Default for SynthConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            oscillators: [
                OscillatorConfig {
                    waveform: Waveform::Saw,
                    semitones: 0,
                    level: 0.6,
                    detune_cents: -5.0,
                    unison_voices: 2,
                    unison_detune: 12.0,
                    stereo_spread: 0.4,
                },
                OscillatorConfig {
                    waveform: Waveform::Square,
                    semitones: 0,
                    level: 0.35,
                    detune_cents: 5.0,
                    unison_voices: 1,
                    unison_detune: 8.0,
                    stereo_spread: 0.2,
                },
                OscillatorConfig {
                    waveform: Waveform::Pulse,
                    semitones: 12,
                    level: 0.2,
                    detune_cents: 0.0,
                    unison_voices: 1,
                    unison_detune: 0.0,
                    stereo_spread: 0.0,
                },
            ],
            bass: OscillatorConfig {
                waveform: Waveform::Sine,
                semitones: -12,
                level: 0.45,
                detune_cents: 0.0,
                unison_voices: 1,
                unison_detune: 0.0,
                stereo_spread: 0.0,
            },
            amp_adsr: AdsrConfig::default(),
            filter_adsr: default_filter_adsr(),
            filter: FilterConfig::default(),
            drive: 0.0,
            glide_ms: 0.0,
        }
    }
}

impl SynthConfig {
    pub fn sanitize(&mut self) {
        for oscillator in self
            .oscillators
            .iter_mut()
            .chain(std::iter::once(&mut self.bass))
        {
            oscillator.semitones = oscillator.semitones.clamp(-24, 24);
            oscillator.level = if oscillator.level.is_finite() {
                oscillator.level.clamp(0.0, 1.0)
            } else {
                0.0
            };
            oscillator.detune_cents = if oscillator.detune_cents.is_finite() {
                oscillator.detune_cents.clamp(-100.0, 100.0)
            } else {
                0.0
            };
            oscillator.unison_voices = oscillator.unison_voices.clamp(1, 4);
            oscillator.unison_detune = if oscillator.unison_detune.is_finite() {
                oscillator.unison_detune.clamp(0.0, 50.0)
            } else {
                10.0
            };
            oscillator.stereo_spread = if oscillator.stereo_spread.is_finite() {
                oscillator.stereo_spread.clamp(0.0, 1.0)
            } else {
                0.3
            };
        }
        self.amp_adsr.attack_ms = self.amp_adsr.attack_ms.clamp(0.5, 5000.0);
        self.amp_adsr.decay_ms = self.amp_adsr.decay_ms.clamp(1.0, 5000.0);
        self.amp_adsr.sustain = self.amp_adsr.sustain.clamp(0.0, 1.0);
        self.amp_adsr.release_ms = self.amp_adsr.release_ms.clamp(1.0, 5000.0);

        self.filter_adsr.attack_ms = self.filter_adsr.attack_ms.clamp(0.5, 5000.0);
        self.filter_adsr.decay_ms = self.filter_adsr.decay_ms.clamp(1.0, 5000.0);
        self.filter_adsr.sustain = self.filter_adsr.sustain.clamp(0.0, 1.0);
        self.filter_adsr.release_ms = self.filter_adsr.release_ms.clamp(1.0, 5000.0);

        self.filter.cutoff_hz = self.filter.cutoff_hz.clamp(20.0, 20_000.0);
        self.filter.resonance = self.filter.resonance.clamp(0.5, 10.0);
        self.filter.env_amount = self.filter.env_amount.clamp(-1.0, 1.0);
        self.filter.key_tracking = self.filter.key_tracking.clamp(0.0, 1.0);

        self.drive = self.drive.clamp(0.0, 1.0);
        self.glide_ms = self.glide_ms.clamp(0.0, 500.0);
    }

    pub fn is_valid(&self) -> bool {
        self.oscillators
            .iter()
            .chain(std::iter::once(&self.bass))
            .all(|oscillator| {
                (-24..=24).contains(&oscillator.semitones)
                    && oscillator.level.is_finite()
                    && (0.0..=1.0).contains(&oscillator.level)
                    && oscillator.detune_cents.is_finite()
                    && (-100.0..=100.0).contains(&oscillator.detune_cents)
            })
            && self.amp_adsr.attack_ms.is_finite()
            && self.amp_adsr.sustain.is_finite()
            && self.filter.cutoff_hz.is_finite()
            && self.filter.resonance.is_finite()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PluginKind {
    #[default]
    OxideSynth,
    AudioSampler,
    FluxSampler,
    // External plugins (VST2, VST3, CLAP) - store plugin manager slot ID
    ExternalVst2(u64),
    ExternalVst3(u64),
    ExternalClap(u64),
}

impl PluginKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::OxideSynth => "OxyGen Synth",
            Self::AudioSampler => "Audio Sampler",
            Self::FluxSampler => "Flux (Sampler)",
            Self::ExternalVst2(_) => "External VST2",
            Self::ExternalVst3(_) => "External VST3",
            Self::ExternalClap(_) => "External CLAP",
        }
    }

    pub fn external_slot_id(self) -> Option<u64> {
        match self {
            Self::ExternalVst2(slot_id)
            | Self::ExternalVst3(slot_id)
            | Self::ExternalClap(slot_id) => Some(slot_id),
            _ => None,
        }
    }

    pub fn category(self) -> PluginCategory {
        PluginCategory::Generative
    }

    #[allow(dead_code)]
    pub fn is_generative(self) -> bool {
        true
    }

    #[allow(dead_code)]
    pub fn is_effect(self) -> bool {
        false
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::OxideSynth => {
                "OxyGen multi-oscillator polyphonic synthesizer with SVF filter and ADSR envelopes"
            }
            Self::AudioSampler => {
                "Generative sampler playing back and pitch-tracking loaded audio samples"
            }
            Self::FluxSampler => {
                "Sample chopper with transient/grid slicing, pitch, reverse, filter, and choke"
            }
            Self::ExternalVst2(_) => "External VST2 plugin loaded from plugin manager",
            Self::ExternalVst3(_) => "External VST3 plugin loaded from plugin manager",
            Self::ExternalClap(_) => "External CLAP plugin loaded from plugin manager",
        }
    }

    /// Returns built-in plugins only (for use in ALL constant)
    pub fn builtin() -> [Self; 3] {
        [Self::OxideSynth, Self::AudioSampler, Self::FluxSampler]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SamplePlaybackMode {
    #[default]
    OneShot,
    NoteGated,
}

impl SamplePlaybackMode {
    pub const ALL: [Self; 2] = [Self::OneShot, Self::NoteGated];

    pub fn label(self) -> &'static str {
        match self {
            Self::OneShot => "Play full sample",
            Self::NoteGated => "Stop with MIDI note",
        }
    }
}

#[derive(Debug, Clone)]
pub struct InstrumentSample {
    pub id: u64,
    pub name: String,
    pub sample_rate: u32,
    pub samples: Arc<[f32]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct InstrumentConfig {
    pub plugin: PluginKind,
    pub synth: SynthConfig,
    #[serde(default)]
    pub sample_id: Option<u64>,
    #[serde(default)]
    pub flux_id: Option<u64>,
    #[serde(default)]
    pub sample_playback_mode: SamplePlaybackMode,
}

impl Default for InstrumentConfig {
    fn default() -> Self {
        Self {
            plugin: PluginKind::OxideSynth,
            synth: SynthConfig::default(),
            sample_id: None,
            flux_id: None,
            sample_playback_mode: SamplePlaybackMode::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MidiEvent {
    pub start_beat: f64,
    pub end_beat: f64,
    pub pitch: u8,
    pub velocity: u8,
    pub track_idx: usize,
    pub gain: f32,
    pub instrument: InstrumentConfig,
    pub lane_idx: usize,
    pub pattern_id: Option<u64>,
    pub pattern_part_idx: Option<usize>,
}

pub fn compile_midi_events(arrangement: &Arrangement, patterns: &[MidiPattern]) -> Vec<MidiEvent> {
    let mut events = Vec::new();
    for clip in &arrangement.clips {
        if !arrangement.is_lane_enabled(clip.lane_idx) {
            continue;
        }
        match clip.kind {
            ArrangementClipKind::Midi => {
                if let Some(midi_clip) = &clip.midi_clip {
                    append_notes(
                        &mut events,
                        midi_clip.notes.iter(),
                        clip.start_beat,
                        clip.mixer_track_idx,
                        clip.midi_gain,
                        InstrumentConfig::default(),
                        clip.lane_idx,
                        None,
                        None,
                    );
                }
            }
            ArrangementClipKind::PatternClip => {
                let Some(pattern) = clip
                    .pattern_id
                    .and_then(|id| patterns.iter().find(|pattern| pattern.id == id))
                else {
                    continue;
                };
                for (part_idx, part) in pattern.parts.iter().enumerate() {
                    if !pattern.is_part_active(part_idx) {
                        continue;
                    }
                    append_notes(
                        &mut events,
                        part.midi_clip.notes.iter(),
                        clip.start_beat,
                        part.track_idx,
                        part.volume,
                        part.instrument,
                        clip.lane_idx,
                        Some(pattern.id),
                        Some(part_idx),
                    );
                }
            }
            ArrangementClipKind::Audio => {}
        }
    }
    events.sort_by(|left, right| left.start_beat.total_cmp(&right.start_beat));
    events
}

fn append_notes<'a>(
    events: &mut Vec<MidiEvent>,
    notes: impl Iterator<Item = &'a MidiNote>,
    clip_start: f64,
    track_idx: usize,
    gain: f32,
    instrument: InstrumentConfig,
    lane_idx: usize,
    pattern_id: Option<u64>,
    pattern_part_idx: Option<usize>,
) {
    if track_idx >= MAX_TRACKS || !gain.is_finite() || gain <= 0.0 {
        return;
    }
    events.extend(notes.filter_map(|note| {
        let start_beat = clip_start + note.start_beat;
        let end_beat = clip_start + note.end_beat();
        (start_beat.is_finite() && end_beat.is_finite() && end_beat > start_beat).then_some(
            MidiEvent {
                start_beat,
                end_beat,
                pitch: note.pitch,
                velocity: note.velocity,
                track_idx,
                gain: gain.clamp(0.0, 2.0),
                instrument,
                lane_idx,
                pattern_id,
                pattern_part_idx,
            },
        )
    }));
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SvfFilterState {
    pub ic1eq_l: f32,
    pub ic2eq_l: f32,
    pub ic1eq_r: f32,
    pub ic2eq_r: f32,
}

impl SvfFilterState {
    #[inline]
    pub fn process(
        &mut self,
        in_l: f32,
        in_r: f32,
        cutoff_hz: f32,
        resonance: f32,
        filter_type: FilterType,
        sample_rate: f32,
    ) -> (f32, f32) {
        let max_cutoff = (sample_rate * 0.48).min(20_000.0);
        let cutoff = cutoff_hz.clamp(20.0, max_cutoff);
        let q = resonance.clamp(0.5, 10.0);
        let g = (std::f32::consts::PI * cutoff / sample_rate).tan();
        let k = 1.0 / q;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;

        // Left Channel
        let v3_l = in_l - self.ic2eq_l;
        let v1_l = a1 * self.ic1eq_l + a2 * v3_l;
        let v2_l = self.ic2eq_l + a2 * self.ic1eq_l + a3 * v3_l;
        self.ic1eq_l = (2.0 * v1_l - self.ic1eq_l).clamp(-10.0, 10.0);
        self.ic2eq_l = (2.0 * v2_l - self.ic2eq_l).clamp(-10.0, 10.0);

        // Right Channel
        let v3_r = in_r - self.ic2eq_r;
        let v1_r = a1 * self.ic1eq_r + a2 * v3_r;
        let v2_r = self.ic2eq_r + a2 * self.ic1eq_r + a3 * v3_r;
        self.ic1eq_r = (2.0 * v1_r - self.ic1eq_r).clamp(-10.0, 10.0);
        self.ic2eq_r = (2.0 * v2_r - self.ic2eq_r).clamp(-10.0, 10.0);

        match filter_type {
            FilterType::LowPass => (v2_l, v2_r),
            FilterType::BandPass => (v1_l, v1_r),
            FilterType::HighPass => (in_l - k * v1_l - v2_l, in_r - k * v1_r - v2_r),
        }
    }

    #[inline]
    pub fn reset(&mut self) {
        self.ic1eq_l = 0.0;
        self.ic2eq_l = 0.0;
        self.ic1eq_r = 0.0;
        self.ic2eq_r = 0.0;
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SynthVoice {
    pub active: bool,
    pub event: MidiEvent,
    phases: [[f32; 4]; 4], // [oscillator_idx 0..4][unison_voice_idx 0..4]
    phase_increments: [[f32; 4]; 4],
    filter_state: SvfFilterState,
    sample_index: Option<usize>,
    sample_position: f64,
    sample_step: f64,
    sample_rate: f32,
    flux_voice: super::flux::FluxVoiceState,
}

impl Default for SynthVoice {
    fn default() -> Self {
        Self {
            active: false,
            event: MidiEvent {
                start_beat: 0.0,
                end_beat: 0.0,
                pitch: 60,
                velocity: 100,
                track_idx: 0,
                gain: 1.0,
                instrument: InstrumentConfig::default(),
                lane_idx: 0,
                pattern_id: None,
                pattern_part_idx: None,
            },
            phases: [[0.0; 4]; 4],
            phase_increments: [[0.0; 4]; 4],
            filter_state: SvfFilterState::default(),
            sample_index: None,
            sample_position: 0.0,
            sample_step: 1.0,
            sample_rate: 44_100.0,
            flux_voice: super::flux::FluxVoiceState::default(),
        }
    }
}

impl SynthVoice {
    pub fn start(
        &mut self,
        event: MidiEvent,
        sample_rate: f32,
        instrument_samples: &[InstrumentSample],
    ) {
        self.start_with_flux(event, sample_rate, instrument_samples, &[]);
    }

    pub fn start_with_flux(
        &mut self,
        event: MidiEvent,
        sample_rate: f32,
        instrument_samples: &[InstrumentSample],
        flux_samplers: &[super::flux::FluxSamplerState],
    ) {
        self.active = true;
        self.event = event;
        self.sample_rate = sample_rate;
        self.sample_position = 0.0;
        self.filter_state.reset();
        if event.instrument.plugin == PluginKind::FluxSampler {
            if !self.flux_voice.start(
                event.instrument.flux_id,
                event.pitch,
                None,
                sample_rate,
                flux_samplers,
            ) {
                self.active = false;
            }
            return;
        }
        self.sample_index = event.instrument.sample_id.and_then(|sample_id| {
            instrument_samples
                .iter()
                .position(|sample| sample.id == sample_id)
        });
        if let Some(sample) = self
            .sample_index
            .and_then(|index| instrument_samples.get(index))
        {
            self.sample_step = sample.sample_rate as f64 / sample_rate as f64
                * 2.0_f64.powf((event.pitch as f64 - 60.0) / 12.0);
        }

        let config = event.instrument.synth;
        let fundamental = 440.0 * 2.0_f32.powf((self.event.pitch as f32 - 69.0) / 12.0);

        for (osc_idx, oscillator) in config
            .oscillators
            .into_iter()
            .chain(std::iter::once(config.bass))
            .enumerate()
        {
            let base_freq = fundamental
                * 2.0_f32.powf(oscillator.semitones as f32 / 12.0)
                * 2.0_f32.powf(oscillator.detune_cents / 1200.0);

            let voices = oscillator.unison_voices.clamp(1, 4) as usize;
            for v in 0..4 {
                if v < voices {
                    let detune_factor = if voices == 1 {
                        1.0
                    } else {
                        let offset = (v as f32 / (voices - 1) as f32) * 2.0 - 1.0;
                        2.0_f32.powf((offset * oscillator.unison_detune) / 1200.0)
                    };
                    self.phase_increments[osc_idx][v] = (base_freq * detune_factor) / sample_rate;
                    self.phases[osc_idx][v] = (v as f32 * 0.25).fract();
                } else {
                    self.phase_increments[osc_idx][v] = 0.0;
                    self.phases[osc_idx][v] = 0.0;
                }
            }
        }
    }

    #[inline]
    fn compute_adsr(
        beat: f64,
        start_beat: f64,
        end_beat: f64,
        bpm: f64,
        adsr: AdsrConfig,
    ) -> f32 {
        let attack_beats = ((adsr.attack_ms as f64 / 1000.0) * (bpm / 60.0)).max(0.001);
        let decay_beats = ((adsr.decay_ms as f64 / 1000.0) * (bpm / 60.0)).max(0.001);
        let release_beats = ((adsr.release_ms as f64 / 1000.0) * (bpm / 60.0)).max(0.001);

        if beat < start_beat {
            0.0
        } else if beat < start_beat + attack_beats {
            ((beat - start_beat) / attack_beats).clamp(0.0, 1.0) as f32
        } else if beat <= end_beat {
            let decay_progress = ((beat - start_beat - attack_beats) / decay_beats).clamp(0.0, 1.0) as f32;
            1.0 + (adsr.sustain - 1.0) * decay_progress
        } else if beat <= end_beat + release_beats {
            let note_end_val = if end_beat < start_beat + attack_beats {
                ((end_beat - start_beat) / attack_beats).clamp(0.0, 1.0) as f32
            } else {
                let decay_progress = ((end_beat - start_beat - attack_beats) / decay_beats).clamp(0.0, 1.0) as f32;
                1.0 + (adsr.sustain - 1.0) * decay_progress
            };
            let release_progress = ((beat - end_beat) / release_beats).clamp(0.0, 1.0) as f32;
            (note_end_val * (1.0 - release_progress)).max(0.0)
        } else {
            0.0
        }
    }

    #[inline]
    pub fn sample(
        &mut self,
        instrument_samples: &[InstrumentSample],
        beat: f64,
        bpm: f64,
    ) -> (f32, f32) {
        self.sample_with_flux(instrument_samples, &[], beat, bpm)
    }

    #[inline]
    pub fn sample_with_flux(
        &mut self,
        instrument_samples: &[InstrumentSample],
        flux_samplers: &[super::flux::FluxSamplerState],
        beat: f64,
        bpm: f64,
    ) -> (f32, f32) {
        if !self.active {
            return (0.0, 0.0);
        }

        if self.event.instrument.plugin == PluginKind::AudioSampler {
            return self.sample_instrument(instrument_samples, beat, bpm);
        }
        if self.event.instrument.plugin == PluginKind::FluxSampler {
            let velocity = self.event.velocity as f32 / 127.0;
            let is_note_gated = self
                .flux_voice
                .flux_index
                .and_then(|idx| flux_samplers.get(idx))
                .map(|flux| flux.playback_mode == SamplePlaybackMode::NoteGated)
                .unwrap_or(false);
            if is_note_gated && beat >= self.event.end_beat {
                self.flux_voice.trigger_release();
            }
            let out = self.flux_voice.render_frame(
                flux_samplers,
                &mut self.filter_state,
                bpm,
                self.sample_rate,
                velocity * self.event.gain,
            );
            if self.flux_voice.finished {
                self.active = false;
            }
            return out;
        }

        let config = self.event.instrument.synth;
        let release_beats = ((config.amp_adsr.release_ms as f64 / 1000.0) * (bpm / 60.0)).max(0.005);
        if beat > self.event.end_beat + release_beats + 0.05 {
            self.active = false;
            return (0.0, 0.0);
        }
        if !config.enabled || self.event.track_idx >= MAX_TRACKS {
            return (0.0, 0.0);
        }

        let amp_env = Self::compute_adsr(beat, self.event.start_beat, self.event.end_beat, bpm, config.amp_adsr);
        if amp_env <= 1e-5 && beat > self.event.end_beat {
            self.active = false;
            return (0.0, 0.0);
        }

        let filter_env = Self::compute_adsr(beat, self.event.start_beat, self.event.end_beat, bpm, config.filter_adsr);
        let velocity = self.event.velocity as f32 / 127.0;

        let mut mix_l = 0.0f32;
        let mut mix_r = 0.0f32;
        let mut total_level = 0.0f32;

        let oscillators = config
            .oscillators
            .into_iter()
            .chain(std::iter::once(config.bass));

        for (osc_idx, oscillator) in oscillators.enumerate() {
            if oscillator.level <= 0.0 {
                continue;
            }
            let voices = oscillator.unison_voices.clamp(1, 4) as usize;
            let mut osc_l = 0.0f32;
            let mut osc_r = 0.0f32;

            for v in 0..voices {
                let phase = self.phases[osc_idx][v];
                let dt = self.phase_increments[osc_idx][v];
                let s = oscillator.waveform.sample_blep(phase, dt);

                let (pan_l, pan_r) = if voices > 1 {
                    let spread = (v as f32 / (voices - 1) as f32) * 2.0 - 1.0;
                    let p = spread * oscillator.stereo_spread;
                    ((1.0 - p) * 0.5, (1.0 + p) * 0.5)
                } else {
                    (0.5, 0.5)
                };

                osc_l += s * pan_l;
                osc_r += s * pan_r;
                self.phases[osc_idx][v] = (phase + dt).fract();
            }

            mix_l += (osc_l / voices as f32) * oscillator.level;
            mix_r += (osc_r / voices as f32) * oscillator.level;
            total_level += oscillator.level;
        }

        let norm = total_level.max(1.0);
        let mut sig_l = (mix_l / norm) * velocity * self.event.gain;
        let mut sig_r = (mix_r / norm) * velocity * self.event.gain;

        // Drive / Saturation stage
        if config.drive > 0.0 {
            let drive_gain = 1.0 + config.drive * 4.0;
            sig_l = (sig_l * drive_gain).tanh();
            sig_r = (sig_r * drive_gain).tanh();
        }

        // Resonant SVF Filter with envelope and key-tracking
        if config.filter.enabled {
            let key_semitones = (self.event.pitch as f32 - 60.0) * config.filter.key_tracking;
            let key_mult = 2.0_f32.powf(key_semitones / 12.0);
            let env_octaves = config.filter.env_amount * 4.0;
            let env_mult = 2.0_f32.powf(filter_env * env_octaves);
            let cutoff = config.filter.cutoff_hz * key_mult * env_mult;

            let (flt_l, flt_r) = self.filter_state.process(
                sig_l,
                sig_r,
                cutoff,
                config.filter.resonance,
                config.filter.filter_type,
                self.sample_rate.max(1000.0),
            );
            sig_l = flt_l;
            sig_r = flt_r;
        }

        (sig_l * amp_env, sig_r * amp_env)
    }

    #[inline]
    fn sample_instrument(
        &mut self,
        instrument_samples: &[InstrumentSample],
        beat: f64,
        bpm: f64,
    ) -> (f32, f32) {
        let Some(sample) = self
            .sample_index
            .and_then(|index| instrument_samples.get(index))
        else {
            let release_beats = (bpm / 600.0).clamp(0.005, 0.2);
            if beat > self.event.end_beat + release_beats {
                self.active = false;
                return (0.0, 0.0);
            }
            let attack_beats = (bpm / 6000.0).clamp(0.001, 0.05);
            let attack = ((beat - self.event.start_beat) / attack_beats).clamp(0.0, 1.0) as f32;
            let release = ((self.event.end_beat + release_beats - beat) / release_beats)
                .clamp(0.0, 1.0) as f32;
            let envelope = attack.min(release);
            let velocity = self.event.velocity as f32 / 127.0;
            let phase = self.phases[0][0];
            let tone = (phase * std::f32::consts::TAU).sin() * 0.4;
            self.phases[0][0] = (phase + self.phase_increments[0][0]).fract();
            let sample = tone * velocity * self.event.gain * envelope;
            return (sample, sample);
        };
        let frame_count = sample.samples.len() / 2;
        if self.sample_position >= frame_count as f64 {
            self.active = false;
            return (0.0, 0.0);
        }

        let release_beats = (bpm / 600.0).clamp(0.005, 0.2);
        if self.event.instrument.sample_playback_mode == SamplePlaybackMode::NoteGated
            && beat > self.event.end_beat + release_beats
        {
            self.active = false;
            return (0.0, 0.0);
        }

        let frame = self.sample_position as usize;
        let next_frame = (frame + 1).min(frame_count.saturating_sub(1));
        let fraction = (self.sample_position - frame as f64) as f32;
        let left = sample.samples[frame * 2]
            + (sample.samples[next_frame * 2] - sample.samples[frame * 2]) * fraction;
        let right = sample.samples[frame * 2 + 1]
            + (sample.samples[next_frame * 2 + 1] - sample.samples[frame * 2 + 1]) * fraction;
        let velocity = self.event.velocity as f32 / 127.0;
        let mut envelope = velocity * self.event.gain;
        let attack_frames = (sample.sample_rate as f32 * 0.003).max(1.0) as f64;
        envelope *= (self.sample_position / attack_frames).clamp(0.0, 1.0) as f32;
        if self.event.instrument.sample_playback_mode == SamplePlaybackMode::NoteGated
            && beat > self.event.end_beat
        {
            let remaining =
                ((self.event.end_beat + release_beats - beat) / release_beats).clamp(0.0, 1.0);
            envelope *= remaining as f32;
        }
        self.sample_position += self.sample_step;
        (left * envelope, right * envelope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{ArrangementClip, MidiClip};

    #[test]
    fn compile_midi_events_includes_playlist_midi_and_pattern_parts() {
        let mut midi = MidiClip::new("Lead", 4.0);
        midi.add_note(60, 0.5, 1.0, 100);
        let mut arrangement = Arrangement::new(4);
        let mut midi_clip = ArrangementClip::new_midi(0, "Lead", 0, 2.0, midi, (0, 0, 0));
        midi_clip.mixer_track_idx = 1;
        arrangement.add_clip(midi_clip);

        let mut pattern = MidiPattern::new(1, "Bassline");
        let mut bass = MidiClip::new("Bass", 4.0);
        bass.add_note(36, 0.0, 0.5, 110);
        pattern.add_part(2, bass).unwrap();
        pattern.parts[0].instrument.synth.oscillators[0].level = 0.3;
        arrangement.add_clip(ArrangementClip::new_pattern_clip(
            0,
            pattern.id,
            "Bassline",
            1,
            8.0,
            4.0,
            (0, 0, 0),
        ));

        let events = compile_midi_events(&arrangement, &[pattern]);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].start_beat, 2.5);
        assert_eq!(events[0].track_idx, 1);
        assert_eq!(events[1].start_beat, 8.0);
        assert_eq!(events[1].track_idx, 2);
        assert_eq!(events[1].instrument.synth.oscillators[0].level, 0.3);
    }

    #[test]
    fn disabled_playlist_lanes_and_pattern_parts_are_omitted_from_midi_events() {
        let mut midi = MidiClip::new("Lead", 4.0);
        midi.add_note(60, 0.0, 1.0, 100);
        let mut arrangement = Arrangement::new(4);
        arrangement.set_lane_enabled(0, false);
        arrangement.add_clip(ArrangementClip::new_midi(
            0,
            "Lead",
            0,
            0.0,
            midi.clone(),
            (0, 0, 0),
        ));
        let mut pattern = MidiPattern::new(1, "Muted part");
        pattern.add_part(0, midi).unwrap();
        pattern.parts[0].enabled = false;
        arrangement.add_clip(ArrangementClip::new_pattern_clip(
            0,
            pattern.id,
            "Muted part",
            1,
            0.0,
            4.0,
            (0, 0, 0),
        ));

        assert!(compile_midi_events(&arrangement, &[pattern]).is_empty());
    }

    #[test]
    fn oscillator_synth_generates_nonzero_samples() {
        let mut voice = SynthVoice::default();
        voice.start(
            MidiEvent {
                start_beat: 0.0,
                end_beat: 1.0,
                pitch: 60,
                velocity: 127,
                track_idx: 0,
                gain: 1.0,
                instrument: InstrumentConfig::default(),
                lane_idx: 0,
                pattern_id: None,
                pattern_part_idx: None,
            },
            44_100.0,
            &[],
        );
        let samples = (0..256)
            .map(|index| voice.sample(&[], index as f64 / 256.0, 120.0))
            .collect::<Vec<_>>();
        assert!(samples.iter().any(|sample| sample.0.abs() > 0.01));
        assert!(
            samples
                .iter()
                .all(|sample| sample.0.is_finite() && sample.1.is_finite())
        );
    }

    #[test]
    fn sampler_plays_full_sample_or_stops_with_midi_note() {
        let sample = InstrumentSample {
            id: 7,
            name: "test".into(),
            sample_rate: 1_000,
            samples: Arc::from(vec![0.5; 16]),
        };
        let samples = [sample];
        let make_event = |mode| MidiEvent {
            start_beat: 0.0,
            end_beat: 0.1,
            pitch: 60,
            velocity: 127,
            track_idx: 0,
            gain: 1.0,
                instrument: InstrumentConfig {
                    plugin: PluginKind::AudioSampler,
                    sample_id: Some(7),
                    sample_playback_mode: mode,
                    ..InstrumentConfig::default()
                },
                lane_idx: 0,
                pattern_id: None,
                pattern_part_idx: None,
            };

        let mut one_shot = SynthVoice::default();
        one_shot.start(make_event(SamplePlaybackMode::OneShot), 1_000.0, &samples);
        one_shot.sample(&samples, 1.0, 120.0);
        assert!(one_shot.sample(&samples, 1.0, 120.0).0 > 0.0);

        let mut gated = SynthVoice::default();
        gated.start(make_event(SamplePlaybackMode::NoteGated), 1_000.0, &samples);
        gated.sample(&samples, 1.0, 120.0);
        assert!(!gated.active);
    }

    #[test]
    fn disabled_synth_voice_generates_silence() {
        let mut voice = SynthVoice::default();
        let mut instrument = InstrumentConfig::default();
        instrument.synth.enabled = false;
        voice.start(
            MidiEvent {
                start_beat: 0.0,
                end_beat: 1.0,
                pitch: 60,
                velocity: 127,
                track_idx: 0,
                gain: 1.0,
                instrument,
                lane_idx: 0,
                pattern_id: None,
                pattern_part_idx: None,
            },
            44_100.0,
            &[],
        );
        let sample = voice.sample(&[], 0.5, 120.0);
        assert_eq!(sample, (0.0, 0.0));
    }

    #[test]
    fn plugin_differentiation_and_categorization() {
        assert_eq!(
            PluginKind::OxideSynth.category(),
            PluginCategory::Generative
        );
        assert!(PluginKind::OxideSynth.is_generative());
        assert!(!PluginKind::OxideSynth.is_effect());

        assert_eq!(
            PluginKind::AudioSampler.category(),
            PluginCategory::Generative
        );
        assert!(PluginKind::AudioSampler.is_generative());
        assert!(!PluginKind::AudioSampler.is_effect());

        let gen_plugin = DawPlugin::Generative(PluginKind::OxideSynth);
        assert_eq!(gen_plugin.category(), PluginCategory::Generative);
        assert!(gen_plugin.is_generative());
        assert!(!gen_plugin.is_effect());

        let effect_plugin = DawPlugin::Effect(EffectPluginKind::OxideLimiter);
        assert_eq!(effect_plugin.category(), PluginCategory::Effect);
        assert!(effect_plugin.is_effect());
        assert!(!effect_plugin.is_generative());
        assert_eq!(effect_plugin.label(), "Oxide Limiter");
    }

    #[test]
    fn adsr_envelope_amplitude_follows_expected_shape() {
        let sample_rate = 44_100.0;
        let bpm = 120.0; // 1 beat = 0.5s = 500ms
        let mut instrument = InstrumentConfig::default();
        instrument.synth.amp_adsr = AdsrConfig {
            attack_ms: 100.0,  // 0.2 beats
            decay_ms: 100.0,   // 0.2 beats
            sustain: 0.5,
            release_ms: 200.0, // 0.4 beats
        };
        // Disable filter and drive to isolate amp envelope
        instrument.synth.filter.enabled = false;
        instrument.synth.drive = 0.0;
        instrument.synth.oscillators[0] = OscillatorConfig {
            waveform: Waveform::Sine,
            semitones: 0,
            level: 1.0,
            detune_cents: 0.0,
            unison_voices: 1,
            unison_detune: 0.0,
            stereo_spread: 0.0,
        };
        instrument.synth.oscillators[1].level = 0.0;
        instrument.synth.oscillators[2].level = 0.0;
        instrument.synth.bass.level = 0.0;

        let mut voice = SynthVoice::default();
        voice.start(
            MidiEvent {
                start_beat: 0.0,
                end_beat: 1.0, // note off at 1.0 beat (500ms)
                pitch: 69,     // A4 (440 Hz)
                velocity: 127,
                track_idx: 0,
                gain: 1.0,
                instrument,
                lane_idx: 0,
                pattern_id: None,
                pattern_part_idx: None,
            },
            sample_rate,
            &[],
        );

        // At beat 0.0: envelope is 0.0
        let (s0_l, s0_r) = voice.sample(&[], 0.0, bpm);
        assert!(s0_l.abs() < 1e-4 && s0_r.abs() < 1e-4);

        // At peak of attack (beat 0.2): envelope is 1.0
        let mut max_attack_amp = 0.0f32;
        // Sample across a cycle near beat 0.2
        let samples_per_beat = (sample_rate as f64 * 60.0 / bpm) as usize;
        for i in 0..100 {
            let b = 0.2 + (i as f64 / samples_per_beat as f64);
            let (l, _) = voice.sample(&[], b, bpm);
            if l.abs() > max_attack_amp {
                max_attack_amp = l.abs();
            }
        }
        // 1 voice with stereo_spread 0 pans 0.5 to L and 0.5 to R.
        // Peak attack amplitude is 0.5 on each channel (1.0 total power across stereo).
        assert!(
            (max_attack_amp - 0.5).abs() < 0.05,
            "Expected attack peak ~0.5, got {max_attack_amp}"
        );

        // At sustain phase (beat 0.6): envelope is 0.5 * 0.5 = 0.25
        let mut max_sustain_amp = 0.0f32;
        for i in 0..100 {
            let b = 0.6 + (i as f64 / samples_per_beat as f64);
            let (l, _) = voice.sample(&[], b, bpm);
            if l.abs() > max_sustain_amp {
                max_sustain_amp = l.abs();
            }
        }
        assert!(
            (max_sustain_amp - 0.25).abs() < 0.05,
            "Expected sustain amplitude ~0.25, got {max_sustain_amp}"
        );

        // During release (beat 1.2, halfway through release of 0.4 beats): envelope is ~0.25 * 0.5 = 0.125
        let mut max_release_amp = 0.0f32;
        for i in 0..100 {
            let b = 1.2 + (i as f64 / samples_per_beat as f64);
            let (l, _) = voice.sample(&[], b, bpm);
            if l.abs() > max_release_amp {
                max_release_amp = l.abs();
            }
        }
        assert!(
            (max_release_amp - 0.125).abs() < 0.05,
            "Expected release amplitude ~0.125, got {max_release_amp}"
        );
    }

    #[test]
    fn note_on_off_silence_after_release() {
        let sample_rate = 44_100.0;
        let bpm = 120.0;
        let mut instrument = InstrumentConfig::default();
        instrument.synth.amp_adsr = AdsrConfig {
            attack_ms: 10.0,
            decay_ms: 20.0,
            sustain: 0.8,
            release_ms: 50.0, // 0.1 beats
        };

        let mut voice = SynthVoice::default();
        voice.start(
            MidiEvent {
                start_beat: 0.0,
                end_beat: 1.0,
                pitch: 60,
                velocity: 127,
                track_idx: 0,
                gain: 1.0,
                instrument,
                lane_idx: 0,
                pattern_id: None,
                pattern_part_idx: None,
            },
            sample_rate,
            &[],
        );

        // While sustained: non-zero
        let sustained = voice.sample(&[], 0.5, bpm);
        assert!(sustained.0.abs() > 0.001 || sustained.1.abs() > 0.001);

        // After release period (beat > end_beat + release_beats + margin): must decay to zero and deactivate
        let post_release = voice.sample(&[], 1.3, bpm);
        assert_eq!(post_release, (0.0, 0.0));
        assert!(!voice.active);
    }

    #[test]
    fn parameter_update_while_playing_continuity() {
        let sample_rate = 44_100.0;
        let bpm = 120.0;
        let mut instrument = InstrumentConfig::default();
        instrument.synth.filter.enabled = true;
        instrument.synth.filter.cutoff_hz = 500.0;

        let mut voice = SynthVoice::default();
        voice.start(
            MidiEvent {
                start_beat: 0.0,
                end_beat: 4.0,
                pitch: 60,
                velocity: 100,
                track_idx: 0,
                gain: 1.0,
                instrument,
                lane_idx: 0,
                pattern_id: None,
                pattern_part_idx: None,
            },
            sample_rate,
            &[],
        );

        let dt_beat = 1.0 / (sample_rate as f64 * 0.5); // per-sample beat increment at 120bpm
        let mut prev_sample = (0.0f32, 0.0f32);
        let mut max_delta = 0.0f32;

        for step in 0..1000 {
            let beat = 0.5 + step as f64 * dt_beat;
            // Dynamically change filter cutoff during playback
            if step == 500 {
                voice.event.instrument.synth.filter.cutoff_hz = 8000.0;
                voice.event.instrument.synth.filter.resonance = 3.0;
            }
            let (l, r) = voice.sample(&[], beat, bpm);
            assert!(l.is_finite() && r.is_finite());
            if step > 0 {
                let delta_l = (l - prev_sample.0).abs();
                let delta_r = (r - prev_sample.1).abs();
                max_delta = max_delta.max(delta_l).max(delta_r);
            }
            prev_sample = (l, r);
        }

        // Verify continuity: no huge clicks / NaN / infinities
        assert!(max_delta < 0.5, "Maximum step delta was too high: {max_delta}");
    }

    #[test]
    fn detune_and_unison_behavior_with_stereo_spread() {
        let sample_rate = 44_100.0;
        let bpm = 120.0;

        let mut mono_instrument = InstrumentConfig::default();
        mono_instrument.synth.filter.enabled = false;
        mono_instrument.synth.oscillators[0] = OscillatorConfig {
            waveform: Waveform::Saw,
            semitones: 0,
            level: 1.0,
            detune_cents: 0.0,
            unison_voices: 1,
            unison_detune: 0.0,
            stereo_spread: 0.0,
        };
        mono_instrument.synth.oscillators[1].level = 0.0;
        mono_instrument.synth.oscillators[2].level = 0.0;
        mono_instrument.synth.bass.level = 0.0;

        let mut mono_voice = SynthVoice::default();
        mono_voice.start(
            MidiEvent {
                start_beat: 0.0,
                end_beat: 1.0,
                pitch: 60,
                velocity: 127,
                track_idx: 0,
                gain: 1.0,
                instrument: mono_instrument,
                lane_idx: 0,
                pattern_id: None,
                pattern_part_idx: None,
            },
            sample_rate,
            &[],
        );

        // 1 voice with stereo_spread 0 => Left == Right
        for i in 100..200 {
            let b = i as f64 * 0.001;
            let (l, r) = mono_voice.sample(&[], b, bpm);
            assert!((l - r).abs() < 1e-5, "Mono voice should be identical on L and R");
        }

        let mut unison_instrument = InstrumentConfig::default();
        unison_instrument.synth.filter.enabled = false;
        unison_instrument.synth.oscillators[0] = OscillatorConfig {
            waveform: Waveform::Saw,
            semitones: 0,
            level: 1.0,
            detune_cents: 0.0,
            unison_voices: 4,
            unison_detune: 20.0,
            stereo_spread: 1.0, // Full stereo spread
        };
        unison_instrument.synth.oscillators[1].level = 0.0;
        unison_instrument.synth.oscillators[2].level = 0.0;
        unison_instrument.synth.bass.level = 0.0;

        let mut unison_voice = SynthVoice::default();
        unison_voice.start(
            MidiEvent {
                start_beat: 0.0,
                end_beat: 1.0,
                pitch: 60,
                velocity: 127,
                track_idx: 0,
                gain: 1.0,
                instrument: unison_instrument,
                lane_idx: 0,
                pattern_id: None,
                pattern_part_idx: None,
            },
            sample_rate,
            &[],
        );

        let mut sum_diff_sq = 0.0f32;
        let count = 500;
        for i in 100..(100 + count) {
            let b = i as f64 * 0.001;
            let (l, r) = unison_voice.sample(&[], b, bpm);
            sum_diff_sq += (l - r).powi(2);
        }
        let rms_diff = (sum_diff_sq / count as f32).sqrt();
        assert!(
            rms_diff > 0.05,
            "Unison voices with stereo spread must produce measurable L/R difference, got RMS diff {rms_diff}"
        );
    }
}
