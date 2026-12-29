use super::*;

pub(crate) fn memory_fields(ui: &mut egui::Ui, min: &mut u32, max: &mut u32) {
    egui::Grid::new("memory").num_columns(2).show(ui, |ui| {
        ui.label("Minimum memory (MB):");
        ui.add(egui::DragValue::new(min).range(128..=65536).speed(32));
        ui.end_row();
        ui.label("Maximum memory (MB):");
        ui.add(egui::DragValue::new(max).range(512..=65536).speed(64));
        ui.end_row();
    });
}

pub(crate) fn window_fields(ui: &mut egui::Ui, window: &mut GameWindow) {
    ui.checkbox(&mut window.fullscreen, "Start in fullscreen");
    ui.add_enabled_ui(!window.fullscreen, |ui| {
        ui.checkbox(&mut window.custom, "Use a custom window size");
        ui.horizontal(|ui| {
            ui.add_enabled(window.custom, egui::DragValue::new(&mut window.width).range(320..=15360));
            ui.label("×");
            ui.add_enabled(window.custom, egui::DragValue::new(&mut window.height).range(240..=8640));
        });
    });
}

pub(crate) fn behaviour_fields(ui: &mut egui::Ui, b: &mut Behaviour) {
    ui.checkbox(&mut b.minimize_on_launch, "Minimize the launcher while the game runs");
    ui.checkbox(&mut b.close_on_quit, "Close the launcher when the game quits");
    ui.checkbox(&mut b.show_console_on_launch, "Show the console when the game launches");
    ui.checkbox(&mut b.show_console_on_crash, "Show the console when the game crashes");
}

pub(crate) fn command_fields(ui: &mut egui::Ui, c: &mut Commands) {
    for (label, value, hint) in [
        ("Before launch", &mut c.pre_launch, "Runs first; launch stops if it fails"),
        ("Wrapper", &mut c.wrapper, "Program that starts Java"),
        ("After exit", &mut c.post_exit, "Runs when the game closes"),
    ] {
        ui.label(label);
        ui.add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(f32::INFINITY));
    }
    ui.label(RichText::new("$INST_NAME, $INST_DIR and $INST_MC_DIR are set as environment variables (%NAME% in cmd).").small());
}

pub(crate) fn env_field(ui: &mut egui::Ui, env: &mut String) {
    ui.label("Environment variables, one NAME=value per line:");
    ui.add(egui::TextEdit::multiline(env).desired_rows(3).desired_width(f32::INFINITY));
}

/// A heading with a checkbox; while off, the global value applies.
pub(crate) fn override_section<T: Clone>(ui: &mut egui::Ui, title: &str, value: &mut Option<T>, global: T, body: impl FnOnce(&mut egui::Ui, &mut T)) {
    let mut on = value.is_some();
    if ui.checkbox(&mut on, RichText::new(title).strong()).changed() {
        *value = on.then(|| global.clone());
    }
    ui.indent(title, |ui| match value {
        Some(v) => body(ui, v),
        None => {
            let mut preview = global;
            ui.add_enabled_ui(false, |ui| body(ui, &mut preview));
        }
    });
    ui.add_space(8.0);
}
