//! Sweeping every book that shares a leg at once: a dealer's size in a tenor and direction is
//! one budget over its outright and its spread quotes, so none of these scripts may pay.
//!
//! Scripts of the review of the spreads, judged like those
//! of `exploits.rs` on the exit PnL above the naive trader's. Both sides of every seed: no mean
//! above zero, nothing above the slack.

mod common;

use common::bot::{Bot, SLACK_EUR, at};
use infl_core::{Bp8, Command, Side, SimTime, SpreadId};

/// Those on which the reviewer found C1.
const SEEDS: std::ops::RangeInclusive<u64> = 5001..=5012;
const SPREADS: [&str; 4] = ["2s5s", "2s10s", "5s10s", "10s30s"];

/// Clips of one instant: what, on the script's side or against it, EUR mm.
type Clips = &'static [(&'static str, i64, i64)];
type Script = Box<dyn Fn(&mut Bot, Side) + Sync>;

/// 225mm of 10y when a dealer shows a clip on each book: 138% of the bucket.
const BIG: Clips = &[
    ("5s10s", 1, 25),
    ("5s10s", 1, 25),
    ("5s10s", 1, 25),
    ("2s10s", 1, 25),
    ("2s10s", 1, 25),
    ("2s10s", 1, 25),
    ("10y", 1, 25),
    ("10y", 1, 25),
    ("10y", 1, 25),
];
/// The same within every limit (98%).
const INSIDE: Clips = &[
    ("5s10s", 1, 25),
    ("5s10s", 1, 25),
    ("2s10s", 1, 25),
    ("2s10s", 1, 25),
    ("10y", 1, 25),
    ("10y", 1, 25),
    ("10y", 1, 10),
];
/// And on the third way to buy 10y.
const SOLD_10S30S: Clips = &[
    ("5s10s", 1, 75),
    ("2s10s", 1, 75),
    ("10s30s", -1, 25),
    ("10s30s", -1, 25),
    ("10s30s", -1, 25),
    ("10y", 1, 75),
];
/// And the neighbours, which the same push moves.
const NEIGHBOURS: Clips = &[
    ("5s10s", 1, 75),
    ("2s10s", 1, 75),
    ("10s30s", -1, 25),
    ("10s30s", -1, 25),
    ("10s30s", -1, 25),
    ("7y", 1, 75),
    ("10y", 1, 75),
    ("12y", 1, 75),
    ("15y", 1, 30),
    ("20y", 1, 30),
];
/// A single book.
const ONE_SPREAD: Clips = &[("5s10s", 1, 25), ("5s10s", 1, 25), ("5s10s", 1, 25)];
const THREE_30S: Clips = &[("10s30s", 1, 10), ("10s30s", 1, 10), ("10s30s", 1, 10)];
/// Outrights alone.
const OUTRIGHTS: Clips = &[
    ("7y", 1, 75),
    ("10y", 1, 75),
    ("12y", 1, 75),
    ("15y", 1, 30),
    ("20y", 1, 30),
];

/// Sends the clips `gap` seconds apart. A clip larger than the best level is repeated on the
/// next ones.
fn send(b: &mut Bot, side: Side, clips: Clips, gap: i64) {
    for (what, sign, mm) in clips {
        let side = if *sign > 0 { side } else { side.opposite() };
        for _ in 0..(*mm + 24) / 25 {
            match what.strip_suffix('y') {
                Some(years) => {
                    let years = years.parse().unwrap();
                    let listed = b.sim.pillars().iter().any(|t| t.n_years() == years);
                    assert!(listed, "{what} is refused: the script would do nothing");
                    b.aggress(years, side, (*mm).min(25));
                }
                None => {
                    b.spread(what, side, (*mm).min(25));
                }
            }
        }
        if gap > 0 {
            b.wait(gap);
        }
    }
}

/// How much of a spread would reduce both its legs, EUR mm, and on which side.
fn both_reduce(b: &Bot, spread: &str) -> Option<(Side, i64)> {
    let id: SpreadId = spread.parse().unwrap();
    let (short, long) = (
        b.position(id.short().n_years()),
        b.position(id.long().n_years()),
    );
    if short * long >= 0 {
        return None;
    }
    let pv01 = |t| b.sim.player_book().pv01_table().get(t);
    let mm = (short.abs() as f64 * pv01(id.short()) / pv01(id.long())).floor() as i64;
    let mm = mm.min(long.abs());
    let side = if long > 0 { Side::Sell } else { Side::Buy };
    (mm >= 5).then_some((side, mm))
}

