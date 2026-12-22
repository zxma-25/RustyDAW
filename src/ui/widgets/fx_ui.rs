use crate::audio::effects::{CompressorConfig, DelayConfig, ReverbConfig};
use eframe::egui::{self, Color32, Rect, Stroke, pos2, vec2};

fn fx_header(ui: &mut egui::Ui, title: &str, subtitle: &str, enabled: &mut bool, accent: Color32) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(title).strong().size(15.0).color(accent));
        ui.label(
            egui::RichText::new(subtitle)
                .small()
                .color(Color32::from_rgb(145, 158, 175)),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = if *enabled { "ACTIVE" } else { "BYPASS" };
            let fill = if *enabled {
                accent.gamma_multiply(0.35)
            } else {
                Color32::from_rgb(42, 46, 56)
            };
            let text_col = if *enabled {
                Color32::WHITE
            } else {
                Color32::from_rgb(150, 155, 165)
            };
            if ui
                .add(
                    egui::Button::new(egui::RichText::new(label).small().strong().color(text_col))
                        .fill(fill)
                        .stroke(Stroke::new(1.0, if *enabled { accent } else { Color32::from_rgb(65, 70, 82) }))
                        .min_size(vec2(64.0, 20.0)),
                )
                .clicked()
            {
                *enabled = !*enabled;
                changed = true;
            }
        });
    });
    changed
}

fn param_row(
    ui: &mut egui::Ui,
    label: &str,
    value_text: String,
    accent: Color32,
    add_slider: impl FnOnce(&mut egui::Ui) -> bool,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            vec2(84.0, 18.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(
                    egui::RichText::new(label)
                        .small()
                        .color(Color32::from_rgb(185, 195, 210)),
                );
            },
        );
        if add_slider(ui) {
            changed = true;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(value_text)
                    .small()
                    .monospace()
                    .color(accent),
            );
        });
    });
    changed
}

