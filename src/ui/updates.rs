//! Asking about a newer release and installing it with one click.

use super::App;
use crate::theme;
use crate::update::{self, Release};
use eframe::egui::{self, RichText};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Installing(Arc<Mutex<f32>>),
    Failed(String),
}

#[derive(Default)]
pub struct Updates {
    pub state: UpdateState,
    /// True while the "new version" question is on screen.
    pub prompt: bool,
    /// Why the last attempt to install failed.
    error: Option<String>,
}

impl App {
    /// A check the user asked for also reports failures and ignores "skip".
    pub(super) fn check_for_updates(&mut self, manual: bool) {
        self.updates.state = UpdateState::Checking;
        self.spawn(move || {
            let result = update::check(manual);
            Box::new(move |app: &mut App| {
                app.updates.state = match result {
                    Ok(Some(release)) => {
                        app.updates.prompt = manual || app.settings.skipped_version != release.version;
                        UpdateState::Available(release)
                    }
                    Ok(None) => UpdateState::UpToDate,
                    Err(e) if manual => UpdateState::Failed(format!("Could not check for updates: {e}")),
                    // Being offline at startup is not worth a message.
                    Err(_) => UpdateState::Idle,
                }
            })
        });
    }

    fn install_update(&mut self, release: Release) {
        if self.is_busy() || self.settings_draft.as_ref().is_some_and(|s| *s != self.settings) {
            self.updates.error = Some("Close running games and downloads, and save your settings first.".into());
            return;
        }
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(e) => {
                self.updates.error = Some(e.to_string());
                return;
            }
        };
        let progress = Arc::new(Mutex::new(0.0));
        self.updates.error = None;
        self.updates.state = UpdateState::Installing(progress.clone());
        let ctx = self.ctx.clone();
        self.spawn(move || {
            let report = |p: f32| {
                *progress.lock().unwrap() = p;
                ctx.request_repaint();
            };
            let result = update::install(&release, &exe, &report)
                .and_then(|()| std::process::Command::new(&exe).spawn().map(|_| ()).map_err(|e| format!("Updated, but could not restart: {e}")));
            Box::new(move |app: &mut App| match result {
                Ok(()) => {
                    app.updates.prompt = false;
                    app.updates.state = UpdateState::Idle;
                    app.ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
                }
                Err(e) => {
                    app.updates.error = Some(e);
                    app.updates.state = UpdateState::Available(release);
                }
            })
        });
    }

    /// True while a newer release is known and not yet installed.
    pub(super) fn update_waiting(&self) -> bool {
        matches!(self.updates.state, UpdateState::Available(_) | UpdateState::Installing(_))
    }

    /// The strip above the status bar. It stays until the launcher is up to date,
    /// even after the question was dismissed.
    pub(super) fn update_bar(&mut self, ui: &mut egui::Ui, p: &crate::theme::Palette) {
        let (release, progress) = match &self.updates.state {
            UpdateState::Available(release) => (Some(release.clone()), None),
            UpdateState::Installing(progress) => (None, Some(*progress.lock().unwrap())),
            _ => return,
        };
        ui.horizontal(|ui| {
            if let Some(release) = release {
                let text = format!("GreenLauncher {} is available. You have {}.", release.version, update::CURRENT);
                ui.label(RichText::new(text).color(p.accent).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let button = egui::Button::new(RichText::new("Update now").color(p.ink).strong()).fill(p.accent);
                    if ui.add(button).clicked() {
                        // The question box shows progress and anything that stops the update.
                        self.updates.prompt = true;
                        self.install_update(release);
                    }
                });
            } else if let Some(progress) = progress {
                ui.label("Downloading the update...");
                ui.add(egui::ProgressBar::new(progress).show_percentage().fill(p.accent));
            }
        });
    }

    pub(super) fn update_prompt(&mut self, ctx: &egui::Context) {
        if !self.updates.prompt {
            return;
        }
        let p = theme::palette();
        let (release, progress) = match &self.updates.state {
            UpdateState::Available(release) => (Some(release.clone()), None),
            UpdateState::Installing(progress) => (None, Some(*progress.lock().unwrap())),
            _ => return,
        };
        let (mut now, mut later, mut skip) = (false, false, false);
        super::modal("Update available", [420.0, 150.0]).default_pos([500.0, 300.0]).order(egui::Order::Foreground).show(ctx, |ui| {
            if let Some(release) = &release {
                ui.label(format!("GreenLauncher {} is available. You have {}.", release.version, update::CURRENT));
                ui.label(RichText::new("The launcher downloads it and restarts. Your instances are not touched.").color(p.muted).small());
                if let Some(e) = &self.updates.error {
                    ui.label(RichText::new(e).color(p.danger));
                }
                ui.horizontal(|ui| {
                    now = ui.add(egui::Button::new(RichText::new("Update now").color(p.ink).strong()).fill(p.accent)).clicked();
                    later = ui.button("Later").clicked();
                    skip = ui.button("Skip this version").clicked();
                });
            } else if let Some(progress) = progress {
                ui.label("Downloading the update...");
                ui.add(egui::ProgressBar::new(progress).show_percentage().fill(p.accent));
            }
        });
        let Some(release) = release else { return };
        if now {
            self.install_update(release);
        } else if later {
            self.updates.prompt = false;
        } else if skip {
            self.updates.prompt = false;
            self.settings.skipped_version = release.version.clone();
            if let Some(draft) = &mut self.settings_draft {
                draft.skipped_version = release.version;
            }
            if let Err(e) = crate::data::save_settings(&self.settings) {
                self.alert = Some(format!("Failed saving settings: {e}"));
            }
        }
    }
}
