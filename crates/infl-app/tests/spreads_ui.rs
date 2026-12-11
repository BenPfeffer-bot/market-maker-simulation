//! Headless tests of the spreads on the desk: the broker's screen beside the implied prices,
//! orders by clicks and by commands, depth, blotter, squawk, and what must never be painted.

mod common;

use common::{assert_replays, open_old, play, root, tmp};
use egui::{Event as Input, Key, Shape};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::layout::Layout;
use infl_app::panels::PaneKind;
use infl_app::session::JournalTo;
use infl_core::{Bp8, Event, Instrument, Party, Side, SimTime, SpreadId, Tenor, spread_px_text};

type Desk = Harness<'static, DeskApp>;

const DEFAULT: [f32; 2] = [1600.0, 950.0];
const NARROW: [f32; 2] = [900.0, 600.0];

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

fn id(s: &str) -> SpreadId {
    s.parse().unwrap()
}

/// Seed 11 just after 08:00, paused between two steps so that prices hold still; `pause`
/// refuses trades, so it runs at ×1 with frames too short for a step.
fn desk(size: [f32; 2], journal: JournalTo) -> Desk {
    let mut s = open_old(11, journal);
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x1").unwrap();
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.001)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut DeskApp| app.show(ui), DeskApp::new(s, None));
    DeskApp::setup_style(&h.ctx);
    h.step();
    h.step();
    h
}

fn enter(h: &mut Desk) {
    h.key_press(Key::Enter);
    h.step();
    h.step();
}

fn type_line(h: &mut Desk, line: &str) {
    h.event(Input::Text(line.into()));
    h.step();
    enter(h);
}

fn escape(h: &mut Desk) {
    h.key_press(Key::Escape);
    h.step();
}

#[track_caller]
fn click(h: &mut Desk, label: &str) {
    h.get_by_label_contains(label).click();
    h.step();
    h.step();
}

#[track_caller]
fn click_exact(h: &mut Desk, label: &str) {
    h.get_by_label(label).click();
    h.step();
    h.step();
}

/// A short blotter scrolls as a whole (`panels::blotter`): scrolls it, as the player would,
/// until `label` is drawn.
fn reach(h: &mut Desk, label: &str) {
    for _ in 0..5 {
        if shows(h, label) {
            return;
        }
        h.get_by_label_contains("my trades (").scroll_down();
        h.run_steps(10);
    }
    assert!(
        shows(h, label),
        "{label} out of reach of the blotter's scroll"
    );
}

fn shows(h: &Desk, label: &str) -> bool {
    h.query_all_by_label_contains(label).next().is_some()
}

fn sim(h: &Desk) -> &infl_sim::Sim<infl_data::ReplaySource> {
    h.state().session.sim()
}

fn input(h: &Desk) -> &str {
    &h.state().bar.input
}

fn position(h: &Desk, years: u32) -> i64 {
    sim(h).player_book().position(zc(years))
}

fn best(h: &Desk, s: &str, side: Side) -> (Bp8, i64) {
    sim(h).spread_book(id(s)).unwrap().best(side).unwrap()
}

/// A price as the panels show it: signed decimal bp, in thousandths.
fn shown(px: Bp8) -> String {
    format!("{:+.3}", px.as_bp())
}

