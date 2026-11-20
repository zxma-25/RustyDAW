use super::arrangement::{Arrangement, ArrangementClipKind};
use super::clock::TransportClock;
use super::effects::TrackEffects;
use super::messages::{AudioCommand, AudioTelemetry, PlaybackSource, Waveform};
use super::midi::MidiClip;
use super::synth::PolySynth;
use super::track::{is_track_active, TrackChannelStrip, MAX_TRACKS};
use rtrb::{Consumer, Producer};
use std::f32::consts::PI;
use std::sync::Arc;

/// Internal state running on the hard real-time audio thread.
/// Guaranteed NO heap allocations, NO locks, and NO syscalls.
pub struct AudioProcessor {
    sample_rate: f32,
    channels: usize,
    phase: f32,
    frequency: f32,
    target_frequency: f32,
    volume: f32,
    target_volume: f32,
    muted: bool,
    is_playing: bool,
    waveform: Waveform,
    playback_source: PlaybackSource,
    rng_state: u32,

    // Audio Clip / Timeline state
    current_clip: Option<Arc<[f32]>>,
    clip_frames: usize,
    playhead_frame: usize,
    is_looping: bool,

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

    // Polyphonic Synthesizers (Track 1: Lead, Track 2: Bass)
    pub synth: PolySynth,
    pub bass_synth: PolySynth,
    midi_clip: Option<Arc<MidiClip>>,
    sounding_notes: [bool; 128],
    sounding_notes_bass: [bool; 128],

    // Multi-Lane Arrangement State (Phase 8)
    arrangement: Option<Arc<Arrangement>>,
    arrangement_active: bool,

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

        let mut bass_synth = PolySynth::new();
        bass_synth.waveform = Waveform::Saw;
        bass_synth.cutoff = 1800.0;
        bass_synth.set_adsr(0.01, 0.25, 0.5, 0.2);

