//! What reaches the tutor, and that nothing of it reaches the journal.

mod common;

use std::fs;

use common::{DAY, assert_replays, fixings, open, open_with, play, play_out, scenarios, tmp};
use infl_app::command_bar::{Routed, route};
use infl_app::session::{JournalTo, Session};
use infl_app::tutor::{Show, TipPrefs, desk_view, programme};
use infl_core::{Instrument, Party, Side, SimTime};
use infl_guide::{Content, LESSONS, Look, Target, Vars};

/// Plays with resting orders, a position, and RFQs that come.
fn busy() -> Session {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(9, 30, 0), true);
    for line in ["lift 10y 25", "bid 10y 190 25", "offer 5s10s 40 10"] {
        s.submit(line).unwrap();
    }
    s
}

// Taken apart: a new field of the view does not compile here before it is looked at.
#[test]
fn the_view_of_the_tutor_is_what_the_player_may_see() {
    let mut s = busy();
    let mut asked = 0;
    while asked < 3 {
        let sim = s.sim();
        let infl_guide::DeskView {
            t,
            over,
            book,
            limits,
            pnl,
            orders,
            rfqs,
            auction_open,
            auction_lines,
            dark,
            invited,
            joined,
            axes,
            at_brokers,
            touch,
            spreads: listed,
            flies,
            fr,
            bonds,
            bonds_held,
        } = desk_view(sim);
        assert_eq!((t, over), (sim.time(), false));
        assert!(std::ptr::eq(book, sim.player_book()));
        assert!(std::ptr::eq(limits, sim.limits()));
        assert!(
            (pnl - sim.player_total_pnl()).abs() < 1e-9,
            "the official one"
        );
        // Of the platforms, what the player's own list says.
        let platforms = sim.platforms();
        let windows = platforms.iter().filter(|p| p.window.is_some()).count();
        assert_eq!(auction_open, windows > 0);
        assert_eq!(auction_lines.is_empty(), !auction_open);
        assert!(!dark || auction_open);
        assert_eq!(invited, platforms.iter().any(|p| p.asks_player()));
        assert_eq!(joined, platforms.iter().any(|p| p.has_player()));
        assert_eq!(axes, sim.axes().iter().filter(|a| a.mine).count());
        assert_eq!(at_brokers, sim.player_shows().len());
        // The player's own orders, and no other.
        let outrights = sim.player_orders().into_iter();
        let mut own: Vec<(Target, Side, i64)> = outrights
            .map(|(i, o)| (Target::Outright(i), o.side, o.px.0))
            .collect();
        let spreads = sim.player_spread_orders().into_iter();
        own.extend(spreads.map(|(i, o)| (Target::Spread(i), o.side, o.px.0)));
        let seen: Vec<_> = orders.iter().map(|o| (o.on, o.side, o.px.0)).collect();
        assert_eq!(seen, own);
        assert!(!own.is_empty());
        // The spreads and flies as SPREADS shows them, the player's own orders included.
        let both =
            |b: &infl_venue::OrderBook| [Side::Buy, Side::Sell].map(|k| b.best(k).map(|p| p.0));
        assert_eq!(listed.is_empty(), sim.spreads().is_empty());
        for (spread, (b, o)) in listed {
            let book = sim.spread_book(spread).unwrap();
            assert_eq!(both(book), [Some(b), Some(o)]);
        }
        assert_eq!(flies.is_empty(), sim.flies().is_empty());
        for (fly, (b, o)) in flies {
            let book = sim.fly_book(fly).unwrap();
            assert_eq!(both(book), [Some(b), Some(o)]);
        }
        // The FR lines and the bond screens are those of RUNS and BONDS: none, both off here.
        assert_eq!(fr.is_empty(), sim.fr_lines().is_empty());
        for (instr, (b, o)) in fr {
            assert_eq!(both(sim.fr_book(instr).unwrap()), [Some(b), Some(o)]);
        }
        assert_eq!(bonds.is_empty(), !sim.bonds_on());
        assert!(bonds_held.is_empty(), "bonds off");
        for (instr, px) in touch {
            let book = sim.order_book(sim.pillar_of(instr).unwrap());
            assert_eq!(book.touch_excluding(Party::Player), Some(px));
        }
        // The RFQs to the player, with the label the blotter shows.
        for r in &rfqs {
            let real = sim.rfq(r.id).unwrap();
            assert!(real.panel.contains(&Party::Player));
            assert_eq!(r.client, sim.client_label(real.client));
            assert!(s.view().rfqs.contains_key(&r.id));
            asked += 1;
        }
        s.tick(0.25);
    }
}

