//! Activity log: everything the player saw happen and did, in one list.

mod common;

use common::ui::{Desk, app, click, desk_of, painted, shows, type_line, type_text};
use common::{open, open_old, play, tmp};
use egui_kittest::kittest::Queryable;
use infl_app::activity::{Activity, Kind, Line, command_text};
use infl_app::layout::{Area, Layout};
use infl_app::panels::activity::{ActivityView, arrange};
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::{JournalTo, Session};
use infl_app::view::RfqStatus;
use infl_core::{Bp8, Command, Event, Party, Side, SimTime};

/// A trading morning through two auctions and the flash.
fn morning(journal: JournalTo) -> Session {
    let mut s = open_old(11, journal);
    play(&mut s, SimTime::from_hms(11, 30, 0), true);
    s
}

fn lines(s: &Session) -> Vec<Line> {
    s.view().activity.lines().cloned().collect()
}

#[test]
fn it_is_in_the_order_of_time_and_has_every_kind() {
    let path = tmp("activity_order.jsonl");
    let mut s = morning(JournalTo::At(path.clone()));
    let all = lines(&s);
    assert!(
        all.windows(2)
            .all(|w| w[0].t <= w[1].t && w[0].seq <= w[1].seq)
    );
    for kind in Kind::ALL {
        if matches!(kind, Kind::Hod | Kind::Broker) {
            continue; // Not every morning has one: see below, and brokers_ui.
        }
        assert!(all.iter().any(|l| l.kind == kind), "{kind:?}");
    }
    let hod = s.view().hod.len();
    assert_eq!(all.iter().filter(|l| l.kind == Kind::Hod).count(), hod);
    // Own commands are all there, as they could be typed.
    let (jpath, _) = s.finish().unwrap();
    let j = infl_journal::read(&jpath).unwrap();
    let typed: Vec<String> = j
        .events
        .iter()
        .filter_map(|r| match &r.event {
            Event::PlayerCommand { cmd } => Some(command_text(cmd)),
            _ => None,
        })
        .collect();
    let shown: Vec<String> = all
        .iter()
        .filter(|l| l.kind == Kind::Command && l.mine)
        .map(|l| l.text.clone())
        .collect();
    assert_eq!(shown, typed);
    // So are the trades of the tape, outrights and spreads.
    let tape = j
        .events
        .iter()
        .filter(|r| matches!(r.event, Event::IdbTrade { .. } | Event::SpreadTrade { .. }));
    let trades = all.iter().filter(|l| l.kind == Kind::Trade).count();
    assert_eq!(trades, tape.count());
}

#[test]
fn a_command_is_written_as_it_could_be_typed() {
    for line in [
        "q 12 244.875",
        "pass 12",
        "bid 10y 244.875 25",
        "offer 10y 245.125 25",
        "10y 244.875/245.125 25",
        "lift 10y 25",
        "hit 10y 25",
        "cxl 7",
        "cxl all",
        "int 10y buy 25",
        "int 10y sell 25",
        "pull 10y",
        "pull all",
        "bid 5s10s 8.5 25",
        "offer 5s10s -8.125 25",
        "5s10s 8.5/9 25",
        "lift 5s10s 25",
        "hit 5s10s 25",
    ] {
        let cmd: Command = line.parse().unwrap();
        let text = command_text(&cmd);
        assert_eq!(text.parse::<Command>(), Ok(cmd), "{line}: {text}");
    }
}

#[test]
fn kinds_and_words_filter_it() {
    let s = morning(JournalTo::Off);
    let label = |p| s.sim().client_label(p);
    let all = arrange(&s.view().activity, &ActivityView::default(), label);
    assert_eq!(all.len(), lines(&s).len());
    for kind in Kind::ALL {
        let only = ActivityView {
            hidden: Kind::ALL.into_iter().filter(|k| *k != kind).collect(),
            ..ActivityView::default()
        };
        let got = arrange(&s.view().activity, &only, label);
        let want = lines(&s).iter().filter(|l| l.kind == kind).count();
        assert_eq!(got.len(), want, "{kind:?}");
    }
    let found = ActivityView {
        search: " 10Y  lifted ".into(),
        ..ActivityView::default()
    };
    let got = arrange(&s.view().activity, &found, label);
    assert!(!got.is_empty() && got.len() < all.len());
    for (l, text) in got {
        assert!(text.contains("10y") && text.contains("lifted"), "{text}");
        assert!(l.t <= s.sim().time());
    }
    // The client of an RFQ is named, so it can be searched.
    let rfq = s.view().rfqs.values().next().unwrap();
    let client = s.sim().client_label(rfq.client);
    let found = ActivityView {
        search: client.clone(),
        ..ActivityView::default()
    };
    let got = arrange(&s.view().activity, &found, label);
    assert!(!got.is_empty());
    assert!(
        got.iter()
            .all(|(l, t)| l.kind == Kind::Rfq && t.contains(&client))
    );
}

