use super::*;
use crate::win::{
    install,
    update::{self, Release},
};
use std::thread::JoinHandle;
use tempfile::TempDir;

#[derive(Default)]
pub(super) enum State {
    #[default]
    Idle,
    Checking(JoinHandle<Result<Option<Release>, String>>),
    Current,
    Available(Release),
    Downloading(JoinHandle<Result<TempDir, String>>),
    Ready(TempDir, Instant),
    Failed(String),
    Restarting,
}

impl UiApp {
    pub(super) fn page_updates(&mut self, ui: &mut egui::Ui) {
        let pal = self.pal;
        px::heading(ui, "Updates");
        px::row(
            ui,
            pal,
            "Check automatically",
            Some("Check GitHub a minute after startup and every six hours. You choose when to install."),
            |ui| {
                px::check(ui, pal, &mut self.s.check_updates);
            },
        );
        let busy = matches!(self.updates, State::Checking(_) | State::Downloading(_) | State::Ready(..) | State::Restarting);
        px::row(ui, pal, "Current version", Some(&format!("HDRSnap {VERSION}")), |ui| {
            if ui.add_enabled_ui(!busy, |ui| px::button(ui, pal, "Check now")).inner.clicked() {
                self.start_check();
            }
        });
        match &self.updates {
            State::Idle if self.s.check_updates => self.start_check(),
            State::Idle => {}
            State::Failed(msg) => error_note(ui, pal, msg),
            State::Checking(_) => {
                ui.label("Checking GitHub for updates...");
            }
            State::Current => {
                ui.label("You're up to date.");
            }
            State::Available(release) => {
                let mut install = false;
                px::row(
                    ui,
                    pal,
                    &format!("HDRSnap {} is available", release.version),
                    Some("Downloads the portable ZIP, verifies it and restarts HDRSnap when capture is idle."),
                    |ui| {
                        install = px::primary_button(ui, pal, "Install and restart").clicked();
                    },
                );
                ui.hyperlink_to("Release notes", release.page());
                if install {
                    let release = release.clone();
                    let dir = self.exe_dir.clone();
                    self.updates = State::Downloading(std::thread::spawn(move || update::prepare(&release, &dir)));
                }
            }
            State::Downloading(_) => {
                ui.label("Downloading and verifying the portable ZIP...");
            }
            State::Ready(..) => {
                px::row(ui, pal, "Update verified", Some("Waiting for active captures and recordings to finish."), |ui| {
                    if px::button(ui, pal, "Cancel").clicked() {
                        self.updates = State::Idle;
                    }
                });
            }
            State::Restarting => {
                ui.label("Restarting HDRSnap...");
            }
        }
        if matches!(self.updates, State::Checking(_) | State::Downloading(_)) {
            ui.ctx().request_repaint_after(Duration::from_millis(150));
        }
    }

    fn start_check(&mut self) {
        self.updates = State::Checking(std::thread::spawn(update::check));
    }

    pub(super) fn poll_update(&mut self, ctx: &egui::Context) {
        use State::*;
        let previous = std::mem::take(&mut self.updates);
        self.updates = match previous {
            Checking(job) if job.is_finished() => match job.join() {
                Ok(Ok(Some(r))) => Available(r),
                Ok(Ok(None)) => Current,
                Ok(Err(e)) => Failed(format!("Could not check for updates. {e}")),
                Err(_) => Failed("Update check stopped unexpectedly.".into()),
            },
            Downloading(job) if job.is_finished() => match job.join() {
                Ok(Ok(stage)) => Ready(stage, Instant::now()),
                Ok(Err(e)) => Failed(format!("Could not prepare the update. {e}")),
                Err(_) => Failed("Download stopped unexpectedly.".into()),
            },
            Ready(stage, when) if Instant::now() >= when && self.wizard.is_none() => {
                if self.s != self.saved && !self.save_now() {
                    Failed("Save your settings before updating.".into())
                } else {
                    match install::try_apply(&self.exe_dir, stage.path()) {
                        Ok(false) => Ready(stage, Instant::now() + Duration::from_secs(1)),
                        Err(e) => Failed(format!("Update failed. {e}")),
                        Ok(true) => {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            Restarting
                        }
                    }
                }
            }
            other => other,
        };
        if matches!(self.updates, Checking(_) | Downloading(_) | Ready(..)) {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }
}
