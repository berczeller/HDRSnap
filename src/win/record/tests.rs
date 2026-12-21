use super::*;

#[test]
fn failed_conversion_preserves_source() {
    let root = std::env::temp_dir().join(format!("hdrsnap-recovery-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let input = root.join("part.mkv");
    std::fs::write(&input, b"footage").unwrap();
    let cfg = config(&root, "gif", root.join("missing-encoder.exe"));
    assert!(finalize(&cfg, &input, &root.join("part.gif"), Container::Gif, "gif", 30, &root.join("log")).is_err());
    assert_eq!(std::fs::read(&input).unwrap(), b"footage");
    std::fs::remove_file(input).unwrap();
    let _ = std::fs::remove_file(root.join("log"));
    let _ = std::fs::remove_dir(root);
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

#[test]
#[ignore = "requires the bundled FFmpeg"]
fn synthetic_recordings() {
    let ffmpeg = PathBuf::from("vendor/ffmpeg/ffmpeg.exe").canonicalize().unwrap();
    for (container, encoder) in [(Container::Mp4, "libx264"), (Container::Webm, "libvpx-vp9"), (Container::Gif, "gif")] {
        let root = std::env::temp_dir().join(format!("hdrsnap-test-{}-{}", std::process::id(), container.ext()));
        std::fs::create_dir(&root).unwrap();
        let cfg = config(&root, container.ext(), ffmpeg.clone());
        let stage = root.join(format!("part.{}", container.ext()));
        let input = if container == Container::Webm { stage.clone() } else { root.join("part.mkv") };
        let log = root.join("log");
        let pcm = root.join("silence.f32");
        std::fs::write(&pcm, vec![0u8; 19200 * 8]).unwrap();
        let tracks = ["Desktop", "Mic"].map(|title| AudioInput {
            path: pcm.to_string_lossy().into_owned(),
            sample_rate: 48000,
            title: title.into(),
        });
        let job = EncodeJob {
            ffmpeg_input_pix_fmt: "bgra",
            width: 128,
            height: 128,
            fps: 30,
            encoder,
            quality: 75,
            container,
            output: &input.to_string_lossy(),
            audio: &tracks,
            audio_tracks: if container == Container::Mp4 { AudioTracks::Separate } else { AudioTracks::Mixed },
        };
        let mut sink = Sink::spawn(&ffmpeg, &encoders::live_args(&job), &log).unwrap();
        for tick in [1, 2, 9, 12] {
            sink.submit(vec![tick as u8 * 10; 128 * 128 * 4], tick, 30);
        }
        sink.finish().unwrap();
        assert_eq!(sink.stats.repeated(), 8);
        finalize(&cfg, &input, &stage, container, encoder, 30, &log).unwrap();
        assert!(!input.exists());
        let map = match container {
            Container::Mp4 => "0:a:1",
            Container::Webm => "0:a:0",
            Container::Gif => "0:v:0",
        };
        std::fs::remove_file(pcm).unwrap();
        assert!(Command::new(&ffmpeg)
            .args(["-v", "error", "-xerror", "-i"])
            .arg(&cfg.output)
            .args(["-map", "0:v:0", "-map", map, "-f", "null", "-"])
            .status()
            .unwrap()
            .success());
        std::fs::remove_file(cfg.output).unwrap();
        std::fs::remove_file(log).unwrap();
        std::fs::remove_dir(root).unwrap();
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
