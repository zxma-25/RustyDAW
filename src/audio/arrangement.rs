use super::clip::AudioClip;
use super::midi::MidiClip;
use std::sync::Arc;

pub const DEFAULT_ARRANGEMENT_LANES: usize = 4;
pub const MAX_ARRANGEMENT_LANES: usize = 64;

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrangementClipKind {
    Audio,
    Midi,
    PatternClip,
}

#[allow(dead_code)]
impl ArrangementClipKind {
    pub fn label(&self) -> &'static str {
        match self {
            ArrangementClipKind::Audio => "AUDIO",
            ArrangementClipKind::Midi => "MIDI",
            ArrangementClipKind::PatternClip => "PATTERN CLIP",
        }
    }
}

/// Snap grid resolution for arrangement positioning and trimming
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapGrid {
    Bar1,
    HalfBar,
    Beat1,
    BeatHalf,
    BeatQuarter,
    BeatEighth,
    Off,
}

impl SnapGrid {
    pub const ALL: [SnapGrid; 7] = [
        SnapGrid::Bar1,
        SnapGrid::HalfBar,
        SnapGrid::Beat1,
        SnapGrid::BeatHalf,
        SnapGrid::BeatQuarter,
        SnapGrid::BeatEighth,
        SnapGrid::Off,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            SnapGrid::Bar1 => "1 Bar",
            SnapGrid::HalfBar => "1/2 Bar",
            SnapGrid::Beat1 => "1 Beat (1/4)",
            SnapGrid::BeatHalf => "1/2 Beat (1/8)",
            SnapGrid::BeatQuarter => "1/4 Beat (1/16)",
            SnapGrid::BeatEighth => "1/8 Beat (1/32)",
            SnapGrid::Off => "Free (No Snap)",
        }
    }

    pub fn step_beats(&self) -> f64 {
        match self {
            SnapGrid::Bar1 => 4.0,
            SnapGrid::HalfBar => 2.0,
            SnapGrid::Beat1 => 1.0,
            SnapGrid::BeatHalf => 0.5,
            SnapGrid::BeatQuarter => 0.25,
            SnapGrid::BeatEighth => 0.125,
            SnapGrid::Off => 0.0,
        }
    }

    pub fn snap(&self, beat: f64) -> f64 {
        let step = self.step_beats();
        if step <= 0.001 {
            beat.max(0.0)
        } else {
            ((beat / step).round() * step).max(0.0)
        }
    }
}

/// An audio, MIDI, or pattern clip placed horizontally on an arrangement lane.
#[derive(Debug, Clone)]
pub struct ArrangementClip {
    pub id: u64,
    pub name: String,
    pub lane_idx: usize,
    pub mixer_track_idx: usize,
    pub start_beat: f64,
    pub length_beats: f64,
    pub kind: ArrangementClipKind,
    pub midi_clip: Option<MidiClip>,
    pub midi_gain: f32,
    pub pattern_id: Option<u64>,
    pub audio_clip: Option<Arc<AudioClip>>,
    pub color_rgb: (u8, u8, u8),
}

#[allow(dead_code)]
impl ArrangementClip {
    pub fn new_midi(
        id: u64,
        name: impl Into<String>,
        lane_idx: usize,
        start_beat: f64,
        midi_clip: MidiClip,
        color_rgb: (u8, u8, u8),
    ) -> Self {
        let length_beats = midi_clip.length_beats.max(1.0);
        Self {
            id,
            name: name.into(),
            lane_idx,
            mixer_track_idx: 0,
            start_beat: start_beat.max(0.0),
            length_beats,
            kind: ArrangementClipKind::Midi,
            midi_clip: Some(midi_clip),
            midi_gain: 1.0,
            pattern_id: None,
            audio_clip: None,
            color_rgb,
        }
    }

    pub fn new_pattern_clip(
        id: u64,
        pattern_id: u64,
        name: impl Into<String>,
        lane_idx: usize,
        start_beat: f64,
        length_beats: f64,
        color_rgb: (u8, u8, u8),
    ) -> Self {
        Self {
            id,
            name: name.into(),
            lane_idx,
            mixer_track_idx: 0,
            start_beat: start_beat.max(0.0),
            length_beats: length_beats.max(1.0),
            kind: ArrangementClipKind::PatternClip,
            midi_clip: None,
            midi_gain: 1.0,
            pattern_id: Some(pattern_id),
            audio_clip: None,
            color_rgb,
        }
    }

