use super::render::{draw, Rect, HEIGHT, WIDTH};
use super::*;
use crate::ui::Theme;

fn model(palette: &str) -> Model {
    let theme = Theme::new(palette);
    Model {
        pal: theme.base,
        edge: theme.base.control_border,
        hotkey: "Alt+F12".into(),
        mic: true,
        separate: false,
        audio: Audio::Ready,
        rec: Rec::Idle,
    }
}

fn variants() -> Vec<Model> {
    let base = model("Dark");
    let mut v = Vec::new();
    for audio in [Audio::Ready, Audio::MicOnly, Audio::Gif, Audio::NoFfmpeg] {
        for rec in [Rec::Idle, Rec::Starting, Rec::Active(83), Rec::Saving] {
            for mic in [false, true] {
                v.push(Model { audio, rec, mic, ..base.clone() });
            }
        }
    }
    v
}

#[test]
fn items_stay_inside_and_never_overlap() {
    for m in variants() {
        let list = items(&m);
        for (i, a) in list.iter().enumerate() {
            let Rect { x, y, w, h } = a.rect;
            assert!(x >= 1 && y >= 1 && x + w < WIDTH && y + h < HEIGHT, "{:?}", a);
            for b in &list[i + 1..] {
                let apart = x + w <= b.rect.x || b.rect.x + b.rect.w <= x || y + h <= b.rect.y || b.rect.y + b.rect.h <= y;
                assert!(apart, "{a:?} overlaps {b:?}");
            }
        }
    }
}

#[test]
fn choices_follow_the_recording_state_and_format() {
    let on = |m: &Model, a| items(m).iter().any(|i| i.action == a && i.enabled);
    let idle = model("Dark");
    assert!(on(&idle, Action::RecRegion) && on(&idle, Action::Separate) && !on(&idle, Action::Stop));
    let quiet = Model { mic: false, ..idle.clone() };
    assert!(on(&quiet, Action::Mic) && !on(&quiet, Action::Separate));
    let gif = Model { audio: Audio::Gif, ..idle.clone() };
    assert!(on(&gif, Action::RecScreen) && !on(&gif, Action::Mic) && !on(&gif, Action::Mixed));
    let missing = Model { audio: Audio::NoFfmpeg, ..idle.clone() };
    assert!(on(&missing, Action::ShotScreen) && !on(&missing, Action::RecScreen));
    let active = Model { rec: Rec::Active(5), ..idle.clone() };
    assert!(on(&active, Action::Stop) && on(&active, Action::ShotRegion) && !on(&active, Action::RecScreen) && !on(&active, Action::Mic));
    assert!(!on(&Model { rec: Rec::Saving, ..idle }, Action::Stop));
    for m in variants() {
        assert!(on(&m, Action::Exit) && on(&m, Action::Settings));
    }
}

#[test]
fn menu_stays_on_the_monitor_under_the_pointer() {
    let area = RECT { left: -1920, top: -200, right: 0, bottom: 880 };
    let size = (WIDTH, HEIGHT);
    for (x, y) in [(-1920, -200), (-1, -200), (-1920, 879), (-1, 879), (-900, 300)] {
        let p = place(POINT { x, y }, size, area);
        assert!(p.x >= area.left && p.y >= area.top && p.x + size.0 <= area.right && p.y + size.1 <= area.bottom);
        // The pointer always touches the menu.
        assert!((p.x..=p.x + size.0).contains(&x) && (p.y..=p.y + size.1).contains(&y));
    }
}

#[test]
fn arrow_keys_reach_every_enabled_item() {
    for m in variants() {
        let list = items(&m);
        let mut seen = vec![neighbor(&list, None, (0, 1)).unwrap()];
        let mut i = 0;
        while i < seen.len() {
            for dir in [(0, 1), (0, -1), (1, 0), (-1, 0)] {
                let next = neighbor(&list, Some(seen[i]), dir).unwrap();
                if !seen.contains(&next) {
                    seen.push(next);
                }
            }
            i += 1;
        }
        for item in list.iter().filter(|i| i.enabled) {
            assert!(seen.contains(&item.action), "{:?} with {:?}/{:?}", item.action, m.audio, m.rec);
        }
    }
    let list = items(&model("Dark"));
    assert_eq!(neighbor(&list, Some(Action::ShotRegion), (1, 0)), Some(Action::RecRegion));
    assert_eq!(neighbor(&list, Some(Action::ShotRegion), (0, 1)), Some(Action::ShotScreen));
}

#[test]
fn selection_changes_only_its_item() {
    let m = model("Dark");
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let plain = draw(&m, None, scale);
        for item in items(&m).into_iter().filter(|i| i.enabled) {
            let hot = draw(&m, Some(item.action), scale);
            let edge = |v: i32| (v as f32 * scale).round() as usize;
            let Rect { x, y, w, h } = item.rect;
            let mut changed = 0;
            for (i, (a, b)) in plain.px.iter().zip(&hot.px).enumerate() {
                if a != b {
                    changed += 1;
                    let (px, py) = (i % plain.w, i / plain.w);
                    assert!((edge(x)..=edge(x + w)).contains(&px) && (edge(y)..=edge(y + h)).contains(&py), "{:?}", item.action);
                }
            }
            assert!(changed > 50, "{:?}", item.action);
        }
    }
}

