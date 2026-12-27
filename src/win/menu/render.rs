//! Layout and drawing of the quick menu. Positions are in logical pixels and
//! every edge is rounded to whole screen pixels, so lines stay crisp at any scale.

use super::{Action, Audio, Model, Rec};
use crate::icon_grid;
use crate::win::fonts;
use ab_glyph::{point, Font, FontRef, ScaleFont};
use eframe::egui::Color32;

pub const WIDTH: i32 = 348;
pub const HEIGHT: i32 = 244;

const LEFT: i32 = 12;
const RIGHT: i32 = WIDTH - 10;
/// Space above and below each group of controls.
const PAD: i32 = 8;
const GAP: i32 = 4;
const HEADER: i32 = 35;
const CELLS: i32 = 76;
const CELL_W: i32 = (RIGHT - CELLS - GAP) / 2;
const CELL_H: i32 = 42;
const GRID: i32 = HEADER + 1 + PAD;
const RULE: i32 = GRID + 2 * CELL_H + GAP + PAD;
const MIC: i32 = RULE + 1 + PAD;
const MIC_H: i32 = 20;
const TRACKS: i32 = MIC + MIC_H + PAD;
const TRACKS_H: i32 = 26;
const FOOTER: i32 = TRACKS + TRACKS_H + PAD;

const REGION: [&str; 11] = [
    "###.###.###",
    "#.........#",
    "#.........#",
    "...........",
    "#.........#",
    "#.........#",
    "#.........#",
    "...........",
    "#.........#",
    "#.........#",
    "###.###.###",
];
const SCREEN: [&str; 11] = [
    "...........",
    "###########",
    "#.........#",
    "#.........#",
    "#.........#",
    "#.........#",
    "#.........#",
    "###########",
    ".....#.....",
    "...#####...",
    "...........",
];
const REC_REGION: [&str; 11] = [
    "###.###.###",
    "#.........#",
    "#.........#",
    "....###....",
    "#..#####..#",
    "#..#####..#",
    "#..#####..#",
    "....###....",
    "#.........#",
    "#.........#",
    "###.###.###",
];
const REC_SCREEN: [&str; 11] = [
    "...........",
    "###########",
    "#....#....#",
    "#...###...#",
    "#..#####..#",
    "#...###...#",
    "#....#....#",
    "###########",
    ".....#.....",
    "...#####...",
    "...........",
];
const STOP: [&str; 11] = [
    "...........",
    ".#########.",
    ".#########.",
    ".#########.",
    ".#########.",
    ".#########.",
    ".#########.",
    ".#########.",
    ".#########.",
    ".#########.",
    "...........",
];
const FOLDER: [&str; 11] = [
    "...........",
    ".####......",
    "######.....",
    "###########",
    "#.........#",
    "#.........#",
    "#.........#",
    "#.........#",
    "#.........#",
    "###########",
    "...........",
];
const GEAR: [&str; 11] = [
    "....###....",
    ".#..###..#.",
    "..#######..",
    "..##...##..",
    "###.....###",
    "###.....###",
    "###.....###",
    "..##...##..",
    "..#######..",
    ".#..###..#.",
    "....###....",
];
const EXIT: [&str; 11] = [
    "...........",
    ".##.....##.",
    ".###...###.",
    "..###.###..",
    "...#####...",
    "....###....",
    "...#####...",
    "..###.###..",
    ".###...###.",
    ".##.....##.",
    "...........",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }

    fn mid(&self) -> i32 {
        self.y + self.h / 2
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Item {
    pub action: Action,
    pub rect: Rect,
    pub enabled: bool,
}

pub fn items(m: &Model) -> Vec<Item> {
    use Action::*;
    let cell = |col: i32, row: i32| Rect { x: CELLS + col * (CELL_W + GAP), y: GRID + row * (CELL_H + GAP), w: CELL_W, h: CELL_H };
    let mut v = Vec::new();
    let mut add = |action, rect, enabled| v.push(Item { action, rect, enabled });
    add(ShotRegion, cell(0, 0), true);
    add(ShotScreen, cell(0, 1), true);
    if m.rec == Rec::Idle {
        let can_record = m.audio != Audio::NoFfmpeg;
        add(RecRegion, cell(1, 0), can_record);
        add(RecScreen, cell(1, 1), can_record);
    } else {
        add(Stop, Rect { h: 2 * CELL_H + GAP, ..cell(1, 0) }, m.rec != Rec::Saving);
    }
    // Audio is fixed once a recording starts.
    let idle = m.rec == Rec::Idle;
    let sound = idle && matches!(m.audio, Audio::Ready | Audio::MicOnly);
    add(Mic, Rect { x: 1, y: MIC - 4, w: WIDTH - 2, h: MIC_H + 8 }, sound);
    if m.audio.has_tracks() {
        let tracks = sound && m.audio == Audio::Ready && m.mic;
        add(Mixed, Rect { x: RIGHT - 146, y: TRACKS, w: 60, h: TRACKS_H }, tracks);
        add(Separate, Rect { x: RIGHT - 86, y: TRACKS, w: 86, h: TRACKS_H }, tracks);
    }
    for (i, action) in [Pictures, Videos, Settings, Exit].into_iter().enumerate() {
        let edge = |i: i32| 1 + (WIDTH - 2) * i / 4;
        let (a, b) = (edge(i as i32), edge(i as i32 + 1));
        add(action, Rect { x: a, y: FOOTER + 1, w: b - a, h: HEIGHT - FOOTER - 2 }, true);
    }
    v
}

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    scale: f32,
    /// BGRA, top row first.
    pub px: Vec<[u8; 4]>,
}

