use std::time::Duration;
#[derive(Default)]
pub struct Metrics {
    pub frames: u64,
    pub unique: u64,
    pub peak: usize,
    pub capture: Duration,
    pub processing: Duration,
    pub skipped: u64,
}
impl Metrics {
    pub fn repeated(&self) -> u64 {
        self.frames.saturating_sub(self.unique)
    }
}
