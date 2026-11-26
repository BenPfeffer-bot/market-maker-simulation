//! Brokers on the desk: the question above the bar, the talks, prices given from the grid.

mod common;

use common::ui::{Desk, app_to, click, desk_of, painted, press, shows, type_line, type_text};
use common::{Store, assert_replays, open, open_prefs, play, play_out, root, tmp};
use eframe::Storage;
use egui::{Event as Input, Key, Modifiers, PointerButton, Pos2, Rect, Shape, Vec2};
use egui_kittest::kittest::Queryable;
use infl_app::activity::Kind;
use infl_app::app::DeskApp;
use infl_app::brokers::{self, Ask, From, questions};
use infl_app::debrief::debrief_journal;
use infl_app::keymap::{Action, Keymap};
use infl_app::layout::{Area, Layout, Preset};
use infl_app::panels::{Pane, PaneKind};
use infl_app::prefs::{Density, Theme};
use infl_app::session::{JournalTo, Session, SessionPrefs};
use infl_app::store::{KEYS_KEY, SESSION_KEY, Saved};
use infl_core::{Bp8, BrokerId, Event, Instrument, Party, Side, SimTime, Tenor};

const SIZE: [f32; 2] = [1600.0, 950.0];

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

/// Plays to `t` by steps of the market, stopping when `until` holds.
fn step_until(s: &mut Session, t: SimTime, until: impl Fn(&Session) -> bool) -> bool {
    s.submit("x10").unwrap();
    while s.sim().time() < t && !s.is_over() {
        if until(s) {
            s.submit("x1").unwrap();
            return true;
        }
        s.tick(0.1);
    }
    s.submit("x1").unwrap();
    until(s)
}

/// Orders of 5mm one eighth inside the screen, on the buying or the selling side by tenor.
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

/// Seed 11, an order of the player checked just now.
fn checked(journal: JournalTo) -> Session {
    let mut s = open(11, journal);
    for hour in 8..17 {
        for minute in [0, 30] {
            let t = SimTime::from_hms(hour, minute, 0);
            play(&mut s, t, false);
            s.submit("x1").unwrap();
            let _ = s.submit("cxl all");
            quote_inside(&mut s);
            let end = t.plus(25 * SimTime::MINUTE);
            if step_until(&mut s, end, |s| !s.sim().player_checks().is_empty()) {
                return s;
            }
        }
    }
    panic!("never checked");
}

/// Seed 11, "repeat" on a price of the player just now.
fn told(journal: JournalTo) -> Session {
    let mut s = open(11, journal);
    let is_told = |s: &Session| s.sim().player_shows().iter().any(|w| w.told.is_some());
    let mut t = SimTime::from_hms(8, 0, 0);
    while t < SimTime::from_hms(17, 0, 0) {
        play(&mut s, t, false);
        s.submit("x1").unwrap();
        for years in [2, 5, 7, 10, 15] {
            let side = if years % 2 == 0 {
                Side::Buy
            } else {
                Side::Sell
            };
            let book = s.sim().order_book(s.sim().pillar_of(zc(years)).unwrap());
            if let Some((best, _)) = book.best(side) {
                let px = Bp8(best.0 + side.sign());
                let _ = s.submit(&format!("show {years}y {px} {} 25", brokers::word(side)));
            }
        }
        let end = s.sim().time().plus(15 * SimTime::SECOND);
        if step_until(&mut s, end, is_told) {
            return s;
        }
        t = t.plus(6 * SimTime::MINUTE);
    }
    panic!("never told repeat");
}

fn desk(s: Session, size: [f32; 2]) -> Desk {
    let mut a = DeskApp::new(s, None);
    a.tips.show = infl_app::tutor::Show::Off;
    let mut h = desk_of(a, size);
    h.run_steps(3);
    h
}

/// Waits, in frames, long enough for a press to count.
fn arm(h: &mut Desk) {
    // Paused: the market does not move meanwhile.
    h.state_mut().session.submit("pause").unwrap();
    h.run_steps(ARMED);
    h.state_mut().session.submit("go").unwrap();
    h.run_steps(1);
}

/// Frames of a millisecond, a little more than the time it takes.
const ARMED: usize = 450;

