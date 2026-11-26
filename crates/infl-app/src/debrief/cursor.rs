//! Playhead of the debrief replay.

use infl_core::SimTime;
use infl_sim::pacer::MAX_WALL_DT_S;

/// Fastest replay.
pub const MAX_SPEED: u32 = 100;

/// Playhead over `[start, end]`. Pure: the UI passes elapsed wall seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplayCursor {
    start: SimTime,
    end: SimTime,
    t: SimTime,
    speed: u32,
    playing: bool,
    /// Fraction of a millisecond carried to the next call.
    carry_ms: f64,
}

impl ReplayCursor {
    /// Paused at `start`, at full speed.
    pub fn new(start: SimTime, end: SimTime) -> Self {
        Self {
            start,
            end,
            t: start,
            speed: MAX_SPEED,
            playing: false,
            carry_ms: 0.0,
        }
    }

    pub fn start(&self) -> SimTime {
        self.start
    }
    pub fn end(&self) -> SimTime {
        self.end
    }
    pub fn time(&self) -> SimTime {
        self.t
    }
    pub fn speed(&self) -> u32 {
        self.speed
    }
    pub fn playing(&self) -> bool {
        self.playing
    }

    /// Clamped to `1..=MAX_SPEED`.
    pub fn set_speed(&mut self, speed: u32) {
        self.speed = speed.clamp(1, MAX_SPEED);
    }

    /// Play/pause. Playing from the end starts over.
    pub fn toggle(&mut self) {
        self.playing = !self.playing;
        if self.playing && self.t >= self.end {
            self.scrub(self.start);
        }
    }

    /// Moves the playhead, clamped to the session. Does not change play/pause.
    pub fn scrub(&mut self, t: SimTime) {
        self.t = t.clamp(self.start, self.end);
        self.carry_ms = 0.0;
    }

    /// Plays `wall_dt_s` elapsed wall seconds; stops at the end.
    pub fn advance(&mut self, wall_dt_s: f64) {
        if !self.playing || !wall_dt_s.is_finite() {
            return;
        }
        let ms =
            wall_dt_s.clamp(0.0, MAX_WALL_DT_S) * f64::from(self.speed) * 1000.0 + self.carry_ms;
        // Tolerance so that e.g. 2 × 0.5 ms released as floats gives exactly 1 ms.
        let whole = (ms + 1e-9).floor();
        self.carry_ms = (ms - whole).max(0.0);
        self.t = self.t.plus(whole as i64);
        if self.t >= self.end {
            self.t = self.end;
            self.playing = false;
            self.carry_ms = 0.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: SimTime = SimTime(7 * SimTime::HOUR);
    const END: SimTime = SimTime(8 * SimTime::HOUR);

    fn cursor() -> ReplayCursor {
        ReplayCursor::new(START, END)
    }

    /// Sim ms the playhead moved.
    fn moved(c: &mut ReplayCursor, dt: f64) -> i64 {
        let before = c.time();
        c.advance(dt);
        c.time().0 - before.0
    }

    #[test]
    fn starts_paused_at_the_open_at_full_speed() {
        let mut c = cursor();
        assert_eq!((c.time(), c.speed(), c.playing()), (START, 100, false));
        assert_eq!(moved(&mut c, 0.1), 0, "paused");
    }

    #[test]
    fn plays_at_the_chosen_speed_and_pauses() {
        let mut c = cursor();
        c.toggle();
        assert!(c.playing());
        assert_eq!(moved(&mut c, 0.1), 10_000, "×100 by default");
        c.set_speed(1);
        assert_eq!(moved(&mut c, 0.1), 100);
        c.toggle();
        assert!(!c.playing());
        assert_eq!(moved(&mut c, 0.1), 0);
    }

    #[test]
    fn speed_stays_between_1_and_100() {
        let mut c = cursor();
        c.set_speed(0);
        assert_eq!(c.speed(), 1);
        c.set_speed(1_000);
        assert_eq!(c.speed(), MAX_SPEED);
    }

    #[test]
    fn a_long_or_bad_frame_is_clamped() {
        let mut c = cursor();
        c.toggle();
        assert_eq!(moved(&mut c, 10.0), 25_000, "0.25 s at ×100");
        for dt in [-1.0, f64::NAN] {
            assert_eq!(moved(&mut c, dt), 0, "{dt}");
        }
    }

    #[test]
    fn fractions_of_a_millisecond_are_not_lost() {
        let mut c = cursor();
        c.toggle();
        c.set_speed(1);
        for _ in 0..10 {
            c.advance(0.000_25);
        }
        assert_eq!(c.time().0 - START.0, 2, "2.5 ms elapsed");
    }

    #[test]
    fn stops_at_the_end_and_replays_from_the_start() {
        let mut c = cursor();
        c.toggle();
        c.scrub(SimTime(END.0 - 5_000));
        assert_eq!(moved(&mut c, 0.1), 5_000);
        assert_eq!((c.time(), c.playing()), (END, false));
        assert_eq!(moved(&mut c, 0.1), 0);
        c.toggle();
        assert_eq!((c.time(), c.playing()), (START, true));
    }

    #[test]
    fn scrub_is_clamped_to_the_session() {
        let mut c = cursor();
        let t = SimTime(START.0 + 90_000);
        c.scrub(t);
        assert_eq!((c.time(), c.playing()), (t, false));
        c.scrub(SimTime(0));
        assert_eq!(c.time(), START);
        c.scrub(SimTime(END.0 + 1));
        assert_eq!(c.time(), END);
        c.scrub(t);
        c.toggle();
        c.scrub(SimTime(START.0 + 10_000));
        assert!(c.playing(), "scrubbing does not stop the replay");
    }

    #[test]
    fn an_empty_session_does_not_play() {
        let mut c = ReplayCursor::new(START, START);
        c.toggle();
        assert_eq!(moved(&mut c, 0.1), 0);
        assert!(!c.playing());
    }
}
