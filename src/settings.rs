//! settings.json, stored next to the executable (portable).

use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

pub const SETTINGS_VERSION: u32 = 3;

/// Settings window palettes, by the name stored in settings.json. The first is the default.
/// "Windows" follows the colors chosen in Windows.
pub const PALETTES: [&str; 3] = ["Dark", "Light", "Windows"];

/// Quick menu shortcuts offered in Settings. The first is the default.
pub const MENU_HOTKEYS: [&str; 2] = ["Alt+F12", "Alt+PrintScreen"];

/// Stored value and display name.
pub const INDICATOR_POSITIONS: [(&str, &str); 5] = [
    ("top_left", "Top left"),
    ("top_right", "Top right"),
    ("bottom_left", "Bottom left"),
    ("bottom_right", "Bottom right"),
    ("off", "Off"),
];

/// Maximum MP4 and WebM output heights, in pixels. Zero keeps the original resolution.
pub const VIDEO_HEIGHTS: [(u32, &str); 7] =
    [(0, "Original size"), (2160, "2160p"), (1440, "1440p"), (1080, "1080p"), (720, "720p"), (540, "540p"), (480, "480p")];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub settings_version: u32,
    /// The first-run wizard has been completed or skipped.
    pub setup_completed: bool,

    // --- General --------------------------------------------------------
    /// Screenshots folder. Empty = the user's Pictures folder.
    /// Relative paths are relative to the exe folder.
    pub output_folder: String,
    /// Recordings folder. Empty = the user's Videos folder.
    pub video_output_folder: String,
    pub copy_to_clipboard: bool,
    pub show_notification: bool,
    /// Check GitHub automatically. Installation always requires a user action.
    pub check_updates: bool,
    pub start_with_windows: bool,
    /// Add HDRSnap to the menu Windows opens on the desktop.
    pub desktop_menu: bool,
    /// Settings window palette, one of `PALETTES`.
    pub palette: String,

    // --- Hotkey ---------------------------------------------------------
    /// Opens the quick menu, or stops a recording. Empty = off.
    pub hotkey_menu: String,

    // --- Screenshots ----------------------------------------------------
    /// "png" or "jpg"
    pub image_format: String,
    /// JPG quality 1..100
    pub jpg_quality: u32,
    /// PNG quality 0..100. PNG is always lossless: higher Quality = stronger
    /// compression (smaller file, slower save).
    pub png_quality: u32,
    pub include_cursor_screenshot: bool,
    /// "all_monitors" or "cursor_monitor"
    pub fullscreen_target: String,

    // --- HDR ------------------------------------------------------------
    /// "auto" or "clip"
    pub tonemap_mode: String,
    /// Roll-off start relative to SDR white (0.5..0.98).
    pub tonemap_knee: f32,
    /// 0..1, how much the brightest highlights drift towards white.
    pub highlight_desaturation: f32,
    /// Debug: also save the untouched HDR frame of each HDR monitor as .exr.
    pub save_raw_hdr_exr: bool,

    // --- Recording ------------------------------------------------------
    /// "mp4", "webm" or "gif"
    pub video_format: String,
    /// FFmpeg encoder for MP4, or "auto".
    pub mp4_encoder: String,
    /// FFmpeg encoder for WebM, or "auto".
    pub webm_encoder: String,
    /// 1..100
    pub video_quality: u32,
    pub video_fps: u32,
    pub video_max_height: u32,
    pub gif_fps: u32,
    /// GIF width limit in pixels, 0 = original size.
    pub gif_max_width: u32,
    pub gif_quality: u32,
    pub record_cursor: bool,
    /// Full screen recording: "cursor_monitor" or "primary"
    pub record_target: String,
    pub show_record_border: bool,
    pub record_indicator: String,
    pub indicator_animations: bool,

    // --- Audio (MP4 / WebM only) ----------------------------------------
    /// Record what the PC plays (WASAPI loopback of the default output).
    pub record_system_audio: bool,
    pub record_microphone: bool,
    /// Microphone endpoint ID; empty = Windows default microphone.
    pub microphone_device: String,
    /// "mixed" (one track) or "separate" (one track per source).
    pub audio_tracks: String,

    // --- Advanced -------------------------------------------------------
    /// "auto" (DXGI Desktop Duplication, GDI fallback) or "gdi" (debug).
    pub capture_method: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            settings_version: SETTINGS_VERSION,
            setup_completed: false,
            output_folder: String::new(),
            video_output_folder: String::new(),
            copy_to_clipboard: true,
            show_notification: true,
            check_updates: true,
            start_with_windows: true,
            desktop_menu: true,
            palette: PALETTES[0].into(),
            hotkey_menu: MENU_HOTKEYS[0].into(),
            image_format: "png".into(),
            jpg_quality: 85,
            png_quality: 75,
            include_cursor_screenshot: false,
            fullscreen_target: "all_monitors".into(),
            tonemap_mode: "auto".into(),
            tonemap_knee: 0.75,
            highlight_desaturation: 0.5,
            save_raw_hdr_exr: false,
            video_format: "mp4".into(),
            mp4_encoder: "auto".into(),
            webm_encoder: "auto".into(),
            video_quality: 75,
            video_fps: 60,
            video_max_height: 0,
            gif_fps: 15,
            gif_max_width: 960,
            gif_quality: 80,
            record_cursor: true,
            record_target: "cursor_monitor".into(),
            show_record_border: true,
            record_indicator: "top_right".into(),
            indicator_animations: true,
            record_system_audio: true,
            record_microphone: false,
            microphone_device: String::new(),
            audio_tracks: "mixed".into(),
            capture_method: "auto".into(),
        }
    }
}

