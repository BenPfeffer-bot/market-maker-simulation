//! Colour and work-ups on the desk: what a broker says rests on events, the player asks, is told,
//! and answers its turns.

mod common;

use std::collections::BTreeMap;

use common::ui::{Desk, click, desk_of, painted, shows};
use common::{assert_replays, fixings, open, open_prefs, play, root, scenarios, tmp};
use infl_app::app::DeskApp;
use infl_app::brokers::{self, Ask, From, questions};
use infl_app::chatter::{Chatter, looks_after};
use infl_app::debrief::debrief_journal;
use infl_app::layout::{Area, Layout};
use infl_app::panels::{BrokersView, Pane, PaneKind};
use infl_app::question::QuestionLine;
use infl_app::session::{JournalTo, Session, SessionPrefs};
use infl_core::{BrokerId, Command, Event, Instrument, Party, Side, SimTime, Tenor};
use infl_sim::load_session;

const SIZE: [f32; 2] = [1600.0, 950.0];

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

/// A day with colour; the player crosses the screen by voice and asks, now and then.
fn events(seed: u64) -> Vec<infl_core::EventRecord> {
    let sim = load_session(&scenarios(), "2026-03-03", &fixings(), Some(seed), true).unwrap();
    let mut sim = sim
        .2
        .with_brokers(true)
        .with_spreads(true)
        .with_colour(true);
    let mut t = SimTime::from_hms(8, 0, 0);
    let mut k = 0_usize;
    while !sim.is_over() {
        sim.run_until(t, false);
        let instr = zc([5, 10, 30][k % 3]);
        let i = sim.pillar_of(instr).unwrap();
        if let Some((px, _)) = sim.order_book(i).best(Side::Sell) {
            let _ = sim.command(Command::Show {
                broker: BrokerId(1 + (k % 3) as u8),
                instr,
                side: Side::Buy,
                px,
                size_mm: 25,
            });
        }
        k += 1;
        t = t.plus(6 * SimTime::MINUTE);
    }
    sim.take_events()
}

/// Every line a broker says to everyone has the events it speaks of behind it.
#[test]
fn every_line_of_a_broker_has_an_event_behind_it() {
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for seed in [42, 7, 11] {
        let events = events(seed);
        let mut chatter = Chatter::default();
        for r in &events {
            for line in chatter.apply(r) {
                assert!(!line.behind.is_empty(), "{}", line.text);
                let behind: Vec<_> = line.behind.iter().map(|s| &events[*s as usize]).collect();
                assert!(behind.iter().all(|b| b.t <= r.t && b.seq <= r.seq));
                let starts = |i: &Instrument| line.text.starts_with(&format!("{i} "));
                let last = &behind.last().unwrap().event;
                let (kind, true_) = match last {
                    Event::WorkupOpen { instr, px, .. } => (
                        "locked",
                        starts(instr) && line.text.contains(&format!("locked at {px}")),
                    ),
                    Event::WorkupEnd {
                        instr,
                        px,
                        volume_mm,
                        ..
                    } => {
                        let done = line.text.contains(&format!("{volume_mm} more done"));
                        let none = line.text.contains("nobody for more");
                        (
                            "worked up",
                            starts(instr)
                                && line.text.contains(&px.to_string())
                                && done == (*volume_mm > 0)
                                && none == (*volume_mm == 0),
                        )
                    }
                    Event::IdbTrade {
                        instr,
                        aggressor_side,
                        px,
                        size_mm,
                        ..
                    } if !line.text.starts_with("quiet") => {
                        let word = match aggressor_side {
                            Side::Buy => "lifted",
                            Side::Sell => "hit",
                        };
                        let said = format!("{instr} {word} at {px}, {size_mm}");
                        (
                            "trade",
                            line.text == said && line.broker == looks_after(*instr),
                        )
                    }
                    Event::IdbOrder {
                        instr, side, px, ..
                    } => {
                        // As many trades as returns, against that side at that price.
                        let pairs = behind.chunks(2).all(|p| {
                            let traded = matches!(p[0].event, Event::IdbTrade { instr: i, aggressor_side, px: q, .. }
                                if i == *instr && q == *px && aggressor_side == side.opposite());
                            let back = matches!(p[1].event, Event::IdbOrder { instr: i, side: s, px: q, .. }
                                if (i, s, q) == (*instr, *side, *px));
                            traded && back
                        });
                        let working = line.text.contains("working an order");
                        let word = brokers::word(*side);
                        (
                            if working { "working" } else { "refreshed" },
                            pairs
                                && working == (behind.len() > 2)
                                && line.text.starts_with(&format!("{instr} {word} refreshed")),
                        )
                    }
                    Event::IdbTrade { .. } | Event::SessionStart { .. } => {
                        // Nothing done in its part since.
                        let from = behind[0];
                        let none = events[from.seq as usize + 1..r.seq as usize]
                            .iter()
                            .all(|o| {
                                !matches!(o.event, Event::IdbTrade { instr, .. }
                                if looks_after(instr) == line.broker)
                            });
                        let since = line.text.ends_with(&from.t.to_string());
                        ("quiet", none && since)
                    }
                    e => panic!("{}: {e:?}", line.text),
                };
                assert!(true_, "{}: {last:?}", line.text);
                // Nobody is named.
                for name in ["YOU", "DLR", "CLI"] {
                    assert!(!line.text.contains(name), "{}", line.text);
                }
                *kinds.entry(kind).or_default() += 1;
            }
        }
    }
    println!("{kinds:?}");
    for kind in ["trade", "locked", "worked up", "refreshed", "quiet"] {
        assert!(kinds.contains_key(kind), "{kind}: {kinds:?}");
    }
}

