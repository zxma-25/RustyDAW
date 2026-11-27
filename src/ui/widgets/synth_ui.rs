use egui::{Color32, FontId, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use std::f32::consts::PI;

/// Serum-styled rotary knob widget with customizable accent colors, range, suffix, and title.
pub fn serum_knob(
    ui: &mut Ui,
    value: &mut f32,
    min: f32,
    max: f32,
    title: &str,
    suffix: &str,
    accent: Color32,
    logarithmic: bool,
) -> bool {
    let original = *value;
    let size = vec2(38.0, 48.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());

    if response.dragged() {
        let delta_y = ui.input(|i| i.pointer.delta().y);
        let span = (max - min).abs().max(1e-4);
        let speed = if ui.input(|i| i.modifiers.shift) {
            0.001
        } else {
            0.005
        };
        if logarithmic && min > 0.0 {
            let log_min = min.ln();
            let log_max = max.ln();
            let cur_norm = ((*value).clamp(min, max).ln() - log_min) / (log_max - log_min);
            let new_norm = (cur_norm - delta_y * speed).clamp(0.0, 1.0);
            *value = (log_min + new_norm * (log_max - log_min)).exp();
        } else {
            *value = (*value - delta_y * speed * span).clamp(min, max);
        }
    }

    if response.double_clicked() {
        // Reset to midpoint or 0.0 if in range
        if (min..=max).contains(&0.0) {
            *value = 0.0;
        } else {
            *value = (min + max) * 0.5;
        }
    }

    let painter = ui.painter_at(rect);
    let center = pos2(rect.center().x, rect.top() + 18.0);
    let radius = 12.5;

    // Outer subtle bezel
    painter.circle_filled(center, radius + 2.0, Color32::from_rgb(18, 21, 26));
    painter.circle_stroke(
        center,
        radius + 2.0,
        Stroke::new(1.0, Color32::from_rgb(42, 48, 58)),
    );

    // Inner knob body
    painter.circle_filled(center, radius, Color32::from_rgb(28, 33, 42));

    let start_angle = PI * 0.75;
    let sweep = PI * 1.5;

    let norm = if logarithmic && min > 0.0 {
        (((*value).clamp(min, max).ln() - min.ln()) / (max.ln() - min.ln())).clamp(0.0, 1.0)
    } else {
        ((*value - min) / (max - min).max(1e-4)).clamp(0.0, 1.0)
    };
    let active_sweep = sweep * norm;

    // Track background
    let steps = 24;
    for i in 0..steps {
        let f0 = i as f32 / steps as f32;
        let f1 = (i + 1) as f32 / steps as f32;
        let a0 = start_angle + sweep * f0;
        let a1 = start_angle + sweep * f1;
        let p0 = pos2(center.x + radius * a0.cos(), center.y + radius * a0.sin());
        let p1 = pos2(center.x + radius * a1.cos(), center.y + radius * a1.sin());

        let color = if sweep * f1 <= active_sweep + 0.01 {
            accent
        } else {
            Color32::from_rgb(45, 52, 64)
        };
        painter.line_segment([p0, p1], Stroke::new(2.2, color));
    }

    // Glow dot on needle
    let needle_angle = start_angle + active_sweep;
    let needle_p = pos2(
        center.x + (radius - 3.5) * needle_angle.cos(),
        center.y + (radius - 3.5) * needle_angle.sin(),
    );
    painter.circle_filled(needle_p, 2.0, Color32::WHITE);
    painter.circle_stroke(needle_p, 3.0, Stroke::new(1.0, accent));

    // Title label on top
    painter.text(
        pos2(rect.center().x, rect.top() + 1.0),
        egui::Align2::CENTER_TOP,
        title,
        FontId::proportional(8.0),
        Color32::from_rgb(175, 188, 205),
    );

    // Formatted value under knob
    let formatted_val = if (*value).abs() >= 1000.0 {
        format!("{:.1}k{}", *value / 1000.0, suffix)
    } else if (*value).abs() >= 100.0 {
        format!("{:.0}{}", *value, suffix)
    } else if (*value).abs() >= 10.0 {
        format!("{:.1}{}", *value, suffix)
    } else {
        format!("{:.2}{}", *value, suffix)
    };
    painter.text(
        pos2(rect.center().x, rect.bottom() - 1.0),
        egui::Align2::CENTER_BOTTOM,
        formatted_val,
        FontId::monospace(7.5),
        if response.hovered() || response.dragged() {
            accent
        } else {
            Color32::from_rgb(140, 155, 175)
        },
    );

    response.on_hover_text(format!("{title}: {:.2}{suffix}\nDrag vertically to adjust, Shift for fine-tune, double-click to reset.", *value));

    (*value - original).abs() > 1e-6
}

/// Waveform visualizer screen with animated/curved wave drawing (Serum style).
pub fn serum_wave_screen(ui: &mut Ui, waveform: crate::audio::synth::Waveform, accent: Color32) {
    let size = vec2(ui.available_width().min(280.0).max(60.0), 32.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);

    // Screen border & glass fill
    painter.rect_filled(rect, 4.0, Color32::from_rgb(14, 17, 23));
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, Color32::from_rgb(38, 46, 58)),
        StrokeKind::Inside,
    );

    // Center grid line
    let mid_y = rect.center().y;
    painter.line_segment(
        [pos2(rect.left() + 4.0, mid_y), pos2(rect.right() - 4.0, mid_y)],
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(70, 85, 105, 70)),
    );

    // Waveform curve
    let w = rect.width() - 12.0;
    let h = (rect.height() - 14.0) * 0.5;
    let x_start = rect.left() + 6.0;

    let points: Vec<egui::Pos2> = (0..=50)
        .map(|i| {
            let phase = i as f32 / 50.0;
            let x = x_start + phase * w;
            let sample = match waveform {
                crate::audio::synth::Waveform::Sine => (phase * PI * 2.0).sin(),
                crate::audio::synth::Waveform::Triangle => 1.0 - 4.0 * (phase - 0.5).abs(),
                crate::audio::synth::Waveform::Saw => 2.0 * phase - 1.0,
                crate::audio::synth::Waveform::Square => {
                    if phase < 0.5 {
                        0.9
                    } else {
                        -0.9
                    }
                }
                crate::audio::synth::Waveform::Pulse => {
                    if phase < 0.25 {
                        0.9
                    } else {
                        -0.9
                    }
                }
            };
            let y = mid_y - sample * h;
            pos2(x, y)
        })
        .collect();

    for w in points.windows(2) {
        painter.line_segment([w[0], w[1]], Stroke::new(2.0, accent));
    }
}

