use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum HkField {
    Full,
    Region,
    RecFull,
    RecRegion,
}

impl HkField {
    pub(super) const ALL: [HkField; 4] = [HkField::Region, HkField::Full, HkField::RecRegion, HkField::RecFull];

    fn label(self) -> &'static str {
        match self {
            HkField::Full => "Capture full screen",
            HkField::Region => "Capture region",
            HkField::RecFull => "Record full screen",
            HkField::RecRegion => "Record region",
        }
    }

    fn get(self, s: &mut Settings) -> &mut String {
        match self {
            HkField::Full => &mut s.hotkey_fullscreen,
            HkField::Region => &mut s.hotkey_region,
            HkField::RecFull => &mut s.hotkey_record_fullscreen,
            HkField::RecRegion => &mut s.hotkey_record_region,
        }
    }

    fn index(self) -> usize {
        HkField::ALL.iter().position(|f| *f == self).unwrap_or(0)
    }

    /// Common alternatives offered in the dropdown (every preset's key for
    /// this action, plus a few extras).
    fn choices(self) -> Vec<&'static str> {
        let mut v: Vec<&'static str> = HK_PRESETS.iter().map(|p| p.keys[self.index()]).collect();
        v.extend_from_slice(match self {
            HkField::Region => &["Alt+Shift+F12"][..],
            HkField::Full => &["Alt+F12"][..],
            HkField::RecRegion => &["Ctrl+Alt+Shift+R"][..],
            HkField::RecFull => &["Ctrl+Alt+Shift+F"][..],
        });
        let mut seen = Vec::new();
        v.retain(|k| {
            let new = !seen.contains(k);
            seen.push(*k);
            new
        });
        v
    }
}

