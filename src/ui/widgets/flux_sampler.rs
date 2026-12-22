use crate::audio::flux::{
    FluxSamplerState, MAX_FLUX_SLICES, add_slice_at_frame, clear_slices, midi_note_name,
    move_slice, remove_slice, slice_by_grid, slice_by_transients, slice_by_transients_in_region,
};
use crate::audio::{FilterType, SamplePlaybackMode};
use eframe::egui::{self, Color32, Rect, Stroke, pos2, vec2};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct FluxSamplerUiState {
    pub selected_slice_idx: usize,
    pub zoom: f32,
    pub pan: f32,
    pub transient_sensitivity: f32,
    pub slice_add_mode: bool,
    pub dragging_boundary: Option<usize>,
    pub dragging_slice: Option<(usize, usize)>,
    pub drag_start_frame: usize,
    pub chop_region_mode: bool,
    pub chop_region_start: f32,
    pub chop_region_end: f32,
}

impl Default for FluxSamplerUiState {
    fn default() -> Self {
        Self {
            selected_slice_idx: 0,
            zoom: 1.0,
            pan: 0.0,
            transient_sensitivity: 0.55,
            slice_add_mode: false,
            dragging_boundary: None,
            dragging_slice: None,
            drag_start_frame: 0,
            chop_region_mode: false,
            chop_region_start: 0.0,
            chop_region_end: 1.0,
        }
    }
}

#[derive(Debug, Default)]
pub struct FluxSamplerOutput {
    pub modified: bool,
    pub choose_sample: bool,
    pub load_sample: bool,
    pub audition_slice: Option<usize>,
}

