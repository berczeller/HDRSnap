use super::*;
use crate::win::util::WindowsColors;
use egui::Color32;

pub(crate) const DARK: Colors = Colors::from_hex(false, [0x191b1f, 0x25282d, 0xf2f4f7, 0xb6bfcb, 0x64dbc4]);

fn negative(c: Color32) -> Color32 {
    Color32::from_rgb(255 - c.r(), 255 - c.g(), 255 - c.b())
}

fn rgb([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// Windows 11's own surfaces and text, plus the user's accent. Windows draws
/// its controls with the second lightest shade in dark mode and a darker one
/// in light mode. If that shade is hard to read here, use the closest one that
/// isn't, and as a last resort move it toward the text color.
fn from_windows(w: &WindowsColors) -> Colors {
    let base = if w.light {
        Colors::from_hex(true, [0xf3f3f3, 0xfbfbfb, 0x1b1b1b, 0x5d5d5d, 0])
    } else {
        Colors::from_hex(false, [0x202020, 0x2b2b2b, 0xffffff, 0xc5c5c5, 0])
    };
    let track = Pal::new(base).track;
    let readable = |c: Color32| {
        px::contrast(c, base.card) >= 4.5
            && px::contrast(c, base.bg) >= 4.5
            && px::contrast(c, track) >= 3.0
            && px::contrast(c, px::ink_for(c)) >= 4.5
    };
    let order: &[usize] = if w.light { &[4, 5, 6] } else { &[1, 0] };
    let first = rgb(w.accents[order[0]]);
    let accent = order
        .iter()
        .map(|&i| rgb(w.accents[i]))
        .chain((1..=20).map(|i| px::mix(first, base.text, i as f32 / 20.0)))
        .find(|c| readable(*c))
        .unwrap_or(base.text);
    Colors { accent, ..base }
}

pub(super) fn palette_colors(name: &str) -> Colors {
    if name == "Windows" {
        from_windows(&crate::win::util::windows_colors())
    } else if name == "Light" {
        Colors {
            light: true,
            bg: negative(DARK.bg),
            card: negative(DARK.card),
            text: negative(DARK.text),
            secondary: negative(DARK.secondary),
            accent: negative(DARK.accent),
        }
    } else {
        DARK
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Theme {
    pub base: Pal,
    pub buttons: Pal,
}

impl Theme {
    pub fn new(name: &str) -> Self {
        let colors = palette_colors(name);
        if name == "Windows" {
            Self::neutral(colors)
        } else {
            Self::own(colors)
        }
    }

    /// Gray edges, as in Windows, strong enough to outline controls.
    fn neutral(colors: Colors) -> Self {
        let mut base = Pal::new(colors);
        base.control_border = Color32::from_gray(if base.light { 122 } else { 142 });
        let outline = Color32::from_gray(if base.light { 133 } else { 117 });
        Self { base, buttons: Pal { control_border: outline, ..base } }
    }

    fn own(colors: Colors) -> Self {
        let mut base = Pal::new(colors);
        let edge = Color32::from_rgb(133, 142, 155);
        let button_text = Color32::from_rgb(250, 252, 255);
        let buttons = if base.light {
            // Match the preview's inverted surfaces, including the Dark border mix.
            let dark = Pal::new(DARK);
            base.card_border = negative(dark.card_border);
            base.control = negative(dark.control);
            base.control_border = negative(edge);
            base.track = negative(dark.track);
            base.off = negative(dark.off);
            base.error = Color32::from_rgb(175, 32, 24);
            // The same color outlines buttons and fills them while pressed.
            Pal { control_border: Color32::from_rgb(128, 119, 106), text: negative(button_text), ..base }
        } else {
            base.control_border = edge;
            Pal { control_border: Color32::from_rgb(106, 115, 128), text: button_text, ..base }
        };
        Self { base, buttons }
    }

    pub fn apply(self, ctx: &egui::Context) {
        // egui uses this shade as a hover fill behind normal body text.
        let hover = px::mix(self.base.control, self.base.text, 0.15);
        px::apply_style(ctx, Pal { control_border: hover, ..self.base });
        let control_height = px::snap_len(ctx, 29.0);
        ctx.style_mut(|style| {
            style.spacing.interact_size.y = control_height;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_inverts_dark_surfaces_and_accents() {
        let dark = Theme::new("Dark").base;
        let light = Theme::new("Light").base;
        assert_eq!(palette_colors("Neutral"), DARK);
        assert_eq!(dark.accent, Color32::from_rgb(0x64, 0xdb, 0xc4));
        assert!(!dark.light && light.light);
        for (a, b) in [
            (dark.bg, light.bg),
            (dark.card, light.card),
            (dark.text, light.text),
            (dark.weak, light.weak),
            (dark.accent, light.accent),
            (dark.card_border, light.card_border),
            (dark.control, light.control),
            (dark.control_border, light.control_border),
            (dark.track, light.track),
            (dark.off, light.off),
        ] {
            assert_eq!(negative(a), b);
        }
    }

    #[test]
    fn windows_accent_is_used_as_is_when_readable() {
        let accents = [[153, 235, 255], [76, 194, 255], [0, 145, 248], [0, 120, 212], [0, 103, 192], [0, 62, 146], [0, 26, 104]];
        assert_eq!(from_windows(&WindowsColors { light: false, accents }).accent, rgb(accents[1]));
        assert_eq!(from_windows(&WindowsColors { light: true, accents }).accent, rgb(accents[4]));
    }

    #[test]
    fn palette_contrast_matches_the_surface_each_color_uses() {
        // Windows' default blue, then accents from black to white, including muted and neon ones.
        let shades = |[r, g, b]: [u8; 3]| -> [[u8; 3]; 7] {
            std::array::from_fn(|i| {
                let t = (i as f32 - 3.0) / 4.0;
                [r, g, b].map(|c| (if t < 0.0 { c as f32 + (255.0 - c as f32) * -t } else { c as f32 * (1.0 - t) }) as u8)
            })
        };
        let picks = [
            [0, 120, 212],
            [0, 0, 0],
            [255, 255, 255],
            [128, 128, 128],
            [57, 105, 156],
            [255, 255, 0],
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [92, 45, 145],
        ];
        let windows = picks.into_iter().flat_map(|c| {
            [false, true].map(|light| {
                (format!("Windows {c:?} light={light}"), Theme::neutral(from_windows(&WindowsColors { light, accents: shades(c) })))
            })
        });
        for (name, theme) in PALETTES.map(|n| (n.to_string(), Theme::new(n))).into_iter().chain(windows) {
            let pal = theme.base;
            for surface in [pal.bg, pal.card] {
                assert!(px::contrast(pal.text, surface) >= 7.0, "{name}: primary text");
                assert!(px::contrast(pal.weak, surface) >= 4.5, "{name}: secondary text");
                assert!(px::contrast(pal.error, surface) >= 4.5, "{name}: error");
            }
            assert!(px::contrast(pal.accent, pal.card) >= 4.5, "{name}: link");
            assert!(px::contrast(pal.accent, pal.accent_ink) >= 4.5, "{name}: primary button");
            assert!(px::contrast(pal.accent, pal.card) >= 3.0, "{name}: controls");
            assert!(px::contrast(pal.accent, pal.track) >= 3.0, "{name}: slider");
            assert!(px::contrast(pal.accent, pal.bg) >= 3.0, "{name}: tab marker");
            let buttons = theme.buttons;
            for fill in [buttons.bg, buttons.control, buttons.control_border] {
                assert!(px::contrast(buttons.text, fill) >= 4.5, "{name}: button text");
            }
            assert!(px::contrast(buttons.control_border, pal.card) >= 3.0, "{name}: button outline");
            let ctx = egui::Context::default();
            theme.apply(&ctx);
            let hovered = ctx.style().visuals.widgets.hovered;
            for fill in [hovered.bg_fill, hovered.weak_bg_fill] {
                assert!(px::contrast(pal.text, fill) >= 4.5, "{name}: hover text");
            }
        }
    }
}
