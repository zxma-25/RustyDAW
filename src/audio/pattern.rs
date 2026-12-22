use super::arrangement::{Arrangement, ArrangementClip};
use super::midi::MidiClip;
use super::synth::InstrumentConfig;
use super::track::MAX_TRACKS;

#[derive(Debug, Clone, PartialEq)]
pub struct MidiPatternPart {
    pub track_idx: usize,
    pub volume: f32,
    pub enabled: bool,
    pub soloed: bool,
    pub instrument: InstrumentConfig,
    pub midi_clip: MidiClip,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MidiPattern {
    pub id: u64,
    pub name: String,
    pub length_beats: f64,
    pub parts: Vec<MidiPatternPart>,
}

impl MidiPattern {
    pub fn new(id: u64, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            length_beats: 4.0,
            parts: Vec::new(),
        }
    }

    pub fn add_part(&mut self, track_idx: usize, midi_clip: MidiClip) -> Result<(), String> {
        self.add_part_with_instrument(track_idx, midi_clip, InstrumentConfig::default())
    }

    pub fn add_part_with_instrument(
        &mut self,
        track_idx: usize,
        mut midi_clip: MidiClip,
        instrument: InstrumentConfig,
    ) -> Result<(), String> {
        if track_idx >= MAX_TRACKS {
            return Err(format!(
                "MIDI patterns must use a mixer track from 1 through {MAX_TRACKS}."
            ));
        }
        if !self.length_beats.is_finite()
            || !midi_clip.length_beats.is_finite()
            || midi_clip.length_beats <= 0.0
        {
            return Err("Pattern length must be a positive finite value.".into());
        }
        self.length_beats = self.length_beats.max(midi_clip.length_beats);
        midi_clip.name = instrument.plugin.label().to_string();
        self.parts.push(MidiPatternPart {
            track_idx,
            volume: 1.0,
            enabled: true,
            soloed: false,
            instrument,
            midi_clip,
        });
        Ok(())
    }

    pub fn any_part_soloed(&self) -> bool {
        self.parts.iter().any(|part| part.soloed)
    }

    pub fn is_part_active(&self, part_idx: usize) -> bool {
        let Some(part) = self.parts.get(part_idx) else {
            return false;
        };
        if self.any_part_soloed() {
            part.soloed && part.enabled
        } else {
            part.enabled
        }
    }

    pub fn to_arrangement(&self, beats_per_bar: u32) -> Arrangement {
        let beats_per_bar = beats_per_bar.max(1) as f64;
        let bars = (self.length_beats / beats_per_bar).ceil().max(1.0) as usize;
        let mut arrangement = Arrangement::new(bars);
        arrangement.total_bars = bars;
        arrangement.loop_enabled = false;
        arrangement.loop_end_bar = bars.saturating_add(1);
        arrangement.add_clip(ArrangementClip::new_pattern_clip(
            0,
            self.id,
            &self.name,
            0,
            0.0,
            self.length_beats,
            (35, 185, 210),
        ));
        arrangement
    }

