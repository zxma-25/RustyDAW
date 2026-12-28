use super::clock::TimeDisplayFormat;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct DawSettings {
    pub volume: f32,
    pub bpm: f64,
    pub track_volumes: [f32; 4],
    pub track_pans: [f32; 4],
    pub vst_custom_paths: Vec<PathBuf>,
    pub drumkit_custom_paths: Vec<PathBuf>,
    pub audio_input_device: Option<String>,
    pub audio_output_device: Option<String>,
    pub time_display_format: TimeDisplayFormat,
    pub record_countdown_beats: u32,
}

impl Default for DawSettings {
    fn default() -> Self {
        Self {
            volume: 0.5,
            bpm: 120.0,
            track_volumes: [0.85, 0.80, 0.85, 0.50],
            track_pans: [0.0, -0.15, 0.15, 0.0],
            vst_custom_paths: Vec::new(),
            drumkit_custom_paths: Vec::new(),
            audio_input_device: None,
            audio_output_device: None,
            time_display_format: TimeDisplayFormat::default(),
            record_countdown_beats: 0,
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
                        "audio_input_device" => {
                            settings.audio_input_device = parse_setting_string(v);
                        }
                        "audio_output_device" => {
                            settings.audio_output_device = parse_setting_string(v);
                        }
                        "time_display_format" => {
                            settings.time_display_format = TimeDisplayFormat::from_setting(val);
                        }
                        "record_countdown_beats" => {
                            if let Ok(num) = val.parse::<u32>() {
                                settings.record_countdown_beats = num.min(32);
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
                        key if key.starts_with("vst_path_") => {
                            if let Ok(idx) = key.trim_start_matches("vst_path_").parse::<usize>() {
                                if idx < settings.vst_custom_paths.len() {
                                    settings.vst_custom_paths[idx] = PathBuf::from(val);
                                } else {
                                    settings.vst_custom_paths.push(PathBuf::from(val));
                                }
                            }
                        }
                        key if key.starts_with("drumkit_path_") => {
                            if let Ok(idx) = key.trim_start_matches("drumkit_path_").parse::<usize>() {
                                if idx < settings.drumkit_custom_paths.len() {
                                    settings.drumkit_custom_paths[idx] = PathBuf::from(val);
                                } else {
                                    settings.drumkit_custom_paths.push(PathBuf::from(val));
                                }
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
        let mut content = format!(
            "# Oxide DAW persistent configuration\n\
             volume = {:.3}\n\
             bpm = {:.1}\n\
             track_vol_0 = {:.3}\n\
             track_vol_1 = {:.3}\n\
             track_vol_2 = {:.3}\n\
             track_vol_3 = {:.3}\n\
             track_pan_0 = {:.3}\n\
             track_pan_1 = {:.3}\n\
             track_pan_2 = {:.3}\n\
             track_pan_3 = {:.3}\n\
             audio_input_device = {}\n\
             audio_output_device = {}\n\
             time_display_format = \"{}\"\n\
             record_countdown_beats = {}\n",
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
            encode_setting_string(self.audio_input_device.as_deref()),
            encode_setting_string(self.audio_output_device.as_deref()),
            self.time_display_format.as_str(),
            self.record_countdown_beats,
        );

        for (idx, p) in self.vst_custom_paths.iter().enumerate() {
            content.push_str(&format!("vst_path_{} = \"{}\"\n", idx, p.display()));
        }
        for (idx, p) in self.drumkit_custom_paths.iter().enumerate() {
            content.push_str(&format!("drumkit_path_{} = \"{}\"\n", idx, p.display()));
        }

        fs::write(path, content).map_err(|e| format!("Failed to write settings: {e}"))
    }
}

fn parse_setting_string(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value == "\"\"" {
        return None;
    }
    serde_json::from_str::<String>(value)
        .ok()
        .or_else(|| Some(value.trim_matches('"').to_string()))
}

fn encode_setting_string(value: Option<&str>) -> String {
    serde_json::to_string(value.unwrap_or_default()).unwrap_or_else(|_| "\"\"".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_settings_default_and_roundtrip() {
        let original = DawSettings {
            volume: 0.75,
            bpm: 135.0,
            track_volumes: [0.9, 0.7, 0.85, 0.4],
            track_pans: [-0.25, 0.5, 0.0, -0.75],
            vst_custom_paths: vec![PathBuf::from("/custom/vst1"), PathBuf::from("/custom/vst2")],
            drumkit_custom_paths: vec![PathBuf::from("/custom/drumkit1")],
            audio_input_device: Some("Input \"A\"".to_string()),
            audio_output_device: Some("Output B".to_string()),
            time_display_format: TimeDisplayFormat::MsCs,
            record_countdown_beats: 3,
        };

        let temp_dir = std::env::temp_dir();
        let path = temp_dir.join("oxide_test_settings_phase7.toml");

        original
            .save_to_file(&path)
            .expect("Failed to save settings");
        let loaded = DawSettings::load_from_file(&path);

        assert!((loaded.volume - 0.75).abs() < 1e-3);
        assert!((loaded.bpm - 135.0).abs() < 0.1);
        assert!((loaded.track_volumes[0] - 0.9).abs() < 1e-3);
        assert!((loaded.track_volumes[1] - 0.7).abs() < 1e-3);
        assert!((loaded.track_pans[0] - (-0.25)).abs() < 1e-3);
        assert!((loaded.track_pans[1] - 0.5).abs() < 1e-3);
        assert_eq!(loaded.vst_custom_paths.len(), 2);
        assert_eq!(loaded.vst_custom_paths[0], PathBuf::from("/custom/vst1"));
        assert_eq!(loaded.vst_custom_paths[1], PathBuf::from("/custom/vst2"));
        assert_eq!(loaded.drumkit_custom_paths.len(), 1);
        assert_eq!(loaded.drumkit_custom_paths[0], PathBuf::from("/custom/drumkit1"));
        assert_eq!(loaded.audio_input_device.as_deref(), Some("Input \"A\""));
        assert_eq!(loaded.audio_output_device.as_deref(), Some("Output B"));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn legacy_synth_settings_are_ignored() {
        let path =
            std::env::temp_dir().join(format!("oxide-legacy-settings-{}.toml", std::process::id()));
        fs::write(
            &path,
            "waveform = \"Saw\"\nattack = 0.1\ncutoff = 3000\nvolume = 0.8\n",
        )
        .unwrap();
        let loaded = DawSettings::load_from_file(&path);
        fs::remove_file(path).unwrap();
        assert_eq!(loaded.volume, 0.8);
        assert_eq!(loaded.bpm, DawSettings::default().bpm);
        assert_eq!(loaded.audio_input_device, None);
        assert_eq!(loaded.audio_output_device, None);
    }
}
