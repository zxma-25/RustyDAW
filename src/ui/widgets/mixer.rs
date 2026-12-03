use crate::audio::{
    EffectPluginKind, MAX_TRACKS, TrackChannelStrip, TrackEffectsConfig, TrackMetadata,
};
use crate::audio::vst_host::ExternalPluginManager;
use crate::ui::widgets::{PeakMeter, SidebarDragPayload};
use egui::{Color32, Rect, Stroke, Ui, vec2};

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
    pub master_effects_changed: Option<TrackEffectsConfig>,
    pub open_effects_for_track: Option<usize>,
    pub open_effect_editor: Option<(usize, EffectPluginKind)>,
    pub dropped_effect: Option<(usize, EffectPluginKind)>,
    pub dropped_external_plugin: Option<(usize, u64)>,
    pub open_external_plugin_editor: Option<u64>,
}

pub struct MixerConsole<'a> {
    tracks: &'a [TrackMetadata; MAX_TRACKS],
    strips: &'a mut [TrackChannelStrip; MAX_TRACKS],
    effects: &'a mut [TrackEffectsConfig; MAX_TRACKS],
    master_effects: &'a mut TrackEffectsConfig,
    external_plugins: &'a ExternalPluginManager,
    master_volume: &'a mut f32,
    master_meter_l: f32,
    master_meter_r: f32,
    master_muted: &'a mut bool,
    selected_track_idx: &'a mut usize,
    track_count: &'a mut usize,
}