#[test]
fn the_touch_leaves_out_the_players_orders() {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(8, 30, 0), false);
    s.submit("x1").unwrap();
    let ten: Instrument = Instrument::HicpZc("10y".parse().unwrap());
    let before = desk_view(s.sim()).touch[&ten];
    let (bid, offer) = before;
    assert!(offer.0 - bid.0 > 2, "room inside");
    let line = format!(
        "10y {}/{} 10",
        infl_core::Bp8(bid.0 + 1).to_bp_string(),
        infl_core::Bp8(offer.0 - 1).to_bp_string()
    );
    s.submit(&line).unwrap();
    let book = s.sim().order_book(s.sim().pillar_of(ten).unwrap());
    assert_eq!(book.best(Side::Buy).unwrap().0.0, bid.0 + 1);
    assert_eq!(desk_view(s.sim()).touch[&ten], before);
}

#[test]
fn the_spread_and_fly_prices_are_those_spreads_shows() {
    let prefs = infl_app::session::SessionPrefs {
        flies: true,
        ..Default::default()
    };
    let mut s = common::open_prefs(11, JournalTo::Off, prefs);
    play(&mut s, SimTime::from_hms(8, 30, 0), false);
    s.submit("x1").unwrap();
    let spread: infl_core::SpreadId = "5s10s".parse().unwrap();
    let fly: infl_core::FlyId = "5s10s30s".parse().unwrap();
    let book = s.sim().spread_book(spread).unwrap();
    let (bid, offer) = (
        book.best(Side::Buy).unwrap().0,
        book.best(Side::Sell).unwrap().0,
    );
    assert!(offer.0 - bid.0 > 2, "room inside");
    // The player alone at the best bid of the 5s10s and the best offer of the fly.
    s.submit(&format!(
        "bid 5s10s {} 10",
        infl_core::Bp8(bid.0 + 1).to_bp_string()
    ))
    .unwrap();
    let fly_book = s.sim().fly_book(fly).unwrap();
    let (fly_bid, fly_offer) = (
        fly_book.best(Side::Buy).unwrap().0,
        fly_book.best(Side::Sell).unwrap().0,
    );
    assert!(fly_offer.0 - fly_bid.0 > 2, "room inside");
    let fly_px = infl_core::Bp8(fly_offer.0 - 1).to_bp_string();
    s.submit(&format!("offer 5s10s30s {fly_px} 10")).unwrap();
    let shown = |book: &infl_venue::OrderBook| {
        let [b, o] = [Side::Buy, Side::Sell].map(|side| s.best(book, side).unwrap().0);
        (b, o)
    };
    let v = desk_view(s.sim());
    assert_eq!(
        v.spreads[&spread],
        shown(s.sim().spread_book(spread).unwrap())
    );
    assert_eq!(v.spreads[&spread].0.0, bid.0 + 1, "the player's bid");
    assert_eq!(v.flies[&fly], shown(s.sim().fly_book(fly).unwrap()));
    assert_eq!(v.flies[&fly].1.0, fly_offer.0 - 1, "the player's offer");
}

/// The scenario of the day with another flash.
fn with_another_flash() -> std::path::PathBuf {
    let dir = tmp("another-flash");
    let to = dir.join(DAY);
    fs::create_dir_all(&to).unwrap();
    for f in fs::read_dir(scenarios().join(DAY)).unwrap() {
        let f = f.unwrap().path();
        fs::copy(&f, to.join(f.file_name().unwrap())).unwrap();
    }
    let file = to.join("scenario.toml");
    let text = fs::read_to_string(&file).unwrap();
    let other = text.replace("actual = 1.9", "actual = 2.7");
    assert_ne!(other, text);
    fs::write(file, other).unwrap();
    dir
}

