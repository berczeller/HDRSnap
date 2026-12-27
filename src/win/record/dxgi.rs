use super::*;
// GPU path

struct Dup {
    output: IDXGIOutput5,
    dev: ID3D11Device,
    dup: Option<IDXGIOutputDuplication>,
    hdr: bool,
    lost_since: Option<Instant>,
}

impl Dup {
    fn new(output: &IDXGIOutput, dev: &ID3D11Device, hdr: bool) -> windows::core::Result<Self> {
        let o5: IDXGIOutput5 = output.cast()?;
        let (dup, _) = duplicate_output(&o5, dev, hdr)?;
        Ok(Self { output: o5, dev: dev.clone(), dup: Some(dup), hdr, lost_since: None })
    }

    /// Drop the duplication; the next `acquire` creates a new one.
    fn reset(&mut self) {
        self.dup = None;
        self.lost_since.get_or_insert_with(Instant::now);
    }

    /// Wait up to `ms` for a new desktop frame. Returns the texture if one
    /// arrived (call `release` after copying). While duplication is lost
    /// (UAC prompt, lock screen, mode switch) it keeps retrying and returns
    /// None. Timestamps hold the last image until capture resumes.
    fn acquire(&mut self, ms: u32) -> windows::core::Result<Option<ID3D11Texture2D>> {
        unsafe {
            if self.dup.is_none() {
                match duplicate_output(&self.output, &self.dev, self.hdr).map(|(d, _)| d) {
                    Ok(d) => {
                        self.dup = Some(d);
                    }
                    Err(e) => {
                        let since = *self.lost_since.get_or_insert_with(Instant::now);
                        if since.elapsed() > Duration::from_secs(120) {
                            return Err(e); // give up after two minutes
                        }
                        std::thread::sleep(Duration::from_millis(ms.clamp(1, 50) as u64));
                        return Ok(None);
                    }
                }
            }
            let dup = self.dup.as_ref().unwrap();
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res = None;
            match dup.AcquireNextFrame(ms, &mut info, &mut res) {
                // (A mouse-only update still carries the full desktop image.)
                Ok(()) => match res {
                    Some(r) => {
                        if self.lost_since.take().is_some() {
                            log!("desktop duplication restored");
                        }
                        Ok(Some(r.cast()?))
                    }
                    None => {
                        let _ = dup.ReleaseFrame();
                        Ok(None)
                    }
                },
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => Ok(None),
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST || e.code() == DXGI_ERROR_INVALID_CALL => {
                    log!("desktop duplication lost ({e}), retrying");
                    self.dup = None; // release before re-creating
                    self.lost_since.get_or_insert_with(Instant::now);
                    Ok(None)
                }
                Err(e) => Err(e),
            }
        }
    }

    fn release(&self) {
        if let Some(d) = &self.dup {
            unsafe {
                let _ = d.ReleaseFrame();
            }
        }
    }

    fn rotation(&self) -> i32 {
        self.dup.as_ref().map(|d| unsafe { d.GetDesc().Rotation.0 }).unwrap_or(1)
    }
}

struct PeakTracker {
    peak: f32,
    disp_peak: f32,
}

