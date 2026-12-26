//! One uncompressed Matroska track on the encoder's stdin. Each frame carries
//! its capture timestamp, so a late frame costs one write regardless of the gap.
//! Only the small EBML header and cluster prefix are built here. The caller
//! writes pixels directly from the capture buffer.

use std::io::{self, Write};

pub fn video_input_args() -> Vec<String> {
    ["-f", "matroska", "-probesize", "32", "-analyzeduration", "0", "-thread_queue_size", "2", "-i", "-"].map(String::from).into()
}

pub fn video_timing_args(fps: u32) -> Vec<String> {
    vec!["-fps_mode:v".into(), "passthrough".into(), "-enc_time_base:v".into(), format!("1:{fps}")]
}

// A fixed eight-byte EBML size prefix accommodates large desktop frames.
fn size(n: usize) -> [u8; 8] {
    ((1u64 << 56) | n as u64).to_be_bytes()
}

fn element(dst: &mut Vec<u8>, id: &[u8], data: &[u8]) {
    dst.extend_from_slice(id);
    dst.extend_from_slice(&size(data.len()));
    dst.extend_from_slice(data);
}

pub struct VideoStream {
    header: Vec<u8>,
    frame_bytes: usize,
    fps: u32,
}

impl VideoStream {
    pub fn new(format: &str, width: u32, height: u32, fps: u32) -> io::Result<Self> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "Invalid video stream format");
        if width == 0 || height == 0 || !(1..=240).contains(&fps) {
            return Err(invalid());
        }
        let pixels = u64::from(width) * u64::from(height);
        let bytes = match format {
            "nv12" if width.is_multiple_of(2) && height.is_multiple_of(2) => pixels.checked_mul(3).map(|n| n / 2),
            "bgra" | "rgba" => pixels.checked_mul(4),
            _ => None,
        }
        .filter(|&n| n <= i32::MAX as u64)
        .ok_or_else(invalid)?;

        let mut ebml = Vec::new();
        element(&mut ebml, &[0x42, 0x82], b"matroska");
        element(&mut ebml, &[0x42, 0x87], &[4]); // DocTypeVersion
        element(&mut ebml, &[0x42, 0x85], &[2]); // DocTypeReadVersion
        let mut header = Vec::new();
        element(&mut header, &[0x1a, 0x45, 0xdf, 0xa3], &ebml);
        // Segment with unknown length, closed by EOF.
        header.extend_from_slice(&[0x18, 0x53, 0x80, 0x67, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);

        let mut info = Vec::new();
        element(&mut info, &[0x2a, 0xd7, 0xb1], &1_000_000u32.to_be_bytes()); // ms ticks
        element(&mut info, &[0x4d, 0x80], b"HDRSnap");
        element(&mut info, &[0x57, 0x41], b"HDRSnap");
        element(&mut header, &[0x15, 0x49, 0xa9, 0x66], &info);

        let mut video = Vec::new();
        element(&mut video, &[0xb0], &width.to_be_bytes());
        element(&mut video, &[0xba], &height.to_be_bytes());
        element(&mut video, &[0x2e, 0xb5, 0x24], format.to_ascii_uppercase().as_bytes());
        if format == "nv12" {
            // The GPU already produces limited-range BT.709. Without input
            // metadata FFmpeg inserts a second conversion before the encoder.
            let mut colour = Vec::new();
            // Matrix coefficients, range, transfer characteristics, primaries.
            for id in [0xb1, 0xb9, 0xba, 0xbb] {
                element(&mut colour, &[0x55, id], &[1]);
            }
            element(&mut video, &[0x55, 0xb0], &colour);
        }
        let mut track = Vec::new();
        element(&mut track, &[0xd7], &[1]); // TrackNumber
        element(&mut track, &[0x73, 0xc5], &[1]); // TrackUID
        element(&mut track, &[0x83], &[1]); // video
        element(&mut track, &[0x86], b"V_UNCOMPRESSED");
        let duration = (1_000_000_000 + fps / 2) / fps;
        element(&mut track, &[0x23, 0xe3, 0x83], &duration.to_be_bytes());
        element(&mut track, &[0xe0], &video);
        let mut tracks = Vec::new();
        element(&mut tracks, &[0xae], &track);
        element(&mut header, &[0x16, 0x54, 0xae, 0x6b], &tracks);
        Ok(Self { header, frame_bytes: bytes as usize, fps })
    }

    pub fn write_header(&self, out: &mut impl Write) -> io::Result<()> {
        out.write_all(&self.header)
    }

    /// Capture ticks start at one. Convert the absolute tick each time to
    /// avoid accumulating a rounding error across long recordings.
    pub fn write_frame(&self, out: &mut impl Write, tick: u64, pixels: &[u8]) -> io::Result<()> {
        if pixels.len() != self.frame_bytes || tick == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid video frame"));
        }
        let ms = ((tick - 1) * 1000 + u64::from(self.fps / 2)) / u64::from(self.fps);
        // One finite Cluster, its absolute Timestamp, and a SimpleBlock for
        // track 1 with relative timestamp 0 and the keyframe flag set.
        let mut prefix = [0u8; 35];
        prefix[..4].copy_from_slice(&[0x1f, 0x43, 0xb6, 0x75]);
        prefix[4..12].copy_from_slice(&size(23 + pixels.len()));
        prefix[12..14].copy_from_slice(&[0xe7, 0x88]);
        prefix[14..22].copy_from_slice(&ms.to_be_bytes());
        prefix[22] = 0xa3;
        prefix[23..31].copy_from_slice(&size(4 + pixels.len()));
        prefix[31..].copy_from_slice(&[0x81, 0, 0, 0x80]);
        out.write_all(&prefix)?;
        out.write_all(pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_cost_one_packet_even_after_hours() {
        for fps in [1, 15, 30, 59, 60, 120, 144, 240] {
            let stream = VideoStream::new("nv12", 2, 2, fps).unwrap();
            let mut data = Vec::new();
            let mut step = |tick| {
                data.clear();
                stream.write_frame(&mut data, tick, &[128; 6]).unwrap();
                assert_eq!(data.len(), 35 + 6);
                let ms = u64::from_be_bytes(data[14..22].try_into().unwrap());
                assert_eq!((ms * u64::from(fps) + 500) / 1000, tick - 1);
            };
            step(1);
            for i in 0..fps {
                step(86_400 * u64::from(fps) + u64::from(i) + 1);
            }
        }
    }

    #[test]
    fn malformed_frames_never_reach_the_pipe() {
        assert!(VideoStream::new("nv12", 5, 4, 60).is_err());
        assert!(VideoStream::new("rgba", 4, 4, 0).is_err());
        assert!(VideoStream::new("rgb", 4, 4, 60).is_err());
        let stream = VideoStream::new("bgra", 2, 2, 30).unwrap();
        let mut data = Vec::new();
        assert!(stream.write_frame(&mut data, 0, &[0; 16]).is_err());
        assert!(stream.write_frame(&mut data, 1, &[0; 15]).is_err());
        assert!(data.is_empty());
    }

    #[test]
    #[ignore = "requires the bundled FFmpeg"]
    fn ffmpeg_preserves_gaps_and_recognizes_gpu_color() {
        use std::process::{Command, Stdio};
        let pts = [0u64, 1, 2, 123, 124, 306_060];
        for format in ["nv12", "rgba", "bgra"] {
            let stream = VideoStream::new(format, 128, 128, 60).unwrap();
            let mut cmd = Command::new("vendor/ffmpeg/ffmpeg.exe");
            cmd.args(["-hide_banner", "-loglevel", "verbose"]).args(video_input_args()).args(video_timing_args(60));
            if format == "nv12" {
                // libx264 accepts NV12 directly, so this runs without NVENC hardware.
                cmd.args([
                    "-c:v",
                    "libx264",
                    "-colorspace",
                    "bt709",
                    "-color_range",
                    "tv",
                    "-color_trc",
                    "bt709",
                    "-color_primaries",
                    "bt709",
                ]);
            } else {
                cmd.args(["-c:v", "libx264rgb", "-qp", "0"]);
            }
            let mut child = cmd
                .args(["-preset", "ultrafast", "-f", "framecrc", "-"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let mut pipe = child.stdin.take().unwrap();
            let writer = std::thread::spawn(move || {
                stream.write_header(&mut pipe).unwrap();
                for tick in pts {
                    stream.write_frame(&mut pipe, tick + 1, &vec![128; stream.frame_bytes]).unwrap();
                }
            });
            let output = child.wait_with_output().unwrap();
            let log = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{log}");
            writer.join().unwrap();
            assert!(log.lines().any(|l| l.contains("Video: rawvideo") && l.contains(format)), "{log}");
            if format == "nv12" {
                assert!(log.contains("nv12(tv, bt709)"), "{log}");
                assert!(!log.contains("auto_scale_0"), "{log}");
            }
            let report = String::from_utf8(output.stdout).unwrap();
            assert!(report.contains("#tb 0: 1/60"), "{report}");
            let actual: Vec<u64> = report
                .lines()
                .filter(|l| !l.starts_with('#'))
                .map(|line| line.split(',').nth(2).unwrap().trim().parse().unwrap())
                .collect();
            assert_eq!(actual, pts);
        }
    }
}
