use std::f32::consts::PI;

pub const MAX_TRACKS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackType {
    Audio,
    Synth,
    ToneGen,
}

impl TrackType {
    pub fn name(&self) -> &'static str {
        match self {
            TrackType::Audio => "AUDIO",
            TrackType::Synth => "SYNTH",
            TrackType::ToneGen => "TONE",
        }
    }
}

/// Channel strip DSP state per track (Volume, Pan, Mute, Solo, and Peak Meters).
#[derive(Debug, Clone, Copy)]
pub struct TrackChannelStrip {
    pub volume: f32,
    pub target_volume: f32,
    pub pan: f32, // -1.0 (Left) to +1.0 (Right)
    pub target_pan: f32,
    pub muted: bool,
    pub soloed: bool,
    pub peak_l: f32,
    pub peak_r: f32,
}

impl Default for TrackChannelStrip {
    fn default() -> Self {
        Self {
            volume: 0.8,
            target_volume: 0.8,
            pan: 0.0,
            target_pan: 0.0,
            muted: false,
            soloed: false,
            peak_l: 0.0,
            peak_r: 0.0,
        }
    }
}

impl TrackChannelStrip {
    pub fn new(volume: f32, pan: f32) -> Self {
        Self {
            volume,
            target_volume: volume,
            pan,
            target_pan: pan,
            muted: false,
            soloed: false,
            peak_l: 0.0,
            peak_r: 0.0,
        }
    }

    /// Constant-power stereo panning law (3 dB center attenuation).
    /// Prevents perceived volume increase when panning to center.
    #[inline]
    pub fn compute_pan_gains(pan: f32) -> (f32, f32) {
        let p = pan.clamp(-1.0, 1.0);
        let angle = (p + 1.0) * (PI * 0.25);
        (angle.cos(), angle.sin())
    }

    /// Process a stereo sample through the channel strip:
    /// - Smooths volume and pan toward target values
    /// - Computes constant-power panning
    /// - Scales by volume
    /// - Tracks stereo peak levels
    #[inline]
    pub fn process_sample(&mut self, in_l: f32, in_r: f32, smoothing: f32) -> (f32, f32) {
        self.volume += (self.target_volume - self.volume) * smoothing;
        self.pan += (self.target_pan - self.pan) * smoothing;

        let (pan_l, pan_r) = Self::compute_pan_gains(self.pan);
        let out_l = in_l * pan_l * self.volume;
        let out_r = in_r * pan_r * self.volume;

        let abs_l = out_l.abs();
        let abs_r = out_r.abs();
        if abs_l > self.peak_l {
            self.peak_l = abs_l;
        }
        if abs_r > self.peak_r {
            self.peak_r = abs_r;
        }

        (out_l, out_r)
    }

    #[inline]
    pub fn reset_peaks(&mut self) {
        self.peak_l = 0.0;
        self.peak_r = 0.0;
    }

    #[inline]
    pub fn decay_peaks(&mut self, factor: f32) {
        self.peak_l *= factor;
        self.peak_r *= factor;
    }
}

/// Metadata and UI configuration for a mixer track
#[derive(Debug, Clone)]
pub struct TrackMetadata {
    pub id: usize,
    pub name: String,
    pub track_type: TrackType,
    pub color_rgb: (u8, u8, u8),
}

impl TrackMetadata {
    pub fn default_tracks() -> [TrackMetadata; MAX_TRACKS] {
        [
            TrackMetadata {
                id: 0,
                name: "Drums & Loop".to_string(),
                track_type: TrackType::Audio,
                color_rgb: (240, 140, 40), // Amber
            },
            TrackMetadata {
                id: 1,
                name: "Synth Lead".to_string(),
                track_type: TrackType::Synth,
                color_rgb: (0, 210, 220), // Cyan
            },
            TrackMetadata {
                id: 2,
                name: "Synth Bass".to_string(),
                track_type: TrackType::Synth,
                color_rgb: (170, 100, 240), // Purple
            },
            TrackMetadata {
                id: 3,
                name: "Tone Gen".to_string(),
                track_type: TrackType::ToneGen,
                color_rgb: (60, 210, 110), // Green
            },
        ]
    }
}

/// Helper to determine if a track should be rendered to the master bus based on project-wide mute & solo states.
#[inline]
pub fn is_track_active(track_idx: usize, strips: &[TrackChannelStrip; MAX_TRACKS]) -> bool {
    if track_idx >= MAX_TRACKS {
        return false;
    }
    let any_soloed = strips.iter().any(|s| s.soloed);
    if any_soloed {
        strips[track_idx].soloed && !strips[track_idx].muted
    } else {
        !strips[track_idx].muted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_constant_power_panning() {
        // Hard Left (-1.0)
        let (l, r) = TrackChannelStrip::compute_pan_gains(-1.0);
        assert!((l - 1.0).abs() < 1e-4);
        assert!(r.abs() < 1e-4);

        // Center (0.0) -> equal power sqrt(2)/2 ~ 0.7071
        let (l, r) = TrackChannelStrip::compute_pan_gains(0.0);
        assert!((l - r).abs() < 1e-4);
        assert!((l - 0.707106).abs() < 1e-4);

        // Hard Right (+1.0)
        let (l, r) = TrackChannelStrip::compute_pan_gains(1.0);
        assert!(l.abs() < 1e-4);
        assert!((r - 1.0).abs() < 1e-4);
    }

    #[test]
    fn test_solo_and_mute_logic() {
        let mut strips = [TrackChannelStrip::default(); MAX_TRACKS];

        // All unmuted, no solo -> all active
        for i in 0..MAX_TRACKS {
            assert!(is_track_active(i, &strips));
        }

        // Mute Track 0
        strips[0].muted = true;
        assert!(!is_track_active(0, &strips));
        assert!(is_track_active(1, &strips));

        // Solo Track 1 -> only Track 1 active
        strips[1].soloed = true;
        assert!(!is_track_active(0, &strips));
        assert!(is_track_active(1, &strips));
        assert!(!is_track_active(2, &strips));
        assert!(!is_track_active(3, &strips));

        // Solo both Track 1 and Track 2
        strips[2].soloed = true;
        assert!(is_track_active(1, &strips));
        assert!(is_track_active(2, &strips));
        assert!(!is_track_active(3, &strips));

        // If Track 1 is muted while soloed, it should be muted
        strips[1].muted = true;
        assert!(!is_track_active(1, &strips));
        assert!(is_track_active(2, &strips));
    }

    #[test]
    fn test_process_sample_and_peak() {
        let mut strip = TrackChannelStrip::new(0.5, 0.0);
        assert_eq!(strip.peak_l, 0.0);
        assert_eq!(strip.peak_r, 0.0);

        let (out_l, out_r) = strip.process_sample(1.0, 1.0, 1.0);
        assert!(out_l > 0.0);
        assert!(out_r > 0.0);
        assert_eq!(strip.peak_l, out_l);
        assert_eq!(strip.peak_r, out_r);

        strip.decay_peaks(0.5);
        assert!((strip.peak_l - out_l * 0.5).abs() < 1e-4);
    }
}
