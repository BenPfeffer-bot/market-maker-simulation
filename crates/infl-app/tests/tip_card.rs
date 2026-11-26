//! The tip pop-up: where it is, what it lets through, its buttons, its settings.

mod common;

use common::ui::{
    Desk, app, click, desk_of, old_app_to, painted, press, shows, type_line, type_text,
};
use common::{Store, open, play, play_out, root};
use eframe::Storage;
use egui::{Event, Key, Pos2, Rect, Shape, Vec2};
use egui_kittest::kittest::Queryable;
use infl_app::app::{DeskApp, Screen};
use infl_app::layout::{Area, Layout, Preset};
use infl_app::panels::{Pane, PaneKind};
use infl_app::prefs::{Density, Theme};
use infl_app::session::{JournalTo, Session};
use infl_app::store::{Saved, TIPS_KEY};
use infl_app::tutor::Show;
use infl_core::SimTime;

const SIZE: [f32; 2] = [1600.0, 950.0];
const TITLE: &str = "Astuce";

/// Plays `seconds`, a second at a time.
fn pass(s: &mut Session, seconds: i64) {
    let end = s.sim().time().plus(seconds * SimTime::SECOND);
    s.submit("x4").unwrap();
    while s.sim().time() < end && !s.is_over() {
        s.tick(0.25);
    }
    s.submit("x1").unwrap();
}

/// Buys the 10y to near its limit: the tip on it is up at the next step.
fn heavy(s: &mut Session) {
    let ten = "10y".parse().unwrap();
    for _ in 0..60 {
        let held = s
            .sim()
            .player_book()
            .position(infl_core::Instrument::HicpZc(ten));
        if held >= 105 {
            return;
        }
        let _ = s.submit(&format!("lift 10y {}", (105 - held).min(25)));
        pass(s, 30);
    }
    panic!("no offer in the 10y");
}

/// Seed 11 after 08:00, a tip on the limit to come, with the old auctions.
fn near_limit_old() -> DeskApp {
    near(old_app_to(JournalTo::Off))
}

/// Seed 11 after 08:00, a tip on the limit to come.
fn near_limit() -> DeskApp {
    near(app())
}

fn near(mut a: DeskApp) -> DeskApp {
    heavy(&mut a.session);
    for t in infl_guide::TIPS.iter().filter(|t| t.id != "limite.dv01") {
        a.tips.silenced.insert(t.id.into());
    }
    a
}

fn card(a: DeskApp, size: [f32; 2]) -> Desk {
    let mut h = desk_of(a, size);
    h.run_steps(6);
    h
}

fn rect(h: &Desk) -> Rect {
    h.state().tip.rect().expect("the card is in sight")
}

fn leaf(h: &Desk, name: &str) -> Rect {
    let leaves = h.state().dock.main_surface().iter();
    let mut leaves = leaves.filter_map(|n| n.get_leaf());
    let front = leaves.find(|l| l.tabs[l.active.0].kind.name() == name);
    front
        .unwrap_or_else(|| panic!("{name} is not in front"))
        .rect
}

fn over(a: Rect, b: Rect) -> bool {
    a.intersect(b).is_positive()
}

/// Of the widget named `label`.
fn place_of(h: &Desk, label: &str) -> Rect {
    h.get_by_label(label).rect()
}

#[test]
fn it_tells_three_parts_beside_the_panel_it_is_about() {
    let h = card(near_limit(), SIZE);
    assert_eq!(h.state().tip.tip(), Some("limite.dv01"));
    let all = painted(&h);
    for part in ["Situation", "Réflexe", "Piège"] {
        assert!(all.iter().any(|t| t == part), "{part}: {all:?}");
    }
    assert!(all.iter().any(|t| t.contains("150 000")), "{all:?}");
    let (c, risk) = (rect(&h), leaf(&h, "RISK"));
    assert!(!over(c, risk), "{c:?} covers {risk:?}");
    let gap = (risk.left() - c.right())
        .max(c.left() - risk.right())
        .max(risk.top() - c.bottom())
        .max(c.top() - risk.bottom());
    assert!(gap < 12.0, "{gap}: {c:?} {risk:?}");
}

