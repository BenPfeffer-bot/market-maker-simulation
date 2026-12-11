//! Macro prints (phase 2, header flag `macro`): off, nothing changes.

mod common;

use std::path::{Path, PathBuf};

use infl_core::{Event, Party, Side, SimTime, SpreadId, Window};
use infl_data::ReplaySource;
use infl_sim::{Inputs, Sim, hash_events};

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

fn load(dir: &Path) -> Inputs {
    Inputs::load(
        dir,
        "2026-03-03",
        &root().join("data/fixings/hicpxt_ea_i15.csv"),
    )
    .unwrap()
}

#[test]
fn off_the_fingerprint_is_the_one_of_before() {
    let dir = common::macro_scenarios("fingerprint", "# no print\n");
    let before = load(&dir).fingerprint().to_owned();
    let off = load(&dir).with_macro(&dir, false).unwrap();
    assert_eq!(off.fingerprint(), before);
    let on = load(&dir).with_macro(&dir, true).unwrap();
    assert_ne!(on.fingerprint(), before);
    // On, `prints = []` and a day without the file are a day without macro prints.
    let none = common::macro_scenarios("fingerprint_none", "prints = []\n");
    let missing = std::env::temp_dir().join(format!("infl-macro-none-{}", std::process::id()));
    std::fs::create_dir_all(missing.join("2026-03-03")).unwrap();
    let ids =
        |s: infl_scenario::Scenario| s.prints.into_iter().map(|p| p.print.id).collect::<Vec<_>>();
    for macro_dir in [&none, &missing] {
        let on = load(&none).with_macro(macro_dir, true).unwrap();
        assert!(on.macro_on());
        assert_eq!(ids(on.day(1)), ids(load(&none).day(1)));
    }
}

/// The whole shipped day with auctions, macro off, from a scenario directory that holds a
/// `macro.toml`: the streams are those of `main` 2d1058f, before macro prints existed. Floats come
/// from the platform's libm, so the values hold on the desk's platform only.
#[cfg(target_os = "macos")]
#[test]
fn macro_off_journals_are_byte_identical() {
    let dir = common::macro_scenarios("off", "# no print\n");
    let mut got = Vec::new();
    for seed in [1, 2, 3, 42] {
        let (_, _, mut sim) = load(&dir)
            .with_macro(&dir, false)
            .unwrap()
            .session(Some(seed), true)
            .unwrap();
        sim.run_until(SimTime::from_hms(23, 0, 0), false);
        got.push(hash_events(&sim.take_events()));
    }
    // Computed by main 2d1058f's own code (a temporary checkout running this body on the shipped
    // directory, 2026-12-07); seed 42 is also `determinism.rs`'s pinned auctions stream.
    let pinned: [u64; 4] = [
        0x7857_090c_3ce2_c96f,
        0xd28a_b3b6_7e5c_7e99,
        0x6144_2e3b_38e2_36d7,
        0x7697_8824_9858_d5c1,
    ];
    assert_eq!(got, pinned, "{got:016x?}");
}

// ---------- on: the synthetic day of `fixtures/macro_synthetic.toml` ----------

const SYNTHETIC: &str = include_str!("fixtures/macro_synthetic.toml");

/// The synthetic day with its platforms, macro on.
fn macro_inputs(label: &str) -> Inputs {
    let dir = common::macro_scenarios(label, SYNTHETIC);
    load(&dir)
        .with_platforms(&dir, true)
        .unwrap()
        .with_macro(&dir, true)
        .unwrap()
}

fn macro_session(label: &str, seed: u64) -> Sim<ReplaySource> {
    macro_inputs(label).session(Some(seed), true).unwrap().2
}

/// The print times of the fixture and their windows, one per second, in order (all of the day's).
fn fixture_windows() -> Vec<(SimTime, Window)> {
    let day = macro_inputs("windows").day(1);
    assert!(day.prints.iter().all(|p| p.print.id.starts_with("SYN_")));
    Window::by_time(day.prints.iter().map(|p| (p.time, p.importance)))
}

