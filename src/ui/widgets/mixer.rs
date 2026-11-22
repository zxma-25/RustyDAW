use crate::audio::{TrackChannelStrip, TrackEffectsConfig, TrackMetadata, MAX_TRACKS};
use crate::ui::widgets::PeakMeter;
use egui::{vec2, Color32, Rect, Stroke, Ui};

pub struct MixerAction {
    pub add_track: bool,
    pub selected_track_changed: Option<usize>,
    pub volume_changed: Option<(usize, f32)>,
    pub pan_changed: Option<(usize, f32)>,
    pub mute_toggled: Option<(usize, bool)>,
    pub solo_toggled: Option<(usize, bool)>,
    pub master_volume_changed: Option<f32>,
    pub master_mute_toggled: Option<bool>,
    pub effects_changed: [Option<TrackEffectsConfig>; MAX_TRACKS],
}

pub struct MixerConsole<'a> {
    tracks: &'a [TrackMetadata; MAX_TRACKS],
    strips: &'a mut [TrackChannelStrip; MAX_TRACKS],
    effects: &'a mut [TrackEffectsConfig; MAX_TRACKS],
    master_volume: &'a mut f32,
    master_meter_l: f32,
    master_meter_r: f32,
    master_muted: &'a mut bool,
    selected_track_idx: &'a mut usize,
    track_count: &'a mut usize,
}

fn effect_switch(ui: &mut Ui, label: &str, enabled: &mut bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(38.0, 20.0), egui::Sense::click());
    if response.clicked() {
        *enabled = !*enabled;
    }

    let painter = ui.painter_at(rect);
    let fill = if *enabled {
        Color32::from_rgb(25, 155, 125)
    } else {
        Color32::from_rgb(60, 64, 72)
    };
    painter.rect_filled(rect, 10.0, fill);
    let knob_x = if *enabled {
        rect.max.x - 10.0
    } else {
        rect.min.x + 10.0
    };
    painter.circle_filled(
        egui::pos2(knob_x, rect.center().y),
        7.0,
        Color32::from_rgb(235, 238, 242),
    );
    let clicked = response.clicked();
    response.on_hover_text(format!("{label}: {}", if *enabled { "On" } else { "Off" }));
    clicked
}

impl<'a> MixerConsole<'a> {
    pub fn new(
        tracks: &'a [TrackMetadata; MAX_TRACKS],
        strips: &'a mut [TrackChannelStrip; MAX_TRACKS],
        effects: &'a mut [TrackEffectsConfig; MAX_TRACKS],
        master_volume: &'a mut f32,
        master_meter_l: f32,
        master_meter_r: f32,
        master_muted: &'a mut bool,
        selected_track_idx: &'a mut usize,
        track_count: &'a mut usize,
    ) -> Self {
        Self {
            tracks,
            strips,
            effects,
            master_volume,
            master_meter_l,
            master_meter_r,
            master_muted,
            selected_track_idx,
            track_count,
        }
    }

    pub fn show(self, ui: &mut Ui) -> MixerAction {
        let mut action = MixerAction {
            add_track: false,
            selected_track_changed: None,
            volume_changed: None,
            pan_changed: None,
            mute_toggled: None,
            solo_toggled: None,
            master_volume_changed: None,
            master_mute_toggled: None,
            effects_changed: [None; MAX_TRACKS],
        };

        let any_soloed = self.strips.iter().any(|s| s.soloed);

        ui.vertical(|ui| {
            egui::ScrollArea::horizontal()
                .auto_shrink([false, false])
                .max_height(300.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 0.0);

                        // Render each Track Channel Strip
                        for i in 0..*self.track_count {
                            let meta = &self.tracks[i];
                            let strip = &mut self.strips[i];
                            let strip_width = 110.0;
                            let strip_height = 290.0;

                            let (rect, response) = ui.allocate_exact_size(
                                vec2(strip_width, strip_height),
                                egui::Sense::click(),
                            );
                            if response.clicked() {
                                *self.selected_track_idx = i;
                                action.selected_track_changed = Some(i);
                            }

                            let painter = ui.painter_at(rect);

                            // Channel strip background & border
                            let bg_color = if strip.muted || (any_soloed && !strip.soloed) {
                                Color32::from_rgb(20, 21, 26) // Dimmed if inactive
                            } else {
                                Color32::from_rgb(28, 30, 38)
                            };
                            painter.rect_filled(rect, 4.0, bg_color);
                            painter.rect_stroke(
                                rect,
                                4.0,
                                Stroke::new(1.0, Color32::from_rgb(48, 52, 64)),
                                egui::StrokeKind::Inside,
                            );

                            // Top accent color bar
                            let accent_rect = Rect::from_min_size(rect.min, vec2(strip_width, 4.0));
                            let (r, g, b) = meta.color_rgb;
                            painter.rect_filled(accent_rect, 4.0, Color32::from_rgb(r, g, b));

                            // Strip Content Child UI
                            let mut child = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(rect.shrink(5.0))
                                    .layout(egui::Layout::top_down(egui::Align::Center)),
                            );

                            child.add_space(3.0);

                            // Track Number & Type badge
                            child.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(format!("#{}", meta.id + 1))
                                        .strong()
                                        .color(Color32::from_rgb(r, g, b)),
                                );
                                ui.label(
                                    egui::RichText::new(meta.track_type.name())
                                        .small()
                                        .color(Color32::from_rgb(160, 170, 185)),
                                );
                            });

