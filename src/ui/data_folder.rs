use super::*;

impl App {
    /// Re-reads everything from the current data folder after a location change.
    pub(crate) fn reload_all(&mut self, ctx: &egui::Context) {
        self.settings = data::load_settings();
        self.accounts = data::load_accounts();
        reload(&mut self.instances);
        self.selected = None;
        self.edit = None;
        self.console.text.clear();
        net::configure(&self.settings.proxy);
        net::clear_cache();
        theme::apply(ctx, &self.settings);
        ctx.set_zoom_factor(self.settings.zoom());
        if self.settings_draft.is_some() {
            self.settings_draft = Some(self.settings.clone());
        }
    }

    pub(crate) fn location_ready(&mut self, ctx: &egui::Context) {
        self.location_error = None;
        data::ensure_dirs();
        data::migrate_instance_folders();
        self.reload_all(ctx);
    }

    /// Starts a validated data-folder change on a worker thread.
    pub(crate) fn begin_location_change(&mut self, target: Option<PathBuf>, move_existing: bool) {
        let from = data::launcher_dir();
        let to = target.clone().unwrap_or_else(location::default_dir);
        if let Err(e) = location::validate_target(&from, &to, move_existing, self.is_busy()) {
            self.alert = Some(e);
            return;
        }
        self.location_confirm = None;
        self.location_busy = true;
        let ctx = self.ctx.clone();
        self.spawn(move || {
            let result = location::change_location(target, move_existing, false);
            Box::new(move |app: &mut App| {
                app.location_busy = false;
                match result {
                    Ok(leftovers) => {
                        app.reload_all(&ctx);
                        let mut msg = format!("Data folder is now {}.", data::launcher_dir().display());
                        if !leftovers.is_empty() {
                            msg.push_str(&format!(
                                " Could not remove old {}; your new data is safe and the old items were left behind.",
                                leftovers.join(", ")
                            ));
                        }
                        app.alert = Some(msg);
                    }
                    Err(e) => app.alert = Some(format!("Could not change data folder: {e}")),
                }
            })
        });
    }
}