/// No dealer price on any outright or spread book.
fn no_dealer_price(sim: &Sim<ReplaySource>) -> Result<(), String> {
    let dealer = |p: Party| matches!(p, Party::Dealer(_));
    for (i, tenor) in sim.pillars().iter().enumerate() {
        for side in [Side::Buy, Side::Sell] {
            if let Some(px) = sim.order_book(i).best_where(side, dealer) {
                return Err(format!("{tenor} {side:?} at {px:?}"));
            }
        }
    }
    for spread in SpreadId::listed() {
        let Some(book) = sim.spread_book(spread) else {
            continue;
        };
        for side in [Side::Buy, Side::Sell] {
            if let Some(px) = book.best_where(side, dealer) {
                return Err(format!("{spread:?} {side:?} at {px:?}"));
            }
        }
    }
    Ok(())
}

#[test]
fn the_synthetic_day_loads_with_its_platforms_and_draws_per_seed() {
    let windows = fixture_windows();
    assert_eq!(
        windows.len(),
        9,
        "nine seconds, the IT and EA flashes in one"
    );
    let actuals = |seed| {
        let day = macro_inputs("draws").day(seed);
        let ppi = day
            .prints
            .iter()
            .find(|p| p.print.id == "SYN_EA_PPI")
            .unwrap();
        ppi.print.actual
    };
    assert_eq!(actuals(1).to_bits(), actuals(1).to_bits());
    assert!((1..=10).any(|s| (actuals(s) - actuals(1)).abs() > 0.05));
    // The IT flash comes before the EA flash of its second.
    let day = macro_inputs("order").day(1);
    let at_eleven: Vec<&str> = day
        .prints
        .iter()
        .filter(|p| p.time == SimTime::from_hms(11, 0, 0))
        .map(|p| p.print.id.as_str())
        .collect();
    assert_eq!(at_eleven[0], "SYN_IT_FLASH", "{at_eleven:?}");
}

#[test]
fn stale_quotes_are_pulled_around_every_macro_print() {
    for seed in [1, 2] {
        let mut sim = macro_session("pulled", seed).with_spreads(true);
        let mut quoted = 0;
        for (t, w) in fixture_windows() {
            // Dealers quote before the pull (the check is not empty)...
            sim.run_until(t.plus(-w.pull_ms - 30 * SimTime::SECOND), false);
            quoted += usize::from(no_dealer_price(&sim).is_err());
            // ...every dealer is out by the second before the print, and none is back before its
            // window's earliest return.
            sim.run_until(t.plus(-SimTime::SECOND), false);
            no_dealer_price(&sim)
                .map_err(|e| format!("seed {seed}, {t} - 1s: {e}"))
                .unwrap();
            sim.run_until(t.plus((w.back_s.0 - 1) * SimTime::SECOND), false);
            let back = t.plus((w.back_s.0 - 1) * SimTime::SECOND);
            no_dealer_price(&sim)
                .map_err(|e| format!("seed {seed}, {back}: {e}"))
                .unwrap();
        }
        assert!(
            quoted >= 7,
            "seed {seed}: dealers quoted before only {quoted} prints"
        );
    }
}

#[test]
fn rfqs_open_at_a_macro_print_are_cancelled() {
    let prints: Vec<SimTime> = fixture_windows().iter().map(|(t, _)| *t).collect();
    let (mut cancelled, mut total) = (0, 0);
    for seed in 1..=10 {
        let mut sim = macro_session("rfqs", seed);
        sim.run_until(SimTime::from_hms(23, 0, 0), false);
        let events = sim.take_events();
        let mut asked: std::collections::BTreeMap<u64, SimTime> = Default::default();
        for r in &events {
            match &r.event {
                Event::RfqIn { rfq_id, .. } => {
                    total += 1;
                    asked.insert(*rfq_id, r.t);
                }
                Event::RfqDone { rfq_id, .. } | Event::RfqNoTrade { rfq_id } => {
                    let from = asked.remove(rfq_id).unwrap();
                    // No RFQ lives across a print: asked before it, it ends by its second.
                    let across = prints.iter().find(|p| from < **p && r.t > **p);
                    assert!(
                        across.is_none(),
                        "seed {seed}: RFQ {rfq_id} {from} → {}",
                        r.t
                    );
                    if matches!(r.event, Event::RfqNoTrade { .. }) && prints.contains(&r.t) {
                        cancelled += 1;
                    }
                }
                _ => {}
            }
        }
    }
    println!("RFQs: {total}, cancelled at a macro print: {cancelled}");
    assert!(total > 0, "no RFQ at all: the test checks nothing");
}

