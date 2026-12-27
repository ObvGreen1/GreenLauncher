//! The instance window: a sidebar of pages for one instance.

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

/// The end of a log file; `.gz` files are unpacked.
fn read_log(path: &Path) -> String {
    const LIMIT: u64 = 400_000;
    let read = || -> std::io::Result<Vec<u8>> {
        let mut file = std::fs::File::open(path)?;
        let mut out = Vec::new();
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gz")) {
            flate2::read::GzDecoder::new(file).take(16 * LIMIT).read_to_end(&mut out)?;
            out.drain(..out.len().saturating_sub(LIMIT as usize));
        } else {
            let len = file.metadata()?.len();
            file.seek(SeekFrom::Start(len.saturating_sub(LIMIT)))?;
            file.take(LIMIT).read_to_end(&mut out)?;
        }
        Ok(out)
    };
    match read() {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) => format!("Could not read {}: {e}", path.display()),
    }
}

/// The parts an instance is made of, read from its installed version files.
fn components(inst: &Instance) -> Vec<(String, String)> {
    let chain = game::load_version(inst, &inst.version_id).and_then(|v| game::chain(inst, &v)).unwrap_or_default();
    let libraries: Vec<&str> =
        chain.iter().flat_map(|v| v["libraries"].as_array().into_iter().flatten()).filter_map(|l| l["name"].as_str()).collect();
    let find = |prefix: &str| libraries.iter().find_map(|l| l.strip_prefix(prefix)).map(|v| v.split(':').next().unwrap_or(v).to_string());
    let mut out = Vec::new();
    if let Some(v) = find("org.lwjgl:lwjgl:") {
        out.push(("LWJGL 3".into(), v));
    } else if let Some(v) = find("org.lwjgl.lwjgl:lwjgl:") {
        out.push(("LWJGL 2".into(), v));
    }
    out.push(("Minecraft".into(), inst.mc_version.clone()));
    if let Some(v) = find("net.fabricmc:intermediary:") {
        out.push(("Intermediary mappings".into(), v));
    }
    match inst.loader {
        Loader::None => {}
        Loader::Fabric => out.push(("Fabric Loader".into(), find("net.fabricmc:fabric-loader:").unwrap_or_else(|| inst.version_id.clone()))),
        Loader::Forge => {
            let v = find("net.minecraftforge:forge:").or_else(|| find("net.minecraftforge:fmlloader:"));
            let v = v.map(|v| v.rsplit('-').next().unwrap_or_default().to_string());
            out.push(("Forge".into(), v.unwrap_or_else(|| inst.version_id.clone())));
        }
    }
    out
}

/// Stores new version fields without overwriting anything edited while the install ran.
fn save_versions(installed: &Instance) -> Result<(), String> {
    let mut current = data::load_instances().into_iter().find(|i| i.id == installed.id).ok_or("The instance no longer exists")?;
    current.mc_version = installed.mc_version.clone();
    current.version_id = installed.version_id.clone();
    current.loader = installed.loader;
    current.loader_version.clear();
    current.save().map_err(|e| e.to_string())
}

/// A full-width action in the right-hand column.
fn action(ui: &mut egui::Ui, enabled: bool, label: &str) -> bool {
    ui.add_enabled(enabled, egui::Button::new(label)).clicked()
}

