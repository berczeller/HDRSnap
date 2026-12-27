//! Video encoder catalogue and FFmpeg command lines.
//!
//! FFmpeg receives timestamped frames on stdin: NV12 from the GPU
//! path (already tone mapped and converted to BT.709 limited range), or BGRA
//! from the GDI fallback / GIF path.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    Mp4,
    Webm,
    Gif,
}

impl Container {
    pub fn from_setting(s: &str) -> Self {
        match s {
            "webm" => Container::Webm,
            "gif" => Container::Gif,
            _ => Container::Mp4,
        }
    }
    pub fn ext(self) -> &'static str {
        match self {
            Container::Mp4 => "mp4",
            Container::Webm => "webm",
            Container::Gif => "gif",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    X264,
    X265,
    Nvenc,
    Amf,
    Qsv,
    Vp9,
    Aom,
}

pub struct EncoderInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub containers: &'static [Container],
    pub kind: Kind,
    pub hardware: bool,
    /// Codec max frame width (H.264 hardware encoders stop at 4096).
    pub max_width: u32,
    /// AV1 / HEVC use a different quality scale.
    pub codec: &'static str,
}

use Container::*;

pub const ENCODERS: &[EncoderInfo] = &[
    EncoderInfo {
        id: "h264_nvenc",
        label: "NVIDIA NVENC H.264",
        containers: &[Mp4],
        kind: Kind::Nvenc,
        hardware: true,
        max_width: 4096,
        codec: "h264",
    },
    EncoderInfo {
        id: "hevc_nvenc",
        label: "NVIDIA NVENC HEVC (H.265)",
        containers: &[Mp4],
        kind: Kind::Nvenc,
        hardware: true,
        max_width: 8192,
        codec: "hevc",
    },
    EncoderInfo {
        id: "av1_nvenc",
        label: "NVIDIA NVENC AV1",
        containers: &[Mp4, Webm],
        kind: Kind::Nvenc,
        hardware: true,
        max_width: 8192,
        codec: "av1",
    },
    EncoderInfo {
        id: "h264_amf",
        label: "AMD AMF H.264",
        containers: &[Mp4],
        kind: Kind::Amf,
        hardware: true,
        max_width: 4096,
        codec: "h264",
    },
    EncoderInfo {
        id: "hevc_amf",
        label: "AMD AMF HEVC (H.265)",
        containers: &[Mp4],
        kind: Kind::Amf,
        hardware: true,
        max_width: 8192,
        codec: "hevc",
    },
    EncoderInfo {
        id: "av1_amf",
        label: "AMD AMF AV1",
        containers: &[Mp4, Webm],
        kind: Kind::Amf,
        hardware: true,
        max_width: 8192,
        codec: "av1",
    },
    EncoderInfo {
        id: "h264_qsv",
        label: "Intel Quick Sync H.264",
        containers: &[Mp4],
        kind: Kind::Qsv,
        hardware: true,
        max_width: 4096,
        codec: "h264",
    },
    EncoderInfo {
        id: "hevc_qsv",
        label: "Intel Quick Sync HEVC (H.265)",
        containers: &[Mp4],
        kind: Kind::Qsv,
        hardware: true,
        max_width: 8192,
        codec: "hevc",
    },
    EncoderInfo {
        id: "av1_qsv",
        label: "Intel Quick Sync AV1",
        containers: &[Mp4, Webm],
        kind: Kind::Qsv,
        hardware: true,
        max_width: 8192,
        codec: "av1",
    },
    EncoderInfo {
        id: "libx264",
        label: "x264 H.264 (CPU)",
        containers: &[Mp4],
        kind: Kind::X264,
        hardware: false,
        max_width: 16384,
        codec: "h264",
    },
    EncoderInfo {
        id: "libx265",
        label: "x265 HEVC (CPU, slow)",
        containers: &[Mp4],
        kind: Kind::X265,
        hardware: false,
        max_width: 16384,
        codec: "hevc",
    },
    EncoderInfo {
        id: "libvpx-vp9",
        label: "VP9 (CPU)",
        containers: &[Webm],
        kind: Kind::Vp9,
        hardware: false,
        max_width: 16384,
        codec: "vp9",
    },
    EncoderInfo {
        id: "libaom-av1",
        label: "AV1 libaom (CPU, very slow)",
        containers: &[Webm],
        kind: Kind::Aom,
        hardware: false,
        max_width: 16384,
        codec: "av1",
    },
];

