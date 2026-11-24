use egui::{Color32, Rect, Response, Sense, Stroke, Ui, Widget, pos2, vec2};

pub struct PeakMeter {
    peak_l: f32,
    peak_r: f32,
    size: egui::Vec2,
}

impl PeakMeter {
    pub fn new(peak_l: f32, peak_r: f32) -> Self {
        Self {
            peak_l,
            peak_r,
            size: vec2(40.0, 160.0),
        }
    }

    pub fn size(mut self, size: egui::Vec2) -> Self {
        self.size = size;
        self
    }

    /// Converts linear amplitude [0.0, 1.0+] to a normalized [0.0, 1.0] height using a -60dB range.
    fn linear_to_normalized_height(val: f32) -> f32 {
        if val <= 1e-4 {
            return 0.0;
        }
        let db = 20.0 * val.log10();
        // Map -60 dB to 0.0, 0 dB to 0.85, +6 dB to 1.0
        let norm = (db + 60.0) / 66.0;
        norm.clamp(0.0, 1.0)
    }

    fn color_for_fraction(frac: f32) -> Color32 {
        if frac > 0.90 {
            Color32::from_rgb(235, 60, 60) // Red (clipping / hot)
        } else if frac > 0.70 {
            Color32::from_rgb(235, 185, 50) // Yellow
        } else {
            Color32::from_rgb(50, 190, 90) // Green
        }
    }
}

impl Widget for PeakMeter {
    fn ui(self, ui: &mut Ui) -> Response {
        let (rect, response) = ui.allocate_exact_size(self.size, Sense::hover());

        if ui.is_rect_visible(rect) {
            let painter = ui.painter();

            // Background
            painter.rect_filled(rect, 4.0, Color32::from_rgb(25, 25, 28));
            painter.rect_stroke(
                rect,
                4.0,
                Stroke::new(1.0, Color32::from_rgb(45, 45, 50)),
                egui::StrokeKind::Inside,
            );

            let bar_width = (rect.width() - 8.0) / 2.0;
            let bar_height = rect.height() - 8.0;

            let h_l = (Self::linear_to_normalized_height(self.peak_l) * bar_height).round();
            let h_r = (Self::linear_to_normalized_height(self.peak_r) * bar_height).round();

            // Left Bar
            let l_rect = Rect::from_min_size(
                pos2(rect.min.x + 3.0, rect.max.y - 4.0 - h_l),
                vec2(bar_width - 1.0, h_l),
            );
            if h_l > 0.0 {
                let col_l = Self::color_for_fraction(h_l / bar_height);
                painter.rect_filled(l_rect, 1.0, col_l);
            }

            // Right Bar
            let r_rect = Rect::from_min_size(
                pos2(rect.min.x + 4.0 + bar_width, rect.max.y - 4.0 - h_r),
                vec2(bar_width - 1.0, h_r),
            );
            if h_r > 0.0 {
                let col_r = Self::color_for_fraction(h_r / bar_height);
                painter.rect_filled(r_rect, 1.0, col_r);
            }

            // Draw -6dB and 0dB guideline ticks
            let zero_db_y = rect.max.y - 4.0 - (60.0 / 66.0 * bar_height);
            painter.line_segment(
                [
                    pos2(rect.min.x + 1.0, zero_db_y),
                    pos2(rect.max.x - 1.0, zero_db_y),
                ],
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 60)),
            );
        }

        response
    }
}
