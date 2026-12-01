use crate::audio::{AudioClip, TransportClock};
use egui::{Color32, Rect, Response, Sense, Stroke, Ui, pos2, vec2};

pub struct TimelineView<'a> {
    clip: &'a AudioClip,
    playhead_frame: usize,
    clock: Option<&'a TransportClock>,
    height: f32,
    seek_target: Option<usize>,
    selection: Option<(usize, usize)>,
    selection_anchor: Option<usize>,
}

impl<'a> TimelineView<'a> {
    pub fn new(clip: &'a AudioClip, playhead_frame: usize) -> Self {
        Self {
            clip,
            playhead_frame,
            clock: None,
            height: 120.0,
            seek_target: None,
            selection: None,
            selection_anchor: None,
        }
    }

    pub fn clock(mut self, clock: &'a TransportClock) -> Self {
        self.clock = Some(clock);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn selection(mut self, selection: Option<(usize, usize)>, anchor: Option<usize>) -> Self {
        self.selection = selection;
        self.selection_anchor = anchor;
        self
    }

    pub fn show(
        mut self,
        ui: &mut Ui,
    ) -> (
        Response,
        Option<usize>,
        Option<(usize, usize)>,
        Option<usize>,
    ) {
        let available_width = ui.available_width().max(200.0);
        let desired_size = vec2(available_width, self.height);
        let (rect, response) = ui.allocate_exact_size(desired_size, Sense::click_and_drag());

        let pointer_frame = response.interact_pointer_pos().map(|mouse_pos| {
            let norm_x = ((mouse_pos.x - rect.min.x) / rect.width()).clamp(0.0, 1.0);
            (norm_x * self.clip.frames as f32).round() as usize
        });
        if response.drag_started() {
            self.selection_anchor = pointer_frame;
        }
        if (response.dragged() || response.drag_stopped())
            && let (Some(anchor), Some(current)) = (self.selection_anchor, pointer_frame)
        {
            let start = anchor.min(current);
            let end = anchor.max(current);
            self.selection = (end > start).then_some((start, end));
        }
        if response.drag_stopped() {
            self.selection_anchor = None;
        }
        if response.clicked() {
            self.selection = None;
            self.seek_target = pointer_frame;
        }

        if ui.is_rect_visible(rect) {
            let painter = ui.painter();

            // 1. Background & Border
            painter.rect_filled(rect, 6.0, Color32::from_rgb(18, 19, 23));
            painter.rect_stroke(
                rect,
                6.0,
                Stroke::new(1.0, Color32::from_rgb(45, 48, 58)),
                egui::StrokeKind::Inside,
            );

            if let Some((start_frame, end_frame)) = self.selection {
                let selection_start_x =
                    rect.min.x + start_frame as f32 / self.clip.frames.max(1) as f32 * rect.width();
                let selection_end_x =
                    rect.min.x + end_frame as f32 / self.clip.frames.max(1) as f32 * rect.width();
                let selection_rect = Rect::from_min_max(
                    pos2(selection_start_x, rect.min.y),
                    pos2(selection_end_x, rect.max.y),
                );
                painter.rect_filled(
                    selection_rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(35, 185, 210, 45),
                );
                for x in [selection_start_x, selection_end_x] {
                    painter.line_segment(
                        [pos2(x, rect.min.y), pos2(x, rect.max.y)],
                        Stroke::new(2.0, Color32::from_rgb(35, 205, 225)),
                    );
                }
            }

            // 2. Timeline Grid: Musical Bars & Beats or Seconds
            if let Some(clock) = self.clock {
                let frames_per_beat = clock.frames_per_beat();
                let frames_per_bar = clock.frames_per_bar();

                if self.clip.frames > 0 && frames_per_bar > 0.0 {
                    let total_bars = (self.clip.frames as f64 / frames_per_bar).ceil() as usize;

                    for b in 0..=total_bars {
                        let bar_frame = b as f64 * frames_per_bar;
                        let norm_x = bar_frame / self.clip.frames as f64;
                        let bar_x = rect.min.x + (norm_x as f32) * rect.width();

                        if bar_x <= rect.max.x {
                            // Solid bar division line
                            painter.line_segment(
                                [pos2(bar_x, rect.min.y), pos2(bar_x, rect.max.y)],
                                Stroke::new(
                                    1.2,
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 55),
                                ),
                            );

                            // Bar number label at top
                            painter.text(
                                pos2(bar_x + 3.0, rect.min.y + 3.0),
                                egui::Align2::LEFT_TOP,
                                format!("{}", b + 1),
                                egui::FontId::monospace(10.0),
                                Color32::from_rgb(200, 215, 230),
                            );

                            // Draw subtle beat subdivision ticks inside the bar
                            for beat in 1..clock.time_sig_num {
                                let beat_frame = bar_frame + beat as f64 * frames_per_beat;
                                let norm_bx = beat_frame / self.clip.frames as f64;
                                let beat_x = rect.min.x + (norm_bx as f32) * rect.width();

                                if beat_x < rect.max.x {
                                    painter.line_segment(
                                        [pos2(beat_x, rect.min.y + 12.0), pos2(beat_x, rect.max.y)],
                                        Stroke::new(
                                            1.0,
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 18),
                                        ),
                                    );
                                }
                            }
                        }
                    }
                }
            } else {
                // Fallback to seconds grid
                let duration_sec = self.clip.duration_seconds();
                if duration_sec > 0.0 {
                    let total_seconds = duration_sec.ceil() as usize;
                    for sec in 0..=total_seconds {
                        let sec_x = rect.min.x + (sec as f32 / duration_sec) * rect.width();
                        if sec_x <= rect.max.x {
                            painter.line_segment(
                                [pos2(sec_x, rect.min.y), pos2(sec_x, rect.max.y)],
                                Stroke::new(
                                    1.0,
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 25),
                                ),
                            );
                            painter.text(
                                pos2(sec_x + 3.0, rect.min.y + 3.0),
                                egui::Align2::LEFT_TOP,
                                format!("{sec}s"),
                                egui::FontId::monospace(10.0),
                                Color32::from_rgba_unmultiplied(200, 200, 210, 100),
                            );
                        }
                    }
                }
            }

