//! The indicator's 190 × 57 logical pixels, plus room for travel and a flat shadow.
//! A single reusable, premultiplied BGRA surface feeds UpdateLayeredWindow.

use ab_glyph::{Font, FontRef, ScaleFont};
use std::{collections::HashMap, sync::OnceLock, time::Duration};

pub(super) const WIDTH: usize = 190 + 28 + 4;
pub(super) const HEIGHT: usize = 57 + 4;
const SLIDE: f32 = 160.0;
const BLINK: f32 = 340.0;
const REVEAL: f32 = SLIDE + 2.0 * BLINK;
const FIELD_TIME: f32 = 320.0;
const TEXT_OUT: f32 = 160.0;
const COLLAPSE: f32 = 320.0;
const HOLD: f32 = 800.0;
const FADE: f32 = 200.0;

type Pixel = [u8; 4];
const TOP: Pixel = [63, 56, 52, 255];
const BOTTOM: Pixel = [31, 27, 25, 255];
const BORDER: Pixel = [128, 115, 106, 255];
const RULE: Pixel = [123, 113, 105, 255];
const WHITE: Pixel = [247, 244, 242, 255];
const MUTED: Pixel = [203, 191, 182, 255];
const MINT: Pixel = [196, 219, 100, 255];
const RED: Pixel = [102, 98, 255, 255];

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub elapsed: Duration,
    pub exit: Option<Duration>,
    pub animated: bool,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bytes: u64,
}

fn unit(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

fn smooth(x: f32) -> f32 {
    let t = unit(x);
    t * t * (3.0 - 2.0 * t)
}

fn mix(bg: Pixel, fg: Pixel, opacity: f32) -> Pixel {
    std::array::from_fn(|i| (bg[i] as f32 * (1.0 - opacity) + fg[i] as f32 * opacity).round() as u8)
}

struct Face {
    // Each glyph contains only its covered pixels, relative to the text row's center.
    glyphs: HashMap<char, Vec<(i32, i32, f32)>>,
    advance: f32,
}

impl Face {
    fn new(font: &FontRef<'_>, size: f32) -> Self {
        let scaled = font.as_scaled(font.pt_to_px_scale(size * 0.75).unwrap_or_else(|| size.into()));
        let advance = scaled.h_advance(font.glyph_id('0'));
        let mut glyphs = HashMap::new();
        let baseline = (scaled.ascent() + scaled.descent()) * 0.5;
        for ch in "0123456789:.×MBGTFPS".chars() {
            let mut glyph = scaled.scaled_glyph(ch);
            glyph.position.y = baseline.round();
            if let Some(outline) = font.outline_glyph(glyph) {
                let origin = outline.px_bounds().min;
                let mut dots = Vec::new();
                outline.draw(|x, y, a| {
                    if a > 0.0 {
                        // Boost fractional coverage once so thin strokes survive blending on dark rows.
                        dots.push((origin.x as i32 + x as i32, origin.y as i32 + y as i32, a.min(1.0).powf(0.72)));
                    }
                });
                glyphs.insert(ch, dots);
            }
        }
        Self { glyphs, advance }
    }

    /// Draw from the right edge so a change in digit count never shifts the unit or neighboring fields.
    fn draw(&self, surface: &mut [Pixel], text: &str, right: usize, center: usize, color: Pixel, alpha: f32) -> usize {
        let mut x = right as f32;
        for ch in text.chars().rev() {
            x -= self.advance;
            if let Some(dots) = self.glyphs.get(&ch) {
                for &(dx, dy, coverage) in dots {
                    let px = (x.round() as i32 + dx) as usize;
                    let py = (center as i32 + dy) as usize;
                    if px < WIDTH && py < HEIGHT {
                        let dst = &mut surface[py * WIDTH + px];
                        *dst = mix(*dst, color, alpha * coverage);
                    }
                }
            }
        }
        x.round() as usize
    }
}

fn faces() -> &'static [Face; 2] {
    static FACES: OnceLock<[Face; 2]> = OnceLock::new();
    FACES.get_or_init(|| {
        // Borrow pixel-ui's embedded font once. No GUI context or font parser survives the first call.
        let ctx = eframe::egui::Context::default();
        pixel_ui::install_fonts(&ctx);
        ctx.begin_pass(Default::default());
        let result = ctx.fonts(|fonts| {
            let data = &fonts.definitions().font_data["Departure Mono"];
            let font = FontRef::try_from_slice(&data.font).expect("embedded Departure Mono");
            [Face::new(&font, 13.0), Face::new(&font, 12.0)]
        });
        let _ = ctx.end_pass();
        result
    })
}

