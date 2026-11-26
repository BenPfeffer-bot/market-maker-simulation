//! A headless desk.

use egui::{Event, Key, Shape};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::session::JournalTo;
use infl_core::SimTime;

use super::{open, open_old, play};

pub type Desk = Harness<'static, DeskApp>;

pub const DEFAULT: [f32; 2] = [1600.0, 950.0];

/// Seed 11 just after 08:00, running at ×1.
pub fn app() -> DeskApp {
    app_to(JournalTo::Off)
}

pub fn app_to(journal: JournalTo) -> DeskApp {
    started(open(11, journal))
}

/// The same with the four old auctions.
pub fn old_app_to(journal: JournalTo) -> DeskApp {
    started(open_old(11, journal))
}

fn started(mut s: infl_app::session::Session) -> DeskApp {
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x1").unwrap();
    DeskApp::new(s, None)
}

pub fn desk() -> Desk {
    desk_of(app(), DEFAULT)
}

/// Frames too short for a step of the market, so that prices hold still.
pub fn desk_of(app: DeskApp, size: [f32; 2]) -> Desk {
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.001)
        // egui_dock 0.22 splitters carry no accessible name (upstream); our widgets do.
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut DeskApp| app.show(ui), app);
    h.run_steps(2);
    h
}

pub fn shows(h: &Desk, label: &str) -> bool {
    h.query_all_by_label_contains(label).next().is_some()
}

#[track_caller]
pub fn click(h: &mut Desk, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

pub fn type_text(h: &mut Desk, text: &str) {
    h.event(Event::Text(text.into()));
    h.step();
}

pub fn press(h: &mut Desk, key: Key) {
    h.key_press(key);
    h.run_steps(2);
}

pub fn type_line(h: &mut Desk, line: &str) {
    type_text(h, line);
    press(h, Key::Enter);
}

/// Every text painted.
pub fn painted(h: &Desk) -> Vec<String> {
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
