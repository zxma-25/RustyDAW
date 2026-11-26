use super::synth::PluginCategory;
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EffectPluginKind {
    #[default]
    OxideLimiter,
    ParametricEq,
    StereoDelay,
    Reverb,
    Compressor,
}

impl EffectPluginKind {
    pub const ALL: [Self; 5] = [
        Self::OxideLimiter,
        Self::ParametricEq,
        Self::StereoDelay,
        Self::Reverb,
        Self::Compressor,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::OxideLimiter => "Oxide Limiter",
            Self::ParametricEq => "Parametric EQ",
            Self::StereoDelay => "Stereo Delay",
            Self::Reverb => "Reverb",
            Self::Compressor => "Compressor",
        }
    }

    pub fn category(self) -> PluginCategory {
        PluginCategory::Effect
    }

    #[allow(dead_code)]
    pub fn is_generative(self) -> bool {
        false
    }

    #[allow(dead_code)]
    pub fn is_effect(self) -> bool {
        true
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::OxideLimiter => {
                "Brickwall peak limiter preventing digital clipping with fast attack and smooth release"
            }
            Self::ParametricEq => {
                "8-band parametric biquad equalizer with real-time response curve and filter controls"
            }
            Self::StereoDelay => "Stereo ping-pong delay with feedback decay and wet/dry mix",
            Self::Reverb => "Comb-filter algorithmic stereo room reverberator",
            Self::Compressor => {
                "Downward dynamic range compressor with threshold, ratio, attack, and release"
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OxideLimiterConfig {
    pub enabled: bool,
    pub ceiling_db: f32,
    pub threshold_db: f32,
    pub release_ms: f32,
}

impl Default for OxideLimiterConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            ceiling_db: -0.1,
            threshold_db: -0.1,
            release_ms: 50.0,
        }
    }
}

pub const NUM_EQ_BANDS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EqBandType {
    LowShelf,
    #[default]
    Peak,
    HighShelf,
}

