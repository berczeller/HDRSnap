//! Audio capture for recordings: WASAPI loopback (what the PC plays) and
//! microphone input. Each source is converted to 32-bit float stereo,
//! aligned with the video's wall-clock timeline and streamed to ffmpeg
//! through its own named pipe (`\\.\pipe\...` is an ffmpeg input like a file).

use hdrsnap_core::audio::{downmix_to_stereo, Timeline};
use hdrsnap_core::encoders::AudioInput;
use hdrsnap_core::recording::Status;
use std::fs::File;
use std::io::Write;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::{GUID, HSTRING};
use windows::Win32::Foundation::{ERROR_PIPE_CONNECTED, HANDLE, PROPERTYKEY};
use windows::Win32::Media::Audio::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::*;
use windows::Win32::System::Pipes::*;
use windows::Win32::System::IO::CancelSynchronousIo;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug)]
pub enum Source {
    /// Loopback of the default playback device.
    System,
    /// Endpoint ID, or empty for the default microphone.
    Microphone(String),
}

impl Source {
    pub fn title(&self) -> &'static str {
        match self {
            Source::System => "System audio",
            Source::Microphone(_) => "Microphone",
        }
    }
    fn tag(&self) -> &'static str {
        match self {
            Source::System => "sys",
            Source::Microphone(_) => "mic",
        }
    }
}

const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
const SUBTYPE_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
const SUBTYPE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
const WAVE_FORMAT_PCM_TAG: u16 = 1;
const WAVE_FORMAT_FLOAT_TAG: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE_TAG: u16 = 0xFFFE;

/// Active microphones as (endpoint ID, friendly name).
pub fn list_microphones() -> Vec<(String, String)> {
    let mut out = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return out };
        let Ok(col) = en.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) else { return out };
        for i in 0..col.GetCount().unwrap_or(0) {
            let Ok(dev) = col.Item(i) else { continue };
            let Ok(id) = dev.GetId() else { continue };
            let id_s = id.to_string().unwrap_or_default();
            CoTaskMemFree(Some(id.0 as *const _));
            out.push((id_s, device_name(&dev)));
        }
    }
    out
}

unsafe fn device_name(dev: &IMMDevice) -> String {
    unsafe {
        let Ok(store) = dev.OpenPropertyStore(STGM_READ) else { return String::new() };
        let Ok(v) = store.GetValue(&PKEY_DEVICE_FRIENDLY_NAME) else { return String::new() };
        match PropVariantToStringAlloc(&v) {
            Ok(p) => {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const _));
                s
            }
            Err(_) => String::new(),
        }
    }
}

#[derive(Clone, Copy)]
enum SampleFmt {
    F32,
    I16,
    I24,
    I32,
}

struct Format {
    rate: u32,
    channels: usize,
    block_align: usize,
    fmt: SampleFmt,
}

unsafe fn parse_format(p: *const WAVEFORMATEX) -> Result<Format, String> {
    unsafe {
        let wf = std::ptr::read_unaligned(p);
        let mut tag = wf.wFormatTag;
        if tag == WAVE_FORMAT_EXTENSIBLE_TAG && wf.cbSize >= 22 {
            let ext = std::ptr::read_unaligned(p as *const WAVEFORMATEXTENSIBLE);
            let sub = ext.SubFormat;
            tag = if sub == SUBTYPE_FLOAT {
                WAVE_FORMAT_FLOAT_TAG
            } else if sub == SUBTYPE_PCM {
                WAVE_FORMAT_PCM_TAG
            } else {
                0
            };
        }
        let fmt = match (tag, wf.wBitsPerSample) {
            (WAVE_FORMAT_FLOAT_TAG, 32) => SampleFmt::F32,
            (WAVE_FORMAT_PCM_TAG, 16) => SampleFmt::I16,
            (WAVE_FORMAT_PCM_TAG, 24) => SampleFmt::I24,
            (WAVE_FORMAT_PCM_TAG, 32) => SampleFmt::I32,
            (t, b) => return Err(format!("unsupported audio format (tag {t}, {b} bit)")),
        };
        Ok(Format { rate: wf.nSamplesPerSec, channels: wf.nChannels.max(1) as usize, block_align: wf.nBlockAlign as usize, fmt })
    }
}