                            // Track Name
                            if child
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(&meta.name)
                                            .strong()
                                            .small()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(
                                        if *self.selected_track_idx == i {
                                            Color32::from_rgb(42, 75, 88)
                                        } else {
                                            Color32::TRANSPARENT
                                        },
                                    ),
                                )
                                .clicked()
                            {
                                *self.selected_track_idx = i;
                                action.selected_track_changed = Some(i);
                            }

                            child.add_space(4.0);

                            // Pan Control & Readout
                            let pan_text = if strip.pan.abs() < 0.02 {
                                "C".to_string()
                            } else if strip.pan < 0.0 {
                                format!("L{:.0}%", (-strip.pan * 100.0).round())
                            } else {
                                format!("R{:.0}%", (strip.pan * 100.0).round())
                            };

                            child.horizontal(|ui| {
                                ui.label(egui::RichText::new("Pan:").small());
                                ui.label(
                                    egui::RichText::new(pan_text)
                                        .small()
                                        .color(Color32::from_rgb(0, 220, 200)),
                                );
                            });

                            let pan_slider =
                                egui::Slider::new(&mut strip.pan, -1.0..=1.0).show_value(false);
                            if child.add_sized([90.0, 16.0], pan_slider).changed() {
                                action.pan_changed = Some((i, strip.pan));
                            }

                            child.add_space(4.0);

                            // Mute & Solo Buttons
                            child.horizontal(|ui| {
                                let mute_fill = if strip.muted {
                                    Color32::from_rgb(220, 50, 50) // Red when muted
                                } else {
                                    Color32::from_rgb(45, 48, 56)
                                };
                                let mute_btn = egui::Button::new(
                                    egui::RichText::new("M").strong().color(if strip.muted {
                                        Color32::WHITE
                                    } else {
                                        Color32::from_rgb(180, 185, 195)
                                    }),
                                )
                                .fill(mute_fill);

                                if ui.add_sized([42.0, 22.0], mute_btn).clicked() {
                                    strip.muted = !strip.muted;
                                    action.mute_toggled = Some((i, strip.muted));
                                }

                                let solo_fill = if strip.soloed {
                                    Color32::from_rgb(235, 190, 30) // Yellow when soloed
                                } else {
                                    Color32::from_rgb(45, 48, 56)
                                };
                                let solo_btn = egui::Button::new(
                                    egui::RichText::new("S").strong().color(if strip.soloed {
                                        Color32::BLACK
                                    } else {
                                        Color32::from_rgb(180, 185, 195)
                                    }),
                                )
                                .fill(solo_fill);

                                if ui.add_sized([42.0, 22.0], solo_btn).clicked() {
                                    strip.soloed = !strip.soloed;
                                    action.solo_toggled = Some((i, strip.soloed));
                                }
                            });

                            child.add_space(6.0);

                            // Dual Peak Meter & Vertical Volume Fader side-by-side
                            child.horizontal(|ui| {
                                ui.add(
                                    PeakMeter::new(strip.peak_l, strip.peak_r)
                                        .size(vec2(22.0, 120.0)),
                                );

                                ui.add_space(4.0);

                                ui.vertical(|ui| {
                                    let fader = egui::Slider::new(&mut strip.volume, 0.0..=1.5)
                                        .vertical()
                                        .show_value(false);

                                    if ui.add_sized([30.0, 120.0], fader).changed() {
                                        action.volume_changed = Some((i, strip.volume));
                                    }
                                });
                            });

                            child.add_space(4.0);

                            // Volume dB Readout & Reset
                            let db = if strip.volume > 1e-4 {
                                20.0 * strip.volume.log10()
                            } else {
                                -60.0
                            };
                            child.label(
                                egui::RichText::new(format!("{:.1} dB", db))
                                    .small()
                                    .monospace()
                                    .color(Color32::from_rgb(180, 210, 235)),
                            );

                            if child
                                .add_sized([55.0, 16.0], egui::Button::new("0 dB").small())
                                .clicked()
                            {
                                strip.volume = 1.0;
                                action.volume_changed = Some((i, 1.0));
                            }
                        }

                        // Vertical Separator before Master Strip
                        ui.separator();

                        // MASTER CHANNEL STRIP
                        let master_width = 125.0;
                        let master_height = 290.0;
                        let (m_rect, m_resp) = ui.allocate_exact_size(
                            vec2(master_width, master_height),
                            egui::Sense::click(),
                        );
                        if m_resp.clicked() {
                            *self.selected_track_idx = MAX_TRACKS;
                            action.selected_track_changed = Some(MAX_TRACKS);
                        }

                        let m_painter = ui.painter_at(m_rect);
                        m_painter.rect_filled(m_rect, 4.0, Color32::from_rgb(32, 34, 44));
                        m_painter.rect_stroke(
                            m_rect,
                            4.0,
                            Stroke::new(1.2, Color32::from_rgb(60, 68, 85)),
                            egui::StrokeKind::Inside,
                        );

                        // Top Red/White Master Accent
                        let m_accent = Rect::from_min_size(m_rect.min, vec2(master_width, 4.0));
                        m_painter.rect_filled(m_accent, 4.0, Color32::from_rgb(255, 60, 80));

                        let mut m_child = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(m_rect.shrink(5.0))
                                .layout(egui::Layout::top_down(egui::Align::Center)),
                        );

                        m_child.add_space(3.0);
                        m_child.label(
                            egui::RichText::new("MASTER BUS")
                                .strong()
                                .color(Color32::from_rgb(255, 80, 100)),
                        );
                        m_child.label(
                            egui::RichText::new("MAIN STEREO")
                                .small()
                                .color(Color32::from_rgb(170, 185, 205)),
                        );

                        m_child.add_space(6.0);

                        // Master Mute Button
                        let m_mute_fill = if *self.master_muted {
                            Color32::from_rgb(220, 45, 45)
                        } else {
                            Color32::from_rgb(50, 54, 65)
                        };
                        let m_mute_btn = egui::Button::new(
                            egui::RichText::new(if *self.master_muted {
                                "🔇 MUTED"
                            } else {
                                "🔊 MUTE"
                            })
                            .strong()
                            .color(Color32::WHITE),
                        )
                        .fill(m_mute_fill);

                        if m_child.add_sized([95.0, 22.0], m_mute_btn).clicked() {
                            *self.master_muted = !*self.master_muted;
                            action.master_mute_toggled = Some(*self.master_muted);
                        }

                        m_child.add_space(10.0);

                        // Master Meter & Fader
                        m_child.horizontal(|ui| {
                            ui.add(
                                PeakMeter::new(self.master_meter_l, self.master_meter_r)
                                    .size(vec2(28.0, 120.0)),
                            );

                            ui.add_space(6.0);

                            ui.vertical(|ui| {
                                let m_fader = egui::Slider::new(self.master_volume, 0.0..=1.0)
                                    .vertical()
                                    .show_value(false);

                                if ui.add_sized([34.0, 120.0], m_fader).changed() {
                                    action.master_volume_changed = Some(*self.master_volume);
                                }
                            });
                        });

                        m_child.add_space(4.0);

                        // Master dB Readout & 0 dB reset
                        let m_db = if *self.master_volume > 1e-4 {
                            20.0 * self.master_volume.log10()
                        } else {
                            -60.0
                        };
                        m_child.label(
                            egui::RichText::new(format!("{:.1} dB", m_db))
                                .small()
                                .monospace()
                                .color(Color32::from_rgb(255, 210, 100)),
                        );

                        if m_child
                            .add_sized([65.0, 18.0], egui::Button::new("Reset (0dB)").small())
                            .clicked()
                        {
                            *self.master_volume = 0.5;
                            action.master_volume_changed = Some(0.5);
                        }
                    });

                    let add_track = ui
                        .add_enabled(
                            *self.track_count < MAX_TRACKS,
                            egui::Button::new("＋ Add Track").wrap(),
                        )
                        .on_hover_text(if *self.track_count < MAX_TRACKS {
                            "Add a MIDI mixer track"
                        } else {
                            "Maximum of 16 mixer tracks reached"
                        });
                    if add_track.clicked() {
                        action.add_track = true;
                    }
                });

            ui.separator();
            let selected_idx = (*self.selected_track_idx).min(MAX_TRACKS);
            let selected_name = if selected_idx == MAX_TRACKS {
                "Master Bus"
            } else {
                &self.tracks[selected_idx].name
            };
            ui.vertical(|ui| {
                ui.heading(format!("{selected_name} Effects"));
                ui.label("Select a mixer track to edit its insert effects.");
                if selected_idx == MAX_TRACKS {
                    ui.label("Insert effects are available on individual tracks.");
                } else {
                    let config = &mut self.effects[selected_idx];
                    let mut changed = false;
                    ui.columns(2, |columns| {
                        columns[0].group(|ui| {
                            ui.horizontal(|ui| {
                                ui.strong("Parametric EQ");
                                changed |=
                                    effect_switch(ui, "Parametric EQ", &mut config.eq.enabled);
                            });
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut config.eq.frequency_hz, 20.0..=20_000.0)
                                        .logarithmic(true)
                                        .text("Frequency")
                                        .suffix(" Hz"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut config.eq.gain_db, -18.0..=18.0)
                                        .text("Gain")
                                        .suffix(" dB"),
                                )
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(&mut config.eq.q, 0.1..=10.0).text("Q"))
                                .changed();
                        });
                        columns[0].group(|ui| {
                            ui.horizontal(|ui| {
                                ui.strong("Stereo Delay");
                                changed |=
                                    effect_switch(ui, "Stereo Delay", &mut config.delay.enabled);
                            });
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut config.delay.time_ms, 1.0..=2000.0)
                                        .text("Time")
                                        .suffix(" ms"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut config.delay.feedback, 0.0..=0.92)
                                        .text("Feedback"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut config.delay.mix, 0.0..=1.0).text("Mix"),
                                )
                                .changed();
                        });
                        columns[1].group(|ui| {
                            ui.horizontal(|ui| {
                                ui.strong("Reverb");
                                changed |= effect_switch(ui, "Reverb", &mut config.reverb.enabled);
                            });
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut config.reverb.room_size, 0.1..=0.95)
                                        .text("Room"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut config.reverb.mix, 0.0..=1.0)
                                        .text("Mix"),
                                )
                                .changed();
                        });
                        columns[1].group(|ui| {
                            ui.horizontal(|ui| {
                                ui.strong("Compressor");
                                changed |=
                                    effect_switch(ui, "Compressor", &mut config.compressor.enabled);
                            });
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut config.compressor.threshold_db,
                                        -60.0..=0.0,
                                    )
                                    .text("Threshold")
                                    .suffix(" dB"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut config.compressor.ratio, 1.0..=20.0)
                                        .text("Ratio"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut config.compressor.attack_ms,
                                        0.1..=200.0,
                                    )
                                    .text("Attack")
                                    .suffix(" ms"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(
                                        &mut config.compressor.release_ms,
                                        5.0..=2000.0,
                                    )
                                    .text("Release")
                                    .suffix(" ms"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut config.compressor.makeup_db, 0.0..=24.0)
                                        .text("Makeup")
                                        .suffix(" dB"),
                                )
                                .changed();
                        });
                    });
                    if changed {
                        action.effects_changed[selected_idx] = Some(*config);
                    }
                }
            });
        });

        action
    }
}
