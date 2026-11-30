//! The fitness of a trader on real days: the same whatever the number of threads.

use std::collections::BTreeSet;
use std::path::Path;

use infl_agents::policy::Mlp;
use infl_train::fitness::{
    DayResult, DaySpec, Opponent, Setup, Trader, evaluate, held_out_days, train_day,
};
use infl_train::variants::Variant;

fn v(surprise_tenths: i32, brent_mirrored: bool) -> Variant {
    Variant {
        surprise_tenths,
        brent_mirrored,
    }
}

fn pool() -> Vec<Variant> {
    [-2, 0, 2]
        .into_iter()
        .flat_map(|s| [v(s, false), v(s, true)])
        .collect()
}

fn setup(bank: &str, variants: &[Variant]) -> Setup {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("fitness-{bank}"));
    Setup::load(
        &root.join("scenarios"),
        "2026-03-03",
        &root.join("data/fixings/hicpxt_ea_i15.csv"),
        bank,
        &out,
        variants,
    )
    .unwrap()
}

#[test]
fn every_opponent_of_the_pool_is_met_on_six_seeds_in_a_row() {
    let met: BTreeSet<_> = (6..12).map(Opponent::of).collect();
    assert_eq!(met.len(), Opponent::POOL.len());
}

#[test]
fn training_days_draw_every_variant_for_every_opponent() {
    let pool = pool();
    let days: Vec<DaySpec> = (1000..1600).map(|s| train_day(s, &pool)).collect();
    for o in Opponent::POOL {
        let met: BTreeSet<Variant> = days
            .iter()
            .filter(|d| Opponent::of(d.seed) == o)
            .map(|d| d.variant)
            .collect();
        assert_eq!(met.len(), pool.len(), "{o:?}");
    }
    assert!(days.iter().all(|d| pool.contains(&d.variant)));
}

#[test]
fn a_held_out_seed_is_played_down_flat_and_up_with_each_oil() {
    for seed in 1..=30 {
        let days = held_out_days(seed, true);
        assert!(days.iter().all(|d| d.seed == seed));
        let kinds: Vec<(i32, bool)> = days
            .iter()
            .map(|d| (d.variant.surprise_tenths.signum(), d.variant.brent_mirrored))
            .collect();
        let want = [
            (-1, false),
            (0, false),
            (1, false),
            (-1, true),
            (0, true),
            (1, true),
        ];
        assert_eq!(kinds, want);
        // One size for the seed, 1 to 3 tenths.
        let s = days[2].variant.surprise_tenths;
        assert!((1..=3).contains(&s));
        assert!(
            days.iter()
                .all(|d| d.variant.surprise_tenths.abs() == s || d.variant.surprise_tenths == 0)
        );
        // Without the mirror: the first three only.
        assert_eq!(held_out_days(seed, false), days[..3]);
    }
}

#[test]
fn one_thread_and_eight_give_the_same_fitness() {
    let pool = pool();
    let s = setup("KDM", &pool);
    let zeros = vec![0.0; Mlp::n_params(8)];
    let traders = [
        Trader::Rules,
        Trader::Mlp {
            hidden: 8,
            params: &zeros,
        },
    ];
    let days: Vec<DaySpec> = (1..=6).map(|s| train_day(s, &pool)).collect();
    let one = evaluate(&s, &traders, &days, 1);
    let eight = evaluate(&s, &traders, &days, 8);
    let bits = |r: &Vec<Vec<DayResult>>| {
        r.iter()
            .flatten()
            .map(|d| {
                let f = [d.exit_pnl, d.penalty, d.lean, d.close_dv01].map(f64::to_bits);
                (f, d.trades)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(bits(&one), bits(&eight));
    // The bank trades: its PnL is something.
    assert!(one[0].iter().any(|d| d.trades > 0), "{one:?}");
}

#[test]
fn the_player_cannot_be_the_trained_bank() {
    let s = setup("ORS", &[v(0, false)]);
    assert_ne!(s.player(), "ORS");
}

#[test]
fn the_starting_net_plays_as_rules() {
    let pool = pool();
    let s = setup("HLB", &pool);
    let start = infl_train::init::rules_params(8, s.rules_knobs(), 1);
    let traders = [
        Trader::Rules,
        Trader::Mlp {
            hidden: 8,
            params: &start,
        },
    ];
    let days: Vec<DaySpec> = (1..=6).map(|s| train_day(s, &pool)).collect();
    let r = evaluate(&s, &traders, &days, 8);
    for (rules, net) in r[0].iter().zip(&r[1]) {
        assert_eq!(rules.trades, net.trades, "{rules:?} {net:?}");
        assert!(
            (rules.exit_pnl - net.exit_pnl).abs() < 1e-6,
            "{rules:?} {net:?}"
        );
        assert!((rules.lean - net.lean).abs() < 1e-9, "{rules:?} {net:?}");
        for (a, b) in rules.knobs.iter().zip(net.knobs) {
            assert!((a - b).abs() < 1e-9, "{rules:?} {net:?}");
        }
        // Whatever it sees, the starting net gives the same knobs.
        assert!(net.knobs_sd.iter().all(|sd| *sd < 1e-9), "{net:?}");
    }
}

#[test]
fn the_parts_of_a_day_add_up_to_its_exit_pnl() {
    let pool = pool();
    let s = setup("KDM", &pool);
    let days: Vec<DaySpec> = (1..=3).map(|s| train_day(s, &pool)).collect();
    let r = evaluate(&s, &[Trader::Rules], &days, 3);
    for d in &r[0] {
        let parts = d.client_edge + d.street_edge + d.drift + d.exit_cost;
        assert!((parts - d.exit_pnl).abs() < 1e-6, "{d:?}");
        assert!(d.rfqs_won <= d.rfqs_asked && d.rfqs_asked > 0, "{d:?}");
        assert!(d.exit_cost <= 0.0, "{d:?}");
    }
}

#[test]
fn what_the_bank_makes_on_the_player_is_what_the_player_loses_to_it() {
    let pool = pool();
    let s = setup("KDM", &pool);
    // Careless (seed % 6 == 1) and pump-and-dump (3): players that trade.
    let days: Vec<DaySpec> = [1, 3, 7, 9].map(|s| train_day(s, &pool)).to_vec();
    let r = evaluate(&s, &[Trader::Rules], &days, 4);
    assert!(r[0].iter().any(|d| d.vs_player.abs() > 1.0), "{:?}", r[0]);
    for d in &r[0] {
        assert!((d.vs_player + d.player_vs_bank).abs() < 1e-6, "{d:?}");
    }
}