fn to_f32(data: &[u8], f: &Format, out: &mut Vec<f32>) {
    let bytes = f.block_align / f.channels;
    out.clear();
    for s in data.chunks_exact(bytes) {
        out.push(match f.fmt {
            SampleFmt::F32 => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
            SampleFmt::I16 => i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0,
            SampleFmt::I24 => (i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8) as f32 / 8_388_608.0,
            SampleFmt::I32 => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32 / 2_147_483_648.0,
        });
    }
}

const FRAME_BYTES: u64 = 8; // Two f32 channels.
const QUEUE_PACKETS: usize = 1024; // About ten seconds of 10 ms packets.

/// Keep the capture clock moving even if the writer temporarily stops reading.
/// Silence only needs a count, including a gap at the very end of recording.
struct AudioQueue {
    tx: SyncSender<(u64, Vec<u8>)>,
    gap: u64,
    lost: u64,
    tail: Arc<AtomicU64>,
}

impl AudioQueue {
    fn send(&mut self, pad: u64, data: Vec<u8>, src: &Source, status: &Mutex<Status>) -> Result<(), String> {
        self.gap += pad;
        if self.gap == 0 && data.is_empty() {
            return Ok(());
        }
        match self.tx.try_send((self.gap, data)) {
            Ok(()) => self.gap = 0,
            Err(TrySendError::Full((_, data))) => {
                if self.lost == 0 && !data.is_empty() {
                    status.lock().unwrap().warnings.push(format!("{} lagged. Some audio may be silent.", src.title()));
                }
                let frames = data.len() as u64 / FRAME_BYTES;
                self.gap += frames;
                self.lost += frames;
            }
            Err(TrySendError::Disconnected(_)) => return Err("Audio pipe closed".into()),
        }
        Ok(())
    }
}

impl Drop for AudioQueue {
    fn drop(&mut self) {
        // Publish before tx disconnects. No blocking final send into a full queue.
        self.tail.store(self.gap, Ordering::Release);
    }
}

type Capture = fn(
    &Source,
    &AtomicBool,
    &Mutex<Option<Instant>>,
    &mut AudioQueue,
    &SyncSender<Result<u32, String>>,
    &Mutex<Status>,
) -> Result<(), String>;

pub struct AudioStream {
    pub input: AudioInput,
    stop: Arc<AtomicBool>,
    start_at: Arc<Mutex<Option<Instant>>>,
    connected: Arc<AtomicBool>,
    capture: Option<JoinHandle<()>>,
    writer: Option<JoinHandle<()>>,
    status: Arc<Mutex<Status>>,
}

impl AudioStream {
    /// Open the device and the pipe. Audio is discarded until `begin`.
    pub fn start(source: Source, status: Arc<Mutex<Status>>) -> Result<Self, String> {
        Self::start_with(source, status, capture_thread)
    }

