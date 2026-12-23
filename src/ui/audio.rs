use super::*;

impl UiApp {
    pub(super) fn audio_rows(&mut self, ui: &mut egui::Ui) {
        let pal = self.theme.base;
        px::section(ui, pal, "Audio");
        let gif = Container::from_setting(&self.s.video_format) == Container::Gif;
        if gif {
            ui.label(RichText::new("GIFs have no sound. Pick MP4 or WebM to record audio.").small().color(pal.weak));
            ui.add_space(4.0);
        }
        ui.add_enabled_ui(!gif, |ui| {
            px::row(ui, pal, "Record system audio", Some("Everything the PC plays through the default output device."), |ui| {
                px::check(ui, pal, &mut self.s.record_system_audio);
            });
            px::row(ui, pal, "Record microphone", None, |ui| {
                px::check(ui, pal, &mut self.s.record_microphone);
            });
            px::nested(ui, self.s.record_microphone, |ui| {
                px::row(ui, pal, "Microphone", None, |ui| {
                    if self.mic_scan.is_some() {
                        ui.label(RichText::new("Finding microphones…").color(pal.weak));
                        return;
                    }
                    let name = |id: &str| self.mics.iter().find(|(i, _)| i == id).map(|(_, n)| n.clone());
                    let sel = if self.s.microphone_device.is_empty() {
                        "Windows default".to_string()
                    } else {
                        name(&self.s.microphone_device).unwrap_or_else(|| "Windows default (yours isn't connected)".into())
                    };
                    px::combo_with(ui, pal, "mic", &sel, 260.0, |ui| {
                        ui.selectable_value(&mut self.s.microphone_device, String::new(), "Windows default");
                        for (id, n) in &self.mics {
                            ui.selectable_value(&mut self.s.microphone_device, id.clone(), n);
                        }
                    });
                });
            });
            let both = self.s.record_system_audio && self.s.record_microphone;
            px::nested(ui, both, |ui| {
                px::row(
                    ui,
                    pal,
                    "Audio tracks",
                    Some("Separate tracks let an editor adjust system audio and microphone on their own. Most players only play the first track."),
                    |ui| {
                        let options = [("mixed".to_string(), "Mixed into one track"), ("separate".to_string(), "Separate tracks")];
                        px::combo(ui, pal, "audiotracks", &mut self.s.audio_tracks, &options, COMBO_W);
                    },
                );
            });
        });
    }
}