#[test]
fn no_check_in_a_macro_print_window() {
    let windows = fixture_windows();
    let mut checks = 0;
    for seed in 1..=3 {
        let mut sim = macro_session("checks", seed)
            .with_brokers(true)
            .with_colour(true);
        sim.run_until(SimTime::from_hms(23, 0, 0), false);
        for r in sim.take_events() {
            let quiet = windows.iter().find(|(t, w)| w.quiet(*t, r.t));
            match (&r.event, quiet) {
                (Event::BrokerCheck { .. }, Some((t, _))) => {
                    panic!("seed {seed}: check at {} for {t}", r.t)
                }
                (Event::Colour { .. } | Event::WorkupOpen { .. }, Some((t, _))) => {
                    panic!("seed {seed}: colour or work-up at {} for {t}", r.t)
                }
                (Event::BrokerCheck { .. }, None) => checks += 1,
                _ => {}
            }
        }
    }
    assert!(checks > 0, "no check at all: the test checks nothing");
}

#[test]
fn oil_inventories_move_brent_at_the_print_and_keep_the_anchors() {
    let brent = |label: &str, macro_on: bool, seed: u64| {
        let dir = common::macro_scenarios(label, SYNTHETIC);
        let (_, _, mut sim) = load(&dir)
            .with_macro(&dir, macro_on)
            .unwrap()
            .session(Some(seed), true)
            .unwrap();
        sim.run_until(SimTime::from_hms(18, 30, 0), false);
        let mut ticks = Vec::new();
        for r in sim.take_events() {
            if let Event::DriverTick {
                driver: infl_core::DriverId::Brent,
                value,
            } = r.event
            {
                ticks.push((r.t, value));
            }
        }
        ticks
    };
    let at = |ticks: &[(SimTime, f64)], t: SimTime| ticks.iter().rfind(|(u, _)| *u <= t).unwrap().1;
    let eia = SimTime::from_hms(16, 0, 0);
    let five = SimTime::from_hms(17, 0, 0);
    let mut jumped = 0;
    for seed in 1..=4 {
        let (off, on) = (
            brent("brent_off", false, seed),
            brent("brent_on", true, seed),
        );
        // Up to the print, the same path.
        let before = eia.plus(-5_000);
        assert_eq!(at(&off, before).to_bits(), at(&on, before).to_bits());
        // At 16:00, on is off times (1 − 0.4·z %), z the surprise in sd of 3 mb; ticks are in
        // cents (`infl-data` replay), 0.0125 % of 80 USD each side.
        let day = macro_inputs("eia").day(seed);
        let eia_print = day.prints.iter().find(|p| p.print.id == "SYN_EIA_CRUDE");
        let print = &eia_print.unwrap().print;
        let z = ((print.actual - print.consensus) / 3.0).clamp(-4.0, 4.0);
        let jump = 100.0 * (at(&on, eia) / at(&off, eia) - 1.0);
        assert!(
            (jump - (-0.4 * z)).abs() < 0.025,
            "seed {seed}: {jump}% for z {z}"
        );
        jumped += usize::from(z.abs() > 0.1);
        // The 17:00 anchor exact in both.
        assert!((at(&on, five) - 83.4).abs() < 1e-9 && (at(&off, five) - 83.4).abs() < 1e-9);
    }
    assert!(
        jumped > 0,
        "no seed drew a surprise: the test checks nothing"
    );
}