impl EqBandType {
    pub fn label(self) -> &'static str {
        match self {
            Self::LowShelf => "Low Shelf",
            Self::Peak => "Peak / Bell",
            Self::HighShelf => "High Shelf",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::LowShelf => "⎽",
            Self::Peak => "⋀",
            Self::HighShelf => "⎺",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EqBandConfig {
    pub enabled: bool,
    pub band_type: EqBandType,
    pub frequency_hz: f32,
    pub gain_db: f32,
    pub q: f32,
}

impl Default for EqBandConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            band_type: EqBandType::Peak,
            frequency_hz: 1000.0,
            gain_db: 0.0,
            q: 0.707,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EqConfig {
    pub enabled: bool,
    #[serde(default = "default_eq_frequency")]
    pub frequency_hz: f32,
    #[serde(default = "default_eq_gain")]
    pub gain_db: f32,
    #[serde(default = "default_eq_q")]
    pub q: f32,
    #[serde(default = "default_eq_bands")]
    pub bands: [EqBandConfig; NUM_EQ_BANDS],
}

fn default_eq_frequency() -> f32 {
    1000.0
}

fn default_eq_gain() -> f32 {
    0.0
}

fn default_eq_q() -> f32 {
    0.707
}

pub fn default_eq_bands() -> [EqBandConfig; NUM_EQ_BANDS] {
    const DEFAULT_FREQS: [f32; NUM_EQ_BANDS] = [
        60.0,    // Band 1: Sub / Low
        120.0,   // Band 2: Bass
        250.0,   // Band 3: Low Mid
        500.0,   // Band 4: Mid
        1000.0,  // Band 5: Center Mid
        2500.0,  // Band 6: High Mid
        6000.0,  // Band 7: Presence
        12000.0, // Band 8: Treble / Air
    ];

    let mut bands = [EqBandConfig::default(); NUM_EQ_BANDS];
    for (i, &freq) in DEFAULT_FREQS.iter().enumerate() {
        bands[i] = EqBandConfig {
            enabled: true,
            band_type: if i == 0 {
                EqBandType::LowShelf
            } else if i == NUM_EQ_BANDS - 1 {
                EqBandType::HighShelf
            } else {
                EqBandType::Peak
            },
            frequency_hz: freq,
            gain_db: 0.0,
            q: 0.707,
        };
    }
    bands
}

impl Default for EqConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            frequency_hz: 1000.0,
            gain_db: 0.0,
            q: 0.707,
            bands: default_eq_bands(),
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
    #[serde(default)]
    pub limiter: OxideLimiterConfig,
    #[serde(default)]
    pub added_effects: [Option<EffectPluginKind>; 5],
}

impl TrackEffectsConfig {
    pub fn sanitized(self, sample_rate: f32) -> Self {
        let max_frequency = (sample_rate * 0.45).max(20.0);
        let mut sanitized_bands = self.eq.bands;
        for band in &mut sanitized_bands {
            band.frequency_hz = bounded(band.frequency_hz, 1000.0, 20.0, max_frequency);
            band.gain_db = bounded(band.gain_db, 0.0, -18.0, 18.0);
            band.q = bounded(band.q, 0.707, 0.1, 10.0);
        }

        Self {
            eq: EqConfig {
                enabled: self.eq.enabled,
                frequency_hz: bounded(self.eq.frequency_hz, 1000.0, 20.0, max_frequency),
                gain_db: bounded(self.eq.gain_db, 0.0, -18.0, 18.0),
                q: bounded(self.eq.q, 0.707, 0.1, 10.0),
                bands: sanitized_bands,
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
            limiter: OxideLimiterConfig {
                enabled: self.limiter.enabled,
                ceiling_db: bounded(self.limiter.ceiling_db, -0.1, -12.0, 0.0),
                threshold_db: bounded(self.limiter.threshold_db, -0.1, -24.0, 0.0),
                release_ms: bounded(self.limiter.release_ms, 50.0, 1.0, 1000.0),
            },
            added_effects: self.added_effects,
        }
    }

    pub fn added_plugins(&self) -> Vec<EffectPluginKind> {
        let mut list = Vec::new();
        for &slot in &self.added_effects {
            if let Some(kind) = slot {
                if !list.contains(&kind) {
                    list.push(kind);
                }
            }
        }
        list
    }

    pub fn add_plugin(&mut self, kind: EffectPluginKind) {
        if self.has_plugin(kind) {
            return;
        }
        for slot in &mut self.added_effects {
            if slot.is_none() {
                *slot = Some(kind);
                break;
            }
        }
        self.set_plugin_enabled(kind, true);
    }

    pub fn remove_plugin(&mut self, kind: EffectPluginKind) {
        for slot in &mut self.added_effects {
            if *slot == Some(kind) {
                *slot = None;
            }
        }
        // Compact array
        let remaining = self.added_plugins();
        self.added_effects = [None; 5];
        for (i, &k) in remaining.iter().enumerate() {
            if i < 5 {
                self.added_effects[i] = Some(k);
            }
        }
        self.set_plugin_enabled(kind, false);
    }

    pub fn has_plugin(&self, kind: EffectPluginKind) -> bool {
        self.added_effects.iter().any(|&slot| slot == Some(kind))
    }

    pub fn set_plugin_enabled(&mut self, kind: EffectPluginKind, enabled: bool) {
        match kind {
            EffectPluginKind::OxideLimiter => self.limiter.enabled = enabled,
            EffectPluginKind::ParametricEq => self.eq.enabled = enabled,
            EffectPluginKind::StereoDelay => self.delay.enabled = enabled,
            EffectPluginKind::Reverb => self.reverb.enabled = enabled,
            EffectPluginKind::Compressor => self.compressor.enabled = enabled,
        }
    }

    #[allow(dead_code)]
    pub fn is_plugin_enabled(&self, kind: EffectPluginKind) -> bool {
        match kind {
            EffectPluginKind::OxideLimiter => self.limiter.enabled,
            EffectPluginKind::ParametricEq => self.eq.enabled,
            EffectPluginKind::StereoDelay => self.delay.enabled,
            EffectPluginKind::Reverb => self.reverb.enabled,
            EffectPluginKind::Compressor => self.compressor.enabled,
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BiquadCoefficients {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
}

impl BiquadCoefficients {
    pub fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }

    pub fn peaking(sample_rate: f32, frequency_hz: f32, gain_db: f32, q: f32) -> Self {
        let max_freq = (sample_rate * 0.49).min(20_000.0);
        let freq = frequency_hz.clamp(20.0, max_freq);
        let q = q.clamp(0.1, 10.0);
        let omega = 2.0 * PI * freq / sample_rate;
        let sin = omega.sin();
        let cos = omega.cos();
        let alpha = sin / (2.0 * q);
        let amplitude = 10.0_f32.powf(gain_db / 40.0);
        let a0 = 1.0 + alpha / amplitude;

        Self {
            b0: (1.0 + alpha * amplitude) / a0,
            b1: (-2.0 * cos) / a0,
            b2: (1.0 - alpha * amplitude) / a0,
            a1: (-2.0 * cos) / a0,
            a2: (1.0 - alpha / amplitude) / a0,
        }
    }

    pub fn low_shelf(sample_rate: f32, frequency_hz: f32, gain_db: f32, q: f32) -> Self {
        let max_freq = (sample_rate * 0.49).min(20_000.0);
        let freq = frequency_hz.clamp(20.0, max_freq);
        let q = q.clamp(0.1, 10.0);
        let omega = 2.0 * PI * freq / sample_rate;
        let sin = omega.sin();
        let cos = omega.cos();
        let a = 10.0_f32.powf(gain_db / 40.0);
        let alpha = sin / (2.0 * q);
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;

        let a0 = (a + 1.0) + (a - 1.0) * cos + two_sqrt_a_alpha;
        let b0 = a * ((a + 1.0) - (a - 1.0) * cos + two_sqrt_a_alpha);
        let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos);
        let b2 = a * ((a + 1.0) - (a - 1.0) * cos - two_sqrt_a_alpha);
        let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos);
        let a2 = (a + 1.0) + (a - 1.0) * cos - two_sqrt_a_alpha;

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }

    pub fn high_shelf(sample_rate: f32, frequency_hz: f32, gain_db: f32, q: f32) -> Self {
        let max_freq = (sample_rate * 0.49).min(20_000.0);
        let freq = frequency_hz.clamp(20.0, max_freq);
        let q = q.clamp(0.1, 10.0);
        let omega = 2.0 * PI * freq / sample_rate;
        let sin = omega.sin();
        let cos = omega.cos();
        let a = 10.0_f32.powf(gain_db / 40.0);
        let alpha = sin / (2.0 * q);
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;

        let a0 = (a + 1.0) - (a - 1.0) * cos + two_sqrt_a_alpha;
        let b0 = a * ((a + 1.0) + (a - 1.0) * cos + two_sqrt_a_alpha);
        let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos);
        let b2 = a * ((a + 1.0) + (a - 1.0) * cos - two_sqrt_a_alpha);
        let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos);
        let a2 = (a + 1.0) - (a - 1.0) * cos - two_sqrt_a_alpha;

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }

