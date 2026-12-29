//! Screen recording: Desktop Duplication -> GPU tone map / NV12 -> ffmpeg.exe
//! (raw frames on stdin). GDI capture is the fallback when duplication is
//! unavailable (SDR only).

use super::audio::{AudioStream, Source};
use super::capture::{duplicate_output, GdiSession};
use super::cursor;
use super::display::{self, Monitor};
use super::gpu::{self, Converter, OutMode, Params, HIST_BINS, HIST_MAX_LOG2};
use hdrsnap_core::encoders::{self, AudioTracks, Container, EncodeJob};
use hdrsnap_core::settings::Settings;
use hdrsnap_core::tonemap::{Rolloff, MIN_HDR_FRACTION};
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

use hdrsnap_core::recording::{due, target, Metrics, Phase, Pool, Status, CAPACITY};
mod audio_session;
use audio_session::AudioSession;
mod ffmpeg;
use ffmpeg::{wait_child, Sink};
type Shared = Arc<Mutex<Status>>;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Only use the encoder bundled with this portable copy.
pub fn ffmpeg_path(dir: &Path) -> Option<PathBuf> {
    [dir.join("ffmpeg.exe"), dir.join("ffmpeg/ffmpeg.exe"), dir.join("ffmpeg/bin/ffmpeg.exe")].into_iter().find(|p| p.is_file())
}

static PROBES: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);

/// Can this ffmpeg + GPU actually encode with `id`? (cached per process)
pub fn encoder_available(ffmpeg: &Path, id: &str) -> bool {
    probe(ffmpeg, id, encoders::probe_args(id))
}

/// Same for an audio encoder (libopus is missing from some ffmpeg builds).
pub fn audio_encoder_available(ffmpeg: &Path, codec: &str) -> bool {
    probe(ffmpeg, &format!("audio:{codec}"), encoders::audio_probe_args(codec))
}

fn probe(ffmpeg: &Path, id: &str, args: Vec<String>) -> bool {
    if let Some(v) = PROBES.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(id)) {
        return *v;
    }
    let ok = Command::new(ffmpeg)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .and_then(|mut c| wait_child(&mut c, Duration::from_secs(10)))
        .map(|s| s.success())
        .unwrap_or(false);
    PROBES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(id.to_string(), ok);
    ok
}

/// Find the "auto" encoders ahead of time so starting a recording is instant.
pub fn warm_up_probes(ffmpeg: PathBuf, max_width: u32) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        for c in [Container::Mp4, Container::Webm] {
            for id in encoders::auto_candidates(c, max_width) {
                if encoder_available(&ffmpeg, id) {
                    log!("auto encoder for {}: {id}", c.ext());
                    break;
                }
            }
        }
    });
}

/// Open the audio sources chosen in Settings (none for GIF). A source that
/// fails is logged and left out; the video is recorded either way.
fn start_audio(cfg: &RecordConfig, container: Container, status: &Shared) -> Vec<AudioStream> {
    let s = &cfg.settings;
    let Some((codec, _)) = encoders::audio_codec(container) else { return Vec::new() };
    if !s.record_system_audio && !s.record_microphone {
        return Vec::new();
    }
    if !audio_encoder_available(&cfg.ffmpeg, codec) {
        status.lock().unwrap().warnings.push("Audio encoder unavailable. Recording without sound.".into());
        log!("audio encoder {codec} not available in this ffmpeg, recording without audio");
        return Vec::new();
    }
    let mut v = Vec::new();
    let mut sources = Vec::new();
    if s.record_system_audio {
        sources.push(Source::System);
    }
    if s.record_microphone {
        sources.push(Source::Microphone(s.microphone_device.clone()));
    }
    for src in sources {
        match AudioStream::start(src.clone(), status.clone()) {
            Ok(a) => v.push(a),
            Err(e) => {
                log!("{}: {e}, recording without it", src.title());
                status.lock().unwrap().warnings.push(format!("{} unavailable. Recording without it.", src.title()));
            }
        }
    }
    v
}

