//! `ReplaySource`: replays a historical scenario day.
//!
//! Real drivers (macro prints, headlines) are replayed at their times. Driver anchors are
//! joined by a seeded Brownian bridge, so the path passes exactly through every anchor and
//! differs by seed in between: in log-price space for Brent, in the driver's own units for
//! one that can be zero or negative (the risk-off z-score). All inputs are generated up
//! front, which makes the source trivially deterministic.

use std::collections::VecDeque;

use infl_core::{DriverId, PrintKind, SimTime, rng::stream_seed};
use infl_market::{MacroParams, MarketDataSource, MarketInput, MarketParams, ReadAcross};
use infl_scenario::{DriverAnchor, Scenario};
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, StandardNormal};

/// Replay parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReplayParams {
    /// Brent tick interval, ms.
    pub tick_ms: i64,
    /// Bridge volatility of log Brent, per √day (24h).
    pub brent_bridge_vol: f64,
    /// Bridge volatility of the risk-off z-score, in z units per √day.
    pub risk_off_bridge_vol: f64,
    /// The session's macro parameters: the Brent jump of an EIA crude stocks print.
    pub macro_prints: MacroParams,
}

impl Default for ReplayParams {
    fn default() -> Self {
        Self {
            tick_ms: 5_000,
            brent_bridge_vol: 0.025,
            risk_off_bridge_vol: 0.25,
            macro_prints: MacroParams::default(),
        }
    }
}

impl ReplayParams {
    /// The defaults, with what the scenario states for itself.
    pub fn for_scenario(scenario: &Scenario) -> Self {
        let default = Self::default();
        Self {
            brent_bridge_vol: scenario
                .brent_bridge_vol
                .unwrap_or(default.brent_bridge_vol),
            ..default
        }
    }
}

/// Replays a scenario as a time-ordered input stream.
#[derive(Clone, Debug)]
pub struct ReplaySource {
    queue: VecDeque<(SimTime, MarketInput)>,
}

/// Seeded Brownian bridge in log space through positive `anchors` (sorted, ≥ 2), sampled
/// every `tick_ms`. Returns (time, value) including every anchor point exactly. `vol` is
/// relative, per √day.
pub fn brownian_bridge(
    anchors: &[DriverAnchor],
    tick_ms: i64,
    vol: f64,
    rng: &mut ChaCha8Rng,
) -> Vec<(SimTime, f64)> {
    bridge(anchors, tick_ms, vol, rng, (f64::ln, f64::exp))
}

/// The same in the driver's own units, for values that can be zero or negative. `vol` is
/// in those units, per √day.
pub fn arithmetic_bridge(
    anchors: &[DriverAnchor],
    tick_ms: i64,
    vol: f64,
    rng: &mut ChaCha8Rng,
) -> Vec<(SimTime, f64)> {
    bridge(anchors, tick_ms, vol, rng, (|v| v, |x| x))
}

type Map = fn(f64) -> f64;

/// Bridge in the space `to` maps values into; `from` maps back.
fn bridge(
    anchors: &[DriverAnchor],
    tick_ms: i64,
    vol: f64,
    rng: &mut ChaCha8Rng,
    (to, from): (Map, Map),
) -> Vec<(SimTime, f64)> {
    let mut out = vec![(anchors[0].time, anchors[0].value)];
    for w in anchors.windows(2) {
        let (a, b) = (w[0], w[1]);
        let xb = to(b.value);
        let mut t = a.time;
        let mut x = to(a.value);
        while t < b.time {
            let h = tick_ms.min(b.time.0 - t.0);
            let rem = (b.time.0 - t.0) as f64;
            let hf = h as f64;
            let next = t.plus(h);
            if next == b.time {
                x = xb;
            } else {
                let z: f64 = StandardNormal.sample(rng);
                let day = SimTime::DAY as f64;
                let sd = vol * ((hf / day) * (rem - hf) / rem).sqrt();
                x += (xb - x) * hf / rem + sd * z;
            }
            t = next;
            out.push((t, from(x)));
        }
    }
    out
}