/// Interactive/Visual SVF Filter Frequency Response Display.
pub fn serum_filter_screen(
    ui: &mut Ui,
    filter_type: crate::audio::synth::FilterType,
    cutoff_hz: &mut f32,
    resonance: &mut f32,
    enabled: bool,
) -> bool {
    let desired_size = vec2(ui.available_width().min(280.0).max(140.0), 62.0);
    let (rect, response) = ui.allocate_exact_size(desired_size, Sense::click_and_drag());
    let mut changed = false;

    if enabled && response.dragged() {
        let delta = ui.input(|i| i.pointer.delta());
        let cur_log = cutoff_hz.clamp(20.0, 20_000.0).log10();
        let min_log = 20.0f32.log10();
        let max_log = 20_000.0f32.log10();
        let new_log = (cur_log + delta.x * 0.008).clamp(min_log, max_log);
        *cutoff_hz = 10.0_f32.powf(new_log);

        *resonance = (*resonance - delta.y * 0.03).clamp(0.5, 10.0);
        changed = true;
    }

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, Color32::from_rgb(14, 18, 25));
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, Color32::from_rgb(40, 50, 65)),
        StrokeKind::Inside,
    );

    // Subtle grid
    for &f in &[100.0f32, 1000.0, 10000.0] {
        let norm_f = (f.log10() - 20.0f32.log10()) / (20_000.0f32.log10() - 20.0f32.log10());
        let x = rect.left() + norm_f * rect.width();
        painter.line_segment(
            [pos2(x, rect.top() + 4.0), pos2(x, rect.bottom() - 4.0)],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(50, 65, 85, 40)),
        );
    }

    let accent = if enabled {
        Color32::from_rgb(255, 150, 50) // Bright Serum Orange
    } else {
        Color32::from_rgb(80, 85, 95)
    };

    let min_log = 20.0f32.log10();
    let max_log = 20_000.0f32.log10();
    let cutoff_norm = ((*cutoff_hz).clamp(20.0, 20_000.0).log10() - min_log) / (max_log - min_log);
    let cutoff_x = rect.left() + cutoff_norm * rect.width();

    let points: Vec<egui::Pos2> = (0..=60)
        .map(|i| {
            let frac = i as f32 / 60.0;
            let x = rect.left() + frac * rect.width();
            let f = 10.0_f32.powf(min_log + frac * (max_log - min_log));
            let ratio = f / (*cutoff_hz).max(20.0);

            let q = *resonance;
            let resp = match filter_type {
                crate::audio::synth::FilterType::LowPass => {
                    1.0 / ((1.0 - ratio * ratio).powi(2) + (ratio / q).powi(2)).sqrt()
                }
                crate::audio::synth::FilterType::HighPass => {
                    (ratio * ratio) / ((1.0 - ratio * ratio).powi(2) + (ratio / q).powi(2)).sqrt()
                }
                crate::audio::synth::FilterType::BandPass => {
                    (ratio / q) / ((1.0 - ratio * ratio).powi(2) + (ratio / q).powi(2)).sqrt()
                }
            };
            let db = 20.0 * resp.max(1e-4).log10();
            let norm_y = ((db + 24.0) / 40.0).clamp(0.0, 1.0);
            let y = rect.bottom() - 8.0 - norm_y * (rect.height() - 16.0);
            pos2(x, y)
        })
        .collect();

    // Fill under curve
    let mut fill_pts = points.clone();
    fill_pts.push(pos2(rect.right(), rect.bottom() - 4.0));
    fill_pts.push(pos2(rect.left(), rect.bottom() - 4.0));
    painter.add(egui::Shape::convex_polygon(
        fill_pts,
        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 35),
        Stroke::NONE,
    ));

    for w in points.windows(2) {
        painter.line_segment([w[0], w[1]], Stroke::new(2.2, accent));
    }

    // Cutoff handle node
    let handle_y = rect.top() + 15.0;
    painter.circle_filled(pos2(cutoff_x, handle_y), 4.5, Color32::WHITE);
    painter.circle_stroke(pos2(cutoff_x, handle_y), 6.0, Stroke::new(1.5, accent));

    response.on_hover_text(format!(
        "Filter Cutoff: {:.0} Hz, Res: {:.2}\nDrag horizontally/vertically inside to shape curve.",
        *cutoff_hz, *resonance
    ));

    changed
}