/// Count actual submitted images rather than nominal video ticks. The two
/// frames in flight in DXGI are included in the startup tolerance.
#[derive(Default)]
struct CaptureHealth {
    last: Duration,
    submitted: u64,
    warned: bool,
}

impl CaptureHealth {
    fn check(&mut self, elapsed: Duration, submitted: u64, fps: u32, audio: &mut AudioSession, status: &Shared) {
        let window = elapsed.saturating_sub(self.last);
        if window < Duration::from_secs(2) {
            return;
        }
        audio.check(status);
        let images = submitted.saturating_sub(self.submitted);
        let expected = window.as_secs_f64() * fps as f64;
        if !self.warned && ((images + 2) as f64) < expected * 0.9 {
            self.warned = true;
            let rate = images as f64 / window.as_secs_f64();
            let msg = format!("Capture fell to {rate:.1} of {fps} fps. Motion may look uneven.");
            log!("{msg}");
            status.lock().unwrap().warn_video(msg);
        }
        self.last = elapsed;
        self.submitted = submitted;
    }
}

fn finish_with_audio(mut sink: Sink, audio: &mut AudioSession, status: &Shared, start: Instant, fps: u32) -> Result<Metrics, String> {
    status.lock().unwrap().phase = Phase::Finalizing;
    let elapsed = start.elapsed();
    sink.stats.capture = elapsed;
    audio.request_stop();
    let closing = Instant::now();
    let result = sink.finish_at(elapsed, fps);
    audio.finish(status);
    log!("encoder shutdown: {:?}", closing.elapsed());
    result?;
    Ok(std::mem::take(&mut sink.stats))
}

pub struct RecordConfig {
    pub device_name: String,
    /// Desktop coordinates.
    pub region: RECT,
    pub settings: Settings,
    pub exe_dir: PathBuf,
    pub ffmpeg: PathBuf,
    pub output: PathBuf,
}

impl RecordConfig {
    pub fn output_size(&self, width: u32, height: u32) -> (u32, u32) {
        let settings = &self.settings;
        if Container::from_setting(&settings.video_format) == Container::Gif {
            encoders::gif_size(width, height, settings.gif_max_width)
        } else {
            encoders::video_size(width, height, settings.video_max_height)
        }
    }
}

pub struct RecordResult {
    pub path: PathBuf,
    pub frames: u64,
    pub warning: Option<String>,
    pub dropped: u64,
    pub seconds: f64,
    pub encoder: String,
    pub hdr: bool,
    pub method: &'static str,
}

pub struct Recorder {
    stop: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    pub status: Shared,
}

impl Recorder {
    pub fn stop(&self) {
        self.status.lock().unwrap().phase = Phase::Finalizing;
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Stop and wait for the file to be finished (used when exiting).
    pub fn stop_and_wait(&self, timeout: Duration) {
        self.stop();
        let t = Instant::now();
        while !self.done.load(Ordering::SeqCst) && t.elapsed() < timeout {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

pub(super) fn start(
    cfg: RecordConfig,
    monitor: RECT,
    on_done: Box<dyn FnOnce(Result<RecordResult, String>) + Send>,
) -> (Recorder, Option<super::indicator::Indicator>) {
    let stop = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));
    let status = Shared::default();
    let indicator = super::indicator::Indicator::start(&cfg, monitor, status.clone());
    let progress = status.clone();
    let (s2, d2) = (stop.clone(), done.clone());
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&cfg, &s2, &progress)))
            .unwrap_or_else(|_| Err("internal error while recording (see hdrsnap.log)".into()));
        if let Err(e) = &r {
            log!("recording failed: {e}");
        }
        d2.store(true, Ordering::SeqCst);
        on_done(r);
    });
    (Recorder { stop, done, status }, indicator)
}

/// Clamp a desktop rectangle to the monitor and make it even-sized
/// (4:2:0 video needs even dimensions).
pub fn fit_region(r: RECT, mon: &RECT) -> RECT {
    let mut r =
        RECT { left: r.left.max(mon.left), top: r.top.max(mon.top), right: r.right.min(mon.right), bottom: r.bottom.min(mon.bottom) };
    if (r.right - r.left) % 2 == 1 {
        r.right -= 1;
    }
    if (r.bottom - r.top) % 2 == 1 {
        r.bottom -= 1;
    }
    r
}