fn texts(h: &Desk) -> Vec<(String, Rect, Rect, bool)> {
    fn walk(s: &Shape, clip: Rect, out: &mut Vec<(String, Rect, Rect, bool)>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
            Shape::Text(t) => {
                let rect = t.galley.rect.translate(t.pos.to_vec2());
                out.push((t.galley.job.text.clone(), rect, clip, t.galley.elided));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in &h.output().shapes {
        walk(&s.shape, s.clip_rect, &mut out);
    }
    out
}

// ---------- the question ----------

#[test]
fn a_check_is_above_the_bar_and_in_the_status_line_with_its_countdown() {
    let s = checked(JournalTo::Off);
    let q = questions(&s)[0].clone();
    assert_eq!(q.ask, Ask::Check);
    let c = s.sim().player_checks()[0];
    let order = format!("{} #{}", brokers::word(c.side.opposite()), c.order_id);
    assert!(
        q.text.contains(&order) && q.text.contains(&c.px.to_string()),
        "{}",
        q.text
    );
    let h = desk(s, SIZE);
    let bar = h.get_by_label("command bar").rect();
    let left = q.left(h.state().session.sim().time());
    let want = format!("CHECK {left}");
    let all = texts(&h);
    let found: Vec<&(String, Rect, Rect, bool)> = all.iter().filter(|t| t.0 == want).collect();
    assert_eq!(found.len(), 2, "{want}");
    assert!(
        found.iter().any(|t| t.1.bottom() < 60.0),
        "in the status line"
    );
    let above = found.iter().find(|t| t.1.top() > 800.0).unwrap();
    assert!(above.1.bottom() <= bar.top() && above.1.bottom() > bar.top() - 40.0);
    assert!(shows(&h, "deal F2") && shows(&h, "repeat F3"));
    // The price alone, then the rest.
    assert_eq!(q.text, format!("{} {}", q.price, q.about));
    assert!(all.iter().any(|t| t.0 == q.price), "{}", q.price);
    assert!(all.iter().any(|t| t.0.contains(&q.about)), "{}", q.about);
    // Never who: no other party has a name on the desk.
    assert!(!all.iter().any(|t| t.0.contains("Dealer")));
}

#[test]
fn nothing_moves_when_a_question_comes_and_goes() {
    let places = |h: &Desk| -> Vec<Rect> {
        let leaves = h.state().dock.main_surface().iter();
        leaves
            .filter_map(|n| n.get_leaf())
            .map(|l| l.rect)
            .collect()
    };
    let mut h = desk(checked(JournalTo::Off), SIZE);
    let asked = places(&h);
    arm(&mut h);
    click(&mut h, "repeat F3");
    h.run_steps(2);
    assert!(questions(&h.state().session).is_empty());
    assert!(shows(&h, "no broker waits for you"));
    assert_eq!(places(&h), asked);
}

/// At every size, font and pace, in the status line too (review, M3).
#[test]
fn the_dock_keeps_its_place_at_every_size_and_pace() {
    let places = |h: &Desk| -> Vec<Rect> {
        let leaves = h.state().dock.main_surface().iter();
        leaves
            .filter_map(|n| n.get_leaf())
            .map(|l| l.rect)
            .collect()
    };
    let mut moved = Vec::new();
    for (size, font) in [
        ([1600.0, 950.0], 13.0),
        ([1600.0, 950.0], 22.0),
        ([1440.0, 900.0], 22.0),
        ([1366.0, 768.0], 22.0),
        ([1280.0, 800.0], 13.0),
        ([1100.0, 800.0], 16.0),
        ([1000.0, 700.0], 13.0),
        ([800.0, 600.0], 10.0),
    ] {
        for pace in ["x1", "x60"] {
            let mut s = checked(JournalTo::Off);
            s.submit(pace).unwrap();
            let mut h = desk(s, size);
            h.state_mut().prefs.font_size = font;
            h.run_steps(5);
            let asked = places(&h);
            let id = questions(&h.state().session)[0].id;
            let s = &mut h.state_mut().session;
            s.submit(&format!("repeat {id}")).unwrap();
            s.submit("pause").unwrap();
            s.submit("go").unwrap();
            h.run_steps(3);
            assert!(questions(&h.state().session).is_empty());
            if places(&h) != asked {
                moved.push(format!("{size:?} {font} {pace}"));
            }
        }
    }
    assert!(moved.is_empty(), "{moved:?}");
}

/// The instrument, the side and the price of what its buttons answer (review, M2).
#[test]
fn the_price_is_whole_while_a_button_works() {
    for asked in [checked, told] {
        for size in [
            [1280.0, 800.0],
            [1000.0, 700.0],
            [800.0, 600.0],
            [480.0, 400.0],
        ] {
            for font in [10.0, 13.0, 22.0] {
                for paused in [false, true] {
                    let mut h = desk(asked(JournalTo::Off), size);
                    h.state_mut().prefs.font_size = font;
                    if paused {
                        h.state_mut().session.submit("pause").unwrap();
                    }
                    h.run_steps(5);
                    let q = questions(&h.state().session)[0].clone();
                    let bar = h.get_by_label("command bar").rect();
                    let what = format!("{size:?} {font} {paused}");
                    let seen = texts(&h).into_iter().any(|(text, at, clip, elided)| {
                        text == q.price
                            && !elided
                            && (bar.top() - 90.0..bar.top()).contains(&at.top())
                            && clip.expand(1.5).contains_rect(at)
                            && at.right() <= size[0]
                    });
                    assert!(seen, "{what}: {}", q.price);
                }
            }
        }
    }
}

#[test]
fn the_buttons_and_the_keys_answer() {
    for (how, key) in [
        ("deal F2", None),
        ("repeat F3", None),
        ("deal", Some(Key::F2)),
        ("repeat", Some(Key::F3)),
    ] {
        let mut h = desk(checked(JournalTo::Off), SIZE);
        let c = h.state().session.sim().player_checks()[0];
        let pos = h.state().session.sim().player_book().position(c.instr);
        arm(&mut h);
        match key {
            Some(k) => press(&mut h, k),
            None => click(&mut h, how),
        }
        let s = &h.state().session;
        assert!(s.sim().player_checks().is_empty(), "{how}");
        let (text, error) = h.state().bar.message.clone().unwrap();
        assert!(!error, "{how}: {text}");
        let dealt = s.sim().player_book().position(c.instr) - pos;
        if how.starts_with("deal") {
            assert_eq!(dealt, c.side.opposite().sign() * 5, "{how}");
        } else {
            assert_eq!(dealt, 0, "{how}");
            assert!(
                s.sim()
                    .player_orders()
                    .iter()
                    .any(|(_, o)| o.id == c.order_id)
            );
        }
    }
}

#[test]
fn private_and_spin_answer_a_repeat() {
    for (how, key) in [
        ("spin F2", None),
        ("private F3", None),
        ("spin", Some(Key::F2)),
        ("private", Some(Key::F3)),
    ] {
        let s = told(JournalTo::Off);
        let q = questions(&s)[0].clone();
        assert_eq!(q.ask, Ask::Repeat);
        let mut h = desk(s, SIZE);
        assert!(shows(&h, "spin F2") && shows(&h, "private F3"));
        arm(&mut h);
        match key {
            Some(k) => press(&mut h, k),
            None => click(&mut h, how),
        }
        let s = &h.state().session;
        assert!(s.sim().player_shows().iter().all(|w| w.id != q.id), "{how}");
        let last = s.view().brokers.messages(q.broker).next_back().unwrap();
        let want = if how.starts_with("spin") {
            "is open"
        } else {
            "private"
        };
        assert!(last.text.contains(want), "{how}: {}", last.text);
    }
}

// A press on its way when the question comes does not answer it.
#[test]
fn what_has_just_come_is_not_answered() {
    let mut h = desk(checked(JournalTo::Off), SIZE);
    press(&mut h, Key::F2);
    click(&mut h, "deal F2");
    assert_eq!(h.state().session.sim().player_checks().len(), 1);
    // Nor is the next one, by a second press on the first.
    arm(&mut h);
    press(&mut h, Key::F3);
    press(&mut h, Key::F3);
    press(&mut h, Key::F2);
    assert!(h.state().session.sim().player_checks().is_empty());
    let commands = h.state().session.view().activity.lines();
    let answers = commands.filter(|l| l.kind == Kind::Command && l.mine);
    let answers = answers.filter(|l| l.text.starts_with("repeat ") || l.text.starts_with("deal "));
    assert_eq!(answers.count(), 1);
}

#[test]
fn it_never_has_the_keyboard_and_enter_does_not_answer() {
    let mut h = desk(checked(JournalTo::Off), SIZE);
    arm(&mut h);
    let open = |h: &Desk| h.state().session.sim().player_checks().len();
    for key in [Key::Enter, Key::Tab, Key::Enter, Key::Tab, Key::Enter] {
        press(&mut h, key);
    }
    assert_eq!(open(&h), 1);
    for label in ["deal F2", "repeat F3"] {
        assert!(!h.get_by_label(label).is_focused(), "{label}");
    }
    type_text(&mut h, "bid 10y 19");
    assert_eq!(h.state().bar.input, "bid 10y 19");
    // Its answer leaves the line alone.
    press(&mut h, Key::F3);
    assert_eq!(open(&h), 0);
    assert_eq!(h.state().bar.input, "bid 10y 19");
    type_text(&mut h, "0 5");
    assert_eq!(h.state().bar.input, "bid 10y 190 5");
}

#[test]
fn the_keys_answer_while_a_word_is_searched() {
    let mut h = desk(checked(JournalTo::Off), SIZE);
    let guide = Layout::docked(Area::tabs(vec![Pane::new(PaneKind::Guide, 1)]));
    h.state_mut().arrange(guide);
    h.run_steps(2);
    h.set_size(Vec2::new(1000.0, 3000.0));
    h.run_steps(3);
    click(&mut h, "chercher un mot");
    type_text(&mut h, "cov");
    arm(&mut h);
    press(&mut h, Key::F3);
    assert!(h.state().session.sim().player_checks().is_empty());
}

#[test]
fn a_paused_desk_says_how_to_answer() {
    let mut h = desk(checked(JournalTo::Off), SIZE);
    type_line(&mut h, "pause");
    assert!(
        painted(&h)
            .iter()
            .any(|t| t.contains("PAUSED, `go` to answer"))
    );
    h.run_steps(ARMED);
    press(&mut h, Key::F2);
    assert_eq!(h.state().session.sim().player_checks().len(), 1);
    assert!(
        h.state().bar.message.as_ref().unwrap().1,
        "refused, and said"
    );
}

/// The rows of the player's orders, in the blotter and in the IDB panel, stay in sight and can be
/// clicked while the card about a check is up (review, M1).
#[test]
fn a_tip_never_covers_an_order_of_the_player() {
    let mut cards = 0;
    let mut rows = 0;
    for workspace in ["Market making", "Broker", "Risk"] {
        for size in [SIZE, [1280.0, 800.0]] {
            let mut s = checked(JournalTo::Off);
            let mut prefs = infl_app::tutor::TipPrefs::default();
            let others = infl_guide::TIPS.iter().filter(|t| t.id != "courtier.check");
            prefs.silenced.extend(others.map(|t| t.id.to_string()));
            s.with_tutor(|t, _| t.set_prefs(&prefs));
            let mut a = DeskApp::new(s, None);
            a.tips = prefs;
            a.switch_workspace(workspace);
            let mut h = desk_of(a, size);
            if workspace == "Broker" {
                click(&mut h, "my orders (10)");
            }
            h.run_steps(8);
            let orders = h.state().session.sim().player_orders();
            let card = h.state().tip.rect();
            cards += usize::from(card.is_some());
            for (_, o) in orders {
                for label in [format!("cancel {}", o.id), format!("#{} ", o.id)] {
                    for node in h.query_all_by_label_contains(&label) {
                        // What is scrolled out of its panel is not on the screen.
                        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::from(size));
                        let at = node.rect().intersect(screen);
                        rows += usize::from(at.is_positive());
                        let over = card.is_some_and(|c| c.intersect(at).is_positive());
                        assert!(!over, "{workspace} {size:?}: {label} {at:?} under {card:?}");
                    }
                }
            }
        }
    }
    assert!(
        cards > 0 && rows > 0,
        "{cards} cards, {rows} rows: nothing seen"
    );
}

#[test]
fn the_keys_answer_through_an_open_menu() {
    let mut h = desk(checked(JournalTo::Off), SIZE);
    arm(&mut h);
    click(&mut h, "Panels");
    press(&mut h, Key::F3);
    assert!(h.state().session.sim().player_checks().is_empty());
    // The others do not go through it.
    let paused = h.state().session.pacer().paused();
    press(&mut h, Key::F8);
    assert_eq!(h.state().session.pacer().paused(), paused);
}

#[test]
fn the_keys_answer_while_the_settings_wait_for_a_shortcut() {
    let mut h = desk(checked(JournalTo::Off), SIZE);
    arm(&mut h);
    click(&mut h, "Settings");
    click(&mut h, "SHORTCUTS");
    click(&mut h, "change Pause or resume");
    press(&mut h, Key::F3);
    assert!(h.state().session.sim().player_checks().is_empty());
    let keys = Keymap::default();
    let of = |k: &Keymap, a| k.shortcut(a);
    assert_eq!(
        of(&h.state().keymap, Action::Pause),
        of(&keys, Action::Pause)
    );
    // Nobody waits any more: the key is the shortcut that is wanted, refused as taken.
    press(&mut h, Key::F3);
    let (text, error) = h.state().bar.message.clone().unwrap();
    assert!(error && text.contains("F3"), "{text}");
}

#[test]
fn a_tip_never_covers_it() {
    let mut s = checked(JournalTo::Off);
    let mut prefs = infl_app::tutor::TipPrefs::default();
    let others = infl_guide::TIPS.iter().filter(|t| t.id != "courtier.check");
    prefs.silenced.extend(others.map(|t| t.id.to_string()));
    s.with_tutor(|t, _| t.set_prefs(&prefs));
    let mut a = DeskApp::new(s, None);
    a.tips = prefs;
    a.open(PaneKind::brokers());
    let mut h = desk_of(a, SIZE);
    for size in [[1280.0, 800.0], SIZE] {
        h.set_size(Vec2::from(size));
        for font in [10.0, 13.0, 22.0] {
            h.state_mut().prefs.font_size = font;
            h.run_steps(8);
            let Some(card) = h.state().tip.rect() else {
                continue;
            };
            let what = format!("{size:?} {font}");
            assert_eq!(h.state().tip.tip(), Some("courtier.check"));
            for (text, at, clip, _) in texts(&h) {
                if text.starts_with("CHECK ") {
                    let at = at.intersect(clip);
                    assert!(!card.intersect(at).is_positive(), "{what}: {text} {at:?}");
                }
            }
            for label in ["deal F2", "repeat F3"] {
                let at = h.get_by_label(label).rect();
                assert!(!card.intersect(at).is_positive(), "{what}: {label}");
            }
        }
    }
    h.state_mut().prefs.font_size = 13.0;
    h.run_steps(8);
    assert!(h.state().tip.rect().is_some(), "it is there");
}

#[test]
fn nothing_of_it_is_cut() {
    for s in [checked(JournalTo::Off), told(JournalTo::Off)] {
        let q = questions(&s)[0].clone();
        let mut h = desk(s, SIZE);
        for size in [[1280.0, 800.0], SIZE] {
            h.set_size(Vec2::from(size));
            for font in [10.0, 13.0, 22.0] {
                for theme in Theme::ALL {
                    let prefs = &mut h.state_mut().prefs;
                    (prefs.font_size, prefs.theme) = (font, theme);
                    h.run_steps(4);
                    let what = format!("{size:?} {font} {theme:?}");
                    let bar = h.get_by_label("command bar").rect();
                    let all = texts(&h);
                    let mut seen = 0;
                    let line = all.iter().filter(|t| {
                        let mine = t.1.bottom() <= bar.top() && t.1.top() > bar.top() - 60.0;
                        mine && (t.0.contains(q.word())
                            || t.0 == q.price
                            || t.0.contains(&q.about)
                            || t.0.contains(" F"))
                    });
                    for (text, at, clip, elided) in line {
                        seen += 1;
                        let inside = clip.expand(1.5).contains_rect(*at);
                        assert!(inside && !elided, "{what}: {text} {at:?} in {clip:?}");
                        assert!(at.right() <= size[0], "{what}: {text}");
                    }
                    assert!(seen >= 5, "{what}: {seen}");
                }
            }
        }
    }
}

#[test]
fn the_countdowns_of_the_panel_are_whole() {
    for s in [checked(JournalTo::Off), told(JournalTo::Off)] {
        let q = questions(&s)[0].clone();
        let mut h = alone(s);
        for size in [[700.0, 600.0], [1280.0, 800.0]] {
            h.set_size(Vec2::from(size));
            for font in [10.0, 13.0, 22.0] {
                h.state_mut().prefs.font_size = font;
                h.run_steps(4);
                let left = q.left(h.state().session.sim().time());
                let list = format!("{} {left}", q.broker);
                let all = texts(&h);
                for want in [&list, &format!("{} {left}", q.word())] {
                    let seen = all.iter().any(|(t, at, clip, elided)| {
                        t == want && !elided && clip.expand(1.0).contains_rect(*at)
                    });
                    assert!(seen, "{size:?} {font}: {want}");
                }
            }
        }
    }
}

#[test]
fn the_status_line_says_why_the_market_is_slow() {
    let mut h = desk(checked(JournalTo::Off), SIZE);
    type_line(&mut h, "x60");
    h.run_steps(2);
    assert!(shows(&h, "SLOW (×60 set, a broker waits)"));
}

#[test]
fn a_question_brings_the_market_to_real_time_at_sixty() {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x60").unwrap();
    // As `checked`, at x60 all along.
    let mut asked = None;
    'day: for minute in (0..480).step_by(30) {
        let t = SimTime::from_hms(8, 0, 0).plus(minute * SimTime::MINUTE);
        while s.sim().time() < t {
            s.tick(0.25);
        }
        let _ = s.submit("cxl all");
        quote_inside(&mut s);
        while s.sim().time() < t.plus(25 * SimTime::MINUTE) {
            let before = s.sim().time();
            s.tick(0.25);
            if let Some(c) = s.sim().player_checks().first() {
                asked = Some((before, *c));
                break 'day;
            }
        }
    }
    let (before, c) = asked.expect("checked");
    let now = s.sim().time();
    assert!(now.0 - before.0 <= 15_000);
    // Nothing was released past it, and it is whole: ten seconds are left.
    assert_eq!(s.pacer().released(), now);
    assert_eq!(c.deadline.0 - now.0, 10_000);
    assert_eq!(s.pacer().effective_accel(now), 1);
    assert_eq!(s.pacer().accel(), 60, "the choice stays");
    // A second of the wall is a second of the market, until it is over.
    for _ in 0..4 {
        s.tick(0.25);
    }
    assert_eq!(s.sim().time().0 - now.0, 1_000);
    s.submit(&format!("repeat {}", c.id)).unwrap();
    let now = s.sim().time();
    assert_eq!(s.pacer().effective_accel(now), 60);
}

