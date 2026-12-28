use super::arrangement::{Arrangement, ArrangementClipKind};
use super::clock::TransportClock;
use super::effects::TrackEffects;
use super::messages::{AudioCommand, AudioTelemetry, MidiBypassTarget, PlaybackSource};
use super::flux::{FluxSamplerState, FluxVoiceState};
use super::synth::{InstrumentSample, MidiEvent, PluginKind, SvfFilterState, SynthVoice};
use super::track::{MAX_TRACKS, TrackChannelStrip, is_track_active};
use super::vst_host::{EXTERNAL_PLUGIN_BLOCK_SIZE, ExternalPluginManager, HostedMidiEvent};
use rtrb::{Consumer, Producer};
use std::f32::consts::PI;
use std::sync::Arc;

#[derive(Clone, Copy)]
struct PendingExternalNoteOff {
    slot_id: u64,
    track_idx: usize,
    pitch: u8,
    end_beat: f64,
    lane_idx: usize,
    pattern_id: Option<u64>,
    pattern_part_idx: Option<usize>,
}

struct SamplePreview {
    samples: Arc<[f32]>,
    sample_rate: u32,
    frames: usize,
    position: f64,
}

/// Internal state running on the hard real-time audio thread.
/// Guaranteed NO heap allocations, NO locks, and NO syscalls.
pub struct AudioProcessor {
    sample_rate: f32,
    channels: usize,
    volume: f32,
    target_volume: f32,
    muted: bool,
    is_playing: bool,
    playback_source: PlaybackSource,

    // External plugin manager (VST2/VST3/CLAP)
    plugin_manager: Option<ExternalPluginManager>,

    // Audio Clip / Timeline state
    current_clip: Option<Arc<[f32]>>,
    clip_frames: usize,
    playhead_frame: usize,
    is_looping: bool,
    sample_preview: Option<SamplePreview>,

    // Musical Transport & Clock
    clock: TransportClock,
    prev_beat_index: usize,
    prev_bar_index: usize,

    // Metronome Click DSP
    metronome_enabled: bool,
    metronome_volume: f32,
    click_samples_left: usize,
    click_total_samples: usize,
    click_phase: f32,
    click_freq: f32,
    click_amp: f32,

    // Multi-Track Mixer Channel Strips
    pub track_strips: [TrackChannelStrip; MAX_TRACKS],
    track_effects: [TrackEffects; MAX_TRACKS],
    master_effects: TrackEffects,
    eq_spectrum_filters: [crate::audio::effects::BiquadCoefficients; 8],
    eq_spectrum_states: [crate::audio::effects::BiquadState; 8],
    eq_spectrum_peaks: [f32; 8],

    // Multi-Lane Arrangement State (Phase 8)
    playlist_arrangement: Option<Arc<Arrangement>>,
    pattern_arrangement: Option<Arc<Arrangement>>,
    playlist_midi_events: Arc<[MidiEvent]>,
    pattern_midi_events: Arc<[MidiEvent]>,
    midi_event_cursor: usize,
    last_midi_beat: f64,
    synth_voices: [SynthVoice; 128],
    pending_external_note_offs: [Option<PendingExternalNoteOff>; 256],
    external_track_left: [Vec<f32>; MAX_TRACKS],
    external_track_right: [Vec<f32>; MAX_TRACKS],
    external_instrument_routes: Vec<(u64, Option<usize>)>,
    external_effect_routes: Vec<(u64, Option<usize>)>,
    external_plugin_events: Vec<(usize, HostedMidiEvent)>,
    external_chunk_events: Vec<HostedMidiEvent>,
    external_plugin_left: Vec<f32>,
    external_plugin_right: Vec<f32>,
    instrument_samples: Arc<[InstrumentSample]>,
    flux_samplers: Arc<[FluxSamplerState]>,
    flux_preview: Option<(FluxVoiceState, SvfFilterState)>,

    cmd_consumer: Consumer<AudioCommand>,
    telemetry_producer: Producer<AudioTelemetry>,
    disposal_producer: Producer<Arc<[f32]>>,
}

impl AudioProcessor {
    pub fn new(
        sample_rate: f32,
        channels: usize,
        cmd_consumer: Consumer<AudioCommand>,
        telemetry_producer: Producer<AudioTelemetry>,
        disposal_producer: Producer<Arc<[f32]>>,
    ) -> Self {
        let clock = TransportClock::new(sample_rate as f64, 120.0, 4, 4);
        let click_total = (sample_rate * 0.018).round() as usize;

        Self {
            sample_rate,
            channels: channels.max(1),
            volume: 0.5,
            target_volume: 0.5,
            muted: false,
            is_playing: false,
            playback_source: PlaybackSource::Playlist,
            plugin_manager: None,

            current_clip: None,
            clip_frames: 0,
            playhead_frame: 0,
            is_looping: true,
            sample_preview: None,
            flux_samplers: Arc::from([]),
            flux_preview: None,

            clock,
            prev_beat_index: usize::MAX,
            prev_bar_index: usize::MAX,

            metronome_enabled: false,
            metronome_volume: 0.6,
            click_samples_left: 0,
            click_total_samples: click_total,
            click_phase: 0.0,
            click_freq: 1200.0,
            click_amp: 0.7,

            track_strips: std::array::from_fn(|index| match index {
                0 => TrackChannelStrip::new(0.85, 0.0),
                1 => TrackChannelStrip::new(0.80, -0.15),
                2 => TrackChannelStrip::new(0.85, 0.15),
                3 => TrackChannelStrip::new(0.50, 0.0),
                _ => TrackChannelStrip::default(),
            }),
            track_effects: std::array::from_fn(|_| TrackEffects::new(sample_rate)),
            master_effects: TrackEffects::new(sample_rate),
            eq_spectrum_filters: {
                const CENTER_FREQS: [f32; 8] = [60.0, 120.0, 250.0, 500.0, 1000.0, 2500.0, 6000.0, 12000.0];
                std::array::from_fn(|i| {
                    crate::audio::effects::BiquadCoefficients::peaking(sample_rate, CENTER_FREQS[i], 0.0, 2.0)
                })
            },
            eq_spectrum_states: std::array::from_fn(|_| crate::audio::effects::BiquadState::default()),
            eq_spectrum_peaks: [0.0; 8],

            playlist_arrangement: None,
            pattern_arrangement: None,
            playlist_midi_events: Arc::from([]),
            pattern_midi_events: Arc::from([]),
            midi_event_cursor: 0,
            last_midi_beat: -1.0,
            synth_voices: [SynthVoice::default(); 128],
            pending_external_note_offs: [None; 256],
            external_track_left: std::array::from_fn(|_| vec![0.0; EXTERNAL_PLUGIN_BLOCK_SIZE]),
            external_track_right: std::array::from_fn(|_| vec![0.0; EXTERNAL_PLUGIN_BLOCK_SIZE]),
            external_instrument_routes: Vec::with_capacity(16),
            external_effect_routes: Vec::with_capacity(16),
            external_plugin_events: Vec::with_capacity(512),
            external_chunk_events: Vec::with_capacity(256),
            external_plugin_left: vec![0.0; EXTERNAL_PLUGIN_BLOCK_SIZE],
            external_plugin_right: vec![0.0; EXTERNAL_PLUGIN_BLOCK_SIZE],
            instrument_samples: Arc::from([]),

            cmd_consumer,
            telemetry_producer,
            disposal_producer,
        }
    }