#[test]
fn debrief_has_one_line_per_print() {
    use infl_sim::debrief::Debrief;
    let end = SimTime::from_hms(18, 0, 0);
    // A drawn figure is rounded: one can land on its consensus (the lesson `macro` asks the player
    // to find a print's line in the debrief). The first seed with such a print; the EA flash is
    // judged against its effective consensus, so not it.
    let at_consensus = |p: &infl_scenario::ScheduledPrint| {
        p.print.kind != infl_core::PrintKind::HicpFlashHeadline
            && (p.print.actual - p.print.consensus).abs() < 1e-9
    };
    let (seed, day) = (1..=10)
        .map(|seed| (seed, macro_inputs("debrief_day").day(seed)))
        .find(|(_, day)| day.prints.iter().any(at_consensus))
        .expect("a print at its consensus in ten seeds");
    let flat = day.prints.iter().find(|p| at_consensus(p)).unwrap();
    let sim = macro_session("debrief", seed);
    let d = Debrief::run(sim, &[], end).unwrap();
    let lines: Vec<String> = d.moves.iter().map(|m| m.text()).collect();
    let played = day.prints.iter().filter(|p| p.time <= end).count();
    assert!(played >= 10, "{played}");
    assert_eq!(d.moves.len(), played, "seed {seed}: {lines:#?}");
    let line = d
        .moves
        .iter()
        .find(|m| m.print.id == flat.print.id)
        .map(|m| m.text());
    assert!(
        line.as_ref().is_some_and(|l| l.contains("no surprise")),
        "seed {seed}, {}: {lines:#?}",
        flat.print.id
    );
    // Off: no line.
    let dir = common::macro_scenarios("debrief_off", SYNTHETIC);
    let (_, _, off) = load(&dir).session(Some(seed), true).unwrap();
    assert!(Debrief::run(off, &[], end).unwrap().moves.is_empty());
}

#[test]
fn a_played_session_with_macro_replays_identically() {
    use infl_core::{Command, Instrument, Tenor};
    use infl_sim::{player_commands, replay_commands};
    let end = SimTime::from_hms(12, 0, 0);
    let mut sim = macro_session("replay", 9).with_spreads(true);
    let two = Instrument::HicpZc(Tenor::years(2).unwrap());
    for (h, m, side) in [(8, 1, Side::Buy), (9, 5, Side::Sell), (11, 2, Side::Buy)] {
        sim.run_until(SimTime::from_hms(h, m, 0), false);
        let _ = sim.command(Command::Aggress {
            instr: two,
            side,
            size_mm: 25,
        });
    }
    sim.run_until(end, false);
    let events = sim.take_events();
    let commands = player_commands(&events);
    assert_eq!(commands.len(), 3);
    let mut again = macro_session("replay", 9).with_spreads(true);
    let replayed = replay_commands(&mut again, &commands, end).unwrap();
    assert_eq!(hash_events(&replayed), hash_events(&events));
    // And the day differs from the one without macro prints.
    let dir = common::macro_scenarios("replay_off", SYNTHETIC);
    let (_, _, mut off) = load(&dir).session(Some(9), true).unwrap();
    let off = replay_commands(&mut off, &commands, end).unwrap();
    assert_ne!(hash_events(&off), hash_events(&events));
}

/// One FR CPI flash at 10:00, 1.6 against 1.0 (+0.6 pp, 3 sd of 0.2), on 3 March.
const FR_CPI: &str = r#"
[[prints]]
id = "SYN_FR_CPI"
time = "10:00"
kind = "fr_cpi_flash"
reference_month = "2026-02"
actual = 1.6
consensus = 1.0
prior = 0.9
importance = 2
source = "synthetic test fixture"
status = "synthetic"
"#;

