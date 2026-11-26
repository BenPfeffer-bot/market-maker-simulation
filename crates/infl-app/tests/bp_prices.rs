//! Outright prices are in basis points on every screen: none is left in percent.

mod common;

use common::{open, open_old, play, play_out};
use egui::{Event as Input, Key, Shape};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use infl_app::app::DeskApp;
use infl_app::session::JournalTo;
use infl_core::{Bp8, Instrument, SimTime, Tenor};

type Desk = Harness<'static, DeskApp>;

fn harness(app: DeskApp) -> Desk {
    let mut h = Harness::builder()
        .with_size([1600.0, 950.0])
        .with_step_dt(0.25)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut DeskApp| app.show(ui), app);
    DeskApp::setup_style(&h.ctx);
    h.step();
    h
}

fn type_line(h: &mut Desk, line: &str) {
    h.event(Input::Text(line.into()));
    h.step();
    h.key_press(Key::Enter);
    h.step();
    h.step();
}

/// Every text on the screen, drawn charts included.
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

/// The numbers of `text` that read like a HICPxT level in percent: 1.5 to 3.5 without a sign,
/// two decimals or more, and not said to be bp (a spread on the tape).
fn percent_forms(text: &str) -> Vec<String> {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || "/@,()".contains(c))
        .filter(|w| !w.is_empty())
        .collect();
    let next = words.iter().skip(1).copied().chain([""]);
    words
        .iter()
        .zip(next)
        .filter(|(w, next)| {
            let w = w.split('+').next().unwrap_or_default();
            let decimals = w.split_once('.').map_or(0, |(_, d)| d.len());
            let level = w.parse::<f64>().is_ok_and(|x| (1.5..3.5).contains(&x));
            level && decimals >= 2 && *next != "bp"
        })
        .map(|(w, _)| (*w).to_owned())
        .collect()
}

/// A title or a header that gives percent as its unit.
fn in_percent(text: &str) -> bool {
    text.split_whitespace().any(|w| w == "%")
}

/// Every label of the screen, headers and what is scrolled out of sight included.
fn labels(h: &Desk) -> Vec<String> {
    let all: Vec<String> = h
        .query_all_by(|_| true)
        .filter_map(|n| n.accesskit_node().label().or(n.accesskit_node().value()))
        .collect();
    assert!(all.len() > 50, "{} labels", all.len());
    all
}

#[track_caller]
fn assert_no_percent(texts: &[String]) {
    let bad: Vec<_> = texts
        .iter()
        .filter(|t| !percent_forms(t).is_empty() || in_percent(t))
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
}

#[track_caller]
fn assert_painted(texts: &[String], what: &str, want: &str) {
    assert!(
        texts.iter().any(|t| t.contains(want)),
        "{what}: no `{want}`"
    );
}

#[test]
fn percent_forms_are_recognised() {
    for bad in [
        "2.08750",
        "  2.0888",
        "auction 10y 2.09000 25",
        "q 12 2.44875",
        "2.04/2.10",
    ] {
        assert!(!percent_forms(bad).is_empty(), "{bad}");
    }
    for header in ["FORWARDS %", "IDB, % (sizes EUR mm)", "mid, %"] {
        assert!(in_percent(header), "{header}");
    }
    assert!(!in_percent("y/y 1.15%"));
    for ok in [
        "208.750",
        "208.8750",
        "+2.125",
        "2s5s 2.25 bp 25",
        "1.15%",
        "79.40",
        "x2",
    ] {
        assert!(percent_forms(ok).is_empty(), "{ok}");
    }
}