pub fn show_flux_sampler_editor(
    ui: &mut egui::Ui,
    flux: &mut FluxSamplerState,
    ui_state: &mut FluxSamplerUiState,
    sample_path_input: &mut String,
    is_loading_sample: bool,
) -> FluxSamplerOutput {
    let mut output = FluxSamplerOutput::default();
    let accent = Color32::from_rgb(245, 115, 175);
    let accent_cyan = Color32::from_rgb(0, 215, 230);

    egui::Frame::group(ui.style())
        .fill(Color32::from_rgb(20, 24, 31))
        .stroke(Stroke::new(1.0, Color32::from_rgb(70, 46, 65)))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            // Header
            ui.horizontal(|ui| {
                ui.heading(egui::RichText::new("FLUX").strong().color(accent));
                ui.label(
                    egui::RichText::new("SAMPLE CHOPPER & SLICER")
                        .small()
                        .color(Color32::from_rgb(150, 165, 180)),
                );
                if let Some(sample) = &flux.sample {
                    let total_frames = sample.samples.len() / 2;
                    let dur_sec = total_frames as f64 / sample.sample_rate.max(1) as f64;
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} Hz · {:.2}s · {} slices",
                                sample.sample_rate,
                                dur_sec,
                                flux.slices.len()
                            ))
                            .small()
                            .color(accent_cyan),
                        );
                    });
                }
            });
            ui.label(
                egui::RichText::new(
                    "Load or drop WAV/MP3 audio, chop with Grid or Auto Transient, click pads to audition, and play slices from MIDI.",
                )
                .small()
                .color(Color32::from_rgb(165, 180, 195)),
            );
            ui.add_space(8.0);

            // Sample loading bar
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        !is_loading_sample,
                        egui::Button::new("＋  Choose Audio")
                            .fill(Color32::from_rgb(130, 45, 90)),
                    )
                    .clicked()
                {
                    output.choose_sample = true;
                }
                if ui.button("Load Path").clicked() {
                    output.load_sample = true;
                }
                if let Some(sample) = &flux.sample {
                    ui.label(
                        egui::RichText::new(&sample.name)
                            .strong()
                            .color(Color32::from_rgb(225, 232, 240)),
                    );
                } else {
                    ui.colored_label(Color32::from_rgb(255, 185, 45), "No sample loaded");
                }
            });
            ui.add(
                egui::TextEdit::singleline(sample_path_input)
                    .desired_width(f32::INFINITY)
                    .hint_text("Path to WAV or MP3 sample..."),
            );
            ui.add_space(8.0);

            // Interactive waveform view
            let total_frames = flux.total_frames();
            if !flux.slices.is_empty() {
                ui_state.selected_slice_idx =
                    ui_state.selected_slice_idx.min(flux.slices.len() - 1);
            } else {
                ui_state.selected_slice_idx = 0;
            }

            draw_flux_waveform(ui, flux, ui_state, &mut output, accent, accent_cyan);
            ui.add_space(6.0);

            // Zoom & Chopping Toolbar
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Zoom:").small());
                if ui
                    .add(egui::Slider::new(&mut ui_state.zoom, 1.0..=16.0).show_value(false))
                    .changed()
                {
                    ui_state.pan = ui_state.pan.clamp(0.0, (1.0 - 1.0 / ui_state.zoom).max(0.0));
                }
                if ui_state.zoom > 1.01 {
                    let max_pan = (1.0 - 1.0 / ui_state.zoom).max(0.0);
                    ui.label(egui::RichText::new("Pan:").small());
                    ui.add(egui::Slider::new(&mut ui_state.pan, 0.0..=max_pan).show_value(false));
                }

                ui.separator();
                ui.label(egui::RichText::new("Grid:").small());
                for count in [4usize, 8, 16, 32] {
                    if ui
                        .add_enabled(total_frames > 0, egui::Button::new(format!("{count}")))
                        .clicked()
                    {
                        flux.slices = Arc::from(slice_by_grid(total_frames, count));
                        ui_state.selected_slice_idx = 0;
                        output.modified = true;
                    }
                }

                ui.separator();
                if ui
                    .add_enabled(
                        total_frames > 0,
                        egui::Button::new("Auto Chop").fill(Color32::from_rgb(45, 75, 105)),
                    )
                    .clicked()
                {
                    if let Some(sample) = &flux.sample {
                        let new_slices = if ui_state.chop_region_mode {
                            let r_start = (ui_state.chop_region_start.clamp(0.0, 0.99)
                                * total_frames as f32) as usize;
                            let r_end = (ui_state.chop_region_end.clamp(0.01, 1.0)
                                * total_frames as f32) as usize;
                            slice_by_transients_in_region(
                                &sample.samples,
                                sample.sample_rate,
                                r_start,
                                r_end.max(r_start + 1),
                                ui_state.transient_sensitivity,
                                MAX_FLUX_SLICES,
                            )
                        } else {
                            slice_by_transients(
                                &sample.samples,
                                sample.sample_rate,
                                ui_state.transient_sensitivity,
                                MAX_FLUX_SLICES,
                            )
                        };
                        flux.slices = Arc::from(new_slices);
                        ui_state.selected_slice_idx = 0;
                        output.modified = true;
                    }
                }
                ui.toggle_value(&mut ui_state.chop_region_mode, "Region")
                    .on_hover_text("When enabled, Auto Chop only targets the selected start/end region");
                if ui_state.chop_region_mode {
                    ui.label(egui::RichText::new("Start:").small());
                    if ui
                        .add(
                            egui::Slider::new(&mut ui_state.chop_region_start, 0.0..=0.99)
                                .show_value(false),
                        )
                        .changed()
                    {
                        ui_state.chop_region_end = ui_state
                            .chop_region_end
                            .max((ui_state.chop_region_start + 0.01).min(1.0));
                    }
                    ui.label(egui::RichText::new("End:").small());
                    if ui
                        .add(
                            egui::Slider::new(&mut ui_state.chop_region_end, 0.01..=1.0)
                                .show_value(false),
                        )
                        .changed()
                    {
                        ui_state.chop_region_start = ui_state
                            .chop_region_start
                            .min((ui_state.chop_region_end - 0.01).max(0.0));
                    }
                }
                ui.label(egui::RichText::new("Sens:").small());
                ui.add(
                    egui::Slider::new(&mut ui_state.transient_sensitivity, 0.0..=1.0)
                        .show_value(false),
                );

                ui.separator();
                ui.toggle_value(&mut ui_state.slice_add_mode, "✂ Split Click")
                    .on_hover_text("When enabled, clicking the waveform inserts a new slice marker");
                if ui
                    .add_enabled(total_frames > 0, egui::Button::new("Clear"))
                    .clicked()
                {
                    flux.slices = Arc::from(clear_slices(total_frames));
                    ui_state.selected_slice_idx = 0;
                    output.modified = true;
                }
            });

            ui.add_space(8.0);

            // Pad Grid (Direct Auditioning)
            if !flux.slices.is_empty() {
                ui.label(
                    egui::RichText::new("Slice Pads (click to audition, or trigger via MIDI):")
                        .small()
                        .color(Color32::from_rgb(165, 180, 195)),
                );
                ui.add_space(4.0);
                let cols = 8usize;
                let slice_count = flux.slices.len();
                egui::Grid::new(("flux_pad_grid", flux.id))
                    .spacing(vec2(4.0, 4.0))
                    .show(ui, |ui| {
                        for idx in 0..slice_count {
                            let slice = flux.slices[idx];
                            let is_sel = ui_state.selected_slice_idx == idx;
                            let note_num = flux.root_note.saturating_add(idx as u8);
                            let note_label = midi_note_name(note_num);
                            let rev_tag = if slice.reverse ^ flux.reverse_global {
                                " ◀"
                            } else {
                                ""
                            };
                            let label = format!("{}\n{}{}", idx + 1, note_label, rev_tag);
                            let fill = if is_sel {
                                Color32::from_rgb(155, 55, 110)
                            } else {
                                Color32::from_rgb(35, 42, 54)
                            };
                            let btn = egui::Button::new(
                                egui::RichText::new(label)
                                    .small()
                                    .color(Color32::from_rgb(235, 240, 245)),
                            )
                            .fill(fill)
                            .stroke(Stroke::new(
                                1.0,
                                if is_sel {
                                    accent
                                } else {
                                    Color32::from_rgb(55, 65, 80)
                                },
                            ))
                            .min_size(vec2(58.0, 36.0));
                            if ui.add(btn).clicked() {
                                ui_state.selected_slice_idx = idx;
                                output.audition_slice = Some(idx);
                            }
                            if (idx + 1) % cols == 0 && idx + 1 < slice_count {
                                ui.end_row();
                            }
                        }
                    });
                ui.add_space(8.0);
            }

            // Selected Slice Controls
            if !flux.slices.is_empty() && total_frames > 0 {
                let sel_idx = ui_state.selected_slice_idx.min(flux.slices.len() - 1);
                let mut slices_vec = flux.slices.to_vec();
                let mut slice = slices_vec[sel_idx];
                let sample_rate = flux
                    .sample
                    .as_ref()
                    .map(|s| s.sample_rate.max(1))
                    .unwrap_or(44_100);
                let start_ms = slice.start_frame as f64 * 1000.0 / sample_rate as f64;
                let end_ms = slice.end_frame as f64 * 1000.0 / sample_rate as f64;

                egui::Frame::group(ui.style())
                    .fill(Color32::from_rgb(26, 31, 40))
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                egui::RichText::new(format!(
                                    "Slice {} ({})  [{:.0}ms – {:.0}ms]",
                                    sel_idx + 1,
                                    midi_note_name(flux.root_note.saturating_add(sel_idx as u8)),
                                    start_ms,
                                    end_ms
                                ))
                                .strong()
                                .color(accent),
                            );
                            if ui.checkbox(&mut slice.reverse, "Slice Reverse").changed() {
                                slices_vec[sel_idx] = slice;
                                flux.slices = Arc::from(slices_vec.clone());
                                output.modified = true;
                            }
                            ui.label("Pitch (st):");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut slice.pitch_semitones)
                                        .speed(0.1)
                                        .range(-24.0..=24.0),
                                )
                                .changed()
                            {
                                slices_vec[sel_idx] = slice;
                                flux.slices = Arc::from(slices_vec.clone());
                                output.modified = true;
                            }
                            ui.label("Level:");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut slice.gain)
                                        .speed(0.02)
                                        .range(0.0..=2.0),
                                )
                                .changed()
                            {
                                slices_vec[sel_idx] = slice;
                                flux.slices = Arc::from(slices_vec.clone());
                                output.modified = true;
                            }
                            let nudge_frames = (sample_rate / 100).max(64) as isize;
                            if ui
                                .button("◀ Move")
                                .on_hover_text("Shift slice earlier by 10ms")
                                .clicked()
                            {
                                flux.slices =
                                    Arc::from(move_slice(&flux.slices, sel_idx, -nudge_frames, total_frames));
                                output.modified = true;
                            }
                            if ui
                                .button("Move ▶")
                                .on_hover_text("Shift slice later by 10ms")
                                .clicked()
                            {
                                flux.slices =
                                    Arc::from(move_slice(&flux.slices, sel_idx, nudge_frames, total_frames));
                                output.modified = true;
                            }
                            if ui
                                .add_enabled(
                                    flux.slices.len() > 1,
                                    egui::Button::new("Remove Slice"),
                                )
                                .clicked()
                            {
                                let next = remove_slice(&flux.slices, sel_idx, total_frames);
                                flux.slices = Arc::from(next);
                                ui_state.selected_slice_idx =
                                    sel_idx.min(flux.slices.len().saturating_sub(1));
                                output.modified = true;
                            }
                        });
                    });
                ui.add_space(6.0);
            }

            // Global Playback, Pitch, Tempo, Envelope, Filter & Gain Controls
            egui::Frame::group(ui.style())
                .fill(Color32::from_rgb(24, 29, 37))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Root Note:");
                        egui::ComboBox::from_id_salt(("flux_root_note", flux.id))
                            .selected_text(format!(
                                "{} ({})",
                                midi_note_name(flux.root_note),
                                flux.root_note
                            ))
                            .width(92.0)
                            .show_ui(ui, |ui| {
                                for note in [24u8, 36, 48, 60, 72] {
                                    if ui
                                        .selectable_value(
                                            &mut flux.root_note,
                                            note,
                                            format!("{} ({})", midi_note_name(note), note),
                                        )
                                        .changed()
                                    {
                                        output.modified = true;
                                    }
                                }
                            });

                        ui.label("Mode:");
                        egui::ComboBox::from_id_salt(("flux_playback_mode", flux.id))
                            .selected_text(match flux.playback_mode {
                                SamplePlaybackMode::OneShot => "One-Shot",
                                SamplePlaybackMode::NoteGated => "Note-Gated",
                            })
                            .width(105.0)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_value(
                                        &mut flux.playback_mode,
                                        SamplePlaybackMode::OneShot,
                                        "One-Shot",
                                    )
                                    .changed()
                                {
                                    output.modified = true;
                                }
                                if ui
                                    .selectable_value(
                                        &mut flux.playback_mode,
                                        SamplePlaybackMode::NoteGated,
                                        "Note-Gated",
                                    )
                                    .changed()
                                {
                                    output.modified = true;
                                }
                            });

                        if ui.checkbox(&mut flux.choke_mode, "Choke").changed() {
                            output.modified = true;
                        }
                        if ui.checkbox(&mut flux.reverse_global, "Reverse All").changed() {
                            output.modified = true;
                        }
                    });

                    ui.horizontal_wrapped(|ui| {
                        ui.label("Pitch (st):");
                        if ui
                            .add(
                                egui::DragValue::new(&mut flux.global_pitch_semitones)
                                    .speed(0.1)
                                    .range(-24.0..=24.0),
                            )
                            .changed()
                        {
                            output.modified = true;
                        }
                        ui.label("Fine (ct):");
                        if ui
                            .add(
                                egui::DragValue::new(&mut flux.fine_tune_cents)
                                    .speed(1.0)
                                    .range(-100.0..=100.0),
                            )
                            .changed()
                        {
                            output.modified = true;
                        }
                        if ui.checkbox(&mut flux.tempo_sync, "Tempo Sync").changed() {
                            output.modified = true;
                        }
                        if flux.tempo_sync {
                            ui.label("Orig BPM:");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut flux.original_bpm)
                                        .speed(0.5)
                                        .range(40.0..=240.0),
                                )
                                .changed()
                            {
                                output.modified = true;
                            }
                        }
                    });

                    ui.horizontal_wrapped(|ui| {
                        ui.label("Attack (ms):");
                        if ui
                            .add(
                                egui::DragValue::new(&mut flux.attack_ms)
                                    .speed(0.5)
                                    .range(0.5..=500.0),
                            )
                            .changed()
                        {
                            output.modified = true;
                        }
                        ui.label("Release (ms):");
                        if ui
                            .add(
                                egui::DragValue::new(&mut flux.release_ms)
                                    .speed(1.0)
                                    .range(2.0..=2000.0),
                            )
                            .changed()
                        {
                            output.modified = true;
                        }
                        ui.label("Gain:");
                        if ui
                            .add(
                                egui::Slider::new(&mut flux.gain, 0.0..=2.0)
                                    .fixed_decimals(2),
                            )
                            .changed()
                        {
                            output.modified = true;
                        }
                    });

                    ui.horizontal_wrapped(|ui| {
                        if ui.checkbox(&mut flux.filter_enabled, "Filter").changed() {
                            output.modified = true;
                        }
                        if flux.filter_enabled {
                            egui::ComboBox::from_id_salt(("flux_filter_type", flux.id))
                                .selected_text(flux.filter_type.label())
                                .width(105.0)
                                .show_ui(ui, |ui| {
                                    for ft in [
                                        FilterType::LowPass,
                                        FilterType::HighPass,
                                        FilterType::BandPass,
                                    ] {
                                        if ui
                                            .selectable_value(&mut flux.filter_type, ft, ft.label())
                                            .changed()
                                        {
                                            output.modified = true;
                                        }
                                    }
                                });
                            ui.label("Cutoff:");
                            if ui
                                .add(
                                    egui::Slider::new(&mut flux.filter_cutoff_hz, 40.0..=18_000.0)
                                        .logarithmic(true)
                                        .suffix(" Hz"),
                                )
                                .changed()
                            {
                                output.modified = true;
                            }
                            ui.label("Res:");
                            if ui
                                .add(
                                    egui::Slider::new(&mut flux.filter_resonance, 0.05..=0.95)
                                        .fixed_decimals(2),
                                )
                                .changed()
                            {
                                output.modified = true;
                            }
                        }
                    });
                });
        });

    output
}

