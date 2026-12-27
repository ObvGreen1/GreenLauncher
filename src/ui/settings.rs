//! The launcher settings window and the per-instance settings page.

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

fn memory_fields(ui: &mut egui::Ui, min: &mut u32, max: &mut u32) {
    egui::Grid::new("memory").num_columns(2).show(ui, |ui| {
        ui.label("Minimum memory (MB):");
        ui.add(egui::DragValue::new(min).range(128..=65536).speed(32));
        ui.end_row();
        ui.label("Maximum memory (MB):");
        ui.add(egui::DragValue::new(max).range(512..=65536).speed(64));
        ui.end_row();
    });
}

fn window_fields(ui: &mut egui::Ui, window: &mut GameWindow) {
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

fn behaviour_fields(ui: &mut egui::Ui, b: &mut Behaviour) {
    ui.checkbox(&mut b.minimize_on_launch, "Minimize the launcher while the game runs");
    ui.checkbox(&mut b.close_on_quit, "Close the launcher when the game quits");
    ui.checkbox(&mut b.show_console_on_launch, "Show the console when the game launches");
    ui.checkbox(&mut b.show_console_on_crash, "Show the console when the game crashes");
}

fn command_fields(ui: &mut egui::Ui, c: &mut Commands) {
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

fn env_field(ui: &mut egui::Ui, env: &mut String) {
    ui.label("Environment variables, one NAME=value per line:");
    ui.add(egui::TextEdit::multiline(env).desired_rows(3).desired_width(f32::INFINITY));
}

/// A heading with a checkbox; while off, the global value applies.
fn override_section<T: Clone>(ui: &mut egui::Ui, title: &str, value: &mut Option<T>, global: T, body: impl FnOnce(&mut egui::Ui, &mut T)) {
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
        self.ctx.send_viewport_cmd_to(viewport(), egui::ViewportCommand::Focus);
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

fn minecraft_section(ui: &mut egui::Ui, s: &mut Settings) {
    window_fields(ui, &mut s.window);
    ui.add_space(10.0);
    ui.label("Mod loader selected for new instances:");
    ui.horizontal(|ui| {
        for loader in [Loader::None, Loader::Fabric, Loader::Forge] {
            ui.radio_value(&mut s.default_loader, loader, loader.label());
        }
    });
}

fn general_section(ui: &mut egui::Ui, s: &mut Settings) {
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
fn custom_color(ui: &mut egui::Ui, label: &str, value: &mut String, fallback: egui::Color32) {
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

fn appearance_section(ui: &mut egui::Ui, s: &mut Settings) {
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
fn java_section(ui: &mut egui::Ui, s: &mut Settings) {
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

fn proxy_section(ui: &mut egui::Ui, s: &mut Settings) {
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