// ---------- the talks ----------

fn alone(s: Session) -> Desk {
    let mut a = DeskApp::new(s, None);
    a.tips.show = infl_app::tutor::Show::Off;
    let mut view = infl_app::panels::BrokersView::default();
    if let Some(q) = questions(&a.session).first() {
        view.broker = q.broker.0;
    }
    let pane = Pane::new(PaneKind::Brokers(view), 1);
    a.arrange(Layout::docked(Area::tabs(vec![pane])));
    let mut h = desk_of(a, [1000.0, 700.0]);
    h.run_steps(3);
    h
}

#[test]
fn the_talk_tells_the_check_its_answer_and_the_killed_order() {
    let s = checked(JournalTo::Off);
    let c = s.sim().player_checks()[0];
    let mut h = alone(s);
    let ask = format!(
        "your {} #{}, still there?",
        brokers::word(c.side.opposite()),
        c.order_id
    );
    assert!(shows(&h, &ask), "{ask}");
    assert!(shows(&h, &format!("deal {}", c.id)) && shows(&h, &format!("repeat {}", c.id)));
    // Nobody answers: killed, and said.
    let s = &mut h.state_mut().session;
    play(s, c.deadline.plus(1_000), false);
    s.submit("x1").unwrap();
    h.run_steps(3);
    let killed = format!(
        "no answer: your {} #{} is killed",
        brokers::word(c.side.opposite()),
        c.order_id
    );
    assert!(shows(&h, &killed), "{killed}");
    assert!(h.query_by_label(&format!("deal {}", c.id)).is_none());
    let s = &h.state().session;
    assert!(
        s.sim()
            .player_orders()
            .iter()
            .all(|(_, o)| o.id != c.order_id)
    );
    // On the squawk and in the activity too.
    assert!(s.view().squawk.iter().any(|l| l.text.contains(&killed)));
    let mut lines = s.view().activity.lines();
    assert!(lines.any(|l| l.kind == Kind::Broker && l.text.contains(&killed)));
}