    pub fn new_audio(
        id: u64,
        name: impl Into<String>,
        lane_idx: usize,
        start_beat: f64,
        length_beats: f64,
        audio_clip: Arc<AudioClip>,
        color_rgb: (u8, u8, u8),
    ) -> Self {
        Self {
            id,
            name: name.into(),
            lane_idx,
            mixer_track_idx: 0,
            start_beat: start_beat.max(0.0),
            length_beats: length_beats.max(0.5),
            kind: ArrangementClipKind::Audio,
            midi_clip: None,
            midi_gain: 1.0,
            pattern_id: None,
            audio_clip: Some(audio_clip),
            color_rgb,
        }
    }

    #[inline]
    pub fn end_beat(&self) -> f64 {
        self.start_beat + self.length_beats
    }

    #[inline]
    pub fn contains_beat(&self, beat: f64) -> bool {
        beat >= self.start_beat && beat < self.end_beat()
    }
}

/// Multi-lane horizontal arrangement state.
#[derive(Debug, Clone)]
pub struct Arrangement {
    pub lane_count: usize,
    pub lane_enabled: Vec<bool>,
    pub total_bars: usize,
    pub loop_enabled: bool,
    pub loop_start_bar: usize, // 1-indexed
    pub loop_end_bar: usize,   // 1-indexed
    pub clips: Vec<ArrangementClip>,
    next_clip_id: u64,
}

impl Arrangement {
    pub fn new(total_bars: usize) -> Self {
        Self {
            lane_count: DEFAULT_ARRANGEMENT_LANES,
            lane_enabled: vec![true; DEFAULT_ARRANGEMENT_LANES],
            total_bars: total_bars.max(4),
            loop_enabled: true,
            loop_start_bar: 1,
            loop_end_bar: 9, // Bars 1-8 by default
            clips: Vec::new(),
            next_clip_id: 1,
        }
    }

    pub fn add_lane(&mut self) -> Result<usize, String> {
        if self.lane_count >= MAX_ARRANGEMENT_LANES {
            return Err(format!(
                "The Playlist supports up to {MAX_ARRANGEMENT_LANES} lanes."
            ));
        }
        let lane_idx = self.lane_count;
        self.lane_count += 1;
        self.lane_enabled.push(true);
        Ok(lane_idx)
    }

    pub fn is_lane_enabled(&self, lane_idx: usize) -> bool {
        self.lane_enabled.get(lane_idx).copied().unwrap_or(true)
    }

    pub fn set_lane_enabled(&mut self, lane_idx: usize, enabled: bool) {
        if lane_idx < MAX_ARRANGEMENT_LANES {
            self.lane_enabled.resize(self.lane_count, true);
            if lane_idx >= self.lane_enabled.len() {
                self.lane_enabled.resize(lane_idx + 1, true);
            }
            self.lane_enabled[lane_idx] = enabled;
        }
    }

    pub fn next_id(&mut self) -> u64 {
        let id = self.next_clip_id;
        self.next_clip_id += 1;
        id
    }

    pub fn add_clip(&mut self, mut clip: ArrangementClip) -> u64 {
        self.lane_count = self
            .lane_count
            .max(clip.lane_idx.saturating_add(1).min(MAX_ARRANGEMENT_LANES));
        self.lane_enabled.resize(self.lane_count, true);
        clip.lane_idx = clip.lane_idx.min(self.lane_count.saturating_sub(1));
        if clip.id == 0 {
            clip.id = self.next_id();
        } else if clip.id >= self.next_clip_id {
            self.next_clip_id = clip.id + 1;
        }
        let id = clip.id;
        self.clips.push(clip);
        id
    }

    pub fn remove_clip(&mut self, id: u64) -> Option<ArrangementClip> {
        if let Some(pos) = self.clips.iter().position(|c| c.id == id) {
            Some(self.clips.remove(pos))
        } else {
            None
        }
    }

    pub fn find_clip(&self, id: u64) -> Option<&ArrangementClip> {
        self.clips.iter().find(|c| c.id == id)
    }

