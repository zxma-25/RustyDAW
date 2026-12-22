use super::synth::{FilterType, InstrumentSample, SamplePlaybackMode, SvfFilterState};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const MAX_FLUX_SLICES: usize = 32;
pub const DEFAULT_FLUX_ROOT_NOTE: u8 = 48; // C3

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FluxSlice {
    pub start_frame: usize,
    pub end_frame: usize,
    #[serde(default)]
    pub reverse: bool,
    #[serde(default)]
    pub pitch_semitones: f32,
    #[serde(default = "default_slice_gain")]
    pub gain: f32,
}

fn default_slice_gain() -> f32 {
    1.0
}

impl FluxSlice {
    pub fn new(start_frame: usize, end_frame: usize) -> Self {
        Self {
            start_frame,
            end_frame: end_frame.max(start_frame),
            reverse: false,
            pitch_semitones: 0.0,
            gain: 1.0,
        }
    }

    pub fn len_frames(self) -> usize {
        self.end_frame.saturating_sub(self.start_frame)
    }
}

#[derive(Debug, Clone)]
pub struct FluxSamplerState {
    pub id: u64,
    pub sample: Option<InstrumentSample>,
    pub slices: Arc<[FluxSlice]>,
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

impl FluxSamplerState {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            sample: None,
            slices: Arc::from(Vec::new()),
            root_note: DEFAULT_FLUX_ROOT_NOTE,
            playback_mode: SamplePlaybackMode::OneShot,
            choke_mode: true,
            global_pitch_semitones: 0.0,
            fine_tune_cents: 0.0,
            tempo_sync: false,
            original_bpm: 120.0,
            reverse_global: false,
            attack_ms: 2.0,
            release_ms: 25.0,
            filter_enabled: false,
            filter_type: FilterType::LowPass,
            filter_cutoff_hz: 12_000.0,
            filter_resonance: 0.1,
            gain: 1.0,
        }
    }

    pub fn total_frames(&self) -> usize {
        self.sample
            .as_ref()
            .map(|sample| sample.samples.len() / 2)
            .unwrap_or(0)
    }

    pub fn slice_index_for_pitch(&self, pitch: u8) -> Option<usize> {
        let idx = i32::from(pitch) - i32::from(self.root_note);
        if idx >= 0 && (idx as usize) < self.slices.len() {
            Some(idx as usize)
        } else {
            None
        }
    }

    pub fn set_sample(&mut self, sample: InstrumentSample) {
        let total_frames = sample.samples.len() / 2;
        self.sample = Some(sample);
        if total_frames > 0 {
            self.slices = Arc::from(slice_by_grid(total_frames, 8.min(total_frames)));
        } else {
            self.slices = Arc::from(Vec::new());
        }
    }
}

/// Divide `0..total_frames` evenly into `slice_count` contiguous slices.
pub fn slice_by_grid(total_frames: usize, slice_count: usize) -> Vec<FluxSlice> {
    if total_frames == 0 {
        return Vec::new();
    }
    let count = slice_count.clamp(1, MAX_FLUX_SLICES).min(total_frames);
    let mut slices = Vec::with_capacity(count);
    for i in 0..count {
        let start = (i * total_frames) / count;
        let end = ((i + 1) * total_frames) / count;
        if end > start {
            slices.push(FluxSlice::new(start, end));
        }
    }
    slices
}

