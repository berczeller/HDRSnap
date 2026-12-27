use super::*;
use hdrsnap_core::settings::MENU_HOTKEYS;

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
        if !self.listening {
            return;
        }
        if !ctx.input(|i| i.focused) {
            self.set_listening(false);
            return;
        }
        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            if let egui::Event::Key { key, pressed: true, modifiers, .. } = ev {
                if key == egui::Key::Escape && !modifiers.any() {
                    self.set_listening(false);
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
                    self.s.hotkey_menu = parts.join("+");
                    self.set_listening(false);
                    return;
                }
            }
        }
    }

    pub(super) fn page_hotkeys(&mut self, ui: &mut egui::Ui) {
        let pal = self.theme.base;
        px::heading(ui, "Hotkeys");
        self.hotkey_row(ui);
        px::section(ui, pal, "In the menu");
        for (title, keys) in [
            ("Capture region or screen", "1, 2"),
            ("Record region or screen", "3, 4"),
            ("Record microphone", "M"),
            ("Move and choose", "Arrows, Enter"),
            ("Close", "Esc"),
        ] {
            px::row(ui, pal, title, None, |ui| {
                ui.label(RichText::new(keys).color(pal.weak));
            });
        }
        px::section(ui, pal, "While selecting a region");
        px::row(ui, pal, "Keep the selection square", None, |ui| {
            ui.label(RichText::new("Hold Shift").color(pal.weak));
        });
    }

    /// The menu shortcut: ready-made choices, Record, and Custom for the
    /// modifier and key editor. Shared with the wizard.
    pub(super) fn hotkey_row(&mut self, ui: &mut egui::Ui) {
        let pal = self.theme.base;
        let cur = self.s.hotkey_menu.clone();
        let off = cur.trim().is_empty();
        let desc = if self.listening {
            "Press the keys now. Esc cancels."
        } else if off {
            "Off. Open the menu from the tray icon or the desktop menu."
        } else if hotkey::parse(&cur).is_some_and(|h| h.mods == 0) {
            "No modifier: this key stops working in other apps."
        } else {
            "Opens the menu at the pointer. While recording, stops and saves."
        };
        let mut new_value: Option<String> = None;
        let mut toggle_custom = false;
        let mut toggle_listen = false;
        // Controls are added right to left.
        px::card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.label("HDRSnap menu");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let custom_text = if self.hk_custom.is_some() { "Done" } else { "Custom…" };
                    toggle_custom = px::button(ui, self.theme.buttons, custom_text).clicked();
                    toggle_listen = px::button(ui, self.theme.buttons, if self.listening { "Cancel" } else { "Record" }).clicked();
                    let sel = if off { "Off".to_string() } else { pretty(&cur) };
                    let combo = px::combo_with(ui, pal, "hkmenu", &sel, 190.0, |ui| {
                        if !off && !MENU_HOTKEYS.iter().any(|c| same_hotkey(c, &cur)) {
                            let _ = ui.selectable_label(true, pretty(&cur));
                        }
                        for c in MENU_HOTKEYS {
                            if ui.selectable_label(same_hotkey(c, &cur), pretty(c)).clicked() {
                                new_value = Some(c.to_string());
                            }
                        }
                        if ui.selectable_label(off, "Off").clicked() {
                            new_value = Some(String::new());
                        }
                    });
                    if combo.clicked() {
                        self.set_listening(false);
                    }
                });
            });
            ui.label(RichText::new(desc).small().color(pal.weak));
        });
        if let Some(v) = new_value {
            self.set_listening(false);
            self.hk_custom = None;
            self.s.hotkey_menu = v;
        }
        if toggle_custom {
            self.set_listening(false);
            self.hk_custom = self.hk_custom.is_none().then_some([false; 4]);
        }
        if toggle_listen {
            self.set_listening(!self.listening);
        }
        if self.hk_custom.is_some() {
            px::nested(ui, true, |ui| px::card(ui, pal, |ui| self.hotkey_editor(ui)));
        }
        self.print_screen_warning(ui);
    }

    /// Windows 11 can give the plain Print Screen key to the Snipping Tool.
    fn print_screen_warning(&mut self, ui: &mut egui::Ui) {
        let pal = self.theme.base;
        let uses_prtsc = hotkey::parse(&self.s.hotkey_menu).is_some_and(|h| h.vk == 0x2C && h.mods == 0);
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
    fn hotkey_editor(&mut self, ui: &mut egui::Ui) {
        let pal = self.theme.base;
        let text = self.s.hotkey_menu.clone();
        let parsed = hotkey::parse(&text);
        let [mut ctrl, mut alt, mut shift, mut win] = match parsed {
            Some(h) => [hotkey::MOD_CONTROL, hotkey::MOD_ALT, hotkey::MOD_SHIFT, hotkey::MOD_WIN].map(|m| h.mods & m != 0),
            None => self.hk_custom.unwrap_or_default(),
        };
        let mut key = parsed.map(|h| hotkey::format(hotkey::Hotkey { mods: 0, vk: h.vk })).unwrap_or_default();
        let before = (ctrl, alt, shift, win, key.clone());

        ui.horizontal(|ui| {
            // A wider gap after each pair shows which box a label belongs to.
            for (on, name) in [(&mut ctrl, "Ctrl"), (&mut alt, "Alt"), (&mut shift, "Shift"), (&mut win, "Win")] {
                px::check_label(ui, pal, on, name);
                ui.add_space(8.0);
            }
            ui.label("+");
            let sel = if key.is_empty() { "None".to_string() } else { key.clone() };
            let combo = px::combo_with(ui, pal, "hkkey", &sel, 130.0, |ui| {
                ui.selectable_value(&mut key, String::new(), "None (off)");
                for k in key_choices() {
                    ui.selectable_value(&mut key, k.clone(), k);
                }
            });
            if combo.clicked() {
                self.set_listening(false);
            }
        });

        if (ctrl, alt, shift, win, key.clone()) != before {
            self.set_listening(false);
            let (value, draft) = edit_shortcut(&text, [ctrl, alt, shift, win], &key);
            self.hk_custom = Some(draft);
            self.s.hotkey_menu = value;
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
    fn offered_shortcuts_parse_and_differ() {
        for k in MENU_HOTKEYS {
            assert!(hotkey::parse(k).is_some(), "{k}");
        }
        assert!(!same_hotkey(MENU_HOTKEYS[0], MENU_HOTKEYS[1]));
        assert!(same_hotkey("Alt+PrtSc", MENU_HOTKEYS[1]));
    }
}
