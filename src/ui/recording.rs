use super::*;
use hdrsnap_core::settings::{INDICATOR_POSITIONS, VIDEO_HEIGHTS};

#[derive(Clone, Copy)]
enum Number {
    Fps,
    Width,
}

impl Number {
    fn parse(self, text: &str) -> Option<u32> {
        let n = text.trim().parse().ok()?;
        match self {
            Self::Fps if (1..=240).contains(&n) => Some(n),
            Self::Width if n == 0 || (64..=7680).contains(&n) => Some(n),
            _ => None,
        }
    }

    fn edit(self, ui: &mut egui::Ui, pal: Pal, value: &mut u32) -> egui::Response {
        let (id, unit, presets, hint): (_, _, &[u32], _) = match self {
            Self::Fps => ("fps", "fps", &[24, 30, 50, 60, 120, 144], "Enter 1 to 240 fps"),
            Self::Width => ("gifwidth", "px", &[0, 480, 640, 800, 960, 1280, 1920], "Enter 64 to 7680 px or 0 for original size"),
        };
        let mut preset = None;
        px::combo_with(ui, pal, id, "Presets", 120.0, |ui| {
            for &n in presets {
                let label = if n == 0 { "Original size".into() } else { format!("{n} {unit}") };
                if ui.selectable_label(*value == n, label).clicked() {
                    preset = Some(n);
                }
            }
        });
        ui.label(unit);
        // Keep partial input such as the first digit of a width out of settings.json.
        let key = ui.make_persistent_id(("draft", id));
        let mut text = ui.data_mut(|d| d.remove_temp::<String>(key)).unwrap_or_else(|| value.to_string());
        let response = px::text_field(ui, pal, &mut text, 55.0).on_hover_text(hint);
        if let Some(n) = preset {
            *value = n;
        } else if response.lost_focus() {
            if let Some(n) = self.parse(&text) {
                *value = n;
            }
        } else if response.has_focus() {
            if self.parse(&text).is_none() {
                response.show_tooltip_text(hint);
            }
            ui.data_mut(|d| d.insert_temp(key, text));
        }
        response
    }
}

impl UiApp {
    pub(super) fn page_recording(&mut self, ui: &mut egui::Ui) {
        let pal = self.theme.base;
        px::heading(ui, "Recording");
        px::section(ui, pal, "Video");
        self.video_rows(ui);
        px::section(ui, pal, "Capture");
        px::row(ui, pal, "Full screen recording", Some("Recordings cover one monitor."), |ui| {
            let options = [("cursor_monitor".to_string(), "Monitor under the cursor"), ("primary".to_string(), "Primary monitor")];
            px::combo(ui, pal, "rectarget", &mut self.s.record_target, &options, COMBO_W);
        });
        px::row(ui, pal, "Record mouse cursor", None, |ui| {
            px::check(ui, pal, &mut self.s.record_cursor);
        });
        px::row(ui, pal, "Show border around region", Some("A frame outside the recorded area. It never appears in the video."), |ui| {
            px::check(ui, pal, &mut self.s.show_record_border);
        });
        px::row(ui, pal, "Recording indicator", Some("Show the timer, file size, resolution and frame rate."), |ui| {
            let mut position = self.s.record_indicator.as_str();
            if px::combo(ui, pal, "indicator", &mut position, &INDICATOR_POSITIONS, COMBO_W).changed() {
                self.s.record_indicator = position.into();
            }
        });
        px::nested(ui, self.s.record_indicator != "off", |ui| {
            px::row(ui, pal, "Animate indicator", Some("Play transitions when recording starts and stops."), |ui| {
                px::check(ui, pal, &mut self.s.indicator_animations);
            });
        });
        self.audio_rows(ui);
    }

    fn encoder_label(&self, id: &str) -> String {
        let p = self.probes.lock().unwrap().get(id).copied();
        let name = encoders::info(id).map(|e| e.label).unwrap_or(id);
        match p {
            Some(Probe::Checking) => format!("{name} (checking…)"),
            Some(Probe::No) => format!("{name} (not available)"),
            _ => name.to_string(),
        }
    }

