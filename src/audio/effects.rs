use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EqConfig {
    pub enabled: bool,
    pub frequency_hz: f32,
    pub gain_db: f32,
    pub q: f32,
}

impl Default for EqConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            frequency_hz: 1000.0,
            gain_db: 0.0,
            q: 0.707,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DelayConfig {
    pub enabled: bool,
    pub time_ms: f32,
    pub feedback: f32,
    pub mix: f32,
}

impl Default for DelayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            time_ms: 350.0,
            feedback: 0.35,
            mix: 0.25,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ReverbConfig {
    pub enabled: bool,
    pub room_size: f32,
    pub mix: f32,
}

impl Default for ReverbConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            room_size: 0.65,
            mix: 0.2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CompressorConfig {
    pub enabled: bool,
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
}

impl Default for CompressorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_db: -18.0,
            ratio: 4.0,
            attack_ms: 10.0,
            release_ms: 120.0,
            makeup_db: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackEffectsConfig {
    pub eq: EqConfig,
    pub delay: DelayConfig,
    pub reverb: ReverbConfig,
    pub compressor: CompressorConfig,
}

impl TrackEffectsConfig {
    pub fn sanitized(self, sample_rate: f32) -> Self {
        let max_frequency = (sample_rate * 0.45).max(20.0);
        Self {
            eq: EqConfig {
                enabled: self.eq.enabled,
                frequency_hz: bounded(self.eq.frequency_hz, 1000.0, 20.0, max_frequency),
                gain_db: bounded(self.eq.gain_db, 0.0, -18.0, 18.0),
                q: bounded(self.eq.q, 0.707, 0.1, 10.0),
            },
            delay: DelayConfig {
                enabled: self.delay.enabled,
                time_ms: bounded(self.delay.time_ms, 350.0, 1.0, 2000.0),
                feedback: bounded(self.delay.feedback, 0.35, 0.0, 0.92),
                mix: bounded(self.delay.mix, 0.25, 0.0, 1.0),
            },
            reverb: ReverbConfig {
                enabled: self.reverb.enabled,
                room_size: bounded(self.reverb.room_size, 0.65, 0.1, 0.95),
                mix: bounded(self.reverb.mix, 0.2, 0.0, 1.0),
            },
            compressor: CompressorConfig {
                enabled: self.compressor.enabled,
                threshold_db: bounded(self.compressor.threshold_db, -18.0, -60.0, 0.0),
                ratio: bounded(self.compressor.ratio, 4.0, 1.0, 20.0),
                attack_ms: bounded(self.compressor.attack_ms, 10.0, 0.1, 200.0),
                release_ms: bounded(self.compressor.release_ms, 120.0, 5.0, 2000.0),
                makeup_db: bounded(self.compressor.makeup_db, 0.0, 0.0, 24.0),
            },
        }
    }
}