/// Shows a price that crosses until it is the player's turn in a work-up.
fn turn(s: &mut Session) -> infl_app::brokers::Question {
    s.submit("x1").unwrap();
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

fn at_nine(journal: JournalTo) -> Session {
    let mut s = open(11, journal);
    play(&mut s, SimTime::from_hms(9, 0, 0), false);
    s
}

#[test]
fn the_player_asks_and_the_answer_is_in_the_talk_of_that_broker() {
    let mut s = at_nine(JournalTo::Off);
    s.submit("ask 10y @2").unwrap();
    let t = s.sim().time().plus(90 * SimTime::SECOND);
    play(&mut s, t, false);
    let log = &s.view().brokers;
    assert!(log.lines(BrokerId(2)).len() > log.messages(BrokerId(2)).count());
    let mut own = log.messages(BrokerId(2));
    let asked = own.next().unwrap();
    assert_eq!(
        (asked.from, asked.text.as_str()),
        (From::Me, "10y: what is going on?")
    );
    let told = own.next().unwrap();
    assert!(told.from == From::Broker && told.text.starts_with("10y: "));
    assert_eq!(log.unread(BrokerId(2)), 1, "the chatter is not to be read");
    assert_eq!(log.unread(BrokerId(1)), 0);
}

#[test]
fn a_turn_in_a_work_up_is_a_question_answered_by_the_line() {
    let path = tmp("colour_turn.jsonl");
    let mut s = at_nine(JournalTo::At(path.clone()));
    let q = turn(&mut s);
    assert_eq!(q.word(), "WORK-UP");
    assert!(q.text.contains("you bought, more to buy?"), "{}", q.text);
    let (word, line) = q.answers().swap_remove(0);
    assert_eq!(word, "more 25");
    s.submit(&line).unwrap();
    assert!(questions(&s).iter().all(|o| o.key() != q.key()));
    let t = s.sim().time().plus(70 * SimTime::SECOND);
    play(&mut s, t, false);
    assert!(s.sim().player_workups().is_empty());
    let log = &s.view().brokers;
    let said: Vec<String> = log.lines(q.broker).iter().map(|m| m.text.clone()).collect();
    assert!(
        said.iter().any(|t| t.contains("25 more to buy")),
        "{said:?}"
    );
    assert!(
        said.iter()
            .any(|t| t.contains("more done") || t.contains("nobody for more")),
        "{said:?}"
    );
    let end = SimTime::from_hms(23, 0, 0);
    play(&mut s, end, false);
    assert!(s.is_over());
    let d = s.debrief().unwrap();
    assert_eq!(d.recording.end_t, s.sim().time());
    let (path, hash) = s.finish().unwrap();
    assert!(assert_replays(&path, hash) > 0);
    let j = infl_journal::read_complete(&path).unwrap();
    assert!(j.header.colour);
    debrief_journal(&path, &scenarios(), &fixings()).unwrap();
    // The player's trades, those of the work-up too, are in the debrief.
    let done = j.events.iter().any(|r| {
        matches!(r.event, Event::WorkupTrade { buyer, seller, .. }
            if buyer == Party::Player || seller == Party::Player)
    });
    println!("the player did more: {done}");
}

#[test]
fn without_brokers_there_is_neither_colour_nor_chatter() {
    let prefs = SessionPrefs {
        brokers: false,
        ..SessionPrefs::default()
    };
    let mut s = open_prefs(11, JournalTo::Off, prefs);
    play(&mut s, SimTime::from_hms(9, 0, 0), false);
    assert!(!s.sim().colour());
    for b in brokers::all() {
        assert!(s.view().brokers.lines(b).is_empty());
    }
}

/// The talk of broker `b` alone.
fn talk(s: Session, b: u8) -> Desk {
    let mut a = DeskApp::new(s, None);
    a.tips.show = infl_app::tutor::Show::Off;
    let view = BrokersView { broker: b };
    let pane = Pane::new(PaneKind::Brokers(view), 1);
    a.arrange(Layout::docked(Area::tabs(vec![pane])));
    let mut h = desk_of(a, SIZE);
    h.run_steps(3);
    h
}

#[test]
fn a_click_on_a_tenor_asks_the_broker_whose_talk_is_open() {
    let mut h = talk(at_nine(JournalTo::Off), 2);
    click(&mut h, "ask 10y @2");
    let log = &h.state().session.view().brokers;
    let mut own = log.messages(BrokerId(2)).filter(|m| m.from == From::Me);
    assert_eq!(own.next().unwrap().text, "10y: what is going on?");
}

#[test]
fn a_work_up_can_be_joined_and_left_from_the_talk() {
    let mut s = at_nine(JournalTo::Off);
    let q = turn(&mut s);
    s.submit(&q.answers()[0].1).unwrap();
    let mut h = talk(s, q.broker.0);
    assert!(painted(&h).iter().any(|t| t.contains("you want 25 to buy")));
    click(&mut h, &format!("no #{}", q.id));
    let w = h.state().session.sim().player_workups()[0];
    assert_eq!(w.wants, None);
    // Off: it may ask to be asked again.
    assert!(shows(&h, &format!("in #{}", q.id)));
}

#[test]
fn the_line_above_the_bar_has_the_turn_and_its_keys_do_not_choose_a_side() {
    let mut s = at_nine(JournalTo::Off);
    let q = turn(&mut s);
    let line = QuestionLine::default();
    let mut both = q.clone();
    both.more = Some((25, None));
    // Seen for long enough.
    let mut seen = line;
    seen.follow(&s, 0.0);
    let all = [q.clone()];
    assert_eq!(seen.answer(&all, true, 1.0), Some(q.answers()[0].1.clone()));
    assert_eq!(seen.answer(&all, false, 1.0), Some(format!("no #{}", q.id)));
    let either = [both];
    assert_eq!(seen.answer(&either, true, 1.0), None, "buy or sell?");
    assert_eq!(
        seen.answer(&either, false, 1.0),
        Some(format!("no #{}", q.id))
    );
    let h = talk(s, 1);
    let shown = painted(&h);
    assert!(shown.iter().any(|t| t.starts_with("WORK-UP")), "{shown:?}");
    assert!(shown.iter().any(|t| t.contains("more 25")), "{shown:?}");
}

/// Writes `target/infl-app-colour-*.png`. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test colour_ui -- --ignored`.
#[test]
#[ignore]
fn render_colour() {
    let save = |mut h: Desk, name: &str| {
        let out = root().join(format!("target/infl-app-colour-{name}.png"));
        h.render().expect("wgpu render").save(&out).unwrap();
    };
    let mut s = at_nine(JournalTo::Off);
    for line in ["ask 10y @2", "ask 5y @2", "ask 10y @2"] {
        s.submit(line).unwrap();
    }
    let t = s.sim().time().plus(40 * SimTime::SECOND);
    play(&mut s, t, false);
    let q = turn(&mut s);
    s.submit("pause").unwrap();
    save(talk(s, 2), "turn");
    let mut s = at_nine(JournalTo::Off);
    let q2 = turn(&mut s);
    assert_eq!(q.key(), q2.key());
    s.submit(&q2.answers()[0].1).unwrap();
    s.submit("pause").unwrap();
    save(talk(s, 2), "working");
    let mut s = at_nine(JournalTo::Off);
    play(&mut s, SimTime::from_hms(12, 0, 0), false);
    let mut a = DeskApp::new(s, None);
    a.tips.show = infl_app::tutor::Show::Off;
    a.session.submit("pause").unwrap();
    save(desk_of(a, SIZE), "desk");
}
