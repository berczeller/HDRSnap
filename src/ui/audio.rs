use super::*;
impl UiApp {
    pub(super) fn audio_rows(&mut self, ui: &mut egui::Ui) {
        section(ui, "Audio");
        if Container::from_setting(&self.s.video_format) == Container::Gif {
            ui.label(RichText::new("GIFs have no sound. Pick MP4 or WebM to record audio.").weak());
            return;
        }
        row(ui, "Record system audio", "Everything the PC plays through the default output device.", |ui| {
            toggle(ui, &mut self.s.record_system_audio);
        });
        row(ui, "Record microphone", "", |ui| {
            toggle(ui, &mut self.s.record_microphone);
        });
        if self.s.record_microphone {
            row(ui, "Microphone", "", |ui| {
                if self.mic_scan.is_some() {
                    ui.label("Finding microphones...");
                    return;
                }
                let name = |id: &str| self.mics.iter().find(|(i, _)| i == id).map(|(_, n)| n.clone());
                let sel = if self.s.microphone_device.is_empty() {
                    "Windows default".to_string()
                } else {
                    name(&self.s.microphone_device).unwrap_or_else(|| "(not connected) Windows default".into())
                };
                egui::ComboBox::from_id_salt("mic").width(320.0).selected_text(sel).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.s.microphone_device, String::new(), "Windows default");
                    for (id, n) in &self.mics {
                        ui.selectable_value(&mut self.s.microphone_device, id.clone(), n);
                    }
                });
            });
        }
        if self.s.record_system_audio && self.s.record_microphone {
            row(
                ui,
                "Audio tracks",
                "Separate tracks keep system audio and microphone apart inside the video, so an editor can adjust each one. Most players only play the first track (system audio).",
                |ui| {
                    combo(
                        ui,
                        "audiotracks",
                        &mut self.s.audio_tracks,
                        &[("mixed".to_string(), "Mixed into one track"), ("separate".to_string(), "Separate tracks")],
                    );
                },
            );
        }
    }
}
