//! The instance window: a sidebar of pages for one instance.

mod content;
mod sources;
mod pages;
mod version;

use super::browser::Browser;
use super::{log_view, open_folder, App};
use crate::data::{self, Instance, Loader};
use crate::folders;
use crate::game::{self, VersionEntry};
use crate::icons::Source;
use crate::modrinth::{self, Kind, Local, Target, Version};
use crate::theme::Palette;
use crate::widgets::{self, Icon};
use eframe::egui::{self, RichText, Sense};
use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Keeps a folder listing across frames and refreshes it at most once per second.
#[derive(Default)]
struct DirList<T> {
    at: Option<Instant>,
    items: Vec<T>,
}

impl<T> DirList<T> {
    fn cached(&mut self, ttl: Duration, load: impl FnOnce() -> Vec<T>) -> &[T] {
        if self.at.is_some_and(|t| t.elapsed() < ttl) {
            return &self.items;
        }
        self.items = load();
        self.at = Some(Instant::now());
        &self.items
    }

    fn clear(&mut self) {
        self.items.clear();
        self.at = None;
    }
}

const DIR_TTL: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Log,
    Version,
    Content(Kind),
    Notes,
    Worlds,
    Screenshots,
    Settings,
    OtherLogs,
}

const PAGES: [(Page, Icon, &str); 10] = [
    (Page::Log, Icon::Console, "Minecraft log"),
    (Page::Version, Icon::Version, "Version"),
    (Page::Content(Kind::Mod), Icon::Mods, "Mods"),
    (Page::Content(Kind::ResourcePack), Icon::Packs, "Resource packs"),
    (Page::Content(Kind::Shader), Icon::Shaders, "Shader packs"),
    (Page::Notes, Icon::Notes, "Notes"),
    (Page::Worlds, Icon::Worlds, "Worlds"),
    (Page::Screenshots, Icon::Screenshots, "Screenshots"),
    (Page::Settings, Icon::Settings, "Settings"),
    (Page::OtherLogs, Icon::Logs, "Other logs"),
];

#[derive(Clone, Copy, PartialEq)]
enum Column {
    Name,
    Version,
    Modified,
}

/// Picking another version of one installed file.
struct ChangeVersion {
    item: Local,
    list: Option<Result<Vec<Version>, String>>,
}

struct ImportQuestion {
    mods: PathBuf,
    config: PathBuf,
    replace: bool,
}

pub struct Editor {
    pub id: String,
    page: Page,
    pub status: String,
    pub busy: bool,
    pub items: Vec<Local>,
    items_kind: Option<Kind>,
    /// Bumped on each rescan so late results from an earlier one are dropped.
    scan: u64,
    selected: HashSet<PathBuf>,
    filter: String,
    sort: (Column, bool),
    pub browser: Option<Browser>,
    change: Option<ChangeVersion>,
    /// Files or folders waiting for a delete confirmation.
    delete: Vec<PathBuf>,
    /// Mods being imported that have a config folder beside them.
    import_question: Option<ImportQuestion>,
    components: Option<Vec<(String, String)>>,
    fabric_version: String,
    forge_version: String,
    /// Open while choosing a new Minecraft version: (filter, snapshots, versions).
    versions: Option<(String, bool, Option<Result<Vec<VersionEntry>, String>>)>,
    log_file: Option<PathBuf>,
    log_text: Option<String>,
    worlds: DirList<(PathBuf, u64)>,
    other_logs: DirList<PathBuf>,
    screenshots: DirList<PathBuf>,
}

impl Editor {
    pub fn new(id: String) -> Self {
        Self {
            id,
            page: Page::Content(Kind::Mod),
            status: String::new(),
            busy: false,
            items: Vec::new(),
            items_kind: None,
            scan: 0,
            selected: HashSet::new(),
            filter: String::new(),
            sort: (Column::Name, true),
            browser: None,
            change: None,
            delete: Vec::new(),
            import_question: None,
            components: None,
            fabric_version: String::new(),
            forge_version: String::new(),
            versions: None,
            log_file: None,
            log_text: None,
            worlds: DirList::default(),
            other_logs: DirList::default(),
            screenshots: DirList::default(),
        }
    }