pub fn info(id: &str) -> Option<&'static EncoderInfo> {
    ENCODERS.iter().find(|e| e.id == id)
}

pub fn encoders_for(c: Container) -> impl Iterator<Item = &'static EncoderInfo> {
    ENCODERS.iter().filter(move |e| e.containers.contains(&c))
}

/// Preference order for "auto". Hardware first; H.264 hardware is skipped
/// for frames wider than it supports (e.g. 5120x1440 super-ultrawides).
pub fn auto_candidates(c: Container, width: u32) -> Vec<&'static str> {
    let order: &[&str] = match c {
        Mp4 => &["h264_nvenc", "hevc_nvenc", "h264_amf", "hevc_amf", "h264_qsv", "hevc_qsv", "libx264"],
        Webm => &["av1_nvenc", "av1_amf", "av1_qsv", "libvpx-vp9"],
        Gif => &[],
    };
    order.iter().copied().filter(|id| info(id).map(|e| width <= e.max_width).unwrap_or(false)).collect()
}

/// Map the 1..100 Quality slider to the encoder's quantizer (lower = better).
pub fn quantizer(e: &EncoderInfo, quality: u32) -> u32 {
    let q = quality.clamp(1, 100) as f32;
    let t = (q - 1.0) / 99.0; // 0 = worst, 1 = best
    let (worst, best) = match (e.kind, e.codec) {
        (Kind::Vp9 | Kind::Aom, _) => (55.0, 15.0),
        (_, "av1") => (55.0, 18.0),
        _ => (40.0, 14.0),
    };
    (worst + (best - worst) * t).round() as u32
}

/// One raw audio stream for ffmpeg: interleaved f32le stereo, read from a
/// named pipe (or any path ffmpeg can open).
#[derive(Clone, Debug, PartialEq)]
pub struct AudioInput {
    pub path: String,
    pub sample_rate: u32,
    /// Track name shown by players / editors ("System audio", "Microphone").
    pub title: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioTracks {
    /// Every source mixed into one track.
    Mixed,
    /// One audio track per source inside the video file.
    Separate,
}

impl AudioTracks {
    pub fn from_setting(s: &str) -> Self {
        if s == "separate" {
            AudioTracks::Separate
        } else {
            AudioTracks::Mixed
        }
    }
}

/// Audio codec + bitrate for a container (GIF has no audio).
pub fn audio_codec(c: Container) -> Option<(&'static str, &'static str)> {
    match c {
        Mp4 => Some(("aac", "192k")),
        Webm => Some(("libopus", "160k")),
        Gif => None,
    }
}

/// Round the proportional side to the nearest multiple of two, matching
/// FFmpeg's -2 scale dimension and the 4:2:0 chroma grid.
fn proportional(side: u32, from: u32, to: u32) -> u32 {
    let scaled = (u64::from(side) * u64::from(to) + u64::from(from)) / (2 * u64::from(from));
    (2 * scaled.max(1)) as u32
}

/// Cap the height of a video without upscaling smaller captures.
pub fn video_size(width: u32, height: u32, max_height: u32) -> (u32, u32) {
    let limit = max_height & !1;
    if limit == 0 || limit >= height {
        (width, height)
    } else {
        (proportional(width, height, limit), limit)
    }
}

pub fn gif_size(width: u32, height: u32, max_width: u32) -> (u32, u32) {
    if max_width == 0 || max_width >= width {
        (width, height)
    } else {
        (max_width, proportional(height, width, max_width))
    }
}

pub struct EncodeJob<'a> {
    pub ffmpeg_input_pix_fmt: &'a str, // "nv12" or "bgra"
    /// Dimensions of capture frames arriving on stdin.
    pub width: u32,
    pub height: u32,
    pub output_size: (u32, u32),
    pub fps: u32,
    pub encoder: &'a str,
    pub quality: u32,
    pub container: Container,
    pub output: &'a str,
}