#[test]
fn the_panel_answers_too() {
    let s = checked(JournalTo::Off);
    let c = s.sim().player_checks()[0];
    let mut h = alone(s);
    let label = format!("repeat {}", c.id);
    let at = h.get_by_label(&label).rect();
    let kept = h.state().kept_clear();
    assert!(kept.iter().any(|r| r.contains_rect(at)), "{kept:?}");
    click(&mut h, &label);
    assert_eq!(h.state().session.sim().player_checks().len(), 1, "too soon");
    arm(&mut h);
    click(&mut h, &label);
    assert!(h.state().session.sim().player_checks().is_empty());
    assert!(shows(&h, "repeat: my"));
}

#[test]
fn a_price_at_a_broker_can_be_withdrawn_from_the_panel() {
    // Checked, or waiting: seen from the moment it is given.
    let mut s = open(11, JournalTo::Off);
    let mut t = SimTime::from_hms(8, 0, 0);
    loop {
        play(&mut s, t, false);
        s.submit("x1").unwrap();
        let book = s.sim().order_book(s.sim().pillar_of(zc(10)).unwrap());
        let px = Bp8(book.best(Side::Buy).unwrap().0.0 + 1);
        let _ = s.submit(&format!("show 10y {px} bid 25 @2"));
        if !s.sim().player_shows().is_empty() {
            break;
        }
        t = t.plus(6 * SimTime::MINUTE);
        assert!(t < SimTime::from_hms(17, 0, 0), "never checked");
    }
    let w = s.sim().player_shows()[0];
    assert_eq!(w.broker, BrokerId(2));
    let mut h = alone(s);
    let button = format!("withdraw {}", w.id);
    assert!(h.query_by_label(&button).is_none(), "not of this one");
    click(&mut h, "talk with BRK2");
    assert!(shows(&h, "at the broker"));
    click(&mut h, &format!("withdraw {}", w.id));
    assert!(h.state().session.sim().player_shows().is_empty());
    assert!(shows(&h, "is off: taken back"));
    // The other talks have none of it.
    click(&mut h, "talk with BRK1");
    assert!(shows(&h, "nothing yet"));
}

