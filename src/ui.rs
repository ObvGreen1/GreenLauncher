//! Main window, dialogs and console.

use crate::data::{self, Account, Instance, Loader, Settings, SortBy};
use crate::icons::Icons;
mod browser;
mod editor;
mod looks;
mod settings;
mod updates;

use crate::game::{self, VersionEntry};
use crate::launch::{self, ChildSlot, Event};
use crate::location;
use crate::theme::{self, Palette};
use crate::net;
use crate::widgets::{self, Icon};
use eframe::egui::{self, RichText, Rounding, Sense, Stroke};
use editor::Editor;
use settings::Section;
use updates::{UpdateState, Updates};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const TYPES: [(&str, &str); 5] = [
    ("Releases", "release"),
    ("Snapshots", "snapshot"),
    ("Betas", "old_beta"),
    ("Alphas", "old_alpha"),
    ("Experimentals", "experiment"),
];

/// Result of background work, applied on the UI thread.
type Job = Box<dyn FnOnce(&mut App) + Send>;

struct CreateDialog {
    name: String,
    /// True once the user has typed a custom name, so version picks stop overwriting it.
    name_edited: bool,
    group: String,
    search: String,
    types: [bool; 5],
    versions: Vec<VersionEntry>,
    picked: Option<String>,
    loader: Loader,
    status: String,
    busy: bool,
    progress: Arc<Mutex<f32>>,
}

/// Confirmation shown before changing the data folder.
struct LocationConfirm {
    /// `None` means the default folder.
    target: Option<PathBuf>,
}

#[derive(Default)]
struct Console {
    open: bool,
    title: String,
    text: String,
    status: String,
}

pub struct App {
    ctx: egui::Context,
    settings: Settings,
    accounts: Vec<Account>,
    instances: Vec<Instance>,
    selected: Option<String>,
    search: String,
    /// Names of the groups folded away in the grid.
    collapsed: HashSet<String>,
    /// Instance id -> process slot. Present while starting or running.
    running: HashMap<String, ChildSlot>,
    started: HashMap<String, bool>,
    events_tx: Sender<Event>,
    events: Receiver<Event>,
    jobs_tx: Sender<Job>,
    jobs: Receiver<Job>,
    console: Console,
    create: Option<CreateDialog>,
    edit: Option<Editor>,
    icons: Icons,
    /// The settings each running instance was launched with.
    sessions: HashMap<String, Settings>,
    settings_section: Section,
    updates: Updates,
    logo: egui::TextureHandle,
    /// Instance whose icon is being chosen.
    icon_picker: Option<String>,
    rename_draft: Option<(String, String)>,
    new_account: String,
    settings_draft: Option<Settings>,
    group_draft: Option<(String, String)>,
    confirm_delete: Option<String>,
    location_confirm: Option<LocationConfirm>,
    location_busy: bool,
    location_error: Option<String>,
    alert: Option<String>,
    first_frame: bool,
    auto_launch: Option<String>,
    last_reload: std::time::Instant,
}

fn reload(list: &mut Vec<Instance>) {
    *list = data::load_instances();
}

fn open_folder(path: PathBuf) -> Result<(), String> {
    std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
    let program = if cfg!(windows) { "explorer" } else { "xdg-open" };
    std::process::Command::new(program).arg(path).spawn().map(|_| ()).map_err(|e| e.to_string())
}