/// Arguments for the live encode (frames on stdin).
pub fn live_args(job: &EncodeJob) -> Vec<String> {
    let mut a =
        vec!["-hide_banner".into(), "-loglevel".into(), "warning".into(), "-n".into(), "-abort_on".into(), "empty_output_stream".into()];
    a.extend(crate::recording::video_input_args());
    a.extend(crate::recording::video_timing_args(job.fps));
    if job.output.ends_with(".mkv") {
        // Publish video bytes to disk regularly, even on a nearly static desktop.
        a.extend(["-cluster_time_limit".into(), "500".into(), "-flush_packets".into(), "1".into()]);
    }

    if job.container == Gif {
        // GIF: lossless intermediate first, palette pass when recording stops.
        a.extend(["-c:v", "libx264rgb", "-preset", "ultrafast", "-qp", "0"].iter().map(|s| s.to_string()));
        a.push(job.output.into());
        return a;
    }

    let e = info(job.encoder).unwrap_or_else(|| info("libx264").unwrap());
    let qv = quantizer(e, job.quality).to_string();
    let (w, h) = job.output_size;
    if job.ffmpeg_input_pix_fmt != "nv12" {
        // Resize and convert GDI's RGB frames in one pass.
        a.extend(["-vf".into(), format!("scale={w}:{h}:out_color_matrix=bt709:out_range=tv,format=nv12")]);
    } else if (w, h) != (job.width, job.height) {
        a.extend(["-vf".into(), format!("scale={w}:{h}")]);
    }
    a.extend(["-c:v".into(), e.id.into()]);
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    match e.kind {
        Kind::X264 => a.extend(s(&["-preset", "veryfast", "-crf", &qv, "-pix_fmt", "yuv420p"])),
        Kind::X265 => a.extend(s(&["-preset", "ultrafast", "-crf", &qv, "-pix_fmt", "yuv420p"])),
        Kind::Nvenc => a.extend(s(&["-preset", "p4", "-tune", "hq", "-rc", "vbr", "-cq", &qv, "-b:v", "0"])),
        Kind::Amf => a.extend(s(&["-quality", "balanced", "-rc", "cqp", "-qp_i", &qv, "-qp_p", &qv])),
        Kind::Qsv => a.extend(s(&["-preset", "faster", "-global_quality", &qv])),
        Kind::Vp9 => {
            a.extend(s(&["-deadline", "realtime", "-cpu-used", "8", "-row-mt", "1", "-crf", &qv, "-b:v", "0", "-pix_fmt", "yuv420p"]))
        }
        Kind::Aom => {
            a.extend(s(&["-usage", "realtime", "-cpu-used", "8", "-row-mt", "1", "-crf", &qv, "-b:v", "0", "-pix_fmt", "yuv420p"]))
        }
    }
    if e.codec == "hevc" && job.container == Mp4 && !job.output.ends_with(".mkv") {
        a.extend(s(&["-tag:v", "hvc1"])); // plays in Windows/Apple players
    }
    // Matroska does not preserve decode timestamps for reordered pictures.
    // Keep DTS equal to PTS so MP4 retains the full duration across frame gaps.
    if job.container == Mp4 && e.codec != "av1" {
        a.extend(s(&["-bf", "0"]));
    }
    // Keyframe every 2 s so seeking works well.
    a.extend(["-g".into(), (job.fps * 2).to_string()]);
    a.extend(s(&["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"]));
    if job.container == Mp4 && !job.output.ends_with(".mkv") {
        a.extend(s(&["-movflags", "+faststart"]));
    }
    a.push(job.output.into());
    a
}