#[test]
fn messages_not_read_are_counted_until_the_talk_is_open() {
    let s = checked(JournalTo::Off);
    let b = s.sim().player_checks()[0].broker;
    assert!(s.view().brokers.unread(b) > 0);
    let mut h = alone(s);
    assert_eq!(h.state().session.view().brokers.unread(b), 0);
    let s = &mut h.state_mut().session;
    s.submit("cxl all").unwrap();
    h.run_steps(2);
    assert_eq!(h.state().session.view().brokers.unread(b), 0, "it is open");
}

#[test]
fn no_word_of_the_talks_names_another_party() {
    let mut s = open(11, JournalTo::Off);
    s.submit("x1").unwrap();
    for k in 0..40 {
        let t = SimTime::from_hms(8, 0, 0).plus(k * 10 * SimTime::MINUTE);
        play(&mut s, t, false);
        s.submit("x1").unwrap();
        quote_inside(&mut s);
        let _ = s.submit("show 5y 207 bid 25");
        let _ = s.submit("show 10y 209 bid 25 @3");
    }
    let mut n = 0;
    for b in brokers::all() {
        for m in s.view().brokers.messages(b) {
            n += 1;
            let text = m.full_text();
            for bad in ["Dealer", "Client", "dealer", "Player", "DLR"] {
                assert!(!text.contains(bad), "{text}");
            }
        }
    }
    assert!(n > 20, "{n}");
}

