use crate::audio::pattern::MidiPattern;
use crate::audio::{
    Arrangement, ArrangementClip, ArrangementClipKind, MAX_TRACKS, SnapGrid, TrackMetadata,
    TransportClock,
};
use egui::{Color32, CursorIcon, Rect, Sense, Stroke, Ui, pos2, vec2};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ArrangementDragMode {
    Move {
        clip_id: u64,
        orig_start_beat: f64,
        orig_lane_idx: usize,
        click_beat: f64,
    },
    Selecting {
        origin: egui::Pos2,
        current: egui::Pos2,
    },
    SelectingTime {
        start_beat: f64,
        current_beat: f64,
    },
    ResizeRight {
        clip_id: u64,
        orig_length: f64,
        click_beat: f64,
    },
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
    pub selected_clip_ids: HashSet<u64>,
    pub snap_grid: SnapGrid,
    pub beat_width: f32,  // Pixels per musical beat
    pub lane_height: f32, // Height of each track lane
    pub ruler_selection: Option<(f64, f64)>,
    drag: Option<ArrangementDragMode>,
    move_origins: Vec<ClipOrigin>,
}

#[derive(Debug, Clone, Copy)]
struct ClipOrigin {
    id: u64,
    start_beat: f64,
    lane_idx: usize,
}

impl Default for ArrangementState {
    fn default() -> Self {
        Self {
            selected_clip_id: None,
            selected_clip_ids: HashSet::new(),
            snap_grid: SnapGrid::Bar1,
            beat_width: 26.0,
            lane_height: 64.0,
            ruler_selection: None,
            drag: None,
            move_origins: Vec::new(),
        }
    }
}

impl ArrangementState {
    pub fn select_clip(&mut self, clip_id: u64) {
        self.selected_clip_id = Some(clip_id);
        self.selected_clip_ids.clear();
        self.selected_clip_ids.insert(clip_id);
        self.ruler_selection = None;
    }

    pub fn set_selected_clips(&mut self, clip_ids: impl IntoIterator<Item = u64>) {
        let clip_ids = clip_ids.into_iter().collect::<Vec<_>>();
        self.selected_clip_ids = clip_ids.iter().copied().collect();
        if self
            .selected_clip_id
            .map_or(true, |selected| !self.selected_clip_ids.contains(&selected))
        {
            self.selected_clip_id = clip_ids.first().copied();
        }
    }

    pub fn select_all_clips(&mut self, arrangement: &Arrangement) {
        self.set_selected_clips(arrangement.clips.iter().map(|clip| clip.id));
    }

    pub fn delete_selected_clips(&mut self, arrangement: &mut Arrangement) -> bool {
        let selected = arrangement
            .clips
            .iter()
            .filter(|clip| self.selected_clip_ids.contains(&clip.id))
            .map(|clip| clip.id)
            .collect::<Vec<_>>();
        for clip_id in &selected {
            arrangement.remove_clip(*clip_id);
        }
        self.clear_selection();
        !selected.is_empty()
    }

    pub fn clear_selection(&mut self) {
        self.selected_clip_id = None;
        self.selected_clip_ids.clear();
        self.ruler_selection = None;
    }

    pub fn deselect_clip(&mut self, clip_id: u64) {
        self.selected_clip_ids.remove(&clip_id);
        if self.selected_clip_id == Some(clip_id) {
            self.selected_clip_id = self.selected_clip_ids.iter().next().copied();
        }
    }
}

#[derive(Debug, Default)]
pub struct ArrangementOutput {
    pub seek_target_frame: Option<usize>,
    pub selected_clip_id: Option<u64>,
    pub open_editor_clip_id: Option<u64>,
    pub open_editor_pattern_part_idx: Option<usize>,
    pub pattern_clip_options: Option<(u64, egui::Pos2)>,
    pub delete_clip_id: Option<u64>,
    pub bypassed_lane: Option<usize>,
    pub modified: bool,
}

