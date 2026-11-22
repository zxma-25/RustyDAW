use midly::{
    Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind,
    num::{u4, u7, u15, u24, u28},
};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MidiNote {
    pub id: u64,
    pub pitch: u8,           // 0 to 127 (60 = C4 Middle C)
    pub start_beat: f64,     // Start position in musical beats (e.g. 0.0, 1.5)
    pub duration_beats: f64, // Duration in beats (e.g. 1.0, 0.5)
    pub velocity: u8,        // 1 to 127
}

impl MidiNote {
    pub fn new(id: u64, pitch: u8, start_beat: f64, duration_beats: f64, velocity: u8) -> Self {
        Self {
            id,
            pitch: pitch.clamp(0, 127),
            start_beat: start_beat.max(0.0),
            duration_beats: duration_beats.max(0.0625), // Min 1/64th note
            velocity: velocity.clamp(1, 127),
        }
    }

    pub fn end_beat(&self) -> f64 {
        self.start_beat + self.duration_beats
    }

    /// Converts MIDI note pitch (0-127) to frequency in Hz (A4 440 Hz = 69)
    #[inline]
    pub fn pitch_to_freq(pitch: u8) -> f32 {
        440.0 * 2.0f32.powf((pitch as f32 - 69.0) / 12.0)
    }

    /// Pitch name e.g. "C4", "F#3"
    pub fn pitch_name(pitch: u8) -> String {
        const NOTE_NAMES: [&str; 12] = [
            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
        ];
        let note_idx = (pitch % 12) as usize;
        let octave = (pitch / 12) as i32 - 1;
        format!("{}{}", NOTE_NAMES[note_idx], octave)
    }

