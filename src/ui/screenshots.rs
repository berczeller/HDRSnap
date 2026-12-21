use super::*;
impl UiApp {
    pub(super) fn page_screenshots(&mut self, ui: &mut egui::Ui) {
        section(ui, "Format");
        self.image_format_rows(ui);
        section(ui, "Capture");
        row(ui, "Full screen captures", "", |ui| {
            combo(
                ui,
                "fstarget",
                &mut self.s.fullscreen_target,
                &[("all_monitors".to_string(), "All monitors"), ("cursor_monitor".to_string(), "Monitor under the cursor")],
            );
        });
        row(ui, "Include mouse cursor", "", |ui| {
            toggle(ui, &mut self.s.include_cursor_screenshot);
        });
    }
}
