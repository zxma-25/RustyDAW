use super::messages::Waveform;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct DawSettings {
    pub waveform: Waveform,
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    pub cutoff: f32,
    pub volume: f32,
    pub bpm: f64,
    pub track_volumes: [f32; 4],
    pub track_pans: [f32; 4],
}

impl Default for DawSettings {
    fn default() -> Self {
        Self {
            waveform: Waveform::Saw,
            attack: 0.01,
            decay: 0.15,
            sustain: 0.6,
            release: 0.25,
            cutoff: 4500.0,
            volume: 0.5,
            bpm: 120.0,
            track_volumes: [0.85, 0.80, 0.85, 0.50],
            track_pans: [0.0, -0.15, 0.15, 0.0],
        }
    }
}

impl DawSettings {
    pub const DEFAULT_FILENAME: &'static str = "settings.toml";

    pub fn load_from_file<P: AsRef<Path>>(path: P) -> Self {
        let mut settings = Self::default();
        let path = path.as_ref();
        if !path.exists() {
            return settings;
        }

        if let Ok(content) = fs::read_to_string(path) {
            for line in content.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                if let Some((k, v)) = trimmed.split_once('=') {
                    let key = k.trim().to_lowercase();
                    let val = v.trim().trim_matches('"');
                    match key.as_str() {
                        "waveform" => {
                            settings.waveform = match val.to_lowercase().as_str() {
                                "sine" => Waveform::Sine,
                                "saw" | "sawtooth" => Waveform::Saw,
                                "square" => Waveform::Square,
                                "triangle" => Waveform::Triangle,
                                "noise" | "white noise" => Waveform::Noise,
                                _ => Waveform::Saw,
                            };
                        }
                        "attack" => {
                            if let Ok(num) = val.parse::<f32>() {
                                settings.attack = num.clamp(0.001, 5.0);
                            }
                        }
                        "decay" => {
                            if let Ok(num) = val.parse::<f32>() {
                                settings.decay = num.clamp(0.001, 5.0);
                            }
                        }
                        "sustain" => {
                            if let Ok(num) = val.parse::<f32>() {
                                settings.sustain = num.clamp(0.0, 1.0);
                            }
                        }
                        "release" => {
                            if let Ok(num) = val.parse::<f32>() {
                                settings.release = num.clamp(0.001, 5.0);
                            }
                        }
                        "cutoff" => {
                            if let Ok(num) = val.parse::<f32>() {
                                settings.cutoff = num.clamp(100.0, 20_000.0);
                            }
                        }
                        "volume" => {
                            if let Ok(num) = val.parse::<f32>() {
                                settings.volume = num.clamp(0.0, 1.0);
                            }
                        }
                        "bpm" => {
                            if let Ok(num) = val.parse::<f64>() {
                                settings.bpm = num.clamp(30.0, 300.0);
                            }
                        }
                        "track_vol_0" => {
                            if let Ok(num) = val.parse::<f32>() {
                                settings.track_volumes[0] = num.clamp(0.0, 1.5);
                            }
                        }
                        "track_vol_1" => {
                            if let Ok(num) = val.parse::<f32>() {
                                settings.track_volumes[1] = num.clamp(0.0, 1.5);
                            }
                        }
                        "track_vol_2" => {
                            if let Ok(num) = val.parse::<f32>() {
                                settings.track_volumes[2] = num.clamp(0.0, 1.5);
                            }
                        }
                        "track_vol_3" => {
                            if let Ok(num) = val.parse::<f32>() {
                                settings.track_volumes[3] = num.clamp(0.0, 1.5);
                            }
                        }
                        "track_pan_0" => {
                            if let Ok(num) = val.parse::<f32>() {
                                settings.track_pans[0] = num.clamp(-1.0, 1.0);
                            }
                        }
                        "track_pan_1" => {
                            if let Ok(num) = val.parse::<f32>() {
                                settings.track_pans[1] = num.clamp(-1.0, 1.0);
                            }
                        }
                        "track_pan_2" => {
                            if let Ok(num) = val.parse::<f32>() {
                                settings.track_pans[2] = num.clamp(-1.0, 1.0);
                            }
                        }
                        "track_pan_3" => {
                            if let Ok(num) = val.parse::<f32>() {
                                settings.track_pans[3] = num.clamp(-1.0, 1.0);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        settings
    }

    pub fn save_to_file<P: AsRef<Path>>(&self, path: P) -> Result<(), String> {
        let content = format!(
            "# Oxide DAW persistent configuration\n\
             waveform = \"{}\"\n\
             attack = {:.4}\n\
             decay = {:.4}\n\
             sustain = {:.4}\n\
             release = {:.4}\n\
             cutoff = {:.1}\n\
             volume = {:.3}\n\
             bpm = {:.1}\n\
             track_vol_0 = {:.3}\n\
             track_vol_1 = {:.3}\n\
             track_vol_2 = {:.3}\n\
             track_vol_3 = {:.3}\n\
             track_pan_0 = {:.3}\n\
             track_pan_1 = {:.3}\n\
             track_pan_2 = {:.3}\n\
             track_pan_3 = {:.3}\n",
            self.waveform.name(),
            self.attack,
            self.decay,
            self.sustain,
            self.release,
            self.cutoff,
            self.volume,
            self.bpm,
            self.track_volumes[0],
            self.track_volumes[1],
            self.track_volumes[2],
            self.track_volumes[3],
            self.track_pans[0],
            self.track_pans[1],
            self.track_pans[2],
            self.track_pans[3],
        );
        fs::write(path, content).map_err(|e| format!("Failed to write settings: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_settings_default_and_roundtrip() {
        let original = DawSettings {
            waveform: Waveform::Square,
            attack: 0.045,
            decay: 0.22,
            sustain: 0.45,
            release: 0.85,
            cutoff: 3200.0,
            volume: 0.75,
            bpm: 135.0,
            track_volumes: [0.9, 0.7, 0.85, 0.4],
            track_pans: [-0.25, 0.5, 0.0, -0.75],
        };

        let temp_dir = std::env::temp_dir();
        let path = temp_dir.join("oxide_test_settings_phase7.toml");

        original.save_to_file(&path).expect("Failed to save settings");
        let loaded = DawSettings::load_from_file(&path);

        assert_eq!(loaded.waveform, Waveform::Square);
        assert!((loaded.attack - 0.045).abs() < 1e-3);
        assert!((loaded.decay - 0.22).abs() < 1e-3);
        assert!((loaded.sustain - 0.45).abs() < 1e-3);
        assert!((loaded.release - 0.85).abs() < 1e-3);
        assert!((loaded.cutoff - 3200.0).abs() < 1.0);
        assert!((loaded.volume - 0.75).abs() < 1e-3);
        assert!((loaded.bpm - 135.0).abs() < 0.1);
        assert!((loaded.track_volumes[0] - 0.9).abs() < 1e-3);
        assert!((loaded.track_volumes[1] - 0.7).abs() < 1e-3);
        assert!((loaded.track_pans[0] - (-0.25)).abs() < 1e-3);
        assert!((loaded.track_pans[1] - 0.5).abs() < 1e-3);

        let _ = fs::remove_file(path);
    }
}
