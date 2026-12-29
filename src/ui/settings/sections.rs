use super::*;

pub(crate) fn minecraft_section(ui: &mut egui::Ui, s: &mut Settings) {
    window_fields(ui, &mut s.window);
    ui.add_space(10.0);
    ui.label("Mod loader selected for new instances:");
    ui.horizontal(|ui| {
        for loader in [Loader::None, Loader::Fabric, Loader::Forge] {
            ui.radio_value(&mut s.default_loader, loader, loader.label());
        }
    });
}

pub(crate) fn general_section(ui: &mut egui::Ui, s: &mut Settings) {
    ui.label("Sort instances by");
    ui.horizontal(|ui| {
        ui.radio_value(&mut s.sort_by, SortBy::Name, "Name");
        ui.radio_value(&mut s.sort_by, SortBy::LastPlayed, "Last played");
        ui.radio_value(&mut s.sort_by, SortBy::Playtime, "Playtime");
    });
    ui.checkbox(&mut s.show_playtime, "Show playtime");
    ui.add_space(10.0);
    ui.checkbox(&mut s.start_minimized, "Start the launcher minimized");
    ui.add_space(6.0);
    let mut b = s.behaviour();
    behaviour_fields(ui, &mut b);
    s.minimize_on_launch = b.minimize_on_launch;
    s.close_on_quit = b.close_on_quit;
    s.show_console_on_launch = b.show_console_on_launch;
    s.show_console_on_crash = b.show_console_on_crash;
}

/// A colour that is either the theme's own (empty) or picked by the user.
pub(crate) fn custom_color(ui: &mut egui::Ui, label: &str, value: &mut String, fallback: egui::Color32) {
    ui.horizontal(|ui| {
        let mut color = theme::parse_hex(value).unwrap_or(fallback);
        if ui.color_edit_button_srgba(&mut color).changed() {
            *value = theme::to_hex(color);
        }
        ui.label(label);
        if !value.is_empty() && ui.button("Reset").clicked() {
            value.clear();
        }
    });
}

pub(crate) fn appearance_section(ui: &mut egui::Ui, s: &mut Settings) {
    let p = theme::palette();
    ui.label(RichText::new("Theme").strong());
    ui.horizontal(|ui| {
        ui.radio_value(&mut s.theme, "dark".to_string(), "OLED (true black)");
        ui.radio_value(&mut s.theme, "graphite".to_string(), "Graphite");
        ui.radio_value(&mut s.theme, "light".to_string(), "Light");
    });
    ui.add_space(10.0);

    ui.label(RichText::new("Accent colour").strong());
    ui.horizontal_wrapped(|ui| {
        for (name, hex) in theme::ACCENTS {
            let color = theme::parse_hex(hex).unwrap_or(p.accent);
            let (rect, response) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::click());
            response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, s.accent == hex, name));
            ui.painter().circle_filled(rect.center(), 11.0, color);
            if s.accent == hex {
                ui.painter().circle_stroke(rect.center(), 14.0, egui::Stroke::new(2.0_f32, p.text));
            }
            if response.on_hover_text(name).clicked() {
                s.accent = hex.to_string();
            }
        }
    });
    custom_color(ui, "Custom accent", &mut s.accent, p.accent);
    custom_color(ui, "Custom background", &mut s.background, p.background);
    ui.add_space(10.0);

    ui.label(RichText::new("Icon style").strong());
    ui.horizontal(|ui| {
        ui.radio_value(&mut s.icon_style, IconStyle::Outline, "Outline");
        ui.radio_value(&mut s.icon_style, IconStyle::Tiles, "Colourful tiles");
        ui.radio_value(&mut s.icon_style, IconStyle::Mono, "Monochrome");
    });
    ui.add_space(10.0);

    ui.label(RichText::new("Instance grid").strong());
    ui.horizontal(|ui| {
        ui.label("Icon size:");
        ui.radio_value(&mut s.tile_size, TileSize::Small, "Small");
        ui.radio_value(&mut s.tile_size, TileSize::Medium, "Medium");
        ui.radio_value(&mut s.tile_size, TileSize::Large, "Large");
    });
    ui.label("Icon for instances without their own:");
    ui.horizontal_wrapped(|ui| {
        for name in std::iter::once("grass").chain(widgets::ART.iter().map(|a| a.0)).chain(["letter"]) {
            if face_button(ui, &Face::named(name, "Ab"), name, s.default_icon == name) {
                s.default_icon = name.to_string();
            }
        }
    });
    ui.add_space(10.0);

    ui.label(RichText::new("Interface scale (applies when saved)").strong());
    let mut percent = (s.zoom() * 100.0).round();
    if ui.add(egui::Slider::new(&mut percent, 80.0..=150.0).step_by(5.0).suffix("%")).changed() {
        s.ui_scale = percent / 100.0;
    }
}

pub(crate) fn java_section(ui: &mut egui::Ui, s: &mut Settings) {
    memory_fields(ui, &mut s.min_memory_mb, &mut s.memory_mb);
    ui.label("Java arguments:");
    ui.add(egui::TextEdit::singleline(&mut s.custom_java_args).desired_width(f32::INFINITY));
    ui.label("Java path (empty = automatic):");
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut s.default_java_path).desired_width(360.0));
        if ui.button("Browse...").clicked() {
            if let Some(file) = rfd::FileDialog::new().pick_file() {
                s.default_java_path = file.to_string_lossy().into_owned();
            }
        }
    });
}

pub(crate) fn proxy_section(ui: &mut egui::Ui, s: &mut Settings) {
    ui.horizontal(|ui| {
        for (kind, label) in [(ProxyType::System, "System default"), (ProxyType::None, "None"), (ProxyType::Socks5, "SOCKS5"), (ProxyType::Http, "HTTP")] {
            ui.radio_value(&mut s.proxy.kind, kind, label);
        }
    });
    egui::Grid::new("proxy").num_columns(2).show(ui, |ui| {
        ui.label("Address:");
        ui.text_edit_singleline(&mut s.proxy.address);
        ui.end_row();
        ui.label("Port:");
        ui.add(egui::DragValue::new(&mut s.proxy.port).range(1..=65535));
        ui.end_row();
        ui.label("Username:");
        ui.text_edit_singleline(&mut s.proxy.username);
        ui.end_row();
        ui.label("Password:");
        ui.add(egui::TextEdit::singleline(&mut s.proxy.password).password(true));
        ui.end_row();
    });
}
