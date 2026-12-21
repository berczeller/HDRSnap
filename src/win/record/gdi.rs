use super::*;
#[allow(clippy::too_many_arguments)]
pub(super) fn record_gdi(
    cfg: &RecordConfig,
    region: RECT,
    fps: u32,
    encoder: &str,
    container: Container,
    path: &Path,
    log_path: &Path,
    stop: &AtomicBool,
    audio: &mut [AudioStream],
    status: &Shared,
) -> Recorded {
    let s = &cfg.settings;
    let (w, h) = ((region.right - region.left) as u32, (region.bottom - region.top) as u32);
    let audio_inputs: Vec<AudioInput> = audio.iter().map(|a| a.input.clone()).collect();
    let job = EncodeJob {
        ffmpeg_input_pix_fmt: "bgra",
        width: w,
        height: h,
        fps,
        encoder,
        quality: s.video_quality,
        container,
        output: &path.to_string_lossy(),
        audio: &audio_inputs,
        audio_tracks: AudioTracks::from_setting(&s.audio_tracks),
    };
    let session = GdiSession::new(region).map_err(|e| e.to_string())?;
    let mut sink = Sink::spawn(&cfg.ffmpeg, &encoders::live_args(&job), log_path)?;
    log!("recording {}x{} @{fps} via GDI, {} -> {}", w, h, encoder, path.display());
    let start = Instant::now();
    status.lock().unwrap().begin(start);
    for a in audio.iter() {
        a.begin(start);
    }
    let mut next = 0;
    let mut error = None;
    let mut cur: Option<cursor::CursorImage> = None;
    while !stop.load(Ordering::SeqCst) && !sink.failed() {
        let Some(mut px) = sink.reserve(start, next, fps, stop) else { break };
        next = target(start.elapsed(), fps);
        let processing = Instant::now();
        if let Err(e) = session.grab(&mut px) {
            error = Some(format!("GDI: {e}"));
            break;
        }
        if s.record_cursor {
            if let Some((pos, hc)) = cursor::current() {
                if cur.as_ref().map(|c| c.handle) != Some(hc.0 as isize) {
                    cur = cursor::render(hc);
                }
                if let Some(c) = &cur {
                    blend_bgra(&mut px, w as usize, h as usize, pos.x - c.hotspot.0 - region.left, pos.y - c.hotspot.1 - region.top, c);
                }
            }
        }
        sink.stats.processing += processing.elapsed();
        sink.submit(px, next, fps);
    }
    if sink.failed() {
        error = Some("Video encoder stopped responding".into());
    }
    let stats = finish_with_audio(sink, audio, status, start)?;
    Ok((stats, false, "GDI", error))
}

fn blend_bgra(px: &mut [u8], w: usize, h: usize, x0: i32, y0: i32, c: &cursor::CursorImage) {
    for cy in 0..c.height as i32 {
        let y = y0 + cy;
        if y < 0 || y >= h as i32 {
            continue;
        }
        for cx in 0..c.width as i32 {
            let x = x0 + cx;
            if x < 0 || x >= w as i32 {
                continue;
            }
            let s = (cy as usize * c.width + cx as usize) * 4;
            let a = c.rgba[s + 3] as u32;
            if a == 0 {
                continue;
            }
            let d = (y as usize * w + x as usize) * 4;
            for (k, sc) in [2usize, 1, 0].iter().enumerate() {
                px[d + k] = ((c.rgba[s + sc] as u32 * a + px[d + k] as u32 * (255 - a) + 127) / 255) as u8;
            }
        }
    }
}
