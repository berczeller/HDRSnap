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
- A quick menu at the pointer with a customizable shortcut.
- Optional cursor capture.

## Requirements

- Windows 10 or 11, x64.
- A DirectX 11 GPU for Desktop Duplication. Without one, HDRSnap falls back to GDI capture, which can't handle HDR.
- `ffmpeg.exe` for recording. The portable ZIP includes it.

## Install

1. Download the portable ZIP from [Releases](https://github.com/berczeller/HDRSnap/releases).
2. Extract the whole folder somewhere you can write to and run `HDRSnap.exe`.

HDRSnap keeps settings and logs beside the executable. New installs save screenshots to Pictures and recordings to Videos. Upgrades keep your existing capture folders. Change them in **Settings > General**.

If you used the installer, exit the old tray app and copy `%APPDATA%\HDRSnap\settings.json` into the portable folder before starting it. Existing captures stay where they are.

## Updates

HDRSnap checks GitHub one minute after startup and every six hours. In **Settings > About > Updates**, you can turn off automatic checks, check now or install a newer release. HDRSnap verifies the portable ZIP against `SHA256SUMS.txt` before replacing app files and restarting. Your settings and captures stay in place.

## Usage

Press `Alt+F12` or right-click the white camera icon in the tray to open the quick menu. Double-click the tray icon to open Settings. The first launch walks you through the shortcut, folders and formats.

| Quick menu key | Action |
|---|---|
| `1` | Capture a region. |
| `2` | Capture the full screen. |
| `3` | Record a region or stop recording. |
| `4` | Record the full screen. |
| `M` | Toggle the microphone before recording. |

- Drag to select a region, hold `Shift` for a square or click a window. `Enter` selects the monitor under the pointer. `Esc` cancels.
- While recording, press the menu shortcut or click the white tray icon to stop and save.
- **Settings > Recording > Recording indicator** lets you pick a corner or turn the indicator off. New installs use the top right. Windows must support capture exclusion for the indicator to appear.
- The indicator shows elapsed time, the amount of data written so far, output resolution and selected frame rate. The final file size can differ, especially for GIFs. Turn off **Animate indicator** to skip the transitions.
- Under **Settings > Recording > Output resolution**, choose a maximum height for MP4 or WebM. For example, 1080p turns a 5120 × 1440 capture into 3840 × 1080. Smaller captures keep their original size.
- Full screen recording covers one monitor, the one under the cursor or the primary one (**Settings > Recording**).
- **Settings > Recording > Audio** turns on system audio and the microphone. MP4 uses AAC, WebM uses Opus and GIFs have no sound. With **Separate tracks**, most players only play the first track.
- **Settings > HDR** has the roll-off controls, each display's HDR state and a GPU self test.
- Command line: `--capture`, `--record=<seconds>`, `--menu`, `--settings`, `--setup`, `--selftest-gpu`.

## Troubleshooting

| Problem | Fix |
|---|---|
| A hotkey does nothing. | Another app already uses it, and HDRSnap shows a notification. Pick another one in **Settings > Hotkeys**. |
| Print Screen opens the Snipping Tool. | Turn off **Use the Print screen key to open screen capture** in Windows' keyboard settings. HDRSnap warns and links there when it's on. |
| Recording is greyed out in the tray menu. | `ffmpeg.exe` is missing next to `HDRSnap.exe`. |
| Colors look washed out. | Check `hdrsnap.log` for `warning:` or `using GDI` lines and open an issue with them. |

## Credits

**Author:** Tom Berczeller

- Camera icon: "camera-film" from [Pixicons](https://www.pixicons.io/icons/camera-film) by POC studio (MIT).
- [Jersey 15](https://github.com/scfried/soft-type-jersey) by The Soft Type Project Authors and [Departure Mono](https://github.com/rektdeckard/departure-mono) by Helena Zhang (SIL Open Font License 1.1).
- [pixel-ui](https://github.com/berczeller/pixel-ui) for the settings window's look.
- [FFmpeg](https://ffmpeg.org), Windows build by [gyan.dev](https://www.gyan.dev/ffmpeg/builds/), bundled as `ffmpeg.exe`.
- [egui / eframe](https://github.com/emilk/egui) by Emil Ernerfeldt.
- [windows-rs](https://github.com/microsoft/windows-rs) by Microsoft.
- [png](https://github.com/image-rs/image-png) by the image-rs team, [jpeg-encoder](https://github.com/vstroebel/jpeg-encoder) by Volker Ströbel.
- [serde](https://serde.rs) by David Tolnay and contributors.

## License

Released under the [MIT License](LICENSE), © 2026 Tom Berczeller.

`ffmpeg.exe` is a separate program licensed under the GPL v3 and only run as an external process; see `FFMPEG-LICENSE.txt`. The Rust dependencies are MIT or Apache-2.0. The icon and fonts keep their own licenses, listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
