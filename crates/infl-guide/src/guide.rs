//! Plays one lesson at a time over the event stream.

use std::collections::BTreeSet;

use infl_core::{EventRecord, SimTime};

use crate::step::{Action, Baseline, Blocked, Step, Waits};
use crate::view::{Day, DeskView, Fact, Observer};

/// A short sequence of steps on one mechanism.
#[derive(Debug, PartialEq, Eq)]
pub struct Lesson {
    pub id: &'static str,
    /// About the check / repeat / spin protocol, to do when brokers are on.
    pub brokers: bool,
    /// Watches the macro prints of `macro.toml`: played on this training day, `macro` ticked.
    pub macro_day: Option<&'static str>,
    pub steps: &'static [Step],
}

impl Lesson {
    /// Played on the desk only: a step waits for what the terminal does not have (the debrief
    /// screen, a panel), as the desk's own chapters do.
    pub fn desk_only(&self) -> bool {
        self.steps
            .iter()
            .any(|s| matches!(s.waits_for, Waits::Did(_)))
    }

    /// A lesson on the macro prints is played on its day, with them on.
    pub fn on_its_day(&self, day: &Day) -> bool {
        self.macro_day
            .is_none_or(|id| day.macro_prints && day.scenario == id)
    }

    /// It has what to watch on `day` from `t`: on its day, and for a lesson on the macro prints
    /// a print still to come before the end of the session.
    pub fn playable(&self, day: &Day, t: SimTime) -> bool {
        let to_come = day.next_print(t).is_some_and(|p| p <= day.end);
        self.on_its_day(day) && (self.macro_day.is_none() || to_come)
    }
}