    fn start_with(source: Source, status: Arc<Mutex<Status>>, capture_fn: Capture) -> Result<Self, String> {
        static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let pipe_name = format!(r"\\.\pipe\hdrsnap-{}-{}-{}", std::process::id(), source.tag(), COUNTER.fetch_add(1, Ordering::Relaxed));
        let stop = Arc::new(AtomicBool::new(false));
        let start_at = Arc::new(Mutex::new(None));
        let connected = Arc::new(AtomicBool::new(false));

        // pipe first, so ffmpeg can open it as soon as it starts
        let h = unsafe {
            CreateNamedPipeW(
                &HSTRING::from(pipe_name.as_str()),
                FILE_FLAGS_AND_ATTRIBUTES(PIPE_ACCESS_OUTBOUND.0),
                PIPE_TYPE_BYTE | PIPE_WAIT,
                1,
                1 << 20,
                0,
                0,
                None,
            )
        };
        if h.is_invalid() {
            return Err(format!("audio pipe: {}", windows::core::Error::from_thread()));
        }
        let pipe = unsafe { File::from_raw_handle(h.0) };
        let (tx, rx) = sync_channel(QUEUE_PACKETS);
        let tail = Arc::new(AtomicU64::new(0));
        let mut queue = AudioQueue { tx, gap: 0, lost: 0, tail: tail.clone() };
        let writer = {
            let (c2, status, title, started) = (connected.clone(), status.clone(), source.title(), start_at.clone());
            std::thread::spawn(move || {
                if let Err(err) = pipe_writer(pipe, rx, &tail, &c2) {
                    log!("{title} pipe: {err}");
                    if started.lock().unwrap().is_some() {
                        status.lock().unwrap().warnings.push(format!("{title} output failed. Audio may be incomplete."));
                    }
                }
            })
        };

        let (ready_tx, ready_rx) = sync_channel::<Result<u32, String>>(1);
        let capture = {
            let (src, st, sa) = (source.clone(), stop.clone(), start_at.clone());
            let status = status.clone();
            std::thread::spawn(move || {
                if let Err(e) = capture_fn(&src, &st, &sa, &mut queue, &ready_tx, &status) {
                    log!("{} capture: {e}", src.title());
                    if ready_tx.try_send(Err(e)).is_err() {
                        status.lock().unwrap().warnings.push(format!("{} stopped. Audio may be incomplete.", src.title()));
                    }
                }
                log!("{}: {} frames replaced with silence, pending gap {} frames", src.title(), queue.lost, queue.gap);
            })
        };
        let mut s = Self {
            input: AudioInput { path: pipe_name, sample_rate: 0, title: source.title().into() },
            stop,
            start_at,
            connected,
            capture: Some(capture),
            writer: Some(writer),
            status,
        };
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(rate)) => {
                s.input.sample_rate = rate;
                Ok(s)
            }
            Ok(Err(e)) => {
                s.finish();
                Err(e)
            }
            Err(_) => {
                s.finish();
                Err("audio device did not respond".into())
            }
        }
    }

    /// Time zero of the video; audio before it is discarded.
    pub fn begin(&self, t0: Instant) {
        *self.start_at.lock().unwrap() = Some(t0);
    }

    /// Stop capturing (the writer keeps flushing to ffmpeg in the background).
    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Wait for both threads. Call after ffmpeg exited or was told to finish.
    pub fn finish(&mut self) {
        self.request_stop();
        for (worker, cancel_connect) in [(self.capture.take(), false), (self.writer.take(), !self.connected.load(Ordering::Acquire))] {
            if let Some(worker) = worker {
                if !join_bounded(worker, cancel_connect) {
                    let warning = format!("{} did not finish cleanly. Audio may be incomplete.", self.input.title);
                    log!("{warning}");
                    self.status.lock().unwrap().warnings.push(warning);
                }
            }
        }
    }
}