#[test]
fn no_hidden_party_is_in_it() {
    let path = tmp("activity_parties.jsonl");
    let mut s = morning(JournalTo::At(path));
    let label = |p| s.sim().client_label(p);
    let all = arrange(&s.view().activity, &ActivityView::default(), label);
    let texts: Vec<String> = all.into_iter().map(|(_, t)| t).collect();
    for t in &texts {
        for hidden in ["DLR", "CLI", "Dealer", "Client(", "INFORMED", "fading"] {
            assert!(!t.contains(hidden), "{t}");
        }
    }
    // Only the RFQs sent to the player, and nothing of what only the debrief shows.
    let (jpath, _) = s.finish().unwrap();
    let j = infl_journal::read(&jpath).unwrap();
    let count = |f: &dyn Fn(&Event) -> bool| j.events.iter().filter(|r| f(&r.event)).count();
    let asked = count(&|e| matches!(e, Event::RfqIn { .. }));
    let mine = texts.iter().filter(|t| t.contains("asks you")).count();
    assert!(mine > 0 && mine < asked, "{mine} of {asked}");
    assert_eq!(mine, s.view().rfqs.len());
    assert!(count(&|e| matches!(e, Event::AgentIntent { .. })) > 5);
    let interests = count(&|e| matches!(e, Event::AuctionInterest { .. }));
    assert!(interests > 0);
    let auction = lines(&s).into_iter().filter(|l| l.kind == Kind::Auction);
    let crossed = count(&|e| matches!(e, Event::AuctionTrade { .. }));
    let sessions = count(&|e| matches!(e, Event::AuctionOpen { .. } | Event::AuctionClose { .. }));
    assert_eq!(auction.count(), crossed + sessions);
}

// A dealer who loses an RFQ learns that it traded away, neither where nor with whom.
#[test]
fn done_away_is_all_that_a_loser_is_told() {
    let mut s = open(11, JournalTo::At(tmp("activity_away.jsonl")));
    s.submit("x60").unwrap();
    // Every quote is 5 bp off the market, on the wrong side for the client.
    while s.sim().time() < SimTime::from_hms(10, 30, 0) {
        s.tick(0.25);
        let quotes: Vec<String> = s
            .view()
            .rfqs
            .values()
            .filter(|r| r.status == RfqStatus::Open && r.my_quote.is_none())
            .filter_map(|r| {
                let mid = s.sim().order_book(s.sim().pillar_of(r.instr)?).mid_bp8()?;
                let off = if r.client_side == Side::Buy { 40 } else { -40 };
                Some(format!("q {} {}", r.id, Bp8(mid.round() as i64 + off)))
            })
            .collect();
        for q in quotes {
            let _ = s.submit(&q);
        }
    }
    let label = |p| s.sim().client_label(p);
    let all = arrange(&s.view().activity, &ActivityView::default(), label);
    let told: Vec<(u64, String)> = all.into_iter().map(|(l, t)| (l.seq, t)).collect();
    let (jpath, _) = s.finish().unwrap();
    let j = infl_journal::read(&jpath).unwrap();
    let mut away = 0;
    for r in &j.events {
        let Event::RfqDone { rfq_id, winner, .. } = &r.event else {
            continue;
        };
        let line = told.iter().find(|(seq, _)| *seq == r.seq);
        let mine = s.view().rfqs.get(rfq_id);
        assert_eq!(line.is_some(), mine.is_some(), "#{rfq_id}");
        if let (Some((_, text)), Some(row)) = (line, mine)
            && *winner != Party::Player
        {
            let client = s.sim().client_label(row.client);
            let instr = row.instr;
            assert_eq!(*text, format!("{client} RFQ #{rfq_id} {instr} done away"));
            away += usize::from(row.my_quote.is_some());
        }
    }
    assert!(away > 0);
}

#[test]
fn it_is_capped() {
    let mut a = Activity::default();
    let n = infl_app::activity::CAP as u64 + 500;
    for seq in 0..n {
        a.apply(
            &infl_core::EventRecord {
                seq,
                t: SimTime(seq as i64),
                event: Event::HodMessage {
                    text: format!("m{seq}"),
                },
            },
            &Default::default(),
        );
    }
    let kept: Vec<u64> = a.lines().map(|l| l.seq).collect();
    assert_eq!(kept.len(), infl_app::activity::CAP);
    assert_eq!(kept.last(), Some(&(n - 1)));
}

fn panel() -> Desk {
    let mut a = app();
    a.arrange(Layout::docked(Area::tabs(vec![Pane::new(
        PaneKind::Activity(ActivityView::default()),
        1,
    )])));
    desk_of(a, [1000.0, 700.0])
}

#[test]
fn the_panel_filters_and_searches() {
    let mut h = panel();
    type_line(&mut h, "lift 10y 25");
    h.run_steps(3);
    assert!(shows(&h, "COMMAND  lift 10y 25"));
    assert!(shows(&h, "with you"));
    click(&mut h, "show COMMAND");
    assert!(!shows(&h, "COMMAND  lift 10y 25"));
    click(&mut h, "show COMMAND");
    // The field has the keyboard.
    h.get_by_label("search").click();
    h.run_steps(3);
    type_text(&mut h, "lift");
    h.run_steps(2);
    assert_eq!(h.state().bar.input, "");
    assert!(shows(&h, "COMMAND  lift 10y 25"));
    type_text(&mut h, " nothing");
    h.run_steps(2);
    assert!(shows(&h, "nothing matches"));
    assert!(painted(&h).iter().all(|t| !t.contains("DLR")));
}