/// Something to show the player.
#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    Begin(&'static Lesson),
    Step(&'static Step),
    /// `already`: it held when the step began.
    Done {
        step: &'static Step,
        already: bool,
    },
    /// `why`: none if the player skipped it.
    Skipped {
        step: &'static Step,
        why: Option<Blocked>,
    },
    Hint(&'static Step),
    /// A print came out during a lesson that is not about it.
    Print,
    /// `complete`: no step was skipped.
    End {
        lesson: &'static Lesson,
        complete: bool,
    },
    /// Left before its end.
    Left(&'static Lesson),
}

/// The lesson being played.
#[derive(Clone, Debug)]
struct Running {
    lesson: &'static Lesson,
    index: usize,
    since: SimTime,
    from: Baseline,
    hinted: bool,
    skipped: bool,
    /// Not looked at yet since the step began.
    fresh: bool,
}

impl Running {
    fn step(&self) -> &'static Step {
        &self.lesson.steps[self.index]
    }
}

/// Follows the desk and the lesson being played, if any.
#[derive(Clone, Debug)]
pub struct Guide {
    day: Day,
    observer: Observer,
    /// RFQs the player quoted that have not ended.
    quoted: BTreeSet<u64>,
    last_print: Option<SimTime>,
    running: Option<Running>,
    done: BTreeSet<&'static str>,
    notices: Vec<Notice>,
}

impl Guide {
    pub fn new(day: Day) -> Self {
        Self {
            day,
            observer: Observer::default(),
            quoted: BTreeSet::new(),
            last_print: None,
            running: None,
            done: BTreeSet::new(),
            notices: Vec::new(),
        }
    }

    pub fn day(&self) -> &Day {
        &self.day
    }

    pub fn lesson(&self) -> Option<&'static Lesson> {
        self.running.as_ref().map(|r| r.lesson)
    }

    /// The step waited for.
    pub fn step(&self) -> Option<&'static Step> {
        self.running.as_ref().map(Running::step)
    }

    /// Played to its end without skipping anything.
    pub fn is_done(&self, lesson: &str) -> bool {
        self.done.contains(lesson)
    }

    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }

    /// Begins `lesson`, leaving the one played.
    pub fn begin(&mut self, lesson: &'static Lesson, v: &DeskView) {
        self.leave();
        self.running = Some(Running {
            lesson,
            index: 0,
            since: v.t,
            from: Baseline::at(v),
            hinted: false,
            skipped: false,
            fresh: true,
        });
        self.notices.push(Notice::Begin(lesson));
        self.announce();
        self.settle(v);
    }

    /// Leaves the lesson played, if any.
    pub fn leave(&mut self) {
        if let Some(r) = self.running.take() {
            self.notices.push(Notice::Left(r.lesson));
        }
    }

    pub fn skip_step(&mut self, v: &DeskView) {
        if self.running.is_some() {
            self.skip(None, v);
            self.settle(v);
        }
    }

    pub fn act(&mut self, action: Action, v: &DeskView) {
        if self.step().is_some_and(|s| s.waits_for.by_action(action)) {
            self.complete(false, v);
            self.settle(v);
        }
    }

    /// Takes in the events since the last call and the desk after them. To be called after
    /// every step of the sim and every command, so that what it says depends on sim time
    /// only.
    pub fn update(&mut self, events: &[EventRecord], v: &DeskView) {
        for r in events {
            let Some(fact) = self.observer.see(&r.event) else {
                continue;
            };
            match fact {
                Fact::Quoted { rfq_id, .. } => {
                    self.quoted.insert(rfq_id);
                }
                Fact::Settled { rfq_id, .. } => {
                    self.quoted.remove(&rfq_id);
                }
                _ => {}
            }
            self.fact(&fact, r.t, v);
        }
        // At the close what needs the market is skipped; what is read or done on the desk stays.
        self.settle(v);
        if let Some(r) = &mut self.running
            && !r.hinted
            && v.t.0 - r.since.0 >= r.step().hint_after
        {
            r.hinted = true;
            self.notices.push(Notice::Hint(r.step()));
        }
    }

    fn fact(&mut self, fact: &Fact, t: SimTime, v: &DeskView) {
        let print = matches!(fact, Fact::Print { .. });
        let first_print = print && self.last_print.replace(t) != Some(t);
        if first_print {
            while self.step().is_some_and(|s| s.before_print) {
                self.skip(Some(Blocked::TooLate), v);
            }
        }
        match self.step() {
            Some(s) if s.waits_for.by_fact(fact, v) => self.complete(false, v),
            Some(_) if first_print => self.notices.push(Notice::Print),
            _ => {}
        }
    }

    /// Passes the steps that hold already or cannot be done any more.
    fn settle(&mut self, v: &DeskView) {
        while let Some(r) = &mut self.running {
            let step = r.step();
            let fresh = std::mem::take(&mut r.fresh);
            let late = step.before_print && self.day.next_print(v.t).is_none();
            let blocked = if late {
                Some(Blocked::TooLate)
            } else {
                step.waits_for.blocked(v, &r.from, &self.day, &self.quoted)
            };
            if blocked.is_some() {
                self.skip(blocked, v);
            } else if step.waits_for.by_state(v, &r.from) {
                self.complete(fresh, v);
            } else {
                return;
            }
        }
    }

    fn complete(&mut self, already: bool, v: &DeskView) {
        if let Some(step) = self.step() {
            self.notices.push(Notice::Done { step, already });
            self.advance(v);
        }
    }

    fn skip(&mut self, why: Option<Blocked>, v: &DeskView) {
        if let Some(r) = &mut self.running {
            r.skipped = true;
            let step = r.step();
            self.notices.push(Notice::Skipped { step, why });
            self.advance(v);
        }
    }

    fn advance(&mut self, v: &DeskView) {
        let Some(r) = &mut self.running else { return };
        if r.index + 1 < r.lesson.steps.len() {
            r.index += 1;
            r.since = v.t;
            r.from = Baseline::at(v);
            r.hinted = false;
            r.fresh = true;
            self.announce();
            return;
        }
        let (lesson, complete) = (r.lesson, !r.skipped);
        if complete {
            self.done.insert(lesson.id);
        }
        self.running = None;
        self.notices.push(Notice::End { lesson, complete });
    }

    fn announce(&mut self) {
        if let Some(step) = self.step() {
            self.notices.push(Notice::Step(step));
        }
    }
}

#[cfg(test)]
mod tests {
    use infl_core::{Bp8, Event, EventRecord, MacroPrint, Party, PrintKind, Side, SimTime};