fn modal(title: &str, size: [f32; 2]) -> egui::Window<'_> {
    egui::Window::new(title)
        .collapsible(false)
        .default_size(size)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos([500.0, 320.0])
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, auto_launch: Option<String>) -> Self {
        let settings = data::load_settings();
        theme::load_fonts(&cc.egui_ctx);
        theme::apply(&cc.egui_ctx, &settings);
        cc.egui_ctx.set_zoom_factor(settings.zoom());
        let (events_tx, events) = channel();
        let (jobs_tx, jobs) = channel();
        let mut app = Self {
            ctx: cc.egui_ctx.clone(),
            settings,
            accounts: data::load_accounts(),
            instances: data::load_instances(),
            selected: None,
            search: String::new(),
            collapsed: HashSet::new(),
            running: HashMap::new(),
            started: HashMap::new(),
            events_tx,
            events,
            jobs_tx,
            jobs,
            console: Console { status: "Idle".into(), ..Default::default() },
            create: None,
            edit: None,
            icons: Icons::new(),
            sessions: HashMap::new(),
            settings_section: Section::General,
            updates: Updates::default(),
            logo: load_logo(&cc.egui_ctx),
            icon_picker: None,
            rename_draft: None,
            new_account: String::new(),
            settings_draft: None,
            group_draft: None,
            confirm_delete: None,
            location_confirm: None,
            location_busy: false,
            location_error: location::location_error(),
            alert: None,
            first_frame: true,
            auto_launch,
            last_reload: std::time::Instant::now(),
        };
        if cfg!(windows) && app.settings.check_updates {
            app.check_for_updates(false);
        }
        app
    }

    /// Runs `work` on a thread; the closure it returns is applied to the app.
    fn spawn(&self, work: impl FnOnce() -> Job + Send + 'static) {
        let (tx, ctx) = (self.jobs_tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
    }

    /// True while a game, download, install or data-folder move is in progress.
    fn is_busy(&self) -> bool {
        !self.running.is_empty()
            || self.create.as_ref().is_some_and(|d| d.busy)
            || self.edit.as_ref().is_some_and(|d| d.busy)
            || self.location_busy
    }

    /// Re-reads everything from the current data folder after a location change.
    fn reload_all(&mut self, ctx: &egui::Context) {
        self.settings = data::load_settings();
        self.accounts = data::load_accounts();
        reload(&mut self.instances);
        self.selected = None;
        self.edit = None;
        self.console.text.clear();
        net::configure(&self.settings.proxy);
        net::clear_cache();
        theme::apply(ctx, &self.settings);
        ctx.set_zoom_factor(self.settings.zoom());
        if self.settings_draft.is_some() {
            self.settings_draft = Some(self.settings.clone());
        }
    }

    fn location_ready(&mut self, ctx: &egui::Context) {
        self.location_error = None;
        data::ensure_dirs();
        data::migrate_instance_folders();
        self.reload_all(ctx);
    }

    /// Starts a validated data-folder change on a worker thread.
    fn begin_location_change(&mut self, target: Option<PathBuf>, move_existing: bool) {
        let from = data::launcher_dir();
        let to = target.clone().unwrap_or_else(location::default_dir);
        if let Err(e) = location::validate_target(&from, &to, move_existing, self.is_busy()) {
            self.alert = Some(e);
            return;
        }
        self.location_confirm = None;
        self.location_busy = true;
        let ctx = self.ctx.clone();
        self.spawn(move || {
            let result = location::change_location(target, move_existing, false);
            Box::new(move |app: &mut App| {
                app.location_busy = false;
                match result {
                    Ok(leftovers) => {
                        app.reload_all(&ctx);
                        let mut msg = format!("Data folder is now {}.", data::launcher_dir().display());
                        if !leftovers.is_empty() {
                            msg.push_str(&format!(
                                " Could not remove old {}; your new data is safe and the old items were left behind.",
                                leftovers.join(", ")
                            ));
                        }
                        app.alert = Some(msg);
                    }
                    Err(e) => app.alert = Some(format!("Could not change data folder: {e}")),
                }
            })
        });
    }

    /// Blocking screen shown when the saved custom folder cannot be used.
    fn recovery_dialog(&mut self, ctx: &egui::Context) {
        let Some(error) = self.location_error.clone() else { return };
        let (mut retry, mut choose, mut use_default) = (false, false, false);
        modal("Data folder unavailable", [520.0, 240.0]).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.label(RichText::new(error).color(theme::palette().danger));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                retry = ui.button("Retry").clicked();
                choose = ui.button("Choose another folder...").clicked();
                use_default = ui.button("Use default folder").clicked();
            });
        });
        if retry {
            match location::recheck() {
                Ok(()) => self.location_ready(ctx),
                Err(e) => self.location_error = Some(e),
            }
        } else if choose {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                match location::recover_to(&dir) {
                    Ok(()) => self.location_ready(ctx),
                    Err(e) => self.location_error = Some(format!("{e}\n\nTry another folder or use the default.")),
                }
            }
        } else if use_default {
            match location::use_default() {
                Ok(()) => self.location_ready(ctx),
                Err(e) => self.location_error = Some(e),
            }
        }
    }

    fn instance(&self, id: &str) -> Option<&Instance> {
        self.instances.iter().find(|i| i.id == id)
    }

    fn selected_instance(&self) -> Option<Instance> {
        self.selected.as_deref().and_then(|id| self.instance(id)).cloned()
    }

    fn save_instance(&mut self, inst: &Instance) {
        if let Err(e) = inst.save() {
            self.alert = Some(format!("Save failed: {e}"));
        }
        reload(&mut self.instances);
    }

    fn show_console(&mut self, title: &str) {
        self.console.open = true;
        self.console.title = format!("GreenLauncher Console - {title}");
        self.focus_window("console");
    }

    fn launch(&mut self, id: &str) {
        let Some(inst) = self.instance(id).cloned() else { return };
        if matches!(self.updates.state, UpdateState::Installing(_)) {
            self.alert = Some("Wait for the update to finish.".into());
            return;
        }
        if self.running.contains_key(id) {
            self.alert = Some("Instance is already running.".into());
            return;
        }
        let wanted = self.accounts.iter().find(|a| a.username == inst.overrides.account);
        let Some(account) = wanted.or_else(|| self.accounts.first()).cloned() else {
            self.alert = Some("No account configured. Add an account first.".into());
            self.open_settings(Section::Accounts);
            return;
        };
        let slot: ChildSlot = Arc::default();
        self.running.insert(inst.id.clone(), slot.clone());
        let settings = self.settings.for_instance(&inst.overrides);
        if settings.show_console_on_launch {
            self.show_console(&inst.name);
        }
        self.sessions.insert(inst.id.clone(), settings.clone());
        let (tx, ctx) = (self.events_tx.clone(), self.ctx.clone());
        std::thread::spawn(move || launch::run(inst, account, settings, slot, tx, move || ctx.request_repaint()));
    }

    fn kill(&mut self, id: &str) {
        if let Some(slot) = self.running.get(id) {
            if let Some(child) = slot.lock().unwrap().as_mut() {
                let _ = child.kill();
            }
        }
    }

    fn handle_events(&mut self) {
        while let Ok(job) = self.jobs.try_recv() {
            job(self);
        }
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Log(line) => {
                    let text = &mut self.console.text;
                    text.push_str(&line);
                    text.push('\n');
                    // Keep the console responsive; the full log is written to disk.
                    if text.len() > 300_000 {
                        let mut cut = text.len() - 200_000;
                        while !text.is_char_boundary(cut) {
                            cut += 1;
                        }
                        text.drain(..cut);
                    }
                }
                Event::Status(s) => self.console.status = s,
                Event::Started(id) => {
                    if self.sessions.get(&id).is_some_and(|s| s.minimize_on_launch) {
                        self.ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Minimized(true));
                    }
                    self.started.insert(id, true);
                    self.console.status = "Game running".into();
                }
                Event::Exited { id, name, code } => {
                    self.running.remove(&id);
                    self.started.remove(&id);
                    reload(&mut self.instances);
                    self.console.status = if code == 0 { "Idle".into() } else { "Game crashed".into() };
                    let crashed = code != 0;
                    let session = self.sessions.remove(&id).unwrap_or_else(|| self.settings.clone());
                    if session.minimize_on_launch && self.running.is_empty() {
                        self.ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Minimized(false));
                    }
                    if crashed && session.show_console_on_crash {
                        self.show_console(&format!("{name} (crashed, exit code {code})"));
                    }
                    if session.close_on_quit && self.running.is_empty() {
                        self.ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
                    } else if crashed {
                        self.alert = Some(format!("Minecraft crashed (exit code {code}). Check the console window for details."));
                    }
                }
                Event::Failed { id, name, error } => {
                    self.sessions.remove(&id);
                    self.running.remove(&id);
                    self.started.remove(&id);
                    self.console.status = "Launch failed".into();
                    self.show_console(&format!("{name} (launch failed)"));
                    self.alert = Some(format!("Launch failed: {error}"));
                }
            }
        }
    }

    fn open_create(&mut self) {
        self.create = Some(CreateDialog {
            name: String::new(),
            name_edited: false,
            group: String::new(),
            search: String::new(),
            types: [true, false, false, false, false],
            versions: Vec::new(),
            picked: None,
            loader: self.settings.default_loader,
            status: "Loading version manifest...".into(),
            busy: false,
            progress: Arc::default(),
        });
        self.spawn(|| {
            let result = game::manifest();
            Box::new(move |app: &mut App| {
                let Some(d) = app.create.as_mut() else { return };
                match result {
                    Ok(v) => {
                        d.status = format!("Version manifest loaded ({} versions)", v.len());
                        d.versions = v;
                    }
                    Err(e) => d.status = format!("Failed to load manifest: {e}"),
                }
            })
        });
    }

    /// Brings an already open window to the front.
    fn focus_window(&self, name: &str) {
        let id = egui::ViewportId::from_hash_of(name);
        self.ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Minimized(false));
        self.ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Focus);
    }

    fn open_edit(&mut self, id: String) {
        match &mut self.edit {
            Some(d) if d.id == id => {}
            // Leave a window that is in the middle of a download alone.
            Some(d) if d.busy => d.status = "Finish this before editing another instance.".into(),
            _ => self.edit = Some(Editor::new(id)),
        }
        self.focus_window("editor");
    }
    /// Actions shared by the sidebar and the context menu.
    fn instance_actions(&mut self, ui: &mut egui::Ui, inst: &Instance) {
        if ui.button("Edit").clicked() {
            self.open_edit(inst.id.clone());
            ui.close_menu();
        }
        if ui.button("Rename").clicked() {
            self.rename_draft = Some((inst.id.clone(), inst.name.clone()));
            ui.close_menu();
        }
        if ui.button("Change icon").clicked() {
            self.icon_picker = Some(inst.id.clone());
            ui.close_menu();
        }
        if ui.button("Change group").clicked() {
            self.group_draft = Some((inst.id.clone(), inst.group.clone()));
            ui.close_menu();
        }
        if ui.button("Open folder").clicked() {
            if let Err(e) = open_folder(inst.minecraft_dir()) {
                self.alert = Some(format!("Could not open folder: {e}"));
            }
            ui.close_menu();
        }
        if ui.button("Delete").clicked() {
            self.confirm_delete = Some(inst.id.clone());
            ui.close_menu();
        }
        if ui.button("Create shortcut").clicked() {
            self.alert = Some(match launch::create_shortcut(inst) {
                Ok(()) => "Shortcut created on the desktop.".into(),
                Err(e) => format!("Shortcut failed: {e}"),
            });
            ui.close_menu();
        }
    }

    fn main_window(&mut self, ctx: &egui::Context) {
        let p = theme::palette();
        let bar = |x: f32, y: f32| egui::Frame::none().fill(p.background).inner_margin(egui::Margin::symmetric(x, y));
        egui::TopBottomPanel::top("toolbar").frame(bar(10.0, 7.0)).show(ctx, |ui| self.toolbar(ui, &p));
        egui::TopBottomPanel::bottom("status").frame(bar(12.0, 6.0)).show(ctx, |ui| self.status_bar(ui, &p));
        egui::SidePanel::right("side")
            .exact_width(196.0)
            .resizable(false)
            .frame(bar(14.0, 14.0))
            .show(ctx, |ui| self.side_panel(ui, &p));
        egui::CentralPanel::default().show(ctx, |ui| self.instance_grid(ui, &p));
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let (logo, _) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), Sense::hover());
            egui::Image::new(&self.logo).paint_at(ui, logo);
            ui.add_space(6.0);
            if widgets::tool_button(ui, p, Icon::Add, "Add instance").clicked() {
                self.open_create();
            }
            let folders = widgets::tool_button(ui, p, Icon::Folder, "Folders");
            let popup = ui.make_persistent_id("folders");
            if folders.clicked() {
                ui.memory_mut(|m| m.toggle_popup(popup));
            }
            egui::popup_below_widget(ui, popup, &folders, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                ui.set_min_width(170.0);
                for (label, path) in [
                    ("Instances", data::instances_dir()),
                    ("Java runtimes", data::runtimes_dir()),
                    ("Launcher data", data::launcher_dir()),
                ] {
                    if ui.button(label).clicked() {
                        if let Err(e) = open_folder(path) {
                            self.alert = Some(format!("Could not open folder: {e}"));
                        }
                    }
                }
            });
            if widgets::tool_button(ui, p, Icon::Settings, "Settings").clicked() {
                self.open_settings(Section::General);
            }
            if widgets::tool_button(ui, p, Icon::Console, "Console").clicked() {
                self.show_console("log");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let account = self.accounts.first().map_or("Add an account", |a| a.username.as_str());
                if widgets::tool_button(ui, p, Icon::Head, account).clicked() {
                    self.open_settings(Section::Accounts);
                }
                ui.add_space(8.0);
                let width = (ui.available_width() - 16.0).clamp(0.0, 220.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("Search instances")
                        .margin(egui::Margin::symmetric(8.0, 6.0))
                        .desired_width(width),
                );
            });
        });
    }

    /// Selected instance on the left, total playtime on the right.
    fn status_bar(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let total: u64 = self.instances.iter().map(|i| i.playtime_seconds).sum();
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.settings.show_playtime {
                    ui.label(RichText::new(format!("Total playtime: {}", widgets::short_time(total))).size(12.0));
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let mut text = match self.selected_instance() {
                        Some(i) => {
                            let mut text = format!("Minecraft {} ({})", i.mc_version, i.loader.label());
                            if i.last_played > 0 {
                                let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
                                text += &format!(", last played {}", widgets::ago(i.last_played, now));
                            }
                            if self.settings.show_playtime {
                                text += &format!(", total played for {}", widgets::short_time(i.playtime_seconds));
                            }
                            text
                        }
                        None => "No instance selected".into(),
                    };
                    if !self.running.is_empty() {
                        text = format!("{}. {text}", self.console.status);
                    }
                    ui.add(egui::Label::new(RichText::new(text).color(p.muted).size(12.0)).truncate());
                });
            });
        });
    }

    /// Large icon and actions for the selected instance.
    fn side_panel(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let selected = self.selected_instance();
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                let (icon, response) = ui.allocate_exact_size(egui::vec2(72.0, 72.0), Sense::click());
                if let Some(inst) = &selected {
                    let face = self.face_of(ui.ctx(), inst);
                    face.paint(ui.painter(), icon);
                    if response.on_hover_text("Change icon").clicked() {
                        self.icon_picker = Some(inst.id.clone());
                    }
                } else {
                    ui.painter().rect_stroke(icon, Rounding::same(6.0), Stroke::new(1.0_f32, p.border));
                }
                ui.add_space(4.0);
                match &selected {
                    Some(i) => ui.label(RichText::new(&i.name).strong().size(14.0)),
                    None => ui.label(RichText::new("Select an instance").color(p.muted).size(13.0)),
                };
            });
            ui.add_space(6.0);
            ui.separator();
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.spacing_mut().button_padding = egui::vec2(12.0, 6.0);
                // Disabled buttons vanish on true black, so only usable actions are shown.
                let Some(inst) = &selected else { return };
                if !self.running.contains_key(&inst.id) {
                    let launch = egui::Button::new(RichText::new("▶  Launch").color(p.ink).strong().size(14.0))
                        .fill(p.accent)
                        .min_size(egui::vec2(0.0, 36.0));
                    if ui.add(launch).clicked() {
                        self.launch(&inst.id);
                    }
                } else if self.started.contains_key(&inst.id) {
                    ui.label(RichText::new("Running").color(p.accent).strong());
                    if ui.button(RichText::new("Kill").color(p.danger)).clicked() {
                        self.kill(&inst.id);
                    }
                } else {
                    ui.label(RichText::new("Starting…").color(p.accent).strong());
                }
                ui.separator();
                self.instance_actions(ui, inst);
            });
        });
    }

    fn instance_grid(&mut self, ui: &mut egui::Ui, p: &Palette) {
        if self.instances.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(80.0);
                ui.label(RichText::new("No instances yet").strong().size(18.0));
                ui.add_space(6.0);
                ui.label(RichText::new("Create one to download Minecraft and start playing.").color(p.muted).size(13.0));
                ui.add_space(16.0);
                let button = egui::Button::new(RichText::new("Add instance").color(p.ink).strong())
                    .fill(p.accent)
                    .rounding(Rounding::same(8.0));
                if ui.add(button).clicked() {
                    self.open_create();
                }
            });
            return;
        }
        let query = self.search.trim().to_lowercase();
        let mut visible: Vec<Instance> = self
            .instances
            .iter()
            .filter(|i| [&i.name, &i.mc_version, &i.loader.label().to_string()].iter().any(|s| s.to_lowercase().contains(&query)))
            .cloned()
            .collect();
        if visible.is_empty() {
            ui.label(RichText::new("No instances match your search.").color(p.muted));
            return;
        }
        // Groups in order, ungrouped last.
        let sort = self.settings.sort_by;
        visible.sort_by_key(|i| {
            // Most recent and most played come first, so those numbers are reversed.
            let rank = match sort {
                SortBy::Name => 0,
                SortBy::LastPlayed => u64::MAX - i.last_played,
                SortBy::Playtime => u64::MAX - i.playtime_seconds,
            };
            (i.group.is_empty(), i.group.to_lowercase(), i.group.clone(), rank, widgets::natural_key(&i.name))
        });
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for members in visible.chunk_by(|a, b| a.group == b.group) {
                let group = &members[0].group;
                let name = if group.is_empty() { "Ungrouped" } else { group.as_str() };
                // A search always shows its matches, even inside folded groups.
                let open = !query.is_empty() || !self.collapsed.contains(group);
                if widgets::group_header(ui, p, name, open).clicked() && !self.collapsed.remove(group) {
                    self.collapsed.insert(group.clone());
                }
                if !open {
                    continue;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                    for inst in members {
                        self.instance_tile(ui, p, inst);
                    }
                });
                ui.add_space(8.0);
            }
        });
    }

    fn instance_tile(&mut self, ui: &mut egui::Ui, p: &Palette, inst: &Instance) {
        let selected = self.selected.as_deref() == Some(&inst.id);
        let running = self.running.contains_key(&inst.id);
        let mut about = format!("{}\n{} {}", inst.name, inst.mc_version, inst.loader.label());
        if self.settings.show_playtime {
            about += &format!("\nPlayed {}", widgets::short_time(inst.playtime_seconds));
        }
        let face = self.face_of(ui.ctx(), inst);
        let side = looks::icon_side(self.settings.tile_size);
        let response = widgets::tile(ui, p, &inst.name, &face, side, selected, running).on_hover_text(about);
        if response.clicked() || response.secondary_clicked() {
            self.selected = Some(inst.id.clone());
        }
        if response.double_clicked() {
            self.launch(&inst.id);
        }
        response.context_menu(|ui| {
            if !running && ui.button("Launch").clicked() {
                self.launch(&inst.id);
                ui.close_menu();
            }
            if running && ui.button("Kill").clicked() {
                self.kill(&inst.id);
                ui.close_menu();
            }
            ui.separator();
            self.instance_actions(ui, inst);
        });
    }

    fn create_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.create.take() else { return };
        let mut open = true;
        let mut start = false;
        modal("Download Instance", [520.0, 500.0]).open(&mut open).show(ctx, |ui| {
            ui.add_enabled_ui(!d.busy, |ui| {
                egui::Grid::new("create").num_columns(2).show(ui, |ui| {
                    ui.label("Name:");
                    if ui.text_edit_singleline(&mut d.name).changed() {
                        d.name_edited = true;
                    }
                    ui.end_row();
                    ui.label("Group/category:");
                    ui.text_edit_singleline(&mut d.group);
                    ui.end_row();
                });
                ui.label("Filter versions (multi-select allowed):");
                ui.horizontal_wrapped(|ui| {
                    for (on, (label, _)) in d.types.iter_mut().zip(TYPES) {
                        ui.checkbox(on, label);
                    }
                });
                ui.add(egui::TextEdit::singleline(&mut d.search).hint_text("Search versions...").desired_width(f32::INFINITY));
                let query = d.search.to_lowercase();
                let filtered: Vec<&VersionEntry> = d
                    .versions
                    .iter()
                    .filter(|v| TYPES.iter().zip(d.types).any(|((_, kind), on)| on && *kind == v.kind))
                    .filter(|v| v.id.to_lowercase().contains(&query))
                    .collect();
                let mut picked = d.picked.clone();
                egui::ScrollArea::vertical().max_height(250.0).auto_shrink([false, false]).show_rows(ui, 24.0, filtered.len(), |ui, rows| {
                    for v in &filtered[rows] {
                        let kind = TYPES.iter().find(|t| t.1 == v.kind).map_or(v.kind.as_str(), |t| t.0);
                        if ui.selectable_label(picked.as_deref() == Some(&v.id), format!("{}  [{kind}]", v.id)).clicked() {
                            picked = Some(v.id.clone());
                            if !d.name_edited {
                                d.name = v.id.clone();
                            }
                        }
                    }
                });
                d.picked = picked;
                ui.horizontal(|ui| {
                    ui.label("Mod loader:");
                    for loader in [Loader::None, Loader::Fabric, Loader::Forge] {
                        ui.radio_value(&mut d.loader, loader, loader.label());
                    }
                });
                if ui.button("Download & Create").clicked() {
                    start = true;
                }
            });
            if d.busy {
                let p = theme::palette();
                ui.add(egui::ProgressBar::new(*d.progress.lock().unwrap()).show_percentage().fill(p.accent));
            }
            let p = theme::palette();
            ui.label(RichText::new(&d.status).color(p.muted).small());
        });

        if start {
            if let Some(version) = d.picked.clone() {
                let mut inst = Instance::new();
                inst.name = if d.name.trim().is_empty() { version.clone() } else { d.name.trim().into() };
                inst.group = d.group.trim().into();
                inst.mc_version = version.clone();
                inst.version_id = version;
                inst.loader = d.loader;
                match inst.allocate_dir() {
                    Ok(()) => {
                        d.busy = true;
                        d.status = "Downloading...".into();
                        let (settings, progress, ctx) = (self.settings.clone(), d.progress.clone(), ctx.clone());
                        self.spawn(move || {
                            let report = move |p: f32| {
                                *progress.lock().unwrap() = p;
                                ctx.request_repaint();
                            };
                            let result = (|| -> Result<(), String> {
                                match inst.loader {
                                    Loader::None => game::ensure_vanilla(&inst, &report)?,
                                    Loader::Fabric => inst.version_id = game::install_fabric(&inst, "", &report)?,
                                    Loader::Forge => inst.version_id = game::install_forge(&inst, &settings, "", &report)?,
                                }
                                inst.save().map_err(|e| e.to_string())
                            })();
                            if result.is_err() {
                                // instance.json was never saved; delete() would refuse.
                                // Remove only the folder just allocated for this attempt.
                                let _ = inst.remove_allocated_dir();
                            }
                            Box::new(move |app: &mut App| {
                                reload(&mut app.instances);
                                match result {
                                    Ok(()) => {
                                        app.selected = Some(inst.id);
                                        app.create = None;
                                    }
                                    Err(e) => {
                                        if let Some(d) = app.create.as_mut() {
                                            d.busy = false;
                                            d.status = format!("Failed: {e}");
                                        }
                                    }
                                }
                            })
                        });
                    }
                    Err(e) => d.status = format!("Failed to create instance folder: {e}"),
                }
            } else {
                d.status = "Pick a version first.".into();
            }
        }
        // Stays open while a download is running.
        if open || d.busy {
            self.create = Some(d);
        }
    }

    fn location_dialog(&mut self, ctx: &egui::Context) {
        if self.location_busy {
            return;
        }
        let Some(confirm) = self.location_confirm.take() else { return };
        let to = confirm.target.clone().unwrap_or_else(location::default_dir);
        let conflicts = location::has_conflicts(&to);
        let (mut move_data, mut just_switch, mut cancel) = (false, false, false);
        modal("Change data folder", [480.0, 190.0]).order(egui::Order::Foreground).show(ctx, |ui| {
            let p = theme::palette();
            ui.label("New data folder:");
            ui.label(RichText::new(to.display().to_string()).monospace().small());
            ui.add_space(4.0);
            if conflicts {
                ui.label("This folder already contains launcher data. Switch to use it as-is, or pick another folder to move into.");
            } else {
                ui.label("Move existing instances, runtimes, accounts, settings and logs there?");
            }
            ui.horizontal(|ui| {
                move_data = ui.add_enabled(!conflicts, egui::Button::new("Move existing data")).clicked();
                just_switch = ui.button("Just switch").clicked();
                cancel = ui.button("Cancel").clicked();
            });
            ui.label(RichText::new("Unrelated files in the new folder are never deleted.").small().color(p.muted));
        });
        if move_data {
            self.begin_location_change(confirm.target, true);
        } else if just_switch {
            self.begin_location_change(confirm.target, false);
        } else if !cancel {
            self.location_confirm = Some(confirm);
        }
    }

    fn small_dialogs(&mut self, ctx: &egui::Context) {
        if let Some((id, mut group)) = self.group_draft.take() {
            let (mut ok, mut cancel) = (false, false);
            modal("Change group", [320.0, 100.0]).show(ctx, |ui| {
                ui.label("Group (empty = none):");
                ui.text_edit_singleline(&mut group);
                ui.horizontal(|ui| {
                    ok = ui.button("OK").clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
            if ok {
                if let Some(mut inst) = self.instance(&id).cloned() {
                    inst.group = group.trim().into();
                    self.save_instance(&inst);
                }
            } else if !cancel {
                self.group_draft = Some((id, group));
            }
        }

        if let Some(id) = self.confirm_delete.take() {
            let Some(inst) = self.instance(&id).cloned() else { return };
            let (mut ok, mut cancel) = (false, false);
            modal("Delete instance", [360.0, 100.0]).order(egui::Order::Foreground).show(ctx, |ui| {
                ui.label(format!("Delete '{}' and all its files? This cannot be undone.", inst.name));
                ui.horizontal(|ui| {
                    ok = ui.button("Delete").clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
            if ok {
                if self.running.contains_key(&id) {
                    self.alert = Some("Kill the game before deleting this instance.".into());
                } else {
                    if let Err(e) = inst.delete() {
                        self.alert = Some(format!("Delete failed: {e}"));
                    }
                    self.selected = None;
                    reload(&mut self.instances);
                }
            } else if !cancel {
                self.confirm_delete = Some(id);
            }
        }

    }

    /// An error or notice that must be acknowledged: it covers the window it is drawn in,
    /// and every open window draws it.
    fn alert_dialog(&mut self, ctx: &egui::Context) {
        let Some(message) = self.alert.clone() else { return };
        let p = theme::palette();
        // Nothing behind the box may keep the keyboard.
        ctx.memory_mut(|m| {
            if let Some(focused) = m.focused() {
                m.surrender_focus(focused);
            }
        });
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("alert-blocker")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            ui.allocate_response(screen.size(), Sense::click_and_drag());
            ui.painter().rect_filled(screen, 0.0, egui::Color32::from_black_alpha(170));
        });
        let mut ok = ctx.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Escape));
        egui::Window::new("GreenLauncher")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width((screen.width() - 80.0).min(440.0));
                egui::ScrollArea::vertical().max_height((screen.height() - 200.0).max(80.0)).show(ui, |ui| {
                    ui.add(egui::Label::new(&message).wrap());
                });
                ui.add_space(8.0);
                ui.vertical_centered(|ui| {
                    let button = egui::Button::new(RichText::new("I understand").color(p.ink).strong()).fill(p.accent);
                    ok |= ui.add(button).clicked();
                });
            });
        if ok {
            self.alert = None;
        }
    }

    fn console_window(&mut self, ctx: &egui::Context) {
        if !self.console.open {
            return;
        }
        let p = theme::palette();
        let builder = egui::ViewportBuilder::default().with_icon(crate::app_icon()).with_title(self.console.title.clone()).with_inner_size([760.0, 520.0]);
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("console"), builder, |ctx, _| {
            egui::TopBottomPanel::top("console-bar").show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Copy").clicked() {
                        ui.ctx().copy_text(self.console.text.clone());
                        self.console.status = "Copied to clipboard".into();
                    }
                    if ui.button("Save...").clicked() {
                        if let Some(path) = rfd::FileDialog::new().set_file_name("greenlauncher.log").save_file() {
                            self.console.status = match std::fs::write(&path, &self.console.text) {
                                Ok(()) => format!("Saved to {}", path.display()),
                                Err(e) => format!("Save failed: {e}"),
                            };
                        }
                    }
                    if ui.button("Upload (mclo.gs)").clicked() {
                        self.console.status = "Uploading...".into();
                        let text = self.console.text.clone();
                        self.spawn(move || {
                            let result = net::post_form("https://api.mclo.gs/1/log", &[("content", &text)]).and_then(|body| {
                                let json: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
                                json["url"].as_str().map(str::to_string).ok_or(body.clone())
                            });
                            Box::new(move |app: &mut App| match result {
                                Ok(url) => {
                                    app.ctx.copy_text(url.clone());
                                    app.console.status = format!("Uploaded: {url} (copied)");
                                }
                                Err(e) => app.console.status = format!("Upload failed: {e}"),
                            })
                        });
                    }
                    if ui.button("Clear").clicked() {
                        self.console.text.clear();
                    }
                    ui.label(&self.console.status);
                });
            });
            egui::CentralPanel::default().show(ctx, |ui| {
                let height = ui.available_height();
                log_view(ui, &self.console.text, height, &p);
            });
            self.alert_dialog(ctx);
            if ctx.input(|i| i.viewport().close_requested()) {
                self.console.open = false;
            }
        });
    }
}