fn draw_flux_waveform(
    ui: &mut egui::Ui,
    flux: &mut FluxSamplerState,
    ui_state: &mut FluxSamplerUiState,
    output: &mut FluxSamplerOutput,
    accent: Color32,
    accent_cyan: Color32,
) {
    let desired_size = vec2(ui.available_width().max(260.0), 140.0);
    let (rect, response) =
        ui.allocate_exact_size(desired_size, egui::Sense::click_and_drag());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, 6.0, Color32::from_rgb(13, 17, 23));
    painter.rect_stroke(
        rect,
        6.0,
        Stroke::new(1.0, Color32::from_rgb(45, 58, 74)),
        egui::StrokeKind::Inside,
    );

    let Some(sample) = &flux.sample else {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Drop a WAV/MP3 sample or click Choose Audio to start chopping",
            egui::FontId::proportional(13.0),
            Color32::from_rgb(125, 140, 155),
        );
        return;
    };

    let total_frames = sample.samples.len() / 2;
    if total_frames == 0 {
        return;
    }

    // Mouse wheel zoom when hovered
    if response.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 0.1 {
            let factor = if scroll > 0.0 { 1.15 } else { 1.0 / 1.15 };
            ui_state.zoom = (ui_state.zoom * factor).clamp(1.0, 16.0);
            ui_state.pan = ui_state
                .pan
                .clamp(0.0, (1.0 - 1.0 / ui_state.zoom).max(0.0));
        }
    }

    let visible_span = (1.0 / ui_state.zoom.max(1.0)).clamp(0.01, 1.0);
    let view_start_norm = ui_state.pan.clamp(0.0, (1.0 - visible_span).max(0.0));
    let view_end_norm = (view_start_norm + visible_span).min(1.0);
    let view_start_frame = (view_start_norm * total_frames as f32) as usize;
    let view_end_frame = ((view_end_norm * total_frames as f32) as usize).max(view_start_frame + 1);
    let view_frames = (view_end_frame - view_start_frame).max(1);

    let frame_to_x = |frame: usize| -> f32 {
        let t = (frame as f32 - view_start_frame as f32) / view_frames as f32;
        rect.min.x + t * rect.width()
    };
    let x_to_frame = |x: f32| -> usize {
        let t = ((x - rect.min.x) / rect.width().max(1.0)).clamp(0.0, 1.0);
        (view_start_frame + (t * view_frames as f32).round() as usize).min(total_frames)
    };

    // Draw slice background regions
    for (idx, slice) in flux.slices.iter().enumerate() {
        let x0 = frame_to_x(slice.start_frame).max(rect.min.x);
        let x1 = frame_to_x(slice.end_frame).min(rect.max.x);
        if x1 <= x0 {
            continue;
        }
        let slice_rect = Rect::from_min_max(pos2(x0, rect.min.y), pos2(x1, rect.max.y));
        let is_sel = ui_state.selected_slice_idx == idx;
        let fill = if is_sel {
            Color32::from_rgba_unmultiplied(245, 115, 175, 36)
        } else if idx % 2 == 0 {
            Color32::from_rgba_unmultiplied(40, 55, 72, 24)
        } else {
            Color32::TRANSPARENT
        };
        if fill != Color32::TRANSPARENT {
            painter.rect_filled(slice_rect, 0.0, fill);
        }
    }

    // Center line
    let mid_y = rect.center().y;
    painter.line_segment(
        [pos2(rect.min.x, mid_y), pos2(rect.max.x, mid_y)],
        Stroke::new(1.0, Color32::from_rgb(34, 42, 54)),
    );

    // Waveform envelope
    let columns = (rect.width().round() as usize).clamp(32, 1024);
    let half_h = (rect.height() * 0.42).max(8.0);
    for col in 0..columns {
        let f0 = view_start_frame + (col * view_frames) / columns;
        let f1 = (view_start_frame + ((col + 1) * view_frames) / columns)
            .max(f0 + 1)
            .min(total_frames);
        let mut peak = 0.0f32;
        let step = ((f1 - f0) / 16).max(1);
        let mut f = f0;
        while f < f1 {
            let l = sample.samples[f * 2].abs();
            let r = sample.samples[f * 2 + 1].abs();
            peak = peak.max(l.max(r));
            f += step;
        }
        let x = rect.min.x + (col as f32 / columns as f32) * rect.width();
        let amp = peak.clamp(0.0, 1.0) * half_h;
        painter.line_segment(
            [pos2(x, mid_y - amp), pos2(x, mid_y + amp)],
            Stroke::new(1.0, accent_cyan),
        );
    }

    // Draw slice markers & header flags
    for (idx, slice) in flux.slices.iter().enumerate() {
        let x = frame_to_x(slice.start_frame);
        if x >= rect.min.x - 1.0 && x <= rect.max.x + 1.0 {
            let is_sel = ui_state.selected_slice_idx == idx;
            let marker_color = if is_sel {
                accent
            } else {
                Color32::from_rgb(245, 195, 70)
            };
            painter.line_segment(
                [pos2(x, rect.min.y), pos2(x, rect.max.y)],
                Stroke::new(if is_sel { 2.0 } else { 1.2 }, marker_color),
            );
            let badge_rect = Rect::from_min_size(pos2(x + 2.0, rect.min.y + 3.0), vec2(22.0, 14.0));
            painter.rect_filled(badge_rect, 2.0, marker_color);
            painter.text(
                badge_rect.center(),
                egui::Align2::CENTER_CENTER,
                format!("{}", idx + 1),
                egui::FontId::proportional(9.5),
                Color32::BLACK,
            );
        }
    }

    // Highlight selected Auto Chop region if enabled
    if ui_state.chop_region_mode {
        let r_start = (ui_state.chop_region_start.clamp(0.0, 1.0) * total_frames as f32) as usize;
        let r_end = (ui_state.chop_region_end.clamp(0.0, 1.0) * total_frames as f32) as usize;
        let rx0 = frame_to_x(r_start).max(rect.min.x);
        let rx1 = frame_to_x(r_end).min(rect.max.x);
        if rx1 > rx0 {
            let region_rect = Rect::from_min_max(pos2(rx0, rect.min.y), pos2(rx1, rect.max.y));
            painter.rect_filled(
                region_rect,
                0.0,
                Color32::from_rgba_unmultiplied(0, 215, 230, 22),
            );
            painter.line_segment(
                [pos2(rx0, rect.min.y), pos2(rx0, rect.max.y)],
                Stroke::new(1.5, accent_cyan),
            );
            painter.line_segment(
                [pos2(rx1, rect.min.y), pos2(rx1, rect.max.y)],
                Stroke::new(1.5, accent_cyan),
            );
        }
    }

    // Boundary drag or slice-body move interaction
    if response.drag_started() {
        if let Some(pos) = response.interact_pointer_pos() {
            let mut closest: Option<(usize, f32)> = None;
            for (idx, slice) in flux.slices.iter().enumerate().skip(1) {
                let bx = frame_to_x(slice.start_frame);
                let dist = (pos.x - bx).abs();
                if dist <= 8.0 && closest.is_none_or(|(_, best)| dist < best) {
                    closest = Some((idx, dist));
                }
            }
            if let Some((idx, _)) = closest {
                ui_state.dragging_boundary = Some(idx);
                ui_state.dragging_slice = None;
            } else {
                let frame = x_to_frame(pos.x);
                if let Some(idx) = flux
                    .slices
                    .iter()
                    .position(|s| frame >= s.start_frame && frame < s.end_frame)
                {
                    ui_state.selected_slice_idx = idx;
                    ui_state.dragging_slice = Some((idx, flux.slices[idx].start_frame));
                    ui_state.drag_start_frame = frame;
                    ui_state.dragging_boundary = None;
                }
            }
        }
    }
    if response.dragged() {
        if let (Some(boundary_idx), Some(pos)) =
            (ui_state.dragging_boundary, response.interact_pointer_pos())
        {
            let mut slices_vec = flux.slices.to_vec();
            if boundary_idx > 0 && boundary_idx < slices_vec.len() {
                let min_frame = slices_vec[boundary_idx - 1].start_frame + 64;
                let max_frame = slices_vec[boundary_idx].end_frame.saturating_sub(64);
                if max_frame > min_frame {
                    let new_frame = x_to_frame(pos.x).clamp(min_frame, max_frame);
                    slices_vec[boundary_idx - 1].end_frame = new_frame;
                    slices_vec[boundary_idx].start_frame = new_frame;
                    flux.slices = Arc::from(slices_vec);
                    output.modified = true;
                }
            }
        } else if let (Some((slice_idx, orig_start)), Some(pos)) =
            (ui_state.dragging_slice, response.interact_pointer_pos())
        {
            if let Some(current) = flux.slices.get(slice_idx) {
                let curr_frame = x_to_frame(pos.x);
                let target_start = (orig_start as isize
                    + (curr_frame as isize - ui_state.drag_start_frame as isize))
                    .max(0);
                let delta = target_start - current.start_frame as isize;
                if delta != 0 {
                    flux.slices = Arc::from(move_slice(&flux.slices, slice_idx, delta, total_frames));
                    output.modified = true;
                }
            }
        }
    }
    if response.drag_stopped() {
        ui_state.dragging_boundary = None;
        ui_state.dragging_slice = None;
    }

    // Click interaction: split in split-mode / Shift+click, otherwise select & audition slice
    if response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            let clicked_frame = x_to_frame(pos.x);
            let shift = ui.input(|i| i.modifiers.shift);
            if ui_state.slice_add_mode || shift {
                let updated = add_slice_at_frame(&flux.slices, clicked_frame, total_frames);
                flux.slices = Arc::from(updated);
                if let Some(idx) = flux
                    .slices
                    .iter()
                    .position(|s| clicked_frame >= s.start_frame && clicked_frame < s.end_frame)
                {
                    ui_state.selected_slice_idx = idx;
                }
                output.modified = true;
            } else if let Some(idx) = flux
                .slices
                .iter()
                .position(|s| clicked_frame >= s.start_frame && clicked_frame < s.end_frame)
            {
                ui_state.selected_slice_idx = idx;
                output.audition_slice = Some(idx);
            }
        }
    }
    if response.secondary_clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            let clicked_frame = x_to_frame(pos.x);
            let updated = add_slice_at_frame(&flux.slices, clicked_frame, total_frames);
            flux.slices = Arc::from(updated);
            output.modified = true;
        }
    }
}