/// Serum-style ADSR Envelope Interactive/Visual Curve Display.
pub fn serum_adsr_screen(
    ui: &mut Ui,
    adsr: &mut crate::audio::synth::AdsrConfig,
    accent: Color32,
    title: &str,
) -> bool {
    let desired_size = vec2(ui.available_width().min(280.0).max(140.0), 55.0);
    let (rect, response) = ui.allocate_exact_size(desired_size, Sense::hover());

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, Color32::from_rgb(14, 18, 25));
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, Color32::from_rgb(38, 48, 62)),
        StrokeKind::Inside,
    );

    // Title label
    painter.text(
        pos2(rect.left() + 6.0, rect.top() + 4.0),
        egui::Align2::LEFT_TOP,
        title,
        FontId::proportional(10.0),
        Color32::from_rgb(180, 195, 215),
    );

    let w = rect.width() - 16.0;
    let h = rect.height() - 26.0;
    let top_y = rect.top() + 18.0;
    let bot_y = top_y + h;

    let total_time = adsr.attack_ms + adsr.decay_ms + 400.0 + adsr.release_ms; // 400ms sustained display slice
    let p0 = pos2(rect.left() + 8.0, bot_y);

    let x1 = p0.x + (adsr.attack_ms / total_time) * w;
    let p1 = pos2(x1, top_y);

    let x2 = x1 + (adsr.decay_ms / total_time) * w;
    let sus_y = bot_y - adsr.sustain.clamp(0.0, 1.0) * h;
    let p2 = pos2(x2, sus_y);

    let x3 = x2 + (400.0 / total_time) * w;
    let p3 = pos2(x3, sus_y);

    let x4 = (x3 + (adsr.release_ms / total_time) * w).min(rect.right() - 8.0);
    let p4 = pos2(x4, bot_y);

    // Curve polygon fill
    let fill_pts = vec![
        p0,
        p1,
        p2,
        p3,
        p4,
        pos2(p4.x, bot_y),
        pos2(p0.x, bot_y),
    ];
    painter.add(egui::Shape::convex_polygon(
        fill_pts,
        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 40),
        Stroke::NONE,
    ));

    // Lines
    painter.line_segment([p0, p1], Stroke::new(2.0, accent));
    painter.line_segment([p1, p2], Stroke::new(2.0, accent));
    painter.line_segment([p2, p3], Stroke::new(2.0, accent));
    painter.line_segment([p3, p4], Stroke::new(2.0, accent));

    // Nodes
    for &pt in &[p1, p2, p3] {
        painter.circle_filled(pt, 2.5, Color32::WHITE);
    }

    response.on_hover_text(format!(
        "ADSR Envelope\nAttack: {:.1} ms\nDecay: {:.1} ms\nSustain: {:.2}\nRelease: {:.1} ms",
        adsr.attack_ms, adsr.decay_ms, adsr.sustain, adsr.release_ms
    ));

    false
}