/// Ready-made hotkey sets. Order of `keys`: region, full screen,
/// record region, record full screen (same as `HkField::ALL`).
struct HkPreset {
    name: &'static str,
    keys: [&'static str; 4],
}

const HK_PRESETS: &[HkPreset] = &[
    HkPreset { name: "HDRSnap (F12)", keys: ["Ctrl+Alt+F12", "Ctrl+F12", "Ctrl+Alt+Shift+F12", "Ctrl+Shift+F12"] },
    HkPreset {
        name: "ShareX style (Print Screen = full screen)",
        keys: ["Ctrl+PrintScreen", "PrintScreen", "Shift+PrintScreen", "Ctrl+Shift+PrintScreen"],
    },
    HkPreset {
        name: "Snipping Tool style (Print Screen = region)",
        keys: ["PrintScreen", "Ctrl+PrintScreen", "Shift+PrintScreen", "Ctrl+Shift+PrintScreen"],
    },
];

/// Same key combination (ignores spelling differences like "PrtSc").
fn same_hotkey(a: &str, b: &str) -> bool {
    match (hotkey::parse(a), hotkey::parse(b)) {
        (Some(x), Some(y)) => x == y,
        _ => a.trim().is_empty() && b.trim().is_empty(),
    }
}

fn pretty(k: &str) -> String {
    hotkey::parse(k).map(hotkey::format).unwrap_or_else(|| k.to_string())
}

fn key_name(k: egui::Key) -> Option<String> {
    use egui::Key::*;
    let s = match k {
        ArrowUp => "Up".into(),
        ArrowDown => "Down".into(),
        ArrowLeft => "Left".into(),
        ArrowRight => "Right".into(),
        Num0 | Num1 | Num2 | Num3 | Num4 | Num5 | Num6 | Num7 | Num8 | Num9 => k.name().to_string(),
        Insert => "Insert".into(),
        Delete => "Delete".into(),
        Home => "Home".into(),
        End => "End".into(),
        PageUp => "PageUp".into(),
        PageDown => "PageDown".into(),
        Space => "Space".into(),
        Tab => "Tab".into(),
        Enter => "Enter".into(),
        Backspace => "Backspace".into(),
        Minus => "-".into(),
        Equals => "=".into(),
        Comma => ",".into(),
        Period => ".".into(),
        Slash => "/".into(),
        Backslash => "\\".into(),
        Semicolon => ";".into(),
        OpenBracket => "[".into(),
        CloseBracket => "]".into(),
        Backtick => "`".into(),
        _ => {
            let n = k.name();
            if hotkey::parse(n).is_some() {
                n.to_string()
            } else {
                return None;
            }
        }
    };
    Some(s)
}

fn key_choices() -> Vec<String> {
    let mut v: Vec<String> = (1..=24).map(|n| format!("F{n}")).collect();
    v.extend(["PrintScreen", "Pause", "ScrollLock", "Insert", "Delete", "Home", "End", "PageUp", "PageDown"].map(String::from));
    v.extend(('A'..='Z').map(String::from));
    v.extend(('0'..='9').map(String::from));
    v.extend((0..=9).map(|n| format!("Num{n}")));
    v.extend(["Space", "Up", "Down", "Left", "Right"].map(String::from));
    v
}

fn edit_shortcut(previous: &str, modifiers: [bool; 4], key: &str) -> (String, [bool; 4]) {
    if key.is_empty() {
        // Selecting Off clears an existing binding. Edits made while Off are provisional.
        return (String::new(), if previous.is_empty() { modifiers } else { [false; 4] });
    }
    let mut parts: Vec<_> =
        modifiers.into_iter().zip(["Ctrl", "Alt", "Shift", "Win"]).filter_map(|(on, name)| on.then_some(name)).collect();
    parts.push(key);
    (parts.join("+"), [false; 4])
}

impl UiApp {
    pub(super) fn handle_hotkey_input(&mut self, ctx: &egui::Context) {
        let Some(field) = self.listening else { return };
        if !ctx.input(|i| i.focused) {
            self.set_listening(None);
            return;
        }
        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            if let egui::Event::Key { key, pressed: true, modifiers, .. } = ev {
                if key == egui::Key::Escape && !modifiers.any() {
                    self.set_listening(None);
                    return;
                }
                if let Some(name) = key_name(key) {
                    let mut parts = Vec::new();
                    if modifiers.ctrl || modifiers.command {
                        parts.push("Ctrl".to_string());
                    }
                    if modifiers.alt {
                        parts.push("Alt".to_string());
                    }
                    if modifiers.shift {
                        parts.push("Shift".to_string());
                    }
                    parts.push(name);
                    *field.get(&mut self.s) = parts.join("+");
                    self.set_listening(None);
                    return;
                }
            }
        }
    }

    pub(super) fn page_hotkeys(&mut self, ui: &mut egui::Ui) {
        let pal = self.theme.base;
        px::heading(ui, "Hotkeys");
        ui.label(
            RichText::new("Pick a preset, or click Record and press a key combination. Recording hotkeys start and stop.")
                .small()
                .color(pal.weak),
        );
        ui.add_space(6.0);
        self.hotkey_rows(ui);
        px::row(ui, pal, "Default hotkeys", Some("Ctrl+Alt+F12 and Ctrl+F12 for captures, plus Shift to record."), |ui| {
            if px::button(ui, self.theme.buttons, "Restore").clicked() {
                let d = Settings::default();
                self.s.hotkey_fullscreen = d.hotkey_fullscreen;
                self.s.hotkey_region = d.hotkey_region;
                self.s.hotkey_record_fullscreen = d.hotkey_record_fullscreen;
                self.s.hotkey_record_region = d.hotkey_record_region;
                self.hk_custom = [None; 4];
                self.set_listening(None);
            }
        });
    }

    /// Preset, the four hotkeys and the Print Screen warning. Shared with the wizard.
    pub(super) fn hotkey_rows(&mut self, ui: &mut egui::Ui) {
        self.hotkey_preset_row(ui);
        for f in HkField::ALL {
            self.hotkey_row(ui, f);
        }
        self.print_screen_warning(ui);
    }

