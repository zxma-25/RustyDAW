use eframe::egui;
use std::sync::Arc;

const OXIDE_ICON_SVG: &[u8] = include_bytes!("../../images/oxide-icon-dark.svg");

fn rasterize_oxide_icon(size: u32) -> Vec<u8> {
    let options = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(OXIDE_ICON_SVG, &options)
        .expect("embedded Oxide SVG must be valid");
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(size, size).expect("Oxide icon dimensions must be valid");
    let source_size = tree.size();
    let transform = resvg::tiny_skia::Transform::from_scale(
        size as f32 / source_size.width(),
        size as f32 / source_size.height(),
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    pixmap
        .data()
        .chunks_exact(4)
        .flat_map(|pixel| {
            let alpha = pixel[3] as u16;
            let unpremultiply = |channel: u8| {
                if alpha == 0 {
                    0
                } else {
                    ((channel as u16 * 255 + alpha / 2) / alpha).min(255) as u8
                }
            };
            [
                unpremultiply(pixel[0]),
                unpremultiply(pixel[1]),
                unpremultiply(pixel[2]),
                pixel[3],
            ]
        })
        .collect()
}

pub fn load_oxide_icon(ctx: &egui::Context) -> egui::TextureHandle {
    let size = 128;
    let rgba = rasterize_oxide_icon(size);
    let color_image =
        egui::ColorImage::from_rgba_unmultiplied([size as usize, size as usize], &rgba);
    ctx.load_texture("oxide-icon", color_image, egui::TextureOptions::LINEAR)
}

/// Rasterizes the rounded Oxide SVG for the native window icon.
pub fn generate_oxide_icon_data() -> Arc<egui::IconData> {
    Arc::new(egui::IconData {
        rgba: rasterize_oxide_icon(256),
        width: 256,
        height: 256,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_svg_rasterizes_for_ui_and_native_icon() {
        let rgba = rasterize_oxide_icon(128);
        assert_eq!(rgba.len(), 128 * 128 * 4);
        assert_eq!(rgba[3], 0);

        let icon = generate_oxide_icon_data();
        assert_eq!(icon.width, 256);
        assert_eq!(icon.height, 256);
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
        assert!(icon.rgba[3] < 255);
        assert_eq!(
            &icon.rgba[128 * 256 * 4 + 128 * 4..][..4],
            &[244, 235, 226, 255]
        );
    }
}