impl<'a> MixerConsole<'a> {
    pub fn new(
        tracks: &'a [TrackMetadata; MAX_TRACKS],
        strips: &'a mut [TrackChannelStrip; MAX_TRACKS],
        effects: &'a mut [TrackEffectsConfig; MAX_TRACKS],
        master_effects: &'a mut TrackEffectsConfig,
        external_plugins: &'a ExternalPluginManager,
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
            master_effects,
            external_plugins,
            master_volume,
            master_meter_l,
            master_meter_r,
            master_muted,
            selected_track_idx,
            track_count,
        }
    }

    fn render_strips(
        &mut self,
        ui: &mut Ui,
        strip_width: f32,
        master_width: f32,
        action: &mut MixerAction,
    ) {
        let any_soloed = self.strips.iter().any(|s| s.soloed);
        let strip_height = 360.0;
        let master_height = 360.0;

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 0.0);

            // Render each Track Channel Strip
            for i in 0..*self.track_count {
                let meta = &self.tracks[i];
                let strip = &mut self.strips[i];

                let (rect, response) =
                    ui.allocate_exact_size(vec2(strip_width, strip_height), egui::Sense::click());
                if let Some(payload) = response.dnd_release_payload::<SidebarDragPayload>()
                {
                    match payload.as_ref() {
                        SidebarDragPayload::Effect(kind) => {
                            *self.selected_track_idx = i;
                            action.selected_track_changed = Some(i);
                            action.dropped_effect = Some((i, *kind));
                        }
                        SidebarDragPayload::ExternalPlugin(slot_id) => {
                            *self.selected_track_idx = i;
                            action.selected_track_changed = Some(i);
                            action.dropped_external_plugin = Some((i, *slot_id));
                        }
                        SidebarDragPayload::AudioSample { .. }
                        | SidebarDragPayload::Pattern(_)
                        | SidebarDragPayload::Instrument(_) => {}
                    }
                }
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
                        .fill(if *self.selected_track_idx == i {
                            Color32::from_rgb(42, 75, 88)
                        } else {
                            Color32::TRANSPARENT
                        }),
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

                let pan_slider = egui::Slider::new(&mut strip.pan, -1.0..=1.0).show_value(false);
                let pan_w = (strip_width - 20.0).clamp(70.0, 110.0);
                if child.add_sized([pan_w, 16.0], pan_slider).changed() {
                    action.pan_changed = Some((i, strip.pan));
                }

                child.add_space(4.0);

                // Mute & Solo Buttons
                child.horizontal(|ui| {
                    let btn_w = ((strip_width - 16.0) / 2.0).clamp(38.0, 55.0);
                    let mute_fill = if strip.muted {
                        Color32::from_rgb(220, 50, 50) // Red when muted
                    } else {
                        Color32::from_rgb(45, 48, 56)
                    };
                    let mute_btn = egui::Button::new(egui::RichText::new("M").strong().color(
                        if strip.muted {
                            Color32::WHITE
                        } else {
                            Color32::from_rgb(180, 185, 195)
                        },
                    ))
                    .fill(mute_fill);

                    if ui.add_sized([btn_w, 22.0], mute_btn).clicked() {
                        strip.muted = !strip.muted;
                        action.mute_toggled = Some((i, strip.muted));
                    }

                    let solo_fill = if strip.soloed {
                        Color32::from_rgb(235, 190, 30) // Yellow when soloed
                    } else {
                        Color32::from_rgb(45, 48, 56)
                    };
                    let solo_btn = egui::Button::new(egui::RichText::new("S").strong().color(
                        if strip.soloed {
                            Color32::BLACK
                        } else {
                            Color32::from_rgb(180, 185, 195)
                        },
                    ))
                    .fill(solo_fill);

                    if ui.add_sized([btn_w, 22.0], solo_btn).clicked() {
                        strip.soloed = !strip.soloed;
                        action.solo_toggled = Some((i, strip.soloed));
                    }
                });

                child.add_space(6.0);

                // Dual Peak Meter & Vertical Volume Fader side-by-side
                child.horizontal(|ui| {
                    ui.add(PeakMeter::new(strip.peak_l, strip.peak_r).size(vec2(22.0, 120.0)));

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

                child.horizontal(|ui| {
                    let btn_w = ((strip_width - 16.0) / 2.0).clamp(38.0, 55.0);
                    if ui
                        .add_sized([btn_w, 16.0], egui::Button::new("0 dB").small())
                        .clicked()
                    {
                        strip.volume = 1.0;
                        action.volume_changed = Some((i, 1.0));
                    }

                    let fx_count = self.effects[i].added_plugins().len();
                    let fx_label = if fx_count > 0 {
                        format!("FX ({fx_count})")
                    } else {
                        "FX".to_string()
                    };
                    let fx_color = if fx_count > 0 {
                        Color32::from_rgb(100, 220, 180)
                    } else {
                        Color32::from_rgb(160, 170, 185)
                    };
                    if ui
                        .add_sized(
                            [btn_w, 16.0],
                            egui::Button::new(
                                egui::RichText::new(fx_label).small().color(fx_color),
                            ),
                        )
                        .on_hover_text("Open Insert Effect Plugins Rack")
                        .clicked()
                    {
                        *self.selected_track_idx = i;
                        action.selected_track_changed = Some(i);
                        action.open_effects_for_track = Some(i);
                    }
                });

                child.add_space(4.0);
                child.separator();
                child.add_space(2.0);

                render_added_effects_row(
                    &mut child,
                    strip_width - 10.0,
                    &mut self.effects[i],
                    &mut action.effects_changed[i],
                    &mut action.open_effects_for_track,
                    &mut action.open_effect_editor,
                    i,
                );
                render_external_effects_row(
                    &mut child,
                    self.external_plugins,
                    i,
                    &mut action.open_external_plugin_editor,
                );
            }

            // Vertical Separator before Master Strip
            ui.separator();

            // MASTER CHANNEL STRIP
            let (m_rect, m_resp) =
                ui.allocate_exact_size(vec2(master_width, master_height), egui::Sense::click());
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

            let m_btn_w = (master_width - 15.0).clamp(90.0, 130.0);
            if m_child.add_sized([m_btn_w, 22.0], m_mute_btn).clicked() {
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

            m_child.horizontal(|ui| {
                let m_sub_w = ((master_width - 15.0) / 2.0).clamp(42.0, 60.0);
                if ui
                    .add_sized([m_sub_w, 18.0], egui::Button::new("0 dB").small())
                    .clicked()
                {
                    *self.master_volume = 0.5;
                    action.master_volume_changed = Some(0.5);
                }

                let m_fx_count = self.master_effects.added_plugins().len();
                let m_fx_label = if m_fx_count > 0 {
                    format!("FX ({m_fx_count})")
                } else {
                    "FX".to_string()
                };
                let m_fx_color = if m_fx_count > 0 {
                    Color32::from_rgb(255, 140, 60)
                } else {
                    Color32::from_rgb(170, 180, 195)
                };
                if ui
                    .add_sized(
                        [m_sub_w, 18.0],
                        egui::Button::new(
                            egui::RichText::new(m_fx_label).small().color(m_fx_color),
                        ),
                    )
                    .on_hover_text("Open Master Effect Plugins Rack")
                    .clicked()
                {
                    *self.selected_track_idx = MAX_TRACKS;
                    action.selected_track_changed = Some(MAX_TRACKS);
                    action.open_effects_for_track = Some(MAX_TRACKS);
                }
            });

            m_child.add_space(4.0);
            m_child.separator();
            m_child.add_space(2.0);

            render_added_effects_row(
                &mut m_child,
                master_width - 10.0,
                self.master_effects,
                &mut action.master_effects_changed,
                &mut action.open_effects_for_track,
                &mut action.open_effect_editor,
                MAX_TRACKS,
            );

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
    }

    pub fn show(mut self, ui: &mut Ui) -> MixerAction {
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
            master_effects_changed: None,
            open_effects_for_track: None,
            open_effect_editor: None,
            dropped_effect: None,
            dropped_external_plugin: None,
            open_external_plugin_editor: None,
        };

        let num_tracks = *self.track_count;
        let avail_w = ui.available_width();
        let base_strip_width = 110.0;
        let base_master_width = 125.0;
        let spacing = 6.0;
        let needed_w = (num_tracks as f32 * (base_strip_width + spacing))
            + 12.0
            + base_master_width
            + spacing
            + 95.0;

        ui.vertical(|ui| {
            if needed_w <= avail_w {
                let extra = if num_tracks > 0 {
                    ((avail_w - needed_w) / (num_tracks + 1) as f32).clamp(0.0, 30.0)
                } else {
                    0.0
                };
                let strip_width = base_strip_width + extra;
                let master_width = base_master_width + extra;
                self.render_strips(ui, strip_width, master_width, &mut action);
            } else {
                egui::ScrollArea::horizontal()
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                    )
                    .max_height(380.0)
                    .show(ui, |ui| {
                        self.render_strips(ui, base_strip_width, base_master_width, &mut action);
                    });
            }
        });

        action
    }
}

