use crate::audio::{
    Arrangement, ArrangementClip, ArrangementClipKind, AudioClip, AudioCommand, AudioEngine,
    AudioEngineHandle, AudioTelemetry, DawSettings, EffectPluginKind, FilterType, FluxSamplerState,
    InstrumentConfig, InstrumentSample, MAX_TRACKS, MidiClip, PlaybackSource, PluginKind,
    SamplePlaybackMode, SnapGrid, TrackChannelStrip, TrackEffectsConfig, TrackMetadata,
    TransportClock, Waveform, compile_midi_events,
    pattern::MidiPattern,
    project::{LoadedProject, ProjectCapture, ProjectSnapshot},
    render::{OfflineRenderConfig, render_to_mp3, render_to_wav},
};
use crate::ui::icons::{IconName, IconSet};
use crate::ui::widgets::flux_sampler::{FluxSamplerUiState, show_flux_sampler_editor};
use crate::ui::widgets::{
    ArrangementState, ArrangementWidget, MixerConsole, PianoRollState, PianoRollWidget,
    SidebarDragPayload, TimelineView, serum_adsr_screen, serum_filter_screen, serum_knob,
    serum_wave_screen,
};
use crate::update::{self, InstallUpdateResult, UpdateRelease};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveView {
    Arrangement,
    Pattern,
    PianoRoll,
    Timeline,
    Mixer,
    Settings,
}

#[derive(Clone, Copy)]
enum PendingProjectOpen {
    FileDialog,
    DirectPath,
    NewProject,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum FileDialogKind {
    #[default]
    AudioFile,
    DrumkitFolder,
}

#[derive(Clone, Copy)]
enum PatternAudioFormat {
    Wav,
    Mp3,
}

#[derive(Clone)]
enum PluginPickerTarget {
    AddEmpty {
        pattern_id: u64,
        track_idx: usize,
    },
    AddCurrent {
        pattern_id: u64,
        track_idx: usize,
        midi_clip: MidiClip,
    },
    CreatePatternFromCurrent {
        pattern_name: String,
        track_idx: usize,
        midi_clip: MidiClip,
    },
    Replace {
        pattern_id: u64,
        part_idx: usize,
    },
}

fn sidebar_drag_row(
    ui: &mut egui::Ui,
    icons: &IconSet,
    drag_id: egui::Id,
    payload: SidebarDragPayload,
    icon: IconName,
    label: &str,
    hover_text: &str,
) -> egui::InnerResponse<egui::Response> {
    let egui::InnerResponse { inner, response } = ui.dnd_drag_source(drag_id, payload, |ui| {
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 24.0),
            egui::Sense::click_and_drag(),
        );
        let dragged = ui.ctx().is_being_dragged(drag_id);
        let painter = ui.painter();
        painter.rect_filled(
            rect,
            4.0,
            if dragged {
                egui::Color32::from_rgb(0, 100, 120)
            } else if response.hovered() {
                egui::Color32::from_rgb(45, 50, 60)
            } else {
                egui::Color32::from_rgb(35, 38, 45)
            },
        );
        painter.rect_stroke(
            rect,
            4.0,
            egui::Stroke::new(1.0, egui::Color32::from_rgb(60, 65, 75)),
            egui::StrokeKind::Inside,
        );

        let icon_size = IconName::size(&icon) as f32;
        let icon_rect = egui::Rect::from_min_size(
            rect.min + egui::vec2(8.0, (rect.height() - icon_size) / 2.0),
            egui::vec2(icon_size, icon_size),
        );
        painter.image(
            icons.get(icon).id(),
            icon_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        painter.with_clip_rect(rect.shrink2(egui::vec2(34.0, 1.0))).text(
            rect.min + egui::vec2(34.0, 4.0),
            egui::Align2::LEFT_TOP,
            label,
            egui::FontId::proportional(12.0),
            egui::Color32::from_rgb(200, 220, 240),
        );
        response
    });
    egui::InnerResponse::new(inner, response.on_hover_text(hover_text))
}

fn is_supported_audio_file(path: &std::path::Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| {
                ext.eq_ignore_ascii_case("wav")
                    || ext.eq_ignore_ascii_case("wave")
                    || ext.eq_ignore_ascii_case("mp3")
            })
}

fn read_drumkit_dir(dir: &std::path::Path) -> std::io::Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut subfolders = Vec::new();
    let mut audio_files = Vec::new();

    for entry in std::fs::read_dir(dir)? {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let is_hidden = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| name.starts_with('.'));
        if is_hidden {
            continue;
        }
        if path.is_dir() {
            subfolders.push(path);
        } else if is_supported_audio_file(&path) {
            audio_files.push(path);
        }
    }

    let sort_by_name = |a: &PathBuf, b: &PathBuf| {
        let a_name = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let b_name = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
        a_name
            .to_ascii_lowercase()
            .cmp(&b_name.to_ascii_lowercase())
            .then_with(|| a.file_name().cmp(&b.file_name()))
    };
    subfolders.sort_by(sort_by_name);
    audio_files.sort_by(sort_by_name);

    Ok((subfolders, audio_files))
}

fn render_drumkit_folder_contents(
    ui: &mut egui::Ui,
    icons: &IconSet,
    folder_path: &std::path::Path,
    depth: usize,
    audio_file_to_preview: &mut Option<PathBuf>,
    audio_file_to_load: &mut Option<PathBuf>,
) {
    const MAX_DRUMKIT_DEPTH: usize = 16;
    if depth >= MAX_DRUMKIT_DEPTH {
        return;
    }

    match read_drumkit_dir(folder_path) {
        Ok((subfolders, audio_files)) => {
            if subfolders.is_empty() && audio_files.is_empty() {
                ui.label(
                    egui::RichText::new("  (empty folder)")
                        .small()
                        .italics()
                        .color(egui::Color32::from_rgb(80, 90, 100)),
                );
                return;
            }

            for subfolder in subfolders {
                let subfolder_name = subfolder
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Unknown Folder");
                let id = ui.make_persistent_id(("sidebar_drumkit_subfolder", &subfolder));
                let mut state =
                    egui::collapsing_header::CollapsingState::load_with_default_open(
                        ui.ctx(),
                        id,
                        false,
                    );

                let header_response = ui.horizontal(|ui| {
                    state.show_toggle_button(ui, egui::collapsing_header::paint_default_icon);
                    icons.show(ui, IconName::Folder);
                    let label_response = ui.add(
                        egui::Label::new(
                            egui::RichText::new(subfolder_name)
                                .small()
                                .color(egui::Color32::from_rgb(180, 200, 220)),
                        )
                        .sense(egui::Sense::click()),
                    );
                    if label_response.clicked() {
                        state.toggle(ui);
                    }
                });

                state.show_body_indented(&header_response.response, ui, |ui| {
                    render_drumkit_folder_contents(
                        ui,
                        icons,
                        &subfolder,
                        depth + 1,
                        audio_file_to_preview,
                        audio_file_to_load,
                    );
                });
            }

            for path in audio_files {
                let name = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Unknown");
                let payload = SidebarDragPayload::AudioSample {
                    path: path.clone(),
                    name: name.to_string(),
                };
                let drag_id = ui.make_persistent_id(("sidebar_audio", path.clone()));
                let response = sidebar_drag_row(
                    ui,
                    icons,
                    drag_id,
                    payload,
                    IconName::Audio,
                    name,
                    "Click to preview · double-click to load · drag into the Playlist or Pattern editor.",
                );

                if response.response.double_clicked() {
                    *audio_file_to_load = Some(path.clone());
                } else if response.response.clicked() {
                    *audio_file_to_preview = Some(path.clone());
                }
            }
        }
        Err(_) => {
            ui.label(
                egui::RichText::new("  (cannot read folder)")
                    .small()
                    .italics()
                    .color(egui::Color32::from_rgb(150, 80, 80)),
            );
        }
    }
}

fn resolve_instrument_plugin_name(
    plugin_manager: &crate::audio::vst_host::ExternalPluginManager,
    plugin: PluginKind,
) -> String {
    plugin
        .external_slot_id()
        .and_then(|slot_id| plugin_manager.slot_name(slot_id))
        .unwrap_or_else(|| plugin.label().to_string())
}

fn pattern_part_dot_color(enabled: bool, soloed: bool, any_soloed: bool) -> egui::Color32 {
    if soloed && enabled {
        egui::Color32::from_rgb(240, 95, 170)
    } else if enabled && !any_soloed {
        egui::Color32::from_rgb(0, 210, 220)
    } else {
        egui::Color32::from_rgb(100, 105, 115)
    }
}

fn pattern_volume_knob(ui: &mut egui::Ui, value: &mut f32) -> bool {
    let original_value = *value;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(42.0, 42.0), egui::Sense::click_and_drag());
    if response.dragged() {
        let delta_y = ui.input(|input| input.pointer.delta().y);
        *value = (*value - delta_y * 0.015).clamp(0.0, 2.0);
    }

    let painter = ui.painter_at(rect);
    let center = rect.center();
    let radius = 15.0;
    let start_angle = std::f32::consts::PI * 0.75;
    let sweep = std::f32::consts::PI * 1.5;
    let active_sweep = sweep * (*value / 2.0);
    for step in 0..30 {
        let start = step as f32 / 30.0;
        let end = (step + 1) as f32 / 30.0;
        let angle_a = start_angle + sweep * start;
        let angle_b = start_angle + sweep * end;
        let point = |angle: f32| {
            egui::pos2(
                center.x + radius * angle.cos(),
                center.y + radius * angle.sin(),
            )
        };
        painter.line_segment(
            [point(angle_a), point(angle_b)],
            egui::Stroke::new(
                2.5,
                if sweep * end <= active_sweep {
                    egui::Color32::from_rgb(35, 185, 210)
                } else {
                    egui::Color32::from_rgb(65, 72, 82)
                },
            ),
        );
    }
    let indicator_angle = start_angle + active_sweep;
    painter.circle_filled(center, 10.0, egui::Color32::from_rgb(37, 42, 50));
    painter.line_segment(
        [
            center,
            egui::pos2(
                center.x + 8.0 * indicator_angle.cos(),
                center.y + 8.0 * indicator_angle.sin(),
            ),
        ],
        egui::Stroke::new(2.0, egui::Color32::WHITE),
    );
    painter.text(
        center,
        egui::Align2::CENTER_CENTER,
        format!("{:.0}%", *value * 100.0),
        egui::FontId::proportional(8.0),
        egui::Color32::WHITE,
    );
    response.on_hover_text(format!("MIDI pattern volume: {:.0}%", *value * 100.0));
    *value != original_value
}

fn load_instrument_audio(path: &Path) -> Result<AudioClip, String> {
    let clip = AudioClip::from_audio_file(path)?;
    if clip.frames == 0 {
        return Err("The selected audio file contains no samples.".into());
    }
    if clip.samples.iter().any(|sample| !sample.is_finite()) {
        return Err("The selected audio file contains invalid sample values.".into());
    }
    Ok(clip)
}

fn sampler_wave_screen(
    ui: &mut egui::Ui,
    sample: Option<&InstrumentSample>,
    accent: egui::Color32,
    height: f32,
) {
    let size = egui::vec2(ui.available_width().clamp(220.0, 620.0), height);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let screen = egui::Color32::from_rgb(12, 17, 24);
    painter.rect_filled(rect, 7.0, screen);
    painter.rect_stroke(
        rect,
        7.0,
        egui::Stroke::new(1.0, egui::Color32::from_rgb(43, 61, 72)),
        egui::StrokeKind::Inside,
    );

    let waveform_rect = rect.shrink2(egui::vec2(12.0, 22.0));
    let center_y = waveform_rect.center().y;
    for step in 0..=8 {
        let x = waveform_rect.left() + waveform_rect.width() * step as f32 / 8.0;
        painter.line_segment(
            [
                egui::pos2(x, waveform_rect.top()),
                egui::pos2(x, waveform_rect.bottom()),
            ],
            egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(90, 130, 145, 35)),
        );
    }
    painter.line_segment(
        [
            egui::pos2(waveform_rect.left(), center_y),
            egui::pos2(waveform_rect.right(), center_y),
        ],
        egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(120, 160, 170, 55)),
    );

    if let Some(sample) = sample.filter(|sample| sample.samples.len() >= 2) {
        let frames = sample.samples.len() / 2;
        let bar_count = 96.min((waveform_rect.width() / 3.0).floor() as usize).max(1);
        let bar_width = waveform_rect.width() / bar_count as f32;
        for bar in 0..bar_count {
            let start = bar * frames / bar_count;
            let end = ((bar + 1) * frames / bar_count).max(start + 1).min(frames);
            let mut peak = 0.0f32;
            for frame in start..end {
                peak = peak
                    .max(sample.samples[frame * 2].abs())
                    .max(sample.samples[frame * 2 + 1].abs());
            }
            let amplitude = peak.clamp(0.025, 1.0);
            let height = amplitude * (waveform_rect.height() * 0.47);
            let x = waveform_rect.left() + bar as f32 * bar_width;
            let bar_rect = egui::Rect::from_min_max(
                egui::pos2(x + 0.6, center_y - height),
                egui::pos2(x + (bar_width - 0.6).max(1.0), center_y + height),
            );
            let alpha = (130.0 + amplitude * 125.0) as u8;
            painter.rect_filled(
                bar_rect,
                1.5,
                egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), alpha),
            );
        }
        painter.text(
            egui::pos2(rect.left() + 10.0, rect.top() + 7.0),
            egui::Align2::LEFT_TOP,
            "SAMPLE WAVEFORM",
            egui::FontId::proportional(9.0),
            egui::Color32::from_rgb(145, 170, 185),
        );
        painter.text(
            egui::pos2(rect.right() - 10.0, rect.top() + 7.0),
            egui::Align2::RIGHT_TOP,
            format!("{:.1}s", frames as f32 / sample.sample_rate.max(1) as f32),
            egui::FontId::monospace(9.0),
            accent,
        );
    } else {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Choose an audio file to preview its waveform",
            egui::FontId::proportional(12.0),
            egui::Color32::from_rgb(120, 145, 160),
        );
    }
}

pub struct DawApp {
    oxide_icon: egui::TextureHandle,
    engine: Option<AudioEngineHandle>,
    engine_error: Option<String>,
    audio_input_devices: Vec<String>,
    audio_output_devices: Vec<String>,
    audio_device_status: Option<String>,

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
    master_effects: TrackEffectsConfig,
    mixer_track_count: usize,
    selected_mixer_track_idx: usize,

    // Audio Clip & Waveform Timeline
    active_clip: Option<AudioClip>,
    audio_selection: Option<(usize, usize)>,
    audio_selection_anchor: Option<usize>,
    audio_chop_slices: usize,
    mixer_status_message: Option<String>,
    clip_status_message: Option<String>,
    path_input: String,
    file_dialog_rx: Option<Receiver<Option<PathBuf>>>,
    file_dialog_kind: FileDialogKind,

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
    pattern_audio_export_rx: Option<Receiver<Result<Option<PathBuf>, String>>>,
    instrument_sample_load_rx:
        Option<Receiver<Result<Option<(u64, usize, PathBuf, AudioClip)>, String>>>,

    // Multi-Lane Arrangement (Phase 8)
    arrangement: Arrangement,
    arrangement_state: ArrangementState,
    editing_arrangement_clip_id: Option<u64>,
    editing_pattern_id: Option<u64>,
    editing_pattern_part_idx: usize,
    arrangement_status_message: Option<String>,
    patterns: Vec<MidiPattern>,
    selected_pattern_id: Option<u64>,
    next_pattern_id: u64,
    pattern_name_input: String,
    rename_pattern_target: Option<u64>,
    rename_pattern_input: String,
    playlist_pattern_clip_options: Option<(u64, egui::Pos2)>,
    pattern_track_idx: usize,
    pattern_status_message: Option<String>,
    plugin_picker_target: Option<PluginPickerTarget>,
    plugin_picker_selection: PluginKind,
    plugin_editor_part: Option<(u64, usize)>,
    instrument_samples: Vec<InstrumentSample>,
    next_instrument_sample_id: u64,
    flux_samplers: Vec<FluxSamplerState>,
    next_flux_id: u64,
    flux_ui_state: FluxSamplerUiState,
    instrument_sample_path_input: String,
    sample_preview_path: Option<PathBuf>,
    sample_preview_clip: Option<AudioClip>,
    sample_preview_load_rx: Option<Receiver<Result<AudioClip, String>>>,
    sample_preview_error: Option<String>,
    effect_picker_target: Option<usize>,
    effect_picker_selection: EffectPluginKind,
    effect_editor_target: Option<(usize, EffectPluginKind)>,
    eq_active_band: usize,

    // External VST2 / VST3 / CLAP Plugin Hosting
    plugin_scanner: crate::audio::vst_host::PluginScanner,
    plugin_manager: crate::audio::vst_host::ExternalPluginManager,
    plugin_manager_status: Option<String>,
    vst_editor_target: Option<u64>,
    vst3_editor_window: Option<(u64, vst3_host::PluginWindow)>,

    // Settings
    settings: DawSettings,
    update_check_rx: Option<Receiver<Result<Option<UpdateRelease>, String>>>,
    update_install_rx: Option<Receiver<Result<InstallUpdateResult, String>>>,
    update_check_status: String,
    update_notification: Option<UpdateRelease>,

    // UI State
    sidebar_open: bool,
    sidebar_width: f32,
    time_display_format: crate::audio::clock::TimeDisplayFormat,
    key_mapping_enabled: bool,
    virtual_midi_octave: i8,
    virtual_midi_velocity: u8,
    held_virtual_keys: std::collections::HashSet<egui::Key>,
    midi_record_enabled: bool,
    record_countdown_beats: u32,
    record_countdown_remaining: f64,
    active_recorded_notes: Vec<(u8, u8, f64)>,

    // Icons
    icons: IconSet,

    // Metering & Telemetry
    meter_l: f32,
    meter_r: f32,
    telemetry: AudioTelemetry,
    _disposed_clips: Vec<Arc<[f32]>>,
}