/// The Brent jumps of the day's EIA crude stocks prints: (time, percent), through
/// `infl_market::ReadAcross` like every print. None on a day without them.
fn eia_jumps(scenario: &Scenario, macro_prints: MacroParams) -> Vec<(SimTime, f64)> {
    let params = MarketParams {
        macro_prints,
        ..MarketParams::default()
    };
    let eia = scenario.prints.iter();
    eia.filter(|p| p.print.kind == PrintKind::EiaCrudeStocks)
        .map(|p| {
            let shock = ReadAcross::default().take(&params, &p.print);
            (p.time, shock.brent_pct())
        })
        .collect()
}

/// `path` with a jump of `pct` percent at each of `jumps`, faded geometrically to the next anchor:
/// the curve sees the move at the print through the Brent beta, and every public anchor stays
/// exact (spec §2.2). A jump after the last anchor holds to the end; one before the first is
/// dropped (there is no path yet).
pub fn with_eia_jumps(
    mut path: Vec<(SimTime, f64)>,
    anchors: &[DriverAnchor],
    jumps: &[(SimTime, f64)],
) -> Vec<(SimTime, f64)> {
    for &(at, pct) in jumps {
        let Some(k) = path.iter().rposition(|(t, _)| *t <= at) else {
            continue;
        };
        if path[k].0 < at {
            path.insert(k + 1, (at, path[k].1));
        }
        let next = anchors.iter().map(|a| a.time).find(|t| *t > at);
        let log_jump = (1.0 + pct / 100.0).ln();
        for (t, v) in path.iter_mut().filter(|(t, _)| *t >= at) {
            let left = match next {
                Some(n) if *t >= n => break,
                Some(n) => (n.0 - t.0) as f64 / (n.0 - at.0) as f64,
                None => 1.0,
            };
            *v *= (log_jump * left).exp();
        }
    }
    path
}

impl ReplaySource {
    pub fn new(scenario: &Scenario, seed: u64, params: ReplayParams) -> Self {
        // Rank breaks ties at equal times: drivers, then headlines, then prints.
        let mut items: Vec<(SimTime, u8, usize, MarketInput)> = Vec::new();
        let (start, end) = (scenario.session_start, scenario.session_end);

        for driver in [DriverId::Brent, DriverId::RiskOff] {
            let anchors = scenario.anchors(driver);
            if anchors.len() < 2 {
                continue;
            }
            let mut rng =
                ChaCha8Rng::seed_from_u64(stream_seed(seed, &format!("bridge/{}", driver.name())));
            let path = match driver {
                DriverId::Brent => {
                    let path = brownian_bridge(
                        &anchors,
                        params.tick_ms,
                        params.brent_bridge_vol,
                        &mut rng,
                    );
                    with_eia_jumps(path, &anchors, &eia_jumps(scenario, params.macro_prints))
                }
                DriverId::RiskOff => arithmetic_bridge(
                    &anchors,
                    params.tick_ms,
                    params.risk_off_bridge_vol,
                    &mut rng,
                ),
            };
            let mut last: Option<f64> = None;
            for (t, v) in path {
                if t < start || t > end {
                    continue;
                }
                let v = (v * 100.0).round() / 100.0;
                if last.is_some_and(|l| (l - v).abs() < 1e-9) {
                    continue;
                }
                last = Some(v);
                items.push((t, 0, items.len(), MarketInput::Driver { driver, value: v }));
            }
        }
        for h in &scenario.headlines {
            items.push((
                h.time,
                1,
                items.len(),
                MarketInput::Headline(h.headline.clone()),
            ));
        }
        for p in &scenario.prints {
            items.push((p.time, 2, items.len(), MarketInput::Print(p.print.clone())));
        }
        items.sort_by_key(|(t, rank, idx, _)| (*t, *rank, *idx));
        Self {
            queue: items.into_iter().map(|(t, _, _, i)| (t, i)).collect(),
        }
    }

    /// Number of inputs left.
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}

