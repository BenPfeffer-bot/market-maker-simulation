//! Headless egui smoke test: the whole desk renders, the command bar drives the sim,
//! the layout round-trips through serde, and the journal of the UI session replays.

mod common;

use std::path::PathBuf;

use common::{assert_replays, open, root};
use egui::{Event, Key};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::layout::Layout;
use infl_app::panels::eur_k;
use infl_app::session::JournalTo;
use infl_core::{Instrument, SimTime, Tenor};

fn harness(journal: JournalTo) -> Harness<'static, DeskApp> {
    let session = open(11, journal);
    let app = DeskApp::new(session, None);
    let mut h = Harness::builder()
        .with_size([1600.0, 950.0])
        .with_step_dt(0.25)
        // egui_dock 0.22 splitters carry no accessible name (upstream); our widgets do.
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut DeskApp| app.show(ui), app);
    DeskApp::setup_style(&h.ctx);
    h.step();
    h
}

fn type_line(h: &mut Harness<'static, DeskApp>, line: &str) {
    h.event(Event::Text(line.into()));
    h.step();
    h.key_press(Key::Enter);
    h.step();
}

#[test]
fn desk_renders_and_trades_from_the_command_bar() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ui_smoke.jsonl");
    let mut h = harness(JournalTo::At(path));

    for title in [
        "RUNS / CURVE",
        "IDB 10y",
        "BLOTTER",
        "RISK",
        "PnL",
        "SQUAWK",
        "HoD CHAT",
        "MACRO",
        "BRENT",
    ] {
        assert!(
            h.query_all_by_label_contains(title).next().is_some(),
            "panel `{title}` missing"
        );
    }
    h.get_by_label("LIVE");
    h.get_by_label("×1");

    type_line(&mut h, "x10");
    assert_eq!(h.state().session.pacer().accel(), 10);
    h.get_by_label("×10");
    assert_eq!(h.state().bar.input, "", "submitted line is cleared");

    let t0 = h.state().session.sim().time();
    h.run_steps(8); // 2 s of wall time at ×10
    let dt = h.state().session.sim().time().0 - t0.0;
    assert!(
        (19 * SimTime::SECOND..=21 * SimTime::SECOND).contains(&dt),
        "×10 released {dt} ms for 2 s"
    );

    type_line(&mut h, "lift 10y 25");
    assert_eq!(
        h.state()
            .session
            .sim()
            .player_book()
            .position(Instrument::HicpZc(Tenor::years(10).unwrap())),
        25
    );
    // The PnL panel shows what closing it would leave, in thousands.
    h.run_steps(8);
    let sim = h.state().session.sim();
    let (pnl, exit) = (sim.player_pnl(), sim.player_exit_pnl());
    assert!(exit < pnl - 2_000.0, "{exit} vs {pnl}");
    h.get_by_label(&format!("exit {} (touch, less own impact)", eur_k(exit)));
    // The broker calls the player's lift on the squawk.
    h.get_by_label_contains("levé 10y 2");
    h.get_by_label_contains(", 25 mio, le vendeur a encore du volume ?");

    // Bad input stays in the bar with an error; nothing reaches the sim.
    type_line(&mut h, "lift 10y -3");
    assert_eq!(h.state().bar.input, "lift 10y -3");
    assert!(h.state().bar.message.as_ref().unwrap().1);
    h.key_press(Key::Escape);
    h.step();
    assert_eq!(h.state().bar.input, "");

    // Space on an empty bar pauses; time stops; trading is refused.
    h.key_press(Key::Space);
    h.step();
    h.get_by_label("PAUSED");
    assert_eq!(h.state().bar.input, "", "space did not leak into the bar");
    let t = h.state().session.sim().time();
    h.run_steps(8);
    assert_eq!(h.state().session.sim().time(), t);
    type_line(&mut h, "hit 10y 25");
    assert!(h.state().bar.message.as_ref().unwrap().0.contains("paused"));
    h.key_press(Key::Escape); // the refused line is kept for editing; clear it
    h.step();
    type_line(&mut h, "go");
    h.run_steps(4);
    h.get_by_label("LIVE");

    // History recall puts the cursor at the end: typing appends.
    h.key_press(Key::ArrowUp);
    h.step();
    h.event(Event::Text("x".into()));
    h.step();
    assert_eq!(h.state().bar.input, "gox");
    h.key_press(Key::Escape);
    h.step();

    // Layout round-trips (what eframe persists between runs).
    let layout = h.state().layout();
    let json = serde_json::to_string(&layout).unwrap();
    let back: Layout = serde_json::from_str(&json).unwrap();
    assert_eq!(back, layout);

    // The UI session's journal replays to the identical stream.
    let (jpath, hash) = h.state_mut().session.finish().unwrap();
    assert_eq!(
        assert_replays(&jpath, hash),
        1,
        "only `lift 10y 25` reached the sim"
    );
}

/// Renders the default layout mid-morning to `target/infl-app-default-layout.png`
/// (wgpu, headless) and leaves the session journal at `target/infl-app-demo.jsonl`
/// for `infl-cli replay`. Ignored by default: needs a GPU adapter.
/// Run: `cargo test -p infl-app --test smoke -- --ignored render_default_layout`.
#[test]
#[ignore]
fn render_default_layout() {
    let journal = root().join("target/infl-app-demo.jsonl");
    let mut h = harness(JournalTo::At(journal));
    type_line(&mut h, "x60");
    // ~1h15 of sim time at ×60 (0.25 s steps = 15 s each): 10:00 → about 10:52.
    for _ in 0..300 {
        h.step();
    }
    // Quote the open RFQs at the IDB mid, then show a two-way inside the 10y market.
    let open: Vec<(u64, String)> = {
        let s = &h.state().session;
        s.view()
            .rfqs
            .values()
            .filter(|r| r.status == infl_app::view::RfqStatus::Open)
            .filter_map(|r| {
                let i = s.sim().pillar_of(r.instr)?;
                let mid = s.sim().order_book(i).mid_bp8()?;
                Some((r.id, infl_core::Bp8(mid.round() as i64).to_bp_string()))
            })
            .collect()
    };
    for (id, px) in open {
        type_line(&mut h, &format!("q {id} {px}"));
    }
    type_line(&mut h, "lift 5y 25");
    type_line(&mut h, "10y 209.5/211.5 25");
    h.run_steps(20);
    type_line(&mut h, "pause");
    let img = h.render().expect("wgpu render");
    let out = root().join("target/infl-app-default-layout.png");
    img.save(&out).unwrap();
    println!("wrote {}", out.display());
    let (j, hash) = h.state_mut().session.finish().unwrap();
    println!("journal {} hash {hash:016x}", j.display());
}