    pub fn from_band(sample_rate: f32, band: EqBandConfig) -> Self {
        if !band.enabled || band.gain_db.abs() < 1e-4 {
            return Self::identity();
        }
        match band.band_type {
            EqBandType::LowShelf => Self::low_shelf(sample_rate, band.frequency_hz, band.gain_db, band.q),
            EqBandType::Peak => Self::peaking(sample_rate, band.frequency_hz, band.gain_db, band.q),
            EqBandType::HighShelf => Self::high_shelf(sample_rate, band.frequency_hz, band.gain_db, band.q),
        }
    }

    pub fn magnitude_at(&self, freq_hz: f32, sample_rate: f32) -> f32 {
        let omega = 2.0 * PI * freq_hz / sample_rate;
        let cos1 = omega.cos();
        let sin1 = omega.sin();
        let cos2 = (2.0 * omega).cos();
        let sin2 = (2.0 * omega).sin();

        let num_r = self.b0 + self.b1 * cos1 + self.b2 * cos2;
        let num_i = -self.b1 * sin1 - self.b2 * sin2;
        let den_r = 1.0 + self.a1 * cos1 + self.a2 * cos2;
        let den_i = -self.a1 * sin1 - self.a2 * sin2;

        let num_mag_sq = num_r * num_r + num_i * num_i;
        let den_mag_sq = den_r * den_r + den_i * den_i;
        if den_mag_sq > 1e-12 {
            (num_mag_sq / den_mag_sq).sqrt()
        } else {
            1.0
        }
    }
}

#[derive(Default, Clone, Copy)]
pub struct BiquadState {
    pub z1: f32,
    pub z2: f32,
}

impl BiquadState {
    #[inline]
    pub fn process(&mut self, input: f32, coefficients: BiquadCoefficients) -> f32 {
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

pub struct OxideLimiter {
    envelope: f32,
    current_gain: f32,
    sample_rate: f32,
}

impl OxideLimiter {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            envelope: 0.0,
            current_gain: 1.0,
            sample_rate,
        }
    }

