use super::*;

/// The audio encoder has no video input. Its clock and both capture pipes keep
/// running even while the video writer is waiting for an encoder buffer.
pub(super) struct AudioSession {
    streams: Vec<AudioStream>,
    path: PathBuf,
    child: Option<Child>,
    ready: bool,
}

impl AudioSession {
    pub(super) fn new(streams: Vec<AudioStream>, path: PathBuf) -> Self {
        Self { streams, path, child: None, ready: false }
    }

    pub(super) fn start(&mut self, cfg: &RecordConfig, status: &Shared) -> Instant {
        if !self.streams.is_empty() {
            match self.spawn(cfg) {
                Ok(child) => self.child = Some(child),
                Err(e) => {
                    log!("audio encoder: {e}");
                    status.lock().unwrap().warnings.push("Audio encoder failed to start. Recording without sound.".into());
                    self.streams.clear();
                }
            }
        }
        let start = Instant::now();
        status.lock().unwrap().begin(start);
        for stream in &self.streams {
            stream.begin(start);
        }
        start
    }

    fn spawn(&self, cfg: &RecordConfig) -> std::io::Result<Child> {
        let inputs: Vec<_> = self.streams.iter().map(|a| a.input.clone()).collect();
        let s = &cfg.settings;
        let args = encoders::audio_args(&inputs, AudioTracks::from_setting(&s.audio_tracks), Container::from_setting(&s.video_format));
        let log_file = std::fs::File::create(cfg.exe_dir.join("ffmpeg-audio.log"))?;
        log!("audio ffmpeg {} {}", args.join(" "), self.path.display());
        Command::new(&cfg.ffmpeg)
            .args(args)
            .arg(&self.path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(log_file))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
    }

    pub(super) fn check(&mut self, status: &Shared) {
        if let Some(child) = &mut self.child {
            if let Ok(Some(code)) = child.try_wait() {
                log!("audio encoder exited during recording: {code}");
                status.lock().unwrap().warnings.push("Audio stopped during recording. Check ffmpeg-audio.log.".into());
                self.ready = code.success();
                self.child = None;
                self.request_stop();
            }
        }
    }

    pub(super) fn request_stop(&self) {
        for stream in &self.streams {
            stream.request_stop();
        }
    }

    pub(super) fn finish(&mut self, status: &Shared) {
        if let Some(mut child) = self.child.take() {
            let result = wait_child(&mut child, Duration::from_secs(12));
            self.ready = result.as_ref().is_ok_and(|s| s.success());
            if !self.ready {
                log!("audio encoder failed: {result:?}. Check {}", self.path.display());
                let _ = child.kill();
                let _ = child.wait();
                status.lock().unwrap().warnings.push("Audio failed. Check the recording folder and ffmpeg-audio.log.".into());
            }
        }
        for stream in &mut self.streams {
            stream.finish();
        }
    }

    pub(super) fn file(&self) -> Option<&Path> {
        self.ready.then_some(&self.path)
    }
}

impl Drop for AudioSession {
    fn drop(&mut self) {
        self.request_stop();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
