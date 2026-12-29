use super::*;

impl App {
    /// Choosing another location for one of the instance's folders, and importing into it.
    pub(crate) fn folder_controls(&mut self, ui: &mut egui::Ui, d: &mut Editor, inst: &Instance, name: &'static str) {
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
    pub(crate) fn import_folder(&mut self, d: &mut Editor, inst: &Instance, name: &str, from: PathBuf, config: Option<(PathBuf, bool)>) {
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

    pub(crate) fn import_question(&mut self, ctx: &egui::Context, d: &mut Editor, inst: &Instance) {
        let Some(mut q) = d.import_question.take() else { return };
        let mut open = true;
        let mut answer = None;
        crate::ui::modal("Import config too?", [420.0, 150.0]).default_pos([540.0, 320.0]).open(&mut open).resizable(false).show(ctx, |ui| {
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

    pub(crate) fn open_or_report(&mut self, d: &mut Editor, path: PathBuf) {
        if let Err(e) = open_folder(path) {
            self.alert = Some(format!("Could not open folder: {e}"));
            d.status.clear();
        }
    }

    pub(crate) fn editor_popups(&mut self, ctx: &egui::Context, d: &mut Editor, inst: &Instance) {
        self.import_question(ctx, d, inst);
        if !d.delete.is_empty() {
            let (mut ok, mut cancel) = (false, false);
            crate::ui::modal("Confirm delete", [380.0, 120.0]).default_pos([540.0, 320.0]).show(ctx, |ui| {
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
            crate::ui::modal("Change version", [460.0, 340.0]).default_pos([540.0, 320.0]).open(&mut open).show(ctx, |ui| {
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
}
