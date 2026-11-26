//! Headless smoke of the runs, curve and spreads panels, at the default and a narrow size.

mod common;

use common::{open, root};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::session::JournalTo;

fn harness(size: [f32; 2]) -> Harness<'static, DeskApp> {
    let app = DeskApp::new(open(11, JournalTo::Off), None);
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.25)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut DeskApp| app.show(ui), app);
    DeskApp::setup_style(&h.ctx);
    h.state_mut().session.submit("x60").unwrap();
    h.run_steps(40);
    h
}

#[test]
fn runs_and_spreads_render() {
    let h = harness([1600.0, 950.0]);
    h.get_by_label("curve chart");
    h.get_by_label_contains("implied by outrights");
    for name in [
        "2s5s",
        "5s10s",
        "10s30s",
        "2s10s",
        "5s30s",
        "10s20s",
        "20s30s",
        "2s5s10s",
        "5s10s30s",
        "1Y1Y FWD",
        "2Y3Y FWD",
        "5Y5Y FWD",
        "10Y10Y FWD",
        "5Y10Y FWD",
        "10Y20Y FWD",
    ] {
        h.get_by_label(name);
    }
}

#[test]
fn a_narrow_desk_renders() {
    let mut h = harness([700.0, 420.0]);
    h.run_steps(4);
    h.get_by_label("curve chart");
}

/// Writes `target/infl-app-runs-narrow.png`. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test runs_spreads -- --ignored`.
#[test]
#[ignore]
fn render_narrow() {
    let mut h = harness([900.0, 600.0]);
    let img = h.render().expect("wgpu render");
    img.save(root().join("target/infl-app-runs-narrow.png"))
        .unwrap();
}
