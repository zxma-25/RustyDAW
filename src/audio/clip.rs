use std::path::Path;
use std::sync::Arc;
use symphonia::core::{
    audio::SampleBuffer, codecs::DecoderOptions, errors::Error, formats::FormatOptions,
    io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
};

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

    pub fn from_audio_file<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        let path = path.as_ref();
        match path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("wav" | "wave") => Self::from_wav_file(path),
            Some("mp3") => Self::from_mp3_file(path),
            _ => Err("Unsupported audio format; choose a WAV or MP3 file.".into()),
        }
    }

    fn from_mp3_file<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        let path = path.as_ref();
        let file = std::fs::File::open(path)
            .map_err(|error| format!("Failed to open MP3 file: {error}"))?;
        let mut hint = Hint::new();
        hint.with_extension("mp3");
        let source = MediaSourceStream::new(Box::new(file), Default::default());
        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                source,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|error| format!("Failed to read MP3 format: {error}"))?;
        let mut format = probed.format;
        let track = format
            .default_track()
            .ok_or_else(|| "MP3 file contains no audio track.".to_string())?;
        let track_id = track.id;
        let codec_params = track.codec_params.clone();
        let mut decoder = symphonia::default::get_codecs()
            .make(&codec_params, &DecoderOptions::default())
            .map_err(|error| format!("Failed to initialize MP3 decoder: {error}"))?;

        let mut decoded_samples = Vec::new();
        let mut channels = 0;
        let mut sample_rate = codec_params.sample_rate.unwrap_or(0);
        loop {
            let packet = match format.next_packet() {
                Ok(packet) => packet,
                Err(Error::IoError(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                    break;
                }
                Err(Error::ResetRequired) => {
                    return Err("MP3 container requires an unsupported decoder reset.".into());
                }
                Err(error) => return Err(format!("Failed while reading MP3 audio: {error}")),
            };
            if packet.track_id() != track_id {
                continue;
            }
            match decoder.decode(&packet) {
                Ok(decoded) => {
                    let spec = *decoded.spec();
                    if channels != 0 && channels != spec.channels.count() {
                        return Err("MP3 channel layout changes during decoding.".into());
                    }
                    channels = spec.channels.count();
                    sample_rate = spec.rate;
                    let mut buffer = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                    buffer.copy_interleaved_ref(decoded);
                    decoded_samples.extend_from_slice(buffer.samples());
                }
                Err(Error::DecodeError(_)) => continue,
                Err(Error::ResetRequired) => decoder.reset(),
                Err(error) => return Err(format!("Failed to decode MP3 audio: {error}")),
            }
        }

        if sample_rate == 0 || channels == 0 {
            return Err("MP3 file did not contain decodable audio samples.".into());
        }
        let frame_count = decoded_samples.len() / channels;
        let mut stereo_samples = Vec::with_capacity(frame_count.saturating_mul(2));
        for frame in decoded_samples.chunks_exact(channels) {
            if channels == 1 {
                stereo_samples.extend_from_slice(&[frame[0], frame[0]]);
            } else {
                stereo_samples.extend_from_slice(&[frame[0], frame[1]]);
            }
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Audio Clip")
            .to_string();
        Self::from_stereo_samples(name, sample_rate, stereo_samples)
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

    pub fn slice_frames(&self, start_frame: usize, end_frame: usize) -> Result<Self, String> {
        if start_frame >= end_frame || end_frame > self.frames {
            return Err(format!(
                "Audio slice must be a non-empty frame range within 0..{}.",
                self.frames
            ));
        }
        let start_sample = start_frame
            .checked_mul(2)
            .ok_or_else(|| "Audio slice start is out of range.".to_string())?;
        let end_sample = end_frame
            .checked_mul(2)
            .ok_or_else(|| "Audio slice end is out of range.".to_string())?;
        if end_sample > self.samples.len() {
            return Err("Audio sample data does not match its frame count.".into());
        }
        Self::from_stereo_samples(
            self.name.clone(),
            self.sample_rate,
            self.samples[start_sample..end_sample].to_vec(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_file_dispatch_rejects_unsupported_extensions() {
        let error = AudioClip::from_audio_file("not-audio.flac").unwrap_err();
        assert!(error.contains("WAV or MP3"));
    }

    #[test]
    fn audio_file_dispatch_recognizes_mp3_extensions_case_insensitively() {
        let error = AudioClip::from_audio_file("missing.MP3").unwrap_err();
        assert!(error.starts_with("Failed to open MP3 file:"));
    }

    #[test]
    fn audio_clip_slices_preserve_stereo_frames_and_recompute_peaks() {
        let clip = AudioClip::from_stereo_samples(
            "Test",
            44_100,
            vec![0.1, -0.1, 0.2, -0.2, 0.3, -0.3, 0.4, -0.4],
        )
        .unwrap();

        let slice = clip.slice_frames(1, 3).unwrap();

        assert_eq!(slice.frames, 2);
        assert_eq!(&*slice.samples, &[0.2, -0.2, 0.3, -0.3]);
        assert_eq!(slice.peaks.len(), 1);
    }

    #[test]
    fn audio_clip_slicing_rejects_empty_or_out_of_bounds_ranges() {
        let clip = AudioClip::from_stereo_samples("Test", 44_100, vec![0.1, -0.1]).unwrap();

        assert!(clip.slice_frames(0, 0).is_err());
        assert!(clip.slice_frames(0, 2).is_err());
        assert!(clip.slice_frames(1, 0).is_err());
    }
}
