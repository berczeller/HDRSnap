use super::*;

impl UiApp {
    pub(super) fn page_screenshots(&mut self, ui: &mut egui::Ui) {
        let pal = self.theme.base;
        px::heading(ui, "Screenshots");
        px::section(ui, pal, "Format");
        self.image_format_rows(ui);
        px::section(ui, pal, "Capture");
        px::row(ui, pal, "Full screen captures", None, |ui| {
            let options = [("all_monitors".to_string(), "All monitors"), ("cursor_monitor".to_string(), "Monitor under the cursor")];
            px::combo(ui, pal, "fstarget", &mut self.s.fullscreen_target, &options, COMBO_W);
        });
        px::row(ui, pal, "Include mouse cursor", None, |ui| {
            px::check(ui, pal, &mut self.s.include_cursor_screenshot);
        });
    }

    pub(super) fn image_format_rows(&mut self, ui: &mut egui::Ui) {
        let pal = self.theme.base;
        px::row(ui, pal, "Image format", None, |ui| {
            let options = [("png".to_string(), "PNG (lossless)"), ("jpg".to_string(), "JPG (smaller files)")];
            px::combo(ui, pal, "imgfmt", &mut self.s.image_format, &options, COMBO_W);
        });
        if self.s.is_jpg() {
            px::row(ui, pal, "Quality", Some("Higher = sharper image, larger files. 90+ keeps text crisp."), |ui| {
                px::slider(ui, self.theme.sliders, &mut self.s.jpg_quality, 1..=100, 0, "");
            });
        } else {
            px::row(ui, pal, "Quality", Some("PNG is always lossless. Higher = smaller files, a little slower to save."), |ui| {
                px::slider(ui, self.theme.sliders, &mut self.s.png_quality, 0..=100, 0, "");
            });
        }
    }
}
