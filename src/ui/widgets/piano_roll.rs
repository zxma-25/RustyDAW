use crate::audio::{MidiClip, MidiNote};
use egui::{pos2, vec2, Color32, CursorIcon, Pos2, Rect, Sense, Stroke, Ui};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DragMode {
    Move {
        click_beat: f64,
        click_pitch: u8,
    },
    ResizeRight {
        note_id: u64,
        orig_duration: f64,
        click_beat: f64,
    },
    Selecting {
        origin: Pos2,
        current: Pos2,
    },
    SelectingTime {
        start_beat: f64,
        current_beat: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct NoteOrigin {
    id: u64,
    start_beat: f64,
    pitch: u8,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ClipboardNote {
    pitch_offset: i16,
    start_offset: f64,
    duration_beats: f64,
    velocity: u8,
}

#[derive(Debug, Clone, PartialEq)]
struct NoteClipboard {
    notes: Vec<ClipboardNote>,
    source_start_beat: f64,
    length_beats: f64,
    lowest_pitch: u8,
}

#[derive(Debug, Clone)]
pub struct PianoRollState {
    pub snap_grid: f64,  // Snap interval in beats (0.25 = 1/16, 0.5 = 1/8, 1.0 = 1/4)
    pub beat_width: f32, // Pixels per beat
    pub key_height: f32, // Pixels per vertical key row
    pub min_pitch: u8,   // Lowest note (21 = A0)
    pub max_pitch: u8,   // Highest note (108 = C8)
    pub scroll_to_c4_done: bool,

    drag: Option<DragMode>,
    move_origins: Vec<NoteOrigin>,
    selected_note_ids: HashSet<u64>,
    ruler_selection: Option<(f64, f64)>,
    clipboard: Option<NoteClipboard>,
    pub pressed_pitches: HashSet<u8>,
}

impl Default for PianoRollState {
    fn default() -> Self {
        Self {
            snap_grid: 0.25, // 1/16th note default snap
            beat_width: 55.0,
            key_height: 16.0,
            min_pitch: 21,
            max_pitch: 108,
            scroll_to_c4_done: false,
            drag: None,
            move_origins: Vec::new(),
            selected_note_ids: HashSet::new(),
            ruler_selection: None,
            clipboard: None,
            pressed_pitches: HashSet::new(),
        }
    }
}

impl PianoRollState {
    pub fn select_all_notes(&mut self, clip: &MidiClip) {
        self.selected_note_ids = clip.notes.iter().map(|note| note.id).collect();
        self.ruler_selection = None;
    }

    pub fn delete_selected_notes(&mut self, clip: &mut MidiClip) -> bool {
        let selected = clip
            .notes
            .iter()
            .filter(|note| self.selected_note_ids.contains(&note.id))
            .map(|note| note.id)
            .collect::<Vec<_>>();
        for note_id in &selected {
            clip.remove_note(*note_id);
        }
        self.clear_selection();
        !selected.is_empty()
    }

    pub fn clear_selection(&mut self) {
        self.selected_note_ids.clear();
        self.ruler_selection = None;
    }
}

pub struct PianoRollOutput {
    pub clip_modified: bool,
}

pub struct PianoRollWidget<'a> {
    clip: &'a mut MidiClip,
    state: &'a mut PianoRollState,
    playhead_beat: Option<f64>,
}

impl<'a> PianoRollWidget<'a> {
    pub const KEYBOARD_WIDTH: f32 = 62.0;
    pub const RULER_HEIGHT: f32 = 24.0;
    pub const RESIZE_BORDER: f32 = 7.0;
    const BEATS_PER_BAR: f64 = 4.0;
    const MIN_BEAT_WIDTH: f32 = 20.0;
    const MAX_BEAT_WIDTH: f32 = 220.0;

    pub fn new(
        clip: &'a mut MidiClip,
        state: &'a mut PianoRollState,
        playhead_beat: Option<f64>,
    ) -> Self {
        Self {
            clip,
            state,
            playhead_beat,
        }
    }

    pub fn show(self, ui: &mut Ui) -> PianoRollOutput {
        let mut output = PianoRollOutput {
            clip_modified: false,
        };

        let piano_roll_viewport = ui.available_rect_before_wrap();
        let (zoom_delta, pointer_pos) = ui
            .ctx()
            .input(|input| (input.zoom_delta(), input.pointer.hover_pos()));
        if zoom_delta != 1.0 && pointer_pos.is_some_and(|pos| piano_roll_viewport.contains(pos)) {
            self.state.beat_width = zoomed_beat_width(self.state.beat_width, zoom_delta);
        }

        let min_pitch = self.state.min_pitch;
        let max_pitch = self.state.max_pitch;
        let num_keys = (max_pitch - min_pitch + 1) as usize;
        let key_height = self.state.key_height;
        let beat_width = self.state.beat_width;
        let snap = self.state.snap_grid;

        let total_grid_height = num_keys as f32 * key_height;
        let clip_end_bar =
            (self.clip.length_beats / Self::BEATS_PER_BAR).ceil() * Self::BEATS_PER_BAR;
        let extension_end = clip_end_bar + Self::BEATS_PER_BAR;
        let viewport_width = ui.available_width().max(Self::KEYBOARD_WIDTH + 1.0);
        let visible_beats = ((viewport_width - Self::KEYBOARD_WIDTH) / beat_width).max(0.0) as f64;
        let display_beats = extension_end.max(visible_beats);
        let total_grid_width = (display_beats as f32 * beat_width).max(1.0);
        let canvas_width = Self::KEYBOARD_WIDTH + total_grid_width;
        let canvas_height = Self::RULER_HEIGHT + total_grid_height;

        // Scrollable container for the piano roll
        let scroll_area = egui::ScrollArea::both()
            .auto_shrink([false, false])
            .max_width(viewport_width)
            .max_height(ui.available_height().max(200.0));

        let mut canvas_rect = None;
        let mut canvas_hovered = false;
        let mut viewport_rect = Rect::NOTHING;
        let scroll_output = scroll_area.show(ui, |ui| {
            viewport_rect = ui.clip_rect();
            // Scroll to Middle C (C4 = pitch 60) on initial load
            if !self.state.scroll_to_c4_done {
                let c4_row = (max_pitch - 60) as f32;
                let c4_y = Self::RULER_HEIGHT + c4_row * key_height - 120.0;
                let target_rect = Rect::from_min_size(pos2(0.0, c4_y.max(0.0)), vec2(10.0, 10.0));
                ui.scroll_to_rect(target_rect, Some(egui::Align::Center));
                self.state.scroll_to_c4_done = true;
            }

            let (rect, response) =
                ui.allocate_exact_size(vec2(canvas_width, canvas_height), Sense::click_and_drag());
            canvas_rect = Some(rect);
            canvas_hovered = response.hovered() || response.has_focus();

            let painter = ui.painter_at(rect);
            let mouse_pos = response.interact_pointer_pos();
            let fixed_ruler_hit = ui.ctx().input(|input| {
                input.pointer.interact_pos().is_some_and(|pos| {
                    pos.y >= viewport_rect.min.y && pos.y < viewport_rect.min.y + Self::RULER_HEIGHT
                })
            });
            if response.clicked_by(egui::PointerButton::Primary) && !fixed_ruler_hit {
                response.request_focus();
            }

            // Background canvas
            painter.rect_filled(rect, 0.0, Color32::from_rgb(20, 22, 26));

            // Helper closures for coordinates
            let pitch_to_y = |p: u8| -> f32 {
                let row = (max_pitch.saturating_sub(p)) as f32;
                rect.min.y + Self::RULER_HEIGHT + row * key_height
            };

            let y_to_pitch = |y: f32| -> u8 {
                let rel_y = y - (rect.min.y + Self::RULER_HEIGHT);
                let row = (rel_y / key_height).floor() as i32;
                let pitch = max_pitch as i32 - row;
                pitch.clamp(min_pitch as i32, max_pitch as i32) as u8
            };

            let beat_to_x =
                |b: f64| -> f32 { rect.min.x + Self::KEYBOARD_WIDTH + (b as f32 * beat_width) };

            let x_to_beat = |x: f32| -> f64 {
                let rel_x = x - (rect.min.x + Self::KEYBOARD_WIDTH);
                ((rel_x / beat_width) as f64).max(0.0)
            };

            let snap_beat = |b: f64| -> f64 {
                if snap <= 0.001 {
                    b.max(0.0)
                } else {
                    ((b / snap).round() * snap).max(0.0)
                }
            };

            // 1. Draw Key Row Backgrounds & Keyboard Keys
            for p in (min_pitch..=max_pitch).rev() {
                let y = pitch_to_y(p);
                let row_rect = Rect::from_min_size(
                    pos2(rect.min.x + Self::KEYBOARD_WIDTH, y),
                    vec2(total_grid_width, key_height),
                );

                let is_black = MidiNote::is_black_key(p);
                let is_c = p % 12 == 0;

                // Timeline Row Color
                let row_color = if is_black {
                    Color32::from_rgb(25, 27, 32)
                } else if is_c {
                    Color32::from_rgb(33, 37, 44)
                } else {
                    Color32::from_rgb(30, 32, 38)
                };
                painter.rect_filled(row_rect, 0.0, row_color);
                painter.line_segment(
                    [
                        pos2(row_rect.min.x, row_rect.max.y),
                        pos2(row_rect.max.x, row_rect.max.y),
                    ],
                    Stroke::new(0.5, Color32::from_rgb(38, 41, 48)),
                );

                // Keyboard Key on Left
                let key_rect = Rect::from_min_size(
                    pos2(rect.min.x, y),
                    vec2(Self::KEYBOARD_WIDTH, key_height),
                );

                let key_hovered = mouse_pos.map_or(false, |pos| key_rect.contains(pos));
                let key_pressed = self.state.pressed_pitches.contains(&p);
                let (key_fill, key_text_color) = if key_pressed {
                    (Color32::from_rgb(0, 215, 230), Color32::from_rgb(18, 20, 24))
                } else if is_black {
                    let fill = if key_hovered {
                        Color32::from_rgb(55, 58, 68)
                    } else {
                        Color32::from_rgb(34, 36, 42)
                    };
                    (fill, Color32::from_rgb(160, 165, 175))
                } else {
                    let fill = if key_hovered {
                        Color32::from_rgb(235, 238, 245)
                    } else if is_c {
                        Color32::from_rgb(215, 220, 230)
                    } else {
                        Color32::from_rgb(195, 200, 210)
                    };
                    (fill, Color32::from_rgb(30, 32, 38))
                };

                painter.rect_filled(key_rect, 1.0, key_fill);
                painter.rect_stroke(
                    key_rect,
                    1.0,
                    Stroke::new(0.6, Color32::from_rgb(50, 52, 60)),
                    egui::StrokeKind::Inside,
                );

                // Note label on key (always show C notes, show others if height permits)
                if is_c || key_height >= 15.0 {
                    let name = MidiNote::pitch_name(p);
                    let font_size = if is_c { 11.0 } else { 9.0 };
                    painter.text(
                        pos2(key_rect.max.x - 4.0, key_rect.center().y),
                        egui::Align2::RIGHT_CENTER,
                        name,
                        if is_c {
                            egui::FontId::monospace(font_size)
                        } else {
                            egui::FontId::proportional(font_size)
                        },
                        key_text_color,
                    );
                }
            }

            // 2. Timeline Grid: Vertical Bar & Beat Lines
            let total_beats = display_beats;
            let mut beat = 0.0;
            while beat <= total_beats {
                let x = beat_to_x(beat);
                let is_bar = (beat % 4.0).abs() < 1e-4;
                let stroke = if is_bar {
                    Stroke::new(1.2, Color32::from_rgba_unmultiplied(255, 255, 255, 55))
                } else {
                    Stroke::new(0.6, Color32::from_rgba_unmultiplied(255, 255, 255, 20))
                };

                painter.line_segment(
                    [
                        pos2(x, rect.min.y + Self::RULER_HEIGHT),
                        pos2(x, rect.max.y),
                    ],
                    stroke,
                );

                // Subdivisions (1/16th)
                if beat_width >= 40.0 && beat < total_beats {
                    for sub in 1..4 {
                        let sub_beat = beat + sub as f64 * 0.25;
                        let sub_x = beat_to_x(sub_beat);
                        painter.line_segment(
                            [
                                pos2(sub_x, rect.min.y + Self::RULER_HEIGHT),
                                pos2(sub_x, rect.max.y),
                            ],
                            Stroke::new(0.4, Color32::from_rgba_unmultiplied(255, 255, 255, 8)),
                        );
                    }
                }

                beat += 1.0;
            }

            let extension_rect = Rect::from_min_max(
                pos2(beat_to_x(clip_end_bar), rect.min.y + Self::RULER_HEIGHT),
                pos2(beat_to_x(extension_end.min(display_beats)), rect.max.y),
            );
            painter.rect_filled(
                extension_rect,
                0.0,
                Color32::from_rgba_unmultiplied(35, 115, 135, 32),
            );
            painter.line_segment(
                [
                    pos2(beat_to_x(clip_end_bar), rect.min.y + Self::RULER_HEIGHT),
                    pos2(beat_to_x(clip_end_bar), rect.max.y),
                ],
                Stroke::new(1.5, Color32::from_rgb(50, 180, 195)),
            );
            if extension_rect.width() > 90.0 {
                painter.text(
                    pos2(extension_rect.center().x, extension_rect.min.y + 8.0),
                    egui::Align2::CENTER_TOP,
                    "Drag or add notes to extend",
                    egui::FontId::proportional(10.0),
                    Color32::from_rgb(115, 195, 205),
                );
            }

            if let Some((selection_start, selection_end)) = self.state.ruler_selection {
                let selection_rect = Rect::from_min_max(
                    pos2(beat_to_x(selection_start), rect.min.y + Self::RULER_HEIGHT),
                    pos2(beat_to_x(selection_end), rect.max.y),
                );
                painter.rect_filled(
                    selection_rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(255, 190, 65, 24),
                );
                for x in [selection_rect.left(), selection_rect.right()] {
                    painter.line_segment(
                        [
                            pos2(x, selection_rect.top()),
                            pos2(x, selection_rect.bottom()),
                        ],
                        Stroke::new(1.0, Color32::from_rgb(255, 190, 65)),
                    );
                }
            }

            // 3. Top Musical Timeline Ruler
            let ruler_rect = Rect::from_min_size(
                pos2(rect.min.x, rect.min.y),
                vec2(canvas_width, Self::RULER_HEIGHT),
            );
            painter.rect_filled(ruler_rect, 0.0, Color32::from_rgb(26, 29, 36));
            painter.line_segment(
                [
                    pos2(rect.min.x, ruler_rect.max.y),
                    pos2(rect.max.x, ruler_rect.max.y),
                ],
                Stroke::new(1.0, Color32::from_rgb(50, 55, 65)),
            );

            let ruler_step = snap.max(0.001);
            let mut tick_beat = ruler_step;
            while tick_beat < display_beats {
                let beats_into_bar = tick_beat % Self::BEATS_PER_BAR;
                if beats_into_bar.abs() > 1e-4 {
                    let x = beat_to_x(tick_beat);
                    let tick_color = if (tick_beat % 1.0).abs() < 1e-4 {
                        Color32::from_rgb(70, 80, 95)
                    } else {
                        Color32::from_rgb(48, 54, 65)
                    };
                    painter.line_segment(
                        [pos2(x, ruler_rect.center().y), pos2(x, ruler_rect.bottom())],
                        Stroke::new(0.7, tick_color),
                    );
                }
                tick_beat += ruler_step;
            }

            // Bar numbers on ruler
            let mut b = 0.0;
            while b < total_beats {
                let bar_num = (b / 4.0) as usize + 1;
                let x = beat_to_x(b);
                painter.text(
                    pos2(x + 4.0, ruler_rect.min.y + 4.0),
                    egui::Align2::LEFT_TOP,
                    format!("Bar {bar_num}"),
                    egui::FontId::monospace(10.0),
                    Color32::from_rgb(180, 205, 225),
                );
                b += 4.0;
            }

            // 4. Render MIDI Notes
            let mut hovered_note_id = None;
            let mut hovered_edge = false;

            for note in &self.clip.notes {
                if note.pitch < min_pitch || note.pitch > max_pitch {
                    continue;
                }
                let x1 = beat_to_x(note.start_beat);
                let x2 = beat_to_x(note.end_beat());
                let y = pitch_to_y(note.pitch);
                let note_width = (x2 - x1).max(5.0);
                let note_rect =
                    Rect::from_min_size(pos2(x1, y + 1.0), vec2(note_width, key_height - 2.0));

                let is_hovered = mouse_pos.map_or(false, |pos| note_rect.contains(pos));
                let is_selected = self.state.selected_note_ids.contains(&note.id);
                if is_hovered {
                    hovered_note_id = Some(note.id);
                    if let Some(pos) = mouse_pos {
                        if (pos.x - note_rect.max.x).abs() <= Self::RESIZE_BORDER {
                            hovered_edge = true;
                        }
                    }
                }

                // Velocity color grading: brighter for higher velocity
                let vel_factor = note.velocity as f32 / 127.0;
                let fill_color = if is_hovered {
                    Color32::from_rgb(70, 220, 255)
                } else {
                    let r = (20.0 + 30.0 * vel_factor) as u8;
                    let g = (140.0 + 80.0 * vel_factor) as u8;
                    let b = (200.0 + 55.0 * vel_factor) as u8;
                    Color32::from_rgb(r, g, b)
                };

                painter.rect_filled(note_rect, 3.0, fill_color);
                painter.rect_stroke(
                    note_rect,
                    3.0,
                    Stroke::new(
                        if is_selected { 2.0 } else { 1.0 },
                        if is_selected {
                            Color32::from_rgb(255, 205, 85)
                        } else {
                            Color32::from_rgb(15, 60, 90)
                        },
                    ),
                    egui::StrokeKind::Inside,
                );

                // Right edge handle indicator
                if is_hovered {
                    let handle_rect = Rect::from_min_max(
                        pos2(note_rect.max.x - 3.0, note_rect.min.y),
                        note_rect.max,
                    );
                    painter.rect_filled(handle_rect, 1.0, Color32::WHITE);
                }

                // Note pitch name text
                if note_width >= 24.0 {
                    painter.text(
                        pos2(note_rect.min.x + 4.0, note_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        MidiNote::pitch_name(note.pitch),
                        egui::FontId::monospace(9.5),
                        Color32::from_rgb(15, 25, 35),
                    );
                }
            }

            // Set cursor icon
            if hovered_edge {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }

            // 5. Handle Mouse Input & Interactions
            if let Some(pos) = mouse_pos {
                let in_grid = pos.x >= rect.min.x + Self::KEYBOARD_WIDTH
                    && pos.x <= rect.max.x
                    && pos.y >= rect.min.y + Self::RULER_HEIGHT
                    && pos.y <= rect.max.y
                    && !fixed_ruler_hit;

                if response.clicked_by(egui::PointerButton::Primary) && !fixed_ruler_hit {
                    self.state.ruler_selection = None;
                    if let Some(note_id) = hovered_note_id {
                        if !self.state.selected_note_ids.contains(&note_id) {
                            self.state.selected_note_ids.clear();
                            self.state.selected_note_ids.insert(note_id);
                        }
                    }
                }

                // A. Grid Right-Click to Delete Note
                if response.secondary_clicked() && in_grid {
                    if let Some(id) = hovered_note_id {
                        self.clip.remove_note(id);
                        self.state.selected_note_ids.remove(&id);
                        output.clip_modified = true;
                    }
                }

                // Double-click an empty grid cell to add a note.
                if response.double_clicked_by(egui::PointerButton::Primary)
                    && in_grid
                    && hovered_note_id.is_none()
                {
                    let snapped_start = snap_beat(x_to_beat(pos.x));
                    self.clip
                        .add_note(y_to_pitch(pos.y), snapped_start, snap.max(0.25), 100);
                    self.state.selected_note_ids.clear();
                    output.clip_modified = true;
                }

                // Use the original press position so small pointer movement doesn't
                // turn a note drag into an empty-grid selection.
                let press_pos = ui
                    .ctx()
                    .input(|input| input.pointer.press_origin())
                    .unwrap_or(pos);
                let press_in_grid = press_pos.x >= rect.min.x + Self::KEYBOARD_WIDTH
                    && press_pos.x <= rect.max.x
                    && press_pos.y >= rect.min.y + Self::RULER_HEIGHT
                    && press_pos.y <= rect.max.y
                    && !(press_pos.y >= viewport_rect.min.y
                        && press_pos.y < viewport_rect.min.y + Self::RULER_HEIGHT);

                // Primary drags move/resize notes or create a selection rectangle.
                if response.drag_started_by(egui::PointerButton::Primary) && press_in_grid {
                    let click_beat = x_to_beat(press_pos.x);
                    let click_pitch = y_to_pitch(press_pos.y);
                    let mut pressed_note = None;
                    for note in &self.clip.notes {
                        if note.pitch < min_pitch || note.pitch > max_pitch {
                            continue;
                        }
                        let note_rect = Rect::from_min_size(
                            pos2(beat_to_x(note.start_beat), pitch_to_y(note.pitch) + 1.0),
                            vec2(
                                (note.duration_beats as f32 * beat_width).max(5.0),
                                key_height - 2.0,
                            ),
                        );
                        if note_rect.contains(press_pos) {
                            pressed_note = Some((
                                note.id,
                                (press_pos.x - note_rect.max.x).abs() <= Self::RESIZE_BORDER,
                            ));
                        }
                    }

                    if let Some((id, pressed_edge)) = pressed_note {
                        self.state.ruler_selection = None;
                        let note_opt = self.clip.notes.iter().find(|n| n.id == id).copied();
                        if let Some(note) = note_opt {
                            if pressed_edge {
                                self.state.move_origins.clear();
                                self.state.drag = Some(DragMode::ResizeRight {
                                    note_id: id,
                                    orig_duration: note.duration_beats,
                                    click_beat,
                                });
                            } else {
                                if !self.state.selected_note_ids.contains(&id) {
                                    self.state.selected_note_ids.clear();
                                    self.state.selected_note_ids.insert(id);
                                }
                                self.state.move_origins = self
                                    .clip
                                    .notes
                                    .iter()
                                    .filter(|note| self.state.selected_note_ids.contains(&note.id))
                                    .map(|note| NoteOrigin {
                                        id: note.id,
                                        start_beat: note.start_beat,
                                        pitch: note.pitch,
                                    })
                                    .collect();
                                self.state.drag = Some(DragMode::Move {
                                    click_beat,
                                    click_pitch,
                                });
                            }
                        }
                    } else {
                        self.state.ruler_selection = None;
                        self.state.move_origins.clear();
                        self.state.selected_note_ids.clear();
                        self.state.drag = Some(DragMode::Selecting {
                            origin: press_pos,
                            current: press_pos,
                        });
                    }
                }

                // D. Active Drag Processing
                if response.dragged_by(egui::PointerButton::Primary) {
                    let curr_beat = x_to_beat(pos.x);
                    let curr_pitch = y_to_pitch(pos.y);

                    if let Some(drag_mode) = self.state.drag {
                        match drag_mode {
                            DragMode::Move {
                                click_beat,
                                click_pitch,
                            } => {
                                let raw_delta = curr_beat - click_beat;
                                let delta_beat = if snap > 0.001 {
                                    (raw_delta / snap).round() * snap
                                } else {
                                    raw_delta
                                };
                                let pitch_diff = curr_pitch as i32 - click_pitch as i32;
                                output.clip_modified |= move_notes(
                                    self.clip,
                                    &self.state.move_origins,
                                    delta_beat,
                                    pitch_diff,
                                    min_pitch,
                                    max_pitch,
                                );
                            }
                            DragMode::ResizeRight {
                                note_id,
                                orig_duration,
                                click_beat,
                            } => {
                                if let Some(note) = self.clip.find_note_mut(note_id) {
                                    let delta_beat = curr_beat - click_beat;
                                    let raw_duration = orig_duration + delta_beat;
                                    let snapped_duration =
                                        snap_beat(raw_duration).max(snap.max(0.125));
                                    if (note.duration_beats - snapped_duration).abs() > 1e-4 {
                                        note.duration_beats = snapped_duration;
                                        output.clip_modified = true;
                                    }
                                }
                            }
                            DragMode::Selecting { origin, .. } => {
                                let selection = Rect::from_two_pos(origin, pos);
                                self.state.selected_note_ids = self
                                    .clip
                                    .notes
                                    .iter()
                                    .filter_map(|note| {
                                        if note.pitch < min_pitch || note.pitch > max_pitch {
                                            return None;
                                        }
                                        let note_rect = Rect::from_min_size(
                                            pos2(
                                                beat_to_x(note.start_beat),
                                                pitch_to_y(note.pitch) + 1.0,
                                            ),
                                            vec2(
                                                (note.duration_beats as f32 * beat_width).max(5.0),
                                                key_height - 2.0,
                                            ),
                                        );
                                        selection.intersects(note_rect).then_some(note.id)
                                    })
                                    .collect();
                                self.state.drag = Some(DragMode::Selecting {
                                    origin,
                                    current: pos,
                                });
                            }
                            DragMode::SelectingTime { .. } => {}
                        }
                    }
                }

                if let Some(DragMode::Selecting { origin, current }) = self.state.drag {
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

                // E. Drag Stopped
                if response.drag_stopped() {
                    if let Some(drag_mode) = self.state.drag.take() {
                        match drag_mode {
                            DragMode::Selecting { origin, .. } => {
                                let selection = Rect::from_two_pos(origin, pos);
                                self.state.selected_note_ids = self
                                    .clip
                                    .notes
                                    .iter()
                                    .filter_map(|note| {
                                        if note.pitch < min_pitch || note.pitch > max_pitch {
                                            return None;
                                        }
                                        let note_rect = Rect::from_min_size(
                                            pos2(
                                                beat_to_x(note.start_beat),
                                                pitch_to_y(note.pitch) + 1.0,
                                            ),
                                            vec2(
                                                (note.duration_beats as f32 * beat_width).max(5.0),
                                                key_height - 2.0,
                                            ),
                                        );
                                        selection.intersects(note_rect).then_some(note.id)
                                    })
                                    .collect();
                            }
                            mode @ DragMode::SelectingTime { .. } => {
                                self.state.drag = Some(mode);
                            }
                            _ => {}
                        }
                        self.clip.sort_notes();
                    }
                    self.state.move_origins.clear();
                }
            }

            if extend_clip_to_fit_notes(self.clip) {
                output.clip_modified = true;
            }

            // 6. Visual Playhead Tracking Line
            if let Some(p_beat) = self.playhead_beat {
                let bounded_beat = p_beat % self.clip.length_beats;
                let playhead_x = beat_to_x(bounded_beat);

                if playhead_x >= rect.min.x + Self::KEYBOARD_WIDTH && playhead_x <= rect.max.x {
                    // Playhead vertical line
                    painter.line_segment(
                        [pos2(playhead_x, rect.min.y), pos2(playhead_x, rect.max.y)],
                        Stroke::new(2.0, Color32::from_rgb(255, 65, 80)),
                    );

                    // Top triangular marker on ruler
                    let marker_half_w = 6.0;
                    let marker_h = 10.0;
                    let p1 = pos2(playhead_x - marker_half_w, rect.min.y);
                    let p2 = pos2(playhead_x + marker_half_w, rect.min.y);
                    let p3 = pos2(playhead_x, rect.min.y + marker_h);
                    painter.add(egui::epaint::PathShape::convex_polygon(
                        vec![p1, p2, p3],
                        Color32::from_rgb(255, 65, 80),
                        Stroke::NONE,
                    ));
                }
            }
        });

        let ruler_rect = Rect::from_min_size(
            scroll_output.inner_rect.min,
            vec2(
                scroll_output.inner_rect.width(),
                Self::RULER_HEIGHT.min(scroll_output.inner_rect.height()),
            ),
        );
        let ruler_response = ui.interact(
            ruler_rect,
            ui.make_persistent_id("piano_roll_fixed_ruler"),
            Sense::click_and_drag(),
        );
        if ruler_response.clicked_by(egui::PointerButton::Primary) {
            ruler_response.request_focus();
        }
        let content_rect = canvas_rect.unwrap_or(Rect::NOTHING);
        let beat_at_ruler_x =
            |x: f32| ((x - content_rect.min.x - Self::KEYBOARD_WIDTH) / beat_width).max(0.0) as f64;
        let ruler_pointer = ruler_response.interact_pointer_pos().filter(|pos| {
            pos.x >= content_rect.min.x + Self::KEYBOARD_WIDTH && pos.x <= content_rect.max.x
        });

        if ruler_response.clicked_by(egui::PointerButton::Primary) {
            if let Some(pos) = ruler_pointer {
                let beat = beat_at_ruler_x(pos.x);
                let range = snapped_range_for_beats(beat, beat, snap);
                self.state.ruler_selection = Some(range);
                self.state.selected_note_ids = note_ids_in_time_range(&self.clip.notes, range);
            }
        }
        if ruler_response.drag_started_by(egui::PointerButton::Primary) {
            if let Some(pos) = ruler_pointer {
                let beat = beat_at_ruler_x(pos.x);
                let range = snapped_range_for_beats(beat, beat, snap);
                self.state.ruler_selection = Some(range);
                self.state.selected_note_ids = note_ids_in_time_range(&self.clip.notes, range);
                self.state.move_origins.clear();
                self.state.drag = Some(DragMode::SelectingTime {
                    start_beat: beat,
                    current_beat: beat,
                });
            }
        }
        if ruler_response.dragged_by(egui::PointerButton::Primary) {
            if let (Some(pos), Some(DragMode::SelectingTime { start_beat, .. })) =
                (ruler_pointer, self.state.drag)
            {
                let current_beat = beat_at_ruler_x(pos.x);
                let range = snapped_range_for_beats(start_beat, current_beat, snap);
                self.state.ruler_selection = Some(range);
                self.state.selected_note_ids = note_ids_in_time_range(&self.clip.notes, range);
                self.state.drag = Some(DragMode::SelectingTime {
                    start_beat,
                    current_beat,
                });
                ui.ctx().request_repaint();
            }
        }
        if ruler_response.drag_stopped_by(egui::PointerButton::Primary) {
            if let Some(DragMode::SelectingTime {
                start_beat,
                current_beat,
            }) = self.state.drag.take()
            {
                let range = snapped_range_for_beats(start_beat, current_beat, snap);
                self.state.ruler_selection = Some(range);
                self.state.selected_note_ids = note_ids_in_time_range(&self.clip.notes, range);
                self.state.move_origins.clear();
            }
        }

        let ruler_painter = ui.painter_at(ruler_rect);
        ruler_painter.rect_filled(ruler_rect, 0.0, Color32::from_rgb(26, 29, 36));
        if content_rect.is_positive() {
            ruler_painter.rect_filled(
                Rect::from_min_max(
                    ruler_rect.min,
                    pos2(
                        (content_rect.min.x + Self::KEYBOARD_WIDTH).min(ruler_rect.max.x),
                        ruler_rect.max.y,
                    ),
                ),
                0.0,
                Color32::from_rgb(35, 38, 46),
            );
            ruler_painter.text(
                pos2(ruler_rect.left() + 6.0, ruler_rect.center().y),
                egui::Align2::LEFT_CENTER,
                "PITCH",
                egui::FontId::proportional(9.0),
                Color32::from_rgb(140, 155, 175),
            );
            if let Some((selection_start, selection_end)) = self.state.ruler_selection {
                let selection_rect = Rect::from_min_max(
                    pos2(
                        (content_rect.min.x
                            + Self::KEYBOARD_WIDTH
                            + selection_start as f32 * beat_width)
                            .max(ruler_rect.left()),
                        ruler_rect.top(),
                    ),
                    pos2(
                        (content_rect.min.x
                            + Self::KEYBOARD_WIDTH
                            + selection_end as f32 * beat_width)
                            .min(ruler_rect.right()),
                        ruler_rect.bottom(),
                    ),
                );
                if selection_rect.is_positive() {
                    ruler_painter.rect_filled(
                        selection_rect,
                        0.0,
                        Color32::from_rgba_unmultiplied(255, 190, 65, 50),
                    );
                }
            }

            let bar_count = (display_beats / Self::BEATS_PER_BAR).ceil() as usize;
            for bar in 0..bar_count {
                let beat = bar as f64 * Self::BEATS_PER_BAR;
                let x = content_rect.min.x + Self::KEYBOARD_WIDTH + beat as f32 * beat_width;
                let next_x = x + Self::BEATS_PER_BAR as f32 * beat_width;
                if next_x < ruler_rect.left() || x > ruler_rect.right() {
                    continue;
                }
                ruler_painter.line_segment(
                    [pos2(x, ruler_rect.top()), pos2(x, ruler_rect.bottom())],
                    Stroke::new(1.0, Color32::from_rgb(70, 80, 95)),
                );
                ruler_painter.text(
                    pos2(x + 5.0, ruler_rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    format!("BAR {}", bar + 1),
                    egui::FontId::monospace(9.0),
                    Color32::from_rgb(180, 205, 225),
                );
            }
        }
        ruler_painter.line_segment(
            [ruler_rect.left_bottom(), ruler_rect.right_bottom()],
            Stroke::new(1.0, Color32::from_rgb(50, 55, 65)),
        );

        let shortcuts_active = !ui.ctx().egui_wants_keyboard_input()
            && (canvas_hovered || ruler_response.hovered() || ruler_response.has_focus());
        if shortcuts_active {
            let (copy, paste, duplicate) = ui.ctx().input(|input| {
                let control = input.modifiers.ctrl || input.modifiers.command;
                (
                    control && input.key_pressed(egui::Key::C),
                    control && input.key_pressed(egui::Key::V),
                    control && input.key_pressed(egui::Key::B),
                )
            });

            if copy {
                self.state.clipboard = self
                    .state
                    .ruler_selection
                    .and_then(|range| make_range_clipboard(&self.clip.notes, range))
                    .or_else(|| make_clipboard(&self.clip.notes, &self.state.selected_note_ids));
            }

            if duplicate {
                if let Some(range) = self.state.ruler_selection {
                    if let Some(clipboard) = make_range_clipboard(&self.clip.notes, range) {
                        let destination = range.1;
                        let pasted = paste_clipboard(
                            self.clip,
                            &clipboard,
                            destination,
                            clipboard.lowest_pitch,
                        );
                        let old_length = self.clip.length_beats;
                        let latest_note_end = self
                            .clip
                            .notes
                            .iter()
                            .map(MidiNote::end_beat)
                            .fold(0.0, f64::max);
                        self.clip.set_length_beats(
                            old_length
                                .max(destination + clipboard.length_beats)
                                .max(latest_note_end),
                        );
                        output.clip_modified |=
                            !pasted.is_empty() || self.clip.length_beats > old_length;
                        self.state.selected_note_ids = pasted.into_iter().collect();
                        self.state.ruler_selection =
                            Some((destination, destination + clipboard.length_beats));
                    }
                } else {
                    let clipboard = make_clipboard(&self.clip.notes, &self.state.selected_note_ids)
                        .or_else(|| {
                            let beat = ruler_pointer
                                .map(|pos| beat_at_ruler_x(pos.x))
                                .or_else(|| {
                                    ui.ctx().input(|input| {
                                        input.pointer.interact_pos().and_then(|pos| {
                                            content_rect.contains(pos).then(|| {
                                                ((pos.x
                                                    - content_rect.min.x
                                                    - Self::KEYBOARD_WIDTH)
                                                    / beat_width)
                                                    .max(0.0)
                                                    as f64
                                            })
                                        })
                                    })
                                })
                                .unwrap_or(0.0);
                            let start = (beat / Self::BEATS_PER_BAR).floor() * Self::BEATS_PER_BAR;
                            make_range_clipboard(
                                &self.clip.notes,
                                (start, start + Self::BEATS_PER_BAR),
                            )
                        });
                    if let Some(clipboard) = clipboard {
                        let destination = clipboard.source_start_beat + clipboard.length_beats;
                        let pasted = paste_clipboard(
                            self.clip,
                            &clipboard,
                            destination,
                            clipboard.lowest_pitch,
                        );
                        if !pasted.is_empty() {
                            self.state.selected_note_ids = pasted.into_iter().collect();
                            output.clip_modified = true;
                        }
                    }
                }
            } else if paste {
                if let Some(clipboard) = self.state.clipboard.as_ref() {
                    let destination = ruler_pointer
                        .map(|pos| beat_at_ruler_x(pos.x))
                        .or_else(|| {
                            ui.ctx().input(|input| {
                                input.pointer.interact_pos().and_then(|pos| {
                                    content_rect.contains(pos).then(|| {
                                        ((pos.x - content_rect.min.x - Self::KEYBOARD_WIDTH)
                                            / beat_width)
                                            .max(0.0) as f64
                                    })
                                })
                            })
                        })
                        .unwrap_or(clipboard.source_start_beat + clipboard.length_beats);
                    let pasted =
                        paste_clipboard(self.clip, clipboard, destination, clipboard.lowest_pitch);
                    if !pasted.is_empty() {
                        self.state.selected_note_ids = pasted.into_iter().collect();
                        output.clip_modified = true;
                    }
                }
            }
        }

        output
    }
}

fn make_clipboard(notes: &[MidiNote], selected_ids: &HashSet<u64>) -> Option<NoteClipboard> {
    let selected: Vec<_> = notes
        .iter()
        .filter(|note| selected_ids.contains(&note.id))
        .collect();
    make_clipboard_from_notes(selected, None)
}

fn note_ids_in_time_range(notes: &[MidiNote], (start_beat, end_beat): (f64, f64)) -> HashSet<u64> {
    notes
        .iter()
        .filter(|note| note.start_beat < end_beat && note.end_beat() > start_beat)
        .map(|note| note.id)
        .collect()
}

fn make_range_clipboard(
    notes: &[MidiNote],
    (start_beat, end_beat): (f64, f64),
) -> Option<NoteClipboard> {
    let selected = notes
        .iter()
        .filter(|note| note.start_beat >= start_beat && note.start_beat < end_beat)
        .collect();
    make_clipboard_from_notes(selected, Some((start_beat, end_beat)))
}

fn make_clipboard_from_notes(
    selected: Vec<&MidiNote>,
    range: Option<(f64, f64)>,
) -> Option<NoteClipboard> {
    if let Some((start_beat, end_beat)) = range {
        if !start_beat.is_finite() || !end_beat.is_finite() || end_beat <= start_beat {
            return None;
        }
        let lowest_pitch = selected.iter().map(|note| note.pitch).min().unwrap_or(60);
        let mut copied_notes: Vec<_> = selected
            .into_iter()
            .map(|note| ClipboardNote {
                pitch_offset: note.pitch as i16 - lowest_pitch as i16,
                start_offset: note.start_beat - start_beat,
                duration_beats: note.duration_beats,
                velocity: note.velocity,
            })
            .collect();
        copied_notes.sort_by(|left, right| {
            left.start_offset
                .total_cmp(&right.start_offset)
                .then_with(|| left.pitch_offset.cmp(&right.pitch_offset))
        });
        return Some(NoteClipboard {
            notes: copied_notes,
            source_start_beat: start_beat,
            length_beats: end_beat - start_beat,
            lowest_pitch,
        });
    }

    let start_beat = selected
        .iter()
        .map(|note| note.start_beat)
        .fold(f64::INFINITY, f64::min);
    let end_beat = selected
        .iter()
        .map(|note| note.end_beat())
        .fold(f64::NEG_INFINITY, f64::max);
    let lowest_pitch = selected.iter().map(|note| note.pitch).min()?;
    if !start_beat.is_finite() || !end_beat.is_finite() {
        return None;
    }

    let mut copied_notes: Vec<_> = selected
        .into_iter()
        .map(|note| ClipboardNote {
            pitch_offset: note.pitch as i16 - lowest_pitch as i16,
            start_offset: note.start_beat - start_beat,
            duration_beats: note.duration_beats,
            velocity: note.velocity,
        })
        .collect();
    copied_notes.sort_by(|left, right| {
        left.start_offset
            .total_cmp(&right.start_offset)
            .then_with(|| left.pitch_offset.cmp(&right.pitch_offset))
    });

    Some(NoteClipboard {
        notes: copied_notes,
        source_start_beat: start_beat,
        length_beats: (end_beat - start_beat).max(0.0),
        lowest_pitch,
    })
}

fn zoomed_beat_width(current: f32, zoom_delta: f32) -> f32 {
    (current * zoom_delta).clamp(
        PianoRollWidget::MIN_BEAT_WIDTH,
        PianoRollWidget::MAX_BEAT_WIDTH,
    )
}

fn snapped_range_for_beats(first_beat: f64, last_beat: f64, step: f64) -> (f64, f64) {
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

fn paste_clipboard(
    clip: &mut MidiClip,
    clipboard: &NoteClipboard,
    start_beat: f64,
    lowest_pitch: u8,
) -> Vec<u64> {
    clipboard
        .notes
        .iter()
        .map(|note| {
            let pitch = (lowest_pitch as i16 + note.pitch_offset).clamp(0, 127) as u8;
            clip.add_note(
                pitch,
                (start_beat + note.start_offset).max(0.0),
                note.duration_beats,
                note.velocity,
            )
        })
        .collect()
}

fn move_notes(
    clip: &mut MidiClip,
    origins: &[NoteOrigin],
    beat_delta: f64,
    pitch_delta: i32,
    min_pitch: u8,
    max_pitch: u8,
) -> bool {
    let mut changed = false;
    for origin in origins {
        if let Some(note) = clip.find_note_mut(origin.id) {
            let start_beat = (origin.start_beat + beat_delta).max(0.0);
            let pitch =
                (origin.pitch as i32 + pitch_delta).clamp(min_pitch as i32, max_pitch as i32) as u8;
            if (note.start_beat - start_beat).abs() > 1e-4 || note.pitch != pitch {
                note.start_beat = start_beat;
                note.pitch = pitch;
                changed = true;
            }
        }
    }
    changed
}

fn extend_clip_to_fit_notes(clip: &mut MidiClip) -> bool {
    let latest_note_end = clip
        .notes
        .iter()
        .map(MidiNote::end_beat)
        .fold(0.0_f64, f64::max);
    if latest_note_end <= clip.length_beats + 1e-4 {
        return false;
    }

    let expanded_length =
        (latest_note_end / PianoRollWidget::BEATS_PER_BAR).ceil() * PianoRollWidget::BEATS_PER_BAR;
    clip.set_length_beats(expanded_length);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_past_clip_end_extend_the_clip_to_a_full_bar() {
        let mut clip = MidiClip::new("Growing", 4.0);
        clip.add_note(60, 4.5, 0.5, 100);

        assert!(extend_clip_to_fit_notes(&mut clip));
        assert_eq!(clip.length_beats, 8.0);
        assert!(!extend_clip_to_fit_notes(&mut clip));
    }

    #[test]
    fn copying_and_pasting_notes_preserves_relative_timing_pitch_and_velocity() {
        let mut clip = MidiClip::new("Copy", 4.0);
        let first = clip.add_note(60, 1.0, 0.5, 90);
        let second = clip.add_note(64, 2.0, 1.0, 110);
        let selected = HashSet::from([first, second]);
        let clipboard = make_clipboard(&clip.notes, &selected).expect("selection copied");

        let pasted = paste_clipboard(&mut clip, &clipboard, 5.0, 67);

        assert_eq!(pasted.len(), 2);
        let pasted_first = clip.find_note_mut(pasted[0]).expect("first pasted note");
        assert_eq!(pasted_first.pitch, 67);
        assert_eq!(pasted_first.start_beat, 5.0);
        assert_eq!(pasted_first.duration_beats, 0.5);
        assert_eq!(pasted_first.velocity, 90);
        let pasted_second = clip.find_note_mut(pasted[1]).expect("second pasted note");
        assert_eq!(pasted_second.pitch, 71);
        assert_eq!(pasted_second.start_beat, 6.0);
        assert_eq!(pasted_second.duration_beats, 1.0);
        assert_eq!(pasted_second.velocity, 110);
    }

    #[test]
    fn copying_without_a_selection_does_not_replace_clipboard() {
        let clip = MidiClip::new("Empty", 4.0);
        assert!(make_clipboard(&clip.notes, &HashSet::new()).is_none());
    }

    #[test]
    fn select_all_and_delete_only_selected_notes() {
        let mut clip = MidiClip::new("Notes", 4.0);
        let first = clip.add_note(60, 0.0, 0.5, 90);
        let selected = clip.add_note(64, 1.0, 0.5, 100);
        let mut state = PianoRollState::default();

        state.select_all_notes(&clip);
        assert_eq!(state.selected_note_ids.len(), 2);
        state.selected_note_ids = HashSet::from([selected]);

        assert!(state.delete_selected_notes(&mut clip));
        assert_eq!(clip.notes.len(), 1);
        assert_eq!(clip.notes[0].id, first);
        assert!(state.selected_note_ids.is_empty());
        assert!(!state.delete_selected_notes(&mut clip));
    }

    #[test]
    fn moving_selected_notes_preserves_their_relative_positions() {
        let mut clip = MidiClip::new("Move group", 4.0);
        let first = clip.add_note(60, 0.5, 0.25, 100);
        let second = clip.add_note(64, 1.5, 0.5, 100);
        let origins = clip
            .notes
            .iter()
            .map(|note| NoteOrigin {
                id: note.id,
                start_beat: note.start_beat,
                pitch: note.pitch,
            })
            .collect::<Vec<_>>();

        assert!(move_notes(&mut clip, &origins, 2.0, -2, 21, 108,));

        let moved_first = clip.find_note_mut(first).expect("first moved note");
        assert_eq!(moved_first.start_beat, 2.5);
        assert_eq!(moved_first.pitch, 58);
        let moved_second = clip.find_note_mut(second).expect("second moved note");
        assert_eq!(moved_second.start_beat, 3.5);
        assert_eq!(moved_second.pitch, 62);
    }

    #[test]
    fn ruler_selection_uses_snap_grid_in_either_direction() {
        assert_eq!(snapped_range_for_beats(1.31, 1.31, 0.25), (1.25, 1.5));
        assert_eq!(snapped_range_for_beats(1.5, 1.75, 0.25), (1.5, 1.75));
        assert_eq!(snapped_range_for_beats(1.75, 1.5, 0.125), (1.5, 1.75));
        assert_eq!(snapped_range_for_beats(0.0, 0.0, 0.5), (0.0, 0.5));
    }

    #[test]
    fn ruler_note_selection_updates_incrementally_and_includes_intersections() {
        let mut clip = MidiClip::new("Ruler selection", 8.0);
        let crossing = clip.add_note(60, 0.25, 1.5, 90);
        let next = clip.add_note(64, 2.0, 0.5, 100);
        let later = clip.add_note(67, 4.0, 0.5, 110);

        assert_eq!(
            note_ids_in_time_range(&clip.notes, (1.0, 1.5)),
            HashSet::from([crossing])
        );
        assert_eq!(
            note_ids_in_time_range(&clip.notes, (1.0, 2.5)),
            HashSet::from([crossing, next])
        );
        assert_eq!(
            note_ids_in_time_range(&clip.notes, (1.0, 4.5)),
            HashSet::from([crossing, next, later])
        );
    }

    #[test]
    fn piano_roll_zoom_is_incremental_and_bounded() {
        assert_eq!(zoomed_beat_width(55.0, 1.1), 60.5);
        assert_eq!(
            zoomed_beat_width(210.0, 1.1),
            PianoRollWidget::MAX_BEAT_WIDTH
        );
        assert_eq!(
            zoomed_beat_width(22.0, 0.5),
            PianoRollWidget::MIN_BEAT_WIDTH
        );
    }

    #[test]
    fn copying_a_ruler_range_preserves_the_full_bar_even_when_empty() {
        let mut clip = MidiClip::new("Bars", 8.0);
        clip.add_note(60, 4.5, 0.5, 90);
        clip.add_note(64, 7.5, 0.75, 110);
        clip.add_note(67, 8.0, 0.25, 100);
        let clipboard = make_range_clipboard(&clip.notes, (4.0, 8.0)).expect("selected bar copied");

        assert_eq!(clipboard.length_beats, 4.0);
        assert_eq!(clipboard.notes.len(), 2);
        assert_eq!(clipboard.notes[0].start_offset, 0.5);
        assert_eq!(clipboard.notes[1].start_offset, 3.5);

        let empty_bar = make_range_clipboard(&clip.notes, (0.0, 4.0)).expect("empty bar copied");
        assert!(empty_bar.notes.is_empty());
        assert_eq!(empty_bar.length_beats, 4.0);
    }
}
