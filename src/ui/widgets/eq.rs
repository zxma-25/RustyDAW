use crate::audio::effects::{BiquadCoefficients, EqBandType, EqConfig, NUM_EQ_BANDS};
use egui::{Color32, Rect, Stroke, Ui, pos2, vec2};

pub struct ParametricEqView<'a> {
    config: &'a mut EqConfig,
    active_band: &'a mut usize,
    sample_rate: f32,
    spectrum_levels: Option<&'a [f32; 8]>,
}

impl<'a> ParametricEqView<'a> {
    pub fn new(
        config: &'a mut EqConfig,
        active_band: &'a mut usize,
        sample_rate: f32,
        spectrum_levels: Option<&'a [f32; 8]>,
    ) -> Self {
        Self {
            config,
            active_band,
            sample_rate: if sample_rate > 1000.0 { sample_rate } else { 48_000.0 },
            spectrum_levels,
        }
    }

    pub fn show(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;

        ui.vertical(|ui| {
            // Header: Status, description & global enable
            ui.horizontal(|ui| {
                if ui.checkbox(&mut self.config.enabled, "Master Enabled").changed() {
                    changed = true;
                }
                ui.separator();
                ui.label(
                    egui::RichText::new("8-Band Parametric Equalizer")
                        .small()
                        .italics()
                        .color(Color32::from_rgb(180, 195, 215)),
                );
            });

            ui.add_space(4.0);

            // Frequency response & real-time spectrum display
            let graph_changed = self.render_curve(ui);
            if graph_changed {
                changed = true;
            }

            ui.add_space(8.0);

            // Band selector tabs
            let band_select_changed = self.render_band_selector(ui);
            if band_select_changed {
                changed = true;
            }

            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);

            // Selected band controls
            let controls_changed = self.render_band_controls(ui);
            if controls_changed {
                changed = true;
            }
        });