        Self {
            sample_rate,
            channels: channels.max(1),
            phase: 0.0,
            frequency: 440.0,
            target_frequency: 440.0,
            volume: 0.5,
            target_volume: 0.5,
            muted: false,
            is_playing: false,
            waveform: Waveform::Sine,
            playback_source: PlaybackSource::All,
            rng_state: 123456789,

            current_clip: None,
            clip_frames: 0,
            playhead_frame: 0,
            is_looping: true,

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

            track_strips: [
                TrackChannelStrip::new(0.85, 0.0),  // Track 0: Drums & Audio
                TrackChannelStrip::new(0.80, -0.15), // Track 1: Synth Lead (slightly left)
                TrackChannelStrip::new(0.85, 0.15),  // Track 2: Synth Bass (slightly right)
                TrackChannelStrip::new(0.50, 0.0),  // Track 3: Tone Generator
            ],
            track_effects: std::array::from_fn(|_| TrackEffects::new(sample_rate)),

            synth: PolySynth::new(),
            bass_synth,
            midi_clip: None,
            sounding_notes: [false; 128],
            sounding_notes_bass: [false; 128],

            arrangement: None,
            arrangement_active: true,

            cmd_consumer,
            telemetry_producer,
            disposal_producer,
        }
    }

    /// Fast pseudo-random number generator for white noise (Xorshift32).
    #[inline]
    fn next_noise(&mut self) -> f32 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng_state = x;
        ((x as f32) / (u32::MAX as f32)) * 2.0 - 1.0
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

    /// Process incoming commands without blocking or allocating.
    #[inline]
    fn process_commands(&mut self) {
        while let Ok(cmd) = self.cmd_consumer.pop() {
            match cmd {
                AudioCommand::Play => self.is_playing = true,
                AudioCommand::Pause => {
                    self.is_playing = false;
                    self.synth.all_notes_off();
                    self.bass_synth.all_notes_off();
                    self.sounding_notes.fill(false);
                    self.sounding_notes_bass.fill(false);
                }
                AudioCommand::Stop => {
                    self.is_playing = false;
                    self.playhead_frame = 0;
                    self.prev_beat_index = usize::MAX;
                    self.prev_bar_index = usize::MAX;
                    self.synth.all_notes_off();
                    self.bass_synth.all_notes_off();
                    self.sounding_notes.fill(false);
                    self.sounding_notes_bass.fill(false);
                }
                AudioCommand::Seek(frame) => {
                    self.playhead_frame = if self.clip_frames > 0 {
                        frame.min(self.clip_frames)
                    } else {
                        frame
                    };
                    self.prev_beat_index = usize::MAX;
                    self.prev_bar_index = usize::MAX;
                    self.synth.all_notes_off();
                    self.bass_synth.all_notes_off();
                    self.sounding_notes.fill(false);
                    self.sounding_notes_bass.fill(false);
                }
                AudioCommand::SetVolume(v) => self.target_volume = v.clamp(0.0, 1.0),
                AudioCommand::SetFrequency(f) => self.target_frequency = f.clamp(20.0, 20_000.0),
                AudioCommand::SetWaveform(w) => self.waveform = w,
                AudioCommand::SetPlaybackSource(src) => self.playback_source = src,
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
                AudioCommand::LiveNoteOn { pitch, velocity } => {
                    if pitch < 48 {
                        self.bass_synth.note_on(pitch, velocity);
                    } else {
                        self.synth.note_on(pitch, velocity);
                    }
                }
                AudioCommand::LiveNoteOff { pitch } => {
                    if pitch < 48 {
                        self.bass_synth.note_off(pitch);
                    } else {
                        self.synth.note_off(pitch);
                    }
                }
                AudioCommand::LoadMidiClip(clip) => {
                    self.midi_clip = Some(clip);
                    self.synth.all_notes_off();
                    self.bass_synth.all_notes_off();
                    self.sounding_notes.fill(false);
                    self.sounding_notes_bass.fill(false);
                }
                AudioCommand::UnloadMidiClip => {
                    self.midi_clip = None;
                    self.synth.all_notes_off();
                    self.bass_synth.all_notes_off();
                    self.sounding_notes.fill(false);
                    self.sounding_notes_bass.fill(false);
                }
                AudioCommand::SetSynthParams {
                    waveform,
                    attack,
                    decay,
                    sustain,
                    release,
                    cutoff,
                } => {
                    self.synth.waveform = waveform;
                    self.synth.set_adsr(attack, decay, sustain, release);
                    self.synth.cutoff = cutoff;
                }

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
                    }
                }

                // Arrangement Commands (Phase 8)
                AudioCommand::UpdateArrangement(arr) => {
                    self.arrangement = Some(arr);
                    self.synth.all_notes_off();
                    self.bass_synth.all_notes_off();
                    self.sounding_notes.fill(false);
                    self.sounding_notes_bass.fill(false);
                }
                AudioCommand::SetArrangementActive(active) => {
                    self.arrangement_active = active;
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

        // Check track mute/solo active states
        let active_0 = is_track_active(0, &self.track_strips);
        let active_1 = is_track_active(1, &self.track_strips);
        let active_2 = is_track_active(2, &self.track_strips);
        let active_3 = is_track_active(3, &self.track_strips);

        if !self.is_playing || self.muted {
            // Even when paused/muted, process live audition synth voices so they ring out cleanly
            for frame in output.chunks_exact_mut(self.channels) {
                let (sl, sr) = self.synth.process_sample(self.sample_rate);
                let (bl, br) = self.bass_synth.process_sample(self.sample_rate);
                let (sl, sr) = self.track_effects[1].process_sample(sl, sr);
                let (bl, br) = self.track_effects[2].process_sample(bl, br);

                let (t1_l, t1_r) = self.track_strips[1].process_sample(sl, sr, SMOOTHING);
                let (t2_l, t2_r) = self.track_strips[2].process_sample(bl, br, SMOOTHING);
                let (t0_l, t0_r) = self.track_effects[0].process_sample(0.0, 0.0);
                let (t0_l, t0_r) = self.track_strips[0].process_sample(t0_l, t0_r, SMOOTHING);
                let (t3_l, t3_r) = self.track_effects[3].process_sample(0.0, 0.0);
                let (t3_l, t3_r) = self.track_strips[3].process_sample(t3_l, t3_r, SMOOTHING);

                let mut master_l = 0.0f32;
                let mut master_r = 0.0f32;
                if active_0 {
                    master_l += t0_l;
                    master_r += t0_r;
                }
                if active_1 {
                    master_l += t1_l;
                    master_r += t1_r;
                }
                if active_2 {
                    master_l += t2_l;
                    master_r += t2_r;
                }
                if active_3 {
                    master_l += t3_l;
                    master_r += t3_r;
                }

                let out_l = if self.muted { 0.0 } else { master_l * self.volume };
                let out_r = if self.muted { 0.0 } else { master_r * self.volume };

                let abs_l = out_l.abs();
                let abs_r = out_r.abs();
                if abs_l > peak_l {
                    peak_l = abs_l;
                }
                if abs_r > peak_r {
                    peak_r = abs_r;
                }

                if frame.len() >= 2 {
                    frame[0] = out_l;
                    frame[1] = out_r;
                } else if !frame.is_empty() {
                    frame[0] = (out_l + out_r) * 0.5;
                }
            }
        } else {
            let play_gen = self.playback_source == PlaybackSource::ToneGenerator
                || self.playback_source == PlaybackSource::All;
            let play_clip = (self.playback_source == PlaybackSource::Clip
                || self.playback_source == PlaybackSource::All)
                && self.current_clip.is_some()
                && self.clip_frames > 0;
            let play_synth = self.playback_source == PlaybackSource::MidiSynth
                || self.playback_source == PlaybackSource::All;

            let frames_per_beat = self.clock.frames_per_beat();
            let frames_per_bar = self.clock.frames_per_bar();

            for frame in output.chunks_exact_mut(self.channels) {
                // Smooth parameters
                self.frequency += (self.target_frequency - self.frequency) * SMOOTHING;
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
                let mut desired_lead = [false; 128];
                let mut desired_bass = [false; 128];
                let mut raw_clip_l = 0.0f32;
                let mut raw_clip_r = 0.0f32;
                let mut has_arr_audio = false;
                let mut has_arr_midi = false;

                if self.arrangement_active {
                    if let Some(arr) = &self.arrangement {
                        for clip in &arr.clips {
                            if total_beats >= clip.start_beat && total_beats < clip.end_beat() {
                                let beat_in_clip = total_beats - clip.start_beat;
                                match clip.kind {
                                    ArrangementClipKind::Audio => {
                                        if clip.track_idx == 0 && play_clip {
                                            if let Some(audio) = &clip.audio_clip {
                                                if audio.frames > 0 {
                                                    has_arr_audio = true;
                                                    let sample_offset = ((beat_in_clip * frames_per_beat) as usize) % audio.frames;
                                                    let idx = sample_offset * 2;
                                                    if idx + 1 < audio.samples.len() {
                                                        raw_clip_l += audio.samples[idx];
                                                        raw_clip_r += audio.samples[idx + 1];
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    ArrangementClipKind::Midi => {
                                        if play_synth {
                                            if let Some(midi) = &clip.midi_clip {
                                                has_arr_midi = true;
                                                let clip_len = midi.length_beats.max(1.0);
                                                let beat_in_midi = beat_in_clip % clip_len;
                                                for note in &midi.notes {
                                                    if beat_in_midi >= note.start_beat && beat_in_midi < note.end_beat() {
                                                        if clip.track_idx == 2 || (clip.track_idx == 1 && note.pitch < 48) {
                                                            desired_bass[note.pitch as usize] = true;
                                                            if !self.sounding_notes_bass[note.pitch as usize] {
                                                                self.bass_synth.note_on(note.pitch, note.velocity);
                                                                self.sounding_notes_bass[note.pitch as usize] = true;
                                                            }
                                                        } else if clip.track_idx == 1 {
                                                            desired_lead[note.pitch as usize] = true;
                                                            if !self.sounding_notes[note.pitch as usize] {
                                                                self.synth.note_on(note.pitch, note.velocity);
                                                                self.sounding_notes[note.pitch as usize] = true;
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // Standalone Track 0 Audio Clip Fallback
                if !has_arr_audio && play_clip {
                    if let Some(clip) = &self.current_clip {
                        if self.playhead_frame < self.clip_frames {
                            let idx = self.playhead_frame * 2;
                            if idx + 1 < clip.len() {
                                raw_clip_l = clip[idx];
                                raw_clip_r = clip[idx + 1];
                            }
                        }
                    }
                }

                // Standalone MIDI Sequence Playback Fallback
                if !has_arr_midi && play_synth {
                    if let Some(midi) = &self.midi_clip {
                        let clip_length = midi.length_beats.max(1.0);
                        let beat_in_clip = total_beats % clip_length;

                        for note in &midi.notes {
                            if beat_in_clip >= note.start_beat && beat_in_clip < note.end_beat() {
                                if note.pitch < 48 {
                                    desired_bass[note.pitch as usize] = true;
                                    if !self.sounding_notes_bass[note.pitch as usize] {
                                        self.bass_synth.note_on(note.pitch, note.velocity);
                                        self.sounding_notes_bass[note.pitch as usize] = true;
                                    }
                                } else {
                                    desired_lead[note.pitch as usize] = true;
                                    if !self.sounding_notes[note.pitch as usize] {
                                        self.synth.note_on(note.pitch, note.velocity);
                                        self.sounding_notes[note.pitch as usize] = true;
                                    }
                                }
                            }
                        }
                    }
                }

                // Stop lead & bass notes that finished
                for pitch in 0..128 {
                    if self.sounding_notes[pitch] && !desired_lead[pitch] {
                        self.synth.note_off(pitch as u8);
                        self.sounding_notes[pitch] = false;
                    }
                    if self.sounding_notes_bass[pitch] && !desired_bass[pitch] {
                        self.bass_synth.note_off(pitch as u8);
                        self.sounding_notes_bass[pitch] = false;
                    }
                }
                let (raw_clip_l, raw_clip_r) =
                    self.track_effects[0].process_sample(raw_clip_l, raw_clip_r);
                let (t0_l, t0_r) = self.track_strips[0].process_sample(raw_clip_l, raw_clip_r, SMOOTHING);

                // Track 1: Synth Lead
                let (raw_synth_l, raw_synth_r) = self.synth.process_sample(self.sample_rate);
                let (raw_synth_l, raw_synth_r) =
                    self.track_effects[1].process_sample(raw_synth_l, raw_synth_r);
                let (t1_l, t1_r) = self.track_strips[1].process_sample(raw_synth_l, raw_synth_r, SMOOTHING);

                // Track 2: Synth Bass
                let (raw_bass_l, raw_bass_r) = self.bass_synth.process_sample(self.sample_rate);
                let (raw_bass_l, raw_bass_r) =
                    self.track_effects[2].process_sample(raw_bass_l, raw_bass_r);
                let (t2_l, t2_r) = self.track_strips[2].process_sample(raw_bass_l, raw_bass_r, SMOOTHING);

                // Track 3: Tone Generator
                let mut raw_gen_l = 0.0f32;
                let mut raw_gen_r = 0.0f32;
                if play_gen {
                    let phase_inc = self.frequency / self.sample_rate;
                    self.phase = (self.phase + phase_inc).fract();

                    let raw_sample = match self.waveform {
                        Waveform::Sine => (self.phase * 2.0 * PI).sin(),
                        Waveform::Saw => 2.0 * self.phase - 1.0,
                        Waveform::Square => {
                            if self.phase < 0.5 {
                                1.0
                            } else {
                                -1.0
                            }
                        }
                        Waveform::Triangle => 2.0 * (2.0 * (self.phase - 0.5).abs() - 0.5),
                        Waveform::Noise => self.next_noise(),
                    };
                    raw_gen_l = raw_sample * 0.4;
                    raw_gen_r = raw_sample * 0.4;
                }
                let (raw_gen_l, raw_gen_r) =
                    self.track_effects[3].process_sample(raw_gen_l, raw_gen_r);
                let (t3_l, t3_r) = self.track_strips[3].process_sample(raw_gen_l, raw_gen_r, SMOOTHING);

                // Sum active tracks onto Master Bus
                let mut master_l = 0.0f32;
                let mut master_r = 0.0f32;

                if active_0 {
                    master_l += t0_l;
                    master_r += t0_r;
                }
                if active_1 {
                    master_l += t1_l;
                    master_r += t1_r;
                }
                if active_2 {
                    master_l += t2_l;
                    master_r += t2_r;
                }
                if active_3 {
                    master_l += t3_l;
                    master_r += t3_r;
                }

                // Metronome Click Sound
                if self.metronome_enabled && self.click_samples_left > 0 {
                    let progress =
                        self.click_samples_left as f32 / self.click_total_samples as f32;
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

                let (loop_start_frame, loop_end_frame) = if self.arrangement_active && self.arrangement.is_some() {
                    let arr = self.arrangement.as_ref().unwrap();
                    if arr.loop_enabled {
                        let start_f = ((arr.loop_start_bar.saturating_sub(1)) as f64 * frames_per_bar).round() as usize;
                        let end_f = (arr.loop_end_bar as f64 * frames_per_bar).round() as usize;
                        (start_f, end_f.max(start_f + 100))
                    } else {
                        let total_f = (arr.total_bars as f64 * frames_per_bar).round() as usize;
                        (0, total_f.max(100))
                    }
                } else if self.clip_frames > 0 {
                    (0, self.clip_frames)
                } else if let Some(m) = &self.midi_clip {
                    (0, (m.length_beats * frames_per_beat).round() as usize)
                } else {
                    (0, usize::MAX)
                };

                if self.playhead_frame >= loop_end_frame {
                    if self.is_looping {
                        self.playhead_frame = loop_start_frame;
                        self.prev_beat_index = usize::MAX;
                        self.prev_bar_index = usize::MAX;
                        self.synth.all_notes_off();
                        self.bass_synth.all_notes_off();
                        self.sounding_notes.fill(false);
                        self.sounding_notes_bass.fill(false);
                    } else {
                        self.is_playing = false;
                        self.playhead_frame = 0;
                        self.synth.all_notes_off();
                        self.bass_synth.all_notes_off();
                        self.sounding_notes.fill(false);
                        self.sounding_notes_bass.fill(false);
                    }
                }

                // Apply master volume
                let out_l = master_l * self.volume;
                let out_r = master_r * self.volume;

                let abs_l = out_l.abs();
                let abs_r = out_r.abs();
                if abs_l > peak_l {
                    peak_l = abs_l;
                }
                if abs_r > peak_r {
                    peak_r = abs_r;
                }

                if frame.len() >= 2 {
                    frame[0] = out_l;
                    frame[1] = out_r;
                } else if !frame.is_empty() {
                    frame[0] = (out_l + out_r) * 0.5;
                }
            }
        }

        // Active voice count
        let active_voices = self.synth.voices.iter().filter(|v| v.active).count()
            + self.bass_synth.voices.iter().filter(|v| v.active).count();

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
            bpm: self.clock.bpm,
            bar: musical_time.bar,
            beat: musical_time.beat,
            sixteenth: musical_time.sixteenth,
            total_beats: musical_time.total_beats,
            is_downbeat: musical_time.beat == 1 && musical_time.sixteenth == 1,
            active_voices,
            track_peaks: [
                (self.track_strips[0].peak_l, self.track_strips[0].peak_r),
                (self.track_strips[1].peak_l, self.track_strips[1].peak_r),
                (self.track_strips[2].peak_l, self.track_strips[2].peak_r),
                (self.track_strips[3].peak_l, self.track_strips[3].peak_r),
            ],
        };

        // Reset per-track peak accumulators for next buffer
        for strip in &mut self.track_strips {
            strip.reset_peaks();
        }

        let _ = self.telemetry_producer.push(telemetry);
    }
}
