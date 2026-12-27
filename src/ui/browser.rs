//! The download screen: browse Modrinth, pick files, review and install.

use super::editor::Editor;
use super::App;
use crate::data::{Instance, Loader};
use crate::icons::Source;
use crate::modrinth::{self, Hit, Kind, Project, Target, Version};
use crate::theme::Palette;
use eframe::egui::{self, RichText, Sense};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

const DEBOUNCE: Duration = Duration::from_millis(350);

struct PlanItem {
    title: String,
    version: Version,
    dependency: bool,
}

/// What will be downloaded, plus required projects that have no compatible file.
type Plan = (Vec<PlanItem>, Vec<String>);

/// Project details with its description already converted to plain text.
type Details = Result<(Project, String, Vec<Version>), String>;

pub struct Browser {
    kind: Kind,
    target: Target,
    query: String,
    sort: usize,
    typed: Option<Instant>,
    /// Bumped for every new search so late answers to an old one are ignored.
    generation: u64,
    started: bool,
    loading: bool,
    error: Option<String>,
    hits: Vec<Hit>,
    total: usize,
    current: Option<String>,
    details: HashMap<String, Option<Details>>,
    chosen: HashMap<String, String>,
    /// Project id and title, in the order they were ticked.
    cart: Vec<(String, String)>,
    reviewing: bool,
    plan: Option<Result<Plan, String>>,
}

impl Browser {
    pub fn new(kind: Kind, inst: &Instance) -> Self {
        Self {
            kind,
            target: Target::new(inst, kind),
            query: String::new(),
            sort: 0,
            typed: None,
            generation: 0,
            started: false,
            loading: false,
            error: None,
            hits: Vec::new(),
            total: 0,
            current: None,
            details: HashMap::new(),
            chosen: HashMap::new(),
            cart: Vec::new(),
            reviewing: false,
            plan: None,
        }
    }

    fn versions(&self, project: &str) -> &[Version] {
        match self.details.get(project) {
            Some(Some(Ok((_, _, versions)))) => versions,
            _ => &[],
        }
    }

    /// The version that would be downloaded for a project.
    fn selected_version(&self, project: &str) -> Option<&Version> {
        let list = self.versions(project);
        let chosen = self.chosen.get(project).and_then(|id| list.iter().find(|v| &v.id == id));
        chosen.or_else(|| modrinth::preferred(list))
    }

    fn in_cart(&self, project: &str) -> bool {
        self.cart.iter().any(|c| c.0 == project)
    }

    fn toggle(&mut self, project: &str, title: &str) {
        if self.in_cart(project) {
            self.cart.retain(|c| c.0 != project);
        } else {
            self.cart.push((project.to_string(), title.to_string()));
        }
    }
}

/// Adds everything the picked files require that is not installed yet.
fn make_plan(target: &Target, picked: Vec<(String, Version)>, installed: HashSet<String>) -> Result<Plan, String> {
    let mut seen: HashSet<String> = picked.iter().map(|(_, v)| v.project_id.clone()).collect();
    let mut queue: Vec<String> = picked.iter().flat_map(|(_, v)| v.requires.clone()).collect();
    let mut items: Vec<PlanItem> = picked.into_iter().map(|(title, version)| PlanItem { title, version, dependency: false }).collect();
    let mut missing = Vec::new();
    while let Some(project) = queue.pop() {
        if installed.contains(&project) || !seen.insert(project.clone()) {
            continue;
        }
        let title = modrinth::project(&project)?.title;
        match modrinth::preferred(&modrinth::versions(target, &project)?) {
            Some(version) => {
                queue.extend(version.requires.clone());
                items.push(PlanItem { title, version: version.clone(), dependency: true });
            }
            None => missing.push(title),
        }
    }
    Ok((items, missing))
}

fn count(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}K", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

