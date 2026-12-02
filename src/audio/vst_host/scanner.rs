use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Plugin format/API standard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PluginFormat {
    Vst2,
    Vst3,
    Clap,
}

impl PluginFormat {
    pub const ALL: [Self; 3] = [Self::Vst2, Self::Vst3, Self::Clap];

    pub fn label(&self) -> &'static str {
        match self {
            Self::Vst2 => "VST2",
            Self::Vst3 => "VST3",
            Self::Clap => "CLAP",
        }
    }

    pub fn default_extension(&self) -> &'static str {
        match self {
            Self::Vst2 => {
                #[cfg(target_os = "windows")]
                { "dll" }
                #[cfg(target_os = "macos")]
                { "vst" }
                #[cfg(not(any(target_os = "windows", target_os = "macos")))]
                { "so" }
            }
            Self::Vst3 => "vst3",
            Self::Clap => "clap",
        }
    }
}

/// Category of an external plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ExternalPluginType {
    #[default]
    Synth,
    Effect,
    Analyzer,
    Both,
}

impl ExternalPluginType {
    pub fn is_generative(&self) -> bool {
        matches!(self, Self::Synth | Self::Both)
    }

    pub fn is_effect(&self) -> bool {
        matches!(self, Self::Effect | Self::Analyzer | Self::Both)
    }
}

/// Discovered plugin descriptor metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredPlugin {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub version: String,
    pub format: PluginFormat,
    pub plugin_type: ExternalPluginType,
    pub path: PathBuf,
}

/// Plugin scanner and registry for external plugins (VST2, VST3, CLAP).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PluginScanner {
    pub custom_paths: Vec<PathBuf>,
    pub discovered: Vec<DiscoveredPlugin>,
    pub last_scanned: Option<u64>,
}