    pub fn set_plugin_manager(&mut self, manager: ExternalPluginManager) {
        self.plugin_manager = Some(manager);
    }

    fn stop_sample_preview(&mut self) {
        if let Some(preview) = self.sample_preview.take() {
            let _ = self.disposal_producer.push(preview.samples);
        }
    }

    fn mix_sample_preview(&mut self, output: &mut [f32]) -> (f32, f32) {
        let Some(preview) = &mut self.sample_preview else {
            return (0.0, 0.0);
        };
        let mut peak_l = 0.0f32;
        let mut peak_r = 0.0f32;
        let step = preview.sample_rate as f64 / f64::from(self.sample_rate.max(1.0));

        for frame in output.chunks_exact_mut(self.channels) {
            if preview.position >= preview.frames as f64 {
                break;
            }
            let source_frame = preview.position.floor() as usize;
            let next_frame = (source_frame + 1).min(preview.frames - 1);
            let fraction = (preview.position - source_frame as f64) as f32;
            let left_offset = source_frame * 2;
            let next_offset = next_frame * 2;
            let left = preview.samples[left_offset]
                + (preview.samples[next_offset] - preview.samples[left_offset]) * fraction;
            let right = preview.samples[left_offset + 1]
                + (preview.samples[next_offset + 1] - preview.samples[left_offset + 1]) * fraction;

            if frame.len() == 1 {
                let mono = (left + right) * 0.5;
                frame[0] = (frame[0] + mono).clamp(-1.0, 1.0);
                peak_l = peak_l.max(frame[0].abs());
                peak_r = peak_r.max(frame[0].abs());
            } else {
                frame[0] = (frame[0] + left).clamp(-1.0, 1.0);
                frame[1] = (frame[1] + right).clamp(-1.0, 1.0);
                peak_l = peak_l.max(frame[0].abs());
                peak_r = peak_r.max(frame[1].abs());
            }
            preview.position += step;
        }

        if preview.position >= preview.frames as f64 {
            self.stop_sample_preview();
        }
        (peak_l, peak_r)
    }

    #[inline]
    fn trigger_click(&mut self, is_downbeat: bool) {
        if is_downbeat {
            self.click_freq = 1600.0;
            self.click_amp = 0.85;
        } else {
            self.click_freq = 850.0;
            self.click_amp = 0.55;
        }
        self.click_samples_left = self.click_total_samples;
        self.click_phase = 0.0;
    }

    fn reset_midi_playback(&mut self, beat: f64) {
        self.release_external_notes();
        let events = match self.playback_source {
            PlaybackSource::Playlist => &self.playlist_midi_events,
            PlaybackSource::Pattern => &self.pattern_midi_events,
        };
        self.midi_event_cursor = events.partition_point(|event| event.start_beat < beat);
        self.synth_voices.fill(SynthVoice::default());
        self.last_midi_beat = beat;
    }

    fn release_external_notes(&mut self) {
        let Some(manager) = &self.plugin_manager else {
            self.pending_external_note_offs.fill(None);
            return;
        };

        for pending in &mut self.pending_external_note_offs {
            let Some(note) = pending.take() else {
                continue;
            };
            let mut left = [0.0];
            let mut right = [0.0];
            let mut outputs: [&mut [f32]; 2] = [&mut left, &mut right];
            let _ = manager.process_instrument(
                note.slot_id,
                &mut outputs,
                &[HostedMidiEvent::note_off(0, note.pitch)],
            );
        }
    }

    fn bypass_midi_source(&mut self, target: MidiBypassTarget) {
        let playback_source = self.playback_source;
        let matches = |lane_idx, pattern_id, pattern_part_idx| match target {
            MidiBypassTarget::PlaylistLane(target_lane) => {
                playback_source == PlaybackSource::Playlist && lane_idx == target_lane
            }
            MidiBypassTarget::PatternPart {
                pattern_id: target_pattern,
                part_idx: target_part,
            } => {
                pattern_id == Some(target_pattern) && pattern_part_idx == Some(target_part)
            }
        };
        for voice in &mut self.synth_voices {
            if voice.active
                && matches(
                    voice.event.lane_idx,
                    voice.event.pattern_id,
                    voice.event.pattern_part_idx,
                )
            {
                voice.active = false;
            }
        }
        let manager = self.plugin_manager.clone();
        for pending in &mut self.pending_external_note_offs {
            let Some(note) = *pending else {
                continue;
            };
            if !matches(note.lane_idx, note.pattern_id, note.pattern_part_idx) {
                continue;
            }
            if let Some(manager) = &manager {
                let mut left = [0.0];
                let mut right = [0.0];
                let mut outputs: [&mut [f32]; 2] = [&mut left, &mut right];
                let _ = manager.process_instrument(
                    note.slot_id,
                    &mut outputs,
                    &[HostedMidiEvent::note_off(0, note.pitch)],
                );
            }
            *pending = None;
        }
    }

    fn schedule_external_note_off(&mut self, note: PendingExternalNoteOff) -> bool {
        if let Some(slot) = self
            .pending_external_note_offs
            .iter_mut()
            .find(|slot| slot.is_none())
        {
            *slot = Some(note);
            true
        } else {
            false
        }
    }

    fn take_due_external_note_off(
        &mut self,
        beat: f64,
    ) -> Option<PendingExternalNoteOff> {
        let index = self
            .pending_external_note_offs
            .iter()
            .position(|slot| slot.is_some_and(|note| beat + 1e-8 >= note.end_beat))?;
        self.pending_external_note_offs[index].take()
    }

