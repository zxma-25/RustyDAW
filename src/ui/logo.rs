use eframe::egui;
use std::sync::Arc;

pub fn load_oxide_lockup(ctx: &egui::Context) -> egui::TextureHandle {
    let image = image::load_from_memory(include_bytes!("../../images/Oxide logo lockup@1x.png"))
        .expect("embedded Oxide logo lockup must be a valid PNG")
        .to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let color_image = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());

    ctx.load_texture(
        "oxide-logo-lockup",
        color_image,
        egui::TextureOptions::LINEAR,
    )
}

/// Generates a crisp RGBA icon bitmap of the dark Oxide logo for the window titlebar & OS dock
pub fn generate_oxide_icon_data() -> Arc<egui::IconData> {
    let size: u32 = 64;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);

    for y in 0..size {
        for x in 0..size {
            let px = (x as f32 + 0.5) * (512.0 / size as f32);
            let py = (y as f32 + 0.5) * (512.0 / size as f32);

            let in_box = px >= 8.0 && px <= 504.0 && py >= 8.0 && py <= 504.0;
            let dx = (px - 256.0).abs().max(136.0) - 136.0;
            let dy = (py - 256.0).abs().max(136.0) - 136.0;
            let dist_corner = (dx * dx + dy * dy).sqrt();
            let inside_rounded_rect = in_box && dist_corner <= 116.0;

            if !inside_rounded_rect {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }

            let dist_center = ((px - 256.0).powi(2) + (py - 256.0).powi(2)).sqrt();
            let is_ring = (dist_center - 152.0).abs() <= 23.0;

            let bars: [(f32, f32, f32); 5] = [
                (186.0, 226.0, 60.0),
                (221.0, 186.0, 140.0),
                (248.0, 156.0, 200.0),
                (275.0, 200.0, 112.0),
                (310.0, 232.0, 48.0),
            ];
            let is_bar = bars
                .iter()
                .any(|&(bx, by, bh)| px >= bx && px <= bx + 16.0 && py >= by && py <= by + bh);

            if is_bar {
                rgba.extend_from_slice(&[244, 235, 226, 255]); // #F4EBE2
            } else if is_ring {
                let t = (px + py) / 1024.0;
                let r = (242.0 * (1.0 - t) + 143.0 * t) as u8;
                let g = (138.0 * (1.0 - t) + 49.0 * t) as u8;
                let b = (60.0 * (1.0 - t) + 9.0 * t) as u8;
                rgba.extend_from_slice(&[r, g, b, 255]);
            } else {
                let t = py / 512.0;
                let r = (42.0 * (1.0 - t) + 14.0 * t) as u8;
                let g = (36.0 * (1.0 - t) + 12.0 * t) as u8;
                let b = (32.0 * (1.0 - t) + 11.0 * t) as u8;
                rgba.extend_from_slice(&[r, g, b, 255]);
            }
        }
    }

    Arc::new(egui::IconData {
        rgba,
        width: size,
        height: size,
    })
}
