use super::*;
use std::io::{BufRead, BufReader};

/// Measure completed frames on the actual recording. The small availability
/// probe used by Settings cannot predict throughput for a full monitor.
fn monitor_encoder(reader: impl BufRead, status: Shared, size: (u32, u32), fps: u32) {
    let mut window = None;
    let mut warned = false;
    let mut logged = false;
    for line in reader.lines().map_while(Result::ok) {
        let Some(count) = line.strip_prefix("frame=").and_then(|v| v.trim().parse::<u64>().ok()) else { continue };
        let (start, first) = *window.get_or_insert_with(|| (Instant::now(), count));
        let span = start.elapsed();
        if span < Duration::from_secs(4) {
            continue;
        }
        let rate = count.saturating_sub(first) as f64 / span.as_secs_f64();
        let slow = rate < fps as f64 * 0.9;
        if !logged || (slow && !warned) {
            log!("Live encoder throughput {}x{}: {rate:.2} fps, target {fps}", size.0, size.1);
            logged = true;
        }
        if slow && !warned {
            warned = true;
            let mut s = status.lock().unwrap();
            if matches!(s.phase, Phase::Capturing(_)) {
                s.warn_video(format!("Video output fell to {rate:.1} of {fps} fps. Motion may look uneven."));
            }
        }
        window = Some((Instant::now(), count));
    }
}

use hdrsnap_core::recording::VideoStream;

enum Packet {
    Frame(Vec<u8>, u64),
    HoldUntil(u64),
}

pub(super) struct Sink {
    child: Child,
    tx: Option<SyncSender<Packet>>,
    pool: Pool,
    writer: Option<JoinHandle<std::io::Result<()>>>,
    monitor: Option<JoinHandle<()>>,
    failed: Arc<AtomicBool>,
    queued: Arc<AtomicUsize>,
    pub(super) stats: Metrics,
    log_path: PathBuf,
}

impl Sink {
    pub(super) fn spawn(ffmpeg: &Path, args: &[String], log_path: &Path, job: &EncodeJob<'_>, status: &Shared) -> Result<Self, String> {
        let stream = VideoStream::new(job.ffmpeg_input_pix_fmt, job.width, job.height, job.fps).map_err(|e| e.to_string())?;
        log!("ffmpeg {}", args.join(" "));
        let log_file = std::fs::File::create(log_path).map_err(|e| format!("ffmpeg log: {e}"))?;
        let mut child = Command::new(ffmpeg)
            .args(["-nostats", "-stats_period", "1", "-progress", "pipe:1"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(log_file))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("could not start ffmpeg: {e}"))?;
        let mut stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (size, fps) = ((job.width, job.height), job.fps);
        let progress = status.clone();
        let monitor = std::thread::spawn(move || monitor_encoder(BufReader::new(stdout), progress, size, fps));
        // The normal pool, pending GPU readbacks and a final hold command.
        let (tx, rx) = sync_channel(CAPACITY + gpu::READBACK_LATENCY as usize + 1);
        let pool = Pool::default();
        let recycle = pool.recycle.clone();
        let failed = Arc::new(AtomicBool::new(false));
        let queued = Arc::new(AtomicUsize::new(0));
        let flag = failed.clone();
        let count = queued.clone();
        let writer = std::thread::spawn(move || {
            let result: std::io::Result<()> = (|| {
                stream.write_header(&mut stdin)?;
                let mut last = None;
                for packet in rx {
                    match packet {
                        Packet::Frame(buf, tick) => {
                            // Keep one frame for a possible tail hold without copying it.
                            if let Some(old) = last.take() {
                                let _ = recycle.try_send(old);
                            }
                            stream.write_frame(&mut stdin, tick, &buf)?;
                            last = Some(buf);
                            count.fetch_sub(1, Ordering::Relaxed);
                        }
                        Packet::HoldUntil(tick) => {
                            if let Some(buf) = last.as_ref() {
                                stream.write_frame(&mut stdin, tick, buf)?;
                            }
                        }
                    }
                }
                Ok(())
            })();
            if result.is_err() {
                flag.store(true, Ordering::Release);
            }
            result
        });
        Ok(Self {
            child,
            tx: Some(tx),
            pool,
            writer: Some(writer),
            monitor: Some(monitor),
            failed,
            queued,
            stats: Metrics::default(),
            log_path: log_path.into(),
        })
    }
    pub(super) fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
    pub(super) fn reserve(&mut self, start: Instant, next: u64, fps: u32, stop: &AtomicBool) -> Option<Vec<u8>> {
        let deadline = start + due(next, fps);
        let mut stalled = None;
        loop {
            if stop.load(Ordering::Relaxed) || self.failed() {
                return None;
            }
            let wait = deadline.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                std::thread::sleep(wait.min(Duration::from_millis(10)));
                continue;
            }
            if let Some(buf) = self.pool.take() {
                return Some(buf);
            }
            if stalled.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(10) {
                self.failed.store(true, Ordering::Release);
                return None;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    pub(super) fn recycle(&self, b: Vec<u8>) {
        let _ = self.pool.recycle.try_send(b);
    }
    pub(super) fn submit(&mut self, buf: Vec<u8>, tick: u64) {
        if tick <= self.stats.frames {
            self.recycle(buf);
            return;
        }
        let tick = if self.stats.unique == 0 { 1 } else { tick };
        let n = self.queued.fetch_add(1, Ordering::Relaxed) + 1;
        if self.tx.as_ref().unwrap().try_send(Packet::Frame(buf, tick)).is_err() {
            self.queued.fetch_sub(1, Ordering::Relaxed);
            self.failed.store(true, Ordering::Release);
            return;
        }
        self.stats.frames = tick;
        self.stats.unique += 1;
        self.stats.peak = self.stats.peak.max(n);
    }
    pub(super) fn finish_at(&mut self, elapsed: Duration, fps: u32) -> Result<(), String> {
        // A pause immediately before Stop has no subsequent capture timestamp.
        // Hold the last image to the nearest frame with one terminal packet.
        let end = ((elapsed.as_nanos() * u128::from(fps) + 500_000_000) / 1_000_000_000) as u64;
        if self.stats.unique > 0 && end > self.stats.frames && !self.failed() {
            if self.tx.as_ref().unwrap().try_send(Packet::HoldUntil(end)).is_ok() {
                self.stats.frames = end;
                self.stats.terminal_repeat = true;
            } else {
                self.failed.store(true, Ordering::Release);
            }
        }
        self.finish()
    }

    pub(super) fn finish(&mut self) -> Result<(), String> {
        self.tx.take();
        let result = wait_child(&mut self.child, Duration::from_secs(30)).map_err(|e| e.to_string())?;
        let write = self.writer.take().unwrap().join().map_err(|_| "Video writer failed".to_string())?;
        let _ = self.monitor.take().unwrap().join();
        if !result.success() {
            let tail = std::fs::read_to_string(&self.log_path).unwrap_or_default();
            return Err(format!("FFmpeg {result}: {}", tail.lines().last().unwrap_or_default()));
        }
        write.map_err(|e| format!("Video writer failed: {e}"))?;
        if self.failed() {
            return Err("Video encoder stopped responding".into());
        }
        Ok(())
    }
}
impl Drop for Sink {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
pub(super) fn wait_child(child: &mut Child, limit: Duration) -> std::io::Result<std::process::ExitStatus> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if start.elapsed() >= limit {
            child.kill()?;
            child.wait()?;
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "FFmpeg timed out"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
