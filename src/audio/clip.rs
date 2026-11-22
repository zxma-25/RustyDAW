use std::path::Path;
use std::sync::Arc;

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct AudioClip {
    pub name: String,
    pub sample_rate: u32,
    pub channels: usize,
    pub frames: usize,
    /// Interleaved stereo samples normalized to [-1.0, 1.0]
    pub samples: Arc<[f32]>,
    /// Pre-computed downsampled peak overview (min, max) per block of samples for 60fps rendering
    pub peaks: Vec<(f32, f32)>,
    pub samples_per_peak: usize,
}

impl AudioClip {
    pub const PEAK_CHUNK_SIZE: usize = 256;

    pub fn from_stereo_samples(
        name: impl Into<String>,
        sample_rate: u32,
        samples: Vec<f32>,
    ) -> Result<Self, String> {
        if sample_rate == 0 || samples.len() % 2 != 0 {
            return Err(
                "Invalid audio asset: expected a sample rate and interleaved stereo data.".into(),
            );
        }
        let frames = samples.len() / 2;
        let peaks = Self::compute_peaks(&samples, Self::PEAK_CHUNK_SIZE);
        Ok(Self {
            name: name.into(),
            sample_rate,
            channels: 2,
            frames,
            samples: samples.into(),
            peaks,
            samples_per_peak: Self::PEAK_CHUNK_SIZE,
        })
    }

    /// Read and decode a WAV file into normalized interleaved stereo f32 samples.
    pub fn from_wav_file<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        let path = path.as_ref();
        let mut reader =
            hound::WavReader::open(path).map_err(|e| format!("Failed to open WAV file: {e}"))?;

        let spec = reader.spec();
        let sample_rate = spec.sample_rate;
        let channels = spec.channels as usize;
        let bits = spec.bits_per_sample;

        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Audio Clip")
            .to_string();

        let raw_samples: Vec<f32> = match spec.sample_format {
            hound::SampleFormat::Float => {
                reader.samples::<f32>().map(|s| s.unwrap_or(0.0)).collect()
            }
            hound::SampleFormat::Int => {
                let max_val = match bits {
                    8 => i8::MAX as f32,
                    16 => i16::MAX as f32,
                    24 => 8_388_607.0, // 2^23 - 1
                    32 => i32::MAX as f32,
                    _ => i16::MAX as f32,
                };
                reader
                    .samples::<i32>()
                    .map(|s| {
                        let sample = s.unwrap_or(0);
                        (sample as f32 / max_val).clamp(-1.0, 1.0)
                    })
                    .collect()
            }
        };

        // Convert to stereo interleaved
        let stereo_samples: Vec<f32> = if channels == 1 {
            // Mono -> Duplicate to Stereo
            let mut out = Vec::with_capacity(raw_samples.len() * 2);
            for s in raw_samples {
                out.push(s);
                out.push(s);
            }
            out
        } else if channels == 2 {
            raw_samples
        } else {
            // >2 channels: take first two
            let mut out = Vec::with_capacity((raw_samples.len() / channels) * 2);
            for frame in raw_samples.chunks_exact(channels) {
                out.push(frame[0]);
                out.push(frame[1]);
            }
            out
        };

        let frames = stereo_samples.len() / 2;
        let peaks = Self::compute_peaks(&stereo_samples, Self::PEAK_CHUNK_SIZE);

        Ok(Self {
            name,
            sample_rate,
            channels: 2,
            frames,
            samples: stereo_samples.into(),
            peaks,
            samples_per_peak: Self::PEAK_CHUNK_SIZE,
        })
    }

    /// Generate an internal demo musical rhythmic loop (synth chords + bass pulses).
    /// Allows immediate testing even without external WAV files.
    pub fn generate_demo_loop(sample_rate: u32) -> Self {
        let bpm = 120.0;
        let beats_per_bar = 4.0;
        let num_bars = 2.0;
        let total_beats = beats_per_bar * num_bars;
        let seconds = (total_beats / bpm) * 60.0;
        let frames = (seconds * sample_rate as f32) as usize;

        let mut samples = Vec::with_capacity(frames * 2);

        // Chords: Am (A3, C4, E4) -> F (F3, A3, C4)
        let chords = [
            [220.0, 261.63, 329.63], // Am
            [174.61, 220.0, 261.63], // F
        ];

        let beat_duration_frames = ((60.0 / bpm) * sample_rate as f32) as usize;

        for f in 0..frames {
            let t = f as f32 / sample_rate as f32;
            let current_bar = (f / (beat_duration_frames * 4)) % 2;
            let current_chord = chords[current_bar];

            // Synth chord (sawtooth blend)
            let mut chord_sample = 0.0f32;
            for freq in current_chord {
                let phase = (t * freq).fract();
                chord_sample += (phase * 2.0 - 1.0) * 0.12;
            }

            // Low-pass filter approximation / envelope decay per beat
            let beat_progress = (f % beat_duration_frames) as f32 / beat_duration_frames as f32;
            let env = (-4.0 * beat_progress).exp(); // Fast exponential decay

            // Bass pulse
            let bass_freq = current_chord[0] * 0.5;
            let bass_phase = (t * bass_freq).fract();
            let bass_sample = (bass_phase * 2.0 * std::f32::consts::PI).sin() * env * 0.35;

            // Simple kick on every beat
            let kick_env = (-12.0 * beat_progress).exp();
            let kick_pitch = 120.0 * kick_env + 40.0;
            let kick = (t * kick_pitch * 2.0 * std::f32::consts::PI).sin() * kick_env * 0.45;

            let mixed = (chord_sample * 0.4 + bass_sample + kick).clamp(-1.0, 1.0);

            // Stereo with subtle panning
            samples.push(mixed);
            samples.push(mixed);
        }

        let peaks = Self::compute_peaks(&samples, Self::PEAK_CHUNK_SIZE);

        Self {
            name: "Demo Synth Loop (120 BPM)".to_string(),
            sample_rate,
            channels: 2,
            frames,
            samples: samples.into(),
            peaks,
            samples_per_peak: Self::PEAK_CHUNK_SIZE,
        }
    }

    /// Compute downsampled (min, max) peak pairs for rapid overview drawing.
    fn compute_peaks(samples: &[f32], chunk_frames: usize) -> Vec<(f32, f32)> {
        // Since samples are interleaved stereo, each frame has 2 entries
        let chunk_size = chunk_frames * 2;
        let mut peaks = Vec::with_capacity(samples.len() / chunk_size + 1);

        for chunk in samples.chunks(chunk_size) {
            let mut min = 0.0f32;
            let mut max = 0.0f32;
            for &s in chunk {
                if s < min {
                    min = s;
                }
                if s > max {
                    max = s;
                }
            }
            peaks.push((min, max));
        }

        peaks
    }

    pub fn duration_seconds(&self) -> f32 {
        self.frames as f32 / self.sample_rate as f32
    }
}