fn bounded(value: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

#[derive(Clone, Copy)]
struct BiquadCoefficients {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BiquadCoefficients {
    fn peaking_eq(sample_rate: f32, config: EqConfig) -> Self {
        let omega = 2.0 * PI * config.frequency_hz / sample_rate;
        let sin = omega.sin();
        let cos = omega.cos();
        let alpha = sin / (2.0 * config.q);
        let amplitude = 10.0_f32.powf(config.gain_db / 40.0);
        let a0 = 1.0 + alpha / amplitude;

        Self {
            b0: (1.0 + alpha * amplitude) / a0,
            b1: (-2.0 * cos) / a0,
            b2: (1.0 - alpha * amplitude) / a0,
            a1: (-2.0 * cos) / a0,
            a2: (1.0 - alpha / amplitude) / a0,
        }
    }
}

#[derive(Default)]
struct BiquadState {
    z1: f32,
    z2: f32,
}

impl BiquadState {
    #[inline]
    fn process(&mut self, input: f32, coefficients: BiquadCoefficients) -> f32 {
        let output = coefficients.b0 * input + self.z1;
        self.z1 = coefficients.b1 * input - coefficients.a1 * output + self.z2;
        self.z2 = coefficients.b2 * input - coefficients.a2 * output;
        output
    }
}

struct StereoDelay {
    buffer: Vec<[f32; 2]>,
    write_index: usize,
    sample_rate: f32,
}

impl StereoDelay {
    fn new(sample_rate: f32) -> Self {
        let capacity = (sample_rate * 2.0).ceil() as usize + 1;
        Self {
            buffer: vec![[0.0; 2]; capacity.max(2)],
            write_index: 0,
            sample_rate,
        }
    }

    #[inline]
    fn process(&mut self, left: f32, right: f32, config: DelayConfig) -> (f32, f32) {
        let delay_samples = ((config.time_ms * self.sample_rate / 1000.0).round() as usize)
            .clamp(1, self.buffer.len() - 1);
        let read_index = (self.write_index + self.buffer.len() - delay_samples) % self.buffer.len();
        let delayed = self.buffer[read_index];
        self.buffer[self.write_index] = [
            left + delayed[1] * config.feedback,
            right + delayed[0] * config.feedback,
        ];
        self.write_index = (self.write_index + 1) % self.buffer.len();

        (
            left * (1.0 - config.mix) + delayed[0] * config.mix,
            right * (1.0 - config.mix) + delayed[1] * config.mix,
        )
    }
}

struct CombFilter {
    buffer: Vec<f32>,
    index: usize,
    damping_state: f32,
}

impl CombFilter {
    fn new(delay_samples: usize) -> Self {
        Self {
            buffer: vec![0.0; delay_samples.max(1)],
            index: 0,
            damping_state: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, input: f32, feedback: f32, damping: f32) -> f32 {
        let output = self.buffer[self.index];
        self.damping_state = output * (1.0 - damping) + self.damping_state * damping;
        self.buffer[self.index] = input + self.damping_state * feedback;
        self.index = (self.index + 1) % self.buffer.len();
        output
    }
}

struct ReverbChannel {
    combs: [CombFilter; 4],
}

impl ReverbChannel {
    fn new(sample_rate: f32, offsets: [usize; 4]) -> Self {
        let delay_ms = [29.7, 31.1, 33.3, 36.1];
        Self {
            combs: std::array::from_fn(|i| {
                let samples = (sample_rate * delay_ms[i] / 1000.0).round() as usize;
                CombFilter::new(samples + offsets[i])
            }),
        }
    }

    #[inline]
    fn process(&mut self, input: f32, feedback: f32, damping: f32) -> f32 {
        self.combs
            .iter_mut()
            .map(|comb| comb.process(input, feedback, damping))
            .sum::<f32>()
            * 0.25
    }
}

struct StereoReverb {
    left: ReverbChannel,
    right: ReverbChannel,
}

impl StereoReverb {
    fn new(sample_rate: f32) -> Self {
        Self {
            left: ReverbChannel::new(sample_rate, [0, 0, 0, 0]),
            right: ReverbChannel::new(sample_rate, [23, 31, 37, 43]),
        }
    }

    #[inline]
    fn process(&mut self, left: f32, right: f32, config: ReverbConfig) -> (f32, f32) {
        let feedback = 0.25 + config.room_size * 0.68;
        let damping = 0.2 + (1.0 - config.room_size) * 0.45;
        let input_left = left + right * 0.2;
        let input_right = right + left * 0.2;
        let wet_left = self.left.process(input_left, feedback, damping);
        let wet_right = self.right.process(input_right, feedback, damping);

        (
            left * (1.0 - config.mix) + wet_left * config.mix,
            right * (1.0 - config.mix) + wet_right * config.mix,
        )
    }
}

struct Compressor {
    envelope: f32,
    sample_rate: f32,
}

impl Compressor {
    fn new(sample_rate: f32) -> Self {
        Self {
            envelope: 0.0,
            sample_rate,
        }
    }

    #[inline]
    fn process(&mut self, left: f32, right: f32, config: CompressorConfig) -> (f32, f32) {
        let detector = left.abs().max(right.abs());
        let time_ms = if detector > self.envelope {
            config.attack_ms
        } else {
            config.release_ms
        };
        let coefficient = (-1.0 / (time_ms * 0.001 * self.sample_rate)).exp();
        self.envelope = detector + coefficient * (self.envelope - detector);

        let envelope_db = 20.0 * self.envelope.max(1e-8).log10();
        let over_threshold = envelope_db - config.threshold_db;
        let gain_reduction_db = if over_threshold > 0.0 {
            over_threshold * (1.0 / config.ratio - 1.0)
        } else {
            0.0
        };
        let gain = 10.0_f32.powf((gain_reduction_db + config.makeup_db) / 20.0);
        (left * gain, right * gain)
    }
}

pub struct TrackEffects {
    config: TrackEffectsConfig,
    eq_coefficients: BiquadCoefficients,
    eq_left: BiquadState,
    eq_right: BiquadState,
    delay: StereoDelay,
    reverb: StereoReverb,
    compressor: Compressor,
}

impl TrackEffects {
    pub fn new(sample_rate: f32) -> Self {
        let config = TrackEffectsConfig::default().sanitized(sample_rate);
        Self {
            config,
            eq_coefficients: BiquadCoefficients::peaking_eq(sample_rate, config.eq),
            eq_left: BiquadState::default(),
            eq_right: BiquadState::default(),
            delay: StereoDelay::new(sample_rate),
            reverb: StereoReverb::new(sample_rate),
            compressor: Compressor::new(sample_rate),
        }
    }

    pub fn set_config(&mut self, config: TrackEffectsConfig, sample_rate: f32) {
        self.config = config.sanitized(sample_rate);
        self.eq_coefficients = BiquadCoefficients::peaking_eq(sample_rate, self.config.eq);
    }

    #[inline]
    pub fn process_sample(&mut self, left: f32, right: f32) -> (f32, f32) {
        let (left, right) = if self.config.eq.enabled {
            (
                self.eq_left.process(left, self.eq_coefficients),
                self.eq_right.process(right, self.eq_coefficients),
            )
        } else {
            (left, right)
        };
        let (left, right) = if self.config.compressor.enabled {
            self.compressor.process(left, right, self.config.compressor)
        } else {
            (left, right)
        };
        let (left, right) = if self.config.delay.enabled {
            self.delay.process(left, right, self.config.delay)
        } else {
            (left, right)
        };
        if self.config.reverb.enabled {
            self.reverb.process(left, right, self.config.reverb)
        } else {
            (left, right)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_effects_leave_audio_unchanged() {
        let mut effects = TrackEffects::new(48_000.0);
        assert_eq!(effects.process_sample(0.35, -0.2), (0.35, -0.2));
    }

    #[test]
    fn enabled_effects_keep_output_finite() {
        let mut effects = TrackEffects::new(48_000.0);
        effects.set_config(
            TrackEffectsConfig {
                eq: EqConfig {
                    enabled: true,
                    gain_db: 6.0,
                    ..EqConfig::default()
                },
                delay: DelayConfig {
                    enabled: true,
                    ..DelayConfig::default()
                },
                reverb: ReverbConfig {
                    enabled: true,
                    ..ReverbConfig::default()
                },
                compressor: CompressorConfig {
                    enabled: true,
                    ..CompressorConfig::default()
                },
            },
            48_000.0,
        );

        for i in 0..10_000 {
            let input = if i == 0 { 1.0 } else { 0.0 };
            let (left, right) = effects.process_sample(input, input);
            assert!(left.is_finite() && right.is_finite());
        }
    }

    #[test]
    fn config_sanitizes_invalid_and_out_of_range_values() {
        let config = TrackEffectsConfig {
            eq: EqConfig {
                enabled: true,
                frequency_hz: f32::NAN,
                gain_db: 100.0,
                q: 0.0,
            },
            delay: DelayConfig {
                enabled: true,
                time_ms: 4000.0,
                feedback: 2.0,
                mix: -1.0,
            },
            reverb: ReverbConfig {
                enabled: true,
                room_size: f32::INFINITY,
                mix: 2.0,
            },
            compressor: CompressorConfig {
                enabled: true,
                threshold_db: -100.0,
                ratio: 0.0,
                attack_ms: f32::NAN,
                release_ms: 0.0,
                makeup_db: 30.0,
            },
        }
        .sanitized(48_000.0);

        assert_eq!(config.eq.frequency_hz, 1000.0);
        assert_eq!(config.eq.gain_db, 18.0);
        assert_eq!(config.eq.q, 0.1);
        assert_eq!(config.delay.time_ms, 2000.0);
        assert_eq!(config.delay.feedback, 0.92);
        assert_eq!(config.delay.mix, 0.0);
        assert_eq!(config.reverb.room_size, 0.65);
        assert_eq!(config.reverb.mix, 1.0);
        assert_eq!(config.compressor.threshold_db, -60.0);
        assert_eq!(config.compressor.ratio, 1.0);
        assert_eq!(config.compressor.attack_ms, 10.0);
        assert_eq!(config.compressor.release_ms, 5.0);
        assert_eq!(config.compressor.makeup_db, 24.0);
    }

    #[test]
    fn compressor_reduces_levels_over_threshold() {
        let mut effects = TrackEffects::new(48_000.0);
        effects.set_config(
            TrackEffectsConfig {
                compressor: CompressorConfig {
                    enabled: true,
                    threshold_db: -24.0,
                    ratio: 4.0,
                    attack_ms: 0.1,
                    release_ms: 100.0,
                    makeup_db: 0.0,
                },
                ..TrackEffectsConfig::default()
            },
            48_000.0,
        );

        let mut output = (1.0, 1.0);
        for _ in 0..1000 {
            output = effects.process_sample(1.0, 1.0);
        }
        assert!(output.0 < 1.0 && output.1 < 1.0);
    }

    #[test]
    fn eq_boosts_its_center_frequency() {
        let sample_rate = 48_000.0;
        let mut effects = TrackEffects::new(sample_rate);
        effects.set_config(
            TrackEffectsConfig {
                eq: EqConfig {
                    enabled: true,
                    frequency_hz: 1000.0,
                    gain_db: 12.0,
                    ..EqConfig::default()
                },
                ..TrackEffectsConfig::default()
            },
            sample_rate,
        );

        let mut peak = 0.0f32;
        for frame in 0..4800 {
            let input = (2.0 * PI * 1000.0 * frame as f32 / sample_rate).sin();
            let (left, _) = effects.process_sample(input, input);
            if frame > 2400 {
                peak = peak.max(left.abs());
            }
        }
        assert!(peak > 1.5);
    }

    #[test]
    fn stereo_delay_returns_an_impulse_at_the_selected_time() {
        let mut effects = TrackEffects::new(48_000.0);
        effects.set_config(
            TrackEffectsConfig {
                delay: DelayConfig {
                    enabled: true,
                    time_ms: 1.0,
                    feedback: 0.0,
                    mix: 1.0,
                },
                ..TrackEffectsConfig::default()
            },
            48_000.0,
        );

        let mut delayed = (0.0, 0.0);
        for frame in 0..=48 {
            delayed = effects.process_sample(if frame == 0 { 1.0 } else { 0.0 }, 0.0);
        }
        assert_eq!(delayed, (1.0, 0.0));
    }

    #[test]
    fn reverb_generates_a_wet_response_to_an_impulse() {
        let mut effects = TrackEffects::new(48_000.0);
        effects.set_config(
            TrackEffectsConfig {
                reverb: ReverbConfig {
                    enabled: true,
                    mix: 1.0,
                    ..ReverbConfig::default()
                },
                ..TrackEffectsConfig::default()
            },
            48_000.0,
        );

        let mut peak = 0.0f32;
        for frame in 0..5000 {
            let input = if frame == 0 { 1.0 } else { 0.0 };
            let (left, right) = effects.process_sample(input, input);
            peak = peak.max(left.abs()).max(right.abs());
        }
        assert!(peak > 0.1);
    }
}
