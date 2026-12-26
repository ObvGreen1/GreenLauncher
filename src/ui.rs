//! Main window, dialogs and console.

use crate::data::{self, format_time, Account, Instance, Loader, ProxyType, Settings};
use crate::game::{self, VersionEntry};
use crate::launch::{self, ChildSlot, Event};
use crate::modrinth::{self, Hit, Kind};
use crate::theme::{self, Palette};
use crate::net;
use eframe::egui::{self, Color32, RichText, Rounding, Sense, Stroke};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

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

/// Small solid block used as the only decorative element in the interface.
fn mark(ui: &mut egui::Ui, size: egui::Vec2, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, Rounding::same(2.0), color);
}

/// Section caption followed by a hairline, so the rule carries structure.
fn section_label(ui: &mut egui::Ui, p: &Palette, text: &str) {
    let response = ui.label(RichText::new(text).color(p.muted).strong().size(11.0));
    ui.painter().hline(response.rect.x_range(), response.rect.max.y + 4.0, Stroke::new(1.0_f32,p.border));
    ui.add_space(7.0);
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
            name: "My Instance".into(),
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
        if ui.button("Create desktop shortcut").clicked() {
            self.alert = Some(match launch::create_shortcut(inst) {
                Ok(()) => "Shortcut created on the desktop.".into(),
                Err(e) => format!("Shortcut failed: {e}"),
            });
            ui.close_menu();
        }
        if ui.button("Delete").clicked() {
            self.confirm_delete = Some(inst.id.clone());
            ui.close_menu();
        }
    }

    fn main_window(&mut self, ctx: &egui::Context) {
        let p = theme::palette(&self.settings.theme);
        let bar = egui::Frame::none().fill(p.background).inner_margin(egui::Margin::symmetric(18.0, 12.0));

        egui::TopBottomPanel::top("top").frame(bar).show(ctx, |ui| {
            ui.horizontal(|ui| {
                mark(ui, egui::vec2(9.0, 9.0), p.accent);
                ui.add_space(8.0);
                ui.label(RichText::new("GreenLauncher").color(p.text).strong().size(17.0));
                ui.add_space(20.0);
                let search = ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("Search instances")
                        .desired_width(f32::INFINITY)
                        .frame(false),
                );
                ui.painter().hline(search.rect.x_range(), search.rect.max.y + 3.0, Stroke::new(1.0_f32,p.border));
            });
            let rect = ui.max_rect();
            ui.painter().hline(rect.x_range(), rect.max.y - 0.5, Stroke::new(1.0_f32,p.border));
        });

        egui::TopBottomPanel::bottom("bottom").frame(bar).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let total: u64 = self.instances.iter().map(|i| i.playtime_seconds).sum();
                ui.label(RichText::new(format_time(total)).monospace().size(13.0).strong());
                ui.add_space(6.0);
                ui.label(RichText::new("total playtime").color(p.muted).size(12.0));
                ui.add_space(20.0);
                match self.selected_instance() {
                    Some(i) => {
                        ui.label(RichText::new(&i.name).color(p.text).strong().size(12.0));
                        ui.add_space(6.0);
                        ui.label(RichText::new(format_time(i.playtime_seconds)).monospace().color(p.muted).size(12.0));
                    }
                    None => {
                        ui.label(RichText::new("nothing selected").color(p.muted).size(12.0));
                    }
                };
                if !self.running.is_empty() {
                    ui.add_space(20.0);
                    ui.label(RichText::new(&self.console.status).color(p.muted).size(12.0));
                }
            });
            let rect = ui.max_rect();
            ui.painter().hline(rect.x_range(), rect.min.y + 0.5, Stroke::new(1.0_f32,p.border));
        });

        egui::SidePanel::right("side")
            .exact_width(210.0)
            .resizable(false)
            .frame(egui::Frame::none().fill(p.background).inner_margin(egui::Margin::symmetric(18.0, 14.0)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let account = self.accounts.first().map(|a| a.username.clone()).unwrap_or_else(|| "Add an account".into());
                    if ui.button(RichText::new(account).strong()).clicked() {
                        self.accounts_open = true;
                    }

                    section_label(ui, &p, "Instance");
                    let selected = self.selected_instance();
                    let id = selected.as_ref().map(|i| i.id.clone()).unwrap_or_default();
                    let busy = self.running.contains_key(&id);
                    let label = if !busy {
                        "Launch"
                    } else if self.started.contains_key(&id) {
                        "Running"
                    } else {
                        "Starting…"
                    };
                    let launch = egui::Button::new(RichText::new(label).color(p.ink).strong().size(15.0))
                        .fill(p.accent)
                        .rounding(Rounding::same(8.0))
                        .min_size(egui::vec2(0.0, 42.0));
                    if ui.add_enabled(selected.is_some() && !busy, launch).clicked() {
                        self.launch(&id);
                    }
                    let kill = egui::Button::new(RichText::new("Kill").color(p.danger).strong().size(13.0))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::new(1.0_f32,p.danger))
                        .rounding(Rounding::same(8.0))
                        .min_size(egui::vec2(0.0, 36.0));
                    if ui.add_enabled(self.started.contains_key(&id), kill).clicked() {
                        self.kill(&id);
                    }
                    match &selected {
                        Some(inst) => self.instance_actions(ui, inst),
                        None => {
                            for label in ["Edit", "Change group", "Open folder", "Create desktop shortcut", "Delete"] {
                                ui.add_enabled(false, egui::Button::new(label));
                            }
                        }
                    }

                    section_label(ui, &p, "General");
                    if ui.button("New instance").clicked() {
                        self.open_create();
                    }
                    if ui.button("Accounts").clicked() {
                        self.accounts_open = true;
                    }
                    if ui.button("Settings").clicked() {
                        self.settings_draft = Some(self.settings.clone());
                    }
                    if ui.button("Console").clicked() {
                        self.show_console("log");
                    }
                });
                let rect = ui.max_rect();
                ui.painter().vline(rect.min.x + 0.5, rect.y_range(), Stroke::new(1.0_f32,p.border));
            });

        egui::CentralPanel::default().show(ctx, |ui| self.instance_list(ui, &p));
    }

    fn instance_list(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let query = self.search.trim().to_lowercase();
        let mut visible: Vec<Instance> = self
            .instances
            .iter()
            .filter(|i| [&i.name, &i.mc_version, &i.loader.label().to_string()].iter().any(|s| s.to_lowercase().contains(&query)))
            .cloned()
            .collect();
        // Groups in order, ungrouped last.
        visible.sort_by_key(|i| (i.group.is_empty(), i.group.clone(), i.name.to_lowercase()));
        if self.instances.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(80.0);
                ui.label(RichText::new("No instances yet").strong().size(18.0));
                ui.add_space(6.0);
                ui.label(RichText::new("Create one to download Minecraft and start playing.").color(p.muted).size(13.0));
                ui.add_space(16.0);
                let button = egui::Button::new(RichText::new("New instance").color(p.ink).strong())
                    .fill(p.accent)
                    .rounding(Rounding::same(8.0));
                if ui.add(button).clicked() {
                    self.open_create();
                }
            });
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let mut group = String::new();
            for inst in &visible {
                if inst.group != group {
                    group = inst.group.clone();
                    let name = if group.is_empty() { "Ungrouped" } else { group.as_str() };
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        mark(ui, egui::vec2(10.0, 2.0), p.accent);
                        ui.add_space(8.0);
                        ui.label(RichText::new(name).color(p.muted).strong().size(11.0));
                    });
                    ui.add_space(4.0);
                }
                let selected = self.selected.as_deref() == Some(&inst.id);
                let fill = if selected { p.accent.gamma_multiply(0.10) } else { Color32::TRANSPARENT };
                let frame = egui::Frame::none()
                    .fill(fill)
                    .rounding(Rounding::same(6.0))
                    .inner_margin(egui::Margin::symmetric(14.0, 10.0));
                let response = frame
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(RichText::new(&inst.name).color(p.text).strong().size(14.0)).selectable(false));
                        ui.horizontal(|ui| {
                            ui.add(egui::Label::new(RichText::new(&inst.mc_version).color(p.muted).size(12.0)).selectable(false));
                            ui.add_space(10.0);
                            ui.add(egui::Label::new(RichText::new(inst.loader.label()).color(p.muted).size(12.0)).selectable(false));
                            ui.add_space(10.0);
                            ui.add(egui::Label::new(RichText::new(format_time(inst.playtime_seconds)).monospace().color(p.muted).size(11.0)).selectable(false));
                            if self.running.contains_key(&inst.id) {
                                let badge = if self.started.contains_key(&inst.id) { "Running" } else { "Starting" };
                                ui.add_space(10.0);
                                mark(ui, egui::vec2(6.0, 6.0), p.accent);
                                ui.add_space(5.0);
                                ui.label(RichText::new(badge).color(p.accent).small().strong());
                            }
                        });
                    })
                    .response
                    .interact(Sense::click());
                if selected {
                    let rail = egui::Rect::from_min_size(response.rect.min, egui::vec2(3.0, response.rect.height()));
                    ui.painter().rect_filled(rail, Rounding::same(2.0), p.accent);
                }
                ui.painter().hline(response.rect.x_range(), response.rect.max.y + 0.5, Stroke::new(1.0_f32,p.border));
                if response.clicked() || response.secondary_clicked() {
                    self.selected = Some(inst.id.clone());
                }
                if response.double_clicked() {
                    self.launch(&inst.id);
                }
                response.context_menu(|ui| {
                    let busy = self.running.contains_key(&inst.id);
                    if !busy && ui.button("Launch").clicked() {
                        self.launch(&inst.id);
                        ui.close_menu();
                    }
                    if busy && ui.button("Kill").clicked() {
                        self.kill(&inst.id);
                        ui.close_menu();
                    }
                    ui.separator();
                    self.instance_actions(ui, inst);
                });
            }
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
                    ui.text_edit_singleline(&mut d.name);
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
                        let _ = inst.delete();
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
        modal("Settings", [520.0, 420.0]).open(&mut open).show(ctx, |ui| {
            let p = theme::palette(&s.theme);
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
        if self.first_frame {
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

        // Enter launches and Delete removes, unless a text field or dialog has the focus.
        let dialog = self.create.is_some() || self.edit.is_some() || self.accounts_open || self.settings_draft.is_some()
            || self.group_draft.is_some() || self.confirm_delete.is_some() || self.alert.is_some();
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
