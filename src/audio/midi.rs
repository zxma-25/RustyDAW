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
}