fn resolve_encoder(cfg: &RecordConfig, container: Container, width: u32, height: u32) -> Result<String, String> {
    if container == Container::Gif {
        return Ok("gif".into());
    }
    let chosen = cfg.settings.encoder_for_format().to_string();
    // Hardware encoders have minimum frame sizes (varies by GPU); small
    // regions go to the CPU encoder, which is cheap at that size anyway.
    if width < 256 || height < 128 {
        let cpu = if container == Container::Webm { "libvpx-vp9" } else { "libx264" };
        if chosen == "auto" || encoders::info(&chosen).map(|e| e.hardware).unwrap_or(false) {
            log!("small region ({width}x{height}): using {cpu}");
            return Ok(cpu.into());
        }
    }
    let available = |id: &str| {
        let fps = cfg.settings.video_fps.max(1);
        let key = format!("{id}:{width}x{height}@{fps}");
        probe(&cfg.ffmpeg, &key, encoders::probe_args_at(id, width, height, fps))
    };
    if chosen != "auto" {
        let info = encoders::info(&chosen).ok_or(format!("unknown encoder '{chosen}'"))?;
        if width > info.max_width {
            return Err(format!(
                "{} can't encode frames wider than {} px (this one is {width} px). Pick HEVC or AV1 in Settings > Recording.",
                info.label, info.max_width
            ));
        }
        if !available(&chosen) {
            return Err(format!("{} could not encode {width}x{height}. Try Auto in Settings > Recording.", info.label));
        }
        return Ok(chosen);
    }
    for id in encoders::auto_candidates(container, width) {
        if available(id) {
            return Ok(id.into());
        }
    }
    Err("no working video encoder found for this format".into())
}

