use super::*;

impl App {
    /// Blocking screen shown when the saved custom folder cannot be used.
    pub(crate) fn recovery_dialog(&mut self, ctx: &egui::Context) {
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

    pub(crate) fn open_create(&mut self) {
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

    pub(crate) fn create_dialog(&mut self, ctx: &egui::Context) {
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

    pub(crate) fn location_dialog(&mut self, ctx: &egui::Context) {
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

    pub(crate) fn small_dialogs(&mut self, ctx: &egui::Context) {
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
    pub(crate) fn alert_dialog(&mut self, ctx: &egui::Context) {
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
}
