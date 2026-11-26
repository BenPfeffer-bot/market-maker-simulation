//! A press answers the question it was meant for, not the one that takes its place.

mod common;

use common::ui::{Desk, desk_of, press};
use common::{open, play};
use egui::{Event as Input, Key, Modifiers, PointerButton};
use egui_kittest::kittest::Queryable;
use infl_app::activity::Kind;
use infl_app::app::DeskApp;
use infl_app::brokers::{self, questions};
use infl_app::session::{JournalTo, Session};
use infl_core::{Bp8, Instrument, Side, SimTime, Tenor};

const SIZE: [f32; 2] = [1600.0, 950.0];
/// Frames of a millisecond, a little more than the time it takes.
const ARMED: usize = 450;

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

fn quote_inside(s: &mut Session) {
    for years in [2, 3, 4, 5, 7, 10, 12, 15, 20, 30] {
        let side = if years % 2 == 0 {
            Side::Buy
        } else {
            Side::Sell
        };
        let book = s.sim().order_book(s.sim().pillar_of(zc(years)).unwrap());
        let Some((best, _)) = book.best(side) else {
            continue;
        };
        let word = brokers::word(side);
        let px = Bp8(best.0 + side.sign());
        let _ = s.submit(&format!("{word} {years}y {px} 5"));
    }
}

/// Two questions at once, the first due well before the second.
fn two() -> Session {
    for seed in [11, 12, 13, 14, 42, 7] {
        let mut s = open(seed, JournalTo::Off);
        let mut t = SimTime::from_hms(8, 0, 0);
        while t < SimTime::from_hms(17, 30, 0) {
            play(&mut s, t, false);
            s.submit("x1").unwrap();
            let _ = s.submit("cxl all");
            quote_inside(&mut s);
            let end = t.plus(9 * SimTime::MINUTE);
            s.submit("x10").unwrap();
            let mut n = 0;
            while s.sim().time() < end && !s.is_over() {
                n += 1;
                if n % 30 == 0 {
                    show_inside(&mut s, if n % 60 == 0 { Side::Buy } else { Side::Sell });
                }
                s.tick(0.1);
                let q = questions(&s);
                if q.len() >= 2
                    && q[0].deadline.0 - s.sim().time().0 < 6_000
                    && q[1].deadline > q[0].deadline
                {
                    s.submit("x1").unwrap();
                    return s;
                }
            }
            t = t.plus(10 * SimTime::MINUTE);
        }
    }
    panic!("never two questions at once");
}

fn show_inside(s: &mut Session, side: Side) {
    for y in [2, 5, 7, 10, 15] {
        let pillar = s.sim().pillar_of(zc(y)).unwrap();
        if let Some((best, _)) = s.sim().order_book(pillar).best(side) {
            let px = Bp8(best.0 + side.sign());
            let _ = s.submit(&format!("show {y}y {px} {} 25", brokers::word(side)));
        }
    }
}

fn desk(s: Session) -> Desk {
    let mut a = DeskApp::new(s, None);
    a.tips.show = infl_app::tutor::Show::Off;
    let mut h = desk_of(a, SIZE);
    h.run_steps(3);
    // Paused: the market does not move meanwhile.
    h.state_mut().session.submit("pause").unwrap();
    h.run_steps(ARMED);
    h.state_mut().session.submit("go").unwrap();
    h.run_steps(1);
    h
}

fn answers(h: &Desk) -> Vec<String> {
    let words = ["repeat ", "deal ", "spin ", "private "];
    let lines = h.state().session.view().activity.lines();
    lines
        .filter(|l| l.kind == Kind::Command && l.mine)
        .filter(|l| words.iter().any(|w| l.text.starts_with(w)))
        .map(|l| l.text.clone())
        .collect()
}

/// Lets the first question end by itself. Returns whether another took its place.
fn first_ends(h: &mut Desk) -> bool {
    let first = |h: &Desk| questions(&h.state().session).first().map(|q| q.key());
    let was = first(h);
    while first(h) == was {
        h.state_mut().session.tick(0.25);
    }
    first(h).is_some()
}

#[test]
fn a_second_press_does_not_answer_the_question_behind() {
    let mut h = desk(two());
    let before = answers(&h).len();
    press(&mut h, Key::F2);
    press(&mut h, Key::F2);
    let got = answers(&h)[before..].to_vec();
    assert_eq!(got.len(), 1, "{got:?}");
}

#[test]
fn nor_a_key_meant_for_one_that_has_just_ended() {
    let mut h = desk(two());
    assert!(first_ends(&mut h));
    let before = answers(&h).len();
    press(&mut h, Key::F2);
    let got = answers(&h)[before..].to_vec();
    assert!(got.is_empty(), "{got:?}");
}

#[test]
fn nor_a_click() {
    let mut h = desk(two());
    let word = questions(&h.state().session)[0].answers()[0].0.clone();
    let at = h.get_by_label(&format!("{word} F2")).rect().center();
    assert!(first_ends(&mut h));
    h.step();
    let before = answers(&h).len();
    for pressed in [true, false] {
        h.event(Input::PointerMoved(at));
        h.event(Input::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.run_steps(2);
    let got = answers(&h)[before..].to_vec();
    assert!(got.is_empty(), "{got:?}");
}

#[test]
fn once_read_it_is_answered() {
    let mut h = desk(two());
    press(&mut h, Key::F3);
    h.state_mut().session.submit("pause").unwrap();
    h.run_steps(ARMED);
    h.state_mut().session.submit("go").unwrap();
    h.run_steps(1);
    let before = answers(&h).len();
    press(&mut h, Key::F3);
    assert_eq!(answers(&h).len(), before + 1);
}
