//! Sessions set up by the start screen: bank, hours, pace, all in the journal.

mod common;

use common::{DAY, assert_replays, fixings, fr_fixings, play, play_out, scenarios, tmp};
use infl_app::debrief::{DebriefView, debrief_journal};
use infl_app::session::{JournalTo, Pace, Session, SessionPrefs, Setup};
use infl_app::view::RfqStatus;
use infl_core::{Event, SimTime};
use infl_voice::{Lang, Persona};

fn at(h: i64, m: i64) -> SimTime {
    SimTime::from_hms(h, m, 0)
}

fn flash() -> Setup {
    Setup {
        bank: Some("BNP".into()),
        player: Some("Ada".into()),
        from: Some(at(10, 30)),
        to: Some(at(11, 30)),
        pace: Pace::Wall(12),
        tips: Some("all".into()),
        ..Setup::default()
    }
}

fn open(seed: u64, journal: JournalTo, mut setup: Setup) -> Session {
    let persona = Persona::plain(Lang::Fr);
    setup.fr_fixings = fr_fixings();
    Session::open_game(
        &scenarios(),
        DAY,
        &fixings(),
        Some(seed),
        journal,
        persona,
        setup,
    )
    .unwrap()
}

#[test]
fn the_player_arrives_in_a_market_that_has_been_running() {
    let s = open(5, JournalTo::Off, flash());
    assert_eq!(s.sim().time(), at(10, 30));
    assert_eq!(s.scenario().session_start, at(10, 30));
    assert!(s.pnl().abs() < 1e-9 && s.sim().player_orders().is_empty());
    assert!(s.open_mid(6).is_some() && !s.view().squawk.is_empty());
    // 10:55 to 11:10 and 10:30 to 11:00 hold no auction: 450 s at ×2, 2,700 s in 270.
    assert_eq!(s.pacer().accel(), 10);
    assert_eq!(s.who().as_deref(), Some("Ada, BNP Paribas"));
    // It is the market of the whole day, as it stands there.
    let mut whole = open(
        5,
        JournalTo::Off,
        Setup {
            bank: Some("BNP".into()),
            ..Setup::default()
        },
    );
    play(&mut whole, at(10, 30), false);
    let mids = |s: &Session| -> Vec<Option<i64>> {
        (0..s.sim().pillars().len())
            .map(|i| s.sim().order_book(i).mid_bp8().map(|m| (m * 2.0) as i64))
            .collect()
    };
    // One tick at ×60 may overshoot by a few seconds: go on to the same time.
    let mut part = open(5, JournalTo::Off, flash());
    part.submit("x1").unwrap();
    while part.sim().time() < whole.sim().time() {
        part.tick(0.05);
    }
    assert_eq!(part.sim().time(), whole.sim().time());
    assert_eq!(mids(&part), mids(&whole));
}

#[test]
fn what_an_empty_chair_was_asked_is_not_held_against_the_player() {
    let mut s = open(5, JournalTo::Off, flash());
    let missed = s.view().rfqs.values();
    let missed = missed.filter(|r| r.status != RfqStatus::Open).count();
    assert!(missed > 0, "some were asked in the morning");
    let asked = |s: &mut Session| s.with_tutor(|t, v| t.review(v).asked);
    assert_eq!(asked(&mut s), 0);
    play(&mut s, at(11, 20), false);
    assert!(asked(&mut s) > 0, "those after it counts");
}

#[test]
fn the_close_is_a_real_one_and_the_journal_needs_no_screen() {
    let path = tmp("game_hours.jsonl");
    let mut s = open(5, JournalTo::At(path.clone()), flash());
    play(&mut s, at(23, 0), true);
    assert!(s.is_over());
    assert_eq!(s.sim().time(), at(11, 30));
    assert!(s.submit("lift 10y 25").is_err());
    let live = s.debrief().unwrap();
    s.finish().unwrap();

    let j = infl_journal::read_complete(&path).unwrap();
    assert_eq!(j.events.last().unwrap().event, Event::SessionEnd);
    let g = &j.header.game;
    assert_eq!(j.header.bank.as_deref(), Some("BNP"));
    assert!(j.header.auctions && j.header.spreads && j.header.brokers);
    assert_eq!((g.from, g.to), (Some(at(10, 30)), Some(at(11, 30))));
    assert_eq!(g.player.as_deref(), Some("Ada"));
    assert_eq!((g.wall_min, g.accel), (Some(12), Some(10)));
    let again = debrief_journal(&path, &scenarios(), &fixings()).unwrap();
    assert_eq!(again, live);
}