#[test]
fn no_outright_price_of_the_desk_is_in_percent() {
    let ten = Instrument::HicpZc(Tenor::years(10).unwrap());
    let mut s = open_old(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(8, 45, 2), true);
    s.submit("x1").unwrap();
    let mut h = harness(DeskApp::new(s, None));
    let i = h.state().session.sim().pillar_of(ten).unwrap();
    let bid = h.state().session.sim().order_book(i).mid_bp8().unwrap();
    let mine = Bp8(bid as i64 - 12);
    type_line(&mut h, &format!("bid 10y {mine} 7"));
    type_line(&mut h, "int 10y buy 10");
    type_line(&mut h, "pause");
    h.step();

    let texts = painted(&h);
    assert_no_percent(&texts);
    let labels = labels(&h);
    assert_no_percent(&labels);
    assert_painted(&labels, "spreads", "SPREADS bp");
    assert_painted(&labels, "flies", "FLIES bp");
    assert_painted(&labels, "forwards", "FORWARDS bp");

    let s = &h.state().session;
    let book = s.sim().order_book(i);
    let mid = book.mid_bp8().unwrap();
    assert_painted(&texts, "runs", "IDB, bp");
    assert_painted(&texts, "runs mid", &format!("{:.4}", mid / 8.0));
    assert_painted(&texts, "curve", "mid, bp");
    assert_eq!(s.sim().player_orders().last().unwrap().1.px, mine);
    assert_painted(&texts, "IDB, own order", &mine.to_string());
    let line = s.sim().auction().expect("an auction").lines;
    let frozen = line.iter().find(|l| l.instr == ten).unwrap().mid;
    assert_painted(&texts, "auction", &format!("» {frozen}"));
    let quoted = s.view().rfqs.values().rev().find_map(|r| r.my_quote);
    assert_painted(&texts, "RFQ", &quoted.expect("a quote").to_string());
    let trade = s.sim().player_book().trades().last().expect("a trade");
    assert_painted(&texts, "blotter", &trade.px.to_string());
    // All of these are on the 1/8 bp grid, with three decimals.
    for px in [mine, frozen, trade.px] {
        let text = px.to_string();
        assert_eq!(text.split_once('.').unwrap().1.len(), 3, "{text}");
    }
    // The squawk too, whatever scrolled out of sight; its prices are the auction's, as the
    // broker's are in words.
    let squawk = s.view().squawk.iter();
    let all: Vec<String> = squawk.map(|l| l.text.clone()).collect();
    assert_no_percent(&all);
}

// 2.45 bp is off the grid: the line is kept for correction and the trader is told why.
#[test]
fn a_percent_typed_in_the_command_bar_is_refused() {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    let mut h = harness(DeskApp::new(s, None));
    type_line(&mut h, "bid 10y 2.45 25");
    let (text, error) = h.state().bar.message.clone().expect("a message");
    assert!(error && text.contains("prices are in bp"), "{text}");
    assert!(h.state().session.sim().player_orders().is_empty());
}

#[test]
fn no_outright_price_of_the_help_and_the_debrief_is_in_percent() {
    let mut s = open(11, JournalTo::Off);
    play_out(&mut s, true);
    let mut h = harness(DeskApp::new(s, None));
    type_line(&mut h, "help");
    assert_no_percent(&painted(&h));
    let squawk = h.state().session.view().squawk.iter();
    let all: Vec<String> = squawk.map(|l| l.text.clone()).collect();
    assert!(all.iter().any(|t| t.contains("244.875")), "the help");
    assert_no_percent(&all);
    type_line(&mut h, "debrief");
    for tab in ["ATTRIBUTION", "MARKOUTS", "REVEAL", "REPLAY"] {
        h.get_by_label(tab).click();
        h.step();
        h.step();
        assert_no_percent(&painted(&h));
        assert_no_percent(&labels(&h));
    }
    // The mid of the sample shown is a level of some 200 bp.
    let v = h.state().debrief.as_ref().unwrap();
    let timeline = &v.debrief.recording.timeline;
    let mid = timeline.at(v.cursor.time()).unwrap().mid_bp[v.pillar];
    assert!((100.0..300.0).contains(&mid), "{mid}");
    let want = format!("{} mid {mid:.4} bp", timeline.pillars[v.pillar]);
    assert_painted(&painted(&h), "replay", &want);
}