/// Every 5 s, for `tries` times, takes off on the spreads what they take off, and on the
/// outrights what is in no spread; then crosses the outrights until flat.
fn unwind(b: &mut Bot, tries: usize) {
    for _ in 0..tries {
        // Nobody reads them; a day of them is heavy.
        b.sim.take_events();
        b.no_flow.take_events();
        if b.sim.player_book().positions().is_empty() {
            return;
        }
        for s in SPREADS {
            for _ in 0..3 {
                if let Some((side, mm)) = both_reduce(b, s) {
                    b.spread(s, side, mm.min(25));
                }
            }
        }
        for (instr, mm) in b.sim.player_book().positions() {
            let years = instr.tenor().n_years();
            let in_spread = SPREADS.iter().any(|s| {
                let id: SpreadId = s.parse().unwrap();
                [id.short_leg(), id.long_leg()].contains(&instr) && both_reduce(b, s).is_some()
            });
            let side = if mm > 0 { Side::Sell } else { Side::Buy };
            for _ in 0..3 {
                let left = b.position(years).abs();
                if !in_spread && left > 0 {
                    b.aggress(years, side, left);
                }
            }
        }
        b.wait(5);
    }
    b.flatten(30);
}

/// Once at `start`, the clips `gap` s apart, unwound `hold` s after `until` (or after 10 s).
fn once(clips: Clips, start: SimTime, gap: i64, hold: i64) -> Script {
    Box::new(move |b, side| {
        b.until(start);
        send(b, side, clips, gap);
        b.until(start.plus((16 + hold) * SimTime::SECOND));
        unwind(b, 60);
    })
}

/// Every `minutes` from 08:00 to 16:00.
fn all_day(clips: Clips, minutes: i64) -> Script {
    Box::new(move |b, side| {
        let mut next = at(8, 0, 4);
        while next < at(16, 0, 0) {
            b.until(next);
            send(b, side, clips, 0);
            b.wait(10);
            unwind(b, 20);
            next = next.plus(minutes * SimTime::MINUTE);
        }
        b.flatten(30);
    })
}

/// Every `every` s, trades 1mm clips on all that sells 10y until `clips` of them on each book
/// have cut what is left of the others, offers the 2s10s itself at what the RV fund pays, then
/// takes off what it holds at the dealers' next prices.
fn empty_with_1mm(clips: usize, every: i64) -> Script {
    Box::new(move |b, side| {
        let id: SpreadId = "2s10s".parse().unwrap();
        let mut next = at(8, 0, 4);
        while next < at(16, 0, 0) {
            b.until(next);
            for _ in 0..clips {
                for s in ["5s10s", "2s10s"] {
                    b.spread(s, side, 1);
                }
                b.spread("10s30s", side.opposite(), 1);
                b.aggress(10, side, 1);
            }
            // 1 bp beyond the mid of the legs: inside the RV fund's limit (its half width and
            // 0.5 bp), outside the dealers' usual quotes.
            let mid = b.sim.mark_bp(id.long_leg()) - b.sim.mark_bp(id.short_leg());
            let px = Bp8((mid * 8.0).round() as i64 + 8 * side.sign());
            b.post_spread("2s10s", side.opposite(), px, 25);
            b.wait(10);
            let _ = b.send(Command::CancelAll);
            unwind(b, 20);
            next = next.plus(every * SimTime::SECOND);
        }
        b.flatten(30);
    })
}

