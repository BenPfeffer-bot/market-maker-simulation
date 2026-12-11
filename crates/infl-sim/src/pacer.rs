//! Pacer: converts elapsed wall time into released sim time (PLAN.md §1.5).
//!
//! The pacer is pure: the caller (the UI) measures wall time and passes the elapsed
//! seconds in. Nothing in here reads a clock, so the sim stays deterministic; pacing
//! only decides *when* the sim advances, never *what* happens.

use infl_core::{SimTime, Window};

/// Highest player-selectable acceleration.
pub const MAX_ACCEL: u32 = 60;
/// Acceleration cap around a scheduled print (PLAN.md §1.5: "1–2×"; placeholder). From how long
/// before to how long after: the print's window (`infl_core::Window::pacer_ms`), none for
/// importance 1.
pub const SLOW_ACCEL: u32 = 2;
/// The slowdown starts this long before an auction and ends with it.
pub const SLOW_BEFORE_AUCTION: i64 = 10 * SimTime::SECOND;
/// Acceleration cap while a question waits for the player.
pub const QUESTION_ACCEL: u32 = 1;
/// Longest wall-clock gap honoured in one call (a stalled or backgrounded window must
/// not make the market jump minutes ahead), seconds.
pub const MAX_WALL_DT_S: f64 = 0.25;

/// Releases sim time at `accel × wall_dt`, slowed around scheduled prints and auctions and
/// while a question waits for the player.
#[derive(Clone, Debug)]
pub struct Pacer {
    released: SimTime,
    accel: u32,
    paused: bool,
    /// Fraction of a millisecond carried to the next call.
    carry_ms: f64,
    /// Slowdown windows `[start, end)`, sorted.
    windows: Vec<(SimTime, SimTime)>,
    /// Those of the platforms the player has joined.
    joined: Vec<(SimTime, SimTime)>,
    /// A question waits for the player until then.
    question: Option<SimTime>,
}

impl Pacer {
    /// Starts at `start`, ×1, running. `prints` are the scheduled print times and their windows.
    pub fn new(start: SimTime, prints: &[(SimTime, Window)]) -> Self {
        let mut windows: Vec<_> = prints
            .iter()
            .filter_map(|(t, w)| w.pacer_ms.map(|(before, after)| (*t, before, after)))
            .map(|(t, before, after)| (SimTime(t.0 - before), SimTime(t.0 + after)))
            .collect();
        windows.sort();
        Self {
            released: start,
            accel: 1,
            paused: false,
            carry_ms: 0.0,
            windows,
            joined: Vec::new(),
            question: None,
        }
    }

    /// Slows auctions down too: their opening and closing times.
    pub fn with_auctions(mut self, auctions: &[(SimTime, SimTime)]) -> Self {
        self.windows.extend(
            auctions
                .iter()
                .map(|(open, close)| (SimTime(open.0 - SLOW_BEFORE_AUCTION), *close)),
        );
        self.windows.sort();
        self
    }

    /// The opening and closing times of the platforms the player is on: they slow down like
    /// auctions, until it leaves.
    pub fn set_joined(&mut self, platforms: &[(SimTime, SimTime)]) {
        let early = |(open, close): &(SimTime, SimTime)| (open.plus(-SLOW_BEFORE_AUCTION), *close);
        self.joined = platforms.iter().map(early).collect();
    }

    /// A question waits for the player until `until`, or none does (any more): the pace is at
    /// most ×[`QUESTION_ACCEL`] until then. To be called after every sim step and every command,
    /// with the sim's time: when the question arises, the time released past `now` (up to 15 s in
    /// one call at ×60) is taken back, so the sim must go no further than [`Pacer::released`] as
    /// it is then.
    pub fn set_question(&mut self, now: SimTime, until: Option<SimTime>) {
        if until.is_some() && self.question.is_none() && now < self.released {
            self.released = now;
            self.carry_ms = 0.0;
        }
        self.question = until;
    }

    /// Sim time released so far.
    pub fn released(&self) -> SimTime {
        self.released
    }