#[test]
fn a_fr_cpi_surprise_moves_the_fr_curve_by_its_own_jump() {
    // FR CPI +0.6 pp at 2y (spec §2.2): the FR curve takes flash_jump_bp(2, 0.6, 0) = 100·0.7·0.6/2
    // = 21 bp, the EA curve β_FR^CPI·0.6 = 0.194·0.6 = 0.1164 pp, 100·0.7·0.1164/2 = 4.074 bp; the
    // FR–EA spread takes the rest, 21 − 4.074 = 16.926 bp.
    let dir = common::macro_scenarios("fr_cpi", FR_CPI);
    let fr = root().join("data/fixings/frcpixt_fr_i15.csv");
    let (_, _, mut sim) = load(&dir)
        .with_frcpi(&dir, &fr, true)
        .unwrap()
        .with_macro(&dir, true)
        .unwrap()
        .session(Some(7), true)
        .unwrap();
    let y2 = infl_core::Tenor::years(2).unwrap();
    let (fr_ea, fr_zc, ea) = (
        infl_core::Instrument::FrEa(y2),
        infl_core::Instrument::FrZc(y2),
        infl_core::Instrument::HicpZc(y2),
    );
    let read = |sim: &Sim<ReplaySource>| {
        (
            sim.fr_mid_bp(fr_ea).unwrap(),
            sim.fr_mid_bp(fr_zc).unwrap() - sim.mark_bp(ea),
            sim.fr_spread_factor_bp().unwrap(),
        )
    };
    sim.run_until(SimTime::from_hms(9, 57, 0), false);
    let before = read(&sim);
    sim.run_until(SimTime::from_hms(10, 5, 0), false);
    let after = read(&sim);
    let factor = after.2 - before.2;
    for (what, moved) in [
        ("FR-EA line", after.0 - before.0),
        ("FR ZC over EA", after.1 - before.1),
    ] {
        let rest = moved - factor;
        assert!((rest - 16.926).abs() < 1.0, "{what}: {rest:.3} bp");
    }
}

#[test]
fn the_ea_residual_is_not_predictable_from_the_national_flashes() {
    // The read-across assumes s_EA = β_DE·s_DE + β_IT·s_IT + ε with ε orthogonal to the national
    // surprises. On the synthetic day the EA flash is drawn per seed, then DE (10:00) and IT
    // (11:00) given it: over seeds the residual r = s_EA − Σβ·s must not correlate with either.
    // Drawn independently given s_EA, Cov(r, s_DE) = −b_DE·β_IT·b_IT/V with b = β·sd² = 0.01496,
    // 0.00916, V = sd_EA² = 0.01: −0.0031, corr ≈ −0.33 (IT: −0.0051, corr ≈ −0.53). Rounding the
    // actuals to 0.1 pp leaves |corr| ≈ 0.02; 2,000 seeds give a noise of 0.022.
    let inputs = macro_inputs("residual");
    let m = infl_market::MacroParams::default();
    let surprise = |day: &infl_scenario::Scenario, kind| {
        day.prints
            .iter()
            .find(|p| p.print.kind == kind)
            .unwrap()
            .print
            .surprise()
    };
    use infl_core::PrintKind::{DeHicpFlash, HicpFlashHeadline, ItHicpFlash};
    let (mut r, mut de, mut it) = (Vec::new(), Vec::new(), Vec::new());
    for seed in 1..=2000 {
        let day = inputs.day(seed);
        let (e, d, i) = (
            surprise(&day, HicpFlashHeadline),
            surprise(&day, DeHicpFlash),
            surprise(&day, ItHicpFlash),
        );
        r.push(e - m.beta_de * d - m.beta_it * i);
        de.push(d);
        it.push(i);
    }
    let corr = |x: &[f64], y: &[f64]| {
        let n = x.len() as f64;
        let (mx, my) = (x.iter().sum::<f64>() / n, y.iter().sum::<f64>() / n);
        let c: f64 = x.iter().zip(y).map(|(a, b)| (a - mx) * (b - my)).sum();
        let v = |z: &[f64], m: f64| z.iter().map(|a| (a - m).powi(2)).sum::<f64>();
        c / (v(x, mx) * v(y, my)).sqrt()
    };
    let (c_de, c_it, c_nat) = (corr(&r, &de), corr(&r, &it), corr(&de, &it));
    assert!(c_de.abs() < 0.1, "corr(r, s_DE) = {c_de}");
    assert!(c_it.abs() < 0.1, "corr(r, s_IT) = {c_it}");
    // And the national surprises are independent, as the model's prior has them.
    assert!(c_nat.abs() < 0.1, "corr(s_DE, s_IT) = {c_nat}");
}