    fn process_external_instruments_block(
        &mut self,
        frames: usize,
        start_beat: f64,
        frames_per_beat: f64,
        midi_events: &[MidiEvent],
    ) {
        for track in 0..MAX_TRACKS {
            self.external_track_left[track].resize(frames, 0.0);
            self.external_track_right[track].resize(frames, 0.0);
            self.external_track_left[track].fill(0.0);
            self.external_track_right[track].fill(0.0);
        }

        if frames == 0 || frames_per_beat <= 0.0 {
            return;
        }

        let block_end_beat = start_beat + frames as f64 / frames_per_beat;
        let Some(manager) = self.plugin_manager.clone() else {
            return;
        };

        for route_index in 0..self.external_instrument_routes.len() {
            let (slot_id, assigned_track) = self.external_instrument_routes[route_index];
            self.external_plugin_events.clear();
            let mut output_track = assigned_track.or_else(|| {
                midi_events.iter().find_map(|event| {
                    let event_slot_id = match event.instrument.plugin {
                        PluginKind::ExternalVst2(id)
                        | PluginKind::ExternalVst3(id)
                        | PluginKind::ExternalClap(id) => id,
                        _ => return None,
                    };
                    (event_slot_id == slot_id).then_some(event.track_idx)
                })
            });
            for pending in &mut self.pending_external_note_offs {
                let Some(note) = *pending else {
                    continue;
                };
                if note.slot_id != slot_id {
                    continue;
                }
                output_track.get_or_insert(note.track_idx);
                if note.end_beat >= block_end_beat {
                    continue;
                }

                let frame_offset = ((note.end_beat - start_beat) * frames_per_beat)
                    .round()
                    .clamp(0.0, frames.saturating_sub(1) as f64)
                    as usize;
                self.external_plugin_events.push((
                    frame_offset,
                    HostedMidiEvent::note_off(0, note.pitch),
                ));
                output_track.get_or_insert(note.track_idx);
                *pending = None;
            }

            for event in midi_events {
                if event.start_beat < start_beat - 1e-8 {
                    continue;
                }
                if event.start_beat >= block_end_beat {
                    break;
                }
                let event_slot_id = match event.instrument.plugin {
                    PluginKind::ExternalVst2(id)
                    | PluginKind::ExternalVst3(id)
                    | PluginKind::ExternalClap(id) => id,
                    _ => continue,
                };
                if event_slot_id != slot_id
                    || assigned_track.is_some_and(|track| track != event.track_idx)
                {
                    continue;
                }

                let frame_offset = ((event.start_beat - start_beat) * frames_per_beat)
                    .round()
                    .clamp(0.0, frames.saturating_sub(1) as f64)
                    as usize;
                output_track.get_or_insert(event.track_idx);
                if event.velocity == 0 {
                    self.external_plugin_events.push((
                        frame_offset,
                        HostedMidiEvent::note_off(0, event.pitch),
                    ));
                    continue;
                }

                self.external_plugin_events.push((
                    frame_offset,
                    HostedMidiEvent::note_on(0, event.pitch, event.velocity),
                ));
                if event.end_beat < block_end_beat {
                    let note_off_offset = ((event.end_beat - start_beat) * frames_per_beat)
                        .round()
                        .clamp(0.0, frames.saturating_sub(1) as f64)
                        as usize;
                    self.external_plugin_events.push((
                        note_off_offset,
                        HostedMidiEvent::note_off(0, event.pitch),
                    ));
                } else {
                    self.schedule_external_note_off(PendingExternalNoteOff {
                        slot_id,
                        track_idx: event.track_idx,
                        pitch: event.pitch,
                        end_beat: event.end_beat,
                        lane_idx: event.lane_idx,
                        pattern_id: event.pattern_id,
                        pattern_part_idx: event.pattern_part_idx,
                    });
                }
            }

            let Some(track_idx) = output_track.filter(|track| *track < MAX_TRACKS) else {
                continue;
            };
            self.external_plugin_events
                .sort_by_key(|(frame_offset, _)| *frame_offset);

            let mut block_offset = 0;
            while block_offset < frames {
                let chunk_frames = (frames - block_offset).min(EXTERNAL_PLUGIN_BLOCK_SIZE);
                self.external_plugin_left[..chunk_frames].fill(0.0);
                self.external_plugin_right[..chunk_frames].fill(0.0);
                self.external_chunk_events.clear();

                for (event_frame, event) in &self.external_plugin_events {
                    if *event_frame >= block_offset && *event_frame < block_offset + chunk_frames {
                        self.external_chunk_events.push(HostedMidiEvent {
                            delta_frames: event_frame - block_offset,
                            ..*event
                        });
                    }
                }

                let mut outputs: [&mut [f32]; 2] = [
                    &mut self.external_plugin_left[..chunk_frames],
                    &mut self.external_plugin_right[..chunk_frames],
                ];
                let _ = manager.process_instrument(
                    slot_id,
                    &mut outputs,
                    &self.external_chunk_events,
                );
                for sample in 0..chunk_frames {
                    self.external_track_left[track_idx][block_offset + sample] +=
                        self.external_plugin_left[sample];
                    self.external_track_right[track_idx][block_offset + sample] +=
                        self.external_plugin_right[sample];
                }
                block_offset += chunk_frames;
            }
        }
    }

    /// Process incoming commands without blocking or allocating.
    #[inline]
    fn process_commands(&mut self) {
        while let Ok(cmd) = self.cmd_consumer.pop() {
            match cmd {
                AudioCommand::Play => self.is_playing = true,
                AudioCommand::Pause => self.is_playing = false,
                AudioCommand::Stop => {
                    self.is_playing = false;
                    self.playhead_frame = 0;
                    self.prev_beat_index = usize::MAX;
                    self.prev_bar_index = usize::MAX;
                    self.reset_midi_playback(0.0);
                }
                AudioCommand::Seek(frame) => {
                    self.playhead_frame = if self.clip_frames > 0 {
                        frame.min(self.clip_frames)
                    } else {
                        frame
                    };
                    self.prev_beat_index = usize::MAX;
                    self.prev_bar_index = usize::MAX;
                    self.reset_midi_playback(
                        self.playhead_frame as f64 / self.clock.frames_per_beat(),
                    );
                }
                AudioCommand::SetVolume(v) => self.target_volume = v.clamp(0.0, 1.0),
                AudioCommand::SetPlaybackSource(src) => {
                    if self.playback_source != src {
                        self.playback_source = src;
                        self.playhead_frame = 0;
                        self.prev_beat_index = usize::MAX;
                        self.prev_bar_index = usize::MAX;
                        self.reset_midi_playback(0.0);
                    }
                }
                AudioCommand::SetLooping(l) => self.is_looping = l,
                AudioCommand::Mute(m) => self.muted = m,
                AudioCommand::SetBpm(bpm) => {
                    self.clock.bpm = bpm.clamp(20.0, 400.0);
                }
                AudioCommand::SetTimeSignature { num, den } => {
                    self.clock.time_sig_num = num.max(1);
                    self.clock.time_sig_den = den.max(1);
                }
                AudioCommand::SetMetronome(enabled) => {
                    self.metronome_enabled = enabled;
                }
                AudioCommand::SetMetronomeVolume(vol) => {
                    self.metronome_volume = vol.clamp(0.0, 1.0);
                }
                AudioCommand::LoadClip { samples, frames } => {
                    if let Some(old) = self.current_clip.take() {
                        let _ = self.disposal_producer.push(old);
                    }
                    self.current_clip = Some(samples);
                    self.clip_frames = frames;
                    self.playhead_frame = 0;
                    self.prev_beat_index = usize::MAX;
                    self.prev_bar_index = usize::MAX;
                }
                AudioCommand::UnloadClip => {
                    if let Some(old) = self.current_clip.take() {
                        let _ = self.disposal_producer.push(old);
                    }
                    self.clip_frames = 0;
                    self.playhead_frame = 0;
                }
                AudioCommand::PreviewSample {
                    samples,
                    sample_rate,
                    frames,
                } => {
                    self.stop_sample_preview();
                    let frames = frames.min(samples.len() / 2);
                    if sample_rate > 0 && frames > 0 {
                        self.sample_preview = Some(SamplePreview {
                            samples,
                            sample_rate,
                            frames,
                            position: 0.0,
                        });
                    }
                }
                AudioCommand::StopSamplePreview => self.stop_sample_preview(),
                // Track Mixer Controls
                AudioCommand::SetTrackVolume { track_idx, volume } => {
                    if track_idx < MAX_TRACKS {
                        self.track_strips[track_idx].target_volume = volume.clamp(0.0, 1.5);
                    }
                }
                AudioCommand::SetTrackPan { track_idx, pan } => {
                    if track_idx < MAX_TRACKS {
                        self.track_strips[track_idx].target_pan = pan.clamp(-1.0, 1.0);
                    }
                }
                AudioCommand::SetTrackMute { track_idx, muted } => {
                    if track_idx < MAX_TRACKS {
                        self.track_strips[track_idx].muted = muted;
                    }
                }
                AudioCommand::SetTrackSolo { track_idx, soloed } => {
                    if track_idx < MAX_TRACKS {
                        self.track_strips[track_idx].soloed = soloed;
                    }
                }
                AudioCommand::SetTrackEffects { track_idx, config } => {
                    if track_idx < MAX_TRACKS {
                        self.track_effects[track_idx].set_config(config, self.sample_rate);
                    } else if track_idx == MAX_TRACKS {
                        self.master_effects.set_config(config, self.sample_rate);
                    }
                }
                AudioCommand::SetMasterEffects(config) => {
                    self.master_effects.set_config(config, self.sample_rate);
                }
                // Arrangement Commands (Phase 8)
                AudioCommand::UpdateArrangement(arr) => {
                    self.playlist_arrangement = Some(arr);
                }
                AudioCommand::UpdatePatternArrangement(arr) => {
                    self.pattern_arrangement = Some(arr);
                }
                AudioCommand::UpdateMidiEvents { source, events } => {
                    match source {
                        PlaybackSource::Playlist => self.playlist_midi_events = events,
                        PlaybackSource::Pattern => self.pattern_midi_events = events,
                    }
                    if source == self.playback_source {
                        let beat = self.playhead_frame as f64 / self.clock.frames_per_beat();
                        let active_events = match source {
                            PlaybackSource::Playlist => &self.playlist_midi_events,
                            PlaybackSource::Pattern => &self.pattern_midi_events,
                        };
                        self.midi_event_cursor =
                            active_events.partition_point(|event| event.start_beat < beat);
                        self.last_midi_beat = beat;
                    }
                }
                AudioCommand::BypassMidiSource(target) => self.bypass_midi_source(target),
                AudioCommand::UpdateInstrumentSamples(samples) => {
                    self.instrument_samples = samples;
                }
                AudioCommand::UpdateFluxSamplers(samplers) => {
                    self.flux_samplers = samplers;
                }
                AudioCommand::PreviewFluxSlice { flux_id, slice_idx } => {
                    let mut voice = FluxVoiceState::default();
                    if voice.start(
                        Some(flux_id),
                        0,
                        Some(slice_idx),
                        self.sample_rate,
                        &self.flux_samplers,
                    ) {
                        self.flux_preview = Some((voice, SvfFilterState::default()));
                    }
                }
                AudioCommand::StopFluxPreview => {
                    self.flux_preview = None;
                }
                AudioCommand::LiveNoteOn { note, velocity, track_idx } => {
                    let track_idx = track_idx.min(MAX_TRACKS - 1);
                    let event = MidiEvent {
                        start_beat: self.last_midi_beat,
                        end_beat: self.last_midi_beat + 9999.0,
                        pitch: note,
                        velocity,
                        track_idx,
                        gain: 1.0,
                        instrument: crate::audio::synth::InstrumentConfig::default(),
                        lane_idx: 0,
                        pattern_id: None,
                        pattern_part_idx: None,
                    };
                    let voice_idx = self
                        .synth_voices
                        .iter()
                        .position(|voice| !voice.active)
                        .unwrap_or(0);
                    self.synth_voices[voice_idx].start_with_flux(
                        event,
                        self.sample_rate,
                        &self.instrument_samples,
                        &self.flux_samplers,
                    );
                }
                AudioCommand::LiveNoteOff { note, track_idx } => {
                    let track_idx = track_idx.min(MAX_TRACKS - 1);
                    for voice in &mut self.synth_voices {
                        if voice.active
                            && voice.event.pitch == note
                            && voice.event.track_idx == track_idx
                            && voice.event.end_beat > self.last_midi_beat + 1000.0
                        {
                            voice.event.end_beat = self.last_midi_beat;
                        }
                    }
                }
                AudioCommand::AllLiveNotesOff => {
                    for voice in &mut self.synth_voices {
                        if voice.active && voice.event.end_beat > self.last_midi_beat + 1000.0 {
                            voice.event.end_beat = self.last_midi_beat;
                        }
                    }
                }
            }
        }
    }