/// Studio Reverb UI with live impulse-response decay visualizer.
pub fn show_reverb_editor(ui: &mut egui::Ui, config: &mut ReverbConfig) -> bool {
    let mut changed = false;
    let accent = Color32::from_rgb(80, 195, 255);
    let accent_dim = Color32::from_rgba_unmultiplied(80, 195, 255, 55);

    egui::Frame::group(ui.style())
        .fill(Color32::from_rgb(18, 22, 30))
        .stroke(Stroke::new(1.0, Color32::from_rgb(48, 68, 92)))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            changed |= fx_header(ui, "🌊 REVERB", "Stereo Room", &mut config.enabled, accent);
            ui.add_space(6.0);

            // Impulse response decay visualizer
            let desired = vec2(ui.available_width().max(260.0), 118.0);
            let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
            let painter = ui.painter_at(rect);

            painter.rect_filled(rect, 4.0, Color32::from_rgb(11, 14, 20));
            painter.rect_stroke(
                rect,
                4.0,
                Stroke::new(1.0, Color32::from_rgb(38, 52, 70)),
                egui::StrokeKind::Inside,
            );

            // Grid lines
            for i in 1..4 {
                let gx = rect.min.x + (i as f32 / 4.0) * rect.width();
                painter.line_segment(
                    [pos2(gx, rect.min.y), pos2(gx, rect.max.y)],
                    Stroke::new(1.0, Color32::from_rgb(24, 30, 42)),
                );
            }
            for j in 1..3 {
                let gy = rect.min.y + (j as f32 / 3.0) * rect.height();
                painter.line_segment(
                    [pos2(rect.min.x, gy), pos2(rect.max.x, gy)],
                    Stroke::new(1.0, Color32::from_rgb(24, 30, 42)),
                );
            }

            let base_y = rect.max.y - 8.0;
            let plot_h = (rect.height() - 20.0).max(16.0);
            let mix = config.mix.clamp(0.0, 1.0);
            let room = config.room_size.clamp(0.1, 0.95);
            let decay_rate = 6.5 - room * 5.2; // higher room_size = longer tail
            let active_alpha = if config.enabled { 1.0 } else { 0.35 };

            // Early reflections
            let refl_count = 6;
            for r in 0..refl_count {
                let t = (r as f32 + 0.5) / 14.0 * (0.6 + room * 0.8);
                let x = rect.min.x + t * rect.width();
                let amp = (1.0 - r as f32 * 0.13).max(0.15) * (0.25 + mix * 0.75) * active_alpha;
                let y = base_y - amp * plot_h * 0.85;
                painter.line_segment(
                    [pos2(x, base_y), pos2(x, y)],
                    Stroke::new(
                        2.0,
                        Color32::from_rgba_unmultiplied(120, 220, 255, (180.0 * active_alpha) as u8),
                    ),
                );
            }

            // Exponential decay curve
            let steps = 64;
            let mut curve_pts = Vec::with_capacity(steps + 1);
            for s in 0..=steps {
                let t = s as f32 / steps as f32;
                let x = rect.min.x + t * rect.width();
                let env = (-decay_rate * t).exp() * (0.18 + mix * 0.82) * active_alpha;
                let shimmer = 1.0 - 0.08 * (t * 28.0 + room * 10.0).sin().abs();
                let y = base_y - env * shimmer * plot_h;
                curve_pts.push(pos2(x, y));
            }
            for s in 0..steps {
                let p0 = curve_pts[s];
                let p1 = curve_pts[s + 1];
                painter.line_segment(
                    [p0, pos2(p0.x, base_y)],
                    Stroke::new(rect.width() / steps as f32 + 1.0, accent_dim.gamma_multiply(active_alpha)),
                );
                painter.line_segment(
                    [p0, p1],
                    Stroke::new(2.0, accent.gamma_multiply(active_alpha)),
                );
            }

            painter.text(
                pos2(rect.max.x - 8.0, rect.min.y + 8.0),
                egui::Align2::RIGHT_TOP,
                format!("RT60 ~{:.1}s · Wet {:.0}%", 0.4 + room * 3.8, mix * 100.0),
                egui::FontId::monospace(10.0),
                Color32::from_rgb(160, 210, 240),
            );

            ui.add_space(8.0);

            changed |= param_row(
                ui,
                "Room Size",
                format!("{:.0}%", config.room_size * 100.0),
                accent,
                |ui| {
                    ui.add(
                        egui::Slider::new(&mut config.room_size, 0.1..=0.95)
                            .show_value(false)
                            .step_by(0.01),
                    )
                    .changed()
                },
            );
            changed |= param_row(
                ui,
                "Wet Mix",
                format!("{:.0}%", config.mix * 100.0),
                accent,
                |ui| {
                    ui.add(
                        egui::Slider::new(&mut config.mix, 0.0..=1.0)
                            .show_value(false)
                            .step_by(0.01),
                    )
                    .changed()
                },
            );
        });

    changed
}

