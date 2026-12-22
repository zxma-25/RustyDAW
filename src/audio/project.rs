use super::arrangement::{
    Arrangement, ArrangementClip, ArrangementClipKind, DEFAULT_ARRANGEMENT_LANES,
    MAX_ARRANGEMENT_LANES,
};
use super::clip::AudioClip;
use super::effects::TrackEffectsConfig;
use super::messages::PlaybackSource;
use super::midi::MidiClip;
use super::pattern::MidiPattern;
use super::flux::{FluxSamplerState, FluxSlice};
use super::synth::{FilterType, InstrumentConfig, InstrumentSample, PluginKind, SamplePlaybackMode};
use super::track::{MAX_TRACKS, TrackChannelStrip};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::sync::Arc;

const MAGIC: &[u8; 8] = b"OXIDEPRJ";
const FORMAT_IDENTIFIER: &str = "com.oxide.daw.project";
pub const SCHEMA_VERSION: u32 = 6;
const MAX_MANIFEST_BYTES: usize = 64 * 1024 * 1024;
const SAMPLE_BUFFER_SIZE: usize = 4096;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackProject {
    pub volume: f32,
    pub pan: f32,
    pub muted: bool,
    pub soloed: bool,
    pub effects: TrackEffectsConfig,
}

fn default_midi_gain() -> f32 {
    1.0
}

fn patterns_refer_to_missing_samples(
    patterns: &[MidiPatternProject],
    sample_ids: &std::collections::HashSet<u64>,
) -> bool {
    patterns.iter().any(|pattern| {
        pattern.parts.iter().any(|part| {
            part.instrument.plugin == PluginKind::AudioSampler
                && part
                    .instrument
                    .sample_id
                    .is_some_and(|sample_id| !sample_ids.contains(&sample_id))
        })
    })
}

impl Default for TrackProject {
    fn default() -> Self {
        Self {
            volume: 0.8,
            pan: 0.0,
            muted: false,
            soloed: false,
            effects: TrackEffectsConfig::default(),
        }
    }
}