impl Canvas {
    pub fn new(scale: f32) -> Self {
        let size = |v: i32| (v as f32 * scale).round() as usize;
        let (w, h) = (size(WIDTH), size(HEIGHT));
        Self { w, h, scale, px: vec![[0, 0, 0, 255]; w * h] }
    }

    fn at(&self, v: i32) -> i32 {
        (v as f32 * self.scale).round() as i32
    }

    fn blend(&mut self, x: i32, y: i32, c: Color32, alpha: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let dst = &mut self.px[y as usize * self.w + x as usize];
        for (d, s) in dst.iter_mut().zip([c.b(), c.g(), c.r()]) {
            *d = (*d as f32 + (s as f32 - *d as f32) * alpha).round() as u8;
        }
    }

    fn fill(&mut self, r: Rect, c: Color32) {
        let (x0, y0, x1, y1) = (self.at(r.x), self.at(r.y), self.at(r.x + r.w), self.at(r.y + r.h));
        self.fill_px(x0, y0, x1, y1, c);
    }

    fn fill_px(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: Color32) {
        for y in y0.max(0)..y1.min(self.h as i32) {
            for x in x0.max(0)..x1.min(self.w as i32) {
                self.px[y as usize * self.w + x as usize] = [c.b(), c.g(), c.r(), 255];
            }
        }
    }

    /// Fill with a border drawn inside the shape.
    fn boxed(&mut self, r: Rect, fill: Color32, border: Color32) {
        let (x0, y0, x1, y1) = (self.at(r.x), self.at(r.y), self.at(r.x + r.w), self.at(r.y + r.h));
        let line = (self.scale.round() as i32).max(1);
        self.fill_px(x0, y0, x1, y1, border);
        self.fill_px(x0 + line, y0 + line, x1 - line, y1 - line, fill);
    }

    fn icon(&mut self, grid: &[&str], x: i32, mid: i32, size: i32, c: Color32) {
        let n = self.at(size).max(1);
        let (x0, y0) = (self.at(x), self.at(mid) - n / 2);
        let px = pixel_ui::render_grid(grid, n as usize, |cell| (cell == b'#').then_some([255; 4]));
        for (i, p) in px.as_chunks::<4>().0.iter().enumerate() {
            if p[3] > 0 {
                self.blend(x0 + i as i32 % n, y0 + i as i32 / n, c, p[3] as f32 / 255.0);
            }
        }
    }