impl MarketDataSource for ReplaySource {
    fn peek_time(&self) -> Option<SimTime> {
        self.queue.front().map(|(t, _)| *t)
    }

    fn pop(&mut self) -> Option<(SimTime, MarketInput)> {
        self.queue.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchors() -> Vec<DriverAnchor> {
        [("06:00", 78.6), ("11:00", 80.6), ("15:00", 83.9)]
            .iter()
            .map(|(t, v)| DriverAnchor {
                time: t.parse().unwrap(),
                driver: DriverId::Brent,
                value: *v,
            })
            .collect()
    }

    #[test]
    fn bridge_hits_every_anchor() {
        let mut rng = ChaCha8Rng::seed_from_u64(1);
        let path = brownian_bridge(&anchors(), 5_000, 0.05, &mut rng);
        for a in anchors() {
            let (_, v) = path.iter().find(|(t, _)| *t == a.time).unwrap();
            assert!((v - a.value).abs() < 1e-9, "{}", a.time);
        }
        assert!(path.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn bridge_is_seeded() {
        let p = |s| brownian_bridge(&anchors(), 5_000, 0.05, &mut ChaCha8Rng::seed_from_u64(s));
        assert_eq!(p(7), p(7));
        assert_ne!(p(7), p(8));
    }

    #[test]
    fn zero_vol_bridge_is_geometric_interpolation() {
        let path = brownian_bridge(&anchors(), 60_000, 0.0, &mut ChaCha8Rng::seed_from_u64(1));
        // Halfway 06:00→11:00 (08:30): √(78.6·80.6).
        let (_, v) = path
            .iter()
            .find(|(t, _)| *t == "08:30".parse().unwrap())
            .unwrap();
        assert!((v - (78.6_f64 * 80.6).sqrt()).abs() < 1e-9);
    }

    /// `time,driver,value` rows on a quiet scenario day.
    fn scenario(extra_toml: &str, drivers: &str) -> Scenario {
        let toml = format!(
            r#"
schema_version = 1
id = "t"
date = "2026-03-03"
title = "t"
utc_offset_hours = 1
default_seed = 7
{extra_toml}
[session]
start = "07:00"
end = "18:00"
step_ms = 1000
snapshot_every_s = 60
[curves]
inflation = [["1y", 2.5], ["10y", 2.1]]
discount = [["1y", 2.0], ["30y", 2.5]]
"#
        );
        Scenario::from_strs(&toml, drivers).unwrap()
    }

    const BRENT: &str = "06:00,brent,78\n12:00,brent,80\n19:00,brent,81\n";

    fn path(s: &Scenario, want: DriverId, params: ReplayParams) -> Vec<(SimTime, f64)> {
        let mut src = ReplaySource::new(s, 7, params);
        let mut out = Vec::new();
        while let Some((t, i)) = src.pop() {
            if let MarketInput::Driver { driver, value } = i
                && driver == want
            {
                out.push((t, value));
            }
        }
        out
    }

    #[test]
    fn risk_off_crosses_zero_without_nan() {
        let s = scenario(
            "",
            &format!("{BRENT}06:00,risk_off,0\n12:00,risk_off,-1.5\n19:00,risk_off,2\n"),
        );
        let p = path(&s, DriverId::RiskOff, ReplayParams::for_scenario(&s));
        assert!(p.len() > 2 && p.iter().all(|(_, v)| v.is_finite()));
        // Unchanged values are not repeated: the value at noon is the last one before.
        let noon: SimTime = "12:00".parse().unwrap();
        let at_noon = p.iter().rfind(|(t, _)| *t <= noon).unwrap().1;
        assert!((at_noon + 1.5).abs() < 1e-9);
    }

    #[test]
    fn zero_vol_arithmetic_bridge_is_linear() {
        let a = |t: &str, value| DriverAnchor {
            time: t.parse().unwrap(),
            driver: DriverId::RiskOff,
            value,
        };
        let anchors = [a("06:00", 0.0), a("10:00", -2.0)];
        let p = arithmetic_bridge(&anchors, 60_000, 0.0, &mut ChaCha8Rng::seed_from_u64(1));
        // A quarter of the way, 07:00: 0 + (−2)/4 = −0.5.
        let seven = p.iter().find(|(t, _)| *t == "07:00".parse().unwrap());
        assert!((seven.unwrap().1 + 0.5).abs() < 1e-9);
    }

    #[test]
    fn risk_off_does_not_use_the_brent_vol() {
        let s = scenario("", &format!("{BRENT}06:00,risk_off,0\n19:00,risk_off,1\n"));
        let risk = |brent_bridge_vol| {
            let params = ReplayParams {
                brent_bridge_vol,
                ..ReplayParams::default()
            };
            path(&s, DriverId::RiskOff, params)
        };
        assert_eq!(risk(0.0), risk(0.5));
    }

    #[test]
    fn a_scenario_may_state_its_brent_bridge_vol() {
        let vol = |s: &Scenario| ReplayParams::for_scenario(s).brent_bridge_vol;
        let default = scenario("", BRENT);
        assert!((vol(&default) - 0.025).abs() < 1e-15);
        let own = scenario("brent_bridge_vol = 0.06", BRENT);
        assert!((vol(&own) - 0.06).abs() < 1e-15);
        let brent = |s| path(s, DriverId::Brent, ReplayParams::for_scenario(s));
        assert_ne!(brent(&own), brent(&default));
    }

    #[test]
    fn oil_inventories_move_brent_and_keep_the_anchors() {
        // A zero-vol bridge 06:00 → 11:00 → 15:00, a −0.8 % jump at 09:00:02 (between ticks).
        let path = brownian_bridge(&anchors(), 5_000, 0.0, &mut ChaCha8Rng::seed_from_u64(1));
        let at: SimTime = "09:00:02".parse().unwrap();
        let jumped = with_eia_jumps(path.clone(), &anchors(), &[(at, -0.8)]);
        // Every anchor exact.
        for a in anchors() {
            let (_, v) = jumped.iter().find(|(t, _)| *t == a.time).unwrap();
            assert!((v - a.value).abs() < 1e-9, "{}", a.time);
        }
        // At the print: the tick before it, 0.8 % lower.
        let before = path.iter().rfind(|(t, _)| *t < at).unwrap().1;
        let (_, v) = jumped.iter().find(|(t, _)| *t == at).unwrap();
        assert!((v / before - 0.992).abs() < 1e-12, "{v} {before}");
        // Half-way to the 11:00 anchor (10:00:01), half the jump in log space: 0.992^0.5.
        let mid: SimTime = "10:00:01".parse().unwrap();
        let ratio = |t: SimTime| {
            let a = path.iter().find(|(u, _)| *u == t).map(|p| p.1);
            let b = jumped.iter().find(|(u, _)| *u == t).map(|p| p.1);
            b.zip(a).map(|(b, a)| b / a)
        };
        let half = 0.992_f64.sqrt();
        let near = ratio(mid.plus(-1_000)).or(ratio(mid.plus(4_000))).unwrap();
        assert!((near - half).abs() < 1e-4, "{near}");
        // After the anchor, untouched; times stay increasing.
        let after: SimTime = "12:00:00".parse().unwrap();
        assert!((ratio(after).unwrap() - 1.0).abs() < 1e-15);
        assert!(jumped.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(jumped.len(), path.len() + 1);
    }

    /// The shipped day's Brent ticks, hashed before the arithmetic bridge existed.
    #[cfg(target_os = "macos")]
    #[test]
    fn brent_is_unchanged_bit_for_bit() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios/2026-03-03");
        let s = Scenario::load(std::path::Path::new(dir)).unwrap();
        let mut h = infl_core::rng::StreamHash::default();
        for (t, v) in path(&s, DriverId::Brent, ReplayParams::for_scenario(&s)) {
            h.update(&t.0.to_le_bytes());
            h.update(&v.to_bits().to_le_bytes());
        }
        assert_eq!(h.finish(), 0xd60b_c915_3291_c23e, "{:016x}", h.finish());
    }
}