/// Every text painted on the desk.
fn painted(h: &Desk) -> Vec<String> {
    fn walk(s: &Shape, out: &mut Vec<String>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            Shape::Text(t) => out.push(t.galley.job.text.clone()),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in &h.output().shapes {
        walk(&s.shape, &mut out);
    }
    out
}

#[test]
fn listed_spreads_show_the_brokers_screen_beside_the_implied_price() {
    let h = desk(DEFAULT, JournalTo::Off);
    for s in ["2s5s", "2s10s", "5s10s", "10s30s"] {
        for (side, name) in [(Side::Buy, "bid"), (Side::Sell, "offer")] {
            let (px, _) = best(&h, s, side);
            h.get_by_label(&format!("{s} {name} {}", shown(px)));
        }
        let texts = painted(&h);
        let (bid, offer) = sim(&h).implied_spread(id(s), |_| true);
        for px in [bid.unwrap(), offer.unwrap()] {
            let want = shown(px);
            assert!(texts.iter().any(|t| t.trim() == want), "{s} implied {want}");
        }
        // Once: not in the implied section as well.
        h.get_by_label(s);
    }
    // The broker does not quote these.
    for s in ["5s30s", "10s20s", "20s30s", "2s5s10s", "5Y5Y FWD"] {
        h.get_by_label(s);
        assert!(!shows(&h, &format!("{s} bid")));
    }
}

#[test]
fn a_click_on_a_price_prepares_the_trade_and_enter_does_it() {
    let mut h = desk(DEFAULT, JournalTo::Off);
    let (_, mm) = best(&h, "5s10s", Side::Sell);
    click(&mut h, "5s10s offer ");
    assert_eq!(input(&h), format!("lift 5s10s {mm}"));
    assert_eq!(position(&h, 10), 0, "a click never trades");
    enter(&mut h);
    assert_eq!(position(&h, 10), mm);
    assert!(position(&h, 5) < 0);

    let (_, mm) = best(&h, "10s30s", Side::Buy);
    click(&mut h, "10s30s bid ");
    assert_eq!(input(&h), format!("hit 10s30s {mm}"));
    enter(&mut h);
    assert_eq!(position(&h, 30), -mm);
}

// The player's own price, alone at the top, cannot be traded: lifting would go to the next.
#[test]
fn the_players_own_top_is_marked_and_not_a_price_to_trade() {
    let mut h = desk(DEFAULT, JournalTo::Off);
    let (bid, _) = best(&h, "5s10s", Side::Buy);
    let mine = Bp8(bid.0 + 1);
    assert!(mine < best(&h, "5s10s", Side::Sell).0);
    type_line(&mut h, &format!("bid 5s10s {} 5", spread_px_text(mine)));
    h.get_by_label("5s10s*");
    click(&mut h, &format!("5s10s bid {}", shown(mine)));
    assert_eq!(input(&h), "");
    type_line(&mut h, "cxl all");
    h.get_by_label("5s10s");
    // With others at the same price, only their size can be traded.
    let (bid, mm) = best(&h, "5s10s", Side::Buy);
    type_line(&mut h, &format!("bid 5s10s {} 5", spread_px_text(bid)));
    assert_eq!(best(&h, "5s10s", Side::Buy), (bid, mm + 5));
    click(&mut h, "5s10s bid ");
    assert_eq!(input(&h), format!("hit 5s10s {mm}"));
}

fn idb_index(h: &Desk) -> usize {
    let mut tabs = h.state().dock.iter_all_tabs();
    tabs.find_map(|(_, p)| match p.kind {
        PaneKind::Idb { pillar } => Some(pillar),
        _ => None,
    })
    .unwrap()
}

#[test]
fn a_click_on_the_name_opens_the_depth_where_orders_are_posted_and_pulled() {
    let mut h = desk(DEFAULT, JournalTo::Off);
    h.get_by_label_contains("IDB 10y");
    click_exact(&mut h, "5s10s");
    assert!(shows(&h, "IDB 5s10s"));
    let book = sim(&h).spread_book(id("5s10s")).unwrap().clone();
    for side in [Side::Buy, Side::Sell] {
        for (px, _) in book.levels(side).into_iter().take(5) {
            assert!(shows(&h, &shown(px)), "{}", shown(px));
        }
    }
    // The buttons join the others' best, in the default clip.
    let touch = book.touch_excluding(Party::Player).unwrap();
    for (button, px) in [("post bid", touch.0), ("post offer", touch.1)] {
        click(&mut h, button);
        let verb = button.split_once(' ').unwrap().1;
        assert_eq!(input(&h), format!("{verb} 5s10s {} 25", spread_px_text(px)));
        enter(&mut h);
    }
    let orders = sim(&h).player_spread_orders();
    assert_eq!(orders.len(), 2);
    h.get_by_label("your orders");
    for (_, o) in &orders {
        let text = format!("#{} {} {} 25", o.id, o.side, shown(o.px));
        click(&mut h, &text);
        assert_eq!(input(&h), format!("cxl {}", o.id));
        enter(&mut h);
    }
    assert!(sim(&h).player_spread_orders().is_empty());
    assert!(h.query_by_label("your orders").is_none());
    // Its own tape.
    type_line(&mut h, "lift 5s10s 5");
    let px = shown(best_trade(&h));
    assert!(
        shows(&h, &format!("lifted {px} 5")),
        "{px} {:?}",
        painted(&h)
    );
    // The layout saved with a spread on the IDB panel opens on it again.
    assert!(idb_index(&h) >= sim(&h).pillars().len());
    let layout = h.state().layout();
    let json = serde_json::to_string(&layout).unwrap();
    let back: Layout = serde_json::from_str(&json).unwrap();
    assert_eq!(back, layout);
    // Back to an outright with the combo.
    h.get_by_role(egui::accesskit::Role::ComboBox).click();
    h.step();
    h.step();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "2y")
        .click();
    h.step();
    h.step();
    assert!(shows(&h, "IDB 2y"));
}

