use crate::audio::{
    Arrangement, ArrangementClip, ArrangementClipKind, AudioClip, AudioCommand, AudioEngine,
    AudioEngineHandle, AudioTelemetry, DawSettings, MAX_TRACKS, MidiClip, PlaybackSource, SnapGrid,
    TrackChannelStrip, TrackEffectsConfig, TrackMetadata, TransportClock, Waveform,
    project::{LoadedProject, ProjectCapture, ProjectSnapshot, SynthProject},
    render::{OfflineRenderConfig, SynthRenderConfig, render_to_wav},
};
use crate::ui::widgets::{
    ArrangementState, ArrangementWidget, MixerConsole, PeakMeter, PianoRollState, PianoRollWidget,
    TimelineView,
};
use eframe::egui;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveView {
    Arrangement,
    PianoRoll,
    Timeline,
    Mixer,
    Split,
}

#[derive(Clone, Copy)]
enum PendingProjectOpen {
    FileDialog,
    DirectPath,
}

pub struct DawApp {
    oxide_icon: egui::TextureHandle,
    engine: Option<AudioEngineHandle>,
    engine_error: Option<String>,

    // Transport & Playback
    playing: bool,
    volume: f32,
    muted: bool,
    looping: bool,
    playback_source: PlaybackSource,

    // Musical Clock & Metronome
    clock: TransportClock,
    bpm: f64,
    time_sig_num: u32,
    time_sig_den: u32,
    metronome_enabled: bool,
    metronome_volume: f32,
    tap_tempo_times: Vec<Instant>,

    // View Navigation
    active_view: ActiveView,

    // Multi-Track Architecture & Mixer (Phase 7)
    tracks: [TrackMetadata; MAX_TRACKS],
    track_strips: [TrackChannelStrip; MAX_TRACKS],
    track_effects: [TrackEffectsConfig; MAX_TRACKS],

    // Polyphonic Synthesizer Parameters & Persistence
    synth_waveform: Waveform,
    synth_attack: f32,
    synth_decay: f32,
    synth_sustain: f32,
    synth_release: f32,
    synth_cutoff: f32,

    // Simple Tone Generator
    frequency: f32,

    // Audio Clip & Waveform Timeline
    active_clip: Option<AudioClip>,
    clip_status_message: Option<String>,
    path_input: String,
    file_dialog_rx: Option<Receiver<Option<PathBuf>>>,

    // MIDI Clip & Piano Roll
    active_midi_clip: MidiClip,
    piano_roll_state: PianoRollState,
    midi_status_message: Option<String>,
    midi_import_rx: Option<Receiver<Result<Option<(MidiClip, f64)>, String>>>,
    midi_export_rx: Option<Receiver<Result<Option<PathBuf>, String>>>,
    midi_path_input: String,
    project_path: Option<PathBuf>,
    project_path_input: String,
    project_dirty: bool,
    project_revision: u64,
    project_status_message: Option<String>,
    pending_project_open: Option<PendingProjectOpen>,
    project_open_rx: Option<Receiver<Result<Option<(PathBuf, LoadedProject)>, String>>>,
    project_save_rx: Option<Receiver<Result<Option<(PathBuf, u64)>, String>>>,
    export_path_input: String,
    export_status_message: Option<String>,
    export_wav_rx: Option<Receiver<Result<Option<PathBuf>, String>>>,

    // Multi-Lane Arrangement (Phase 8)
    arrangement: Arrangement,
    arrangement_state: ArrangementState,
    editing_arrangement_clip_id: Option<u64>,
    arrangement_status_message: Option<String>,

    // Musical Typing & Host Keyboard Input
    keyboard_octave: i8,
    held_musical_keys: [bool; 128],

    // Metering & Telemetry
    meter_l: f32,
    meter_r: f32,
    telemetry: AudioTelemetry,
    _disposed_clips: Vec<Arc<[f32]>>,
}