// The app's own view model holds the prints of the day from the open; the guide's does not.
#[test]
fn no_figure_of_the_day_reaches_the_tutor_before_its_print() {
    let a = open(11, JournalTo::Off);
    let b = open_with(&with_another_flash(), &fixings(), 11, JournalTo::Off);
    let actual = |s: &Session| s.view().calendar[0].print.actual;
    assert!((actual(&a) - actual(&b)).abs() > 0.5, "the app's has it");
    let (day_a, day_b) = (a.tutor().guide().day(), b.tutor().guide().day());
    assert_eq!(day_a, day_b);
    assert_eq!(*day_a, programme(a.scenario(), a.sim()));
    // All that it says at the open is the same, whatever the figure.
    let says = |s: &mut Session| {
        s.with_tutor(|t, v| {
            let vars = t.vars(v);
            let c = t.content();
            let steps: Vec<String> = LESSONS
                .iter()
                .flat_map(|l| l.steps)
                .map(|step| c.step_text(step.text_key, &vars) + &c.hint(step.text_key, &vars))
                .collect();
            (steps, format!("{:?} {v:?}", t.review(v)))
        })
    };
    let (mut a, mut b) = (a, b);
    let (said, other) = (says(&mut a), says(&mut b));
    assert!(said == other);
    assert!(
        said.0
            .iter()
            .all(|t| !t.contains("1.9") && !t.contains("2.7"))
    );
}

/// A day with the tutor used as `f` does at every frame.
fn day(name: &str, until: SimTime, mut f: impl FnMut(&mut Session)) -> (Vec<u8>, u64) {
    let path = tmp(&format!("tutor-{name}.jsonl"));
    let mut s = open(11, JournalTo::At(path.clone()));
    s.submit("x60").unwrap();
    let mut n = 0;
    while s.sim().time() < until {
        s.tick(0.25);
        f(&mut s);
        n += 1;
        match n % 100 {
            10 => drop(s.submit("lift 10y 25")),
            60 => drop(s.submit("hit 10y 25")),
            _ => {}
        }
    }
    let (path, hash) = s.finish().unwrap();
    assert_replays(&path, hash);
    (fs::read(path).unwrap(), hash)
}

#[test]
fn the_journal_is_the_same_whatever_the_tutor_does() {
    let until = SimTime::from_hms(12, 0, 0);
    let plain = day("plain", until, |_| {});
    let tips = day("tips", until, |s| {
        let _ = s.with_tutor(|t, v| t.tip(v));
    });
    let off = TipPrefs {
        show: Show::Off,
        ..TipPrefs::default()
    };
    let off = day("off", until, |s| s.with_tutor(|t, _| t.set_prefs(&off)));
    // Every tip read, the lessons begun one after the other, skipped, left, looked up.
    let mut n = 0;
    let mut seen = 0;
    let used = day("used", until, |s| {
        n += 1;
        s.with_tutor(|t, v| {
            seen += usize::from(t.tip(v).is_some());
            t.dismiss();
            match n % 7 {
                0 => t.begin(&LESSONS[n / 7 % LESSONS.len()], v),
                1 => t.read(v),
                2 => t.looked(Look::Risk, v),
                3 => t.skip(v),
                4 => drop(t.review(v)),
                5 => t.read_messages(),
                _ => t.leave(),
            }
        });
    });
    assert!(seen > 3, "{seen}");
    // Not assert_eq: never print a journal.
    for (name, other) in [("tips", tips), ("off", off), ("used", used)] {
        assert_eq!(other.1, plain.1, "{name}");
        assert!(other.0 == plain.0, "{name}");
    }
}

