use super::arrangement::{Arrangement, ArrangementClipKind};
use super::midi::MidiNote;
use super::pattern::MidiPattern;
use super::track::MAX_TRACKS;
use serde::{Deserialize, Serialize};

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
}

impl PluginKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::OxideSynth => "Oxide Synth",
        }
    }

    pub const ALL: [Self; 1] = [Self::OxideSynth];
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct InstrumentConfig {
    pub plugin: PluginKind,
    pub synth: SynthConfig,
}

impl Default for InstrumentConfig {
    fn default() -> Self {
        Self {
            plugin: PluginKind::OxideSynth,
            synth: SynthConfig::default(),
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
        }
    }
}

impl SynthVoice {
    pub fn start(&mut self, event: MidiEvent, sample_rate: f32) {
        self.active = true;
        self.event = event;
        self.phases = [0.0; 4];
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

    pub fn sample(&mut self, config: SynthConfig, beat: f64, bpm: f64) -> f32 {
        if !self.active {
            return 0.0;
        }

        let release_beats = (bpm / 600.0).clamp(0.005, 0.2);
        if beat > self.event.end_beat + release_beats {
            self.active = false;
            return 0.0;
        }
        if !config.enabled || self.event.track_idx >= MAX_TRACKS {
            return 0.0;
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
        mixed / normalization * velocity * self.event.gain * envelope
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
        );
        let config = InstrumentConfig::default().synth;
        let samples = (0..256)
            .map(|index| voice.sample(config, index as f64 / 256.0, 120.0))
            .collect::<Vec<_>>();
        assert!(samples.iter().any(|sample| sample.abs() > 0.01));
        assert!(samples.iter().all(|sample| sample.is_finite()));
    }
}
