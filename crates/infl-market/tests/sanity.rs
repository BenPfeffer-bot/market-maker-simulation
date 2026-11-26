//! Market sanity (PLAN.md section 10), on the engine alone with made-up inputs.

use infl_core::{DriverId, MacroPrint, PrintKind, SimTime, Tenor, rng::stream_seed};
use infl_market::{MarketEngine, MarketInput, MarketParams};
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, StandardNormal};

const YEARS: [u32; 12] = [1, 2, 3, 4, 5, 7, 10, 12, 15, 20, 25, 30];
/// The front end: the tenors a headline flash is about.
const FRONT: usize = 5;

/// The shipped pillars on a made-up, inverted opening curve.
fn open() -> Vec<(Tenor, f64)> {
    YEARS
        .iter()
        .map(|n| {
            let rate = 0.021 + 0.004 * (-f64::from(*n) / 3.0).exp();
            (Tenor::years(*n).unwrap(), rate)
        })
        .collect()
}

fn engine(seed: u64, params: MarketParams) -> MarketEngine {
    MarketEngine::new(params, &open(), SimTime::from_hms(7, 0, 0), seed)
}

fn curve(m: &MarketEngine) -> Vec<f64> {
    (0..YEARS.len()).map(|i| m.fair_bp(i)).collect()
}

fn print(kind: PrintKind, surprise: f64) -> MarketInput {
    MarketInput::Print(MacroPrint {
        id: "FLASH".into(),
        kind,
        actual: 2.0 + surprise,
        consensus: 2.0,
        prior: 2.0,
    })
}

fn driver(driver: DriverId, value: f64) -> MarketInput {
    MarketInput::Driver { driver, value }
}

/// What applying `input` does to the curve, bp.
fn response(m: &mut MarketEngine, input: &MarketInput) -> Vec<f64> {
    let before = curve(m);
    m.apply(input);
    curve(m).iter().zip(before).map(|(a, b)| a - b).collect()
}

#[test]
fn the_front_end_moves_with_the_sign_of_the_flash_surprise() {
    for seed in 1..=20 {
        for kind in [PrintKind::HicpFlashHeadline, PrintKind::HicpFlashCore] {
            for surprise in [-0.5, -0.2, -0.1, 0.1, 0.2, 0.5] {
                let mut m = engine(seed, MarketParams::default());
                m.step(SimTime::from_hms(11, 0, 0));
                let moved = response(&mut m, &print(kind, surprise));
                for (y, bp) in YEARS.iter().zip(&moved).take(FRONT) {
                    assert!(
                        bp * surprise > 0.0,
                        "seed {seed}, {kind:?} {surprise:+}: {y}y moved {bp:+.4} bp"
                    );
                }
            }
            let mut m = engine(seed, MarketParams::default());
            let moved = response(&mut m, &print(kind, 0.0));
            assert!(moved.iter().all(|bp| bp.abs() < 1e-9), "{moved:?}");
        }
    }
}

#[test]
fn the_brent_beta_decays_with_tenor() {
    for pct in [-10.0, -2.0, 2.0, 10.0] {
        let mut m = engine(1, MarketParams::default().without_noise());
        m.apply(&driver(DriverId::Brent, 80.0));
        let moved = response(
            &mut m,
            &driver(DriverId::Brent, 80.0 * (1.0 + pct / 100.0_f64)),
        );
        let beta: Vec<f64> = moved.iter().map(|bp| bp / pct).collect();
        assert!(beta.iter().all(|b| *b > 0.0), "{pct:+}%: {beta:?}");
        assert!(beta.windows(2).all(|w| w[0] > w[1]), "{pct:+}%: {beta:?}");
    }
}

/// One day of noise, Brent, risk-off, prints and flow, a second at a time. Returns the first
/// time and tenor at which the curve is not a number.
fn first_bad_level(seed: u64) -> Option<String> {
    let mut rng = ChaCha8Rng::seed_from_u64(stream_seed(seed, "sanity/inputs"));
    let mut normal = || -> f64 { StandardNormal.sample(&mut rng) };
    let (surprise_h, surprise_c) = (0.3 * normal(), 0.2 * normal());
    let mut m = engine(seed, MarketParams::default());
    let (start, end) = (SimTime::from_hms(7, 0, 0), SimTime::from_hms(18, 30, 0));
    let flash = SimTime::from_hms(11, 0, 0);
    let (mut brent, mut risk_off) = (75.0_f64, 0.0);
    let mut t = start;
    while t < end {
        t = t.plus(SimTime::SECOND);
        m.step(t);
        if t.0 % SimTime::MINUTE == 0 {
            // About 7% a day, in logs: three times the replay's bridge.
            brent *= (0.07 / 1_440.0_f64.sqrt() * normal()).exp();
            risk_off += 0.02 * normal();
            m.apply(&driver(DriverId::Brent, brent));
            m.apply(&driver(DriverId::RiskOff, risk_off));
        }
        if t == flash {
            m.apply(&print(PrintKind::HicpFlashHeadline, surprise_h));
            m.apply(&print(PrintKind::HicpFlashCore, surprise_c));
        }
        // A parent order every 10 minutes, about 100mm of 10y.
        if t.0 % (10 * SimTime::MINUTE) == 0 {
            let dv01 = 92_000.0 * normal();
            let pillar = (normal().abs() * 4.0) as usize % YEARS.len();
            m.add_flow(pillar, dv01);
        }
        if t.0 % SimTime::MINUTE == 0 {
            let bad = curve(&m).iter().position(|bp| !bp.is_finite());
            if let Some(i) = bad {
                return Some(format!("seed {seed}: {}y at {t}", YEARS[i]));
            }
        }
    }
    None
}

#[track_caller]
fn assert_no_nan(days: std::ops::RangeInclusive<u64>) {
    let seeds: Vec<u64> = days.collect();
    let workers = std::thread::available_parallelism().map_or(4, usize::from);
    let per_worker = seeds.len().div_ceil(workers);
    let bad: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = seeds
            .chunks(per_worker)
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .filter_map(|s| first_bad_level(*s))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn twenty_seeded_days_have_no_nan() {
    assert_no_nan(1..=20);
}

#[test]
#[ignore = "1000 seeded days, minutes in debug"]
fn a_thousand_seeded_days_have_no_nan() {
    assert_no_nan(1..=1000);
}