/// Studio Stereo Delay UI with ping-pong tap visualizer.
pub fn show_delay_editor(ui: &mut egui::Ui, config: &mut DelayConfig) -> bool {
    let mut changed = false;
    let accent = Color32::from_rgb(185, 130, 255);
    let accent_r = Color32::from_rgb(255, 185, 70);

    egui::Frame::group(ui.style())
        .fill(Color32::from_rgb(20, 18, 28))
        .stroke(Stroke::new(1.0, Color32::from_rgb(66, 52, 92)))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            changed |= fx_header(ui, "🔁 STEREO DELAY", "Ping-Pong", &mut config.enabled, accent);
            ui.add_space(6.0);

            let desired = vec2(ui.available_width().max(260.0), 118.0);
            let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
            let painter = ui.painter_at(rect);

            painter.rect_filled(rect, 4.0, Color32::from_rgb(12, 11, 18));
            painter.rect_stroke(
                rect,
                4.0,
                Stroke::new(1.0, Color32::from_rgb(48, 38, 68)),
                egui::StrokeKind::Inside,
            );

            let mid_y = rect.center().y;
            painter.line_segment(
                [pos2(rect.min.x, mid_y), pos2(rect.max.x, mid_y)],
                Stroke::new(1.0, Color32::from_rgb(35, 30, 48)),
            );

            let active_alpha = if config.enabled { 1.0 } else { 0.35 };
            let fb = config.feedback.clamp(0.0, 0.92);
            let mix = config.mix.clamp(0.0, 1.0);
            let half_h = (rect.height() * 0.40).max(12.0);
            let taps = 8usize;

            // Dry impulse
            let dry_x = rect.min.x + 16.0;
            painter.line_segment(
                [pos2(dry_x, mid_y - half_h * 0.9), pos2(dry_x, mid_y + half_h * 0.9)],
                Stroke::new(2.5, Color32::from_rgba_unmultiplied(230, 235, 245, (200.0 * active_alpha) as u8)),
            );

            // Ping-pong echo taps (L above center, R below center)
            let span_w = (rect.width() - 36.0).max(40.0);
            let time_scale = (config.time_ms / 1200.0).clamp(0.25, 1.0);
            for t in 1..=taps {
                let x = dry_x + (t as f32 / taps as f32) * span_w * (0.45 + time_scale * 0.55);
                if x > rect.max.x - 8.0 {
                    break;
                }
                let amp = fb.powi((t - 1) as i32) * (0.2 + mix * 0.8) * active_alpha;
                let h = amp * half_h;
                if t % 2 == 1 {
                    // Left channel
                    painter.rect_filled(
                        Rect::from_min_max(pos2(x - 3.0, mid_y - h), pos2(x + 3.0, mid_y)),
                        1.5,
                        accent.gamma_multiply(active_alpha),
                    );
                } else {
                    // Right channel
                    painter.rect_filled(
                        Rect::from_min_max(pos2(x - 3.0, mid_y), pos2(x + 3.0, mid_y + h)),
                        1.5,
                        accent_r.gamma_multiply(active_alpha),
                    );
                }
            }

            painter.text(
                pos2(rect.max.x - 8.0, rect.min.y + 8.0),
                egui::Align2::RIGHT_TOP,
                format!("{:.0} ms · FB {:.0}% · L/R", config.time_ms, fb * 100.0),
                egui::FontId::monospace(10.0),
                Color32::from_rgb(200, 175, 240),
            );

            ui.add_space(8.0);

            changed |= param_row(
                ui,
                "Time",
                format!("{:.0} ms", config.time_ms),
                accent,
                |ui| {
                    ui.add(
                        egui::Slider::new(&mut config.time_ms, 1.0..=2000.0)
                            .show_value(false)
                            .logarithmic(true),
                    )
                    .changed()
                },
            );
            changed |= param_row(
                ui,
                "Feedback",
                format!("{:.0}%", config.feedback * 100.0),
                accent,
                |ui| {
                    ui.add(
                        egui::Slider::new(&mut config.feedback, 0.0..=0.92)
                            .show_value(false)
                            .step_by(0.01),
                    )
                    .changed()
                },
            );
            changed |= param_row(
                ui,
                "Wet Mix",
                format!("{:.0}%", config.mix * 100.0),
                accent,
                |ui| {
                    ui.add(
                        egui::Slider::new(&mut config.mix, 0.0..=1.0)
                            .show_value(false)
                            .step_by(0.01),
                    )
                    .changed()
                },
            );
        });

    changed
}

