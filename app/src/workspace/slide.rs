use std::time::{Duration, Instant};

const DURATION: Duration = Duration::from_millis(160);

#[derive(Clone, Copy)]
pub(super) struct Slide(Instant);

impl Slide {
    pub(super) fn start(previous: Option<Self>) -> Self {
        let now = Instant::now();
        let elapsed = previous.map_or(DURATION, |slide| now.duration_since(slide.0));
        Self(now - DURATION.saturating_sub(elapsed))
    }

    pub(super) fn finished(self) -> bool {
        self.0.elapsed() >= DURATION
    }

    pub(super) fn progress(self, opening: bool) -> f32 {
        let fraction = (self.0.elapsed().as_secs_f32() / DURATION.as_secs_f32()).min(1.0);
        if opening { fraction } else { 1.0 - fraction }
    }
}

pub(super) fn reveal(width: u16, t: f32) -> u16 {
    let eased = t * t * (3.0 - 2.0 * t);
    (eased * f32::from(width)).round() as u16
}
