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

    pub fn add_note(&mut self, pitch: u8, start_beat: f64, duration_beats: f64, velocity: u8) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.notes
            .push(MidiNote::new(id, pitch, start_beat, duration_beats, velocity));
        id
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
}
