//! The status line: PnL, stop-loss, unread HoD messages and open RFQs, whatever is on the desk.

mod common;

use common::ui::{Desk, app, click, desk_of, press, type_line};
use common::{open, open_old, play, play_out};
use egui::{Rect, Shape, Vec2};
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::layout::{Layout, Preset};
use infl_app::panels::{PaneKind, eur_k};
use infl_app::session::{JournalTo, Session};
use infl_app::status::{Facts, facts};
use infl_app::view::RfqStatus;
use infl_core::SimTime;

fn played(until: SimTime, trading: bool) -> Session {
    let mut s = open_old(11, JournalTo::Off);
    play(&mut s, until, trading);
    s.submit("x1").unwrap();
    s
}

fn desk_at(session: Session) -> DeskApp {
    let mut a = app();
    a.session = session;
    a
}

/// Stops while an RFQ waits for the player.
fn asked() -> Session {
    let mut s = open(11, JournalTo::Off);
    s.submit("x1").unwrap();
    let mut t = SimTime::from_hms(7, 1, 0);
    while s.sim().player_rfqs().is_empty() {
        play(&mut s, t, false);
        t = t.plus(5 * SimTime::SECOND);
    }
    s.submit("x1").unwrap();
    s
}

#[test]
fn the_facts_are_the_sessions() {
    let s = played(SimTime::from_hms(10, 30, 0), true);
    let f = facts(&s);
    assert_eq!(f.pnl, format!("PnL {}", eur_k(s.pnl())));
    assert_eq!(f.hod, format!("HoD {}", s.view().unacked_hod()));
    assert!(s.view().unacked_hod() > 0);
    let s = asked();
    let now = s.sim().time();
    let open: Vec<i64> = s
        .view()
        .rfqs
        .values()
        .filter(|r| r.status == RfqStatus::Open)
        .map(|r| r.seconds_left(now))
        .collect();
    let left = open.iter().min().unwrap();
    let want = format!("RFQ {} {}:{:02}", open.len(), left / 60, left % 60);
    assert_eq!(facts(&s).rfq, want);
    // Answered or not, none is left after the close.
    let mut s = s;
    play_out(&mut s, false);
    assert_eq!(facts(&s).rfq, "RFQ 0");
}

// A word from the warning ratio on: 80% of 500,000.
#[test]
fn the_stop_loss_has_a_word() {
    let of = |pnl, stopped| Facts::stop_loss(pnl, 500_000.0, 0.8, stopped).0;
    assert_eq!(of(40_000.0, false), "stop-loss 0%");
    assert_eq!(of(-395_000.0, false), "stop-loss 79%");
    assert_eq!(of(-400_000.0, false), "stop-loss 80% WARN");
    assert_eq!(of(-500_000.0, false), "stop-loss 100% BREACH");
    // It lasts the day, whatever the PnL becomes.
    assert_eq!(of(-100_000.0, true), "stop-loss 20% STOPPED OUT");
}

struct Text {
    text: String,
    rect: Rect,
    clip: Rect,
    elided: bool,
}