// The player's side only: what is between the others is not told.
#[test]
fn the_talks_are_the_players_side_of_the_journal() {
    let path = tmp("brokers-side.jsonl");
    let mut s = open(11, JournalTo::At(path));
    s.submit("x1").unwrap();
    for k in 0..30 {
        let t = SimTime::from_hms(8, 0, 0).plus(k * 10 * SimTime::MINUTE);
        play(&mut s, t, false);
        s.submit("x1").unwrap();
        quote_inside(&mut s);
        let _ = s.submit("show 5y 207 bid 25");
    }
    let told: Vec<u64> = {
        let mut seqs: Vec<u64> = brokers::all()
            .flat_map(|b| {
                s.view()
                    .brokers
                    .messages(b)
                    .map(|m| m.seq)
                    .collect::<Vec<_>>()
            })
            .collect();
        seqs.sort_unstable();
        seqs
    };
    let (path, _) = s.finish().unwrap();
    let j = infl_journal::read(&path).unwrap();
    let me = Party::Player;
    let mine: Vec<u64> = j
        .events
        .iter()
        .filter(|r| match &r.event {
            Event::BrokerShow { by, .. }
            | Event::BrokerRepeat { by, .. }
            | Event::BrokerShowEnd { by, .. } => *by == me,
            Event::BrokerCheck { owner, .. } | Event::BrokerCheckEnd { owner, .. } => *owner == me,
            Event::ColourAsk { by, .. } => *by == me,
            Event::Colour { to, .. } => to.contains(&me),
            Event::WorkupAsk { who, .. } | Event::WorkupSaid { who, .. } => *who == me,
            Event::WorkupTrade { buyer, seller, .. } => [buyer, seller].contains(&&me),
            _ => false,
        })
        .map(|r| r.seq)
        .collect();
    assert!(mine.len() > 10, "{}", mine.len());
    assert_eq!(told, mine);
}

#[test]
fn the_panel_is_in_the_broker_workspace_and_opened_by_the_status_line() {
    let mut h = desk(checked(JournalTo::Off), SIZE);
    let there = |h: &Desk| {
        let mut tabs = h.state().dock.iter_all_tabs();
        tabs.any(|(_, p)| p.kind.name() == "BROKERS")
    };
    assert!(!there(&h));
    let left = questions(&h.state().session)[0].left(h.state().session.sim().time());
    let label = format!("CHECK {left}");
    let status = h
        .get_all_by_label(&label)
        .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .unwrap();
    status.click();
    h.run_steps(3);
    assert!(there(&h));
    h.state_mut().switch_workspace(Preset::Broker.name());
    h.run_steps(2);
    assert!(there(&h));
}

// ---------- what is firm ----------

/// A price of the player opened after a check and firm, and an order far from the market.
fn firm() -> (Session, u64, u64) {
    let mut s = told(JournalTo::Off);
    let q = questions(&s)[0].clone();
    s.submit(&format!("spin {}", q.id)).unwrap();
    let orders = s.sim().player_orders();
    let is_firm = |id: u64| s.sim().firm_reason(id).is_some();
    let firm = orders.iter().map(|(_, o)| o.id).find(|id| is_firm(*id));
    let firm = firm.expect("opened after a check");
    s.submit("bid 1y 200 1").unwrap();
    let far = s.sim().player_orders().iter().map(|(_, o)| o.id).max();
    (s, firm, far.unwrap())
}

#[test]
fn cancel_all_says_what_it_leaves_and_why() {
    // Typed, and by the button of the blotter.
    for button in [false, true] {
        let (s, id, far) = firm();
        let why = s.sim().firm_reason(id).unwrap();
        let mut h = desk(s, SIZE);
        if button {
            h.get_by_label_contains("my orders (").click();
            h.run_steps(3);
            click(&mut h, "cancel all");
        } else {
            type_line(&mut h, "cxl all");
        }
        let left: Vec<u64> = {
            let orders = h.state().session.sim().player_orders();
            orders.iter().map(|(_, o)| o.id).collect()
        };
        assert!(left.contains(&id) && !left.contains(&far), "{left:?}");
        let want = format!("not cancelled: {why}");
        let (text, stands_out) = h.state().bar.message.clone().unwrap();
        assert!(text == want && stands_out, "{text}");
        // What matters of it is in sight, not behind the dots.
        let until = why.split(':').take(3).collect::<Vec<_>>().join(":");
        let mut all = texts(&h).into_iter();
        let seen = all.any(|(t, at, clip, _)| {
            t.starts_with(&format!("not cancelled: {until}")) && clip.contains(at.left_center())
        });
        assert!(seen, "{until}");
        let s = &h.state().session;
        let lines: Vec<_> = s.view().activity.lines().collect();
        let line = lines.iter().find(|l| l.text == want).unwrap();
        assert_eq!((line.kind, line.mine), (Kind::Command, false));
        assert!(
            lines
                .windows(2)
                .all(|w| w[0].t <= w[1].t && w[0].seq <= w[1].seq)
        );
        // Accepted: the line is not kept to be fixed.
        assert_eq!(h.state().bar.input, "");
        assert!(!lines.iter().any(|l| l.text.starts_with("rejected")));
        // Said once, not with the next line.
        type_line(&mut h, "desk");
        assert_eq!(h.state().bar.message, None);
        type_line(&mut h, "x2");
        assert!(
            !h.state()
                .bar
                .message
                .as_ref()
                .unwrap()
                .0
                .contains("cancelled")
        );
    }
}