#[test]
fn without_its_panel_it_goes_to_the_edge_of_the_window() {
    // Closed.
    let mut a = near_limit();
    a.arrange(Layout::docked(Area::tabs(vec![Pane::new(
        PaneKind::Brent,
        1,
    )])));
    let h = card(a, SIZE);
    let c = rect(&h);
    assert!(c.right() > 1580.0 && c.bottom() > 860.0, "{c:?}");
    // Detached: the same edge, in the main window.
    let mut a = near_limit();
    let kinds: Vec<(u32, bool)> = a
        .dock
        .iter_all_tabs()
        .map(|(_, p)| (p.id, p.kind == PaneKind::Risk))
        .collect();
    for (id, _) in kinds.into_iter().filter(|(_, risk)| *risk) {
        a.detach(id);
    }
    let mut h = card(a, SIZE);
    h.run_steps(2);
    let c = rect(&h);
    assert!(c.right() > 1580.0 && c.bottom() > 860.0, "{c:?}");
    // Behind another tab.
    let mut a = near_limit();
    let risk = Pane::new(PaneKind::Risk, 1);
    let front = Pane::new(PaneKind::Pnl, 2);
    a.arrange(Layout::docked(Area::tabs(vec![front, risk])));
    let h = card(a, SIZE);
    assert!(rect(&h).right() > 1580.0);
}

/// Session of seed 11 with an RFQ open that the player has not answered.
fn asked(min_left: i64) -> Session {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x1").unwrap();
    heavy(&mut s);
    loop {
        let now = s.sim().time();
        let left = |r: &infl_venue::Rfq| r.deadline.0 - now.0;
        if s.sim()
            .player_rfqs()
            .iter()
            .any(|r| left(r) >= min_left * 1_000)
        {
            return s;
        }
        pass(&mut s, 1);
    }
}

#[test]
fn it_hides_in_the_last_seconds_of_an_rfq_and_comes_back() {
    let mut a = DeskApp::new(asked(40), None);
    for t in infl_guide::TIPS.iter().filter(|t| t.id != "limite.dv01") {
        a.tips.silenced.insert(t.id.into());
    }
    let mut h = card(a, SIZE);
    let before = painted(&h);
    let there = |h: &Desk| h.state().tip.rect().is_some();
    assert!(there(&h), "more than thirty seconds are left");
    let deadline = h.state().session.sim().player_rfqs()[0].deadline;
    let to = |h: &mut Desk, t: SimTime| {
        while h.state().session.sim().time() < t {
            pass(&mut h.state_mut().session, 1);
        }
        h.run_steps(3);
    };
    to(&mut h, SimTime(deadline.0 - 30_000));
    assert!(!there(&h) && !shows(&h, TITLE));
    to(&mut h, deadline.plus(2_000));
    assert!(there(&h), "back, the RFQ is over");
    let title = |all: &[String]| all.iter().find(|t| t.starts_with(TITLE)).cloned();
    assert_eq!(title(&before), title(&painted(&h)));
}