/// The audio process has its own inputs and file, so video backpressure
/// cannot prevent it from draining either capture pipe.
pub fn audio_args(audio: &[AudioInput], tracks: AudioTracks, container: Container) -> Vec<String> {
    let Some((codec, bitrate)) = audio_codec(container) else { return Vec::new() };
    if audio.is_empty() {
        return Vec::new();
    }
    let mut a =
        vec!["-hide_banner".into(), "-loglevel".into(), "warning".into(), "-n".into(), "-abort_on".into(), "empty_output_stream".into()];
    for inp in audio {
        a.extend(
            // raw PCM needs no probing; without these ffmpeg 7.x waits ~5 s of
            // real-time audio before it starts reading the video
            [
                "-probesize",
                "32",
                "-analyzeduration",
                "0",
                "-f",
                "f32le",
                "-ar",
                &inp.sample_rate.to_string(),
                "-ch_layout",
                "stereo",
                "-thread_queue_size",
                "512",
                "-i",
                &inp.path,
            ]
            .iter()
            .map(|s| s.to_string()),
        );
    }

    let titles: Vec<String> = if tracks == AudioTracks::Mixed && audio.len() > 1 {
        let ins: String = (0..audio.len()).map(|i| format!("[{i}:a]")).collect();
        a.push("-filter_complex".into());
        a.push(format!("{ins}amix=inputs={}:duration=longest:normalize=0,alimiter=limit=0.98:level=false:latency=1[aout]", audio.len()));
        a.extend(["-map".into(), "[aout]".into()]);
        vec![audio.iter().map(|i| i.title.as_str()).collect::<Vec<_>>().join(" + ")]
    } else {
        for i in 0..audio.len() {
            a.extend(["-map".into(), format!("{i}:a")]);
        }
        audio.iter().map(|i| i.title.clone()).collect()
    };
    a.extend(["-c:a".into(), codec.into(), "-b:a".into(), bitrate.into(), "-ar".into(), "48000".into()]);
    for (i, t) in titles.iter().enumerate() {
        a.push(format!("-metadata:s:a:{i}"));
        a.push(format!("title={t}"));
        a.push(format!("-metadata:s:a:{i}"));
        a.push(format!("handler_name={t}"));
    }
    // The first track plays by default; the others are still there for editors.
    a.extend(["-disposition:a:0".into(), "default".into(), "-cluster_time_limit".into(), "1000".into(), "-f".into(), "matroska".into()]);
    a
}