    #[inline]
    pub fn process(&mut self, left: f32, right: f32, config: OxideLimiterConfig) -> (f32, f32) {
        if !config.enabled {
            return (left, right);
        }

        let in_l = if left.is_finite() { left } else { 0.0 };
        let in_r = if right.is_finite() { right } else { 0.0 };

        let ceiling_linear = 10.0_f32.powf(config.ceiling_db / 20.0);
        let threshold_linear = 10.0_f32.powf(config.threshold_db / 20.0);
        let effective_threshold = threshold_linear.min(ceiling_linear);

        let peak = in_l.abs().max(in_r.abs());

        // Instantaneous attack catches peaks immediately to prevent clipping; smooth exponential release
        let release_coeff = (-1.0 / (config.release_ms * 0.001 * self.sample_rate)).exp();
        if peak > self.envelope {
            self.envelope = peak;
        } else {
            self.envelope = peak + release_coeff * (self.envelope - peak);
        }

        // Calculate target gain to keep peak under ceiling
        let target_gain = if self.envelope > effective_threshold && self.envelope > 1e-8 {
            (ceiling_linear / self.envelope).min(1.0)
        } else {
            1.0
        };

        // Smooth gain transition: instantaneous drop on reduction, smooth on release
        if target_gain < self.current_gain {
            self.current_gain = target_gain;
        } else {
            self.current_gain += (1.0 - release_coeff) * (target_gain - self.current_gain);
        }

        let out_l = (in_l * self.current_gain).clamp(-ceiling_linear, ceiling_linear);
        let out_r = (in_r * self.current_gain).clamp(-ceiling_linear, ceiling_linear);

        (out_l, out_r)
    }
}

pub struct TrackEffects {
    config: TrackEffectsConfig,
    eq_coefficients: [BiquadCoefficients; NUM_EQ_BANDS],
    eq_left: [BiquadState; NUM_EQ_BANDS],
    eq_right: [BiquadState; NUM_EQ_BANDS],
    delay: StereoDelay,
    reverb: StereoReverb,
    compressor: Compressor,
    limiter: OxideLimiter,
}

impl TrackEffects {
    pub fn new(sample_rate: f32) -> Self {
        let config = TrackEffectsConfig::default().sanitized(sample_rate);
        let eq_coefficients = std::array::from_fn(|i| {
            BiquadCoefficients::from_band(sample_rate, config.eq.bands[i])
        });
        Self {
            config,
            eq_coefficients,
            eq_left: std::array::from_fn(|_| BiquadState::default()),
            eq_right: std::array::from_fn(|_| BiquadState::default()),
            delay: StereoDelay::new(sample_rate),
            reverb: StereoReverb::new(sample_rate),
            compressor: Compressor::new(sample_rate),
            limiter: OxideLimiter::new(sample_rate),
        }
    }

    pub fn set_config(&mut self, config: TrackEffectsConfig, sample_rate: f32) {
        self.config = config.sanitized(sample_rate);
        for i in 0..NUM_EQ_BANDS {
            self.eq_coefficients[i] = BiquadCoefficients::from_band(sample_rate, self.config.eq.bands[i]);
        }
    }

