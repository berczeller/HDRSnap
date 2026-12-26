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
    notified: usize,
    video_warning: bool,
}
impl Status {
    /// Show new warnings once but keep the full history for the saved file.
    pub fn new_warnings(&mut self) -> String {
        let message = self.warnings[self.notified..].join("\n");
        self.notified = self.warnings.len();
        message
    }

    pub fn warn_video(&mut self, message: String) {
        if !self.video_warning {
            self.warnings.push(message);
            self.video_warning = true;
        }
    }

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

#[test]
fn warnings_survive_live_notifications() {
    let mut s = Status::default();
    s.warn_video("Slow".into());
    assert_eq!(s.new_warnings(), "Slow");
    s.warn_video("Duplicate".into());
    assert_eq!(s.new_warnings(), "");
    s.warnings.push("Microphone".into());
    assert_eq!(s.new_warnings(), "Microphone");
    assert_eq!(s.warnings, ["Slow", "Microphone"]);
}
