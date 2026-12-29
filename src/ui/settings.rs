//! The launcher settings window and the per-instance settings page.

mod fields;
pub(crate) use fields::*;
mod sections;
pub(crate) use sections::*;

use super::looks::face_button;
use super::updates::UpdateState;
use super::{open_folder, App, LocationConfirm};
use crate::data::{self, Behaviour, Commands, GameWindow, IconStyle, Instance, Loader, Memory, ProxyType, Settings, SortBy, TileSize};
use crate::location;
use crate::net;
use crate::theme::{self, Palette};
use crate::update;
use crate::widgets::{self, Face, Icon};
use eframe::egui::{self, RichText};

#[derive(Clone, Copy, PartialEq)]
pub enum Section {
    General,
    Appearance,
    Minecraft,
    Java,
    Accounts,
    Commands,
    Proxy,
    DataFolder,
    Updates,
}

const SECTIONS: [(Section, Icon, &str); 9] = [
    (Section::General, Icon::Settings, "General"),
    (Section::Appearance, Icon::Brush, "Appearance"),
    (Section::Minecraft, Icon::Version, "Minecraft"),
    (Section::Java, Icon::Java, "Java"),
    (Section::Accounts, Icon::Head, "Accounts"),
    (Section::Commands, Icon::Console, "Commands"),
    (Section::Proxy, Icon::Worlds, "Proxy"),
    (Section::DataFolder, Icon::Folder, "Data folder"),
    (Section::Updates, Icon::Update, "Updates"),
];

fn viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("settings")
}

impl App {
    /// Saves an edited instance and updates the copy the windows draw from.
    pub(super) fn update_instance(&mut self, updated: Instance) {
        if let Err(e) = updated.save() {
            self.alert = Some(format!("Save failed: {e}"));
        }
        if let Some(slot) = self.instances.iter_mut().find(|i| i.id == updated.id) {
            *slot = updated;
        }
    }

