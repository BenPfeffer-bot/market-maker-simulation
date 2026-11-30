//! The trades rebuilt from the events against the session's own book of the bank.

use std::path::Path;

use infl_agents::policy::Mlp;
use infl_train::fitness::{DaySpec, Setup, Trader, evaluate, train_day};
use infl_train::variants::Variant;

#[test]
fn the_event_ledger_has_the_book_of_the_session() {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let pool: Vec<Variant> = [-2, 0, 2]
        .into_iter()
        .flat_map(|s| {
            [false, true].map(|b| Variant {
                surprise_tenths: s,
                brent_mirrored: b,
            })
        })
        .collect();
    let setup = Setup::load(
        &root.join("scenarios"),
        "2026-03-03",
        &root.join("data/fixings/hicpxt_ea_i15.csv"),
        "KDM",
        &Path::new(env!("CARGO_TARGET_TMPDIR")).join("ledger-variants"),
        &pool,
    )
    .unwrap();
    let zeros = vec![0.0; Mlp::n_params(8)];
    let traders = [
        Trader::Rules,
        Trader::Mlp {
            hidden: 8,
            params: &zeros,
        },
    ];
    let days: Vec<DaySpec> = (1..=6).map(|s| train_day(s, &pool)).collect();
    let r = evaluate(&setup, &traders, &days, 8);
    let mut worst: f64 = 0.0;
    for d in r.iter().flatten() {
        assert!(d.ledger_matches, "{d:?}");
        worst = worst.max((d.exit_pnl - d.ledger_exit_pnl).abs());
    }
    // The two marks differ (the session's closing mark against the mid of everyone but the
    // bank): reported, not bounded.
    println!("max |bank_exit_pnl - ledger exit| over 12 days: {worst:e} EUR");
}
