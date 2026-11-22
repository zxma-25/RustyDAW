use crate::audio::pattern::MidiPattern;
use crate::audio::{
    Arrangement, ArrangementClip, ArrangementClipKind, SnapGrid, TrackChannelStrip, TrackMetadata,
    TransportClock, MAX_TRACKS,
};
use egui::{pos2, vec2, Color32, CursorIcon, Rect, Sense, Stroke, Ui};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ArrangementDragMode {
    Move {
        clip_id: u64,
        orig_start_beat: f64,
        orig_track_idx: usize,
        click_beat: f64,
    },
    ResizeRight {
        clip_id: u64,
        orig_length: f64,
        click_beat: f64,
    },
    RulerSeek,
    MoveLoopStart {
        orig_bar: usize,
        click_beat: f64,
    },
    MoveLoopEnd {
        orig_bar: usize,
        click_beat: f64,
    },
}

#[derive(Debug, Clone)]
pub struct ArrangementState {
    pub selected_clip_id: Option<u64>,
    pub snap_grid: SnapGrid,
    pub beat_width: f32,  // Pixels per musical beat
    pub lane_height: f32, // Height of each track lane
    drag: Option<ArrangementDragMode>,
}

impl Default for ArrangementState {
    fn default() -> Self {
        Self {
            selected_clip_id: None,
            snap_grid: SnapGrid::Bar1,
            beat_width: 26.0,
            lane_height: 64.0,
            drag: None,
        }
    }
}

#[derive(Debug, Default)]
pub struct ArrangementOutput {
    pub seek_target_frame: Option<usize>,
    pub selected_clip_id: Option<u64>,
    pub open_editor_clip_id: Option<u64>,
    pub open_editor_pattern_part_idx: Option<usize>,
    pub delete_clip_id: Option<u64>,
    pub modified: bool,
}

pub struct ArrangementWidget<'a> {
    arrangement: &'a mut Arrangement,
    state: &'a mut ArrangementState,
    clock: &'a TransportClock,
    tracks: &'a [TrackMetadata; MAX_TRACKS],
    patterns: &'a [MidiPattern],
    track_strips: &'a mut [TrackChannelStrip; MAX_TRACKS],
    track_count: usize,
    playhead_frame: usize,
}

impl<'a> ArrangementWidget<'a> {
    pub const HEADER_WIDTH: f32 = 180.0;
    pub const RULER_HEIGHT: f32 = 28.0;
    pub const RESIZE_BORDER: f32 = 8.0;

    pub fn new(
        arrangement: &'a mut Arrangement,
        state: &'a mut ArrangementState,
        clock: &'a TransportClock,
        tracks: &'a [TrackMetadata; MAX_TRACKS],
        patterns: &'a [MidiPattern],
        track_strips: &'a mut [TrackChannelStrip; MAX_TRACKS],
        track_count: usize,
        playhead_frame: usize,
    ) -> Self {
        Self {
            arrangement,
            state,
            clock,
            tracks,
            patterns,
            track_strips,
            track_count,
            playhead_frame,
        }
    }