impl Settings {
    pub fn file_path(exe_dir: &Path) -> PathBuf {
        exe_dir.join("settings.json")
    }

    /// Load settings; missing file or fields fall back to defaults. Returns
    /// an error string if the file exists but could not be parsed.
    pub fn load(exe_dir: &Path) -> (Self, Option<String>) {
        match std::fs::read_to_string(Self::file_path(exe_dir)) {
            Ok(text) => match Self::from_json(&text) {
                Ok(s) => (s, None),
                Err(e) => (Self::default(), Some(format!("settings.json is invalid ({e}); using defaults"))),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => (Self::default(), None),
            Err(e) => (Self::default(), Some(format!("Could not read settings.json ({e}); using defaults"))),
        }
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        // Notepad / PowerShell may save hand edits with a UTF-8 BOM.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut v: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let version = v.get("settings_version").and_then(|x| x.as_u64()).unwrap_or(1);
        if version < 2 {
            migrate_v1(&mut v);
        }
        if version < 3 {
            migrate_v2(&mut v);
        }
        let s: Settings = serde_json::from_value(v).map_err(|e| e.to_string())?;
        Ok(s.sanitized())
    }

    /// Apply just this editor's changes to the latest snapshot. Both the tray and
    /// Settings can write while the other process has pending edits.
    pub fn merged(&self, base: &Self, latest: &Self) -> io::Result<Self> {
        if base == latest {
            return Ok(self.clone().sanitized());
        }
        let before = serde_json::to_value(base)?;
        let edited = serde_json::to_value(self)?;
        let mut merged = serde_json::to_value(latest)?;
        for (key, value) in edited.as_object().expect("Settings serializes as an object") {
            if before[key] != *value {
                merged[key] = value.clone();
            }
        }
        Ok(serde_json::from_value::<Self>(merged)?.sanitized())
    }

    pub fn save_changes(&self, exe_dir: &Path, base: &Self) -> io::Result<Self> {
        Self::update(exe_dir, |latest| self.merged(base, &latest))
    }

    /// Run the edit against the current file while holding the writer lock.
    pub fn update(exe_dir: &Path, edit: impl FnOnce(Self) -> io::Result<Self>) -> io::Result<Self> {
        let path = Self::file_path(exe_dir);
        // The JSON file is replaced by rename, so lock a stable sibling instead.
        let lock = std::fs::File::options().create(true).truncate(false).write(true).open(path.with_extension("json.lock"))?;
        lock.lock()?;
        let (latest, error) = Self::load(exe_dir);
        if let Some(error) = error {
            return Err(io::Error::new(io::ErrorKind::InvalidData, error));
        }
        let next = edit(latest)?;
        let text = serde_json::to_string_pretty(&next)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &path)?;
        Ok(next)
    }