/// The price of the last package.
fn best_trade(h: &Desk) -> Bp8 {
    let t = sim(h).player_book().trades();
    Bp8(t[t.len() - 1].px.0 - t[t.len() - 2].px.0)
}

#[test]
fn the_blotter_shows_a_package_as_one_line_and_its_legs_on_demand() {
    let mut h = desk(DEFAULT, JournalTo::Off);
    click(&mut h, "trades (0)");
    assert!(shows(&h, "no trades"));
    type_line(&mut h, "lift 10y 25");
    type_line(&mut h, "lift 5s10s 10");
    assert!(shows(&h, "trades (2)"));
    let t = sim(&h).player_book().trades().to_vec();
    assert_eq!(t.len(), 3);
    h.get_by_label("BUY 10 5s10s");
    let px = shown(best_trade(&h));
    assert!(shows(&h, &px));
    let short = format!("{} {} {}", t[1].side, t[1].size_mm, t[1].instr);
    assert!(!shows(&h, &short));
    let rows = |h: &Desk| h.query_all_by_label("legs of 5s10s").count();
    assert_eq!(rows(&h), 1, "packages only");
    click(&mut h, "legs of 5s10s");
    h.get_by_label(&short);
    assert!(shows(&h, "BUY 10 10y"));
    click(&mut h, "legs of 5s10s");
    assert!(!shows(&h, &short));
    // Each package opens on its own.
    type_line(&mut h, "yours 10s30s 5");
    click(&mut h, "legs of 10s30s");
    assert!(shows(&h, "SELL 5 30y") && !shows(&h, &short));
    click(&mut h, "legs of 5s10s");
    assert!(shows(&h, "SELL 5 30y") && shows(&h, &short));
    click(&mut h, "legs of 10s30s");
    assert!(!shows(&h, "SELL 5 30y") && shows(&h, &short));
    // Two kinds of trades, counted apart.
    assert!(shows(&h, "trades 1   volume 25mm"));
    assert!(shows(&h, "packages 2   size 15mm"));
    // And back to the RFQs.
    click(&mut h, "RFQs");
    assert!(!shows(&h, "BUY 10 5s10s"));
}

#[test]
fn the_squawk_opens_the_legs_of_a_package() {
    let mut h = desk(DEFAULT, JournalTo::Off);
    type_line(&mut h, "lift 5s10s 10");
    let l = h.state().session.view().squawk.iter();
    let line = l.rev().find(|l| l.legs.is_some()).unwrap().clone();
    let legs = &line.legs.as_ref().unwrap().text;
    assert!(shows(&h, &line.text) && !shows(&h, legs));
    click(&mut h, &line.text);
    assert!(shows(&h, legs));
    click(&mut h, &line.text);
    assert!(!shows(&h, legs));
}

#[test]
fn the_help_and_the_panel_say_how_to_trade() {
    for c in [
        "bid 5s10s 8.5 25",
        "offer 5s10s 8.5 25",
        "5s10s 8.5/9 25",
        "lift 5s10s 25",
        "hit 5s10s 25",
    ] {
        assert!(infl_app::command_bar::HELP.contains(c), "{c}");
        assert!(c.parse::<infl_core::Command>().is_ok(), "{c}");
    }
    let h = desk(DEFAULT, JournalTo::Off);
    assert!(!shows(&h, "not tradable"));
}