    use super::*;
    use crate::step::{Blocked, Look, Waits};
    use crate::testkit::{Desk, at, day, rec, y};

    const fn step(id: &'static str, waits_for: Waits) -> Step {
        Step {
            id,
            text_key: id,
            waits_for,
            hint_after: 60_000,
            before_print: false,
            spots: &[],
            maths: None,
        }
    }

    static READ_TAKE: Lesson = Lesson {
        id: "read_take",
        brokers: false,
        macro_day: None,
        steps: &[
            step("read", Waits::Read),
            step("look", Waits::Look(Look::Screen)),
            step("take", Waits::Take(Side::Buy)),
            step("take2", Waits::Take(Side::Buy)),
        ],
    };
    static FLASH: Lesson = Lesson {
        id: "flash",
        brokers: false,
        macro_day: None,
        steps: &[
            Step {
                before_print: true,
                ..step("cut", Waits::FlatFront)
            },
            step("print", Waits::Print),
            step("end", Waits::Read),
        ],
    };
    static RISKY: Lesson = Lesson {
        id: "risky",
        brokers: false,
        macro_day: None,
        steps: &[
            step("at_risk", Waits::AtRisk),
            step("two_way", Waits::TwoWay),
            step("end", Waits::Read),
        ],
    };
    static QUOTE: Lesson = Lesson {
        id: "quote",
        brokers: false,
        macro_day: None,
        steps: &[
            step("quote", Waits::Quoted),
            step("settled", Waits::Settled),
        ],
    };

    fn took(side: Side, t: SimTime) -> EventRecord {
        rec(
            t,
            Event::IdbTrade {
                trade_id: 1,
                instr: y(10),
                aggressor: Party::Player,
                aggressor_side: side,
                passive: Party::Dealer(1),
                passive_order: 1,
                px: Bp8(1680),
                size_mm: 10,
            },
        )
    }

    fn print(t: SimTime) -> EventRecord {
        rec(
            t,
            Event::MacroRelease(MacroPrint {
                id: "flash".into(),
                kind: PrintKind::HicpFlashHeadline,
                actual: 1.9,
                consensus: 1.7,
                prior: 1.7,
            }),
        )
    }

    fn begin(lesson: &'static Lesson, d: &Desk) -> Guide {
        let mut g = Guide::new(day());
        g.begin(lesson, &d.view());
        g
    }

    /// The notices of one step, without the one that starts it.
    fn about(notices: &[Notice], id: &str) -> Vec<Notice> {
        notices
            .iter()
            .filter(|n| match n {
                Notice::Done { step, .. } | Notice::Skipped { step, .. } => step.id == id,
                _ => false,
            })
            .cloned()
            .collect()
    }

    fn skipped(notices: &[Notice], id: &str) -> Option<Blocked> {
        about(notices, id).iter().find_map(|n| match n {
            Notice::Skipped { why, .. } => *why,
            _ => None,
        })
    }

    #[test]
    fn steps_follow_each_other_to_the_end() {
        let d = Desk::new();
        let mut g = begin(&READ_TAKE, &d);
        let v = d.view();
        assert_eq!(g.step().unwrap().id, "read");
        g.act(Action::Next, &v);
        assert_eq!(g.step().unwrap().id, "look");
        g.act(Action::Next, &v);
        assert_eq!(g.step().unwrap().id, "look", "looking is not reading");
        g.act(Action::Look(Look::Screen), &v);
        g.update(&[took(Side::Sell, d.t)], &v);
        assert_eq!(g.step().unwrap().id, "take");
        g.update(&[took(Side::Buy, d.t)], &v);
        assert_eq!(g.step().unwrap().id, "take2", "one event, one step");
        g.update(&[took(Side::Buy, d.t)], &v);
        assert_eq!(g.step(), None);
        assert!(g.is_done("read_take"));
        let end = g.take_notices().pop().unwrap();
        assert_eq!(
            end,
            Notice::End {
                lesson: &READ_TAKE,
                complete: true
            }
        );
    }

