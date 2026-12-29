use super::*;

#[test]
fn failed_conversion_preserves_source() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let input = root.join("part.mkv");
    std::fs::write(&input, b"footage").unwrap();
    let cfg = config(root, "gif", root.join("missing-encoder.exe"));
    assert!(finalize(&cfg, &input, None, &root.join("part.gif"), Container::Gif, "gif", (128, 128)).is_err());
    assert_eq!(std::fs::read(&input).unwrap(), b"footage");
}

fn config(root: &Path, ext: &str, ffmpeg: PathBuf) -> RecordConfig {
    RecordConfig {
        device_name: String::new(),
        region: RECT::default(),
        settings: Settings::default(),
        exe_dir: root.into(),
        ffmpeg,
        output: root.join(format!("test.{ext}")),
    }
}

/// Check a known white patch instead of assuming that a user's desktop is bright.
/// The short, silent clips exist only in the test's temporary directory.
#[test]
#[ignore = "shows a white square and captures the live desktop, requires DXGI and bundled FFmpeg"]
fn live_desktop_startup() {
    use crate::win::capture::{capture_monitors, CaptureOptions};
    use windows::core::w;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::{Dwm::DwmFlush, Gdi::UpdateWindow};
    use windows::Win32::UI::WindowsAndMessaging::*;

    struct Marker(HWND);
    impl Drop for Marker {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0).unwrap() };
        }
    }
    let monitors = display::enumerate().unwrap();
    let mon = monitors.iter().find(|m| m.rect.left == 0 && m.rect.top == 0).unwrap();
    let (x, y) = (mon.width() / 2, mon.height() / 2);
    let _marker = unsafe {
        let white_rect = WINDOW_STYLE(6); // SS_WHITERECT
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!(""),
            WS_POPUP | WS_VISIBLE | white_rect,
            x - 48,
            y - 48,
            96,
            96,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        UpdateWindow(hwnd).ok().unwrap();
        DwmFlush().unwrap();
        Marker(hwnd)
    };
    let opts = CaptureOptions { force_gdi: false, keep_raw_hdr: false, params: Default::default() };
    for _ in 0..4 {
        let cap = capture_monitors(&[mon], &opts).unwrap();
        assert_eq!(cap.monitors[0].method, "DXGI");
        let patch = cap.image.crop(x as usize - 8, y as usize - 8, 16, 16);
        assert!(patch.data.iter().all(|&v| v > 100), "missing screenshot marker");
    }
    let region = RECT { left: x - 320, top: y - 180, right: x + 320, bottom: y + 180 };
    for rect in [mon.rect, region] {
        let temp = tempfile::tempdir().unwrap();
        let ffmpeg = PathBuf::from("vendor/ffmpeg/ffmpeg.exe").canonicalize().unwrap();
        let mut cfg = config(temp.path(), "mp4", ffmpeg.clone());
        cfg.device_name.clone_from(&mon.device_name);
        cfg.region = rect;
        cfg.settings.record_system_audio = false;
        cfg.settings.record_microphone = false;
        cfg.settings.record_cursor = false;
        cfg.settings.record_indicator = "off".into();
        let (tx, rx) = std::sync::mpsc::channel();
        let (rec, _) = start(
            cfg,
            mon.rect,
            Box::new(move |r| {
                let _ = tx.send(r);
            }),
        );
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if rec.done.load(Ordering::Acquire)
                || matches!(rec.status.lock().unwrap().phase, Phase::Capturing(t) if t.elapsed() >= Duration::from_millis(450))
            {
                break;
            }
            if Instant::now() > deadline {
                rec.stop();
                panic!("recording startup timed out");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        rec.stop();
        let result = rx.recv_timeout(Duration::from_secs(20)).unwrap().unwrap();
        assert_eq!(result.method, "DXGI");
        let decoded = Command::new(ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(result.path)
            .args(["-an", "-vf", "crop=16:16,format=gray", "-f", "rawvideo", "-"])
            .output()
            .unwrap();
        let (patches, remainder) = decoded.stdout.as_chunks::<256>();
        assert!(decoded.status.success() && patches.len() >= 2 && remainder.is_empty());
        for (i, patch) in patches.iter().enumerate() {
            assert!(patch.iter().all(|&v| v > 100), "missing marker in frame {i} of {rect:?}");
        }
        println!("{rect:?}: verified {} frames via {}", patches.len(), result.encoder);
    }
}

#[test]
#[ignore = "requires the bundled FFmpeg"]
fn synthetic_recordings() {
    let ffmpeg = PathBuf::from("vendor/ffmpeg/ffmpeg.exe").canonicalize().unwrap();
    for (container, encoder) in [(Container::Mp4, "libx264"), (Container::Webm, "libvpx-vp9"), (Container::Gif, "gif")] {
        let cleanup = tempfile::tempdir().unwrap();
        let root = cleanup.path().to_path_buf();
        let mut cfg = config(&root, container.ext(), ffmpeg.clone());
        cfg.settings.video_format = container.ext().to_string();
        cfg.settings.gif_fps = 30;
        cfg.settings.audio_tracks = if container == Container::Mp4 { "separate" } else { "mixed" }.into();
        let stage = root.join(format!("part.{}", container.ext()));
        let input = root.join("part.mkv");
        let log = root.join("log");
        let status = Shared::default();
        let mut audio =
            if container == Container::Gif { AudioSession::new(vec![], root.join("part.mka")) } else { synthetic_audio(&status, &root) };
        let job = EncodeJob {
            ffmpeg_input_pix_fmt: "bgra",
            width: 128,
            height: 128,
            output_size: cfg.output_size(128, 128),
            fps: 30,
            encoder,
            quality: 75,
            container,
            output: &input.to_string_lossy(),
        };
        let mut sink = Sink::spawn(&ffmpeg, &encoders::live_args(&job), &log, &job, &status).unwrap();
        let start = audio.start(&cfg, &status);
        for tick in [1, 2, 9, 12] {
            sink.submit(vec![tick as u8 * 10; 128 * 128 * 4], tick);
        }
        std::thread::sleep(Duration::from_millis(400).saturating_sub(start.elapsed()));
        let stats = finish_with_audio(sink, &mut audio, &status, start, 30).unwrap();
        assert_eq!(stats.missed(), 8);
        assert_eq!(stats.unique, 4);
        assert!(status.lock().unwrap().warnings.is_empty());
        finalize(&cfg, &input, audio.file(), &stage, container, encoder, job.output_size).unwrap();
        assert!(!input.exists());
        let map = match container {
            Container::Mp4 => "0:a:1",
            Container::Webm => "0:a:0",
            Container::Gif => "0:v:0",
        };
        assert!(!root.join("part.mka").exists());
        assert!(Command::new(&ffmpeg)
            .args(["-v", "error", "-xerror", "-i"])
            .arg(&cfg.output)
            .args(["-map", "0:v:0", "-map", map, "-f", "null", "-"])
            .status()
            .unwrap()
            .success());
        std::fs::remove_file(cfg.output).unwrap();
        std::fs::remove_file(log).unwrap();
        cleanup.close().unwrap();
    }
}
#[test]
#[ignore = "requires the bundled FFmpeg and ffprobe"]
fn scaled_recordings_match_indicator() {
    let ffmpeg = PathBuf::from("vendor/ffmpeg/ffmpeg.exe").canonicalize().unwrap();
    for (container, encoder, format, width, height, cap, expected) in [
        (Container::Mp4, "libx264", "nv12", 5120, 1440, 1080, (3840, 1080)),
        (Container::Webm, "libvpx-vp9", "bgra", 1318, 788, 720, (1204, 720)),
        (Container::Mp4, "libx264", "bgra", 640, 360, 720, (640, 360)),
        (Container::Gif, "gif", "rgba", 512, 144, 720, (320, 90)),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut cfg = config(root, container.ext(), ffmpeg.clone());
        cfg.settings.video_format = container.ext().into();
        cfg.settings.video_max_height = cap;
        cfg.settings.gif_max_width = 320;
        cfg.settings.gif_fps = 30;
        let video = root.join("video.mkv");
        let job = EncodeJob {
            ffmpeg_input_pix_fmt: format,
            width,
            height,
            output_size: cfg.output_size(width, height),
            fps: 30,
            encoder,
            quality: 60,
            container,
            output: &video.to_string_lossy(),
        };
        assert_eq!(job.output_size, expected);
        let mut sink = Sink::spawn(&ffmpeg, &encoders::live_args(&job), &root.join("log"), &job, &Shared::default()).unwrap();
        let pixels = (width * height) as usize;
        for tick in 1..=3 {
            sink.submit(vec![128; if format == "nv12" { pixels * 3 / 2 } else { pixels * 4 }], tick);
        }
        sink.finish().unwrap();
        finalize(&cfg, &video, None, &root.join(format!("part.{}", container.ext())), container, encoder, job.output_size).unwrap();
        let probe = Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=p=0"])
            .arg(&cfg.output)
            .output()
            .unwrap();
        assert!(probe.status.success());
        assert_eq!(String::from_utf8(probe.stdout).unwrap().trim(), format!("{},{}", expected.0, expected.1));
    }
}

#[test]
#[ignore = "requires Direct3D"]
fn gpu_conversion() {
    println!("{}", gpu::selftest().unwrap());
}

#[test]
#[ignore = "requires the bundled FFmpeg"]
fn stalled_encoder_is_reaped() {
    let mut child = Command::new("vendor/ffmpeg/ffmpeg.exe")
        .args(["-v", "error", "-f", "rawvideo", "-s", "64x64", "-i", "-", "-f", "null", "-"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    assert_eq!(wait_child(&mut child, Duration::from_millis(200)).unwrap_err().kind(), std::io::ErrorKind::TimedOut);
    assert!(child.try_wait().unwrap().is_some());
}

fn synthetic_audio(status: &Shared, root: &Path) -> AudioSession {
    let streams = [Source::System, Source::Microphone(String::new())]
        .into_iter()
        .map(|src| AudioStream::synthetic(src, status.clone()).unwrap())
        .collect();
    AudioSession::new(streams, root.join("part.mka"))
}

#[test]
#[ignore = "requires bundled FFmpeg, ffprobe and NVIDIA HEVC. Runs beyond both original audio cutoffs"]
fn ultrawide_separate_audio_soak() {
    exercise_pipeline(5120, 1440, "hevc_nvenc", 130, false);
}

#[test]
#[ignore = "requires bundled FFmpeg and ffprobe. Deliberately throttles video input"]
fn overloaded_video_preserves_both_tracks() {
    exercise_pipeline(320, 180, "libx264", 9, true);
}

fn exercise_pipeline(width: u32, height: u32, encoder: &str, seconds: u64, slow: bool) {
    let ffmpeg = PathBuf::from("vendor/ffmpeg/ffmpeg.exe").canonicalize().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut cfg = config(root, "mp4", ffmpeg.clone());
    cfg.settings.audio_tracks = "separate".into();
    let video = root.join("part.mkv");
    let status = Shared::default();
    let mut audio = synthetic_audio(&status, root);
    let job = EncodeJob {
        ffmpeg_input_pix_fmt: "nv12",
        width,
        height,
        output_size: cfg.output_size(width, height),
        fps: 60,
        encoder,
        quality: 65,
        container: Container::Mp4,
        output: &video.to_string_lossy(),
    };
    assert!(probe(&ffmpeg, &format!("test:{encoder}"), encoders::probe_args_at(encoder, width, height, 60)));
    let mut args = encoders::live_args(&job);
    if slow {
        let i = args.iter().position(|a| a == "-i").unwrap();
        args.splice(i..i, ["-readrate".to_owned(), "0.5".to_owned()]);
    }
    let mut sink = Sink::spawn(&ffmpeg, &args, &root.join("ffmpeg.log"), &job, &status).unwrap();
    let stop = AtomicBool::new(false);
    let start = audio.start(&cfg, &status);
    let mut next = 0;
    let mut health = CaptureHealth::default();
    while start.elapsed().as_secs() < seconds {
        let mut frame = sink.reserve(start, next, 60, &stop).unwrap();
        next = target(start.elapsed(), 60);
        frame.resize(width as usize * height as usize * 3 / 2, 128);
        let x = next as usize * 32 % (width as usize - 64);
        for row in frame.chunks_exact_mut(width as usize).take(64) {
            row.fill(50);
            row[x..x + 64].fill(225);
        }
        sink.submit(frame, next);
        health.check(start.elapsed(), sink.stats.unique, 60, &mut audio, &status);
    }
    let stats = finish_with_audio(sink, &mut audio, &status, start, 60).unwrap();
    finalize(&cfg, &video, audio.file(), &root.join("stage.mp4"), Container::Mp4, encoder, job.output_size).unwrap();
    let warnings = &status.lock().unwrap().warnings;
    println!(
        "capture={:?} submitted={} missed={} repeats={} warnings={warnings:?}",
        stats.capture,
        stats.unique,
        stats.missed(),
        stats.repeated()
    );
    if slow {
        assert!(stats.missed() > 60 && warnings.len() == 1);
    } else {
        assert!(stats.missed() * 100 < stats.frames && warnings.is_empty());
    }
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "stream=codec_type,start_time,duration,nb_frames:stream_tags=handler_name", "-of", "json"])
        .arg(&cfg.output)
        .output()
        .unwrap();
    assert!(output.status.success());
    let probe: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    println!("{probe}");
    let streams = probe["streams"].as_array().unwrap();
    assert_eq!(streams.len(), 3);
    for (i, stream) in streams.iter().enumerate() {
        let duration = stream["duration"].as_str().unwrap().parse::<f64>().unwrap();
        assert!((duration - stats.capture.as_secs_f64()).abs() < 0.1);
        assert!(stream["start_time"].as_str().unwrap().parse::<f64>().unwrap().abs() < 0.05);
        if i == 0 {
            assert_eq!(stream["nb_frames"].as_str().unwrap().parse::<u64>().unwrap(), stats.unique + stats.repeated());
        } else {
            assert_eq!(stream["codec_type"], "audio");
            assert_eq!(stream["tags"]["handler_name"], if i == 1 { "System audio" } else { "Microphone" });
            // Check each second independently so silence in the middle cannot pass.
            let out = Command::new(&ffmpeg)
                .args(["-v", "error", "-xerror", "-i"])
                .arg(&cfg.output)
                .args(["-map", &format!("0:{i}"), "-ac", "1", "-f", "s16le", "-"])
                .output()
                .unwrap();
            assert!(out.status.success());
            let samples = out.stdout.as_chunks::<2>().0;
            assert!(samples.len() >= seconds as usize * 48000);
            for (second, block) in samples.as_chunks::<48000>().0.iter().enumerate() {
                let crossings = block.windows(2).filter(|p| i16::from_le_bytes(p[0]) < 0 && i16::from_le_bytes(p[1]) >= 0).count();
                let expected = if i == 1 { 400 } else { 700 };
                assert!(crossings.abs_diff(expected) < 30, "track {i}, second {second}, frequency {crossings}");
            }
        }
    }
}

#[test]
#[ignore = "requires the bundled FFmpeg"]
fn truncated_merge_keeps_both_inputs_and_original_logs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cfg = config(root, "mp4", PathBuf::from("vendor/ffmpeg/ffmpeg.exe"));
    let video = root.join("part.mkv");
    let audio = root.join("part.mka");
    std::fs::write(root.join("ffmpeg.log"), b"video log").unwrap();
    std::fs::write(root.join("ffmpeg-audio.log"), b"audio log").unwrap();
    for (src, codec, file) in [("testsrc2=size=160x120:rate=30", "libx264", &video), ("sine=frequency=400", "aac", &audio)] {
        assert!(Command::new(&cfg.ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i", src, "-t", "2", "-c", codec])
            .arg(file)
            .status()
            .unwrap()
            .success());
    }
    let mut bytes = std::fs::read(&video).unwrap();
    let before = std::fs::read(&audio).unwrap();
    let half = bytes.len() / 2;
    bytes[half..].fill(0);
    for (name, damaged) in [("partial.mp4", &bytes[..half]), ("corrupt.mp4", &bytes[..])] {
        std::fs::write(&video, damaged).unwrap();
        let err = finalize(&cfg, &video, Some(&audio), &root.join(name), Container::Mp4, "libx264", (128, 128)).unwrap_err();
        assert!(err.contains("Kept"));
        assert_eq!(std::fs::read(&video).unwrap(), damaged);
        assert_eq!(std::fs::read(&audio).unwrap(), before);
        assert_eq!(std::fs::read(root.join("ffmpeg.log")).unwrap(), b"video log");
        assert_eq!(std::fs::read(root.join("ffmpeg-audio.log")).unwrap(), b"audio log");
        assert!(root.join("ffmpeg-finalize.log").is_file());
        assert!(!cfg.output.exists());
    }
}