pub struct ArrangementWidget<'a> {
    arrangement: &'a mut Arrangement,
    state: &'a mut ArrangementState,
    clock: &'a TransportClock,
    tracks: &'a [TrackMetadata; MAX_TRACKS],
    patterns: &'a [MidiPattern],
    mixer_track_count: usize,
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
        mixer_track_count: usize,
        playhead_frame: usize,
    ) -> Self {
        Self {
            arrangement,
            state,
            clock,
            tracks,
            patterns,
            mixer_track_count,
            playhead_frame,
        }
    }

    pub fn show(mut self, ui: &mut Ui) -> ArrangementOutput {
        let mut output = ArrangementOutput::default();

        let beats_per_bar = self.clock.time_sig_num as f64;
        let total_beats = self.arrangement.total_beats(self.clock.time_sig_num);
        let grid_width = (total_beats as f32 * self.state.beat_width).max(400.0);
        let total_width = Self::HEADER_WIDTH + grid_width;
        let total_height = Self::RULER_HEIGHT
            + (self.arrangement.lane_count as f32 * self.state.lane_height)
            + 12.0;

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
            if let Some(mouse_pos) = pointer_pos {
                let press_pos = ui
                    .ctx()
                    .input(|input| input.pointer.press_origin())
                    .unwrap_or(mouse_pos);
                let press_beat =
                    ((press_pos.x - grid_min_x) / self.state.beat_width).max(0.0) as f64;
                if ruler_rect.contains(press_pos) {
                    // Check loop bracket handles
                    let loop_start_x = grid_min_x
                        + (self.arrangement.loop_start_bar.saturating_sub(1) as f64 * beats_per_bar)
                            as f32
                            * self.state.beat_width;
                    let loop_end_x = grid_min_x
                        + (self.arrangement.loop_end_bar.saturating_sub(1) as f64 * beats_per_bar)
                            as f32
                            * self.state.beat_width;

                    if (press_pos.x - loop_start_x).abs() <= 10.0 {
                        self.state.drag = Some(ArrangementDragMode::MoveLoopStart {
                            orig_bar: self.arrangement.loop_start_bar,
                            click_beat: press_beat,
                        });
                    } else if (press_pos.x - loop_end_x).abs() <= 10.0 {
                        self.state.drag = Some(ArrangementDragMode::MoveLoopEnd {
                            orig_bar: self.arrangement.loop_end_bar,
                            click_beat: press_beat,
                        });
                    } else {
                        let range = snapped_range_for_beats(
                            press_beat,
                            press_beat,
                            self.state.snap_grid,
                        );
                        self.state.ruler_selection = Some(range);
                        self.select_clips_in_time_range(range);
                        self.state.drag = Some(ArrangementDragMode::SelectingTime {
                            start_beat: press_beat,
                            current_beat: press_beat,
                        });
                    }
                } else if grid_body_rect.contains(press_pos) {
                    // Find if a clip was clicked
                    let mut hit_clip: Option<(&ArrangementClip, bool)> = None;

                    for clip in self.arrangement.clips.iter().rev() {
                        let clip_rect = clip_rect(
                            clip,
                            grid_min_x,
                            rect.min.y,
                            self.state.beat_width,
                            self.state.lane_height,
                        );

                        if clip_rect.contains(press_pos) {
                            let is_right_edge =
                                (press_pos.x - clip_rect.max.x).abs() <= Self::RESIZE_BORDER;
                            hit_clip = Some((clip, is_right_edge));
                            break;
                        }
                    }

                    if let Some((clip, is_right_edge)) = hit_clip {
                        self.state.ruler_selection = None;
                        let additive_selection = ui.ctx().input(|input| {
                            input.modifiers.shift || input.modifiers.ctrl || input.modifiers.command
                        });
                        if additive_selection {
                            self.state.selected_clip_ids.insert(clip.id);
                            self.state.selected_clip_id = Some(clip.id);
                        } else if !self.state.selected_clip_ids.contains(&clip.id) {
                            self.state.select_clip(clip.id);
                        } else {
                            self.state.selected_clip_id = Some(clip.id);
                        }
                        output.selected_clip_id = Some(clip.id);

                        if is_right_edge {
                            if self.state.selected_clip_ids.len() > 1 {
                                self.state.select_clip(clip.id);
                            }
                            self.state.drag = Some(ArrangementDragMode::ResizeRight {
                                clip_id: clip.id,
                                orig_length: clip.length_beats,
                                click_beat: press_beat,
                            });
                        } else {
                            self.state.move_origins = self
                                .arrangement
                                .clips
                                .iter()
                                .filter(|candidate| {
                                    self.state.selected_clip_ids.contains(&candidate.id)
                                })
                                .map(|selected| ClipOrigin {
                                    id: selected.id,
                                    start_beat: selected.start_beat,
                                    lane_idx: selected.lane_idx,
                                })
                                .collect();
                            self.state.drag = Some(ArrangementDragMode::Move {
                                clip_id: clip.id,
                                orig_start_beat: clip.start_beat,
                                orig_lane_idx: clip.lane_idx,
                                click_beat: press_beat,
                            });
                        }
                    } else {
                        self.state.clear_selection();
                        self.state.ruler_selection = None;
                        self.state.drag = Some(ArrangementDragMode::Selecting {
                            origin: press_pos,
                            current: press_pos,
                        });
                    }
                }
            }
        }

        if response.clicked() {
            if let Some(mouse_pos) = pointer_pos {
                if ruler_rect.contains(mouse_pos) {
                    let beat =
                        (mouse_pos.x - grid_min_x).max(0.0) as f64 / self.state.beat_width as f64;
                    self.state.ruler_selection =
                        Some(snapped_range_for_beats(beat, beat, self.state.snap_grid));
                    self.select_clips_in_time_range(self.state.ruler_selection.unwrap());
                    output.seek_target_frame =
                        Some((beat * self.clock.frames_per_beat()).round() as usize);
                } else if grid_body_rect.contains(mouse_pos)
                    && !self.arrangement.clips.iter().any(|clip| {
                        clip_rect(
                            clip,
                            grid_min_x,
                            rect.min.y,
                            self.state.beat_width,
                            self.state.lane_height,
                        )
                        .contains(mouse_pos)
                    })
                {
                    let beat = ((mouse_pos.x - grid_min_x) / self.state.beat_width).max(0.0);
                    output.seek_target_frame =
                        Some((f64::from(beat) * self.clock.frames_per_beat()).round() as usize);
                }
            }
        }

        // Handle Active Dragging
        if response.dragged() {
            if let (Some(mouse_pos), Some(mouse_beat)) = (pointer_pos, current_mouse_beat) {
                match self.state.drag {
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
                        orig_lane_idx,
                        click_beat,
                    }) => {
                        let delta_beats = mouse_beat - click_beat;
                        let track_y_rel = mouse_pos.y - (rect.min.y + Self::RULER_HEIGHT);
                        let target_lane = (track_y_rel / self.state.lane_height).floor() as isize;
                        let (min_lane, max_lane) = self
                            .state
                            .move_origins
                            .iter()
                            .map(|origin| origin.lane_idx)
                            .fold((usize::MAX, 0), |(min, max), lane| {
                                (min.min(lane), max.max(lane))
                            });
                        let lane_delta = if min_lane == usize::MAX {
                            0
                        } else {
                            (target_lane - orig_lane_idx as isize).clamp(
                                -(min_lane as isize),
                                self.arrangement.lane_count as isize - 1 - max_lane as isize,
                            )
                        };

                        for origin in &self.state.move_origins {
                            let new_start = self
                                .state
                                .snap_grid
                                .snap((origin.start_beat + delta_beats).max(0.0));
                            let new_lane = (origin.lane_idx as isize + lane_delta) as usize;
                            if let Some(clip) = self.arrangement.find_clip_mut(origin.id) {
                                if (clip.start_beat - new_start).abs() > 1e-8
                                    || clip.lane_idx != new_lane
                                {
                                    clip.start_beat = new_start;
                                    clip.lane_idx = new_lane;
                                    output.modified = true;
                                }
                            }
                        }
                        if self.state.move_origins.is_empty() {
                            self.arrangement.move_clip(
                                clip_id,
                                (orig_start_beat + delta_beats).max(0.0),
                                self.state.snap_grid,
                            );
                            output.modified = true;
                        }
                    }
                    Some(ArrangementDragMode::Selecting { origin, .. }) => {
                        let selection = Rect::from_two_pos(origin, mouse_pos);
                        self.select_clips_in_rect(selection, grid_min_x, rect.min.y);
                        self.state.drag = Some(ArrangementDragMode::Selecting {
                            origin,
                            current: mouse_pos,
                        });
                    }
                    Some(ArrangementDragMode::SelectingTime { start_beat, .. }) => {
                        self.state.ruler_selection = Some(snapped_range_for_beats(
                            start_beat,
                            mouse_beat,
                            self.state.snap_grid,
                        ));
                        self.select_clips_in_time_range(self.state.ruler_selection.unwrap());
                        self.state.drag = Some(ArrangementDragMode::SelectingTime {
                            start_beat,
                            current_beat: mouse_beat,
                        });
                    }
                    None => {}
                }
            }
        }

        if response.drag_stopped()
            && let Some(ArrangementDragMode::SelectingTime {
                start_beat,
                current_beat,
            }) = self.state.drag
        {
            let end_beat = current_mouse_beat.unwrap_or(current_beat);
            let range = snapped_range_for_beats(start_beat, end_beat, self.state.snap_grid);
            self.state.ruler_selection = Some(range);
            self.select_clips_in_time_range(range);
        }
        if response.drag_stopped() {
            self.state.drag = None;
            self.state.move_origins.clear();
        }

        // Double click check for opening editor (Piano Roll for MIDI / Waveform for Audio)
        if response.double_clicked() {
            if let Some(mouse_pos) = pointer_pos {
                for clip in self.arrangement.clips.iter().rev() {
                    let c_start_x = grid_min_x + (clip.start_beat as f32 * self.state.beat_width);
                    let c_end_x = c_start_x + (clip.length_beats as f32 * self.state.beat_width);
                    let c_top = rect.min.y
                        + Self::RULER_HEIGHT
                        + clip.lane_idx as f32 * self.state.lane_height
                        + 4.0;
                    let c_bottom = rect.min.y
                        + Self::RULER_HEIGHT
                        + (clip.lane_idx + 1) as f32 * self.state.lane_height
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

        // Right-click pattern clips for source-pattern options; other clips retain the delete action.
        if response.secondary_clicked() {
            if let Some(mouse_pos) = pointer_pos {
                for clip in self.arrangement.clips.iter().rev() {
                    let c_start_x = grid_min_x + (clip.start_beat as f32 * self.state.beat_width);
                    let c_end_x = c_start_x + (clip.length_beats as f32 * self.state.beat_width);
                    let c_top = rect.min.y
                        + Self::RULER_HEIGHT
                        + clip.lane_idx as f32 * self.state.lane_height
                        + 4.0;
                    let c_bottom = rect.min.y
                        + Self::RULER_HEIGHT
                        + (clip.lane_idx + 1) as f32 * self.state.lane_height
                        - 4.0;
                    let clip_rect =
                        Rect::from_min_max(pos2(c_start_x, c_top), pos2(c_end_x, c_bottom));

                    if clip_rect.contains(mouse_pos) {
                        if let Some(pattern_id) = clip.pattern_id {
                            output.pattern_clip_options = Some((pattern_id, mouse_pos));
                        } else {
                            output.delete_clip_id = Some(clip.id);
                            output.modified = true;
                        }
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
                    + clip.lane_idx as f32 * self.state.lane_height
                    + 4.0;
                let c_bottom = rect.min.y
                    + Self::RULER_HEIGHT
                    + (clip.lane_idx + 1) as f32 * self.state.lane_height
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
        for t in 0..self.arrangement.lane_count {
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
        let bottom_y = rect.min.y
            + Self::RULER_HEIGHT
            + self.arrangement.lane_count as f32 * self.state.lane_height;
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
                + (self.arrangement.loop_end_bar.saturating_sub(1) as f64 * beats_per_bar) as f32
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

        if let Some((start_beat, end_beat)) = self.state.ruler_selection {
            let range_rect = Rect::from_min_max(
                pos2(
                    grid_min_x + start_beat as f32 * self.state.beat_width,
                    rect.min.y,
                ),
                pos2(
                    grid_min_x + end_beat as f32 * self.state.beat_width,
                    bottom_y,
                ),
            );
            painter.rect_filled(
                Rect::from_min_max(
                    range_rect.min,
                    pos2(range_rect.max.x, rect.min.y + Self::RULER_HEIGHT),
                ),
                0.0,
                Color32::from_rgba_unmultiplied(255, 190, 65, 65),
            );
            painter.rect_filled(
                Rect::from_min_max(
                    pos2(range_rect.min.x, rect.min.y + Self::RULER_HEIGHT),
                    range_rect.max,
                ),
                0.0,
                Color32::from_rgba_unmultiplied(255, 190, 65, 22),
            );
            painter.line_segment(
                [
                    pos2(range_rect.min.x, rect.min.y + Self::RULER_HEIGHT),
                    pos2(range_rect.min.x, bottom_y),
                ],
                Stroke::new(1.0, Color32::from_rgb(255, 190, 65)),
            );
            painter.line_segment(
                [
                    pos2(range_rect.max.x, rect.min.y + Self::RULER_HEIGHT),
                    pos2(range_rect.max.x, bottom_y),
                ],
                Stroke::new(1.0, Color32::from_rgb(255, 190, 65)),
            );
        }

        // -------------------------------------------------------------
        // 4. RENDERING CLIPS ACROSS TRACK LANES
        // -------------------------------------------------------------
        for clip in &self.arrangement.clips {
            if clip.lane_idx >= self.arrangement.lane_count {
                continue;
            }

            let c_start_x = grid_min_x + (clip.start_beat as f32 * self.state.beat_width);
            let c_width = (clip.length_beats as f32 * self.state.beat_width).max(8.0);
            let c_end_x = c_start_x + c_width;

            let lane_y =
                rect.min.y + Self::RULER_HEIGHT + clip.lane_idx as f32 * self.state.lane_height;
            let clip_rect = Rect::from_min_max(
                pos2(c_start_x, lane_y + 4.0),
                pos2(c_end_x, lane_y + self.state.lane_height - 4.0),
            );

            let is_selected = self.state.selected_clip_ids.contains(&clip.id)
                || self.state.selected_clip_id == Some(clip.id);
            let lane_enabled = self.arrangement.is_lane_enabled(clip.lane_idx);
            let clip_color =
                Color32::from_rgb(clip.color_rgb.0, clip.color_rgb.1, clip.color_rgb.2);
            let fill_color = Color32::from_rgba_unmultiplied(
                clip.color_rgb.0,
                clip.color_rgb.1,
                clip.color_rgb.2,
                if lane_enabled {
                    if is_selected { 75 } else { 50 }
                } else if is_selected {
                    35
                } else {
                    18
                },
            );

            // Clip Body Box
            painter.rect_filled(clip_rect, 4.0, fill_color);
            let border_stroke = if !lane_enabled {
                Stroke::new(1.0, Color32::from_rgb(90, 95, 105))
            } else if is_selected {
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
                if lane_enabled {
                    Color32::from_rgb(235, 240, 250)
                } else {
                    Color32::from_rgb(125, 130, 140)
                },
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
                                                if lane_enabled { 180 } else { 45 },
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
                                        Color32::from_rgba_unmultiplied(
                                            255,
                                            255,
                                            255,
                                            if lane_enabled { 210 } else { 55 },
                                        ),
                                    );
                                }
                            }
                        }
                    }
                }
                ArrangementClipKind::PatternClip => {
                    if let Some(pattern) = clip
                        .pattern_id
                        .and_then(|id| self.patterns.iter().find(|pattern| pattern.id == id))
                    {
                        if !pattern.parts.is_empty() && inner_preview.width() > 10.0 {
                            let part_height = inner_preview.height() / pattern.parts.len() as f32;
                            for (part_idx, part) in pattern.parts.iter().enumerate() {
                                let part_active = pattern.is_part_active(part_idx);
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
                                    let mixer_name = self
                                        .tracks
                                        .get(part.track_idx)
                                        .filter(|_| part.track_idx < self.mixer_track_count)
                                        .map(|track| track.name.as_str())
                                        .unwrap_or("Missing Mixer");
                                    painter.rect_filled(
                                        label_rect,
                                        0.0,
                                        Color32::from_rgba_unmultiplied(12, 14, 18, 180),
                                    );
                                    painter.with_clip_rect(label_rect).text(
                                        pos2(label_rect.min.x + 2.0, label_rect.center().y),
                                        egui::Align2::LEFT_CENTER,
                                        format!("{} · {}", part.midi_clip.name, mixer_name),
                                        egui::FontId::proportional(8.0),
                                        if lane_enabled && part_active {
                                            Color32::from_rgb(225, 232, 240)
                                        } else {
                                            Color32::from_rgb(125, 130, 140)
                                        },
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
                                            Color32::from_rgba_unmultiplied(
                                                255,
                                                255,
                                                255,
                                                if lane_enabled && part_active { 220 } else { 55 },
                                            ),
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

        if let Some(ArrangementDragMode::Selecting { origin, current }) = self.state.drag {
            let selection = Rect::from_two_pos(origin, current);
            painter.rect_filled(
                selection,
                1.0,
                Color32::from_rgba_unmultiplied(35, 185, 210, 45),
            );
            painter.rect_stroke(
                selection,
                1.0,
                Stroke::new(1.0, Color32::from_rgb(60, 210, 225)),
                egui::StrokeKind::Inside,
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
            "PLAYLIST LANES",
            egui::FontId::proportional(11.0),
            Color32::from_rgb(180, 195, 215),
        );

        const LANE_COLORS: [(u8, u8, u8); 7] = [
            (240, 140, 40),
            (0, 210, 220),
            (170, 100, 240),
            (60, 210, 110),
            (235, 90, 130),
            (90, 155, 245),
            (220, 190, 75),
        ];

        // Playlist lanes are structural and are independent of mixer channels.
        for i in 0..self.arrangement.lane_count {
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
            let (r, g, b) = LANE_COLORS[i % LANE_COLORS.len()];
            painter.rect_filled(accent_rect, 0.0, Color32::from_rgb(r, g, b));
            let dot_center = pos2(grid_min_x - 17.0, lane_y + self.state.lane_height / 2.0);
            let dot_rect = Rect::from_center_size(dot_center, vec2(24.0, 24.0));
            let dot_response = ui.interact(
                dot_rect,
                ui.make_persistent_id(("playlist_lane_enabled", i)),
                Sense::click(),
            );
            let lane_enabled = self.arrangement.is_lane_enabled(i);
            if dot_response.clicked() {
                self.arrangement.set_lane_enabled(i, !lane_enabled);
                if lane_enabled {
                    output.bypassed_lane = Some(i);
                }
                output.modified = true;
            }
            let dot_color = if lane_enabled {
                Color32::from_rgb(0, 210, 220)
            } else {
                Color32::from_rgb(100, 105, 115)
            };
            painter.circle_filled(dot_center, 5.5, dot_color);
            painter.circle_stroke(
                dot_center,
                7.0,
                Stroke::new(
                    1.0,
                    if dot_response.hovered() {
                        Color32::WHITE
                    } else {
                        Color32::from_rgb(65, 72, 82)
                    },
                ),
            );
            dot_response.on_hover_text(if lane_enabled {
                "Lane enabled - click to bypass"
            } else {
                "Lane bypassed - click to enable"
            });
            painter.text(
                pos2(rect.min.x + 12.0, lane_y + 8.0),
                egui::Align2::LEFT_TOP,
                format!("Lane {}", i + 1),
                egui::FontId::proportional(12.5),
                if lane_enabled {
                    Color32::from_rgb(230, 235, 245)
                } else {
                    Color32::from_rgb(125, 130, 140)
                },
            );
            painter.text(
                pos2(rect.min.x + 12.0, lane_y + 26.0),
                egui::Align2::LEFT_TOP,
                "PLAYLIST LANE",
                egui::FontId::monospace(9.5),
                Color32::from_rgb(140, 160, 180),
            );
        }

        output
    }

    fn select_clips_in_rect(&mut self, selection: Rect, grid_min_x: f32, top_y: f32) {
        let selected = self
            .arrangement
            .clips
            .iter()
            .filter(|clip| {
                clip.lane_idx < self.arrangement.lane_count
                    && selection.intersects(clip_rect(
                        clip,
                        grid_min_x,
                        top_y,
                        self.state.beat_width,
                        self.state.lane_height,
                    ))
            })
            .map(|clip| clip.id)
            .collect::<Vec<_>>();
        self.state.set_selected_clips(selected);
    }

    fn select_clips_in_time_range(&mut self, range: (f64, f64)) {
        let selected = clip_ids_in_time_range(&self.arrangement.clips, range);
        self.state.set_selected_clips(selected);
    }
}

fn clip_rect(
    clip: &ArrangementClip,
    grid_min_x: f32,
    top_y: f32,
    beat_width: f32,
    lane_height: f32,
) -> Rect {
    let start_x = grid_min_x + clip.start_beat as f32 * beat_width;
    let end_x = start_x + (clip.length_beats as f32 * beat_width).max(8.0);
    let lane_y = top_y + ArrangementWidget::RULER_HEIGHT + clip.lane_idx as f32 * lane_height;
    Rect::from_min_max(
        pos2(start_x, lane_y + 4.0),
        pos2(end_x, lane_y + lane_height - 4.0),
    )
}

fn snapped_range_for_beats(first_beat: f64, last_beat: f64, snap_grid: SnapGrid) -> (f64, f64) {
    let step = snap_grid.step_beats();
    let step = if step.is_finite() && step > 1e-4 {
        step
    } else {
        0.25
    };
    let start_beat = first_beat.min(last_beat).max(0.0);
    let end_beat = first_beat.max(last_beat).max(0.0);
    let start = (start_beat / step).floor() * step;
    let mut end = (end_beat / step).ceil() * step;
    if end <= start + 1e-8 {
        end = start + step;
    }
    (start, end)
}

fn clip_ids_in_time_range(clips: &[ArrangementClip], range: (f64, f64)) -> Vec<u64> {
    clips
        .iter()
        .filter(|clip| clip.start_beat < range.1 && clip.end_beat() > range.0)
        .map(|clip| clip.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::MidiClip;

    #[test]
    fn ruler_selection_snaps_to_grid_in_either_direction() {
        assert_eq!(
            snapped_range_for_beats(1.31, 1.31, SnapGrid::BeatQuarter),
            (1.25, 1.5)
        );
        assert_eq!(
            snapped_range_for_beats(1.75, 1.5, SnapGrid::BeatEighth),
            (1.5, 1.75)
        );
        assert_eq!(
            snapped_range_for_beats(0.0, 0.0, SnapGrid::Off),
            (0.0, 0.25)
        );
    }

    #[test]
    fn arrangement_selection_tracks_clip_ids() {
        let mut state = ArrangementState::default();
        state.select_clip(7);
        assert_eq!(state.selected_clip_id, Some(7));
        assert_eq!(state.selected_clip_ids, HashSet::from([7]));

        state.set_selected_clips([7, 9]);
        assert_eq!(state.selected_clip_id, Some(7));
        assert_eq!(state.selected_clip_ids, HashSet::from([7, 9]));
    }

    #[test]
    fn select_all_and_delete_only_selected_clips() {
        let mut arrangement = Arrangement::new(4);
        arrangement.add_clip(ArrangementClip::new_midi(
            1,
            "First",
            0,
            0.0,
            MidiClip::new("First", 1.0),
            (0, 0, 0),
        ));
        let selected_id = arrangement.add_clip(ArrangementClip::new_midi(
            2,
            "Selected",
            0,
            2.0,
            MidiClip::new("Selected", 1.0),
            (0, 0, 0),
        ));

        let mut state = ArrangementState::default();
        state.select_all_clips(&arrangement);
        assert_eq!(state.selected_clip_ids.len(), 2);
        state.set_selected_clips([selected_id]);

        assert!(state.delete_selected_clips(&mut arrangement));
        assert_eq!(arrangement.clips.len(), 1);
        assert_eq!(arrangement.clips[0].name, "First");
        assert!(state.selected_clip_ids.is_empty());
        assert_eq!(state.selected_clip_id, None);
    }

    #[test]
    fn time_range_selects_clips_that_overlap_across_lanes() {
        let clips = vec![
            ArrangementClip::new_pattern_clip(1, 1, "Pattern", 0, 0.0, 4.0, (0, 0, 0)),
            ArrangementClip::new_midi(2, "MIDI", 1, 4.0, MidiClip::new("MIDI", 4.0), (0, 0, 0)),
            ArrangementClip::new_pattern_clip(3, 2, "Later", 2, 8.0, 4.0, (0, 0, 0)),
        ];

        assert_eq!(clip_ids_in_time_range(&clips, (3.5, 4.5)), vec![1, 2]);
        assert!(clip_ids_in_time_range(&clips, (12.0, 16.0)).is_empty());
    }

    #[test]
    fn ruler_range_selection_updates_as_the_drag_expands() {
        let clips = vec![
            ArrangementClip::new_midi(1, "First", 0, 0.0, MidiClip::new("First", 1.0), (0, 0, 0)),
            ArrangementClip::new_midi(2, "Second", 1, 2.0, MidiClip::new("Second", 1.0), (0, 0, 0)),
            ArrangementClip::new_midi(3, "Third", 2, 4.0, MidiClip::new("Third", 1.0), (0, 0, 0)),
        ];

        let mut state = ArrangementState::default();
        for (range, expected) in [
            ((0.0, 1.5), HashSet::from([1])),
            ((0.0, 3.0), HashSet::from([1, 2])),
            ((0.0, 5.0), HashSet::from([1, 2, 3])),
        ] {
            state.set_selected_clips(clip_ids_in_time_range(&clips, range));
            assert_eq!(state.selected_clip_ids, expected);
        }
    }
}
