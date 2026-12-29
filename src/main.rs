#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cache;
mod data;
mod folders;
mod forge;
mod game;
mod icons;
mod launch;
mod location;
mod modrinth;
mod net;
mod theme;
mod ui;
mod update;
mod widgets;

/// The icon for every window and the taskbar; `assets/make-icon.ps1` draws it.
pub fn app_icon() -> std::sync::Arc<eframe::egui::IconData> {
    static ICON: std::sync::OnceLock<std::sync::Arc<eframe::egui::IconData>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let image = image::load_from_memory(include_bytes!("../assets/icon.png")).expect("bundled icon").to_rgba8();
        let (width, height) = image.dimensions();
        std::sync::Arc::new(eframe::egui::IconData { rgba: image.into_raw(), width, height })
    })
    .clone()
}

fn main() -> eframe::Result {
    update::clean_up();
    if let Err(e) = location::init() {
        eprintln!("GreenLauncher: {e}");
    }
    // When the saved custom folder is unavailable, do not create any data folders
    // elsewhere; the UI shows a recovery dialog first.
    if location::location_error().is_none() {
        data::ensure_dirs();
        data::migrate_instance_folders();
        net::configure(&data::load_settings().proxy);
    }

    // --launch <id> is used by desktop shortcuts.
    let args: Vec<String> = std::env::args().collect();
    let auto_launch = args.iter().position(|a| a == "--launch").and_then(|i| args.get(i + 1).cloned());

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(concat!("GreenLauncher ", env!("CARGO_PKG_VERSION")))
            .with_icon(app_icon())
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
