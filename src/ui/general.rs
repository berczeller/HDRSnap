use super::*;

impl UiApp {
    pub(super) fn page_general(&mut self, ui: &mut egui::Ui) {
        let pal = self.theme.base;
        px::heading(ui, "General");
        px::section(ui, pal, "Look");
        px::card(ui, pal, |ui| {
            let options: Vec<(String, &str, Colors)> = PALETTES
                .iter()
                .map(|n| (n.to_string(), if *n == "Windows" { "Use Windows colours" } else { *n }, palette_colors(n)))
                .collect();
            px::palette_picker(ui, pal, &mut self.s.palette, &options);
        });
        px::section(ui, pal, "Output");
        self.folder_row(ui, "Screenshots folder", false);
        self.folder_row(ui, "Recordings folder", true);
        px::section(ui, pal, "Behaviour");
        px::row(ui, pal, "Copy screenshots to clipboard", None, |ui| {
            px::check(ui, pal, &mut self.s.copy_to_clipboard);
        });
        px::row(ui, pal, "Show notifications", None, |ui| {
            px::check(ui, pal, &mut self.s.show_notification);
        });
        self.autostart_row(ui);
        px::row(
            ui,
            pal,
            "Show in the desktop menu",
            Some("Right-click an empty spot on the desktop. In Windows 11 it may be under Show more options."),
            |ui| {
                px::check(ui, pal, &mut self.s.desktop_menu);
            },
        );
        px::section(ui, pal, "Setup");
        px::row(ui, pal, "Setup wizard", Some("Walk through the shortcut, folders and formats again."), |ui| {
            if px::button(ui, self.theme.buttons, "Run setup wizard…").clicked() {
                self.set_listening(false);
                self.wizard = Some(0);
                self.wizard_from_settings = true;
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Title(TITLE_SETUP.into()));
            }
        });
    }

    pub(super) fn autostart_row(&mut self, ui: &mut egui::Ui) {
        let pal = self.theme.base;
        px::row(
            ui,
            pal,
            "Start with Windows",
            Some("Starts HDRSnap in the tray when you sign in. Switching it off in Task Manager > Startup apps turns this off too."),
            |ui| {
                px::check(ui, pal, &mut self.s.start_with_windows);
            },
        );
    }

    pub(super) fn folder_row(&mut self, ui: &mut egui::Ui, label: &str, video: bool) {
        let pal = self.theme.base;
        let resolved = if video { util::recordings_dir(&self.s, &self.exe_dir) } else { util::screenshots_dir(&self.s, &self.exe_dir) };
        let path = resolved.display().to_string();
        // Controls are added right to left.
        px::row(ui, pal, label, Some(&path), |ui| {
            if px::button(ui, self.theme.buttons, "Reset")
                .on_hover_text(if video { "Use your Videos folder" } else { "Use your Pictures folder" })
                .clicked()
            {
                if video {
                    self.s.video_output_folder.clear();
                } else {
                    self.s.output_folder.clear();
                }
            }
            if px::button(ui, self.theme.buttons, "Open").clicked() {
                open_path(&resolved);
            }
            if px::button(ui, self.theme.buttons, "Browse…").clicked() {
                if let Some(p) = pick_folder(&resolved) {
                    let v = p.display().to_string();
                    if video {
                        self.s.video_output_folder = v;
                    } else {
                        self.s.output_folder = v;
                    }
                }
            }
        });
    }
}
