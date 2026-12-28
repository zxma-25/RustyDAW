#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod update;
mod ui;

use ui::DawApp;
use ui::logo::generate_oxide_icon_data;

fn main() -> eframe::Result<()> {
    // Force wgpu to use OpenGL (gl) backend instead of Vulkan to avoid
    // "SwapchainAcquireSemaphore still in use" errors on Linux/Intel/AMD
    unsafe {
        std::env::set_var("WGPU_BACKEND", "gl");
    }

    let app_title = "Oxide - Digital Audio Workstation";
    let native_options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 720.0])
            .with_min_inner_size([900.0, 520.0])
            .with_resizable(true)
            .with_title(app_title)
            .with_decorations(false)
            .with_transparent(!cfg!(target_os = "windows"))
            .with_icon(generate_oxide_icon_data()),
        ..Default::default()
    };

    eframe::run_native(
        app_title,
        native_options,
        Box::new(|cc| Ok(Box::new(DawApp::new(cc)))),
    )
}