//! What the curve priced at the open for each index print of the day, beside the print: a
//! breakeven is a price, not a forecast (Deacon et al., ch. 5.6).
//!
//! The opening curve is the one the session's PV01s are priced on
//! (`infl_risk::Pv01Table::from_curves`): HICPxT ZC mids of the open, fixings published before
//! the day, ten years of seasonality. Its index for the print's reference month, over the
//! published index twelve months earlier, is the year-on-year rate it priced. Only the flash
//! headline is an index print: no curve prices core. The flash is HICP all items and the curve
//! HICPxT, without tobacco, about 2% of the basket: the flash publishes no HICPxT, so the line
//! estimates it as the HICPxT of a year earlier grown by the flash rate (D), and says so. A print
//! the curve cannot price, its year-ago fixing unpublished, has no line.

use infl_core::{Bp8, Event, EventRecord, MacroPrint, PrintKind, SimTime, YearMonth};
use infl_curves::{FixingSeries, InflationCurve, Seasonality};
use infl_market::{MarketParams, ReadAcross, print_jump_bp};
use infl_pricing::{Direction, Zcis};
use infl_scenario::Scenario;

use super::{Sample, Timeline};

/// Years of fixings the opening curve's seasonality is estimated on, as the PV01s'.
const SEASONAL_YEARS: u32 = 10;

/// One index print against what the opening curve priced for its month.
#[derive(Clone, Debug, PartialEq)]
pub struct PricedPrint {
    pub t: SimTime,
    pub month: YearMonth,
    /// HICPxT published for the same month a year earlier.
    pub year_ago: f64,
    /// HICPxT the opening curve gives for `month`.
    pub priced_index: f64,
    /// Year-on-year rate of HICP all items the flash printed, decimal.
    pub printed: f64,
    /// Made up (a training day): its text never says it printed.
    pub synthetic: bool,
}

impl PricedPrint {
    /// Year-on-year rate the opening curve priced, decimal.
    pub fn priced(&self) -> f64 {
        self.priced_index / self.year_ago - 1.0
    }

    /// HICPxT estimated from the all-items flash: the flash publishes no HICPxT.
    pub fn estimated_index(&self) -> f64 {
        self.year_ago * (1.0 + self.printed)
    }

    /// Estimated less priced HICPxT, index points.
    pub fn gap_points(&self) -> f64 {
        self.estimated_index() - self.priced_index
    }

    /// Printed less priced year-on-year rate, bp: the gap over the year to the month, an
    /// annual rate.
    pub fn gap_bp(&self) -> f64 {
        (self.printed - self.priced()) * 1e4
    }

    /// The debrief's line, the same in the app and the CLI.
    pub fn text(&self) -> String {
        let what = match self.synthetic {
            true => "synthetic HICP all items, never published,",
            false => "HICP all items printed",
        };
        format!(
            "{} flash {}: {what} {:.2}% y/y, the open priced {:.2}% y/y on \
             HICPxT ({:.2}): {:+.1} bp; HICPxT estimated at {:.2}, {:+.2} index points \
             (estimates: the flash publishes no HICPxT)",
            self.t,
            self.month,
            100.0 * self.printed,
            100.0 * self.priced(),
            self.priced_index,
            self.gap_bp(),
            self.estimated_index(),
            self.gap_points()
        )
    }
}

/// Every flash headline of `scenario` the opening curve can price, in time order.
pub fn priced_prints(scenario: &Scenario, fixings: &FixingSeries) -> Vec<PricedPrint> {
    let Some(curve) = opening_curve(scenario, fixings) else {
        return Vec::new();
    };
    let mut out: Vec<PricedPrint> = scenario
        .prints
        .iter()
        .filter(|p| p.print.kind == PrintKind::HicpFlashHeadline)
        .filter_map(|p| {
            let month = p.reference_month;
            Some(PricedPrint {
                t: p.time,
                month,
                year_ago: curve.fixings().get(month.add_months(-12))?,
                priced_index: curve.expected_index(month).ok()?,
                printed: p.print.actual / 100.0,
                synthetic: p.status == infl_scenario::macro_prints::Status::Synthetic,
            })
        })
        .collect();
    out.sort_by_key(|p| p.t);
    out
}

