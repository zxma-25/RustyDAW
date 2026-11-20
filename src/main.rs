mod audio;
mod ui;

use ui::logo::generate_oxide_icon_data;
use ui::DawApp;

fn main() -> eframe::Result<()> {
    let app_title = "Oxide - Digital Audio Workstation";
    let native_options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1020.0, 680.0])
            .with_min_inner_size([780.0, 480.0])
            .with_title(app_title)
            .with_icon(generate_oxide_icon_data()),
        ..Default::default()
    };

    eframe::run_native(
        app_title,
        native_options,
        Box::new(|cc| Ok(Box::new(DawApp::new(cc)))),
    )
}
