use super::*;

impl App {
    /// Actions shared by the sidebar and the context menu.
    pub(crate) fn instance_actions(&mut self, ui: &mut egui::Ui, inst: &Instance) {
        if ui.button("Edit").clicked() {
            self.open_edit(inst.id.clone());
            ui.close_menu();
        }
        if ui.button("Rename").clicked() {
            self.rename_draft = Some((inst.id.clone(), inst.name.clone()));
            ui.close_menu();
        }
        if ui.button("Change icon").clicked() {
            self.icon_picker = Some(inst.id.clone());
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

    pub(crate) fn main_window(&mut self, ctx: &egui::Context) {
        let p = theme::palette();
        let bar = |x: f32, y: f32| egui::Frame::none().fill(p.background).inner_margin(egui::Margin::symmetric(x, y));
        egui::TopBottomPanel::top("toolbar").frame(bar(10.0, 7.0)).show(ctx, |ui| self.toolbar(ui, &p));
        egui::TopBottomPanel::bottom("status").frame(bar(12.0, 6.0)).show(ctx, |ui| self.status_bar(ui, &p));
        // Panels stack upwards, so this one sits just above the status bar.
        if self.update_waiting() {
            egui::TopBottomPanel::bottom("update").frame(bar(12.0, 6.0)).show(ctx, |ui| self.update_bar(ui, &p));
        }
        egui::SidePanel::right("side")
            .exact_width(196.0)
            .resizable(false)
            .frame(bar(14.0, 14.0))
            .show(ctx, |ui| self.side_panel(ui, &p));
        egui::CentralPanel::default().show(ctx, |ui| self.instance_grid(ui, &p));
    }

    pub(crate) fn toolbar(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let (logo, _) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), Sense::hover());
            egui::Image::new(&self.logo).paint_at(ui, logo);
            ui.add_space(6.0);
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
                self.open_settings(Section::General);
            }
            if widgets::tool_button(ui, p, Icon::Console, "Console").clicked() {
                self.show_console("log");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let account = self.accounts.first().map_or("Add an account", |a| a.username.as_str());
                if widgets::tool_button(ui, p, Icon::Head, account).clicked() {
                    self.open_settings(Section::Accounts);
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
    pub(crate) fn status_bar(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let total: u64 = self.instances.iter().map(|i| i.playtime_seconds).sum();
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.settings.show_playtime {
                    ui.label(RichText::new(format!("Total playtime: {}", widgets::short_time(total))).size(12.0));
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let mut text = match self.selected_instance() {
                        Some(i) => {
                            let mut text = format!("Minecraft {} ({})", i.mc_version, i.loader.label());
                            if i.last_played > 0 {
                                let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
                                text += &format!(", last played {}", widgets::ago(i.last_played, now));
                            }
                            if self.settings.show_playtime {
                                text += &format!(", total played for {}", widgets::short_time(i.playtime_seconds));
                            }
                            text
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
    pub(crate) fn side_panel(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let selected = self.selected_instance();
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                let (icon, response) = ui.allocate_exact_size(egui::vec2(72.0, 72.0), Sense::click());
                if let Some(inst) = &selected {
                    let face = self.face_of(ui.ctx(), inst);
                    face.paint(ui.painter(), icon);
                    if response.on_hover_text("Change icon").clicked() {
                        self.icon_picker = Some(inst.id.clone());
                    }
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

    pub(crate) fn instance_grid(&mut self, ui: &mut egui::Ui, p: &Palette) {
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
        let sort = self.settings.sort_by;
        visible.sort_by_key(|i| {
            // Most recent and most played come first, so those numbers are reversed.
            let rank = match sort {
                SortBy::Name => 0,
                SortBy::LastPlayed => u64::MAX - i.last_played,
                SortBy::Playtime => u64::MAX - i.playtime_seconds,
            };
            (i.group.is_empty(), i.group.to_lowercase(), i.group.clone(), rank, widgets::natural_key(&i.name))
        });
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

    pub(crate) fn instance_tile(&mut self, ui: &mut egui::Ui, p: &Palette, inst: &Instance) {
        let selected = self.selected.as_deref() == Some(&inst.id);
        let running = self.running.contains_key(&inst.id);
        let mut about = format!("{}\n{} {}", inst.name, inst.mc_version, inst.loader.label());
        if self.settings.show_playtime {
            about += &format!("\nPlayed {}", widgets::short_time(inst.playtime_seconds));
        }
        let face = self.face_of(ui.ctx(), inst);
        let side = looks::icon_side(self.settings.tile_size);
        let response = widgets::tile(ui, p, &inst.name, &face, side, selected, running).on_hover_text(about);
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
}
