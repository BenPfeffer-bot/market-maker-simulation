//! The French lines and the bonds trade only in the terminal: on the desk, which has them off,
//! a line on them is refused like any other, and the session goes on.

mod common;

use common::ui::{desk_of, painted, press, type_line};
use common::{assert_replays, open, play, tmp};
use egui::Key;
use infl_app::app::DeskApp;
use infl_app::session::JournalTo;
use infl_core::{Command, Event, SimTime};

const LINES: [&str; 4] = [
    "lift fr10y 25",
    "lift frea10y 25",
    "lift dbri33 10",
    "lift oatei29be 10",
];

#[test]
fn french_and_bond_lines_are_refused_on_the_desk_and_journaled() {
    let path = tmp("other-markets.jsonl");
    let mut s = open(11, JournalTo::At(path));
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x1").unwrap();
    let mut h = desk_of(DeskApp::new(s, None), common::ui::DEFAULT);
    let mut said = Vec::new();
    for line in LINES {
        assert!(line.parse::<Command>().is_ok(), "{line} parses");
        type_line(&mut h, line);
        h.run_steps(2);
        said.push(painted(&h).join(" "));
        // Kept in the bar to be fixed; Escape clears it, as a player would.
        assert_eq!(h.state().bar.input, line);
        press(&mut h, Key::Escape);
    }
    // It goes on: a normal line is not refused, and the clock runs.
    let before = h.state().session.sim().time();
    type_line(&mut h, "lift 10y 10");
    for _ in 0..40 {
        h.state_mut().session.tick(0.25);
    }
    assert!(h.state().session.sim().time() > before);
    let (path, hash) = h.state_mut().session.finish().unwrap();
    let j = infl_journal::read(&path).unwrap();
    let refused: Vec<&String> = j
        .events
        .iter()
        .filter_map(|e| match &e.event {
            Event::CommandRejected { reason, .. } => Some(reason),
            _ => None,
        })
        .collect();
    assert_eq!(refused.len(), LINES.len(), "{refused:?}");
    for (reason, screen) in refused.iter().zip(&said) {
        assert!(screen.contains(reason.as_str()), "{reason} not shown");
    }
    assert_eq!(assert_replays(&path, hash), LINES.len() + 1);
}