/// Every text painted, with where.
fn texts(h: &Desk) -> Vec<(String, Rect, Rect)> {
    fn walk(s: &Shape, clip: Rect, out: &mut Vec<(String, Rect, Rect)>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
            Shape::Text(t) => out.push((
                t.galley.job.text.clone(),
                t.galley.rect.translate(t.pos.to_vec2()),
                clip,
            )),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in &h.output().shapes {
        walk(&s.shape, s.clip_rect, &mut out);
    }
    out
}

/// What the card may not cover, as painted: the status and command lines, the countdowns of
/// the open RFQs, the auction window.
fn assert_clear(h: &Desk, size: [f32; 2], what: &str) -> usize {
    let c = rect(h);
    assert!(
        Rect::from_min_size(Pos2::ZERO, Vec2::from(size)).contains_rect(c),
        "{what}: {c:?}"
    );
    let bar = place_of(h, "command bar");
    assert!(!over(c, bar), "{what}: over the command bar");
    assert!(c.bottom() <= bar.top() + 1.0, "{what}: {c:?} {bar:?}");
    let status = place_of(h, "Settings");
    assert!(c.top() >= status.bottom() - 1.0, "{what}: {c:?} {status:?}");
    let mut countdowns = 0;
    for (text, at, clip) in texts(h) {
        let at = at.intersect(clip);
        let digits = text.trim().split_once(':').is_some_and(|(m, s)| {
            let n = |t: &str, len| t.len() <= len && t.chars().all(|c| c.is_ascii_digit());
            !m.is_empty() && n(m, 1) && s.len() == 2 && n(s, 2)
        });
        let rfq = text.starts_with("RFQ ") && text.contains(':');
        if digits || rfq {
            countdowns += 1;
            assert!(!over(c, at), "{what}: over the countdown {text} at {at:?}");
        }
    }
    countdowns
}

/// With a tip up about an RFQ that is open: in its last seconds too.
fn about_an_rfq() -> DeskApp {
    let mut a = DeskApp::new(asked(1), None);
    let tips = infl_guide::TIPS
        .iter()
        .filter(|t| !t.id.starts_with("rfq."));
    a.tips.silenced.extend(tips.map(|t| t.id.to_string()));
    let prefs = a.tips.clone();
    for _ in 0..4_000 {
        let cue = a.session.with_tutor(|t, v| {
            t.set_prefs(&prefs);
            t.tip(v)
        });
        if cue.is_some_and(|c| c.rfq.is_some()) {
            return a;
        }
        a.session.with_tutor(|t, _| t.dismiss());
        pass(&mut a.session, 1);
    }
    panic!("no tip about an RFQ");
}

#[test]
fn it_never_covers_what_counts_down_nor_the_lines_whatever_the_size() {
    let mut a = about_an_rfq();
    // Without the invitation that is up: with it and the RFQs, a small desk may have no room.
    let asks: Vec<u64> = a
        .session
        .sim()
        .platforms()
        .iter()
        .filter(|p| p.asks_player())
        .map(|p| p.id)
        .collect();
    for id in asks {
        a.session.submit(&format!("decline {id}")).unwrap();
    }
    let mut h = card(a, SIZE);
    let mut seen = 0;
    let mut drawn = 0;
    for size in [[1280.0, 800.0], [1600.0, 950.0], [1920.0, 1080.0]] {
        h.set_size(Vec2::from(size));
        for font in [10.0, 13.0, 22.0] {
            for theme in Theme::ALL {
                let prefs = &mut h.state_mut().prefs;
                (prefs.font_size, prefs.theme) = (font, theme);
                for p in Preset::ALL {
                    h.state_mut().switch_workspace(p.name());
                    h.run_steps(8);
                    let what = format!("{size:?} {font} {theme:?} {}", p.name());
                    drawn += 1;
                    assert!(h.state().tip.rect().is_some(), "{what}: no room");
                    // That of the status line and, where there is a blotter, that of the row.
                    let n = assert_clear(&h, size, &what);
                    assert!(n >= 1, "{what}: {n}");
                    seen += n;
                    assert_whole(&h, &what);
                }
            }
        }
    }
    assert!(
        seen > drawn,
        "{seen} countdowns in {drawn} pictures: those of the rows too"
    );
}

/// None of its texts is cut, and the four buttons are in it.
fn assert_whole(h: &Desk, what: &str) {
    let c = rect(h);
    for word in ["compris", "pourquoi", "plus jamais", "tout couper"] {
        let at = place_of(h, word);
        assert!(
            c.expand(1.0).contains_rect(at),
            "{what}: {word} {at:?} out of {c:?}"
        );
    }
    for part in ["Situation", "Réflexe", "Piège"] {
        let all = texts(h);
        let (_, at, clip) = all
            .iter()
            .find(|(t, _, _)| t == part)
            .unwrap_or_else(|| panic!("{what}: no {part}"));
        assert!(clip.expand(1.0).contains_rect(*at), "{what}: {part} is cut");
        assert!(c.contains_rect(*at), "{what}: {part} {at:?} out of {c:?}");
    }
    for (text, at, clip) in texts(h) {
        if c.contains(at.center())
            && text.chars().count() > 40
            && c.expand(2.0).contains_rect(clip.intersect(c))
        {
            let mine = clip.left() >= c.left() - 2.0 && clip.right() <= c.right() + 2.0;
            let inside = clip.expand(1.5).contains_rect(at);
            assert!(!mine || inside, "{what}: cut {text} {at:?} in {clip:?}");
        }
    }
}

#[test]
fn it_is_clear_of_the_auction_window() {
    let mut a = near_limit_old();
    play(&mut a.session, SimTime::from_hms(8, 46, 0), false);
    a.session.submit("x1").unwrap();
    assert!(a.session.sim().auction().is_some());
    let mut h = desk_of(a, [1280.0, 800.0]);
    for font in [10.0, 13.0, 22.0] {
        h.state_mut().prefs.font_size = font;
        h.run_steps(10);
        let auction = place_of(&h, "AUCTION");
        let Some(c) = h.state().tip.rect() else {
            // No room beside it: nothing rather than over it.
            println!("font {font}: no room");
            continue;
        };
        assert!(!over(c, auction), "{font}: {c:?} {auction:?}");
        let close = place_of(&h, "minimise");
        assert!(!over(c, close), "{font}: {c:?} {close:?}");
    }
    // Minimised, there is room.
    click(&mut h, "minimise");
    h.run_steps(6);
    rect(&h);
}

#[test]
fn the_rows_of_open_rfqs_are_kept_clear() {
    let h = card(about_an_rfq(), SIZE);
    let all = texts(&h);
    let blotter = leaf(&h, "BLOTTER");
    let countdown = all.iter().find(|(t, at, _)| {
        let digits = t
            .split_once(':')
            .is_some_and(|(m, s)| m.len() == 1 && s.len() == 2);
        digits && blotter.contains(at.center())
    });
    let (text, at, _) = countdown.expect("an RFQ is open");
    let kept = h.state().kept_clear();
    assert!(
        kept.iter().any(|r| r.expand(1.0).contains_rect(*at)),
        "{text} {at:?} {kept:?}"
    );
    // Nothing but them: an empty blotter keeps nothing.
    let h = card(near_limit(), SIZE);
    assert!(h.state().kept_clear().is_empty());
}

#[test]
fn it_goes_elsewhere_than_the_auction_window_would_let_it() {
    // Its corner is where the auction window is.
    let mut a = near_limit_old();
    a.arrange(Layout::docked(Area::tabs(vec![Pane::new(
        PaneKind::Brent,
        1,
    )])));
    play(&mut a.session, SimTime::from_hms(8, 44, 0), false);
    a.session.submit("x1").unwrap();
    let mut h = card(a, [1100.0, 520.0]);
    let before = rect(&h);
    play(
        &mut h.state_mut().session,
        SimTime::from_hms(8, 46, 0),
        false,
    );
    h.run_steps(8);
    let auction = place_of(&h, "AUCTION");
    assert!(
        over(before, auction),
        "the window is not where the card was"
    );
    let after = rect(&h);
    assert!(!over(after, auction), "{after:?} {auction:?}");
}

#[test]
fn a_tip_about_an_auction_is_beside_its_window() {
    let mut a = near_limit_old();
    a.tips.silenced.remove("enchere.taille");
    a.tips.silenced.insert("limite.dv01".into());
    play(&mut a.session, SimTime::from_hms(8, 46, 0), false);
    a.session.submit("x1").unwrap();
    let mut h = card(a, [1920.0, 1080.0]);
    h.run_steps(4);
    assert_eq!(h.state().tip.tip(), Some("enchere.taille"));
    let (c, auction) = (rect(&h), place_of(&h, "AUCTION"));
    assert!(!over(c, auction));
    let gap = (auction.left() - c.right())
        .max(c.top() - auction.bottom())
        .max(auction.top() - c.bottom());
    assert!(gap < 12.0, "{c:?} {auction:?}");
}

#[test]
fn it_never_has_the_keyboard() {
    let mut h = card(near_limit(), SIZE);
    rect(&h);
    type_text(&mut h, "bid 10y ");
    assert_eq!(h.state().bar.input, "bid 10y ");
    click(&mut h, "pourquoi");
    type_text(&mut h, "200 ");
    assert_eq!(h.state().bar.input, "bid 10y 200 ");
    assert!(shows(&h, "La marge sous la limite"));
    // Neither Tab nor the other keys go to it.
    for key in [Key::Tab, Key::Tab, Key::Space] {
        h.key_press(key);
        h.run_steps(2);
    }
    assert!(h.state().tip.rect().is_some(), "not pressed by the keys");
    let button = h.get_by_label("compris");
    assert!(!button.is_focused());
    click(&mut h, "compris");
    type_text(&mut h, "10");
    assert!(
        h.state().bar.input.starts_with("bid 10y 200"),
        "{}",
        h.state().bar.input
    );
    assert!(h.state().bar.input.ends_with("10"));
    press(&mut h, Key::Escape);
    type_line(&mut h, "bid 10y 190 10");
    assert!(!h.state().bar.message.as_ref().unwrap().1);
}

#[test]
fn what_it_does_not_cover_takes_its_clicks() {
    let mut h = card(near_limit(), SIZE);
    let c = rect(&h);
    for label in ["Settings", "Panels"] {
        let r = place_of(&h, label);
        assert!(!over(c, r));
    }
    // A point right outside each edge of the card does not belong to it.
    let ctx = h.ctx.clone();
    let tip = egui::Id::unique("tip");
    let at = |p: Pos2| ctx.layer_id_at(p).map(|l| l.id);
    assert_eq!(at(c.center()), Some(tip));
    for p in [
        Pos2::new(c.left() - 3.0, c.center().y),
        Pos2::new(c.right() + 3.0, c.center().y),
        Pos2::new(c.center().x, c.top() - 3.0),
        Pos2::new(c.center().x, c.bottom() + 3.0),
    ] {
        assert_ne!(at(p), Some(tip), "{p:?} of {c:?}");
    }
    // A press that began elsewhere does not answer it.
    let ok = place_of(&h, "compris").center();
    let out = Pos2::new(c.left() - 20.0, c.center().y);
    for (pos, pressed) in [(out, true), (ok, false)] {
        h.event(Event::PointerMoved(pos));
        h.event(Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(2);
    }
    assert!(h.state().tip.rect().is_some());
}

#[test]
fn got_it_closes_it_until_its_situation_comes_again() {
    let mut h = card(near_limit(), SIZE);
    click(&mut h, "compris");
    assert!(h.state().tip.rect().is_none() && !shows(&h, "Piège"));
    assert_eq!(h.state().tips.show, Show::All);
    assert!(!h.state().tips.silenced.contains("limite.dv01"));
}

#[test]
fn never_again_is_taken_back_in_the_settings() {
    let mut h = card(near_limit(), SIZE);
    click(&mut h, "plus jamais");
    assert!(h.state().tips.silenced.contains("limite.dv01"));
    assert!(
        h.state()
            .bar
            .message
            .as_ref()
            .unwrap()
            .0
            .contains("ASTUCES")
    );
    h.run_steps(5);
    assert!(h.state().tip.rect().is_none());
    // Alone in the list, so in sight.
    h.state_mut().tips.silenced.retain(|id| id == "limite.dv01");
    click(&mut h, "Settings");
    click(&mut h, "ASTUCES");
    click(&mut h, "remettre Près d'une limite");
    assert!(!h.state().tips.silenced.contains("limite.dv01"));
}

#[test]
fn all_off_then_on_again_then_only_the_serious_ones() {
    let mut h = card(near_limit(), SIZE);
    click(&mut h, "tout couper");
    assert_eq!(h.state().tips.show, Show::Off);
    h.run_steps(5);
    assert!(h.state().tip.rect().is_none());
    click(&mut h, "Settings");
    click(&mut h, "ASTUCES");
    click(&mut h, "les sérieuses");
    assert_eq!(h.state().tips.show, Show::Serious);
    click(&mut h, "aucune");
    assert_eq!(h.state().tips.show, Show::Off);
    click(&mut h, "toutes");
    assert_eq!(h.state().tips.show, Show::All);
}

#[test]
fn only_the_serious_ones_leaves_the_others_out() {
    let mut a = near_limit();
    a.tips.silenced.clear();
    a.tips.show = Show::Serious;
    let mut h = card(a, SIZE);
    let mut seen = std::collections::BTreeSet::new();
    let end = SimTime::from_hms(11, 10, 0);
    while h.state().session.sim().time() < end {
        pass(&mut h.state_mut().session, 10);
        h.run_steps(1);
        if let Some(id) = h.state().tip.tip() {
            seen.insert(id);
            h.state_mut().session.with_tutor(|t, _| t.dismiss());
        }
    }
    let serious = |id: &str| infl_guide::tip_named(id).unwrap().priority >= infl_guide::SERIOUS;
    assert!(
        !seen.is_empty() && seen.iter().all(|id| serious(id)),
        "{seen:?}"
    );
}

#[test]
fn why_opens_the_explanation_and_closes_it() {
    let mut h = card(near_limit(), SIZE);
    let why = "La marge sous la limite";
    assert!(!shows(&h, why));
    let small = rect(&h).height();
    click(&mut h, "pourquoi");
    h.run_steps(4);
    assert!(shows(&h, why));
    // Nothing of the documents of the repository.
    assert!(!shows(&h, "150k EUR/bp per bucket") && !shows(&h, "simplification"));
    assert!(shows(&h, "Méthode"));
    assert!(rect(&h).height() > small);
    assert_clear(&h, SIZE, "why");
    click(&mut h, "pourquoi");
    h.run_steps(4);
    assert!(!shows(&h, why));
}

#[test]
fn its_text_stays_as_it_came() {
    let mut h = card(near_limit(), SIZE);
    let of = |h: &Desk| -> Vec<String> {
        let c = rect(h);
        let all = texts(h)
            .into_iter()
            .filter(|(_, at, _)| c.contains_rect(*at));
        all.map(|(t, _, _)| t).collect()
    };
    let before = of(&h);
    assert!(before.iter().any(|t| t.contains("08:")), "{before:?}");
    for _ in 0..30 {
        pass(&mut h.state_mut().session, 1);
    }
    h.run_steps(3);
    assert_eq!(of(&h), before);
}

/// `seconds` of the wall go by without the market.
fn look(h: &mut Desk, seconds: f64) {
    h.state_mut().session.submit("pause").unwrap();
    h.run_steps((seconds / STEP) as usize);
    h.state_mut().session.submit("go").unwrap();
    h.run_steps(1);
}

const STEP: f64 = 0.05;

fn slow_card() -> Desk {
    let mut h = Desk::builder()
        .with_size(SIZE)
        .with_step_dt(STEP as f32)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut DeskApp| app.show(ui), near_limit());
    h.run_steps(6);
    h
}

#[test]
fn it_leaves_after_three_minutes_of_market_and_twenty_seconds_in_sight() {
    let there = |h: &Desk| h.state().tip.rect().is_some();
    // Long in the market, short in sight: at ×60 nobody could read it.
    let mut h = slow_card();
    assert!(there(&h));
    pass(&mut h.state_mut().session, 200);
    look(&mut h, 15.0);
    assert!(there(&h));
    look(&mut h, 6.0);
    assert!(!there(&h));
    // Long in sight, short in the market: paused, it waits.
    let mut h = slow_card();
    look(&mut h, 60.0);
    assert!(there(&h));
    pass(&mut h.state_mut().session, 150);
    h.run_steps(2);
    assert!(there(&h));
    pass(&mut h.state_mut().session, 40);
    h.run_steps(2);
    assert!(!there(&h));
    // The queue is free: another may come.
    h.state_mut().tips.silenced.clear();
    let up = |h: &Desk| h.state().session.tutor().up();
    assert_eq!(up(&h), None);
    pass(&mut h.state_mut().session, 1_800);
    let mut seen = up(&h);
    for _ in 0..600 {
        h.run_steps(1);
        pass(&mut h.state_mut().session, 10);
        seen = seen.or(up(&h));
    }
    assert!(seen.is_some(), "another one");
}

// On the debrief or before the last seconds of an RFQ, it is not read.
#[test]
fn the_time_out_of_sight_does_not_count() {
    let mut h = slow_card();
    pass(&mut h.state_mut().session, 200);
    h.state_mut().screen = Screen::Debrief;
    look(&mut h, 60.0);
    h.state_mut().screen = Screen::Desk;
    h.run_steps(4);
    assert!(h.state().tip.rect().is_some());
}

#[test]
fn there_is_none_on_the_debrief_nor_after_the_close() {
    let mut h = card(near_limit(), SIZE);
    rect(&h);
    h.state_mut().screen = Screen::Debrief;
    h.run_steps(3);
    assert!(h.state().tip.rect().is_none() && !shows(&h, "Piège"));
    h.state_mut().screen = Screen::Desk;
    h.run_steps(5);
    rect(&h);
    let s = &mut h.state_mut().session;
    play_out(s, false);
    h.run_steps(5);
    assert!(h.state().tip.rect().is_none() && !shows(&h, "Piège"));
    click(&mut h, "debrief");
    h.run_steps(3);
    assert!(h.state().tip.rect().is_none());
}

// ---------- storage ----------

fn stored(a: &DeskApp) -> Store {
    let mut s = Store::default();
    a.store(&mut s);
    s
}

fn back(s: &Store) -> DeskApp {
    DeskApp::restored(open(11, JournalTo::Off), Saved::load(s))
}

#[test]
fn the_settings_persist_with_the_tips_of_other_versions() {
    let mut a = DeskApp::new(open(11, JournalTo::Off), None);
    a.tips.show = Show::Serious;
    a.tips
        .silenced
        .extend(["rfq.cover".to_string(), "telex.lire".to_string()]);
    let s = stored(&a);
    let again = back(&s);
    assert_eq!(again.tips, a.tips);
    assert!(again.bar.message.is_none());
    assert_eq!(stored(&again).0[TIPS_KEY], s.0[TIPS_KEY]);
    // Nothing stored: all of them.
    assert_eq!(back(&Store::default()).tips.show, Show::All);
}

#[test]
fn settings_that_cannot_be_read_are_kept_aside_and_cost_only_themselves() {
    let mut a = DeskApp::new(open(11, JournalTo::Off), None);
    a.prefs.font_size = 17.0;
    let mut s = stored(&a);
    for bad in [
        "{\"show\":\"Whisper\",\"silenced\":[\"rfq.cover\"]}",
        "{\"show\":",
    ] {
        s.set_string(TIPS_KEY, bad.into());
        let again = back(&s);
        assert_eq!(again.tips.show, Show::All);
        assert!((again.prefs.font_size - 17.0).abs() < 1e-6);
        let (text, error) = again.bar.message.clone().unwrap();
        assert!(error && text.contains("tips"), "{text}");
        again.store(&mut s);
        let kept =
            s.0.iter()
                .any(|(k, v)| k.starts_with(TIPS_KEY) && k != TIPS_KEY && v == bad);
        assert!(kept, "{bad}");
    }
}

// ---------- pictures ----------

/// Writes `target/infl-app-tip-*.png`. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test tip_card -- --ignored`.
#[test]
#[ignore]
fn render_tips() {
    let save = |h: &mut Desk, name: &str| {
        let out = root().join(format!("target/infl-app-tip-{name}.png"));
        h.render().expect("wgpu render").save(&out).unwrap();
        println!("wrote {}", out.display());
    };
    let mut h = card(near_limit(), SIZE);
    for (theme, name) in [
        (Theme::Dark, "dark"),
        (Theme::Light, "light"),
        (Theme::HighContrast, "contrast"),
    ] {
        h.state_mut().prefs.theme = theme;
        h.run_steps(4);
        save(&mut h, name);
    }
    h.state_mut().prefs.theme = Theme::Dark;
    click(&mut h, "pourquoi");
    h.run_steps(4);
    save(&mut h, "why");
    click(&mut h, "plus jamais");
    click(&mut h, "Settings");
    click(&mut h, "ASTUCES");
    save(&mut h, "settings");
    for (font, density) in [(10.0, Density::Compact), (22.0, Density::Roomy)] {
        let mut a = near_limit();
        (a.prefs.font_size, a.prefs.density) = (font, density);
        let mut h = card(a, [1280.0, 800.0]);
        save(&mut h, &format!("font-{font}"));
    }
    let mut a = near_limit();
    a.prefs.font_size = 22.0;
    play(&mut a.session, SimTime::from_hms(8, 46, 0), false);
    a.session.submit("x1").unwrap();
    let mut h = card(a, [1280.0, 800.0]);
    save(&mut h, "auction-22");
}
