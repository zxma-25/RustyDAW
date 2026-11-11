use crate::audio::{
    AudioClip, AudioCommand, AudioEngine, AudioEngineHandle, AudioTelemetry, PlaybackSource,
    TransportClock, Waveform,
};
use crate::ui::widgets::{PeakMeter, TimelineView};
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Instant;

pub struct DawApp {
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

    // Tone Generator
    frequency: f32,
    waveform: Waveform,

    // Audio Clip & Timeline
    active_clip: Option<AudioClip>,
    clip_status_message: Option<String>,
    path_input: String,
    file_dialog_rx: Option<Receiver<PathBuf>>,

    // Metering & Telemetry
    meter_l: f32,
    meter_r: f32,
    telemetry: AudioTelemetry,
    _disposed_clips: Vec<Arc<[f32]>>,
}

impl DawApp {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let (engine, engine_error) = match AudioEngine::init() {
            Ok(handle) => (Some(handle), None),
            Err(e) => (None, Some(e.to_string())),
        };

        let sample_rate = engine.as_ref().map(|e| e.sample_rate).unwrap_or(44100);
        let clock = TransportClock::new(sample_rate as f64, 120.0, 4, 4);
        let demo_clip = AudioClip::generate_demo_loop(sample_rate);

        let mut app = Self {
            engine,
            engine_error,
            playing: false,
            volume: 0.5,
            muted: false,
            looping: true,
            playback_source: PlaybackSource::Clip,
            clock,
            bpm: 120.0,
            time_sig_num: 4,
            time_sig_den: 4,
            metronome_enabled: false,
            metronome_volume: 0.6,
            tap_tempo_times: Vec::new(),
            frequency: 440.0,
            waveform: Waveform::Sine,
            active_clip: Some(demo_clip),
            clip_status_message: Some("Loaded demo 120 BPM drum & synth loop.".to_string()),
            path_input: String::new(),
            file_dialog_rx: None,
            meter_l: 0.0,
            meter_r: 0.0,
            telemetry: AudioTelemetry::default(),
            _disposed_clips: Vec::new(),
        };

        // Send initial state to audio thread
        app.load_current_clip_into_engine();
        app.send_command(AudioCommand::SetVolume(app.volume));
        app.send_command(AudioCommand::SetLooping(app.looping));
        app.send_command(AudioCommand::SetPlaybackSource(app.playback_source));
        app.send_command(AudioCommand::SetBpm(app.bpm));
        app.send_command(AudioCommand::SetTimeSignature {
            num: app.time_sig_num,
            den: app.time_sig_den,
        });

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

    fn load_wav_from_path(&mut self, path: PathBuf) {
        match AudioClip::from_wav_file(&path) {
            Ok(clip) => {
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

    fn poll_telemetry(&mut self) {
        if let Some(engine) = &mut self.engine {
            let mut got_any = false;
            while let Ok(t) = engine.telemetry_consumer.pop() {
                self.meter_l = self.meter_l.max(t.peak_l);
                self.meter_r = self.meter_r.max(t.peak_r);
                self.telemetry = t;
                self.playing = t.is_playing;
                got_any = true;
            }

            if !got_any && !self.playing {
                self.meter_l *= 0.85;
                self.meter_r *= 0.85;
            } else {
                self.meter_l *= 0.90;
                self.meter_r *= 0.90;
            }

            while let Ok(disposed) = engine.disposal_consumer.pop() {
                self._disposed_clips.push(disposed);
                if self._disposed_clips.len() > 10 {
                    self._disposed_clips.clear();
                }
            }
        }

        if let Some(rx) = &self.file_dialog_rx {
            if let Ok(path) = rx.try_recv() {
                self.load_wav_from_path(path);
                self.file_dialog_rx = None;
            }
        }
    }

    fn open_wav_dialog(&mut self) {
        let (tx, rx) = channel();
        self.file_dialog_rx = Some(rx);
        self.clip_status_message = Some("Opening file chooser...".to_string());

        std::thread::spawn(move || {
            if let Ok(output) = std::process::Command::new("zenity")
                .args([
                    "--file-selection",
                    "--title=Select Audio File (WAV)",
                    "--file-filter=WAV Audio (*.wav, *.WAV) | *.wav *.WAV *.wave",
                    "--file-filter=All Files | *",
                ])
                .output()
            {
                if output.status.success() {
                    let s = String::from_utf8_lossy(&output.stdout).trim().to_string();
                    if !s.is_empty() {
                        let path = PathBuf::from(s);
                        if path.exists() {
                            let _ = tx.send(path);
                            return;
                        }
                    }
                }
            }

            if let Some(path) = rfd::FileDialog::new()
                .add_filter("WAV Audio", &["wav", "WAV", "wave"])
                .set_title("Select Audio File")
                .pick_file()
            {
                let _ = tx.send(path);
            }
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
            }
        }
    }
}

impl eframe::App for DawApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_telemetry();

        // Drag & Drop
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

        // --- TOP PANEL: Audio Device Status ---
        egui::Panel::top("top_bar").show(ui, |ui| {
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                ui.heading("⚡ Rust DAW Engine");
                ui.separator();

                if let Some(engine) = &self.engine {
                    ui.label(format!("Device: {}", engine.device_name));
                    ui.separator();
                    ui.label(format!("Rate: {} Hz", engine.sample_rate));
                    ui.separator();
                    ui.label(format!("Channels: {}", engine.channels));
                } else if let Some(err) = &self.engine_error {
                    ui.colored_label(egui::Color32::RED, format!("Audio Error: {err}"));
                }
            });
            ui.add_space(3.0);
        });