    #[inline]
    pub fn process_sample(&mut self, left: f32, right: f32) -> (f32, f32) {
        let (mut left, mut right) = (left, right);
        if self.config.eq.enabled {
            for i in 0..NUM_EQ_BANDS {
                if self.config.eq.bands[i].enabled {
                    left = self.eq_left[i].process(left, self.eq_coefficients[i]);
                    right = self.eq_right[i].process(right, self.eq_coefficients[i]);
                }
            }
        }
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
        let (left, right) = if self.config.reverb.enabled {
            self.reverb.process(left, right, self.config.reverb)
        } else {
            (left, right)
        };
        if self.config.limiter.enabled {
            self.limiter.process(left, right, self.config.limiter)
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
                limiter: OxideLimiterConfig {
                    enabled: true,
                    ..OxideLimiterConfig::default()
                },
                added_effects: Default::default(),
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
                ..EqConfig::default()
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
            limiter: OxideLimiterConfig {
                enabled: true,
                ceiling_db: 10.0,
                threshold_db: -50.0,
                release_ms: f32::NAN,
            },
            added_effects: Default::default(),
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
        assert_eq!(config.limiter.ceiling_db, 0.0);
        assert_eq!(config.limiter.threshold_db, -24.0);
        assert_eq!(config.limiter.release_ms, 50.0);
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
        let mut eq_config = EqConfig {
            enabled: true,
            frequency_hz: 1000.0,
            gain_db: 12.0,
            ..EqConfig::default()
        };
        // Ensure band 4 (1000 Hz) has 12dB boost
        eq_config.bands[4].gain_db = 12.0;
        eq_config.bands[4].enabled = true;

        effects.set_config(
            TrackEffectsConfig {
                eq: eq_config,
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

    #[test]
    fn oxide_limiter_stops_clipping_and_clamps_to_ceiling() {
        let sample_rate = 44_100.0;
        let mut limiter = OxideLimiter::new(sample_rate);
        let config = OxideLimiterConfig {
            enabled: true,
            ceiling_db: -0.2,
            threshold_db: -0.2,
            release_ms: 50.0,
        };

        let ceiling_linear = 10.0_f32.powf(-0.2 / 20.0);

        // Feed hot clipping signals (up to +12 dB = 4.0 linear)
        for i in 0..1000 {
            let in_val = if i < 100 { 3.5 } else { 1.8 };
            let (out_l, out_r) = limiter.process(in_val, -in_val, config);
            assert!(
                out_l <= ceiling_linear + 1e-6,
                "out_l {out_l} exceeded ceiling {ceiling_linear}"
            );
            assert!(
                out_r >= -ceiling_linear - 1e-6,
                "out_r {out_r} exceeded negative ceiling -{ceiling_linear}"
            );
            assert!(out_l.is_finite() && out_r.is_finite());
        }
    }

    #[test]
    fn oxide_limiter_passes_signals_below_threshold_unmodified() {
        let sample_rate = 44_100.0;
        let mut limiter = OxideLimiter::new(sample_rate);
        let config = OxideLimiterConfig {
            enabled: true,
            ceiling_db: -0.1,
            threshold_db: -0.1,
            release_ms: 50.0,
        };

        // -6 dB signal (approx 0.5 linear) is well below -0.1 dB
        let (out_l, out_r) = limiter.process(0.45, -0.35, config);
        assert_eq!(out_l, 0.45);
        assert_eq!(out_r, -0.35);
    }

    #[test]
    fn effect_plugin_kind_categorization() {
        assert_eq!(
            EffectPluginKind::OxideLimiter.category(),
            PluginCategory::Effect
        );
        assert!(EffectPluginKind::OxideLimiter.is_effect());
        assert!(!EffectPluginKind::OxideLimiter.is_generative());
        assert_eq!(EffectPluginKind::OxideLimiter.label(), "Oxide Limiter");

        for plugin in EffectPluginKind::ALL {
            assert_eq!(plugin.category(), PluginCategory::Effect);
            assert!(plugin.is_effect());
            assert!(!plugin.is_generative());
            assert!(!plugin.description().is_empty());
        }
    }

    #[test]
    fn track_effects_add_remove_and_query_plugins() {
        let mut config = TrackEffectsConfig::default();
        assert!(config.added_plugins().is_empty());

        config.add_plugin(EffectPluginKind::OxideLimiter);
        assert_eq!(config.added_plugins(), vec![EffectPluginKind::OxideLimiter]);
        assert!(config.limiter.enabled);
        assert!(config.is_plugin_enabled(EffectPluginKind::OxideLimiter));

        config.add_plugin(EffectPluginKind::Compressor);
        assert_eq!(
            config.added_plugins(),
            vec![EffectPluginKind::OxideLimiter, EffectPluginKind::Compressor]
        );
        assert!(config.compressor.enabled);

        config.remove_plugin(EffectPluginKind::OxideLimiter);
        assert_eq!(config.added_plugins(), vec![EffectPluginKind::Compressor]);
        assert!(!config.limiter.enabled);
        assert!(config.compressor.enabled);
    }

    #[test]
    fn all_effect_plugin_kinds_add_remove_roundtrip() {
        let mut config = TrackEffectsConfig::default();
        assert!(config.added_plugins().is_empty());

        // Add each EffectPluginKind in order
        for kind in EffectPluginKind::ALL {
            assert!(!config.has_plugin(kind));
            config.add_plugin(kind);
            assert!(config.has_plugin(kind));
            assert!(config.is_plugin_enabled(kind));
        }

        // Verify all 5 are present
        assert_eq!(config.added_plugins().len(), 5);
        assert_eq!(
            config.added_plugins(),
            vec![
                EffectPluginKind::OxideLimiter,
                EffectPluginKind::ParametricEq,
                EffectPluginKind::StereoDelay,
                EffectPluginKind::Reverb,
                EffectPluginKind::Compressor,
            ]
        );

        // Attempt duplicate addition - should be no-op
        config.add_plugin(EffectPluginKind::OxideLimiter);
        assert_eq!(config.added_plugins().len(), 5);

        // Remove from the middle (StereoDelay)
        config.remove_plugin(EffectPluginKind::StereoDelay);
        assert!(!config.has_plugin(EffectPluginKind::StereoDelay));
        assert!(!config.is_plugin_enabled(EffectPluginKind::StereoDelay));
        assert_eq!(
            config.added_plugins(),
            vec![
                EffectPluginKind::OxideLimiter,
                EffectPluginKind::ParametricEq,
                EffectPluginKind::Reverb,
                EffectPluginKind::Compressor,
            ]
        );

        // Remove from the head (OxideLimiter)
        config.remove_plugin(EffectPluginKind::OxideLimiter);
        assert!(!config.has_plugin(EffectPluginKind::OxideLimiter));
        assert!(!config.is_plugin_enabled(EffectPluginKind::OxideLimiter));
        assert_eq!(
            config.added_plugins(),
            vec![
                EffectPluginKind::ParametricEq,
                EffectPluginKind::Reverb,
                EffectPluginKind::Compressor,
            ]
        );

        // Remove from the tail (Compressor)
        config.remove_plugin(EffectPluginKind::Compressor);
        assert!(!config.has_plugin(EffectPluginKind::Compressor));
        assert_eq!(
            config.added_plugins(),
            vec![EffectPluginKind::ParametricEq, EffectPluginKind::Reverb,]
        );

        // Remove remaining
        config.remove_plugin(EffectPluginKind::ParametricEq);
        config.remove_plugin(EffectPluginKind::Reverb);
        assert!(config.added_plugins().is_empty());
        for kind in EffectPluginKind::ALL {
            assert!(!config.has_plugin(kind));
            assert!(!config.is_plugin_enabled(kind));
        }
    }

    #[test]
    fn biquad_filters_are_stable_and_finite() {
        let sample_rate = 48_000.0;
        let test_bands = [
            EqBandConfig {
                enabled: true,
                band_type: EqBandType::LowShelf,
                frequency_hz: 80.0,
                gain_db: 12.0,
                q: 0.707,
            },
            EqBandConfig {
                enabled: true,
                band_type: EqBandType::LowShelf,
                frequency_hz: 80.0,
                gain_db: -12.0,
                q: 0.707,
            },
            EqBandConfig {
                enabled: true,
                band_type: EqBandType::Peak,
                frequency_hz: 1000.0,
                gain_db: 18.0,
                q: 5.0,
            },
            EqBandConfig {
                enabled: true,
                band_type: EqBandType::Peak,
                frequency_hz: 1000.0,
                gain_db: -18.0,
                q: 5.0,
            },
            EqBandConfig {
                enabled: true,
                band_type: EqBandType::HighShelf,
                frequency_hz: 10000.0,
                gain_db: 12.0,
                q: 0.707,
            },
            EqBandConfig {
                enabled: true,
                band_type: EqBandType::HighShelf,
                frequency_hz: 10000.0,
                gain_db: -12.0,
                q: 0.707,
            },
        ];

        for band in test_bands {
            let coeffs = BiquadCoefficients::from_band(sample_rate, band);
            // Stability check: poles must lie strictly inside the unit circle
            // For biquad denominator 1 + a1*z^-1 + a2*z^-2, Jury/Schur-Cohn stability requires:
            // |a2| < 1, 1 + a1 + a2 > 0, 1 - a1 + a2 > 0
            assert!(coeffs.a2.abs() < 1.0, "Pole outside unit circle: a2 = {}", coeffs.a2);
            assert!(1.0 + coeffs.a1 + coeffs.a2 > 0.0, "Stability criterion failed: 1 + a1 + a2 <= 0");
            assert!(1.0 - coeffs.a1 + coeffs.a2 > 0.0, "Stability criterion failed: 1 - a1 + a2 <= 0");

            // Process impulse through filter and verify finite bounded decay
            let mut state = BiquadState::default();
            let mut max_output = 0.0f32;
            for n in 0..2000 {
                let input = if n == 0 { 1.0 } else { 0.0 };
                let out = state.process(input, coeffs);
                assert!(out.is_finite(), "Output was non-finite on step {}", n);
                max_output = max_output.max(out.abs());
            }
            assert!(max_output > 0.0 && max_output < 50.0);
            // State should decay to near-zero
            assert!(state.z1.abs() < 1e-4);
            assert!(state.z2.abs() < 1e-4);
        }
    }

    #[test]
    fn biquad_frequency_responses_match_expected_curves() {
        let sample_rate = 48_000.0;

        // 1. Low Shelf: +6 dB boost at DC, 0 dB at Nyquist
        let ls = BiquadCoefficients::low_shelf(sample_rate, 200.0, 6.0, 0.707);
        let ls_dc_mag = ls.magnitude_at(1.0, sample_rate);
        let ls_nyq_mag = ls.magnitude_at(sample_rate * 0.499, sample_rate);
        let ls_dc_db = 20.0 * ls_dc_mag.log10();
        let ls_nyq_db = 20.0 * ls_nyq_mag.log10();
        assert!((ls_dc_db - 6.0).abs() < 0.2, "Low shelf DC gain was {} dB, expected ~6 dB", ls_dc_db);
        assert!(ls_nyq_db.abs() < 0.2, "Low shelf Nyquist gain was {} dB, expected ~0 dB", ls_nyq_db);

        // 2. High Shelf: 0 dB at DC, +6 dB at Nyquist
        let hs = BiquadCoefficients::high_shelf(sample_rate, 4000.0, 6.0, 0.707);
        let hs_dc_mag = hs.magnitude_at(1.0, sample_rate);
        let hs_nyq_mag = hs.magnitude_at(sample_rate * 0.499, sample_rate);
        let hs_dc_db = 20.0 * hs_dc_mag.log10();
        let hs_nyq_db = 20.0 * hs_nyq_mag.log10();
        assert!(hs_dc_db.abs() < 0.2, "High shelf DC gain was {} dB, expected ~0 dB", hs_dc_db);
        assert!((hs_nyq_db - 6.0).abs() < 0.2, "High shelf Nyquist gain was {} dB, expected ~6 dB", hs_nyq_db);

        // 3. Peaking: +10 dB at 1000 Hz center frequency, ~0 dB far away
        let pk = BiquadCoefficients::peaking(sample_rate, 1000.0, 10.0, 2.0);
        let pk_center_mag = pk.magnitude_at(1000.0, sample_rate);
        let pk_far_mag = pk.magnitude_at(50.0, sample_rate);
        let pk_center_db = 20.0 * pk_center_mag.log10();
        let pk_far_db = 20.0 * pk_far_mag.log10();
        assert!((pk_center_db - 10.0).abs() < 0.1, "Peaking center gain was {} dB, expected 10 dB", pk_center_db);
        assert!(pk_far_db.abs() < 0.5, "Peaking far gain was {} dB, expected ~0 dB", pk_far_db);
    }

    #[test]
    fn eq_config_roundtrips_serialization() {
        let mut eq = EqConfig::default();
        eq.enabled = true;
        eq.bands[0].band_type = EqBandType::LowShelf;
        eq.bands[0].frequency_hz = 75.0;
        eq.bands[0].gain_db = 4.5;
        eq.bands[0].q = 0.8;
        eq.bands[7].band_type = EqBandType::HighShelf;
        eq.bands[7].frequency_hz = 14000.0;
        eq.bands[7].gain_db = -3.0;

        let json = serde_json::to_string(&eq).expect("Failed to serialize EqConfig");
        let deserialized: EqConfig = serde_json::from_str(&json).expect("Failed to deserialize EqConfig");
        assert_eq!(eq, deserialized);
    }

    #[test]
    fn legacy_eq_config_without_bands_deserializes_gracefully() {
        // Old JSON without `bands` field
        let legacy_json = r#"{"enabled":true,"frequency_hz":1200.0,"gain_db":3.5,"q":1.2}"#;
        let deserialized: EqConfig = serde_json::from_str(legacy_json).expect("Failed to deserialize legacy EqConfig");
        assert!(deserialized.enabled);
        assert_eq!(deserialized.frequency_hz, 1200.0);
        assert_eq!(deserialized.gain_db, 3.5);
        assert_eq!(deserialized.q, 1.2);
        assert_eq!(deserialized.bands.len(), NUM_EQ_BANDS);
    }
}