#[test]
fn nothing_is_said_when_all_is_cancelled_and_a_refusal_is_an_error() {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x1").unwrap();
    s.submit("bid 10y 190 5").unwrap();
    let mut h = desk(s, SIZE);
    type_line(&mut h, "cxl all");
    assert_eq!(h.state().bar.message, Some(("cxl all: ok".into(), false)));
    // Nothing but what is firm: refused.
    let (mut s, id, far) = firm();
    let shows: Vec<u64> = s.sim().player_shows().iter().map(|w| w.id).collect();
    for w in shows {
        s.submit(&format!("withdraw {w}")).unwrap();
    }
    s.submit(&format!("cxl {far}")).unwrap();
    for (_, o) in s.sim().player_orders() {
        if s.sim().firm_reason(o.id).is_none() {
            s.submit(&format!("cxl {}", o.id)).unwrap();
        }
    }
    let mut h = desk(s, SIZE);
    type_line(&mut h, "cxl all");
    let (text, error) = h.state().bar.message.clone().unwrap();
    assert!(error && text.contains(&format!("#{id} is firm")), "{text}");
    assert!(text.starts_with("cxl all: "), "{text}");
    let mut lines = h.state().session.view().activity.lines();
    assert!(lines.any(|l| l.text.starts_with("rejected: cxl all")));
    let mut lines = h.state().session.view().activity.lines();
    assert!(!lines.any(|l| l.text.starts_with("not cancelled")), "once");
}

// ---------- the grid ----------

fn grid() -> Desk {
    let mut a = app_to(JournalTo::Off);
    a.tips.show = infl_app::tutor::Show::Off;
    a.switch_workspace("Broker");
    let mut h = desk_of(a, SIZE);
    h.run_steps(3);
    h
}

fn pointer(h: &mut Desk, at: Pos2, button: PointerButton, modifiers: Modifiers) {
    h.event(Input::PointerMoved(at));
    for pressed in [true, false] {
        h.event(Input::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers,
        });
    }
    h.run_steps(3);
}

#[test]
fn a_price_is_given_from_the_grid_with_shift_or_its_menu() {
    let mut h = grid();
    let book = h.state().session.sim();
    let book = book.order_book(book.pillar_of(zc(10)).unwrap());
    let (bid, offer) = (
        book.best(Side::Buy).unwrap().0,
        book.best(Side::Sell).unwrap().0,
    );
    let at = h.get_by_label_contains("10y bid ").rect().center();
    h.event(Input::ModifiersChanged(Modifiers::SHIFT));
    pointer(&mut h, at, PointerButton::Primary, Modifiers::SHIFT);
    h.event(Input::ModifiersChanged(Modifiers::NONE));
    h.run_steps(1);
    assert_eq!(h.state().bar.input, format!("show 10y {bid} bid 25"));
    // Nothing is sent before Enter.
    assert!(
        h.state()
            .session
            .view()
            .activity
            .lines()
            .all(|l| l.kind != Kind::Command)
    );
    let at = h.get_by_label_contains("10y offer ").rect().center();
    pointer(&mut h, at, PointerButton::Secondary, Modifiers::NONE);
    click(&mut h, "give an offer to BRK3");
    assert_eq!(h.state().bar.input, format!("show 10y {offer} offer 25 @3"));
    press(&mut h, Key::Enter);
    let talk = &h.state().session.view().brokers;
    let first = talk.messages(BrokerId(3)).next().unwrap().clone();
    assert_eq!(first.from, From::Me);
    assert!(
        first.text.starts_with(&format!("10y {offer} offer 25")),
        "{}",
        first.text
    );
    // A plain click still prepares the trade, and spreads have no menu.
    let at = h.get_by_label_contains("10y bid ").rect().center();
    pointer(&mut h, at, PointerButton::Primary, Modifiers::NONE);
    assert!(
        h.state().bar.input.starts_with("hit 10y"),
        "{}",
        h.state().bar.input
    );
    let spreads = h.get_all_by_label_contains("2s10s bid ");
    let grid = spreads.map(|n| n.rect().center());
    // The grid is on the left of the spreads panel.
    let at = grid.min_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
    pointer(&mut h, at, PointerButton::Secondary, Modifiers::NONE);
    assert!(!shows(&h, "give a bid"));
}

// ---------- with and without ----------

fn without() -> SessionPrefs {
    SessionPrefs {
        brokers: false,
        ..SessionPrefs::default()
    }
}

#[test]
fn brokers_are_on_and_a_session_without_says_so_everywhere() {
    let s = open(11, JournalTo::Off);
    assert!(s.prefs().brokers && s.sim().config().brokers);
    assert!(s.tutor().guide().day().brokers && !s.tutor().guide().day().banks);
    let mut s = open_prefs(11, JournalTo::Off, without());
    assert!(!s.sim().config().brokers && !s.tutor().guide().day().brokers);
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x1").unwrap();
    assert!(s.submit("show 10y 209 bid 25").is_err());
    let mut h = alone(s);
    assert!(shows(&h, "without prices given to brokers"));
    assert!(!shows(&h, "no broker waits for you"));
    h.state_mut().switch_workspace("Broker");
    h.run_steps(3);
    let at = h.get_by_label_contains("10y bid ").rect().center();
    pointer(&mut h, at, PointerButton::Secondary, Modifiers::NONE);
    assert!(!shows(&h, "give a bid"));
}

/// The journal as a version before brokers wrote it.
fn older(path: &std::path::Path, name: &str) -> std::path::PathBuf {
    let text = std::fs::read_to_string(path).unwrap();
    let (header, rest) = text.split_once('\n').unwrap();
    let old = header.replace(",\"brokers\":false", "");
    assert_ne!(old, header);
    let to = tmp(name);
    std::fs::write(&to, format!("{old}\n{rest}")).unwrap();
    to
}