fn default_track_count() -> usize {
    4
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MidiNoteProject {
    pub id: u64,
    pub pitch: u8,
    pub start_beat: f64,
    pub duration_beats: f64,
    pub velocity: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MidiClipProject {
    pub name: String,
    pub length_beats: f64,
    pub notes: Vec<MidiNoteProject>,
}

impl From<&MidiClip> for MidiClipProject {
    fn from(clip: &MidiClip) -> Self {
        Self {
            name: clip.name.clone(),
            length_beats: clip.length_beats,
            notes: clip
                .notes
                .iter()
                .map(|note| MidiNoteProject {
                    id: note.id,
                    pitch: note.pitch,
                    start_beat: note.start_beat,
                    duration_beats: note.duration_beats,
                    velocity: note.velocity,
                })
                .collect(),
        }
    }
}

impl MidiClipProject {
    fn restore(&self) -> Result<MidiClip, String> {
        validate_positive_finite("MIDI clip length", self.length_beats)?;
        let mut clip = MidiClip::new(&self.name, self.length_beats);
        clip.set_length_beats(self.length_beats);
        let mut ids = std::collections::HashSet::with_capacity(self.notes.len());
        let mut next_id = 1u64;
        for note in &self.notes {
            validate_positive_finite("MIDI note duration", note.duration_beats)?;
            if !note.start_beat.is_finite()
                || note.start_beat < 0.0
                || note.pitch > 127
                || !(1..=127).contains(&note.velocity)
                || note.id == 0
                || note.id == u64::MAX
                || !ids.insert(note.id)
            {
                return Err("Project contains invalid MIDI note data.".into());
            }
            next_id = next_id.max(note.id + 1);
            let id = clip.add_note(
                note.pitch,
                note.start_beat,
                note.duration_beats,
                note.velocity,
            );
            if let Some(restored) = clip.find_note_mut(id) {
                restored.id = note.id;
            }
        }
        clip.ensure_next_id(next_id);
        clip.sort_notes();
        Ok(clip)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioAssetProject {
    pub name: String,
    pub sample_rate: u32,
    pub frames: usize,
    #[serde(default)]
    pub instrument_sample_id: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClipContentProject {
    Midi {
        clip: MidiClipProject,
    },
    #[serde(rename = "pattern")]
    PatternClip {
        pattern_id: u64,
    },
    Audio {
        asset_index: usize,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArrangementClipProject {
    pub id: u64,
    pub name: String,
    #[serde(alias = "track_idx")]
    pub lane_idx: usize,
    #[serde(default)]
    pub mixer_track_idx: Option<usize>,
    pub start_beat: f64,
    pub length_beats: f64,
    #[serde(default = "default_midi_gain")]
    pub midi_gain: f32,
    pub color_rgb: (u8, u8, u8),
    pub content: ClipContentProject,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArrangementProject {
    #[serde(default = "default_arrangement_lane_count")]
    pub lane_count: usize,
    #[serde(default)]
    pub lane_enabled: Vec<bool>,
    pub total_bars: usize,
    pub loop_enabled: bool,
    pub loop_start_bar: usize,
    pub loop_end_bar: usize,
    pub clips: Vec<ArrangementClipProject>,
}

fn default_arrangement_lane_count() -> usize {
    DEFAULT_ARRANGEMENT_LANES
}

impl ArrangementProject {
    fn resolved_lane_count(&self, minimum: usize) -> usize {
        self.clips
            .iter()
            .map(|clip| clip.lane_idx.saturating_add(1))
            .max()
            .unwrap_or(0)
            .max(self.lane_count)
            .max(minimum)
            .max(DEFAULT_ARRANGEMENT_LANES)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatternPartProject {
    pub track_idx: usize,
    #[serde(default = "default_pattern_part_volume")]
    pub volume: f32,
    #[serde(default = "default_pattern_part_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub soloed: bool,
    #[serde(default)]
    pub instrument: InstrumentConfig,
    pub midi_clip: MidiClipProject,
}

fn default_pattern_part_volume() -> f32 {
    1.0
}

fn default_pattern_part_enabled() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MidiPatternProject {
    pub id: u64,
    pub name: String,
    pub length_beats: f64,
    pub parts: Vec<PatternPartProject>,
}

impl From<&MidiPattern> for MidiPatternProject {
    fn from(pattern: &MidiPattern) -> Self {
        Self {
            id: pattern.id,
            name: pattern.name.clone(),
            length_beats: pattern.length_beats,
            parts: pattern
                .parts
                .iter()
                .map(|part| PatternPartProject {
                    track_idx: part.track_idx,
                    volume: part.volume,
                    enabled: part.enabled,
                    soloed: part.soloed,
                    instrument: part.instrument,
                    midi_clip: MidiClipProject::from(&part.midi_clip),
                })
                .collect(),
        }
    }
}

impl MidiPatternProject {
    fn restore(&self) -> Result<MidiPattern, String> {
        if self.id == 0 || !self.length_beats.is_finite() || self.length_beats <= 0.0 {
            return Err("Project contains invalid MIDI pattern data.".into());
        }
        let mut pattern = MidiPattern::new(self.id, &self.name);
        for part in &self.parts {
            if part.track_idx >= MAX_TRACKS
                || !part.volume.is_finite()
                || !(0.0..=2.0).contains(&part.volume)
                || !part.instrument.synth.is_valid()
            {
                return Err("Project pattern references an invalid track.".into());
            }
            pattern.add_part(part.track_idx, part.midi_clip.restore()?)?;
            if let Some(restored) = pattern.parts.last_mut() {
                restored.volume = part.volume;
                restored.enabled = part.enabled;
                restored.soloed = part.soloed;
                restored.instrument = part.instrument;
                restored.midi_clip.name = part.instrument.plugin.label().to_string();
            }
        }
        pattern.length_beats = self.length_beats.max(pattern.length_beats);
        Ok(pattern)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FluxSamplerProject {
    pub id: u64,
    pub audio_asset: Option<usize>,
    pub sample_id: Option<u64>,
    pub slices: Vec<FluxSlice>,
    pub root_note: u8,
    pub playback_mode: SamplePlaybackMode,
    pub choke_mode: bool,
    pub global_pitch_semitones: f32,
    pub fine_tune_cents: f32,
    pub tempo_sync: bool,
    pub original_bpm: f64,
    pub reverse_global: bool,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub filter_enabled: bool,
    pub filter_type: FilterType,
    pub filter_cutoff_hz: f32,
    pub filter_resonance: f32,
    pub gain: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDocument {
    pub format_identifier: String,
    pub schema_version: u32,
    pub bpm: f64,
    pub time_signature: [u32; 2],
    pub playhead_frame: usize,
    pub master_volume: f32,
    pub master_muted: bool,
    #[serde(default)]
    pub master_effects: TrackEffectsConfig,
    pub looping: bool,
    pub playback_source: PlaybackSource,
    pub metronome_enabled: bool,
    pub metronome_volume: f32,
    pub active_midi_clip: MidiClipProject,
    pub active_audio_asset: Option<usize>,
    pub audio_assets: Vec<AudioAssetProject>,
    pub tracks: Vec<TrackProject>,
    #[serde(default = "default_track_count")]
    pub track_count: usize,
    pub arrangement: ArrangementProject,
    #[serde(default)]
    pub patterns: Vec<MidiPatternProject>,
    #[serde(default)]
    pub selected_pattern_id: Option<u64>,
    #[serde(default)]
    pub flux_samplers: Vec<FluxSamplerProject>,
}

pub struct ProjectCapture<'a> {
    pub bpm: f64,
    pub time_signature: [u32; 2],
    pub playhead_frame: usize,
    pub master_volume: f32,
    pub master_muted: bool,
    pub master_effects: TrackEffectsConfig,
    pub looping: bool,
    pub playback_source: PlaybackSource,
    pub metronome_enabled: bool,
    pub metronome_volume: f32,
    pub active_midi_clip: &'a MidiClip,
    pub active_audio_clip: Option<&'a AudioClip>,
    pub tracks: &'a [TrackChannelStrip; MAX_TRACKS],
    pub effects: &'a [TrackEffectsConfig; MAX_TRACKS],
    pub track_count: usize,
    pub arrangement: &'a Arrangement,
    pub patterns: &'a [MidiPattern],
    pub instrument_samples: &'a [InstrumentSample],
    pub flux_samplers: &'a [FluxSamplerState],
    pub selected_pattern_id: Option<u64>,
}

pub struct ProjectSnapshot {
    pub document: ProjectDocument,
    audio_samples: Vec<Arc<[f32]>>,
}

pub struct LoadedProject {
    pub bpm: f64,
    pub time_signature: [u32; 2],
    pub playhead_frame: usize,
    pub master_volume: f32,
    pub master_muted: bool,
    pub master_effects: TrackEffectsConfig,
    pub looping: bool,
    pub playback_source: PlaybackSource,
    pub metronome_enabled: bool,
    pub metronome_volume: f32,
    pub active_midi_clip: MidiClip,
    pub active_audio_clip: Option<AudioClip>,
    pub tracks: [TrackProject; MAX_TRACKS],
    pub track_count: usize,
    pub arrangement: Arrangement,
    pub patterns: Vec<MidiPattern>,
    pub instrument_samples: Vec<InstrumentSample>,
    pub flux_samplers: Vec<FluxSamplerState>,
    pub selected_pattern_id: Option<u64>,
}

impl ProjectSnapshot {
    pub fn capture(capture: ProjectCapture<'_>) -> Result<Self, String> {
        let mut assets = Vec::<AudioAssetProject>::new();
        let mut samples = Vec::<Arc<[f32]>>::new();
        let mut active_audio_asset = None;

        if let Some(clip) = capture.active_audio_clip {
            active_audio_asset = Some(register_audio_asset(clip, &mut assets, &mut samples));
        }
        for instrument_sample in capture.instrument_samples {
            register_instrument_sample(instrument_sample, &mut assets, &mut samples);
        }
        let flux_samplers = capture
            .flux_samplers
            .iter()
            .map(|flux| {
                let (audio_asset, sample_id) = if let Some(sample) = &flux.sample {
                    (
                        Some(register_raw_audio_asset(
                            &sample.name,
                            sample.sample_rate,
                            sample.samples.len() / 2,
                            &sample.samples,
                            None,
                            &mut assets,
                            &mut samples,
                        )),
                        Some(sample.id),
                    )
                } else {
                    (None, None)
                };
                FluxSamplerProject {
                    id: flux.id,
                    audio_asset,
                    sample_id,
                    slices: flux.slices.to_vec(),
                    root_note: flux.root_note,
                    playback_mode: flux.playback_mode,
                    choke_mode: flux.choke_mode,
                    global_pitch_semitones: flux.global_pitch_semitones,
                    fine_tune_cents: flux.fine_tune_cents,
                    tempo_sync: flux.tempo_sync,
                    original_bpm: flux.original_bpm,
                    reverse_global: flux.reverse_global,
                    attack_ms: flux.attack_ms,
                    release_ms: flux.release_ms,
                    filter_enabled: flux.filter_enabled,
                    filter_type: flux.filter_type,
                    filter_cutoff_hz: flux.filter_cutoff_hz,
                    filter_resonance: flux.filter_resonance,
                    gain: flux.gain,
                }
            })
            .collect();

        let mut clips = Vec::with_capacity(capture.arrangement.clips.len());
        for clip in &capture.arrangement.clips {
            let content = match clip.kind {
                ArrangementClipKind::Midi => ClipContentProject::Midi {
                    clip: MidiClipProject::from(clip.midi_clip.as_ref().ok_or_else(|| {
                        format!("Arrangement clip '{}' has no MIDI content.", clip.name)
                    })?),
                },
                ArrangementClipKind::PatternClip => ClipContentProject::PatternClip {
                    pattern_id: clip.pattern_id.ok_or_else(|| {
                        format!("Arrangement clip '{}' has no pattern reference.", clip.name)
                    })?,
                },
                ArrangementClipKind::Audio => {
                    let audio = clip.audio_clip.as_deref().ok_or_else(|| {
                        format!("Arrangement clip '{}' has no audio content.", clip.name)
                    })?;
                    ClipContentProject::Audio {
                        asset_index: register_audio_asset(audio, &mut assets, &mut samples),
                    }
                }
            };
            clips.push(ArrangementClipProject {
                id: clip.id,
                name: clip.name.clone(),
                lane_idx: clip.lane_idx,
                mixer_track_idx: (clip.kind == ArrangementClipKind::Audio)
                    .then_some(clip.mixer_track_idx),
                start_beat: clip.start_beat,
                length_beats: clip.length_beats,
                midi_gain: clip.midi_gain,
                color_rgb: clip.color_rgb,
                content,
            });
        }

        if !(4..=MAX_TRACKS).contains(&capture.track_count) {
            return Err("Project mixer track count is invalid.".into());
        }
        let tracks = (0..capture.track_count)
            .map(|index| TrackProject {
                volume: capture.tracks[index].volume,
                pan: capture.tracks[index].pan,
                muted: capture.tracks[index].muted,
                soloed: capture.tracks[index].soloed,
                effects: capture.effects[index],
            })
            .collect();

        Ok(Self {
            document: ProjectDocument {
                format_identifier: FORMAT_IDENTIFIER.to_string(),
                schema_version: SCHEMA_VERSION,
                bpm: capture.bpm,
                time_signature: capture.time_signature,
                playhead_frame: capture.playhead_frame,
                master_volume: capture.master_volume,
                master_muted: capture.master_muted,
                master_effects: capture.master_effects,
                looping: capture.looping,
                playback_source: capture.playback_source,
                metronome_enabled: capture.metronome_enabled,
                metronome_volume: capture.metronome_volume,
                active_midi_clip: MidiClipProject::from(capture.active_midi_clip),
                active_audio_asset,
                audio_assets: assets,
                tracks,
                track_count: capture.track_count,
                arrangement: ArrangementProject {
                    lane_count: capture.arrangement.lane_count,
                    lane_enabled: (0..capture.arrangement.lane_count)
                        .map(|lane_idx| capture.arrangement.is_lane_enabled(lane_idx))
                        .collect(),
                    total_bars: capture.arrangement.total_bars,
                    loop_enabled: capture.arrangement.loop_enabled,
                    loop_start_bar: capture.arrangement.loop_start_bar,
                    loop_end_bar: capture.arrangement.loop_end_bar,
                    clips,
                },
                patterns: capture
                    .patterns
                    .iter()
                    .map(MidiPatternProject::from)
                    .collect(),
                selected_pattern_id: capture.selected_pattern_id,
                flux_samplers,
            },
            audio_samples: samples,
        })
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), String> {
        validate_document(&self.document)?;
        if self.document.audio_assets.len() != self.audio_samples.len() {
            return Err("Project audio asset table does not match its embedded data.".into());
        }
        for (asset, samples) in self.document.audio_assets.iter().zip(&self.audio_samples) {
            if asset.frames.checked_mul(2) != Some(samples.len())
                || samples.iter().any(|sample| !sample.is_finite())
            {
                return Err("Project contains an invalid embedded audio asset.".into());
            }
        }
        let manifest = serde_json::to_vec(&self.document)
            .map_err(|error| format!("Could not encode Oxide project: {error}"))?;
        if manifest.len() > MAX_MANIFEST_BYTES {
            return Err("Project manifest exceeds the supported size limit.".into());
        }
        let manifest_len = u32::try_from(manifest.len())
            .map_err(|_| "Project manifest is too large to save.".to_string())?;
        let file = File::create(path.as_ref())
            .map_err(|error| format!("Could not create {}: {error}", path.as_ref().display()))?;
        let mut writer = BufWriter::new(file);
        writer
            .write_all(MAGIC)
            .and_then(|()| writer.write_all(&manifest_len.to_le_bytes()))
            .and_then(|()| writer.write_all(&manifest))
            .map_err(|error| format!("Could not write Oxide project header: {error}"))?;

        for samples in &self.audio_samples {
            let mut buffer = Vec::with_capacity(SAMPLE_BUFFER_SIZE * 4);
            for chunk in samples.chunks(SAMPLE_BUFFER_SIZE) {
                buffer.clear();
                for sample in chunk {
                    buffer.extend_from_slice(&sample.to_le_bytes());
                }
                writer
                    .write_all(&buffer)
                    .map_err(|error| format!("Could not write embedded audio: {error}"))?;
            }
        }
        writer
            .flush()
            .map_err(|error| format!("Could not finish saving project: {error}"))
    }

    pub fn load(path: impl AsRef<Path>) -> Result<LoadedProject, String> {
        let path = path.as_ref();
        let file = File::open(path)
            .map_err(|error| format!("Could not open {}: {error}", path.display()))?;
        let file_len = file
            .metadata()
            .map_err(|error| format!("Could not inspect {}: {error}", path.display()))?
            .len();
        let mut reader = BufReader::new(file);
        let mut magic = [0; 8];
        reader
            .read_exact(&mut magic)
            .map_err(|error| format!("Invalid Oxide project header: {error}"))?;
        if &magic != MAGIC {
            return Err("This file is not an Oxide project.".into());
        }
        let mut length_bytes = [0; 4];
        reader
            .read_exact(&mut length_bytes)
            .map_err(|error| format!("Invalid Oxide project header: {error}"))?;
        let manifest_len = u32::from_le_bytes(length_bytes) as usize;
        if manifest_len > MAX_MANIFEST_BYTES || manifest_len as u64 + 12 > file_len {
            return Err("Oxide project manifest has an invalid size.".into());
        }
        let mut manifest = vec![0; manifest_len];
        reader
            .read_exact(&mut manifest)
            .map_err(|error| format!("Could not read Oxide project manifest: {error}"))?;
        let document: ProjectDocument = serde_json::from_slice(&manifest)
            .map_err(|error| format!("Invalid Oxide project manifest: {error}"))?;
        validate_document(&document)?;

        let expected_audio_bytes = document.audio_assets.iter().try_fold(0u64, |total, asset| {
            let samples = u64::try_from(asset.frames)
                .ok()?
                .checked_mul(2)?
                .checked_mul(4)?;
            total.checked_add(samples)
        });
        let expected_file_len = 12u64
            .checked_add(manifest_len as u64)
            .and_then(|length| length.checked_add(expected_audio_bytes?))
            .ok_or_else(|| "Oxide project audio data size is invalid.".to_string())?;
        if file_len != expected_file_len {
            return Err("Oxide project is truncated or contains unexpected trailing data.".into());
        }

        let mut audio_assets = Vec::with_capacity(document.audio_assets.len());
        for asset in &document.audio_assets {
            let sample_count = asset
                .frames
                .checked_mul(2)
                .ok_or_else(|| "Oxide project audio asset is too large.".to_string())?;
            let mut samples = Vec::new();
            samples
                .try_reserve_exact(sample_count)
                .map_err(|error| format!("Could not allocate audio asset: {error}"))?;
            let mut bytes = [0; SAMPLE_BUFFER_SIZE * 4];
            let mut remaining = sample_count;
            while remaining > 0 {
                let count = remaining.min(SAMPLE_BUFFER_SIZE);
                let chunk = &mut bytes[..count * 4];
                reader
                    .read_exact(chunk)
                    .map_err(|error| format!("Could not read embedded audio: {error}"))?;
                for sample_bytes in chunk.chunks_exact(4) {
                    let sample = f32::from_le_bytes(sample_bytes.try_into().unwrap());
                    if !sample.is_finite() {
                        return Err("Oxide project contains non-finite audio samples.".into());
                    }
                    samples.push(sample);
                }
                remaining -= count;
            }
            audio_assets.push(AudioClip::from_stereo_samples(
                asset.name.clone(),
                asset.sample_rate,
                samples,
            )?);
        }

        let active_audio_clip = document
            .active_audio_asset
            .map(|index| audio_assets[index].clone());
        let mut arrangement = Arrangement::new(document.arrangement.total_bars);
        let legacy_lane_count = if document.schema_version < 3 {
            document.track_count
        } else {
            DEFAULT_ARRANGEMENT_LANES
        };
        arrangement.lane_count = document.arrangement.resolved_lane_count(legacy_lane_count);
        arrangement.lane_enabled = (0..arrangement.lane_count)
            .map(|lane_idx| {
                document
                    .arrangement
                    .lane_enabled
                    .get(lane_idx)
                    .copied()
                    .unwrap_or(true)
            })
            .collect();
        arrangement.loop_enabled = document.arrangement.loop_enabled;
        arrangement.loop_start_bar = document.arrangement.loop_start_bar;
        arrangement.loop_end_bar = document.arrangement.loop_end_bar;
        for clip in &document.arrangement.clips {
            let restored = match &clip.content {
                ClipContentProject::Midi { clip: midi } => {
                    let mut restored = ArrangementClip::new_midi(
                        clip.id,
                        &clip.name,
                        clip.lane_idx,
                        clip.start_beat,
                        midi.restore()?,
                        clip.color_rgb,
                    );
                    restored.midi_gain = clip.midi_gain;
                    restored
                }
                ClipContentProject::PatternClip { pattern_id } => {
                    ArrangementClip::new_pattern_clip(
                        clip.id,
                        *pattern_id,
                        &clip.name,
                        clip.lane_idx,
                        clip.start_beat,
                        clip.length_beats,
                        clip.color_rgb,
                    )
                }
                ClipContentProject::Audio { asset_index } => {
                    let mut restored = ArrangementClip::new_audio(
                        clip.id,
                        &clip.name,
                        clip.lane_idx,
                        clip.start_beat,
                        clip.length_beats,
                        Arc::new(audio_assets[*asset_index].clone()),
                        clip.color_rgb,
                    );
                    restored.mixer_track_idx = clip
                        .mixer_track_idx
                        .unwrap_or(clip.lane_idx)
                        .min(document.track_count - 1);
                    restored
                }
            };
            arrangement.add_clip(restored);
        }
        let instrument_samples: Vec<InstrumentSample> = document
            .audio_assets
            .iter()
            .zip(audio_assets.iter())
            .filter_map(|(asset, clip)| {
                asset.instrument_sample_id.map(|id| InstrumentSample {
                    id,
                    name: clip.name.clone(),
                    sample_rate: clip.sample_rate,
                    samples: Arc::clone(&clip.samples),
                })
            })
            .collect();
        let instrument_sample_ids = instrument_samples
            .iter()
            .map(|sample| sample.id)
            .collect::<std::collections::HashSet<_>>();
        if patterns_refer_to_missing_samples(&document.patterns, &instrument_sample_ids) {
            return Err("Project pattern references a missing instrument sample.".into());
        }
        let patterns = document
            .patterns
            .iter()
            .map(MidiPatternProject::restore)
            .collect::<Result<Vec<_>, _>>()?;

        let flux_samplers = document
            .flux_samplers
            .iter()
            .map(|flux| {
                let sample = flux
                    .audio_asset
                    .and_then(|asset_idx| audio_assets.get(asset_idx))
                    .map(|clip| InstrumentSample {
                        id: flux.sample_id.unwrap_or(flux.id),
                        name: clip.name.clone(),
                        sample_rate: clip.sample_rate,
                        samples: Arc::clone(&clip.samples),
                    });
                FluxSamplerState {
                    id: flux.id,
                    sample,
                    slices: Arc::from(flux.slices.clone()),
                    root_note: flux.root_note,
                    playback_mode: flux.playback_mode,
                    choke_mode: flux.choke_mode,
                    global_pitch_semitones: flux.global_pitch_semitones,
                    fine_tune_cents: flux.fine_tune_cents,
                    tempo_sync: flux.tempo_sync,
                    original_bpm: flux.original_bpm,
                    reverse_global: flux.reverse_global,
                    attack_ms: flux.attack_ms,
                    release_ms: flux.release_ms,
                    filter_enabled: flux.filter_enabled,
                    filter_type: flux.filter_type,
                    filter_cutoff_hz: flux.filter_cutoff_hz,
                    filter_resonance: flux.filter_resonance,
                    gain: flux.gain,
                }
            })
            .collect();

        Ok(LoadedProject {
            bpm: document.bpm,
            time_signature: document.time_signature,
            playhead_frame: document.playhead_frame,
            master_volume: document.master_volume,
            master_muted: document.master_muted,
            master_effects: document.master_effects,
            looping: document.looping,
            playback_source: document.playback_source,
            metronome_enabled: document.metronome_enabled,
            metronome_volume: document.metronome_volume,
            active_midi_clip: document.active_midi_clip.restore()?,
            active_audio_clip,
            tracks: std::array::from_fn(|index| {
                document.tracks.get(index).cloned().unwrap_or_default()
            }),
            track_count: document.track_count,
            arrangement,
            patterns,
            instrument_samples,
            flux_samplers,
            selected_pattern_id: document.selected_pattern_id,
        })
    }
}

fn register_audio_asset(
    clip: &AudioClip,
    assets: &mut Vec<AudioAssetProject>,
    samples: &mut Vec<Arc<[f32]>>,
) -> usize {
    register_raw_audio_asset(
        &clip.name,
        clip.sample_rate,
        clip.frames,
        &clip.samples,
        None,
        assets,
        samples,
    )
}

fn register_raw_audio_asset(
    name: &str,
    sample_rate: u32,
    frames: usize,
    sample_data: &Arc<[f32]>,
    instrument_sample_id: Option<u64>,
    assets: &mut Vec<AudioAssetProject>,
    samples: &mut Vec<Arc<[f32]>>,
) -> usize {
    if let Some(index) = samples.iter().enumerate().position(|(index, existing)| {
        Arc::ptr_eq(existing, sample_data)
            && assets[index].name == name
            && assets[index].sample_rate == sample_rate
            && assets[index].frames == frames
            && assets[index].instrument_sample_id == instrument_sample_id
    }) {
        return index;
    }
    let index = samples.len();
    assets.push(AudioAssetProject {
        name: name.to_string(),
        sample_rate,
        frames,
        instrument_sample_id,
    });
    samples.push(Arc::clone(sample_data));
    index
}

fn register_instrument_sample(
    sample: &InstrumentSample,
    assets: &mut Vec<AudioAssetProject>,
    samples: &mut Vec<Arc<[f32]>>,
) -> usize {
    if let Some(index) = samples.iter().enumerate().position(|(index, existing)| {
        Arc::ptr_eq(existing, &sample.samples)
            && assets[index].name == sample.name
            && assets[index].sample_rate == sample.sample_rate
            && assets[index].instrument_sample_id == Some(sample.id)
    }) {
        return index;
    }
    let index = samples.len();
    assets.push(AudioAssetProject {
        name: sample.name.clone(),
        sample_rate: sample.sample_rate,
        frames: sample.samples.len() / 2,
        instrument_sample_id: Some(sample.id),
    });
    samples.push(Arc::clone(&sample.samples));
    index
}

fn validate_document(document: &ProjectDocument) -> Result<(), String> {
    if document.format_identifier != FORMAT_IDENTIFIER {
        return Err("This Oxide project uses an unknown format identifier.".into());
    }
    if !matches!(document.schema_version, 1 | 2 | 3 | 4 | 5 | SCHEMA_VERSION) {
        return Err(format!(
            "Unsupported Oxide project schema version {} (supported version: {}).",
            document.schema_version, SCHEMA_VERSION
        ));
    }
    if !document.bpm.is_finite() || !(20.0..=400.0).contains(&document.bpm) {
        return Err("Project tempo must be between 20 and 400 BPM.".into());
    }
    let [numerator, denominator] = document.time_signature;
    if !(1..=32).contains(&numerator) || !matches!(denominator, 1 | 2 | 4 | 8 | 16 | 32) {
        return Err("Project time signature is invalid.".into());
    }
    validate_unit_interval("master volume", document.master_volume)?;
    validate_unit_interval("metronome volume", document.metronome_volume)?;
    if !(4..=MAX_TRACKS).contains(&document.track_count)
        || document.tracks.len() != document.track_count
    {
        return Err("Project mixer track count is invalid.".into());
    }
    let mut pattern_ids = std::collections::HashSet::with_capacity(document.patterns.len());
    let instrument_sample_ids = document
        .audio_assets
        .iter()
        .filter_map(|asset| asset.instrument_sample_id)
        .collect::<std::collections::HashSet<_>>();
    if instrument_sample_ids.contains(&0) {
        return Err("Project contains an invalid instrument sample identifier.".into());
    }
    if instrument_sample_ids.len()
        != document
            .audio_assets
            .iter()
            .filter(|asset| asset.instrument_sample_id.is_some())
            .count()
    {
        return Err("Project contains duplicate instrument sample identifiers.".into());
    }
    for pattern in &document.patterns {
        if pattern.id == 0
            || !pattern_ids.insert(pattern.id)
            || !pattern.length_beats.is_finite()
            || pattern.length_beats <= 0.0
        {
            return Err("Project contains invalid MIDI pattern data.".into());
        }
        if pattern
            .parts
            .iter()
            .any(|part| part.track_idx >= document.track_count)
        {
            return Err("Project pattern references a mixer track that is not available.".into());
        }
        if patterns_refer_to_missing_samples(std::slice::from_ref(pattern), &instrument_sample_ids)
        {
            return Err("Project pattern references a missing instrument sample.".into());
        }
        pattern.clone().restore()?;
    }
    if document
        .selected_pattern_id
        .is_some_and(|id| !pattern_ids.contains(&id))
    {
        return Err("Project references a missing selected pattern.".into());
    }
    if document.tracks.iter().any(|track| {
        !track.volume.is_finite()
            || !(0.0..=2.0).contains(&track.volume)
            || !track.pan.is_finite()
            || !(-1.0..=1.0).contains(&track.pan)
            || !valid_effects(track.effects)
    }) {
        return Err("Project contains invalid mixer track settings.".into());
    }
    for asset in &document.audio_assets {
        if asset.sample_rate == 0 || asset.frames > usize::MAX / 2 {
            return Err("Project contains an invalid audio asset.".into());
        }
    }
    let arrangement = &document.arrangement;
    if !(DEFAULT_ARRANGEMENT_LANES..=MAX_ARRANGEMENT_LANES).contains(&arrangement.lane_count)
        || arrangement.resolved_lane_count(if document.schema_version < 3 {
            document.track_count
        } else {
            DEFAULT_ARRANGEMENT_LANES
        }) > MAX_ARRANGEMENT_LANES
    {
        return Err("Project Playlist lane count is invalid.".into());
    }
    if arrangement.total_bars < 4
        || arrangement.loop_start_bar == 0
        || arrangement.loop_end_bar < arrangement.loop_start_bar
    {
        return Err("Project arrangement loop settings are invalid.".into());
    }
    if arrangement.loop_start_bar > arrangement.total_bars
        || arrangement.loop_end_bar > arrangement.total_bars.saturating_add(1)
    {
        return Err("Project loop points extend beyond the arrangement.".into());
    }
    let mut clip_ids = std::collections::HashSet::with_capacity(arrangement.clips.len());
    for clip in &arrangement.clips {
        if clip.id == 0
            || clip.id == u64::MAX
            || !clip_ids.insert(clip.id)
            || clip.lane_idx
                >= if document.schema_version < 3 {
                    arrangement.resolved_lane_count(document.track_count)
                } else {
                    arrangement.lane_count
                }
            || clip.lane_idx >= MAX_ARRANGEMENT_LANES
            || !clip.start_beat.is_finite()
            || clip.start_beat < 0.0
            || !clip.length_beats.is_finite()
            || clip.length_beats <= 0.0
            || !clip.midi_gain.is_finite()
            || !(0.0..=2.0).contains(&clip.midi_gain)
        {
            return Err("Project contains invalid arrangement clip data.".into());
        }
        match &clip.content {
            ClipContentProject::Midi { clip } => {
                clip.restore()?;
            }
            ClipContentProject::Audio { asset_index }
                if *asset_index >= document.audio_assets.len() =>
            {
                return Err("Project references a missing audio asset.".into());
            }
            ClipContentProject::Audio { .. } => {}
            ClipContentProject::PatternClip { pattern_id } if !pattern_ids.contains(pattern_id) => {
                return Err("Project Playlist clip references a missing MIDI pattern.".into());
            }
            ClipContentProject::PatternClip { .. } => {}
        }
        if matches!(&clip.content, ClipContentProject::Audio { .. }) {
            let mixer_track_idx = clip
                .mixer_track_idx
                .or_else(|| (document.schema_version < 3).then_some(clip.lane_idx));
            if mixer_track_idx.is_none_or(|track_idx| track_idx >= document.track_count) {
                return Err("Playlist audio clip references an unavailable mixer track.".into());
            }
        }
    }
    if !valid_effects(document.master_effects) {
        return Err("Project contains invalid master effects configuration.".into());
    }
    document.active_midi_clip.restore()?;
    if document
        .active_audio_asset
        .is_some_and(|index| index >= document.audio_assets.len())
    {
        return Err("Project references a missing active audio asset.".into());
    }
    Ok(())
}

fn valid_effects(effects: TrackEffectsConfig) -> bool {
    let mut ranges = vec![
        (effects.eq.frequency_hz, 20.0, 20_000.0),
        (effects.eq.gain_db, -18.0, 18.0),
        (effects.eq.q, 0.1, 10.0),
        (effects.delay.time_ms, 1.0, 2_000.0),
        (effects.delay.feedback, 0.0, 0.92),
        (effects.delay.mix, 0.0, 1.0),
        (effects.reverb.room_size, 0.1, 0.95),
        (effects.reverb.mix, 0.0, 1.0),
        (effects.compressor.threshold_db, -60.0, 0.0),
        (effects.compressor.ratio, 1.0, 20.0),
        (effects.compressor.attack_ms, 0.1, 200.0),
        (effects.compressor.release_ms, 5.0, 2_000.0),
        (effects.compressor.makeup_db, 0.0, 24.0),
        (effects.limiter.ceiling_db, -12.0, 0.0),
        (effects.limiter.threshold_db, -24.0, 0.0),
        (effects.limiter.release_ms, 1.0, 1000.0),
    ];
    for band in &effects.eq.bands {
        ranges.push((band.frequency_hz, 20.0, 20_000.0));
        ranges.push((band.gain_db, -18.0, 18.0));
        ranges.push((band.q, 0.1, 10.0));
    }
    ranges
        .iter()
        .all(|(value, min, max)| value.is_finite() && (*min..=*max).contains(value))
}

fn validate_positive_finite(label: &str, value: f64) -> Result<(), String> {
    if value.is_finite() && value > 0.0 {
        Ok(())
    } else {
        Err(format!("Project {label} must be a positive finite value."))
    }
}

fn validate_unit_interval(label: &str, value: f32) -> Result<(), String> {
    if value.is_finite() && (0.0..=1.0).contains(&value) {
        Ok(())
    } else {
        Err(format!("Project {label} must be between 0 and 1."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{EffectPluginKind, TrackChannelStrip};

    #[test]
    fn older_pattern_parts_default_to_unity_volume() {
        let part: PatternPartProject = serde_json::from_str(
            r#"{"track_idx":1,"midi_clip":{"name":"Kick","length_beats":4.0,"notes":[]}}"#,
        )
        .unwrap();
        assert_eq!(part.volume, 1.0);
        assert!(part.enabled);
        assert!(!part.soloed);
    }

    #[test]
    fn pattern_clip_project_content_preserves_legacy_serialization_tag() {
        let encoded =
            serde_json::to_value(ClipContentProject::PatternClip { pattern_id: 42 }).unwrap();
        assert_eq!(encoded["type"], "pattern");
        assert_eq!(encoded["pattern_id"], 42);

        let decoded: ClipContentProject =
            serde_json::from_value(serde_json::json!({"type": "pattern", "pattern_id": 42}))
                .unwrap();
        assert!(matches!(
            decoded,
            ClipContentProject::PatternClip { pattern_id: 42 }
        ));
    }

    fn demo_snapshot() -> ProjectSnapshot {
        let mut arrangement = Arrangement::create_demo_project(8_000);
        arrangement.set_lane_enabled(2, false);
        let active_midi_clip = MidiClip::generate_demo_arpeggio();
        let active_audio_clip =
            AudioClip::from_stereo_samples("Test audio", 8_000, vec![0.25, -0.25].repeat(128))
                .unwrap();
        let audio_clip_id = arrangement.add_clip(ArrangementClip::new_audio(
            0,
            "Playlist audio",
            0,
            0.0,
            4.0,
            Arc::new(active_audio_clip.clone()),
            (240, 140, 40),
        ));
        arrangement
            .find_clip_mut(audio_clip_id)
            .unwrap()
            .mixer_track_idx = 3;
        let mut pattern = MidiPattern::new(1, "Verse");
        let mut kick = active_midi_clip.clone();
        kick.name = "Kick".into();
        pattern.add_part(1, kick).unwrap();
        pattern.parts[0].volume = 0.75;
        pattern.parts[0].instrument.synth.oscillators[1].waveform =
            super::super::synth::Waveform::Triangle;
        pattern.parts[0].instrument.synth.bass.level = 0.3;
        pattern.parts[0].instrument.plugin = PluginKind::AudioSampler;
        pattern.parts[0].instrument.sample_id = Some(99);
        pattern.parts[0].midi_clip.name = PluginKind::AudioSampler.label().to_string();
        pattern.add_part(2, MidiClip::new("Snare", 4.0)).unwrap();
        pattern.parts[1].volume = 1.25;
        pattern.parts[1].enabled = false;
        pattern.add_part(3, MidiClip::new("Hats", 4.0)).unwrap();
        pattern.parts[2].volume = 0.5;
        pattern.place_as_clip(&mut arrangement, 32.0, 4).unwrap();
        let patterns = vec![pattern];
        arrangement.add_lane().unwrap();
        arrangement.add_lane().unwrap();
        let mut tracks =
            std::array::from_fn(|index| TrackChannelStrip::new(0.5 + index as f32 * 0.1, 0.0));
        tracks[1].muted = true;
        tracks[2].soloed = true;
        let mut effects = [TrackEffectsConfig::default(); MAX_TRACKS];
        effects[2].eq.enabled = true;
        effects[2].eq.gain_db = 6.0;
        effects[2].add_plugin(EffectPluginKind::ParametricEq);
        effects[2].add_plugin(EffectPluginKind::OxideLimiter);
        let mut master_effects = TrackEffectsConfig::default();
        master_effects.limiter.enabled = true;
        master_effects.limiter.ceiling_db = -0.3;
        master_effects.add_plugin(EffectPluginKind::OxideLimiter);
        master_effects.add_plugin(EffectPluginKind::Reverb);
        ProjectSnapshot::capture(ProjectCapture {
            bpm: 123.0,
            time_signature: [4, 4],
            playhead_frame: 12_345,
            master_volume: 0.7,
            master_muted: false,
            master_effects,
            looping: true,
            playback_source: PlaybackSource::Playlist,
            metronome_enabled: true,
            metronome_volume: 0.4,
            active_midi_clip: &active_midi_clip,
            active_audio_clip: Some(&active_audio_clip),
            tracks: &tracks,
            effects: &effects,
            track_count: 6,
            arrangement: &arrangement,
            patterns: &patterns,
            instrument_samples: &[InstrumentSample {
                id: 99,
                name: active_audio_clip.name.clone(),
                sample_rate: active_audio_clip.sample_rate,
                samples: Arc::clone(&active_audio_clip.samples),
            }],
            flux_samplers: &[],
            selected_pattern_id: Some(1),
        })
        .unwrap()
    }

    #[test]
    fn project_round_trip_preserves_arrangement_mixer_and_audio_assets() {
        let snapshot = demo_snapshot();
        let path = std::env::temp_dir().join(format!(
            "oxide-project-roundtrip-{}.oxide",
            std::process::id()
        ));
        snapshot.save(&path).unwrap();
        let loaded = ProjectSnapshot::load(&path).unwrap();
        std::fs::remove_file(path).unwrap();

        assert_eq!(loaded.bpm, 123.0);
        assert_eq!(loaded.time_signature, [4, 4]);
        assert_eq!(loaded.playhead_frame, 12_345);
        assert_eq!(loaded.tracks[2].volume, 0.7);
        assert!(loaded.tracks[1].muted);
        assert!(loaded.tracks[2].soloed);
        assert!(loaded.tracks[2].effects.eq.enabled);
        assert_eq!(loaded.tracks[2].effects.eq.gain_db, 6.0);
        assert_eq!(loaded.track_count, 6);
        assert_eq!(loaded.arrangement.lane_count, 6);
        assert!(!loaded.arrangement.is_lane_enabled(2));
        assert!(loaded.arrangement.is_lane_enabled(0));
        assert_eq!(loaded.arrangement.clips.len(), 6);
        assert_eq!(loaded.active_midi_clip.notes.len(), 36);
        assert_eq!(loaded.patterns.len(), 1);
        assert_eq!(loaded.patterns[0].name, "Verse");
        assert_eq!(loaded.patterns[0].parts.len(), 3);
        assert_eq!(loaded.patterns[0].parts[0].midi_clip.name, "Audio Sampler");
        assert_eq!(loaded.patterns[0].parts[1].midi_clip.name, "OxyGen Synth");
        assert_eq!(loaded.patterns[0].parts[2].midi_clip.name, "OxyGen Synth");
        assert_eq!(loaded.instrument_samples.len(), 1);
        assert_eq!(loaded.instrument_samples[0].id, 99);
        assert_eq!(loaded.instrument_samples[0].samples.len(), 256);
        assert_eq!(loaded.patterns[0].parts[0].instrument.sample_id, Some(99));
        assert_eq!(loaded.patterns[0].parts[0].volume, 0.75);
        assert_eq!(
            loaded.patterns[0].parts[0].instrument.synth.oscillators[1].waveform,
            super::super::synth::Waveform::Triangle
        );
        assert_eq!(loaded.patterns[0].parts[0].instrument.synth.bass.level, 0.3);
        assert_eq!(loaded.patterns[0].parts[1].volume, 1.25);
        assert!(!loaded.patterns[0].parts[1].enabled);
        assert!(loaded.patterns[0].parts[0].enabled);
        assert_eq!(loaded.patterns[0].parts[2].volume, 0.5);
        assert_eq!(loaded.selected_pattern_id, Some(1));
        assert!(loaded.master_effects.limiter.enabled);
        assert_eq!(loaded.master_effects.limiter.ceiling_db, -0.3);
        assert_eq!(
            loaded.tracks[2].effects.added_plugins(),
            vec![
                EffectPluginKind::ParametricEq,
                EffectPluginKind::OxideLimiter
            ]
        );
        assert_eq!(
            loaded.master_effects.added_plugins(),
            vec![EffectPluginKind::OxideLimiter, EffectPluginKind::Reverb]
        );
        assert!(loaded.arrangement.clips.iter().any(|clip| {
            clip.kind == ArrangementClipKind::PatternClip && clip.pattern_id == Some(1)
        }));
        assert!(
            loaded
                .active_audio_clip
                .as_ref()
                .is_some_and(|audio| audio.frames > 0)
        );
        assert!(loaded.arrangement.clips.iter().any(|clip| {
            clip.kind == ArrangementClipKind::Audio
                && clip
                    .audio_clip
                    .as_ref()
                    .is_some_and(|audio| audio.frames > 0)
                && clip.mixer_track_idx == 3
        }));
    }

    #[test]
    fn playlist_lane_count_round_trips_independently_of_mixer_track_count() {
        let mut snapshot = demo_snapshot();
        snapshot.document.arrangement.lane_count = 4;
        let path = std::env::temp_dir().join(format!(
            "oxide-project-independent-lanes-{}.oxide",
            std::process::id()
        ));
        snapshot.save(&path).unwrap();
        let loaded = ProjectSnapshot::load(&path).unwrap();
        std::fs::remove_file(path).unwrap();

        assert_eq!(loaded.track_count, 6);
        assert_eq!(loaded.arrangement.lane_count, 4);
    }

    #[test]
    fn legacy_four_track_projects_still_load() {
        let snapshot = demo_snapshot();
        let mut legacy = serde_json::to_value(snapshot.document).unwrap();
        legacy["schema_version"] = 1.into();
        legacy.as_object_mut().unwrap().remove("track_count");
        legacy["arrangement"]
            .as_object_mut()
            .unwrap()
            .remove("lane_count");
        legacy["tracks"].as_array_mut().unwrap().truncate(4);
        for clip in legacy["arrangement"]["clips"].as_array_mut().unwrap() {
            let object = clip.as_object_mut().unwrap();
            let lane = object.remove("lane_idx").unwrap();
            object.insert("track_idx".into(), lane);
            object.remove("mixer_track_idx");
        }
        let document: ProjectDocument = serde_json::from_value(legacy).unwrap();

        validate_document(&document).unwrap();
        assert_eq!(document.track_count, 4);
        assert_eq!(document.tracks.len(), 4);
        assert_eq!(document.arrangement.resolved_lane_count(4), 4);
    }

    #[test]
    fn project_load_rejects_bad_magic_and_truncated_audio() {
        let path = std::env::temp_dir().join(format!(
            "oxide-project-invalid-{}.oxide",
            std::process::id()
        ));
        std::fs::write(&path, b"not oxide").unwrap();
        assert!(ProjectSnapshot::load(&path).is_err());
        demo_snapshot().save(&path).unwrap();
        let size = std::fs::metadata(&path).unwrap().len();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(size - 1)
            .unwrap();
        assert!(ProjectSnapshot::load(&path).is_err());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn midi_project_restore_rejects_non_finite_notes() {
        let clip = MidiClipProject {
            name: "Invalid".into(),
            length_beats: 4.0,
            notes: vec![MidiNoteProject {
                id: 1,
                pitch: 60,
                start_beat: f64::NAN,
                duration_beats: 1.0,
                velocity: 100,
            }],
        };
        assert!(clip.restore().is_err());
    }

    #[test]
    fn restored_midi_clip_keeps_note_ids_unique_after_deletions() {
        let mut clip = MidiClip::new("IDs", 4.0);
        for pitch in 60..65 {
            clip.add_note(pitch, 0.0, 1.0, 100);
        }
        clip.remove_note(1);
        clip.remove_note(2);
        clip.remove_note(3);

        let mut restored = MidiClipProject::from(&clip).restore().unwrap();

        assert_eq!(restored.notes[0].id, 4);
        assert_eq!(restored.notes[1].id, 5);
        assert_eq!(restored.add_note(72, 2.0, 0.5, 90), 6);
    }

    #[test]
    fn added_effects_round_trip_serialization_and_deserialization() {
        let mut snapshot = demo_snapshot();

        // Track 0 gets Oxide Limiter + Stereo Delay
        snapshot.document.tracks[0].effects = TrackEffectsConfig::default();
        snapshot.document.tracks[0]
            .effects
            .add_plugin(EffectPluginKind::OxideLimiter);
        snapshot.document.tracks[0]
            .effects
            .add_plugin(EffectPluginKind::StereoDelay);

        // Track 1 gets Parametric EQ + Compressor + Reverb
        snapshot.document.tracks[1].effects = TrackEffectsConfig::default();
        snapshot.document.tracks[1]
            .effects
            .add_plugin(EffectPluginKind::ParametricEq);
        snapshot.document.tracks[1]
            .effects
            .add_plugin(EffectPluginKind::Compressor);
        snapshot.document.tracks[1]
            .effects
            .add_plugin(EffectPluginKind::Reverb);

        // Master gets Oxide Limiter + Reverb
        snapshot.document.master_effects = TrackEffectsConfig::default();
        snapshot
            .document
            .master_effects
            .add_plugin(EffectPluginKind::OxideLimiter);
        snapshot
            .document
            .master_effects
            .add_plugin(EffectPluginKind::Reverb);

        let path = std::env::temp_dir().join(format!(
            "oxide-added-effects-test-{}.oxide",
            std::process::id()
        ));
        snapshot.save(&path).unwrap();
        let loaded = ProjectSnapshot::load(&path).unwrap();
        let _ = std::fs::remove_file(path);

        assert_eq!(
            loaded.tracks[0].effects.added_plugins(),
            vec![
                EffectPluginKind::OxideLimiter,
                EffectPluginKind::StereoDelay
            ]
        );
        assert!(loaded.tracks[0].effects.limiter.enabled);
        assert!(loaded.tracks[0].effects.delay.enabled);

        assert_eq!(
            loaded.tracks[1].effects.added_plugins(),
            vec![
                EffectPluginKind::ParametricEq,
                EffectPluginKind::Compressor,
                EffectPluginKind::Reverb,
            ]
        );
        assert!(loaded.tracks[1].effects.eq.enabled);
        assert!(loaded.tracks[1].effects.compressor.enabled);
        assert!(loaded.tracks[1].effects.reverb.enabled);

        assert_eq!(
            loaded.master_effects.added_plugins(),
            vec![EffectPluginKind::OxideLimiter, EffectPluginKind::Reverb]
        );
        assert!(loaded.master_effects.limiter.enabled);
        assert!(loaded.master_effects.reverb.enabled);
    }
}