// ---------------------------------------------------------------------------
enum RecordError {
    Setup(String),
    Capture(String),
}
impl From<String> for RecordError {
    fn from(e: String) -> Self {
        Self::Capture(e)
    }
}
type Recorded = Result<(Metrics, bool, &'static str, Option<String>), RecordError>;

/// Enumerate monitors, retrying briefly while DXGI can't see `device_name`
/// (during a mode change enumeration can fail and fall back to the GDI list,
/// which has no HDR information and no Desktop Duplication).
fn find_monitor(device_name: &str) -> Result<Vec<Monitor>, String> {
    let t0 = Instant::now();
    loop {
        let monitors = display::enumerate().map_err(|e| format!("displays: {e}"))?;
        let ok = monitors.iter().any(|m| m.device_name == device_name && m.output.is_some());
        if ok || t0.elapsed() > Duration::from_secs(2) {
            return Ok(monitors);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub(super) fn part_path(output: &Path, ext: &str) -> PathBuf {
    let container = output.extension().unwrap_or_default().to_string_lossy();
    output.with_extension(format!("{container}.{}.part.{ext}", std::process::id()))
}

fn run(cfg: &RecordConfig, stop: &AtomicBool, status: &Shared) -> Result<RecordResult, String> {
    let total = Instant::now();
    let s = &cfg.settings;
    let mut monitors = find_monitor(&cfg.device_name)?;
    let mon = monitors.iter().find(|m| m.device_name == cfg.device_name).ok_or("monitor disappeared")?;
    let bounds = mon.rect;
    let region = fit_region(cfg.region, &bounds);
    if region.right <= region.left || region.bottom <= region.top {
        return Err("recording region outside display".into());
    }
    let (w, h) = ((region.right - region.left) as u32, (region.bottom - region.top) as u32);
    if w < 16 || h < 16 {
        return Err("region is too small to record".into());
    }
    let container = Container::from_setting(&s.video_format);
    let fps = if container == Container::Gif { s.gif_fps } else { s.video_fps }.max(1);
    let (output_w, output_h) = cfg.output_size(w, h);
    let encoder = resolve_encoder(cfg, container, output_w, output_h)?;

    let final_path = cfg.output.clone();
    let temp = |ext: &str| part_path(&final_path, ext);
    let encode_path = temp("mkv");
    let audio_path = temp("mka");
    if encode_path.exists() || audio_path.exists() || temp(container.ext()).exists() || final_path.exists() {
        return Err("Recording path already exists".into());
    }
    let log_path = cfg.exe_dir.join("ffmpeg.log");

    let mut audio = AudioSession::new(start_audio(cfg, container, status), audio_path.clone());
    // Encoder probes and duplication retries can outlive a display mode change.
    // BitBlt can succeed with black pixels outside the new desktop bounds.
    let start_gdi = |audio: &mut AudioSession| -> Recorded {
        let current = display::enumerate().map_err(|e| format!("displays: {e}"))?;
        if !current.iter().any(|m| m.device_name == cfg.device_name && m.rect == bounds) {
            return Err(RecordError::Capture("Display mode changed".into()));
        }
        record_gdi(cfg, region, fps, &encoder, container, &encode_path, &log_path, stop, audio, status)
    };
    let use_gdi = s.capture_method == "gdi" || mon.output.is_none();
    let outcome = if use_gdi {
        if mon.output.is_none() {
            log!("warning: no DXGI output for {}, recording via GDI (HDR monitors will look clipped)", mon.device_name);
        }
        start_gdi(&mut audio)
    } else {
        // Desktop Duplication can refuse to start for a moment while windows
        // switch between composed and full screen presentation (minimise,
        // maximise, alt-tab). Falling back to GDI right away would record an
        // HDR monitor clipped and washed out, so retry for a few seconds with
        // fresh DXGI objects first.
        let t0 = Instant::now();
        let mut attempt = 1;
        loop {
            if stop.load(Ordering::Acquire) {
                return Err("Recording cancelled".into());
            }
            let mon = monitors.iter().find(|m| m.device_name == cfg.device_name).ok_or("monitor disappeared")?;
            if mon.rect != bounds {
                return Err("Display mode changed".into());
            }
            match record_gpu(cfg, mon, region, fps, &encoder, container, &encode_path, &log_path, stop, &mut audio, status) {
                Err(RecordError::Setup(e)) if t0.elapsed() < Duration::from_secs(4) && !stop.load(Ordering::SeqCst) => {
                    log!("Desktop Duplication not ready ({}), retry {attempt}", e);
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(250));
                    monitors = find_monitor(&cfg.device_name)?;
                }
                Err(RecordError::Setup(e)) => {
                    log!("warning: GPU recording unavailable ({}), using GDI{}", e, if mon.hdr { " (HDR will look clipped)" } else { "" });
                    break start_gdi(&mut audio);
                }
                r => break r,
            }
        }
    };
    let (mut stats, hdr, method, warning) = match outcome {
        Ok(v) if v.0.frames > 0 => v,
        other => {
            let msg = match other {
                Err(RecordError::Capture(e) | RecordError::Setup(e)) => e,
                _ => "No video frames captured".into(),
            };
            let saved = [&encode_path, &audio_path]
                .into_iter()
                .filter(|p| p.metadata().is_ok_and(|m| m.len() > 0))
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>();
            if !saved.is_empty() {
                return Err(format!("{msg}. Check {}", saved.join(" and ")));
            }
            let _ = std::fs::remove_file(&encode_path);
            return Err(msg);
        }
    };
    let frames = stats.unique + stats.repeated();
    let seconds = stats.frames as f64 / fps as f64;
    stats.skipped = target(stats.capture, fps).saturating_sub(stats.frames + 1);
    let dropped = stats.missed() + stats.repeated() + stats.skipped;
    if stats.capture >= Duration::from_secs(1) && dropped * 100 > stats.frames {
        status.lock().unwrap().warn_video(format!("{dropped} frames missed. Try a lower frame rate."));
    }
    let finish = Instant::now();
    let staging = temp(container.ext());
    finalize(cfg, &encode_path, audio.file(), &staging, container, &encoder, (output_w, output_h))?;

    unsafe {
        use windows::Win32::System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::GetCurrentProcess,
        };
        let mut info = PROCESS_MEMORY_COUNTERS::default();
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut info, std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32).as_bool() {
            log!("HDRSnap process peak working set: {} MiB", info.PeakWorkingSetSize >> 20);
        }
    }
    let actual_fps = stats.unique as f64 / stats.capture.as_secs_f64().max(0.001);
    log!("capture fps={actual_fps:.2} video={seconds:.3}s capture={:?} unique={} repeats={} skipped={} peak queue={} processing={:?} conversion={:?} total={:?} encoder={encoder} via {method} -> {}",stats.capture,stats.unique,stats.repeated(),stats.skipped + stats.missed(),stats.peak,stats.processing,finish.elapsed(),total.elapsed(),final_path.display());
    for msg in &status.lock().unwrap().warnings {
        log!("recording warning: {msg}");
    }
    Ok(RecordResult { path: final_path, frames, dropped, seconds, encoder, hdr, method, warning })
}

// ---------------------------------------------------------------------------
mod dxgi;
mod gdi;
use dxgi::record_gpu;
use gdi::record_gdi;

/// Merge only after both encoders have closed. Preserve the original streams
/// on failure, including when publishing the finished file fails.
fn finalize(
    cfg: &RecordConfig,
    video: &Path,
    audio: Option<&Path>,
    staging: &Path,
    container: Container,
    encoder: &str,
    output_size: (u32, u32),
) -> Result<(), String> {
    let saved = match audio {
        Some(a) => format!("{} and {}", video.display(), a.display()),
        None => video.display().to_string(),
    };
    let mut cmd = Command::new(&cfg.ffmpeg);
    cmd.args(["-xerror", "-abort_on", "empty_output_stream"]);
    if container == Container::Gif {
        let s = &cfg.settings;
        cmd.args(encoders::gif_args(&video.to_string_lossy(), &staging.to_string_lossy(), s.gif_fps.max(1), output_size, s.gif_quality));
    } else {
        cmd.args(["-hide_banner", "-loglevel", "level+warning", "-n", "-i"]).arg(video);
        if let Some(a) = audio {
            cmd.arg("-i").arg(a).args(["-map", "0:v:0", "-map", "1:a"]);
        } else {
            cmd.args(["-map", "0:v:0"]);
        }
        cmd.args(["-c", "copy"]);
        if container == Container::Mp4 {
            cmd.args(["-movflags", "+faststart"]);
            if encoders::info(encoder).is_some_and(|e| e.codec == "hevc") {
                cmd.args(["-tag:v", "hvc1"]);
            }
        }
        cmd.arg(staging);
    }
    let log_path = cfg.exe_dir.join("ffmpeg-finalize.log");
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&log_path).map_err(|e| format!("{e}. Kept {saved}"))?)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("{e}. Kept {saved}"))?;
    if !wait_child(&mut child, Duration::from_secs(3600)).is_ok_and(|s| s.success()) {
        return Err(format!("Conversion failed. Kept {saved}. See {}", log_path.display()));
    }
    // A truncated Matroska file can produce a successful exit code even
    // with -xerror. Preserve the source streams if FFmpeg reports damage.
    use std::io::{BufRead, BufReader};
    let log = std::fs::File::open(&log_path).map_err(|e| format!("{e}. Kept {saved}"))?;
    let damaged = BufReader::new(log).split(b'\n').any(|line| {
        let Ok(mut line) = line else { return true };
        line.make_ascii_lowercase();
        let text = String::from_utf8_lossy(&line);
        ["[error]", "[fatal]", "[panic]", "ended prematurely", "corrupt", "truncated", "invalid"].iter().any(|m| text.contains(m))
    });
    if damaged || !staging.metadata().is_ok_and(|m| m.len() > 0) {
        return Err(format!("Incomplete conversion. Kept {saved}. See {}", log_path.display()));
    }
    if cfg.output.exists() {
        return Err(format!("Output already exists. Kept {saved}"));
    }
    std::fs::rename(staging, &cfg.output).map_err(|e| format!("{e}. Kept {saved}"))?;
    for part in std::iter::once(video).chain(audio) {
        if let Err(e) = std::fs::remove_file(part) {
            log!("could not remove {}: {e}", part.display());
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests;
