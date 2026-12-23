use super::*;

impl UiApp {
    pub(super) fn page_about(&mut self, ui: &mut egui::Ui) {
        let pal = self.pal;
        px::heading(ui, "About");
        px::row(ui, pal, &format!("HDRSnap {VERSION}"), Some("Screenshots and screen recordings that handle HDR correctly."), |ui| {
            if px::button(ui, pal, "Open log").clicked() {
                let p = self.exe_dir.join("hdrsnap.log");
                unsafe {
                    ShellExecuteW(None, w!("open"), w!("notepad.exe"), &HSTRING::from(p.as_os_str()), PCWSTR::null(), SW_SHOWNORMAL);
                }
            }
            if px::button(ui, pal, "Open settings folder").clicked() {
                open_path(&self.exe_dir);
            }
        });
        let ver = self.ffmpeg_version.lock().unwrap().clone();
        match &self.ffmpeg {
            Some(p) => {
                let desc = if ver.is_empty() { p.display().to_string() } else { format!("{}\n{ver}", p.display()) };
                px::row(ui, pal, "FFmpeg", Some(&desc), |_| {});
            }
            None => px::row(ui, pal, "FFmpeg", Some("Not found, so recording is off."), |_| {}),
        }
        px::section(ui, pal, "Credits");
        px::row(ui, pal, "App icon", Some("\"camera-film\" from Pixicons (pixicons.io) by POC studio. MIT License."), |ui| {
            if px::button(ui, pal, "Website").clicked() {
                unsafe {
                    ShellExecuteW(
                        None,
                        w!("open"),
                        w!("https://www.pixicons.io/icons/camera-film"),
                        PCWSTR::null(),
                        PCWSTR::null(),
                        SW_SHOWNORMAL,
                    );
                }
            }
        });
        px::row(
            ui,
            pal,
            "Fonts",
            Some("Jersey 15 by The Soft Type Project Authors and Departure Mono by Helena Zhang. SIL Open Font License 1.1."),
            |_| {},
        );
        px::row(ui, pal, "FFmpeg", Some("Recording runs on FFmpeg (ffmpeg.org). Its license is in FFMPEG-LICENSE.txt."), |_| {});
    }
}