    #[test]
    fn what_happened_before_a_step_does_not_count() {
        let d = Desk::new();
        let mut g = Guide::new(day());
        g.update(&[took(Side::Buy, d.t)], &d.view());
        g.begin(&READ_TAKE, &d.view());
        g.act(Action::Next, &d.view());
        g.act(Action::Look(Look::Screen), &d.view());
        g.update(&[], &d.view());
        assert_eq!(g.step().unwrap().id, "take");
    }

    #[test]
    fn a_state_that_holds_already_is_said_so() {
        let mut d = Desk::new();
        d.take(y(10), Side::Buy, 10);
        let mut g = begin(&RISKY, &d);
        assert_eq!(g.step().unwrap().id, "two_way");
        let n = g.take_notices();
        assert!(matches!(
            about(&n, "at_risk")[..],
            [Notice::Done { already: true, .. }]
        ));
    }

    #[test]
    fn a_state_reached_by_a_command_at_once_is_not_already() {
        let mut d = Desk::new();
        let mut g = begin(&RISKY, &d);
        d.take(y(10), Side::Buy, 10); // same sim time
        g.update(&[took(Side::Buy, d.t)], &d.view());
        let n = g.take_notices();
        assert!(matches!(
            about(&n, "at_risk")[..],
            [Notice::Done { already: false, .. }]
        ));
    }

    #[test]
    fn a_print_ends_what_was_for_before_it_and_still_counts() {
        let mut d = Desk::new();
        d.take(y(5), Side::Buy, 100);
        d.t = at(10, 59);
        let mut g = begin(&FLASH, &d);
        assert_eq!(g.step().unwrap().id, "cut");
        d.t = at(11, 0);
        g.update(&[print(d.t), print(d.t)], &d.view());
        assert_eq!(g.step().unwrap().id, "end");
        let n = g.take_notices();
        assert_eq!(skipped(&n, "cut"), Some(Blocked::TooLate));
        assert!(matches!(
            about(&n, "print")[..],
            [Notice::Done { already: false, .. }]
        ));
        g.act(Action::Next, &d.view());
        assert!(!g.is_done("flash"), "a step was missed");
    }

    #[test]
    fn begun_after_its_time_a_lesson_is_only_read() {
        let mut d = Desk::new();
        d.take(y(5), Side::Buy, 100);
        d.t = at(12, 0);
        let mut g = begin(&FLASH, &d);
        assert_eq!(g.step().unwrap().id, "end");
        let n = g.take_notices();
        assert_eq!(skipped(&n, "cut"), Some(Blocked::TooLate));
        assert_eq!(skipped(&n, "print"), Some(Blocked::TooLate));
    }

    #[test]
    fn a_step_for_before_the_print_is_too_late_even_if_it_holds() {
        let mut d = Desk::new();
        d.t = at(12, 0);
        let mut g = begin(&FLASH, &d);
        let n = g.take_notices();
        assert_eq!(skipped(&n, "cut"), Some(Blocked::TooLate));
    }

    #[test]
    fn a_print_in_another_lesson_is_told() {
        let mut d = Desk::new();
        d.t = at(11, 0).plus(-1_000);
        let mut g = begin(&READ_TAKE, &d);
        g.take_notices();
        d.t = at(11, 0);
        g.update(&[print(d.t), print(d.t)], &d.view());
        assert_eq!(g.take_notices(), [Notice::Print]);
        assert_eq!(g.step().unwrap().id, "read", "the lesson goes on");
    }

    #[test]
    fn stopped_out_in_the_middle_skips_what_adds_risk() {
        let mut d = Desk::new();
        let mut g = begin(&RISKY, &d);
        assert_eq!(g.step().unwrap().id, "at_risk");
        d.stop_out();
        g.update(&[], &d.view());
        assert_eq!(g.step().unwrap().id, "end");
        let n = g.take_notices();
        assert_eq!(skipped(&n, "at_risk"), Some(Blocked::StoppedOut));
        assert_eq!(skipped(&n, "two_way"), Some(Blocked::StoppedOut));
        g.act(Action::Next, &d.view());
        assert!(!g.is_done("risky"));
        assert!(g.take_notices().contains(&Notice::End {
            lesson: &RISKY,
            complete: false
        }));
    }

