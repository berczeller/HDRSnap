use std::time::Instant;
#[derive(Clone, Copy, Default)]
pub enum Phase {
    #[default]
    Starting,
    Capturing(Instant),
    Finalizing,
}
#[derive(Default)]
pub struct Status {
    pub phase: Phase,
    pub warnings: Vec<String>,
}
impl Status {
    pub fn begin(&mut self, t: Instant) {
        if matches!(self.phase, Phase::Starting) {
            self.phase = Phase::Capturing(t)
        }
    }
}
#[test]
fn cancelled_setup_stays_finalizing() {
    let mut s = Status { phase: Phase::Finalizing, ..Default::default() };
    s.begin(Instant::now());
    assert!(matches!(s.phase, Phase::Finalizing));
}