impl DawApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let oxide_icon = crate::ui::logo::load_oxide_icon(&cc.egui_ctx);
        let mut settings = DawSettings::load_from_file(DawSettings::DEFAULT_FILENAME);
        let (audio_input_devices, input_device_error) =
            match AudioEngine::available_input_devices() {
                Ok(devices) => (devices, None),
                Err(error) => (
                    Vec::new(),
                    Some(format!("Could not enumerate audio inputs: {error}")),
                ),
            };
        let (audio_output_devices, output_device_error) =
            match AudioEngine::available_output_devices() {
                Ok(devices) => (devices, None),
                Err(error) => (
                    Vec::new(),
                    Some(format!("Could not enumerate audio outputs: {error}")),
                ),
            };
        let mut audio_device_status = input_device_error.or(output_device_error);
        let selected_input = settings
            .audio_input_device
            .as_ref()
            .filter(|name| audio_input_devices.contains(name))
            .cloned();
        if settings.audio_input_device.is_some() && selected_input.is_none() {
            audio_device_status =
                Some("Saved audio input is unavailable; using the default input.".into());
        }
        let selected_output = settings
            .audio_output_device
            .as_ref()
            .filter(|name| audio_output_devices.contains(name))
            .cloned();
        if settings.audio_output_device.is_some() && selected_output.is_none() {
            audio_device_status =
                Some("Saved audio output is unavailable; using the default output.".into());
        }
        let mut active_input = selected_input;
        let mut active_output = selected_output;
        let mut engine_result = AudioEngine::init_with_devices(
            active_input.as_deref(),
            active_output.as_deref(),
            None,
        );
        if let Err(error) = &engine_result
            && active_input.is_some()
        {
            audio_device_status = Some(format!(
                "Could not open the saved audio input ({error}); using no input."
            ));
            active_input = None;
            engine_result = AudioEngine::init_with_devices(
                active_input.as_deref(),
                active_output.as_deref(),
                None,
            );
        }
        if let Err(error) = &engine_result
            && active_output.is_some()
        {
            audio_device_status = Some(format!(
                "Could not open the saved audio output ({error}); using the default output."
            ));
            active_output = None;
            active_input = None;
            engine_result = AudioEngine::init();
        }
        settings.audio_input_device = active_input;
        settings.audio_output_device = active_output;
        let (engine, engine_error) = match engine_result {
            Ok(handle) => (Some(handle), None),
            Err(error) => (None, Some(error.to_string())),
        };
        let sample_rate = engine.as_ref().map(|e| e.sample_rate).unwrap_or(44100);
        let clock = TransportClock::new(sample_rate as f64, settings.bpm, 4, 4);
        let initial_midi = MidiClip::new("MIDI Pattern 1", 4.0);
        let arrangement = Arrangement::new(16);
        let plugin_manager = engine.as_ref().map(|e| e.plugin_manager.clone()).unwrap_or_default();
        let plugin_scanner = crate::audio::vst_host::PluginScanner::new();

        let tracks = TrackMetadata::default_tracks();
        let track_strips = std::array::from_fn(|index| {
            TrackChannelStrip::new(
                settings.track_volumes.get(index).copied().unwrap_or(0.8),
                settings.track_pans.get(index).copied().unwrap_or(0.0),
            )
        });

        let settings_time_display_format = settings.time_display_format;
        let settings_record_countdown_beats = settings.record_countdown_beats;
        let mut app = Self {
            oxide_icon,
            engine,
            engine_error,
            audio_input_devices,
            audio_output_devices,
            audio_device_status,
            playing: false,
            volume: settings.volume,
            muted: false,
            looping: true,
            playback_source: PlaybackSource::Playlist,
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
            master_effects: TrackEffectsConfig::default(),
            mixer_track_count: 4,
            selected_mixer_track_idx: 0,
            active_clip: None,
            audio_selection: None,
            audio_selection_anchor: None,
            audio_chop_slices: 4,
            mixer_status_message: None,
            clip_status_message: Some(
                "Load a WAV or MP3 file to add audio to the Playlist.".to_string(),
            ),
            path_input: String::new(),
            file_dialog_rx: None,
            file_dialog_kind: FileDialogKind::AudioFile,
            active_midi_clip: initial_midi,
            piano_roll_state: PianoRollState::default(),
            midi_status_message: Some(
                "MIDI editor ready. Routed MIDI clips play through OxyGen Synth.".to_string(),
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
            pattern_audio_export_rx: None,
            instrument_sample_load_rx: None,
            arrangement,
            arrangement_state: ArrangementState::default(),
            editing_arrangement_clip_id: None,
            editing_pattern_id: None,
            editing_pattern_part_idx: 0,
            arrangement_status_message: Some(
                "Empty Playlist ready with 4 lanes. Add more lanes as your song structure grows."
                    .to_string(),
            ),
            patterns: Vec::new(),
            selected_pattern_id: None,
            next_pattern_id: 1,
            pattern_name_input: "Pattern 1".to_string(),
            rename_pattern_target: None,
            rename_pattern_input: String::new(),
            playlist_pattern_clip_options: None,
            pattern_track_idx: 1,
            pattern_status_message: None,
            plugin_picker_target: None,
            plugin_picker_selection: PluginKind::OxideSynth,
            plugin_editor_part: None,
            instrument_samples: Vec::new(),
            next_instrument_sample_id: 1,
            flux_samplers: Vec::new(),
            next_flux_id: 1,
            flux_ui_state: FluxSamplerUiState::default(),
            instrument_sample_path_input: String::new(),
            sample_preview_path: None,
            sample_preview_clip: None,
            sample_preview_load_rx: None,
            sample_preview_error: None,
            effect_picker_target: None,
            effect_picker_selection: EffectPluginKind::OxideLimiter,
            effect_editor_target: None,
            eq_active_band: 0,
            plugin_scanner,
            plugin_manager,
            plugin_manager_status: None,
            vst_editor_target: None,
            vst3_editor_window: None,
            settings,
            update_check_rx: None,
            update_install_rx: None,
            update_check_status: "Not checked yet.".to_string(),
            update_notification: None,
            meter_l: 0.0,
            meter_r: 0.0,
            telemetry: AudioTelemetry::default(),
            _disposed_clips: Vec::new(),
            sidebar_open: true,
            sidebar_width: 240.0,
            time_display_format: settings_time_display_format,
            key_mapping_enabled: false,
            virtual_midi_octave: 4,
            virtual_midi_velocity: 100,
            held_virtual_keys: std::collections::HashSet::new(),
            midi_record_enabled: false,
            record_countdown_beats: settings_record_countdown_beats,
            record_countdown_remaining: 0.0,
            active_recorded_notes: Vec::new(),
            icons: IconSet::new(&cc.egui_ctx),
        };

        // Send initial state to audio thread
        app.load_current_clip_into_engine();
        app.sync_arrangement_with_engine();
        app.sync_pattern_arrangement_with_engine();
        app.persist_settings();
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

        app.start_update_check();
        app
    }

    fn start_update_check(&mut self) {
        if self.update_check_rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        self.update_check_rx = Some(rx);
        self.update_check_status = "Checking GitHub for updates…".to_string();
        std::thread::spawn(move || {
            let _ = tx.send(update::check_for_update());
        });
    }

    fn start_update_install(&mut self, release: UpdateRelease) {
        if self.update_install_rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        self.update_install_rx = Some(rx);
        self.update_check_status = format!("Downloading Oxide {} and verifying it…", release.version);
        std::thread::spawn(move || {
            let _ = tx.send(update::download_and_launch(release));
        });
    }

    fn poll_update_install(&mut self) -> bool {
        let Some(rx) = &self.update_install_rx else {
            return false;
        };
        match rx.try_recv() {
            Ok(Ok(InstallUpdateResult::Launched)) => {
                self.update_install_rx = None;
                self.update_check_status = "Update installer launched. Oxide will restart when it finishes.".into();
                true
            }
            Ok(Ok(InstallUpdateResult::UnsupportedPlatform)) => {
                self.update_install_rx = None;
                self.update_check_status =
                    "In-app updates require Oxide's per-user installer.".into();
                false
            }
            Ok(Err(error)) => {
                self.update_install_rx = None;
                self.update_check_status = format!("Update failed: {error}");
                false
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.update_install_rx = None;
                self.update_check_status = "Update stopped unexpectedly.".into();
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
        }
    }

    fn poll_update_check(&mut self) {
        let Some(rx) = &self.update_check_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(Some(release))) => {
                self.update_check_rx = None;
                self.update_check_status = format!("Oxide {} is available.", release.version);
                self.update_notification = Some(release);
            }
            Ok(Ok(None)) => {
                self.update_check_rx = None;
                self.update_check_status = format!(
                    "You are using the latest version ({}).",
                    env!("CARGO_PKG_VERSION")
                );
            }
            Ok(Err(error)) => {
                self.update_check_rx = None;
                self.update_check_status = error;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.update_check_rx = None;
                self.update_check_status = "Update check stopped unexpectedly.".to_string();
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    fn send_command(&mut self, cmd: AudioCommand) {
        if let Some(engine) = &mut self.engine {
            let _ = engine.cmd_producer.push(cmd);
        }
    }

    fn select_audio_devices(
        &mut self,
        input_name: Option<String>,
        output_name: Option<String>,
    ) {
        let previous_input = self.settings.audio_input_device.clone();
        let previous_output = self.settings.audio_output_device.clone();
        let previous_playhead_beat =
            self.telemetry.playhead_frame as f64 / self.clock.frames_per_beat();
        drop(self.engine.take());
        let engine_result = if let Some(input_name) = input_name.as_deref() {
            AudioEngine::init_with_devices(
                Some(input_name),
                output_name.as_deref(),
                Some(self.plugin_manager.clone()),
            )
        } else {
            AudioEngine::init_with_output_device(
                output_name.as_deref(),
                Some(self.plugin_manager.clone()),
            )
        };
        match engine_result {
            Ok(engine) => {
                let sample_rate = engine.sample_rate as f64;
                self.engine = Some(engine);
                self.clock = TransportClock::new(
                    sample_rate,
                    self.bpm,
                    self.time_sig_num,
                    self.time_sig_den,
                );
                self.telemetry.playhead_frame =
                    (previous_playhead_beat * self.clock.frames_per_beat()).round() as usize;
                self.settings.audio_input_device = input_name;
                self.settings.audio_output_device = output_name;
                self.engine_error = None;
                let active_output = self
                    .engine
                    .as_ref()
                    .map_or("Unknown Device", |engine| engine.device_name.as_str());
                self.audio_device_status =
                    Some(format!("Using audio output: {active_output}."));
                self.restore_engine_state();
                self.save_settings();
            }
            Err(error) => {
                self.settings.audio_input_device = previous_input;
                self.settings.audio_output_device = previous_output;
                let recovery_result = if let Some(input_name) =
                    self.settings.audio_input_device.as_deref()
                {
                    AudioEngine::init_with_devices(
                        Some(input_name),
                        self.settings.audio_output_device.as_deref(),
                        Some(self.plugin_manager.clone()),
                    )
                } else {
                    AudioEngine::init_with_output_device(
                        self.settings.audio_output_device.as_deref(),
                        Some(self.plugin_manager.clone()),
                    )
                };
                match recovery_result {
                    Ok(engine) => {
                        self.engine = Some(engine);
                        self.engine_error = None;
                        self.restore_engine_state();
                        self.audio_device_status =
                            Some(format!("Could not switch audio devices: {error}"));
                    }
                    Err(recovery_error) => {
                        self.engine_error = Some(format!(
                            "Could not switch audio devices ({error}) or restore the previous devices ({recovery_error})."
                        ));
                        self.audio_device_status = self.engine_error.clone();
                    }
                }
            }
        }
    }

    fn restore_engine_state(&mut self) {
        self.load_current_clip_into_engine();
        let arrangement = Arc::new(self.arrangement.clone());
        let midi_events = compile_midi_events(&self.arrangement, &self.patterns);
        self.send_command(AudioCommand::UpdateArrangement(arrangement));
        self.send_command(AudioCommand::UpdateMidiEvents {
            source: PlaybackSource::Playlist,
            events: Arc::from(midi_events),
        });
        let pattern_arrangement = self
            .selected_pattern_id
            .or(self.editing_pattern_id)
            .and_then(|id| self.patterns.iter().find(|pattern| pattern.id == id))
            .map(|pattern| pattern.to_arrangement(self.time_sig_num))
            .unwrap_or_else(|| Arrangement::new(4));
        let pattern_events = compile_midi_events(&pattern_arrangement, &self.patterns);
        self.send_command(AudioCommand::UpdatePatternArrangement(Arc::new(
            pattern_arrangement,
        )));
        self.send_command(AudioCommand::UpdateMidiEvents {
            source: PlaybackSource::Pattern,
            events: Arc::from(pattern_events),
        });
        self.send_command(AudioCommand::UpdateInstrumentSamples(Arc::from(
            self.instrument_samples.clone(),
        )));
        self.send_command(AudioCommand::UpdateFluxSamplers(Arc::from(
            self.flux_samplers.clone(),
        )));
        for command in [
            AudioCommand::SetVolume(self.volume),
            AudioCommand::Mute(self.muted),
            AudioCommand::SetLooping(self.looping),
            AudioCommand::SetPlaybackSource(self.playback_source),
            AudioCommand::SetBpm(self.bpm),
            AudioCommand::SetTimeSignature {
                num: self.time_sig_num,
                den: self.time_sig_den,
            },
            AudioCommand::SetMetronome(self.metronome_enabled),
            AudioCommand::SetMetronomeVolume(self.metronome_volume),
            AudioCommand::SetMasterEffects(self.master_effects),
        ] {
            self.send_command(command);
        }
        for track_idx in 0..MAX_TRACKS {
            let track = &self.track_strips[track_idx];
            let volume = track.volume;
            let pan = track.pan;
            let muted = track.muted;
            let soloed = track.soloed;
            let effects = self.track_effects[track_idx];
            for command in [
                AudioCommand::SetTrackVolume { track_idx, volume },
                AudioCommand::SetTrackPan { track_idx, pan },
                AudioCommand::SetTrackMute { track_idx, muted },
                AudioCommand::SetTrackSolo { track_idx, soloed },
                AudioCommand::SetTrackEffects {
                    track_idx,
                    config: effects,
                },
            ] {
                self.send_command(command);
            }
        }
        self.send_command(AudioCommand::Seek(self.telemetry.playhead_frame));
        if self.playing {
            self.send_command(AudioCommand::Play);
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

    fn sync_arrangement_with_engine(&mut self) {
        self.mark_project_modified();
        let midi_events = compile_midi_events(&self.arrangement, &self.patterns);
        let arr = Arc::new(self.arrangement.clone());
        self.send_command(AudioCommand::UpdateArrangement(arr));
        self.send_command(AudioCommand::UpdateMidiEvents {
            source: PlaybackSource::Playlist,
            events: Arc::from(midi_events),
        });
        self.send_command(AudioCommand::UpdateInstrumentSamples(Arc::from(
            self.instrument_samples.clone(),
        )));
        self.send_command(AudioCommand::UpdateFluxSamplers(Arc::from(
            self.flux_samplers.clone(),
        )));
    }

    fn sync_pattern_arrangement_with_engine(&mut self) {
        let pattern_id = self.selected_pattern_id.or(self.editing_pattern_id);
        let pattern_arrangement = pattern_id
            .and_then(|id| self.patterns.iter().find(|pattern| pattern.id == id))
            .map(|pattern| pattern.to_arrangement(self.time_sig_num))
            .unwrap_or_else(|| Arrangement::new(4));
        let midi_events = compile_midi_events(&pattern_arrangement, &self.patterns);
        self.send_command(AudioCommand::UpdateInstrumentSamples(Arc::from(
            self.instrument_samples.clone(),
        )));
        self.send_command(AudioCommand::UpdateFluxSamplers(Arc::from(
            self.flux_samplers.clone(),
        )));
        self.send_command(AudioCommand::UpdatePatternArrangement(Arc::new(
            pattern_arrangement,
        )));
        self.send_command(AudioCommand::UpdateMidiEvents {
            source: PlaybackSource::Pattern,
            events: Arc::from(midi_events),
        });
    }

    fn select_pattern_part(&mut self, pattern_id: u64, part_idx: usize) {
        let Some(midi_clip) = self
            .patterns
            .iter()
            .find(|pattern| pattern.id == pattern_id)
            .and_then(|pattern| pattern.parts.get(part_idx))
            .map(|part| part.midi_clip.clone())
        else {
            return;
        };
        self.selected_pattern_id = Some(pattern_id);
        self.editing_pattern_id = Some(pattern_id);
        self.editing_pattern_part_idx = part_idx;
        self.editing_arrangement_clip_id = None;
        self.active_midi_clip = midi_clip;
        self.sync_pattern_arrangement_with_engine();
    }

    fn open_pattern_view(&mut self, pattern_id: u64) {
        if let Some(pattern) = self
            .patterns
            .iter()
            .find(|pattern| pattern.id == pattern_id)
        {
            self.pattern_name_input = pattern.name.clone();
            self.selected_pattern_id = Some(pattern_id);
            if let Some(part) = pattern.parts.first() {
                self.active_midi_clip = part.midi_clip.clone();
                self.editing_pattern_id = Some(pattern_id);
                self.editing_pattern_part_idx = 0;
            } else {
                self.editing_pattern_id = None;
            }
            self.editing_arrangement_clip_id = None;
            self.active_view = ActiveView::Pattern;
            self.playback_source = PlaybackSource::Pattern;
            self.send_command(AudioCommand::SetPlaybackSource(self.playback_source));
            self.sync_pattern_arrangement_with_engine();
        }
    }

    fn create_blank_pattern(&mut self) -> u64 {
        let pattern_id = self.next_pattern_id;
        let pattern_name = format!("Pattern {pattern_id}");
        self.next_pattern_id = self.next_pattern_id.saturating_add(1);
        self.pattern_name_input = format!("Pattern {}", self.next_pattern_id);
        self.patterns
            .push(MidiPattern::new(pattern_id, pattern_name));
        self.selected_pattern_id = Some(pattern_id);
        self.editing_pattern_id = None;
        self.editing_arrangement_clip_id = None;
        self.active_view = ActiveView::Pattern;
        self.playback_source = PlaybackSource::Pattern;
        self.send_command(AudioCommand::SetPlaybackSource(self.playback_source));
        self.sync_pattern_arrangement_with_engine();
        self.mark_project_modified();
        self.pattern_status_message = Some(
            "Created a blank pattern. Drag an instrument into it to add a part.".into(),
        );
        pattern_id
    }

    fn rename_pattern(&mut self, pattern_id: u64) {
        let name = self.rename_pattern_input.trim().to_string();
        if name.is_empty() {
            self.pattern_status_message = Some("A pattern name cannot be empty.".into());
            return;
        }
        let Some(pattern) = self
            .patterns
            .iter_mut()
            .find(|pattern| pattern.id == pattern_id)
        else {
            self.rename_pattern_target = None;
            self.pattern_status_message = Some("The selected pattern no longer exists.".into());
            return;
        };
        pattern.name = name.clone();
        for clip in self
            .arrangement
            .clips
            .iter_mut()
            .filter(|clip| clip.pattern_id == Some(pattern_id))
        {
            clip.name = name.clone();
        }
        self.pattern_name_input = name;
        self.rename_pattern_target = None;
        self.sync_pattern_arrangement_with_engine();
        self.sync_arrangement_with_engine();
        self.mark_project_modified();
        self.pattern_status_message = Some("Pattern renamed.".into());
    }

    fn open_pattern_part_in_piano_roll(&mut self, pattern_id: u64, part_idx: usize) {
        self.select_pattern_part(pattern_id, part_idx);
        self.active_view = ActiveView::PianoRoll;
        self.playback_source = PlaybackSource::Pattern;
        self.send_command(AudioCommand::SetPlaybackSource(self.playback_source));
        self.sync_pattern_arrangement_with_engine();
    }

    fn commit_active_midi_clip(&mut self) {
        let pattern_id_opt = self.editing_pattern_id.or(self.selected_pattern_id);
        if let Some(pattern_id) = pattern_id_opt {
            if let Some(pattern) = self
                .patterns
                .iter_mut()
                .find(|pattern| pattern.id == pattern_id)
            {
                if let Some(part) = pattern.parts.get_mut(self.editing_pattern_part_idx) {
                    part.midi_clip = self.active_midi_clip.clone();
                    pattern.length_beats =
                        pattern.length_beats.max(self.active_midi_clip.length_beats);
                    for clip in self
                        .arrangement
                        .clips
                        .iter_mut()
                        .filter(|clip| clip.pattern_id == Some(pattern_id))
                    {
                        clip.length_beats = clip.length_beats.max(pattern.length_beats);
                    }
                }
            }
            self.selected_pattern_id = Some(pattern_id);
            self.sync_pattern_arrangement_with_engine();
            self.sync_arrangement_with_engine();
        } else if let Some(clip_id) = self.editing_arrangement_clip_id {
            if let Some(clip) = self.arrangement.find_clip_mut(clip_id) {
                clip.length_beats = self.active_midi_clip.length_beats;
                clip.midi_clip = Some(self.active_midi_clip.clone());
            }
            self.sync_arrangement_with_engine();
        } else {
            self.mark_project_modified();
        }
    }

    fn delete_midi_pattern(&mut self, pattern_id: u64, part_idx: usize) {
        let Some(pattern) = self
            .patterns
            .iter_mut()
            .find(|pattern| pattern.id == pattern_id)
        else {
            self.pattern_status_message = Some("The selected pattern no longer exists.".into());
            return;
        };
        if part_idx >= pattern.parts.len() {
            self.pattern_status_message =
                Some("The selected MIDI pattern no longer exists.".into());
            return;
        }
        pattern.parts.remove(part_idx);
        self.plugin_editor_part = None;
        pattern.length_beats = pattern
            .parts
            .iter()
            .map(|part| part.midi_clip.length_beats)
            .fold(4.0, f64::max);
        for clip in self
            .arrangement
            .clips
            .iter_mut()
            .filter(|clip| clip.pattern_id == Some(pattern_id))
        {
            clip.length_beats = pattern.length_beats;
        }
        self.editing_pattern_id = None;
        self.editing_pattern_part_idx = 0;
        if let Some(part) = self
            .patterns
            .iter()
            .find(|pattern| pattern.id == pattern_id)
            .and_then(|pattern| pattern.parts.first())
        {
            self.active_midi_clip = part.midi_clip.clone();
            self.editing_pattern_id = Some(pattern_id);
        }
        self.sync_pattern_arrangement_with_engine();
        self.sync_arrangement_with_engine();
        self.mark_project_modified();
        self.pattern_status_message = Some("MIDI pattern deleted.".into());
    }

    fn ensure_flux_sampler(&mut self, instrument: &mut InstrumentConfig) -> u64 {
        if let Some(flux_id) = instrument.flux_id
            && self.flux_samplers.iter().any(|flux| flux.id == flux_id)
        {
            return flux_id;
        }
        let flux_id = self.next_flux_id.max(1);
        self.next_flux_id = flux_id.saturating_add(1).max(1);
        self.flux_samplers.push(FluxSamplerState::new(flux_id));
        instrument.flux_id = Some(flux_id);
        self.sync_flux_samplers_with_engine();
        flux_id
    }

    fn sync_flux_samplers_with_engine(&mut self) {
        self.send_command(AudioCommand::UpdateFluxSamplers(Arc::from(
            self.flux_samplers.clone(),
        )));
    }

    fn instrument_plugin_name(&self, plugin: PluginKind) -> String {
        resolve_instrument_plugin_name(&self.plugin_manager, plugin)
    }

    fn open_plugin_picker(&mut self, target: PluginPickerTarget) {
        self.plugin_picker_target = Some(target);
        self.plugin_picker_selection = PluginKind::OxideSynth;
    }

    fn add_instrument_to_pattern(
        &mut self,
        pattern_id: u64,
        track_idx: usize,
        plugin: PluginKind,
    ) {
        let mut instrument = InstrumentConfig {
            plugin,
            ..InstrumentConfig::default()
        };
        if plugin == PluginKind::FluxSampler {
            self.ensure_flux_sampler(&mut instrument);
        }
        let plugin_name = self.instrument_plugin_name(plugin);
        let Some(pattern) = self
            .patterns
            .iter_mut()
            .find(|pattern| pattern.id == pattern_id)
        else {
            self.pattern_status_message = Some("The selected pattern no longer exists.".into());
            return;
        };
        let part_idx = pattern.parts.len();
        let part_name = format!("MIDI Pattern {}", part_idx + 1);
        if let Err(error) = pattern.add_part_with_instrument(
            track_idx,
            MidiClip::new(&part_name, pattern.length_beats),
            instrument,
        ) {
            self.pattern_status_message = Some(error);
            return;
        }
        if let Some(part) = pattern.parts.get_mut(part_idx) {
            part.midi_clip.name = plugin_name.clone();
        }

        self.select_pattern_part(pattern_id, part_idx);
        self.plugin_editor_part = Some((pattern_id, part_idx));
        self.sync_arrangement_with_engine();
        self.mark_project_modified();
        self.pattern_status_message = Some(format!("Added '{part_name}' with {plugin_name}."));
    }

    fn apply_plugin_selection(&mut self) {
        let Some(target) = self.plugin_picker_target.take() else {
            return;
        };
        let mut instrument = InstrumentConfig {
            plugin: self.plugin_picker_selection,
            ..InstrumentConfig::default()
        };
        if instrument.plugin == PluginKind::FluxSampler {
            self.ensure_flux_sampler(&mut instrument);
        }
        let plugin_name = self.instrument_plugin_name(instrument.plugin);
        match target {
            PluginPickerTarget::AddEmpty {
                pattern_id,
                track_idx,
            } => {
                let Some(pattern) = self
                    .patterns
                    .iter_mut()
                    .find(|pattern| pattern.id == pattern_id)
                else {
                    self.pattern_status_message =
                        Some("The selected pattern no longer exists.".into());
                    return;
                };
                let part_idx = pattern.parts.len();
                let name = format!("MIDI Pattern {}", part_idx + 1);
                if let Err(error) = pattern.add_part_with_instrument(
                    track_idx,
                    MidiClip::new(&name, pattern.length_beats),
                    instrument,
                ) {
                    self.pattern_status_message = Some(error);
                    return;
                }
                if let Some(part) = pattern.parts.get_mut(part_idx) {
                    part.midi_clip.name = plugin_name.clone();
                }
                self.select_pattern_part(pattern_id, part_idx);
                self.plugin_editor_part = Some((pattern_id, part_idx));
                self.sync_arrangement_with_engine();
                self.mark_project_modified();
                self.pattern_status_message =
                    Some(format!("Added '{name}' with {plugin_name}."));
            }
            PluginPickerTarget::AddCurrent {
                pattern_id,
                track_idx,
                midi_clip,
            } => {
                let Some(pattern) = self
                    .patterns
                    .iter_mut()
                    .find(|pattern| pattern.id == pattern_id)
                else {
                    self.pattern_status_message =
                        Some("The selected pattern no longer exists.".into());
                    return;
                };
                let part_idx = pattern.parts.len();
                let updated_length = pattern.length_beats.max(midi_clip.length_beats);
                if let Err(error) =
                    pattern.add_part_with_instrument(track_idx, midi_clip, instrument)
                {
                    self.pattern_status_message = Some(error);
                    return;
                }
                if let Some(part) = pattern.parts.get_mut(part_idx) {
                    part.midi_clip.name = plugin_name.clone();
                }
                for clip in self
                    .arrangement
                    .clips
                    .iter_mut()
                    .filter(|clip| clip.pattern_id == Some(pattern_id))
                {
                    clip.length_beats = clip.length_beats.max(updated_length);
                }
                self.select_pattern_part(pattern_id, part_idx);
                self.plugin_editor_part = Some((pattern_id, part_idx));
                self.sync_arrangement_with_engine();
                self.mark_project_modified();
                self.pattern_status_message =
                    Some(format!("Added the current MIDI clip with {plugin_name}."));
            }
            PluginPickerTarget::CreatePatternFromCurrent {
                pattern_name,
                track_idx,
                midi_clip,
            } => {
                let mut pattern = MidiPattern::new(self.next_pattern_id, pattern_name);
                if let Err(error) =
                    pattern.add_part_with_instrument(track_idx, midi_clip, instrument)
                {
                    self.pattern_status_message = Some(error);
                    return;
                }
                if let Some(part) = pattern.parts.first_mut() {
                    part.midi_clip.name = plugin_name.clone();
                }
                self.next_pattern_id = self.next_pattern_id.saturating_add(1);
                self.selected_pattern_id = Some(pattern.id);
                self.pattern_name_input = pattern.name.clone();
                self.active_midi_clip = pattern.parts[0].midi_clip.clone();
                self.editing_pattern_id = Some(pattern.id);
                self.editing_pattern_part_idx = 0;
                self.plugin_editor_part = Some((pattern.id, 0));
                self.patterns.push(pattern);
                self.sync_pattern_arrangement_with_engine();
                self.active_view = ActiveView::Pattern;
                self.mark_project_modified();
                self.pattern_status_message =
                    Some(format!("Created a pattern with {plugin_name}."));
            }
            PluginPickerTarget::Replace {
                pattern_id,
                part_idx,
            } => {
                let Some(part) = self
                    .patterns
                    .iter_mut()
                    .find(|pattern| pattern.id == pattern_id)
                    .and_then(|pattern| pattern.parts.get_mut(part_idx))
                else {
                    self.pattern_status_message =
                        Some("The selected MIDI pattern no longer exists.".into());
                    return;
                };
                part.instrument = instrument;
                part.midi_clip.name = plugin_name.clone();
                if self.editing_pattern_id == Some(pattern_id)
                    && self.editing_pattern_part_idx == part_idx
                {
                    self.active_midi_clip.name = part.midi_clip.name.clone();
                }
                self.plugin_editor_part = Some((pattern_id, part_idx));
                self.sync_pattern_arrangement_with_engine();
                self.sync_arrangement_with_engine();
                self.mark_project_modified();
                self.pattern_status_message =
                    Some(format!("Replaced plugin with {plugin_name}."));
            }
        }
    }

    fn create_pattern_from_midi_clip(&mut self) {
        let pattern_name = if self.pattern_name_input.trim().is_empty() {
            format!("Pattern {}", self.next_pattern_id)
        } else {
            self.pattern_name_input.trim().to_string()
        };
        self.open_plugin_picker(PluginPickerTarget::CreatePatternFromCurrent {
            pattern_name,
            track_idx: self.pattern_track_idx,
            midi_clip: self.active_midi_clip.clone(),
        });
    }

    fn add_current_midi_to_pattern(&mut self) {
        let Some(pattern_id) = self.selected_pattern_id else {
            self.pattern_status_message = Some("Create or select a pattern first.".into());
            return;
        };
        self.open_plugin_picker(PluginPickerTarget::AddCurrent {
            pattern_id,
            track_idx: self.pattern_track_idx,
            midi_clip: self.active_midi_clip.clone(),
        });
    }

    fn add_empty_midi_to_pattern(&mut self) {
        let Some(pattern_id) = self.selected_pattern_id else {
            self.pattern_status_message = Some("Create or select a pattern first.".into());
            return;
        };
        self.open_plugin_picker(PluginPickerTarget::AddEmpty {
            pattern_id,
            track_idx: self.pattern_track_idx,
        });
    }

    fn place_selected_pattern_clip_in_playlist(&mut self) {
        let Some(pattern) = self
            .selected_pattern_id
            .and_then(|id| self.patterns.iter().find(|pattern| pattern.id == id))
        else {
            self.pattern_status_message = Some("Create or select a pattern first.".into());
            return;
        };
        let start_beat = self
            .arrangement_state
            .snap_grid
            .snap(self.telemetry.total_beats);
        match pattern.place_as_clip(&mut self.arrangement, start_beat, self.time_sig_num) {
            Ok(clip_id) => {
                self.arrangement_state.select_clip(clip_id);
                self.playback_source = PlaybackSource::Playlist;
                self.send_command(AudioCommand::SetPlaybackSource(self.playback_source));
                self.sync_arrangement_with_engine();
                self.active_view = ActiveView::Arrangement;
                self.pattern_status_message = Some("Placed a pattern clip in the Playlist.".into());
            }
            Err(error) => self.pattern_status_message = Some(error),
        }
    }

    fn create_pattern_clip_in_playlist(&mut self) {
        let start_beat = self
            .arrangement_state
            .snap_grid
            .snap(self.telemetry.total_beats);
        let pattern_id = self.create_blank_pattern();
        let Some(pattern) = self
            .patterns
            .iter()
            .find(|pattern| pattern.id == pattern_id)
        else {
            return;
        };
        match pattern.place_as_clip(&mut self.arrangement, start_beat, self.time_sig_num) {
            Ok(clip_id) => {
                self.arrangement_state.select_clip(clip_id);
                self.sync_arrangement_with_engine();
                self.pattern_status_message = Some(
                    "Created a blank pattern clip. Add an instrument to its pattern to create a part."
                        .into(),
                );
            }
            Err(error) => {
                self.pattern_status_message = Some(error);
            }
        }
    }

    fn place_active_audio_in_playlist(&mut self) {
        let Some(clip) = self.active_clip.clone() else {
            self.clip_status_message =
                Some("Load a WAV or MP3 file before placing it in the Playlist.".into());
            return;
        };
        let start_beat = self
            .arrangement_state
            .snap_grid
            .snap(self.telemetry.total_beats);
        let length_beats = clip.duration_seconds() as f64 * self.bpm / 60.0;
        let name = clip.name.clone();
        let clip_id = self.arrangement.add_clip(ArrangementClip::new_audio(
            0,
            name,
            0,
            start_beat,
            length_beats,
            Arc::new(clip),
            (240, 140, 40),
        ));
        self.arrangement_state.select_clip(clip_id);
        self.sync_arrangement_with_engine();
        self.active_view = ActiveView::Arrangement;
        self.clip_status_message = Some("Placed audio clip in the Playlist.".into());
    }

    fn trim_active_audio_to_selection(&mut self) {
        let Some((start_frame, end_frame)) = self.audio_selection else {
            self.clip_status_message = Some("Select a waveform range to trim.".into());
            return;
        };
        let Some(clip) = self.active_clip.clone() else {
            return;
        };
        match clip.slice_frames(start_frame, end_frame) {
            Ok(trimmed) => {
                let duration = (end_frame - start_frame) as f64 / clip.sample_rate as f64;
                self.active_clip = Some(trimmed);
                self.audio_selection = None;
                self.audio_selection_anchor = None;
                self.load_current_clip_into_engine();
                self.mark_project_modified();
                self.clip_status_message = Some(format!("Trimmed audio to {duration:.2}s."));
            }
            Err(error) => {
                self.clip_status_message = Some(format!("Could not trim audio: {error}"));
            }
        }
    }

    fn chop_active_audio_selection(&mut self) {
        let Some((start_frame, end_frame)) = self.audio_selection else {
            self.clip_status_message = Some("Select a waveform range to chop.".into());
            return;
        };
        let Some(clip) = self.active_clip.clone() else {
            return;
        };
        if start_frame >= end_frame || end_frame > clip.frames {
            self.clip_status_message = Some("The selected waveform range is invalid.".into());
            return;
        }

        let selected_frames = end_frame - start_frame;
        let slice_count = self.audio_chop_slices.min(selected_frames);
        if slice_count < 2 {
            self.clip_status_message =
                Some("Select at least two audio frames to create slices.".into());
            return;
        }
        let slices = (0..slice_count)
            .map(|index| {
                let offset_start =
                    (selected_frames as u128 * index as u128 / slice_count as u128) as usize;
                let offset_end = (selected_frames as u128 * (index + 1) as u128
                    / slice_count as u128) as usize;
                clip.slice_frames(start_frame + offset_start, start_frame + offset_end)
            })
            .collect::<Result<Vec<_>, _>>();
        let slices = match slices {
            Ok(slices) => slices,
            Err(error) => {
                self.clip_status_message = Some(format!("Could not chop audio: {error}"));
                return;
            }
        };

        let mut start_beat = self
            .arrangement_state
            .snap_grid
            .snap(self.telemetry.total_beats);
        let mut first_added_id = None;
        for (index, slice) in slices.into_iter().enumerate() {
            let length_beats = slice.duration_seconds() as f64 * self.bpm / 60.0;
            let mut playlist_clip = ArrangementClip::new_audio(
                0,
                format!("{} {}", clip.name, index + 1),
                0,
                start_beat,
                length_beats,
                Arc::new(slice),
                (240, 140, 40),
            );
            playlist_clip.length_beats = length_beats;
            let clip_id = self.arrangement.add_clip(playlist_clip);
            first_added_id.get_or_insert(clip_id);
            start_beat += length_beats;
        }
        if let Some(clip_id) = first_added_id {
            self.arrangement_state.select_clip(clip_id);
        }
        self.sync_arrangement_with_engine();
        self.clip_status_message = Some(format!(
            "Chopped selection into {slice_count} Playlist clips."
        ));
    }

    fn persist_settings(&mut self) {
        self.mark_project_modified();
        self.save_settings();
    }

    fn save_settings(&mut self) {
        self.settings.volume = self.volume;
        self.settings.bpm = self.bpm;
        self.settings.track_volumes = [
            self.track_strips[0].volume,
            self.track_strips[1].volume,
            self.track_strips[2].volume,
            self.track_strips[3].volume,
        ];
        self.settings.track_pans = [
            self.track_strips[0].pan,
            self.track_strips[1].pan,
            self.track_strips[2].pan,
            self.track_strips[3].pan,
        ];
        if let Err(error) = self.settings.save_to_file(DawSettings::DEFAULT_FILENAME) {
            self.audio_device_status = Some(error);
        }
    }

    fn mark_project_modified(&mut self) {
        self.project_revision = self.project_revision.wrapping_add(1);
        self.project_dirty = true;
        self.project_status_message = Some("Unsaved changes · Ctrl+S to save".to_string());
    }

    fn load_audio_from_path(&mut self, path: PathBuf) {
        self.send_command(AudioCommand::StopSamplePreview);
        match AudioClip::from_audio_file(&path) {
            Ok(clip) => {
                self.mark_project_modified();
                let name = clip.name.clone();
                let dur = clip.duration_seconds();
                let sr = clip.sample_rate;
                self.clip_status_message = Some(format!("Loaded: {name} ({dur:.2}s, {sr} Hz)"));
                self.path_input = path.to_string_lossy().to_string();
                self.active_clip = Some(clip);
                self.audio_selection = None;
                self.audio_selection_anchor = None;
                self.load_current_clip_into_engine();
            }
            Err(err) => {
                self.clip_status_message = Some(format!("Failed to load audio: {err}"));
            }
        }
    }

    fn preview_sample_from_path(&mut self, path: PathBuf, ctx: egui::Context) {
        self.send_command(AudioCommand::StopSamplePreview);
        self.sample_preview_path = Some(path.clone());
        self.sample_preview_clip = None;
        self.sample_preview_error = None;
        let (tx, rx) = channel();
        self.sample_preview_load_rx = Some(rx);
        std::thread::spawn(move || {
            let result = load_instrument_audio(&path);
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    fn play_sample_preview(&mut self) {
        if let Some(clip) = &self.sample_preview_clip {
            self.send_command(AudioCommand::PreviewSample {
                samples: Arc::clone(&clip.samples),
                sample_rate: clip.sample_rate,
                frames: clip.frames,
            });
        }
    }

    fn stop_sample_preview(&mut self) {
        self.send_command(AudioCommand::StopSamplePreview);
    }

    fn attach_instrument_sample(
        &mut self,
        pattern_id: u64,
        part_idx: usize,
        path: PathBuf,
        clip: AudioClip,
    ) {
        self.stop_sample_preview();
        let is_flux = self
            .patterns
            .iter()
            .find(|pattern| pattern.id == pattern_id)
            .and_then(|pattern| pattern.parts.get(part_idx))
            .is_some_and(|part| part.instrument.plugin == PluginKind::FluxSampler);
        if is_flux {
            self.attach_flux_sample(pattern_id, part_idx, path, clip);
            return;
        }
        let Some(part) = self
            .patterns
            .iter_mut()
            .find(|pattern| pattern.id == pattern_id)
            .and_then(|pattern| pattern.parts.get_mut(part_idx))
        else {
            self.pattern_status_message =
                Some("The MIDI pattern no longer exists; sample was not assigned.".into());
            return;
        };
        let sample_id = self.next_instrument_sample_id;
        self.next_instrument_sample_id = sample_id.saturating_add(1).max(1);
        part.instrument.plugin = PluginKind::AudioSampler;
        part.instrument.sample_id = Some(sample_id);
        part.midi_clip.name = part.instrument.plugin.label().to_string();
        self.instrument_samples.push(InstrumentSample {
            id: sample_id,
            name: clip.name.clone(),
            sample_rate: clip.sample_rate,
            samples: Arc::clone(&clip.samples),
        });
        if self.editing_pattern_id == Some(pattern_id) && self.editing_pattern_part_idx == part_idx
        {
            self.active_midi_clip.name = part.midi_clip.name.clone();
        }
        self.instrument_sample_path_input = path.to_string_lossy().to_string();
        self.sync_pattern_arrangement_with_engine();
        self.sync_arrangement_with_engine();
        self.mark_project_modified();
        self.pattern_status_message = Some(format!(
            "Loaded '{}' as an Audio Sampler instrument.",
            clip.name
        ));
    }

    fn attach_flux_sample(
        &mut self,
        pattern_id: u64,
        part_idx: usize,
        path: PathBuf,
        clip: AudioClip,
    ) {
        let mut instrument = match self
            .patterns
            .iter()
            .find(|pattern| pattern.id == pattern_id)
            .and_then(|pattern| pattern.parts.get(part_idx))
        {
            Some(part) => part.instrument,
            None => {
                self.pattern_status_message =
                    Some("The MIDI pattern no longer exists; sample was not assigned.".into());
                return;
            }
        };
        instrument.plugin = PluginKind::FluxSampler;
        let flux_id = self.ensure_flux_sampler(&mut instrument);
        let sample_id = self.next_instrument_sample_id;
        self.next_instrument_sample_id = sample_id.saturating_add(1).max(1);
        let clip_name = clip.name.clone();
        let sample = InstrumentSample {
            id: sample_id,
            name: clip_name.clone(),
            sample_rate: clip.sample_rate,
            samples: Arc::clone(&clip.samples),
        };
        if let Some(flux) = self.flux_samplers.iter_mut().find(|f| f.id == flux_id) {
            flux.set_sample(sample);
        }
        if let Some(part) = self
            .patterns
            .iter_mut()
            .find(|pattern| pattern.id == pattern_id)
            .and_then(|pattern| pattern.parts.get_mut(part_idx))
        {
            part.instrument = instrument;
            part.midi_clip.name = PluginKind::FluxSampler.label().to_string();
        }
        self.flux_ui_state.selected_slice_idx = 0;
        self.flux_ui_state.zoom = 1.0;
        self.flux_ui_state.pan = 0.0;
        self.instrument_sample_path_input = path.to_string_lossy().to_string();
        self.sync_flux_samplers_with_engine();
        self.sync_pattern_arrangement_with_engine();
        self.sync_arrangement_with_engine();
        self.mark_project_modified();
        self.pattern_status_message =
            Some(format!("Loaded '{clip_name}' into Flux."));
    }

    fn load_instrument_sample_from_path(&mut self, pattern_id: u64, part_idx: usize) {
        if self.instrument_sample_load_rx.is_some() {
            return;
        }
        let path = PathBuf::from(self.instrument_sample_path_input.trim());
        if path.as_os_str().is_empty() {
            self.pattern_status_message = Some("Enter an audio sample path.".into());
            return;
        }
        let (tx, rx) = channel();
        self.instrument_sample_load_rx = Some(rx);
        self.pattern_status_message = Some("Loading instrument sample...".into());
        std::thread::spawn(move || {
            let result =
                load_instrument_audio(&path).map(|clip| Some((pattern_id, part_idx, path, clip)));
            let _ = tx.send(result);
        });
    }

    fn capture_project(&self) -> Result<ProjectSnapshot, String> {
        ProjectSnapshot::capture(ProjectCapture {
            bpm: self.bpm,
            time_signature: [self.time_sig_num, self.time_sig_den],
            playhead_frame: self.telemetry.playhead_frame,
            master_volume: self.volume,
            master_muted: self.muted,
            master_effects: self.master_effects,
            looping: self.looping,
            playback_source: self.playback_source,
            metronome_enabled: self.metronome_enabled,
            metronome_volume: self.metronome_volume,
            active_midi_clip: &self.active_midi_clip,
            active_audio_clip: self.active_clip.as_ref(),
            tracks: &self.track_strips,
            effects: &self.track_effects,
            track_count: self.mixer_track_count,
            arrangement: &self.arrangement,
            patterns: &self.patterns,
            instrument_samples: &self.instrument_samples,
            flux_samplers: &self.flux_samplers,
            selected_pattern_id: self.selected_pattern_id,
        })
    }

    fn capture_render_config(&self) -> OfflineRenderConfig {
        OfflineRenderConfig {
            bpm: self.bpm,
            time_signature: [self.time_sig_num, self.time_sig_den],
            master_volume: self.volume,
            master_muted: self.muted,
            master_effects: self.master_effects,
            active_audio_clip: self.active_clip.clone(),
            tracks: self.track_strips,
            effects: self.track_effects,
            arrangement: self.arrangement.clone(),
            patterns: self.patterns.clone(),
            instrument_samples: self.instrument_samples.clone(),
            flux_samplers: self.flux_samplers.clone(),
            plugin_manager: Some(self.plugin_manager.clone()),
        }
    }

    fn has_pending_file_operation(&self) -> bool {
        self.file_dialog_rx.is_some()
            || self.midi_import_rx.is_some()
            || self.midi_export_rx.is_some()
            || self.instrument_sample_load_rx.is_some()
            || self.sample_preview_load_rx.is_some()
            || self.project_open_rx.is_some()
            || self.project_save_rx.is_some()
            || self.export_wav_rx.is_some()
            || self.pattern_audio_export_rx.is_some()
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

    fn export_pattern_audio_dialog(
        &mut self,
        pattern: MidiPattern,
        format: PatternAudioFormat,
        frame: &eframe::Frame,
    ) {
        if self.pattern_audio_export_rx.is_some() {
            return;
        }
        let mut render_config = self.capture_render_config();
        render_config.arrangement = pattern.to_arrangement(self.time_sig_num);
        render_config.patterns = vec![pattern.clone()];
        render_config.active_audio_clip = None;
        let filename = pattern
            .name
            .chars()
            .map(|character| {
                if character.is_control() || "<>:\"/\\|?*".contains(character) {
                    '_'
                } else {
                    character
                }
            })
            .collect::<String>();
        let (filter_name, extension) = match format {
            PatternAudioFormat::Wav => ("WAV Audio", "wav"),
            PatternAudioFormat::Mp3 => ("MP3 Audio", "mp3"),
        };
        let (tx, rx) = channel();
        self.pattern_audio_export_rx = Some(rx);
        self.export_status_message = Some(format!(
            "Choose a {extension} destination for '{}'...",
            pattern.name
        ));
        let dialog = rfd::FileDialog::new()
            .add_filter(filter_name, &[extension])
            .set_file_name(format!("{filename}.{extension}"))
            .set_title(format!("Export Pattern as {extension}"))
            .set_parent(frame);
        std::thread::spawn(move || {
            let result = dialog
                .save_file()
                .map(|mut path| {
                    path.set_extension(extension);
                    match format {
                        PatternAudioFormat::Wav => render_to_wav(render_config, &path),
                        PatternAudioFormat::Mp3 => render_to_mp3(render_config, &path),
                    }
                    .map(|()| path)
                })
                .transpose();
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
        self.mixer_track_count = project.track_count;
        self.selected_mixer_track_idx = self.selected_mixer_track_idx.min(project.track_count - 1);
        self.active_midi_clip = project.active_midi_clip;
        self.active_clip = project.active_audio_clip;
        self.audio_selection = None;
        self.audio_selection_anchor = None;
        self.arrangement = project.arrangement;
        self.patterns = project.patterns;
        self.instrument_samples = project.instrument_samples;
        self.flux_samplers = project.flux_samplers;
        self.next_flux_id = self
            .flux_samplers
            .iter()
            .map(|flux| flux.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
            .max(1);
        self.next_instrument_sample_id = self
            .instrument_samples
            .iter()
            .map(|sample| sample.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
            .max(1);
        self.plugin_picker_target = None;
        self.plugin_editor_part = None;
        self.playlist_pattern_clip_options = None;
        self.rename_pattern_target = None;
        self.effect_picker_target = None;
        self.effect_picker_selection = EffectPluginKind::OxideLimiter;
        self.effect_editor_target = None;
        self.selected_pattern_id = project.selected_pattern_id;
        self.next_pattern_id = self
            .patterns
            .iter()
            .map(|pattern| pattern.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
            .max(1);
        self.track_effects = std::array::from_fn(|index| project.tracks[index].effects);
        self.master_effects = project.master_effects;
        for (index, saved_track) in project.tracks.iter().enumerate() {
            let strip = &mut self.track_strips[index];
            strip.volume = saved_track.volume;
            strip.target_volume = saved_track.volume;
            strip.pan = saved_track.pan;
            strip.target_pan = saved_track.pan;
            strip.muted = saved_track.muted;
            strip.soloed = saved_track.soloed;
        }
        self.arrangement_state.clear_selection();
        self.editing_arrangement_clip_id = None;
        self.editing_pattern_id = None;
        self.editing_pattern_part_idx = 0;
        self.project_path = Some(path.clone());
        self.project_path_input = path.to_string_lossy().to_string();
        self.project_revision = self.project_revision.wrapping_add(1);
        self.active_view = ActiveView::Arrangement;

        if self.active_clip.is_some() {
            self.load_current_clip_into_engine();
        } else {
            self.send_command(AudioCommand::UnloadClip);
        }
        self.sync_arrangement_with_engine();
        self.sync_pattern_arrangement_with_engine();
        self.save_settings();
        self.send_command(AudioCommand::SetVolume(self.volume));
        self.send_command(AudioCommand::Mute(self.muted));
        self.send_command(AudioCommand::SetMasterEffects(self.master_effects));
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

    fn request_new_project(&mut self) {
        if self.project_open_rx.is_some() || self.project_save_rx.is_some() {
            return;
        }
        if self.project_dirty {
            self.pending_project_open = Some(PendingProjectOpen::NewProject);
            return;
        }
        self.new_project();
    }

    fn new_project(&mut self) {
        self.playing = false;
        self.send_command(AudioCommand::Pause);

        let track_volumes = self.settings.track_volumes;
        let track_pans = self.settings.track_pans;
        let sample_rate = self.engine.as_ref().map_or(44100, |engine| engine.sample_rate);

        self.bpm = self.settings.bpm;
        self.time_sig_num = 4;
        self.time_sig_den = 4;
        self.clock = TransportClock::new(sample_rate as f64, self.bpm, 4, 4);
        self.volume = self.settings.volume;
        self.muted = false;
        self.looping = true;
        self.playback_source = PlaybackSource::Playlist;
        self.metronome_enabled = false;
        self.metronome_volume = 0.6;
        self.tap_tempo_times.clear();

        self.tracks = TrackMetadata::default_tracks();
        self.track_strips = std::array::from_fn(|index| {
            TrackChannelStrip::new(track_volumes[index], track_pans[index])
        });
        self.track_effects = [TrackEffectsConfig::default(); MAX_TRACKS];
        self.master_effects = TrackEffectsConfig::default();
        self.mixer_track_count = 4;
        self.selected_mixer_track_idx = 0;

        self.active_clip = None;
        self.audio_selection = None;
        self.audio_selection_anchor = None;
        self.active_midi_clip = MidiClip::new("MIDI Pattern 1", 4.0);
        self.piano_roll_state = PianoRollState::default();
        self.arrangement = Arrangement::new(16);
        self.arrangement_state = ArrangementState::default();
        self.editing_arrangement_clip_id = None;
        self.editing_pattern_id = None;
        self.editing_pattern_part_idx = 0;
        self.patterns = Vec::new();
        self.selected_pattern_id = None;
        self.next_pattern_id = 1;
        self.pattern_name_input = "Pattern 1".to_string();
        self.rename_pattern_target = None;
        self.rename_pattern_input = String::new();
        self.playlist_pattern_clip_options = None;
        self.pattern_track_idx = 1;
        self.pattern_status_message = None;
        self.instrument_samples = Vec::new();
        self.next_instrument_sample_id = 1;
        self.flux_samplers = Vec::new();
        self.next_flux_id = 1;
        self.flux_ui_state = FluxSamplerUiState::default();
        self.instrument_sample_path_input = String::new();
        self.sample_preview_path = None;
        self.sample_preview_clip = None;
        self.sample_preview_load_rx = None;
        self.sample_preview_error = None;
        self.plugin_picker_target = None;
        self.plugin_picker_selection = PluginKind::OxideSynth;
        self.plugin_editor_part = None;
        self.effect_picker_target = None;
        self.effect_picker_selection = EffectPluginKind::OxideLimiter;
        self.effect_editor_target = None;
        self.eq_active_band = 0;
        self.vst_editor_target = None;
        self.vst3_editor_window = None;
        self.mixer_status_message = None;
        self.clip_status_message =
            Some("Load a WAV or MP3 file to add audio to the Playlist.".to_string());
        self.midi_status_message = Some(
            "MIDI editor ready. Routed MIDI clips play through OxyGen Synth.".to_string(),
        );
        self.arrangement_status_message = Some(
            "Empty Playlist ready with 4 lanes. Add more lanes as your song structure grows."
                .to_string(),
        );

        self.project_path = None;
        self.project_path_input = String::new();
        self.project_dirty = true;
        self.project_revision = self.project_revision.wrapping_add(1);
        self.project_status_message = Some(format!(
            "New unsaved project · Oxide schema v{}",
            crate::audio::project::SCHEMA_VERSION
        ));
        self.pending_project_open = None;
        self.project_open_rx = None;
        self.project_save_rx = None;
        self.file_dialog_rx = None;
        self.instrument_sample_load_rx = None;
        self.midi_import_rx = None;
        self.midi_export_rx = None;
        self.midi_path_input = String::new();
        self.export_wav_rx = None;
        self.pattern_audio_export_rx = None;
        self.export_status_message = None;
        self.meter_l = 0.0;
        self.meter_r = 0.0;
        self.telemetry = AudioTelemetry::default();
        self._disposed_clips.clear();

        self.send_command(AudioCommand::UnloadClip);
        self.send_command(AudioCommand::UpdateArrangement(Arc::new(self.arrangement.clone())));
        let midi_events = compile_midi_events(&self.arrangement, &self.patterns);
        self.send_command(AudioCommand::UpdateMidiEvents {
            source: PlaybackSource::Playlist,
            events: Arc::from(midi_events),
        });
        let pattern_arrangement = Arrangement::new(4);
        self.send_command(AudioCommand::UpdatePatternArrangement(Arc::new(
            pattern_arrangement.clone(),
        )));
        let pattern_events = compile_midi_events(&pattern_arrangement, &self.patterns);
        self.send_command(AudioCommand::UpdateMidiEvents {
            source: PlaybackSource::Pattern,
            events: Arc::from(pattern_events),
        });
        self.send_command(AudioCommand::UpdateInstrumentSamples(Arc::from(
            self.instrument_samples.clone(),
        )));
        self.send_command(AudioCommand::UpdateFluxSamplers(Arc::from(
            self.flux_samplers.clone(),
        )));
        for command in [
            AudioCommand::SetVolume(self.volume),
            AudioCommand::Mute(self.muted),
            AudioCommand::SetMasterEffects(self.master_effects),
            AudioCommand::SetLooping(self.looping),
            AudioCommand::SetPlaybackSource(self.playback_source),
            AudioCommand::SetBpm(self.bpm),
            AudioCommand::SetTimeSignature {
                num: self.time_sig_num,
                den: self.time_sig_den,
            },
            AudioCommand::SetMetronome(self.metronome_enabled),
            AudioCommand::SetMetronomeVolume(self.metronome_volume),
        ] {
            self.send_command(command);
        }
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
        self.send_command(AudioCommand::Seek(0));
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
                    match self.file_dialog_kind {
                        FileDialogKind::AudioFile => {
                            self.load_audio_from_path(path);
                        }
                        FileDialogKind::DrumkitFolder => {
                            if path.is_dir() {
                                self.settings.drumkit_custom_paths.push(path.clone());
                                self.persist_settings();
                                self.clip_status_message = Some(format!("Added drumkit folder: {}", path.display()));
                            }
                        }
                    }
                    self.file_dialog_rx = None;
                }
                Ok(None) => {
                    self.file_dialog_rx = None;
                    self.clip_status_message = Some(
                        "No file was selected; the chooser was cancelled or unavailable. You can enter an audio path below.".to_string(),
                    );
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.file_dialog_rx = None;
                    self.clip_status_message =
                        Some("Audio file chooser stopped before it could finish.".to_string());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(rx) = &self.instrument_sample_load_rx {
            match rx.try_recv() {
                Ok(Ok(Some((pattern_id, part_idx, path, clip)))) => {
                    self.instrument_sample_load_rx = None;
                    self.attach_instrument_sample(pattern_id, part_idx, path, clip);
                }
                Ok(Ok(None)) => {
                    self.instrument_sample_load_rx = None;
                    self.pattern_status_message = Some(
                        "No sample was selected; the chooser was cancelled or unavailable."
                            .to_string(),
                    );
                }
                Ok(Err(error)) => {
                    self.instrument_sample_load_rx = None;
                    self.pattern_status_message =
                        Some(format!("Could not load instrument sample: {error}"));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.instrument_sample_load_rx = None;
                    self.pattern_status_message =
                        Some("Instrument sample loading stopped before it could finish.".into());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }

        if let Some(rx) = &self.sample_preview_load_rx {
            match rx.try_recv() {
                Ok(Ok(clip)) => {
                    self.sample_preview_load_rx = None;
                    self.sample_preview_clip = Some(clip);
                    self.play_sample_preview();
                }
                Ok(Err(error)) => {
                    self.sample_preview_load_rx = None;
                    self.sample_preview_error = Some(format!("Could not preview sample: {error}"));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.sample_preview_load_rx = None;
                    self.sample_preview_error =
                        Some("Sample preview loading stopped unexpectedly.".to_string());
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
                            self.persist_settings();
                            self.commit_active_midi_clip();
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

        if let Some(rx) = &self.pattern_audio_export_rx {
            match rx.try_recv() {
                Ok(Ok(Some(path))) => {
                    self.pattern_audio_export_rx = None;
                    self.export_status_message =
                        Some(format!("Pattern audio exported to {}.", path.display()));
                }
                Ok(Ok(None)) => {
                    self.pattern_audio_export_rx = None;
                    self.export_status_message = Some(
                        "Pattern audio export cancelled; no destination was selected.".to_string(),
                    );
                }
                Ok(Err(error)) => {
                    self.pattern_audio_export_rx = None;
                    self.export_status_message =
                        Some(format!("Pattern audio export failed: {error}"));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.pattern_audio_export_rx = None;
                    self.export_status_message =
                        Some("Pattern audio export stopped before it could finish.".to_string());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    fn open_audio_dialog(&mut self, frame: &eframe::Frame) {
        self.file_dialog_kind = FileDialogKind::AudioFile;
        let (tx, rx) = channel();
        self.file_dialog_rx = Some(rx);
        self.clip_status_message = Some("Opening file chooser...".to_string());

        let dialog = rfd::FileDialog::new()
            .add_filter("Audio", &["wav", "wave", "mp3"])
            .set_title("Select Audio File")
            .set_parent(frame);

        std::thread::spawn(move || {
            let _ = tx.send(dialog.pick_file());
        });
    }

    fn open_instrument_sample_dialog(
        &mut self,
        frame: &eframe::Frame,
        pattern_id: u64,
        part_idx: usize,
    ) {
        if self.instrument_sample_load_rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        self.instrument_sample_load_rx = Some(rx);
        self.pattern_status_message = Some("Choose an instrument sample...".to_string());
        let dialog = rfd::FileDialog::new()
            .add_filter("Audio", &["wav", "wave", "mp3"])
            .set_title("Select Instrument Sample")
            .set_parent(frame);
        std::thread::spawn(move || {
            let result = dialog
                .pick_file()
                .map(|path| {
                    load_instrument_audio(&path).map(|clip| (pattern_id, part_idx, path, clip))
                })
                .transpose();
            let _ = tx.send(result);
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
                self.persist_settings();
            }
        }
    }
    fn handle_virtual_midi_keyboard(&mut self, ctx: &egui::Context) {
        let base_note = (self.virtual_midi_octave.clamp(1, 7) as i16 + 1) * 12;
        let track_idx = self.selected_mixer_track_idx.min(MAX_TRACKS - 1);

        let focused = ctx.input(|i| i.focused);
        if !self.key_mapping_enabled || ctx.egui_wants_keyboard_input() || !focused {
            if !self.held_virtual_keys.is_empty() {
                self.held_virtual_keys.clear();
                self.piano_roll_state.pressed_pitches.clear();
                self.send_command(AudioCommand::AllLiveNotesOff);
            }
            return;
        }

        const KEY_MAP: &[(egui::Key, i16)] = &[
            // Lower octave: Z-M with sharps on S, D, G, H, J
            (egui::Key::Z, 0),
            (egui::Key::S, 1),
            (egui::Key::X, 2),
            (egui::Key::D, 3),
            (egui::Key::C, 4),
            (egui::Key::V, 5),
            (egui::Key::G, 6),
            (egui::Key::B, 7),
            (egui::Key::H, 8),
            (egui::Key::N, 9),
            (egui::Key::J, 10),
            (egui::Key::M, 11),
            // Upper octave: Q-U with sharps on 2, 3, 5, 6, 7
            (egui::Key::Q, 12),
            (egui::Key::Num2, 13),
            (egui::Key::W, 14),
            (egui::Key::Num3, 15),
            (egui::Key::E, 16),
            (egui::Key::R, 17),
            (egui::Key::Num5, 18),
            (egui::Key::T, 19),
            (egui::Key::Num6, 20),
            (egui::Key::Y, 21),
            (egui::Key::Num7, 22),
            (egui::Key::U, 23),
        ];

        ctx.input(|input| {
            for &(key, semitone) in KEY_MAP {
                let note = (base_note + semitone).clamp(0, 127) as u8;
                let is_down = input.key_down(key);
                let was_held = self.held_virtual_keys.contains(&key);
                if is_down && !was_held && !input.modifiers.command && !input.modifiers.ctrl {
                    self.held_virtual_keys.insert(key);
                    self.piano_roll_state.pressed_pitches.insert(note);
                    self.send_command(AudioCommand::LiveNoteOn {
                        note,
                        velocity: self.virtual_midi_velocity,
                        track_idx,
                    });
                } else if !is_down && was_held {
                    self.held_virtual_keys.remove(&key);
                    self.piano_roll_state.pressed_pitches.remove(&note);
                    self.send_command(AudioCommand::LiveNoteOff { note, track_idx });
                }
            }
        });
    }
}

impl eframe::App for DawApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.poll_telemetry();
        self.poll_update_check();
        self.handle_virtual_midi_keyboard(ui.ctx());
        if self.update_install_rx.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        if self.poll_update_install() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let shortcuts = if ui.ctx().egui_wants_keyboard_input() {
            (
                false, false, false, false, false, false, false, false, false, false, false, false,
            )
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
                    input.modifiers.command && input.key_pressed(egui::Key::A),
                    input.key_pressed(egui::Key::Delete)
                        || input.key_pressed(egui::Key::Backspace),
                    input.key_pressed(egui::Key::Escape),
                    input.modifiers.command && input.key_pressed(egui::Key::N),
                )
            })
        };
        if shortcuts.8 {
            match self.active_view {
                ActiveView::Arrangement => {
                    self.arrangement_state
                        .select_all_clips(&self.arrangement);
                }
                ActiveView::PianoRoll => {
                    self.piano_roll_state
                        .select_all_notes(&self.active_midi_clip);
                }
                _ => {}
            }
        }
        if shortcuts.9 {
            match self.active_view {
                ActiveView::Arrangement
                    if self
                        .arrangement_state
                        .delete_selected_clips(&mut self.arrangement) =>
                {
                    self.sync_arrangement_with_engine();
                }
                ActiveView::PianoRoll
                    if self
                        .piano_roll_state
                        .delete_selected_notes(&mut self.active_midi_clip) =>
                {
                    self.commit_active_midi_clip();
                }
                _ => {}
            }
        }
        if shortcuts.10 {
            match self.active_view {
                ActiveView::Arrangement => self.arrangement_state.clear_selection(),
                ActiveView::PianoRoll => self.piano_roll_state.clear_selection(),
                _ => {}
            }
        }
        if shortcuts.0 {
            self.open_project_dialog(frame);
        }
        if shortcuts.11 {
            self.request_new_project();
        }

        fn render_external_plugin_controls(
            ui: &mut egui::Ui,
            plugin_manager: &crate::audio::vst_host::ExternalPluginManager,
            slot_id: u64,
        ) {
            let mut parameters = plugin_manager.get_parameters(slot_id);
            if parameters.is_empty() {
                ui.label("This plugin does not currently expose editable host parameters.");
                return;
            }

            let mut parameter_error = None;
            egui::ScrollArea::vertical().show(ui, |ui| {
                for parameter in &mut parameters {
                    let mut value = parameter.value;
                    ui.horizontal(|ui| {
                        ui.label(&parameter.name);
                        if ui
                            .add(
                                egui::Slider::new(&mut value, parameter.min..=parameter.max)
                                    .suffix(&parameter.label),
                            )
                            .changed()
                        {
                            if let Err(error) =
                                plugin_manager.set_parameter(slot_id, parameter.id, value)
                            {
                                parameter_error = Some(error);
                            }
                        }

                    });
                }
            });

            if let Some(error) = parameter_error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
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
                if (self.active_view == ActiveView::PianoRoll
                    || self.active_view == ActiveView::Pattern)
                    && (self.editing_pattern_id.is_some() || self.selected_pattern_id.is_some())
                {
                    if self.playback_source != PlaybackSource::Pattern {
                        self.playback_source = PlaybackSource::Pattern;
                        self.send_command(AudioCommand::SetPlaybackSource(self.playback_source));
                        self.sync_pattern_arrangement_with_engine();
                    }
                }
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

        // Drag and drop supported audio files.
        let dropped_files = ui.ctx().input(|i| i.raw.dropped_files.clone());
        for file in dropped_files {
            let path = file.path().to_path_buf();
            if path.exists() {
                self.load_audio_from_path(path);
                break;
            }
        }

        if self.playing
            || self.telemetry.sample_preview_playing
            || self.sample_preview_load_rx.is_some()
            || self.meter_l > 0.001
            || self.meter_r > 0.001
        {
            ui.ctx().request_repaint();
        }

        // --- CUSTOM TITLEBAR (frameless window) ---
        let titlebar_height = 36.0;
        egui::Panel::top("titlebar")
            .frame(egui::Frame::new().fill(egui::Color32::from_rgb(22, 24, 28)).stroke(egui::Stroke::NONE))
            .exact_size(titlebar_height)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_min_height(titlebar_height);
                    ui.set_max_height(titlebar_height);
                    // Drag region (left side - icon + title)
                    let drag_rect = ui
                        .allocate_ui_with_layout(
                            egui::vec2(ui.available_width() - 120.0, titlebar_height),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {},
                        )
                        .response
                        .rect;

                    // Check for drag to move window
                    if ui.input(|i| i.pointer.button_down(egui::PointerButton::Primary))
                        && drag_rect.contains(ui.input(|i| i.pointer.hover_pos().unwrap_or_default()))
                    {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }

                    ui.add(
                        egui::Image::new(&self.oxide_icon).fit_to_exact_size(egui::vec2(24.0, 24.0)),
                    );
                    ui.add_space(8.0);
                    ui.heading(egui::RichText::new("OXIDE").size(18.0).color(egui::Color32::from_rgb(0, 215, 230)));
                    ui.add_space(16.0);

                    // File menu
                    ui.menu_button("File", |ui| {
                        if ui.button("New Project   Ctrl+N").clicked() {
                            self.request_new_project();
                            ui.close();
                        }
                        ui.separator();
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

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    // Settings menu
                    ui.menu_button("Settings", |ui| {
                        if ui.button("Audio").clicked() {
                            self.active_view = ActiveView::Settings;
                            ui.close();
                        }
                        if ui.button("Folders").clicked() {
                            self.active_view = ActiveView::Settings;
                            ui.close();
                        }
                    });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    // Project name
                    ui.label(
                        egui::RichText::new(
                            self.project_path
                                .as_ref()
                                .and_then(|path| path.file_name())
                                .and_then(|name| name.to_str())
                                .unwrap_or("Untitled Project"),
                        )
                        .strong()
                        .color(egui::Color32::from_rgb(200, 210, 220)),
                    );

                    if let Some(message) = &self.project_status_message {
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(message)
                                .small()
                                .color(if self.project_dirty {
                                    egui::Color32::from_rgb(240, 180, 90)
                                } else {
                                    egui::Color32::from_rgb(150, 195, 205)
                                }),
                        );
                    }

                    if let Some(message) = &self.export_status_message {
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(message)
                                .small()
                                .color(egui::Color32::from_rgb(130, 205, 235)),
                        );
                    }

                    // Window controls (right side)
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Close button
                        let close_response = ui.add_sized(
                            [44.0, titlebar_height],
                            egui::Button::new(
                                egui::RichText::new("✕").size(14.0).color(egui::Color32::WHITE),
                            )
                            .fill(egui::Color32::TRANSPARENT)
                            .corner_radius(egui::CornerRadius::ZERO),
                        );
                        if close_response.hovered() {
                            ui.painter().rect_filled(
                                close_response.rect,
                                0.0,
                                egui::Color32::from_rgb(220, 50, 50),
                            );
                        }
                        if close_response.clicked() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }

                        // Maximize/Restore button
                        let maximize_response = ui.add_sized(
                            [44.0, titlebar_height],
                            egui::Button::new(
                                egui::RichText::new("⬜").size(14.0).color(egui::Color32::WHITE),
                            )
                            .fill(egui::Color32::TRANSPARENT)
                            .corner_radius(egui::CornerRadius::ZERO),
                        );
                        if maximize_response.hovered() {
                            ui.painter().rect_filled(
                                maximize_response.rect,
                                0.0,
                                egui::Color32::from_rgb(55, 60, 70),
                            );
                        }
                        if maximize_response.clicked() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false))));
                        }

                        // Minimize button
                        let minimize_response = ui.add_sized(
                            [44.0, titlebar_height],
                            egui::Button::new(
                                egui::RichText::new("—").size(16.0).color(egui::Color32::WHITE),
                            )
                            .fill(egui::Color32::TRANSPARENT)
                            .corner_radius(egui::CornerRadius::ZERO),
                        );
                        if minimize_response.hovered() {
                            ui.painter().rect_filled(
                                minimize_response.rect,
                                0.0,
                                egui::Color32::from_rgb(55, 60, 70),
                            );
                        }
                        if minimize_response.clicked() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                    });
                });
            });

        // --- LEFT SIDEBAR (collapsible file browser with drumkit folders) ---
        if self.sidebar_open {
            let sidebar_width = self.sidebar_width;
            egui::Panel::left("sidebar")
                .frame(
                    egui::Frame::new()
                        .fill(egui::Color32::from_rgb(26, 28, 32))
                        .stroke(egui::Stroke::NONE)
                        .inner_margin(egui::Margin::symmetric(12, 10)),
                )
                .resizable(true)
                .min_size(180.0)
                .max_size(400.0)
                .exact_size(sidebar_width)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("sidebar_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 5.0);
                            ui.vertical(|ui| {
                        // Sidebar header with toggle
                        ui.horizontal(|ui| {
                            self.icons.show(ui, crate::ui::icons::IconName::Browser);
                            ui.heading(egui::RichText::new("Browser").size(16.0).color(egui::Color32::from_rgb(180, 200, 220)));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let collapse_handle = self.icons.get(crate::ui::icons::IconName::BrowserCollapse);
                                if ui
                                    .add(
                                        egui::Button::image(
                                            egui::Image::new(collapse_handle)
                                                .fit_to_exact_size(egui::vec2(16.0, 16.0)),
                                        )
                                        .small(),
                                    )
                                    .on_hover_text("Collapse sidebar")
                                    .clicked()
                                {
                                    self.sidebar_open = !self.sidebar_open;
                                }
                            });
                        });
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(4.0);

                        // Project folder section
                        ui.label(egui::RichText::new("PROJECT").small().strong().color(egui::Color32::from_rgb(120, 140, 160)));
                        ui.add_space(4.0);
                        if let Some(path) = &self.project_path {
                            if let Some(parent) = path.parent() {
                                ui.label(egui::RichText::new(parent.display().to_string()).small().monospace().color(egui::Color32::from_rgb(160, 180, 200)));
                            }
                            ui.label(egui::RichText::new(path.file_name().unwrap().to_string_lossy()).small().monospace().color(egui::Color32::from_rgb(200, 210, 220)));
                        } else {
                            ui.label(egui::RichText::new("No project loaded").small().italics().color(egui::Color32::from_rgb(100, 110, 120)));
                        }
                        ui.add_space(8.0);
                        ui.label(egui::RichText::new("PATTERNS").small().strong().color(egui::Color32::from_rgb(120, 140, 160)));
                        if self.patterns.is_empty() {
                            ui.label(egui::RichText::new("No patterns in this project").small().italics().color(egui::Color32::from_rgb(100, 110, 120)));
                        } else {
                            let mut pattern_to_open = None;
                            for pattern in &self.patterns {
                                let response = sidebar_drag_row(
                                    ui,
                                    &self.icons,
                                    ui.make_persistent_id(("sidebar_pattern", pattern.id)),
                                    SidebarDragPayload::Pattern(pattern.id),
                                    IconName::Pattern,
                                    &pattern.name,
                                    "Double-click to open; drag into the Playlist.",
                                );
                                if response.inner.double_clicked() {
                                    pattern_to_open = Some(pattern.id);
                                }
                            }
                            if let Some(pattern_id) = pattern_to_open {
                                self.open_pattern_view(pattern_id);
                            }
                        }
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(4.0);

                        // DRUMKIT FOLDERS section
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("DRUMKITS").small().strong().color(egui::Color32::from_rgb(120, 140, 160)));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let add_handle = self.icons.get(crate::ui::icons::IconName::Add);
                                if ui
                                    .add(
                                        egui::Button::image(
                                            egui::Image::new(add_handle)
                                                .fit_to_exact_size(egui::vec2(14.0, 14.0)),
                                        )
                                        .small(),
                                    )
                                    .on_hover_text("Add drumkit folder")
                                    .clicked()
                                {
                                    self.file_dialog_kind = FileDialogKind::DrumkitFolder;
                                    let (tx, rx) = channel();
                                    self.file_dialog_rx = Some(rx);
                                    self.clip_status_message = Some("Choose a drumkit folder...".to_string());
                                    let dialog = rfd::FileDialog::new()
                                        .set_title("Select Drumkit Folder")
                                        .set_parent(frame)
                                        .pick_folder();
                                    std::thread::spawn(move || {
                                        let _ = tx.send(dialog);
                                    });
                                }
                            });
                        });
                        ui.add_space(4.0);

                        if self.settings.drumkit_custom_paths.is_empty() {
                            ui.label(egui::RichText::new("No drumkit folders configured").small().italics().color(egui::Color32::from_rgb(100, 110, 120)));
                            ui.add_space(4.0);
                            ui.label(egui::RichText::new("Click + to add a folder with .wav/.mp3 samples").small().italics().color(egui::Color32::from_rgb(80, 90, 100)));
                        } else {
                            // Scrollable area for drumkit folders
                            egui::ScrollArea::vertical()
                                .id_salt("drumkit_folders_scroll")
                                .auto_shrink([false, true])
                                .max_height(300.0)
                                .show(ui, |ui| {
                                    // Collect folders to remove to avoid borrow issues
                                    let mut folder_to_remove: Option<usize> = None;
                                    let mut audio_file_to_preview: Option<PathBuf> = None;
                                    let mut audio_file_to_load: Option<PathBuf> = None;
                                    
                                    for (folder_idx, folder_path) in self.settings.drumkit_custom_paths.iter().enumerate() {
                                        let folder_name = folder_path
                                            .file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or("Unknown Folder");
                                        
                                        let root_id = ui.make_persistent_id((
                                            "sidebar_drumkit_root",
                                            folder_idx,
                                            folder_path,
                                        ));
                                        let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
                                            ui.ctx(),
                                            root_id,
                                            true,
                                        );

                                        ui.group(|ui| {
                                            let header_response = ui.horizontal(|ui| {
                                                state.show_toggle_button(
                                                    ui,
                                                    egui::collapsing_header::paint_default_icon,
                                                );
                                                self.icons.show(ui, crate::ui::icons::IconName::Folder);
                                                let label_response = ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(folder_name)
                                                            .small()
                                                            .strong()
                                                            .color(egui::Color32::from_rgb(180, 210, 230)),
                                                    )
                                                    .sense(egui::Sense::click()),
                                                );
                                                if label_response.clicked() {
                                                    state.toggle(ui);
                                                }
                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                    if ui.small_button("✕").on_hover_text("Remove folder").clicked() {
                                                        folder_to_remove = Some(folder_idx);
                                                    }
                                                });
                                            });
                                            state.show_body_indented(&header_response.response, ui, |ui| {
                                                ui.add_space(2.0);
                                                render_drumkit_folder_contents(
                                                    ui,
                                                    &self.icons,
                                                    folder_path,
                                                    0,
                                                    &mut audio_file_to_preview,
                                                    &mut audio_file_to_load,
                                                );
                                            });
                                        });
                                        ui.add_space(4.0);
                                    }
                                    
                                    // Remove folder if requested (after loop to avoid borrow issues)
                                    if let Some(idx) = folder_to_remove {
                                        self.settings.drumkit_custom_paths.remove(idx);
                                        self.persist_settings();
                                    }
                                    
                                    if let Some(path) = audio_file_to_preview {
                                        self.preview_sample_from_path(path, ui.ctx().clone());
                                    }

                                    if let Some(path) = audio_file_to_load {
                                        self.load_audio_from_path(path);
                                    }
                                });
                        }
                        
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(4.0);

                        // Plugin browser section
                        ui.label(egui::RichText::new("PLUGINS").small().strong().color(egui::Color32::from_rgb(120, 140, 160)));
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new("Generative:").small().color(egui::Color32::from_rgb(120, 150, 180)));
                        for (index, plugin) in PluginKind::builtin().into_iter().enumerate() {
                            if plugin.is_generative() {
                                let payload = SidebarDragPayload::Instrument(plugin);
                                let drag_id =
                                    ui.make_persistent_id(("sidebar_builtin_instrument", index));
                                sidebar_drag_row(
                                    ui,
                                    &self.icons,
                                    drag_id,
                                    payload,
                                    IconName::Plugin,
                                    plugin.label(),
                                    "Drag this instrument into the Pattern editor.",
                                );
                            }
                        }
                        // External plugins can be used as instruments or mixer effects.
                        let slots = self.plugin_manager.list_slots();
                        for (slot_id, desc, _track, _is_inst) in &slots {
                            let drag_id = ui.make_persistent_id(("sidebar_external_plugin", slot_id));
                            sidebar_drag_row(
                                ui,
                                &self.icons,
                                drag_id,
                                SidebarDragPayload::ExternalPlugin(*slot_id),
                                IconName::ExternalPlugin,
                                &format!("{} [{}]", desc.name, desc.format.label()),
                                "Drag to a Pattern editor part or a Mixer track.",
                            );
                        }

                        let loaded_plugin_ids: std::collections::HashSet<_> =
                            slots.iter().map(|(_, plugin, _, _)| plugin.id.as_str()).collect();
                        let discovered_plugins: Vec<_> = self
                            .plugin_scanner
                            .discovered
                            .iter()
                            .filter(|plugin| !loaded_plugin_ids.contains(plugin.id.as_str()))
                            .cloned()
                            .collect();
                        for descriptor in discovered_plugins {
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::Image::new(self.icons.get(IconName::ExternalPlugin))
                                        .fit_to_exact_size(egui::vec2(16.0, 16.0)),
                                );
                                ui.label(format!(
                                    "{} [{}]",
                                    descriptor.name,
                                    descriptor.format.label()
                                ))
                                .on_hover_text(descriptor.path.display().to_string());
                                if ui.small_button("Load").clicked() {
                                    let sample_rate = self
                                        .engine
                                        .as_ref()
                                        .map(|engine| engine.sample_rate as f64)
                                        .unwrap_or(44_100.0);
                                    match self.plugin_manager.load_plugin(
                                        descriptor.clone(),
                                        None,
                                        sample_rate,
                                    ) {
                                        Ok(_) => {
                                            self.plugin_manager_status = Some(format!(
                                                "Loaded {} [{}]. It can now be dragged to a Pattern or Mixer track.",
                                                descriptor.name,
                                                descriptor.format.label()
                                            ));
                                        }
                                        Err(error) => {
                                            self.plugin_manager_status = Some(format!(
                                                "Failed to load {}: {error}",
                                                descriptor.name
                                            ));
                                        }
                                    }
                                }
                            });
                        }
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new("Effects:").small().color(egui::Color32::from_rgb(120, 150, 180)));
                        for (index, plugin) in EffectPluginKind::ALL.into_iter().enumerate() {
                            let drag_id = ui.make_persistent_id(("sidebar_effect", index));
                            sidebar_drag_row(
                                ui,
                                &self.icons,
                                drag_id,
                                SidebarDragPayload::Effect(plugin),
                                IconName::Mixer,
                                plugin.label(),
                                "Drag this effect onto a mixer track.",
                            );
                        }

                        // Store sidebar width when resized
                        if let Some(rect) = ui.ctx().memory(|mem| mem.area_rect(egui::Id::unique("sidebar"))) {
                            if rect.width() > 180.0 && rect.width() < 400.0 {
                                self.sidebar_width = rect.width();
                            }
                        }
                    });
                });
            });
        } else {
            // Sidebar collapsed - show expand button on left edge
            egui::Area::new(egui::Id::unique("sidebar_toggle"))
                .anchor(egui::Align2::LEFT_CENTER, egui::vec2(4.0, 0.0))
                .show(ui.ctx(), |ui| {
                    let expand_handle = self.icons.get(crate::ui::icons::IconName::BrowserExpand);
                    if ui
                        .add_sized(
                            [32.0, 48.0],
                            egui::Button::image(
                                egui::Image::new(expand_handle)
                                    .fit_to_exact_size(egui::vec2(16.0, 16.0)),
                            )
                            .fill(egui::Color32::from_rgb(38, 42, 50)),
                        )
                        .on_hover_text("Expand sidebar")
                        .clicked()
                    {
                        self.sidebar_open = true;
                    }
                });
        }

        if self.sample_preview_path.is_some() {
            let preview_sample = self.sample_preview_clip.as_ref().map(|clip| InstrumentSample {
                id: 0,
                name: clip.name.clone(),
                sample_rate: clip.sample_rate,
                samples: Arc::clone(&clip.samples),
            });
            let preview_name = self
                .sample_preview_path
                .as_ref()
                .and_then(|path| path.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Audio sample".to_string());

            egui::Panel::bottom("sample_preview_panel")
                .frame(
                    egui::Frame::new()
                        .fill(egui::Color32::from_rgb(24, 28, 34))
                        .stroke(egui::Stroke::new(
                            1.0,
                            egui::Color32::from_rgb(45, 58, 68),
                        ))
                        .inner_margin(egui::Margin::symmetric(10, 6)),
                )
                .exact_size(132.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("SAMPLE PREVIEW")
                                .small()
                                .strong()
                                .color(egui::Color32::from_rgb(125, 160, 180)),
                        );
                        ui.label(
                            egui::RichText::new(preview_name)
                                .small()
                                .color(egui::Color32::from_rgb(215, 225, 235)),
                        );
                        if self.sample_preview_load_rx.is_some() {
                            ui.spinner();
                        }
                        if self.telemetry.sample_preview_playing {
                            if ui.button("■ Stop").clicked() {
                                self.stop_sample_preview();
                            }
                        } else if ui
                            .add_enabled(
                                self.sample_preview_clip.is_some(),
                                egui::Button::new("▶ Preview"),
                            )
                            .clicked()
                        {
                            self.play_sample_preview();
                        }
                        if ui.small_button("×").on_hover_text("Close sample preview").clicked() {
                            self.stop_sample_preview();
                            self.sample_preview_path = None;
                            self.sample_preview_clip = None;
                            self.sample_preview_load_rx = None;
                            self.sample_preview_error = None;
                        }
                    });
                    if let Some(error) = &self.sample_preview_error {
                        ui.colored_label(egui::Color32::LIGHT_RED, error);
                    }
                    sampler_wave_screen(
                        ui,
                        preview_sample.as_ref(),
                        egui::Color32::from_rgb(0, 215, 230),
                        72.0,
                    );
                });
        }

        // --- CENTRAL PANEL ---
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .stroke(egui::Stroke::NONE)
                    .fill(egui::Color32::from_rgb(18, 20, 24))
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("main_workspace_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                ui.add_space(2.0);

            // Drag-and-drop visual hover feedback
            let is_hovering_file = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
            if is_hovering_file {
                ui.group(|ui| {
                    ui.colored_label(
                        egui::Color32::from_rgb(0, 220, 180),
                        "Drop a WAV or MP3 file here to load into timeline!",
                    );
                });
                ui.add_space(3.0);
            }

            // 1. MASTER TRANSPORT BAR (single row, compact)
            let transport_bg = egui::Color32::from_rgb(22, 24, 28);
            let transport_border = egui::Color32::from_rgb(45, 48, 55);
            let accent_cyan = egui::Color32::from_rgb(0, 215, 230);
            let accent_amber = egui::Color32::from_rgb(255, 185, 45);
            let accent_green = egui::Color32::from_rgb(35, 180, 85);
            let accent_orange = egui::Color32::from_rgb(235, 140, 20);
            let accent_blue = egui::Color32::from_rgb(35, 130, 220);
            let text_primary = egui::Color32::from_rgb(220, 230, 240);
            let text_secondary = egui::Color32::from_rgb(140, 160, 180);
            let text_muted = egui::Color32::from_rgb(90, 100, 115);
            let bg_panel = egui::Color32::from_rgb(26, 28, 32);
            let bg_hover = egui::Color32::from_rgb(38, 42, 50);
            let bg_active = egui::Color32::from_rgb(45, 52, 60);

            egui::Frame::new().stroke(egui::Stroke::NONE)
                .fill(transport_bg)
                .stroke(egui::Stroke::new(1.0, transport_border))
                .corner_radius(egui::CornerRadius::same(6))
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_max_height(32.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 32.0),
                        egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                        |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                        ui.style_mut().spacing.button_padding = egui::vec2(6.0, 4.0);

                        // --- Transport Controls ---
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
                            // Play / Pause
                            let play_tooltip = if self.playing { "Pause (Space)" } else { "Play (Space)" };
                            let play_color = if self.playing { accent_amber } else { accent_green };
                            let play_handle = if self.playing {
                                self.icons.get(crate::ui::icons::IconName::Pause)
                            } else {
                                self.icons.get(crate::ui::icons::IconName::Play)
                            };
                            let play_response = ui.add_sized(
                                [40.0, 32.0],
                                egui::Button::image(egui::Image::new(play_handle).fit_to_exact_size(egui::vec2(20.0, 20.0)))
                                    .fill(play_color)
                                    .corner_radius(egui::CornerRadius::same(4)),
                            );
                            if play_response.on_hover_text(play_tooltip).clicked() {
                                if self.playing {
                                    self.send_command(AudioCommand::Pause);
                                } else {
                                    if (self.active_view == ActiveView::PianoRoll || self.active_view == ActiveView::Pattern)
                                        && (self.editing_pattern_id.is_some() || self.selected_pattern_id.is_some())
                                    {
                                        if self.playback_source != PlaybackSource::Pattern {
                                            self.playback_source = PlaybackSource::Pattern;
                                            self.send_command(AudioCommand::SetPlaybackSource(self.playback_source));
                                            self.sync_pattern_arrangement_with_engine();
                                        }
                                    }
                                    self.send_command(AudioCommand::Play);
                                }
                            }

                            // Stop
                            let stop_handle = self.icons.get(crate::ui::icons::IconName::Stop);
                            if ui
                                .add_sized(
                                    [40.0, 32.0],
                                    egui::Button::image(
                                        egui::Image::new(stop_handle)
                                            .fit_to_exact_size(egui::vec2(16.0, 16.0))
                                            .tint(text_primary),
                                    )
                                    .fill(bg_panel)
                                    .corner_radius(egui::CornerRadius::same(4))
                                    .stroke(egui::Stroke::new(1.0, transport_border)),
                                )
                                .on_hover_text("Stop")
                                .clicked()
                            {
                                self.send_command(AudioCommand::Stop);
                            }

                            // Loop
                            let loop_active = self.looping;
                            if ui
                                .add_sized(
                                    [44.0, 32.0],
                                    egui::Button::new(
                                        egui::RichText::new("Loop").size(12.0).color(if loop_active { egui::Color32::from_rgb(18, 20, 24) } else { text_primary }),
                                    )
                                    .fill(if loop_active { accent_blue } else { bg_panel })
                                    .corner_radius(egui::CornerRadius::same(4))
                                    .stroke(egui::Stroke::new(1.0, if loop_active { accent_blue } else { transport_border })),
                                )
                                .on_hover_text("Loop")
                                .clicked()
                            {
                                self.looping = !self.looping;
                                self.send_command(AudioCommand::SetLooping(self.looping));
                                self.mark_project_modified();
                            }
                        });

                        ui.separator();

                        // --- Playback Source (PAT/SONG) ---
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
                            let pat_active = self.playback_source == PlaybackSource::Pattern;
                            let song_active = self.playback_source == PlaybackSource::Playlist;
                            if ui
                                .add_sized(
                                    [50.0, 32.0],
                                    egui::Button::new(
                                        egui::RichText::new("PAT").strong().size(12.0).color(if pat_active { egui::Color32::from_rgb(18, 20, 24) } else { text_primary }),
                                    )
                                    .fill(if pat_active { accent_orange } else { bg_panel })
                                    .corner_radius(egui::CornerRadius::same(4))
                                    .stroke(egui::Stroke::new(1.0, if pat_active { accent_orange } else { transport_border })),
                                )
                                .on_hover_text("Pattern mode: Play active pattern")
                                .clicked()
                            {
                                self.playback_source = PlaybackSource::Pattern;
                                self.send_command(AudioCommand::SetPlaybackSource(self.playback_source));
                                self.sync_pattern_arrangement_with_engine();
                                self.mark_project_modified();
                            }
                            if ui
                                .add_sized(
                                    [56.0, 32.0],
                                    egui::Button::new(
                                        egui::RichText::new("SONG").strong().size(12.0).color(if song_active { egui::Color32::from_rgb(18, 20, 24) } else { text_primary }),
                                    )
                                    .fill(if song_active { accent_cyan } else { bg_panel })
                                    .corner_radius(egui::CornerRadius::same(4))
                                    .stroke(egui::Stroke::new(1.0, if song_active { accent_cyan } else { transport_border })),
                                )
                                    .on_hover_text("Song mode: Play Playlist arrangement")
                                    .clicked()
                                {
                                self.playback_source = PlaybackSource::Playlist;
                                self.send_command(AudioCommand::SetPlaybackSource(self.playback_source));
                                self.sync_arrangement_with_engine();
                                self.mark_project_modified();
                            }
                        });

                        ui.separator();

                        // --- Time Display (single switchable readout: B:S:T / M:S:CS) ---
                        let m_time = self.clock.frame_to_musical_time(self.telemetry.playhead_frame);
                        let time_text = match self.time_display_format {
                            crate::audio::clock::TimeDisplayFormat::Bst => m_time.format_b_s_t(),
                            crate::audio::clock::TimeDisplayFormat::MsCs => m_time.format_m_s_cs(),
                        };

                        let timer_response = egui::Frame::new().stroke(egui::Stroke::NONE)
                            .fill(bg_panel)
                            .stroke(egui::Stroke::new(1.0, transport_border))
                            .corner_radius(egui::CornerRadius::same(4))
                            .inner_margin(egui::Margin::symmetric(10, 4))
                            .show(ui, |ui| {
                                ui.set_height(24.0);
                                ui.label(
                                    egui::RichText::new(time_text)
                                        .font(egui::FontId::monospace(16.0))
                                        .color(accent_cyan),
                                );
                            })
                            .response;
                        let timer_response = ui.interact(
                            timer_response.rect,
                            ui.id().with("transport_timer_ctx"),
                            egui::Sense::click(),
                        );
                        timer_response
                            .on_hover_text("Right-click to switch between B:S:T and M:S:CS")
                            .context_menu(|ui| {
                                if ui
                                    .selectable_label(
                                        self.time_display_format == crate::audio::clock::TimeDisplayFormat::Bst,
                                        "B:S:T (Bars:Steps:Ticks)",
                                    )
                                    .clicked()
                                {
                                    self.time_display_format = crate::audio::clock::TimeDisplayFormat::Bst;
                                    self.settings.time_display_format = self.time_display_format;
                                    self.persist_settings();
                                    ui.close();
                                }
                                if ui
                                    .selectable_label(
                                        self.time_display_format == crate::audio::clock::TimeDisplayFormat::MsCs,
                                        "M:S:CS (Minutes:Seconds:Centiseconds)",
                                    )
                                    .clicked()
                                {
                                    self.time_display_format = crate::audio::clock::TimeDisplayFormat::MsCs;
                                    self.settings.time_display_format = self.time_display_format;
                                    self.persist_settings();
                                    ui.close();
                                }
                            });

                        ui.separator();

                        // --- Tempo / BPM, Key mapping & Metronome ---
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
                            let bpm_drag = egui::DragValue::new(&mut self.bpm)
                                .speed(0.5)
                                .range(30.0..=300.0)
                                .suffix(" BPM")
                                .custom_formatter(|v, _| format!("{:.0}", v));
                            let bpm_response = ui.add_sized([76.0, 32.0], bpm_drag);
                            if bpm_response.changed() {
                                self.clock.bpm = self.bpm;
                                self.send_command(AudioCommand::SetBpm(self.bpm));
                                self.persist_settings();
                            }

                            // Tap Tempo
                            if ui
                                .add_sized(
                                    [44.0, 32.0],
                                    egui::Button::new(
                                        egui::RichText::new("TAP").strong().size(11.0).color(text_primary),
                                    )
                                    .fill(bg_panel)
                                    .corner_radius(egui::CornerRadius::same(4))
                                    .stroke(egui::Stroke::new(1.0, transport_border)),
                                )
                                .on_hover_text("Tap Tempo")
                                .clicked()
                            {
                                self.handle_tap_tempo();
                            }

                            ui.separator();

                            // --- Time Signature ---
                            ui.label(
                                egui::RichText::new(format!("{}/{}", self.time_sig_num, self.time_sig_den))
                                    .font(egui::FontId::monospace(14.0))
                                    .color(text_secondary),
                            );

                            ui.separator();

                            // --- Key mapping toggle ---
                            let km_active = self.key_mapping_enabled;
                            let km_handle = if km_active {
                                self.icons.get(crate::ui::icons::IconName::KeyMappingEnabled)
                            } else {
                                self.icons.get(crate::ui::icons::IconName::KeyMappingDisabled)
                            };
                            if ui
                                .add_sized(
                                    [38.0, 32.0],
                                    egui::Button::image(
                                        egui::Image::new(km_handle)
                                            .fit_to_exact_size(egui::vec2(16.0, 16.0))
                                            .tint(if km_active { egui::Color32::from_rgb(18, 20, 24) } else { text_primary }),
                                    )
                                    .fill(if km_active { accent_cyan } else { bg_panel })
                                    .corner_radius(egui::CornerRadius::same(4))
                                    .stroke(egui::Stroke::new(1.0, if km_active { accent_cyan } else { transport_border })),
                                )
                                .on_hover_text("Key mapping: Toggle PC keyboard MIDI input")
                                .clicked()
                            {
                                self.key_mapping_enabled = !self.key_mapping_enabled;
                                if !self.key_mapping_enabled {
                                    self.held_virtual_keys.clear();
                                    self.send_command(AudioCommand::AllLiveNotesOff);
                                }
                            }

                            // --- MIDI Record toggle ---
                            let rec_active = self.midi_record_enabled;
                            let rec_counting_in = rec_active && self.record_countdown_remaining > 0.0;
                            let rec_fill = if rec_counting_in {
                                accent_amber
                            } else if rec_active {
                                egui::Color32::from_rgb(215, 55, 55)
                            } else {
                                bg_panel
                            };
                            let rec_border = if rec_counting_in {
                                accent_amber
                            } else if rec_active {
                                egui::Color32::from_rgb(235, 75, 75)
                            } else {
                                transport_border
                            };
                            let rec_handle = if rec_active {
                                self.icons.get(crate::ui::icons::IconName::MidiRecordEnabled)
                            } else {
                                self.icons.get(crate::ui::icons::IconName::MidiRecordDisabled)
                            };
                            let rec_tooltip = if rec_counting_in {
                                format!("MIDI Recording (count-in: {:.0}) — Click to stop", self.record_countdown_remaining.ceil())
                            } else if rec_active {
                                "MIDI Recording active — Click to stop (right-click for countdown)"
                                    .to_string()
                            } else {
                                "MIDI Record — Click to record (right-click for countdown)"
                                    .to_string()
                            };
                            let rec_response = ui
                                .add_sized(
                                    [38.0, 32.0],
                                    egui::Button::image(
                                        egui::Image::new(rec_handle)
                                            .fit_to_exact_size(egui::vec2(16.0, 16.0))
                                            .tint(if rec_active {
                                                egui::Color32::from_rgb(18, 20, 24)
                                            } else {
                                                egui::Color32::from_rgb(220, 75, 75)
                                            }),
                                    )
                                    .fill(rec_fill)
                                    .corner_radius(egui::CornerRadius::same(4))
                                    .stroke(egui::Stroke::new(1.0, rec_border)),
                                )
                                .on_hover_text(rec_tooltip);
                            if rec_response.clicked() {
                                self.midi_record_enabled = !self.midi_record_enabled;
                                if self.midi_record_enabled {
                                    self.record_countdown_remaining = self.record_countdown_beats as f64;
                                    self.active_recorded_notes.clear();
                                    if !self.playing {
                                        self.send_command(AudioCommand::Play);
                                    }
                                } else {
                                    self.record_countdown_remaining = 0.0;
                                    self.active_recorded_notes.clear();
                                    self.held_virtual_keys.clear();
                                    self.send_command(AudioCommand::AllLiveNotesOff);
                                }
                            }
                            rec_response.context_menu(|ui| {
                                ui.label(egui::RichText::new("Record Countdown").strong());
                                ui.separator();
                                for (beats, label) in [
                                    (0u32, "Off / No Countdown"),
                                    (3u32, "3 counts"),
                                    (5u32, "5 counts"),
                                ] {
                                    if ui
                                        .selectable_label(self.record_countdown_beats == beats, label)
                                        .clicked()
                                    {
                                        self.record_countdown_beats = beats;
                                        self.settings.record_countdown_beats = beats;
                                        self.persist_settings();
                                        ui.close();
                                    }
                                }
                                ui.separator();
                                ui.horizontal(|ui| {
                                    ui.label("Custom:");
                                    let mut custom = self.record_countdown_beats.max(1);
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut custom)
                                                .range(1..=32)
                                                .suffix(" counts"),
                                        )
                                        .changed()
                                    {
                                        self.record_countdown_beats = custom;
                                        self.settings.record_countdown_beats = custom;
                                        self.persist_settings();
                                    }
                                });
                            });

                            // --- Metronome ---
                            let metronome_active = self.metronome_enabled;
                            let metronome_flash = self.playing && self.telemetry.is_downbeat;
                            let metronome_color = if metronome_active {
                                if metronome_flash {
                                    egui::Color32::from_rgb(0, 240, 200)
                                } else if self.playing && self.telemetry.sixteenth == 1 {
                                    accent_amber
                                } else {
                                    accent_cyan
                                }
                            } else {
                                text_muted
                            };
                            let metronome_handle = self.icons.get(crate::ui::icons::IconName::Metronome);
                            if ui
                                .add_sized(
                                    [38.0, 32.0],
                                    egui::Button::image(
                                        egui::Image::new(metronome_handle)
                                            .fit_to_exact_size(egui::vec2(16.0, 16.0))
                                            .tint(if metronome_active { egui::Color32::from_rgb(18, 20, 24) } else { text_primary }),
                                    )
                                    .fill(if metronome_active { metronome_color } else { bg_panel })
                                    .corner_radius(egui::CornerRadius::same(4))
                                    .stroke(egui::Stroke::new(1.0, if metronome_active { metronome_color } else { transport_border })),
                                )
                                .on_hover_text("Metronome")
                                .clicked()
                            {
                                self.metronome_enabled = !self.metronome_enabled;
                                self.send_command(AudioCommand::SetMetronome(self.metronome_enabled));
                                self.mark_project_modified();
                            }
                        });

                        ui.separator();

                        // --- Master Volume & Mute ---
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
                            ui.label(egui::RichText::new("MASTER").size(11.0).color(text_muted));
                            let master_db = if self.volume > 1e-4 {
                                20.0 * self.volume.log10()
                            } else {
                                -60.0
                            };
                            let volume_response = ui.add_sized(
                                [100.0, 32.0],
                                egui::Slider::new(&mut self.volume, 0.0..=1.0)
                                    .show_value(false)
                                    .text_color(text_primary),
                            );
                            if volume_response.changed() {
                                self.send_command(AudioCommand::SetVolume(self.volume));
                                self.persist_settings();
                            }
                            ui.label(
                                egui::RichText::new(format!("{master_db:.1} dB"))
                                    .font(egui::FontId::monospace(11.0))
                                    .color(text_secondary),
                            );

                            let mute_active = self.muted;
                            let volume_handle = self.icons.get(crate::ui::icons::IconName::Volume);
                            if ui
                                .add_sized(
                                    [38.0, 32.0],
                                    egui::Button::image(
                                        egui::Image::new(volume_handle)
                                            .fit_to_exact_size(egui::vec2(16.0, 16.0))
                                            .tint(if mute_active { egui::Color32::from_rgb(18, 20, 24) } else { text_primary }),
                                    )
                                    .fill(if mute_active { egui::Color32::from_rgb(200, 70, 70) } else { bg_panel })
                                    .corner_radius(egui::CornerRadius::same(4))
                                    .stroke(egui::Stroke::new(1.0, if mute_active { egui::Color32::from_rgb(200, 70, 70) } else { transport_border })),
                                )
                                .on_hover_text("Mute/Unmute")
                                .clicked()
                            {
                                self.muted = !self.muted;
                                self.send_command(AudioCommand::Mute(self.muted));
                                self.mark_project_modified();
                            }
                        });
                    });
                });

            ui.add_space(6.0);

            // 2. VIEW SELECTOR TABS (styled)
            let tab_bg = egui::Color32::from_rgb(26, 28, 32);
            let tab_active_bg = egui::Color32::from_rgb(38, 42, 50);
            let tab_border = egui::Color32::from_rgb(45, 48, 55);
            let accent_cyan = egui::Color32::from_rgb(0, 215, 230);
            let text_muted = egui::Color32::from_rgb(90, 100, 115);

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);

                // Playlist
                let playlist_handle = self.icons.get(crate::ui::icons::IconName::Playlist);
                let playlist_response = ui.add_sized(
                    [118.0, 32.0],
                    egui::Button::image(egui::Image::new(playlist_handle).fit_to_exact_size(egui::vec2(16.0, 16.0)))
                        .fill(if self.active_view == ActiveView::Arrangement { tab_active_bg } else { tab_bg })
                        .corner_radius(egui::CornerRadius::same(4))
                        .stroke(egui::Stroke::new(1.0, if self.active_view == ActiveView::Arrangement { accent_cyan } else { tab_border })),
                );
                if playlist_response.clicked() {
                    self.active_view = ActiveView::Arrangement;
                    self.playback_source = PlaybackSource::Playlist;
                    self.send_command(AudioCommand::SetPlaybackSource(self.playback_source));
                }

                // Pattern
                let pattern_available = self
                    .selected_pattern_id
                    .and_then(|id| self.patterns.iter().find(|pattern| pattern.id == id))
                    .is_some();
                if pattern_available {
                    let pattern_handle = self.icons.get(crate::ui::icons::IconName::Pattern);
                    let pattern_response = ui.add_sized(
                        [130.0, 32.0],
                        egui::Button::image(egui::Image::new(pattern_handle).fit_to_exact_size(egui::vec2(16.0, 16.0)))
                            .fill(if self.active_view == ActiveView::Pattern { tab_active_bg } else { tab_bg })
                            .corner_radius(egui::CornerRadius::same(4))
                            .stroke(egui::Stroke::new(1.0, if self.active_view == ActiveView::Pattern { accent_cyan } else { tab_border })),
                    );
                    if pattern_response.clicked() {
                        if let Some(pattern_id) = self.selected_pattern_id {
                            self.open_pattern_view(pattern_id);
                        }
                    }
                }

                // Piano Roll
                let piano_handle = self.icons.get(crate::ui::icons::IconName::PianoRoll);
                let piano_response = ui.add_sized(
                    [130.0, 32.0],
                    egui::Button::image(egui::Image::new(piano_handle).fit_to_exact_size(egui::vec2(16.0, 16.0)))
                        .fill(if self.active_view == ActiveView::PianoRoll { tab_active_bg } else { tab_bg })
                        .corner_radius(egui::CornerRadius::same(4))
                        .stroke(egui::Stroke::new(1.0, if self.active_view == ActiveView::PianoRoll { accent_cyan } else { tab_border })),
                );
                if piano_response.clicked() {
                    self.active_view = ActiveView::PianoRoll;
                    if self.editing_pattern_id.is_some() || self.selected_pattern_id.is_some() {
                        self.playback_source = PlaybackSource::Pattern;
                        self.send_command(AudioCommand::SetPlaybackSource(self.playback_source));
                        self.sync_pattern_arrangement_with_engine();
                    }
                }

                // Mixer
                let mixer_handle = self.icons.get(crate::ui::icons::IconName::Mixer);
                let mixer_response = ui.add_sized(
                    [130.0, 32.0],
                    egui::Button::image(egui::Image::new(mixer_handle).fit_to_exact_size(egui::vec2(16.0, 16.0)))
                        .fill(if self.active_view == ActiveView::Mixer { tab_active_bg } else { tab_bg })
                        .corner_radius(egui::CornerRadius::same(4))
                        .stroke(egui::Stroke::new(1.0, if self.active_view == ActiveView::Mixer { accent_cyan } else { tab_border })),
                );
                if mixer_response.clicked() {
                    self.active_view = ActiveView::Mixer;
                }

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(
                        "MIDI clips play through OxyGen Synth on their routed mixer track.",
                    )
                    .size(11.0)
                    .color(text_muted),
                );
            });

            ui.add_space(3.0);

            // 2.5 ARRANGEMENT SECTION (Phase 8: Multi-Lane Horizontal Timeline)
            if self.active_view == ActiveView::Arrangement {
                let section_bg = egui::Color32::from_rgb(22, 24, 28);
                let section_border = egui::Color32::from_rgb(45, 48, 55);
                let accent_cyan = egui::Color32::from_rgb(0, 215, 230);
                let accent_amber = egui::Color32::from_rgb(255, 185, 45);
                let text_primary = egui::Color32::from_rgb(220, 230, 240);
                let text_secondary = egui::Color32::from_rgb(140, 160, 180);
                let text_muted = egui::Color32::from_rgb(90, 100, 115);
                let bg_panel = egui::Color32::from_rgb(26, 28, 32);
                let bg_hover = egui::Color32::from_rgb(38, 42, 50);

                egui::Frame::new().stroke(egui::Stroke::NONE)
                    .fill(section_bg)
                    .stroke(egui::Stroke::new(1.0, section_border))
                    .corner_radius(egui::CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                            ui.heading(
                                egui::RichText::new("Playlist")
                                    .size(18.0)
                                    .color(text_primary),
                            )
                            .on_hover_text(
                                "Ctrl/Cmd+A select all clips · Del/Backspace delete · Esc clear selection",
                            );
                            ui.separator();

                            // Snap Grid Dropdown
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
                                ui.label(
                                    egui::RichText::new("Snap:").color(text_muted),
                                );
                                egui::ComboBox::from_id_salt("arrangement_snap_combo")
                                    .selected_text(
                                        egui::RichText::new(self.arrangement_state.snap_grid.label())
                                            .color(text_primary),
                                    )
                                    .width(105.0)
                                    .show_ui(ui, |ui| {
                                        ui.style_mut().visuals.selection.bg_fill = bg_hover;
                                        ui.style_mut().visuals.selection.stroke = egui::Stroke::new(1.0, accent_cyan);
                                        for snap in SnapGrid::ALL {
                                            ui.selectable_value(
                                                &mut self.arrangement_state.snap_grid,
                                                snap,
                                                egui::RichText::new(snap.label()).color(text_primary),
                                            );
                                        }
                                    });
                            });

                            // Zoom Controls
                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
                                ui.label(
                                    egui::RichText::new("Zoom:").color(text_muted),
                                );
                                let icon_btn = |ui: &mut egui::Ui, label: &str| -> egui::Response {
                                    ui.add_sized(
                                        [30.0, 28.0],
                                        egui::Button::new(
                                            egui::RichText::new(label).size(14.0).color(text_primary),
                                        )
                                        .fill(bg_panel)
                                        .corner_radius(egui::CornerRadius::same(4))
                                        .stroke(egui::Stroke::new(1.0, section_border)),
                                    )
                                };
                                let zoom_out_handle = self.icons.get(crate::ui::icons::IconName::ZoomOut);
                                if ui
                                    .add_sized(
                                        [30.0, 28.0],
                                        egui::Button::image(
                                            egui::Image::new(zoom_out_handle)
                                                .fit_to_exact_size(egui::vec2(16.0, 16.0))
                                                .tint(text_primary),
                                        )
                                        .fill(bg_panel)
                                        .corner_radius(egui::CornerRadius::same(4))
                                        .stroke(egui::Stroke::new(1.0, section_border)),
                                    )
                                    .on_hover_text("Zoom out")
                                    .clicked()
                                {
                                    self.arrangement_state.beat_width =
                                        (self.arrangement_state.beat_width - 4.0).max(12.0);
                                }
                                let zoom_in_handle = self.icons.get(crate::ui::icons::IconName::ZoomIn);
                                if ui
                                    .add_sized(
                                        [30.0, 28.0],
                                        egui::Button::image(
                                            egui::Image::new(zoom_in_handle)
                                                .fit_to_exact_size(egui::vec2(16.0, 16.0))
                                                .tint(text_primary),
                                        )
                                        .fill(bg_panel)
                                        .corner_radius(egui::CornerRadius::same(4))
                                        .stroke(egui::Stroke::new(1.0, section_border)),
                                    )
                                    .on_hover_text("Zoom in")
                                    .clicked()
                                {
                                    self.arrangement_state.beat_width =
                                        (self.arrangement_state.beat_width + 4.0).min(80.0);
                                }
                                if icon_btn(ui, "⟳").on_hover_text("Reset zoom").clicked() {
                                    self.arrangement_state.beat_width = 26.0;
                                }
                            });

                            // Total Bars Selection
                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
                                ui.label(
                                    egui::RichText::new("Bars:").color(text_muted),
                                );
                                for &bars in &[8, 16, 32] {
                                    let active = self.arrangement.total_bars == bars;
                                    if ui
                                        .add_sized(
                                            [38.0, 28.0],
                                            egui::Button::new(
                                                egui::RichText::new(format!("{bars}b"))
                                                    .strong()
                                                    .size(11.0)
                                                    .color(if active { egui::Color32::from_rgb(18, 20, 24) } else { text_primary }),
                                            )
                                            .fill(if active { accent_cyan } else { bg_panel })
                                            .corner_radius(egui::CornerRadius::same(4))
                                            .stroke(egui::Stroke::new(1.0, if active { accent_cyan } else { section_border })),
                                        )
                                        .clicked()
                                    {
                                        self.arrangement.total_bars = bars;
                                        self.sync_arrangement_with_engine();
                                    }
                                }
                            });

                            // Loop Region Toggle
                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
                                let mut loop_en = self.arrangement.loop_enabled;
                                let checkbox_response = ui.checkbox(
                                    &mut loop_en,
                                    egui::RichText::new("Loop:").color(text_muted),
                                );
                                if checkbox_response.changed() {
                                    self.arrangement.loop_enabled = loop_en;
                                    self.sync_arrangement_with_engine();
                                }
                                if loop_en {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "Bars {}-{}",
                                            self.arrangement.loop_start_bar,
                                            self.arrangement.loop_end_bar.saturating_sub(1)
                                        ))
                                        .size(11.0)
                                        .color(text_secondary),
                                    );
                                }
                            });
                        });

                        ui.add_space(4.0);

                        // Action Buttons (responsive wrapping so no button is ever clipped)
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                            ui.style_mut().spacing.button_padding = egui::vec2(10.0, 5.0);
                            let action_btn = |ui: &mut egui::Ui, label: &str, color: egui::Color32| -> egui::Response {
                                ui.add(
                                    egui::Button::new(
                                        egui::RichText::new(label).size(11.5).strong().color(egui::Color32::from_rgb(18, 20, 24)),
                                    )
                                    .fill(color)
                                    .corner_radius(egui::CornerRadius::same(4))
                                    .min_size(egui::vec2(0.0, 28.0)),
                                )
                            };
                            let secondary_btn = |ui: &mut egui::Ui, label: &str| -> egui::Response {
                                ui.add(
                                    egui::Button::new(
                                        egui::RichText::new(label).size(11.5).color(text_primary),
                                    )
                                    .fill(bg_panel)
                                    .corner_radius(egui::CornerRadius::same(4))
                                    .stroke(egui::Stroke::new(1.0, section_border))
                                    .min_size(egui::vec2(0.0, 28.0)),
                                )
                            };

                            let add_lane_enabled = self.arrangement.lane_count
                                < crate::audio::arrangement::MAX_ARRANGEMENT_LANES;
                            let add_lane_handle = self.icons.get(crate::ui::icons::IconName::AddPlaylistLane);
                            let add_lane = ui.add_enabled_ui(add_lane_enabled, |ui| {
                                ui.add(
                                    egui::Button::image_and_text(
                                        egui::Image::new(add_lane_handle)
                                            .fit_to_exact_size(egui::vec2(15.0, 15.0))
                                            .tint(egui::Color32::from_rgb(18, 20, 24)),
                                        egui::RichText::new("Add Lane").size(11.5).strong().color(egui::Color32::from_rgb(18, 20, 24)),
                                    )
                                    .fill(accent_cyan)
                                    .corner_radius(egui::CornerRadius::same(4))
                                    .min_size(egui::vec2(0.0, 28.0)),
                                )
                            });
                            if add_lane.inner.clicked() {
                                match self.arrangement.add_lane() {
                                    Ok(lane_idx) => {
                                        self.mark_project_modified();
                                        self.arrangement_status_message =
                                            Some(format!("Added Playlist lane {}.", lane_idx + 1));
                                    }
                                    Err(error) => {
                                        self.arrangement_status_message = Some(error);
                                    }
                                }
                            }

                            let add_clip_handle = self.icons.get(crate::ui::icons::IconName::AddPatternClip);
                            if ui
                                .add(
                                    egui::Button::image_and_text(
                                        egui::Image::new(add_clip_handle)
                                            .fit_to_exact_size(egui::vec2(15.0, 15.0))
                                            .tint(egui::Color32::from_rgb(18, 20, 24)),
                                        egui::RichText::new("Add Pattern Clip").size(11.5).strong().color(egui::Color32::from_rgb(18, 20, 24)),
                                    )
                                    .fill(accent_cyan)
                                    .corner_radius(egui::CornerRadius::same(4))
                                    .min_size(egui::vec2(0.0, 28.0)),
                                )
                                .clicked()
                            {
                                self.create_pattern_clip_in_playlist();
                            }

                            if let Some(clip_id) = self.arrangement_state.selected_clip_id {
                                let selected_count =
                                    self.arrangement_state.selected_clip_ids.len();
                                let delete_label = if selected_count > 1 {
                                    format!("Delete Clips ({selected_count}) [Del]")
                                } else {
                                    "Delete Clip [Del]".to_string()
                                };
                                let duplicate_label = if selected_count > 1 {
                                    format!("⎘ Duplicate Clips ({selected_count})")
                                } else {
                                    "⎘ Duplicate Clip".to_string()
                                };
                                let selected_clip = self
                                    .arrangement
                                    .find_clip(clip_id)
                                    .map(|clip| {
                                        (
                                            clip.id,
                                            clip.kind,
                                            clip.midi_clip.clone(),
                                            clip.pattern_id,
                                        )
                                    });
                                if let Some((id, kind, midi_clip, pattern_id)) = selected_clip {
                                    if kind == ArrangementClipKind::Midi {
                                        if secondary_btn(ui, "✏ Edit in Piano Roll").clicked() {
                                            if let Some(midi) = midi_clip {
                                                self.active_midi_clip = midi;
                                                self.editing_arrangement_clip_id = Some(id);
                                                self.editing_pattern_id = None;
                                                self.active_view = ActiveView::PianoRoll;
                                            }
                                        }
                                    } else if kind == ArrangementClipKind::PatternClip
                                        && secondary_btn(ui, "✏ Edit Source Pattern").clicked()
                                    {
                                        if let Some(pattern_id) = pattern_id {
                                            self.open_pattern_view(pattern_id);
                                        }
                                    }
                                }
                                if secondary_btn(ui, &duplicate_label).clicked() {
                                    let selected = self
                                        .arrangement
                                        .clips
                                        .iter()
                                        .filter(|clip| {
                                            self.arrangement_state
                                                .selected_clip_ids
                                                .contains(&clip.id)
                                        })
                                        .cloned()
                                        .collect::<Vec<_>>();
                                    if selected.len() == 1 {
                                        if let Some(new_id) = self
                                            .arrangement
                                            .duplicate_clip(selected[0].id)
                                        {
                                            self.arrangement_state.select_clip(new_id);
                                            self.sync_arrangement_with_engine();
                                            self.arrangement_status_message =
                                                Some("Clip duplicated.".to_string());
                                        }
                                    } else if selected.len() > 1 {
                                        let first_start = selected
                                            .iter()
                                            .map(|clip| clip.start_beat)
                                            .fold(f64::INFINITY, f64::min);
                                        let next_start = selected
                                            .iter()
                                            .map(|clip| clip.end_beat())
                                            .fold(0.0, f64::max);
                                        let mut duplicate_ids = Vec::new();
                                        for mut clip in selected {
                                            clip.id = 0;
                                            clip.start_beat =
                                                next_start + (clip.start_beat - first_start);
                                            duplicate_ids.push(
                                                self.arrangement.add_clip(clip),
                                            );
                                        }
                                        self.arrangement_state
                                            .set_selected_clips(duplicate_ids.iter().copied());
                                        self.arrangement_state.selected_clip_id =
                                            duplicate_ids.first().copied();
                                        self.sync_arrangement_with_engine();
                                        self.arrangement_status_message =
                                            Some("Selected clips duplicated.".to_string());
                                    }
                                }
                                if secondary_btn(ui, &delete_label).clicked() {
                                    let selected_ids = self
                                        .arrangement
                                        .clips
                                        .iter()
                                        .filter(|clip| {
                                            self.arrangement_state
                                                .selected_clip_ids
                                                .contains(&clip.id)
                                        })
                                        .map(|clip| clip.id)
                                        .collect::<Vec<_>>();
                                    for selected_id in selected_ids {
                                        self.arrangement.remove_clip(selected_id);
                                    }
                                    self.arrangement_state.clear_selection();
                                    self.sync_arrangement_with_engine();
                                    self.arrangement_status_message =
                                        Some("Selected clips deleted.".to_string());
                                }
                            }
                        });
                    });
                    ui.add_space(2.0);

                    if let Some((clip_id, mixer_track_idx)) = self
                        .arrangement_state
                        .selected_clip_id
                        .and_then(|clip_id| {
                            self.arrangement
                                .find_clip(clip_id)
                                .filter(|clip| clip.kind == ArrangementClipKind::Audio)
                                .map(|clip| (clip_id, clip.mixer_track_idx))
                        })
                    {
                        egui::Frame::new().stroke(egui::Stroke::NONE)
                            .fill(bg_panel)
                            .stroke(egui::Stroke::new(1.0, section_border))
                            .corner_radius(egui::CornerRadius::same(4))
                            .inner_margin(egui::Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new("Selected audio mixer track:").color(text_muted),
                                    );
                                    let mut selected_track = mixer_track_idx;
                                    egui::ComboBox::from_id_salt(("playlist_audio_mixer", clip_id))
                                        .selected_text(
                                            egui::RichText::new(&self.tracks[selected_track].name).color(text_primary),
                                        )
                                        .show_ui(ui, |ui| {
                                            ui.style_mut().visuals.selection.bg_fill = bg_hover;
                                            ui.style_mut().visuals.selection.stroke = egui::Stroke::new(1.0, accent_cyan);
                                            for (track_idx, track) in self
                                                .tracks
                                                .iter()
                                                .take(self.mixer_track_count)
                                                .enumerate()
                                            {
                                                ui.selectable_value(
                                                    &mut selected_track,
                                                    track_idx,
                                                    egui::RichText::new(&track.name).color(text_primary),
                                                );
                                            }
                                        });
                                    if selected_track != mixer_track_idx {
                                        if let Some(clip) =
                                            self.arrangement.find_clip_mut(clip_id)
                                        {
                                            clip.mixer_track_idx = selected_track;
                                        }
                                        self.sync_arrangement_with_engine();
                                        self.mark_project_modified();
                                    }
                                });
                            });
                    }

                    if let Some(msg) = &self.arrangement_status_message {
                        ui.label(
                            egui::RichText::new(msg)
                                .size(11.0)
                                .color(text_secondary),
                        );
                    }

                    ui.add_space(2.0);

                    // Render Arrangement Scrollable Grid
                    let playlist_viewport_height = ui.available_height();
                    egui::ScrollArea::both()
                        .auto_shrink([false, false])
                        .max_height(playlist_viewport_height)
                        .show(ui, |ui| {
                            let frame = egui::Frame::new()
                                .fill(egui::Color32::TRANSPARENT)
                                .stroke(egui::Stroke::new(
                                    1.0,
                                    egui::Color32::TRANSPARENT,
                                ));
                            let (drop_zone, dropped_payload) =
                                ui.dnd_drop_zone::<SidebarDragPayload, _>(frame, |ui| {
                                    let widget_origin = ui.cursor().min;
                                    let out = ArrangementWidget::new(
                                        &mut self.arrangement,
                                        &mut self.arrangement_state,
                                        &self.clock,
                                        &self.tracks,
                                        &self.patterns,
                                        self.mixer_track_count,
                                        self.telemetry.playhead_frame,
                                    )
                                    .show(ui);
                                    (out, widget_origin, ui.ctx().pointer_interact_pos())
                                });
                            let (out, widget_origin, drop_position) = drop_zone.inner;

                            if let Some(SidebarDragPayload::AudioSample { path, name }) =
                                dropped_payload.as_deref()
                            {
                                let start_beat = drop_position
                                    .map(|pos| {
                                        let beat = (pos.x
                                            - widget_origin.x
                                            - ArrangementWidget::HEADER_WIDTH)
                                            / self.arrangement_state.beat_width;
                                        self.arrangement_state
                                            .snap_grid
                                            .snap(f64::from(beat.max(0.0)))
                                    })
                                    .unwrap_or(0.0);
                                let lane_idx = drop_position
                                    .map(|pos| {
                                        let lane = (pos.y
                                            - widget_origin.y
                                            - ArrangementWidget::RULER_HEIGHT)
                                            / self.arrangement_state.lane_height;
                                        lane.floor().max(0.0) as usize
                                    })
                                    .unwrap_or(0)
                                    .min(self.arrangement.lane_count.saturating_sub(1));

                                match AudioClip::from_audio_file(path) {
                                    Ok(clip) => {
                                        let length_beats =
                                            clip.duration_seconds() as f64 * self.bpm / 60.0;
                                        let clip_id = self.arrangement.add_clip(
                                            ArrangementClip::new_audio(
                                                0,
                                                name.clone(),
                                                lane_idx,
                                                start_beat,
                                                length_beats,
                                                Arc::new(clip),
                                                (240, 140, 40),
                                            ),
                                        );
                                        self.arrangement_state.select_clip(clip_id);
                                        self.sync_arrangement_with_engine();
                                        self.mark_project_modified();
                                        self.arrangement_status_message = Some(format!(
                                            "Created audio clip '{}' at {:.1} beats",
                                            name, start_beat
                                        ));
                                    }
                                    Err(error) => {
                                        self.arrangement_status_message = Some(format!(
                                            "Failed to load '{name}': {error}",
                                        ));
                                    }
                                }
                            } else if let Some(SidebarDragPayload::Pattern(pattern_id)) =
                                dropped_payload.as_deref()
                            {
                                let start_beat = drop_position
                                    .map(|pos| {
                                        let beat = (pos.x
                                            - widget_origin.x
                                            - ArrangementWidget::HEADER_WIDTH)
                                            / self.arrangement_state.beat_width;
                                        self.arrangement_state
                                            .snap_grid
                                            .snap(f64::from(beat.max(0.0)))
                                    })
                                    .unwrap_or(0.0);
                                let lane_idx = drop_position
                                    .map(|pos| {
                                        let lane = (pos.y
                                            - widget_origin.y
                                            - ArrangementWidget::RULER_HEIGHT)
                                            / self.arrangement_state.lane_height;
                                        lane.floor().max(0.0) as usize
                                    })
                                    .unwrap_or(0)
                                    .min(self.arrangement.lane_count.saturating_sub(1));

                                if let Some(pattern) = self
                                    .patterns
                                    .iter()
                                    .find(|pattern| pattern.id == *pattern_id)
                                    .cloned()
                                {
                                    match pattern.place_as_clip(
                                        &mut self.arrangement,
                                        start_beat,
                                        self.time_sig_num,
                                    ) {
                                        Ok(clip_id) => {
                                            if let Some(clip) =
                                                self.arrangement.find_clip_mut(clip_id)
                                            {
                                                clip.lane_idx = lane_idx;
                                            }
                                            self.arrangement_state.select_clip(clip_id);
                                            self.sync_arrangement_with_engine();
                                            self.arrangement_status_message = Some(format!(
                                                "Placed pattern clip '{}' at {:.1} beats.",
                                                pattern.name, start_beat
                                            ));
                                        }
                                        Err(error) => {
                                            self.arrangement_status_message = Some(error);
                                        }
                                    }
                                } else {
                                    self.arrangement_status_message =
                                        Some("The dragged source pattern is no longer available.".into());
                                }
                            } else if dropped_payload.is_some() {
                                self.arrangement_status_message =
                                    Some("Only audio files and reusable patterns can be placed as clips in the Playlist.".into());
                            }

                            if let Some(seek_frame) = out.seek_target_frame {
                                self.send_command(AudioCommand::Seek(seek_frame));
                                self.mark_project_modified();
                            }
                            if let Some(clip_id) = out.selected_clip_id {
                                if let Some(pattern_id) = self
                                    .arrangement
                                    .find_clip(clip_id)
                                    .and_then(|clip| clip.pattern_id)
                                {
                                    if self.selected_pattern_id != Some(pattern_id) {
                                        self.selected_pattern_id = Some(pattern_id);
                                        self.sync_pattern_arrangement_with_engine();
                                    }
                                }
                            }
                            if let Some(clip_id) = out.open_editor_clip_id {
                                let clip_info = self.arrangement.find_clip(clip_id).map(|c| {
                                    (
                                        c.kind,
                                        c.name.clone(),
                                        c.midi_clip.clone(),
                                        c.audio_clip.clone(),
                                        c.pattern_id,
                                    )
                                });
                                if let Some((kind, name, midi_opt, audio_opt, pattern_id)) = clip_info {
                                    match kind {
                                        ArrangementClipKind::Midi => {
                                            if let Some(midi) = midi_opt {
                                                self.active_midi_clip = midi;
                                                self.editing_arrangement_clip_id = Some(clip_id);
                                                self.editing_pattern_id = None;
                                                self.active_view = ActiveView::PianoRoll;
                                                self.arrangement_status_message = Some(format!(
                                                    "Opened '{name}' in Piano Roll."
                                                ));
                                            }
                                        }
                                        ArrangementClipKind::PatternClip => {
                                            if let Some(pattern_id) = pattern_id {
                                                self.select_pattern_part(
                                                    pattern_id,
                                                    out.open_editor_pattern_part_idx.unwrap_or(0),
                                                );
                                                self.active_view = ActiveView::Pattern;
                                                self.arrangement_status_message = Some(format!(
                                                    "Opened the source pattern for clip '{name}'."
                                                ));
                                            }
                                        }
                                        ArrangementClipKind::Audio => {
                                            if let Some(audio) = audio_opt {
                                                self.active_clip = Some((*audio).clone());
                                                self.audio_selection = None;
                                                self.audio_selection_anchor = None;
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
                            if let Some(pattern_clip_options) = out.pattern_clip_options {
                                self.playlist_pattern_clip_options = Some(pattern_clip_options);
                            }
                            if let Some(clip_id) = out.delete_clip_id {
                                self.arrangement.remove_clip(clip_id);
                                self.arrangement_state.deselect_clip(clip_id);
                                self.sync_arrangement_with_engine();
                                self.arrangement_status_message = Some("Clip deleted.".to_string());
                            }
                            if let Some(lane_idx) = out.bypassed_lane {
                                self.send_command(AudioCommand::BypassMidiSource(
                                    crate::audio::MidiBypassTarget::PlaylistLane(lane_idx),
                                ));
                            }
                            if out.modified {
                                self.sync_arrangement_with_engine();
                            }
                        });
                    ui.add_space(4.0);
                }

            if self.active_view == ActiveView::Pattern {
                let pattern_frame = egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(10));
                let (_, dropped_payload) =
                    ui.dnd_drop_zone::<SidebarDragPayload, _>(pattern_frame, |ui| {
                    if let Some(pattern) = self
                        .selected_pattern_id
                        .and_then(|id| self.patterns.iter().find(|pattern| pattern.id == id))
                        .cloned()
                    {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                            ui.heading("Pattern");
                            let mut selected_pattern = pattern.id;
                            let mut add_new_pattern = false;
                            egui::ComboBox::from_id_salt("pattern_view_selector")
                                .selected_text(&pattern.name)
                                .width(180.0)
                                .show_ui(ui, |ui| {
                                    for available_pattern in &self.patterns {
                                        ui.selectable_value(
                                            &mut selected_pattern,
                                            available_pattern.id,
                                            &available_pattern.name,
                                        );
                                    }
                                    ui.separator();
                                    let add_pat_handle = self.icons.get(crate::ui::icons::IconName::Add);
                                    if ui
                                        .add(egui::Button::image_and_text(
                                            egui::Image::new(add_pat_handle)
                                                .fit_to_exact_size(egui::vec2(14.0, 14.0)),
                                            "Add New Pattern",
                                        ))
                                        .clicked()
                                    {
                                        add_new_pattern = true;
                                        ui.close();
                                    }
                                });
                            if add_new_pattern {
                                self.create_blank_pattern();
                            } else if selected_pattern != pattern.id {
                                self.open_pattern_view(selected_pattern);
                            }
                            if ui.button("← Playlist").clicked() {
                                self.active_view = ActiveView::Arrangement;
                            }
                            ui.separator();
                            if ui
                                .selectable_label(
                                    self.playback_source == PlaybackSource::Playlist,
                                    "Play Playlist",
                                )
                                .clicked()
                            {
                                self.playback_source = PlaybackSource::Playlist;
                                self.send_command(AudioCommand::SetPlaybackSource(
                                    self.playback_source,
                                ));
                                self.mark_project_modified();
                            }
                            if ui
                                .selectable_label(
                                    self.playback_source == PlaybackSource::Pattern,
                                    "Play This Pattern",
                                )
                                .clicked()
                            {
                                self.selected_pattern_id = Some(pattern.id);
                                self.playback_source = PlaybackSource::Pattern;
                                self.send_command(AudioCommand::SetPlaybackSource(
                                    self.playback_source,
                                ));
                                self.sync_pattern_arrangement_with_engine();
                                self.mark_project_modified();
                            }
                        });
                        ui.label(format!(
                            "{} MIDI pattern(s) · {:.0} beats",
                            pattern.parts.len(),
                            pattern.length_beats
                        ));
                        ui.separator();

                        if pattern.parts.is_empty() {
                            ui.label("This pattern is empty. Drag an instrument from the sidebar to add a part.");
                        } else {
                            let mut part_updates = Vec::new();
                            let mut part_enabled_updates = Vec::new();
                            let mut part_solo_updates = Vec::new();
                            let any_soloed = pattern.any_part_soloed();
                            egui::ScrollArea::horizontal()
                                .id_salt(("pattern_parts_scroll", pattern.id))
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                            egui::Grid::new(("pattern_parts_grid", pattern.id))
                                .num_columns(5)
                                .spacing(egui::vec2(10.0, 4.0))
                                .striped(true)
                                .show(ui, |ui| {
                                    ui.add_sized(
                                        [32.0, 42.0],
                                        egui::Label::new(egui::RichText::new("On").strong()),
                                    );
                                    ui.add_sized(
                                        [180.0, 42.0],
                                        egui::Label::new(
                                            egui::RichText::new("Instrument / MIDI Pattern").strong(),
                                        ),
                                    );
                                    ui.add_sized(
                                        [180.0, 42.0],
                                        egui::Label::new(
                                            egui::RichText::new("Preview").strong(),
                                        ),
                                    );
                                    ui.add_sized(
                                        [42.0, 42.0],
                                        egui::Label::new(egui::RichText::new("Volume").strong()),
                                    );
                                    ui.add_sized(
                                        [130.0, 42.0],
                                        egui::Label::new(
                                            egui::RichText::new("Mixer Track").strong(),
                                        ),
                                    );
                                    ui.end_row();

                                    for (index, part) in pattern.parts.iter().enumerate() {
                                        let is_selected =
                                            self.editing_pattern_id == Some(pattern.id)
                                                && self.editing_pattern_part_idx == index;
                                        let mut part_volume = part.volume;
                                        let mut part_track = part.track_idx;
                                        let (enabled_rect, enabled_response) = ui
                                            .allocate_exact_size(
                                                egui::vec2(32.0, 42.0),
                                                egui::Sense::click(),
                                            );
                                        let part_enabled = if enabled_response.clicked() {
                                            part_enabled_updates.push((index, !part.enabled));
                                            !part.enabled
                                        } else {
                                            part.enabled
                                        };
                                        let part_soloed = part.soloed;
                                        let part_active = if any_soloed {
                                            part_soloed && part_enabled
                                        } else {
                                            part_enabled
                                        };
                                        let enabled_painter = ui.painter_at(enabled_rect);
                                        let enabled_center = enabled_rect.center();
                                        enabled_painter.circle_filled(
                                            enabled_center,
                                            5.5,
                                            pattern_part_dot_color(
                                                part_enabled,
                                                part_soloed,
                                                any_soloed,
                                            ),
                                        );
                                        enabled_painter.circle_stroke(
                                            enabled_center,
                                            7.0,
                                            egui::Stroke::new(
                                                1.0,
                                                if enabled_response.hovered() {
                                                    egui::Color32::WHITE
                                                } else {
                                                    egui::Color32::from_rgb(65, 72, 82)
                                                },
                                            ),
                                        );
                                        enabled_response
                                            .on_hover_text(if part_soloed && part_enabled {
                                                "Pattern part soloed - click to mute, right-click for Mute/Solo"
                                            } else if part_active {
                                                "Pattern part enabled - click to mute, right-click for Mute/Solo"
                                            } else if !part_enabled {
                                                "Pattern part muted - click to enable, right-click for Mute/Solo"
                                            } else {
                                                "Pattern part bypassed by solo - click to mute, right-click for Mute/Solo"
                                            })
                                            .context_menu(|ui| {
                                                if ui.selectable_label(!part.enabled, "Mute").clicked() {
                                                    part_enabled_updates.push((index, !part.enabled));
                                                    ui.close();
                                                }
                                                if ui.selectable_label(part.soloed, "Solo").clicked() {
                                                    let next_solo = !part.soloed;
                                                    part_solo_updates.push((index, next_solo));
                                                    if next_solo && !part.enabled {
                                                        part_enabled_updates.push((index, true));
                                                    }
                                                    ui.close();
                                                }
                                            });
                                        let display_name = if part.instrument.plugin == PluginKind::AudioSampler
                                            && part.instrument.sample_id.is_none()
                                        {
                                            format!("{} (No sample)", part.midi_clip.name)
                                        } else if let Some(slot_id) =
                                            part.instrument.plugin.external_slot_id()
                                        {
                                            self.plugin_manager
                                                .slot_name(slot_id)
                                                .unwrap_or_else(|| part.midi_clip.name.clone())
                                        } else {
                                            part.midi_clip.name.clone()
                                        };
                                        let name_response = ui.add_sized(
                                            [180.0, 42.0],
                                            egui::Button::new(
                                                egui::RichText::new(&display_name)
                                                    .strong()
                                                    .color(if part_active {
                                                        ui.visuals().text_color()
                                                    } else {
                                                        egui::Color32::from_rgb(125, 130, 140)
                                                    }),
                                            )
                                            .fill(if is_selected {
                                                egui::Color32::from_rgb(35, 115, 135)
                                            } else {
                                                egui::Color32::TRANSPARENT
                                            }),
                                        );
                                        if name_response.clicked() {
                                            self.select_pattern_part(pattern.id, index);
                                        }
                                        if name_response.double_clicked() {
                                            self.select_pattern_part(pattern.id, index);
                                            self.plugin_editor_part = Some((pattern.id, index));
                                        }
                                        name_response
                                            .on_hover_text(
                                                "Double-click for instrument settings; right-click for pattern actions.",
                                            )
                                            .context_menu(|ui| {
                                                if ui.button("Instrument Settings").clicked() {
                                                    self.plugin_editor_part =
                                                        Some((pattern.id, index));
                                                    ui.close();
                                                }
                                                if ui.button("Piano Roll").clicked() {
                                                    self.open_pattern_part_in_piano_roll(
                                                        pattern.id,
                                                        index,
                                                    );
                                                    ui.close();
                                                }
                                                ui.menu_button("Export Pattern as Audio", |ui| {
                                                    if ui.button("WAV…").clicked() {
                                                        self.export_pattern_audio_dialog(
                                                            pattern.clone(),
                                                            PatternAudioFormat::Wav,
                                                            frame,
                                                        );
                                                        ui.close();
                                                    }
                                                    if ui.button("MP3…").clicked() {
                                                        self.export_pattern_audio_dialog(
                                                            pattern.clone(),
                                                            PatternAudioFormat::Mp3,
                                                            frame,
                                                        );
                                                        ui.close();
                                                    }
                                                });
                                                if ui.button("Replace Plugin").clicked() {
                                                    self.plugin_editor_part = None;
                                                    self.open_plugin_picker(
                                                        PluginPickerTarget::Replace {
                                                            pattern_id: pattern.id,
                                                            part_idx: index,
                                                        },
                                                    );
                                                    ui.close();
                                                }
                                                ui.separator();
                                                if ui.button("Delete").clicked() {
                                                    self.delete_midi_pattern(pattern.id, index);
                                                    ui.close();
                                                }
                                            });
                                        let (preview_rect, preview_response) = ui.allocate_exact_size(
                                            egui::vec2(180.0, 42.0),
                                            egui::Sense::click(),
                                        );
                                        if preview_response.double_clicked() {
                                            self.open_pattern_part_in_piano_roll(
                                                pattern.id,
                                                index,
                                            );
                                        }
                                        preview_response.on_hover_text(
                                            "Double-click to open this MIDI preview in the Piano Roll.",
                                        );
                                        let preview_painter = ui.painter_at(preview_rect);
                                        preview_painter.rect_filled(
                                            preview_rect,
                                            3.0,
                                            egui::Color32::from_rgb(22, 26, 32),
                                        );
                                        preview_painter.rect_stroke(
                                            preview_rect,
                                            3.0,
                                            egui::Stroke::new(
                                                1.0,
                                                egui::Color32::from_rgb(57, 65, 75),
                                            ),
                                            egui::StrokeKind::Inside,
                                        );
                                        let clip_length =
                                            part.midi_clip.length_beats.max(f64::EPSILON);
                                        for note in &part.midi_clip.notes {
                                            let x = preview_rect.min.x
                                                + (note.start_beat / clip_length) as f32
                                                    * preview_rect.width();
                                            if x >= preview_rect.max.x {
                                                continue;
                                            }
                                            let width = ((note.duration_beats / clip_length) as f32
                                                * preview_rect.width())
                                            .max(2.0)
                                            .min(preview_rect.max.x - x);
                                            let pitch =
                                                (note.pitch.clamp(24, 84) - 24) as f32 / 60.0;
                                            let y = preview_rect.max.y
                                                - pitch * preview_rect.height();
                                            preview_painter.rect_filled(
                                                egui::Rect::from_min_size(
                                                    egui::pos2(x, y - 2.0),
                                                    egui::vec2(width, 4.0),
                                                ),
                                                1.0,
                                                if part_active {
                                                    egui::Color32::from_rgb(69, 205, 190)
                                                } else {
                                                    egui::Color32::from_rgb(75, 85, 90)
                                                },
                                            );
                                        }
                                        pattern_volume_knob(ui, &mut part_volume);
                                        egui::ComboBox::from_id_salt((
                                            "pattern_part_track",
                                            pattern.id,
                                            index,
                                        ))
                                        .width(130.0)
                                        .selected_text(&self.tracks[part_track].name)
                                        .show_ui(ui, |ui| {
                                            for (track_idx, track) in
                                                self.tracks
                                                    .iter()
                                                    .take(self.mixer_track_count)
                                                    .enumerate()
                                            {
                                                ui.selectable_value(
                                                    &mut part_track,
                                                    track_idx,
                                                    &track.name,
                                                );
                                            }
                                        });
                                        if part_volume != part.volume
                                            || part_track != part.track_idx
                                        {
                                            part_updates.push((index, part_volume, part_track));
                                        }
                                        ui.end_row();
                                    }
                                });
                            });
                            let has_part_updates = !part_updates.is_empty();
                            let has_enabled_updates = !part_enabled_updates.is_empty();
                            let has_solo_updates = !part_solo_updates.is_empty();
                            for (index, volume, track_idx) in part_updates {
                                if let Some(part) = self
                                    .patterns
                                    .iter_mut()
                                    .find(|item| item.id == pattern.id)
                                    .and_then(|pattern| pattern.parts.get_mut(index))
                                {
                                    part.volume = volume;
                                    part.track_idx = track_idx;
                                }
                                self.mark_project_modified();
                            }
                            if has_enabled_updates || has_solo_updates {
                                let mut newly_bypassed = Vec::new();
                                if let Some(target_pattern) = self
                                    .patterns
                                    .iter_mut()
                                    .find(|item| item.id == pattern.id)
                                {
                                    let previously_active: Vec<bool> = (0..target_pattern.parts.len())
                                        .map(|idx| target_pattern.is_part_active(idx))
                                        .collect();
                                    for (index, enabled) in part_enabled_updates {
                                        if let Some(part) = target_pattern.parts.get_mut(index) {
                                            part.enabled = enabled;
                                        }
                                    }
                                    for (index, soloed) in part_solo_updates {
                                        if let Some(part) = target_pattern.parts.get_mut(index) {
                                            part.soloed = soloed;
                                        }
                                    }
                                    for (index, was_active) in previously_active.into_iter().enumerate() {
                                        if was_active && !target_pattern.is_part_active(index) {
                                            newly_bypassed.push(index);
                                        }
                                    }
                                }
                                for index in newly_bypassed {
                                    self.send_command(AudioCommand::BypassMidiSource(
                                        crate::audio::MidiBypassTarget::PatternPart {
                                            pattern_id: pattern.id,
                                            part_idx: index,
                                        },
                                    ));
                                }
                                self.mark_project_modified();
                            }
                            if has_part_updates || has_enabled_updates || has_solo_updates {
                                self.sync_pattern_arrangement_with_engine();
                            }
                        }

                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                            ui.label("Add MIDI pattern:");
                            ui.label("Output lane:");
                            egui::ComboBox::from_id_salt("pattern_view_track_selection")
                                .selected_text(&self.tracks[self.pattern_track_idx].name)
                                .show_ui(ui, |ui| {
                                    for (index, track) in self
                                        .tracks
                                        .iter()
                                        .take(self.mixer_track_count)
                                        .enumerate()
                                    {
                                        ui.selectable_value(
                                            &mut self.pattern_track_idx,
                                            index,
                                            &track.name,
                                        );
                                    }
                                });
                            if ui.button("Add Empty MIDI Pattern").clicked() {
                                    self.add_empty_midi_to_pattern();
                            }
                            if ui.button("Add Current MIDI").clicked() {
                                    self.add_current_midi_to_pattern();
                            }
                            if ui.button("Create Pattern from Current MIDI").clicked() {
                                self.create_pattern_from_midi_clip();
                            }
                            if ui.button("Place in Playlist").clicked() {
                                self.place_selected_pattern_clip_in_playlist();
                            }
                        });
                        if let Some(message) = &self.pattern_status_message {
                            ui.label(message);
                        }
                    } else {
                        ui.heading("Pattern");
                        ui.label("Select a pattern clip in the Playlist to view its source pattern.");
                        if ui.button("Playlist").clicked() {
                            self.active_view = ActiveView::Arrangement;
                        }
                    }
                    });
                if let Some(SidebarDragPayload::AudioSample { path, name }) =
                    dropped_payload.as_deref()
                {
                    let mut new_pattern = MidiPattern::new(
                        self.next_pattern_id,
                        format!("{name} (Audio)"),
                    );
                    match AudioClip::from_audio_file(path) {
                        Ok(clip) => {
                            let sample_id = self.next_instrument_sample_id;
                            let instrument = InstrumentConfig {
                                plugin: PluginKind::AudioSampler,
                                sample_id: Some(sample_id),
                                ..InstrumentConfig::default()
                            };
                            let midi_clip = MidiClip::new("Audio Sampler", 4.0);
                            match new_pattern.add_part_with_instrument(
                                self.pattern_track_idx,
                                midi_clip,
                                instrument,
                            ) {
                                Ok(()) => {
                                    self.next_pattern_id =
                                        self.next_pattern_id.saturating_add(1);
                                    self.next_instrument_sample_id =
                                        sample_id.saturating_add(1).max(1);
                                    self.instrument_samples.push(InstrumentSample {
                                        id: sample_id,
                                        name: clip.name,
                                        sample_rate: clip.sample_rate,
                                        samples: Arc::clone(&clip.samples),
                                    });
                                    self.selected_pattern_id = Some(new_pattern.id);
                                    self.pattern_name_input = new_pattern.name.clone();
                                    self.editing_pattern_id = Some(new_pattern.id);
                                    self.editing_pattern_part_idx = 0;
                                    self.active_midi_clip = new_pattern.parts[0].midi_clip.clone();
                                    self.plugin_editor_part = Some((new_pattern.id, 0));
                                    self.patterns.push(new_pattern);
                                    self.sync_pattern_arrangement_with_engine();
                                    self.mark_project_modified();
                                    self.pattern_status_message = Some(format!(
                                        "Created pattern with Audio Sampler '{}'",
                                        name
                                    ));
                                }
                                Err(error) => {
                                    self.pattern_status_message =
                                        Some(format!("Failed to add sampler: {error}"));
                                }
                            }
                        }
                        Err(error) => {
                            self.pattern_status_message = Some(format!(
                                "Failed to load '{}': {error}",
                                name
                            ));
                        }
                    }
                } else if let Some(SidebarDragPayload::Instrument(plugin)) =
                    dropped_payload.as_deref()
                {
                    if let Some(pattern_id) = self.selected_pattern_id {
                        self.add_instrument_to_pattern(
                            pattern_id,
                            self.pattern_track_idx,
                            *plugin,
                        );
                    } else {
                        self.pattern_status_message =
                            Some("Select a pattern before dropping an instrument.".into());
                    }
                } else if let Some(SidebarDragPayload::ExternalPlugin(slot_id)) =
                    dropped_payload.as_deref()
                {
                    if let Some(pattern_id) = self.selected_pattern_id {
                        if let Some((_, descriptor, _, _)) = self
                            .plugin_manager
                            .list_slots()
                            .into_iter()
                            .find(|(id, _, _, _)| id == slot_id)
                        {
                            let plugin = match descriptor.format {
                                crate::audio::vst_host::PluginFormat::Vst2 => {
                                    PluginKind::ExternalVst2(*slot_id)
                                }
                                crate::audio::vst_host::PluginFormat::Vst3 => {
                                    PluginKind::ExternalVst3(*slot_id)
                                }
                                crate::audio::vst_host::PluginFormat::Clap => {
                                    PluginKind::ExternalClap(*slot_id)
                                }
                            };
                            self.add_instrument_to_pattern(
                                pattern_id,
                                self.pattern_track_idx,
                                plugin,
                            );
                        } else {
                            self.pattern_status_message =
                                Some("That external plugin is no longer loaded.".into());
                        }
                    } else {
                        self.pattern_status_message =
                            Some("Select a pattern before dropping an external plugin.".into());
                    }
                } else if dropped_payload.is_some() {
                    self.pattern_status_message = Some(
                        "Drop audio into the Playlist or a sampler pattern, or drop plugins into a pattern.".into(),
                    );
                }
                ui.add_space(4.0);
            }

            if let Some((pattern_id, position)) = self.playlist_pattern_clip_options {
                let mut rename = false;
                let popup = egui::Area::new(egui::Id::unique("playlist_pattern_clip_options_popup"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(position)
                    .constrain_to(ui.ctx().content_rect())
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.style_mut().spacing.button_padding = egui::vec2(2.0, 0.0);
                            ui.style_mut().visuals.widgets.active.bg_stroke = egui::Stroke::NONE;
                            ui.style_mut().visuals.widgets.open.bg_stroke = egui::Stroke::NONE;
                            ui.style_mut().visuals.widgets.hovered.bg_stroke = egui::Stroke::NONE;
                            ui.style_mut().visuals.widgets.inactive.weak_bg_fill =
                                egui::Color32::TRANSPARENT;
                            ui.style_mut().visuals.widgets.inactive.bg_stroke = egui::Stroke::NONE;
                            if ui
                                .add_sized([160.0, 24.0], egui::Button::new("Rename Source Pattern"))
                                .clicked()
                            {
                                rename = true;
                            }
                        });
                    });
                if rename {
                    if let Some(pattern) =
                        self.patterns.iter().find(|pattern| pattern.id == pattern_id)
                    {
                        self.rename_pattern_input = pattern.name.clone();
                        self.rename_pattern_target = Some(pattern_id);
                    } else {
                        self.pattern_status_message =
                            Some("The selected pattern no longer exists.".into());
                    }
                    self.playlist_pattern_clip_options = None;
                } else if ui.input(|input| input.key_pressed(egui::Key::Escape))
                    || popup.response.clicked_elsewhere()
                {
                    self.playlist_pattern_clip_options = None;
                }
            }

            if let Some(pattern_id) = self.rename_pattern_target {
                let mut dialog_open = true;
                let mut apply_rename = false;
                egui::Window::new("Rename Source Pattern")
                    .collapsible(false)
                    .resizable(false)
                    .open(&mut dialog_open)
                    .show(ui.ctx(), |ui| {
                        ui.label("Pattern name:");
                        let response = ui.text_edit_singleline(&mut self.rename_pattern_input);
                        if response.lost_focus()
                            && ui.input(|input| input.key_pressed(egui::Key::Enter))
                        {
                            apply_rename = true;
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Rename").clicked() {
                                apply_rename = true;
                            }
                            if ui.button("Cancel").clicked() {
                                self.rename_pattern_target = None;
                            }
                        });
                    });
                if apply_rename {
                    self.rename_pattern(pattern_id);
                } else if !dialog_open {
                    self.rename_pattern_target = None;
                }
            }

            if let Some(target) = self.plugin_picker_target.clone() {
                let mut picker_open = true;
                let mut apply = false;
                let mut cancel = false;
                egui::Window::new("Choose Generative Plugin")
                    .collapsible(false)
                    .open(&mut picker_open)
                    .show(ui.ctx(), |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Category:");
                            ui.colored_label(
                                egui::Color32::from_rgb(100, 210, 160),
                                "[Generative / Sound Source]",
                            );
                        });
                        ui.label(
                            egui::RichText::new("Generative plugins produce audio from MIDI patterns or sample playback.")
                                .small()
                                .color(egui::Color32::from_rgb(170, 180, 195)),
                        );
                        ui.add_space(4.0);
                        egui::ComboBox::from_id_salt("pattern_plugin_selection")
                            .selected_text(format!(
                                "{} [{}]",
                                resolve_instrument_plugin_name(
                                    &self.plugin_manager,
                                    self.plugin_picker_selection,
                                ),
                                self.plugin_picker_selection.category().label()
                            ))
                            .show_ui(ui, |ui| {
                                // Built-in plugins
                                for plugin in PluginKind::builtin() {
                                    ui.selectable_value(
                                        &mut self.plugin_picker_selection,
                                        plugin,
                                        format!(
                                            "{} [{}] - {}",
                                            plugin.label(),
                                            plugin.category().label(),
                                            plugin.description()
                                        ),
                                    );
                                }

                                // External plugins from plugin manager (already loaded)
                                let slots = self.plugin_manager.list_slots();
                                for (slot_id, desc, _track, is_inst) in slots {
                                    if is_inst {
                                        let external_plugin = match desc.format {
                                            crate::audio::vst_host::PluginFormat::Vst2 => PluginKind::ExternalVst2(slot_id),
                                            crate::audio::vst_host::PluginFormat::Vst3 => PluginKind::ExternalVst3(slot_id),
                                            crate::audio::vst_host::PluginFormat::Clap => PluginKind::ExternalClap(slot_id),
                                        };
                                        ui.selectable_value(
                                            &mut self.plugin_picker_selection,
                                            external_plugin,
                                            format!(
                                                "{} [{}] - {} (ID #{})",
                                                desc.name,
                                                external_plugin.category().label(),
                                                desc.format.label(),
                                                slot_id
                                            ),
                                        );
                                    }
                                }
                            });

                        // Discovered plugins (not yet loaded) - separate section with Load buttons
                        let sample_rate = self.engine.as_ref().map(|e| e.sample_rate as f64).unwrap_or(44100.0);
                        let discovered = &self.plugin_scanner.discovered;
                        let generative_discovered: Vec<_> = discovered.iter().filter(|d| d.plugin_type.is_generative()).collect();
                        if !generative_discovered.is_empty() {
                            ui.add_space(4.0);
                            ui.separator();
                            ui.label(egui::RichText::new("Discovered Generative Plugins (click Load to use):").small().color(egui::Color32::from_rgb(140, 160, 185)));
                            ui.add_space(4.0);
                            for disc in generative_discovered {
                                let is_loaded = self.plugin_manager.list_slots().iter().any(|(_, d, _, _)| d.id == disc.id);
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(format!("{} [{}]", disc.name, disc.format.label())).small().color(egui::Color32::from_rgb(180, 200, 220)));
                                    if is_loaded {
                                        ui.label(egui::RichText::new("✓ Loaded").small().color(egui::Color32::from_rgb(140, 220, 140)));
                                    } else if ui.button("Load").clicked() {
                                        if let Err(e) = self.plugin_manager.load_plugin(disc.clone(), None, sample_rate) {
                                            self.plugin_manager_status = Some(format!("Failed to load {}: {}", disc.name, e));
                                        } else {
                                            self.plugin_manager_status = Some(format!("Loaded {} as generative plugin", disc.name));
                                            self.plugin_picker_target = Some(target.clone());
                                        }
                                    }
                                });
                            }
                        }

                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new("Looking for effects? Effect plugins (Oxide Limiter, EQ, Delay, Reverb, Compressor) are hosted on mixer track inserts and the Master Bus.")
                                .small()
                                .color(egui::Color32::from_rgb(140, 160, 185)),
                        );
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui.button("Use Plugin").clicked() {
                                apply = true;
                            }
                            if ui.button("Cancel").clicked() {
                                cancel = true;
                            }
                        });
                    });
                if apply {
                    self.apply_plugin_selection();
                } else if !picker_open || cancel {
                    self.plugin_picker_target = None;
                } else {
                    self.plugin_picker_target = Some(target);
                }
            }

            if let Some(target_track) = self.effect_picker_target {
                let mut picker_open = true;
                let mut apply = false;
                let mut cancel = false;

                let target_name = if target_track >= MAX_TRACKS {
                    "Master Bus".to_string()
                } else {
                    format!("Track #{} ({})", target_track + 1, self.tracks[target_track].name)
                };

                egui::Window::new("Add Effect Plugin")
                    .collapsible(false)
                    .resizable(false)
                    .open(&mut picker_open)
                    .show(ui.ctx(), |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Target:");
                            ui.strong(&target_name);
                        });
                        ui.add_space(4.0);

                        ui.label(
                            egui::RichText::new("Choose an effect plugin to insert into the audio processing chain.")
                                .small()
                                .color(egui::Color32::from_rgb(170, 180, 195)),
                        );
                        ui.add_space(6.0);

                        egui::ComboBox::from_id_salt("mixer_effect_plugin_selection")
                            .selected_text(self.effect_picker_selection.label())
                            .width(280.0)
                            .show_ui(ui, |ui| {
                                for plugin in EffectPluginKind::ALL {
                                    let is_oxide = plugin == EffectPluginKind::OxideLimiter;
                                    let text = if is_oxide {
                                        format!("{} - {}", plugin.label(), plugin.description())
                                    } else {
                                        format!("{} - {}", plugin.label(), plugin.description())
                                    };
                                    ui.selectable_value(
                                        &mut self.effect_picker_selection,
                                        plugin,
                                        text,
                                    );
                                }
                            });

                        ui.add_space(6.0);

                        ui.group(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(self.effect_picker_selection.label())
                                        .strong()
                                        .color(if self.effect_picker_selection == EffectPluginKind::OxideLimiter {
                                            egui::Color32::from_rgb(255, 140, 50)
                                        } else {
                                            egui::Color32::WHITE
                                        }),
                                );
                                if self.effect_picker_selection == EffectPluginKind::OxideLimiter {
                                    ui.colored_label(egui::Color32::from_rgb(255, 140, 50), "[Limiter]");
                                }
                            });
                            ui.label(
                                egui::RichText::new(self.effect_picker_selection.description())
                                    .small()
                                    .color(egui::Color32::from_rgb(190, 200, 215)),
                            );
                        });

                        ui.add_space(8.0);

                        ui.horizontal(|ui| {
                            let current_effects = if target_track >= MAX_TRACKS {
                                &self.master_effects
                            } else {
                                &self.track_effects[target_track]
                            };
                            let already_added = current_effects.has_plugin(self.effect_picker_selection);
                            let full = current_effects.added_plugins().len() >= 5;

                            let can_add = !already_added && !full;
                            let add_btn = ui.add_enabled(can_add, egui::Button::new("Add"));
                            if add_btn.clicked() {
                                apply = true;
                            }
                            if already_added {
                                ui.label(
                                    egui::RichText::new("(Plugin already added)")
                                        .small()
                                        .color(egui::Color32::from_rgb(220, 160, 50)),
                                );
                            } else if full {
                                ui.label(
                                    egui::RichText::new("(Rack is full, max 5 effects)")
                                        .small()
                                        .color(egui::Color32::from_rgb(220, 80, 80)),
                                );
                            }

                            if ui.button("Cancel").clicked() {
                                cancel = true;
                            }
                        });
                    });

                if apply {
                    let kind = self.effect_picker_selection;
                    if target_track >= MAX_TRACKS {
                        self.master_effects.add_plugin(kind);
                        self.send_command(AudioCommand::SetMasterEffects(self.master_effects));
                        self.mark_project_modified();
                    } else {
                        self.track_effects[target_track].add_plugin(kind);
                        self.send_command(AudioCommand::SetTrackEffects {
                            track_idx: target_track,
                            config: self.track_effects[target_track],
                        });
                        self.mark_project_modified();
                    }
                    self.effect_picker_target = None;
                } else if !picker_open || cancel {
                    self.effect_picker_target = None;
                }
            }

            // Effect Plugin Editor Window (opened by clicking/double-clicking an effect chip)
            if let Some((target_track, plugin_kind)) = self.effect_editor_target {
                let is_master = target_track >= MAX_TRACKS;
                let effects_config = if is_master {
                    &mut self.master_effects
                } else {
                    &mut self.track_effects[target_track]
                };

                let title = if is_master {
                    format!("{} · Master", plugin_kind.label())
                } else {
                    format!("{} · Track {}", plugin_kind.label(), target_track + 1)
                };

                let icon_title = match plugin_kind {
                    EffectPluginKind::OxideLimiter => title.to_string(),
                    EffectPluginKind::ParametricEq => title.to_string(),
                    EffectPluginKind::StereoDelay => title.to_string(),
                    EffectPluginKind::Reverb => title.to_string(),
                    EffectPluginKind::Compressor => title.to_string(),
                };

                let mut editor_open = true;
                let mut changed = false;

                let def_width = if plugin_kind == EffectPluginKind::ParametricEq {
                    520.0
                } else {
                    340.0
                };

                egui::Window::new(icon_title)
                    .open(&mut editor_open)
                    .resizable(true)
                    .default_width(def_width)
                    .show(ui.ctx(), |ui| {
                        match plugin_kind {
                            EffectPluginKind::OxideLimiter => {
                                ui.label(
                                    egui::RichText::new("Brickwall peak limiter preventing digital clipping")
                                        .small()
                                        .italics()
                                        .color(egui::Color32::from_rgb(180, 180, 190)),
                                );
                                ui.add_space(4.0);
                                if ui
                                    .checkbox(&mut effects_config.limiter.enabled, "Enabled")
                                    .changed()
                                {
                                    changed = true;
                                }
                                ui.add_space(4.0);
                                ui.label("Threshold (dB):");
                                if ui
                                    .add(
                                        egui::Slider::new(
                                            &mut effects_config.limiter.threshold_db,
                                            -24.0..=0.0,
                                        )
                                        .suffix(" dB")
                                        .step_by(0.1),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                ui.label("Ceiling (dB):");
                                if ui
                                    .add(
                                        egui::Slider::new(
                                            &mut effects_config.limiter.ceiling_db,
                                            -12.0..=0.0,
                                        )
                                        .suffix(" dB")
                                        .step_by(0.01),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                ui.label("Release (ms):");
                                if ui
                                    .add(
                                        egui::Slider::new(
                                            &mut effects_config.limiter.release_ms,
                                            1.0..=1000.0,
                                        )
                                        .suffix(" ms")
                                        .logarithmic(true),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                ui.add_space(6.0);
                                ui.label("Presets:");
                                ui.horizontal(|ui| {
                                    if ui.button("Default −0.1 dB").clicked() {
                                        effects_config.limiter.threshold_db = -0.1;
                                        effects_config.limiter.ceiling_db = -0.1;
                                        effects_config.limiter.release_ms = 50.0;
                                        changed = true;
                                    }
                                    if ui.button("Mastering −0.3 dB").clicked() {
                                        effects_config.limiter.threshold_db = -0.3;
                                        effects_config.limiter.ceiling_db = -0.3;
                                        effects_config.limiter.release_ms = 80.0;
                                        changed = true;
                                    }
                                    if ui.button("Aggressive −3 dB").clicked() {
                                        effects_config.limiter.threshold_db = -3.0;
                                        effects_config.limiter.ceiling_db = -0.1;
                                        effects_config.limiter.release_ms = 30.0;
                                        changed = true;
                                    }
                                });

                                // --- Transfer Curve Graph ---
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new("Transfer Curve")
                                        .strong()
                                        .color(egui::Color32::from_rgb(220, 220, 230)),
                                );
                                let graph_size = egui::vec2(300.0, 200.0);
                                let (resp, painter) = ui.allocate_painter(
                                    graph_size,
                                    egui::Sense::hover(),
                                );
                                let rect = resp.rect;

                                // Background
                                painter.rect_filled(
                                    rect,
                                    4.0,
                                    egui::Color32::from_rgb(18, 18, 24),
                                );
                                painter.rect_stroke(
                                    rect,
                                    4.0,
                                    egui::Stroke::new(1.0, egui::Color32::from_rgb(55, 58, 68)),
                                    egui::StrokeKind::Inside,
                                );

                                // dB range for axes: -24 dB to 0 dB
                                let db_min: f32 = -24.0;
                                let db_max: f32 = 0.0;
                                let db_range = db_max - db_min;
                                let threshold = effects_config.limiter.threshold_db;
                                let ceiling = effects_config.limiter.ceiling_db;

                                // Map dB → pixel position
                                let pad = 4.0;
                                let inner = egui::Rect::from_min_max(
                                    egui::pos2(rect.left() + pad, rect.top() + pad),
                                    egui::pos2(rect.right() - pad, rect.bottom() - pad),
                                );
                                let x_of = |db: f32| -> f32 {
                                    inner.left()
                                        + (db - db_min) / db_range * inner.width()
                                };
                                let y_of = |db: f32| -> f32 {
                                    inner.bottom()
                                        - (db - db_min) / db_range * inner.height()
                                };

                                // Grid lines every 6 dB
                                let grid_color = egui::Color32::from_rgb(40, 42, 50);
                                let label_color = egui::Color32::from_rgb(110, 115, 125);
                                for &db in &[-24.0_f32, -18.0, -12.0, -6.0, 0.0] {
                                    // Vertical grid
                                    painter.line_segment(
                                        [
                                            egui::pos2(x_of(db), inner.top()),
                                            egui::pos2(x_of(db), inner.bottom()),
                                        ],
                                        egui::Stroke::new(0.5, grid_color),
                                    );
                                    // Horizontal grid
                                    painter.line_segment(
                                        [
                                            egui::pos2(inner.left(), y_of(db)),
                                            egui::pos2(inner.right(), y_of(db)),
                                        ],
                                        egui::Stroke::new(0.5, grid_color),
                                    );
                                    // Axis labels
                                    painter.text(
                                        egui::pos2(x_of(db), inner.bottom() + 2.0),
                                        egui::Align2::CENTER_TOP,
                                        format!("{db:.0}"),
                                        egui::FontId::proportional(9.0),
                                        label_color,
                                    );
                                    painter.text(
                                        egui::pos2(inner.left() - 2.0, y_of(db)),
                                        egui::Align2::RIGHT_CENTER,
                                        format!("{db:.0}"),
                                        egui::FontId::proportional(9.0),
                                        label_color,
                                    );
                                }

                                // Unity (1:1) line — dashed appearance via short segments
                                let unity_color = egui::Color32::from_rgb(60, 65, 75);
                                painter.line_segment(
                                    [
                                        egui::pos2(x_of(db_min), y_of(db_min)),
                                        egui::pos2(x_of(db_max), y_of(db_max)),
                                    ],
                                    egui::Stroke::new(1.0, unity_color),
                                );

                                // Threshold vertical marker
                                let thresh_color = egui::Color32::from_rgb(255, 190, 50);
                                painter.line_segment(
                                    [
                                        egui::pos2(x_of(threshold), inner.top()),
                                        egui::pos2(x_of(threshold), inner.bottom()),
                                    ],
                                    egui::Stroke::new(1.0, thresh_color),
                                );
                                painter.text(
                                    egui::pos2(x_of(threshold) + 3.0, inner.top() + 2.0),
                                    egui::Align2::LEFT_TOP,
                                    "Thresh",
                                    egui::FontId::proportional(9.0),
                                    thresh_color,
                                );

                                // Ceiling horizontal marker
                                let ceil_color = egui::Color32::from_rgb(255, 80, 60);
                                painter.line_segment(
                                    [
                                        egui::pos2(inner.left(), y_of(ceiling)),
                                        egui::pos2(inner.right(), y_of(ceiling)),
                                    ],
                                    egui::Stroke::new(1.0, ceil_color),
                                );
                                painter.text(
                                    egui::pos2(inner.right() - 2.0, y_of(ceiling) - 12.0),
                                    egui::Align2::RIGHT_TOP,
                                    "Ceiling",
                                    egui::FontId::proportional(9.0),
                                    ceil_color,
                                );

                                // Transfer curve: 1:1 up to threshold, then flat at ceiling
                                let curve_color = egui::Color32::from_rgb(80, 220, 170);
                                let curve_width = 2.5;

                                // Segment 1: db_min → threshold (unity pass-through)
                                let seg1_start = egui::pos2(
                                    x_of(db_min),
                                    y_of(db_min),
                                );
                                let seg1_end = egui::pos2(
                                    x_of(threshold),
                                    y_of(threshold),
                                );
                                painter.line_segment(
                                    [seg1_start, seg1_end],
                                    egui::Stroke::new(curve_width, curve_color),
                                );

                                // Segment 2: threshold → 0 dB (clamped at ceiling)
                                let seg2_start = egui::pos2(
                                    x_of(threshold),
                                    y_of(ceiling),
                                );
                                let seg2_end = egui::pos2(
                                    x_of(db_max),
                                    y_of(ceiling),
                                );
                                painter.line_segment(
                                    [seg2_start, seg2_end],
                                    egui::Stroke::new(curve_width, curve_color),
                                );

                                // Connecting vertical at threshold (from threshold output to ceiling)
                                // This shows the "knee" transition
                                if (threshold - ceiling).abs() > 0.01 {
                                    let knee_points: Vec<egui::Pos2> = (0..=20)
                                        .map(|i| {
                                            let t = i as f32 / 20.0;
                                            let in_db = threshold;
                                            let out_from = threshold;
                                            let out_to = ceiling;
                                            let out_db = out_from + (out_to - out_from) * t;
                                            egui::pos2(x_of(in_db), y_of(out_db))
                                        })
                                        .collect();
                                    for w in knee_points.windows(2) {
                                        painter.line_segment(
                                            [w[0], w[1]],
                                            egui::Stroke::new(curve_width, curve_color),
                                        );
                                    }
                                }

                                // Gain-reduction shaded region between unity and curve above threshold
                                let fill_color = egui::Color32::from_rgba_premultiplied(
                                    230, 70, 40, 25,
                                );
                                let steps = 60_u32;
                                for i in 0..steps {
                                    let t0 = i as f32 / steps as f32;
                                    let t1 = (i + 1) as f32 / steps as f32;
                                    let in0 = threshold + (db_max - threshold) * t0;
                                    let in1 = threshold + (db_max - threshold) * t1;
                                    // unity output
                                    let unity0 = in0;
                                    let unity1 = in1;
                                    // limited output
                                    let lim = ceiling;
                                    if unity0 > lim {
                                        let quad = [
                                            egui::pos2(x_of(in0), y_of(unity0)),
                                            egui::pos2(x_of(in1), y_of(unity1)),
                                            egui::pos2(x_of(in1), y_of(lim)),
                                            egui::pos2(x_of(in0), y_of(lim)),
                                        ];
                                        // Draw as two triangles
                                        let mesh = egui::Mesh {
                                            indices: vec![0, 1, 2, 0, 2, 3],
                                            vertices: quad
                                                .iter()
                                                .map(|p| egui::epaint::Vertex {
                                                    pos: *p,
                                                    uv: egui::epaint::WHITE_UV,
                                                    color: fill_color,
                                                })
                                                .collect(),
                                            texture_id: egui::TextureId::default(),
                                        };
                                        painter.add(egui::Shape::mesh(mesh));
                                    }
                                }

                                // Axis titles
                                painter.text(
                                    egui::pos2(
                                        inner.center().x,
                                        rect.bottom() - 1.0,
                                    ),
                                    egui::Align2::CENTER_BOTTOM,
                                    "Input (dB)",
                                    egui::FontId::proportional(10.0),
                                    egui::Color32::from_rgb(140, 145, 155),
                                );
                                painter.text(
                                    egui::pos2(rect.left() + 1.0, inner.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    "Out",
                                    egui::FontId::proportional(10.0),
                                    egui::Color32::from_rgb(140, 145, 155),
                                );
                            }
                            EffectPluginKind::ParametricEq => {
                                let sample_rate = self.engine.as_ref().map(|e| e.sample_rate as f32).unwrap_or(44100.0);
                                let spectrum = if self.playing {
                                    Some(&self.telemetry.eq_spectrum)
                                } else {
                                    None
                                };
                                let mut eq_view = crate::ui::widgets::ParametricEqView::new(
                                    &mut effects_config.eq,
                                    &mut self.eq_active_band,
                                    sample_rate,
                                    spectrum,
                                );
                                if eq_view.show(ui) {
                                    changed = true;
                                }
                            }
                            EffectPluginKind::StereoDelay => {
                                if crate::ui::widgets::fx_ui::show_delay_editor(
                                    ui,
                                    &mut effects_config.delay,
                                ) {
                                    changed = true;
                                }
                            }
                            EffectPluginKind::Reverb => {
                                if crate::ui::widgets::fx_ui::show_reverb_editor(
                                    ui,
                                    &mut effects_config.reverb,
                                ) {
                                    changed = true;
                                }
                            }
                            EffectPluginKind::Compressor => {
                                if crate::ui::widgets::fx_ui::show_compressor_editor(
                                    ui,
                                    &mut effects_config.compressor,
                                ) {
                                    changed = true;
                                }
                            }
                        }
                    });

                if changed {
                    if is_master {
                        self.send_command(AudioCommand::SetMasterEffects(self.master_effects));
                    } else {
                        self.send_command(AudioCommand::SetTrackEffects {
                            track_idx: target_track,
                            config: self.track_effects[target_track],
                        });
                    }
                    self.mark_project_modified();
                }

                if !editor_open {
                    self.effect_editor_target = None;
                }
            }

            let external_vst3_slot = self.plugin_editor_part.and_then(|(pattern_id, part_idx)| {
                let plugin = self
                    .patterns
                    .iter()
                    .find(|pattern| pattern.id == pattern_id)
                    .and_then(|pattern| pattern.parts.get(part_idx))
                    .map(|part| part.instrument.plugin)?;
                let slot_id = match plugin {
                    PluginKind::ExternalVst3(slot_id) => slot_id,
                    _ => return None,
                };
                self.plugin_manager
                    .list_slots()
                    .into_iter()
                    .any(|(id, descriptor, _, _)| {
                        id == slot_id
                            && descriptor.format == crate::audio::vst_host::PluginFormat::Vst3
                    })
                    .then_some(slot_id)
            });
            if let Some(slot_id) = external_vst3_slot {
                self.vst_editor_target = Some(slot_id);
                self.plugin_editor_part = None;
            }

            if let Some((pattern_id, part_idx)) = self.plugin_editor_part {
                let mut instrument = self
                    .patterns
                    .iter()
                    .find(|pattern| pattern.id == pattern_id)
                    .and_then(|pattern| pattern.parts.get(part_idx))
                    .map(|part| part.instrument);
                if let Some(instrument) = instrument.as_mut() {
                    let mut changed = false;
                    let mut choose_sample = false;
                    let mut load_sample = false;
                    let mut editor_open = true;
                    let screen_rect = ui.ctx().content_rect();
                    let top_margin = 85.0f32; // Keep window below top toolbar / title bar
                    let window_area = egui::Rect::from_min_max(
                        egui::pos2(screen_rect.min.x, screen_rect.min.y + top_margin),
                        screen_rect.max,
                    );
                    let max_win_w = (window_area.width() - 16.0).max(300.0);
                    let max_win_h = (window_area.height() - 16.0).max(200.0);
                    let def_win_w = 640.0f32.min(max_win_w);
                    let def_win_h = 560.0f32.min(max_win_h);

                    let external_slot_id = match instrument.plugin {
                        PluginKind::ExternalVst2(slot_id)
                        | PluginKind::ExternalVst3(slot_id)
                        | PluginKind::ExternalClap(slot_id) => Some(slot_id),
                        _ => None,
                    };
                    let external_plugin_title = external_slot_id
                        .and_then(|slot_id| {
                            self.plugin_manager
                                .list_slots()
                                .into_iter()
                                .find(|(id, _, _, _)| *id == slot_id)
                                .map(|(_, descriptor, _, _)| {
                                    format!(
                                        "{} · {} Controls",
                                        descriptor.name,
                                        descriptor.format.label()
                                    )
                                })
                        })
                        .unwrap_or_else(|| format!("{} Settings", instrument.plugin.label()));

                    egui::Window::new(external_plugin_title)
                        .open(&mut editor_open)
                        .constrain_to(window_area)
                        .default_size(egui::vec2(def_win_w, def_win_h))
                        .max_size(egui::vec2(max_win_w, max_win_h))
                        .resizable(true)
                        .show(ui.ctx(), |ui| {
                            egui::ScrollArea::both()
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                            if let Some(slot_id) = external_slot_id {
                                render_external_plugin_controls(
                                    ui,
                                    &self.plugin_manager,
                                    slot_id,
                                );
                            } else if instrument.plugin == PluginKind::AudioSampler {
                                let sample = instrument
                                    .sample_id
                                    .and_then(|sample_id| {
                                        self.instrument_samples
                                            .iter()
                                            .find(|sample| sample.id == sample_id)
                                            .cloned()
                                    });
                                let accent = egui::Color32::from_rgb(0, 215, 230);
                                let drop_frame = egui::Frame::new()
                                    .fill(egui::Color32::TRANSPARENT)
                                    .stroke(egui::Stroke::NONE);
                                let (_, dropped_payload) =
                                    ui.dnd_drop_zone::<SidebarDragPayload, _>(drop_frame, |ui| {
                                        egui::Frame::group(ui.style())
                                            .fill(egui::Color32::from_rgb(20, 25, 32))
                                            .stroke(egui::Stroke::new(
                                                1.0,
                                                egui::Color32::from_rgb(38, 67, 78),
                                            ))
                                            .inner_margin(egui::Margin::same(12))
                                            .show(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.heading(
                                                        egui::RichText::new("AUDIO SAMPLER")
                                                            .strong()
                                                            .color(accent),
                                                    );
                                                    ui.label(
                                                        egui::RichText::new(
                                                            "PITCH-TRACKING VOICE",
                                                        )
                                                        .small()
                                                        .color(egui::Color32::from_rgb(
                                                            130, 155, 170,
                                                        )),
                                                    );
                                                });
                                                ui.label(
                                                    egui::RichText::new(
                                                        "Drop a sample here or load one, then play it across your MIDI keyboard.",
                                                    )
                                                    .small()
                                                    .color(egui::Color32::from_rgb(170, 185, 200)),
                                                );
                                                ui.add_space(10.0);
                                                sampler_wave_screen(
                                                    ui,
                                                    sample.as_ref(),
                                                    accent,
                                                    132.0,
                                                );
                                                ui.add_space(10.0);
                                                ui.horizontal_wrapped(|ui| {
                                                    if ui
                                                        .add_enabled(
                                                            self.instrument_sample_load_rx.is_none(),
                                                            egui::Button::image_and_text(
                                                                egui::Image::new(self.icons.get(crate::ui::icons::IconName::Add))
                                                                    .fit_to_exact_size(egui::vec2(14.0, 14.0)),
                                                                "Choose Audio",
                                                            )
                                                                .fill(egui::Color32::from_rgb(
                                                                    0, 105, 120,
                                                                )),
                                                        )
                                                        .clicked()
                                                    {
                                                        choose_sample = true;
                                                    }
                                                    if ui.button("Load Path").clicked() {
                                                        load_sample = true;
                                                    }
                                                    if let Some(sample) = sample.as_ref() {
                                                        ui.label(
                                                            egui::RichText::new(&sample.name)
                                                                .strong()
                                                                .color(egui::Color32::from_rgb(
                                                                    220, 230, 240,
                                                                )),
                                                        );
                                                    } else {
                                                        ui.colored_label(
                                                            egui::Color32::from_rgb(255, 185, 45),
                                                            "No sample loaded",
                                                        );
                                                    }
                                                });
                                                ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut self.instrument_sample_path_input,
                                                    )
                                                    .desired_width(ui.available_width())
                                                    .hint_text("Sample path · WAV or MP3"),
                                                );
                                            });
                                    });
                                if let Some(SidebarDragPayload::AudioSample { path, .. }) =
                                    dropped_payload.as_deref()
                                {
                                    self.instrument_sample_path_input =
                                        path.to_string_lossy().to_string();
                                    self.load_instrument_sample_from_path(pattern_id, part_idx);
                                }

                                ui.add_space(8.0);
                                ui.columns(2, |columns| {
                                    columns[0].group(|ui| {
                                        ui.label(
                                            egui::RichText::new("PLAYBACK")
                                                .small()
                                                .strong()
                                                .color(egui::Color32::from_rgb(145, 165, 185)),
                                        );
                                        ui.add_space(4.0);
                                        for mode in SamplePlaybackMode::ALL {
                                            changed |= ui
                                                .selectable_value(
                                                    &mut instrument.sample_playback_mode,
                                                    mode,
                                                    format!(
                                                        "{}  {}",
                                                        if mode == SamplePlaybackMode::OneShot {
                                                            "▶"
                                                        } else {
                                                            "■"
                                                        },
                                                        mode.label()
                                                    ),
                                                )
                                                .changed();
                                        }
                                    });
                                    columns[1].group(|ui| {
                                        ui.label(
                                            egui::RichText::new("PITCH REFERENCE")
                                                .small()
                                                .strong()
                                                .color(egui::Color32::from_rgb(145, 165, 185)),
                                        );
                                        ui.add_space(4.0);
                                        ui.label(
                                            egui::RichText::new("C4  ·  MIDI 60")
                                                .size(16.0)
                                                .strong()
                                                .color(accent),
                                        );
                                        ui.label(
                                            egui::RichText::new("Original sample pitch")
                                                .small()
                                                .color(egui::Color32::from_rgb(145, 165, 185)),
                                        );
                                    });
                                });
                                if self.instrument_sample_load_rx.is_some() {
                                    ui.add_space(6.0);
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label("Loading audio sample…");
                                    });
                                } else if sample.is_none() {
                                    ui.add_space(6.0);
                                    ui.colored_label(
                                        egui::Color32::from_rgb(255, 185, 45),
                                        "Load a WAV or MP3 to use this sampler. Notes play a preview tone until a sample is assigned.",
                                    );
                                }
                            } else if instrument.plugin == PluginKind::FluxSampler {
                                let prev_flux_id = instrument.flux_id;
                                let flux_id = self.ensure_flux_sampler(instrument);
                                if prev_flux_id != Some(flux_id) {
                                    changed = true;
                                }
                                let drop_frame = egui::Frame::new()
                                    .fill(egui::Color32::TRANSPARENT)
                                    .stroke(egui::Stroke::NONE);
                                let mut flux_output =
                                    crate::ui::widgets::flux_sampler::FluxSamplerOutput::default();
                                let (_, dropped_payload) =
                                    ui.dnd_drop_zone::<SidebarDragPayload, _>(drop_frame, |ui| {
                                        if let Some(flux) = self
                                            .flux_samplers
                                            .iter_mut()
                                            .find(|flux| flux.id == flux_id)
                                        {
                                            flux_output = show_flux_sampler_editor(
                                                ui,
                                                flux,
                                                &mut self.flux_ui_state,
                                                &mut self.instrument_sample_path_input,
                                                self.instrument_sample_load_rx.is_some(),
                                            );
                                        }
                                    });
                                if let Some(SidebarDragPayload::AudioSample { path, .. }) =
                                    dropped_payload.as_deref()
                                {
                                    self.instrument_sample_path_input =
                                        path.to_string_lossy().to_string();
                                    self.load_instrument_sample_from_path(pattern_id, part_idx);
                                }
                                if flux_output.choose_sample {
                                    choose_sample = true;
                                }
                                if flux_output.load_sample {
                                    load_sample = true;
                                }
                                if flux_output.modified {
                                    self.sync_flux_samplers_with_engine();
                                    self.mark_project_modified();
                                }
                                if let Some(slice_idx) = flux_output.audition_slice {
                                    self.sync_flux_samplers_with_engine();
                                    self.send_command(AudioCommand::PreviewFluxSlice {
                                        flux_id,
                                        slice_idx,
                                    });
                                }
                                if self.instrument_sample_load_rx.is_some() {
                                    ui.add_space(6.0);
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label("Loading audio sample…");
                                    });
                                }
                            } else {
                                // Studio Header & Global Bar
                                egui::Frame::group(ui.style())
                                    .fill(egui::Color32::from_rgb(16, 22, 30))
                                    .stroke(egui::Stroke::new(
                                        1.0,
                                        egui::Color32::from_rgb(38, 66, 82),
                                    ))
                                    .inner_margin(egui::Margin::same(10))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.heading(
                                                egui::RichText::new("OXYGEN")
                                                    .strong()
                                                    .color(egui::Color32::from_rgb(0, 215, 230)),
                                            );
                                            ui.label(
                                                egui::RichText::new("SYNTH")
                                                    .small()
                                                    .color(egui::Color32::from_rgb(135, 160, 180)),
                                            );
                                            ui.add_space(6.0);
                                            let active = instrument.synth.enabled;
                                            let pwr_fill = if active {
                                                egui::Color32::from_rgb(0, 115, 130)
                                            } else {
                                                egui::Color32::from_rgb(42, 46, 56)
                                            };
                                            let pwr_stroke = if active {
                                                egui::Color32::from_rgb(0, 215, 230)
                                            } else {
                                                egui::Color32::from_rgb(65, 70, 82)
                                            };
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        egui::RichText::new(if active {
                                                            "ACTIVE"
                                                        } else {
                                                            "BYPASS"
                                                        })
                                                        .small()
                                                        .strong()
                                                        .color(egui::Color32::WHITE),
                                                    )
                                                    .fill(pwr_fill)
                                                    .stroke(egui::Stroke::new(1.0, pwr_stroke))
                                                    .min_size(egui::vec2(64.0, 20.0)),
                                                )
                                                .clicked()
                                            {
                                                instrument.synth.enabled = !instrument.synth.enabled;
                                                changed = true;
                                            }

                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui
                                                        .add(
                                                            egui::Button::new("⟲ Reset")
                                                                .fill(egui::Color32::from_rgb(
                                                                    34, 42, 54,
                                                                )),
                                                        )
                                                        .on_hover_text("Reset OxyGen Synth to defaults")
                                                        .clicked()
                                                    {
                                                        instrument.synth =
                                                            crate::audio::synth::SynthConfig::default();
                                                        changed = true;
                                                    }
                                                },
                                            );
                                        });

                                        ui.add_space(6.0);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new("GLOBAL")
                                                    .small()
                                                    .strong()
                                                    .color(egui::Color32::from_rgb(130, 155, 180)),
                                            );
                                            ui.separator();
                                            changed |= serum_knob(
                                                ui,
                                                &mut instrument.synth.drive,
                                                0.0,
                                                1.0,
                                                "DRIVE",
                                                "",
                                                egui::Color32::from_rgb(255, 95, 80),
                                                false,
                                            );
                                            changed |= serum_knob(
                                                ui,
                                                &mut instrument.synth.glide_ms,
                                                0.0,
                                                500.0,
                                                "PORTA",
                                                "ms",
                                                egui::Color32::from_rgb(175, 120, 255),
                                                false,
                                            );
                                        });
                                    });

                                ui.add_space(4.0);

                                // 2x2 Oscillators Grid
                                ui.label(
                                    egui::RichText::new("OSCILLATORS (2x2 MATRIX)")
                                        .small()
                                        .strong()
                                        .color(egui::Color32::from_rgb(160, 180, 205)),
                                );

                                let osc_colors = [
                                    egui::Color32::from_rgb(0, 215, 230),   // Osc 1: Cyan
                                    egui::Color32::from_rgb(255, 185, 45),  // Osc 2: Amber
                                    egui::Color32::from_rgb(140, 235, 80),  // Osc 3: Neon Green
                                    egui::Color32::from_rgb(235, 90, 195),  // Bass: Magenta / Purple
                                ];

                                // Row 0: Osc 1 (left) and Osc 2 (right)
                                ui.columns(2, |cols| {
                                    for osc_idx in 0..2 {
                                        let col = &mut cols[osc_idx];
                                        let osc = &mut instrument.synth.oscillators[osc_idx];
                                        let color = osc_colors[osc_idx];
                                        egui::Frame::group(col.style())
                                            .fill(egui::Color32::from_rgb(16, 20, 28))
                                            .stroke(egui::Stroke::new(
                                                1.0,
                                                color.gamma_multiply(0.45),
                                            ))
                                            .inner_margin(egui::Margin::same(8))
                                            .show(col, |ui| {
                                            ui.set_max_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new(format!("OSC {}", osc_idx + 1))
                                                        .strong()
                                                        .color(color),
                                                );
                                                egui::ComboBox::from_id_salt((
                                                    "osc_wave_sel",
                                                    pattern_id,
                                                    part_idx,
                                                    osc_idx,
                                                ))
                                                .selected_text(osc.waveform.label())
                                                .show_ui(ui, |ui| {
                                                    for w in Waveform::ALL {
                                                        changed |= ui
                                                            .selectable_value(
                                                                &mut osc.waveform,
                                                                w,
                                                                w.label(),
                                                            )
                                                            .changed();
                                                    }
                                                });
                                            });

                                            ui.add_space(2.0);
                                            serum_wave_screen(ui, osc.waveform, color);
                                            ui.add_space(4.0);

                                            ui.horizontal_wrapped(|ui| {
                                                let mut st = osc.semitones as f32;
                                                if serum_knob(ui, &mut st, -24.0, 24.0, "PITCH", "st", color, false) {
                                                    osc.semitones = st.round() as i8;
                                                    changed = true;
                                                }
                                                changed |= serum_knob(ui, &mut osc.detune_cents, -100.0, 100.0, "FINE", "ct", color, false);
                                                changed |= serum_knob(ui, &mut osc.level, 0.0, 1.0, "LEVEL", "", color, false);

                                                let mut uv = osc.unison_voices as f32;
                                                if serum_knob(ui, &mut uv, 1.0, 4.0, "UNISON", "v", color, false) {
                                                    osc.unison_voices = uv.round().clamp(1.0, 4.0) as u8;
                                                    changed = true;
                                                }
                                            });

                                            if osc.unison_voices > 1 {
                                                ui.horizontal(|ui| {
                                                    changed |= serum_knob(ui, &mut osc.unison_detune, 0.0, 50.0, "DETUNE", "ct", color, false);
                                                    changed |= serum_knob(ui, &mut osc.stereo_spread, 0.0, 1.0, "SPREAD", "", color, false);
                                                });
                                            }
                                        });
                                    }
                                });

                                ui.add_space(4.0);

                                // Row 1: Osc 3 (left) and Bass / Sub Osc (right)
                                ui.columns(2, |cols| {
                                    // Osc 3
                                    {
                                        let osc_idx = 2;
                                        let osc = &mut instrument.synth.oscillators[osc_idx];
                                        let color = osc_colors[osc_idx];
                                        egui::Frame::group(cols[0].style())
                                            .fill(egui::Color32::from_rgb(16, 20, 28))
                                            .stroke(egui::Stroke::new(
                                                1.0,
                                                color.gamma_multiply(0.45),
                                            ))
                                            .inner_margin(egui::Margin::same(8))
                                            .show(&mut cols[0], |ui| {
                                            ui.set_max_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new(format!("OSC {}", osc_idx + 1))
                                                        .strong()
                                                        .color(color),
                                                );
                                                egui::ComboBox::from_id_salt((
                                                    "osc_wave_sel",
                                                    pattern_id,
                                                    part_idx,
                                                    osc_idx,
                                                ))
                                                .selected_text(osc.waveform.label())
                                                .show_ui(ui, |ui| {
                                                    for w in Waveform::ALL {
                                                        changed |= ui
                                                            .selectable_value(
                                                                &mut osc.waveform,
                                                                w,
                                                                w.label(),
                                                            )
                                                            .changed();
                                                    }
                                                });
                                            });

                                            ui.add_space(2.0);
                                            serum_wave_screen(ui, osc.waveform, color);
                                            ui.add_space(4.0);

                                            ui.horizontal_wrapped(|ui| {
                                                let mut st = osc.semitones as f32;
                                                if serum_knob(ui, &mut st, -24.0, 24.0, "PITCH", "st", color, false) {
                                                    osc.semitones = st.round() as i8;
                                                    changed = true;
                                                }
                                                changed |= serum_knob(ui, &mut osc.detune_cents, -100.0, 100.0, "FINE", "ct", color, false);
                                                changed |= serum_knob(ui, &mut osc.level, 0.0, 1.0, "LEVEL", "", color, false);

                                                let mut uv = osc.unison_voices as f32;
                                                if serum_knob(ui, &mut uv, 1.0, 4.0, "UNISON", "v", color, false) {
                                                    osc.unison_voices = uv.round().clamp(1.0, 4.0) as u8;
                                                    changed = true;
                                                }
                                            });

                                            if osc.unison_voices > 1 {
                                                ui.horizontal(|ui| {
                                                    changed |= serum_knob(ui, &mut osc.unison_detune, 0.0, 50.0, "DETUNE", "ct", color, false);
                                                    changed |= serum_knob(ui, &mut osc.stereo_spread, 0.0, 1.0, "SPREAD", "", color, false);
                                                });
                                            }
                                        });
                                    }

                                    // Bass / Sub Osc
                                    {
                                        let osc = &mut instrument.synth.bass;
                                        let color = osc_colors[3];
                                        egui::Frame::group(cols[1].style())
                                            .fill(egui::Color32::from_rgb(16, 20, 28))
                                            .stroke(egui::Stroke::new(
                                                1.0,
                                                color.gamma_multiply(0.45),
                                            ))
                                            .inner_margin(egui::Margin::same(8))
                                            .show(&mut cols[1], |ui| {
                                            ui.set_max_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new("SUB / BASS")
                                                        .strong()
                                                        .color(color),
                                                );
                                                egui::ComboBox::from_id_salt((
                                                    "bass_wave_sel",
                                                    pattern_id,
                                                    part_idx,
                                                ))
                                                .selected_text(osc.waveform.label())
                                                .show_ui(ui, |ui| {
                                                    for w in Waveform::ALL {
                                                        changed |= ui
                                                            .selectable_value(
                                                                &mut osc.waveform,
                                                                w,
                                                                w.label(),
                                                            )
                                                            .changed();
                                                    }
                                                });
                                            });

                                            ui.add_space(2.0);
                                            serum_wave_screen(ui, osc.waveform, color);
                                            ui.add_space(4.0);

                                            ui.horizontal_wrapped(|ui| {
                                                let mut st = osc.semitones as f32;
                                                if serum_knob(ui, &mut st, -24.0, 24.0, "PITCH", "st", color, false) {
                                                    osc.semitones = st.round() as i8;
                                                    changed = true;
                                                }
                                                changed |= serum_knob(ui, &mut osc.detune_cents, -100.0, 100.0, "FINE", "ct", color, false);
                                                changed |= serum_knob(ui, &mut osc.level, 0.0, 1.0, "LEVEL", "", color, false);

                                                let mut uv = osc.unison_voices as f32;
                                                if serum_knob(ui, &mut uv, 1.0, 4.0, "UNISON", "v", color, false) {
                                                    osc.unison_voices = uv.round().clamp(1.0, 4.0) as u8;
                                                    changed = true;
                                                }
                                            });

                                            if osc.unison_voices > 1 {
                                                ui.horizontal(|ui| {
                                                    changed |= serum_knob(ui, &mut osc.unison_detune, 0.0, 50.0, "DETUNE", "ct", color, false);
                                                    changed |= serum_knob(ui, &mut osc.stereo_spread, 0.0, 1.0, "SPREAD", "", color, false);
                                                });
                                            }
                                        });
                                    }
                                });

                                ui.add_space(6.0);

                                // Filter and Envelopes Section in Dual Columns
                                ui.columns(2, |columns| {
                                    // Left: SVF Filter with Real-time curve screen
                                    let flt_color = egui::Color32::from_rgb(255, 150, 50);
                                    egui::Frame::group(columns[0].style())
                                        .fill(egui::Color32::from_rgb(18, 20, 26))
                                        .stroke(egui::Stroke::new(
                                            1.0,
                                            flt_color.gamma_multiply(0.45),
                                        ))
                                        .inner_margin(egui::Margin::same(8))
                                        .show(&mut columns[0], |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new("SVF FILTER")
                                                    .strong()
                                                    .color(flt_color),
                                            );
                                            let flt_on = instrument.synth.filter.enabled;
                                            let flt_fill = if flt_on {
                                                flt_color.gamma_multiply(0.35)
                                            } else {
                                                egui::Color32::from_rgb(42, 46, 56)
                                            };
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        egui::RichText::new(if flt_on {
                                                            "ON"
                                                        } else {
                                                            "OFF"
                                                        })
                                                        .small()
                                                        .strong()
                                                        .color(egui::Color32::WHITE),
                                                    )
                                                    .fill(flt_fill)
                                                    .stroke(egui::Stroke::new(
                                                        1.0,
                                                        if flt_on {
                                                            flt_color
                                                        } else {
                                                            egui::Color32::from_rgb(65, 70, 82)
                                                        },
                                                    ))
                                                    .min_size(egui::vec2(42.0, 18.0)),
                                                )
                                                .clicked()
                                            {
                                                instrument.synth.filter.enabled = !flt_on;
                                                changed = true;
                                            }
                                            egui::ComboBox::from_id_salt((
                                                "filter_type_sel",
                                                pattern_id,
                                                part_idx,
                                            ))
                                            .selected_text(instrument.synth.filter.filter_type.label())
                                            .show_ui(ui, |ui| {
                                                for ft in FilterType::ALL {
                                                    changed |= ui
                                                        .selectable_value(
                                                            &mut instrument.synth.filter.filter_type,
                                                            ft,
                                                            ft.label(),
                                                        )
                                                        .changed();
                                                }
                                            });
                                        });

                                        ui.add_space(2.0);
                                        changed |= serum_filter_screen(
                                            ui,
                                            instrument.synth.filter.filter_type,
                                            &mut instrument.synth.filter.cutoff_hz,
                                            &mut instrument.synth.filter.resonance,
                                            instrument.synth.filter.enabled,
                                        );
                                        ui.add_space(4.0);

                                        let flt_color = egui::Color32::from_rgb(255, 150, 50);
                                        ui.horizontal(|ui| {
                                            changed |= serum_knob(
                                                ui,
                                                &mut instrument.synth.filter.cutoff_hz,
                                                20.0,
                                                20_000.0,
                                                "CUTOFF",
                                                "Hz",
                                                flt_color,
                                                true,
                                            );
                                            changed |= serum_knob(
                                                ui,
                                                &mut instrument.synth.filter.resonance,
                                                0.5,
                                                10.0,
                                                "RES",
                                                "",
                                                flt_color,
                                                false,
                                            );
                                            changed |= serum_knob(
                                                ui,
                                                &mut instrument.synth.filter.env_amount,
                                                -1.0,
                                                1.0,
                                                "ENV",
                                                "",
                                                flt_color,
                                                false,
                                            );
                                            changed |= serum_knob(
                                                ui,
                                                &mut instrument.synth.filter.key_tracking,
                                                0.0,
                                                1.0,
                                                "KEY",
                                                "",
                                                flt_color,
                                                false,
                                            );
                                        });
                                    });

                                    // Right: Dual ADSR Envelopes with Visual Curve screens
                                    columns[1].vertical(|ui| {
                                        let amp_color = egui::Color32::from_rgb(45, 195, 255);
                                        egui::Frame::group(ui.style())
                                            .fill(egui::Color32::from_rgb(16, 20, 28))
                                            .stroke(egui::Stroke::new(
                                                1.0,
                                                amp_color.gamma_multiply(0.45),
                                            ))
                                            .inner_margin(egui::Margin::same(8))
                                            .show(ui, |ui| {
                                            serum_adsr_screen(
                                                ui,
                                                &mut instrument.synth.amp_adsr,
                                                amp_color,
                                                "ENV 1 (AMP)",
                                            );
                                            ui.horizontal(|ui| {
                                                changed |= serum_knob(ui, &mut instrument.synth.amp_adsr.attack_ms, 0.5, 5000.0, "ATTACK", "ms", amp_color, true);
                                                changed |= serum_knob(ui, &mut instrument.synth.amp_adsr.decay_ms, 1.0, 5000.0, "DECAY", "ms", amp_color, true);
                                                changed |= serum_knob(ui, &mut instrument.synth.amp_adsr.sustain, 0.0, 1.0, "SUSTAIN", "", amp_color, false);
                                                changed |= serum_knob(ui, &mut instrument.synth.amp_adsr.release_ms, 1.0, 5000.0, "RELEASE", "ms", amp_color, true);
                                            });
                                        });

                                        ui.group(|ui| {
                                            let flt_env_color = egui::Color32::from_rgb(255, 180, 50);
                                            serum_adsr_screen(
                                                ui,
                                                &mut instrument.synth.filter_adsr,
                                                flt_env_color,
                                                "ENV 2 (FILTER)",
                                            );
                                            ui.horizontal(|ui| {
                                                changed |= serum_knob(ui, &mut instrument.synth.filter_adsr.attack_ms, 0.5, 5000.0, "ATTACK", "ms", flt_env_color, true);
                                                changed |= serum_knob(ui, &mut instrument.synth.filter_adsr.decay_ms, 1.0, 5000.0, "DECAY", "ms", flt_env_color, true);
                                                changed |= serum_knob(ui, &mut instrument.synth.filter_adsr.sustain, 0.0, 1.0, "SUSTAIN", "", flt_env_color, false);
                                                changed |= serum_knob(ui, &mut instrument.synth.filter_adsr.release_ms, 1.0, 5000.0, "RELEASE", "ms", flt_env_color, true);
                                            });
                                        });
                                    });
                                });
                            }
                            });
                        });
                    if changed {
                        instrument.synth.sanitize();
                        if let Some(part) = self
                            .patterns
                            .iter_mut()
                            .find(|pattern| pattern.id == pattern_id)
                            .and_then(|pattern| pattern.parts.get_mut(part_idx))
                        {
                            part.instrument = *instrument;
                            self.sync_pattern_arrangement_with_engine();
                            self.mark_project_modified();
                        }
                    }
                    if choose_sample {
                        self.open_instrument_sample_dialog(frame, pattern_id, part_idx);
                    }
                    if load_sample {
                        self.load_instrument_sample_from_path(pattern_id, part_idx);
                    }
                    if !editor_open {
                        self.plugin_editor_part = None;
                    }
                } else {
                    self.plugin_editor_part = None;
                }
            }

            // 3. PIANO ROLL SECTION
            if self.active_view == ActiveView::PianoRoll {
                ui.group(|ui| {
                    let mut active_clip_changed = false;
                    // MIDI Toolbar
                    ui.horizontal_wrapped(|ui| {
                        let editor_title = self
                            .editing_pattern_id
                            .and_then(|id| self.patterns.iter().find(|pattern| pattern.id == id))
                            .and_then(|pattern| {
                                pattern.parts.get(self.editing_pattern_part_idx).map(|part| {
                                    format!("Piano Roll · {} / {}", pattern.name, part.midi_clip.name)
                                })
                            })
                            .unwrap_or_else(|| "MIDI Clip Editor".to_string());
                        ui.heading(editor_title);
                        if let Some(pattern_id) = self.editing_pattern_id {
                            if ui.button("Playlist").clicked() {
                                self.active_view = ActiveView::Arrangement;
                            }
                            let editor_button = if matches!(
                                self.patterns
                                    .iter()
                                    .find(|pattern| Some(pattern.id) == self.editing_pattern_id)
                                    .and_then(|pattern| {
                                        pattern.parts.get(self.editing_pattern_part_idx)
                                    })
                                    .map(|part| part.instrument.plugin),
                                Some(
                                    PluginKind::ExternalVst2(_)
                                        | PluginKind::ExternalVst3(_)
                                        | PluginKind::ExternalClap(_)
                                )
                            ) {
                                "Open Plugin Editor"
                            } else {
                                "Instrument Settings"
                            };
                            if ui.button(editor_button).clicked() {
                                self.plugin_editor_part =
                                    Some((pattern_id, self.editing_pattern_part_idx));
                            }
                        }
                        if let Some(pattern_id) = self.editing_pattern_id {
                            let parts = self
                                .patterns
                                .iter()
                                .find(|pattern| pattern.id == pattern_id)
                                .map(|pattern| {
                                    pattern
                                        .parts
                                        .iter()
                                        .enumerate()
                                        .map(|(index, part)| {
                                            (
                                                index,
                                                format!("{} · {}", part.midi_clip.name, self.tracks[part.track_idx].name),
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default();
                            let mut selected_part_idx = self.editing_pattern_part_idx;
                            egui::ComboBox::from_id_salt("piano_roll_pattern_part")
                                .selected_text(
                                    parts
                                        .iter()
                                        .find(|(index, _)| *index == selected_part_idx)
                                        .map(|(_, label)| label.as_str())
                                        .unwrap_or("MIDI pattern"),
                                )
                                .show_ui(ui, |ui| {
                                    for (index, label) in &parts {
                                        ui.selectable_value(
                                            &mut selected_part_idx,
                                            *index,
                                            label,
                                        );
                                    }
                                });
                            if selected_part_idx != self.editing_pattern_part_idx {
                                self.select_pattern_part(pattern_id, selected_part_idx);
                            }
                        }
                        ui.separator();
                        if ui.button("Import MIDI...").clicked() {
                            self.open_midi_dialog(frame);
                        }
                        if ui.button("Export MIDI...").clicked() {
                            self.export_midi_dialog(frame);
                        }
                        ui.separator();
                        ui.label(
                            egui::RichText::new(
                                "Double-click to add · drag to select · Ctrl/Cmd+A select all · Del delete · Esc clear · Ctrl+Scroll zoom · Ctrl+C/V copy/paste · Ctrl+B duplicate bar",
                            )
                            .small()
                            .color(egui::Color32::from_rgb(130, 155, 175)),
                        );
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
                                active_clip_changed = true;
                            }
                        }

                        ui.separator();

                        // Quantize Button
                        let quantize_handle = self.icons.get(crate::ui::icons::IconName::Quantize);
                        if ui
                            .add(egui::Button::image_and_text(
                                egui::Image::new(quantize_handle)
                                    .fit_to_exact_size(egui::vec2(14.0, 14.0)),
                                "Quantize",
                            ))
                            .clicked()
                        {
                            let grid = self.piano_roll_state.snap_grid;
                            self.active_midi_clip.quantize(grid);
                            active_clip_changed = true;
                            self.midi_status_message =
                                Some(format!("Quantized notes to {} beat grid.", grid));
                        }

                        // Transpose Buttons
                        if ui.button("▼ -1 Oct").clicked() {
                            self.active_midi_clip.transpose(-12);
                            active_clip_changed = true;
                            self.midi_status_message =
                                Some("Transposed -1 Octave (-12 st).".to_string());
                        }
                        if ui.button("▽ -1 St").clicked() {
                            self.active_midi_clip.transpose(-1);
                            active_clip_changed = true;
                        }
                        if ui.button("△ +1 St").clicked() {
                            self.active_midi_clip.transpose(1);
                            active_clip_changed = true;
                        }
                        if ui.button("▲ +1 Oct").clicked() {
                            self.active_midi_clip.transpose(12);
                            active_clip_changed = true;
                            self.midi_status_message =
                                Some("Transposed +1 Octave (+12 st).".to_string());
                        }

                        // Duplicate & Reset Actions
                        ui.separator();
                        if ui.button("⎘ 2x Loop").clicked() {
                            self.active_midi_clip.duplicate_loop();
                            active_clip_changed = true;
                            self.midi_status_message = Some("Duplicated loop length.".to_string());
                        }
                        if ui.button("Clear").clicked() {
                            self.active_midi_clip.clear();
                            active_clip_changed = true;
                            self.midi_status_message = Some("Cleared all notes.".to_string());
                        }

                        ui.separator();
                        ui.label(format!("Notes: {}", self.active_midi_clip.notes.len()));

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

                    if out.clip_modified {
                        active_clip_changed = true;
                    }
                    if active_clip_changed {
                        self.commit_active_midi_clip();
                    }
                });

                ui.add_space(4.0);
            }

            // 4. MIXER CONSOLE SECTION (Phase 7: Full Multi-Track Mixer)
            if self.active_view == ActiveView::Mixer {
                ui.group(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                        ui.heading("Multi-Track Mixer Console");
                        ui.separator();
                        ui.label(
                            egui::RichText::new(
                                "Up to 16 tracks · Stereo pan · Mute / Solo · LED meters",
                            )
                            .small()
                            .color(egui::Color32::from_rgb(160, 200, 220)),
                        );
                    });
                    if let Some(message) = &self.mixer_status_message {
                        ui.label(
                            egui::RichText::new(message)
                                .small()
                                .color(egui::Color32::from_rgb(160, 220, 190)),
                        );
                    }

                    ui.add_space(3.0);

                    let action = MixerConsole::new(
                        &self.tracks,
                        &mut self.track_strips,
                        &mut self.track_effects,
                        &mut self.master_effects,
                        &self.plugin_manager,
                        &mut self.volume,
                        self.meter_l,
                        self.meter_r,
                        &mut self.muted,
                        &mut self.selected_mixer_track_idx,
                        &mut self.mixer_track_count,
                    )
                    .show(ui);

                    // Process Mixer User Interactions
                    if action.add_track {
                        let new_track_idx = self.mixer_track_count;
                        if new_track_idx < MAX_TRACKS {
                            self.tracks[new_track_idx] =
                                TrackMetadata::for_index(new_track_idx);
                            self.track_strips[new_track_idx] = TrackChannelStrip::default();
                            self.track_effects[new_track_idx] = TrackEffectsConfig::default();
                            self.mixer_track_count += 1;
                            self.selected_mixer_track_idx = new_track_idx;
                            self.send_command(AudioCommand::SetTrackVolume {
                                track_idx: new_track_idx,
                                volume: self.track_strips[new_track_idx].volume,
                            });
                            self.send_command(AudioCommand::SetTrackPan {
                                track_idx: new_track_idx,
                                pan: self.track_strips[new_track_idx].pan,
                            });
                            self.send_command(AudioCommand::SetTrackEffects {
                                track_idx: new_track_idx,
                                config: self.track_effects[new_track_idx],
                            });
                            self.mark_project_modified();
                        }
                    }
                    if let Some((idx, vol)) = action.volume_changed {
                        self.send_command(AudioCommand::SetTrackVolume {
                            track_idx: idx,
                            volume: vol,
                        });
                        self.persist_settings();
                    }
                    if let Some((idx, pan)) = action.pan_changed {
                        self.send_command(AudioCommand::SetTrackPan {
                            track_idx: idx,
                            pan,
                        });
                        self.persist_settings();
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
                    if let Some(config) = action.master_effects_changed {
                        self.send_command(AudioCommand::SetMasterEffects(config));
                        self.mark_project_modified();
                    }
                    if let Some(m_vol) = action.master_volume_changed {
                        self.send_command(AudioCommand::SetVolume(m_vol));
                        self.persist_settings();
                    }
                    if let Some(m_muted) = action.master_mute_toggled {
                        self.send_command(AudioCommand::Mute(m_muted));
                        self.mark_project_modified();
                    }
                    if let Some(target) = action.open_effects_for_track {
                        self.effect_picker_target = Some(target);
                        self.effect_picker_selection = EffectPluginKind::OxideLimiter;
                    }
                    if let Some(target) = action.open_effect_editor {
                        self.effect_editor_target = Some(target);
                    }
                    if let Some((track_idx, kind)) = action.dropped_effect {
                        let (already_added, rack_full, config) = {
                            let effects = &mut self.track_effects[track_idx];
                            if effects.has_plugin(kind) {
                                (true, false, None)
                            } else if effects.added_plugins().len() >= 5 {
                                (false, true, None)
                            } else {
                                effects.add_plugin(kind);
                                (false, false, Some(*effects))
                            }
                        };
                        if already_added {
                            self.mixer_status_message = Some(format!(
                                "{} is already on Track {}.",
                                kind.label(),
                                track_idx + 1
                            ));
                        } else if rack_full {
                            self.mixer_status_message = Some(format!(
                                "Track {} effect rack is full (maximum 5 effects).",
                                track_idx + 1
                            ));
                        } else if let Some(config) = config {
                            self.send_command(AudioCommand::SetTrackEffects {
                                track_idx,
                                config,
                            });
                            self.mark_project_modified();
                            self.mixer_status_message = Some(format!(
                                "Added {} to Track {}.",
                                kind.label(),
                                track_idx + 1
                            ));
                        }
                    }
                    if let Some((track_idx, slot_id)) = action.dropped_external_plugin {
                        match self.plugin_manager.set_track(slot_id, Some(track_idx)) {
                            Ok(()) => {
                                let plugin_name = self
                                    .plugin_manager
                                    .list_slots()
                                    .into_iter()
                                    .find(|(id, _, _, _)| *id == slot_id)
                                    .map(|(_, descriptor, _, _)| descriptor.name)
                                    .unwrap_or_else(|| "External plugin".into());
                                self.mixer_status_message = Some(format!(
                                    "Added {plugin_name} to Track {}.",
                                    track_idx + 1
                                ));
                                self.mark_project_modified();
                            }
                            Err(error) => {
                                self.mixer_status_message =
                                    Some(format!("Could not add external plugin: {error}"));
                            }
                        }
                    }
                    if let Some(slot_id) = action.open_external_plugin_editor {
                        self.vst_editor_target = Some(slot_id);
                    }
                });

                ui.add_space(4.0);
            }

            // 5. TIMELINE & AUDIO CLIP SECTION
            if self.active_view == ActiveView::Timeline {
                ui.group(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                        ui.heading("Audio Clip Timeline");
                        if ui.button("Open Audio File...").clicked() {
                            self.open_audio_dialog(frame);
                        }
                        if ui.button("✖ Clear Clip").clicked() {
                            self.active_clip = None;
                            self.audio_selection = None;
                            self.audio_selection_anchor = None;
                            self.send_command(AudioCommand::UnloadClip);
                            self.clip_status_message = Some("Clip unloaded.".to_string());
                            self.mark_project_modified();
                        }
                    });

                    // Path input
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                        ui.label("Path / Drag & Drop:");
                        let path_width = ui.available_width().clamp(140.0, 340.0);
                        let text_edit = egui::TextEdit::singleline(&mut self.path_input)
                            .hint_text("/path/to/audio.wav or .mp3 (or drag file here)")
                            .desired_width(path_width);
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
                                self.load_audio_from_path(PathBuf::from(expanded));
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
                    if self.active_clip.is_some()
                        && ui.button("Add Loaded Audio to Playlist at Playhead").clicked()
                    {
                        self.place_active_audio_in_playlist();
                    }

                    let mut trim_selection = false;
                    let mut chop_selection = false;
                    if let Some(clip) = &self.active_clip {
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    self.audio_selection.is_some(),
                                    egui::Button::new("Trim to Selection"),
                                )
                                .clicked()
                            {
                                trim_selection = true;
                            }
                            ui.label("Chop selection into");
                            ui.add(
                                egui::DragValue::new(&mut self.audio_chop_slices)
                                    .range(2..=32)
                                    .suffix(" slices"),
                            );
                            if ui
                                .add_enabled(
                                    self.audio_selection.is_some() && clip.frames >= 2,
                                    egui::Button::new("Add Chops to Playlist"),
                                )
                                .clicked()
                            {
                                chop_selection = true;
                            }
                            if self.audio_selection.is_some()
                                && ui.small_button("Clear Selection").clicked()
                            {
                                self.audio_selection = None;
                                self.audio_selection_anchor = None;
                            }
                        });
                        if let Some((start_frame, end_frame)) = self.audio_selection {
                            ui.label(format!(
                                "Selected: {:.2}s – {:.2}s",
                                start_frame as f64 / clip.sample_rate as f64,
                                end_frame as f64 / clip.sample_rate as f64
                            ));
                        } else {
                            ui.label("Drag across the waveform to select a range.");
                        }
                    }
                    if trim_selection {
                        self.trim_active_audio_to_selection();
                    } else if chop_selection {
                        self.chop_active_audio_selection();
                    }

                    // Render Timeline Waveform with Musical Clock Grid
                    if let Some(clip) = &self.active_clip {
                        let (_, seek_target, selection, selection_anchor) =
                            TimelineView::new(clip, self.telemetry.playhead_frame)
                                .clock(&self.clock)
                                .height(110.0)
                                .selection(self.audio_selection, self.audio_selection_anchor)
                                .show(ui);

                        self.audio_selection = selection;
                        self.audio_selection_anchor = selection_anchor;
                        if let Some(target_frame) = seek_target {
                            self.send_command(AudioCommand::Seek(target_frame));
                            self.mark_project_modified();
                        }
                    } else {
                        ui.vertical_centered(|ui| {
                            ui.add_space(25.0);
                            ui.label("No audio clip loaded. Open or drop a WAV/MP3 file, or enter its path.");
                            ui.add_space(25.0);
                        });
                    }
                });

                ui.add_space(4.0);
            }

            // 7. SETTINGS SECTION
            if self.active_view == ActiveView::Settings {
                ui.group(|ui| {
                    ui.horizontal(|ui| {
                        self.icons.show(ui, crate::ui::icons::IconName::Settings);
                        ui.heading("Settings");
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    {
                        ui.horizontal(|ui| {
                            self.icons.show(ui, crate::ui::icons::IconName::Volume);
                            ui.label(egui::RichText::new("Audio").strong().size(16.0));
                        });
                        ui.add_space(4.0);
                        let previous_input = self.settings.audio_input_device.clone();
                        let previous_output = self.settings.audio_output_device.clone();
                        let mut input_choice = previous_input.clone();
                        let mut output_choice = previous_output.clone();
                        ui.horizontal(|ui| {
                            ui.label("Audio Input");
                            egui::ComboBox::from_id_salt("settings_audio_input")
                                .selected_text(
                                    input_choice
                                        .as_deref()
                                        .unwrap_or("Default / None"),
                                )
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut input_choice,
                                        None,
                                        "Default / None",
                                    );
                                    for device in &self.audio_input_devices {
                                        ui.selectable_value(
                                            &mut input_choice,
                                            Some(device.clone()),
                                            device,
                                        );
                                    }
                                });
                        });
                        ui.horizontal(|ui| {
                            ui.label("Audio Output");
                            egui::ComboBox::from_id_salt("settings_audio_output")
                                .selected_text(
                                    output_choice
                                        .as_deref()
                                        .unwrap_or("System Default"),
                                )
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut output_choice,
                                        None,
                                        "System Default",
                                    );
                                    for device in &self.audio_output_devices {
                                        ui.selectable_value(
                                            &mut output_choice,
                                            Some(device.clone()),
                                            device,
                                        );
                                    }
                                });
                        });
                        if self.audio_input_devices.is_empty() {
                            ui.label(
                                egui::RichText::new("No audio input devices are available.")
                                    .small()
                                    .color(egui::Color32::GRAY),
                            );
                        }
                        if self.audio_output_devices.is_empty() {
                            ui.label(
                                egui::RichText::new("No audio output devices are available.")
                                    .small()
                                    .color(egui::Color32::GRAY),
                            );
                        }
                        ui.label(
                            egui::RichText::new(
                                "The selected input is opened for capture; recording is not currently implemented.",
                            )
                            .small()
                            .color(egui::Color32::GRAY),
                        );
                        if input_choice != previous_input || output_choice != previous_output {
                            self.select_audio_devices(input_choice, output_choice);
                        }
                        if let Some(status) = &self.audio_device_status {
                            ui.colored_label(egui::Color32::from_rgb(145, 205, 215), status);
                        }
                        if let Some(error) = &self.engine_error {
                            ui.colored_label(egui::Color32::LIGHT_RED, error);
                        }
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    // VST Plugin Custom Paths
                    {
                        ui.horizontal(|ui| {
                            self.icons.show(ui, crate::ui::icons::IconName::ExternalPlugin);
                            ui.label(egui::RichText::new("VST Plugin Search Paths").strong().size(16.0));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let scan_handle = self.icons.get(crate::ui::icons::IconName::ScanPlugins);
                                if ui.add(egui::Button::image_and_text(
                                    egui::Image::new(scan_handle).fit_to_exact_size(egui::vec2(14.0, 14.0)),
                                    "Scan Plugins",
                                )).clicked() {
                                    self.plugin_scanner.custom_paths = self.settings.vst_custom_paths.clone();
                                    let found = self.plugin_scanner.scan();
                                    self.plugin_manager_status = Some(format!("Found {} plugins in system and custom paths.", found.len()));
                                }
                                let add_folder_handle = self.icons.get(crate::ui::icons::IconName::Add);
                                if ui
                                    .add(egui::Button::image_and_text(
                                        egui::Image::new(add_folder_handle)
                                            .fit_to_exact_size(egui::vec2(14.0, 14.0)),
                                        "Add Folder",
                                    ))
                                    .clicked()
                                {
                                    if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                        self.settings.vst_custom_paths.push(folder);
                                        self.save_settings();
                                    }
                                }
                            });
                        });
                        ui.add_space(4.0);
                        if self.settings.vst_custom_paths.is_empty() {
                            ui.label(egui::RichText::new("No custom VST search paths configured. Click 'Add Folder' to add one.")
                                .small()
                                .color(egui::Color32::GRAY));
                        } else {
                            egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
                                let mut to_remove = None;
                                for (idx, path) in self.settings.vst_custom_paths.iter().enumerate() {
                                    ui.horizontal(|ui| {
                                        ui.label(format!("{}", idx + 1));
                                        ui.label(egui::RichText::new(path.display().to_string()).small().monospace());
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            let remove_handle = self.icons.get(crate::ui::icons::IconName::Remove);
                                            if ui.add(egui::Button::image_and_text(
                                                egui::Image::new(remove_handle).fit_to_exact_size(egui::vec2(14.0, 14.0)),
                                                "Remove",
                                            ).small()).clicked() {
                                                to_remove = Some(idx);
                                            }
                                            let open_handle = self.icons.get(crate::ui::icons::IconName::OpenFolder);
                                            if ui.add(egui::Button::image_and_text(
                                                egui::Image::new(open_handle).fit_to_exact_size(egui::vec2(14.0, 14.0)),
                                                "Open",
                                            ).small()).clicked() {
                                                let _ = std::process::Command::new("xdg-open").arg(path).spawn();
                                            }
                                        });
                                    });
                                }
                                if let Some(idx) = to_remove {
                                    self.settings.vst_custom_paths.remove(idx);
                                    self.save_settings();
                                }
                            });
                        }
                    }

                    // Scan status
                    if let Some(status) = &self.plugin_manager_status {
                        ui.colored_label(egui::Color32::from_rgb(120, 215, 230), status);
                        ui.add_space(4.0);
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    // Drumkit/Sample Custom Paths
                    {
                        ui.horizontal(|ui| {
                            self.icons.show(ui, crate::ui::icons::IconName::Folder);
                            ui.label(egui::RichText::new("Drumkit / Sample Search Paths").strong().size(16.0));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let add_folder_handle = self.icons.get(crate::ui::icons::IconName::Add);
                                if ui
                                    .add(egui::Button::image_and_text(
                                        egui::Image::new(add_folder_handle)
                                            .fit_to_exact_size(egui::vec2(14.0, 14.0)),
                                        "Add Folder",
                                    ))
                                    .clicked()
                                {
                                    if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                        self.settings.drumkit_custom_paths.push(folder);
                                        self.save_settings();
                                    }
                                }
                            });
                        });
                        ui.add_space(4.0);
                        if self.settings.drumkit_custom_paths.is_empty() {
                            ui.label(egui::RichText::new("No custom drumkit search paths configured. Click 'Add Folder' to add one.")
                                .small()
                                .color(egui::Color32::GRAY));
                        } else {
                            egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
                                let mut to_remove = None;
                                for (idx, path) in self.settings.drumkit_custom_paths.iter().enumerate() {
                                    ui.horizontal(|ui| {
                                        ui.label(format!("{}", idx + 1));
                                        ui.label(egui::RichText::new(path.display().to_string()).small().monospace());
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            let remove_handle = self.icons.get(crate::ui::icons::IconName::Remove);
                                            if ui.add(egui::Button::image_and_text(
                                                egui::Image::new(remove_handle).fit_to_exact_size(egui::vec2(14.0, 14.0)),
                                                "Remove",
                                            ).small()).clicked() {
                                                to_remove = Some(idx);
                                            }
                                            let open_handle = self.icons.get(crate::ui::icons::IconName::OpenFolder);
                                            if ui.add(egui::Button::image_and_text(
                                                egui::Image::new(open_handle).fit_to_exact_size(egui::vec2(14.0, 14.0)),
                                                "Open",
                                            ).small()).clicked() {
                                                let _ = std::process::Command::new("xdg-open").arg(path).spawn();
                                            }
                                        });
                                    });
                                }
                                if let Some(idx) = to_remove {
                                    self.settings.drumkit_custom_paths.remove(idx);
                                    self.save_settings();
                                }
                            });
                        }
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    ui.horizontal(|ui| {
                        self.icons.show(ui, crate::ui::icons::IconName::KeyboardShortcuts);
                        ui.collapsing("Shortcuts", |ui| {
                        ui.label(
                            egui::RichText::new("Piano Roll")
                                .strong()
                                .color(egui::Color32::from_rgb(0, 195, 215)),
                        );
                        egui::Grid::new("settings_shortcuts_grid")
                            .num_columns(2)
                            .spacing(egui::vec2(18.0, 6.0))
                            .show(ui, |ui| {
                                for (shortcut, action) in [
                                    ("Double-click", "Add a note"),
                                    ("Drag empty space", "Select notes"),
                                    ("Drag selected note", "Move selected notes together"),
                                    ("Ctrl + C", "Copy selected notes or selected bars"),
                                    ("Ctrl + V", "Paste at the cursor"),
                                    ("Ctrl + B", "Duplicate the selected bar or notes"),
                                    ("Key mapping button", "Toggle PC/laptop keyboard MIDI input"),
                                    ("Z-M (sharps: S,D,G,H,J)", "Play lower octave on virtual keyboard"),
                                    ("Q-U (sharps: 2,3,5,6,7)", "Play upper octave on virtual keyboard"),
                                    ("Right-click timer", "Switch readout between B:S:T and M:S:CS"),
                                ] {
                                    ui.label(
                                        egui::RichText::new(shortcut)
                                            .monospace()
                                            .color(egui::Color32::from_rgb(190, 210, 225)),
                                    );
                                    ui.label(action);
                                    ui.end_row();
                                }
                            });
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new("Shortcut editing is not available yet.")
                                .small()
                                .color(egui::Color32::GRAY),
                        );
                    });
                    });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    // Info
                    ui.collapsing("About", |ui| {
                        ui.label("Oxide DAW v0.1.0");
                        ui.label("A learning-oriented Digital Audio Workstation built from scratch in Rust");
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("Repository:");
                            ui.hyperlink_to("https://github.com/zxma-25/RustyDAW", "https://github.com/zxma-25/RustyDAW");
                        });
                        ui.horizontal(|ui| {
                            ui.label("License:");
                            ui.label("MIT OR Apache-2.0");
                        });
                    });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    {
                        ui.horizontal(|ui| {
                            self.icons.show(ui, crate::ui::icons::IconName::Updates);
                            ui.label(
                                egui::RichText::new("Updates")
                                    .strong()
                                    .size(16.0),
                            );
                            if ui
                                .add_enabled(
                                    self.update_check_rx.is_none()
                                        && self.update_install_rx.is_none(),
                                    egui::Button::new("Check for Updates"),
                                )
                                .clicked()
                            {
                                self.update_notification = None;
                                self.start_update_check();
                            }
                        });
                        ui.label(format!("Current version: {}", env!("CARGO_PKG_VERSION")));
                        ui.label(&self.update_check_status);
                        if self.update_install_rx.is_some() {
                            ui.add(
                                egui::ProgressBar::new(0.0)
                                    .animate(true)
                                    .text("Downloading & verifying update…")
                                    .desired_width(260.0),
                            );
                        }
                        if let Some(release) = self.update_notification.clone() {
                            ui.horizontal(|ui| {
                                if release.has_install_asset() && update::can_install_update() {
                                    if ui
                                        .add_enabled(
                                            self.update_install_rx.is_none(),
                                            egui::Button::new(format!(
                                                "Update to {}",
                                                release.version
                                            )),
                                        )
                                        .clicked()
                                    {
                                        self.start_update_install(release.clone());
                                    }
                                }
                                if ui.button("View Release").clicked() {
                                    ui.ctx()
                                        .open_url(egui::OpenUrl::new_tab(&release.page_url));
                                }
                            });
                            if !update::can_install_update() {
                                ui.label(
                                    egui::RichText::new(
                                        "Install the per-user version to enable in-app updates.",
                                    )
                                    .small()
                                    .color(egui::Color32::GRAY),
                                );
                            }
                        }
                        ui.label(
                            egui::RichText::new(
                                "Updates are downloaded from public GitHub release assets and verified before installation.",
                            )
                            .small()
                            .color(egui::Color32::GRAY),
                        );
                    }
                });

                ui.add_space(4.0);
            }



                });
                });
            // 6. External Plugin Editors
            let mut editor_closed_by_user = false;
            if let Some((slot_id, editor_window)) = self.vst3_editor_window.as_ref() {
                ui.ctx()
                    .request_repaint_after(Duration::from_millis(16));
                if let Err(error) = editor_window.service_platform_events() {
                    self.plugin_manager_status =
                        Some(format!("VST3 editor event error: {error}"));
                }
                if let Err(error) = self.plugin_manager.service_plugin_ui(*slot_id) {
                    self.plugin_manager_status =
                        Some(format!("VST3 plugin UI event error: {error}"));
                }
                editor_closed_by_user = editor_window.closed_by_user();
            }
            if editor_closed_by_user {
                self.vst3_editor_window = None;
                self.plugin_editor_part = None;
            }

            if let Some(target_slot_id) = self.vst_editor_target {
                let descriptor = self
                    .plugin_manager
                    .list_slots()
                    .into_iter()
                    .find(|(slot_id, _, _, _)| *slot_id == target_slot_id)
                    .map(|(_, descriptor, _, _)| descriptor);
                let is_vst3 = descriptor.as_ref().is_some_and(|descriptor| {
                    descriptor.format == crate::audio::vst_host::PluginFormat::Vst3
                });
                match descriptor {
                    Some(descriptor)
                        if descriptor.format == crate::audio::vst_host::PluginFormat::Vst3 =>
                    {
                        let already_open = self
                            .vst3_editor_window
                            .as_ref()
                            .is_some_and(|(slot_id, _)| *slot_id == target_slot_id);
                        if !already_open {
                            self.vst3_editor_window = None;
                            match self.plugin_manager.vst3_plugin_handle(target_slot_id) {
                                Ok(plugin) => {
                                    let mut editor =
                                        vst3_host::PluginWindow::new(plugin);
                                    match editor.open() {
                                        Ok(()) => {
                                            self.plugin_manager_status = Some(format!(
                                                "Opened native editor for {}.",
                                                descriptor.name
                                            ));
                                            self.vst3_editor_window =
                                                Some((target_slot_id, editor));
                                        }
                                        Err(error) => {
                                            let message = format!(
                                                "Could not open native editor for {}: {error}",
                                                descriptor.name
                                            );
                                            self.plugin_manager_status = Some(message.clone());
                                            self.pattern_status_message = Some(message);
                                        }
                                    }
                                }
                                Err(error) => {
                                    let message = format!(
                                        "Could not open native VST3 editor: {error}"
                                    );
                                    self.plugin_manager_status = Some(message.clone());
                                    self.pattern_status_message = Some(message);
                                }
                            }
                        }
                    }
                    Some(descriptor) => {
                        let mut open = true;
                        egui::Window::new(format!(
                            "{} · {} Controls",
                            descriptor.name,
                            descriptor.format.label()
                        ))
                        .open(&mut open)
                        .default_size(egui::vec2(380.0, 320.0))
                        .resizable(true)
                        .show(ui.ctx(), |ui| {
                            render_external_plugin_controls(
                                ui,
                                &self.plugin_manager,
                                target_slot_id,
                            );
                        });
                        if !open {
                            self.vst_editor_target = None;
                        }
                    }
                    None => {
                        self.vst_editor_target = None;
                        self.pattern_status_message =
                            Some("That external plugin is no longer loaded.".into());
                    }
                }
                if is_vst3 {
                    self.vst_editor_target = None;
                }
            }

        if self.pending_project_open.is_some() {
            let mut window_open = true;
            let mut discard_and_open = false;
            let mut cancel = false;
            egui::Window::new("Discard Unsaved Changes?")
                .collapsible(false)
                .resizable(false)
                .open(&mut window_open)
                .show(ui.ctx(), |ui| {
                    let is_new_project = matches!(
                        self.pending_project_open,
                        Some(PendingProjectOpen::NewProject)
                    );
                    ui.label(if is_new_project {
                        "Starting a new project will replace the current session."
                    } else {
                        "Opening another project will replace the current session."
                    });
                    ui.horizontal(|ui| {
                        if ui
                            .button(if is_new_project {
                                "Discard and New"
                            } else {
                                "Discard and Open"
                            })
                            .clicked()
                        {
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
                    Some(PendingProjectOpen::NewProject) => self.new_project(),
                    None => {}
                }
            } else if cancel || !window_open {
                self.pending_project_open = None;
                self.project_status_message = Some("Unsaved changes · Ctrl+S to save".to_string());
            }
        }

        if self.update_check_rx.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        if self.has_pending_file_operation() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }

        if let Some(release) = self.update_notification.clone() {
            let mut dismiss = false;
            egui::Window::new("Oxide update available")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 48.0))
                .show(ui.ctx(), |ui| {
                    ui.label(format!(
                        "Oxide {} is available (you have {}).",
                        release.version,
                        env!("CARGO_PKG_VERSION")
                    ));
                    ui.horizontal(|ui| {
                        if release.has_install_asset() && update::can_install_update() {
                            if ui
                                .add_enabled(
                                    self.update_install_rx.is_none(),
                                    egui::Button::new("Update now"),
                                )
                                .clicked()
                            {
                                self.start_update_install(release.clone());
                                dismiss = true;
                            }
                        }
                        if ui.button("View Release").clicked() {
                            ui.ctx()
                                .open_url(egui::OpenUrl::new_tab(&release.page_url));
                            dismiss = true;
                        }
                        if ui.button("Later").clicked() {
                            dismiss = true;
                        }
                    });
                });
            if dismiss {
                self.update_notification = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{is_supported_audio_file, read_drumkit_dir};
    use std::fs;
    use std::path::PathBuf;

    struct TempDirGuard(PathBuf);

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn read_drumkit_dir_lists_subfolders_and_supported_audio_sorted() {
        let base = std::env::temp_dir().join(format!(
            "efame_drumkit_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(base.join("Snares")).unwrap();
        fs::create_dir_all(base.join("kicks")).unwrap();
        fs::create_dir_all(base.join(".hidden_dir")).unwrap();
        let _guard = TempDirGuard(base.clone());

        fs::write(base.join("root_clap.WAV"), b"").unwrap();
        fs::write(base.join("root_hat.mp3"), b"").unwrap();
        fs::write(base.join("notes.txt"), b"").unwrap();
        fs::write(base.join(".hidden.wav"), b"").unwrap();
        fs::write(base.join("Snares").join("snare_01.wav"), b"").unwrap();

        assert!(is_supported_audio_file(&base.join("root_clap.WAV")));
        assert!(is_supported_audio_file(&base.join("root_hat.mp3")));
        assert!(!is_supported_audio_file(&base.join("notes.txt")));
        assert!(!is_supported_audio_file(&base.join("Snares")));

        let (subfolders, audio_files) = read_drumkit_dir(&base).unwrap();
        let subfolder_names: Vec<_> = subfolders
            .iter()
            .filter_map(|p| p.file_name()?.to_str())
            .collect();
        let audio_names: Vec<_> = audio_files
            .iter()
            .filter_map(|p| p.file_name()?.to_str())
            .collect();

        assert_eq!(subfolder_names, vec!["kicks", "Snares"]);
        assert_eq!(audio_names, vec!["root_clap.WAV", "root_hat.mp3"]);

        let (snare_subfolders, snare_files) = read_drumkit_dir(&base.join("Snares")).unwrap();
        assert!(snare_subfolders.is_empty());
        assert_eq!(
            snare_files
                .iter()
                .filter_map(|p| p.file_name()?.to_str())
                .collect::<Vec<_>>(),
            vec!["snare_01.wav"]
        );
    }

    #[test]
    fn pattern_part_dot_color_renders_pink_when_soloed() {
        let pink = super::egui::Color32::from_rgb(240, 95, 170);
        let cyan = super::egui::Color32::from_rgb(0, 210, 220);
        let grey = super::egui::Color32::from_rgb(100, 105, 115);

        assert_eq!(super::pattern_part_dot_color(true, false, false), cyan);
        assert_eq!(super::pattern_part_dot_color(false, false, false), grey);
        assert_eq!(super::pattern_part_dot_color(true, true, true), pink);
        assert_eq!(super::pattern_part_dot_color(true, false, true), grey);
        assert_eq!(super::pattern_part_dot_color(false, true, true), grey);
    }

    #[test]
    fn resolve_instrument_plugin_name_uses_loaded_vst_name() {
        use crate::audio::vst_host::{
            DiscoveredPlugin, ExternalPluginManager, ExternalPluginType, PluginFormat,
        };

        let manager = ExternalPluginManager::new();
        let slot_id = manager
            .load_plugin(
                DiscoveredPlugin {
                    id: "VST3:serum".into(),
                    name: "Serum".into(),
                    vendor: "Xfer".into(),
                    version: "1.0".into(),
                    format: PluginFormat::Vst3,
                    plugin_type: ExternalPluginType::Both,
                    path: PathBuf::from("/nonexistent/Serum.vst3"),
                },
                None,
                44_100.0,
            )
            .unwrap();

        assert_eq!(
            super::resolve_instrument_plugin_name(&manager, super::PluginKind::ExternalVst3(slot_id)),
            "Serum"
        );
        assert_eq!(
            super::resolve_instrument_plugin_name(
                &manager,
                super::PluginKind::ExternalVst3(slot_id + 1),
            ),
            "External VST3"
        );
        assert_eq!(
            super::resolve_instrument_plugin_name(&manager, super::PluginKind::OxideSynth),
            "OxyGen Synth"
        );
    }
}