impl DawApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let oxide_icon = crate::ui::logo::load_oxide_icon(&cc.egui_ctx);
        let (engine, engine_error) = match AudioEngine::init() {
            Ok(handle) => (Some(handle), None),
            Err(e) => (None, Some(e.to_string())),
        };

        let sample_rate = engine.as_ref().map(|e| e.sample_rate).unwrap_or(44100);
        let settings = DawSettings::load_from_file(DawSettings::DEFAULT_FILENAME);
        let clock = TransportClock::new(sample_rate as f64, settings.bpm, 4, 4);
        let demo_clip = AudioClip::generate_demo_loop(sample_rate);
        let demo_midi = MidiClip::generate_demo_arpeggio();
        let arrangement = Arrangement::create_demo_project(sample_rate);

        let tracks = TrackMetadata::default_tracks();
        let track_strips = [
            TrackChannelStrip::new(settings.track_volumes[0], settings.track_pans[0]),
            TrackChannelStrip::new(settings.track_volumes[1], settings.track_pans[1]),
            TrackChannelStrip::new(settings.track_volumes[2], settings.track_pans[2]),
            TrackChannelStrip::new(settings.track_volumes[3], settings.track_pans[3]),
        ];

        let mut app = Self {
            oxide_icon,
            engine,
            engine_error,
            playing: false,
            volume: settings.volume,
            muted: false,
            looping: true,
            playback_source: PlaybackSource::All,
            clock,
            bpm: settings.bpm,
            time_sig_num: 4,
            time_sig_den: 4,
            metronome_enabled: false,
            metronome_volume: 0.6,
            tap_tempo_times: Vec::new(),
            active_view: ActiveView::Arrangement,
            tracks,
            track_strips,
            track_effects: [TrackEffectsConfig::default(); MAX_TRACKS],
            synth_waveform: settings.waveform,
            synth_attack: settings.attack,
            synth_decay: settings.decay,
            synth_sustain: settings.sustain,
            synth_release: settings.release,
            synth_cutoff: settings.cutoff,
            frequency: 440.0,
            active_clip: Some(demo_clip),
            clip_status_message: Some("Loaded demo 120 BPM drum & synth loop.".to_string()),
            path_input: String::new(),
            file_dialog_rx: None,
            active_midi_clip: demo_midi,
            piano_roll_state: PianoRollState::default(),
            midi_status_message: Some(
                "Phase 7 Multi-Track Mixer active. 4 Tracks: Drums, Lead, Bass, Tone.".to_string(),
            ),
            midi_import_rx: None,
            midi_export_rx: None,
            midi_path_input: String::new(),
            project_path: None,
            project_path_input: String::new(),
            project_dirty: true,
            project_revision: 0,
            project_status_message: Some(format!(
                "Unsaved project · Oxide schema v{}",
                crate::audio::project::SCHEMA_VERSION
            )),
            pending_project_open: None,
            project_open_rx: None,
            project_save_rx: None,
            export_path_input: String::new(),
            export_status_message: None,
            export_wav_rx: None,
            arrangement,
            arrangement_state: ArrangementState::default(),
            editing_arrangement_clip_id: None,
            arrangement_status_message: Some(
                "Phase 8 Multi-Lane Arrangement ready. 16-bar demo song loaded across 4 tracks."
                    .to_string(),
            ),
            keyboard_octave: 4,
            held_musical_keys: [false; 128],
            meter_l: 0.0,
            meter_r: 0.0,
            telemetry: AudioTelemetry::default(),
            _disposed_clips: Vec::new(),
        };

        // Send initial state to audio thread
        app.load_current_clip_into_engine();
        app.load_current_midi_clip_into_engine();
        app.sync_arrangement_with_engine();
        app.sync_synth_params();
        app.send_command(AudioCommand::SetVolume(app.volume));
        app.send_command(AudioCommand::SetLooping(app.looping));
        app.send_command(AudioCommand::SetPlaybackSource(app.playback_source));
        app.send_command(AudioCommand::SetBpm(app.bpm));
        app.send_command(AudioCommand::SetTimeSignature {
            num: app.time_sig_num,
            den: app.time_sig_den,
        });

        // Initialize track mixer state in audio engine
        for i in 0..MAX_TRACKS {
            app.send_command(AudioCommand::SetTrackVolume {
                track_idx: i,
                volume: app.track_strips[i].volume,
            });
            app.send_command(AudioCommand::SetTrackPan {
                track_idx: i,
                pan: app.track_strips[i].pan,
            });
        }

        app
    }

    fn send_command(&mut self, cmd: AudioCommand) {
        if let Some(engine) = &mut self.engine {
            let _ = engine.cmd_producer.push(cmd);
        }
    }

    fn load_current_clip_into_engine(&mut self) {
        if let Some(clip) = &self.active_clip {
            self.send_command(AudioCommand::LoadClip {
                samples: Arc::clone(&clip.samples),
                frames: clip.frames,
            });
        }
    }

    fn load_current_midi_clip_into_engine(&mut self) {
        self.send_command(AudioCommand::LoadMidiClip(Arc::new(
            self.active_midi_clip.clone(),
        )));
    }

    fn sync_arrangement_with_engine(&mut self) {
        self.mark_project_modified();
        let arr = Arc::new(self.arrangement.clone());
        self.send_command(AudioCommand::UpdateArrangement(arr));
    }

    fn sync_synth_params(&mut self) {
        self.mark_project_modified();
        self.send_command(AudioCommand::SetSynthParams {
            waveform: self.synth_waveform,
            attack: self.synth_attack,
            decay: self.synth_decay,
            sustain: self.synth_sustain,
            release: self.synth_release,
            cutoff: self.synth_cutoff,
        });

        // Persist parameters and mixer states to settings.toml
        let settings = DawSettings {
            waveform: self.synth_waveform,
            attack: self.synth_attack,
            decay: self.synth_decay,
            sustain: self.synth_sustain,
            release: self.synth_release,
            cutoff: self.synth_cutoff,
            volume: self.volume,
            bpm: self.bpm,
            track_volumes: [
                self.track_strips[0].volume,
                self.track_strips[1].volume,
                self.track_strips[2].volume,
                self.track_strips[3].volume,
            ],
            track_pans: [
                self.track_strips[0].pan,
                self.track_strips[1].pan,
                self.track_strips[2].pan,
                self.track_strips[3].pan,
            ],
        };
        let _ = settings.save_to_file(DawSettings::DEFAULT_FILENAME);
    }

    fn mark_project_modified(&mut self) {
        self.project_revision = self.project_revision.wrapping_add(1);
        self.project_dirty = true;
        self.project_status_message = Some("Unsaved changes · Ctrl+S to save".to_string());
    }

    fn load_wav_from_path(&mut self, path: PathBuf) {
        match AudioClip::from_wav_file(&path) {
            Ok(clip) => {
                self.mark_project_modified();
                let name = clip.name.clone();
                let dur = clip.duration_seconds();
                let sr = clip.sample_rate;
                self.clip_status_message = Some(format!("Loaded: {name} ({dur:.2}s, {sr} Hz)"));
                self.path_input = path.to_string_lossy().to_string();
                self.active_clip = Some(clip);
                self.load_current_clip_into_engine();
            }
            Err(err) => {
                self.clip_status_message = Some(format!("Failed to load WAV: {err}"));
            }
        }
    }

    fn capture_project(&self) -> Result<ProjectSnapshot, String> {
        ProjectSnapshot::capture(ProjectCapture {
            bpm: self.bpm,
            time_signature: [self.time_sig_num, self.time_sig_den],
            playhead_frame: self.telemetry.playhead_frame,
            master_volume: self.volume,
            master_muted: self.muted,
            looping: self.looping,
            playback_source: self.playback_source,
            metronome_enabled: self.metronome_enabled,
            metronome_volume: self.metronome_volume,
            synth: SynthProject {
                waveform: self.synth_waveform,
                attack: self.synth_attack,
                decay: self.synth_decay,
                sustain: self.synth_sustain,
                release: self.synth_release,
                cutoff: self.synth_cutoff,
            },
            active_midi_clip: &self.active_midi_clip,
            active_audio_clip: self.active_clip.as_ref(),
            tracks: &self.track_strips,
            effects: &self.track_effects,
            arrangement: &self.arrangement,
        })
    }

    fn capture_render_config(&self) -> OfflineRenderConfig {
        OfflineRenderConfig {
            bpm: self.bpm,
            time_signature: [self.time_sig_num, self.time_sig_den],
            master_volume: self.volume,
            master_muted: self.muted,
            synth: SynthRenderConfig {
                waveform: self.synth_waveform,
                attack: self.synth_attack,
                decay: self.synth_decay,
                sustain: self.synth_sustain,
                release: self.synth_release,
                cutoff: self.synth_cutoff,
            },
            active_midi_clip: self.active_midi_clip.clone(),
            active_audio_clip: self.active_clip.clone(),
            tracks: self.track_strips,
            effects: self.track_effects,
            arrangement: self.arrangement.clone(),
        }
    }

    fn has_pending_file_operation(&self) -> bool {
        self.file_dialog_rx.is_some()
            || self.midi_import_rx.is_some()
            || self.midi_export_rx.is_some()
            || self.project_open_rx.is_some()
            || self.project_save_rx.is_some()
            || self.export_wav_rx.is_some()
    }

    fn open_project_dialog(&mut self, frame: &eframe::Frame) {
        if self.project_open_rx.is_some() || self.project_save_rx.is_some() {
            return;
        }
        if self.project_dirty {
            self.pending_project_open = Some(PendingProjectOpen::FileDialog);
            return;
        }
        self.start_open_project_dialog(frame);
    }

    fn start_open_project_dialog(&mut self, frame: &eframe::Frame) {
        let (tx, rx) = channel();
        self.project_open_rx = Some(rx);
        self.project_status_message = Some("Opening Oxide project...".to_string());
        let dialog = rfd::FileDialog::new()
            .add_filter("Oxide Project", &["oxide"])
            .set_title("Open Oxide Project")
            .set_parent(frame);

        std::thread::spawn(move || {
            let result = dialog
                .pick_file()
                .map(|path| ProjectSnapshot::load(&path).map(|project| (path, project)))
                .transpose();
            let _ = tx.send(result);
        });
    }

    fn save_project(&mut self, frame: &eframe::Frame, save_as: bool) {
        if self.project_save_rx.is_some() || self.project_open_rx.is_some() {
            return;
        }
        let snapshot = match self.capture_project() {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.project_status_message = Some(format!("Could not prepare project: {error}"));
                return;
            }
        };
        let revision = self.project_revision;
        let existing_path = if save_as {
            None
        } else {
            self.project_path.clone()
        };
        let (tx, rx) = channel();
        self.project_save_rx = Some(rx);
        self.project_status_message = Some("Saving Oxide project...".to_string());

        if let Some(path) = existing_path {
            std::thread::spawn(move || {
                let result = snapshot.save(&path).map(|()| Some((path, revision)));
                let _ = tx.send(result);
            });
        } else {
            let dialog = rfd::FileDialog::new()
                .add_filter("Oxide Project", &["oxide"])
                .set_file_name("Untitled.oxide")
                .set_title("Save Oxide Project")
                .set_parent(frame);
            std::thread::spawn(move || {
                let result = dialog
                    .save_file()
                    .map(|mut path| {
                        if path.extension().and_then(|extension| extension.to_str())
                            != Some("oxide")
                        {
                            path.set_extension("oxide");
                        }
                        snapshot.save(&path).map(|()| (path, revision))
                    })
                    .transpose();
                let _ = tx.send(result);
            });
        }
    }

    fn open_project_from_path(&mut self) {
        if self.project_open_rx.is_some() || self.project_save_rx.is_some() {
            return;
        }
        if self.project_dirty {
            self.pending_project_open = Some(PendingProjectOpen::DirectPath);
            return;
        }
        self.start_open_project_from_path();
    }

    fn start_open_project_from_path(&mut self) {
        let path = PathBuf::from(self.project_path_input.trim());
        if path.as_os_str().is_empty() {
            self.project_status_message = Some("Enter a project path to open.".to_string());
            return;
        }
        let (tx, rx) = channel();
        self.project_open_rx = Some(rx);
        self.project_status_message = Some("Opening Oxide project...".to_string());
        std::thread::spawn(move || {
            let result = ProjectSnapshot::load(&path).map(|project| Some((path, project)));
            let _ = tx.send(result);
        });
    }

    fn save_project_to_path(&mut self) {
        if self.project_save_rx.is_some() || self.project_open_rx.is_some() {
            return;
        }
        let mut path = PathBuf::from(self.project_path_input.trim());
        if path.as_os_str().is_empty() {
            self.project_status_message = Some("Enter a project path to save.".to_string());
            return;
        }
        if path.extension().and_then(|extension| extension.to_str()) != Some("oxide") {
            path.set_extension("oxide");
            self.project_path_input = path.to_string_lossy().to_string();
        }
        if path.exists() && self.project_path.as_ref() != Some(&path) {
            self.project_status_message = Some(
                "That project path already exists; choose another path or use Save As.".to_string(),
            );
            return;
        }
        let snapshot = match self.capture_project() {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.project_status_message = Some(format!("Could not prepare project: {error}"));
                return;
            }
        };
        let revision = self.project_revision;
        let (tx, rx) = channel();
        self.project_save_rx = Some(rx);
        self.project_status_message = Some("Saving Oxide project...".to_string());
        std::thread::spawn(move || {
            let result = snapshot.save(&path).map(|()| Some((path, revision)));
            let _ = tx.send(result);
        });
    }

    fn export_wav_dialog(&mut self, frame: &eframe::Frame) {
        if self.export_wav_rx.is_some() {
            return;
        }
        let render_config = self.capture_render_config();
        let (tx, rx) = channel();
        self.export_wav_rx = Some(rx);
        self.export_status_message =
            Some("Choose a destination for the WAV mixdown...".to_string());
        let dialog = rfd::FileDialog::new()
            .add_filter("WAV Audio", &["wav"])
            .set_file_name("Oxide-Mixdown.wav")
            .set_title("Export WAV Mixdown")
            .set_parent(frame);
        std::thread::spawn(move || {
            let result = dialog
                .save_file()
                .map(|mut path| {
                    if path.extension().and_then(|extension| extension.to_str()) != Some("wav") {
                        path.set_extension("wav");
                    }
                    render_to_wav(render_config, &path).map(|()| path)
                })
                .transpose();
            let _ = tx.send(result);
        });
    }

    fn export_wav_to_path(&mut self) {
        if self.export_wav_rx.is_some() {
            return;
        }
        let mut path = PathBuf::from(self.export_path_input.trim());
        if path.as_os_str().is_empty() {
            self.export_status_message = Some("Enter a WAV output path.".to_string());
            return;
        }
        if path.extension().and_then(|extension| extension.to_str()) != Some("wav") {
            path.set_extension("wav");
            self.export_path_input = path.to_string_lossy().to_string();
        }
        if path.exists() {
            self.export_status_message =
                Some("That WAV file already exists; choose a different path or use Export WAV… to confirm overwrite.".to_string());
            return;
        }
        let render_config = self.capture_render_config();
        let (tx, rx) = channel();
        self.export_wav_rx = Some(rx);
        self.export_status_message = Some("Rendering WAV mixdown...".to_string());
        std::thread::spawn(move || {
            let result = render_to_wav(render_config, &path).map(|()| Some(path));
            let _ = tx.send(result);
        });
    }

    fn import_midi_from_path(&mut self) {
        if self.midi_import_rx.is_some() {
            return;
        }
        let path = PathBuf::from(self.midi_path_input.trim());
        if path.as_os_str().is_empty() {
            self.midi_status_message = Some("Enter a MIDI file path to import.".to_string());
            return;
        }
        let (tx, rx) = channel();
        self.midi_import_rx = Some(rx);
        self.midi_status_message = Some("Importing MIDI...".to_string());
        std::thread::spawn(move || {
            let result = std::fs::read(&path)
                .map_err(|error| format!("Could not read {}: {error}", path.display()))
                .and_then(|bytes| {
                    let name = path
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or("Imported MIDI");
                    MidiClip::from_standard_midi(name, &bytes)
                })
                .map(Some);
            let _ = tx.send(result);
        });
    }

    fn export_midi_to_path(&mut self) {
        if self.midi_export_rx.is_some() {
            return;
        }
        let mut path = PathBuf::from(self.midi_path_input.trim());
        if path.as_os_str().is_empty() {
            self.midi_status_message = Some("Enter a MIDI file path to export.".to_string());
            return;
        }
        if !matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("mid" | "midi")
        ) {
            path.set_extension("mid");
            self.midi_path_input = path.to_string_lossy().to_string();
        }
        if path.exists() {
            self.midi_status_message =
                Some("That MIDI file already exists; choose a different path.".to_string());
            return;
        }
        let clip = self.active_midi_clip.clone();
        let bpm = self.bpm;
        let (tx, rx) = channel();
        self.midi_export_rx = Some(rx);
        self.midi_status_message = Some("Exporting MIDI...".to_string());
        std::thread::spawn(move || {
            let result = clip
                .to_standard_midi(bpm)
                .and_then(|bytes| {
                    std::fs::write(&path, bytes)
                        .map_err(|error| format!("Could not write {}: {error}", path.display()))
                })
                .map(|()| Some(path));
            let _ = tx.send(result);
        });
    }

    fn apply_loaded_project(&mut self, path: PathBuf, project: LoadedProject) {
        self.bpm = project.bpm;
        self.time_sig_num = project.time_signature[0];
        self.time_sig_den = project.time_signature[1];
        self.clock.bpm = self.bpm;
        self.clock.time_sig_num = self.time_sig_num;
        self.clock.time_sig_den = self.time_sig_den;
        self.telemetry.playhead_frame = project.playhead_frame;
        self.volume = project.master_volume;
        self.muted = project.master_muted;
        self.looping = project.looping;
        self.playback_source = project.playback_source;
        self.metronome_enabled = project.metronome_enabled;
        self.metronome_volume = project.metronome_volume;
        self.synth_waveform = project.synth.waveform;
        self.synth_attack = project.synth.attack;
        self.synth_decay = project.synth.decay;
        self.synth_sustain = project.synth.sustain;
        self.synth_release = project.synth.release;
        self.synth_cutoff = project.synth.cutoff;
        self.active_midi_clip = project.active_midi_clip;
        self.active_clip = project.active_audio_clip;
        self.arrangement = project.arrangement;
        self.track_effects = std::array::from_fn(|index| project.tracks[index].effects);
        for (index, saved_track) in project.tracks.iter().enumerate() {
            let strip = &mut self.track_strips[index];
            strip.volume = saved_track.volume;
            strip.target_volume = saved_track.volume;
            strip.pan = saved_track.pan;
            strip.target_pan = saved_track.pan;
            strip.muted = saved_track.muted;
            strip.soloed = saved_track.soloed;
        }
        self.arrangement_state.selected_clip_id = None;
        self.editing_arrangement_clip_id = None;
        self.project_path = Some(path.clone());
        self.project_path_input = path.to_string_lossy().to_string();
        self.project_revision = self.project_revision.wrapping_add(1);
        self.active_view = ActiveView::Arrangement;

        if self.active_clip.is_some() {
            self.load_current_clip_into_engine();
        } else {
            self.send_command(AudioCommand::UnloadClip);
        }
        self.load_current_midi_clip_into_engine();
        self.sync_arrangement_with_engine();
        self.sync_synth_params();
        self.send_command(AudioCommand::SetVolume(self.volume));
        self.send_command(AudioCommand::Mute(self.muted));
        self.send_command(AudioCommand::SetLooping(self.looping));
        self.send_command(AudioCommand::SetPlaybackSource(self.playback_source));
        self.send_command(AudioCommand::SetBpm(self.bpm));
        self.send_command(AudioCommand::Seek(project.playhead_frame));
        self.send_command(AudioCommand::SetTimeSignature {
            num: self.time_sig_num,
            den: self.time_sig_den,
        });
        self.send_command(AudioCommand::SetMetronome(self.metronome_enabled));
        self.send_command(AudioCommand::SetMetronomeVolume(self.metronome_volume));
        for index in 0..MAX_TRACKS {
            self.send_command(AudioCommand::SetTrackVolume {
                track_idx: index,
                volume: self.track_strips[index].volume,
            });
            self.send_command(AudioCommand::SetTrackPan {
                track_idx: index,
                pan: self.track_strips[index].pan,
            });
            self.send_command(AudioCommand::SetTrackMute {
                track_idx: index,
                muted: self.track_strips[index].muted,
            });
            self.send_command(AudioCommand::SetTrackSolo {
                track_idx: index,
                soloed: self.track_strips[index].soloed,
            });
            self.send_command(AudioCommand::SetTrackEffects {
                track_idx: index,
                config: self.track_effects[index],
            });
        }
        self.project_status_message = Some(format!(
            "Opened {}",
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Oxide project")
        ));
        self.project_dirty = false;
    }

    fn poll_telemetry(&mut self) {
        if let Some(engine) = &mut self.engine {
            let mut got_any = false;
            while let Ok(t) = engine.telemetry_consumer.pop() {
                self.meter_l = self.meter_l.max(t.peak_l);
                self.meter_r = self.meter_r.max(t.peak_r);

                // Update per-track peak meters from audio thread telemetry
                for i in 0..MAX_TRACKS {
                    self.track_strips[i].peak_l =
                        self.track_strips[i].peak_l.max(t.track_peaks[i].0);
                    self.track_strips[i].peak_r =
                        self.track_strips[i].peak_r.max(t.track_peaks[i].1);
                }

                self.telemetry = t;
                self.playing = t.is_playing;
                got_any = true;
            }

            if !got_any && !self.playing {
                self.meter_l *= 0.85;
                self.meter_r *= 0.85;
                for strip in &mut self.track_strips {
                    strip.decay_peaks(0.85);
                }
            } else {
                self.meter_l *= 0.92;
                self.meter_r *= 0.92;
                for strip in &mut self.track_strips {
                    strip.decay_peaks(0.92);
                }
            }

            while let Ok(disposed) = engine.disposal_consumer.pop() {
                self._disposed_clips.push(disposed);
                if self._disposed_clips.len() > 10 {
                    self._disposed_clips.clear();
                }
            }
        }

        if let Some(rx) = &self.file_dialog_rx {
            match rx.try_recv() {
                Ok(Some(path)) => {
                    self.load_wav_from_path(path);
                    self.file_dialog_rx = None;
                }
                Ok(None) => {
                    self.file_dialog_rx = None;
                    self.clip_status_message = Some(
                        "No file was selected; the chooser was cancelled or unavailable. You can enter a WAV path below.".to_string(),
                    );
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.file_dialog_rx = None;
                    self.clip_status_message =
                        Some("WAV file chooser stopped before it could finish.".to_string());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(rx) = &self.midi_import_rx {
            match rx.try_recv() {
                Ok(result) => {
                    self.midi_import_rx = None;
                    match result {
                        Ok(Some((clip, bpm))) => {
                            let note_count = clip.notes.len();
                            let name = clip.name.clone();
                            self.active_midi_clip = clip;
                            self.bpm = bpm;
                            self.clock.bpm = bpm;
                            self.send_command(AudioCommand::SetBpm(bpm));
                            self.sync_synth_params();
                            self.load_current_midi_clip_into_engine();
                            self.mark_project_modified();
                            if let Some(clip_id) = self.editing_arrangement_clip_id {
                                if let Some(arr_clip) = self.arrangement.find_clip_mut(clip_id) {
                                    arr_clip.midi_clip = Some(self.active_midi_clip.clone());
                                    self.sync_arrangement_with_engine();
                                }
                            }
                            self.midi_status_message = Some(format!(
                                "Imported '{name}' ({note_count} notes, {bpm:.1} BPM)."
                            ));
                        }
                        Ok(None) => {
                            self.midi_status_message = Some(
                                "No MIDI file was selected; the chooser was cancelled or unavailable.".to_string(),
                            );
                        }
                        Err(error) => {
                            self.midi_status_message = Some(format!("MIDI import failed: {error}"));
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.midi_import_rx = None;
                    self.midi_status_message =
                        Some("MIDI import stopped before it could finish.".to_string());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(rx) = &self.midi_export_rx {
            match rx.try_recv() {
                Ok(result) => {
                    self.midi_export_rx = None;
                    self.midi_status_message = match result {
                        Ok(Some(path)) => Some(format!("Exported MIDI to {}.", path.display())),
                        Ok(None) => Some(
                            "No export location was selected; the chooser was cancelled or unavailable.".to_string(),
                        ),
                        Err(error) => Some(format!("MIDI export failed: {error}")),
                    };
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.midi_export_rx = None;
                    self.midi_status_message =
                        Some("MIDI export stopped before it could finish.".to_string());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(rx) = &self.project_open_rx {
            match rx.try_recv() {
                Ok(Ok(Some((path, project)))) => {
                    self.project_open_rx = None;
                    self.apply_loaded_project(path, project);
                }
                Ok(Ok(None)) => {
                    self.project_open_rx = None;
                    self.project_status_message = Some(if self.project_dirty {
                        "Unsaved changes · Ctrl+S to save".to_string()
                    } else {
                        "No project was selected; the chooser was cancelled or unavailable."
                            .to_string()
                    });
                }
                Ok(Err(error)) => {
                    self.project_open_rx = None;
                    self.project_status_message = Some(format!("Could not open project: {error}"));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.project_open_rx = None;
                    self.project_status_message =
                        Some("Project open stopped before it could finish.".to_string());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(rx) = &self.project_save_rx {
            match rx.try_recv() {
                Ok(Ok(Some((path, saved_revision)))) => {
                    self.project_save_rx = None;
                    self.project_path = Some(path.clone());
                    self.project_path_input = path.to_string_lossy().to_string();
                    self.project_dirty = self.project_revision != saved_revision;
                    let filename = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("Oxide project");
                    self.project_status_message = Some(if self.project_dirty {
                        format!("Saved {filename}; newer changes need saving")
                    } else {
                        format!("Saved {filename}")
                    });
                }
                Ok(Ok(None)) => {
                    self.project_save_rx = None;
                    self.project_status_message = Some(if self.project_dirty {
                        "Unsaved changes · Ctrl+S to save".to_string()
                    } else {
                        "No save location was selected; the chooser was cancelled or unavailable."
                            .to_string()
                    });
                }
                Ok(Err(error)) => {
                    self.project_save_rx = None;
                    self.project_status_message = Some(format!("Could not save project: {error}"));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.project_save_rx = None;
                    self.project_status_message =
                        Some("Project save stopped before it could finish.".to_string());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(rx) = &self.export_wav_rx {
            match rx.try_recv() {
                Ok(Ok(Some(path))) => {
                    self.export_wav_rx = None;
                    self.export_path_input = path.to_string_lossy().to_string();
                    self.export_status_message =
                        Some(format!("WAV mixdown exported to {}.", path.display()));
                }
                Ok(Ok(None)) => {
                    self.export_wav_rx = None;
                    self.export_status_message =
                        Some("No WAV destination was selected; the chooser was cancelled or unavailable.".to_string());
                }
                Ok(Err(error)) => {
                    self.export_wav_rx = None;
                    self.export_status_message = Some(format!("WAV export failed: {error}"));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.export_wav_rx = None;
                    self.export_status_message =
                        Some("WAV export stopped before it could finish.".to_string());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    fn open_wav_dialog(&mut self, frame: &eframe::Frame) {
        let (tx, rx) = channel();
        self.file_dialog_rx = Some(rx);
        self.clip_status_message = Some("Opening file chooser...".to_string());

        let dialog = rfd::FileDialog::new()
            .add_filter("WAV Audio", &["wav", "WAV", "wave"])
            .set_title("Select Audio File")
            .set_parent(frame);

        std::thread::spawn(move || {
            let _ = tx.send(dialog.pick_file());
        });
    }

    fn open_midi_dialog(&mut self, frame: &eframe::Frame) {
        let (tx, rx) = channel();
        self.midi_import_rx = Some(rx);
        self.midi_status_message = Some("Choose a Standard MIDI file to import...".to_string());

        let dialog = rfd::FileDialog::new()
            .add_filter("Standard MIDI", &["mid", "midi"])
            .set_title("Import Standard MIDI File")
            .set_parent(frame);

        std::thread::spawn(move || {
            let result = dialog
                .pick_file()
                .map(|path| {
                    std::fs::read(&path)
                        .map_err(|error| format!("Could not read {}: {error}", path.display()))
                        .and_then(|bytes| {
                            let name = path
                                .file_stem()
                                .and_then(|stem| stem.to_str())
                                .unwrap_or("Imported MIDI");
                            MidiClip::from_standard_midi(name, &bytes)
                        })
                })
                .transpose();
            let _ = tx.send(result);
        });
    }

    fn export_midi_dialog(&mut self, frame: &eframe::Frame) {
        let (tx, rx) = channel();
        self.midi_export_rx = Some(rx);
        self.midi_status_message =
            Some("Choose where to export the current MIDI clip...".to_string());
        let clip = self.active_midi_clip.clone();
        let bpm = self.bpm;
        let dialog = rfd::FileDialog::new()
            .add_filter("Standard MIDI", &["mid"])
            .set_file_name(format!("{}.mid", clip.name))
            .set_title("Export Standard MIDI File")
            .set_parent(frame);

        std::thread::spawn(move || {
            let result = dialog
                .save_file()
                .map(|mut path| {
                    if !matches!(
                        path.extension().and_then(|extension| extension.to_str()),
                        Some("mid" | "midi")
                    ) {
                        path.set_extension("mid");
                    }
                    clip.to_standard_midi(bpm)
                        .and_then(|bytes| {
                            std::fs::write(&path, bytes).map_err(|error| {
                                format!("Could not write {}: {error}", path.display())
                            })
                        })
                        .map(|()| path)
                })
                .transpose();
            let _ = tx.send(result);
        });
    }

    fn handle_tap_tempo(&mut self) {
        let now = Instant::now();
        if let Some(&last) = self.tap_tempo_times.last() {
            if now.duration_since(last).as_secs_f64() > 2.0 {
                self.tap_tempo_times.clear();
            }
        }

        self.tap_tempo_times.push(now);
        if self.tap_tempo_times.len() > 5 {
            self.tap_tempo_times.remove(0);
        }

        if self.tap_tempo_times.len() >= 2 {
            let mut intervals = 0.0;
            for i in 1..self.tap_tempo_times.len() {
                intervals += self.tap_tempo_times[i]
                    .duration_since(self.tap_tempo_times[i - 1])
                    .as_secs_f64();
            }
            let avg_interval = intervals / (self.tap_tempo_times.len() - 1) as f64;
            if avg_interval > 0.05 {
                let calculated_bpm = (60.0 / avg_interval).clamp(30.0, 300.0).round();
                self.bpm = calculated_bpm;
                self.clock.bpm = calculated_bpm;
                self.send_command(AudioCommand::SetBpm(calculated_bpm));
                self.sync_synth_params();
            }
        }
    }

    /// Captures computer keyboard keys for musical typing when not editing a text input
    fn handle_musical_typing(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }

        // Octave shifting with Z and X
        if ctx.input(|i| i.key_pressed(egui::Key::Z)) {
            self.keyboard_octave = (self.keyboard_octave - 1).clamp(1, 7);
            self.midi_status_message = Some(format!(
                "Octave shifted down to Octave {}",
                self.keyboard_octave
            ));
        }
        if ctx.input(|i| i.key_pressed(egui::Key::X)) {
            self.keyboard_octave = (self.keyboard_octave + 1).clamp(1, 7);
            self.midi_status_message = Some(format!(
                "Octave shifted up to Octave {}",
                self.keyboard_octave
            ));
        }

        let base_pitch = ((self.keyboard_octave as i32 + 1) * 12).clamp(0, 115) as u8;

        let key_map = [
            (egui::Key::A, 0),  // C
            (egui::Key::W, 1),  // C#
            (egui::Key::S, 2),  // D
            (egui::Key::E, 3),  // D#
            (egui::Key::D, 4),  // E
            (egui::Key::F, 5),  // F
            (egui::Key::T, 6),  // F#
            (egui::Key::G, 7),  // G
            (egui::Key::Y, 8),  // G#
            (egui::Key::H, 9),  // A
            (egui::Key::U, 10), // A#
            (egui::Key::J, 11), // B
            (egui::Key::K, 12), // C +1 Oct
            (egui::Key::O, 13), // C# +1 Oct
            (egui::Key::L, 14), // D +1 Oct
            (egui::Key::P, 15), // D# +1 Oct
        ];

        let mut note_on_to_send = Vec::new();
        let mut note_off_to_send = Vec::new();

        ctx.input(|i| {
            for &(key, semitone) in &key_map {
                let pitch = (base_pitch + semitone).clamp(0, 127);
                let is_down = i.key_down(key);
                let was_down = self.held_musical_keys[pitch as usize];

                if is_down && !was_down {
                    note_on_to_send.push(pitch);
                } else if !is_down && was_down {
                    note_off_to_send.push(pitch);
                }
            }
        });

        for pitch in note_on_to_send {
            self.held_musical_keys[pitch as usize] = true;
            self.send_command(AudioCommand::LiveNoteOn {
                pitch,
                velocity: 105,
            });
        }
        for pitch in note_off_to_send {
            self.held_musical_keys[pitch as usize] = false;
            self.send_command(AudioCommand::LiveNoteOff { pitch });
        }
    }
}

impl eframe::App for DawApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.poll_telemetry();
        self.handle_musical_typing(ui.ctx());
        let shortcuts = if ui.ctx().egui_wants_keyboard_input() {
            (false, false, false, false, false, false, false, false)
        } else {
            ui.ctx().input(|input| {
                (
                    input.modifiers.command && input.key_pressed(egui::Key::O),
                    input.modifiers.command
                        && input.modifiers.shift
                        && input.key_pressed(egui::Key::S),
                    input.modifiers.command
                        && !input.modifiers.shift
                        && input.key_pressed(egui::Key::S),
                    input.key_pressed(egui::Key::Space),
                    input.key_pressed(egui::Key::F5),
                    input.key_pressed(egui::Key::F7),
                    input.key_pressed(egui::Key::F9),
                    input.key_pressed(egui::Key::F6),
                )
            })
        };
        if shortcuts.0 {
            self.open_project_dialog(frame);
        }
        if shortcuts.1 {
            self.save_project(frame, true);
        } else if shortcuts.2 {
            self.save_project(frame, false);
        }
        if shortcuts.3 {
            if self.playing {
                self.send_command(AudioCommand::Pause);
            } else {
                self.send_command(AudioCommand::Play);
            }
        }
        if shortcuts.4 {
            self.active_view = ActiveView::Arrangement;
        }
        if shortcuts.5 {
            self.active_view = ActiveView::PianoRoll;
        }
        if shortcuts.6 {
            self.active_view = ActiveView::Mixer;
        }
        if shortcuts.7 {
            self.active_view = ActiveView::Timeline;
        }

        // Drag & Drop WAV files
        let dropped_files = ui.ctx().input(|i| i.raw.dropped_files.clone());
        for file in dropped_files {
            let path = file.path().to_path_buf();
            if path.exists() {
                self.load_wav_from_path(path);
                break;
            }
        }

        if self.playing || self.meter_l > 0.001 || self.meter_r > 0.001 {
            ui.ctx().request_repaint();
        }

        // --- TOP PANEL: Audio Device Status & Master Summary ---
        egui::Panel::top("top_bar").show(ui, |ui| {
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::Image::new(&self.oxide_icon).fit_to_exact_size(egui::vec2(48.0, 48.0)),
                );
                ui.heading("OXIDE");
                ui.add_space(8.0);

                if let Some(engine) = &self.engine {
                    ui.label(format!("Device: {}", engine.device_name));
                    ui.add_space(8.0);
                    ui.label(format!("Rate: {} Hz", engine.sample_rate));
                    ui.add_space(8.0);
                    ui.label(format!("Channels: {}", engine.channels));
                } else if let Some(err) = &self.engine_error {
                    ui.colored_label(egui::Color32::RED, format!("Audio Error: {err}"));
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "Active Voices: {} / 32",
                            self.telemetry.active_voices
                        ))
                        .color(if self.telemetry.active_voices > 0 {
                            egui::Color32::from_rgb(0, 240, 180)
                        } else {
                            egui::Color32::from_rgb(160, 170, 180)
                        }),
                    );
                });
            });
            ui.horizontal(|ui| {
                ui.menu_button("File", |ui| {
                    if ui.button("Open Project…   Ctrl+O").clicked() {
                        self.open_project_dialog(frame);
                        ui.close();
                    }
                    if ui.button("Save Project   Ctrl+S").clicked() {
                        self.save_project(frame, false);
                        ui.close();
                    }
                    if ui.button("Save Project As…   Ctrl+Shift+S").clicked() {
                        self.save_project(frame, true);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Export WAV Mixdown…").clicked() {
                        self.export_wav_dialog(frame);
                        ui.close();
                    }
                    ui.separator();
                    ui.label("Project path (chooser fallback):");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.project_path_input)
                            .desired_width(300.0)
                            .hint_text("/path/to/session.oxide"),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Open Path").clicked() {
                            self.open_project_from_path();
                            ui.close();
                        }
                        if ui.button("Save to Path").clicked() {
                            self.save_project_to_path();
                            ui.close();
                        }
                    });
                    ui.separator();
                    ui.label("WAV output path (44.1 kHz, stereo, 16-bit PCM):");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.export_path_input)
                            .desired_width(300.0)
                            .hint_text("/path/to/mixdown.wav"),
                    );
                    if ui.button("Render WAV to Path").clicked() {
                        self.export_wav_to_path();
                        ui.close();
                    }
                });
                ui.separator();
                ui.label(
                    self.project_path
                        .as_ref()
                        .and_then(|path| path.file_name())
                        .and_then(|name| name.to_str())
                        .unwrap_or("Untitled Project"),
                );
                if let Some(message) = &self.project_status_message {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let color = if self.project_dirty {
                            egui::Color32::from_rgb(240, 180, 90)
                        } else {
                            egui::Color32::from_rgb(150, 195, 205)
                        };
                        ui.label(egui::RichText::new(message).small().color(color));
                    });
                }
                if let Some(message) = &self.export_status_message {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(message)
                                .small()
                                .color(egui::Color32::from_rgb(130, 205, 235)),
                        );
                    });
                }
            });
            ui.add_space(3.0);
        });

        // --- CENTRAL PANEL ---
        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_space(3.0);

            // Drag-and-drop visual hover feedback
            let is_hovering_file = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
            if is_hovering_file {
                ui.group(|ui| {
                    ui.colored_label(
                        egui::Color32::from_rgb(0, 220, 180),
                        "📂 Drop your WAV file here to load into timeline!",
                    );
                });
                ui.add_space(3.0);
            }

            // 1. MASTER TRANSPORT & CLOCK BAR
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    // Play / Pause
                    let play_text = if self.playing { "⏸ Pause" } else { "▶ Play" };
                    let play_color = if self.playing {
                        egui::Color32::from_rgb(210, 160, 30)
                    } else {
                        egui::Color32::from_rgb(35, 180, 85)
                    };

                    if ui
                        .add_sized([85.0, 30.0], egui::Button::new(play_text).fill(play_color))
                        .clicked()
                    {
                        if self.playing {
                            self.send_command(AudioCommand::Pause);
                        } else {
                            self.send_command(AudioCommand::Play);
                        }
                    }

                    // Stop
                    if ui.add_sized([65.0, 30.0], egui::Button::new("⏹ Stop")).clicked() {
                        self.send_command(AudioCommand::Stop);
                    }

                    // Loop
                    let loop_color = if self.looping {
                        egui::Color32::from_rgb(45, 120, 215)
                    } else {
                        egui::Color32::from_rgb(55, 55, 60)
                    };
                    if ui
                        .add_sized([75.0, 30.0], egui::Button::new("🔁 Loop").fill(loop_color))
                        .clicked()
                    {
                        self.looping = !self.looping;
                        self.send_command(AudioCommand::SetLooping(self.looping));
                        self.mark_project_modified();
                    }

                    ui.separator();

                    // --- Digital Musical Time Counter Display ---
                    let m_time = self.clock.frame_to_musical_time(self.telemetry.playhead_frame);
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(m_time.format_bar_beat())
                                    .font(egui::FontId::monospace(16.0))
                                    .color(egui::Color32::from_rgb(0, 230, 190)),
                            );
                            ui.separator();
                            ui.label(
                                egui::RichText::new(m_time.format_timecode())
                                    .font(egui::FontId::monospace(13.0))
                                    .color(egui::Color32::from_rgb(180, 210, 230)),
                            );
                        });
                    });

                    ui.separator();

                    // --- Tempo / BPM & Tap Tempo ---
                    ui.label("BPM:");
                    let bpm_drag = egui::DragValue::new(&mut self.bpm)
                        .speed(0.5)
                        .range(30.0..=300.0)
                        .suffix(" BPM");
                    if ui.add(bpm_drag).changed() {
                        self.clock.bpm = self.bpm;
                        self.send_command(AudioCommand::SetBpm(self.bpm));
                        self.sync_synth_params();
                    }

                    if ui.button("TAP").clicked() {
                        self.handle_tap_tempo();
                    }

                    ui.separator();
                    ui.label(format!("{}/{}", self.time_sig_num, self.time_sig_den));

                    ui.separator();

                    // --- Metronome Controls ---
                    let metronome_color = if self.metronome_enabled {
                        if self.playing && self.telemetry.is_downbeat {
                            egui::Color32::from_rgb(0, 240, 200)
                        } else if self.playing && self.telemetry.sixteenth == 1 {
                            egui::Color32::from_rgb(230, 190, 40)
                        } else {
                            egui::Color32::from_rgb(40, 130, 220)
                        }
                    } else {
                        egui::Color32::from_rgb(55, 55, 60)
                    };

                    if ui
                        .add_sized(
                            [80.0, 30.0],
                            egui::Button::new("🔔 Click").fill(metronome_color),
                        )
                        .clicked()
                    {
                        self.metronome_enabled = !self.metronome_enabled;
                        self.send_command(AudioCommand::SetMetronome(self.metronome_enabled));
                        self.mark_project_modified();
                    }

                    // Mute
                    let mute_text = if self.muted { "🔇 Muted" } else { "🔊 Mute" };
                    if ui.selectable_label(self.muted, mute_text).clicked() {
                        self.muted = !self.muted;
                        self.send_command(AudioCommand::Mute(self.muted));
                        self.mark_project_modified();
                    }
                });
            });

            ui.add_space(4.0);

            // 2. VIEW SELECTOR TABS
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(
                        self.active_view == ActiveView::Arrangement,
                        "🎼 Playlist  F5",
                    )
                    .clicked()
                {
                    self.active_view = ActiveView::Arrangement;
                }
                if ui
                    .selectable_label(
                        self.active_view == ActiveView::PianoRoll,
                        "🎹 Piano Roll  F7",
                    )
                    .clicked()
                {
                    self.active_view = ActiveView::PianoRoll;
                }
                if ui
                    .selectable_label(
                        self.active_view == ActiveView::Mixer,
                        "🎛 Mixer  F9",
                    )
                    .clicked()
                {
                    self.active_view = ActiveView::Mixer;
                }
                if ui
                    .selectable_label(
                        self.active_view == ActiveView::Timeline,
                        "🌊 Audio Editor  F6",
                    )
                    .clicked()
                {
                    self.active_view = ActiveView::Timeline;
                }
                if ui
                    .selectable_label(self.active_view == ActiveView::Split, "◫ Split View")
                    .clicked()
                {
                    self.active_view = ActiveView::Split;
                }

                ui.separator();
                ui.label(
                    egui::RichText::new("⌨ Musical Typing: [A..K] = Notes, [Z/X] = Octave")
                        .small()
                        .color(egui::Color32::from_rgb(180, 200, 220)),
                );
            });

            ui.add_space(3.0);

            // 2.5 ARRANGEMENT SECTION (Phase 8: Multi-Lane Horizontal Timeline)
            if self.active_view == ActiveView::Arrangement || self.active_view == ActiveView::Split {
                ui.group(|ui| {
                    ui.horizontal(|ui| {
                        ui.heading("🎼 Multi-Lane Arrangement");
                        ui.separator();

                        // Snap Grid Dropdown
                        ui.label("Snap:");
                        egui::ComboBox::from_id_salt("arrangement_snap_combo")
                            .selected_text(self.arrangement_state.snap_grid.label())
                            .width(105.0)
                            .show_ui(ui, |ui| {
                                for snap in SnapGrid::ALL {
                                    if ui
                                        .selectable_value(
                                            &mut self.arrangement_state.snap_grid,
                                            snap,
                                            snap.label(),
                                        )
                                        .clicked()
                                    {}
                                }
                            });

                        // Zoom Controls
                        ui.separator();
                        ui.label("Zoom:");
                        if ui.button("➖").clicked() {
                            self.arrangement_state.beat_width =
                                (self.arrangement_state.beat_width - 4.0).max(12.0);
                        }
                        if ui.button("➕").clicked() {
                            self.arrangement_state.beat_width =
                                (self.arrangement_state.beat_width + 4.0).min(80.0);
                        }
                        if ui.button("Reset").clicked() {
                            self.arrangement_state.beat_width = 26.0;
                        }

                        // Total Bars Selection
                        ui.separator();
                        ui.label("Bars:");
                        for &bars in &[8, 16, 32] {
                            if ui
                                .selectable_label(self.arrangement.total_bars == bars, format!("{bars}b"))
                                .clicked()
                            {
                                self.arrangement.total_bars = bars;
                                self.sync_arrangement_with_engine();
                            }
                        }

                        // Loop Region Toggle
                        ui.separator();
                        let mut loop_en = self.arrangement.loop_enabled;
                        if ui.checkbox(&mut loop_en, "Loop:").changed() {
                            self.arrangement.loop_enabled = loop_en;
                            self.sync_arrangement_with_engine();
                        }
                        if loop_en {
                            ui.label(format!(
                                "Bars {}-{}",
                                self.arrangement.loop_start_bar,
                                self.arrangement.loop_end_bar
                            ));
                        }

                        // Action Buttons
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("✨ Load Demo Song").clicked() {
                                let sr = self.engine.as_ref().map(|e| e.sample_rate).unwrap_or(44100);
                                self.arrangement = Arrangement::create_demo_project(sr);
                                self.sync_arrangement_with_engine();
                                self.arrangement_status_message =
                                    Some("Loaded 16-bar multi-track demo arrangement.".to_string());
                            }

                            if let Some(clip_id) = self.arrangement_state.selected_clip_id {
                                if ui.button("🗑 Delete").clicked() {
                                    self.arrangement.remove_clip(clip_id);
                                    self.arrangement_state.selected_clip_id = None;
                                    self.sync_arrangement_with_engine();
                                    self.arrangement_status_message = Some("Clip deleted.".to_string());
                                }
                                if ui.button("⎘ Duplicate").clicked() {
                                    if let Some(new_id) = self.arrangement.duplicate_clip(clip_id) {
                                        self.arrangement_state.selected_clip_id = Some(new_id);
                                        self.sync_arrangement_with_engine();
                                        self.arrangement_status_message =
                                            Some("Clip duplicated.".to_string());
                                    }
                                }
                                if let Some(clip) = self.arrangement.find_clip(clip_id) {
                                    if clip.kind == ArrangementClipKind::Midi {
                                        if ui.button("✏ Edit in Piano Roll").clicked() {
                                            if let Some(midi) = &clip.midi_clip {
                                                self.active_midi_clip = midi.clone();
                                                self.editing_arrangement_clip_id = Some(clip.id);
                                                self.active_view = ActiveView::PianoRoll;
                                                self.load_current_midi_clip_into_engine();
                                            }
                                        }
                                    }
                                }
                            }

                            if ui.button("➕ Add MIDI Clip").clicked() {
                                let new_midi = MidiClip::new("New Synth Pattern", 16.0);
                                let cur_beat = (self.telemetry.playhead_frame as f64
                                    / self.clock.frames_per_beat())
                                .floor();
                                let snapped_beat = self.arrangement_state.snap_grid.snap(cur_beat);
                                let new_id = self.arrangement.add_clip(ArrangementClip::new_midi(
                                    0,
                                    "Synth Pattern",
                                    1, // Track 1: Synth Lead
                                    snapped_beat,
                                    new_midi,
                                    (0, 210, 220),
                                ));
                                self.arrangement_state.selected_clip_id = Some(new_id);
                                self.sync_arrangement_with_engine();
                                self.arrangement_status_message =
                                    Some("Added new MIDI clip to Track 1.".to_string());
                            }

                            if ui.button("➕ Add Beat Loop").clicked() {
                                let sr = self.engine.as_ref().map(|e| e.sample_rate).unwrap_or(44100);
                                let demo_audio = Arc::new(AudioClip::generate_demo_loop(sr));
                                let cur_beat = (self.telemetry.playhead_frame as f64
                                    / self.clock.frames_per_beat())
                                .floor();
                                let snapped_beat = self.arrangement_state.snap_grid.snap(cur_beat);
                                let new_id = self.arrangement.add_clip(ArrangementClip::new_audio(
                                    0,
                                    "Drum Loop",
                                    0, // Track 0: Drums & Audio
                                    snapped_beat,
                                    16.0,
                                    demo_audio,
                                    (240, 140, 40),
                                ));
                                self.arrangement_state.selected_clip_id = Some(new_id);
                                self.sync_arrangement_with_engine();
                                self.arrangement_status_message =
                                    Some("Added Drum Loop to Track 0.".to_string());
                            }
                        });
                    });

                    if let Some(msg) = &self.arrangement_status_message {
                        ui.label(
                            egui::RichText::new(msg)
                                .small()
                                .color(egui::Color32::from_rgb(175, 205, 235)),
                        );
                    }

                    ui.add_space(2.0);

                    // Render Arrangement Scrollable Grid
                    egui::ScrollArea::horizontal()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let out = ArrangementWidget::new(
                                &mut self.arrangement,
                                &mut self.arrangement_state,
                                &self.clock,
                                &self.tracks,
                                &mut self.track_strips,
                                self.telemetry.playhead_frame,
                            )
                            .show(ui);

                            if let Some(seek_frame) = out.seek_target_frame {
                                self.send_command(AudioCommand::Seek(seek_frame));
                                self.mark_project_modified();
                            }
                            if let Some(clip_id) = out.selected_clip_id {
                                self.arrangement_state.selected_clip_id = Some(clip_id);
                            }
                            if let Some(clip_id) = out.open_editor_clip_id {
                                let clip_info = self.arrangement.find_clip(clip_id).map(|c| {
                                    (
                                        c.kind,
                                        c.name.clone(),
                                        c.midi_clip.clone(),
                                        c.audio_clip.clone(),
                                    )
                                });
                                if let Some((kind, name, midi_opt, audio_opt)) = clip_info {
                                    match kind {
                                        ArrangementClipKind::Midi => {
                                            if let Some(midi) = midi_opt {
                                                self.active_midi_clip = midi;
                                                self.editing_arrangement_clip_id = Some(clip_id);
                                                self.active_view = ActiveView::PianoRoll;
                                                self.load_current_midi_clip_into_engine();
                                                self.arrangement_status_message = Some(format!(
                                                    "Opened '{name}' in Piano Roll."
                                                ));
                                            }
                                        }
                                        ArrangementClipKind::Audio => {
                                            if let Some(audio) = audio_opt {
                                                self.active_clip = Some((*audio).clone());
                                                self.active_view = ActiveView::Timeline;
                                                self.load_current_clip_into_engine();
                                                self.arrangement_status_message = Some(format!(
                                                    "Inspecting '{name}' in Waveform Timeline."
                                                ));
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(clip_id) = out.delete_clip_id {
                                self.arrangement.remove_clip(clip_id);
                                if self.arrangement_state.selected_clip_id == Some(clip_id) {
                                    self.arrangement_state.selected_clip_id = None;
                                }
                                self.sync_arrangement_with_engine();
                                self.arrangement_status_message = Some("Clip deleted.".to_string());
                            }
                            if out.modified {
                                self.sync_arrangement_with_engine();
                            }
                        });
                });

                ui.add_space(4.0);
            }

            // 3. PIANO ROLL SECTION
            if self.active_view == ActiveView::PianoRoll {
                ui.group(|ui| {
                    // MIDI Toolbar
                    ui.horizontal(|ui| {
                        ui.heading("MIDI Clip Editor");
                        ui.separator();
                        if ui.button("Import MIDI...").clicked() {
                            self.open_midi_dialog(frame);
                        }
                        if ui.button("Export MIDI...").clicked() {
                            self.export_midi_dialog(frame);
                        }
                        ui.separator();

                        // Snap Grid Dropdown
                        ui.label("Snap:");
                        let snap_options = [
                            ("1/32 Beat", 0.125),
                            ("1/16 Beat", 0.25),
                            ("1/8 Beat", 0.5),
                            ("1/4 Beat", 1.0),
                            ("1 Bar", 4.0),
                        ];
                        for &(label, grid_val) in &snap_options {
                            let selected =
                                (self.piano_roll_state.snap_grid - grid_val).abs() < 1e-4;
                            if ui.selectable_label(selected, label).clicked() {
                                self.piano_roll_state.snap_grid = grid_val;
                            }
                        }

                        ui.separator();

                        // Clip Length
                        ui.label("Length:");
                        let length_options = [
                            ("1 Bar", 4.0),
                            ("2 Bars", 8.0),
                            ("4 Bars", 16.0),
                            ("8 Bars", 32.0),
                        ];
                        for &(lbl, len_beats) in &length_options {
                            let selected =
                                (self.active_midi_clip.length_beats - len_beats).abs() < 1e-4;
                            if ui.selectable_label(selected, lbl).clicked() {
                                self.active_midi_clip.set_length_beats(len_beats);
                                self.mark_project_modified();
                                self.load_current_midi_clip_into_engine();
                            }
                        }

                        ui.separator();

                        // Quantize Button
                        if ui.button("⏱ Quantize").clicked() {
                            let grid = self.piano_roll_state.snap_grid;
                            self.active_midi_clip.quantize(grid);
                            self.mark_project_modified();
                            self.load_current_midi_clip_into_engine();
                            self.midi_status_message =
                                Some(format!("Quantized notes to {} beat grid.", grid));
                        }

                        // Transpose Buttons
                        if ui.button("▼ -1 Oct").clicked() {
                            self.active_midi_clip.transpose(-12);
                            self.mark_project_modified();
                            self.load_current_midi_clip_into_engine();
                            self.midi_status_message =
                                Some("Transposed -1 Octave (-12 st).".to_string());
                        }
                        if ui.button("▽ -1 St").clicked() {
                            self.active_midi_clip.transpose(-1);
                            self.mark_project_modified();
                            self.load_current_midi_clip_into_engine();
                        }
                        if ui.button("△ +1 St").clicked() {
                            self.active_midi_clip.transpose(1);
                            self.mark_project_modified();
                            self.load_current_midi_clip_into_engine();
                        }
                        if ui.button("▲ +1 Oct").clicked() {
                            self.active_midi_clip.transpose(12);
                            self.mark_project_modified();
                            self.load_current_midi_clip_into_engine();
                            self.midi_status_message =
                                Some("Transposed +1 Octave (+12 st).".to_string());
                        }

                        // Duplicate & Reset Actions
                        ui.separator();
                        if ui.button("⎘ 2x Loop").clicked() {
                            self.active_midi_clip.duplicate_loop();
                            self.mark_project_modified();
                            self.load_current_midi_clip_into_engine();
                            self.midi_status_message = Some("Duplicated loop length.".to_string());
                        }
                        if ui.button("✨ Demo Arp").clicked() {
                            self.active_midi_clip = MidiClip::generate_demo_arpeggio();
                            self.mark_project_modified();
                            self.load_current_midi_clip_into_engine();
                            self.midi_status_message =
                                Some("Loaded demo C-Minor arpeggio.".to_string());
                        }
                        if ui.button("🗑 Clear").clicked() {
                            self.active_midi_clip.clear();
                            self.mark_project_modified();
                            self.load_current_midi_clip_into_engine();
                            self.midi_status_message = Some("Cleared all notes.".to_string());
                        }

                        ui.separator();
                        ui.label(format!("Notes: {}", self.active_midi_clip.notes.len()));

                        // Keyboard octave readout & selector
                        ui.separator();
                        ui.label(format!("Typing Octave: {}", self.keyboard_octave));
                        if ui.small_button("-").clicked() {
                            self.keyboard_octave = (self.keyboard_octave - 1).clamp(1, 7);
                        }
                        if ui.small_button("+").clicked() {
                            self.keyboard_octave = (self.keyboard_octave + 1).clamp(1, 7);
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label("MIDI path:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.midi_path_input)
                                .desired_width(320.0)
                                .hint_text("/path/to/file.mid"),
                        );
                        if ui.button("Import Path").clicked() {
                            self.import_midi_from_path();
                        }
                        if ui.button("Export Path").clicked() {
                            self.export_midi_to_path();
                        }
                    });

                    if let Some(msg) = &self.midi_status_message {
                        ui.label(
                            egui::RichText::new(msg)
                                .small()
                                .color(egui::Color32::from_rgb(170, 215, 235)),
                        );
                    }

                    ui.add_space(2.0);

                    // Piano Roll Canvas Widget
                    let playhead_beat = if self.playing {
                        Some(self.telemetry.total_beats)
                    } else {
                        None
                    };

                    let out = PianoRollWidget::new(
                        &mut self.active_midi_clip,
                        &mut self.piano_roll_state,
                        playhead_beat,
                    )
                    .show(ui);

                    if let Some(pitch) = out.audition_note_on {
                        self.send_command(AudioCommand::LiveNoteOn {
                            pitch,
                            velocity: 105,
                        });
                    }
                    if let Some(pitch) = out.audition_note_off {
                        self.send_command(AudioCommand::LiveNoteOff { pitch });
                    }
                    if out.clip_modified {
                        self.mark_project_modified();
                        self.load_current_midi_clip_into_engine();
                        if let Some(clip_id) = self.editing_arrangement_clip_id {
                            if let Some(arr_clip) = self.arrangement.find_clip_mut(clip_id) {
                                arr_clip.midi_clip = Some(self.active_midi_clip.clone());
                                self.sync_arrangement_with_engine();
                            }
                        }
                    }
                });

                ui.add_space(4.0);
            }

            // 4. MIXER CONSOLE SECTION (Phase 7: Full Multi-Track Mixer)
            if self.active_view == ActiveView::Mixer || self.active_view == ActiveView::Split {
                ui.group(|ui| {
                    ui.horizontal(|ui| {
                        ui.heading("🎛 Multi-Track Mixer Console");
                        ui.separator();
                        ui.label(
                            egui::RichText::new(
                                "Phase 7: 4-Track Channel Strips with Stereo Pan, Mute, Solo & LED Meters",
                            )
                            .small()
                            .color(egui::Color32::from_rgb(160, 200, 220)),
                        );
                    });

                    ui.add_space(3.0);

                    let action = MixerConsole::new(
                        &self.tracks,
                        &mut self.track_strips,
                        &mut self.track_effects,
                        &mut self.volume,
                        self.meter_l,
                        self.meter_r,
                        &mut self.muted,
                    )
                    .show(ui);

                    // Process Mixer User Interactions
                    if let Some((idx, vol)) = action.volume_changed {
                        self.send_command(AudioCommand::SetTrackVolume {
                            track_idx: idx,
                            volume: vol,
                        });
                        self.sync_synth_params();
                    }
                    if let Some((idx, pan)) = action.pan_changed {
                        self.send_command(AudioCommand::SetTrackPan {
                            track_idx: idx,
                            pan,
                        });
                        self.sync_synth_params();
                    }
                    if let Some((idx, muted)) = action.mute_toggled {
                        self.send_command(AudioCommand::SetTrackMute {
                            track_idx: idx,
                            muted,
                        });
                        self.mark_project_modified();
                    }
                    if let Some((idx, soloed)) = action.solo_toggled {
                        self.send_command(AudioCommand::SetTrackSolo {
                            track_idx: idx,
                            soloed,
                        });
                        self.mark_project_modified();
                    }
                    for (track_idx, config) in action.effects_changed.into_iter().enumerate() {
                        if let Some(config) = config {
                            self.send_command(AudioCommand::SetTrackEffects {
                                track_idx,
                                config,
                            });
                            self.mark_project_modified();
                        }
                    }
                    if let Some(m_vol) = action.master_volume_changed {
                        self.send_command(AudioCommand::SetVolume(m_vol));
                        self.sync_synth_params();
                    }
                    if let Some(m_muted) = action.master_mute_toggled {
                        self.send_command(AudioCommand::Mute(m_muted));
                        self.mark_project_modified();
                    }
                });

                ui.add_space(4.0);
            }

            // 5. TIMELINE & AUDIO CLIP SECTION
            if self.active_view == ActiveView::Timeline {
                ui.group(|ui| {
                    ui.horizontal(|ui| {
                        ui.heading("Audio Clip Timeline");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("📂 Open WAV File...").clicked() {
                                self.open_wav_dialog(frame);
                            }
                            if ui.button("⚡ Reload Demo Loop").clicked() {
                                let sr =
                                    self.engine.as_ref().map(|e| e.sample_rate).unwrap_or(44100);
                                self.active_clip = Some(AudioClip::generate_demo_loop(sr));
                                self.mark_project_modified();
                                self.clip_status_message =
                                    Some("Loaded demo 120 BPM drum & synth loop.".to_string());
                                self.load_current_clip_into_engine();
                            }
                            if ui.button("✖ Clear Clip").clicked() {
                                self.active_clip = None;
                                self.send_command(AudioCommand::UnloadClip);
                                self.clip_status_message = Some("Clip unloaded.".to_string());
                                self.mark_project_modified();
                            }
                        });
                    });

                    // Path input
                    ui.horizontal(|ui| {
                        ui.label("Path / Drag & Drop:");
                        let text_edit = egui::TextEdit::singleline(&mut self.path_input)
                            .hint_text("/path/to/audio.wav (or drag file here)")
                            .desired_width(320.0);
                        let res = ui.add(text_edit);

                        if ui.button("Load Path").clicked()
                            || (res.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        {
                            let trimmed = self.path_input.trim();
                            if !trimmed.is_empty() {
                                let expanded = if trimmed.starts_with("~/") {
                                    if let Ok(home) = std::env::var("HOME") {
                                        format!("{home}/{}", &trimmed[2..])
                                    } else {
                                        trimmed.to_string()
                                    }
                                } else {
                                    trimmed.to_string()
                                };
                                self.load_wav_from_path(PathBuf::from(expanded));
                            }
                        }
                    });

                    if let Some(msg) = &self.clip_status_message {
                        ui.label(
                            egui::RichText::new(msg)
                                .small()
                                .color(egui::Color32::from_rgb(180, 205, 230)),
                        );
                    }

                    ui.add_space(2.0);

                    // Render Timeline Waveform with Musical Clock Grid
                    if let Some(clip) = &self.active_clip {
                        let (_, seek_target) =
                            TimelineView::new(clip, self.telemetry.playhead_frame)
                                .clock(&self.clock)
                                .height(110.0)
                                .show(ui);

                        if let Some(target_frame) = seek_target {
                            self.send_command(AudioCommand::Seek(target_frame));
                            self.mark_project_modified();
                        }
                    } else {
                        ui.vertical_centered(|ui| {
                            ui.add_space(25.0);
                            ui.label("No audio clip loaded. Click 'Open WAV File...', drag a WAV into the window, or enter a path.");
                            ui.add_space(25.0);
                        });
                    }
                });

                ui.add_space(4.0);
            }

            // 6. LOWER WORKSPACE: SYNTH / TONE GENERATOR & MASTER STRIP
            ui.columns(2, |cols| {
                // Column 1: Polyphonic Synthesizer & ADSR Envelope
                cols[0].group(|ui| {
                    ui.horizontal(|ui| {
                        ui.heading("PolySynth & Envelope");
                        ui.separator();
                        ui.label("Playback Source:");
                        if ui
                            .selectable_label(
                                self.playback_source == PlaybackSource::MidiSynth,
                                "MIDI Synth",
                            )
                            .clicked()
                        {
                            self.playback_source = PlaybackSource::MidiSynth;
                            self.send_command(AudioCommand::SetPlaybackSource(
                                PlaybackSource::MidiSynth,
                            ));
                            self.mark_project_modified();
                        }
                        if ui
                            .selectable_label(self.playback_source == PlaybackSource::Clip, "Clip")
                            .clicked()
                        {
                            self.playback_source = PlaybackSource::Clip;
                            self.send_command(AudioCommand::SetPlaybackSource(PlaybackSource::Clip));
                            self.mark_project_modified();
                        }
                        if ui
                            .selectable_label(
                                self.playback_source == PlaybackSource::ToneGenerator,
                                "Test Tone",
                            )
                            .clicked()
                        {
                            self.playback_source = PlaybackSource::ToneGenerator;
                            self.send_command(AudioCommand::SetPlaybackSource(
                                PlaybackSource::ToneGenerator,
                            ));
                            self.mark_project_modified();
                        }
                        if ui
                            .selectable_label(
                                self.playback_source == PlaybackSource::All,
                                "All Sources",
                            )
                            .clicked()
                        {
                            self.playback_source = PlaybackSource::All;
                            self.send_command(AudioCommand::SetPlaybackSource(PlaybackSource::All));
                            self.mark_project_modified();
                        }
                    });

                    ui.add_space(3.0);

                    // Waveform Selection
                    ui.horizontal(|ui| {
                        ui.label("Waveform:");
                        for wf in Waveform::ALL {
                            if ui
                                .selectable_label(self.synth_waveform == wf, wf.name())
                                .clicked()
                            {
                                self.synth_waveform = wf;
                                self.sync_synth_params();
                            }
                        }
                    });

                    ui.add_space(3.0);

                    // Lowpass Filter Cutoff Slider
                    ui.horizontal(|ui| {
                        ui.label(format!("Cutoff: {:.0} Hz", self.synth_cutoff));
                        let cutoff_slider =
                            egui::Slider::new(&mut self.synth_cutoff, 100.0..=18000.0)
                                .logarithmic(true)
                                .show_value(false);
                        if ui.add(cutoff_slider).changed() {
                            self.sync_synth_params();
                        }
                    });

                    ui.add_space(3.0);

                    // ADSR Envelopes
                    ui.label("ADSR Envelope:");
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(format!("A: {:.3}s", self.synth_attack));
                            let s = egui::Slider::new(&mut self.synth_attack, 0.001..=2.0)
                                .show_value(false);
                            if ui.add(s).changed() {
                                self.sync_synth_params();
                            }
                        });
                        ui.vertical(|ui| {
                            ui.label(format!("D: {:.3}s", self.synth_decay));
                            let s = egui::Slider::new(&mut self.synth_decay, 0.01..=2.0)
                                .show_value(false);
                            if ui.add(s).changed() {
                                self.sync_synth_params();
                            }
                        });
                        ui.vertical(|ui| {
                            ui.label(format!("S: {:.2}", self.synth_sustain));
                            let s = egui::Slider::new(&mut self.synth_sustain, 0.0..=1.0)
                                .show_value(false);
                            if ui.add(s).changed() {
                                self.sync_synth_params();
                            }
                        });
                        ui.vertical(|ui| {
                            ui.label(format!("R: {:.3}s", self.synth_release));
                            let s = egui::Slider::new(&mut self.synth_release, 0.01..=3.0)
                                .show_value(false);
                            if ui.add(s).changed() {
                                self.sync_synth_params();
                            }
                        });
                    });

                    ui.add_space(3.0);
                    ui.horizontal(|ui| {
                        if ui.button("Reset Default ADSR").clicked() {
                            self.synth_attack = 0.01;
                            self.synth_decay = 0.15;
                            self.synth_sustain = 0.6;
                            self.synth_release = 0.25;
                            self.synth_cutoff = 4500.0;
                            self.sync_synth_params();
                        }
                        if ui.button("Pluck Preset").clicked() {
                            self.synth_attack = 0.005;
                            self.synth_decay = 0.20;
                            self.synth_sustain = 0.1;
                            self.synth_release = 0.15;
                            self.synth_cutoff = 3500.0;
                            self.synth_waveform = Waveform::Saw;
                            self.sync_synth_params();
                        }
                        if ui.button("Pad Preset").clicked() {
                            self.synth_attack = 0.35;
                            self.synth_decay = 0.8;
                            self.synth_sustain = 0.75;
                            self.synth_release = 1.2;
                            self.synth_cutoff = 2200.0;
                            self.synth_waveform = Waveform::Triangle;
                            self.sync_synth_params();
                        }
                    });
                });

                // Column 2: Master Output Strip with Peak Meter
                cols[1].group(|ui| {
                    ui.heading("Master Output");
                    ui.add_space(4.0);

                    ui.horizontal(|ui| {
                        // Peak Meter
                        ui.add(
                            PeakMeter::new(self.meter_l, self.meter_r)
                                .size(egui::vec2(36.0, 140.0)),
                        );

                        ui.add_space(16.0);

                        // Vertical Master Volume Fader
                        ui.vertical(|ui| {
                            let db = if self.volume > 1e-4 {
                                20.0 * self.volume.log10()
                            } else {
                                -60.0
                            };
                            ui.label(format!("Gain: {:.1} dB", db));

                            let fader = egui::Slider::new(&mut self.volume, 0.0..=1.0)
                                .vertical()
                                .show_value(false);

                            if ui.add_sized([28.0, 95.0], fader).changed() {
                                self.send_command(AudioCommand::SetVolume(self.volume));
                                self.sync_synth_params();
                            }

                            if ui.button("Reset (0dB)").clicked() {
                                self.volume = 0.5;
                                self.send_command(AudioCommand::SetVolume(0.5));
                                self.sync_synth_params();
                            }
                        });

                        ui.add_space(16.0);

                        // Metronome volume fader
                        ui.vertical(|ui| {
                            ui.label("Click Vol");
                            let click_fader =
                                egui::Slider::new(&mut self.metronome_volume, 0.0..=1.0)
                                    .vertical()
                                    .show_value(false);
                            if ui.add_sized([28.0, 95.0], click_fader).changed() {
                                self.send_command(AudioCommand::SetMetronomeVolume(
                                    self.metronome_volume,
                                ));
                                self.mark_project_modified();
                            }
                        });

                        ui.add_space(16.0);

                        // Tone generator test frequency
                        ui.vertical(|ui| {
                            ui.label("Test Tone");
                            let freq_slider =
                                egui::Slider::new(&mut self.frequency, 40.0..=2000.0)
                                    .vertical()
                                    .logarithmic(true)
                                    .show_value(false);
                            if ui.add_sized([28.0, 95.0], freq_slider).changed() {
                                self.send_command(AudioCommand::SetFrequency(self.frequency));
                            }
                            ui.label(format!("{:.0}Hz", self.frequency));
                        });
                    });
                });
            });
        });

        if self.pending_project_open.is_some() {
            let mut window_open = true;
            let mut discard_and_open = false;
            let mut cancel = false;
            egui::Window::new("Discard Unsaved Changes?")
                .collapsible(false)
                .resizable(false)
                .open(&mut window_open)
                .show(ui.ctx(), |ui| {
                    ui.label("Opening another project will replace the current session.");
                    ui.horizontal(|ui| {
                        if ui.button("Discard and Open").clicked() {
                            discard_and_open = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if discard_and_open {
                match self.pending_project_open.take() {
                    Some(PendingProjectOpen::FileDialog) => self.start_open_project_dialog(frame),
                    Some(PendingProjectOpen::DirectPath) => self.start_open_project_from_path(),
                    None => {}
                }
            } else if cancel || !window_open {
                self.pending_project_open = None;
                self.project_status_message = Some("Unsaved changes · Ctrl+S to save".to_string());
            }
        }

        if self.has_pending_file_operation() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
    }
}
