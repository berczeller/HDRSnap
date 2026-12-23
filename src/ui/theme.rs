use super::*;
use egui::Color32;

const NEUTRAL: Colors = Colors::from_hex(true, [0xaaa7a8, 0xc1bdbf, 0x140e10, 0x34292e, 0xaf4306]);

pub(super) fn palette_colors(name: &str) -> Colors {
    match name {
        "Dark" => Colors::from_hex(false, [0x191b1f, 0x25282d, 0xf2f4f7, 0xb6bfcb, 0x64dbc4]),
        "Light" => Colors::from_hex(true, [0xf2f1f1, 0xffffff, 0x21191b, 0x5d4d52, 0xaf1640]),
        _ => NEUTRAL,
    }
}

/// Neutral uses separate tones for large controls, small text and the slider track.
#[derive(Clone, Copy)]
pub(super) struct Theme {
    pub base: Pal,
    pub tabs: Pal,
    pub buttons: Pal,
    pub sliders: Pal,
    pub accent_text: Color32,
}

impl Theme {
    pub fn new(name: &str) -> Self {
        let colors = palette_colors(name);
        let mut base = Pal::new(colors);
        if colors != NEUTRAL {
            base.control_border = if colors.light { Color32::from_rgb(131, 112, 118) } else { Color32::from_rgb(133, 142, 155) };
            // pixel-ui also fills a pressed button with its border color.
            let buttons = if colors.light {
                Pal { control_border: Color32::from_rgb(148, 129, 135), ..base }
            } else {
                Pal { control_border: Color32::from_rgb(106, 115, 128), text: Color32::from_rgb(250, 252, 255), ..base }
            };
            return Self { base, tabs: base, buttons, sliders: base, accent_text: base.accent };
        }

        base.control = px::mix(base.card, Color32::WHITE, 0.45);
        base.control_border = base.control;
        base.card_border = px::mix(base.bg, base.text, 0.12);
        base.off = Color32::from_rgb(102, 100, 104);
        base.error = Color32::from_rgb(114, 14, 20);
        let accent_text = Color32::from_rgb(129, 49, 5);
        // pixel-ui blends the selected tab background 16% towards the marker.
        let tabs = Pal { bg: Color32::from_rgb(216, 194, 176), accent: accent_text, ..base };
        let buttons = Pal { bg: base.control, control: Color32::from_rgb(202, 171, 149), ..base };
        let sliders = Pal { track: Color32::from_rgb(234, 181, 142), ..base };
        Self { base, tabs, buttons, sliders, accent_text }
    }

    pub fn apply(self, ctx: &egui::Context) {
        // egui uses this shade as a hover fill behind normal body text.
        let hover = px::mix(self.base.control, self.base.text, 0.15);
        px::apply_style(ctx, Pal { control_border: hover, ..self.base });
        ctx.style_mut(|style| {
            style.spacing.interact_size.y = 29.0;
            style.visuals.hyperlink_color = self.accent_text;
            if self.base.accent == NEUTRAL.accent {
                style.visuals.selection.bg_fill = self.buttons.control;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            assert!(px::contrast(theme.accent_text, pal.card) >= 4.5, "{name}: link");
            assert!(px::contrast(pal.accent, pal.accent_ink) >= 4.5, "{name}: primary button");
            assert!(px::contrast(pal.accent, pal.card) >= 3.0, "{name}: controls");
            assert!(px::contrast(pal.accent, theme.sliders.track) >= 3.0, "{name}: slider");
            assert!(px::contrast(theme.tabs.accent, pal.bg) >= 3.0, "{name}: tab marker");
            let buttons = theme.buttons;
            for fill in [buttons.bg, buttons.control, buttons.control_border] {
                assert!(px::contrast(buttons.text, fill) >= 4.5, "{name}: button text");
            }
            if name != "Neutral" {
                assert!(px::contrast(buttons.control_border, pal.card) >= 3.0, "{name}: button outline");
            }
            let ctx = egui::Context::default();
            theme.apply(&ctx);
            let hovered = ctx.style().visuals.widgets.hovered;
            for fill in [hovered.bg_fill, hovered.weak_bg_fill] {
                assert!(px::contrast(pal.text, fill) >= 4.5, "{name}: hover text");
            }
        }
    }
}
