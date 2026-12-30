#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod model;
mod platform;
mod tray;

fn main() -> eframe::Result {
    let show_at_start = std::env::args().any(|arg| arg == "--show");
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Device Power")
            .with_inner_size([390.0, 520.0])
            .with_min_inner_size([390.0, 520.0])
            .with_resizable(false)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_visible(show_at_start),
        ..Default::default()
    };

    eframe::run_native(
        "Device Power",
        options,
        Box::new(|creation_context| Ok(Box::new(app::DevicePowerApp::new(creation_context)))),
    )
}
