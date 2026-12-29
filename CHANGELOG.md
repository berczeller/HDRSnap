# Changelog

All notable changes to this project are documented here. The format follows Keep a Changelog and the project uses Semantic Versioning.

## [0.8.1] - 2026-12-29

### Fixed
- Screenshots and region previews could appear black, and recordings could start with a black frame. HDRSnap now waits for a desktop image when capture starts or reconnects.
- If a display changes size or becomes unavailable during setup, HDRSnap checks the capture area again and reports a failure if it can't capture the selected display.

## [0.8.0] - 2026-12-27

### Added
- Press `Alt+F12` or right-click the tray icon to open the quick menu at the pointer. Choose a screenshot or recording, toggle the microphone or switch between mixed and separate audio tracks.
- Hold `Shift` while dragging to select a square region.
- The Windows theme follows your system colors. You can also add HDRSnap to the desktop right-click menu in Settings > General.

### Changed
- One customizable shortcut replaces the four capture hotkeys. While recording, press it again to stop and save.
- Capture filenames now use the active app's name and a timestamp. Custom filename prefixes are retired.
- New installs save screenshots to Pictures and recordings to Videos, with the recording indicator in the top right. Upgrades keep your capture folders and indicator position.
- Update controls moved to Settings > About.

## [0.7.0] - 2026-12-27

### Added
- A recording indicator shows elapsed time, data written, output resolution and selected frame rate. It starts in the top left. You can move it to any corner, turn off animations or hide it.
- A floppy disk appears after a successful save when animations are on.
- MP4 and WebM recordings can use a lower output resolution while keeping the original aspect ratio. Smaller captures stay at their original size.

### Changed
- Dark is the default theme. Light uses inverted colors. Existing Neutral settings switch to Dark.
- The camera icon is mint in the app and stays white in the tray during recording.

## [0.6.0] - 2026-12-26

### Fixed
- HDR recordings avoid an extra color conversion that could slow down ultrawide capture.
- Video keeps its original timing when the encoder falls behind.
- System audio and microphone capture run independently of the video encoder. Audio resumes after temporary queue stalls.
- HDRSnap keeps the original streams if it detects an incomplete merge.

### Changed
- HDRSnap checks recording performance at the selected resolution and frame rate.
- Recording warnings stay visible in the tray and appear again when you stop.
- HDRSnap keeps separate logs for video encoding, audio encoding and final conversion.

## [0.5.1] - 2026-12-23

### Changed
- Choose Neutral, Dark or Light in Settings. Neutral is the default.
- HDRSnap maps your previous palette to one of the three new themes.
- About groups credits, licenses and diagnostics below the project link.
- Updates shows your version and lets you choose automatic or manual checks. You still choose when to install.

### Fixed
- Text stays readable when you hover over or press buttons.

## [0.5.0] - 2026-12-23

### Added
- Settings now has five color palettes and an Updates page.
- HDRSnap checks GitHub for updates automatically. You choose when to install and restart.

### Changed
- HDRSnap is now portable only. Settings, logs and new captures stay beside the app by default.
- The setup wizard and Settings use a new layout and camera icon.

### Fixed
- You can retry a failed settings save without losing your edits.
- Windows file properties now show the correct HDRSnap version.

## [0.4.0] - 2026-12-21

### Added
- HDRSnap warns you if a selected audio source fails.
- The recording log includes capture time, repeated frames and encoder queue usage.

### Changed
- Screenshots and microphone detection run in the background.
- Recording reuses capture buffers and limits queued audio and video.
- The raw EXR setting explains that it saves entire HDR monitors.

### Fixed
- Interrupted recordings keep recoverable footage. Failed GIF conversions keep the intermediate video.
- The tray shows when a recording is saving. Reported video duration excludes setup and conversion time.

## [0.3.2] - 2026-11-20

### Fixed
- The region selector's message loop could in theory miss the moment you finish a selection.

### Changed
- Releases now include a source zip and `SHA256SUMS.txt`.
- New README and this changelog.

## [0.3.1] - 2026-11-16

### Added
- Start with Windows toggle in the tray menu and the setup wizard.
- Hotkey presets (HDRSnap F12, ShareX style, Snipping Tool style) and a dropdown of common combinations per shortcut.
- Warning with a link to Windows' keyboard settings when a Print Screen hotkey is used while Windows gives that key to the Snipping Tool.

### Changed
- The setup wizard keeps your current hotkeys instead of resetting them.
- Skip setup keeps your current settings.
- Turning Start with Windows on also re-enables it when it was switched off in Task Manager, and switching it off there shows in the toggle.

### Fixed
- A `settings.json` saved with a UTF-8 BOM (Notepad, PowerShell) was treated as invalid and replaced by defaults.

## [0.3.0] - 2026-11-15

### Added
- System audio and microphone recording, mixed into one track or as separate tracks.
- Windows installer next to the portable zip, both with FFmpeg 7.1.1.
- `--record=<seconds>` command line option.

### Fixed
- Recordings and screenshots came out washed out and over-bright after switching, minimizing or maximizing windows: HDR monitors are always captured in FP16 now, and failed Desktop Duplication or display enumeration is retried instead of falling back to GDI.
- A capture format change in the middle of a recording no longer stops it.
- Dropped frames are made up with repeats, so videos are never shorter than real time.
- With FFmpeg 7.x, recordings with audio stalled the video for about 5 s at the start.

[0.4.0]: https://github.com/berczeller/HDRSnap/releases/tag/0.4.0
[0.3.2]: https://github.com/berczeller/HDRSnap/releases/tag/0.3.2
[0.3.1]: https://github.com/berczeller/HDRSnap/releases/tag/0.3.1
[0.3.0]: https://github.com/berczeller/HDRSnap/tree/0.3.0