    pub fn sanitized(mut self) -> Self {
        let d = Settings::default();
        self.settings_version = SETTINGS_VERSION;
        self.image_format = self.image_format.to_ascii_lowercase();
        if self.image_format == "jpeg" {
            self.image_format = "jpg".into();
        }
        if !["png", "jpg"].contains(&self.image_format.as_str()) {
            self.image_format = d.image_format.clone();
        }
        self.video_format = self.video_format.to_ascii_lowercase();
        if !["mp4", "webm", "gif"].contains(&self.video_format.as_str()) {
            self.video_format = d.video_format.clone();
        }
        if !["mixed", "separate"].contains(&self.audio_tracks.as_str()) {
            self.audio_tracks = d.audio_tracks.clone();
        }
        if !INDICATOR_POSITIONS.iter().any(|&(id, _)| id == self.record_indicator) {
            self.record_indicator = d.record_indicator;
        }
        if !VIDEO_HEIGHTS.iter().any(|&(height, _)| height == self.video_max_height) {
            self.video_max_height = d.video_max_height;
        }
        if self.mp4_encoder.trim().is_empty() {
            self.mp4_encoder = "auto".into();
        }
        if self.webm_encoder.trim().is_empty() {
            self.webm_encoder = "auto".into();
        }
        self.jpg_quality = self.jpg_quality.clamp(1, 100);
        self.png_quality = self.png_quality.min(100);
        self.video_quality = self.video_quality.clamp(1, 100);
        self.gif_quality = self.gif_quality.clamp(1, 100);
        self.video_fps = self.video_fps.clamp(1, 240);
        self.gif_fps = self.gif_fps.clamp(1, 50);
        if self.gif_max_width != 0 {
            self.gif_max_width = self.gif_max_width.clamp(64, 7680);
        }
        self.tonemap_knee = if self.tonemap_knee.is_finite() { self.tonemap_knee.clamp(0.5, 0.98) } else { d.tonemap_knee };
        self.highlight_desaturation =
            if self.highlight_desaturation.is_finite() { self.highlight_desaturation.clamp(0.0, 1.0) } else { d.highlight_desaturation };
        // Retired defaults, including Neutral, fall back to the first palette.
        match self.palette.as_str() {
            "Golden Hour" | "Cyanotype" => self.palette = "Light".into(),
            name if PALETTES.contains(&name) => {}
            _ => self.palette = d.palette,
        }
        self
    }

    fn resolve(exe_dir: &Path, s: &str, default: &Path) -> PathBuf {
        let s = s.trim();
        if s.is_empty() {
            return default.to_path_buf();
        }
        let p = PathBuf::from(s);
        if p.is_absolute() {
            p
        } else {
            exe_dir.join(p)
        }
    }

    /// Screenshots folder. `pictures` is used when the user hasn't picked one.
    pub fn output_dir(&self, exe_dir: &Path, pictures: &Path) -> PathBuf {
        Self::resolve(exe_dir, &self.output_folder, pictures)
    }

    /// Recordings folder. `videos` is used when the user hasn't picked one.
    pub fn video_output_dir(&self, exe_dir: &Path, videos: &Path) -> PathBuf {
        Self::resolve(exe_dir, &self.video_output_folder, videos)
    }

    pub fn is_jpg(&self) -> bool {
        self.image_format == "jpg"
    }

    /// PNG Quality (0..100) -> deflate level (0..9).
    pub fn png_level(&self) -> u8 {
        ((self.png_quality as f32) * 9.0 / 100.0).round() as u8
    }

    pub fn encoder_for_format(&self) -> &str {
        match self.video_format.as_str() {
            "webm" => &self.webm_encoder,
            "gif" => "gif",
            _ => &self.mp4_encoder,
        }
    }
}