#[test]
fn a_tip_taken_back_comes_again_and_an_rfq_quoted_is_no_longer_to_answer() {
    let heavy = || {
        let mut s = open(11, JournalTo::Off);
        play(&mut s, SimTime::from_hms(8, 0, 0), false);
        let mut t = SimTime::from_hms(8, 0, 0);
        while s.sim().player_book().total_dv01() < 95_000.0 {
            let _ = s.submit("lift 10y 25");
            t = t.plus(30_000);
            play(&mut s, t, false);
        }
        s
    };
    let mut s = heavy();
    let others = infl_guide::TIPS.iter().filter(|t| t.id != "limite.dv01");
    let mut prefs = TipPrefs::default();
    prefs.silenced.extend(others.map(|t| t.id.to_string()));
    let only = prefs.clone();
    prefs.silenced.insert("limite.dv01".into());
    let mut tip = |prefs: &TipPrefs| {
        s.with_tutor(|t, v| {
            t.set_prefs(prefs);
            t.tip(v).map(|c| c.tip.id)
        })
    };
    assert_eq!(tip(&prefs), None);
    assert_eq!(tip(&only), Some("limite.dv01"));
    assert_eq!(tip(&prefs), None, "the one that is up leaves");
    // An RFQ to answer, until it is.
    let mut t = s.sim().time();
    while desk_view(s.sim()).rfqs.is_empty() {
        assert!(t < SimTime::from_hms(12, 0, 0), "no RFQ");
        t = t.plus(5_000);
        play(&mut s, t, false);
    }
    let r = desk_view(s.sim()).rfqs[0].clone();
    let mid = s.sim().order_book(s.sim().pillar_of(r.instr).unwrap());
    let px = infl_core::Bp8(mid.mid_bp8().unwrap() as i64).to_bp_string();
    s.submit(&format!("q {} {px}", r.id)).unwrap();
    assert!(desk_view(s.sim()).rfqs.iter().all(|o| o.id != r.id));
}

#[test]
fn an_acknowledged_message_is_read() {
    let after = |ack: bool| {
        let mut s = open(11, JournalTo::Off);
        play(&mut s, SimTime::from_hms(8, 0, 0), false);
        let mut t = SimTime::from_hms(8, 0, 0);
        while s.view().unacked_hod() == 0 {
            let _ = s.submit("lift 10y 25");
            t = t.plus(30_000);
            play(&mut s, t, false);
        }
        if ack {
            s.submit("ack").unwrap();
        }
        play(&mut s, t.plus(90_000), false);
        let mut prefs = TipPrefs::default();
        let others = infl_guide::TIPS.iter().filter(|t| t.id != "chef.lire");
        prefs.silenced.extend(others.map(|t| t.id.to_string()));
        s.with_tutor(|t, v| {
            t.set_prefs(&prefs);
            t.tip(v).map(|c| c.tip.id)
        })
    };
    assert_eq!(after(false), Some("chef.lire"));
    assert_eq!(after(true), None);
}

// The texts of the app tell lines that its command bar takes.
#[test]
fn every_line_told_is_one_of_the_command_bar() {
    let c = Content::for_desk();
    let steps = c.steps.values().flat_map(|s| [&s.text, &s.hint]);
    let tips = c.tips.values();
    let tips = tips.flat_map(|t| [&t.situation, &t.reflex, &t.trap]);
    let mut n = 0;
    for text in steps.chain(tips) {
        let text = Vars::example().fill(text);
        for line in text.split('`').skip(1).step_by(2) {
            let routed = route(line);
            assert!(routed.is_ok_and(|r| r != Routed::Empty), "`{line}`");
            n += 1;
        }
    }
    assert!(n > 20, "{n}");
}

#[test]
fn the_score_comes_after_the_close_and_the_orders_left_are_nobodys() {
    let mut s = busy();
    assert_eq!(s.with_tutor(|t, v| t.review(v)).score, None);
    play_out(&mut s, false);
    let review = s.with_tutor(|t, v| t.review(v));
    assert!(review.score.is_some());
    assert!((review.pnl - s.pnl()).abs() < 1e-9, "what the player sees");
    assert!(desk_view(s.sim()).orders.is_empty());
    assert_eq!(s.with_tutor(|t, v| t.tip(v)), None);
}