/// Studio Compressor UI with live dB transfer-curve visualizer.
pub fn show_compressor_editor(ui: &mut egui::Ui, config: &mut CompressorConfig) -> bool {
    let mut changed = false;
    let accent = Color32::from_rgb(70, 225, 165);

    egui::Frame::group(ui.style())
        .fill(Color32::from_rgb(16, 24, 22))
        .stroke(Stroke::new(1.0, Color32::from_rgb(44, 78, 66)))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            changed |= fx_header(ui, "🔧 COMPRESSOR", "Dynamics", &mut config.enabled, accent);
            ui.add_space(6.0);

            let desired = vec2(ui.available_width().max(260.0), 124.0);
            let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
            let painter = ui.painter_at(rect);

            painter.rect_filled(rect, 4.0, Color32::from_rgb(10, 16, 14));
            painter.rect_stroke(
                rect,
                4.0,
                Stroke::new(1.0, Color32::from_rgb(36, 60, 52)),
                egui::StrokeKind::Inside,
            );

            // Grid
            for i in 1..4 {
                let t = i as f32 / 4.0;
                let gx = rect.min.x + t * rect.width();
                let gy = rect.min.y + t * rect.height();
                painter.line_segment(
                    [pos2(gx, rect.min.y), pos2(gx, rect.max.y)],
                    Stroke::new(1.0, Color32::from_rgb(20, 32, 28)),
                );
                painter.line_segment(
                    [pos2(rect.min.x, gy), pos2(rect.max.x, gy)],
                    Stroke::new(1.0, Color32::from_rgb(20, 32, 28)),
                );
            }

            // 1:1 unity reference line
            painter.line_segment(
                [pos2(rect.min.x, rect.max.y), pos2(rect.max.x, rect.min.y)],
                Stroke::new(1.0, Color32::from_rgb(55, 72, 66)),
            );

            let active_alpha = if config.enabled { 1.0 } else { 0.35 };
            let thresh = config.threshold_db.clamp(-60.0, 0.0);
            let ratio = config.ratio.max(1.0);
            let makeup = config.makeup_db.clamp(0.0, 24.0);

            let db_to_xy = |in_db: f32, out_db: f32| -> egui::Pos2 {
                let tx = ((in_db + 60.0) / 60.0).clamp(0.0, 1.0);
                let ty = ((out_db + 60.0) / 60.0).clamp(0.0, 1.0);
                pos2(rect.min.x + tx * rect.width(), rect.max.y - ty * rect.height())
            };
            let comp_out = |in_db: f32| -> f32 {
                let base = if in_db <= thresh {
                    in_db
                } else {
                    thresh + (in_db - thresh) / ratio
                };
                (base + makeup).clamp(-60.0, 0.0)
            };

            let steps = 60;
            let mut prev = db_to_xy(-60.0, comp_out(-60.0));
            for s in 1..=steps {
                let in_db = -60.0 + (s as f32 / steps as f32) * 60.0;
                let curr = db_to_xy(in_db, comp_out(in_db));
                painter.line_segment(
                    [prev, curr],
                    Stroke::new(2.2, accent.gamma_multiply(active_alpha)),
                );
                prev = curr;
            }

            // Threshold knee dot
            let knee = db_to_xy(thresh, comp_out(thresh));
            painter.circle_filled(knee, 4.5, accent.gamma_multiply(active_alpha));

            painter.text(
                pos2(rect.max.x - 8.0, rect.min.y + 8.0),
                egui::Align2::RIGHT_TOP,
                format!("{:.1} dB · {:.1}:1", thresh, ratio),
                egui::FontId::monospace(10.0),
                Color32::from_rgb(160, 230, 200),
            );

            ui.add_space(8.0);

            changed |= param_row(
                ui,
                "Threshold",
                format!("{:.1} dB", config.threshold_db),
                accent,
                |ui| {
                    ui.add(
                        egui::Slider::new(&mut config.threshold_db, -60.0..=0.0).show_value(false),
                    )
                    .changed()
                },
            );
            changed |= param_row(
                ui,
                "Ratio",
                format!("{:.1}:1", config.ratio),
                accent,
                |ui| {
                    ui.add(
                        egui::Slider::new(&mut config.ratio, 1.0..=20.0)
                            .show_value(false)
                            .step_by(0.1),
                    )
                    .changed()
                },
            );
            changed |= param_row(
                ui,
                "Attack",
                format!("{:.1} ms", config.attack_ms),
                accent,
                |ui| {
                    ui.add(
                        egui::Slider::new(&mut config.attack_ms, 0.1..=200.0)
                            .show_value(false)
                            .logarithmic(true),
                    )
                    .changed()
                },
            );
            changed |= param_row(
                ui,
                "Release",
                format!("{:.0} ms", config.release_ms),
                accent,
                |ui| {
                    ui.add(
                        egui::Slider::new(&mut config.release_ms, 5.0..=2000.0)
                            .show_value(false)
                            .logarithmic(true),
                    )
                    .changed()
                },
            );
            changed |= param_row(
                ui,
                "Makeup",
                format!("{:+.1} dB", config.makeup_db),
                accent,
                |ui| {
                    ui.add(
                        egui::Slider::new(&mut config.makeup_db, 0.0..=24.0)
                            .show_value(false)
                            .step_by(0.1),
                    )
                    .changed()
                },
            );
        });

    changed
}