#[test]
fn the_debrief_names_the_banks() {
    let path = tmp("game_names.jsonl");
    let mut s = open(5, JournalTo::At(path.clone()), flash());
    s.submit("lift 10y 25").unwrap();
    play(&mut s, at(23, 0), false);
    let live = DebriefView::of_session(&s).unwrap();
    s.finish().unwrap();
    let again = DebriefView::of_journal(&path, &scenarios(), &fixings(), &fr_fixings()).unwrap();
    assert_eq!(live.names, again.names);
    assert!(again.title.contains("Ada, BNP Paribas"), "{}", again.title);
    let trade = &again.debrief.lines[0].line;
    let name = again.names.of(trade.counterparty);
    let bank = s.sim().bank(trade.counterparty).unwrap();
    assert_eq!(name, bank.code);
    assert_eq!(again.names.tell("RFQ done DLR1 245.250"), {
        let code = again.names.of(infl_core::Party::Dealer(1));
        format!("RFQ done {code} 245.250")
    });
    // Without banks they have no names.
    let mut plain = open(
        5,
        JournalTo::Off,
        Setup {
            bank: None,
            ..flash()
        },
    );
    play(&mut plain, at(23, 0), false);
    let view = DebriefView::of_session(&plain).unwrap();
    assert_eq!(view.names.of(infl_core::Party::Dealer(1)), "DLR1");
}

#[test]
fn options_are_the_players() {
    let path = tmp("game_options.jsonl");
    let setup = Setup {
        auctions: false,
        spreads: false,
        prefs: SessionPrefs {
            brokers: false,
            ..SessionPrefs::default()
        },
        to: Some(at(7, 30)),
        pace: Pace::Accel(60),
        ..Setup::default()
    };
    let mut s = open(5, JournalTo::At(path.clone()), setup);
    assert_eq!(s.pacer().accel(), 60);
    assert!(s.sim().auction_windows().is_empty() && s.sim().spreads().is_empty());
    play(&mut s, at(23, 0), false);
    s.debrief().unwrap();
    s.finish().unwrap();
    let h = infl_journal::read_complete(&path).unwrap().header;
    assert!(!h.auctions && !h.spreads && !h.brokers && !h.banks);
    assert_eq!((h.game.wall_min, h.game.accel), (None, Some(60)));
}

#[test]
fn a_bank_or_hours_that_do_not_exist_are_refused() {
    let refused = |mut setup: Setup| {
        setup.fr_fixings = fr_fixings();
        let persona = Persona::plain(Lang::Fr);
        Session::open_game(
            &scenarios(),
            DAY,
            &fixings(),
            Some(5),
            JournalTo::Off,
            persona,
            setup,
        )
        .map(drop)
        .unwrap_err()
    };
    let e = refused(Setup {
        bank: Some("XXX".into()),
        ..Setup::default()
    });
    assert!(e.contains("no bank `XXX`"), "{e}");
    let e = refused(Setup {
        from: Some(at(19, 0)),
        ..Setup::default()
    });
    assert!(e.contains("cannot play"), "{e}");
}

/// Options and hours come from different corners of the app: each was tested alone.
#[test]
fn every_option_at_once_in_every_part_of_the_day_plays_to_the_close_and_replays() {
    let parts = [
        (None, None),
        (None, Some(at(12, 30))),
        (Some(at(10, 30)), Some(at(12, 0))),
        (Some(at(12, 30)), None),
        (Some(at(17, 30)), None),
        (Some(at(10, 59)), Some(at(11, 1))),
    ];
    for (n, (from, to)) in parts.into_iter().enumerate() {
        for (bank, on) in [(Some("BNP".to_string()), true), (None, false)] {
            // FR lines and bonds over a bounded part only: they double the cost of a day, and
            // `frcpi_bonds_ui` covers them in depth.
            let fr = on && from.is_some() && to.is_some();
            let path = tmp(&format!("all_options_{n}_{}_{on}.jsonl", bank.is_some()));
            let setup = Setup {
                prefs: SessionPrefs {
                    brokers: on,
                    platforms: on,
                    quotes: on,
                    policies: on,
                    flies: on,
                    frcpi: fr,
                    bonds: fr,
                    nominals: fr,
                    iotas: fr,
                    switches: fr,
                    fixings: fr,
                    rolls: fr,
                    macro_prints: false,
                    wire_lang: infl_data::wire::Lang::En,
                },
                auctions: true,
                spreads: on,
                bank: bank.clone(),
                from,
                to,
                ..flash()
            };
            let mut s = open(7, JournalTo::At(path.clone()), setup);
            s.submit("x60").unwrap();
            let _ = s.submit("bid 10y 190 25");
            let _ = s.submit("ask 10y");
            let _ = s.submit("axe 10y buy 25");
            play_out(&mut s, false);
            let hash = s.debrief().map(|_| ()).err();
            assert_eq!(hash, None, "{from:?} {to:?} {bank:?} {on}");
            let j = infl_journal::read(&path).unwrap();
            assert_replays(&path, infl_sim::hash_events(&j.events));
            DebriefView::of_journal(&path, &scenarios(), &fixings(), &fr_fixings()).unwrap();
        }
    }
}
