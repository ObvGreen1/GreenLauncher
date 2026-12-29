//! Main window, dialogs and console.

mod main_window;
mod dialogs;
mod session;
pub(crate) use session::*;
mod data_folder;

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
}

fn load_logo(ctx: &egui::Context) -> egui::TextureHandle {
    let icon = crate::app_icon();
    let full = image::RgbaImage::from_raw(icon.width, icon.height, icon.rgba.clone()).unwrap_or_default();
    let small = image::imageops::resize(&full, 48, 48, image::imageops::FilterType::Lanczos3);
    let image = egui::ColorImage::from_rgba_unmultiplied([48, 48], &small);
    ctx.load_texture("logo", image, egui::TextureOptions::LINEAR)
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
