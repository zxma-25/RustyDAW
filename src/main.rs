mod audio;
mod ui;

use ui::DawApp;

fn main() -> eframe::Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1020.0, 680.0])
            .with_min_inner_size([780.0, 480.0])
            .with_title("efame - Rust Audio DAW Prototype"),
        ..Default::default()
    };

    eframe::run_native(
        "efame - Rust Audio DAW Prototype",
        native_options,
        Box::new(|cc| Ok(Box::new(DawApp::new(cc)))),
    )
}