    fn auto_choice(&self, c: Container) -> Option<&'static str> {
        let probes = self.probes.lock().unwrap();
        encoders::auto_candidates(c, self.max_width()).into_iter().find(|id| probes.get(id) == Some(&Probe::Yes))
    }

    pub(super) fn video_rows(&mut self, ui: &mut egui::Ui) {
        let pal = self.theme.base;
        if self.ffmpeg.is_none() {
            error_note(ui, pal, "ffmpeg.exe is missing. Extract it from the portable ZIP next to HDRSnap.exe to enable recording.");
        }
        px::row(ui, pal, "Video format", None, |ui| {
            let options = [("mp4".to_string(), "MP4"), ("webm".to_string(), "WebM"), ("gif".to_string(), "GIF (animated)")];
            px::combo(ui, pal, "vidfmt", &mut self.s.video_format, &options, COMBO_W);
        });
        let container = Container::from_setting(&self.s.video_format);
        if container == Container::Gif {
            px::row(ui, pal, "Quality", Some("Higher = more colours and smoother gradients, larger files."), |ui| {
                px::slider(ui, pal, &mut self.s.gif_quality, 1..=100, 0, "");
            });
            px::row(ui, pal, "Frame rate", Some("GIFs above 30 fps get large quickly."), |ui| {
                px::slider(ui, pal, &mut self.s.gif_fps, 1..=50, 0, "fps");
            });
            px::row(ui, pal, "Max width", Some("Wider recordings are scaled down. Use 0 for original size."), |ui| {
                Number::Width.edit(ui, pal, &mut self.s.gif_max_width);
            });
            return;
        }

        px::row(
            ui,
            pal,
            "Output resolution",
            Some("Limit video height while keeping the aspect ratio. Smaller recordings stay at their original size."),
            |ui| {
                px::combo(ui, pal, "videoheight", &mut self.s.video_max_height, &VIDEO_HEIGHTS, COMBO_W);
            },
        );
        let current = self.s.encoder_for_format().to_string();
        let auto_label = match self.auto_choice(container) {
            Some(id) => format!("Automatic: {}", encoders::info(id).map(|e| e.label).unwrap_or(id)),
            None => "Automatic (best available)".into(),
        };
        let mut chosen = current.clone();
        px::row(ui, pal, "Encoder", Some("Hardware encoders (NVENC, AMF, Quick Sync) are fastest and barely use the CPU."), |ui| {
            let sel = if chosen == "auto" { auto_label.clone() } else { self.encoder_label(&chosen) };
            px::combo_with(ui, pal, "encoder", &sel, 260.0, |ui| {
                ui.selectable_value(&mut chosen, "auto".to_string(), auto_label.as_str());
                for e in encoders::encoders_for(container) {
                    let available = self.probes.lock().unwrap().get(e.id) != Some(&Probe::No);
                    ui.add_enabled_ui(available, |ui| {
                        ui.selectable_value(&mut chosen, e.id.to_string(), self.encoder_label(e.id));
                    });
                }
            });
        });
        if let Some(info) = encoders::info(&chosen) {
            if self.max_width() > info.max_width {
                error_note(
                    ui,
                    pal,
                    &format!(
                        "{} supports up to {} px wide. For {} px output, lower the resolution or use HEVC or AV1.",
                        info.label,
                        info.max_width,
                        self.max_width()
                    ),
                );
            }
        }
        if chosen != current {
            if container == Container::Webm {
                self.s.webm_encoder = chosen;
            } else {
                self.s.mp4_encoder = chosen;
            }
        }
        px::row(ui, pal, "Quality", Some("Higher = better image, larger files."), |ui| {
            px::slider(ui, pal, &mut self.s.video_quality, 1..=100, 0, "");
        });
        px::row(ui, pal, "Frame rate", None, |ui| {
            Number::Fps.edit(ui, pal, &mut self.s.video_fps);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers, RawInput};

    #[test]
    fn edits_commit_only_complete_valid_numbers() {
        for name in PALETTES {
            for scale in [1.0, 1.25] {
                let ctx = egui::Context::default();
                px::install_fonts(&ctx);
                let theme = Theme::new(name);
                theme.apply(&ctx);
                let pal = theme.base;
                let draw = |value: &mut u32, events, focus| {
                    let mut input = RawInput {
                        events,
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(620., 120.))),
                        ..Default::default()
                    };
                    input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(scale);
                    let _ = ctx.run(input, |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            px::row(ui, pal, "Frame rate", None, |ui| {
                                let r = Number::Fps.edit(ui, pal, value);
                                assert!(ui.max_rect().contains_rect(r.rect));
                                if focus {
                                    r.request_focus();
                                }
                            });
                        });
                    });
                };
                let key = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
                let mut value = 60;
                for (text, expected) in [("241", 60), ("45", 45)] {
                    draw(&mut value, vec![], true);
                    draw(&mut value, vec![key(Key::A, Modifiers::COMMAND)], false);
                    for c in text.chars() {
                        draw(&mut value, vec![Event::Text(c.to_string())], false);
                        assert_eq!(value, 60);
                    }
                    draw(&mut value, vec![key(Key::Enter, Modifiers::NONE)], false);
                    assert_eq!(value, expected);
                }
            }
        }
    }

    #[test]
    fn custom_values_match_settings_limits() {
        for fps in [1, 45, 240] {
            assert_eq!(Number::Fps.parse(&fps.to_string()), Some(fps));
        }
        for width in [0, 64, 1234, 7680] {
            assert_eq!(Number::Width.parse(&width.to_string()), Some(width));
        }
        for invalid in ["", "0", "241", "-1"] {
            assert_eq!(Number::Fps.parse(invalid), None);
        }
        for invalid in ["", "63", "7681", "abc"] {
            assert_eq!(Number::Width.parse(invalid), None);
        }
    }
}