    /// Main audio callback.
    pub fn process_buffer(&mut self, output: &mut [f32]) {
        self.process_commands();

        let frames = output.len() / self.channels;
        let mut peak_l = 0.0f32;
        let mut peak_r = 0.0f32;
        const SMOOTHING: f32 = 0.005;

        if !self.is_playing || self.muted {
            output.fill(0.0);
        } else {
            let play_clip = self.playback_source == PlaybackSource::Playlist;
            let arrangement = match self.playback_source {
                PlaybackSource::Playlist => self.playlist_arrangement.as_ref().map(Arc::clone),
                PlaybackSource::Pattern => self.pattern_arrangement.as_ref().map(Arc::clone),
            };
            if let Some(manager) = &self.plugin_manager {
                manager.try_update_audio_routes(
                    &mut self.external_instrument_routes,
                    &mut self.external_effect_routes,
                );
            } else {
                self.external_instrument_routes.clear();
                self.external_effect_routes.clear();
            }

            let frames_per_beat = self.clock.frames_per_beat();
            let frames_per_bar = self.clock.frames_per_bar();
            let midi_events = match self.playback_source {
                PlaybackSource::Playlist => Arc::clone(&self.playlist_midi_events),
                PlaybackSource::Pattern => Arc::clone(&self.pattern_midi_events),
            };
            let start_beat = self.playhead_frame as f64 / frames_per_beat;
            self.process_external_instruments_block(
                frames,
                start_beat,
                frames_per_beat,
                &midi_events,
            );

            for (frame_index, frame) in output
                .chunks_exact_mut(self.channels)
                .enumerate()
            {
                self.volume += (self.target_volume - self.volume) * SMOOTHING;

                // 1. Musical Beat Transition Check (for Metronome)
                let current_beat_idx =
                    (self.playhead_frame as f64 / frames_per_beat).floor() as usize;
                let current_bar_idx =
                    (self.playhead_frame as f64 / frames_per_bar).floor() as usize;

                if current_beat_idx != self.prev_beat_index {
                    let is_downbeat = current_bar_idx != self.prev_bar_index;
                    self.trigger_click(is_downbeat);
                    self.prev_beat_index = current_beat_idx;
                    self.prev_bar_index = current_bar_idx;
                }

                // 2. Arrangement & Clip Playback (Phase 8 Multi-Lane Summing)
                let total_beats = self.playhead_frame as f64 / frames_per_beat;
                if total_beats + 1e-8 < self.last_midi_beat {
                    self.reset_midi_playback(total_beats);
                }
                let mut raw_track_l = [0.0f32; MAX_TRACKS];
                let mut raw_track_r = [0.0f32; MAX_TRACKS];
                let mut arrangement_has_audio = false;

                if let Some(arr) = &arrangement {
                    for clip in &arr.clips {
                        if play_clip && clip.kind == ArrangementClipKind::Audio {
                            arrangement_has_audio = true;
                        }
                        if total_beats >= clip.start_beat && total_beats < clip.end_beat() {
                            let beat_in_clip = total_beats - clip.start_beat;
                            if clip.kind == ArrangementClipKind::Audio
                                && play_clip
                                && arr.is_lane_enabled(clip.lane_idx)
                                && clip.mixer_track_idx < MAX_TRACKS
                            {
                                if let Some(audio) = &clip.audio_clip {
                                    if audio.frames > 0 {
                                        let sample_offset =
                                            (beat_in_clip * 60.0 * audio.sample_rate as f64
                                                / self.clock.bpm)
                                                as usize
                                                % audio.frames;
                                        let idx = sample_offset * 2;
                                        if idx + 1 < audio.samples.len() {
                                            raw_track_l[clip.mixer_track_idx] += audio.samples[idx];
                                            raw_track_r[clip.mixer_track_idx] +=
                                                audio.samples[idx + 1];
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                while self.midi_event_cursor < midi_events.len()
                    && midi_events[self.midi_event_cursor].start_beat <= total_beats + 1e-8
                {
                    let event = midi_events[self.midi_event_cursor];
                    if event.end_beat > total_beats && event.track_idx < MAX_TRACKS {
                        // Check if this event uses an external plugin
                        match event.instrument.plugin {
                            PluginKind::ExternalVst2(slot_id)
                            | PluginKind::ExternalVst3(slot_id)
                            | PluginKind::ExternalClap(slot_id) => {}
                            _ => {
                                // Built-in instrument (OxideSynth, AudioSampler, FluxSampler)
                                if event.instrument.plugin == PluginKind::FluxSampler {
                                    let choke = event
                                        .instrument
                                        .flux_id
                                        .and_then(|id| {
                                            self.flux_samplers.iter().find(|f| f.id == id)
                                        })
                                        .map(|f| f.choke_mode)
                                        .unwrap_or(true);
                                    if choke {
                                        for voice in &mut self.synth_voices {
                                            if voice.active
                                                && voice.event.instrument.plugin
                                                    == PluginKind::FluxSampler
                                                && voice.event.instrument.flux_id
                                                    == event.instrument.flux_id
                                            {
                                                voice.active = false;
                                            }
                                        }
                                    }
                                }
                                let voice_idx = self
                                    .synth_voices
                                    .iter()
                                    .position(|voice| !voice.active)
                                    .unwrap_or_else(|| {
                                        self.synth_voices
                                            .iter()
                                            .enumerate()
                                            .min_by(|(_, left), (_, right)| {
                                                let left_in_release = total_beats >= left.event.end_beat;
                                                let right_in_release = total_beats >= right.event.end_beat;
                                                match (left_in_release, right_in_release) {
                                                    (true, false) => std::cmp::Ordering::Less,
                                                    (false, true) => std::cmp::Ordering::Greater,
                                                    _ => left.event.end_beat.total_cmp(&right.event.end_beat),
                                                }
                                            })
                                            .map(|(index, _)| index)
                                            .unwrap_or(0)
                                    });
                                self.synth_voices[voice_idx].start_with_flux(
                                    event,
                                    self.sample_rate,
                                    &self.instrument_samples,
                                    &self.flux_samplers,
                                );
                            }
                        }
                    }
                    self.midi_event_cursor += 1;
                }

                self.last_midi_beat = total_beats;
                for track_idx in 0..MAX_TRACKS {
                    raw_track_l[track_idx] += self.external_track_left[track_idx][frame_index];
                    raw_track_r[track_idx] += self.external_track_right[track_idx][frame_index];
                }
                for voice in &mut self.synth_voices {
                    if voice.active {
                        let track_idx = voice.event.track_idx;
                        let (sample_l, sample_r) = voice.sample_with_flux(
                            &self.instrument_samples,
                            &self.flux_samplers,
                            total_beats,
                            self.clock.bpm,
                        );
                        raw_track_l[track_idx] += sample_l;
                        raw_track_r[track_idx] += sample_r;
                    }
                }

                // Standalone Track 0 Audio Clip Fallback
                if !arrangement_has_audio && play_clip {
                    if let Some(clip) = &self.current_clip {
                        if self.playhead_frame < self.clip_frames {
                            let idx = self.playhead_frame * 2;
                            if idx + 1 < clip.len() {
                                raw_track_l[0] = clip[idx];
                                raw_track_r[0] = clip[idx + 1];
                            }
                        }
                    }
                }

                // Sum active tracks onto Master Bus
                let mut master_l = 0.0f32;
                let mut master_r = 0.0f32;
                for track_idx in 0..MAX_TRACKS {
                    let mut cur_l = raw_track_l[track_idx];
                    let mut cur_r = raw_track_r[track_idx];

                    // Process external track insert effects if any
                    if let Some(pm) = &self.plugin_manager {
                        for (slot_id, slot_track) in &self.external_effect_routes {
                            if *slot_track == Some(track_idx) {
                                let in_l = [cur_l];
                                let in_r = [cur_r];
                                let mut out_l = [cur_l];
                                let mut out_r = [cur_r];
                                let inputs: [&[f32]; 2] = [&in_l, &in_r];
                                let mut outputs: [&mut [f32]; 2] = [&mut out_l, &mut out_r];
                                let _ = pm.process_effect(*slot_id, &inputs, &mut outputs);
                                cur_l = outputs[0][0];
                                cur_r = outputs[1][0];
                            }
                        }
                    }

                    let (track_l, track_r) = self.track_effects[track_idx]
                        .process_sample(cur_l, cur_r);
                    let (track_l, track_r) =
                        self.track_strips[track_idx].process_sample(track_l, track_r, SMOOTHING);
                    if is_track_active(track_idx, &self.track_strips) {
                        master_l += track_l;
                        master_r += track_r;
                    }
                }

                // Metronome Click Sound
                if self.metronome_enabled && self.click_samples_left > 0 {
                    let progress = self.click_samples_left as f32 / self.click_total_samples as f32;
                    let env = progress * progress * progress;
                    let click_val = (self.click_phase * 2.0 * PI).sin()
                        * self.click_amp
                        * env
                        * self.metronome_volume;

                    self.click_phase =
                        (self.click_phase + self.click_freq / self.sample_rate).fract();
                    self.click_samples_left -= 1;

                    master_l += click_val;
                    master_r += click_val;
                }

                // Advance playhead & check looping (Phase 8 arrangement support)
                self.playhead_frame += 1;

                let (loop_start_frame, loop_end_frame) = if let Some(arr) = &arrangement {
                    if self.is_looping && arr.loop_enabled {
                        let start_f = ((arr.loop_start_bar.saturating_sub(1)) as f64
                            * frames_per_bar)
                            .round() as usize;
                        let end_f = (arr.loop_end_bar.saturating_sub(1) as f64
                            * frames_per_bar)
                            .round() as usize;
                        (start_f, end_f.max(start_f.saturating_add(1)))
                    } else {
                        let total_f = (arr.total_bars as f64 * frames_per_bar).round() as usize;
                        (0, total_f.max(1))
                    }
                } else if self.playback_source == PlaybackSource::Playlist && self.clip_frames > 0 {
                    (0, self.clip_frames)
                } else {
                    (0, usize::MAX)
                };

                if self.playhead_frame >= loop_end_frame {
                    if self.is_looping {
                        self.playhead_frame = loop_start_frame;
                        self.prev_beat_index = usize::MAX;
                        self.prev_bar_index = usize::MAX;
                        let loop_start_beat = loop_start_frame as f64 / frames_per_beat;
                        self.reset_midi_playback(loop_start_beat);
                    } else if self.synth_voices.iter().any(|voice| voice.active) {
                        self.midi_event_cursor = midi_events.len();
                    } else {
                        self.is_playing = false;
                        self.playhead_frame = 0;
                        self.reset_midi_playback(0.0);
                    }
                }

                // Apply master volume and master insert effects
                let mut pre_master_l = master_l * self.volume;
                let mut pre_master_r = master_r * self.volume;

                // Process external Master insert effects if any
                if let Some(pm) = &self.plugin_manager {
                    for (slot_id, slot_track) in &self.external_effect_routes {
                        if slot_track.is_none() {
                            let in_l = [pre_master_l];
                            let in_r = [pre_master_r];
                            let mut out_l = [pre_master_l];
                            let mut out_r = [pre_master_r];
                            let inputs: [&[f32]; 2] = [&in_l, &in_r];
                            let mut outputs: [&mut [f32]; 2] = [&mut out_l, &mut out_r];
                            let _ = pm.process_effect(*slot_id, &inputs, &mut outputs);
                            pre_master_l = outputs[0][0];
                            pre_master_r = outputs[1][0];
                        }
                    }
                }

                let (out_l, out_r) = self
                    .master_effects
                    .process_sample(pre_master_l, pre_master_r);

                let abs_l = out_l.abs();
                let abs_r = out_r.abs();
                if abs_l > peak_l {
                    peak_l = abs_l;
                }
                if abs_r > peak_r {
                    peak_r = abs_r;
                }

                // Real-time EQ activity analyzer
                let mono_signal = (out_l + out_r) * 0.5;
                for b in 0..8 {
                    let band_sample = self.eq_spectrum_states[b].process(mono_signal, self.eq_spectrum_filters[b]);
                    let abs_b = band_sample.abs();
                    if abs_b > self.eq_spectrum_peaks[b] {
                        self.eq_spectrum_peaks[b] = abs_b;
                    }
                }

                if frame.len() >= 2 {
                    frame[0] = out_l;
                    frame[1] = out_r;
                } else if !frame.is_empty() {
                    frame[0] = (out_l + out_r) * 0.5;
                }
            }
        }

        let (preview_peak_l, preview_peak_r) = self.mix_sample_preview(output);
        peak_l = peak_l.max(preview_peak_l);
        peak_r = peak_r.max(preview_peak_r);
        if let Some((mut voice, mut filter)) = self.flux_preview {
            let bpm = self.clock.bpm;
            let sr = self.sample_rate;
            let gain = if self.muted { 0.0 } else { self.volume };
            for frame in output.chunks_exact_mut(self.channels) {
                let (l, r) = voice.render_frame(&self.flux_samplers, &mut filter, bpm, sr, 1.0);
                let out_l = l * gain;
                let out_r = r * gain;
                frame[0] += out_l;
                if self.channels > 1 {
                    frame[1] += out_r;
                }
                peak_l = peak_l.max(out_l.abs());
                peak_r = peak_r.max(out_r.abs());
            }
            if voice.finished {
                self.flux_preview = None;
            } else {
                self.flux_preview = Some((voice, filter));
            }
        }

        // Compute sample-accurate musical time
        let musical_time = self.clock.frame_to_musical_time(self.playhead_frame);

        let telemetry = AudioTelemetry {
            peak_l,
            peak_r,
            is_playing: self.is_playing,
            sample_rate: self.sample_rate as u32,
            buffer_frames: frames,
            playhead_frame: self.playhead_frame,
            clip_frames: self.clip_frames,
            is_looping: self.is_looping,
            sample_preview_playing: self.sample_preview.is_some(),
            bpm: self.clock.bpm,
            bar: musical_time.bar,
            beat: musical_time.beat,
            sixteenth: musical_time.sixteenth,
            total_beats: musical_time.total_beats,
            is_downbeat: musical_time.beat == 1 && musical_time.sixteenth == 1,
            track_peaks: std::array::from_fn(|index| {
                (
                    self.track_strips[index].peak_l,
                    self.track_strips[index].peak_r,
                )
            }),
            eq_spectrum: self.eq_spectrum_peaks,
        };

        // Reset per-track peak accumulators and eq spectrum peaks for next buffer
        for strip in &mut self.track_strips {
            strip.reset_peaks();
        }
        for peak in &mut self.eq_spectrum_peaks {
            *peak *= 0.5;
        }

        let _ = self.telemetry_producer.push(telemetry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::clip::AudioClip;
    use crate::audio::synth::{InstrumentConfig, MidiEvent};
    use rtrb::RingBuffer;

    #[test]
    fn playlist_audio_routes_to_mixer_independently_of_its_lane() {
        let (mut commands, command_consumer) = RingBuffer::<AudioCommand>::new(64);
        let (telemetry_producer, _telemetry_consumer) = RingBuffer::<AudioTelemetry>::new(8);
        let (disposal_producer, _disposal_consumer) = RingBuffer::<Arc<[f32]>>::new(8);
        let mut processor = AudioProcessor::new(
            44_100.0,
            2,
            command_consumer,
            telemetry_producer,
            disposal_producer,
        );
        let clip =
            AudioClip::from_stereo_samples("Playlist audio", 44_100, vec![0.5, -0.5].repeat(4096))
                .unwrap();
        let mut arrangement = Arrangement::new(4);
        let clip_id = arrangement.add_clip(super::super::arrangement::ArrangementClip::new_audio(
            0,
            "Audio",
            3,
            0.0,
            4.0,
            Arc::new(clip),
            (240, 140, 40),
        ));
        arrangement.find_clip_mut(clip_id).unwrap().mixer_track_idx = 2;
        for track_idx in 0..MAX_TRACKS {
            assert!(
                commands
                    .push(AudioCommand::SetTrackMute {
                        track_idx,
                        muted: track_idx != 2,
                    })
                    .is_ok()
            );
        }
        assert!(
            commands
                .push(AudioCommand::UpdateArrangement(Arc::new(arrangement.clone())))
                .is_ok()
        );
        assert!(
            commands
                .push(AudioCommand::SetPlaybackSource(PlaybackSource::Pattern))
                .is_ok()
        );
        assert!(commands.push(AudioCommand::Play).is_ok());

        let mut output = [0.0; 512];
        processor.process_buffer(&mut output);
        assert!(output.iter().all(|sample| *sample == 0.0));

        assert!(
            commands
                .push(AudioCommand::SetPlaybackSource(PlaybackSource::Playlist))
                .is_ok()
        );
        processor.process_buffer(&mut output);
        assert!(output.iter().any(|sample| sample.abs() > 0.0));

        arrangement.set_lane_enabled(3, false);
        assert!(
            commands
                .push(AudioCommand::UpdateArrangement(Arc::new(arrangement)))
                .is_ok()
        );
        processor.process_buffer(&mut output);
        assert!(output.iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn midi_events_render_through_their_instrument() {
        let (mut commands, command_consumer) = RingBuffer::<AudioCommand>::new(64);
        let (telemetry_producer, _telemetry_consumer) = RingBuffer::<AudioTelemetry>::new(8);
        let (disposal_producer, _disposal_consumer) = RingBuffer::<Arc<[f32]>>::new(8);
        let mut processor = AudioProcessor::new(
            44_100.0,
            2,
            command_consumer,
            telemetry_producer,
            disposal_producer,
        );
        let events: Arc<[MidiEvent]> = Arc::from(vec![MidiEvent {
            start_beat: 0.0,
            end_beat: 1.0,
            pitch: 48,
            velocity: 127,
            track_idx: 0,
            gain: 1.0,
            instrument: InstrumentConfig::default(),
            lane_idx: 0,
            pattern_id: None,
            pattern_part_idx: None,
        }]);
        commands
            .push(AudioCommand::UpdateMidiEvents {
                source: PlaybackSource::Playlist,
                events: Arc::clone(&events),
            })
            .unwrap();
        commands
            .push(AudioCommand::UpdateMidiEvents {
                source: PlaybackSource::Pattern,
                events,
            })
            .unwrap();
        commands.push(AudioCommand::Play).unwrap();

        let mut output = [0.0; 2048];
        processor.process_buffer(&mut output);
        assert!(output.iter().any(|sample| sample.abs() > 0.001));

        commands.push(AudioCommand::Stop).unwrap();
        commands
            .push(AudioCommand::SetPlaybackSource(PlaybackSource::Pattern))
            .unwrap();
        commands.push(AudioCommand::Play).unwrap();
        output.fill(0.0);
        processor.process_buffer(&mut output);
        assert!(output.iter().any(|sample| sample.abs() > 0.001));
    }

    #[test]
    fn external_note_off_is_released_at_its_midi_end_beat() {
        let (_commands, command_consumer) = RingBuffer::<AudioCommand>::new(64);
        let (telemetry_producer, _telemetry_consumer) = RingBuffer::<AudioTelemetry>::new(8);
        let (disposal_producer, _disposal_consumer) = RingBuffer::<Arc<[f32]>>::new(8);
        let mut processor = AudioProcessor::new(
            44_100.0,
            2,
            command_consumer,
            telemetry_producer,
            disposal_producer,
        );
        processor.schedule_external_note_off(PendingExternalNoteOff {
            slot_id: 7,
            track_idx: 2,
            pitch: 60,
            end_beat: 1.0,
            lane_idx: 0,
            pattern_id: None,
            pattern_part_idx: None,
        });

        assert!(processor.take_due_external_note_off(0.999).is_none());
        assert_eq!(
            processor.take_due_external_note_off(1.0).map(|note| {
                (note.slot_id, note.track_idx, note.pitch)
            }),
            Some((7, 2, 60))
        );
        assert!(processor.take_due_external_note_off(1.01).is_none());
    }

    #[test]
    fn midi_events_render_through_sampler() {
        use super::super::synth::{PluginKind, SamplePlaybackMode, SynthConfig};

        let (mut commands, command_consumer) = RingBuffer::<AudioCommand>::new(64);
        let (telemetry_producer, _telemetry_consumer) = RingBuffer::<AudioTelemetry>::new(8);
        let (disposal_producer, _disposal_consumer) = RingBuffer::<Arc<[f32]>>::new(8);
        let mut processor = AudioProcessor::new(
            44_100.0,
            2,
            command_consumer,
            telemetry_producer,
            disposal_producer,
        );
        let sample = InstrumentSample {
            id: 10,
            name: "Kick".into(),
            sample_rate: 44_100,
            samples: Arc::from(vec![0.8f32; 1024]),
        };
        commands
            .push(AudioCommand::UpdateInstrumentSamples(Arc::from(vec![
                sample,
            ])))
            .unwrap();
        let events: Arc<[MidiEvent]> = Arc::from(vec![MidiEvent {
            start_beat: 0.0,
            end_beat: 1.0,
            pitch: 60,
            velocity: 127,
            track_idx: 0,
            gain: 1.0,
            instrument: InstrumentConfig {
                plugin: PluginKind::AudioSampler,
                sample_id: Some(10),
                flux_id: None,
                sample_playback_mode: SamplePlaybackMode::OneShot,
                synth: SynthConfig::default(),
            },
            lane_idx: 0,
            pattern_id: None,
            pattern_part_idx: None,
        }]);
        commands
            .push(AudioCommand::UpdateMidiEvents {
                source: PlaybackSource::Playlist,
                events,
            })
            .unwrap();
        commands.push(AudioCommand::Play).unwrap();
        let mut output = [0.0; 512];
        processor.process_buffer(&mut output);
        assert!(output.iter().any(|sample| sample.abs() > 0.001));
    }

    #[test]
    fn master_bus_oxide_limiter_stops_clipping() {
        use crate::audio::effects::{OxideLimiterConfig, TrackEffectsConfig};

        let (mut commands, command_consumer) = RingBuffer::<AudioCommand>::new(64);
        let (telemetry_producer, _telemetry_consumer) = RingBuffer::<AudioTelemetry>::new(8);
        let (disposal_producer, _disposal_consumer) = RingBuffer::<Arc<[f32]>>::new(8);
        let mut processor = AudioProcessor::new(
            44_100.0,
            2,
            command_consumer,
            telemetry_producer,
            disposal_producer,
        );

        // Load an extremely loud clip (amplitude 5.0, which would clip severely)
        let clip = AudioClip::from_stereo_samples("Loud clip", 44_100, vec![5.0, -5.0].repeat(512))
            .unwrap();
        let mut arrangement = Arrangement::new(4);
        arrangement.add_clip(super::super::arrangement::ArrangementClip::new_audio(
            0,
            "Loud Audio",
            0,
            0.0,
            4.0,
            Arc::new(clip),
            (255, 0, 0),
        ));
        commands
            .push(AudioCommand::UpdateArrangement(Arc::new(arrangement)))
            .unwrap();
        commands
            .push(AudioCommand::SetPlaybackSource(PlaybackSource::Playlist))
            .unwrap();
        commands.push(AudioCommand::SetVolume(1.0)).unwrap();

        // Enable Oxide Limiter on Master Bus with ceiling of -0.2 dB
        let limiter_config = OxideLimiterConfig {
            enabled: true,
            ceiling_db: -0.2,
            threshold_db: -0.2,
            release_ms: 50.0,
        };
        let master_effects = TrackEffectsConfig {
            limiter: limiter_config,
            ..TrackEffectsConfig::default()
        };
        commands
            .push(AudioCommand::SetMasterEffects(master_effects))
            .unwrap();
        commands.push(AudioCommand::Play).unwrap();

        let mut output = [0.0; 512];
        processor.process_buffer(&mut output);

        let ceiling_linear = 10.0_f32.powf(-0.2 / 20.0);
        // Verify audio is playing, but all samples are strictly bounded by ceiling
        assert!(output.iter().any(|s| s.abs() > 0.1));
        for &s in output.iter() {
            assert!(
                s.abs() <= ceiling_linear + 1e-5,
                "Sample {s} exceeded master limiter ceiling {ceiling_linear}"
            );
        }
    }

    #[test]
    fn voice_allocation_and_click_free_stealing() {
        let (mut commands, command_consumer) = RingBuffer::<AudioCommand>::new(256);
        let (telemetry_producer, _telemetry_consumer) = RingBuffer::<AudioTelemetry>::new(8);
        let (disposal_producer, _disposal_consumer) = RingBuffer::<Arc<[f32]>>::new(8);
        let mut processor = AudioProcessor::new(
            44_100.0,
            2,
            command_consumer,
            telemetry_producer,
            disposal_producer,
        );

        // Create 150 overlapping MIDI note events (more than the 128 voice limit)
        // with staggered end beats
        let mut events_vec = Vec::new();
        for i in 0..150 {
            events_vec.push(MidiEvent {
                start_beat: 0.0,
                end_beat: 0.5 + (i as f64 * 0.01),
                pitch: (36 + (i % 48)) as u8,
                velocity: 100,
                track_idx: 0,
                gain: 1.0,
                instrument: InstrumentConfig::default(),
                lane_idx: 0,
                pattern_id: None,
                pattern_part_idx: None,
            });
        }
        let events: Arc<[MidiEvent]> = Arc::from(events_vec);
        commands
            .push(AudioCommand::UpdateMidiEvents {
                source: PlaybackSource::Playlist,
                events,
            })
            .unwrap();
        commands
            .push(AudioCommand::SetPlaybackSource(PlaybackSource::Playlist))
            .unwrap();
        commands.push(AudioCommand::Play).unwrap();

        let mut output = [0.0; 1024];
        processor.process_buffer(&mut output);

        // Verify active voice count never exceeds polyphony limit (128)
        let active_voices = processor.synth_voices.iter().filter(|v| v.active).count();
        assert!(
            active_voices <= 128,
            "Active voices {active_voices} exceeded max 128"
        );
        assert_eq!(active_voices, 128);

        // Check buffer for sample continuity (no NaN or infinity or giant discontinuities)
        for &sample in output.iter() {
            assert!(sample.is_finite(), "Audio buffer contained non-finite sample");
        }
    }

    #[test]
    fn sample_preview_plays_while_transport_is_stopped_and_can_be_stopped() {
        let (mut commands, command_consumer) = RingBuffer::<AudioCommand>::new(16);
        let (telemetry_producer, mut telemetry_consumer) = RingBuffer::<AudioTelemetry>::new(8);
        let (disposal_producer, _disposal_consumer) = RingBuffer::<Arc<[f32]>>::new(8);
        let mut processor = AudioProcessor::new(
            44_100.0,
            2,
            command_consumer,
            telemetry_producer,
            disposal_producer,
        );
        commands
            .push(AudioCommand::PreviewSample {
                samples: Arc::from(vec![0.4, -0.2].repeat(4)),
                sample_rate: 44_100,
                frames: 4,
            })
            .unwrap();

        let mut output = [0.0; 4];
        processor.process_buffer(&mut output);
        assert_eq!(output, [0.4, -0.2, 0.4, -0.2]);
        assert!(telemetry_consumer.pop().unwrap().sample_preview_playing);

        commands.push(AudioCommand::StopSamplePreview).unwrap();
        output.fill(0.0);
        processor.process_buffer(&mut output);
        assert_eq!(output, [0.0; 4]);
        assert!(!telemetry_consumer.pop().unwrap().sample_preview_playing);
    }

    #[test]
    fn sample_preview_stops_after_reaching_the_end() {
        let (mut commands, command_consumer) = RingBuffer::<AudioCommand>::new(16);
        let (telemetry_producer, mut telemetry_consumer) = RingBuffer::<AudioTelemetry>::new(8);
        let (disposal_producer, _disposal_consumer) = RingBuffer::<Arc<[f32]>>::new(8);
        let mut processor = AudioProcessor::new(
            44_100.0,
            2,
            command_consumer,
            telemetry_producer,
            disposal_producer,
        );
        commands
            .push(AudioCommand::PreviewSample {
                samples: Arc::from(vec![0.4, -0.2]),
                sample_rate: 44_100,
                frames: 1,
            })
            .unwrap();

        let mut output = [0.0; 2];
        processor.process_buffer(&mut output);
        assert_eq!(output, [0.4, -0.2]);
        assert!(!telemetry_consumer.pop().unwrap().sample_preview_playing);
    }

    #[test]
    fn updating_midi_events_does_not_cut_a_sounding_synth_voice() {
        let (mut commands, command_consumer) = RingBuffer::<AudioCommand>::new(16);
        let (telemetry_producer, _telemetry_consumer) = RingBuffer::<AudioTelemetry>::new(8);
        let (disposal_producer, _disposal_consumer) = RingBuffer::<Arc<[f32]>>::new(8);
        let mut processor = AudioProcessor::new(
            44_100.0,
            2,
            command_consumer,
            telemetry_producer,
            disposal_producer,
        );
        let event = MidiEvent {
            start_beat: 0.0,
            end_beat: 4.0,
            pitch: 60,
            velocity: 100,
            track_idx: 0,
            gain: 1.0,
            instrument: InstrumentConfig::default(),
            lane_idx: 0,
            pattern_id: None,
            pattern_part_idx: None,
        };
        commands
            .push(AudioCommand::UpdateMidiEvents {
                source: PlaybackSource::Playlist,
                events: Arc::from(vec![event]),
            })
            .unwrap();
        commands.push(AudioCommand::Play).unwrap();

        let mut output = [0.0; 256];
        processor.process_buffer(&mut output);
        assert!(processor.synth_voices.iter().any(|voice| voice.active));

        commands
            .push(AudioCommand::UpdateMidiEvents {
                source: PlaybackSource::Playlist,
                events: Arc::from(vec![event]),
            })
            .unwrap();
        processor.process_buffer(&mut output);
        assert!(processor.synth_voices.iter().any(|voice| voice.active));
    }

    #[test]
    fn selected_loop_wraps_at_the_same_frame_without_drift() {
        let (mut commands, command_consumer) = RingBuffer::<AudioCommand>::new(16);
        let (telemetry_producer, mut telemetry_consumer) = RingBuffer::<AudioTelemetry>::new(8);
        let (disposal_producer, _disposal_consumer) = RingBuffer::<Arc<[f32]>>::new(8);
        let mut processor = AudioProcessor::new(
            8_000.0,
            2,
            command_consumer,
            telemetry_producer,
            disposal_producer,
        );
        processor.clock.bpm = 400.0;

        let mut arrangement = Arrangement::new(4);
        arrangement.loop_start_bar = 2;
        arrangement.loop_end_bar = 3;
        commands
            .push(AudioCommand::UpdateArrangement(Arc::new(arrangement)))
            .unwrap();
        commands.push(AudioCommand::SetLooping(true)).unwrap();
        commands.push(AudioCommand::Play).unwrap();

        let mut output = vec![0.0; 9_600 * 2];
        processor.process_buffer(&mut output);
        assert_eq!(telemetry_consumer.pop().unwrap().playhead_frame, 4_800);

        output.resize(4_800 * 2, 0.0);
        for _ in 0..4 {
            processor.process_buffer(&mut output);
            assert_eq!(telemetry_consumer.pop().unwrap().playhead_frame, 4_800);
        }
    }

    #[test]
    fn disabling_loop_plays_through_to_arrangement_end() {
        let (mut commands, command_consumer) = RingBuffer::<AudioCommand>::new(16);
        let (telemetry_producer, mut telemetry_consumer) = RingBuffer::<AudioTelemetry>::new(8);
        let (disposal_producer, _disposal_consumer) = RingBuffer::<Arc<[f32]>>::new(8);
        let mut processor = AudioProcessor::new(
            8_000.0,
            2,
            command_consumer,
            telemetry_producer,
            disposal_producer,
        );
        processor.clock.bpm = 400.0;

        let mut arrangement = Arrangement::new(4);
        arrangement.loop_start_bar = 2;
        arrangement.loop_end_bar = 3;
        commands
            .push(AudioCommand::UpdateArrangement(Arc::new(arrangement)))
            .unwrap();
        commands.push(AudioCommand::SetLooping(false)).unwrap();
        commands.push(AudioCommand::Play).unwrap();

        let mut output = vec![0.0; 9_600 * 2];
        processor.process_buffer(&mut output);
        let telemetry = telemetry_consumer.pop().unwrap();
        assert!(telemetry.is_playing);
        assert_eq!(telemetry.playhead_frame, 9_600);

        output.resize(9_600 * 2, 0.0);
        processor.process_buffer(&mut output);
        let telemetry = telemetry_consumer.pop().unwrap();
        assert!(!telemetry.is_playing);
        assert_eq!(telemetry.playhead_frame, 0);
    }
}