    /// Makes the content list reload the next time it is shown.
    pub fn invalidate(&mut self) {
        self.items_kind = None;
        self.components = None;
        self.selected.clear();
        self.worlds.clear();
        self.other_logs.clear();
        self.screenshots.clear();
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl App {
    pub(super) fn edit_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.edit.take() else { return };
        let Some(inst) = self.instance(&d.id).cloned() else { return };
        let builder = egui::ViewportBuilder::default()
            .with_title(format!("{} - GreenLauncher", inst.name))
            .with_icon(crate::app_icon())
            .with_inner_size([1080.0, 680.0])
            .with_min_inner_size([860.0, 520.0]);
        let mut close = false;
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("editor"), builder, |ctx, _| {
            close |= self.editor_ui(ctx, &mut d, &inst);
            if ctx.input(|i| i.viewport().close_requested()) {
                // Closing in the middle of a download would leave the work unreported.
                if d.busy {
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                } else {
                    close = true;
                }
            }
        });
        if !close {
            self.edit = Some(d);
        }
    }

    /// Returns true when the window should close.
    fn editor_ui(&mut self, ctx: &egui::Context, d: &mut Editor, inst: &Instance) -> bool {
        let p = crate::theme::palette();
        if let Some(mut browser) = d.browser.take() {
            if self.browser_ui(ctx, d, inst, &mut browser) {
                d.browser = Some(browser);
            }
            return false;
        }
        let mut close = false;
        let frame = egui::Frame::none().fill(p.background).inner_margin(egui::Margin::same(10.0));
        egui::TopBottomPanel::bottom("editor-bar").frame(frame).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = ui.add_enabled(!d.busy, egui::Button::new("Close")).clicked();
                    let running = self.running.contains_key(&inst.id);
                    if running {
                        if ui.button(RichText::new("Kill").color(p.danger)).clicked() {
                            self.kill(&inst.id);
                        }
                    } else {
                        let launch = egui::Button::new(RichText::new("▶  Launch").color(p.ink).strong()).fill(p.accent);
                        if ui.add_enabled(!d.busy, launch).clicked() {
                            if self.accounts.is_empty() {
                                self.alert = Some("Add an account first, under Settings > Accounts.".into());
                            } else {
                                self.launch(&inst.id);
                            }
                        }
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if d.busy {
                            ui.spinner();
                        }
                        ui.add(egui::Label::new(RichText::new(&d.status).color(p.muted)).truncate());
                    });
                });
            });
        });
        egui::SidePanel::left("editor-nav").exact_width(170.0).resizable(false).frame(frame).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (page, icon, label) in PAGES {
                if widgets::nav_item(ui, &p, icon, label, d.page == page).clicked() && d.page != page {
                    d.page = page;
                    d.invalidate();
                    d.filter.clear();
                    d.log_file = None;
                    d.log_text = None;
                }
            }
        });
        if let Page::Content(kind) = d.page {
            if d.items_kind != Some(kind) {
                self.scan_content(d, inst, kind);
            }
            egui::SidePanel::right("editor-actions").exact_width(170.0).resizable(false).frame(frame).show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.content_actions(ui, d, inst, kind));
            });
        }
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let title = PAGES.iter().find(|x| x.0 == d.page).map_or("", |x| x.2);
            match d.page {
                Page::Content(kind) => {
                    ui.label(RichText::new(format!("{title} ({} installed)", d.items.len())).strong().size(16.0));
                    self.content_table(ui, d, &p, kind);
                }
                _ => {
                    ui.label(RichText::new(title).strong().size(16.0));
                    ui.separator();
                    match d.page {
                        Page::Log => self.log_page(ui, d, inst, &p),
                        Page::Version => self.version_page(ui, d, inst, &p),
                        Page::Notes => self.notes_page(ui, inst),
                        Page::Worlds => self.worlds_page(ui, d, inst, &p),
                        Page::Screenshots => self.screenshots_page(ui, d, inst, &p),
                        Page::Settings => self.instance_settings_page(ui, inst),
                        Page::OtherLogs => self.other_logs_page(ui, d, inst, &p),
                        Page::Content(_) => {}
                    }
                }
            }
        });
        self.editor_popups(ctx, d, inst);
        self.alert_dialog(ctx);
        close
    }

    /// Runs file work for the instance; the returned string becomes the status.
    pub(super) fn editor_task(&mut self, d: &mut Editor, message: impl Into<String>, work: impl FnOnce() -> Result<String, String> + Send + 'static) {
        d.busy = true;
        d.status = message.into();
        self.spawn(move || {
            let result = work();
            Box::new(move |app: &mut App| {
                super::reload(&mut app.instances);
                if let Some(d) = app.edit.as_mut() {
                    d.busy = false;
                    d.invalidate();
                    d.status = result.unwrap_or_else(|e| {
                        app.alert = Some(e);
                        String::new()
                    });
                }
            })
        });
    }
}