fn file_size(bytes: u64) -> (String, &'static str) {
    let mb = bytes as f64 / 1_000_000.0;
    if mb < 999.95 {
        return (format!("{mb:.1}"), "MB");
    }
    let mut amount = mb / 1000.0;
    let suffix = if amount < 999.95 {
        "GB"
    } else {
        amount /= 1000.0;
        "TB"
    };
    let decimals = if amount < 9.9995 {
        3
    } else if amount < 99.995 {
        2
    } else {
        1
    };
    (format!("{amount:.decimals$}"), suffix)
}

pub(super) struct Renderer {
    pixels: Vec<Pixel>,
    faces: &'static [Face; 2],
}

impl Renderer {
    pub(super) fn new() -> Self {
        Self { pixels: vec![[0; 4]; WIDTH * HEIGHT], faces: faces() }
    }

    fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, color: Pixel) {
        for row in y..y + h {
            let i = row * WIDTH + x;
            self.pixels[i..i + w].fill(color);
        }
    }

    fn fields(&mut self, frame: Frame, reveal: f32, fade: f32) {
        if reveal <= 0.0 || fade <= 0.0 {
            return;
        }
        let opacity = |i: f32| smooth((reveal - i * 0.19) / 0.43) * fade;
        let [timer, body] = self.faces;
        let dst = &mut self.pixels;
        let sec = frame.elapsed.as_secs();
        let time = format!("{:02}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60);
        let clock = if sec >= 360_000 { body } else { timer };
        clock.draw(dst, &time, 95, 14, WHITE, opacity(0.0));
        let (amount, unit) = file_size(frame.bytes);
        let end = body.draw(dst, unit, 179, 14, MINT, opacity(1.0));
        body.draw(dst, &amount, end - 4, 14, MINT, opacity(1.0));
        body.draw(dst, &format!("{}×{}", frame.width, frame.height), 95, 42, WHITE, opacity(2.0));
        let end = body.draw(dst, "FPS", 179, 42, MUTED, opacity(3.0));
        body.draw(dst, &frame.fps.to_string(), end - 4, 42, WHITE, opacity(3.0));
    }

    fn mark(&mut self, x: usize, morph: f32, color: Pixel) {
        let size = 10 + (3.0 * morph).round() as usize;
        let left = x + (9.93 - 1.93 * morph).round() as usize;
        let top = (9.5 - 1.5 * morph).round() as usize;
        self.rect(left, top, size, size, color);
        if morph > 0.0 {
            let fill = mix(color, TOP, smooth((morph - 0.2) / 0.8));
            for y in 0..size {
                for dx in 0..size {
                    let col = dx * 13 / size;
                    let row = y * 13 / size;
                    let notch = col >= 13 + row - (3.0 * morph).round() as usize;
                    let shutter = (3..10).contains(&col) && row < 5 && !((7..9).contains(&col) && (1..4).contains(&row));
                    let label = (2..11).contains(&col)
                        && row >= 7
                        && !(row == 8 && (3..10).contains(&col))
                        && !(row == 10 && (3..8).contains(&col));
                    if notch || shutter || label {
                        self.pixels[(top + y) * WIDTH + left + dx] = fill;
                    }
                }
            }
        }
    }

    pub(super) fn render(&mut self, frame: Frame) -> &[u8] {
        self.pixels.fill([0; 4]);
        let elapsed = frame.elapsed.as_secs_f32() * 1000.0;
        let exit = frame.exit.unwrap_or_default().as_secs_f32() * 1000.0;
        let slide = if frame.animated { unit((elapsed + exit) / SLIDE) } else { 1.0 };
        let fade = smooth((exit - TEXT_OUT - COLLAPSE - HOLD) / FADE);
        if fade >= 1.0 || (!frame.animated && frame.exit.is_some()) {
            return self.pixels.as_flattened();
        }
        let t = unit((exit - TEXT_OUT) / COLLAPSE);
        let w = 190 - (161.0 * smooth(t)).round() as usize;
        let h = 57 - (28.0 * smooth(t * 1.6)).round() as usize;
        let travel = 1.0 - slide * slide + 1.0 - (1.0 - t).powi(3);
        let x = (travel * 28.0).round() as usize + 190 - w;
        self.rect(x + 4, 4, w, h, [0, 0, 0, 89]);
        self.rect(x, 0, w, h, BORDER);
        self.rect(x + 1, 1, w - 2, 27, TOP);
        if h > 29 {
            self.rect(x + 1, 28, w - 2, 1, RULE);
            self.rect(x + 1, 29, w - 2, h - 30, BOTTOM);
        }
        let field_fade = 1.0 - smooth(exit / TEXT_OUT);
        let reveal = if frame.animated { unit((elapsed - REVEAL) / FIELD_TIME) } else { 1.0 };
        self.fields(frame, reveal, field_fade);
        let blink = if frame.animated && (SLIDE..REVEAL).contains(&elapsed) {
            ((elapsed - SLIDE) / BLINK * std::f32::consts::PI).sin().powi(2) * 0.92 * field_fade
        } else {
            0.0
        };
        let phase = ((elapsed - REVEAL - FIELD_TIME) % 2000.0) / 2000.0;
        let pulse = if frame.animated { (unit((phase - 0.32) / 0.44) * std::f32::consts::PI).sin().powi(2) * field_fade } else { 0.0 };
        let morph = smooth((t - 0.32) / 0.68);
        self.mark(x, morph, mix(mix(RED, WHITE, pulse.max(morph)), TOP, blink));
        let alpha = smooth(slide * 2.6) * (1.0 - fade);
        if alpha < 1.0 {
            for channel in self.pixels.as_flattened_mut() {
                *channel = (*channel as f32 * alpha).round() as u8;
            }
        }
        self.pixels.as_flattened()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ms: u64) -> Frame {
        Frame { elapsed: Duration::from_millis(ms), exit: None, animated: true, width: 5120, height: 1440, fps: 60, bytes: 1_042_000_000 }
    }

    #[test]
    fn two_blinks_then_cascade_in_reading_order() {
        let mut r = Renderer::new();
        assert!(r.render(frame(0)).iter().all(|&c| c == 0));
        for ms in [160, 330, 500, 670, 840] {
            r.render(frame(ms));
            assert_eq!(r.pixels[14 * WIDTH + 14] == RED, ms != 330 && ms != 670);
            assert!((1..28).all(|y| r.pixels[y * WIDTH + 22..y * WIDTH + 189].iter().all(|&p| p == TOP)));
        }
        for (i, ms) in [870, 930, 990, 1050].into_iter().enumerate() {
            r.render(frame(ms));
            for (j, (x, y, bg)) in [(23, 1, TOP), (105, 1, TOP), (1, 29, BOTTOM), (105, 29, BOTTOM)].into_iter().enumerate() {
                let visible = (y..y + 27).any(|row| r.pixels[row * WIDTH + x..row * WIDTH + x + 78].iter().any(|&p| p != bg));
                assert_eq!(visible, j <= i);
            }
        }
    }

    #[test]
    fn shadow_is_flat_and_save_only_uses_top_row() {
        let mut r = Renderer::new();
        r.render(frame(5000));
        assert_eq!(r.pixels[4 * WIDTH + 190], [0, 0, 0, 89]);
        assert_eq!(r.pixels[60 * WIDTH + 193], [0, 0, 0, 89]);
        assert_eq!(r.pixels[60 * WIDTH + 194], [0; 4]);
        for stop in [480, 1279] {
            r.render(Frame { exit: Some(Duration::from_millis(stop)), ..frame(5000) });
            assert_eq!(r.pixels.iter().filter(|p| p[3] == 255).count(), 29 * 29);
            assert!(!r.pixels.contains(&BOTTOM));
            assert!(r.pixels.contains(&WHITE));
        }
        assert!(r.render(Frame { exit: Some(Duration::from_millis(1480)), ..frame(5000) }).iter().all(|&c| c == 0));
    }

    #[test]
    fn interrupted_animation_stays_premultiplied_and_in_bounds() {
        let mut r = Renderer::new();
        for elapsed in [0, 80, 330, 900, 4100] {
            for ms in (0..=1480).step_by(31) {
                r.render(Frame { exit: Some(Duration::from_millis(ms)), ..frame(elapsed) });
                assert!(r.pixels.iter().all(|[b, g, r, a]| b <= a && g <= a && r <= a));
            }
        }
    }

    #[test]
    fn instant_mode_and_decimal_units() {
        let mut r = Renderer::new();
        let still = Frame { animated: false, ..frame(0) };
        r.render(still);
        assert_eq!(r.pixels[0], BORDER);
        assert_eq!(r.pixels[14 * WIDTH + 14], RED);
        assert!(r.render(Frame { exit: Some(Duration::ZERO), ..still }).iter().all(|&c| c == 0));
        assert_eq!(file_size(999_900_000), ("999.9".into(), "MB"));
        assert_eq!(file_size(1_000_000_000), ("1.000".into(), "GB"));
        assert_eq!(file_size(1_000_000_000_000), ("1.000".into(), "TB"));
    }
}
