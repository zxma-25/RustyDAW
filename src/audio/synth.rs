use super::messages::Waveform;
use super::midi::MidiNote;
use std::f32::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvStage {
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Debug, Clone, Copy)]
pub struct AdsrEnvelope {
    pub attack: f32,  // Seconds
    pub decay: f32,   // Seconds
    pub sustain: f32, // Level 0.0 - 1.0
    pub release: f32, // Seconds

    stage: EnvStage,
    current_level: f32,
}

impl AdsrEnvelope {
    pub fn new(attack: f32, decay: f32, sustain: f32, release: f32) -> Self {
        Self {
            attack: attack.max(0.001),
            decay: decay.max(0.001),
            sustain: sustain.clamp(0.0, 1.0),
            release: release.max(0.001),
            stage: EnvStage::Idle,
            current_level: 0.0,
        }
    }

    pub fn gate_on(&mut self) {
        self.stage = EnvStage::Attack;
    }

    pub fn gate_off(&mut self) {
        if self.stage != EnvStage::Idle {
            self.stage = EnvStage::Release;
        }
    }

    pub fn is_active(&self) -> bool {
        self.stage != EnvStage::Idle
    }

    pub fn process_sample(&mut self, sample_rate: f32) -> f32 {
        let dt = 1.0 / sample_rate;

        match self.stage {
            EnvStage::Idle => {
                self.current_level = 0.0;
            }
            EnvStage::Attack => {
                let step = dt / self.attack;
                self.current_level += step;
                if self.current_level >= 1.0 {
                    self.current_level = 1.0;
                    self.stage = EnvStage::Decay;
                }
            }
            EnvStage::Decay => {
                let step = dt / self.decay;
                self.current_level -= step;
                if self.current_level <= self.sustain {
                    self.current_level = self.sustain;
                    self.stage = EnvStage::Sustain;
                }
            }
            EnvStage::Sustain => {
                self.current_level = self.sustain;
            }
            EnvStage::Release => {
                let step = dt / self.release;
                self.current_level -= step;
                if self.current_level <= 1e-4 {
                    self.current_level = 0.0;
                    self.stage = EnvStage::Idle;
                }
            }
        }

        self.current_level
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SynthVoice {
    pub active: bool,
    pub pitch: u8,
    pub frequency: f32,
    pub velocity: f32,
    pub phase: f32,
    pub age: usize,
    pub envelope: AdsrEnvelope,
    filter_state: f32,
}

impl SynthVoice {
    pub fn new() -> Self {
        Self {
            active: false,
            pitch: 60,
            frequency: 261.63,
            velocity: 0.8,
            phase: 0.0,
            age: 0,
            envelope: AdsrEnvelope::new(0.01, 0.15, 0.6, 0.25),
            filter_state: 0.0,
        }
    }

    pub fn trigger(&mut self, pitch: u8, velocity: u8, adsr: AdsrEnvelope) {
        self.active = true;
        self.pitch = pitch;
        self.frequency = MidiNote::pitch_to_freq(pitch);
        self.velocity = (velocity as f32 / 127.0).clamp(0.0, 1.0);
        self.envelope = adsr;
        self.envelope.gate_on();
        self.age = 0;
    }

    pub fn release(&mut self) {
        self.envelope.gate_off();
    }
}

pub struct PolySynth {
    pub voices: [SynthVoice; 16],
    pub waveform: Waveform,
    pub cutoff: f32, // 100.0 to 18000.0 Hz
    pub adsr: AdsrEnvelope,
    global_age: usize,
}

impl PolySynth {
    pub fn new() -> Self {
        Self {
            voices: [SynthVoice::new(); 16],
            waveform: Waveform::Saw,
            cutoff: 4500.0,
            adsr: AdsrEnvelope::new(0.01, 0.15, 0.6, 0.25),
            global_age: 0,
        }
    }

    pub fn note_on(&mut self, pitch: u8, velocity: u8) {
        self.global_age = self.global_age.wrapping_add(1);

        // 1. Try to find a voice already playing this pitch to retrigger
        for voice in self.voices.iter_mut() {
            if voice.active && voice.pitch == pitch {
                voice.trigger(pitch, velocity, self.adsr);
                voice.age = self.global_age;
                return;
            }
        }

        // 2. Find an idle voice
        for voice in self.voices.iter_mut() {
            if !voice.active || !voice.envelope.is_active() {
                voice.trigger(pitch, velocity, self.adsr);
                voice.age = self.global_age;
                return;
            }
        }

        // 3. Voice Stealing: Find the oldest voice (smallest age)
        let mut oldest_idx = 0;
        let mut oldest_age = usize::MAX;
        for (i, voice) in self.voices.iter().enumerate() {
            if voice.age < oldest_age {
                oldest_age = voice.age;
                oldest_idx = i;
            }
        }

        self.voices[oldest_idx].trigger(pitch, velocity, self.adsr);
        self.voices[oldest_idx].age = self.global_age;
    }

    pub fn note_off(&mut self, pitch: u8) {
        for voice in self.voices.iter_mut() {
            if voice.active && voice.pitch == pitch {
                voice.release();
            }
        }
    }

    pub fn all_notes_off(&mut self) {
        for voice in self.voices.iter_mut() {
            voice.release();
        }
    }

    pub fn set_adsr(&mut self, attack: f32, decay: f32, sustain: f32, release: f32) {
        self.adsr = AdsrEnvelope::new(attack, decay, sustain, release);
    }

    /// Process a single stereo sample frame across all 16 voices
    pub fn process_sample(&mut self, sample_rate: f32) -> (f32, f32) {
        let mut sum = 0.0f32;

        // One-pole lowpass filter coefficient
        let rc = 1.0 / (2.0 * PI * self.cutoff.clamp(100.0, 20_000.0));
        let dt = 1.0 / sample_rate;
        let alpha = (dt / (rc + dt)).clamp(0.001, 1.0);

        for voice in self.voices.iter_mut() {
            if !voice.active {
                continue;
            }

            let env = voice.envelope.process_sample(sample_rate);
            if !voice.envelope.is_active() {
                voice.active = false;
                continue;
            }

            let phase_inc = voice.frequency / sample_rate;
            voice.phase = (voice.phase + phase_inc).fract();

            let raw = match self.waveform {
                Waveform::Sine => (voice.phase * 2.0 * PI).sin(),
                Waveform::Saw => 2.0 * voice.phase - 1.0,
                Waveform::Square => {
                    if voice.phase < 0.5 {
                        0.7
                    } else {
                        -0.7
                    }
                }
                Waveform::Triangle => 2.0 * (2.0 * (voice.phase - 0.5).abs() - 0.5),
                Waveform::Noise => 0.0,
            };

            // Apply voice envelope & velocity
            let voice_signal = raw * env * voice.velocity;

            // Apply one-pole lowpass filter
            voice.filter_state += alpha * (voice_signal - voice.filter_state);
            sum += voice.filter_state;
        }

        // Stereo master scaling
        let out = (sum * 0.25).clamp(-1.0, 1.0);
        (out, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_adsr_stages() {
        let mut env = AdsrEnvelope::new(0.01, 0.02, 0.5, 0.03);
        assert_eq!(env.stage, EnvStage::Idle);
        assert!(!env.is_active());

        env.gate_on();
        assert_eq!(env.stage, EnvStage::Attack);
        assert!(env.is_active());

        // Process samples through attack to decay
        let sample_rate = 1000.0; // 1 ms per sample
        for _ in 0..15 {
            env.process_sample(sample_rate);
        }
        assert!(env.stage == EnvStage::Decay || env.stage == EnvStage::Sustain);

        // Gate off to enter release
        env.gate_off();
        assert_eq!(env.stage, EnvStage::Release);

        // Process release to completion
        for _ in 0..50 {
            env.process_sample(sample_rate);
        }
        assert_eq!(env.stage, EnvStage::Idle);
        assert!(!env.is_active());
    }

    #[test]
    fn test_polysynth_voice_allocation_and_stealing() {
        let mut synth = PolySynth::new();

        // Play 16 distinct notes to fill all voices
        for pitch in 60..76 {
            synth.note_on(pitch, 100);
        }

        let active_count = synth.voices.iter().filter(|v| v.active).count();
        assert_eq!(active_count, 16);

        // Retriggering an existing pitch should not steal another voice
        synth.note_on(60, 110);
        let active_count2 = synth.voices.iter().filter(|v| v.active).count();
        assert_eq!(active_count2, 16);

        // Playing a 17th note should steal the oldest voice (which was pitch 61)
        synth.note_on(76, 120);
        let active_count3 = synth.voices.iter().filter(|v| v.active).count();
        assert_eq!(active_count3, 16);
        assert!(synth.voices.iter().any(|v| v.pitch == 76));

        // Release a note
        synth.note_off(60);
        assert_eq!(synth.voices.iter().find(|v| v.pitch == 60).unwrap().envelope.stage, EnvStage::Release);

        // All notes off
        synth.all_notes_off();
        for v in &synth.voices {
            assert_eq!(v.envelope.stage, EnvStage::Release);
        }
    }
}
