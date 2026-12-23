use super::*;

impl UiApp {
    pub(super) fn page_hdr(&mut self, ui: &mut egui::Ui) {
        let pal = self.theme.base;
        px::heading(ui, "HDR");
        px::section(ui, pal, "HDR to SDR");
        px::row(ui, pal, "Highlight handling", Some("Applies to screenshots and recordings from HDR monitors."), |ui| {
            let options = [("auto".to_string(), "Smooth roll-off"), ("clip".to_string(), "Clip at SDR white")];
            px::combo(ui, pal, "tm", &mut self.s.tonemap_mode, &options, COMBO_W);
        });
        px::nested(ui, self.s.tonemap_mode != "clip", |ui| {
            px::row(
                ui,
                pal,
                "Roll-off start",
                Some("Lower keeps more highlight detail but dims whites in HDR scenes. Desktop-only captures never change."),
                |ui| {
                    px::slider(ui, self.theme.sliders, &mut self.s.tonemap_knee, 0.5..=0.98, 2, "");
                },
            );
            px::row(ui, pal, "Highlight whitening", Some("How much the brightest highlights fade towards white."), |ui| {
                px::slider(ui, self.theme.sliders, &mut self.s.highlight_desaturation, 0.0..=1.0, 2, "");
            });
        });

        px::section(ui, pal, "Displays");
        for m in &self.monitors {
            let desc = if m.hdr {
                format!("{}×{} · SDR content {:.0} nits · peak {:.0} nits", m.w, m.h, m.sdr_nits, m.peak)
            } else {
                format!("{}×{}", m.w, m.h)
            };
            px::row(ui, pal, &m.name, Some(&desc), |ui| {
                let (text, color) = if m.hdr { ("HDR", self.theme.accent_text) } else { ("SDR", pal.weak) };
                ui.label(RichText::new(text).font(px::title_font(20.0)).color(color));
            });
        }

        px::section(ui, pal, "Diagnostics");
        px::row(
            ui,
            pal,
            "Save raw HDR frame (.exr)",
            Some("Saves every captured HDR monitor in full, even for a small selection."),
            |ui| {
                px::check(ui, pal, &mut self.s.save_raw_hdr_exr);
            },
        );
        px::row(ui, pal, "GPU self test", Some("Checks the recording tone mapper against the screenshot one."), |ui| {
            if px::button(ui, self.theme.buttons, "Run").clicked() {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).arg("--selftest-gpu").spawn();
                }
            }
        });
    }
}