    pub fn place_as_clip(
        &self,
        arrangement: &mut Arrangement,
        start_beat: f64,
        beats_per_bar: u32,
    ) -> Result<u64, String> {
        if !start_beat.is_finite() || start_beat < 0.0 {
            return Err("Pattern clip must start at a non-negative beat.".into());
        }
        let clip_start_beat = start_beat;
        let clip_id = arrangement.add_clip(ArrangementClip::new_pattern_clip(
            0,
            self.id,
            self.name.clone(),
            if arrangement.lane_count > 1 { 1 } else { 0 },
            clip_start_beat,
            self.length_beats,
            (35, 185, 210),
        ));
        let end_beat = clip_start_beat + self.length_beats;
        let bars_needed = (end_beat / beats_per_bar.max(1) as f64).ceil() as usize;
        if bars_needed > arrangement.total_bars {
            arrangement.total_bars = bars_needed;
            arrangement.loop_end_bar = arrangement.loop_end_bar.min(bars_needed + 1);
        }
        Ok(clip_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pattern_composes_multiple_midi_parts_in_one_playlist_clip() {
        let mut pattern = MidiPattern::new(1, "Verse");
        let mut kick = MidiClip::new("Kick", 8.0);
        kick.add_note(36, 0.0, 0.5, 110);
        let mut snare = MidiClip::new("Snare", 4.0);
        snare.add_note(38, 1.0, 0.5, 100);
        let mut hats = MidiClip::new("Hats", 4.0);
        hats.add_note(42, 0.5, 0.25, 80);
        pattern.add_part(1, kick).unwrap();
        pattern.add_part(2, snare).unwrap();
        pattern.add_part(3, hats).unwrap();
        assert_eq!(
            pattern
                .parts
                .iter()
                .map(|part| part.midi_clip.name.as_str())
                .collect::<Vec<_>>(),
            ["OxyGen Synth", "OxyGen Synth", "OxyGen Synth"]
        );
        assert_eq!(pattern.parts[0].midi_clip.notes[0].pitch, 36);
        assert_eq!(pattern.parts[1].midi_clip.notes[0].pitch, 38);
        assert_eq!(pattern.parts[2].midi_clip.notes[0].pitch, 42);

        let mut playlist = Arrangement::new(4);
        let clip_id = pattern.place_as_clip(&mut playlist, 8.0, 4).unwrap();
        assert_eq!(clip_id, playlist.clips[0].id);
        assert_eq!(playlist.clips.len(), 1);
        assert_eq!(playlist.clips[0].start_beat, 8.0);
        assert_eq!(playlist.clips[0].lane_idx, 1);
        assert_eq!(
            playlist.clips[0].kind,
            super::super::arrangement::ArrangementClipKind::PatternClip
        );
        assert_eq!(playlist.clips[0].pattern_id, Some(pattern.id));
        assert_eq!(playlist.total_bars, 4);
    }

    #[test]
    fn empty_pattern_can_be_placed_as_clip() {
        let pattern = MidiPattern::new(1, "Blank");
        let mut arrangement = Arrangement::new(4);

        let clip_id = pattern
            .place_as_clip(&mut arrangement, 0.0, 4)
            .expect("blank patterns can be placed in the playlist");

        let clip = arrangement.find_clip(clip_id).expect("clip was created");
        assert_eq!(clip.pattern_id, Some(pattern.id));
        assert_eq!(clip.name, "Blank");
    }

    #[test]
    fn pattern_playback_arrangement_starts_parts_at_zero() {
        let mut pattern = MidiPattern::new(1, "Chorus");
        pattern.add_part(1, MidiClip::new("Arp", 8.0)).unwrap();
        let arrangement = pattern.to_arrangement(4);
        assert_eq!(arrangement.clips.len(), 1);
        assert_eq!(arrangement.clips[0].start_beat, 0.0);
        assert_eq!(arrangement.total_bars, 2);
        assert!(!arrangement.loop_enabled);
    }

    #[test]
    fn pattern_parts_can_route_to_any_mixer_track() {
        let mut pattern = MidiPattern::new(1, "Mixer routing");
        pattern.add_part(0, MidiClip::new("MIDI", 4.0)).unwrap();
        assert_eq!(pattern.parts[0].track_idx, 0);
        assert!(
            pattern
                .add_part(MAX_TRACKS, MidiClip::new("Out of range", 4.0))
                .is_err()
        );
    }

    #[test]
    fn pattern_part_name_comes_from_its_instrument_plugin() {
        let mut pattern = MidiPattern::new(1, "Drums");
        pattern
            .add_part_with_instrument(
                0,
                MidiClip::new("Imported MIDI", 4.0),
                InstrumentConfig::default(),
            )
            .unwrap();

        assert_eq!(pattern.parts[0].midi_clip.name, "OxyGen Synth");
    }

    #[test]
    fn pattern_to_arrangement_compiles_events_with_their_instruments() {
        use super::super::synth::{PluginKind, compile_midi_events};

        let mut pattern = MidiPattern::new(1, "Beat");
        let mut synth_clip = MidiClip::new("Synth", 4.0);
        synth_clip.add_note(60, 0.0, 1.0, 100);
        pattern
            .add_part_with_instrument(1, synth_clip, InstrumentConfig::default())
            .unwrap();

        let mut sampler_clip = MidiClip::new("Sampler", 4.0);
        sampler_clip.add_note(36, 1.0, 0.5, 120);
        let sampler_instrument = InstrumentConfig {
            plugin: PluginKind::AudioSampler,
            sample_id: Some(42),
            ..InstrumentConfig::default()
        };
        pattern
            .add_part_with_instrument(2, sampler_clip, sampler_instrument)
            .unwrap();

        let arr = pattern.to_arrangement(4);
        let events = compile_midi_events(&arr, &[pattern]);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].instrument.plugin, PluginKind::OxideSynth);
        assert_eq!(events[0].track_idx, 1);
        assert_eq!(events[1].instrument.plugin, PluginKind::AudioSampler);
        assert_eq!(events[1].instrument.sample_id, Some(42));
        assert_eq!(events[1].track_idx, 2);
    }

    #[test]
    fn soloing_pattern_part_limits_active_parts_and_compiled_events() {
        use super::super::synth::compile_midi_events;

        let mut pattern = MidiPattern::new(1, "Drums");
        let mut kick = MidiClip::new("Kick", 4.0);
        kick.add_note(36, 0.0, 0.5, 110);
        let mut snare = MidiClip::new("Snare", 4.0);
        snare.add_note(38, 1.0, 0.5, 100);
        let mut hats = MidiClip::new("Hats", 4.0);
        hats.add_note(42, 0.5, 0.25, 80);

        pattern.add_part(0, kick).unwrap();
        pattern.add_part(1, snare).unwrap();
        pattern.add_part(2, hats).unwrap();

        assert!(!pattern.any_part_soloed());
        assert!(pattern.is_part_active(0));
        assert!(pattern.is_part_active(1));
        assert!(pattern.is_part_active(2));

        pattern.parts[1].soloed = true;
        assert!(pattern.any_part_soloed());
        assert!(!pattern.is_part_active(0));
        assert!(pattern.is_part_active(1));
        assert!(!pattern.is_part_active(2));

        let arr = pattern.to_arrangement(4);
        let events = compile_midi_events(&arr, &[pattern.clone()]);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].pitch, 38);

        // Muting a soloed part silences it as well
        pattern.parts[1].enabled = false;
        assert!(!pattern.is_part_active(1));
        assert!(compile_midi_events(&arr, &[pattern]).is_empty());
    }
}