fn render_external_effects_row(
    ui: &mut Ui,
    plugins: &ExternalPluginManager,
    track_idx: usize,
    open_editor: &mut Option<u64>,
) {
    let effects = plugins
        .list_effect_slots()
        .into_iter()
        .filter(|(_, _, assigned_track)| *assigned_track == Some(track_idx))
        .collect::<Vec<_>>();
    if effects.is_empty() {
        return;
    }

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
        for (slot_id, descriptor, _) in effects {
            if ui
                .small_button(format!("{} ·", descriptor.name))
                .on_hover_text("Open the external plugin's editor")
                .clicked()
            {
                *open_editor = Some(slot_id);
            }
        }
    });
}

/// Renders the added effect plugins row under a track or master strip as a horizontal wrapped flow.
/// Each plugin is displayed with a colored label and a tiny '×' removal button.
/// The Oxide Limiter is given a distinct visual cue (bright orange background and ⚡ icon).
fn render_added_effects_row(
    ui: &mut Ui,
    available_width: f32,
    effects_config: &mut TrackEffectsConfig,
    effects_changed: &mut Option<TrackEffectsConfig>,
    open_effects_for_track: &mut Option<usize>,
    open_effect_editor: &mut Option<(usize, EffectPluginKind)>,
    track_idx: usize,
) {
    let plugins = effects_config.added_plugins();
    let mut to_remove: Option<EffectPluginKind> = None;

    ui.allocate_ui_with_layout(
        vec2(available_width, 0.0),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(3.0, 3.0);

                if plugins.is_empty() {
                    ui.label(
                        egui::RichText::new("No FX")
                            .small()
                            .italics()
                            .color(Color32::from_rgb(115, 122, 135)),
                    );
                } else {
                    for &kind in &plugins {
                        let is_oxide = kind == EffectPluginKind::OxideLimiter;
                        let (bg_color, text_color, label_text) = match kind {
                            EffectPluginKind::OxideLimiter => (
                                Color32::from_rgb(230, 95, 20), // Distinct bright orange visual cue
                                Color32::WHITE,
                                "⚡ Oxide Limiter",
                            ),
                            EffectPluginKind::ParametricEq => (
                                Color32::from_rgb(32, 85, 140),
                                Color32::from_rgb(220, 240, 255),
                                "EQ",
                            ),
                            EffectPluginKind::StereoDelay => (
                                Color32::from_rgb(95, 55, 145),
                                Color32::from_rgb(240, 225, 255),
                                "Delay",
                            ),
                            EffectPluginKind::Reverb => (
                                Color32::from_rgb(25, 120, 95),
                                Color32::from_rgb(215, 255, 240),
                                "Reverb",
                            ),
                            EffectPluginKind::Compressor => (
                                Color32::from_rgb(150, 65, 45),
                                Color32::from_rgb(255, 230, 220),
                                "Comp",
                            ),
                        };

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = vec2(1.0, 0.0);

                            let chip = egui::Button::new(
                                egui::RichText::new(label_text)
                                    .small()
                                    .strong()
                                    .color(text_color),
                            )
                            .fill(bg_color);

                            let chip_resp = ui.add(chip);
                            let chip_resp = if is_oxide {
                                chip_resp.on_hover_text(
                                    "⚡ Oxide Limiter: Peak brickwall limiter\nClick to open limiter controls.",
                                )
                            } else {
                                chip_resp.on_hover_text(format!(
                                    "{}: {}\nClick to open effect controls.",
                                    kind.label(),
                                    kind.description()
                                ))
                            };

                            if chip_resp.double_clicked() || chip_resp.clicked() {
                                *open_effect_editor = Some((track_idx, kind));
                            }

                            let x_color = if is_oxide {
                                Color32::from_rgb(180, 40, 10)
                            } else {
                                Color32::from_rgb(55, 58, 68)
                            };

                            let x_btn = egui::Button::new(
                                egui::RichText::new("×")
                                    .small()
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(x_color);

                            if ui
                                .add(x_btn)
                                .on_hover_text(format!("Remove {}", kind.label()))
                                .clicked()
                            {
                                to_remove = Some(kind);
                            }
                        });
                    }
                }

                if plugins.len() < 5 {
                    let add_btn = egui::Button::new(
                        egui::RichText::new("+")
                            .small()
                            .color(Color32::from_rgb(160, 200, 230)),
                    )
                    .fill(Color32::from_rgb(40, 45, 55));
                    if ui
                        .add(add_btn)
                        .on_hover_text("Add Effect Plugin...")
                        .clicked()
                    {
                        *open_effects_for_track = Some(track_idx);
                    }
                }
            });
        },
    );

    if let Some(kind) = to_remove {
        effects_config.remove_plugin(kind);
        *effects_changed = Some(*effects_config);
    }
}
