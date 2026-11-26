//! One press, one answer: a key or a click is not taken by what has just come under it, be it a
//! broker's question, an invitation or an enquiry (review 2, p2 and p3).

mod common;

use common::ui::{Desk, desk_of, shows};
use common::{open, play};
use egui::Key;
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::brokers::{Ask, Question, questions};
use infl_app::session::{JournalTo, Session};
use infl_core::{Instrument, Side, SimTime, Tenor};
use infl_sim::PlatformStatus;

const SIZE: [f32; 2] = [1600.0, 950.0];
/// Frames of a millisecond: more than the time a new target needs before it is answered.
const ARMED: usize = 500;

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

/// The status of platform `id` for the player.
fn status(h: &Desk, id: u64) -> PlatformStatus {
    let all = h.state().session.sim().platforms();
    all.iter().find(|p| p.id == id).unwrap().status
}

/// The invitation to the second platform is up, and nothing else.
fn invited() -> (Session, u64) {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(8, 25, 30), false);
    s.submit("x1").unwrap();
    let all = s.sim().platforms();
    let p = all.iter().find(|p| p.asks_player()).expect("an invitation");
    (s, p.id)
}

/// Shows a price that crosses until it is the player's turn in a work-up.
fn turn(s: &mut Session) -> Question {
    for years in [10, 5, 7, 2, 3, 4, 12] {
        let i = s.sim().pillar_of(zc(years)).unwrap();
        let Some((px, mm)) = s.sim().order_book(i).best(Side::Sell) else {
            continue;
        };
        if mm < 25 {
            continue;
        }
        let _ = s.submit(&format!("show {years}y {px} bid 25 @2"));
        if let Some(q) = questions(s).into_iter().find(|q| q.ask == Ask::Workup) {
            return q;
        }
    }
    panic!("no work-up");
}

fn desk(s: Session) -> Desk {
    let mut a = DeskApp::new(s, None);
    a.tips.show = infl_app::tutor::Show::Off;
    let mut h = desk_of(a, SIZE);
    h.run_steps(2);
    h
}

#[test]
fn a_key_meant_for_a_question_that_ends_does_not_answer_the_invitation_behind() {
    let (mut s, id) = invited();
    let q = turn(&mut s);
    let mut h = desk(s);
    // Both in sight long enough.
    h.run_steps(ARMED);
    assert_eq!(questions(&h.state().session)[0].key(), q.key());
    // The question ends under the key, answered elsewhere.
    h.state_mut()
        .session
        .submit(&format!("no #{}", q.id))
        .unwrap();
    assert!(questions(&h.state().session).is_empty());
    h.key_press(Key::F2);
    h.run_steps(2);
    assert_eq!(
        status(&h, id),
        PlatformStatus::None,
        "crossed to the invitation"
    );
    // Once the invitation has been the target long enough, the key answers it.
    h.run_steps(ARMED);
    h.key_press(Key::F2);
    h.run_steps(2);
    assert_eq!(status(&h, id), PlatformStatus::Joined);
}

#[test]
fn nor_does_a_key_meant_for_the_invitation_answer_a_question_that_comes_over_it() {
    let (s, id) = invited();
    let mut h = desk(s);
    h.run_steps(ARMED);
    let q = turn(&mut h.state_mut().session);
    h.key_press(Key::F3);
    h.run_steps(2);
    assert_eq!(status(&h, id), PlatformStatus::None, "not declined");
    assert!(
        questions(&h.state().session)
            .iter()
            .any(|o| o.key() == q.key()),
        "not answered"
    );
}

#[test]
fn a_click_on_an_invitation_is_not_taken_the_moment_it_appears() {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(8, 24, 59), false);
    s.submit("x1").unwrap();
    let mut h = desk(s);
    let label = |h: &Desk| {
        let all = h.state().session.sim().platforms();
        all.iter()
            .find(|p| p.asks_player())
            .map(|p| format!("accept #{}", p.id))
    };
    for _ in 0..4_000 {
        if label(&h).is_some_and(|l| shows(&h, &l)) {
            break;
        }
        h.step();
    }
    let accept = label(&h).expect("an invitation");
    let id: u64 = accept.trim_start_matches("accept #").parse().unwrap();
    h.get_by_label(&accept).click();
    h.run_steps(2);
    assert_eq!(status(&h, id), PlatformStatus::None, "taken at once");
    h.run_steps(ARMED);
    h.get_by_label(&accept).click();
    h.run_steps(2);
    assert_eq!(status(&h, id), PlatformStatus::Joined);
}