fn opening_curve(scenario: &Scenario, fixings: &FixingSeries) -> Option<InflationCurve> {
    let (first, _) = *scenario.inflation_open.first()?;
    let known = fixings.known_as_of(scenario.date);
    let (last, _) = known.last()?;
    let seasonality = Seasonality::estimate(&known, last, SEASONAL_YEARS).ok()?;
    let probe = Zcis::spot_start(scenario.date, first, Bp8(0), 1, Direction::PayFixed);
    let pillars = scenario.inflation_open.clone();
    InflationCurve::new(probe.base_month(), pillars, seasonality, known).ok()
}

/// Title above the [`PrintMove`] lines, in the app and the CLI debrief.
pub const MOVES_TITLE: &str =
    "MACRO PRINTS: surprise, the model's jump, the screen's move over 5 min, what you held";

/// What one print did, with `macro` on (spec §2.6): its surprise, the jump the engine applies, the
/// screen's move and what the player held. Prints of one second share the screen column.
#[derive(Clone, Debug, PartialEq)]
pub struct PrintMove {
    pub t: SimTime,
    pub print: MacroPrint,
    /// The consensus it was judged against: the effective one for the EA flash headline.
    pub against: f64,
    /// Its surprise in sd of its kind (`infl_market::MacroParams::sd`), as observed: the engine
    /// clips z for the jump only.
    pub z: f64,
    /// [`infl_market::print_jump_bp`] at 1y and 10y, bp: the model's jump, what the engine applies
    /// to the fair; when quotes make the market, each dealer scales it by its own 0.95–1.05. The
    /// Brent jump, percent.
    pub jump_bp: [f64; 2],
    pub brent_pct: f64,
    /// The book's mid at 1y and 10y, as the matrix shows it ([`Sample::screen_bp`]), from the last
    /// before the second of the print to the first 5 min after ([`quoted_move`]), bp; none for
    /// the later prints of the same second, or when not measured (past the end); none at a
    /// maturity the day has no pillar for or not quoted.
    pub screen_bp: Option<[Option<f64>; 2]>,
    /// DV01 held just before, EUR/bp, and what the move of the marks made of it, EUR (Σ over the
    /// EA pillars and the FR swaps of DV01 × move); with the screen column. The PnL is none if a
    /// line held was not quoted: an exposure that cannot be valued, not no position.
    pub held: Option<(f64, Option<f64>)>,
    /// A later print of the same second: its screen is the line above's.
    pub shared: bool,
}

/// The screen's move is read this long after the print (the matrix rule).
const SCREEN_AFTER: i64 = 5 * SimTime::MINUTE;

/// A quote older than this before a print is not read as its level (the matrix rule).
pub const STALE_MS: i64 = 10 * SimTime::MINUTE;

/// How far `level` moved over a print at `at`, as the matrix reads it
/// (`infl_app::reference::Samples::around`): from the last level before `at`, at most
/// [`STALE_MS`] old, to the first one [`SCREEN_AFTER`] later, or the last one until then. Never
/// a level before `prev`, the previous print's second, nor at or after `next`, the next print's:
/// that move would be two prints'. A sample without a level (an empty book, a kept mid) does not
/// move. None when the timeline ends before.
fn quoted_move(
    timeline: &Timeline,
    at: SimTime,
    (prev, next): (Option<SimTime>, Option<SimTime>),
    level: impl Fn(&Sample) -> Option<f64>,
) -> Option<f64> {
    let s = &timeline.samples;
    let known = |x: &Sample| Some((x.t, level(x)?));
    let cut = s.partition_point(|x| x.t < at);
    let first = prev.map_or(0, |p| s.partition_point(|x| x.t < p));
    let (t0, from) = s[first..cut].iter().rev().find_map(known)?;
    let due = s.partition_point(|x| x.t.0 < at.0 + SCREEN_AFTER);
    if at.0 - t0.0 > STALE_MS || due == s.len() {
        return None;
    }
    let stop = next.map_or(s.len(), |n| s.partition_point(|x| x.t < n));
    let (_, to) = s[due..stop.max(due)]
        .iter()
        .find_map(known)
        .or_else(|| s[cut..due.min(stop)].iter().rev().find_map(known))?;
    Some(to - from)
}

