use super::*;

impl AudioStream {
    /// Clocked stereo audio through the same queue and named pipe as a real device.
    pub fn synthetic(source: Source, status: Arc<Mutex<Status>>) -> Result<Self, String> {
        Self::start_with(source, status, generate_audio)
    }
}

fn generate_audio(
    source: &Source,
    stop: &AtomicBool,
    start_at: &Mutex<Option<Instant>>,
    queue: &mut AudioQueue,
    ready: &SyncSender<Result<u32, String>>,
    status: &Mutex<Status>,
) -> Result<(), String> {
    const RATE: u32 = 48_000;
    let frequency = if matches!(source, Source::System) { 400.0 } else { 700.0 };
    let mut packet = Vec::with_capacity(480 * 8);
    for i in 0..480 {
        let sample = (std::f32::consts::TAU * frequency * i as f32 / RATE as f32).sin() * 0.15;
        packet.extend_from_slice(&sample.to_le_bytes());
        packet.extend_from_slice(&sample.to_le_bytes());
    }
    let _ = ready.try_send(Ok(RATE));
    let start = loop {
        if let Some(start) = *start_at.lock().unwrap() {
            break start;
        }
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    for i in 1.. {
        std::thread::sleep(Duration::from_millis(10 * i).saturating_sub(start.elapsed()));
        queue.send(0, packet.clone(), source, status)?;
        if stop.load(Ordering::Relaxed) {
            break;
        }
    }
    Ok(())
}

#[test]
fn full_queue_recovers_after_more_than_five_seconds_and_preserves_tail() {
    let (tx, rx) = sync_channel(1);
    let tail = Arc::new(AtomicU64::new(0));
    let mut queue = AudioQueue { tx, tail: tail.clone(), gap: 0, lost: 0 };
    let status = Mutex::new(Status::default());
    let source = Source::System;
    queue.send(0, vec![1; 8], &source, &status).unwrap();
    for _ in 0..600 {
        queue.send(0, vec![2; 480 * 8], &source, &status).unwrap();
    }
    assert_eq!(queue.lost, 6 * 48000);
    assert_eq!(rx.try_recv().unwrap(), (0, vec![1; 8]));
    queue.send(0, vec![3; 8], &source, &status).unwrap();
    queue.send(10, vec![4; 8], &source, &status).unwrap();
    queue.send(2, Vec::new(), &source, &status).unwrap();
    drop(queue);
    let mut audio = Vec::new();
    drain_packets(&mut audio, rx, &tail).unwrap();
    let resume = 6 * 48000 * 8;
    assert_eq!(audio.len(), resume + 8 + 13 * 8);
    assert!(audio[..resume].iter().all(|b| *b == 0));
    assert_eq!(&audio[resume..resume + 8], &[3; 8]);
    assert!(audio[resume + 8..].iter().all(|b| *b == 0));
    assert_eq!(status.lock().unwrap().warnings.len(), 1);
}

#[test]
fn missing_pipe_reader_does_not_hang_shutdown() {
    let mut source = AudioStream::synthetic(Source::System, Arc::default()).unwrap();
    let start = Instant::now();
    source.finish();
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn disconnected_reader_surfaces_a_warning() {
    use std::io::Read;
    let status = Arc::new(Mutex::new(Status::default()));
    let mut stream = AudioStream::synthetic(Source::Microphone(String::new()), status.clone()).unwrap();
    let mut reader = File::open(&stream.input.path).unwrap();
    stream.begin(Instant::now());
    let mut data = [0; 480 * 8];
    reader.read_exact(&mut data).unwrap();
    assert!(data.iter().any(|b| *b != 0));
    drop(reader);
    // Keep capturing until the writer actually attempts the disconnected pipe.
    // Stopping immediately can close a drained pipe with no failed writes.
    let deadline = Instant::now() + Duration::from_secs(2);
    while !stream.writer.as_ref().unwrap().is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(stream.writer.as_ref().unwrap().is_finished());
    stream.finish();
    assert!(status.lock().unwrap().warnings.iter().any(|w| w.contains("Microphone")));
}

#[test]
fn stalled_reader_cannot_block_shutdown() {
    let status = Arc::new(Mutex::new(Status::default()));
    let mut stream = AudioStream::synthetic(Source::System, status.clone()).unwrap();
    let _reader = File::open(&stream.input.path).unwrap();
    stream.begin(Instant::now());
    std::thread::sleep(Duration::from_millis(50));
    let start = Instant::now();
    stream.finish();
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(status.lock().unwrap().warnings.iter().any(|w| w.contains("System audio")));
}

#[test]
fn delayed_device_packets_stay_contiguous() {
    let mut clock = Timeline::new(48000);
    let packets = (1..=20).flat_map(|i| vec![i; 480 * 8]).collect::<Vec<_>>();
    assert_eq!(place_batch(&mut clock, 0.2, packets.clone()), (0, packets));
    assert_eq!(clock.written(), 9600);
}
