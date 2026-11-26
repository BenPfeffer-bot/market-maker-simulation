//! The environment: what a bot sees, what it may do, what it earns.

use std::path::{Path, PathBuf};

use infl_bot_api::{
    ACTION_VERSION, Action, Env, EnvConfig, OBSERVATION_VERSION, Observation, Player, run,
};
use infl_core::{Bp8, Command, Event, Instrument, Side, SimTime, Tenor};
use infl_sim::{Inputs, Stop, hash_events};

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

fn config() -> EnvConfig {
    EnvConfig::new(
        root().join("scenarios"),
        "2026-03-03",
        root().join("data/fixings/hicpxt_ea_i15.csv"),
    )
}

fn env() -> Env {
    Env::new(
        config()
            .with_bank("NRV")
            .with_auctions(true)
            .with_spreads(true),
    )
    .unwrap()
}

fn zc(y: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(y).unwrap())
}

fn act(commands: impl IntoIterator<Item = Command>) -> Action {
    Action::of(commands)
}

/// The script does not go near its limits, where the environment refuses what a hand may send.
const SMALL_MM: i64 = 25;

/// Quotes every client of a small size a little off the mark, and lifts the 10y once.
#[derive(Default)]
struct Script {
    lifted: bool,
}

/// What the script does, from what any player sees.
fn decide(lifted: &mut bool, t: SimTime, rfqs: &[(u64, Side, f64)]) -> Vec<Command> {
    let mut out = Vec::new();
    for (rfq_id, client_side, mark) in rfqs {
        let px = match client_side {
            Side::Buy => Bp8(((mark + 0.5) * 8.0).ceil() as i64),
            Side::Sell => Bp8(((mark - 0.5) * 8.0).floor() as i64),
        };
        out.push(Command::QuoteRfq {
            rfq_id: *rfq_id,
            px,
        });
    }
    if !*lifted && t >= SimTime::from_hms(9, 0, 0) {
        *lifted = true;
        out.push(Command::Aggress {
            instr: zc(10),
            side: Side::Buy,
            size_mm: 10,
        });
    }
    out
}

impl Player for Script {
    fn act(&mut self, obs: &Observation) -> Action {
        let mark = |i| {
            obs.instruments
                .iter()
                .find(|x| x.instr == i)
                .unwrap()
                .mark_bp
        };
        let rfqs: Vec<(u64, Side, f64)> = obs
            .rfqs
            .iter()
            .filter(|r| r.quoted.is_none() && r.size_mm <= SMALL_MM)
            .map(|r| (r.rfq_id, r.client_side, mark(r.instr)))
            .collect();
        act(decide(&mut self.lifted, obs.t, &rfqs))
    }
}

#[test]
fn a_bot_through_the_api_leaves_the_same_journal_as_commands() {
    for bank in [None, Some("NRV")] {
        let mut config = config().with_auctions(true).with_spreads(true);
        config.bank = bank.map(str::to_owned);
        let step = config.decision_ms;
        let mut env = Env::new(config).unwrap();
        let mut script = Script::default();
        let mut obs = env.reset(7);
        loop {
            let step = env.step(&script.act(&obs));
            assert!(
                step.observation.refused.is_empty(),
                "{:?}",
                step.observation.refused
            );
            obs = step.observation;
            if step.done {
                break;
            }
        }
        let by_api = env.take_events();

        // The same by hand.
        let dir = root().join("scenarios");
        let fixings = root().join("data/fixings/hicpxt_ea_i15.csv");
        let inputs = Inputs::load(&dir, "2026-03-03", &fixings).unwrap();
        let (_, _, sim) = inputs
            .with_bank(&dir, bank)
            .unwrap()
            .session(Some(7), true)
            .unwrap();
        let mut sim = sim.with_spreads(true);
        let mut lifted = false;
        sim.run_until(sim.config().start, false);
        while !sim.is_over() {
            let rfqs: Vec<(u64, Side, f64)> = sim
                .player_rfqs()
                .iter()
                .filter(|r| {
                    !r.quotes.contains_key(&infl_core::Party::Player) && r.size_mm <= SMALL_MM
                })
                .map(|r| (r.id, r.client_side, sim.mark_bp(r.instr)))
                .collect();
            for cmd in decide(&mut lifted, sim.time(), &rfqs) {
                let _ = sim.command(cmd);
            }
            let until = sim.time().plus(step);
            let _: Stop = sim.run_until(until, true);
        }
        let by_hand = sim.take_events();
        assert!(
            by_api
                .iter()
                .any(|r| matches!(r.event, Event::PlayerCommand { .. }))
        );
        assert_eq!(hash_events(&by_api), hash_events(&by_hand), "{bank:?}");
    }
}

