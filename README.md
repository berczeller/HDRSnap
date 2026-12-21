<p align="center"><img src="assets/icon64.png" width="64" alt="HDRSnap"></p>

# HDRSnap

![OS](https://img.shields.io/badge/Windows-10%20%7C%2011-1a9fff?style=flat-square) ![GPU](https://img.shields.io/badge/GPU-DirectX%2011-86dc8f?style=flat-square) ![Language](https://img.shields.io/badge/Rust-stable-c4a7ff?style=flat-square) ![Version](https://img.shields.io/github/v/release/berczeller/HDRSnap?style=flat-square&label=version&color=ffc36b) ![License](https://img.shields.io/badge/license-MIT-6fd6a0?style=flat-square)

---

Every capture tool I tried treated my HDR desktop as SDR, and my screenshots came out washed out or blown out. HDRSnap grabs each monitor in its native format and does the tone mapping itself. It sits in the tray and stays out of the way until you press a hotkey.

## Features

- Region, window and full screen screenshots to PNG or JPG, copied to the clipboard.
- MP4, WebM or GIF recording with NVENC, AMF, Quick Sync or CPU encoders.
- HDR to SDR conversion on the CPU for screenshots and on the GPU for recordings, with an adaptive highlight roll-off.
- Desktop content comes out exactly as with HDR off, at any **SDR content brightness** setting.
- System audio and microphone recording, mixed into one track or kept as separate tracks.
- Hotkey presets (HDRSnap F12, ShareX style, Snipping Tool style) or any custom combination.
- Optional cursor capture.

## Requirements

- Windows 10 or 11, x64.
- A DirectX 11 GPU for Desktop Duplication. Without one, HDRSnap falls back to GDI capture, which can't handle HDR.
- `ffmpeg.exe` for recording. Both release packages include it.

## Install

1. Download `HDRSnap-0.4.0-setup.exe` or `HDRSnap-0.4.0-portable.zip` from [Releases](https://github.com/berczeller/HDRSnap/releases).
2. Run the installer, or extract the zip anywhere and run `HDRSnap.exe`.

The installer sets it up for your user without an admin prompt (all users is an option), with Start menu entries and an uninstaller. Settings and logs go to `%APPDATA%\HDRSnap`, screenshots to `Pictures\HDRSnap` and recordings to `Videos\HDRSnap`. The portable version keeps settings and captures in its own folder. Outside those folders, HDRSnap only writes the optional start-with-Windows entry under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. `SHA256SUMS.txt` on the release page has the checksums.

## Usage

HDRSnap lives in the tray (orange viewfinder icon). The first launch opens a setup wizard for hotkeys, folders and formats. Double-click the tray icon or pick **Settings...** to change anything later.

| Action | Default hotkey |
|---|---|
| Capture region | `Ctrl+Alt+F12` |
| Capture full screen | `Ctrl+F12` |
| Start / stop recording a region | `Ctrl+Alt+Shift+F12` |
| Start / stop recording full screen | `Ctrl+Shift+F12` |

- In region selection, drag or click a window. `Enter` takes the whole monitor under the cursor, `Esc` or right-click cancels.
- While recording, the tray icon turns red. Click it or press the same hotkey to stop.
- Full screen recording covers one monitor, the one under the cursor or the primary one (**Settings > Recording**).
- **Settings > Recording > Audio** turns on system audio and the microphone. MP4 uses AAC, WebM uses Opus and GIFs have no sound. With **Separate tracks**, most players only play the first track.
- **Settings > HDR** has the roll-off controls, each display's HDR state and a GPU self test.
- Command line: `--capture`, `--record=<seconds>`, `--settings`, `--setup`, `--selftest-gpu`.

## Troubleshooting

| Problem | Fix |
|---|---|
| A hotkey does nothing. | Another app already uses it, and HDRSnap shows a notification. Pick another one in **Settings > Hotkeys**. |
| Print Screen opens the Snipping Tool. | Turn off **Use the Print screen key to open screen capture** in Windows' keyboard settings. HDRSnap warns and links there when it's on. |
| Recording is greyed out in the tray menu. | `ffmpeg.exe` is missing next to `HDRSnap.exe`. |
| Colors look washed out. | Check `hdrsnap.log` for `warning:` or `using GDI` lines and open an issue with them. |

## Credits

**Author:** Tom Berczeller

- [FFmpeg](https://ffmpeg.org), Windows build by [gyan.dev](https://www.gyan.dev/ffmpeg/builds/), bundled as `ffmpeg.exe`.
- [egui / eframe](https://github.com/emilk/egui) by Emil Ernerfeldt.
- [windows-rs](https://github.com/microsoft/windows-rs) by Microsoft.
- [png](https://github.com/image-rs/image-png) by the image-rs team, [jpeg-encoder](https://github.com/vstroebel/jpeg-encoder) by Volker Ströbel.
- [serde](https://serde.rs) by David Tolnay and contributors.
- [Inno Setup](https://jrsoftware.org/isinfo.php) by Jordan Russell and Martijn Laan, for the installer.

## License

Released under the [MIT License](LICENSE), © 2026 Tom Berczeller.

`ffmpeg.exe` is a separate program licensed under the GPL v3 and only run as an external process; see `FFMPEG-LICENSE.txt`. The Rust dependencies are MIT or Apache-2.0.