    /// Returns true if this pitch corresponds to a black key on a piano
    pub fn is_black_key(pitch: u8) -> bool {
        matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MidiClip {
    pub name: String,
    pub length_beats: f64,
    pub notes: Vec<MidiNote>,
    next_id: u64,
}

impl MidiClip {
    pub fn new(name: impl Into<String>, length_beats: f64) -> Self {
        Self {
            name: name.into(),
            length_beats: length_beats.max(4.0),
            notes: Vec::new(),
            next_id: 1,
        }
    }

    pub fn add_note(
        &mut self,
        pitch: u8,
        start_beat: f64,
        duration_beats: f64,
        velocity: u8,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.notes.push(MidiNote::new(
            id,
            pitch,
            start_beat,
            duration_beats,
            velocity,
        ));
        id
    }

    pub(crate) fn ensure_next_id(&mut self, next_id: u64) {
        self.next_id = self.next_id.max(next_id);
    }

    pub fn remove_note(&mut self, id: u64) {
        self.notes.retain(|n| n.id != id);
    }

    /// Clear all notes from this clip
    pub fn clear(&mut self) {
        self.notes.clear();
    }

    /// Set total length in musical beats (min 1 beat)
    pub fn set_length_beats(&mut self, length_beats: f64) {
        self.length_beats = length_beats.max(1.0);
    }

    /// Quantize all note start times to the given grid beat interval (e.g. 0.25 for 1/16th)
    pub fn quantize(&mut self, grid_beats: f64) {
        if grid_beats <= 0.001 {
            return;
        }
        for note in &mut self.notes {
            let snapped = (note.start_beat / grid_beats).round() * grid_beats;
            note.start_beat = snapped.max(0.0);
        }
    }

    /// Transpose all notes up or down by the specified semitone count (clamped to 0..127)
    pub fn transpose(&mut self, semitones: i8) {
        for note in &mut self.notes {
            let new_pitch = (note.pitch as i16 + semitones as i16).clamp(0, 127) as u8;
            note.pitch = new_pitch;
        }
    }

    /// Duplicate the clip content, doubling length and copying existing notes to the second half
    pub fn duplicate_loop(&mut self) {
        let old_length = self.length_beats;
        let mut new_notes = Vec::new();
        for note in &self.notes {
            let id = self.next_id;
            self.next_id += 1;
            let mut cloned = *note;
            cloned.id = id;
            cloned.start_beat += old_length;
            new_notes.push(cloned);
        }
        self.notes.extend(new_notes);
        self.length_beats *= 2.0;
    }

    /// Find note matching pitch and containing the given beat position
    #[allow(dead_code)]
    pub fn find_note_at(&self, beat: f64, pitch: u8) -> Option<u64> {
        self.notes
            .iter()
            .find(|n| n.pitch == pitch && beat >= n.start_beat && beat < n.end_beat())
            .map(|n| n.id)
    }

    /// Find mutable reference to a note by its ID
    pub fn find_note_mut(&mut self, id: u64) -> Option<&mut MidiNote> {
        self.notes.iter_mut().find(|n| n.id == id)
    }

    /// Sort notes chronologically by start beat
    pub fn sort_notes(&mut self) {
        self.notes.sort_by(|a, b| {
            a.start_beat
                .partial_cmp(&b.start_beat)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }

    pub fn from_standard_midi(
        name: impl Into<String>,
        bytes: &[u8],
    ) -> Result<(Self, f64), String> {
        let smf = Smf::parse(bytes).map_err(|error| format!("Invalid MIDI file: {error}"))?;
        let ticks_per_beat = match smf.header.timing {
            Timing::Metrical(ppq) if ppq.as_int() > 0 => ppq.as_int() as u64,
            Timing::Metrical(_) => {
                return Err("MIDI file has an invalid ticks-per-beat value.".into());
            }
            Timing::Timecode(_, _) => {
                return Err(
                    "SMPTE timecode MIDI files are not supported; use metrical timing.".into(),
                );
            }
        };

        let mut tempo = None;
        let mut imported_notes = Vec::new();
        let mut end_tick = 0u64;

        for track in &smf.tracks {
            let mut tick = 0u64;
            let mut active: BTreeMap<(u8, u8), Vec<(u64, u8)>> = BTreeMap::new();

            for event in track {
                tick = tick.saturating_add(event.delta.as_int() as u64);
                end_tick = end_tick.max(tick);

                match event.kind {
                    TrackEventKind::Meta(MetaMessage::Tempo(micros_per_beat))
                        if micros_per_beat.as_int() > 0 =>
                    {
                        if tempo.is_none_or(|(tempo_tick, _)| tick < tempo_tick) {
                            tempo = Some((tick, micros_per_beat.as_int()));
                        }
                    }
                    TrackEventKind::Midi {
                        channel,
                        message: MidiMessage::NoteOn { key, vel },
                    } if vel.as_int() > 0 => {
                        active
                            .entry((channel.as_int(), key.as_int()))
                            .or_default()
                            .push((tick, vel.as_int()));
                    }
                    TrackEventKind::Midi {
                        channel,
                        message: MidiMessage::NoteOff { key, .. },
                    }
                    | TrackEventKind::Midi {
                        channel,
                        message: MidiMessage::NoteOn { key, vel: _ },
                    } => {
                        let note_key = (channel.as_int(), key.as_int());
                        if let Some(starts) = active.get_mut(&note_key) {
                            if !starts.is_empty() {
                                let (start_tick, velocity) = starts.remove(0);
                                imported_notes.push((
                                    start_tick,
                                    tick.max(start_tick.saturating_add(1)),
                                    key.as_int(),
                                    velocity,
                                ));
                            }
                            if starts.is_empty() {
                                active.remove(&note_key);
                            }
                        }
                    }
                    _ => {}
                }
            }

            for ((_, pitch), starts) in active {
                for (start_tick, velocity) in starts {
                    imported_notes.push((
                        start_tick,
                        tick.max(start_tick.saturating_add(ticks_per_beat)),
                        pitch,
                        velocity,
                    ));
                }
            }
        }

        imported_notes.sort_by_key(|note| note.0);
        let tempo_bpm = tempo
            .filter(|(_, micros)| *micros > 0)
            .map(|(_, micros)| (60_000_000.0 / micros as f64).clamp(20.0, 400.0))
            .unwrap_or(120.0);
        let final_tick = imported_notes
            .iter()
            .map(|note| note.1)
            .max()
            .unwrap_or(0)
            .max(end_tick);
        let mut clip = Self::new(name, (final_tick as f64 / ticks_per_beat as f64).max(4.0));
        for (start_tick, end_tick, pitch, velocity) in imported_notes {
            clip.add_note(
                pitch,
                start_tick as f64 / ticks_per_beat as f64,
                (end_tick - start_tick) as f64 / ticks_per_beat as f64,
                velocity,
            );
        }

        Ok((clip, tempo_bpm))
    }

    pub fn to_standard_midi(&self, tempo_bpm: f64) -> Result<Vec<u8>, String> {
        const TICKS_PER_BEAT: u64 = 480;
        const MAX_DELTA: u64 = (1 << 28) - 1;
        let micros_per_beat = (60_000_000.0 / tempo_bpm.clamp(20.0, 400.0))
            .round()
            .clamp(1.0, 0xFF_FFFF as f64) as u32;
        let mut events = vec![TrackEvent {
            delta: u28::new(0),
            kind: TrackEventKind::Meta(MetaMessage::Tempo(u24::new(micros_per_beat))),
        }];

        let mut note_events = Vec::with_capacity(self.notes.len() * 2);
        for note in &self.notes {
            let start = (note.start_beat.max(0.0) * TICKS_PER_BEAT as f64)
                .round()
                .min(MAX_DELTA as f64) as u64;
            let end = (note
                .end_beat()
                .max(note.start_beat + 1.0 / TICKS_PER_BEAT as f64)
                * TICKS_PER_BEAT as f64)
                .round()
                .min(MAX_DELTA as f64) as u64;
            note_events.push((start, true, note.pitch, note.velocity));
            note_events.push((end.max(start + 1), false, note.pitch, note.velocity));
        }
        note_events.sort_by_key(|(tick, is_on, _, _)| (*tick, *is_on));

        let mut previous_tick = 0u64;
        for (tick, is_on, pitch, velocity) in note_events {
            let delta = tick.saturating_sub(previous_tick).min(MAX_DELTA) as u32;
            previous_tick = tick;
            let message = if is_on {
                MidiMessage::NoteOn {
                    key: u7::new(pitch.min(127)),
                    vel: u7::new(velocity.clamp(1, 127)),
                }
            } else {
                MidiMessage::NoteOff {
                    key: u7::new(pitch.min(127)),
                    vel: u7::new(0),
                }
            };
            events.push(TrackEvent {
                delta: u28::new(delta),
                kind: TrackEventKind::Midi {
                    channel: u4::new(0),
                    message,
                },
            });
        }
        let clip_end_tick = (self.length_beats.max(0.0) * TICKS_PER_BEAT as f64)
            .round()
            .min(MAX_DELTA as f64) as u64;
        events.push(TrackEvent {
            delta: u28::new(clip_end_tick.saturating_sub(previous_tick).min(MAX_DELTA) as u32),
            kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
        });

        let smf = Smf {
            header: Header::new(
                Format::SingleTrack,
                Timing::Metrical(u15::new(TICKS_PER_BEAT as u16)),
            ),
            tracks: vec![events],
        };
        let mut bytes = Vec::new();
        smf.write_std(&mut bytes)
            .map_err(|error| format!("Failed to encode MIDI file: {error}"))?;
        Ok(bytes)
    }

    /// Generates a pleasant melodic demo chord progression & arpeggio
    pub fn generate_demo_arpeggio() -> Self {
        let mut clip = Self::new("Synth Arp (C Minor)", 16.0); // 4 bars in 4/4

        // Cm -> Ab -> Fm -> G
        let bar_chords: [[u8; 3]; 4] = [
            [60, 63, 67], // C4, Eb4, G4 (Cm)
            [56, 60, 63], // Ab3, C4, Eb4 (Ab)
            [53, 56, 60], // F3, Ab3, C4 (Fm)
            [55, 59, 62], // G3, B3, D4 (G)
        ];

        for (bar_idx, chord) in bar_chords.iter().enumerate() {
            let bar_start = bar_idx as f64 * 4.0;
            // 8 eighth-notes per bar arpeggiating up and down
            let pattern = [0, 1, 2, 1, 2, 1, 2, 0];
            for (step, &note_idx) in pattern.iter().enumerate() {
                let start = bar_start + step as f64 * 0.5;
                let pitch = chord[note_idx];
                let vel = if step % 2 == 0 { 110 } else { 85 };
                clip.add_note(pitch, start, 0.45, vel);
            }

            // Sustained bass root note
            clip.add_note(chord[0] - 12, bar_start, 3.8, 100);
        }

        clip
    }

    /// Generates a driving bassline progression (Cm -> Ab -> Fm -> G)
    pub fn generate_demo_bassline() -> Self {
        let mut clip = Self::new("Synth Bass Groove", 16.0); // 4 bars = 16 beats
        let root_notes = [36, 32, 29, 31]; // C2, Ab1, F1, G1

        for (bar_idx, &root) in root_notes.iter().enumerate() {
            let bar_start = bar_idx as f64 * 4.0;
            // Rhythmic pattern: Root on 1, octave bounce on 2.5, root on 3, 3.5, octave on 4
            clip.add_note(root, bar_start + 0.0, 0.75, 115);
            clip.add_note(root, bar_start + 1.0, 0.45, 95);
            clip.add_note(root + 12, bar_start + 1.5, 0.45, 110);
            clip.add_note(root, bar_start + 2.0, 0.45, 105);
            clip.add_note(root, bar_start + 2.5, 0.45, 100);
            clip.add_note(root + 12, bar_start + 3.0, 0.45, 110);
            clip.add_note(root + 7, bar_start + 3.5, 0.45, 100); // 5th passing tone
        }

        clip
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_midi_clip_basic_operations() {
        let mut clip = MidiClip::new("Test Clip", 8.0);
        assert_eq!(clip.notes.len(), 0);
        assert_eq!(clip.length_beats, 8.0);

        let id1 = clip.add_note(60, 0.0, 1.0, 100);
        let id2 = clip.add_note(64, 1.0, 0.5, 90);
        assert_eq!(clip.notes.len(), 2);

        assert_eq!(clip.find_note_at(0.5, 60), Some(id1));
        assert_eq!(clip.find_note_at(1.2, 64), Some(id2));
        assert_eq!(clip.find_note_at(0.5, 64), None);

        clip.remove_note(id1);
        assert_eq!(clip.notes.len(), 1);
        assert_eq!(clip.find_note_at(0.5, 60), None);

        clip.clear();
        assert_eq!(clip.notes.len(), 0);
    }

    #[test]
    fn test_midi_quantize() {
        let mut clip = MidiClip::new("Quantize Test", 4.0);
        clip.add_note(60, 0.23, 1.0, 100);
        clip.add_note(62, 0.77, 1.0, 100);

        // Quantize to 1/4 beat (0.25)
        clip.quantize(0.25);
        assert!((clip.notes[0].start_beat - 0.25).abs() < 1e-4);
        assert!((clip.notes[1].start_beat - 0.75).abs() < 1e-4);
    }

    #[test]
    fn test_midi_transpose() {
        let mut clip = MidiClip::new("Transpose Test", 4.0);
        clip.add_note(60, 0.0, 1.0, 100); // C4
        clip.transpose(2); // D4 (62)
        assert_eq!(clip.notes[0].pitch, 62);

        clip.transpose(-12); // D3 (50)
        assert_eq!(clip.notes[0].pitch, 50);

        // Test clamping bounds
        clip.transpose(-100);
        assert_eq!(clip.notes[0].pitch, 0);
        clip.transpose(127);
        assert_eq!(clip.notes[0].pitch, 127);
    }

    #[test]
    fn test_midi_duplicate_loop() {
        let mut clip = MidiClip::new("Loop Test", 4.0);
        clip.add_note(60, 0.0, 1.0, 100);
        clip.add_note(64, 2.0, 1.0, 100);

        clip.duplicate_loop();
        assert_eq!(clip.length_beats, 8.0);
        assert_eq!(clip.notes.len(), 4);

        assert!((clip.notes[2].start_beat - 4.0).abs() < 1e-4);
        assert!((clip.notes[3].start_beat - 6.0).abs() < 1e-4);
        assert_eq!(clip.notes[2].pitch, 60);
        assert_eq!(clip.notes[3].pitch, 64);
    }

    #[test]
    fn test_pitch_conversions() {
        assert_eq!(MidiNote::pitch_name(60), "C4");
        assert_eq!(MidiNote::pitch_name(69), "A4");
        assert_eq!(MidiNote::pitch_name(61), "C#4");
        assert!(!MidiNote::is_black_key(60));
        assert!(MidiNote::is_black_key(61));

        let freq_a4 = MidiNote::pitch_to_freq(69);
        assert!((freq_a4 - 440.0).abs() < 0.01);
    }

    #[test]
    fn standard_midi_round_trip_preserves_notes_clip_length_and_tempo() {
        let mut clip = MidiClip::new("Round Trip", 12.0);
        clip.add_note(60, 0.5, 1.25, 101);
        clip.add_note(44, 8.0, 0.5, 77);

        let bytes = clip.to_standard_midi(123.0).unwrap();
        let (imported, bpm) = MidiClip::from_standard_midi("Imported", &bytes).unwrap();

        assert_eq!(imported.notes.len(), 2);
        assert_eq!(imported.notes[0].pitch, 60);
        assert_eq!(imported.notes[0].velocity, 101);
        assert!((imported.notes[0].start_beat - 0.5).abs() < 1e-4);
        assert!((imported.notes[0].duration_beats - 1.25).abs() < 1e-4);
        assert_eq!(imported.notes[1].pitch, 44);
        assert!((imported.length_beats - 12.0).abs() < 1e-4);
        assert!((bpm - 123.0).abs() < 0.01);
    }

    #[test]
    fn standard_midi_import_rejects_malformed_files() {
        assert!(MidiClip::from_standard_midi("Invalid", b"not a midi file").is_err());
    }

    #[test]
    fn standard_midi_import_merges_tracks_and_uses_earliest_tempo() {
        let track_one = vec![
            TrackEvent {
                delta: u28::new(0),
                kind: TrackEventKind::Midi {
                    channel: u4::new(0),
                    message: MidiMessage::NoteOn {
                        key: u7::new(60),
                        vel: u7::new(90),
                    },
                },
            },
            TrackEvent {
                delta: u28::new(480),
                kind: TrackEventKind::Midi {
                    channel: u4::new(0),
                    message: MidiMessage::NoteOn {
                        key: u7::new(60),
                        vel: u7::new(0),
                    },
                },
            },
            TrackEvent {
                delta: u28::new(0),
                kind: TrackEventKind::Meta(MetaMessage::Tempo(u24::new(600_000))),
            },
            TrackEvent {
                delta: u28::new(0),
                kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
            },
        ];
        let track_two = vec![
            TrackEvent {
                delta: u28::new(0),
                kind: TrackEventKind::Meta(MetaMessage::Tempo(u24::new(500_000))),
            },
            TrackEvent {
                delta: u28::new(0),
                kind: TrackEventKind::Midi {
                    channel: u4::new(1),
                    message: MidiMessage::NoteOn {
                        key: u7::new(67),
                        vel: u7::new(75),
                    },
                },
            },
            TrackEvent {
                delta: u28::new(480),
                kind: TrackEventKind::Midi {
                    channel: u4::new(1),
                    message: MidiMessage::NoteOff {
                        key: u7::new(67),
                        vel: u7::new(0),
                    },
                },
            },
            TrackEvent {
                delta: u28::new(0),
                kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
            },
        ];
        let smf = Smf {
            header: Header::new(Format::Parallel, Timing::Metrical(u15::new(480))),
            tracks: vec![track_one, track_two],
        };
        let mut bytes = Vec::new();
        smf.write_std(&mut bytes).unwrap();

        let (clip, bpm) = MidiClip::from_standard_midi("Tracks", &bytes).unwrap();

        assert_eq!(clip.notes.len(), 2);
        assert_eq!(clip.notes[0].pitch, 60);
        assert_eq!(clip.notes[0].velocity, 90);
        assert!((clip.notes[0].duration_beats - 1.0).abs() < 1e-4);
        assert_eq!(clip.notes[1].pitch, 67);
        assert!((clip.notes[1].duration_beats - 1.0).abs() < 1e-4);
        assert!((bpm - 120.0).abs() < 0.01);
    }
}