            // 3. Center zero-crossing line
            let center_y = rect.center().y + 8.0;
            let half_h = (rect.height() - 24.0) * 0.45;

            painter.line_segment(
                [pos2(rect.min.x, center_y), pos2(rect.max.x, center_y)],
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 30)),
            );

            // 4. Waveform Envelope from LOD Precomputed Peaks
            let num_peaks = self.clip.peaks.len();
            if num_peaks > 0 {
                let wave_color = Color32::from_rgb(0, 215, 175);
                let wave_fill = Color32::from_rgba_unmultiplied(0, 215, 175, 40);

                let x_step = rect.width() / num_peaks as f32;

                for (i, &(min_s, max_s)) in self.clip.peaks.iter().enumerate() {
                    let x = rect.min.x + i as f32 * x_step;
                    let y_top = center_y - (max_s.clamp(-1.0, 1.0) * half_h);
                    let y_bottom = center_y - (min_s.clamp(-1.0, 1.0) * half_h);

                    painter.line_segment(
                        [pos2(x, y_top), pos2(x, y_bottom.max(y_top + 1.0))],
                        Stroke::new(x_step.max(1.0), wave_color),
                    );

                    let fill_rect = Rect::from_min_max(
                        pos2(x, y_top),
                        pos2(x + x_step.max(1.0), y_bottom.max(y_top + 1.0)),
                    );
                    painter.rect_filled(fill_rect, 0.0, wave_fill);
                }
            }

            // 5. Playhead indicator
            if self.clip.frames > 0 {
                let norm_playhead =
                    (self.playhead_frame as f32 / self.clip.frames as f32).clamp(0.0, 1.0);
                let playhead_x = rect.min.x + norm_playhead * rect.width();

                // Vertical cursor line
                painter.line_segment(
                    [pos2(playhead_x, rect.min.y), pos2(playhead_x, rect.max.y)],
                    Stroke::new(2.0, Color32::WHITE),
                );

                // Playhead flag / cursor marker at top
                let marker_size = 6.0;
                let marker_shape = vec![
                    pos2(playhead_x - marker_size, rect.min.y),
                    pos2(playhead_x + marker_size, rect.min.y),
                    pos2(playhead_x, rect.min.y + marker_size * 1.5),
                ];
                painter.add(egui::Shape::convex_polygon(
                    marker_shape,
                    Color32::from_rgb(255, 230, 80),
                    Stroke::NONE,
                ));
            }

            // 6. Timecode readout in corner
            let cur_time = self.playhead_frame as f32 / self.clip.sample_rate as f32;
            let duration_sec = self.clip.duration_seconds();
            let timecode = format!("{:.2}s / {:.2}s", cur_time, duration_sec);
            painter.text(
                pos2(rect.max.x - 8.0, rect.max.y - 6.0),
                egui::Align2::RIGHT_BOTTOM,
                timecode,
                egui::FontId::monospace(11.0),
                Color32::from_rgb(220, 220, 230),
            );
        }

        (
            response,
            self.seek_target,
            self.selection,
            self.selection_anchor,
        )
    }
}