#[test]
fn the_eia_jump_follows_the_session_params() {
    // A session built with `eia_brent_pct_per_sd` = 0: the EIA print moves Brent by 0 % per sd,
    // so its Brent is the one of the same day without the print, tick for tick.
    let fx = infl_curves::FixingSeries::from_csv_str(
        &std::fs::read_to_string(root().join("data/fixings/hicpxt_ea_i15.csv")).unwrap(),
    )
    .unwrap();
    let mut params = infl_market::MarketParams::default();
    params.macro_prints.eia_brent_pct_per_sd = 0.0;
    let brent = |day: &infl_scenario::Scenario| {
        let mut sim = infl_sim::build_session(day, 3, &fx, params.clone(), false).unwrap();
        sim.run_until(SimTime::from_hms(18, 30, 0), false);
        let ticks = sim.take_events().into_iter().filter_map(|r| match r.event {
            Event::DriverTick {
                driver: infl_core::DriverId::Brent,
                value,
            } => Some((r.t, value.to_bits())),
            _ => None,
        });
        ticks.collect::<Vec<_>>()
    };
    let day = macro_inputs("eia_params").day(3);
    let eia = day.prints.iter().find(|p| p.print.id == "SYN_EIA_CRUDE");
    assert!(
        eia.is_some_and(|p| p.print.surprise().abs() > 0.1),
        "seed 3 draws a surprise"
    );
    let mut without = day.clone();
    without
        .prints
        .retain(|p| p.print.kind != infl_core::PrintKind::EiaCrudeStocks);
    assert!(brent(&day) == brent(&without), "the EIA print moved Brent");
}

#[test]
fn a_draw_is_conditioned_on_every_fixed_flash_whatever_its_time() {
    // IT's actual fixed at 1.5 (0.3 above its consensus), DE drawn given the EA flash. The model
    // conditions DE on the EA flash and on IT, whichever prints first: swapping their times must
    // give the same DE figure, seed for seed (its draw is on its own stream, `macro/SYN_DE_FLASH`).
    let fixed = SYNTHETIC.replace("consensus = 1.2\n", "consensus = 1.2\nactual = 1.5\n");
    let swapped = fixed
        .replace(
            "time = \"10:00\"\nkind = \"de_hicp_flash\"",
            "time = \"11:00\"\nkind = \"de_hicp_flash\"",
        )
        .replace(
            "time = \"11:00\"\nkind = \"it_hicp_flash\"",
            "time = \"10:00\"\nkind = \"it_hicp_flash\"",
        );
    assert!(fixed != SYNTHETIC && swapped != fixed);
    let de = |label: &str, text: &str| {
        let dir = common::macro_scenarios(label, text);
        let inputs = load(&dir).with_macro(&dir, true).unwrap();
        (1..=20)
            .map(|seed| {
                let day = inputs.day(seed);
                let p = day.prints.iter().find(|p| p.print.id == "SYN_DE_FLASH");
                p.unwrap().print.actual
            })
            .collect::<Vec<f64>>()
    };
    let (it_last, it_first) = (de("fixed_it_last", &fixed), de("fixed_it_first", &swapped));
    let same = it_last
        .iter()
        .zip(&it_first)
        .all(|(a, b)| (a - b).abs() < 1e-9);
    assert!(same, "IT after DE {it_last:?}\nIT before DE {it_first:?}");
}