    pub fn find_clip_mut(&mut self, id: u64) -> Option<&mut ArrangementClip> {
        self.clips.iter_mut().find(|c| c.id == id)
    }

    /// Move a clip in time with optional snapping
    pub fn move_clip(&mut self, id: u64, target_beat: f64, snap: SnapGrid) {
        if let Some(clip) = self.find_clip_mut(id) {
            let snapped = snap.snap(target_beat);
            clip.start_beat = snapped;
        }
    }

    /// Resize / trim the duration of a clip
    pub fn resize_clip(&mut self, id: u64, target_length: f64, snap: SnapGrid) {
        if let Some(clip) = self.find_clip_mut(id) {
            let snapped = snap.snap(target_length);
            clip.length_beats = snapped.max(0.25);
        }
    }

    /// Duplicate a clip directly adjacent to its end position
    pub fn duplicate_clip(&mut self, id: u64) -> Option<u64> {
        let source = self.find_clip(id)?.clone();
        let new_id = self.next_id();
        let mut cloned = source;
        cloned.id = new_id;
        cloned.start_beat = cloned.end_beat();
        self.clips.push(cloned);
        Some(new_id)
    }

    pub fn total_beats(&self, beats_per_bar: u32) -> f64 {
        self.total_bars as f64 * beats_per_bar.max(1) as f64
    }

