#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod data;
mod game;
mod launch;
mod modrinth;
mod net;
mod theme;
mod ui;
mod widgets;

fn main() -> eframe::Result {
    data::ensure_dirs();
    net::configure(&data::load_settings().proxy);

    // --launch <id> is used by desktop shortcuts.
    let args: Vec<String> = std::env::args().collect();
    let auto_launch = args.iter().position(|a| a == "--launch").and_then(|i| args.get(i + 1).cloned());

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("GreenLauncher")
            .with_inner_size([1000.0, 640.0])
            .with_min_inner_size([820.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native(
        "GreenLauncher",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc, auto_launch)))),
    )
}