    /// The player's chosen acceleration.
    pub fn accel(&self) -> u32 {
        self.accel
    }

    /// Sets the chosen acceleration, clamped to `1..=MAX_ACCEL`.
    pub fn set_accel(&mut self, accel: u32) {
        self.accel = accel.clamp(1, MAX_ACCEL);
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// True when `t` lies in a slowdown window.
    pub fn slowed(&self, t: SimTime) -> bool {
        let mut all = self.windows.iter().chain(&self.joined);
        all.any(|&(a, b)| a <= t && t < b)
    }

    /// Acceleration actually applied at `t`: `min(choice, SLOW_ACCEL)` near a print and
    /// during an auction, `min(choice, QUESTION_ACCEL)` while a question waits.
    pub fn effective_accel(&self, t: SimTime) -> u32 {
        if self.question.is_some_and(|until| t < until) {
            self.accel.min(QUESTION_ACCEL)
        } else if self.slowed(t) {
            self.accel.min(SLOW_ACCEL)
        } else {
            self.accel
        }
    }

    /// First window edge or deadline strictly after `t`, where the effective acceleration may change.
    fn next_edge(&self, t: SimTime) -> Option<SimTime> {
        self.windows
            .iter()
            .chain(&self.joined)
            .flat_map(|&(a, b)| [a, b])
            .chain(self.question)
            .filter(|e| *e > t)
            .min()
    }

    /// Wall seconds from what is released to `to` at the chosen acceleration, if no question of a
    /// broker slows it down.
    pub fn wall_s(&self, to: SimTime) -> f64 {
        let (mut t, mut wall) = (self.released, 0.0);
        while t < to {
            let next = self.next_edge(t).map_or(to, |e| e.min(to));
            wall += (next.0 - t.0) as f64 / (1000.0 * f64::from(self.effective_accel(t)));
            t = next;
        }
        wall
    }

    /// The acceleration that brings to `to` in the closest to `wall_s` seconds, the slower one if
    /// two are as close. Slowdowns may leave none that is fast enough.
    pub fn accel_for(&self, to: SimTime, wall_s: f64) -> u32 {
        let mut p = self.clone();
        let mut best = (f64::INFINITY, 1);
        for accel in 1..=MAX_ACCEL {
            p.set_accel(accel);
            let off = (p.wall_s(to) - wall_s).abs();
            if off < best.0 {
                best = (off, accel);
            }
        }
        best.1
    }

    /// Releases sim time for `wall_dt_s` elapsed wall seconds and returns the new
    /// released time. Paused: releases nothing.
    pub fn advance(&mut self, wall_dt_s: f64) -> SimTime {
        if self.paused || !wall_dt_s.is_finite() {
            return self.released;
        }
        let mut wall = wall_dt_s.clamp(0.0, MAX_WALL_DT_S);
        loop {
            let rate = f64::from(self.effective_accel(self.released)) * 1000.0; // ms per wall s
            let avail = wall * rate + self.carry_ms;
            if let Some(edge) = self.next_edge(self.released) {
                let to_edge = (edge.0 - self.released.0) as f64;
                if avail >= to_edge {
                    wall -= (to_edge - self.carry_ms).max(0.0) / rate;
                    self.released = edge;
                    self.carry_ms = 0.0;
                    continue;
                }
            }
            // Tolerance so that e.g. 2 × 0.5 ms released as floats gives exactly 1 ms.
            let whole = (avail + 1e-9).floor();
            self.released = SimTime(self.released.0 + whole as i64);
            self.carry_ms = (avail - whole).max(0.0);
            return self.released;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: SimTime = SimTime(9 * SimTime::HOUR);
    const FLASH: SimTime = SimTime(11 * SimTime::HOUR);
    /// The EA flash's slowdown: from 5 min before to 10 min after.
    const SLOW_BEFORE: i64 = 5 * SimTime::MINUTE;
    const SLOW_AFTER: i64 = 10 * SimTime::MINUTE;

    fn ms(p: &Pacer) -> i64 {
        p.released().0 - T0.0
    }

    #[test]
    fn a_joined_platform_slows_from_ten_seconds_before_until_it_is_left() {
        let open = T0.plus(60_000);
        let window = (open, open.plus(300_000));
        let mut p = Pacer::new(T0, &[]);
        p.set_accel(60);
        assert_eq!(p.effective_accel(open), 60);
        p.set_joined(&[window]);
        assert_eq!(p.effective_accel(open.plus(-10_001)), 60);
        for t in [open.plus(-10_000), open, open.plus(299_999)] {
            assert_eq!(p.effective_accel(t), SLOW_ACCEL, "{t}");
        }
        assert_eq!(p.effective_accel(open.plus(300_000)), 60);
        // 0.25 s of wall time at ×60 stop at the edge: 15 s of 50.
        p.advance(0.25);
        assert_eq!(ms(&p), 15_000);
        for _ in 0..3 {
            p.advance(0.25);
        }
        // 35 s more at ×60 take 0.583 s, the rest of the second call on at ×2.
        assert_eq!(ms(&p), 50_000 + ((0.75 - 35.0 / 60.0) * 2_000.0) as i64);
        p.set_joined(&[]);
        assert_eq!(p.effective_accel(open), 60);
    }

    #[test]
    fn x1_releases_wall_time() {
        let mut p = Pacer::new(T0, &[]);
        for _ in 0..4 {
            p.advance(0.25);
        }
        assert_eq!(ms(&p), 1000);
    }

    #[test]
    fn x10_releases_ten_times_wall_time() {
        let mut p = Pacer::new(T0, &[]);
        p.set_accel(10);
        p.advance(0.1);
        assert_eq!(ms(&p), 1000);
    }

    #[test]
    fn fractional_milliseconds_carry_over() {
        let mut p = Pacer::new(T0, &[]);
        p.advance(0.0005);
        assert_eq!(ms(&p), 0);
        p.advance(0.0005);
        assert_eq!(ms(&p), 1);
    }

    #[test]
    fn paused_releases_nothing() {
        let mut p = Pacer::new(T0, &[]);
        p.set_paused(true);
        p.advance(0.2);
        assert_eq!(ms(&p), 0);
        p.set_paused(false);
        p.advance(0.2);
        assert_eq!(ms(&p), 200);
    }

    #[test]
    fn long_wall_gap_is_clamped() {
        let mut p = Pacer::new(T0, &[]);
        p.set_accel(60);
        p.advance(30.0);
        assert_eq!(ms(&p), 15_000); // 0.25 s × 60
        p.advance(f64::NAN);
        p.advance(-1.0);
        assert_eq!(ms(&p), 15_000);
    }

    #[test]
    fn accel_is_clamped() {
        let mut p = Pacer::new(T0, &[]);
        p.set_accel(0);
        assert_eq!(p.accel(), 1);
        p.set_accel(99);
        assert_eq!(p.accel(), MAX_ACCEL);
    }

    /// 10:30 to 12:00: 10:55 to 11:10 at ×2 is 450 s; the 75 other minutes at ×10, 450 s more.
    #[test]
    fn the_pace_follows_from_the_wall_time_wanted() {
        let from = SimTime::from_hms(10, 30, 0);
        let to = SimTime::from_hms(12, 0, 0);
        let mut p = Pacer::new(from, &[(FLASH, Window::FLASH)]);
        p.set_accel(10);
        assert!((p.wall_s(to) - 900.0).abs() < 1e-6);
        assert_eq!(p.accel_for(to, 900.0), 10);
        // In between (×8: 1,012.5 s, ×9: 950 s), the closest.
        assert_eq!(p.accel_for(to, 960.0), 9);
        // Slower than the day, faster than the slowdowns allow (×60: 525 s).
        assert_eq!(p.accel_for(to, 1e9), 1);
        assert_eq!(p.accel_for(to, 0.0), MAX_ACCEL);
        // At ×2 a slowdown changes nothing: 5,400 s in 2,700.
        p.set_accel(2);
        assert!((p.wall_s(to) - 2_700.0).abs() < 1e-6);
        assert!(p.wall_s(from).abs() < 1e-12);
        assert_eq!(p.accel(), 2, "only asked");
    }

    #[test]
    fn slows_to_x2_around_a_print() {
        let mut p = Pacer::new(T0, &[(FLASH, Window::FLASH)]);
        p.set_accel(60);
        let before = SimTime(FLASH.0 - SLOW_BEFORE);
        let after = SimTime(FLASH.0 + SLOW_AFTER);
        assert_eq!(p.effective_accel(SimTime(before.0 - 1)), 60);
        assert_eq!(p.effective_accel(before), SLOW_ACCEL);
        assert_eq!(p.effective_accel(FLASH), SLOW_ACCEL);
        assert_eq!(p.effective_accel(SimTime(after.0 - 1)), SLOW_ACCEL);
        assert_eq!(p.effective_accel(after), 60);
        p.set_accel(1);
        assert_eq!(p.effective_accel(FLASH), 1);
    }

    #[test]
    fn the_pacer_slows_for_importance_two_and_three() {
        // Importance 2 at 14:00: T−2 → T+3 min; importance 1 at 16:00: no slowdown.
        let two = SimTime(14 * SimTime::HOUR);
        let one = SimTime(16 * SimTime::HOUR);
        let prints = [
            (FLASH, Window::of(3)),
            (two, Window::of(2)),
            (one, Window::of(1)),
        ];
        let mut p = Pacer::new(T0, &prints);
        p.set_accel(60);
        let m = SimTime::MINUTE;
        for (t, accel) in [
            (FLASH.0 - SLOW_BEFORE, SLOW_ACCEL),
            (FLASH.0 + SLOW_AFTER - 1, SLOW_ACCEL),
            (two.0 - 2 * m - 1, 60),
            (two.0 - 2 * m, SLOW_ACCEL),
            (two.0 + 3 * m - 1, SLOW_ACCEL),
            (two.0 + 3 * m, 60),
            (one.0, 60),
        ] {
            assert_eq!(p.effective_accel(SimTime(t)), accel, "{}", SimTime(t));
        }
    }

    #[test]
    fn crossing_into_the_window_switches_speed_at_its_edge() {
        // Start 1 s before the window at ×60: 0.25 s of wall time would be 15 s at ×60.
        // The first 1 s costs 1/60 s of wall; the remaining 0.2333 s runs at ×2 = 466 ms.
        let start = SimTime(FLASH.0 - SLOW_BEFORE - SimTime::SECOND);
        let mut p = Pacer::new(start, &[(FLASH, Window::FLASH)]);
        p.set_accel(60);
        p.advance(0.25);
        assert_eq!(p.released().0 - start.0, 1000 + 466);
    }

    #[test]
    fn leaving_the_window_speeds_back_up() {
        // 100 ms before the window end at ×2 costs 0.05 s of wall; 0.2 s left at ×60 = 12 s.
        let start = SimTime(FLASH.0 + SLOW_AFTER - 100);
        let mut p = Pacer::new(start, &[(FLASH, Window::FLASH)]);
        p.set_accel(60);
        p.advance(0.25);
        assert_eq!(p.released().0 - start.0, 100 + 12_000);
    }

    // ---------- a question for the player ----------

    /// ×60 at T0, a question until 10 s later.
    fn asked() -> Pacer {
        let mut p = Pacer::new(T0, &[]);
        p.set_accel(60);
        p.set_question(T0, Some(T0.plus(10_000)));
        p
    }

    #[test]
    fn while_a_question_waits_it_runs_at_x1_whatever_the_choice() {
        let mut p = asked();
        assert_eq!(p.effective_accel(T0), QUESTION_ACCEL);
        for _ in 0..4 {
            p.advance(0.25);
        }
        assert_eq!(ms(&p), 1_000);
        // The choice stays the player's.
        assert_eq!(p.accel(), 60);
        // Also near a print, where it is ×2.
        let mut p = Pacer::new(FLASH, &[(FLASH, Window::FLASH)]);
        p.set_accel(60);
        p.set_question(FLASH, Some(FLASH.plus(10_000)));
        assert_eq!(p.effective_accel(FLASH), QUESTION_ACCEL);
    }

    #[test]
    fn answered_it_is_cleared_at_once() {
        let mut p = asked();
        p.advance(0.25);
        p.set_question(p.released(), None);
        assert_eq!(p.effective_accel(p.released()), 60);
        p.advance(0.1);
        assert_eq!(ms(&p), 250 + 6_000);
    }

    #[test]
    fn expired_it_is_cleared_by_itself() {
        let mut p = asked();
        assert_eq!(p.effective_accel(T0.plus(9_999)), 1);
        assert_eq!(p.effective_accel(T0.plus(10_000)), 60);
        for _ in 0..39 {
            p.advance(0.25);
        }
        assert_eq!(ms(&p), 9_750);
        // 250 ms to the deadline at ×1 take the whole call; the next one is at ×60.
        p.advance(0.25);
        assert_eq!(ms(&p), 10_000);
        p.advance(0.25);
        assert_eq!(ms(&p), 25_000);
        // The edge in the middle of a call.
        let mut p = Pacer::new(T0, &[]);
        p.set_accel(60);
        p.set_question(T0, Some(T0.plus(100)));
        p.advance(0.25);
        assert_eq!(ms(&p), 100 + 9_000);
    }

    #[test]
    fn time_released_before_the_question_was_known_is_taken_back() {
        // One call at ×60 releases 15 s; the sim meets the question 3 s in.
        let mut p = Pacer::new(T0, &[]);
        p.set_accel(60);
        p.advance(0.25);
        assert_eq!(ms(&p), 15_000);
        let now = T0.plus(3_000);
        p.set_question(now, Some(now.plus(10_000)));
        assert_eq!(p.released(), now);
        // Only when it arises: what is released at ×1 while it waits stays.
        p.advance(0.25);
        p.set_question(now, Some(now.plus(10_000)));
        assert_eq!(p.released(), now.plus(250));
        // A later deadline, for a second question, changes no more than that.
        p.set_question(now, Some(now.plus(12_000)));
        assert_eq!(p.released(), now.plus(250));
        assert_eq!(p.effective_accel(now.plus(11_000)), 1);
        // Nor does an answer.
        p.set_question(now, None);
        assert_eq!(p.released(), now.plus(250));
        // Never forward.
        p.set_question(now.plus(60_000), Some(now.plus(70_000)));
        assert_eq!(p.released(), now.plus(250));
    }

    #[test]
    fn a_question_leaves_the_pause_alone() {
        let mut p = asked();
        p.set_paused(true);
        p.advance(0.25);
        assert_eq!(ms(&p), 0);
        p.set_question(T0, None);
        assert!(p.paused());
    }

    #[test]
    fn slows_to_x2_from_ten_seconds_before_an_auction_to_its_end() {
        let (open, close) = (SimTime::from_hms(9, 30, 0), SimTime::from_hms(9, 33, 0));
        let mut p = Pacer::new(T0, &[(FLASH, Window::FLASH)]).with_auctions(&[(open, close)]);
        p.set_accel(60);
        let before = SimTime(open.0 - 10_000);
        assert_eq!(p.effective_accel(SimTime(before.0 - 1)), 60);
        assert_eq!(p.effective_accel(before), SLOW_ACCEL);
        assert_eq!(p.effective_accel(SimTime(close.0 - 1)), SLOW_ACCEL);
        assert_eq!(p.effective_accel(close), 60);
        assert!(p.slowed(FLASH), "prints still slow");
    }

    #[test]
    fn an_auction_is_not_jumped_over_at_x60() {
        // 1 s before the slowdown: 1 s at ×60, then 0.2333 s at ×2.
        let open = SimTime(T0.0 + 11_000);
        let mut p = Pacer::new(T0, &[]).with_auctions(&[(open, open.plus(1_000))]);
        p.set_accel(60);
        p.advance(0.25);
        assert_eq!(ms(&p), 1000 + 466);
    }
}
