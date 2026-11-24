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
    pub const ALL_GENERATIVE: [DawPlugin; 2] = [
        DawPlugin::Generative(PluginKind::OxideSynth),
        DawPlugin::Generative(PluginKind::AudioSampler),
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
}

impl Waveform {
    pub const ALL: [Self; 4] = [Self::Sine, Self::Triangle, Self::Saw, Self::Square];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sine => "Sine",
            Self::Triangle => "Triangle",
            Self::Saw => "Saw",
            Self::Square => "Square",
        }
    }

    fn sample(self, phase: f32) -> f32 {
        match self {
            Self::Sine => (phase * std::f32::consts::TAU).sin(),
            Self::Triangle => 1.0 - 4.0 * (phase - 0.5).abs(),
            Self::Saw => phase.mul_add(2.0, -1.0),
            Self::Square => {
                if phase < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OscillatorConfig {
    pub waveform: Waveform,
    pub semitones: i8,
    pub level: f32,
}

impl Default for OscillatorConfig {
    fn default() -> Self {
        Self {
            waveform: Waveform::Sine,
            semitones: 0,
            level: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SynthConfig {
    pub enabled: bool,
    pub oscillators: [OscillatorConfig; 3],
    pub bass: OscillatorConfig,
}

impl Default for SynthConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            oscillators: [
                OscillatorConfig {
                    waveform: Waveform::Saw,
                    semitones: 0,
                    level: 0.55,
                },
                OscillatorConfig {
                    waveform: Waveform::Square,
                    semitones: 0,
                    level: 0.2,
                },
                OscillatorConfig {
                    waveform: Waveform::Sine,
                    semitones: 12,
                    level: 0.15,
                },
            ],
            bass: OscillatorConfig {
                waveform: Waveform::Sine,
                semitones: -12,
                level: 0.45,
            },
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
        }
    }

    pub fn is_valid(&self) -> bool {
        self.oscillators
            .iter()
            .chain(std::iter::once(&self.bass))
            .all(|oscillator| {
                (-24..=24).contains(&oscillator.semitones)
                    && oscillator.level.is_finite()
                    && (0.0..=1.0).contains(&oscillator.level)
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PluginKind {
    #[default]
    OxideSynth,
    AudioSampler,
}

impl PluginKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::OxideSynth => "Oxide Synth",
            Self::AudioSampler => "Audio Sampler",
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
                "Multi-oscillator generative synthesizer with subtractive oscillators"
            }
            Self::AudioSampler => {
                "Generative sampler playing back and pitch-tracking loaded audio samples"
            }
        }
    }

    pub const ALL: [Self; 2] = [Self::OxideSynth, Self::AudioSampler];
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
    pub sample_playback_mode: SamplePlaybackMode,
}

impl Default for InstrumentConfig {
    fn default() -> Self {
        Self {
            plugin: PluginKind::OxideSynth,
            synth: SynthConfig::default(),
            sample_id: None,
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
}

pub fn compile_midi_events(arrangement: &Arrangement, patterns: &[MidiPattern]) -> Vec<MidiEvent> {
    let mut events = Vec::new();
    for clip in &arrangement.clips {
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
                    );
                }
            }
            ArrangementClipKind::Pattern => {
                let Some(pattern) = clip
                    .pattern_id
                    .and_then(|id| patterns.iter().find(|pattern| pattern.id == id))
                else {
                    continue;
                };
                for part in &pattern.parts {
                    append_notes(
                        &mut events,
                        part.midi_clip.notes.iter(),
                        clip.start_beat,
                        part.track_idx,
                        part.volume,
                        part.instrument,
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
            },
        )
    }));
}

#[derive(Clone, Copy)]
pub(crate) struct SynthVoice {
    pub active: bool,
    pub event: MidiEvent,
    phases: [f32; 4],
    phase_increments: [f32; 4],
    sample_index: Option<usize>,
    sample_position: f64,
    sample_step: f64,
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
            },
            phases: [0.0; 4],
            phase_increments: [0.0; 4],
            sample_index: None,
            sample_position: 0.0,
            sample_step: 1.0,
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
        self.active = true;
        self.event = event;
        self.phases = [0.0; 4];
        self.sample_position = 0.0;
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
        for (index, oscillator) in config
            .oscillators
            .into_iter()
            .chain(std::iter::once(config.bass))
            .enumerate()
        {
            let frequency = fundamental * 2.0_f32.powf(oscillator.semitones as f32 / 12.0);
            self.phase_increments[index] = frequency / sample_rate;
        }
    }

    pub fn sample(
        &mut self,
        instrument_samples: &[InstrumentSample],
        beat: f64,
        bpm: f64,
    ) -> (f32, f32) {
        if !self.active {
            return (0.0, 0.0);
        }

        if self.event.instrument.plugin == PluginKind::AudioSampler {
            return self.sample_instrument(instrument_samples, beat, bpm);
        }

        let config = self.event.instrument.synth;
        let release_beats = (bpm / 600.0).clamp(0.005, 0.2);
        if beat > self.event.end_beat + release_beats {
            self.active = false;
            return (0.0, 0.0);
        }
        if !config.enabled || self.event.track_idx >= MAX_TRACKS {
            return (0.0, 0.0);
        }
        let attack_beats = (bpm / 6000.0).clamp(0.001, 0.05);
        let attack = ((beat - self.event.start_beat) / attack_beats).clamp(0.0, 1.0) as f32;
        let release =
            ((self.event.end_beat + release_beats - beat) / release_beats).clamp(0.0, 1.0) as f32;
        let envelope = attack.min(release);
        let velocity = self.event.velocity as f32 / 127.0;
        let oscillators = config
            .oscillators
            .into_iter()
            .chain(std::iter::once(config.bass));
        let mut mixed = 0.0;
        let mut total_level = 0.0;
        for (index, oscillator) in oscillators.enumerate() {
            let phase = self.phases[index];
            mixed += oscillator.waveform.sample(phase) * oscillator.level;
            total_level += oscillator.level;
            self.phases[index] = (phase + self.phase_increments[index]).fract();
        }
        let normalization = total_level.max(1.0);
        let sample = mixed / normalization * velocity * self.event.gain * envelope;
        (sample, sample)
    }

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
            let phase = self.phases[0];
            let tone = (phase * std::f32::consts::TAU).sin() * 0.4;
            self.phases[0] = (phase + self.phase_increments[0]).fract();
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
        arrangement.add_clip(ArrangementClip::new_pattern(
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
}