#[test]
fn journals_with_without_and_from_before_open_and_replay() {
    let on = tmp("brokers-on.jsonl");
    let mut s = checked(JournalTo::At(on.clone()));
    let id = s.sim().player_checks()[0].id;
    s.submit(&format!("deal {id}")).unwrap();
    let pnl = s.sim().player_pnl();
    let (path, hash) = s.finish().unwrap();
    assert!(infl_journal::read(&path).unwrap().header.brokers);
    assert_replays(&path, hash);
    let d = debrief_journal(&path, &common::scenarios(), &common::fixings()).unwrap();
    assert!((d.pnl - pnl).abs() < 1e-6);

    let off = tmp("brokers-off.jsonl");
    let mut s = open_prefs(11, JournalTo::At(off), without());
    play(&mut s, SimTime::from_hms(9, 0, 0), true);
    let (path, hash) = s.finish().unwrap();
    assert!(!infl_journal::read(&path).unwrap().header.brokers);
    assert_replays(&path, hash);
    let old = older(&path, "brokers-before.jsonl");
    assert_replays(&old, hash);
    debrief_journal(&old, &common::scenarios(), &common::fixings()).unwrap();
}

#[test]
fn a_whole_day_with_brokers_is_debriefed() {
    let mut s = checked(JournalTo::Off);
    play_out(&mut s, false);
    s.debrief().unwrap();
    let mut s = open_prefs(11, JournalTo::Off, without());
    play_out(&mut s, false);
    s.debrief().unwrap();
}

#[test]
fn the_setting_is_for_the_next_session_and_persists() {
    let mut h = desk(open(11, JournalTo::Off), SIZE);
    click(&mut h, "Settings");
    click(&mut h, "SESSION");
    assert!(shows(&h, "this session is with them") && !shows(&h, "the next one"));
    click(
        &mut h,
        "prices given to brokers (show, check, repeat, spin)",
    );
    assert!(shows(&h, "the next one will be without them"));
    assert!(h.state().session.prefs().brokers, "this one goes on");
    let mut store = Store::default();
    h.state().store(&mut store);
    let saved = Saved::load(&store);
    assert!(!saved.session.brokers && saved.notices.is_empty());
    // Nothing stored: with.
    assert!(Saved::load(&Store::default()).session.brokers);
    // What cannot be read is kept aside.
    store.set_string(SESSION_KEY, "{\"brokers\":7}".into());
    let saved = Saved::load(&store);
    assert!(saved.session.brokers);
    assert!(saved.notices.iter().any(|n| n.contains("session")));
    let a = DeskApp::restored(open(11, JournalTo::Off), saved);
    a.store(&mut store);
    let kept = format!("{SESSION_KEY}/unreadable");
    assert_eq!(store.get_string(&kept).unwrap(), "{\"brokers\":7}");
}

#[test]
fn shortcuts_saved_before_get_the_keys_of_the_answers() {
    let mut old = Keymap::default();
    old.unbind(Action::Take);
    old.unbind(Action::Leave);
    let load = |m: &Keymap, versioned: bool| {
        let mut v = serde_json::to_value(m.to_saved()).unwrap();
        if !versioned {
            v.as_object_mut().unwrap().remove("version");
        }
        let mut s = Store::default();
        s.set_string(KEYS_KEY, v.to_string());
        Saved::load(&s)
    };
    let saved = load(&old, false);
    assert!(saved.notices.is_empty(), "{:?}", saved.notices);
    assert_eq!(saved.keymap, Keymap::default());
    // Taken away since: they stay so.
    assert_eq!(load(&old, true).keymap, old);
    // F2 is the player's for something else: it stays.
    let f2 = egui::KeyboardShortcut::new(Modifiers::NONE, Key::F2);
    old.bind(Action::Settings, f2).unwrap();
    let saved = load(&old, false);
    assert_eq!(saved.keymap.shortcut(Action::Settings), Some(f2));
    assert_eq!(saved.keymap.shortcut(Action::Take), None);
    assert!(saved.keymap.shortcut(Action::Leave).is_some());
}

#[test]
fn a_journal_made_with_the_panel_replays() {
    let path = tmp("brokers-ui.jsonl");
    let s = checked(JournalTo::At(path));
    let mut h = desk(s, SIZE);
    arm(&mut h);
    press(&mut h, Key::F2);
    h.state_mut().switch_workspace("Broker");
    h.run_steps(2);
    type_line(&mut h, "show 5y 207 bid 25 @2");
    let s = &mut h.state_mut().session;
    let t = s.sim().time().plus(5 * SimTime::MINUTE);
    play(s, t, false);
    let (path, hash) = s.finish().unwrap();
    assert_replays(&path, hash);
}

// ---------- pictures ----------

/// Writes `target/infl-app-broker-*.png`. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test brokers_ui -- --ignored`.
#[test]
#[ignore]
fn render_brokers() {
    let save = |h: &mut Desk, name: &str| {
        let out = root().join(format!("target/infl-app-broker-{name}.png"));
        h.render().expect("wgpu render").save(&out).unwrap();
        println!("wrote {}", out.display());
    };
    let mut h = desk(checked(JournalTo::Off), SIZE);
    save(&mut h, "check");
    h.state_mut().switch_workspace("Broker");
    let b = questions(&h.state().session)[0].broker;
    h.run_steps(3);
    click(&mut h, &format!("talk with {b}"));
    for (theme, name) in [
        (Theme::Dark, "dark"),
        (Theme::Light, "light"),
        (Theme::HighContrast, "contrast"),
    ] {
        h.state_mut().prefs.theme = theme;
        h.run_steps(4);
        save(&mut h, name);
    }
    h.set_size(Vec2::new(1280.0, 800.0));
    for (font, density) in [(10.0, Density::Compact), (22.0, Density::Roomy)] {
        let prefs = &mut h.state_mut().prefs;
        (prefs.font_size, prefs.density) = (font, density);
        h.run_steps(4);
        save(&mut h, &format!("font-{font}"));
    }
    let mut h = alone(told(JournalTo::Off));
    save(&mut h, "repeat");
    let mut h = desk(open(11, JournalTo::Off), SIZE);
    click(&mut h, "Settings");
    click(&mut h, "SESSION");
    save(&mut h, "settings");
}