impl App {
    fn browser_search(&mut self, id: &str, b: &mut Browser, more: bool) {
        if !more {
            b.generation += 1;
            b.hits.clear();
            b.total = 0;
        }
        b.started = true;
        b.loading = true;
        b.typed = None;
        b.error = None;
        let (id, generation, kind, offset) = (id.to_string(), b.generation, b.kind, b.hits.len());
        let (target, query, sort) = (b.target.clone(), b.query.trim().to_string(), modrinth::SORTS[b.sort].1);
        self.spawn(move || {
            let result = modrinth::search(&target, kind, &query, sort, offset);
            Box::new(move |app: &mut App| {
                let Some(b) = app.edit.as_mut().filter(|d| d.id == id).and_then(|d| d.browser.as_mut()) else { return };
                if b.generation != generation || b.kind != kind {
                    return;
                }
                b.loading = false;
                match result {
                    Ok((hits, total)) => {
                        // An empty page means there is nothing further, whatever the total says.
                        b.total = if hits.is_empty() { b.hits.len() } else { total };
                        b.hits.extend(hits);
                    }
                    Err(e) => b.error = Some(e),
                }
            })
        });
    }

    fn browser_details(&mut self, id: &str, b: &mut Browser, project: &str) {
        if b.details.contains_key(project) {
            return;
        }
        b.details.insert(project.to_string(), None);
        let (id, project, target, kind) = (id.to_string(), project.to_string(), b.target.clone(), b.kind);
        self.spawn(move || {
            let result = modrinth::project(&project).and_then(|p| {
                let plain = modrinth::plain_text(&p.body);
                Ok((p, plain, modrinth::versions(&target, &project)?))
            });
            Box::new(move |app: &mut App| {
                if let Some(b) = app.edit.as_mut().filter(|d| d.id == id).and_then(|d| d.browser.as_mut()).filter(|b| b.kind == kind) {
                    b.details.insert(project, Some(result));
                }
            })
        });
    }

    /// Draws the screen; returns false once it should be closed.
    pub(super) fn browser_ui(&mut self, ctx: &egui::Context, d: &mut Editor, inst: &Instance, b: &mut Browser) -> bool {
        let p = crate::theme::palette(&self.settings.theme);
        if !b.started {
            self.browser_search(&d.id, b, false);
        }
        if let Some(typed) = b.typed {
            match DEBOUNCE.checked_sub(typed.elapsed()) {
                Some(wait) => ctx.request_repaint_after(wait),
                None => self.browser_search(&d.id, b, false),
            }
        }
        let installed: HashSet<String> = d.items.iter().map(|i| i.project_id.clone()).filter(|p| !p.is_empty()).collect();
        let frame = egui::Frame::none().fill(p.background).inner_margin(egui::Margin::same(10.0));
        let mut keep = true;

        egui::TopBottomPanel::top("browser-top").frame(frame).show(ctx, |ui| {
            ui.label(RichText::new(format!("Download {} for {}", b.kind.title().to_lowercase(), inst.name)).strong().size(16.0));
            if b.kind == Kind::Mod && inst.loader == Loader::None {
                ui.label(RichText::new("This instance has no mod loader. Install Fabric or Forge on the Version page to use mods.").color(p.warn));
            }
            let field = ui.add(
                egui::TextEdit::singleline(&mut b.query)
                    .hint_text(format!("Search for {}...", b.kind.title().to_lowercase()))
                    .margin(egui::Margin::symmetric(8.0, 7.0))
                    .desired_width(f32::INFINITY),
            );
            if field.changed() {
                b.typed = Some(Instant::now());
            }
            if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.browser_search(&d.id, b, false);
            }
        });