impl PluginScanner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns standard OS search directories for VST2, VST3, and CLAP.
    pub fn default_search_paths() -> Vec<PathBuf> {
        let mut paths = Vec::new();
        let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default();

        #[cfg(target_os = "windows")]
        {
            if let Ok(prog_files) = std::env::var("ProgramFiles") {
                paths.push(PathBuf::from(format!(r"{}\Common Files\VST3", prog_files)));
                paths.push(PathBuf::from(format!(r"{}\Common Files\CLAP", prog_files)));
                paths.push(PathBuf::from(format!(r"{}\VSTPlugins", prog_files)));
                paths.push(PathBuf::from(format!(r"{}\Steinberg\VSTPlugins", prog_files)));
            }
            if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
                paths.push(PathBuf::from(format!(r"{}\Programs\Common\VST3", local_app)));
                paths.push(PathBuf::from(format!(r"{}\Programs\Common\CLAP", local_app)));
            }
        }

        #[cfg(target_os = "macos")]
        {
            paths.push(PathBuf::from("/Library/Audio/Plug-Ins/VST3"));
            paths.push(PathBuf::from("/Library/Audio/Plug-Ins/CLAP"));
            paths.push(PathBuf::from("/Library/Audio/Plug-Ins/VST"));
            if !home.is_empty() {
                paths.push(PathBuf::from(format!("{home}/Library/Audio/Plug-Ins/VST3")));
                paths.push(PathBuf::from(format!("{home}/Library/Audio/Plug-Ins/CLAP")));
                paths.push(PathBuf::from(format!("{home}/Library/Audio/Plug-Ins/VST")));
            }
        }

        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            paths.push(PathBuf::from("/usr/lib/vst3"));
            paths.push(PathBuf::from("/usr/local/lib/vst3"));
            paths.push(PathBuf::from("/usr/lib/clap"));
            paths.push(PathBuf::from("/usr/local/lib/clap"));
            paths.push(PathBuf::from("/usr/lib/vst"));
            paths.push(PathBuf::from("/usr/local/lib/vst"));
            if !home.is_empty() {
                paths.push(PathBuf::from(format!("{home}/.vst3")));
                paths.push(PathBuf::from(format!("{home}/.clap")));
                paths.push(PathBuf::from(format!("{home}/.vst")));
            }
        }

        // Deduplicate and filter non-existent when scanning
        paths
    }

    /// Scans standard and custom paths for VST2, VST3, and CLAP plugins.
    pub fn scan(&mut self) -> &[DiscoveredPlugin] {
        let mut all_paths = Self::default_search_paths();
        all_paths.extend(self.custom_paths.clone());

        let mut seen_paths = HashSet::new();
        self.discovered.clear();

        for root in all_paths {
            if !root.exists() {
                continue;
            }
            self.scan_directory(&root, &mut seen_paths);
        }

        self.last_scanned = Some(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
        );

        &self.discovered
    }

    fn scan_directory(&mut self, root: &Path, seen_paths: &mut HashSet<PathBuf>) {
        if root.is_file() {
            if let Some(plugin) = Self::inspect_file(root) {
                if seen_paths.insert(plugin.path.clone()) {
                    self.discovered.push(plugin);
                }
            }
            return;
        }

        let entries = match std::fs::read_dir(root) {
            Ok(iter) => iter,
            Err(_) => return,
        };

        for entry in entries.flatten() {
            let path = entry.path();
            let is_plugin_bundle = path
                .extension()
                .and_then(|s| s.to_str())
                .map(|ext| {
                    ext.eq_ignore_ascii_case("vst3") || ext.eq_ignore_ascii_case("vst")
                })
                .unwrap_or(false);

            if is_plugin_bundle && path.is_dir() {
                if let Some(plugin) = Self::inspect_file(&path) {
                    if seen_paths.insert(plugin.path.clone()) {
                        self.discovered.push(plugin);
                    }
                }
            } else if path.is_dir() {
                self.scan_directory(&path, seen_paths);
            } else if path.is_file() {
                if let Some(plugin) = Self::inspect_file(&path) {
                    if seen_paths.insert(plugin.path.clone()) {
                        self.discovered.push(plugin);
                    }
                }
            }
        }
    }

    /// Inspects a candidate plugin file or bundle and creates a DiscoveredPlugin descriptor.
    pub fn inspect_file(path: &Path) -> Option<DiscoveredPlugin> {
        let ext = path.extension()?.to_str()?.to_lowercase();
        let file_stem = path.file_stem()?.to_str()?;

        let format = match ext.as_str() {
            "vst3" => PluginFormat::Vst3,
            "clap" => PluginFormat::Clap,
            "dll" | "so" | "dylib" | "vst" => PluginFormat::Vst2,
            _ => return None,
        };

        // Normalize filename/plugin name
        let name = file_stem.replace('_', " ");
        let id = format!("{}:{}", format.label(), path.to_string_lossy());

        Some(DiscoveredPlugin {
            id,
            name,
            vendor: "External".to_string(),
            version: "1.0".to_string(),
            format,
            // Plugin roles cannot be reliably determined from a filename.
            // Keep each plugin available to both the Pattern editor and Mixer.
            plugin_type: ExternalPluginType::Both,
            path: path.to_path_buf(),
        })
    }

    /// Add a manually discovered or mock plugin (useful for tests and user selection).
    pub fn register_plugin(&mut self, plugin: DiscoveredPlugin) {
        if !self.discovered.iter().any(|p| p.id == plugin.id) {
            self.discovered.push(plugin);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_inspect_plugin_file_extensions() {
        let vst3_file = Path::new("/usr/lib/vst3/AnalogSynth.vst3");
        let disc = PluginScanner::inspect_file(vst3_file).expect("should identify vst3");
        assert_eq!(disc.format, PluginFormat::Vst3);
        assert_eq!(disc.plugin_type, ExternalPluginType::Both);

        let clap_file = Path::new("/usr/lib/clap/ProReverb.clap");
        let disc = PluginScanner::inspect_file(clap_file).expect("should identify clap");
        assert_eq!(disc.format, PluginFormat::Clap);
        assert_eq!(disc.plugin_type, ExternalPluginType::Both);
        assert!(disc.plugin_type.is_generative());
        assert!(disc.plugin_type.is_effect());

        let invalid_file = Path::new("/usr/lib/foo.txt");
        assert!(PluginScanner::inspect_file(invalid_file).is_none());
    }

    #[test]
    fn test_scanner_register_and_defaults() {
        let mut scanner = PluginScanner::new();
        let default_paths = PluginScanner::default_search_paths();
        assert!(!default_paths.is_empty());

        scanner.register_plugin(DiscoveredPlugin {
            id: "VST3:test".to_string(),
            name: "Test Synth".to_string(),
            vendor: "Oxide".to_string(),
            version: "1.0".to_string(),
            format: PluginFormat::Vst3,
            plugin_type: ExternalPluginType::Synth,
            path: PathBuf::from("/tmp/TestSynth.vst3"),
        });

        assert_eq!(scanner.discovered.len(), 1);
        assert_eq!(scanner.discovered[0].name, "Test Synth");
    }
}
