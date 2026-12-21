use super::*;
impl UiApp {
    pub(super) fn page_general(&mut self, ui: &mut egui::Ui) {
        section(ui, "Output");
        self.folder_row(ui, "Screenshots folder", false);
        self.folder_row(ui, "Recordings folder", true);
        row(ui, "Screenshot file name", "Saved as <name>_YYYY-MM-DD_HH-MM-SS", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.s.filename_prefix).desired_width(200.0));
        });
        row(ui, "Recording file name", "", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.s.video_filename_prefix).desired_width(200.0));
        });
        section(ui, "Behaviour");
        row(ui, "Copy screenshots to clipboard", "", |ui| {
            toggle(ui, &mut self.s.copy_to_clipboard);
        });
        row(ui, "Show notifications", "", |ui| {
            toggle(ui, &mut self.s.show_notification);
        });
        row(ui, "Start with Windows", "Starts HDRSnap in the tray when you sign in. Also in the tray menu. If you switch it off in Task Manager > Startup apps, this follows.", |ui| {
            toggle(ui, &mut self.s.start_with_windows);
        });
        section(ui, "Setup");
        row(ui, "Setup wizard", "Walk through hotkeys, folders and formats again.", |ui| {
            if ui.button("Run setup wizard…").clicked() {
                self.wizard = Some(0);
                self.wizard_from_settings = true;
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Title(TITLE_SETUP.into()));
            }
        });
    }
}