/// v1 (milestone 1) -> v2: PNG "compression" -> "Quality".
fn migrate_v1(v: &mut serde_json::Value) {
    let Some(obj) = v.as_object_mut() else { return };
    if let Some(level) = obj.remove("png_compression").and_then(|x| x.as_u64()) {
        obj.insert("png_quality".into(), serde_json::json!(((level.min(9) as f64) * 100.0 / 9.0).round() as u64));
    }
}

/// Empty paths used to mean portable folders. Preserve them as relative paths
/// so moving the app still moves the destination. New installs use Windows folders.
fn migrate_v2(v: &mut serde_json::Value) {
    let Some(obj) = v.as_object_mut() else { return };
    for (field, folder) in [("output_folder", "Screenshots"), ("video_output_folder", "Recordings")] {
        if obj.get(field).is_none_or(|v| v.as_str().is_some_and(|s| s.trim().is_empty())) {
            obj.insert(field.into(), folder.into());
        }
    }
    if obj.get("setup_completed").and_then(|v| v.as_bool()) == Some(true) {
        obj.entry("desktop_menu").or_insert(false.into());
        obj.entry("start_with_windows").or_insert(false.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_file_uses_defaults() {
        let s = Settings::from_json(r#"{"settings_version":2,"image_format":"JPEG","jpg_quality":500}"#).unwrap();
        assert_eq!(s.image_format, "jpg");
        assert_eq!(s.jpg_quality, 100);
        assert_eq!(s.hotkey_menu, "Alt+F12");
        assert!(!s.setup_completed);
    }

    #[test]
    fn accepts_utf8_bom() {
        let s = Settings::from_json("\u{feff}{\"settings_version\":2,\"start_with_windows\":true}").unwrap();
        assert!(s.start_with_windows);
    }

    #[test]
    fn migrates_v1() {
        let s = Settings::from_json(
            r#"{"hotkey_fullscreen":"PrintScreen","filename_prefix":"Shot","png_compression":9,"output_folder":"D:\\Shots"}"#,
        )
        .unwrap();
        assert_eq!(s.hotkey_menu, "Alt+F12"); // retired hotkeys and file names are ignored
        assert_eq!(s.png_quality, 100);
        assert_eq!(s.png_level(), 9);
        assert_eq!(s.output_folder, "D:\\Shots");
        assert!(!s.setup_completed); // wizard shows once after upgrading
        assert_eq!(s.settings_version, SETTINGS_VERSION);
    }

    #[test]
    fn upgrade_keeps_portable_destinations_and_existing_shell_choices() {
        let dir = Path::new("portable");
        for json in
            [r#"{"setup_completed":true}"#, r#"{"settings_version":2,"setup_completed":true,"output_folder":" ","video_output_folder":""}"#]
        {
            let mut s = Settings::from_json(json).unwrap();
            assert_eq!(s.output_dir(dir, Path::new("P")), dir.join("Screenshots"));
            assert_eq!(s.video_output_dir(dir, Path::new("V")), dir.join("Recordings"));
            assert!(!s.desktop_menu && !s.start_with_windows);
            s.output_folder.clear();
            s.video_output_folder.clear();
            s.desktop_menu = true;
            let reset = Settings::from_json(&serde_json::to_string(&s).unwrap()).unwrap();
            assert_eq!(reset, s);
        }
        let s =
            Settings::from_json(r#"{"settings_version":2,"setup_completed":true,"desktop_menu":true,"start_with_windows":true}"#).unwrap();
        assert!(s.desktop_menu && s.start_with_windows);
    }

    #[test]
    fn older_settings_enable_checks_and_keep_custom_folders() {
        let mut s = Settings::from_json(r#"{"settings_version":2,"output_folder":"Photos","video_output_folder":"Clips"}"#).unwrap();
        let dir = std::env::temp_dir().join("portable");
        assert!(s.check_updates);
        assert_eq!(s.output_dir(&dir, Path::new("P")), dir.join("Photos"));
        assert_eq!(s.video_output_dir(&dir, Path::new("V")), dir.join("Clips"));
        s.check_updates = false;
        let saved = serde_json::to_string(&s).unwrap();
        assert_eq!(Settings::from_json(&saved).unwrap(), s);
    }

    #[test]
    fn recording_indicator_defaults_preserve_existing_preferences() {
        let s =
            Settings::from_json(r#"{"settings_version":2,"video_fps":144,"show_record_border":false,"audio_tracks":"separate"}"#).unwrap();
        assert_eq!(s.record_indicator, "top_right");
        assert!(s.indicator_animations);
        assert_eq!(s.video_max_height, 0);
        assert_eq!(s.video_fps, 144);
        assert!(!s.show_record_border);
        assert_eq!(s.audio_tracks, "separate");
    }

    #[test]
    fn video_height_limits_round_trip_independently_of_gif_width() {
        for height in [0, 2160, 1440, 1080, 720, 540, 480] {
            let s = Settings { video_max_height: height, gif_max_width: 640, ..Settings::default() };
            assert_eq!(Settings::from_json(&serde_json::to_string(&s).unwrap()).unwrap(), s);
        }
        let s = Settings::from_json(r#"{"video_max_height":999,"gif_max_width":1280}"#).unwrap();
        assert_eq!(s.video_max_height, 0);
        assert_eq!(s.gif_max_width, 1280);
    }

    #[test]
    fn recording_indicator_positions_and_animation_preference_round_trip() {
        for id in ["top_left", "top_right", "bottom_left", "bottom_right", "off"] {
            let s = Settings { record_indicator: id.into(), indicator_animations: false, ..Settings::default() };
            assert_eq!(Settings::from_json(&serde_json::to_string(&s).unwrap()).unwrap(), s);
        }
        let s = Settings::from_json(r#"{"record_indicator":"unknown","indicator_animations":false}"#).unwrap();
        assert_eq!(s.record_indicator, "top_right");
        assert!(!s.indicator_animations);
    }

    #[test]
    fn unset_folders_use_the_windows_ones_and_absolute_paths_stay_fixed() {
        let mut s = Settings::default();
        let dir = std::env::temp_dir().join("portable");
        assert_eq!(Settings::file_path(&dir), dir.join("settings.json"));
        let (pictures, videos) = (dir.join("Pictures"), dir.join("Videos"));
        assert_eq!(s.output_dir(&dir, &pictures), pictures);
        assert_eq!(s.video_output_dir(&dir, &videos), videos);
        let custom = std::env::temp_dir().join("Captures");
        s.output_folder = custom.to_string_lossy().into_owned();
        assert_eq!(s.output_dir(&dir, &pictures), custom);
    }

    #[test]
    fn palette_names_migrate_and_round_trip() {
        assert_eq!(PALETTES, ["Dark", "Light", "Windows"]);
        assert_eq!(Settings::default().palette, "Dark");
        for (old, expected) in [
            ("Dark", "Dark"),
            ("Light", "Light"),
            ("Windows", "Windows"),
            ("Neutral", "Dark"),
            ("Viewfinder", "Dark"),
            ("Neon", "Dark"),
            ("Darkroom", "Dark"),
            ("Long Exposure", "Dark"),
            ("Golden Hour", "Light"),
            ("Cyanotype", "Light"),
        ] {
            let json = serde_json::json!({"settings_version":2, "palette":old, "check_updates":false});
            let settings = Settings::from_json(&json.to_string()).unwrap();
            assert_eq!(settings.palette, expected);
            assert!(!settings.check_updates);
            assert_eq!(Settings::from_json(&serde_json::to_string(&settings).unwrap()).unwrap(), settings);
        }
    }

    #[test]
    fn defaults_match_the_documented_values() {
        let s = Settings::default();
        assert!(s.start_with_windows && s.desktop_menu);
        assert_eq!((s.png_quality, s.jpg_quality, s.video_quality, s.gif_quality), (75, 85, 75, 80));
        for key in MENU_HOTKEYS {
            assert!(crate::hotkey::parse(key).is_some(), "{key}");
        }
    }

    #[test]
    fn png_quality_mapping() {
        let mut s = Settings { png_quality: 0, ..Settings::default() };
        assert_eq!(s.png_level(), 0);
        s.png_quality = 70;
        assert_eq!(s.png_level(), 6);
    }
}
