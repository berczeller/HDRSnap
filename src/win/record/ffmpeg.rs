use super::*;
pub(super) struct Sink {
    child: Child,
    tx: Option<SyncSender<(Vec<u8>, u64)>>,
    pool: Pool,
    writer: Option<JoinHandle<()>>,
    failed: Arc<AtomicBool>,
    queued: Arc<AtomicUsize>,
    pub(super) stats: Metrics,
    log_path: PathBuf,
}

impl Sink {
    pub(super) fn spawn(ffmpeg: &Path, args: &[String], log_path: &Path) -> Result<Self, String> {
        log!("ffmpeg {}", args.join(" "));
        let log_file = std::fs::File::create(log_path).map_err(|e| format!("ffmpeg log: {e}"))?;
        let mut child = Command::new(ffmpeg)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::from(log_file))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("could not start ffmpeg: {e}"))?;
        let mut stdin = child.stdin.take().unwrap();
        let (tx, rx) = sync_channel::<(Vec<u8>, u64)>(CAPACITY + 4);
        let pool = Pool::default();
        let recycle = pool.recycle.clone();
        let failed = Arc::new(AtomicBool::new(false));
        let queued = Arc::new(AtomicUsize::new(0));
        let flag = failed.clone();
        let count = queued.clone();
        let writer = std::thread::spawn(move || {
            for (buf, reps) in rx {
                for _ in 0..reps {
                    if stdin.write_all(&buf).is_err() {
                        flag.store(true, Ordering::Release);
                        return;
                    }
                }
                count.fetch_sub(1, Ordering::Relaxed);
                let _ = recycle.try_send(buf);
            }
        });
        Ok(Self { child, tx: Some(tx), pool, writer: Some(writer), failed, queued, stats: Metrics::default(), log_path: log_path.into() })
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
    pub(super) fn submit(&mut self, buf: Vec<u8>, tick: u64, fps: u32) {
        let missing = tick.saturating_sub(self.stats.frames);
        if missing == 0 {
            self.recycle(buf);
            return;
        }
        let reps = missing.min(fps as u64 * 2);
        let n = self.queued.fetch_add(1, Ordering::Relaxed) + 1;
        if self.tx.as_ref().unwrap().try_send((buf, reps)).is_err() {
            self.queued.fetch_sub(1, Ordering::Relaxed);
            self.failed.store(true, Ordering::Release);
            return;
        }
        self.stats.frames += reps;
        self.stats.unique += 1;
        self.stats.peak = self.stats.peak.max(n);
    }
    pub(super) fn finish(&mut self) -> Result<(), String> {
        self.tx.take();
        let result = wait_child(&mut self.child, Duration::from_secs(30)).map_err(|e| e.to_string())?;
        if let Some(w) = self.writer.take() {
            w.join().map_err(|_| "Video writer failed".to_string())?
        }
        if !result.success() {
            let tail = std::fs::read_to_string(&self.log_path).unwrap_or_default();
            return Err(format!("FFmpeg {result}: {}", tail.lines().last().unwrap_or_default()));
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