    /// "Preset" dropdown that sets all four shortcuts at once.
    fn hotkey_preset_row(&mut self, ui: &mut egui::Ui) {
        let pal = self.theme.base;
        let current: Vec<String> = HkField::ALL.iter().map(|f| f.get(&mut self.s).clone()).collect();
        let matched = HK_PRESETS.iter().position(|p| (0..4).all(|i| same_hotkey(p.keys[i], &current[i])));
        let mut pick = None;
        px::row(ui, pal, "Preset", Some("Sets all four hotkeys at once. You can still change each one below."), |ui| {
            let sel = matched.map(|i| HK_PRESETS[i].name).unwrap_or("Your own combination");
            let combo = px::combo_with(ui, pal, "hkpreset", sel, 260.0, |ui| {
                for (i, p) in HK_PRESETS.iter().enumerate() {
                    if ui.selectable_label(matched == Some(i), p.name).clicked() {
                        pick = Some(i);
                    }
                }
            });
            if combo.clicked() {
                self.set_listening(None);
            }
        });
        if let Some(i) = pick {
            for (f, k) in HkField::ALL.iter().zip(HK_PRESETS[i].keys) {
                *f.get(&mut self.s) = k.to_string();
            }
            self.hk_custom = [None; 4];
            self.set_listening(None);
        }
    }