/// Words of the agents' intents, and the names only the debrief gives.
fn hidden(h: &Desk) -> Vec<String> {
    let secret = |t: &String| {
        [
            "DLR",
            "fading",
            "better than its legs",
            "INFORMED",
            "RV HF BUY",
            "RV HF SELL",
        ]
        .iter()
        .any(|w| t.contains(w))
    };
    painted(h).into_iter().filter(secret).collect()
}

#[test]
fn a_morning_by_commands_and_clicks_replays_and_paints_no_hidden_state() {
    let path = tmp("spreads_morning.jsonl");
    let mut h = desk(DEFAULT, JournalTo::At(path));
    click_exact(&mut h, "2s10s");
    click(&mut h, "trades (0)");
    let mut sent = 0;
    // 5 s of wall time each; the two more minutes of the 08:45 auction, at ×2, take 12 of them.
    for round in 0..52 {
        // Minutes pass between two rounds.
        h.state_mut().session.submit("x60").unwrap();
        for _ in 0..20 {
            h.state_mut().session.tick(0.25);
        }
        h.state_mut().session.submit("x1").unwrap();
        h.step();
        match round % 4 {
            0 => {
                if shows(&h, "2s10s offer +") || shows(&h, "2s10s offer -") {
                    click(&mut h, "2s10s offer ");
                    if !input(&h).is_empty() {
                        enter(&mut h);
                        sent += 1;
                    }
                }
            }
            1 => {
                click(&mut h, "post bid");
                if input(&h).split_whitespace().count() == 4 {
                    enter(&mut h);
                    sent += 1;
                }
                escape(&mut h);
            }
            2 => {
                type_line(&mut h, "yours 2s10s 10");
                sent += 1;
                escape(&mut h);
            }
            _ => {
                type_line(&mut h, "cxl all");
                sent += 1;
            }
        }
        assert_eq!(hidden(&h), [""; 0], "round {round}");
    }
    let book = sim(&h).player_book();
    assert!(book.trades().len() > 10, "{} legs", book.trades().len());
    assert!(sim(&h).time() > SimTime::from_hms(9, 0, 0));
    let (jpath, hash) = h.state_mut().session.finish().unwrap();
    assert_eq!(assert_replays(&jpath, hash), sent);
    // There was something to hide.
    let j = infl_journal::read(&jpath).unwrap();
    let intents = j
        .events
        .iter()
        .filter(|r| matches!(r.event, Event::AgentIntent { .. }));
    assert!(intents.count() > 5);
}

// On a narrow desk the panel is the first thing to suffer: still whole, by scrolling.
#[test]
fn a_narrow_desk_still_trades_spreads() {
    let mut h = desk(NARROW, JournalTo::Off);
    click(&mut h, "5s10s offer ");
    assert!(input(&h).starts_with("lift 5s10s "));
}

/// Writes `target/infl-app-spreads-<view>-<size>.png`. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test spreads_ui -- --ignored`.
#[test]
#[ignore]
fn render_spreads() {
    for (size, name) in [(DEFAULT, "normal"), (NARROW, "narrow")] {
        let mut h = desk(size, JournalTo::Off);
        click_exact(&mut h, "5s10s");
        let (bid, offer) = {
            let book = sim(&h).spread_book(id("5s10s")).unwrap();
            book.touch_excluding(Party::Player).unwrap()
        };
        for line in [
            "lift 10y 25".to_string(),
            "lift 5s10s 10".into(),
            "yours 10s30s 10".into(),
            format!("bid 5s10s {} 25", spread_px_text(Bp8(bid.0 - 2))),
            format!("offer 5s10s {} 25", spread_px_text(Bp8(offer.0 + 2))),
        ] {
            type_line(&mut h, &line);
        }
        let save = |h: &mut Desk, view: &str| {
            let img = h.render().expect("wgpu render");
            let out = root().join(format!("target/infl-app-spreads-{view}-{name}.png"));
            img.save(&out).unwrap();
            println!("wrote {}", out.display());
        };
        save(&mut h, "desk");
        click(&mut h, "trades (3)");
        reach(&mut h, "legs of 5s10s");
        click(&mut h, "legs of 5s10s");
        reach(&mut h, "legs of 10s30s");
        click(&mut h, "legs of 10s30s");
        click(&mut h, "10s30s DONE with you");
        save(&mut h, "blotter");
    }
}