/// Quick availability probe for an audio encoder.
pub fn audio_probe_args(codec: &str) -> Vec<String> {
    ["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo", "-t", "0.1", "-c:a", codec, "-f", "null", "-"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

/// Second pass for GIF: palette per clip, optional downscale.
pub fn gif_args(input: &str, output: &str, fps: u32, output_size: (u32, u32), quality: u32) -> Vec<String> {
    let q = quality.clamp(1, 100);
    let colors = (32 + (q * 224) / 100).min(256);
    let dither = if q >= 60 { "sierra2_4a" } else { "bayer:bayer_scale=3" };
    let (w, h) = output_size;
    let filter = format!(
        "fps={fps},scale={w}:{h}:flags=lanczos,split[a][b];[a]palettegen=max_colors={colors}:stats_mode=diff[p];[b][p]paletteuse=dither={dither}:diff_mode=rectangle"
    );
    ["-hide_banner", "-loglevel", "level+warning", "-n", "-i", input, "-vf", &filter, "-loop", "0", output]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

/// Quick availability probe: encode one tiny frame.
pub fn probe_args(encoder: &str) -> Vec<String> {
    probe_args_at(encoder, 320, 240, 30)
}

pub fn probe_args_at(encoder: &str, width: u32, height: u32, fps: u32) -> Vec<String> {
    let fmt = if encoder.contains("qsv") || encoder.contains("nvenc") || encoder.contains("amf") { "nv12" } else { "yuv420p" };
    [
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        &format!("color=black:s={width}x{height}:r={fps},format={fmt}"),
        "-frames:v",
        "1",
        "-pix_fmt",
        fmt,
        "-c:v",
        encoder,
        "-f",
        "null",
        "-",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_skips_h264_hw_for_wide_frames() {
        let c = auto_candidates(Mp4, 5120);
        assert_eq!(c[0], "hevc_nvenc");
        assert!(c.contains(&"libx264"));
        assert_eq!(auto_candidates(Mp4, 2560)[0], "h264_nvenc");
        assert_eq!(auto_candidates(Webm, 5120)[0], "av1_nvenc");
    }

    #[test]
    fn quality_mapping() {
        let x = info("libx264").unwrap();
        assert_eq!(quantizer(x, 100), 14);
        assert_eq!(quantizer(x, 1), 40);
        assert!(quantizer(x, 70) < 24);
        let a = info("av1_nvenc").unwrap();
        assert!(quantizer(a, 70) > quantizer(x, 70));
    }

    #[test]
    fn downscaling_preserves_shape_and_skips_smaller_captures() {
        assert_eq!(video_size(5120, 1440, 0), (5120, 1440));
        assert_eq!(video_size(5120, 1440, 1080), (3840, 1080));
        assert_eq!(video_size(2560, 1440, 1080), (1920, 1080));
        assert_eq!(video_size(1080, 1920, 720), (406, 720));
        assert_eq!(video_size(1318, 788, 720), (1204, 720));
        assert_eq!(video_size(640, 360, 720), (640, 360));
        assert_eq!(gif_size(5120, 1440, 960), (960, 270));
        assert_eq!(gif_size(640, 360, 960), (640, 360));
    }

    #[test]
    fn builds_args() {
        let mut job = EncodeJob {
            ffmpeg_input_pix_fmt: "nv12",
            width: 5120,
            height: 1440,
            output_size: (5120, 1440),
            fps: 60,
            encoder: "hevc_nvenc",
            quality: 70,
            container: Mp4,
            output: "out.mp4",
        };
        let a = live_args(&job).join(" ");
        assert!(probe_args_at(job.encoder, job.width, job.height, job.fps).join(" ").contains("s=5120x1440:r=60,format=nv12"));
        assert!(!a.contains("-map"));
        assert!(a.contains("-i -"));
        assert!(a.contains("-c:v hevc_nvenc"));
        assert!(a.contains("-tag:v hvc1"));
        assert!(a.ends_with("out.mp4"));
        assert!(!a.contains("-vf"));
        job.output_size = video_size(job.width, job.height, 1080);
        let a = live_args(&job).join(" ");
        assert!(a.contains("-vf scale=3840:1080 "));
        job.ffmpeg_input_pix_fmt = "bgra";
        let a = live_args(&job).join(" ");
        assert!(a.contains("-vf scale=3840:1080:out_color_matrix=bt709:out_range=tv,format=nv12"));
        let g = gif_args("in.mkv", "o.gif", 15, gif_size(5120, 1440, 960), 80).join(" ");
        assert!(g.contains("scale=960:270"));
        assert!(g.contains("palettegen=max_colors=211"));
    }

    #[test]
    fn audio_args_mixed_and_separate() {
        let ins = [
            AudioInput { path: r"\\.\pipe\sys".into(), sample_rate: 48000, title: "System audio".into() },
            AudioInput { path: r"\\.\pipe\mic".into(), sample_rate: 44100, title: "Microphone".into() },
        ];
        let m = audio_args(&ins, AudioTracks::Mixed, Mp4).join(" ");
        assert!(m.contains(r"-ar 44100 -ch_layout stereo -thread_queue_size 512 -i \\.\pipe\mic"));
        assert!(m.contains("[0:a][1:a]amix=inputs=2"));
        assert!(!m.contains("0:v"));
        assert!(m.contains("-map [aout] -c:a aac"));
        assert!(m.contains("title=System audio + Microphone"));

        let s = audio_args(&ins, AudioTracks::Separate, Webm).join(" ");
        assert!(!s.contains("amix"));
        assert!(s.contains("-map 0:a -map 1:a -c:a libopus"));
        assert!(s.contains("-metadata:s:a:1 title=Microphone"));

        // one source: no mixing needed even in Mixed mode
        let one = audio_args(&ins[..1], AudioTracks::Mixed, Mp4).join(" ");
        assert!(one.contains("-map 0:a -c:a aac"));

        // GIF never gets audio
        let g = audio_args(&ins, AudioTracks::Mixed, Gif).join(" ");
        assert!(!g.contains("pipe"));
    }
}
