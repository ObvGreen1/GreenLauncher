//! Main window, dialogs and console.

use crate::data::{self, Account, Instance, Loader, ProxyType, Settings};
use crate::game::{self, VersionEntry};
use crate::launch::{self, ChildSlot, Event};
use crate::location;
use crate::modrinth::{self, Hit, Kind};
use crate::theme::{self, Palette};
use crate::net;
use crate::widgets::{self, Icon};
use eframe::egui::{self, RichText, Rounding, Sense, Stroke};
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

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Log,
    Version,
    Content(Kind),
    Worlds,
}

struct EditDialog {
    id: String,
    tab: Tab,
    fabric_version: String,
    forge_version: String,
    search: String,
    results: Vec<Hit>,
    results_kind: Kind,
    result: Option<usize>,
    file: Option<PathBuf>,
    status: String,
    busy: bool,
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
    edit: Option<EditDialog>,
    accounts_open: bool,
    new_account: String,
    account_pick: Option<usize>,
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
        theme::apply(&cc.egui_ctx, &settings.theme);
        let (events_tx, events) = channel();
        let (jobs_tx, jobs) = channel();
        Self {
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
            accounts_open: false,
            new_account: String::new(),
            account_pick: None,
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
        }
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
        self.console.text.clear();
        net::configure(&self.settings.proxy);
        theme::apply(ctx, &self.settings.theme);
        self.settings_draft = Some(self.settings.clone());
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
            ui.label(RichText::new(error).color(theme::palette(&self.settings.theme).danger));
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
    }

    fn launch(&mut self, id: &str) {
        let Some(inst) = self.instance(id).cloned() else { return };
        if self.running.contains_key(id) {
            self.alert = Some("Instance is already running.".into());
            return;
        }
        let Some(account) = self.accounts.first().cloned() else {
            self.alert = Some("No account configured. Add an account first.".into());
            self.accounts_open = true;
            return;
        };
        let slot: ChildSlot = Arc::default();
        self.running.insert(inst.id.clone(), slot.clone());
        if self.settings.show_console_on_launch {
            self.show_console(&inst.name);
        }
        let (settings, tx, ctx) = (self.settings.clone(), self.events_tx.clone(), self.ctx.clone());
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
                    self.started.insert(id, true);
                    self.console.status = "Game running".into();
                }
                Event::Exited { id, name, code } => {
                    self.running.remove(&id);
                    self.started.remove(&id);
                    reload(&mut self.instances);
                    self.console.status = if code == 0 { "Idle".into() } else { "Game crashed".into() };
                    let crashed = code != 0;
                    if crashed && self.settings.show_console_on_crash {
                        self.show_console(&format!("{name} (crashed, exit code {code})"));
                    }
                    if self.settings.close_on_quit && self.running.is_empty() {
                        self.ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
                    } else if crashed {
                        self.alert = Some(format!("Minecraft crashed (exit code {code}). Check the console window for details."));
                    }
                }
                Event::Failed { id, name, error } => {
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
            loader: Loader::None,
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

    fn open_edit(&mut self, id: String) {
        self.edit = Some(EditDialog {
            id,
            tab: Tab::Log,
            fabric_version: String::new(),
            forge_version: String::new(),
            search: String::new(),
            results: Vec::new(),
            results_kind: Kind::Mod,
            result: None,
            file: None,
            status: String::new(),
            busy: false,
        });
    }

    /// Actions shared by the sidebar and the context menu.
    fn instance_actions(&mut self, ui: &mut egui::Ui, inst: &Instance) {
        if ui.button("Edit").clicked() {
            self.open_edit(inst.id.clone());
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
        let p = theme::palette(&self.settings.theme);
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
                self.settings_draft = Some(self.settings.clone());
            }
            if widgets::tool_button(ui, p, Icon::Console, "Console").clicked() {
                self.show_console("log");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let account = self.accounts.first().map_or("Add an account", |a| a.username.as_str());
                if widgets::tool_button(ui, p, Icon::Head, account).clicked() {
                    self.accounts_open = true;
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
                ui.label(RichText::new(format!("Total playtime: {}", widgets::short_time(total))).size(12.0));
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let mut text = match self.selected_instance() {
                        Some(i) => {
                            let mut text = format!("Minecraft {} ({})", i.mc_version, i.loader.label());
                            if i.last_played > 0 {
                                let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
                                text += &format!(", last played {}", widgets::ago(i.last_played, now));
                            }
                            text + &format!(", total played for {}", widgets::short_time(i.playtime_seconds))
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
                let (icon, _) = ui.allocate_exact_size(egui::vec2(72.0, 72.0), Sense::hover());
                if selected.is_some() {
                    widgets::block_icon(ui.painter(), icon);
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
        visible.sort_by_key(|i| (i.group.is_empty(), i.group.to_lowercase(), i.group.clone(), widgets::natural_key(&i.name)));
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
        let response = widgets::tile(ui, p, &inst.name, selected, running).on_hover_text(format!(
            "{}\n{} {}\nPlayed {}",
            inst.name,
            inst.mc_version,
            inst.loader.label(),
            widgets::short_time(inst.playtime_seconds)
        ));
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
                let p = theme::palette(&self.settings.theme);
                ui.add(egui::ProgressBar::new(*d.progress.lock().unwrap()).show_percentage().fill(p.accent));
            }
            let p = theme::palette(&self.settings.theme);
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

    /// Background work for the edit dialog; the returned string becomes its status.
    fn edit_task(&mut self, d: &mut EditDialog, message: String, work: impl FnOnce() -> Result<String, String> + Send + 'static) {
        d.busy = true;
        d.status = message;
        self.spawn(move || {
            let result = work();
            Box::new(move |app: &mut App| {
                reload(&mut app.instances);
                if let Some(d) = app.edit.as_mut() {
                    d.busy = false;
                    d.file = None;
                    d.status = result.unwrap_or_else(|e| format!("Failed: {e}"));
                }
            })
        });
    }

    fn edit_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.edit.take() else { return };
        let Some(inst) = self.instance(&d.id).cloned() else { return };
        let p = theme::palette(&self.settings.theme);
        let mut open = true;
        modal("Edit Instance", [720.0, 520.0]).open(&mut open).show(ctx, |ui| {
            ui.label(RichText::new(&inst.name).strong());
            ui.horizontal(|ui| {
                let previous = d.tab;
                for (tab, label) in [
                    (Tab::Log, "Minecraft Log"),
                    (Tab::Version, "Version"),
                    (Tab::Content(Kind::Mod), "Mods"),
                    (Tab::Content(Kind::ResourcePack), "Resource Packs"),
                    (Tab::Content(Kind::Shader), "Shader Packs"),
                    (Tab::Worlds, "Worlds"),
                ] {
                    ui.selectable_value(&mut d.tab, tab, label);
                }
                if previous != d.tab {
                    d.file = None;
                    d.result = None;
                }
            });
            ui.separator();
            match d.tab {
                Tab::Log => {
                    ui.horizontal(|ui| {
                        if ui.button("Open live console").clicked() {
                            self.show_console(&inst.name);
                        }
                        if ui.button("Copy").clicked() {
                            ui.ctx().copy_text(self.console.text.clone());
                        }
                    });
                    log_view(ui, &self.console.text, 360.0, &p);
                }
                Tab::Version => self.version_tab(ui, &mut d, &inst),
                Tab::Content(kind) => self.content_tab(ui, &mut d, &inst, kind),
                Tab::Worlds => {
                    ui.label("Worlds in this instance:");
                    let mut worlds: Vec<String> = std::fs::read_dir(inst.saves_dir())
                        .into_iter()
                        .flatten()
                        .flatten()
                        .filter(|e| e.path().is_dir())
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect();
                    worlds.sort();
                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for w in worlds {
                            ui.label(w);
                        }
                    });
                    if ui.button("Open folder").clicked() {
                        if let Err(e) = open_folder(inst.saves_dir()) {
                            self.alert = Some(format!("Failed: {e}"));
                        }
                    }
                }
            }
            ui.horizontal(|ui| {
                if d.busy {
                    ui.spinner();
                }
                ui.label(&d.status);
            });
        });
        if open || d.busy {
            self.edit = Some(d);
        }
    }

    fn version_tab(&mut self, ui: &mut egui::Ui, d: &mut EditDialog, inst: &Instance) {
        ui.label(format!(
            "Version: {} | Loader: {} | Launched version id: {}",
            inst.mc_version,
            inst.loader.label(),
            inst.version_id
        ));
        let idle = !d.busy && !self.running.contains_key(&inst.id);
        let mut install: Option<(Loader, String)> = None;
        ui.add_enabled_ui(idle, |ui| {
            ui.label("Install/switch loader:");
            ui.horizontal(|ui| {
                if ui.button("Install/switch Fabric").clicked() {
                    install = Some((Loader::Fabric, d.fabric_version.clone()));
                }
                ui.add(egui::TextEdit::singleline(&mut d.fabric_version).hint_text("Loader version (empty = latest)"));
            });
            ui.horizontal(|ui| {
                if ui.button("Install/switch Forge").clicked() {
                    install = Some((Loader::Forge, d.forge_version.clone()));
                }
                ui.add(egui::TextEdit::singleline(&mut d.forge_version).hint_text("Forge version (empty = latest)"));
            });
            if ui.add_enabled(inst.loader != Loader::None, egui::Button::new("Update loader to latest")).clicked() {
                install = Some((inst.loader, String::new()));
            }
            if ui.button("Remove loader (revert to vanilla)").clicked() {
                let mut updated = inst.clone();
                updated.loader = Loader::None;
                updated.version_id = updated.mc_version.clone();
                updated.loader_version.clear();
                self.save_instance(&updated);
                d.status = "Loader removed.".into();
            }
        });
        if let Some((loader, wanted)) = install {
            let (mut inst, settings) = (inst.clone(), self.settings.clone());
            self.edit_task(d, format!("Installing {} (this can take a while)...", loader.label()), move || {
                // The loader is only recorded once the install succeeds.
                inst.version_id = if loader == Loader::Forge {
                    game::install_forge(&inst, &settings, &wanted, &|_| {})?
                } else {
                    game::install_fabric(&inst, &wanted, &|_| {})?
                };
                inst.loader = loader;
                inst.loader_version.clear();
                inst.save().map_err(|e| e.to_string())?;
                Ok(format!("Done. Now: {}", inst.version_id))
            });
        }
    }

    fn content_tab(&mut self, ui: &mut egui::Ui, d: &mut EditDialog, inst: &Instance, kind: Kind) {
        ui.label(format!("Installed ({}):", kind.dir_name()));
        egui::ScrollArea::vertical().id_salt("installed").max_height(120.0).auto_shrink([false, true]).show(ui, |ui| {
            for path in modrinth::installed(inst, kind) {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                if ui.selectable_label(d.file.as_ref() == Some(&path), name).clicked() {
                    d.file = Some(path);
                }
            }
        });
        let ready = !d.busy && d.file.is_some();
        ui.horizontal(|ui| {
            if ui.add_enabled(ready, egui::Button::new("Remove selected")).clicked() {
                if let Some(file) = d.file.take() {
                    d.status = match std::fs::remove_file(file) {
                        Ok(()) => "Removed.".into(),
                        Err(e) => format!("Remove failed: {e}"),
                    };
                }
            }
            if ui.add_enabled(ready, egui::Button::new("Update selected")).clicked() {
                if let Some(file) = d.file.clone() {
                    let inst = inst.clone();
                    self.edit_task(d, "Checking for update...".into(), move || modrinth::update(&inst, kind, &file));
                }
            }
        });
        ui.separator();
        let mut search = false;
        ui.horizontal(|ui| {
            let hint = format!("Search {}s on Modrinth...", kind.project_type());
            let field = ui.add(egui::TextEdit::singleline(&mut d.search).hint_text(hint).desired_width(360.0));
            search = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            search |= ui.button("Search").clicked();
        });
        if search && !d.busy {
            d.busy = true;
            d.status = "Searching...".into();
            let (inst, query) = (inst.clone(), d.search.clone());
            self.spawn(move || {
                let result = modrinth::search(&inst, kind, &query);
                Box::new(move |app: &mut App| {
                    let Some(d) = app.edit.as_mut() else { return };
                    d.busy = false;
                    match result {
                        Ok(hits) => {
                            d.status = format!("Found {} results", hits.len());
                            d.results = hits;
                            d.results_kind = kind;
                            d.result = None;
                        }
                        Err(e) => d.status = format!("Search failed: {e}"),
                    }
                })
            });
        }
        egui::ScrollArea::vertical().id_salt("results").max_height(170.0).auto_shrink([false, false]).show(ui, |ui| {
            if d.results_kind != kind {
                return;
            }
            for (i, hit) in d.results.iter().enumerate() {
                let text = format!("{} by {} ({} downloads)\n{}", hit.title, hit.author, hit.downloads, hit.description);
                if ui.selectable_label(d.result == Some(i), text).clicked() {
                    d.result = Some(i);
                }
            }
        });
        let picked = d.result.filter(|_| d.results_kind == kind).and_then(|i| d.results.get(i));
        let picked = picked.map(|h| (h.project_id.clone(), h.title.clone()));
        if ui.add_enabled(!d.busy && picked.is_some(), egui::Button::new("Add selected")).clicked() {
            if let Some((project, title)) = picked {
                let inst = inst.clone();
                self.edit_task(d, format!("Downloading {title}..."), move || modrinth::install(&inst, kind, &project));
            }
        }
    }

    fn accounts_dialog(&mut self, ctx: &egui::Context) {
        if !self.accounts_open {
            return;
        }
        let mut open = true;
        modal("Accounts", [380.0, 300.0]).open(&mut open).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.label("Offline accounts (Microsoft login coming later):");
            for (i, a) in self.accounts.iter().enumerate() {
                if ui.selectable_label(self.account_pick == Some(i), format!("{}  ({})", a.username, a.kind)).clicked() {
                    self.account_pick = Some(i);
                }
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.new_account).hint_text("Offline username (max 16 chars)"));
                if ui.button("Add offline account").clicked() {
                    match data::add_offline(&mut self.accounts, &self.new_account) {
                        Ok(()) => self.new_account.clear(),
                        Err(e) => self.alert = Some(e),
                    }
                }
            });
            if ui.button("Remove selected").clicked() {
                if let Some(i) = self.account_pick.take().filter(|i| *i < self.accounts.len()) {
                    self.accounts.remove(i);
                    if let Err(e) = data::save_accounts(&self.accounts) {
                        self.alert = Some(e.to_string());
                    }
                }
            }
            ui.label("Note: offline mode only works on servers with online-mode=false.");
        });
        self.accounts_open = open;
    }

    fn settings_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut s) = self.settings_draft.take() else { return };
        let mut open = true;
        let (mut save, mut cancel) = (false, false);
        modal("Settings", [560.0, 500.0]).open(&mut open).show(ctx, |ui| {
            let p = theme::palette(&s.theme);
            ui.heading("Data folder");
            ui.label(RichText::new(data::launcher_dir().display().to_string()).monospace().small());
            let env = location::env_override();
            let custom = location::is_custom();
            let can_change = !env && !self.is_busy();
            ui.horizontal(|ui| {
                if ui.add_enabled(can_change, egui::Button::new("Change...")).clicked() {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        if let Err(e) = location::validate_target(&data::launcher_dir(), &dir, false, self.is_busy()) {
                            self.alert = Some(e);
                        } else {
                            self.location_confirm = Some(LocationConfirm { target: Some(dir) });
                        }
                    }
                }
                if ui.add_enabled(can_change && custom, egui::Button::new("Reset to default")).clicked() {
                    if let Err(e) = location::validate_target(&data::launcher_dir(), &location::default_dir(), false, self.is_busy()) {
                        self.alert = Some(e);
                    } else {
                        self.location_confirm = Some(LocationConfirm { target: None });
                    }
                }
                if ui.button("Open").clicked() {
                    if let Err(e) = open_folder(data::launcher_dir()) {
                        self.alert = Some(format!("Could not open folder: {e}"));
                    }
                }
            });
            if env {
                ui.label(RichText::new("Overridden by GREENLAUNCHER_DIR; unset it to change folders.").color(p.muted).small());
            } else {
                ui.label(RichText::new("Remembered in location.json in the default folder.").color(p.muted).small());
            }
            if self.location_busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Moving data...");
                });
            }
            ui.separator();
            ui.heading("General");
            ui.horizontal(|ui| {
                ui.label("Appearance:");
                ui.radio_value(&mut s.theme, "dark".to_string(), "OLED");
                ui.radio_value(&mut s.theme, "graphite".to_string(), "Graphite");
                ui.radio_value(&mut s.theme, "light".to_string(), "Light");
            });
            ui.label(RichText::new("OLED uses a true-black canvas. Graphite is the dim gray theme.").color(p.muted).small());
            ui.heading("Game launch behavior");
            ui.checkbox(&mut s.start_minimized, "Start the launcher minimized");
            ui.checkbox(&mut s.close_on_quit, "When the game quits, close the launcher");
            ui.checkbox(&mut s.show_console_on_launch, "Show console window when the game is launched");
            ui.checkbox(&mut s.show_console_on_crash, "Show console window when the game crashes");
            ui.heading("Proxy");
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
            ui.heading("Memory & Java");
            egui::Grid::new("java").num_columns(2).show(ui, |ui| {
                ui.label("Memory (MB):");
                ui.add(egui::DragValue::new(&mut s.memory_mb).range(512..=65536).speed(64));
                ui.end_row();
                ui.label("Custom Java arguments:");
                ui.text_edit_singleline(&mut s.custom_java_args);
                ui.end_row();
                ui.label("Default Java path override:");
                ui.text_edit_singleline(&mut s.default_java_path);
                ui.end_row();
            });
            ui.horizontal(|ui| {
                save = ui.button("Save").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if save {
            s.proxy.address = s.proxy.address.trim().into();
            match data::save_settings(&s) {
                Ok(()) => {
                    net::configure(&s.proxy);
                    theme::apply(ctx, &s.theme);
                    self.settings = s;
                }
                Err(e) => self.alert = Some(format!("Failed saving settings: {e}")),
            }
        } else if open && !cancel {
            self.settings_draft = Some(s);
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
            let p = theme::palette(&self.settings.theme);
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

        if let Some(message) = self.alert.clone() {
            modal("GreenLauncher", [360.0, 100.0]).order(egui::Order::Foreground).show(ctx, |ui| {
                egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| ui.label(&message));
                if ui.button("OK").clicked() {
                    self.alert = None;
                }
            });
        }
    }

    fn console_window(&mut self, ctx: &egui::Context) {
        if !self.console.open {
            return;
        }
        let p = theme::palette(&self.settings.theme);
        let builder = egui::ViewportBuilder::default().with_title(self.console.title.clone()).with_inner_size([760.0, 520.0]);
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
            if ctx.input(|i| i.viewport().close_requested()) {
                self.console.open = false;
            }
        });
    }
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
        let dialog = self.create.is_some() || self.edit.is_some() || self.accounts_open || self.settings_draft.is_some()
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
        self.accounts_dialog(ctx);
        self.settings_dialog(ctx);
        self.small_dialogs(ctx);
        self.location_dialog(ctx);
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
