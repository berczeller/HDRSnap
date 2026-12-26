use std::time::Duration;
#[derive(Default)]
pub struct Metrics {
    /// Length of the video timeline in nominal frame intervals.
    pub frames: u64,
    /// Submitted images. Timestamp gaps consume no encoder slots.
    pub unique: u64,
    pub terminal_repeat: bool,
    pub peak: usize,
    pub capture: Duration,
    pub processing: Duration,
    pub skipped: u64,
}
impl Metrics {
    pub fn repeated(&self) -> u64 {
        u64::from(self.terminal_repeat)
    }

    pub fn missed(&self) -> u64 {
        self.frames.saturating_sub(self.unique + self.repeated())
    }
}