        changed
    }

    fn render_curve(&mut self, ui: &mut Ui) -> bool {
        let desired_size = vec2(ui.available_width().max(300.0), 160.0);
        let (rect, response) = ui.allocate_exact_size(desired_size, egui::Sense::click_and_drag());
        let painter = ui.painter_at(rect);

        // Background
        painter.rect_filled(rect, 4.0, Color32::from_rgb(20, 22, 28));
        painter.rect_stroke(
            rect,
            4.0,
            Stroke::new(1.0, Color32::from_rgb(45, 50, 62)),
            egui::StrokeKind::Inside,
        );

        let min_f = 20.0f32;
        let max_f = (self.sample_rate * 0.48).min(22_000.0);
        let min_log = min_f.log10();
        let max_log = max_f.log10();

        let min_db = -18.0f32;
        let max_db = 18.0f32;

        let freq_to_x = |f: f32| -> f32 {
            let log_f = f.clamp(min_f, max_f).log10();
            let norm = (log_f - min_log) / (max_log - min_log);
            rect.left() + norm * rect.width()
        };

        let x_to_freq = |x: f32| -> f32 {
            let norm = ((x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            10.0_f32.powf(min_log + norm * (max_log - min_log))
        };

        let db_to_y = |db: f32| -> f32 {
            let norm = (db.clamp(min_db, max_db) - min_db) / (max_db - min_db);
            rect.bottom() - norm * rect.height()
        };

        let y_to_db = |y: f32| -> f32 {
            let norm = ((rect.bottom() - y) / rect.height()).clamp(0.0, 1.0);
            min_db + norm * (max_db - min_db)
        };

        // Grid lines (dB)
        for &db in &[-12.0, -6.0, 0.0, 6.0, 12.0] {
            let y = db_to_y(db);
            let stroke = if (db as i32) == 0 {
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(200, 210, 230, 80))
            } else {
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(100, 115, 140, 35))
            };
            painter.line_segment([pos2(rect.left(), y), pos2(rect.max.x, y)], stroke);
            painter.text(
                pos2(rect.left() + 3.0, y - 2.0),
                egui::Align2::LEFT_BOTTOM,
                format!("{:+1.0}dB", db),
                egui::FontId::proportional(8.0),
                Color32::from_rgb(100, 115, 135),
            );
        }

        // Grid lines (Frequency)
        for &freq in &[50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0] {
            if freq >= min_f && freq <= max_f {
                let x = freq_to_x(freq);
                painter.line_segment(
                    [pos2(x, rect.top()), pos2(x, rect.bottom())],
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(100, 115, 140, 35)),
                );
                let label = if freq >= 1000.0 {
                    format!("{:.0}k", freq / 1000.0)
                } else {
                    format!("{:.0}", freq)
                };
                painter.text(
                    pos2(x, rect.bottom() - 2.0),
                    egui::Align2::CENTER_BOTTOM,
                    label,
                    egui::FontId::proportional(8.0),
                    Color32::from_rgb(100, 115, 135),
                );
            }
        }

        // Spectrum activity display under curves
        if let Some(spectrum) = self.spectrum_levels {
            for (idx, &level) in spectrum.iter().enumerate() {
                if idx < NUM_EQ_BANDS {
                    let band_freq = self.config.bands[idx].frequency_hz;
                    let x = freq_to_x(band_freq);
                    let bar_w = (rect.width() / 16.0).clamp(4.0, 16.0);
                    let norm_level = level.clamp(0.0, 1.0);
                    let bar_h = norm_level * rect.height() * 0.75;
                    let bar_rect = Rect::from_min_size(
                        pos2(x - bar_w * 0.5, rect.bottom() - bar_h),
                        vec2(bar_w, bar_h),
                    );
                    painter.rect_filled(
                        bar_rect,
                        2.0,
                        Color32::from_rgba_unmultiplied(60, 180, 220, (norm_level * 70.0) as u8 + 10),
                    );
                }
            }
        }

        // Precompute coefficients for each band
        let band_coeffs: [BiquadCoefficients; NUM_EQ_BANDS] =
            std::array::from_fn(|i| BiquadCoefficients::from_band(self.sample_rate, self.config.bands[i]));

        // Per-band response curves (dimmed colors)
        let steps = (rect.width() as usize).max(100);
        let band_colors = [
            Color32::from_rgb(230, 90, 80),   // Band 1
            Color32::from_rgb(240, 140, 50),  // Band 2
            Color32::from_rgb(245, 195, 60),  // Band 3
            Color32::from_rgb(80, 200, 120),  // Band 4
            Color32::from_rgb(45, 205, 200),  // Band 5
            Color32::from_rgb(60, 150, 240),  // Band 6
            Color32::from_rgb(160, 110, 240), // Band 7
            Color32::from_rgb(230, 90, 190),  // Band 8
        ];

        for i in 0..NUM_EQ_BANDS {
            if !self.config.bands[i].enabled {
                continue;
            }
            let is_sel = *self.active_band == i;
            let alpha = if is_sel { 140 } else { 45 };
            let (r, g, b) = (band_colors[i].r(), band_colors[i].g(), band_colors[i].b());
            let line_color = Color32::from_rgba_unmultiplied(r, g, b, alpha);

            let mut prev_pt: Option<egui::Pos2> = None;
            for step in 0..=steps {
                let x = rect.left() + (step as f32 / steps as f32) * rect.width();
                let f = x_to_freq(x);
                let mag = band_coeffs[i].magnitude_at(f, self.sample_rate);
                let db = 20.0 * mag.max(1e-5).log10();
                let y = db_to_y(db);
                let pt = pos2(x, y);
                if let Some(prev) = prev_pt {
                    painter.line_segment([prev, pt], Stroke::new(1.0, line_color));
                }
                prev_pt = Some(pt);
            }
        }

        // Combined response curve
        let mut prev_comb_pt: Option<egui::Pos2> = None;
        let comb_color = if self.config.enabled {
            Color32::from_rgb(240, 245, 255)
        } else {
            Color32::from_rgb(110, 115, 130)
        };

        for step in 0..=steps {
            let x = rect.left() + (step as f32 / steps as f32) * rect.width();
            let f = x_to_freq(x);
            let mut total_db = 0.0f32;
            if self.config.enabled {
                for i in 0..NUM_EQ_BANDS {
                    if self.config.bands[i].enabled {
                        let mag = band_coeffs[i].magnitude_at(f, self.sample_rate);
                        total_db += 20.0 * mag.max(1e-5).log10();
                    }
                }
            }
            let y = db_to_y(total_db);
            let pt = pos2(x, y);
            if let Some(prev) = prev_comb_pt {
                painter.line_segment([prev, pt], Stroke::new(2.0, comb_color));
            }
            prev_comb_pt = Some(pt);
        }

        // Interactive control points (handles) for each band
        let mut handle_dragged = false;
        let pointer_pos = response.interact_pointer_pos();

        for i in 0..NUM_EQ_BANDS {
            let band = &mut self.config.bands[i];
            let handle_x = freq_to_x(band.frequency_hz);
            let handle_y = db_to_y(band.gain_db);
            let handle_pos = pos2(handle_x, handle_y);
            let is_sel = *self.active_band == i;
            let radius = if is_sel { 7.0 } else { 5.0 };

            // Handle circle
            let fill_col = if band.enabled {
                band_colors[i]
            } else {
                Color32::from_rgb(80, 85, 95)
            };
            painter.circle_filled(handle_pos, radius, fill_col);
            painter.circle_stroke(
                handle_pos,
                radius,
                Stroke::new(
                    if is_sel { 2.0 } else { 1.0 },
                    if is_sel { Color32::WHITE } else { Color32::from_rgb(30, 32, 40) },
                ),
            );

            // Band label on handle
            painter.text(
                handle_pos,
                egui::Align2::CENTER_CENTER,
                format!("{}", i + 1),
                egui::FontId::proportional(8.0),
                if is_sel { Color32::BLACK } else { Color32::WHITE },
            );

            // Handle hit-testing
            if let Some(pos) = pointer_pos {
                if (pos - handle_pos).length() <= radius + 5.0 && response.clicked() {
                    *self.active_band = i;
                }
            }
        }

        // Handle dragging
        if response.dragged() {
            if let Some(pos) = pointer_pos {
                let active = *self.active_band;
                let new_f = x_to_freq(pos.x);
                let new_db = y_to_db(pos.y);
                self.config.bands[active].frequency_hz = new_f.clamp(20.0, max_f);
                self.config.bands[active].gain_db = (new_db * 10.0).round() / 10.0;
                handle_dragged = true;
            }
        }

        handle_dragged
    }

    fn render_band_selector(&mut self, ui: &mut Ui) -> bool {
        let changed = false;
        let band_colors = [
            Color32::from_rgb(230, 90, 80),
            Color32::from_rgb(240, 140, 50),
            Color32::from_rgb(245, 195, 60),
            Color32::from_rgb(80, 200, 120),
            Color32::from_rgb(45, 205, 200),
            Color32::from_rgb(60, 150, 240),
            Color32::from_rgb(160, 110, 240),
            Color32::from_rgb(230, 90, 190),
        ];

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for i in 0..NUM_EQ_BANDS {
                let is_sel = *self.active_band == i;
                let band = &mut self.config.bands[i];
                let (r, g, b) = (band_colors[i].r(), band_colors[i].g(), band_colors[i].b());

                let btn_bg = if is_sel {
                    Color32::from_rgb(r / 3 + 30, g / 3 + 30, b / 3 + 30)
                } else if band.enabled {
                    Color32::from_rgb(32, 35, 45)
                } else {
                    Color32::from_rgb(22, 24, 30)
                };

                let text_col = if !band.enabled {
                    Color32::from_rgb(110, 115, 125)
                } else if is_sel {
                    Color32::WHITE
                } else {
                    Color32::from_rgb(r, g, b)
                };

                let label = format!(
                    "{} B{} {}{:.0}dB",
                    band.band_type.symbol(),
                    i + 1,
                    if band.gain_db >= 0.0 { "+" } else { "" },
                    band.gain_db
                );

                let btn = egui::Button::new(
                    egui::RichText::new(label)
                        .small()
                        .strong()
                        .color(text_col),
                )
                .fill(btn_bg);

                if ui.add(btn).clicked() {
                    *self.active_band = i;
                }
            }
        });

        changed
    }

    fn render_band_controls(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        let active = *self.active_band;
        let band = &mut self.config.bands[active];

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("Band {} Configuration:", active + 1))
                    .strong()
                    .color(Color32::from_rgb(220, 230, 245)),
            );
            if ui.checkbox(&mut band.enabled, "Band Active").changed() {
                changed = true;
            }
            ui.add_space(8.0);
            ui.label("Filter Type:");
            let prev_type = band.band_type;
            egui::ComboBox::from_id_salt(format!("eq_band_type_{active}"))
                .selected_text(band.band_type.label())
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut band.band_type, EqBandType::LowShelf, EqBandType::LowShelf.label());
                    ui.selectable_value(&mut band.band_type, EqBandType::Peak, EqBandType::Peak.label());
                    ui.selectable_value(&mut band.band_type, EqBandType::HighShelf, EqBandType::HighShelf.label());
                });
            if band.band_type != prev_type {
                changed = true;
            }
        });

        ui.add_space(6.0);

        ui.columns(3, |columns| {
            // Frequency slider
            columns[0].vertical(|ui| {
                ui.label("Frequency (Hz):");
                let max_f = (self.sample_rate * 0.45).min(20_000.0);
                if ui
                    .add(
                        egui::Slider::new(&mut band.frequency_hz, 20.0..=max_f)
                            .suffix(" Hz")
                            .logarithmic(true),
                    )
                    .changed()
                {
                    changed = true;
                }
            });

            // Gain slider
            columns[1].vertical(|ui| {
                ui.label("Gain (dB):");
                if ui
                    .add(
                        egui::Slider::new(&mut band.gain_db, -18.0..=18.0)
                            .suffix(" dB")
                            .step_by(0.1),
                    )
                    .changed()
                {
                    changed = true;
                }
            });

            // Q slider
            columns[2].vertical(|ui| {
                ui.label("Q (Bandwidth):");
                if ui
                    .add(
                        egui::Slider::new(&mut band.q, 0.1..=10.0)
                            .step_by(0.01)
                            .logarithmic(true),
                    )
                    .changed()
                {
                    changed = true;
                }
            });
        });

        changed
    }
}