    #[test]
    fn a_quote_is_followed_to_its_end() {
        let d = Desk::new();
        let mut g = begin(&QUOTE, &d);
        let quote = Event::RfqQuote {
            rfq_id: 4,
            by: Party::Player,
            px: Bp8(1680),
        };
        let ask = Event::RfqIn {
            rfq_id: 4,
            client: Party::Client(1),
            instr: y(10),
            client_side: Side::Buy,
            size_mm: 25,
            deadline: at(9, 1),
            panel: vec![Party::Player],
        };
        g.update(&[rec(d.t, ask), rec(d.t, quote)], &d.view());
        assert_eq!(g.step().unwrap().id, "settled");
        g.update(&[rec(d.t, Event::RfqNoTrade { rfq_id: 4 })], &d.view());
        assert!(g.is_done("quote"));
    }

    #[test]
    fn no_quote_nothing_to_wait_for() {
        let d = Desk::new();
        let mut g = begin(&QUOTE, &d);
        g.skip_step(&d.view());
        assert_eq!(g.step(), None);
        let n = g.take_notices();
        assert_eq!(skipped(&n, "settled"), Some(Blocked::NothingToDo));
        assert!(!g.is_done("quote"));
    }

    #[test]
    fn a_hint_comes_once() {
        let mut d = Desk::new();
        let mut g = begin(&RISKY, &d);
        let hints = |g: &mut Guide| {
            let n = g.take_notices();
            n.iter().filter(|n| matches!(n, Notice::Hint(_))).count()
        };
        d.t = d.t.plus(59_000);
        g.update(&[], &d.view());
        assert_eq!(hints(&mut g), 0);
        d.t = d.t.plus(1_000);
        g.update(&[], &d.view());
        assert_eq!(hints(&mut g), 1);
        d.t = d.t.plus(600_000);
        g.update(&[], &d.view());
        assert_eq!(hints(&mut g), 0);
    }

    #[test]
    fn a_lesson_left_leaves_nothing_pending() {
        let mut d = Desk::new();
        let mut g = begin(&RISKY, &d);
        g.leave();
        assert_eq!(g.step(), None);
        assert_eq!(g.take_notices().last(), Some(&Notice::Left(&RISKY)));
        d.t = d.t.plus(3_600_000);
        d.take(y(10), Side::Buy, 10);
        g.update(&[took(Side::Buy, d.t), print(d.t)], &d.view());
        g.act(Action::Next, &d.view());
        g.skip_step(&d.view());
        g.leave();
        assert_eq!(g.take_notices(), []);
        assert!(!g.is_done("risky"));
    }

    #[test]
    fn another_lesson_replaces_the_one_played() {
        let d = Desk::new();
        let mut g = begin(&RISKY, &d);
        g.take_notices();
        g.begin(&READ_TAKE, &d.view());
        let n = g.take_notices();
        assert_eq!(n[0], Notice::Left(&RISKY));
        assert_eq!(g.lesson().unwrap().id, "read_take");
    }

    #[test]
    fn a_lesson_played_again_stays_done() {
        let d = Desk::new();
        let mut g = begin(&QUOTE, &d);
        g.done.insert("quote");
        g.leave();
        assert!(g.is_done("quote"));
    }

    #[test]
    fn the_close_skips_what_needs_the_market_and_keeps_the_reading() {
        let mut d = Desk::new();
        let mut g = begin(&RISKY, &d);
        d.over = true;
        d.t = at(18, 30);
        g.update(&[rec(d.t, Event::SessionEnd)], &d.view());
        let n = g.take_notices();
        assert_eq!(skipped(&n, "at_risk"), Some(Blocked::DayOver));
        assert_eq!(skipped(&n, "two_way"), Some(Blocked::DayOver));
        assert_eq!(g.step().map(|s| s.id), Some("end"));
        g.act(Action::Next, &d.view());
        assert_eq!(g.step(), None);
        assert!(!g.is_done("risky"), "two steps were skipped");
    }
}