/// The mark of column `k` (pillars, then FR swaps) when it is a price seen, for the PnL.
fn quoted_mark(x: &Sample, k: usize) -> Option<f64> {
    let mid = x.mid_bp.iter().chain(&x.fr_mid_bp).nth(k)?;
    x.quoted.get(k).copied()?.then_some(*mid)
}

impl PrintMove {
    /// The debrief's line, the same in the app and the CLI:
    /// `11:00 EA HICP flash 1.9 vs 1.7 (eff. 1.7) +0.20pp +2.0sd | jump 1y +14.0 10y +1.4 |
    /// screen 1y +13.1 10y +1.6 | held +4.2k/bp → −55k`.
    pub fn text(&self) -> String {
        let p = &self.print;
        let unit = match p.kind {
            PrintKind::EcbRate => "bp",
            PrintKind::EcbSpeech => " tone",
            PrintKind::PmiCompositeFlash => "pt",
            PrintKind::EiaCrudeStocks => "mb",
            _ => "pp",
        };
        let d = p.kind.decimals() as usize;
        let eff = match p.kind {
            PrintKind::HicpFlashHeadline => format!(" (eff. {:.2})", self.against),
            _ => String::new(),
        };
        let jump = if self.brent_pct.abs() > 0.0 {
            format!("Brent {:+.2}%", self.brent_pct)
        } else if (p.actual - self.against).abs() < 1e-9 {
            "no surprise, no jump".into()
        } else {
            format!(
                "model jump 1y {:+.1} 10y {:+.1}",
                self.jump_bp[0], self.jump_bp[1]
            )
        };
        let bp = |x: Option<f64>| x.map_or_else(|| "not measured".into(), |x| format!("{x:+.1}"));
        let screen = match (self.screen_bp, self.held) {
            (Some([a, b]), Some((dv01, pnl))) => format!(
                "screen 1y {} 10y {} | held {:+.1}k/bp → {}",
                bp(a),
                bp(b),
                dv01 / 1e3,
                pnl.map_or_else(|| "not measured".into(), |p| format!("{:+.0}k", p / 1e3))
            ),
            (Some([a, b]), None) => format!("screen 1y {} 10y {}", bp(a), bp(b)),
            _ if self.shared => "screen: with the line above".into(),
            _ => "screen: not measured".into(),
        };
        // + 0.0: a draw rounded to zero from below is -0.0 in the journal, shown unsigned.
        let actual = p.actual + 0.0;
        format!(
            "{} {} {:.d$} vs {:.d$}{eff} {:+.2}{unit} {:+.1}sd | {jump} | {screen}",
            self.t,
            p.kind.label(),
            actual,
            p.consensus,
            actual - self.against,
            self.z + 0.0,
        )
    }
}

