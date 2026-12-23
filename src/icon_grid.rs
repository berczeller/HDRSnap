//! App icon: the "camera-film" icon from Pixicons by POC studio (MIT), fill style,
//! drawn on an 11x11 grid. The title bar draws it in the palette's accent; the exe
//! and tray icons in assets/ are rendered from it by `regenerate_icon_files` below.

pub const GRID: [&str; 11] = [
    ".#####.....",
    "#.###.#....",
    "#.....#....",
    "##########.",
    "#...##.#.##",
    "#...#######",
    "#...#######",
    "#...#######",
    "#...##.#.##",
    "#...######.",
    ".#####.....",
];

/// The executable and tray keep their orange icon across all palettes.
pub const ORANGE: [u8; 4] = [0xff, 0x96, 0x46, 0xff];

/// The icon in one color, `size` x `size` RGBA.
pub fn render(size: usize, color: [u8; 4]) -> Vec<u8> {
    pixel_ui::render_grid(&GRID, size, |c| (c == b'#').then_some(color))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tray icon while recording.
    const RED: [u8; 4] = [0xf0, 0x48, 0x3e, 0xff];
    const ICO_SIZES: [usize; 9] = [16, 20, 24, 32, 40, 48, 64, 128, 256];

    fn png(size: usize, rgba: &[u8]) -> Vec<u8> {
        let mut buf = Vec::new();
        let mut enc = png::Encoder::new(&mut buf, size as u32, size as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::High);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(rgba).unwrap();
        w.finish().unwrap();
        buf
    }

    /// Windows .ico holding one PNG per size.
    fn ico(color: [u8; 4]) -> Vec<u8> {
        let images: Vec<Vec<u8>> = ICO_SIZES.iter().map(|&s| png(s, &render(s, color))).collect();
        let mut out = vec![0, 0, 1, 0];
        out.extend_from_slice(&(ICO_SIZES.len() as u16).to_le_bytes());
        let mut offset = 6 + 16 * ICO_SIZES.len();
        for (&s, img) in ICO_SIZES.iter().zip(&images) {
            let dim = if s >= 256 { 0 } else { s as u8 };
            out.extend_from_slice(&[dim, dim, 0, 0]);
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&32u16.to_le_bytes());
            out.extend_from_slice(&(img.len() as u32).to_le_bytes());
            out.extend_from_slice(&(offset as u32).to_le_bytes());
            offset += img.len();
        }
        images.iter().for_each(|i| out.extend_from_slice(i));
        out
    }

    fn files() -> [(&'static str, Vec<u8>); 3] {
        [("app.ico", ico(ORANGE)), ("rec.ico", ico(RED)), ("icon64.png", png(64, &render(64, ORANGE)))]
    }

    /// Writes the icon files. Run after changing the grid or colors:
    /// `cargo test --bin HDRSnap -- --ignored regenerate_icon_files`
    #[test]
    #[ignore]
    fn regenerate_icon_files() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
        for (name, bytes) in files() {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
    }

    #[test]
    fn icon_files_match_the_grid() {
        let committed: [&[u8]; 3] =
            [include_bytes!("../assets/app.ico"), include_bytes!("../assets/rec.ico"), include_bytes!("../assets/icon64.png")];
        for ((name, fresh), old) in files().iter().zip(committed) {
            assert!(fresh.as_slice() == old, "assets/{name} is out of date; run regenerate_icon_files");
        }
    }

    #[test]
    fn grid_is_square() {
        assert!(GRID.iter().all(|r| r.len() == GRID.len()));
    }
}