    fn width(&self, font: &FontRef<'static>, size: f32, text: &str) -> f32 {
        let f = scaled(font, size * self.scale);
        text.chars().map(|c| f.h_advance(f.glyph_id(c))).sum()
    }

    /// Text centered on `mid`. `x` is its left edge, or its right edge when `right`.
    fn text(&mut self, font: &FontRef<'static>, size: f32, text: &str, (x, mid): (i32, i32), right: bool, c: Color32) {
        let mut pen = self.at(x) as f32;
        if right {
            pen -= self.width(font, size, text);
        }
        self.text_px(font, size, text, (pen.round(), mid), c);
    }

    fn text_px(&mut self, font: &FontRef<'static>, size: f32, text: &str, (mut pen, mid): (f32, i32), c: Color32) {
        let f = scaled(font, size * self.scale);
        let baseline = (self.at(mid) as f32 + (f.ascent() + f.descent()) * 0.5).round();
        for ch in text.chars() {
            let id = f.glyph_id(ch);
            if let Some(o) = f.outline_glyph(id.with_scale_and_position(f.scale(), point(pen, baseline))) {
                let min = o.px_bounds().min;
                o.draw(|x, y, a| self.blend(min.x as i32 + x as i32, min.y as i32 + y as i32, c, a.min(1.0)));
            }
            pen += f.h_advance(id);
        }
    }
}

fn scaled<'a>(font: &'a FontRef<'static>, px: f32) -> ab_glyph::PxScaleFont<&'a FontRef<'static>> {
    let scale = font.pt_to_px_scale(px * 0.75).unwrap_or(px.into());
    font.as_scaled(scale)
}