        // --- CENTRAL PANEL ---
        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_space(4.0);

            // Drag-and-drop visual hover feedback
            let is_hovering_file = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
            if is_hovering_file {
                ui.group(|ui| {
                    ui.colored_label(
                        egui::Color32::from_rgb(0, 220, 180),
                        "📂 Drop your WAV file here to load into timeline!",
                    );
                });
                ui.add_space(4.0);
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
                        .add_sized([85.0, 32.0], egui::Button::new(play_text).fill(play_color))
                        .clicked()
                    {
                        if self.playing {
                            self.send_command(AudioCommand::Pause);
                        } else {
                            self.send_command(AudioCommand::Play);
                        }
                    }

                    // Stop
                    if ui.add_sized([65.0, 32.0], egui::Button::new("⏹ Stop")).clicked() {
                        self.send_command(AudioCommand::Stop);
                    }

                    // Loop
                    let loop_color = if self.looping {
                        egui::Color32::from_rgb(45, 120, 215)
                    } else {
                        egui::Color32::from_rgb(55, 55, 60)
                    };
                    if ui
                        .add_sized([75.0, 32.0], egui::Button::new("🔁 Loop").fill(loop_color))
                        .clicked()
                    {
                        self.looping = !self.looping;
                        self.send_command(AudioCommand::SetLooping(self.looping));
                    }

                    ui.separator();

                    // --- Digital Musical Time Counter Display ---
                    let m_time = self.clock.frame_to_musical_time(self.telemetry.playhead_frame);

                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            // Bar.Beat.16th readout
                            ui.label(
                                egui::RichText::new(m_time.format_bar_beat())
                                    .font(egui::FontId::monospace(17.0))
                                    .color(egui::Color32::from_rgb(0, 230, 190)),
                            );
                            ui.separator();
                            // Clock time readout
                            ui.label(
                                egui::RichText::new(m_time.format_timecode())
                                    .font(egui::FontId::monospace(14.0))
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
                    }

                    if ui.button("TAP").clicked() {
                        self.handle_tap_tempo();
                    }

                    // Time Signature
                    ui.separator();
                    ui.label(format!("{}/{}", self.time_sig_num, self.time_sig_den));

                    ui.separator();

                    // --- Metronome Controls with Beat Flasher ---
                    let metronome_color = if self.metronome_enabled {
                        if self.playing && self.telemetry.is_downbeat {
                            egui::Color32::from_rgb(0, 240, 200) // Downbeat flash
                        } else if self.playing && self.telemetry.sixteenth == 1 {
                            egui::Color32::from_rgb(230, 190, 40) // Off-beat flash
                        } else {
                            egui::Color32::from_rgb(40, 130, 220)
                        }
                    } else {
                        egui::Color32::from_rgb(55, 55, 60)
                    };

                    if ui
                        .add_sized(
                            [85.0, 32.0],
                            egui::Button::new("🔔 Click").fill(metronome_color),
                        )
                        .clicked()
                    {
                        self.metronome_enabled = !self.metronome_enabled;
                        self.send_command(AudioCommand::SetMetronome(self.metronome_enabled));
                    }

                    // Mute
                    let mute_text = if self.muted { "🔇 Muted" } else { "🔊 Mute" };
                    if ui.selectable_label(self.muted, mute_text).clicked() {
                        self.muted = !self.muted;
                        self.send_command(AudioCommand::Mute(self.muted));
                    }
                });
            });

            ui.add_space(6.0);

            // 2. Timeline & Waveform Section
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.heading("Timeline & Audio Clip View");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("📂 Open WAV File...").clicked() {
                            self.open_wav_dialog();
                        }
                        if ui.button("⚡ Reload Demo Loop").clicked() {
                            let sr = self.engine.as_ref().map(|e| e.sample_rate).unwrap_or(44100);
                            self.active_clip = Some(AudioClip::generate_demo_loop(sr));
                            self.clip_status_message =
                                Some("Loaded demo 120 BPM drum & synth loop.".to_string());
                            self.load_current_clip_into_engine();
                        }
                        if ui.button("✖ Clear Clip").clicked() {
                            self.active_clip = None;
                            self.send_command(AudioCommand::UnloadClip);
                            self.clip_status_message = Some("Clip unloaded.".to_string());
                        }
                    });
                });

                // Path input & Drag-and-drop bar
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

                ui.add_space(4.0);

                // Render Timeline Waveform with Musical Clock Grid
                if let Some(clip) = &self.active_clip {
                    let (_, seek_target) = TimelineView::new(clip, self.telemetry.playhead_frame)
                        .clock(&self.clock)
                        .height(130.0)
                        .show(ui);

                    if let Some(target_frame) = seek_target {
                        self.send_command(AudioCommand::Seek(target_frame));
                    }
                } else {
                    ui.vertical_centered(|ui| {
                        ui.add_space(35.0);
                        ui.label("No audio clip loaded. Click 'Open WAV File...', drag a WAV into the window, or enter a path.");
                        ui.add_space(35.0);
                    });
                }
            });

            ui.add_space(6.0);

            // 3. Lower Workspace: Tone Generator Controls & Master Strip
            ui.columns(2, |cols| {
                // Column 1: Synth / Generator Settings
                cols[0].group(|ui| {
                    ui.horizontal(|ui| {
                        ui.heading("Tone Generator");
                        ui.separator();
                        ui.label("Source:");
                        if ui
                            .selectable_label(self.playback_source == PlaybackSource::Clip, "Clip")
                            .clicked()
                        {
                            self.playback_source = PlaybackSource::Clip;
                            self.send_command(AudioCommand::SetPlaybackSource(PlaybackSource::Clip));
                        }
                        if ui
                            .selectable_label(
                                self.playback_source == PlaybackSource::ToneGenerator,
                                "Synth",
                            )
                            .clicked()
                        {
                            self.playback_source = PlaybackSource::ToneGenerator;
                            self.send_command(AudioCommand::SetPlaybackSource(PlaybackSource::ToneGenerator));
                        }
                        if ui
                            .selectable_label(self.playback_source == PlaybackSource::Both, "Both")
                            .clicked()
                        {
                            self.playback_source = PlaybackSource::Both;
                            self.send_command(AudioCommand::SetPlaybackSource(PlaybackSource::Both));
                        }
                    });

                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for wf in Waveform::ALL {
                            if ui.selectable_label(self.waveform == wf, wf.name()).clicked() {
                                self.waveform = wf;
                                self.send_command(AudioCommand::SetWaveform(wf));
                            }
                        }
                    });

                    ui.add_space(6.0);
                    ui.label(format!("Frequency: {:.1} Hz", self.frequency));
                    if ui
                        .add(egui::Slider::new(&mut self.frequency, 20.0..=2000.0).logarithmic(true))
                        .changed()
                    {
                        self.send_command(AudioCommand::SetFrequency(self.frequency));
                    }

                    ui.horizontal(|ui| {
                        if ui.button("440 Hz").clicked() {
                            self.frequency = 440.0;
                            self.send_command(AudioCommand::SetFrequency(440.0));
                        }
                        if ui.button("261.6 Hz").clicked() {
                            self.frequency = 261.63;
                            self.send_command(AudioCommand::SetFrequency(261.63));
                        }
                        if ui.button("-1 Oct").clicked() {
                            self.frequency = (self.frequency * 0.5).max(20.0);
                            self.send_command(AudioCommand::SetFrequency(self.frequency));
                        }
                        if ui.button("+1 Oct").clicked() {
                            self.frequency = (self.frequency * 2.0).min(20_000.0);
                            self.send_command(AudioCommand::SetFrequency(self.frequency));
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
                            }

                            if ui.button("Reset (0dB)").clicked() {
                                self.volume = 0.5;
                                self.send_command(AudioCommand::SetVolume(0.5));
                            }
                        });

                        ui.add_space(16.0);

                        // Metronome volume fader
                        ui.vertical(|ui| {
                            ui.label("Click Vol");
                            let click_fader = egui::Slider::new(&mut self.metronome_volume, 0.0..=1.0)
                                .vertical()
                                .show_value(false);
                            if ui.add_sized([28.0, 95.0], click_fader).changed() {
                                self.send_command(AudioCommand::SetMetronomeVolume(self.metronome_volume));
                            }
                        });
                    });
                });
            });
        });
    }
}
