use super::*;

/// The end of a log file; `.gz` files are unpacked.
pub(crate) fn read_log(path: &Path) -> String {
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

impl App {
    pub(crate) fn log_page(&mut self, ui: &mut egui::Ui, d: &mut Editor, inst: &Instance, p: &Palette) {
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

    pub(crate) fn other_logs_page(&mut self, ui: &mut egui::Ui, d: &mut Editor, inst: &Instance, p: &Palette) {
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

    pub(crate) fn notes_page(&mut self, ui: &mut egui::Ui, inst: &Instance) {
        let mut notes = inst.notes.clone();
        let field = egui::TextEdit::multiline(&mut notes).hint_text("Notes about this instance").desired_width(f32::INFINITY).desired_rows(28);
        let changed = egui::ScrollArea::vertical().show(ui, |ui| ui.add(field).changed()).inner;
        if changed {
            let mut updated = inst.clone();
            updated.notes = notes;
            self.update_instance(updated);
        }
    }

    pub(crate) fn worlds_page(&mut self, ui: &mut egui::Ui, d: &mut Editor, inst: &Instance, p: &Palette) {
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

    pub(crate) fn screenshots_page(&mut self, ui: &mut egui::Ui, d: &mut Editor, inst: &Instance, p: &Palette) {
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
}
