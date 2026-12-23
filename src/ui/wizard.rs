use super::*;

pub(super) const STEPS: [&str; 4] = ["Hotkeys", "Folders", "Screenshots", "Recording"];

impl UiApp {
    pub(super) fn wizard_ui(&mut self, ctx: &egui::Context) {
        enum Action {
            Cancel,
            Skip,
            Finish,
            GoTo(usize),
        }
        let mut action = None;
        let pal = self.theme.base;
        let step = self.wizard.unwrap_or(0).min(STEPS.len() - 1);

        egui::SidePanel::left("wiz_steps")
            .resizable(false)
            .exact_width(180.0)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(pal.bg).inner_margin(egui::Margin::symmetric(10, 12)))
            .show(ctx, |ui| {
                for (i, name) in STEPS.iter().enumerate() {
                    if px::tab(ui, self.theme.tabs, i == step, &format!("{}  {name}", i + 1)).clicked() {
                        action = Some(Action::GoTo(i));
                    }
                    ui.add_space(2.0);
                }
                Self::sidebar_divider(ui, ctx, pal);
            });

        egui::TopBottomPanel::bottom("wiz_actions")
            .show_separator_line(true)
            .frame(egui::Frame::NONE.fill(pal.bg).inner_margin(egui::Margin::symmetric(20, 10)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if self.wizard_from_settings {
                        if px::button(ui, self.theme.buttons, "Cancel").clicked() {
                            action = Some(Action::Cancel);
                        }
                    } else if px::button(ui, self.theme.buttons, "Skip setup").on_hover_text("Keep the current settings").clicked() {
                        action = Some(Action::Skip);
                    }
                    if let Some(err) = &self.save_error {
                        ui.label(RichText::new("Save failed. Try again.").color(pal.error)).on_hover_text(err);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let last = step + 1 == STEPS.len();
                        if px::primary_button(ui, pal, if last { "Finish" } else { "Next" }).clicked() {
                            action = Some(if last { Action::Finish } else { Action::GoTo(step + 1) });
                        }
                        if step > 0 && px::button(ui, self.theme.buttons, "Back").clicked() {
                            action = Some(Action::GoTo(step - 1));
                        }
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(pal.bg).inner_margin(CONTENT_MARGIN))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().id_salt(("step", step)).auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_width(ui.available_width() - 10.0);
                    let intro = |ui: &mut egui::Ui, text: &str| {
                        ui.add(egui::Label::new(RichText::new(text).small().color(pal.weak)).wrap());
                        ui.add_space(6.0);
                    };
                    match step {
                        0 => {
                            px::heading(ui, "Welcome to HDRSnap");
                            intro(ui, "Your current hotkeys are kept. Pick a preset or another combination if you prefer. Recording hotkeys start and stop recording.");
                            self.hotkey_rows(ui);
                        }
                        1 => {
                            px::heading(ui, "Where files go");
                            intro(ui, "By default both folders sit next to HDRSnap.exe, so the app stays portable.");
                            self.folder_row(ui, "Screenshots", false);
                            self.folder_row(ui, "Recordings", true);
                            px::section(ui, pal, "Startup");
                            self.autostart_row(ui);
                        }
                        2 => {
                            px::heading(ui, "Screenshot format");
                            self.image_format_rows(ui);
                        }
                        _ => {
                            px::heading(ui, "Recording format");
                            self.video_rows(ui);
                        }
                    }
                    ui.add_space(8.0);
                });
            });

        // Editors may commit on focus loss when a navigation button is pressed.
        let Some(action) = action else { return };
        self.set_listening(None);
        match action {
            Action::GoTo(i) => self.wizard = Some(i),
            Action::Cancel => {
                self.s = self.saved.clone();
                self.save_error = None;
                self.leave_wizard(ctx);
            }
            Action::Skip | Action::Finish => {
                let draft = self.s.clone();
                if matches!(action, Action::Skip) {
                    self.s = self.saved.clone();
                }
                self.s.setup_completed = true;
                if !self.save_now() {
                    self.s = draft;
                    return;
                }
                self.finished = true;
                if self.wizard_from_settings {
                    self.leave_wizard(ctx);
                } else {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    pub(super) fn leave_wizard(&mut self, ctx: &egui::Context) {
        self.set_listening(None);
        self.wizard = None;
        self.wizard_from_settings = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(TITLE_SETTINGS.into()));
    }
}