pub fn draw(m: &Model, selected: Option<Action>, scale: f32) -> Canvas {
    use Action::*;
    let (pal, edge) = (m.pal, m.edge);
    let (body, title) = (&fonts::get().body, &fonts::get().title);
    let mut c = Canvas::new(scale);
    c.boxed(Rect { x: 0, y: 0, w: WIDTH, h: HEIGHT }, pal.bg, edge);

    c.fill(Rect { x: 1, y: 1, w: WIDTH - 2, h: HEADER - 1 }, pal.card);
    c.fill(Rect { x: 1, y: HEADER, w: WIDTH - 2, h: 1 }, pal.card_border);
    c.icon(&icon_grid::GRID, 10, HEADER / 2 + 1, 22, pal.accent);
    c.text(title, 20.0, "HDRSnap", (40, HEADER / 2 + 1), false, pal.text);
    c.text(body, 11.0, &m.hotkey, (RIGHT, HEADER / 2 + 1), true, pal.weak);

    for (row, name) in ["Region", "Screen"].into_iter().enumerate() {
        c.text(body, 13.0, name, (LEFT, GRID + row as i32 * (CELL_H + GAP) + CELL_H / 2), false, pal.weak);
    }
    c.fill(Rect { x: 1, y: RULE, w: WIDTH - 2, h: 1 }, pal.card_border);
    let tracks_label = match m.audio {
        Audio::Gif => "GIFs have no sound",
        Audio::NoFfmpeg => "Recording needs ffmpeg.exe",
        _ => "Tracks",
    };
    let items = items(m);
    let tracks_on = items.iter().any(|i| i.action == Mixed && i.enabled);
    let label_ink = if m.audio.has_tracks() && !tracks_on { pal.off } else { pal.weak };
    c.text(body, 13.0, tracks_label, (LEFT, TRACKS + TRACKS_H / 2), false, label_ink);
    c.fill(Rect { x: 1, y: FOOTER, w: WIDTH - 2, h: HEIGHT - FOOTER - 1 }, pal.card);
    c.fill(Rect { x: 1, y: FOOTER, w: WIDTH - 2, h: 1 }, pal.card_border);

    for Item { action, rect, enabled } in items {
        let on = enabled && selected == Some(action);
        let ink = match (enabled, on) {
            (false, _) => pal.off,
            (true, true) => pal.accent_ink,
            _ => pal.text,
        };
        let hint = if on || !enabled { ink } else { pal.weak };
        let mid = rect.mid();
        let mut cell = |icon: &[&str], text: &str, key: &str| {
            c.boxed(rect, if on { pal.accent } else { pal.card }, if on { pal.accent } else { pal.card_border });
            c.icon(icon, rect.x + 10, mid, 16, ink);
            c.text(body, 13.0, text, (rect.x + 34, mid), false, ink);
            c.text(body, 11.0, key, (rect.x + rect.w - 10, mid), true, hint);
        };
        match action {
            ShotRegion => cell(&REGION, "Capture", "1"),
            ShotScreen => cell(&SCREEN, "Capture", "2"),
            RecRegion => cell(&REC_REGION, "Record", "3"),
            RecScreen => cell(&REC_SCREEN, "Record", "4"),
            Stop => {
                let text = match m.rec {
                    Rec::Starting => "Cancel".into(),
                    Rec::Active(s) if s >= 3600 => format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60),
                    Rec::Active(s) => format!("Stop {}:{:02}", s / 60, s % 60),
                    _ => "Saving".into(),
                };
                cell(&STOP, &text, "");
            }
            Mic => {
                if on {
                    c.fill(rect, pal.accent);
                }
                let square = Rect { x: LEFT, y: mid - 8, w: 16, h: 16 };
                let checked = m.mic && m.audio != Audio::Gif;
                let fill = match (checked, on, enabled) {
                    (true, true, _) => pal.accent_ink,
                    (true, _, true) => pal.accent,
                    (true, _, false) => pal.track,
                    (false, true, _) => pal.accent,
                    _ => pal.bg,
                };
                let border = match (on, enabled) {
                    (true, _) => pal.accent_ink,
                    (_, false) => pal.track,
                    _ if checked => pal.accent,
                    _ => edge,
                };
                c.boxed(square, fill, border);
                c.text(body, 13.0, "Record microphone", (LEFT + 26, mid), false, ink);
                c.text(body, 11.0, "M", (RIGHT - 10, mid), true, hint);
            }
            Mixed | Separate => {
                let chosen = (action == Separate) == m.separate;
                let (fill, ink) = match (enabled, on, chosen) {
                    (false, _, true) => (pal.track, pal.weak),
                    (false, _, false) => (pal.bg, pal.off),
                    (true, true, _) => (pal.text, pal.bg),
                    (true, false, true) => (pal.accent, pal.accent_ink),
                    _ => (pal.control, pal.text),
                };
                // The two halves share their middle line.
                let wide = if action == Mixed { Rect { w: rect.w + 1, ..rect } } else { rect };
                c.boxed(wide, fill, if enabled { edge } else { pal.track });
                let name = if action == Mixed { "Mixed" } else { "Separate" };
                let w = c.width(body, 13.0, name);
                let x = (c.at(rect.x) as f32 + (c.at(rect.x + rect.w) - c.at(rect.x)) as f32 * 0.5 - w * 0.5).round();
                c.text_px(body, 13.0, name, (x, mid), ink);
            }
            Pictures | Videos | Settings | Exit => {
                if on {
                    c.fill(rect, pal.accent);
                }
                if action != Pictures {
                    c.fill(Rect { w: 1, ..rect }, pal.card_border);
                }
                let (icon, name): (&[&str], _) = match action {
                    Pictures => (&FOLDER, "Pictures"),
                    Videos => (&FOLDER, "Videos"),
                    Settings => (&GEAR, "Settings"),
                    _ => (&EXIT, "Exit"),
                };
                let text = c.width(body, 11.0, name) / scale;
                let x = rect.x + ((rect.w as f32 - text - 17.0) * 0.5).round() as i32;
                c.icon(icon, x, mid, 11, ink);
                c.text(body, 11.0, name, (x + 17, mid), false, ink);
            }
        }
    }
    c
}