        egui::TopBottomPanel::bottom("browser-bottom").frame(frame).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let previous = b.sort;
                egui::ComboBox::from_id_salt("sort").selected_text(format!("Sort by {}", modrinth::SORTS[b.sort].0.to_lowercase())).width(200.0).show_ui(ui, |ui| {
                    for (i, (label, _)) in modrinth::SORTS.iter().enumerate() {
                        ui.selectable_value(&mut b.sort, i, *label);
                    }
                });
                if previous != b.sort {
                    self.browser_search(&d.id, b, false);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        keep = false;
                    }
                    let ready = !b.cart.is_empty() && b.cart.iter().all(|c| b.selected_version(&c.0).is_some());
                    let review = egui::Button::new(RichText::new(format!("Review and confirm ({})", b.cart.len())).color(p.ink).strong()).fill(p.accent);
                    if !b.cart.is_empty() && ui.add_enabled(ready, review).clicked() {
                        b.reviewing = true;
                        b.plan = None;
                        let picked: Vec<(String, Version)> =
                            b.cart.iter().filter_map(|c| Some((c.1.clone(), b.selected_version(&c.0)?.clone()))).collect();
                        let (id, target, installed) = (d.id.clone(), b.target.clone(), installed.clone());
                        self.spawn(move || {
                            let plan = make_plan(&target, picked, installed);
                            Box::new(move |app: &mut App| {
                                if let Some(b) = app.edit.as_mut().filter(|d| d.id == id).and_then(|d| d.browser.as_mut()) {
                                    b.plan = Some(plan);
                                }
                            })
                        });
                    }
                    let Some(project) = b.current.clone() else { return };
                    let Some(version) = b.selected_version(&project).cloned() else { return };
                    let title = b.hits.iter().find(|h| h.project_id == project).map(|h| h.title.clone()).unwrap_or_default();
                    let label = if b.in_cart(&project) { "Deselect" } else { "Select for download" };
                    if ui.button(label).clicked() {
                        b.toggle(&project, &title);
                    }
                    let list = b.versions(&project).to_vec();
                    egui::ComboBox::from_id_salt("version").selected_text(&version.number).width(230.0).show_ui(ui, |ui| {
                        for v in &list {
                            let label = format!("{}   {}   {}", v.number, v.channel, v.date);
                            if ui.selectable_label(v.id == version.id, label).clicked() {
                                b.chosen.insert(project.clone(), v.id.clone());
                            }
                        }
                    });
                });
            });
        });

        let list_width = (ctx.screen_rect().width() * 0.46).clamp(340.0, 560.0);
        egui::SidePanel::left("browser-list").exact_width(list_width).resizable(false).frame(frame).show(ctx, |ui| {
            self.browser_list(ui, &d.id, b, &installed, &p);
        });

        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let Some(project) = b.current.clone() else {
                ui.label(RichText::new("Click a result to see its description and versions.").color(p.muted));
                return;
            };
            match b.details.get(&project) {
                None | Some(None) => {
                    ui.spinner();
                }
                Some(Some(Err(e))) => {
                    ui.label(RichText::new(e).color(p.danger));
                    if ui.button("Retry").clicked() {
                        b.details.remove(&project);
                        self.browser_details(&d.id, b, &project);
                    }
                }
                Some(Some(Ok((info, plain, versions)))) => {
                    ui.label(RichText::new(&info.title).strong().size(18.0));
                    if let Some(hit) = b.hits.iter().find(|h| h.project_id == project) {
                        ui.label(RichText::new(format!("by {}  ·  {} downloads", hit.author, count(hit.downloads))).color(p.muted));
                    }
                    ui.hyperlink_to("Open on Modrinth", format!("https://modrinth.com/{}/{}", b.kind.project_type(), info.slug));
                    if versions.is_empty() {
                        ui.label(RichText::new("No file fits this instance.").color(p.warn));
                    }
                    ui.separator();
                    egui::ScrollArea::vertical().id_salt(&project).auto_shrink([false, false]).show(ui, |ui| {
                        ui.add(egui::Label::new(plain.as_str()).wrap());
                    });
                }
            }
        });

        if b.reviewing {
            keep &= !self.review(ctx, d, inst, b);
        }
        keep
    }

    fn browser_list(&mut self, ui: &mut egui::Ui, id: &str, b: &mut Browser, installed: &HashSet<String>, p: &Palette) {
        if let Some(e) = b.error.clone() {
            ui.label(RichText::new(e).color(p.danger));
            if ui.button("Retry").clicked() {
                self.browser_search(id, b, !b.hits.is_empty());
            }
        }
        if b.hits.is_empty() {
            if b.loading {
                ui.spinner();
            } else if b.error.is_none() {
                ui.label(RichText::new(format!("No results for Minecraft {}.", b.target.mc_version)).color(p.muted));
            }
            return;
        }
        let more = b.hits.len() < b.total;
        let rows = b.hits.len() + usize::from(more);
        ui.spacing_mut().item_spacing.y = 2.0;
        // A new search starts from the top again.
        egui::ScrollArea::vertical().id_salt(("hits", b.generation)).auto_shrink([false, false]).show_rows(ui, 58.0, rows, |ui, range| {
            for i in range {
                let (row, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 58.0), Sense::click());
                let Some(hit) = b.hits.get(i).cloned() else {
                    ui.painter().text(row.center(), egui::Align2::CENTER_CENTER, "Loading more...", egui::FontId::proportional(13.0), p.muted);
                    if !b.loading && b.error.is_none() {
                        self.browser_search(id, b, true);
                    }
                    continue;
                };
                let owned = installed.contains(&hit.project_id);
                if b.current.as_deref() == Some(&hit.project_id) {
                    ui.painter().rect_filled(row, 6.0, p.accent.gamma_multiply(0.28));
                } else if response.hovered() {
                    ui.painter().rect_filled(row, 6.0, p.hover);
                }
                if response.clicked() {
                    b.current = Some(hit.project_id.clone());
                    self.browser_details(id, b, &hit.project_id);
                }
                let mut ticked = b.in_cart(&hit.project_id);
                let check = egui::Rect::from_center_size(egui::pos2(row.min.x + 16.0, row.center().y), egui::vec2(22.0, 22.0));
                if ui.add_enabled_ui(!owned, |ui| ui.put(check, egui::Checkbox::without_text(&mut ticked))).inner.changed() {
                    b.toggle(&hit.project_id, &hit.title);
                    b.current = Some(hit.project_id.clone());
                    self.browser_details(id, b, &hit.project_id);
                }
                let icon = egui::Rect::from_min_size(egui::pos2(row.min.x + 34.0, row.min.y + 7.0), egui::vec2(44.0, 44.0));
                let source = (!hit.icon_url.is_empty()).then(|| Source::Url(hit.icon_url.clone()));
                self.draw_icon_or_letter(ui, icon, source, &hit.title, p);
                let clip = ui.painter().with_clip_rect(row);
                let title = if owned { format!("{} [installed]", hit.title) } else { hit.title.clone() };
                let color = if owned { p.muted } else { p.text };
                clip.text(egui::pos2(row.min.x + 88.0, row.min.y + 18.0), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(14.5), color);
                let mut job = egui::text::LayoutJob::simple_singleline(hit.description.clone(), egui::FontId::proportional(12.0), p.muted);
                job.wrap = egui::text::TextWrapping::truncate_at_width((row.width() - 96.0).max(20.0));
                let galley = ui.fonts(|f| f.layout_job(job));
                clip.galley(egui::pos2(row.min.x + 88.0, row.min.y + 32.0), galley, p.muted);
            }
        });
    }

    /// Confirmation list. Returns true once the download has started.
    fn review(&mut self, ctx: &egui::Context, d: &mut Editor, inst: &Instance, b: &mut Browser) -> bool {
        let p = crate::theme::palette(&self.settings.theme);
        let (mut open, mut download, mut back) = (true, false, false);
        super::modal("Review and confirm", [520.0, 380.0]).default_pos([540.0, 320.0]).open(&mut open).show(ctx, |ui| {
            match &b.plan {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Checking what else is required...");
                    });
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(e).color(p.danger));
                }
                Some(Ok((items, missing))) => {
                    egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
                        for item in items {
                            let note = if item.dependency { "  (required)" } else { "" };
                            ui.label(RichText::new(format!("{}{note}", item.title)).strong());
                            ui.label(RichText::new(format!("{}  ·  {}", item.version.number, item.version.file_name)).color(p.muted).small());
                        }
                    });
                    if !missing.is_empty() {
                        ui.label(RichText::new(format!("No compatible file for required: {}", missing.join(", "))).color(p.warn));
                    }
                }
            }
            ui.horizontal(|ui| {
                download = matches!(b.plan, Some(Ok(_))) && ui.button(RichText::new("Download").strong()).clicked();
                back = ui.button("Back").clicked();
            });
        });
        if download {
            if let Some(Ok((items, _))) = b.plan.take() {
                let (dir, installed) = (b.kind.dir(inst), d.items.clone());
                let total = items.len();
                self.editor_task(d, format!("Downloading {total} file(s)..."), move || {
                    for item in items {
                        let old = installed.iter().find(|i| i.project_id == item.version.project_id).map(|i| i.path.as_path());
                        modrinth::install(&dir, &item.version, old).map_err(|e| format!("{}: {e}", item.title))?;
                    }
                    Ok(format!("Installed {total} file(s)."))
                });
                return true;
            }
        }
        if back || !open {
            b.reviewing = false;
        }
        false
    }
}
