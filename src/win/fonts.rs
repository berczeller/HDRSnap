//! pixel-ui's embedded fonts, for windows drawn without egui.

use ab_glyph::FontRef;
use std::borrow::Cow;
use std::sync::OnceLock;

pub struct Fonts {
    /// Departure Mono
    pub body: FontRef<'static>,
    /// Jersey 15
    pub title: FontRef<'static>,
}

pub fn get() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(|| {
        // Borrow the font bytes once. No GUI context survives the first call.
        let ctx = eframe::egui::Context::default();
        pixel_ui::install_fonts(&ctx);
        ctx.begin_pass(Default::default());
        let fonts = ctx.fonts(|fonts| {
            let load = |name: &str| {
                let Cow::Borrowed(bytes) = fonts.definitions().font_data[name].font else { panic!("{name} is not embedded") };
                FontRef::try_from_slice(bytes).expect(name)
            };
            Fonts { body: load("Departure Mono"), title: load("Jersey 15") }
        });
        let _ = ctx.end_pass();
        fonts
    })
}
