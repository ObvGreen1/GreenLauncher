use super::*;

/// A full-width action in the right-hand column.
pub(crate) fn action(ui: &mut egui::Ui, enabled: bool, label: &str) -> bool {
    ui.add_enabled(enabled, egui::Button::new(label)).clicked()
}

pub(crate) fn cell(ui: &egui::Ui, rect: egui::Rect, text: &str, color: egui::Color32) {
    ui.painter().with_clip_rect(rect).text(
        egui::pos2(rect.min.x + 6.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(13.0),
        color,
    );
}

impl App {
    /// Lists the folder, then asks Modrinth what the files are.
    pub(crate) fn scan_content(&mut self, d: &mut Editor, inst: &Instance, kind: Kind) {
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

    pub(crate) fn content_table(&mut self, ui: &mut egui::Ui, d: &mut Editor, p: &Palette, kind: Kind) {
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
    pub(crate) fn draw_icon_or_letter(&mut self, ui: &egui::Ui, rect: egui::Rect, source: Option<Source>, name: &str, p: &Palette) {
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

    pub(crate) fn content_actions(&mut self, ui: &mut egui::Ui, d: &mut Editor, inst: &Instance, kind: Kind) {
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
}