#[test]
fn with_macro_the_head_of_desk_names_the_print() {
    // Long 2y and 5y ahead of the synthetic ECB decision (14:15, importance 3): the head of desk asks to
    // cut before it, by its name, not "before the flash".
    let mut sim = macro_session("hod", 1);
    sim.run_until(SimTime::from_hms(13, 58, 0), false);
    for line in ["lift 2y 100", "lift 5y 100"] {
        sim.command(line.parse().unwrap()).unwrap();
    }
    sim.run_until(SimTime::from_hms(14, 14, 0), false);
    let said: Vec<String> = sim
        .take_events()
        .into_iter()
        .filter_map(|r| match r.event {
            Event::HodMessage { text } if text.starts_with("ECB rate decision in") => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(said.len(), 1, "{said:#?}");
    assert!(
        said[0].ends_with("Cut your front end before the ECB rate decision."),
        "{}",
        said[0]
    );
}

#[test]
fn a_journal_of_main_with_macro_keeps_its_head_of_desk_text() {
    // The shipped day, macro on, as `infl-cli play 2026-03-03 --macro --seed 1` of main d3da6ba
    // played it: `lift 2y 100` and `lift 5y 100` at 07:00:50 (the first RFQ stopped the run).
    // That journal holds, at 10:45 (seq 8692), the HoD text pinned below: a replay must give it
    // back word for word, or `infl-cli replay` diverges and `infl-cli debrief` refuses it.
    let dir = root().join("scenarios");
    let (_, _, mut sim) = load(&dir)
        .with_platforms(&dir, true)
        .unwrap()
        .with_macro(&dir, true)
        .unwrap()
        .session(Some(1), true)
        .unwrap();
    sim.run_until(SimTime::from_hms(7, 0, 50), false);
    for line in ["lift 2y 100", "lift 5y 100"] {
        sim.command(line.parse().unwrap()).unwrap();
    }
    sim.run_until(SimTime::from_hms(10, 46, 0), false);
    let said: Vec<String> = sim
        .take_events()
        .into_iter()
        .filter_map(|r| match r.event {
            Event::HodMessage { text } if text.starts_with("Flash HICP in") => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(
        said,
        [
            "Flash HICP in 15 min and you're running +17k/bp in 2s-5s. Cut your front end before \
          the flash."
        ]
    );
}

#[test]
fn a_synthetic_ea_flash_is_drawn_given_the_fixed_national_flashes() {
    // The model of `MacroParams::across_draw`: s_EA = Σ β_c·s_c + ε, the national surprises s_c
    // independent N(0, sd_c²), ε independent of them. IT fixed at s_IT = 1.5 − 1.2 = +0.3 pp, EA
    // and DE drawn. Then E[s_EA | s_IT] = β_IT·0.3 = 0.229·0.3 = 0.0687 pp (variance
    // 0.1² − 0.229²·0.2² = 0.0079), and s_DE, independent of s_IT, keeps E[s_DE | s_IT] = 0 once
    // the EA flash is integrated out. Means over 2,000 seeds: standard errors about
    // 0.089/√2000 = 0.002 pp (EA) and 0.2/√2000 = 0.0045 pp (DE); tolerance 0.015 pp for both.
    let fixed = SYNTHETIC.replace("consensus = 1.2\n", "consensus = 1.2\nactual = 1.5\n");
    assert!(fixed != SYNTHETIC);
    let dir = common::macro_scenarios("fixed_it_means", &fixed);
    let inputs = load(&dir).with_macro(&dir, true).unwrap();
    let n = 2_000;
    let (mut ea, mut de) = (0.0, 0.0);
    for seed in 1..=n {
        let day = inputs.day(seed);
        let s = |id: &str| {
            let p = day.prints.iter().find(|p| p.print.id == id).unwrap();
            p.print.actual - p.print.consensus
        };
        assert!((s("SYN_IT_FLASH") - 0.3).abs() < 1e-9);
        (ea, de) = (ea + s("SYN_EA_FLASH"), de + s("SYN_DE_FLASH"));
    }
    let (ea, de) = (ea / n as f64, de / n as f64);
    assert!((ea - 0.229 * 0.3).abs() < 0.015, "mean EA surprise {ea:.4}");
    assert!(de.abs() < 0.015, "mean DE surprise {de:.4}");
}
