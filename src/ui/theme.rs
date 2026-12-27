use super::*;
use egui::Color32;

pub(crate) const DARK: Colors = Colors::from_hex(false, [0x191b1f, 0x25282d, 0xf2f4f7, 0xb6bfcb, 0x64dbc4]);

fn negative(c: Color32) -> Color32 {
    Color32::from_rgb(255 - c.r(), 255 - c.g(), 255 - c.b())
}

pub(super) fn palette_colors(name: &str) -> Colors {
    if name == "Light" {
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

#[derive(Clone, Copy)]
pub(super) struct Theme {
    pub base: Pal,
    pub buttons: Pal,
}

impl Theme {
    pub fn new(name: &str) -> Self {
        let mut base = Pal::new(palette_colors(name));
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
        ctx.style_mut(|style| {
            style.spacing.interact_size.y = 29.0;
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
    fn palette_contrast_matches_the_surface_each_color_uses() {
        for name in PALETTES {
            let theme = Theme::new(name);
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