fn join_bounded(thread: JoinHandle<()>, cancel_connect: bool) -> bool {
    let start = Instant::now();
    while !thread.is_finished() {
        // Cancel an unopened pipe immediately. Give an active writer time to drain.
        if cancel_connect || start.elapsed() > Duration::from_secs(1) {
            unsafe {
                let _ = CancelSynchronousIo(HANDLE(thread.as_raw_handle()));
            }
        }
        if start.elapsed() >= Duration::from_secs(2) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    thread.join().is_ok()
}

impl Drop for AudioStream {
    fn drop(&mut self) {
        self.finish();
    }
}

fn pipe_writer(mut pipe: File, rx: Receiver<(u64, Vec<u8>)>, tail: &AtomicU64, connected: &AtomicBool) -> Result<(), String> {
    let h = HANDLE(pipe.as_raw_handle());
    unsafe {
        match ConnectNamedPipe(h, None) {
            Ok(()) => {}
            Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => {}
            Err(e) => return Err(format!("connect: {e}")),
        }
    }
    connected.store(true, Ordering::Release);
    drain_packets(&mut pipe, rx, tail).map_err(|e| format!("write: {e}"))?;
    unsafe { FlushFileBuffers(h).map_err(|e| format!("flush: {e}")) }
}

fn drain_packets(out: &mut impl Write, rx: Receiver<(u64, Vec<u8>)>, tail: &AtomicU64) -> std::io::Result<()> {
    let last = std::iter::once_with(|| (tail.load(Ordering::Acquire), Vec::new()));
    for (mut gap, data) in rx.into_iter().chain(last) {
        const SILENCE: [u8; 8192] = [0; 8192];
        while gap > 0 {
            let n = gap.min(SILENCE.len() as u64 / FRAME_BYTES);
            out.write_all(&SILENCE[..(n * FRAME_BYTES) as usize])?;
            gap -= n;
        }
        out.write_all(&data)?;
    }
    Ok(())
}

// Multiple packets can arrive together after a scheduling delay. Place the
// entire batch once so each packet does not look like it ends at the same time.
fn place_batch(timeline: &mut Timeline, elapsed: f64, mut bytes: Vec<u8>) -> (u64, Vec<u8>) {
    if bytes.is_empty() {
        return (timeline.idle(elapsed), bytes);
    }
    let (pad, skip) = timeline.place(bytes.len() as u64 / FRAME_BYTES, elapsed);
    bytes.drain(..(skip * FRAME_BYTES) as usize);
    (pad, bytes)
}

fn capture_thread(
    src: &Source,
    stop: &AtomicBool,
    start_at: &Mutex<Option<Instant>>,
    queue: &mut AudioQueue,
    ready: &SyncSender<Result<u32, String>>,
    status: &Mutex<Status>,
) -> Result<(), String> {
    fn e(what: &'static str) -> impl Fn(windows::core::Error) -> String {
        move |err| format!("{what}: {err}")
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(e("device list"))?;
        let dev = match src {
            Source::System => en.GetDefaultAudioEndpoint(eRender, eConsole).map_err(e("no playback device"))?,
            Source::Microphone(id) if !id.is_empty() => match en.GetDevice(&HSTRING::from(id.as_str())) {
                Ok(d) => d,
                Err(err) => {
                    status.lock().unwrap().warnings.push("Selected microphone unavailable. Using the Windows default.".into());
                    log!("microphone {id} not available ({err}), using the default one");
                    en.GetDefaultAudioEndpoint(eCapture, eConsole).map_err(e("no microphone"))?
                }
            },
            Source::Microphone(_) => en.GetDefaultAudioEndpoint(eCapture, eConsole).map_err(e("no microphone"))?,
        };
        let name = device_name(&dev);
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).map_err(e("activate"))?;
        let mix = client.GetMixFormat().map_err(e("mix format"))?;
        let parsed = parse_format(mix);
        let flags = if matches!(src, Source::System) { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
        // 200 ms shared-mode buffer
        let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, mix, None);
        CoTaskMemFree(Some(mix as *const _));
        let fmt = parsed?;
        init.map_err(e("initialize"))?;
        let cap: IAudioCaptureClient = client.GetService().map_err(e("capture service"))?;
        client.Start().map_err(e("start"))?;
        struct StopClient<'a>(&'a IAudioClient);
        impl Drop for StopClient<'_> {
            fn drop(&mut self) {
                let _ = unsafe { self.0.Stop() };
            }
        }
        let _stop_client = StopClient(&client);
        log!("{}: {name} ({} Hz, {} ch)", src.title(), fmt.rate, fmt.channels);
        let _ = ready.try_send(Ok(fmt.rate));

        let mut tl = Timeline::new(fmt.rate);
        let mut t0 = None;
        let mut samples = Vec::new();
        let mut stereo = Vec::new();
        loop {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            if t0.is_none() {
                t0 = *start_at.lock().unwrap();
            }
            let mut batch = Vec::new();
            loop {
                match cap.GetNextPacketSize() {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(err) => return Err(format!("capture: {err}")),
                }
                let mut data = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut bflags = 0u32;
                if let Err(err) = cap.GetBuffer(&mut data, &mut frames, &mut bflags, None, None) {
                    return Err(format!("capture: {err}"));
                }
                if t0.is_some() {
                    stereo.clear();
                    if bflags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                        stereo.resize(frames as usize * 2, 0.0);
                    } else {
                        let bytes = std::slice::from_raw_parts(data, frames as usize * fmt.block_align);
                        to_f32(bytes, &fmt, &mut samples);
                        downmix_to_stereo(&samples, fmt.channels, &mut stereo);
                    }
                }
                // Release WASAPI's memory even if the pipe has disconnected.
                cap.ReleaseBuffer(frames).map_err(e("release audio packet"))?;
                if t0.is_some() {
                    batch.reserve(stereo.len() * 4);
                    for sample in &stereo {
                        batch.extend_from_slice(&sample.to_le_bytes());
                    }
                }
                if stop.load(Ordering::Relaxed) {
                    break;
                }
            }
            if let Some(t0) = t0 {
                let (pad, data) = place_batch(&mut tl, t0.elapsed().as_secs_f64(), batch);
                queue.send(pad, data, src, status)?;
            }
        }
        if let Some(t0) = *start_at.lock().unwrap() {
            let elapsed = t0.elapsed().as_secs_f64();
            let drift = 1000.0 * (tl.written() as f64 / fmt.rate as f64 - elapsed);
            log!("{} audio clock offset before final padding: {drift:.2} ms", src.title());
            queue.send(tl.finish(elapsed), Vec::new(), src, status)?;
        }
        Ok(())
    }
}