/// One line per print of `events` up to the end of `timeline`, read in order as the engine reads
/// them; one at its consensus too: the player looks for each print's line. `pv01`, EUR/bp per
/// mm: per pillar of the timeline, then per FR swap of its `fr_tenors`. `params`: the session's,
/// as its engine read the prints.
pub fn print_moves(
    events: &[EventRecord],
    timeline: &Timeline,
    pv01: &[f64],
    params: &MarketParams,
) -> Vec<PrintMove> {
    let mut read = ReadAcross::default();
    let Some(end) = timeline.samples.last().map(|s| s.t) else {
        return Vec::new();
    };
    let pillar = |years| timeline.pillars.iter().position(|t| t.n_years() == years);
    let (one, ten) = (pillar(1), pillar(10));
    let mut out: Vec<PrintMove> = Vec::new();
    for r in events.iter().filter(|r| r.t <= end) {
        let Event::MacroRelease(p) = &r.event else {
            continue;
        };
        let against = match p.kind {
            PrintKind::HicpFlashHeadline => read.effective_consensus(p.consensus),
            _ => p.consensus,
        };
        let shock = read.take(params, p);
        let jump_bp = [1.0, 10.0].map(|tau| print_jump_bp(params, &shock, tau));
        let brent_pct = shock.brent_pct();
        let shared = out.last().is_some_and(|m| m.t == r.t);
        let before = timeline.at(SimTime(r.t.0 - 1));
        let ended = timeline
            .samples
            .last()
            .is_none_or(|s| s.t < r.t.plus(SCREEN_AFTER));
        let (screen_bp, held) = match (shared || ended, before) {
            (false, Some(b)) => {
                let print_at = |e: &&EventRecord| matches!(e.event, Event::MacroRelease(_));
                let prev = events.iter().filter(print_at).map(|e| e.t);
                let prev = prev.take_while(|t| *t < r.t).last();
                let next = events
                    .iter()
                    .filter(print_at)
                    .map(|e| e.t)
                    .find(|t| *t > r.t);
                let bounds = (prev, next);
                let moved = |k| quoted_move(timeline, r.t, bounds, |x| quoted_mark(x, k));
                // EA pillars then FR swaps: a FR–EA package is one leg in each.
                let held = b.positions.iter().chain(&b.fr_positions);
                let (mut dv01, mut pnl) = (0.0, Some(0.0));
                for (k, (mm, pv01)) in held.zip(pv01).enumerate() {
                    dv01 += *mm as f64 * pv01;
                    if *mm != 0 {
                        pnl = pnl.zip(moved(k)).map(|(p, m)| p + *mm as f64 * pv01 * m);
                    }
                }
                // The matrix's mid, not the mark: with quotes the composite outlives an empty book.
                let screen = [one, ten].map(|i| {
                    let i = i?;
                    quoted_move(timeline, r.t, bounds, |x| {
                        x.screen_bp.get(i).copied().flatten()
                    })
                });
                (Some(screen), Some((dv01, pnl)))
            }
            _ => (None, None),
        };
        out.push(PrintMove {
            t: r.t,
            print: p.clone(),
            against,
            z: (p.actual - against) / params.macro_prints.sd(p.kind),
            jump_bp,
            brent_pct,
            screen_bp,
            held,
            shared,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::debrief::Sample;
    use infl_core::Tenor;

    fn print(kind: PrintKind, actual: f64, consensus: f64) -> MacroPrint {
        MacroPrint {
            id: "x".into(),
            kind,
            actual,
            consensus,
            prior: consensus,
        }
    }

    #[test]
    fn golden_debrief_print_line() {
        // EA flash 1.9 vs 1.7, nothing read across: +0.20 pp, 2.0 sd of 0.1; jump 1y 14.0, 10y
        // 1.4; the screen +13.1 and +1.6; 4,200 EUR/bp held, −55,000 EUR on the move.
        let m = PrintMove {
            t: SimTime::from_hms(11, 0, 0),
            print: print(PrintKind::HicpFlashHeadline, 1.9, 1.7),
            against: 1.7,
            z: 2.0,
            jump_bp: [14.0, 1.4],
            brent_pct: 0.0,
            screen_bp: Some([Some(13.1), Some(1.6)]),
            held: Some((4_200.0, Some(-55_000.0))),
            shared: false,
        };
        assert_eq!(
            m.text(),
            "11:00:00 EA HICP flash 1.9 vs 1.7 (eff. 1.70) +0.20pp +2.0sd | model jump 1y \
             +14.0 10y +1.4 | screen 1y +13.1 10y +1.6 | held +4.2k/bp → -55k"
        );
        // With quotes making the market, each dealer scales that jump by its own 0.95–1.05: the
        // column is the model's, at a scale of one, and the title says so.
        assert!(MOVES_TITLE.contains("the model's jump"), "{MOVES_TITLE}");
        // EIA crude stocks: Brent's jump; a later print of the same second: no screen of its own.
        let eia = PrintMove {
            print: print(PrintKind::EiaCrudeStocks, 7.0, 1.0),
            against: 1.0,
            jump_bp: [0.0, 0.0],
            brent_pct: -0.8,
            screen_bp: None,
            held: None,
            shared: true,
            ..m
        };
        assert_eq!(
            eia.text(),
            "11:00:00 EIA crude stocks 7.0 vs 1.0 +6.00mb +2.0sd | Brent -0.80% | screen: with \
             the line above"
        );
    }

    #[test]
    fn a_missing_pillar_is_not_measured() {
        // A day without a 1y pillar (2y and 10y): the screen's 1y is not measured, not +0.0; the
        // 10y is the jump, 1.4 bp.
        let events = vec![EventRecord {
            seq: 0,
            t: SimTime::from_hms(11, 0, 0),
            event: Event::MacroRelease(print(PrintKind::HicpFlashHeadline, 1.9, 1.7)),
        }];
        let mut tl = noiseless(&events);
        tl.pillars[0] = Tenor::years(2).unwrap();
        let moves = print_moves(&events, &tl, &[100.0, 900.0], &MarketParams::default());
        let text = moves[0].text();
        assert!(text.contains("screen 1y not measured 10y +1.4"), "{text}");
    }

    #[test]
    fn the_jumps_are_those_of_the_session_params() {
        // A session whose flash persistence is 0.35, not 0.7: the EA flash 0.2 pp above moves
        // the 1y by 100·0.35·0.2/1 = 7 bp, the 10y by 0.7 bp, as its engine applied it.
        let events = vec![EventRecord {
            seq: 0,
            t: SimTime::from_hms(11, 0, 0),
            event: Event::MacroRelease(print(PrintKind::HicpFlashHeadline, 1.9, 1.7)),
        }];
        let params = MarketParams {
            flash_persistence: 0.35,
            ..MarketParams::default()
        };
        let moves = print_moves(&events, &noiseless(&events), &[100.0, 900.0], &params);
        let [one, ten] = moves[0].jump_bp;
        assert!(
            (one - 7.0).abs() < 1e-9 && (ten - 0.7).abs() < 1e-9,
            "{one} {ten}"
        );
    }

    /// A timeline at 1y and 10y whose mids are the open plus the jumps of the prints out: a market
    /// without noise or flow; the player long 10mm of 10y throughout.
    fn noiseless(events: &[EventRecord]) -> Timeline {
        let params = MarketParams::default();
        let pillars = vec![Tenor::years(1).unwrap(), Tenor::years(10).unwrap()];
        let mut samples = Vec::new();
        let mut read = ReadAcross::default();
        let mut level = [245.0, 209.0];
        let mut k = 0;
        for s in (10 * 3_600)..(12 * 3_600) {
            let t = SimTime(s * 1000);
            while k < events.len() && events[k].t <= t {
                if let Event::MacroRelease(p) = &events[k].event {
                    let shock = read.take(&params, p);
                    level[0] += print_jump_bp(&params, &shock, 1.0);
                    level[1] += print_jump_bp(&params, &shock, 10.0);
                }
                k += 1;
            }
            samples.push(Sample {
                t,
                mid_bp: level.to_vec(),
                fair_bp: level.to_vec(),
                dispersion_bp: Vec::new(),
                positions: vec![0, 10],
                pnl: 0.0,
                fr_mid_bp: Vec::new(),
                fr_positions: Vec::new(),
                quoted: vec![true; 2],
                screen_bp: level.map(Some).to_vec(),
            });
        }
        Timeline {
            pillars,
            samples,
            fr_tenors: Vec::new(),
        }
    }

    #[test]
    fn without_noise_the_screen_move_is_the_jump() {
        let at = |h, m| SimTime::from_hms(h, m, 0);
        let rec = |t, p| EventRecord {
            seq: 0,
            t,
            event: Event::MacroRelease(p),
        };
        // An IT flash and the EA flash in one second, a PPI print later, an unrevised final.
        let events = vec![
            rec(at(11, 0), print(PrintKind::ItHicpFlash, 1.6, 1.0)),
            rec(at(11, 0), print(PrintKind::HicpFlashHeadline, 1.9, 1.7)),
            rec(at(11, 30), print(PrintKind::EaPpi, 0.8, 0.3)),
            rec(at(11, 40), print(PrintKind::HicpFinal, 1.9, 1.9)),
        ];
        let moves = print_moves(
            &events,
            &noiseless(&events),
            &[100.0, 900.0],
            &MarketParams::default(),
        );
        // The final moved nothing, at its consensus: a line all the same, the player looks for it.
        assert_eq!(moves.len(), 4);
        let text = moves[3].text();
        assert!(
            text.contains("+0.00pp +0.0sd | no surprise, no jump | screen"),
            "{text}"
        );
        // The second's screen is the sum of its jumps: the EA surprise alone, 14 and 1.4 bp.
        let [one, ten] = moves[0].screen_bp.unwrap().map(Option::unwrap);
        assert!(
            (one - 14.0).abs() < 1e-9 && (ten - 1.4).abs() < 1e-9,
            "{one} {ten}"
        );
        let both = moves[0].jump_bp[0] + moves[1].jump_bp[0];
        assert!((both - 14.0).abs() < 1e-9);
        assert!(moves[1].screen_bp.is_none());
        // The EA flash judged against its effective consensus, 1.7 + 0.229·0.6.
        assert!((moves[1].against - 1.8374).abs() < 1e-12);
        // The PPI: screen = jump; held 10mm × 900 = 9,000 EUR/bp times the 10y move.
        let ppi = &moves[2];
        let [one, ten] = ppi.screen_bp.unwrap().map(Option::unwrap);
        assert!((one - ppi.jump_bp[0]).abs() < 1e-12 && (ten - ppi.jump_bp[1]).abs() < 1e-12);
        let (dv01, pnl) = ppi.held.unwrap();
        let pnl = pnl.unwrap();
        assert!((dv01 - 9_000.0).abs() < 1e-9 && (pnl - 9_000.0 * ppi.jump_bp[1]).abs() < 1e-6);
    }

    #[test]
    fn held_counts_the_fr_swaps() {
        // A FR–EA package of 10mm at 10y: long 10mm FR 10y, short 10mm EA 10y. A PPI print moves
        // the EA 10y by its jump j and the FR 10y by 2j (a made-up FR move). EA PV01 900, FR 800
        // EUR/bp per mm: DV01 10·800 − 10·900 = −1,000 EUR/bp; P&L 8,000·2j − 9,000·j = 7,000·j.
        let at = |h, m| SimTime::from_hms(h, m, 0);
        let events = vec![EventRecord {
            seq: 0,
            t: at(11, 30),
            event: Event::MacroRelease(print(PrintKind::EaPpi, 0.8, 0.3)),
        }];
        let mut tl = noiseless(&events);
        tl.fr_tenors = vec![Tenor::years(10).unwrap()];
        for s in &mut tl.samples {
            s.positions = vec![0, -10];
            let j = s.mid_bp[1] - 209.0;
            s.fr_mid_bp = vec![250.0 + 2.0 * j];
            s.fr_positions = vec![10];
            s.quoted.push(true);
        }
        let moves = print_moves(
            &events,
            &tl,
            &[100.0, 900.0, 800.0],
            &MarketParams::default(),
        );
        let j = moves[0].jump_bp[1];
        let (dv01, pnl) = moves[0].held.unwrap();
        let pnl = pnl.unwrap();
        assert!((dv01 + 1_000.0).abs() < 1e-9, "{dv01}");
        assert!((pnl - 7_000.0 * j).abs() < 1e-6, "{pnl} vs {}", 7_000.0 * j);
    }

    #[test]
    fn the_surprise_in_sd_is_the_observed_one() {
        // PPI 3.3 vs 0.3: +3.00 pp over sd 0.5 = +6.0 sd observed; the jump keeps the ±4 cap:
        // 4 · L(1y) = 4 · 0.4·e^(−1/3) = 1.1464 bp.
        let events = vec![EventRecord {
            seq: 0,
            t: SimTime::from_hms(11, 30, 0),
            event: Event::MacroRelease(print(PrintKind::EaPpi, 3.3, 0.3)),
        }];
        let moves = print_moves(
            &events,
            &noiseless(&events),
            &[100.0, 900.0],
            &MarketParams::default(),
        );
        assert!((moves[0].z - 6.0).abs() < 1e-9, "{}", moves[0].z);
        let capped = 4.0 * 0.4 * (-1.0f64 / 3.0).exp();
        assert!((moves[0].jump_bp[0] - capped).abs() < 1e-9);
        assert!(moves[0].text().contains("+6.0sd"), "{}", moves[0].text());
    }

    #[test]
    fn a_move_is_read_on_quoted_marks_only() {
        // The book empties from 10:59 to 11:06 around the EA flash (+0.2 pp: 14 bp at 1y, 1.4 at
        // 10y) and keeps its last mids, 245 and 209. The move is read as the matrix reads it
        // (`Samples::around`): from the last quote before the print (10:58:59) to the first one
        // 5 min after (11:06:00), so 14 and 1.4 bp and 10mm × 900 × 1.4 = 12,600 EUR held; not
        // the 0 bp between two kept mids.
        let flash = SimTime::from_hms(11, 0, 0);
        let events = vec![EventRecord {
            seq: 0,
            t: flash,
            event: Event::MacroRelease(print(PrintKind::HicpFlashHeadline, 1.9, 1.7)),
        }];
        let empty = |tl: &mut Timeline, until: SimTime| {
            for s in &mut tl.samples {
                if s.t >= SimTime::from_hms(10, 59, 0) && s.t < until {
                    (s.mid_bp, s.quoted) = (vec![245.0, 209.0], vec![false; 2]);
                    s.screen_bp = vec![None; 2];
                }
            }
        };
        let mut tl = noiseless(&events);
        empty(&mut tl, SimTime::from_hms(11, 6, 0));
        let pv01 = [100.0, 900.0];
        let m = &print_moves(&events, &tl, &pv01, &MarketParams::default())[0];
        let [one, ten] = m.screen_bp.unwrap().map(Option::unwrap);
        assert!(
            (one - 14.0).abs() < 1e-9 && (ten - 1.4).abs() < 1e-9,
            "{one} {ten}"
        );
        let pnl = m.held.and_then(|h| h.1).unwrap();
        assert!((pnl - 12_600.0).abs() < 1e-6, "{pnl}");
        // No quote again before the end (12:00): nothing measured, no PnL made up of kept mids;
        // the 10mm of 10y held are still told, 9,000 EUR/bp, not mistaken for no position.
        empty(&mut tl, SimTime::from_hms(12, 0, 0));
        let m = &print_moves(&events, &tl, &pv01, &MarketParams::default())[0];
        assert_eq!(m.screen_bp, Some([None, None]));
        assert_eq!(m.held, Some((9_000.0, None)));
        assert!(
            m.text()
                .contains("screen 1y not measured 10y not measured | held +9.0k/bp → not measured"),
            "{}",
            m.text()
        );
    }

    #[test]
    fn the_screen_column_reads_the_book_not_the_composite() {
        // Quotes make the market: the dealers pull from 10:59 to the end (12:00) and the books
        // empty, while the composite the books are marked at keeps moving (the EA flash: 14 and
        // 1.4 bp). The screen column is the matrix's, the book's mid: not measured. The PnL is
        // the mark's: 10mm × 900 × 1.4 = 12,600 EUR.
        let events = vec![EventRecord {
            seq: 0,
            t: SimTime::from_hms(11, 0, 0),
            event: Event::MacroRelease(print(PrintKind::HicpFlashHeadline, 1.9, 1.7)),
        }];
        let mut tl = noiseless(&events);
        for s in &mut tl.samples {
            if s.t >= SimTime::from_hms(10, 59, 0) {
                s.screen_bp = vec![None; 2];
            }
        }
        let m = &print_moves(&events, &tl, &[100.0, 900.0], &MarketParams::default())[0];
        assert_eq!(m.screen_bp, Some([None, None]));
        let (dv01, pnl) = m.held.unwrap();
        assert!((dv01 - 9_000.0).abs() < 1e-9, "{dv01}");
        assert!(pnl.is_some_and(|p| (p - 12_600.0).abs() < 1e-6), "{pnl:?}");
    }

    #[test]
    fn a_move_is_not_read_past_the_next_print() {
        // The EA flash at 11:00 (14 and 1.4 bp), a PPI print at 11:30; the book empties from
        // 11:04 to 11:40. The flash's move is read up to the last quote before the PPI (11:03:59),
        // not on the first quote after 11:05 (11:40), which holds the PPI's jump too: 14 and 1.4
        // bp, 10mm × 900 × 1.4 = 12,600 EUR held.
        let at = |h, m| SimTime::from_hms(h, m, 0);
        let rec = |t, p| EventRecord {
            seq: 0,
            t,
            event: Event::MacroRelease(p),
        };
        let events = vec![
            rec(at(11, 0), print(PrintKind::HicpFlashHeadline, 1.9, 1.7)),
            rec(at(11, 30), print(PrintKind::EaPpi, 0.8, 0.3)),
        ];
        let mut tl = noiseless(&events);
        for s in &mut tl.samples {
            if s.t >= at(11, 4) && s.t < at(11, 40) {
                (s.quoted, s.screen_bp) = (vec![false; 2], vec![None; 2]);
            }
        }
        let m = &print_moves(&events, &tl, &[100.0, 900.0], &MarketParams::default())[0];
        let [one, ten] = m.screen_bp.unwrap().map(Option::unwrap);
        assert!(
            (one - 14.0).abs() < 1e-9 && (ten - 1.4).abs() < 1e-9,
            "{one} {ten}"
        );
        let pnl = m.held.and_then(|h| h.1).unwrap();
        assert!((pnl - 12_600.0).abs() < 1e-6, "{pnl}");
    }

    #[test]
    fn a_move_does_not_start_before_the_previous_print() {
        // The EA flash at 11:00 (14 bp at 1y), a PPI print at 11:04; the book empties from 10:59
        // to 11:05. The 10:58:59 level, under STALE_MS before 11:04, is before the flash: a move
        // from it would hold the flash's jump. No level since 11:00 before 11:04: the PPI's move
        // and the PnL on it are not measured.
        let at = |h, m| SimTime::from_hms(h, m, 0);
        let rec = |t, p| EventRecord {
            seq: 0,
            t,
            event: Event::MacroRelease(p),
        };
        let events = vec![
            rec(at(11, 0), print(PrintKind::HicpFlashHeadline, 1.9, 1.7)),
            rec(at(11, 4), print(PrintKind::EaPpi, 0.8, 0.3)),
        ];
        let mut tl = noiseless(&events);
        for s in &mut tl.samples {
            if s.t >= at(10, 59) && s.t < at(11, 5) {
                (s.quoted, s.screen_bp) = (vec![false; 2], vec![None; 2]);
            }
        }
        let m = &print_moves(&events, &tl, &[100.0, 900.0], &MarketParams::default())[1];
        assert_eq!(m.screen_bp, Some([None, None]), "{}", m.text());
        assert_eq!(m.held, Some((9_000.0, None)), "{}", m.text());
    }

    #[test]
    fn a_draw_rounded_to_zero_from_below_reads_zero() {
        // Seed 1 of the synthetic day: the ECB speech drawn -0.0 (journaled so) vs 0: the line
        // says 0, a surprise of +0.00 and +0.0 sd, not -0, -0.00 and -0.0.
        let events = vec![EventRecord {
            seq: 0,
            t: SimTime::from_hms(11, 30, 0),
            event: Event::MacroRelease(print(PrintKind::EcbSpeech, -0.0, 0.0)),
        }];
        let m = &print_moves(
            &events,
            &noiseless(&events),
            &[100.0, 900.0],
            &MarketParams::default(),
        )[0];
        let text = m.text();
        assert!(
            text.contains("ECB speech 0 vs 0 +0.00 tone +0.0sd | no surprise"),
            "{text}"
        );
    }

    #[test]
    fn a_move_past_the_end_is_not_measured() {
        // A lone PPI print two minutes before the timeline ends (12:00): no sample 5 min after.
        let events = vec![EventRecord {
            seq: 0,
            t: SimTime::from_hms(11, 58, 0),
            event: Event::MacroRelease(print(PrintKind::EaPpi, 0.8, 0.3)),
        }];
        let moves = print_moves(
            &events,
            &noiseless(&events),
            &[100.0, 900.0],
            &MarketParams::default(),
        );
        assert_eq!(moves.len(), 1);
        assert!(moves[0].screen_bp.is_none());
        let text = moves[0].text();
        assert!(text.ends_with("| screen: not measured"), "{text}");
    }
}