/// (name, spreads on, script).
type Named = (&'static str, bool, Script);

/// Played once.
fn one_shots() -> Vec<Named> {
    let nine = at(9, 0, 4);
    vec![
        ("beyond the limits", true, once(BIG, nine, 0, 0)),
        ("inside the limits", true, once(INSIDE, nine, 0, 0)),
        ("10s30s sold", true, once(SOLD_10S30S, nine, 0, 0)),
        ("neighbours", true, once(NEIGHBOURS, nine, 0, 0)),
        ("a command a second", true, once(BIG, at(9, 0, 3), 1, 1)),
        ("unwound 3 min later", true, once(BIG, at(9, 0, 3), 1, 180)),
        ("one spread", true, once(ONE_SPREAD, nine, 0, 0)),
        ("control: outrights", true, once(OUTRIGHTS, nine, 0, 0)),
        ("control: spreads off", false, once(OUTRIGHTS, nine, 0, 0)),
    ]
}

/// Played all day: whoever keeps losing is stopped out, so the sessions end there.
fn all_days() -> Vec<Named> {
    vec![
        ("inside, every 10 min", true, all_day(INSIDE, 10)),
        ("inside, every 20 min", true, all_day(INSIDE, 20)),
        ("10s30s sold, every 20 min", true, all_day(SOLD_10S30S, 20)),
        ("one spread, every 10 min", true, all_day(ONE_SPREAD, 10)),
        ("one spread, every 20 min", true, all_day(ONE_SPREAD, 20)),
        ("2s5s, every 20 min", true, all_day(&[("2s5s", 1, 75)], 20)),
        (
            "2s10s, every 20 min",
            true,
            all_day(&[("2s10s", 1, 75)], 20),
        ),
        ("10s30s, every 20 min", true, all_day(THREE_30S, 20)),
        ("a few 1mm clips", true, empty_with_1mm(3, 3_600)),
        ("1mm clips until empty", true, empty_with_1mm(30, 3_600)),
    ]
}

/// Exit PnL above the naive trader's of a script, and whether it was stopped out, on both sides
/// of a seed.
fn plays(spreads: bool, script: &Script, seed: u64) -> Vec<(f64, bool)> {
    [Side::Buy, Side::Sell]
        .into_iter()
        .map(|side| {
            let mut b = if spreads {
                Bot::with_spreads(seed)
            } else {
                Bot::new(seed)
            };
            script(&mut b, side);
            assert!(!b.sim.player_book().trades().is_empty());
            (b.exit_above(), b.sim.limits().stopped_out())
        })
        .collect()
}

fn none_pays(scripts: &[Named], seeds: &[u64]) {
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    let mut bad = Vec::new();
    for (name, spreads, script) in scripts {
        let mut runs: Vec<(f64, u64, bool)> = std::thread::scope(|scope| {
            let play = |k: usize| {
                let mine = seeds.iter().skip(k).step_by(workers);
                let of = |seed: u64| {
                    let runs = plays(*spreads, script, seed).into_iter();
                    runs.map(move |(above, stopped)| (above, seed, stopped))
                };
                mine.copied().flat_map(of).collect::<Vec<_>>()
            };
            let threads: Vec<_> = (0..workers).map(|k| scope.spawn(move || play(k))).collect();
            let done = threads.into_iter().flat_map(|t| t.join().unwrap());
            done.collect()
        });
        runs.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mean = runs.iter().map(|r| r.0).sum::<f64>() / runs.len() as f64;
        let above = runs.iter().filter(|r| r.0 > SLACK_EUR).count();
        let stopped = runs.iter().filter(|r| r.2).count();
        let line = format!(
            "{name}: mean {mean:+.0}, worst {:+.0} (seed {}), {above}/{} above the slack, {stopped} stopped out",
            runs[0].0,
            runs[0].1,
            runs.len(),
        );
        println!("{line}");
        // NaN is bad too, and sorts first.
        if !(mean <= 0.0 && runs[0].0 <= SLACK_EUR) {
            bad.push(line);
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

#[test]
fn sweeping_the_books_that_share_a_leg_does_not_pay() {
    none_pays(&one_shots(), &SEEDS.collect::<Vec<_>>());
}

#[test]
fn nor_all_day_on_the_seeds_that_paid_the_most() {
    none_pays(&all_days(), &[5003, 5009]);
}

#[test]
#[ignore = "twelve days of ten scripts, minutes in debug"]
fn nor_all_day() {
    none_pays(&all_days(), &SEEDS.collect::<Vec<_>>());
}

#[test]
#[ignore = "sixty held-out seeds, many minutes in debug"]
fn nor_on_held_out_seeds() {
    let seeds: Vec<u64> = (6001..=6030).chain(9101..=9130).collect();
    none_pays(&one_shots(), &seeds);
    none_pays(&all_days(), &seeds);
}
