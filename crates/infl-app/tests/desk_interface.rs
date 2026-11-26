//! The whole interface: a session played while the desk is rearranged replays; pictures of the
//! built-in workspaces.

mod common;

use common::ui::{Desk, app_to, click, desk_of, old_app_to, press, type_line};
use common::{assert_replays, play, root};
use egui::Key;
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::layout::Preset;
use infl_app::panels::PaneKind;
use infl_app::prefs::{Density, Theme, UpDown};
use infl_app::session::JournalTo;
use infl_core::SimTime;

fn run_to(h: &mut Desk, t: SimTime) {
    let s = &mut h.state_mut().session;
    play(s, t, false);
    s.submit("x1").unwrap();
    h.run_steps(2);
}

// Nothing of the arrangement reaches the sim. The journal is left in
// `target/infl-app-desk-interface.jsonl`, for `infl-cli replay`.
#[test]
fn a_session_played_while_the_desk_is_rearranged_replays() {
    let path = root().join("target/infl-app-desk-interface.jsonl");
    let mut h = desk_of(old_app_to(JournalTo::At(path)), [1600.0, 950.0]);
    let mut sent = 0;
    let mut send = |h: &mut Desk, line: &str| {
        type_line(h, line);
        let (text, error) = h.state().bar.message.clone().unwrap();
        assert!(!error, "{text}");
        sent += 1;
    };
    send(&mut h, "lift 10y 25");
    for kind in PaneKind::all() {
        h.state_mut().open(kind);
        h.run_steps(2);
    }
    let ids: Vec<u32> = h.state().dock.iter_all_tabs().map(|(_, p)| p.id).collect();
    for id in &ids {
        h.state_mut().detach(*id);
        h.run_steps(1);
    }
    assert_eq!(h.state().windows.list().len(), ids.len());
    send(&mut h, "hit 5s10s 10");
    run_to(&mut h, SimTime::from_hms(8, 40, 0));
    for id in &ids[..5] {
        h.state_mut().attach(*id);
        h.run_steps(1);
    }
    h.state_mut().attach_all();
    for id in &ids[5..9] {
        h.state_mut().duplicate(*id);
        h.state_mut().close(*id);
        h.run_steps(1);
    }
    send(&mut h, "bid 5y 150 25");
    h.state_mut().save_workspace_as("Mine").unwrap();
    for p in Preset::ALL {
        h.state_mut().switch_workspace(p.name());
        h.run_steps(2);
    }
    h.state_mut().switch_workspace("Broker");
    h.run_steps(2);
    // From the grid of the Broker workspace, by a click and Enter.
    h.get_by_label_contains("30y offer ").click();
    h.run_steps(2);
    press(&mut h, Key::Enter);
    sent += 1;
    let prefs = &mut h.state_mut().prefs;
    (prefs.theme, prefs.font_size) = (Theme::Light, 18.0);
    prefs.up_down = UpDown::BlueOrange;
    prefs.density = Density::Roomy;
    // An auction comes and goes.
    run_to(&mut h, SimTime::from_hms(8, 46, 0));
    assert!(h.state().session.sim().auction().is_some());
    h.state_mut().switch_workspace("Mine");
    run_to(&mut h, SimTime::from_hms(9, 0, 0));
    type_line(&mut h, "cxl all");
    sent += 1;
    let (jpath, hash) = h.state_mut().session.finish().unwrap();
    assert_eq!(assert_replays(&jpath, hash), sent);
}

/// 10:30 of a trading morning.
fn morning() -> DeskApp {
    let mut a = app_to(JournalTo::Off);
    play(&mut a.session, SimTime::from_hms(10, 30, 0), true);
    for line in [
        "lift 10y 25",
        "hit 5y 50",
        "lift 5s10s 10",
        "bid 10y 205 25",
        "offer 5s10s 20 10",
    ] {
        let _ = a.session.submit(line);
    }
    a.session.submit("x1").unwrap();
    a
}

/// Writes `target/infl-app-desk-<workspace>-<theme>.png`, the settings and a small window in a
/// large font. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test desk_interface -- --ignored`.
#[test]
#[ignore]
fn render_workspaces() {
    let save = |h: &mut Desk, name: &str| {
        let out = root().join(format!("target/infl-app-desk-{name}.png"));
        h.render().expect("wgpu render").save(&out).unwrap();
        println!("wrote {}", out.display());
    };
    let mut h = desk_of(morning(), [1600.0, 950.0]);
    for (theme, name) in [
        (Theme::Dark, "dark"),
        (Theme::Light, "light"),
        (Theme::HighContrast, "contrast"),
    ] {
        h.state_mut().prefs.theme = theme;
        for (workspace, file) in [
            ("Risk", "risk"),
            ("Broker", "broker"),
            ("Market making", "market-making"),
        ] {
            h.state_mut().switch_workspace(workspace);
            h.run_steps(4);
            save(&mut h, &format!("{file}-{name}"));
        }
    }
    h.state_mut().prefs.theme = Theme::Dark;
    click(&mut h, "Settings");
    for tab in ["WORKSPACES", "APPEARANCE", "SHORTCUTS"] {
        click(&mut h, tab);
        save(&mut h, &format!("settings-{}", tab.to_lowercase()));
    }
    let mut a = morning();
    a.prefs.font_size = 22.0;
    let mut h = desk_of(a, [1280.0, 800.0]);
    h.run_steps(3);
    save(&mut h, "font-22");
}
