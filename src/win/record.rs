//! Screen recording: Desktop Duplication -> GPU tone map / NV12 -> ffmpeg.exe
//! (raw frames on stdin). GDI capture is the fallback when duplication is
//! unavailable (SDR only).

use super::audio::{AudioStream, Source};
use super::capture::{duplicate_output, GdiSession};
use super::cursor;
use super::display::{self, Monitor};
use super::gpu::{self, Converter, OutMode, Params, HIST_BINS, HIST_MAX_LOG2};
use hdrsnap_core::encoders::{self, AudioInput, AudioTracks, Container, EncodeJob};
use hdrsnap_core::settings::Settings;
use hdrsnap_core::tonemap::{Rolloff, MIN_HDR_FRACTION};
use std::collections::HashMap;
use std::io::Write;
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
mod ffmpeg;
use ffmpeg::{wait_child, Sink};
type Shared = Arc<Mutex<Status>>;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// ffmpeg.exe next to HDRSnap.exe (or in the data folder, for a portable copy
/// these are the same).
pub fn ffmpeg_path(data_dir: &Path) -> Option<PathBuf> {
    [super::util::exe_dir(), data_dir.to_path_buf()]
        .iter()
        .flat_map(|d| [d.join("ffmpeg.exe"), d.join("ffmpeg").join("ffmpeg.exe"), d.join("ffmpeg").join("bin").join("ffmpeg.exe")])
        .find(|p| p.is_file())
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

/// Close ffmpeg's video input and the audio pipes together (ffmpeg only
/// finishes the file once every input has ended).
fn finish_with_audio(mut sink: Sink, audio: &mut [AudioStream], status: &Shared, start: Instant) -> Result<Metrics, String> {
    status.lock().unwrap().phase = Phase::Finalizing;
    sink.stats.capture = start.elapsed();
    for a in audio.iter() {
        a.request_stop();
    }
    let closing = Instant::now();
    let r = sink.finish().map(|_| std::mem::take(&mut sink.stats));
    for a in audio.iter_mut() {
        a.finish();
    }
    log!("encoder shutdown: {:?}", closing.elapsed());
    r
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

pub fn start(cfg: RecordConfig, on_done: Box<dyn FnOnce(Result<RecordResult, String>) + Send>) -> Recorder {
    let stop = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));
    let status = Shared::default();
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
    Recorder { stop, done, status }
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
    if chosen != "auto" {
        let info = encoders::info(&chosen).ok_or(format!("unknown encoder '{chosen}'"))?;
        if width > info.max_width {
            return Err(format!(
                "{} can't encode frames wider than {} px (this one is {width} px). Pick HEVC or AV1 in Settings > Recording.",
                info.label, info.max_width
            ));
        }
        return Ok(chosen);
    }
    for id in encoders::auto_candidates(container, width) {
        if encoder_available(&cfg.ffmpeg, id) {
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

fn run(cfg: &RecordConfig, stop: &AtomicBool, status: &Shared) -> Result<RecordResult, String> {
    let total = Instant::now();
    let s = &cfg.settings;
    let mut monitors = find_monitor(&cfg.device_name)?;
    let mon = monitors.iter().find(|m| m.device_name == cfg.device_name).ok_or("monitor disappeared")?;
    let region = fit_region(cfg.region, &mon.rect);
    if region.right <= region.left || region.bottom <= region.top {
        return Err("recording region outside display".into());
    }
    let (w, h) = ((region.right - region.left) as u32, (region.bottom - region.top) as u32);
    if w < 16 || h < 16 {
        return Err("region is too small to record".into());
    }
    let container = Container::from_setting(&s.video_format);
    let fps = if container == Container::Gif { s.gif_fps } else { s.video_fps }.max(1);
    let encoder = resolve_encoder(cfg, container, w, h)?;

    let final_path = cfg.output.clone();
    let temp = |ext: &str| final_path.with_extension(format!("{}.{}.part.{ext}", container.ext(), std::process::id()));
    let encode_path = temp(if container == Container::Webm { "webm" } else { "mkv" });
    if encode_path.exists() || temp(container.ext()).exists() || final_path.exists() {
        return Err("Recording path already exists".into());
    }
    let log_path = cfg.exe_dir.join("ffmpeg.log");

    let mut audio = start_audio(cfg, container, status);
    let use_gdi = s.capture_method == "gdi" || mon.output.is_none();
    let outcome = if use_gdi {
        if mon.output.is_none() {
            log!("warning: no DXGI output for {}, recording via GDI (HDR monitors will look clipped)", mon.device_name);
        }
        record_gdi(cfg, region, fps, &encoder, container, &encode_path, &log_path, stop, &mut audio, status)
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
            match record_gpu(cfg, mon, region, fps, &encoder, container, &encode_path, &log_path, stop, &mut audio, status) {
                Err(RecordError::Setup(e)) if t0.elapsed() < Duration::from_secs(4) && !stop.load(Ordering::SeqCst) => {
                    log!("Desktop Duplication not ready ({}), retry {attempt}", e);
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(250));
                    monitors = find_monitor(&cfg.device_name)?;
                }
                Err(RecordError::Setup(e)) => {
                    log!("warning: GPU recording unavailable ({}), using GDI{}", e, if mon.hdr { " (HDR will look clipped)" } else { "" });
                    break record_gdi(cfg, region, fps, &encoder, container, &encode_path, &log_path, stop, &mut audio, status);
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
            if encode_path.metadata().is_ok_and(|m| m.len() > 0) {
                return Err(format!("{msg}. Check {}", encode_path.display()));
            }
            let _ = std::fs::remove_file(&encode_path);
            return Err(msg);
        }
    };
    let frames = stats.frames;
    let seconds = frames as f64 / fps as f64;
    stats.skipped = target(stats.capture, fps).saturating_sub(frames + 1);
    let dropped = stats.repeated() + stats.skipped;
    let finish = Instant::now();
    let staging = temp(container.ext());
    finalize(cfg, &encode_path, &staging, container, &encoder, fps, &log_path)?;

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
    log!("capture fps={actual_fps:.2} video={seconds:.3}s capture={:?} unique={} repeats={} skipped={} peak queue={} processing={:?} conversion={:?} total={:?} encoder={encoder} via {method} -> {}",stats.capture,stats.unique,stats.repeated(),stats.skipped,stats.peak,stats.processing,finish.elapsed(),total.elapsed(),final_path.display());
    Ok(RecordResult { path: final_path, frames, dropped, seconds, encoder, hdr, method, warning })
}

// ---------------------------------------------------------------------------
mod dxgi;
mod gdi;
use dxgi::record_gpu;
use gdi::record_gdi;

fn finalize(
    cfg: &RecordConfig,
    encode_path: &Path,
    staging: &Path,
    container: Container,
    encoder: &str,
    fps: u32,
    log_path: &Path,
) -> Result<(), String> {
    let s = &cfg.settings;
    let final_path = &cfg.output;
    if container != Container::Webm {
        let args = if container == Container::Gif {
            encoders::gif_args(&encode_path.to_string_lossy(), &staging.to_string_lossy(), fps, s.gif_max_width, s.gif_quality)
        } else {
            let mut args = vec![
                "-hide_banner",
                "-loglevel",
                "warning",
                "-n",
                "-i",
                &encode_path.to_string_lossy(),
                "-map",
                "0",
                "-c",
                "copy",
                "-movflags",
                "+faststart",
            ]
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>();
            if encoders::info(encoder).is_some_and(|e| e.codec == "hevc") {
                args.extend(["-tag:v".into(), "hvc1".into()]);
            }
            args.push(staging.to_string_lossy().into_owned());
            args
        };
        let mut child = Command::new(&cfg.ffmpeg)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(log_path).map(Stdio::from).unwrap_or(Stdio::null()))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("{e}. Kept {}", encode_path.display()))?;
        let result = wait_child(&mut child, Duration::from_secs(3600));
        if !result.is_ok_and(|s| s.success()) {
            return Err(format!("Conversion failed. Kept {}", encode_path.display()));
        }
    }
    std::fs::rename(staging, final_path).map_err(|e| format!("{e}. Kept {}", staging.display()))?;
    if staging != encode_path {
        let _ = std::fs::remove_file(encode_path);
    }
    Ok(())
}
#[cfg(test)]
mod tests;