    /// One hotkey: dropdown of common combinations, Record, and Custom… for the
    /// modifier and key editor.
    fn hotkey_row(&mut self, ui: &mut egui::Ui, field: HkField) {
        let pal = self.theme.base;
        let i = field.index();
        let cur = field.get(&mut self.s).clone();
        let listening = self.listening == Some(field);
        let duplicate = !cur.trim().is_empty() && HkField::ALL.iter().any(|f| *f != field && same_hotkey(f.get(&mut self.s), &cur));
        let desc = if listening {
            "Press the keys now. Esc cancels."
        } else if cur.trim().is_empty() {
            "Off."
        } else if hotkey::parse(&cur).is_some_and(|h| h.mods == 0) {
            "No modifier: this key stops working in other apps."
        } else {
            ""
        };
        let mut new_value: Option<String> = None;
        let mut toggle_custom = false;
        let mut toggle_listen = false;
        // Controls are added right to left.
        px::card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.label(field.label());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let custom_text = if self.hk_custom[i].is_some() { "Done" } else { "Custom…" };
                    toggle_custom = px::button(ui, self.theme.buttons, custom_text).clicked();
                    toggle_listen = px::button(ui, self.theme.buttons, if listening { "Cancel" } else { "Record" }).clicked();
                    let sel = if cur.trim().is_empty() { "Off".to_string() } else { pretty(&cur) };
                    let combo = px::combo_with(ui, pal, ("hkchoice", i), &sel, 190.0, |ui| {
                        let choices = field.choices();
                        if !cur.trim().is_empty() && !choices.iter().any(|c| same_hotkey(c, &cur)) {
                            let _ = ui.selectable_label(true, pretty(&cur));
                        }
                        for c in &choices {
                            if ui.selectable_label(same_hotkey(c, &cur), pretty(c)).clicked() {
                                new_value = Some(c.to_string());
                            }
                        }
                        if ui.selectable_label(cur.trim().is_empty(), "Off").clicked() {
                            new_value = Some(String::new());
                        }
                    });
                    if combo.clicked() {
                        self.set_listening(None);
                    }
                });
            });
            if !desc.is_empty() {
                ui.label(RichText::new(desc).small().color(pal.weak));
            }
        });
        if duplicate {
            error_note(ui, pal, &format!("{} uses the same keys as another HDRSnap hotkey.", field.label()));
        }
        if let Some(v) = new_value {
            self.set_listening(None);
            self.hk_custom[i] = None;
            *field.get(&mut self.s) = v;
        }
        if toggle_custom {
            self.set_listening(None);
            self.hk_custom[i] = self.hk_custom[i].is_none().then_some([false; 4]);
        }
        if toggle_listen {
            self.set_listening(if listening { None } else { Some(field) });
        }
        if self.hk_custom[i].is_some() {
            px::nested(ui, true, |ui| px::card(ui, pal, |ui| self.hotkey_editor(ui, field)));
        }
    }

    /// Windows 11 can give the plain Print Screen key to the Snipping Tool.
    fn print_screen_warning(&mut self, ui: &mut egui::Ui) {
        let pal = self.theme.base;
        let uses_prtsc = HkField::ALL.iter().any(|f| hotkey::parse(f.get(&mut self.s)).is_some_and(|h| h.vk == 0x2C));
        if uses_prtsc && self.prtsc_snipping {
            px::card(ui, pal, |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new("Windows opens the Snipping Tool with Print Screen, so it may take the key before HDRSnap does. Turn off \"Use the Print screen key to open screen capture\" in Windows' keyboard settings.")
                            .small()
                            .color(pal.error),
                    )
                    .wrap(),
                );
                ui.add_space(4.0);
                if px::button(ui, self.theme.buttons, "Open keyboard settings").clicked() {
                    unsafe {
                        ShellExecuteW(
                            None,
                            w!("open"),
                            w!("ms-settings:easeofaccess-keyboard"),
                            PCWSTR::null(),
                            PCWSTR::null(),
                            SW_SHOWNORMAL,
                        );
                    }
                }
            });
        }
    }

    /// Modifier checkboxes and any key.
    fn hotkey_editor(&mut self, ui: &mut egui::Ui, field: HkField) {
        let pal = self.theme.base;
        let text = field.get(&mut self.s).clone();
        let parsed = hotkey::parse(&text);
        let [mut ctrl, mut alt, mut shift, mut win] = match parsed {
            Some(h) => [hotkey::MOD_CONTROL, hotkey::MOD_ALT, hotkey::MOD_SHIFT, hotkey::MOD_WIN].map(|m| h.mods & m != 0),
            None => self.hk_custom[field.index()].unwrap_or_default(),
        };
        let mut key = parsed.map(|h| hotkey::format(hotkey::Hotkey { mods: 0, vk: h.vk })).unwrap_or_default();
        let before = (ctrl, alt, shift, win, key.clone());

        ui.horizontal(|ui| {
            px::check_label(ui, pal, &mut ctrl, "Ctrl");
            px::check_label(ui, pal, &mut alt, "Alt");
            px::check_label(ui, pal, &mut shift, "Shift");
            px::check_label(ui, pal, &mut win, "Win");
            ui.label("+");
            let sel = if key.is_empty() { "None".to_string() } else { key.clone() };
            let combo = px::combo_with(ui, pal, ("key", field as u8), &sel, 130.0, |ui| {
                ui.selectable_value(&mut key, String::new(), "None (off)");
                for k in key_choices() {
                    ui.selectable_value(&mut key, k.clone(), k);
                }
            });
            if combo.clicked() {
                self.set_listening(None);
            }
        });

        if (ctrl, alt, shift, win, key.clone()) != before {
            self.set_listening(None);
            let (value, draft) = edit_shortcut(&text, [ctrl, alt, shift, win], &key);
            self.hk_custom[field.index()] = Some(draft);
            *field.get(&mut self.s) = value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_wait_for_a_key_and_clear_when_disabled() {
        let (off, draft) = edit_shortcut("", [true, false, true, false], "");
        assert!(off.is_empty());
        let (binding, _) = edit_shortcut(&off, draft, "F12");
        assert_eq!(binding, "Ctrl+Shift+F12");
        assert_eq!(edit_shortcut(&binding, draft, ""), (String::new(), [false; 4]));
    }

    #[test]
    fn every_key_choice_parses() {
        for k in key_choices() {
            assert!(hotkey::parse(&k).is_some(), "{k}");
        }
    }

    #[test]
    fn presets_parse_and_differ() {
        for p in HK_PRESETS {
            for k in p.keys {
                assert!(hotkey::parse(k).is_some(), "{k}");
            }
            for (i, a) in p.keys.iter().enumerate() {
                assert!(!p.keys[i + 1..].iter().any(|b| same_hotkey(a, b)), "{} repeats {a}", p.name);
            }
        }
    }
}
