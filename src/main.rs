mod audio;
mod ui;

use ui::DawApp;

fn main() -> eframe::Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([860.0, 580.0])
            .with_min_inner_size([640.0, 420.0])
            .with_title("Rust DAW Engine"),
        ..Default::default()
    };

    eframe::run_native(
        "Rust DAW Engine",
        native_options,
        Box::new(|cc| Ok(Box::new(DawApp::new(cc)))),
    )
}