    /// Create a MIDI-only demo arrangement.
    pub fn create_demo_project(_sample_rate: u32) -> Self {
        let mut arr = Self::new(16); // 16 Bars
        arr.loop_enabled = true;
        arr.loop_start_bar = 1;
        arr.loop_end_bar = 9; // Loop bars 1-8 initially

        // Track 1: four-bar MIDI arpeggio progression.
        let lead_arp = MidiClip::generate_demo_arpeggio();
        arr.add_clip(ArrangementClip::new_midi(
            0,
            "Lead Arp (Intro)",
            1,
            0.0,
            lead_arp.clone(),
            (0, 210, 220), // Cyan
        ));

        let mut lead_variation = lead_arp;
        lead_variation.name = "Lead Arp (Chorus)".to_string();
        lead_variation.transpose(12); // Octave up for chorus
        arr.add_clip(ArrangementClip::new_midi(
            0,
            "Lead Arp (Chorus)",
            1,
            16.0,
            lead_variation,
            (0, 210, 220),
        ));

        // Track 2: driving MIDI bassline.
        let bass_groove = MidiClip::generate_demo_bassline();
        arr.add_clip(ArrangementClip::new_midi(
            0,
            "Bassline Groove A",
            2,
            0.0,
            bass_groove.clone(),
            (170, 100, 240), // Purple
        ));
        arr.add_clip(ArrangementClip::new_midi(
            0,
            "Bassline Groove B",
            2,
            16.0,
            bass_groove,
            (170, 100, 240),
        ));

        arr
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_snap_grid() {
        let snap_bar = SnapGrid::Bar1;
        assert_eq!(snap_bar.snap(3.8), 4.0);
        assert_eq!(snap_bar.snap(4.2), 4.0);
        assert_eq!(snap_bar.snap(6.1), 8.0);

        let snap_beat = SnapGrid::Beat1;
        assert_eq!(snap_beat.snap(2.3), 2.0);
        assert_eq!(snap_beat.snap(2.6), 3.0);

        let snap_off = SnapGrid::Off;
        assert_eq!(snap_off.snap(2.375), 2.375);
    }

    #[test]
    fn test_arrangement_basic_operations() {
        let mut arr = Arrangement::new(8);
        assert_eq!(arr.total_bars, 8);
        assert_eq!(arr.clips.len(), 0);
        assert_eq!(arr.lane_count, DEFAULT_ARRANGEMENT_LANES);

        let midi = MidiClip::new("Test Clip", 4.0);
        let clip_id = arr.add_clip(ArrangementClip::new_midi(
            0,
            "Midi 1",
            1,
            0.0,
            midi,
            (100, 100, 100),
        ));
        assert_eq!(arr.clips.len(), 1);
        assert_eq!(clip_id, 1);

        let clip = arr.find_clip(clip_id).unwrap();
        assert_eq!(clip.start_beat, 0.0);
        assert_eq!(clip.length_beats, 4.0);
        assert!(clip.contains_beat(2.0));
        assert!(!clip.contains_beat(4.5));

        // Move clip with snap
        arr.move_clip(clip_id, 3.9, SnapGrid::Bar1);
        assert_eq!(arr.find_clip(clip_id).unwrap().start_beat, 4.0);

        // Resize clip
        arr.resize_clip(clip_id, 7.9, SnapGrid::Bar1);
        assert_eq!(arr.find_clip(clip_id).unwrap().length_beats, 8.0);

        // Remove clip
        let removed = arr.remove_clip(clip_id);
        assert!(removed.is_some());
        assert_eq!(arr.clips.len(), 0);
    }

    #[test]
    fn playlist_lanes_are_independent_from_mixer_routing() {
        let mut arrangement = Arrangement::new(4);
        assert_eq!(arrangement.lane_count, 4);
        assert_eq!(arrangement.add_lane().unwrap(), 4);
        assert_eq!(arrangement.lane_count, 5);

        let audio = AudioClip::from_stereo_samples("Audio", 44_100, vec![0.1, -0.1]).unwrap();
        let audio_id = arrangement.add_clip(ArrangementClip::new_audio(
            0,
            "Audio",
            2,
            0.0,
            4.0,
            Arc::new(audio),
            (240, 140, 40),
        ));
        arrangement.find_clip_mut(audio_id).unwrap().mixer_track_idx = 3;
        let pattern_clip_id = arrangement.add_clip(ArrangementClip::new_pattern_clip(
            0,
            1,
            "Pattern",
            2,
            0.0,
            4.0,
            (0, 210, 220),
        ));

        assert_eq!(arrangement.find_clip(audio_id).unwrap().lane_idx, 2);
        assert_eq!(arrangement.find_clip(audio_id).unwrap().mixer_track_idx, 3);
        assert_eq!(arrangement.find_clip(pattern_clip_id).unwrap().lane_idx, 2);
        assert_eq!(arrangement.lane_count, 5);
    }

    #[test]
    fn test_arrangement_duplicate_clip() {
        let mut arr = Arrangement::new(8);
        let midi = MidiClip::new("Test Clip", 4.0);
        let id1 = arr.add_clip(ArrangementClip::new_midi(
            0,
            "Midi 1",
            1,
            0.0,
            midi,
            (100, 100, 100),
        ));

        let id2 = arr.duplicate_clip(id1).unwrap();
        assert_eq!(arr.clips.len(), 2);
        let c2 = arr.find_clip(id2).unwrap();
        assert_eq!(c2.start_beat, 4.0);
        assert_eq!(c2.length_beats, 4.0);
    }

    #[test]
    fn duplicating_pattern_clip_preserves_its_source_pattern_reference() {
        let mut arrangement = Arrangement::new(8);
        let source_clip_id = arrangement.add_clip(ArrangementClip::new_pattern_clip(
            0,
            42,
            "Verse",
            1,
            4.0,
            8.0,
            (35, 185, 210),
        ));

        let duplicate_id = arrangement.duplicate_clip(source_clip_id).unwrap();
        let original = arrangement.find_clip(source_clip_id).unwrap();
        let duplicate = arrangement.find_clip(duplicate_id).unwrap();

        assert_ne!(original.id, duplicate.id);
        assert_eq!(duplicate.kind, ArrangementClipKind::PatternClip);
        assert_eq!(duplicate.pattern_id, Some(42));
        assert_eq!(duplicate.start_beat, 12.0);
    }

    #[test]
    fn test_arrangement_demo_project() {
        let arr = Arrangement::create_demo_project(44100);
        assert_eq!(arr.total_bars, 16);
        assert_eq!(arr.clips.len(), 4);

        // The demo arrangement is MIDI-only until an instrument is available.
        let has_audio = arr
            .clips
            .iter()
            .any(|c| c.kind == ArrangementClipKind::Audio);
        let has_track1_midi = arr
            .clips
            .iter()
            .any(|c| c.lane_idx == 1 && c.kind == ArrangementClipKind::Midi);
        let has_track2_midi = arr
            .clips
            .iter()
            .any(|c| c.lane_idx == 2 && c.kind == ArrangementClipKind::Midi);

        assert!(!has_audio);
        assert!(has_track1_midi);
        assert!(has_track2_midi);
    }
}
