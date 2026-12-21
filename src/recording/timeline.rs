use std::time::Duration;

pub fn target(elapsed: Duration, fps: u32) -> u64 {
    (elapsed.as_nanos() * fps as u128 / 1_000_000_000) as u64 + 1
}

pub fn due(frame: u64, fps: u32) -> Duration {
    Duration::from_nanos((frame * 1_000_000_000).div_ceil(fps as u64))
}

#[test]
fn deadlines_follow_the_clock_after_a_stall() {
    for fps in [15, 30, 60, 120] {
        let n = target(Duration::from_secs(1800), fps);
        assert_eq!(n, 1800 * fps as u64 + 1);
        assert_eq!(target(due(n, fps), fps), n + 1);
    }
}