#[test]
fn a_reset_starts_afresh_from_its_seed() {
    let mut env = env();
    let first = env.reset(3);
    for _ in 0..50 {
        env.step(&act([]));
    }
    let a = env.take_events();
    assert_eq!(env.reset(3), first);
    for _ in 0..50 {
        env.step(&act([]));
    }
    assert_eq!(hash_events(&a), hash_events(&env.take_events()));
    env.reset(4);
    for _ in 0..50 {
        env.step(&act([]));
    }
    assert_ne!(hash_events(&a), hash_events(&env.take_events()));
}

#[test]
fn the_rewards_of_a_day_sum_to_its_exit_pnl_inside_the_limits() {
    let mut env = env();
    let mut obs = env.reset(7);
    let mut script = Script::default();
    let mut sum = 0.0;
    let mut penalties = 0.0;
    loop {
        let step = env.step(&script.act(&obs));
        sum += step.reward;
        penalties += step.penalty;
        obs = step.observation;
        if step.done {
            break;
        }
    }
    assert!(env.is_done());
    assert!(obs.risk.exit_pnl.abs() > 1.0, "it traded");
    assert!(
        (sum + penalties - obs.risk.exit_pnl).abs() < 1e-3,
        "{sum} {penalties}"
    );
    // Over: nothing more happens.
    let step = env.step(&act([Command::CancelAll]));
    assert!(step.done && step.reward.abs() < 1e-12);
}

#[test]
fn the_penalty_is_the_excess_over_the_limits_by_the_minute() {
    let cfg = config();
    // 110 % of the 5y bucket and 120 % of the total, for 30 s: 0.3 × 0.5 min × the rate.
    let got = cfg.penalty(&[0.2, 1.1, 1.0, 0.0, 0.0, 0.0], 1.2, 30_000);
    assert!((got - 0.15 * cfg.breach_eur_per_min).abs() < 1e-6, "{got}");
    assert!(cfg.penalty(&[1.0; 6], 1.0, 60_000).abs() < 1e-12);
}

#[test]
fn hard_limits_are_rules_a_bot_cannot_break() {
    let mut env = env();
    env.reset(7);
    // NRV: 180k per bucket. 10y, about 920 EUR/bp per mm: 195mm at most.
    let buy = |mm| Command::Post {
        instr: zc(10),
        side: Side::Buy,
        px: Bp8(1_500),
        size_mm: mm,
    };
    let step = env.step(&act([buy(300)]));
    assert_eq!(step.observation.refused.len(), 1);
    assert!(
        step.observation.refused[0].contains("10y limit"),
        "{:?}",
        step.observation.refused
    );
    assert!(step.observation.orders.is_empty());
    // Nothing of it in the journal.
    let sent = |e: &mut Env| {
        let events = e.take_events();
        events
            .iter()
            .filter(|r| matches!(r.event, Event::PlayerCommand { .. }))
            .count()
    };
    assert_eq!(sent(&mut env), 0);
    // Two orders that are inside the limit one by one, not together.
    let step = env.step(&act([buy(150), buy(150)]));
    assert_eq!(step.observation.orders.len(), 1);
    assert_eq!(step.observation.refused.len(), 1);
    // The other side is free, and so are cancels.
    let sell = Command::Post {
        instr: zc(10),
        side: Side::Sell,
        px: Bp8(2_500),
        size_mm: 150,
    };
    let step = env.step(&act([sell, Command::CancelAll]));
    assert!(
        step.observation.refused.is_empty(),
        "{:?}",
        step.observation.refused
    );
    assert!(step.observation.orders.is_empty());
    assert_eq!(sent(&mut env), 3);
    // Quotes to clients and spreads count too.
    let spread = Command::PostSpread {
        spread: "5s10s".parse().unwrap(),
        side: Side::Buy,
        px: Bp8(-200),
        size_mm: 300,
    };
    let step = env.step(&act([spread]));
    assert_eq!(step.observation.refused.len(), 1);
}

#[test]
fn an_rfq_stops_the_clock_and_is_shown_without_its_limit_or_its_panel() {
    let mut env = env();
    let mut obs = env.reset(7);
    while obs.rfqs.is_empty() {
        let step = env.step(&act([]));
        assert!(!step.done);
        obs = step.observation;
    }
    let r = &obs.rfqs[0];
    assert!(r.ms_left > 0 && r.size_mm > 0 && !r.client.is_empty());
    assert!(r.rivals <= 5);
    let step = env.step(&act([Command::PassRfq { rfq_id: r.rfq_id }]));
    assert!(step.observation.rfqs.iter().all(|x| x.rfq_id != r.rfq_id));
}