fn load_logo(ctx: &egui::Context) -> egui::TextureHandle {
    let icon = crate::app_icon();
    let full = image::RgbaImage::from_raw(icon.width, icon.height, icon.rgba.clone()).unwrap_or_default();
    let small = image::imageops::resize(&full, 48, 48, image::imageops::FilterType::Lanczos3);
    let image = egui::ColorImage::from_rgba_unmultiplied([48, 48], &small);
    ctx.load_texture("logo", image, egui::TextureOptions::LINEAR)
}

/// Only lays out the visible lines, so long logs stay fast.
fn log_view(ui: &mut egui::Ui, text: &str, height: f32, p: &Palette) {
    let lines: Vec<&str> = text.lines().collect();
    let row = ui.text_style_height(&egui::TextStyle::Monospace);
    egui::ScrollArea::both().max_height(height).auto_shrink([false, false]).stick_to_bottom(true).show_rows(
        ui,
        row,
        lines.len(),
        |ui, range| {
            for line in &lines[range] {
                let color = if line.contains("ERROR") || line.contains("Exception") || line.contains("Caused by") {
                    p.danger
                } else if line.contains("WARN") {
                    p.warn
                } else {
                    p.text
                };
                ui.add(egui::Label::new(RichText::new(*line).monospace().color(color)).extend());
            }
        },
    );
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.first_frame && self.location_error.is_none() {
            self.first_frame = false;
            if let Some(id) = self.auto_launch.take() {
                if self.instance(&id).is_some() && !self.accounts.is_empty() {
                    self.selected = Some(id.clone());
                    self.launch(&id);
                } else {
                    self.alert = Some("Shortcut target instance or account not found.".into());
                }
            }
            if self.settings.start_minimized {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }
        self.handle_events();

        if self.location_error.is_some() {
            self.recovery_dialog(ctx);
            self.alert_dialog(ctx);
            return;
        }
        if self.location_busy {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            modal("Data folder", [400.0, 110.0]).order(egui::Order::Foreground).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Moving launcher data...");
                });
            });
            ctx.request_repaint();
            return;
        }

        // Enter launches and Delete removes, unless a text field or dialog has the focus.
        let dialog = self.create.is_some() || self.edit.is_some() || self.settings_draft.is_some() || self.updates.prompt || self.icon_picker.is_some() || self.rename_draft.is_some()
            || self.group_draft.is_some() || self.confirm_delete.is_some() || self.location_confirm.is_some()
            || self.alert.is_some();
        if !dialog && !ctx.wants_keyboard_input() {
            if let Some(id) = self.selected.clone() {
                if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                    self.launch(&id);
                }
                if ctx.input(|i| i.key_pressed(egui::Key::Delete)) {
                    self.confirm_delete = Some(id);
                }
            }
        }

        self.main_window(ctx);
        self.create_dialog(ctx);
        self.edit_dialog(ctx);
        self.settings_window(ctx);
        self.small_dialogs(ctx);
        self.look_dialogs(ctx);
        // While the settings window is open these are drawn inside it.
        if self.settings_draft.is_none() {
            self.location_dialog(ctx);
            self.update_prompt(ctx);
        }
        self.alert_dialog(ctx);
        self.console_window(ctx);
        // Picks up playtime saved by running games.
        if !self.running.is_empty() {
            if self.last_reload.elapsed().as_secs() >= 5 {
                self.last_reload = std::time::Instant::now();
                reload(&mut self.instances);
            }
            ctx.request_repaint_after(std::time::Duration::from_secs(5));
        }
    }
}