    pub(super) fn instance_settings_page(&mut self, ui: &mut egui::Ui, inst: &Instance) {
        let global = self.settings.clone();
        let mut edited = inst.clone();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let o = &mut edited.overrides;
            ui.label(RichText::new("Ticked sections replace the launcher settings for this instance only.").small());
            ui.add_space(8.0);
            egui::Grid::new("instance-basics").num_columns(2).show(ui, |ui| {
                ui.label("Account:");
                let current = if o.account.is_empty() { "Default account" } else { o.account.as_str() }.to_string();
                egui::ComboBox::from_id_salt("account").selected_text(current).show_ui(ui, |ui| {
                    ui.selectable_value(&mut o.account, String::new(), "Default account");
                    for a in &self.accounts {
                        ui.selectable_value(&mut o.account, a.username.clone(), &a.username);
                    }
                });
                ui.end_row();
                ui.label("Join server on launch:");
                ui.add(egui::TextEdit::singleline(&mut o.join_server).hint_text("play.example.net:25565"));
                ui.end_row();
                ui.label("Java path:");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut edited.java_path_override).hint_text("Automatic").desired_width(360.0));
                    if ui.button("Browse...").clicked() {
                        if let Some(file) = rfd::FileDialog::new().pick_file() {
                            edited.java_path_override = file.to_string_lossy().into_owned();
                        }
                    }
                });
                ui.end_row();
            });
            ui.add_space(8.0);
            override_section(ui, "Memory", &mut o.memory, Memory { min: global.min_memory_mb, max: global.memory_mb }, |ui, m| {
                memory_fields(ui, &mut m.min, &mut m.max)
            });
            override_section(ui, "Java arguments", &mut o.java_args, global.custom_java_args.clone(), |ui, args| {
                ui.add(egui::TextEdit::singleline(args).desired_width(f32::INFINITY));
            });
            override_section(ui, "Game window", &mut o.window, global.window, window_fields);
            override_section(ui, "Launcher behaviour", &mut o.behaviour, global.behaviour(), behaviour_fields);
            override_section(ui, "Custom commands", &mut o.commands, global.commands.clone(), command_fields);
            override_section(ui, "Environment variables", &mut o.env_vars, global.env_vars.clone(), env_field);
        });
        if edited.overrides != inst.overrides || edited.java_path_override != inst.java_path_override {
            self.update_instance(edited);
        }
    }

    /// Opens the settings window on a section, or brings it forward.
    pub(super) fn open_settings(&mut self, section: Section) {
        self.settings_section = section;
        if self.settings_draft.is_none() {
            self.settings_draft = Some(self.settings.clone());
        }
        self.focus_window("settings");
    }

    pub(super) fn settings_window(&mut self, ctx: &egui::Context) {
        let Some(mut s) = self.settings_draft.take() else { return };
        let builder = egui::ViewportBuilder::default()
            .with_title("Settings - GreenLauncher")
            .with_icon(crate::app_icon())
            .with_inner_size([900.0, 600.0])
            .with_min_inner_size([760.0, 480.0]);
        let (mut save, mut close) = (false, false);
        ctx.show_viewport_immediate(viewport(), builder, |ctx, _| {
            let p = theme::palette();
            let frame = egui::Frame::none().fill(p.background).inner_margin(egui::Margin::same(10.0));
            egui::TopBottomPanel::bottom("settings-bar").frame(frame).show(ctx, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close |= ui.button("Cancel").clicked();
                    save |= ui.add(egui::Button::new(RichText::new("Save").color(p.ink).strong()).fill(p.accent)).clicked();
                });
            });
            egui::SidePanel::left("settings-nav").exact_width(170.0).resizable(false).frame(frame).show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (section, icon, label) in SECTIONS {
                    if widgets::nav_item(ui, &p, icon, label, self.settings_section == section).clicked() {
                        self.settings_section = section;
                    }
                }
            });
            egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                let section = self.settings_section;
                let title = SECTIONS.iter().find(|x| x.0 == section).map_or("", |x| x.2);
                ui.label(RichText::new(title).strong().size(16.0));
                ui.separator();
                egui::ScrollArea::vertical().id_salt(title).auto_shrink([false, false]).show(ui, |ui| match section {
                    Section::General => general_section(ui, &mut s),
                    Section::Appearance => appearance_section(ui, &mut s),
                    Section::Minecraft => minecraft_section(ui, &mut s),
                    Section::Java => java_section(ui, &mut s),
                    Section::Accounts => self.accounts_section(ui, &p),
                    Section::Commands => {
                        command_fields(ui, &mut s.commands);
                        env_field(ui, &mut s.env_vars);
                    }
                    Section::Proxy => proxy_section(ui, &mut s),
                    Section::DataFolder => self.data_section(ui),
                    Section::Updates => self.updates_section(ui, &p, &mut s),
                });
            });
            // Questions raised from here have to appear in this window.
            self.location_dialog(ctx);
            self.update_prompt(ctx);
            self.alert_dialog(ctx);
            close |= ctx.input(|i| i.viewport().close_requested());
        });
        // Appearance changes are previewed at once and undone if not saved.
        let appearance = |x: &Settings| (x.theme.clone(), x.accent.clone(), x.background.clone(), x.icon_style);
        if !save {
            let shown = if close { &self.settings } else { &s };
            let key = egui::Id::new("appearance-shown");
            if ctx.data(|d| d.get_temp::<(String, String, String, IconStyle)>(key)) != Some(appearance(shown)) {
                theme::apply(ctx, shown);
                ctx.data_mut(|d| d.insert_temp(key, appearance(shown)));
            }
        }
        if save {
            ctx.data_mut(|d| d.remove::<(String, String, String, IconStyle)>(egui::Id::new("appearance-shown")));
            s.proxy.address = s.proxy.address.trim().into();
            match data::save_settings(&s) {
                Ok(()) => {
                    net::configure(&s.proxy);
                    theme::apply(ctx, &s);
                    ctx.set_zoom_factor(s.zoom());
                    self.settings = s;
                }
                Err(e) => {
                    self.alert = Some(format!("Failed saving settings: {e}"));
                    self.settings_draft = Some(s);
                }
            }
        } else if !close {
            self.settings_draft = Some(s);
        }
    }

    /// Account changes are saved as soon as they are made.
    fn accounts_section(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.label(RichText::new("The first account is used unless an instance picks another.").color(p.muted));
        let (mut default, mut remove) = (None, None);
        egui::Grid::new("accounts").num_columns(4).striped(true).min_col_width(120.0).show(ui, |ui| {
            for (i, a) in self.accounts.iter().enumerate() {
                ui.label(&a.username);
                ui.label(RichText::new(if i == 0 { "Offline, default" } else { "Offline" }).color(p.muted));
                if ui.add_enabled(i > 0, egui::Button::new("Make default")).clicked() {
                    default = Some(i);
                }
                if ui.button(RichText::new("Remove").color(p.danger)).clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
        if default.is_some() || remove.is_some() {
            if let Some(i) = default {
                self.accounts[..=i].rotate_right(1);
            }
            if let Some(i) = remove {
                self.accounts.remove(i);
            }
            if let Err(e) = data::save_accounts(&self.accounts) {
                self.alert = Some(e.to_string());
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let field = ui.add(egui::TextEdit::singleline(&mut self.new_account).hint_text("Offline username (max 16 chars)"));
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button("Add offline account").clicked() || enter {
                match data::add_offline(&mut self.accounts, &self.new_account) {
                    Ok(()) => self.new_account.clear(),
                    Err(e) => self.alert = Some(e),
                }
            }
        });
        ui.label(RichText::new("Offline accounts only work on servers with online-mode=false. Microsoft login is not supported yet.").color(p.muted).small());
    }

    fn updates_section(&mut self, ui: &mut egui::Ui, p: &Palette, s: &mut Settings) {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(48.0, 48.0), egui::Sense::hover());
            egui::Image::new(&self.logo).paint_at(ui, rect);
            ui.label(RichText::new(format!("GreenLauncher {}", update::CURRENT)).strong().size(16.0));
        });
        ui.checkbox(&mut s.check_updates, "Check for updates when the launcher starts");
        ui.add_space(6.0);
        let idle = !matches!(self.updates.state, UpdateState::Checking | UpdateState::Installing(_));
        if ui.add_enabled(idle, egui::Button::new("Check for updates now")).clicked() {
            self.check_for_updates(true);
        }
        match &self.updates.state {
            UpdateState::Checking => {
                ui.spinner();
            }
            UpdateState::UpToDate => {
                ui.label("You have the latest version.");
            }
            UpdateState::Available(release) => {
                ui.label(format!("Version {} is available.", release.version));
                if ui.button("Show update").clicked() {
                    self.updates.prompt = true;
                }
            }
            UpdateState::Failed(e) => {
                ui.label(RichText::new(e).color(p.danger));
            }
            UpdateState::Idle | UpdateState::Installing(_) => {}
        }
    }

    /// Changes here take effect at once, independent of Save and Cancel.
    fn data_section(&mut self, ui: &mut egui::Ui) {
        ui.add(egui::Label::new(RichText::new(data::launcher_dir().display().to_string()).monospace().small()).wrap());
        let env = location::env_override();
        let can_change = !env && !self.is_busy();
        ui.horizontal(|ui| {
            let mut wanted = None;
            if ui.add_enabled(can_change, egui::Button::new("Change...")).clicked() {
                wanted = rfd::FileDialog::new().pick_folder().map(Some);
            }
            if ui.add_enabled(can_change && location::is_custom(), egui::Button::new("Reset to default")).clicked() {
                wanted = Some(None);
            }
            if let Some(target) = wanted {
                let to = target.clone().unwrap_or_else(location::default_dir);
                match location::validate_target(&data::launcher_dir(), &to, false, self.is_busy()) {
                    Ok(()) => self.location_confirm = Some(LocationConfirm { target }),
                    Err(e) => self.alert = Some(e),
                }
            }
            if ui.button("Open").clicked() {
                if let Err(e) = open_folder(data::launcher_dir()) {
                    self.alert = Some(format!("Could not open folder: {e}"));
                }
            }
        });
        ui.label(if env {
            "Overridden by GREENLAUNCHER_DIR; unset it to change folders."
        } else {
            "Holds instances, Java runtimes, accounts, settings and logs."
        });
    }
}