/// Detect transient peaks in stereo interleaved `samples` and create contiguous slices.
/// `sensitivity` in `0.0..=1.0` controls how eagerly transients are detected (higher = more slices).
pub fn slice_by_transients(
    samples: &[f32],
    sample_rate: u32,
    sensitivity: f32,
    max_slices: usize,
) -> Vec<FluxSlice> {
    let total_frames = samples.len() / 2;
    if total_frames == 0 {
        return Vec::new();
    }
    let max_slices = max_slices.clamp(1, MAX_FLUX_SLICES);
    let sr = sample_rate.max(1) as usize;
    let hop_frames = (sr / 100).max(64); // ~10ms hop
    let min_gap_frames = (sr / 16).max(hop_frames * 2); // ~62ms minimum slice length

    if total_frames <= min_gap_frames * 2 {
        return vec![FluxSlice::new(0, total_frames)];
    }

    let mut energies = Vec::with_capacity(total_frames / hop_frames + 1);
    let mut frame = 0;
    while frame < total_frames {
        let end = (frame + hop_frames).min(total_frames);
        let mut sum_sq = 0.0f32;
        for f in frame..end {
            let l = samples[f * 2];
            let r = samples[f * 2 + 1];
            let mono = (l + r) * 0.5;
            sum_sq += mono * mono;
        }
        let rms = (sum_sq / (end - frame).max(1) as f32).sqrt();
        energies.push((frame, rms));
        frame = end;
    }

    if energies.len() < 3 {
        return vec![FluxSlice::new(0, total_frames)];
    }

    let avg_energy =
        energies.iter().map(|(_, e)| *e).sum::<f32>() / energies.len().max(1) as f32;
    let sens = sensitivity.clamp(0.0, 1.0);
    // Higher sensitivity lowers the multiplier threshold.
    let ratio_threshold = 2.6 - sens * 1.45; // 2.6 (low sens) down to 1.15 (high sens)
    let min_floor = avg_energy * (0.45 - sens * 0.35).max(0.03);

    let mut markers = vec![0usize];
    let mut last_marker = 0usize;

    for i in 1..energies.len() {
        let (pos, curr) = energies[i];
        let prev = energies[i - 1].1;
        if pos.saturating_sub(last_marker) < min_gap_frames {
            continue;
        }
        if total_frames.saturating_sub(pos) < min_gap_frames {
            continue;
        }
        if curr > min_floor && curr > prev * ratio_threshold {
            markers.push(pos);
            last_marker = pos;
            if markers.len() >= max_slices {
                break;
            }
        }
    }

    build_slices_from_markers(&markers, total_frames)
}

/// Insert a slice boundary at `frame`, splitting the containing slice.
pub fn add_slice_at_frame(
    slices: &[FluxSlice],
    frame: usize,
    total_frames: usize,
) -> Vec<FluxSlice> {
    if total_frames < 2 {
        return slices.to_vec();
    }
    let frame = frame.clamp(1, total_frames - 1);
    if slices.is_empty() {
        return vec![
            FluxSlice::new(0, frame),
            FluxSlice::new(frame, total_frames),
        ];
    }
    if slices.len() >= MAX_FLUX_SLICES {
        return slices.to_vec();
    }
    let mut out = Vec::with_capacity(slices.len() + 1);
    let mut inserted = false;
    for &slice in slices {
        if !inserted && frame > slice.start_frame && frame < slice.end_frame {
            let mut left = slice;
            left.end_frame = frame;
            let mut right = slice;
            right.start_frame = frame;
            out.push(left);
            out.push(right);
            inserted = true;
        } else {
            out.push(slice);
        }
    }
    if !inserted && !out.iter().any(|s| s.start_frame == frame) {
        out.push(FluxSlice::new(frame, total_frames));
        out.sort_by_key(|s| s.start_frame);
    }
    out
}

/// Remove slice at `index`, merging its span into an adjacent slice when possible.
pub fn remove_slice(slices: &[FluxSlice], index: usize, total_frames: usize) -> Vec<FluxSlice> {
    if slices.len() <= 1 || index >= slices.len() {
        return if total_frames > 0 {
            vec![FluxSlice::new(0, total_frames)]
        } else {
            Vec::new()
        };
    }
    let mut out = slices.to_vec();
    let removed = out.remove(index);
    if index > 0 {
        out[index - 1].end_frame = out[index - 1].end_frame.max(removed.end_frame);
    } else if let Some(first) = out.first_mut() {
        first.start_frame = first.start_frame.min(removed.start_frame);
    }
    out
}

pub fn clear_slices(total_frames: usize) -> Vec<FluxSlice> {
    if total_frames > 0 {
        vec![FluxSlice::new(0, total_frames)]
    } else {
        Vec::new()
    }
}

fn build_slices_from_markers(markers: &[usize], total_frames: usize) -> Vec<FluxSlice> {
    let mut sorted = markers.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.first().copied() != Some(0) {
        sorted.insert(0, 0);
    }
    let mut slices = Vec::with_capacity(sorted.len());
    for (idx, &start) in sorted.iter().enumerate() {
        let end = sorted.get(idx + 1).copied().unwrap_or(total_frames);
        if end > start {
            slices.push(FluxSlice::new(start, end));
        }
    }
    slices
}

