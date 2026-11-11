use super::clock::TransportClock;
use super::messages::{AudioCommand, AudioTelemetry, PlaybackSource, Waveform};
use super::midi::MidiClip;
use super::synth::PolySynth;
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

    // Polyphonic Synthesizer & MIDI Sequencer
    pub synth: PolySynth,
    midi_clip: Option<Arc<MidiClip>>,
    sounding_notes: [bool; 128],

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
            phase: 0.0,
            frequency: 440.0,
            target_frequency: 440.0,
            volume: 0.5,
            target_volume: 0.5,
            muted: false,
            is_playing: false,
            waveform: Waveform::Sine,
            playback_source: PlaybackSource::MidiSynth,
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

            synth: PolySynth::new(),
            midi_clip: None,
            sounding_notes: [false; 128],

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
                    self.sounding_notes.fill(false);
                }
                AudioCommand::Stop => {
                    self.is_playing = false;
                    self.playhead_frame = 0;
                    self.prev_beat_index = usize::MAX;
                    self.prev_bar_index = usize::MAX;
                    self.synth.all_notes_off();
                    self.sounding_notes.fill(false);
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
                    self.sounding_notes.fill(false);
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
                    self.synth.note_on(pitch, velocity);
                }
                AudioCommand::LiveNoteOff { pitch } => {
                    self.synth.note_off(pitch);
                }
                AudioCommand::LoadMidiClip(clip) => {
                    self.midi_clip = Some(clip);
                    self.synth.all_notes_off();
                    self.sounding_notes.fill(false);
                }
                AudioCommand::UnloadMidiClip => {
                    self.midi_clip = None;
                    self.synth.all_notes_off();
                    self.sounding_notes.fill(false);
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
            }
        }
    }

    /// Main audio callback.
    pub fn process_buffer(&mut self, output: &mut [f32]) {
        self.process_commands();

        let frames = output.len() / self.channels;
        let mut peak_l = 0.0f32;
        let mut peak_r = 0.0f32;

        if !self.is_playing || self.muted {
            // Even if paused/muted, process live audition synth voices so they ring out and fade cleanly
            for frame in output.chunks_exact_mut(self.channels) {
                let (sl, sr) = self.synth.process_sample(self.sample_rate);
                let out_l = if self.muted { 0.0 } else { sl * self.volume };
                let out_r = if self.muted { 0.0 } else { sr * self.volume };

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
            const SMOOTHING: f32 = 0.005;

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

                // 2. MIDI Sequence Playback
                if play_synth {
                    if let Some(midi) = &self.midi_clip {
                        let total_beats = self.playhead_frame as f64 / frames_per_beat;
                        let clip_length = midi.length_beats.max(1.0);
                        let beat_in_clip = total_beats % clip_length;

                        // Check which notes should be playing at this beat
                        let mut desired_notes = [false; 128];
                        for note in &midi.notes {
                            if beat_in_clip >= note.start_beat && beat_in_clip < note.end_beat() {
                                desired_notes[note.pitch as usize] = true;
                                if !self.sounding_notes[note.pitch as usize] {
                                    self.synth.note_on(note.pitch, note.velocity);
                                    self.sounding_notes[note.pitch as usize] = true;
                                }
                            }
                        }

                        // Stop notes that finished
                        for pitch in 0..128 {
                            if self.sounding_notes[pitch] && !desired_notes[pitch] {
                                self.synth.note_off(pitch as u8);
                                self.sounding_notes[pitch] = false;
                            }
                        }
                    }
                }

                let mut sample_l = 0.0f32;
                let mut sample_r = 0.0f32;

                // 3. Synthesizer Tone Generator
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
                    sample_l += raw_sample * 0.4;
                    sample_r += raw_sample * 0.4;
                }

                // 4. Audio Clip Sample Playback
                if play_clip {
                    if let Some(clip) = &self.current_clip {
                        if self.playhead_frame < self.clip_frames {
                            let idx = self.playhead_frame * 2;
                            if idx + 1 < clip.len() {
                                sample_l += clip[idx];
                                sample_r += clip[idx + 1];
                            }
                        }
                    }
                }

                // 5. Polyphonic Synth Render
                let (synth_l, synth_r) = self.synth.process_sample(self.sample_rate);
                sample_l += synth_l;
                sample_r += synth_r;

                // 6. Metronome Click Sound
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

                    sample_l += click_val;
                    sample_r += click_val;
                }

                // Advance playhead
                self.playhead_frame += 1;
                let max_frames = if self.clip_frames > 0 {
                    self.clip_frames
                } else if let Some(m) = &self.midi_clip {
                    (m.length_beats * frames_per_beat).round() as usize
                } else {
                    usize::MAX
                };

                if self.playhead_frame >= max_frames {
                    if self.is_looping {
                        self.playhead_frame = 0;
                        self.prev_beat_index = usize::MAX;
                        self.prev_bar_index = usize::MAX;
                    } else {
                        self.is_playing = false;
                        self.playhead_frame = 0;
                        self.synth.all_notes_off();
                        self.sounding_notes.fill(false);
                    }
                }

                // Apply master volume
                let out_l = sample_l * self.volume;
                let out_r = sample_r * self.volume;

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
        let active_voices = self.synth.voices.iter().filter(|v| v.active).count();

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
        };

        let _ = self.telemetry_producer.push(telemetry);
    }
}