fn cell(ui: &egui::Ui, rect: egui::Rect, text: &str, color: egui::Color32) {
    ui.painter().with_clip_rect(rect).text(
        egui::pos2(rect.min.x + 6.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(13.0),
        color,
    );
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

    /// Lists the folder, then asks Modrinth what the files are.
    fn scan_content(&mut self, d: &mut Editor, inst: &Instance, kind: Kind) {
        d.items_kind = Some(kind);
        d.scan += 1;
        d.items.clear();
        let (scan, id, dir) = (d.scan, d.id.clone(), kind.dir(inst));
        let (tx, ctx) = (self.jobs_tx.clone(), self.ctx.clone());
        self.spawn(move || {
            let mut items = modrinth::scan(&dir);
            // Show the local listing right away; details follow when the network answers.
            let local = items.clone();
            let first_id = id.clone();
            let _ = tx.send(Box::new(move |app: &mut App| {
                if let Some(d) = app.edit.as_mut().filter(|d| d.id == first_id && d.scan == scan) {
                    d.items = local;
                }
            }));
            ctx.request_repaint();
            let found = modrinth::identify(&mut items);
            Box::new(move |app: &mut App| {
                let Some(d) = app.edit.as_mut().filter(|d| d.id == id && d.scan == scan) else { return };
                match found {
                    Ok(()) => d.items = items,
                    Err(e) => d.status = format!("Could not get details from Modrinth: {e}"),
                }
            })
        });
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

    fn content_table(&mut self, ui: &mut egui::Ui, d: &mut Editor, p: &Palette, kind: Kind) {
        let height = ui.available_height() - 40.0;
        let width = ui.available_width();
        let fixed = [52.0, 46.0, 0.0, 150.0, 110.0, 86.0];
        let name_width = (width - fixed.iter().sum::<f32>() - 14.0).max(120.0);
        let widths = [fixed[0], fixed[1], name_width, fixed[3], fixed[4], fixed[5]];
        let column = |row: egui::Rect, i: usize| {
            let x = row.min.x + widths[..i].iter().sum::<f32>();
            egui::Rect::from_min_size(egui::pos2(x, row.min.y), egui::vec2(widths[i], row.height()))
        };

        let (header, _) = ui.allocate_exact_size(egui::vec2(width, 26.0), Sense::hover());
        for (i, (label, sort)) in [
            ("Enable", None),
            ("Image", None),
            ("Name", Some(Column::Name)),
            ("Version", Some(Column::Version)),
            ("Modified", Some(Column::Modified)),
            ("Provider", None),
        ]
        .into_iter()
        .enumerate()
        {
            let rect = column(header, i);
            let mut label = label.to_string();
            if let Some(sort) = sort {
                if ui.interact(rect, ui.id().with(("sort", i)), Sense::click()).clicked() {
                    d.sort = (sort, if d.sort.0 == sort { !d.sort.1 } else { true });
                }
                if d.sort.0 == sort {
                    label.push_str(if d.sort.1 { "  ⏶" } else { "  ⏷" });
                }
            }
            cell(ui, rect, &label, p.muted);
        }
        ui.painter().hline(header.x_range(), header.max.y, egui::Stroke::new(1.0_f32, p.border));

        let query = d.filter.to_lowercase();
        let mut shown: Vec<usize> = (0..d.items.len())
            .filter(|&i| d.items[i].title.to_lowercase().contains(&query) || d.items[i].file_name().to_lowercase().contains(&query))
            .collect();
        let (sort, ascending) = d.sort;
        shown.sort_by_key(|&i| {
            let item = &d.items[i];
            match sort {
                Column::Name => (item.title.to_lowercase(), 0),
                Column::Version => (widgets::natural_key(&item.version), 0),
                Column::Modified => (String::new(), item.modified_ms),
            }
        });
        if !ascending {
            shown.reverse();
        }

        ui.allocate_ui(egui::vec2(width, height - 26.0), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if shown.is_empty() {
                ui.add_space(16.0);
                let text = if d.items.is_empty() {
                    format!("Nothing here yet. Use “Download {}” or “Add file”.", kind.title().to_lowercase())
                } else {
                    "No matches.".into()
                };
                ui.label(RichText::new(text).color(p.muted));
                ui.allocate_space(ui.available_size());
                return;
            }
            egui::ScrollArea::vertical().id_salt("content").auto_shrink([false, false]).show_rows(ui, 36.0, shown.len(), |ui, rows| {
                for &i in &shown[rows] {
                    let item = d.items[i].clone();
                    let (row, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 36.0), Sense::click());
                    let selected = d.selected.contains(&item.path);
                    if selected {
                        ui.painter().rect_filled(row, 4.0, p.accent.gamma_multiply(0.28));
                    } else if response.hovered() {
                        ui.painter().rect_filled(row, 4.0, p.hover);
                    }
                    if response.clicked() {
                        if !ui.input(|i| i.modifiers.command) {
                            d.selected.clear();
                        }
                        if !d.selected.remove(&item.path) {
                            d.selected.insert(item.path.clone());
                        }
                    }
                    let mut enabled = item.enabled;
                    let check = egui::Rect::from_center_size(column(row, 0).center(), egui::vec2(22.0, 22.0));
                    if ui.add_enabled_ui(!d.busy, |ui| ui.put(check, egui::Checkbox::without_text(&mut enabled))).inner.changed() {
                        match modrinth::set_enabled(&item.path, enabled) {
                            Ok(path) => {
                                if d.selected.remove(&item.path) {
                                    d.selected.insert(path.clone());
                                }
                                d.items[i].path = path;
                                d.items[i].enabled = enabled;
                            }
                            Err(e) => self.alert = Some(e),
                        }
                    }
                    let icon = egui::Rect::from_center_size(column(row, 1).center(), egui::vec2(30.0, 30.0));
                    let source = if !item.icon_url.is_empty() {
                        Some(Source::Url(item.icon_url.clone()))
                    } else if !item.inner_icon.is_empty() {
                        Some(Source::Zipped(item.path.clone(), item.inner_icon.clone()))
                    } else {
                        None
                    };
                    self.draw_icon_or_letter(ui, icon, source, &item.title, p);
                    let color = if item.enabled { p.text } else { p.muted };
                    cell(ui, column(row, 2), &item.title, color);
                    cell(ui, column(row, 3), &item.version, color);
                    let age = if item.modified_ms == 0 { String::new() } else { widgets::ago(item.modified_ms, now_ms()) };
                    cell(ui, column(row, 4), &age, p.muted);
                    cell(ui, column(row, 5), item.provider(), p.muted);
                    response.on_hover_text(item.file_name());
                }
            });
        });
        ui.add_space(4.0);
        ui.add(egui::TextEdit::singleline(&mut d.filter).hint_text("Search installed").margin(egui::Margin::symmetric(8.0, 6.0)).desired_width(f32::INFINITY));
    }

    /// An icon, or the first letter of the name while there is none.
    pub(super) fn draw_icon_or_letter(&mut self, ui: &egui::Ui, rect: egui::Rect, source: Option<Source>, name: &str, p: &Palette) {
        let texture = source.and_then(|s| self.icons.get(ui.ctx(), s, 96));
        match texture {
            Some(texture) => egui::Image::new(&texture).rounding(5.0).paint_at(ui, rect),
            None => {
                ui.painter().rect_filled(rect, 5.0, p.hover);
                let letter: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, letter, egui::FontId::proportional(rect.height() * 0.5), p.muted);
            }
        }
    }

    fn content_actions(&mut self, ui: &mut egui::Ui, d: &mut Editor, inst: &Instance, kind: Kind) {
        let idle = !d.busy;
        let chosen: Vec<Local> = d.items.iter().filter(|i| d.selected.contains(&i.path)).cloned().collect();
        let any = idle && !chosen.is_empty();
        let single = if chosen.len() == 1 { chosen.first().filter(|i| !i.project_id.is_empty()) } else { None };
        ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let download = egui::Button::new(RichText::new(format!("Download {}", kind.title().to_lowercase())).strong());
            if ui.add_enabled(idle, download).clicked() {
                d.browser = Some(Browser::new(kind, inst));
            }
            let updatable: Vec<Local> = if chosen.is_empty() { d.items.clone() } else { chosen.clone() };
            if action(ui, idle && updatable.iter().any(|i| !i.project_id.is_empty()), "Check for updates") {
                let target = Target::new(inst, kind);
                self.editor_task(d, "Checking for updates...", move || {
                    let (mut updated, mut failed) = (0, 0);
                    for item in &updatable {
                        match modrinth::update(&target, item) {
                            Ok(true) => updated += 1,
                            Ok(false) => {}
                            Err(_) => failed += 1,
                        }
                    }
                    let failures = if failed > 0 { format!(", {failed} could not be checked") } else { String::new() };
                    Ok(format!("Updated {updated} file(s){failures}."))
                });
            }
            if action(ui, idle && single.is_some(), "Change version") {
                if let Some(item) = single {
                    let (target, project) = (Target::new(inst, kind), item.project_id.clone());
                    d.change = Some(ChangeVersion { item: item.clone(), list: None });
                    self.spawn(move || {
                        let result = modrinth::versions(&target, &project);
                        Box::new(move |app: &mut App| {
                            if let Some(c) = app.edit.as_mut().and_then(|d| d.change.as_mut()).filter(|c| c.item.project_id == project) {
                                c.list = Some(result);
                            }
                        })
                    });
                }
            }
            if action(ui, idle, "Add file") {
                let files = rfd::FileDialog::new().add_filter("Jar or zip", &["jar", "zip"]).pick_files().unwrap_or_default();
                let dir = kind.dir(inst);
                if !files.is_empty() {
                    self.editor_task(d, "Copying...", move || {
                        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                        let (mut added, mut skipped) = (0, 0);
                        for file in files {
                            let Some(name) = file.file_name() else { continue };
                            let target = dir.join(name);
                            if target.exists() {
                                skipped += 1;
                                continue;
                            }
                            std::fs::copy(&file, target).map_err(|e| e.to_string())?;
                            added += 1;
                        }
                        Ok(format!("Added {added} file(s), skipped {skipped} already present."))
                    });
                }
            }
            self.folder_controls(ui, d, inst, kind.dir_name());
            ui.separator();
            if action(ui, any, "Remove") {
                d.delete = chosen.iter().map(|i| i.path.clone()).collect();
            }
            for (label, enabled) in [("Enable", true), ("Disable", false)] {
                if action(ui, any && chosen.iter().any(|i| i.enabled != enabled), label) {
                    let failed = chosen.iter().filter(|i| modrinth::set_enabled(&i.path, enabled).is_err()).count();
                    d.invalidate();
                    d.status = if failed > 0 { format!("{failed} file(s) could not be changed.") } else { String::new() };
                }
            }
            ui.separator();
            if action(ui, single.is_some(), "View homepage") {
                if let Some(item) = single {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(format!("https://modrinth.com/{}/{}", kind.project_type(), item.slug)));
                }
            }
            if action(ui, !d.items.is_empty(), "Export list") {
                if let Some(path) = rfd::FileDialog::new().set_file_name(format!("{}.txt", kind.dir_name())).save_file() {
                    let list: String = d.items.iter().map(|i| format!("{}\t{}\t{}\n", i.title, i.version, i.file_name())).collect();
                    d.status = match std::fs::write(&path, list) {
                        Ok(()) => format!("Saved to {}", path.display()),
                        Err(e) => format!("Save failed: {e}"),
                    };
                }
            }
            ui.separator();
            if action(ui, true, "View folder") {
                self.open_or_report(d, kind.dir(inst));
            }
            if kind == Kind::Mod && action(ui, true, "View configs") {
                self.open_or_report(d, inst.minecraft_dir().join("config"));
            }
            if action(ui, idle, "Reload") {
                d.invalidate();
            }
        });
    }

    /// Choosing another location for one of the instance's folders, and importing into it.
    fn folder_controls(&mut self, ui: &mut egui::Ui, d: &mut Editor, inst: &Instance, name: &'static str) {
        let p = crate::theme::palette();
        // Links must not change under a running game.
        let idle = !d.busy && !self.running.contains_key(&inst.id);
        let custom = inst.content_dir(name);
        if let Some(dir) = &custom {
            // Only the folder's own name fits here; the whole path is in the tooltip.
            let short = dir.file_name().map_or_else(|| dir.display().to_string(), |n| n.to_string_lossy().into_owned());
            let (text, color) = if dir.is_dir() { (format!("Using: {short}"), p.muted) } else { (format!("Missing: {short}"), p.danger) };
            ui.add(egui::Label::new(RichText::new(text).small().color(color)).truncate()).on_hover_text(dir.display().to_string());
        }
        let choose = ui.add_enabled(idle, egui::Button::new("Choose folder..."));
        if choose.on_hover_text("Use a folder somewhere else. The current files are kept and come back with the default.").clicked() {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                let mut updated = inst.clone();
                self.editor_task(d, "Switching folder...", move || {
                    folders::choose(&mut updated, name, &dir).map_err(|e| e.to_string())?;
                    Ok(format!("Now using {}.", dir.display()))
                });
            }
        }
        if custom.is_some() && ui.add_enabled(idle, egui::Button::new("Use default folder")).clicked() {
            let mut updated = inst.clone();
            self.editor_task(d, "Restoring the default folder...", move || {
                folders::reset(&mut updated, name).map_err(|e| e.to_string())?;
                Ok("Using the instance's own folder again.".into())
            });
        }
        let missing = custom.as_ref().is_some_and(|dir| !dir.is_dir());
        let import = ui.add_enabled(idle && !missing, egui::Button::new("Import folder..."));
        if import.on_hover_text("Copy everything inside a folder into this one").clicked() {
            if let Some(picked) = rfd::FileDialog::new().pick_folder() {
                // Picking a whole instance folder means the matching folder inside it.
                let from = folders::source_folder(&picked, name);
                match folders::config_beside(&from).filter(|_| name == "mods") {
                    Some(config) => d.import_question = Some(ImportQuestion { mods: from, config, replace: false }),
                    None => self.import_folder(d, inst, name, from, None),
                }
            }
        }
    }

    /// Copies a folder in; `config` also brings mod settings, replacing existing ones if true.
    fn import_folder(&mut self, d: &mut Editor, inst: &Instance, name: &str, from: PathBuf, config: Option<(PathBuf, bool)>) {
        let (to, own_config) = (inst.folder(name), inst.minecraft_dir().join("config"));
        self.editor_task(d, "Importing...", move || {
            let (added, skipped) = folders::import(&from, &to).map_err(|e| e.to_string())?;
            let mut done = format!("Imported {added} item(s), skipped {skipped} already present.");
            if let Some((config, replace)) = config {
                let files = folders::import_config(&config, &own_config, replace).map_err(|e| format!("Mods imported, but not the config: {e}"))?;
                done += &format!(" Copied {files} config file(s).");
            }
            Ok(done)
        });
    }

    fn import_question(&mut self, ctx: &egui::Context, d: &mut Editor, inst: &Instance) {
        let Some(mut q) = d.import_question.take() else { return };
        let mut open = true;
        let mut answer = None;
        super::modal("Import config too?", [420.0, 150.0]).default_pos([540.0, 320.0]).open(&mut open).resizable(false).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label("These mods have a config folder with their settings. Do you want it as well?");
            ui.checkbox(&mut q.replace, "Replace settings I already have (a backup is kept)");
            ui.horizontal(|ui| {
                if ui.button("Mods and config").clicked() {
                    answer = Some(true);
                }
                if ui.button("Mods only").clicked() {
                    answer = Some(false);
                }
            });
        });
        match answer {
            Some(with_config) => self.import_folder(d, inst, "mods", q.mods, with_config.then_some((q.config, q.replace))),
            None if open => d.import_question = Some(q),
            None => {}
        }
    }

    fn open_or_report(&mut self, d: &mut Editor, path: PathBuf) {
        if let Err(e) = open_folder(path) {
            self.alert = Some(format!("Could not open folder: {e}"));
            d.status.clear();
        }
    }

    fn editor_popups(&mut self, ctx: &egui::Context, d: &mut Editor, inst: &Instance) {
        self.import_question(ctx, d, inst);
        if !d.delete.is_empty() {
            let (mut ok, mut cancel) = (false, false);
            super::modal("Confirm delete", [380.0, 120.0]).default_pos([540.0, 320.0]).show(ctx, |ui| {
                match d.delete.as_slice() {
                    [one] => ui.label(format!("Delete “{}”? This cannot be undone.", one.file_name().unwrap_or_default().to_string_lossy())),
                    many => ui.label(format!("Delete {} files? This cannot be undone.", many.len())),
                };
                ui.horizontal(|ui| {
                    ok = ui.button("Delete").clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
            if ok {
                let roots: Vec<PathBuf> =
                    std::iter::once(inst.minecraft_dir()).chain(folders::NAMES.iter().map(|n| inst.folder(n))).collect();
                let failed = std::mem::take(&mut d.delete)
                    .into_iter()
                    .filter(|path| {
                        // Only ever remove things inside this instance or its chosen folders.
                        if !roots.iter().any(|root| path != root && path.starts_with(root)) {
                            return true;
                        }
                        let result = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
                        result.is_err()
                    })
                    .count();
                d.invalidate();
                d.status = if failed > 0 { format!("{failed} item(s) could not be deleted.") } else { "Deleted.".into() };
            } else if cancel {
                d.delete.clear();
            }
        }

        if let Some(change) = d.change.take() {
            let mut open = true;
            let mut pick: Option<Version> = None;
            super::modal("Change version", [460.0, 340.0]).default_pos([540.0, 320.0]).open(&mut open).show(ctx, |ui| {
                ui.label(RichText::new(&change.item.title).strong());
                match &change.list {
                    None => {
                        ui.spinner();
                    }
                    Some(Err(e)) => {
                        ui.label(e);
                    }
                    Some(Ok(list)) if list.is_empty() => {
                        ui.label("No compatible versions.");
                    }
                    Some(Ok(list)) => {
                        egui::ScrollArea::vertical().max_height(280.0).auto_shrink([false, false]).show(ui, |ui| {
                            for v in list {
                                let current = v.number == change.item.version;
                                let label = format!("{}   {}   {}{}", v.number, v.channel, v.date, if current { "   (installed)" } else { "" });
                                if ui.add_enabled(!current, egui::Button::new(label)).clicked() {
                                    pick = Some(v.clone());
                                }
                            }
                        });
                    }
                }
            });
            match pick {
                Some(version) => {
                    let old = change.item.path.clone();
                    let dir = old.parent().map(Path::to_path_buf).unwrap_or_default();
                    self.editor_task(d, format!("Downloading {}...", version.number), move || {
                        modrinth::install(&dir, &version, Some(&old)).map(|_| "Version changed.".into())
                    });
                }
                None if open => d.change = Some(change),
                None => {}
            }
        }
    }

    fn log_page(&mut self, ui: &mut egui::Ui, d: &mut Editor, inst: &Instance, p: &Palette) {
        let live = self.running.contains_key(&inst.id);
        if !live && d.log_text.is_none() {
            let latest = inst.minecraft_dir().join("logs").join("latest.log");
            d.log_text = Some(if latest.is_file() { read_log(&latest) } else { "No log yet. Launch the game once.".into() });
        }
        let text = if live { &self.console.text } else { d.log_text.as_deref().unwrap_or_default() };
        let mut reload = false;
        ui.horizontal(|ui| {
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(text.to_string());
            }
            if ui.button("Open live console").clicked() {
                self.console.open = true;
                self.console.title = format!("GreenLauncher Console - {}", inst.name);
            }
            reload = !live && ui.button("Reload").clicked();
        });
        let text = if live { &self.console.text } else { d.log_text.as_deref().unwrap_or_default() };
        log_view(ui, text, ui.available_height(), p);
        if reload {
            d.log_text = None;
        }
    }

    fn other_logs_page(&mut self, ui: &mut egui::Ui, d: &mut Editor, inst: &Instance, p: &Palette) {
        let files = d.other_logs.cached(DIR_TTL, || {
            let mut files: Vec<PathBuf> = ["logs", "crash-reports"]
                .iter()
                .flat_map(|dir| std::fs::read_dir(inst.minecraft_dir().join(dir)).into_iter().flatten().flatten())
                .map(|e| e.path())
                .filter(|p| p.is_file())
                .collect();
            files.sort();
            files.reverse();
            files
        }).to_vec();
        let current = d.log_file.as_ref().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned());
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("log-file").width(360.0).selected_text(current.unwrap_or_else(|| "Choose a log file".into())).show_ui(ui, |ui| {
                for file in &files {
                    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    if ui.selectable_label(d.log_file.as_ref() == Some(file), name).clicked() {
                        d.log_file = Some(file.clone());
                        d.log_text = Some(read_log(file));
                    }
                }
            });
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(d.log_text.clone().unwrap_or_default());
            }
            if ui.button("Open folder").clicked() {
                self.open_or_report(d, inst.minecraft_dir().join("logs"));
            }
        });
        log_view(ui, d.log_text.as_deref().unwrap_or_default(), ui.available_height(), p);
    }

    fn notes_page(&mut self, ui: &mut egui::Ui, inst: &Instance) {
        let mut notes = inst.notes.clone();
        let field = egui::TextEdit::multiline(&mut notes).hint_text("Notes about this instance").desired_width(f32::INFINITY).desired_rows(28);
        let changed = egui::ScrollArea::vertical().show(ui, |ui| ui.add(field).changed()).inner;
        if changed {
            let mut updated = inst.clone();
            updated.notes = notes;
            self.update_instance(updated);
        }
    }

    fn worlds_page(&mut self, ui: &mut egui::Ui, d: &mut Editor, inst: &Instance, p: &Palette) {
        let worlds = d.worlds.cached(DIR_TTL, || {
            let mut worlds: Vec<(PathBuf, u64)> = std::fs::read_dir(inst.saves_dir())
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| {
                    let level = std::fs::metadata(e.path().join("level.dat")).and_then(|m| m.modified());
                    let played = level.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
                    (e.path(), played)
                })
                .collect();
            worlds.sort_by_key(|w| std::cmp::Reverse(w.1));
            worlds
        }).to_vec();
        ui.horizontal_wrapped(|ui| {
            if ui.button("Open saves folder").clicked() {
                self.open_or_report(d, inst.saves_dir());
            }
            self.folder_controls(ui, d, inst, "saves");
        });
        if worlds.is_empty() {
            ui.label(RichText::new("No worlds yet.").color(p.muted));
        }
        let running = self.running.contains_key(&inst.id);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (path, played) in worlds {
                ui.horizontal(|ui| {
                    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    ui.add_sized([340.0, 24.0], egui::Label::new(name).truncate());
                    let age = if played == 0 { String::new() } else { format!("played {}", widgets::ago(played, now_ms())) };
                    ui.add_sized([160.0, 24.0], egui::Label::new(RichText::new(age).color(p.muted)));
                    if ui.button("Open").clicked() {
                        self.open_or_report(d, path.clone());
                    }
                    if ui.add_enabled(!running, egui::Button::new(RichText::new("Delete").color(p.danger))).clicked() {
                        d.delete = vec![path.clone()];
                    }
                });
            }
        });
    }

    fn screenshots_page(&mut self, ui: &mut egui::Ui, d: &mut Editor, inst: &Instance, p: &Palette) {
        let dir = inst.folder("screenshots");
        let shots = d.screenshots.cached(DIR_TTL, || {
            let mut shots: Vec<PathBuf> = std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")))
                .collect();
            shots.sort();
            shots.reverse();
            shots
        }).to_vec();
        ui.horizontal_wrapped(|ui| {
            if ui.button("Open screenshots folder").clicked() {
                self.open_or_report(d, dir);
            }
            self.folder_controls(ui, d, inst, "screenshots");
        });
        if shots.is_empty() {
            ui.label(RichText::new("No screenshots yet. Press F2 in game.").color(p.muted));
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for path in shots {
                    let (rect, response) = ui.allocate_exact_size(egui::vec2(208.0, 117.0), Sense::click());
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    match self.icons.get(ui.ctx(), Source::File(path.clone()), 416) {
                        Some(texture) => egui::Image::new(&texture).rounding(5.0).paint_at(ui, rect),
                        None => {
                            ui.painter().rect_filled(rect, 5.0, p.hover);
                        }
                    }
                    if response.hovered() {
                        ui.painter().rect_stroke(rect, 5.0, egui::Stroke::new(2.0_f32, p.accent));
                    }
                    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let response = response.on_hover_text(format!("{name}\nClick to open, right-click for more"));
                    if response.clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(format!("file:///{}", path.to_string_lossy().replace('\\', "/"))));
                    }
                    response.context_menu(|ui| {
                        if ui.button("Delete").clicked() {
                            d.delete = vec![path.clone()];
                            ui.close_menu();
                        }
                    });
                }
            });
        });
    }

    fn version_page(&mut self, ui: &mut egui::Ui, d: &mut Editor, inst: &Instance, p: &Palette) {
        if d.components.is_none() {
            d.components = Some(components(inst));
        }
        let idle = !d.busy && !self.running.contains_key(&inst.id);
        egui::Grid::new("components").num_columns(2).striped(true).min_col_width(280.0).show(ui, |ui| {
            ui.label(RichText::new("Name").color(p.muted));
            ui.label(RichText::new("Version").color(p.muted));
            ui.end_row();
            for (name, version) in d.components.iter().flatten() {
                ui.label(name);
                ui.label(version);
                ui.end_row();
            }
        });
        ui.add_space(12.0);
        ui.separator();

        let mut install: Option<(Loader, String)> = None;
        ui.add_enabled_ui(idle, |ui| {
            if ui.button("Change Minecraft version").clicked() {
                d.versions = Some((String::new(), false, None));
                self.spawn(|| {
                    let result = game::manifest();
                    Box::new(move |app: &mut App| {
                        if let Some(v) = app.edit.as_mut().and_then(|d| d.versions.as_mut()) {
                            v.2 = Some(result);
                        }
                    })
                });
            }
            ui.horizontal(|ui| {
                if ui.button("Install Fabric").clicked() {
                    install = Some((Loader::Fabric, d.fabric_version.clone()));
                }
                ui.add(egui::TextEdit::singleline(&mut d.fabric_version).hint_text("Loader version (empty = latest)"));
            });
            ui.horizontal(|ui| {
                if ui.button("Install Forge").clicked() {
                    install = Some((Loader::Forge, d.forge_version.clone()));
                }
                ui.add(egui::TextEdit::singleline(&mut d.forge_version).hint_text("Forge version (empty = latest)"));
            });
            ui.horizontal(|ui| {
                if ui.add_enabled(inst.loader != Loader::None, egui::Button::new("Remove loader")).clicked() {
                    let mut updated = inst.clone();
                    updated.loader = Loader::None;
                    updated.version_id = updated.mc_version.clone();
                    updated.loader_version.clear();
                    self.update_instance(updated);
                    d.components = None;
                    d.status = "Loader removed.".into();
                }
                if ui.button("Download all files").clicked() {
                    let inst = inst.clone();
                    self.editor_task(d, "Checking game files...", move || {
                        game::ensure_vanilla(&inst, &|_| {})?;
                        let version = game::load_version(&inst, &inst.version_id)?;
                        game::ensure_libraries(&inst, &version, &|_| {})?;
                        game::ensure_assets(&inst, &version, &|_| {})?;
                        Ok("All game files are present.".into())
                    });
                }
            });
        });
        ui.horizontal(|ui| {
            if ui.button("Open .minecraft").clicked() {
                self.open_or_report(d, inst.minecraft_dir());
            }
            if ui.button("Open libraries").clicked() {
                self.open_or_report(d, inst.libraries_dir());
            }
        });

        if let Some((loader, wanted)) = install {
            let (mut inst, settings) = (inst.clone(), self.settings.clone());
            self.editor_task(d, format!("Installing {} (this can take a while)...", loader.label()), move || {
                game::ensure_vanilla(&inst, &|_| {})?;
                // The loader is only recorded once the install succeeds.
                inst.version_id = if loader == Loader::Forge {
                    game::install_forge(&inst, &settings, &wanted, &|_| {})?
                } else {
                    game::install_fabric(&inst, &wanted, &|_| {})?
                };
                inst.loader = loader;
                save_versions(&inst)?;
                Ok(format!("Done. Now: {}", inst.version_id))
            });
        }
        self.version_picker(ui.ctx(), d, inst);
    }

    fn version_picker(&mut self, ctx: &egui::Context, d: &mut Editor, inst: &Instance) {
        let Some((mut filter, mut snapshots, list)) = d.versions.take() else { return };
        let mut open = true;
        let mut pick: Option<String> = None;
        super::modal("Change Minecraft version", [380.0, 420.0]).default_pos([540.0, 320.0]).open(&mut open).show(ctx, |ui| {
            ui.label("Installed mods may not work with another version.");
            ui.add(egui::TextEdit::singleline(&mut filter).hint_text("Search versions").desired_width(f32::INFINITY));
            ui.checkbox(&mut snapshots, "Include snapshots");
            match &list {
                None => {
                    ui.spinner();
                }
                Some(Err(e)) => {
                    ui.label(e);
                }
                Some(Ok(list)) => {
                    let shown: Vec<&VersionEntry> = list
                        .iter()
                        .filter(|v| v.kind == "release" || (snapshots && v.kind == "snapshot"))
                        .filter(|v| v.id.contains(filter.trim()))
                        .collect();
                    egui::ScrollArea::vertical().max_height(280.0).auto_shrink([false, false]).show_rows(ui, 24.0, shown.len(), |ui, rows| {
                        for v in &shown[rows] {
                            if ui.selectable_label(v.id == inst.mc_version, &v.id).clicked() && v.id != inst.mc_version {
                                pick = Some(v.id.clone());
                            }
                        }
                    });
                }
            }
        });
        match pick {
            Some(version) => {
                let (mut inst, settings) = (inst.clone(), self.settings.clone());
                self.editor_task(d, format!("Switching to {version}..."), move || {
                    inst.mc_version = version.clone();
                    inst.version_id = version;
                    game::ensure_vanilla(&inst, &|_| {})?;
                    match inst.loader {
                        Loader::None => {}
                        Loader::Fabric => inst.version_id = game::install_fabric(&inst, "", &|_| {})?,
                        Loader::Forge => inst.version_id = game::install_forge(&inst, &settings, "", &|_| {})?,
                    }
                    save_versions(&inst)?;
                    Ok(format!("Now on Minecraft {}.", inst.mc_version))
                });
            }
            None if open => d.versions = Some((filter, snapshots, list)),
            None => {}
        }
    }
}