    pub fn show(self, ui: &mut Ui) -> ArrangementOutput {
        let mut output = ArrangementOutput::default();

        let beats_per_bar = self.clock.time_sig_num as f64;
        let total_beats = self.arrangement.total_beats(self.clock.time_sig_num);
        let grid_width = (total_beats as f32 * self.state.beat_width).max(400.0);
        let total_width = Self::HEADER_WIDTH + grid_width;
        let total_height =
            Self::RULER_HEIGHT + (self.track_count as f32 * self.state.lane_height) + 12.0;

        let desired_size = vec2(total_width.max(ui.available_width()), total_height);
        let (rect, response) = ui.allocate_exact_size(desired_size, Sense::click_and_drag());

        let painter = ui.painter();
        let grid_min_x = rect.min.x + Self::HEADER_WIDTH;
        let ruler_rect = Rect::from_min_max(
            pos2(grid_min_x, rect.min.y),
            pos2(rect.max.x, rect.min.y + Self::RULER_HEIGHT),
        );
        let grid_body_rect = Rect::from_min_max(
            pos2(grid_min_x, rect.min.y + Self::RULER_HEIGHT),
            pos2(rect.max.x, rect.max.y),
        );

        let pointer_pos = response.interact_pointer_pos();
        let current_mouse_beat = pointer_pos.map(|p| {
            let rel_x = p.x - grid_min_x;
            (rel_x / self.state.beat_width).max(0.0) as f64
        });

        // -------------------------------------------------------------
        // 1. DRAG & CLICK INTERACTION HANDLING
        // -------------------------------------------------------------
        if response.drag_started() {
            if let (Some(mouse_pos), Some(mouse_beat)) = (pointer_pos, current_mouse_beat) {
                if ruler_rect.contains(mouse_pos) {
                    // Check loop bracket handles
                    let loop_start_x = grid_min_x
                        + (self.arrangement.loop_start_bar.saturating_sub(1) as f64 * beats_per_bar)
                            as f32
                            * self.state.beat_width;
                    let loop_end_x = grid_min_x
                        + (self.arrangement.loop_end_bar as f64 * beats_per_bar) as f32
                            * self.state.beat_width;

                    if (mouse_pos.x - loop_start_x).abs() <= 10.0 {
                        self.state.drag = Some(ArrangementDragMode::MoveLoopStart {
                            orig_bar: self.arrangement.loop_start_bar,
                            click_beat: mouse_beat,
                        });
                    } else if (mouse_pos.x - loop_end_x).abs() <= 10.0 {
                        self.state.drag = Some(ArrangementDragMode::MoveLoopEnd {
                            orig_bar: self.arrangement.loop_end_bar,
                            click_beat: mouse_beat,
                        });
                    } else {
                        // Ruler click -> Seek
                        self.state.drag = Some(ArrangementDragMode::RulerSeek);
                        let target_frame =
                            (mouse_beat * self.clock.frames_per_beat()).round() as usize;
                        output.seek_target_frame = Some(target_frame);
                    }
                } else if grid_body_rect.contains(mouse_pos) {
                    // Find if a clip was clicked
                    let mut hit_clip: Option<(&ArrangementClip, bool)> = None;

                    for clip in self.arrangement.clips.iter().rev() {
                        let c_start_x =
                            grid_min_x + (clip.start_beat as f32 * self.state.beat_width);
                        let c_end_x =
                            c_start_x + (clip.length_beats as f32 * self.state.beat_width);
                        let c_top = rect.min.y
                            + Self::RULER_HEIGHT
                            + clip.track_idx as f32 * self.state.lane_height
                            + 4.0;
                        let c_bottom = rect.min.y
                            + Self::RULER_HEIGHT
                            + (clip.track_idx + 1) as f32 * self.state.lane_height
                            - 4.0;
                        let clip_rect =
                            Rect::from_min_max(pos2(c_start_x, c_top), pos2(c_end_x, c_bottom));

                        if clip_rect.contains(mouse_pos) {
                            let is_right_edge =
                                (mouse_pos.x - c_end_x).abs() <= Self::RESIZE_BORDER;
                            hit_clip = Some((clip, is_right_edge));
                            break;
                        }
                    }

                    if let Some((clip, is_right_edge)) = hit_clip {
                        self.state.selected_clip_id = Some(clip.id);
                        output.selected_clip_id = Some(clip.id);

                        if is_right_edge {
                            self.state.drag = Some(ArrangementDragMode::ResizeRight {
                                clip_id: clip.id,
                                orig_length: clip.length_beats,
                                click_beat: mouse_beat,
                            });
                        } else {
                            self.state.drag = Some(ArrangementDragMode::Move {
                                clip_id: clip.id,
                                orig_start_beat: clip.start_beat,
                                orig_track_idx: clip.track_idx,
                                click_beat: mouse_beat,
                            });
                        }
                    } else {
                        // Clicked empty area on grid -> deselect
                        self.state.selected_clip_id = None;
                        // Seek to clicked beat on grid
                        let target_frame =
                            (mouse_beat * self.clock.frames_per_beat()).round() as usize;
                        output.seek_target_frame = Some(target_frame);
                    }
                }
            }
        }

        // Handle Active Dragging
        if response.dragged() {
            if let (Some(mouse_pos), Some(mouse_beat)) = (pointer_pos, current_mouse_beat) {
                match self.state.drag {
                    Some(ArrangementDragMode::RulerSeek) => {
                        let target_frame =
                            (mouse_beat * self.clock.frames_per_beat()).round() as usize;
                        output.seek_target_frame = Some(target_frame);
                    }
                    Some(ArrangementDragMode::MoveLoopStart {
                        orig_bar,
                        click_beat,
                    }) => {
                        let delta_beats = mouse_beat - click_beat;
                        let delta_bars = (delta_beats / beats_per_bar).round() as isize;
                        let new_bar = ((orig_bar as isize + delta_bars).max(1) as usize)
                            .min(self.arrangement.loop_end_bar.saturating_sub(1));
                        if new_bar != self.arrangement.loop_start_bar {
                            self.arrangement.loop_start_bar = new_bar;
                            output.modified = true;
                        }
                    }
                    Some(ArrangementDragMode::MoveLoopEnd {
                        orig_bar,
                        click_beat,
                    }) => {
                        let delta_beats = mouse_beat - click_beat;
                        let delta_bars = (delta_beats / beats_per_bar).round() as isize;
                        let new_bar = ((orig_bar as isize + delta_bars) as usize)
                            .max(self.arrangement.loop_start_bar + 1)
                            .min(self.arrangement.total_bars + 1);
                        if new_bar != self.arrangement.loop_end_bar {
                            self.arrangement.loop_end_bar = new_bar;
                            output.modified = true;
                        }
                    }
                    Some(ArrangementDragMode::ResizeRight {
                        clip_id,
                        orig_length,
                        click_beat,
                    }) => {
                        let delta_beats = mouse_beat - click_beat;
                        let raw_length = orig_length + delta_beats;
                        self.arrangement
                            .resize_clip(clip_id, raw_length, self.state.snap_grid);
                        output.modified = true;
                    }
                    Some(ArrangementDragMode::Move {
                        clip_id,
                        orig_start_beat,
                        orig_track_idx: _,
                        click_beat,
                    }) => {
                        let delta_beats = mouse_beat - click_beat;
                        let raw_start = (orig_start_beat + delta_beats).max(0.0);
                        self.arrangement
                            .move_clip(clip_id, raw_start, self.state.snap_grid);

                        // Vertical lane movement
                        let track_y_rel = mouse_pos.y - (rect.min.y + Self::RULER_HEIGHT);
                        let target_lane = (track_y_rel / self.state.lane_height).floor() as isize;
                        if target_lane >= 0 && target_lane < self.track_count as isize {
                            if let Some(clip) = self.arrangement.find_clip_mut(clip_id) {
                                if clip.track_idx != target_lane as usize {
                                    clip.track_idx = target_lane as usize;
                                    output.modified = true;
                                }
                            }
                        }
                        output.modified = true;
                    }
                    None => {}
                }
            }
        }

        if response.drag_stopped() {
            self.state.drag = None;
        }

        // Double click check for opening editor (Piano Roll for MIDI / Waveform for Audio)
        if response.double_clicked() {
            if let Some(mouse_pos) = pointer_pos {
                for clip in self.arrangement.clips.iter().rev() {
                    let c_start_x = grid_min_x + (clip.start_beat as f32 * self.state.beat_width);
                    let c_end_x = c_start_x + (clip.length_beats as f32 * self.state.beat_width);
                    let c_top = rect.min.y
                        + Self::RULER_HEIGHT
                        + clip.track_idx as f32 * self.state.lane_height
                        + 4.0;
                    let c_bottom = rect.min.y
                        + Self::RULER_HEIGHT
                        + (clip.track_idx + 1) as f32 * self.state.lane_height
                        - 4.0;
                    let clip_rect =
                        Rect::from_min_max(pos2(c_start_x, c_top), pos2(c_end_x, c_bottom));

                    if clip_rect.contains(mouse_pos) {
                        output.open_editor_clip_id = Some(clip.id);
                        if let Some(pattern_id) = clip.pattern_id {
                            let part_count = self
                                .patterns
                                .iter()
                                .find(|pattern| pattern.id == pattern_id)
                                .map_or(0, |pattern| pattern.parts.len());
                            if part_count > 0 {
                                let parts_top = c_top + 17.0;
                                let parts_height = (c_bottom - 2.0 - parts_top).max(1.0);
                                let relative_y = (mouse_pos.y - parts_top) / parts_height;
                                output.open_editor_pattern_part_idx = Some(
                                    ((relative_y * part_count as f32).floor() as usize)
                                        .min(part_count - 1),
                                );
                            }
                        }
                        break;
                    }
                }
            }
        }

        // Secondary click (Right Click) for context deleting
        if response.secondary_clicked() {
            if let Some(mouse_pos) = pointer_pos {
                for clip in self.arrangement.clips.iter().rev() {
                    let c_start_x = grid_min_x + (clip.start_beat as f32 * self.state.beat_width);
                    let c_end_x = c_start_x + (clip.length_beats as f32 * self.state.beat_width);
                    let c_top = rect.min.y
                        + Self::RULER_HEIGHT
                        + clip.track_idx as f32 * self.state.lane_height
                        + 4.0;
                    let c_bottom = rect.min.y
                        + Self::RULER_HEIGHT
                        + (clip.track_idx + 1) as f32 * self.state.lane_height
                        - 4.0;
                    let clip_rect =
                        Rect::from_min_max(pos2(c_start_x, c_top), pos2(c_end_x, c_bottom));

                    if clip_rect.contains(mouse_pos) {
                        output.delete_clip_id = Some(clip.id);
                        output.modified = true;
                        break;
                    }
                }
            }
        }

        // Hover Cursor Icon
        if let Some(mouse_pos) = pointer_pos {
            for clip in &self.arrangement.clips {
                let c_end_x = grid_min_x
                    + ((clip.start_beat + clip.length_beats) as f32 * self.state.beat_width);
                let c_top = rect.min.y
                    + Self::RULER_HEIGHT
                    + clip.track_idx as f32 * self.state.lane_height
                    + 4.0;
                let c_bottom = rect.min.y
                    + Self::RULER_HEIGHT
                    + (clip.track_idx + 1) as f32 * self.state.lane_height
                    - 4.0;
                let edge_rect = Rect::from_min_max(
                    pos2(c_end_x - Self::RESIZE_BORDER, c_top),
                    pos2(c_end_x + 2.0, c_bottom),
                );
                if edge_rect.contains(mouse_pos) {
                    ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                    break;
                }
            }
        }

        // -------------------------------------------------------------
        // 2. RENDERING BACKGROUND & GRID LINES
        // -------------------------------------------------------------
        // Global Canvas Background
        painter.rect_filled(rect, 4.0, Color32::from_rgb(18, 19, 23));

        // Track Lanes Backgrounds
        for t in 0..self.track_count {
            let lane_y = rect.min.y + Self::RULER_HEIGHT + t as f32 * self.state.lane_height;
            let lane_rect = Rect::from_min_max(
                pos2(grid_min_x, lane_y),
                pos2(rect.max.x, lane_y + self.state.lane_height),
            );

            let bg_color = if t % 2 == 0 {
                Color32::from_rgb(21, 23, 28)
            } else {
                Color32::from_rgb(25, 27, 33)
            };
            painter.rect_filled(lane_rect, 0.0, bg_color);

            // Horizontal Lane Divider
            painter.line_segment(
                [pos2(rect.min.x, lane_y), pos2(rect.max.x, lane_y)],
                Stroke::new(1.0, Color32::from_rgb(42, 45, 55)),
            );
        }

        // Bottom border
        let bottom_y =
            rect.min.y + Self::RULER_HEIGHT + self.track_count as f32 * self.state.lane_height;
        painter.line_segment(
            [pos2(rect.min.x, bottom_y), pos2(rect.max.x, bottom_y)],
            Stroke::new(1.0, Color32::from_rgb(42, 45, 55)),
        );

        // Vertical Bar & Beat Lines
        let total_bars = self.arrangement.total_bars;
        for bar in 0..=total_bars {
            let bar_x = grid_min_x + (bar as f64 * beats_per_bar) as f32 * self.state.beat_width;
            if bar_x > rect.max.x {
                break;
            }

            // Strong Bar Line
            painter.line_segment(
                [pos2(bar_x, rect.min.y), pos2(bar_x, bottom_y)],
                Stroke::new(1.2, Color32::from_rgba_unmultiplied(255, 255, 255, 45)),
            );

            // Subtle Beat Lines inside Bar
            if bar < total_bars {
                for beat in 1..self.clock.time_sig_num {
                    let beat_x = bar_x + beat as f32 * self.state.beat_width;
                    if beat_x < rect.max.x {
                        painter.line_segment(
                            [
                                pos2(beat_x, rect.min.y + Self::RULER_HEIGHT),
                                pos2(beat_x, bottom_y),
                            ],
                            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 12)),
                        );
                    }
                }
            }
        }

        // -------------------------------------------------------------
        // 3. TIME RULER & LOOP BRACKET
        // -------------------------------------------------------------
        // Ruler Background
        painter.rect_filled(ruler_rect, 0.0, Color32::from_rgb(26, 28, 35));
        painter.line_segment(
            [ruler_rect.left_bottom(), ruler_rect.right_bottom()],
            Stroke::new(1.5, Color32::from_rgb(50, 54, 66)),
        );

        // Bar Numbers on Ruler
        for bar in 0..total_bars {
            let bar_x = grid_min_x + (bar as f64 * beats_per_bar) as f32 * self.state.beat_width;
            if bar_x > rect.max.x {
                break;
            }

            painter.text(
                pos2(bar_x + 4.0, rect.min.y + 4.0),
                egui::Align2::LEFT_TOP,
                format!("{}", bar + 1),
                egui::FontId::monospace(11.0),
                Color32::from_rgb(210, 220, 235),
            );

            // Beat marks on ruler
            for beat in 1..self.clock.time_sig_num {
                let beat_x = bar_x + beat as f32 * self.state.beat_width;
                if beat_x < rect.max.x {
                    painter.line_segment(
                        [
                            pos2(beat_x, rect.min.y + Self::RULER_HEIGHT - 6.0),
                            pos2(beat_x, rect.min.y + Self::RULER_HEIGHT),
                        ],
                        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 50)),
                    );
                }
            }
        }

        // Loop Region Highlight & Bracket
        if self.arrangement.loop_enabled {
            let loop_start_x = grid_min_x
                + (self.arrangement.loop_start_bar.saturating_sub(1) as f64 * beats_per_bar) as f32
                    * self.state.beat_width;
            let loop_end_x = grid_min_x
                + (self.arrangement.loop_end_bar as f64 * beats_per_bar) as f32
                    * self.state.beat_width;

            let loop_ruler_rect = Rect::from_min_max(
                pos2(loop_start_x, rect.min.y + 1.0),
                pos2(loop_end_x, rect.min.y + 7.0),
            );
            // Yellow / Amber loop bar
            painter.rect_filled(loop_ruler_rect, 2.0, Color32::from_rgb(255, 215, 60));

            // Left bracket handle
            painter.line_segment(
                [
                    pos2(loop_start_x, rect.min.y + 1.0),
                    pos2(loop_start_x, rect.min.y + Self::RULER_HEIGHT - 2.0),
                ],
                Stroke::new(2.5, Color32::from_rgb(255, 215, 60)),
            );
            // Right bracket handle
            painter.line_segment(
                [
                    pos2(loop_end_x, rect.min.y + 1.0),
                    pos2(loop_end_x, rect.min.y + Self::RULER_HEIGHT - 2.0),
                ],
                Stroke::new(2.5, Color32::from_rgb(255, 215, 60)),
            );

            // Subtle loop shade over lanes
            let loop_grid_shade = Rect::from_min_max(
                pos2(loop_start_x, rect.min.y + Self::RULER_HEIGHT),
                pos2(loop_end_x, bottom_y),
            );
            painter.rect_filled(
                loop_grid_shade,
                0.0,
                Color32::from_rgba_unmultiplied(255, 215, 60, 8),
            );
        }

        // -------------------------------------------------------------
        // 4. RENDERING CLIPS ACROSS TRACK LANES
        // -------------------------------------------------------------
        for clip in &self.arrangement.clips {
            if clip.track_idx >= self.track_count {
                continue;
            }

            let c_start_x = grid_min_x + (clip.start_beat as f32 * self.state.beat_width);
            let c_width = (clip.length_beats as f32 * self.state.beat_width).max(8.0);
            let c_end_x = c_start_x + c_width;

            let lane_y =
                rect.min.y + Self::RULER_HEIGHT + clip.track_idx as f32 * self.state.lane_height;
            let clip_rect = Rect::from_min_max(
                pos2(c_start_x, lane_y + 4.0),
                pos2(c_end_x, lane_y + self.state.lane_height - 4.0),
            );

            let is_selected = self.state.selected_clip_id == Some(clip.id);
            let clip_color =
                Color32::from_rgb(clip.color_rgb.0, clip.color_rgb.1, clip.color_rgb.2);
            let fill_color = Color32::from_rgba_unmultiplied(
                clip.color_rgb.0,
                clip.color_rgb.1,
                clip.color_rgb.2,
                if is_selected { 75 } else { 50 },
            );

            // Clip Body Box
            painter.rect_filled(clip_rect, 4.0, fill_color);
            let border_stroke = if is_selected {
                Stroke::new(2.0, Color32::WHITE)
            } else {
                Stroke::new(1.2, clip_color)
            };
            painter.rect_stroke(clip_rect, 4.0, border_stroke, egui::StrokeKind::Inside);

            // Clip Header Bar (Dark Banner at top of clip)
            let header_bar =
                Rect::from_min_max(clip_rect.min, pos2(clip_rect.max.x, clip_rect.min.y + 16.0));
            painter.rect_filled(
                header_bar,
                4.0,
                Color32::from_rgba_unmultiplied(12, 14, 18, 200),
            );

            // Clip Title & Info
            let bars_len = (clip.length_beats / beats_per_bar).round() as usize;
            let title_text = format!("{} [{}b]", clip.name, bars_len);
            painter.text(
                pos2(clip_rect.min.x + 5.0, clip_rect.min.y + 2.0),
                egui::Align2::LEFT_TOP,
                title_text,
                egui::FontId::monospace(10.0),
                Color32::from_rgb(235, 240, 250),
            );

            // Mini Visualization Inside Clip Body
            let inner_preview = Rect::from_min_max(
                pos2(clip_rect.min.x + 2.0, clip_rect.min.y + 17.0),
                pos2(clip_rect.max.x - 2.0, clip_rect.max.y - 2.0),
            );

            match clip.kind {
                ArrangementClipKind::Audio => {
                    // Mini waveform preview from audio clip peaks
                    if let Some(audio) = &clip.audio_clip {
                        if !audio.peaks.is_empty() && inner_preview.width() > 10.0 {
                            let center_y = inner_preview.center().y;
                            let half_h = inner_preview.height() * 0.42;
                            let step_x = inner_preview.width() / audio.peaks.len() as f32;

                            for (i, &(min_s, max_s)) in audio.peaks.iter().enumerate() {
                                let px = inner_preview.min.x + i as f32 * step_x;
                                if px < inner_preview.max.x {
                                    let y_top = center_y - (max_s.clamp(-1.0, 1.0) * half_h);
                                    let y_bottom = center_y - (min_s.clamp(-1.0, 1.0) * half_h);
                                    painter.line_segment(
                                        [pos2(px, y_top), pos2(px, y_bottom.max(y_top + 1.0))],
                                        Stroke::new(
                                            step_x.max(1.0),
                                            Color32::from_rgba_unmultiplied(
                                                clip.color_rgb.0,
                                                clip.color_rgb.1,
                                                clip.color_rgb.2,
                                                180,
                                            ),
                                        ),
                                    );
                                }
                            }
                        }
                    }
                }
                ArrangementClipKind::Midi => {
                    // Mini piano roll notes inside clip body
                    if let Some(midi) = &clip.midi_clip {
                        if !midi.notes.is_empty() && inner_preview.width() > 10.0 {
                            let clip_len = midi.length_beats.max(1.0);
                            for note in &midi.notes {
                                let norm_start = (note.start_beat / clip_len) as f32;
                                let norm_dur = (note.duration_beats / clip_len) as f32;
                                let nx = inner_preview.min.x + norm_start * inner_preview.width();
                                let nw = (norm_dur * inner_preview.width()).max(2.0);

                                // Pitch mapping: 24 (C1) to 84 (C6)
                                let norm_pitch =
                                    ((note.pitch.clamp(24, 84) - 24) as f32 / 60.0).clamp(0.0, 1.0);
                                let ny = inner_preview.max.y - norm_pitch * inner_preview.height();

                                let note_rect =
                                    Rect::from_min_size(pos2(nx, ny - 2.0), vec2(nw, 3.0));
                                if note_rect.max.x <= inner_preview.max.x + 2.0 {
                                    painter.rect_filled(
                                        note_rect,
                                        1.0,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 210),
                                    );
                                }
                            }
                        }
                    }
                }
                ArrangementClipKind::Pattern => {
                    if let Some(pattern) = clip
                        .pattern_id
                        .and_then(|id| self.patterns.iter().find(|pattern| pattern.id == id))
                    {
                        if !pattern.parts.is_empty() && inner_preview.width() > 10.0 {
                            let part_height = inner_preview.height() / pattern.parts.len() as f32;
                            for (part_idx, part) in pattern.parts.iter().enumerate() {
                                let part_top = inner_preview.min.y + part_idx as f32 * part_height;
                                let part_rect = Rect::from_min_size(
                                    pos2(inner_preview.min.x, part_top),
                                    vec2(inner_preview.width(), part_height.max(1.0)),
                                );
                                let label_width =
                                    if part_rect.width() > 100.0 { 58.0 } else { 0.0 };
                                if label_width > 0.0 {
                                    let label_rect = Rect::from_min_size(
                                        part_rect.min,
                                        vec2(label_width, part_rect.height()),
                                    );
                                    painter.rect_filled(
                                        label_rect,
                                        0.0,
                                        Color32::from_rgba_unmultiplied(12, 14, 18, 180),
                                    );
                                    painter.with_clip_rect(label_rect).text(
                                        pos2(label_rect.min.x + 2.0, label_rect.center().y),
                                        egui::Align2::LEFT_CENTER,
                                        format!(
                                            "{} · {}",
                                            part.midi_clip.name, self.tracks[part.track_idx].name
                                        ),
                                        egui::FontId::proportional(8.0),
                                        Color32::from_rgb(225, 232, 240),
                                    );
                                }
                                let notes_rect = Rect::from_min_max(
                                    pos2(part_rect.min.x + label_width, part_rect.min.y),
                                    part_rect.max,
                                );
                                if part_idx > 0 {
                                    painter.line_segment(
                                        [
                                            pos2(part_rect.min.x, part_rect.min.y),
                                            pos2(part_rect.max.x, part_rect.min.y),
                                        ],
                                        Stroke::new(0.7, Color32::from_rgb(15, 20, 25)),
                                    );
                                }
                                for note in &part.midi_clip.notes {
                                    let note_start = note.start_beat / pattern.length_beats;
                                    let note_length = note.duration_beats / pattern.length_beats;
                                    let note_x =
                                        notes_rect.min.x + note_start as f32 * notes_rect.width();
                                    let note_width =
                                        (note_length as f32 * notes_rect.width()).max(2.0);
                                    let pitch = (note.pitch.clamp(24, 84) - 24) as f32 / 60.0;
                                    let note_y = part_rect.max.y - pitch * part_rect.height();
                                    let note_rect = Rect::from_min_size(
                                        pos2(note_x, note_y - 1.5),
                                        vec2(note_width, 3.0_f32.min(part_height)),
                                    );
                                    if note_rect.max.x <= notes_rect.max.x + 2.0 {
                                        painter.rect_filled(
                                            note_rect,
                                            1.0,
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 220),
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Right Edge Resize Handle Grip
            let grip_x = clip_rect.max.x - 3.0;
            painter.line_segment(
                [
                    pos2(grip_x, clip_rect.min.y + 18.0),
                    pos2(grip_x, clip_rect.max.y - 4.0),
                ],
                Stroke::new(
                    1.5,
                    Color32::from_rgba_unmultiplied(
                        255,
                        255,
                        255,
                        if is_selected { 140 } else { 70 },
                    ),
                ),
            );
        }

        // -------------------------------------------------------------
        // 5. PLAYHEAD INDICATOR (Vertical cursor line + yellow flag)
        // -------------------------------------------------------------
        let current_playhead_beat = self.playhead_frame as f64 / self.clock.frames_per_beat();
        let playhead_x = grid_min_x + current_playhead_beat as f32 * self.state.beat_width;

        if playhead_x >= grid_min_x && playhead_x <= rect.max.x {
            // Vertical playhead line across ruler and all lanes
            painter.line_segment(
                [pos2(playhead_x, rect.min.y), pos2(playhead_x, bottom_y)],
                Stroke::new(2.0, Color32::from_rgb(255, 65, 65)),
            );

            // Cursor Flag on Ruler
            let flag = vec![
                pos2(playhead_x - 6.0, rect.min.y),
                pos2(playhead_x + 6.0, rect.min.y),
                pos2(playhead_x, rect.min.y + 10.0),
            ];
            painter.add(egui::Shape::convex_polygon(
                flag,
                Color32::from_rgb(255, 220, 60),
                Stroke::NONE,
            ));
        }

        // -------------------------------------------------------------
        // 6. LEFT TRACK HEADERS (Sticky Sidebar)
        // -------------------------------------------------------------
        // Header Top-Left Box ("TRACKS / TIME")
        let top_left_rect =
            Rect::from_min_max(rect.min, pos2(grid_min_x, rect.min.y + Self::RULER_HEIGHT));
        painter.rect_filled(top_left_rect, 0.0, Color32::from_rgb(30, 32, 40));
        painter.line_segment(
            [pos2(grid_min_x, rect.min.y), pos2(grid_min_x, bottom_y)],
            Stroke::new(2.0, Color32::from_rgb(50, 54, 66)),
        );
        painter.text(
            pos2(rect.min.x + 10.0, rect.min.y + 7.0),
            egui::Align2::LEFT_TOP,
            "TRACKS / LANES",
            egui::FontId::proportional(11.0),
            Color32::from_rgb(180, 195, 215),
        );

        // Track Headers
        for (i, track) in self.tracks.iter().enumerate() {
            let lane_y = rect.min.y + Self::RULER_HEIGHT + i as f32 * self.state.lane_height;
            let header_rect = Rect::from_min_max(
                pos2(rect.min.x, lane_y),
                pos2(grid_min_x, lane_y + self.state.lane_height),
            );

            // Header Background
            painter.rect_filled(header_rect, 0.0, Color32::from_rgb(27, 29, 36));

            // Left Color Accent Bar
            let accent_rect = Rect::from_min_max(
                pos2(rect.min.x, lane_y),
                pos2(rect.min.x + 5.0, lane_y + self.state.lane_height),
            );
            painter.rect_filled(
                accent_rect,
                0.0,
                Color32::from_rgb(track.color_rgb.0, track.color_rgb.1, track.color_rgb.2),
            );

            // Track Name
            painter.text(
                pos2(rect.min.x + 12.0, lane_y + 8.0),
                egui::Align2::LEFT_TOP,
                &track.name,
                egui::FontId::proportional(12.5),
                Color32::from_rgb(230, 235, 245),
            );

            // Type Badge
            let badge_text = track.track_type.name();
            painter.text(
                pos2(rect.min.x + 12.0, lane_y + 26.0),
                egui::Align2::LEFT_TOP,
                badge_text,
                egui::FontId::monospace(9.5),
                Color32::from_rgb(140, 160, 180),
            );

            // Interactive Mute & Solo Buttons in Track Header
            let m_btn_rect =
                Rect::from_min_size(pos2(grid_min_x - 56.0, lane_y + 8.0), vec2(22.0, 20.0));
            let s_btn_rect =
                Rect::from_min_size(pos2(grid_min_x - 28.0, lane_y + 8.0), vec2(22.0, 20.0));

            let is_muted = self.track_strips[i].muted;
            let is_soloed = self.track_strips[i].soloed;

            // Handle Mute Button Click
            if response.clicked() {
                if let Some(pos) = pointer_pos {
                    if m_btn_rect.contains(pos) {
                        self.track_strips[i].muted = !is_muted;
                        output.modified = true;
                    }
                    if s_btn_rect.contains(pos) {
                        self.track_strips[i].soloed = !is_soloed;
                        output.modified = true;
                    }
                }
            }

            // Draw Mute Button
            let m_bg = if is_muted {
                Color32::from_rgb(210, 45, 45)
            } else {
                Color32::from_rgb(45, 48, 58)
            };
            painter.rect_filled(m_btn_rect, 3.0, m_bg);
            painter.text(
                m_btn_rect.center(),
                egui::Align2::CENTER_CENTER,
                "M",
                egui::FontId::monospace(11.0),
                if is_muted {
                    Color32::WHITE
                } else {
                    Color32::from_rgb(180, 185, 195)
                },
            );

            // Draw Solo Button
            let s_bg = if is_soloed {
                Color32::from_rgb(220, 170, 30)
            } else {
                Color32::from_rgb(45, 48, 58)
            };
            painter.rect_filled(s_btn_rect, 3.0, s_bg);
            painter.text(
                s_btn_rect.center(),
                egui::Align2::CENTER_CENTER,
                "S",
                egui::FontId::monospace(11.0),
                if is_soloed {
                    Color32::BLACK
                } else {
                    Color32::from_rgb(180, 185, 195)
                },
            );

            // Mini Track Volume Readout
            let vol_db = if self.track_strips[i].volume <= 0.001 {
                "-inf dB".to_string()
            } else {
                format!("{:+.1} dB", 20.0 * self.track_strips[i].volume.log10())
            };
            painter.text(
                pos2(rect.min.x + 12.0, lane_y + 44.0),
                egui::Align2::LEFT_TOP,
                vol_db,
                egui::FontId::monospace(10.0),
                Color32::from_rgb(160, 175, 195),
            );
        }

        output
    }
}