pub fn midi_note_name(note: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let name = NAMES[(note % 12) as usize];
    let octave = (note as i32 / 12) - 1;
    format!("{name}{octave}")
}

/// Detect transient peaks in stereo interleaved `samples` within `start_frame..end_frame`
/// and create contiguous slices covering that region.
pub fn slice_by_transients_in_region(
    samples: &[f32],
    sample_rate: u32,
    start_frame: usize,
    end_frame: usize,
    sensitivity: f32,
    max_slices: usize,
) -> Vec<FluxSlice> {
    let total_frames = samples.len() / 2;
    if total_frames == 0 {
        return Vec::new();
    }
    let start_frame = start_frame.min(total_frames.saturating_sub(1));
    let end_frame = end_frame.clamp(start_frame + 1, total_frames);
    let region_samples = &samples[start_frame * 2..end_frame * 2];
    let mut slices = slice_by_transients(region_samples, sample_rate, sensitivity, max_slices);
    for slice in &mut slices {
        slice.start_frame += start_frame;
        slice.end_frame += start_frame;
    }
    slices
}

/// Shift slice at `index` by `delta_frames`, preserving its duration and clamping to `0..total_frames`.
pub fn move_slice(
    slices: &[FluxSlice],
    index: usize,
    delta_frames: isize,
    total_frames: usize,
) -> Vec<FluxSlice> {
    if total_frames == 0 || index >= slices.len() {
        return slices.to_vec();
    }
    let mut out = slices.to_vec();
    let slice = &mut out[index];
    let len = slice.len_frames().min(total_frames);
    let max_start = total_frames.saturating_sub(len);
    let new_start = (slice.start_frame as isize + delta_frames)
        .clamp(0, max_start as isize) as usize;
    slice.start_frame = new_start;
    slice.end_frame = new_start + len;
    out
}

/// Lock-free, `Copy` per-voice playback state for Flux, shared between
/// real-time MIDI playback (`SynthVoice`) and direct pad auditioning (`AudioProcessor`).
#[derive(Clone, Copy, Default)]
pub(crate) struct FluxVoiceState {
    pub flux_index: Option<usize>,
    pub slice_index: usize,
    pub start_frame: usize,
    pub end_frame: usize,
    pub position: f64,
    pub reverse: bool,
    pub playback_rate_base: f64,
    pub slice_gain: f32,
    pub elapsed_seconds: f64,
    pub released: bool,
    pub release_elapsed_seconds: f64,
    pub release_start_amp: f32,
    pub last_amp: f32,
    pub finished: bool,
}

impl FluxVoiceState {
    pub fn start(
        &mut self,
        flux_id: Option<u64>,
        pitch: u8,
        explicit_slice_idx: Option<usize>,
        engine_sample_rate: f32,
        flux_samplers: &[FluxSamplerState],
    ) -> bool {
        *self = Self::default();
        let Some(flux_id) = flux_id else {
            self.finished = true;
            return false;
        };
        let Some(flux_index) = flux_samplers.iter().position(|f| f.id == flux_id) else {
            self.finished = true;
            return false;
        };
        let flux = &flux_samplers[flux_index];
        let Some(sample) = &flux.sample else {
            self.finished = true;
            return false;
        };
        let total_frames = sample.samples.len() / 2;
        if total_frames == 0 || sample.sample_rate == 0 {
            self.finished = true;
            return false;
        }
        let Some(slice_idx) = explicit_slice_idx.or_else(|| flux.slice_index_for_pitch(pitch))
        else {
            self.finished = true;
            return false;
        };
        let Some(slice) = flux.slices.get(slice_idx) else {
            self.finished = true;
            return false;
        };
        let start_frame = slice.start_frame.min(total_frames - 1);
        let end_frame = slice.end_frame.clamp(start_frame + 1, total_frames);
        let reverse = flux.reverse_global ^ slice.reverse;
        let total_semitones = f64::from(flux.global_pitch_semitones)
            + f64::from(slice.pitch_semitones)
            + f64::from(flux.fine_tune_cents) / 100.0;
        let pitch_mult = 2.0_f64.powf(total_semitones / 12.0);
        let playback_rate_base =
            (f64::from(sample.sample_rate) / f64::from(engine_sample_rate.max(1.0))) * pitch_mult;

        self.flux_index = Some(flux_index);
        self.slice_index = slice_idx;
        self.start_frame = start_frame;
        self.end_frame = end_frame;
        self.position = if reverse {
            (end_frame - 1) as f64
        } else {
            start_frame as f64
        };
        self.reverse = reverse;
        self.playback_rate_base = playback_rate_base;
        self.slice_gain = slice.gain.clamp(0.0, 2.0);
        self.last_amp = 0.0;
        self.finished = false;
        true
    }

