//! Instance icons and names: resolving what to draw, and the dialogs that change them.

use super::{open_folder, App};
use crate::data::{Instance, TileSize};
use crate::icons::Source;
use crate::theme;
use crate::widgets::{Face, ART};
use eframe::egui::{self, RichText};
use std::path::Path;

const FILE: &str = "file:";

pub fn icon_side(size: TileSize) -> f32 {
    match size {
        TileSize::Small => 36.0,
        TileSize::Medium => 48.0,
        TileSize::Large => 72.0,
    }
}

/// A clickable preview of one icon, outlined when it is the current choice.
pub fn face_button(ui: &mut egui::Ui, face: &Face, label: &str, selected: bool) -> bool {
    let p = theme::palette();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(48.0, 48.0), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, label));
    if selected {
        ui.painter().rect_stroke(rect, 8.0, egui::Stroke::new(2.0_f32, p.accent));
    } else if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 8.0, p.hover);
    }
    face.paint(ui.painter(), rect.shrink(7.0));
    response.on_hover_text(label).clicked()
}

/// Scales a picture down and stores it in the instance folder under a new name.
fn import_icon(source: &Path, instance_dir: &Path) -> Result<String, String> {
    let image = image::open(source).map_err(|e| format!("Could not read that image: {e}"))?;
    // A new name each time, so a cached copy of the old picture is never shown.
    let name = format!("icon-{}.png", crate::cache::millis());
    image.thumbnail(128, 128).save(instance_dir.join(&name)).map_err(|e| e.to_string())?;
    Ok(format!("{FILE}{name}"))
}

/// The picture file of an icon value, refused if it points outside the instance.
fn icon_file(icon: &str) -> Option<&str> {
    let name = icon.strip_prefix(FILE)?;
    (Path::new(name).file_name()?.to_str()? == name && name.starts_with("icon-")).then_some(name)
}

impl App {
    pub(super) fn face_of(&mut self, ctx: &egui::Context, inst: &Instance) -> Face {
        if let Some(name) = icon_file(&inst.icon) {
            let texture = self.icons.get(ctx, Source::File(inst.dir().join(name)), 128);
            return texture.map_or(Face::Grass, Face::Image);
        }
        let icon = if inst.icon.is_empty() { &self.settings.default_icon } else { &inst.icon };
        Face::named(icon, &inst.name)
    }

    fn set_icon(&mut self, mut inst: Instance, icon: String) {
        let previous = icon_file(&inst.icon).map(|name| inst.dir().join(name));
        inst.icon = icon;
        self.update_instance(inst);
        // The replaced picture is ours and no longer used.
        if let Some(old) = previous {
            let _ = std::fs::remove_file(old);
        }
    }

    pub(super) fn look_dialogs(&mut self, ctx: &egui::Context) {
        self.icon_picker_dialog(ctx);
        self.rename_dialog(ctx);
    }

    fn icon_picker_dialog(&mut self, ctx: &egui::Context) {
        let Some(id) = self.icon_picker.clone() else { return };
        let Some(inst) = self.instance(&id).cloned() else {
            self.icon_picker = None;
            return;
        };
        let p = theme::palette();
        let mut open = true;
        let mut chosen: Option<String> = None;
        let mut browse = false;
        super::modal("Change icon", [380.0, 240.0]).open(&mut open).resizable(false).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.horizontal_wrapped(|ui| {
                for name in std::iter::once("grass").chain(ART.iter().map(|a| a.0)).chain(["letter"]) {
                    if face_button(ui, &Face::named(name, &inst.name), name, inst.icon == name) {
                        chosen = Some(name.to_string());
                    }
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                browse = ui.button("Use my own image...").clicked();
                if ui.add_enabled(!inst.icon.is_empty(), egui::Button::new("Use default")).clicked() {
                    chosen = Some(String::new());
                }
            });
            ui.label(RichText::new("PNG, JPG, WebP or GIF. A square picture looks best.").color(p.muted).small());
        });
        if browse {
            if let Some(file) = rfd::FileDialog::new().add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif"]).pick_file() {
                match import_icon(&file, &inst.dir()) {
                    Ok(icon) => chosen = Some(icon),
                    Err(e) => self.alert = Some(e),
                }
            }
        }
        if let Some(icon) = chosen {
            self.set_icon(inst, icon);
            self.icon_picker = None;
        } else if !open {
            self.icon_picker = None;
        }
    }

    fn rename_dialog(&mut self, ctx: &egui::Context) {
        let Some((id, mut name)) = self.rename_draft.take() else { return };
        let Some(mut inst) = self.instance(&id).cloned() else { return };
        let mut open = true;
        let (mut save, mut cancel) = (false, false);
        // Moving the folder is impossible while the game or a download is using it.
        let busy = self.running.contains_key(&id) || self.edit.as_ref().is_some_and(|d| d.id == id);
        super::modal("Rename instance", [340.0, 120.0]).open(&mut open).resizable(false).show(ctx, |ui| {
            let field = ui.add(egui::TextEdit::singleline(&mut name).desired_width(320.0).char_limit(80));
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if busy {
                ui.label("Stop the game and close this instance's window first.");
            }
            ui.horizontal(|ui| {
                save = ui.add_enabled(!busy && !name.trim().is_empty(), egui::Button::new("Rename")).clicked() || (enter && !busy);
                cancel = ui.button("Cancel").clicked();
                if ui.button("Open folder").clicked() {
                    if let Err(e) = open_folder(inst.dir()) {
                        self.alert = Some(format!("Could not open folder: {e}"));
                    }
                }
            });
        });
        if save {
            if let Err(e) = inst.rename(&name) {
                self.alert = Some(format!("Could not rename: {e}"));
            }
            super::reload(&mut self.instances);
        } else if open && !cancel {
            self.rename_draft = Some((id, name));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_pictures_and_rejects_paths() {
        assert_eq!(icon_file("file:icon-1.png"), Some("icon-1.png"));
        for bad in ["grass", "file:../icon-1.png", "file:C:\\icon-1.png", "file:instance.json"] {
            assert_eq!(icon_file(bad), None, "{bad}");
        }
        let dir = std::env::temp_dir().join(format!("greenlauncher-icon-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbaImage::new(300, 200).save(dir.join("in.png")).unwrap();
        let icon = import_icon(&dir.join("in.png"), &dir).unwrap();
        let stored = image::open(dir.join(icon_file(&icon).unwrap())).unwrap();
        assert_eq!((stored.width(), stored.height()), (128, 85));
        assert!(import_icon(&dir.join("missing.png"), &dir).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
