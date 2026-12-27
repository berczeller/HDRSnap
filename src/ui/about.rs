use super::*;

fn font_license(name: &str) -> Option<&'static str> {
    let sections = include_str!("../../THIRD_PARTY_NOTICES.md").split("\n### ");
    let section = sections.skip(1).find(|s| s.lines().next() == Some(name))?;
    let (_, body) = section.split_once("```")?;
    let (license, _) = body.split_once("```")?;
    Some(license.trim())
}

impl UiApp {
    pub(super) fn page_about(&mut self, ui: &mut egui::Ui) {
        let pal = self.theme.base;
        px::heading(ui, "About");
        px::card(ui, pal, |ui| {
            ui.label(RichText::new(format!("HDRSnap {VERSION}")).font(px::title_font(24.0)));
            ui.label("HDR-aware screenshots and screen recordings for Windows.");
            ui.label("Made by Tom Berczeller.");
            ui.hyperlink("https://github.com/berczeller/HDRSnap");
        });
        px::card(ui, pal, |ui| {
            let credit = |s: &str| RichText::new(s).small().color(pal.weak);
            ui.label("Released under the MIT License.");
            let link = |s: &str| RichText::new(s).small().color(pal.accent);
            ui.scope(|ui| {
                ui.spacing_mut().interact_size.y = ui.text_style_height(&egui::TextStyle::Small);
                ui.horizontal_wrapped(|ui| {
                    ui.label(credit("Camera icon from"));
                    ui.hyperlink_to(link("Pixicons"), "https://www.pixicons.io/icons/camera-film");
                    ui.label(credit("by POC studio (MIT)."));
                });
                ui.label(credit("Jersey 15 and Departure Mono fonts (SIL Open Font License 1.1)."));
                ui.horizontal_wrapped(|ui| {
                    ui.label(credit("Recording uses"));
                    ui.hyperlink_to(link("FFmpeg"), "https://ffmpeg.org/");
                    ui.label(credit("(GPL v3). See FFMPEG-LICENSE.txt."));
                });
            });
            for name in ["Jersey 15", "Departure Mono"] {
                ui.collapsing(format!("{name} licence"), |ui| {
                    let license = font_license(name).unwrap_or("See THIRD_PARTY_NOTICES.md for the full licence.");
                    ui.add(egui::Label::new(RichText::new(license).small()).wrap());
                });
            }
        });

        self.updates_section(ui);

        px::section(ui, pal, "Diagnostics");
        px::card(ui, pal, |ui| {
            ui.horizontal_wrapped(|ui| {
                if px::button(ui, self.theme.buttons, "Open log").clicked() {
                    let p = self.exe_dir.join("hdrsnap.log");
                    unsafe {
                        ShellExecuteW(None, w!("open"), w!("notepad.exe"), &HSTRING::from(p.as_os_str()), PCWSTR::null(), SW_SHOWNORMAL);
                    }
                }
                if px::button(ui, self.theme.buttons, "Open settings folder").clicked() {
                    open_path(&self.exe_dir);
                }
            });
            if let Some(path) = &self.ffmpeg {
                ui.collapsing("FFmpeg details", |ui| {
                    let version = self.ffmpeg_version.lock().unwrap().clone();
                    for line in [path.display().to_string(), version] {
                        if !line.is_empty() {
                            ui.add(egui::Label::new(RichText::new(line).small().color(pal.weak)).wrap());
                        }
                    }
                });
            } else {
                error_note(ui, pal, "FFmpeg not found. Recording is unavailable.");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::font_license;

    #[test]
    fn embedded_notices_supply_each_complete_font_license() {
        for (name, author) in [("Jersey 15", "The Soft Type Project Authors"), ("Departure Mono", "Helena Zhang")] {
            let license = font_license(name).unwrap();
            assert!(license.lines().next().unwrap().contains(author));
            assert!(license.contains("SIL OPEN FONT LICENSE Version 1.1"));
            assert!(license.ends_with("OTHER DEALINGS IN THE FONT SOFTWARE."));
        }
        assert!(font_license("Missing").is_none());
    }
}
