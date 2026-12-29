use super::*;

/// The parts an instance is made of, read from its installed version files.
pub(crate) fn components(inst: &Instance) -> Vec<(String, String)> {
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
pub(crate) fn save_versions(installed: &Instance) -> Result<(), String> {
    let mut current = data::load_instances().into_iter().find(|i| i.id == installed.id).ok_or("The instance no longer exists")?;
    current.mc_version = installed.mc_version.clone();
    current.version_id = installed.version_id.clone();
    current.loader = installed.loader;
    current.loader_version.clear();
    current.save().map_err(|e| e.to_string())
}

impl App {
    pub(crate) fn version_page(&mut self, ui: &mut egui::Ui, d: &mut Editor, inst: &Instance, p: &Palette) {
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

    pub(crate) fn version_picker(&mut self, ctx: &egui::Context, d: &mut Editor, inst: &Instance) {
        let Some((mut filter, mut snapshots, list)) = d.versions.take() else { return };
        let mut open = true;
        let mut pick: Option<String> = None;
        crate::ui::modal("Change Minecraft version", [380.0, 420.0]).default_pos([540.0, 320.0]).open(&mut open).show(ctx, |ui| {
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