    #[inline]
    pub fn trigger_release(&mut self) {
        if !self.released {
            self.released = true;
            self.release_elapsed_seconds = 0.0;
            self.release_start_amp = self.last_amp.max(0.0001);
        }
    }

    #[inline]
    pub fn render_frame(
        &mut self,
        flux_samplers: &[FluxSamplerState],
        filter_state: &mut SvfFilterState,
        bpm: f64,
        engine_sample_rate: f32,
        velocity_gain: f32,
    ) -> (f32, f32) {
        if self.finished {
            return (0.0, 0.0);
        }
        let Some(flux) = self.flux_index.and_then(|idx| flux_samplers.get(idx)) else {
            self.finished = true;
            return (0.0, 0.0);
        };
        let Some(sample) = &flux.sample else {
            self.finished = true;
            return (0.0, 0.0);
        };
        let total_frames = sample.samples.len() / 2;
        if total_frames == 0 || self.end_frame > total_frames || self.start_frame >= self.end_frame
        {
            self.finished = true;
            return (0.0, 0.0);
        }

        if (!self.reverse && self.position >= self.end_frame as f64)
            || (self.reverse && self.position < self.start_frame as f64)
        {
            self.finished = true;
            return (0.0, 0.0);
        }

        let source_frame = (self.position.floor() as isize)
            .clamp(self.start_frame as isize, (self.end_frame - 1) as isize)
            as usize;
        let next_frame = if self.reverse {
            source_frame.saturating_sub(1).max(self.start_frame)
        } else {
            (source_frame + 1).min(self.end_frame - 1)
        };
        let fraction = if self.reverse {
            (source_frame as f64 - self.position).clamp(0.0, 1.0) as f32
        } else {
            (self.position - source_frame as f64).clamp(0.0, 1.0) as f32
        };

        let left_idx = source_frame * 2;
        let next_idx = next_frame * 2;
        let mut sig_l =
            sample.samples[left_idx] + (sample.samples[next_idx] - sample.samples[left_idx]) * fraction;
        let mut sig_r = sample.samples[left_idx + 1]
            + (sample.samples[next_idx + 1] - sample.samples[left_idx + 1]) * fraction;

        if flux.filter_enabled {
            let (flt_l, flt_r) = filter_state.process(
                sig_l,
                sig_r,
                flux.filter_cutoff_hz,
                flux.filter_resonance,
                flux.filter_type,
                engine_sample_rate.max(1000.0),
            );
            sig_l = flt_l;
            sig_r = flt_r;
        }

        let dt = 1.0 / f64::from(engine_sample_rate.max(1.0));
        let attack_sec = f64::from(flux.attack_ms.max(0.5)) / 1000.0;
        let attack_env = (self.elapsed_seconds / attack_sec).clamp(0.0, 1.0) as f32;

        // Micro-fade at the slice boundary to prevent clicks at non-zero crossings.
        let fade_frames = (engine_sample_rate * 0.002).max(8.0) as f64;
        let dist_to_end = if self.reverse {
            (self.position - self.start_frame as f64).max(0.0)
        } else {
            (self.end_frame as f64 - self.position).max(0.0)
        };
        let end_fade = (dist_to_end / fade_frames).clamp(0.0, 1.0) as f32;

        let env = if self.released {
            let release_sec = f64::from(flux.release_ms.max(2.0)) / 1000.0;
            let rel_progress = (self.release_elapsed_seconds / release_sec).clamp(0.0, 1.0) as f32;
            self.release_elapsed_seconds += dt;
            if rel_progress >= 1.0 {
                self.finished = true;
                return (0.0, 0.0);
            }
            self.release_start_amp * (1.0 - rel_progress) * end_fade
        } else {
            attack_env * end_fade
        };

        self.last_amp = env;
        self.elapsed_seconds += dt;

        let tempo_mult = if flux.tempo_sync && flux.original_bpm > 0.0 {
            (bpm / flux.original_bpm).clamp(0.25, 4.0)
        } else {
            1.0
        };
        let step = self.playback_rate_base * tempo_mult;
        if self.reverse {
            self.position -= step;
        } else {
            self.position += step;
        }

        let gain = velocity_gain * self.slice_gain * flux.gain.clamp(0.0, 2.0) * env;
        (sig_l * gain, sig_r * gain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_slicing_covers_entire_sample_contiguously() {
        let slices = slice_by_grid(1000, 8);
        assert_eq!(slices.len(), 8);
        assert_eq!(slices.first().unwrap().start_frame, 0);
        assert_eq!(slices.last().unwrap().end_frame, 1000);
        for pair in slices.windows(2) {
            assert_eq!(pair[0].end_frame, pair[1].start_frame);
        }
    }

    #[test]
    fn transient_slicing_detects_percussive_hits() {
        let sr = 44_100u32;
        let total_frames = sr as usize * 2; // 2 seconds
        let mut samples = vec![0.0f32; total_frames * 2];
        // Place loud hits at 0.0s, 0.5s, 1.0s, 1.5s
        for &hit_sec in &[0.0, 0.5, 1.0, 1.5] {
            let start = (hit_sec * sr as f64) as usize;
            for f in start..(start + 1500).min(total_frames) {
                samples[f * 2] = 0.9;
                samples[f * 2 + 1] = 0.9;
            }
        }
        let slices = slice_by_transients(&samples, sr, 0.6, 16);
        assert!(slices.len() >= 4, "expected at least 4 slices, got {}", slices.len());
        assert_eq!(slices.first().unwrap().start_frame, 0);
        assert_eq!(slices.last().unwrap().end_frame, total_frames);
    }

    #[test]
    fn manual_add_and_remove_slice_keeps_contiguous_ranges() {
        let slices = slice_by_grid(1000, 2);
        let added = add_slice_at_frame(&slices, 250, 1000);
        assert_eq!(added.len(), 3);
        assert_eq!(added[0].start_frame, 0);
        assert_eq!(added[0].end_frame, 250);
        assert_eq!(added[1].start_frame, 250);
        assert_eq!(added[1].end_frame, 500);

        let removed = remove_slice(&added, 1, 1000);
        assert_eq!(removed.len(), 2);
        assert_eq!(removed[0].start_frame, 0);
        assert_eq!(removed[0].end_frame, 500);
    }

    #[test]
    fn flux_voice_renders_forward_and_reverse_chops() {
        let sr = 44_100u32;
        let frames = 2000usize;
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (i as f32) / frames as f32;
            samples.push(v);
            samples.push(-v);
        }
        let mut state = FluxSamplerState::new(7);
        state.attack_ms = 0.5;
        state.set_sample(InstrumentSample {
            id: 1,
            name: "Ramp".into(),
            sample_rate: sr,
            samples: Arc::from(samples),
        });
        state.slices = Arc::from(vec![
            FluxSlice::new(0, 1000),
            FluxSlice {
                start_frame: 1000,
                end_frame: 2000,
                reverse: true,
                pitch_semitones: 0.0,
                gain: 1.0,
            },
        ]);

        let states = [state];
        let mut filter = SvfFilterState::default();
        let mut voice = FluxVoiceState::default();
        assert!(voice.start(Some(7), DEFAULT_FLUX_ROOT_NOTE + 1, None, sr as f32, &states));
        // Skip attack frames and check reverse direction (samples decrease)
        for _ in 0..50 {
            voice.render_frame(&states, &mut filter, 120.0, sr as f32, 1.0);
        }
        let (l1, _) = voice.render_frame(&states, &mut filter, 120.0, sr as f32, 1.0);
        for _ in 0..100 {
            voice.render_frame(&states, &mut filter, 120.0, sr as f32, 1.0);
        }
        let (l2, _) = voice.render_frame(&states, &mut filter, 120.0, sr as f32, 1.0);
        assert!(l1 > l2, "expected reverse slice to decrease: l1={l1}, l2={l2}");
    }
}