/// Drives the real window with messages: `cargo test -- --ignored live_menu`
#[test]
#[ignore]
fn live_menu_reports_choices_and_closes() {
    const NOTE: u32 = WM_APP + 9;
    unsafe {
        let owner =
            CreateWindowExW(Default::default(), w!("STATIC"), w!("menu test"), WS_POPUP, 0, 0, 1, 1, None, None, None, None).unwrap();
        let pump = || {
            let (mut msg, mut got) = (MSG::default(), Vec::new());
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == NOTE && msg.wParam.0 != REFRESH {
                    got.push((Action::from_id(msg.wParam.0).unwrap(), msg.lParam.0));
                }
                DispatchMessageW(&msg);
            }
            got
        };
        let at = POINT { x: 200, y: 200 };
        let send = |vk: VIRTUAL_KEY| {
            let hwnd = with(|s| s.hwnd).unwrap();
            SendMessageW(hwnd, WM_KEYDOWN, Some(WPARAM(vk.0 as usize)), Some(LPARAM(0)));
        };
        open(owner, NOTE, model("Dark"), at).unwrap();
        pump();
        assert!(is_open());
        let hwnd = with(|s| s.hwnd).unwrap();
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r).unwrap();
        assert_eq!((r.left, r.top), (200, 200));
        assert!(IsWindowVisible(hwnd).as_bool());
        send(VK_M);
        SendMessageW(hwnd, WM_KEYDOWN, Some(WPARAM(VK_M.0 as usize)), Some(LPARAM(1 << 30)));
        let muted = Model { mic: false, ..model("Dark") };
        update(muted.clone());
        assert_eq!(pump(), [(Action::Mic, 0)]);
        send(VK_M);
        assert_eq!(pump(), [(Action::Mic, 1)]);
        update(model("Dark"));
        let scale = with(|s| s.scale).unwrap();
        let mic = LPARAM((((158.0 * scale) as isize) << 16) | (40.0 * scale) as isize);
        SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(0)), Some(mic));
        assert_eq!(with(|s| s.pressed), Some(Some(Action::Mic)));
        update(muted);
        SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(mic));
        assert!(pump().is_empty());
        assert!(is_open());
        send(VK_ESCAPE);
        assert!(!is_open() && !IsWindow(Some(hwnd)).as_bool());
        open(owner, NOTE, model("Light"), at).unwrap();
        send(VK_3);
        assert_eq!(pump(), [(Action::RecRegion, 0)]);
        assert!(!is_open());
        open(owner, NOTE, Model { rec: Rec::Active(42), ..model("Dark") }, at).unwrap();
        let (hwnd, scale) = with(|s| (s.hwnd, s.scale)).unwrap();
        let mut affinity = 0;
        GetWindowDisplayAffinity(hwnd, &mut affinity).unwrap();
        assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE.0);
        let [x, y] = [320.0, 230.0].map(|v: f32| (v * scale) as isize);
        SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(LPARAM((y << 16) | x)));
        assert!(pump().is_empty() && is_open());
        SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(0)), Some(LPARAM((y << 16) | x)));
        SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(LPARAM((y << 16) | 16)));
        assert!(pump().is_empty() && is_open());
        SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(0)), Some(LPARAM((y << 16) | x)));
        SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(LPARAM((y << 16) | x)));
        assert_eq!(pump(), [(Action::Exit, 0)]);
        assert!(!is_open());
        let _ = DestroyWindow(owner);
    }
}

/// Writes PNG previews: `cargo test -- --ignored menu_previews`
#[test]
#[ignore]
fn menu_previews() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/menu-preview");
    std::fs::create_dir_all(&dir).unwrap();
    let base = model("Dark");
    let shots = [
        ("dark", base.clone(), None, 1.0),
        ("light-hover", model("Light"), Some(Action::RecRegion), 1.0),
        ("light-125", model("Light"), None, 1.25),
        ("windows", model("Windows"), Some(Action::Mic), 1.0),
        ("recording", Model { rec: Rec::Active(83), ..base.clone() }, Some(Action::Stop), 1.0),
        ("gif-125", Model { audio: Audio::Gif, ..base.clone() }, None, 1.25),
        ("quiet-150", Model { mic: false, ..base }, Some(Action::Exit), 1.5),
    ];
    for (name, m, selected, scale) in shots {
        let c = draw(&m, selected, scale);
        let data = c.px.iter().flat_map(|p| [p[2], p[1], p[0]]).collect();
        let img = hdrsnap_core::imageio::RgbImage { width: c.w, height: c.h, data };
        hdrsnap_core::imageio::save_png(&img, &dir.join(format!("{name}.png")), 6).unwrap();
    }
}
