use super::*;
impl UiApp {
    pub(super) fn page_recording(&mut self, ui: &mut egui::Ui) {
        section(ui, "Video");
        self.video_rows(ui);
        section(ui, "Capture");
        row(ui, "Full screen recording", "Recordings cover one monitor.", |ui| {
            combo(
                ui,
                "rectarget",
                &mut self.s.record_target,
                &[("cursor_monitor".to_string(), "Monitor under the cursor"), ("primary".to_string(), "Primary monitor")],
            );
        });
        row(ui, "Record mouse cursor", "", |ui| {
            toggle(ui, &mut self.s.record_cursor);
        });
        row(ui, "Show border around region", "Red frame outside the recorded area. It never appears in the video.", |ui| {
            toggle(ui, &mut self.s.show_record_border);
        });
        self.audio_rows(ui);
    }
}