/// Every field, so that a new one is a decision: none is hidden from a player at a desk.
fn every_field(o: &Observation) {
    let infl_bot_api::Observation {
        version: _,
        t: _,
        end: _,
        instruments,
        spreads,
        rfqs,
        orders,
        auction,
        risk,
        brent: _,
        prints: _,
        tape,
        fills,
        refused: _,
    } = o;
    for i in instruments {
        let infl_bot_api::InstrumentObs {
            instr: _,
            bid: _,
            offer: _,
            mark_bp: _,
            position_mm: _,
        } = i;
    }
    for s in spreads {
        let infl_bot_api::SpreadObs {
            spread: _,
            bid: _,
            offer: _,
        } = s;
    }
    for r in rfqs {
        let infl_bot_api::RfqObs {
            rfq_id: _,
            client: _,
            instr: _,
            client_side: _,
            size_mm: _,
            ms_left: _,
            rivals: _,
            quoted: _,
        } = r;
    }
    for x in orders {
        let infl_bot_api::OrderObs {
            order_id: _,
            what: _,
            side: _,
            px: _,
            size_mm: _,
        } = x;
    }
    for a in auction {
        let infl_bot_api::AuctionObs {
            instr: _,
            frozen_mid: _,
            flashing: _,
            own: _,
            ms_left: _,
        } = a;
    }
    let infl_bot_api::RiskObs {
        bucket_dv01: _,
        bucket_usage: _,
        total_dv01: _,
        total_usage: _,
        pnl: _,
        exit_pnl: _,
        stop_usage: _,
        stopped_out: _,
    } = risk;
    for x in tape {
        let infl_bot_api::TapeObs {
            what: _,
            side: _,
            px: _,
            size_mm: _,
        } = x;
    }
    for x in fills {
        let infl_bot_api::FillObs {
            instr: _,
            side: _,
            px: _,
            size_mm: _,
        } = x;
    }
}

#[test]
fn an_observation_holds_nothing_hidden() {
    let mut env = env();
    let mut obs = env.reset(42);
    let mut script = Script::default();
    let (mut tape, mut fills, mut auctions) = (0, 0, 0);
    loop {
        every_field(&obs);
        let text = format!("{obs:?}");
        // No trader's name, no other dealer's order, no limit of a client.
        for hidden in [
            "Dealer", "DLR", "fair", "informed", "believed", "panel", "limit:",
        ] {
            assert!(!text.contains(hidden), "{hidden} in {text}");
        }
        // No number is the latent fair.
        for (k, tenor) in env.sim().pillars().iter().enumerate() {
            let shown = obs.instruments.iter().find(|x| x.instr.tenor() == *tenor);
            let off = shown.unwrap().mark_bp - env.sim().market().fair_bp(k);
            // At the open the fair is on the grid, where a mid may be too.
            let open = env.sim().time() == env.sim().config().start;
            assert!(open || off.abs() > 1e-12, "{tenor} {}", obs.t);
        }
        tape += obs.tape.len();
        fills += obs.fills.len();
        auctions += obs.auction.len();
        let step = env.step(&script.act(&obs));
        obs = step.observation;
        if step.done {
            break;
        }
    }
    assert!(
        tape > 0 && fills > 0 && auctions > 0,
        "{tape} {fills} {auctions}"
    );
}

#[test]
fn the_contract_has_a_version() {
    let mut env = env();
    assert_eq!(env.reset(1).version, OBSERVATION_VERSION);
    assert_eq!(act([]).version, ACTION_VERSION);
    // An action of another version is refused whole.
    let mut future = act([Command::CancelAll]);
    future.version += 1;
    let step = env.step(&future);
    assert!(
        step.observation.refused[0].contains("version"),
        "{:?}",
        step.observation.refused
    );
}

#[test]
fn every_option_runs_a_whole_day() {
    for auctions in [false, true] {
        for spreads in [false, true] {
            for bank in [None, Some("CLG")] {
                let mut c = config().with_auctions(auctions).with_spreads(spreads);
                c.bank = bank.map(str::to_owned);
                let mut env = Env::new(c).unwrap();
                let total = run(&mut env, 11, &mut Script::default());
                assert!(total.is_finite() && env.is_done());
            }
        }
    }
}

#[test]
fn a_bad_config_is_an_error() {
    assert!(Env::new(config().with_bank("XXX")).is_err());
    let mut c = config();
    c.scenario = "nope".into();
    assert!(Env::new(c).is_err());
}