impl PeakTracker {
    fn update(&mut self, hist: &[u32; HIST_BINS + 1], samples: u32, dt: f32) {
        let hdr = hist[HIST_BINS];
        let target = if (hdr as f32) < MIN_HDR_FRACTION * samples as f32 {
            1.0
        } else {
            let skip = (samples as f32 * 0.0005) as u32;
            let mut acc = 0;
            let mut bin = 0;
            for i in (0..HIST_BINS).rev() {
                acc += hist[i];
                if acc > skip {
                    bin = i;
                    break;
                }
            }
            let mut p = 2f32.powf((bin + 1) as f32 / HIST_BINS as f32 * HIST_MAX_LOG2);
            if self.disp_peak > 1.05 {
                p = p.min(self.disp_peak);
            }
            p.max(1.0)
        };
        // brighten quickly, relax slowly (no visible pumping)
        let tau = if target > self.peak { 0.25 } else { 1.0 };
        let a = 1.0 - (-dt / tau).exp();
        self.peak += (target - self.peak) * a;
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn record_gpu(
    cfg: &RecordConfig,
    mon: &Monitor,
    region: RECT,
    fps: u32,
    encoder: &str,
    container: Container,
    path: &Path,
    log_path: &Path,
    stop: &AtomicBool,
    audio: &mut AudioSession,
    status: &Shared,
) -> Recorded {
    let s = &cfg.settings;
    let setup = |e: windows::core::Error| RecordError::Setup(e.to_string());
    let adapter: IDXGIAdapter = mon.adapter.as_ref().ok_or_else(|| RecordError::Setup("adapter lost".into()))?.cast().map_err(setup)?;
    let (dev, ctx) = gpu::create_device(Some(&adapter)).map_err(setup)?;
    let mut dup = Dup::new(mon.output.as_ref().ok_or_else(|| RecordError::Setup("output lost".into()))?, &dev, mon.hdr).map_err(setup)?;
    let rotation = dup.rotation().clamp(1, 4);

    // First frame tells us format + size.
    let t0 = Instant::now();
    // On an HDR monitor never settle for an 8-bit first frame: that would lock
    // the whole recording into the SDR path with clipped colours.
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    let first = loop {
        if stop.load(Ordering::Acquire) {
            return Err(RecordError::Capture("Recording cancelled".into()));
        }
        if let Some(t) = dup.acquire(100).map_err(setup)? {
            unsafe { t.GetDesc(&mut desc) };
            if !mon.hdr || desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT || t0.elapsed() > Duration::from_millis(1500) {
                break t;
            }
            log!("first frame is 8-bit on an HDR monitor (format {}), re-creating the duplication", desc.Format.0);
            dup.release();
            drop(t);
            dup.reset();
        }
        if t0.elapsed() > Duration::from_secs(3) {
            return Err(RecordError::Setup("no frame from Desktop Duplication".into()));
        }
    };
    let mut is_hdr = desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT;
    if mon.hdr && !is_hdr {
        log!("warning: recording an HDR monitor from 8-bit frames, colours may be clipped");
    }
    let (w, h) = ((region.right - region.left) as u32, (region.bottom - region.top) as u32);
    let mode = if container == Container::Gif { OutMode::Rgba } else { OutMode::Nv12 };
    let mut conv = Converter::new(&dev, &ctx, desc.Format, desc.Width, desc.Height, w, h, mode).map_err(setup)?;
    if is_hdr && !conv.has_histogram() {
        log!("histogram shader unavailable: highlight roll-off disabled for this recording");
    }
    unsafe { ctx.CopyResource(conv.source(), &first) };
    dup.release();
    drop(first);

    let job = EncodeJob {
        ffmpeg_input_pix_fmt: if mode == OutMode::Nv12 { "nv12" } else { "rgba" },
        width: w,
        height: h,
        output_size: cfg.output_size(w, h),
        fps,
        encoder,
        quality: s.video_quality,
        container,
        output: &path.to_string_lossy(),
    };
    let mut sink = Sink::spawn(&cfg.ffmpeg, &encoders::live_args(&job), log_path, &job, status)?;
    log!(
        "recording {}x{} @{fps} from {} ({}), {} -> {}",
        w,
        h,
        mon.device_name,
        if is_hdr { "HDR, tone mapped" } else { "SDR" },
        encoder,
        path.display()
    );

    let mut params = Params {
        a: [region.left - mon.rect.left, region.top - mon.rect.top, w as i32, h as i32],
        b: [desc.Width as i32, desc.Height as i32, rotation, is_hdr as i32],
        c: [1.0 / mon.sdr_white_scale.max(0.01), s.tonemap_knee, 1.0, 1.0],
        d: [s.highlight_desaturation, 0.0, 4.0, 0.0],
        e: [0; 4],
        f: [0, if mode == OutMode::Nv12 { 0 } else { 1 }, 0, 0],
    };
    let mut peak = PeakTracker { peak: 1.0, disp_peak: mon.max_nits / (mon.sdr_white_scale * 80.0) };
    let auto_tm = s.tonemap_mode != "clip";
    let samples = w.div_ceil(4) * h.div_ceil(4);

    let start = audio.start(cfg, status);
    let mut health = CaptureHealth::default();
    let mut pending = std::collections::VecDeque::with_capacity(gpu::READBACK_LATENCY as usize + 1);
    let mut next = 0;
    let mut last_cursor: isize = 0;
    let mut error = None;
    let mut format_mismatch: Option<Instant> = None;

    while !stop.load(Ordering::SeqCst) {
        if sink.failed() {
            break;
        }
        let Some(mut buf) = sink.reserve(start, next, fps, stop) else { break };
        let tick = target(start.elapsed(), fps);
        next = tick;
        match dup.acquire(0) {
            Ok(Some(t)) => {
                let mut d = D3D11_TEXTURE2D_DESC::default();
                unsafe { t.GetDesc(&mut d) };
                if d.Width != desc.Width || d.Height != desc.Height {
                    dup.release();
                    // Resolution / rotation changed: keep what we have so far.
                    error = Some("Display mode changed".into());
                    break;
                }
                if d.Format != desc.Format {
                    let since = *format_mismatch.get_or_insert_with(Instant::now);
                    let hdr_frame = d.Format == DXGI_FORMAT_R16G16B16A16_FLOAT;
                    if hdr_frame || since.elapsed() > Duration::from_secs(2) {
                        // HDR came back (or this is the new normal, e.g. HDR
                        // was switched off): convert from the new format.
                        log!("capture format changed {} -> {}, rebuilding the converter", desc.Format.0, d.Format.0);
                        if let Err(e) = drain(&mut conv, &mut pending, &mut sink) {
                            dup.release();
                            error = Some(e);
                            break;
                        }
                        log!("GPU readback before format change: {:?}", conv.readback);
                        conv = match Converter::new(&dev, &ctx, d.Format, d.Width, d.Height, w, h, mode) {
                            Ok(c) => c,
                            Err(e) => {
                                dup.release();
                                error = Some(format!("GPU: {e}"));
                                break;
                            }
                        };
                        unsafe { ctx.CopyResource(conv.source(), &t) };
                        dup.release();
                        desc.Format = d.Format;
                        is_hdr = hdr_frame;
                        params.b[3] = is_hdr as i32;
                        last_cursor = 0;
                        format_mismatch = None;
                    } else {
                        // 8-bit frame on an HDR monitor: DXGI switched the
                        // duplication to BGRA8 (clipped). Repeat the last good
                        // frame and ask for an FP16 duplication again.
                        log!("8-bit frame from an HDR monitor (format {}), re-creating the duplication", d.Format.0);
                        dup.release();
                        drop(t);
                        dup.reset();
                    }
                    sink.recycle(buf);
                    continue;
                }
                format_mismatch = None;
                unsafe { ctx.CopyResource(conv.source(), &t) };
                dup.release();
            }
            Ok(None) if skip_lost_frame(dup.lost_since, status) => {
                sink.recycle(buf);
                audio.check(status);
                if dup.lost_since.is_some_and(|since| since.elapsed() > Duration::from_secs(120)) {
                    error = Some("Desktop capture did not recover".into());
                    break;
                }
                continue;
            }
            Ok(None) => {}
            Err(e) => {
                error = Some(format!("capture lost: {e}"));
                break;
            }
        }
        // cursor
        params.f[0] = 0;
        if s.record_cursor {
            if let Some((pos, hc)) = cursor::current() {
                if hc.0 as isize != last_cursor {
                    if let Some(img) = cursor::render(hc) {
                        let _ = conv.set_cursor(img.handle, img.width as u32, img.height as u32, &img.rgba);
                        params.e[2] = img.width as i32;
                        params.e[3] = img.height as i32;
                        last_cursor = img.handle;
                        CURSOR_HOT.with(|c| c.set(img.hotspot));
                    }
                }
                let hot = CURSOR_HOT.with(|c| c.get());
                params.e[0] = pos.x - hot.0 - region.left;
                params.e[1] = pos.y - hot.1 - region.top;
                params.f[0] = (last_cursor != 0) as i32;
            }
        }

        // highlight roll-off for HDR content
        if is_hdr && auto_tm && peak.peak > 1.01 {
            if let Some(c) = Rolloff::new(s.tonemap_knee, peak.peak) {
                let (k, pk, b) = c.params();
                params.c[1] = k;
                params.c[2] = pk;
                params.c[3] = b;
                params.d[1] = 1.0;
            }
        } else {
            params.d[1] = 0.0;
        }

        health.check(start.elapsed(), sink.stats.unique, fps, audio, status);
        let processing = Instant::now();
        match conv.process(&params, is_hdr && auto_tm, &mut buf) {
            Ok(hist) => {
                sink.stats.processing += processing.elapsed();
                pending.push_back(tick);
                if let Some(hh) = hist {
                    peak.update(&hh, samples, 1.0 / fps as f32);
                }
                if conv.has_output() {
                    sink.submit(buf, pending.pop_front().unwrap());
                } else {
                    sink.recycle(buf);
                }
            }
            Err(e) => {
                error = Some(format!("GPU: {e}"));
                break;
            }
        }
    }

    if let Err(e) = drain(&mut conv, &mut pending, &mut sink) {
        error = Some(e);
    }
    if sink.failed() {
        error = Some("Video encoder stopped responding".into());
    }
    log!("GPU readback: {:?}", conv.readback);
    let stats = finish_with_audio(sink, audio, status, start, fps)?;
    Ok((stats, is_hdr, "DXGI", error))
}

fn drain(conv: &mut Converter, pending: &mut std::collections::VecDeque<u64>, sink: &mut Sink) -> Result<(), String> {
    if pending.is_empty() {
        return Ok(());
    }
    let rest = conv.drain().map_err(|e| format!("GPU readback: {e}"))?;
    for (frame, tick) in rest.into_iter().zip(pending.drain(..)) {
        sink.submit(frame, tick);
    }
    Ok(())
}

thread_local! {
    static CURSOR_HOT: std::cell::Cell<(i32, i32)> = const { std::cell::Cell::new((0, 0)) };
}

// ---------------------------------------------------------------------------

fn skip_lost_frame(lost_since: Option<Instant>, status: &Shared) -> bool {
    let Some(start) = lost_since else { return false };
    if start.elapsed() >= Duration::from_secs(2) {
        status.lock().unwrap().warn_video("Desktop capture interrupted. The last frame is held until capture resumes.".into());
    }
    true
}

#[test]
fn loss_holds_video_and_warns_once_but_static_desktops_continue() {
    let status = Shared::default();
    assert!(!skip_lost_frame(None, &status));
    assert!(skip_lost_frame(Some(Instant::now()), &status));
    assert!(status.lock().unwrap().warnings.is_empty());
    let lost = Some(Instant::now() - Duration::from_secs(3));
    assert!(skip_lost_frame(lost, &status));
    assert!(skip_lost_frame(lost, &status));
    assert!(!skip_lost_frame(None, &status));
    assert_eq!(status.lock().unwrap().warnings.len(), 1);
}
