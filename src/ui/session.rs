use super::*;

/// Only lays out the visible lines, so long logs stay fast.
pub(crate) fn log_view(ui: &mut egui::Ui, text: &str, height: f32, p: &Palette) {
    let lines: Vec<&str> = text.lines().collect();
    let row = ui.text_style_height(&egui::TextStyle::Monospace);
    egui::ScrollArea::both().max_height(height).auto_shrink([false, false]).stick_to_bottom(true).show_rows(
        ui,
        row,
        lines.len(),
        |ui, range| {
            for line in &lines[range] {
                let color = if line.contains("ERROR") || line.contains("Exception") || line.contains("Caused by") {
                    p.danger
                } else if line.contains("WARN") {
                    p.warn
                } else {
                    p.text
                };
                ui.add(egui::Label::new(RichText::new(*line).monospace().color(color)).extend());
            }
        },
    );
}

impl App {
    pub(crate) fn show_console(&mut self, title: &str) {
        self.console.open = true;
        self.console.title = format!("GreenLauncher Console - {title}");
        self.focus_window("console");
    }

    pub(crate) fn launch(&mut self, id: &str) {
        let Some(inst) = self.instance(id).cloned() else { return };
        if matches!(self.updates.state, UpdateState::Installing(_)) {
            self.alert = Some("Wait for the update to finish.".into());
            return;
        }
        if self.running.contains_key(id) {
            self.alert = Some("Instance is already running.".into());
            return;
        }
        let wanted = self.accounts.iter().find(|a| a.username == inst.overrides.account);
        let Some(account) = wanted.or_else(|| self.accounts.first()).cloned() else {
            self.alert = Some("No account configured. Add an account first.".into());
            self.open_settings(Section::Accounts);
            return;
        };
        let slot: ChildSlot = Arc::default();
        self.running.insert(inst.id.clone(), slot.clone());
        let settings = self.settings.for_instance(&inst.overrides);
        if settings.show_console_on_launch {
            self.show_console(&inst.name);
        }
        self.sessions.insert(inst.id.clone(), settings.clone());
        let (tx, ctx) = (self.events_tx.clone(), self.ctx.clone());
        std::thread::spawn(move || launch::run(inst, account, settings, slot, tx, move || ctx.request_repaint()));
    }

    pub(crate) fn kill(&mut self, id: &str) {
        if let Some(slot) = self.running.get(id) {
            if let Some(child) = slot.lock().unwrap().as_mut() {
                let _ = child.kill();
            }
        }
    }

    pub(crate) fn handle_events(&mut self) {
        while let Ok(job) = self.jobs.try_recv() {
            job(self);
        }
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Log(line) => {
                    let text = &mut self.console.text;
                    text.push_str(&line);
                    text.push('\n');
                    // Keep the console responsive; the full log is written to disk.
                    if text.len() > 300_000 {
                        let mut cut = text.len() - 200_000;
                        while !text.is_char_boundary(cut) {
                            cut += 1;
                        }
                        text.drain(..cut);
                    }
                }
                Event::Status(s) => self.console.status = s,
                Event::Started(id) => {
                    if self.sessions.get(&id).is_some_and(|s| s.minimize_on_launch) {
                        self.ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Minimized(true));
                    }
                    self.started.insert(id, true);
                    self.console.status = "Game running".into();
                }
                Event::Exited { id, name, code } => {
                    self.running.remove(&id);
                    self.started.remove(&id);
                    reload(&mut self.instances);
                    self.console.status = if code == 0 { "Idle".into() } else { "Game crashed".into() };
                    let crashed = code != 0;
                    let session = self.sessions.remove(&id).unwrap_or_else(|| self.settings.clone());
                    if session.minimize_on_launch && self.running.is_empty() {
                        self.ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Minimized(false));
                    }
                    if crashed && session.show_console_on_crash {
                        self.show_console(&format!("{name} (crashed, exit code {code})"));
                    }
                    if session.close_on_quit && self.running.is_empty() {
                        self.ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
                    } else if crashed {
                        self.alert = Some(format!("Minecraft crashed (exit code {code}). Check the console window for details."));
                    }
                }
                Event::Failed { id, name, error } => {
                    self.sessions.remove(&id);
                    self.running.remove(&id);
                    self.started.remove(&id);
                    self.console.status = "Launch failed".into();
                    self.show_console(&format!("{name} (launch failed)"));
                    self.alert = Some(format!("Launch failed: {error}"));
                }
            }
        }
    }

    pub(crate) fn console_window(&mut self, ctx: &egui::Context) {
        if !self.console.open {
            return;
        }
        let p = theme::palette();
        let builder = egui::ViewportBuilder::default().with_icon(crate::app_icon()).with_title(self.console.title.clone()).with_inner_size([760.0, 520.0]);
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("console"), builder, |ctx, _| {
            egui::TopBottomPanel::top("console-bar").show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Copy").clicked() {
                        ui.ctx().copy_text(self.console.text.clone());
                        self.console.status = "Copied to clipboard".into();
                    }
                    if ui.button("Save...").clicked() {
                        if let Some(path) = rfd::FileDialog::new().set_file_name("greenlauncher.log").save_file() {
                            self.console.status = match std::fs::write(&path, &self.console.text) {
                                Ok(()) => format!("Saved to {}", path.display()),
                                Err(e) => format!("Save failed: {e}"),
                            };
                        }
                    }
                    if ui.button("Upload (mclo.gs)").clicked() {
                        self.console.status = "Uploading...".into();
                        let text = self.console.text.clone();
                        self.spawn(move || {
                            let result = net::post_form("https://api.mclo.gs/1/log", &[("content", &text)]).and_then(|body| {
                                let json: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
                                json["url"].as_str().map(str::to_string).ok_or(body.clone())
                            });
                            Box::new(move |app: &mut App| match result {
                                Ok(url) => {
                                    app.ctx.copy_text(url.clone());
                                    app.console.status = format!("Uploaded: {url} (copied)");
                                }
                                Err(e) => app.console.status = format!("Upload failed: {e}"),
                            })
                        });
                    }
                    if ui.button("Clear").clicked() {
                        self.console.text.clear();
                    }
                    ui.label(&self.console.status);
                });
            });
            egui::CentralPanel::default().show(ctx, |ui| {
                let height = ui.available_height();
                log_view(ui, &self.console.text, height, &p);
            });
            self.alert_dialog(ctx);
            if ctx.input(|i| i.viewport().close_requested()) {
                self.console.open = false;
            }
        });
    }
}