fn texts(h: &Desk) -> Vec<Text> {
    fn walk(s: &Shape, clip: Rect, out: &mut Vec<Text>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
            Shape::Text(t) => out.push(Text {
                text: t.galley.job.text.clone(),
                rect: t.galley.rect.translate(t.pos.to_vec2()),
                clip,
                elided: t.galley.elided || t.galley.rows.len() > 1,
            }),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in &h.output().shapes {
        walk(&s.shape, s.clip_rect, &mut out);
    }
    out
}

#[track_caller]
fn whole(h: &Desk, size: [f32; 2], what: &str) {
    let f = facts(&h.state().session);
    let window = Rect::from_min_size(egui::Pos2::ZERO, Vec2::from(size));
    let all = texts(h);
    for want in [&f.pnl, &f.stop_loss.0, &f.hod, &f.rfq] {
        // The one at the top: panels may say the same.
        let t = all
            .iter()
            .filter(|t| t.text == *want)
            .min_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
            .unwrap_or_else(|| panic!("{what}: no `{want}`"));
        let inside = window.contains_rect(t.rect) && t.clip.contains_rect(t.rect.shrink(1.0));
        assert!(
            inside && !t.elided,
            "{what}: `{want}` {:?} {:?}",
            t.rect,
            t.clip
        );
        assert!(t.rect.bottom() < 130.0, "{what}: `{want}` {:?}", t.rect);
    }
}

#[test]
fn nothing_of_it_is_cut() {
    // The longest the line gets: an auction, the market slowed down, a large loss.
    let auction = played(SimTime::from_hms(8, 45, 30), true);
    assert!(auction.sim().auction().is_some());
    let mut h = desk_of(desk_at(auction), [1280.0, 800.0]);
    type_line(&mut h, "x60");
    type_line(&mut h, "pause");
    let sizes = [[1280.0, 800.0], [1600.0, 950.0]];
    for size in sizes {
        h.set_size(Vec2::from(size));
        for font in [10.0, 13.0, 22.0] {
            h.state_mut().prefs.font_size = font;
            for p in Preset::ALL {
                h.state_mut().switch_workspace(p.name());
                h.run_steps(3);
                whole(&h, size, &format!("{size:?} {font} {}", p.name()));
            }
        }
    }
    // With an RFQ and its countdown; and without a single panel.
    let mut a = desk_at(asked());
    a.prefs.font_size = 22.0;
    a.arrange(Layout::default());
    let h = desk_of(a, [1280.0, 800.0]);
    assert!(facts(&h.state().session).rfq.contains(':'));
    whole(&h, [1280.0, 800.0], "no panel");
    // And after the close, with the debrief button, and on the debrief.
    let mut s = open(11, JournalTo::Off);
    play_out(&mut s, false);
    let mut a = desk_at(s);
    a.prefs.font_size = 22.0;
    let mut h = desk_of(a, [1280.0, 800.0]);
    whole(&h, [1280.0, 800.0], "closed");
    click(&mut h, "debrief");
    whole(&h, [1280.0, 800.0], "debrief");
}

fn hod_in_front(h: &Desk) -> bool {
    h.query_by_label("ack (or type `ack`)").is_some()
}

fn hod_panels(h: &Desk) -> usize {
    let tabs = h.state().dock.iter_all_tabs();
    tabs.filter(|(_, p)| p.kind == PaneKind::Hod).count()
}

fn warned() -> Desk {
    let a = desk_at(played(SimTime::from_hms(10, 30, 0), true));
    desk_of(a, [1600.0, 950.0])
}

#[test]
fn a_click_on_the_messages_opens_the_chat() {
    // Closed: a new one.
    let mut h = warned();
    h.state_mut().switch_workspace("Broker");
    h.run_steps(3);
    assert!(hod_panels(&h) == 0 && !hod_in_front(&h));
    let hod = facts(&h.state().session).hod;
    click(&mut h, &hod);
    assert!(hod_in_front(&h) && hod_panels(&h) == 1);
    // Behind another tab: brought to the front, not doubled.
    h.state_mut().open(PaneKind::Pnl);
    h.run_steps(2);
    assert!(!hod_in_front(&h));
    click(&mut h, &hod);
    assert!(hod_in_front(&h) && hod_panels(&h) == 1);
    // What was being typed stays, and the keyboard is the bar's.
    h.state_mut().bar.set("bid 10y ".into());
    click(&mut h, &hod);
    common::ui::type_text(&mut h, "2");
    assert_eq!(h.state().bar.input, "bid 10y 2");
    press(&mut h, egui::Key::Escape);
    // In its own window: that one, called to the front.
    let id = h
        .state()
        .dock
        .iter_all_tabs()
        .find(|(_, p)| p.kind == PaneKind::Hod)
        .map(|(_, p)| p.id)
        .unwrap();
    h.state_mut().detach(id);
    h.run_steps(2);
    let ctx = h.ctx.clone();
    h.state_mut().show_hod(&ctx);
    assert_eq!(hod_panels(&h), 0);
    assert_eq!(h.state().windows.list().len(), 1);
}

#[test]
fn acknowledged_messages_are_not_counted() {
    let mut h = warned();
    type_line(&mut h, "ack");
    h.get_by_label("HoD 0");
}

/// The title of a scenario tells the prints of its day: it waits for the close.
#[test]
fn the_title_of_the_day_waits_for_the_close() {
    let seen = |s: Session, title: &str| {
        let mut h = desk_of(desk_at(s), [1600.0, 950.0]);
        h.run_steps(3);
        let head: String = title.chars().take(12).collect();
        texts(&h).iter().any(|t| t.text.contains(&head))
    };
    let s = played(SimTime::from_hms(9, 0, 0), false);
    let title = s.scenario().title.clone();
    assert!(!seen(s, &title));
    let mut s = open(11, JournalTo::Off);
    play_out(&mut s, false);
    assert!(s.is_over());
    assert!(seen(s, &title));
}
