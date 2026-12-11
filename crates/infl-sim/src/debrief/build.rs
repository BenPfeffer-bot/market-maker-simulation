//! Assembles the debrief: attribution, markouts and the reveal, linked together.

use std::collections::BTreeMap;

use infl_core::{Bp8, Command, Event, EventRecord, Instrument, PlatformLine, SimTime};
use infl_market::MarketDataSource;
use infl_risk::{
    Attribution, Flow, PnlSplit, TradeRecord, TradeRole, TradeVenue, attribute, markout_eur,
    markouts_bp,
};

use super::{
    BrokerLine, Counts, FlowOutcome, LimitsReport, PolicyLine, PricedPrint, PrintMove, Product,
    Recording, RevealedFlow, Sample, TradeLine, broker_lines, limits_report, policy_lines,
    print_moves, record, reveal, trade_lines,
};
use crate::Sim;

/// Dealer-side markouts at each of [`infl_risk::HORIZONS`].
pub type Markouts = [Option<f64>; 5];

/// One of the player's trades; a leg of a package is one.
#[derive(Clone, Debug, PartialEq)]
pub struct TradeRow {
    pub trade: TradeRecord,
    pub split: PnlSplit,
    pub markouts_bp: Markouts,
    pub markouts_eur: Markouts,
    /// Index in [`Debrief::flows`] of the agent's flow that caused the trade. `None` for
    /// the player's own IDB aggressions and for dealers' quotes crossing the player's order.
    pub flow: Option<usize>,
}

/// One line of the player's blotter: an outright trade or a package as a whole.
#[derive(Clone, Debug, PartialEq)]
pub struct LineRow {
    pub line: TradeLine,
    pub split: PnlSplit,
    /// Of a package: the spread's or the fly's mid against its price.
    pub markouts_bp: Markouts,
    /// Of a package: the sum of its legs'.
    pub markouts_eur: Markouts,
    /// See [`TradeRow::flow`].
    pub flow: Option<usize>,
}

/// An agent's flow and what it was worth to the dealer(s) who took the other side.
#[derive(Clone, Debug, PartialEq)]
pub struct FlowRow {
    pub flow: RevealedFlow,
    pub markouts_bp: Markouts,
    pub markouts_eur: Markouts,
    /// Indices in [`Debrief::trades`].
    pub player_trades: Vec<usize>,
}

/// The player's trades by what was behind them.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// Archetype of the agent, or how the player traded when no agent's flow caused it.
    pub label: String,
    pub informed: bool,
    /// Outright trades.
    pub trades: usize,
    pub size_mm: i64,
    /// Packages, and the size of their long legs.
    pub packages: usize,
    pub packages_mm: i64,
    pub split: PnlSplit,
}

/// How a tenor's composite and the dealers' opinions went, in a quote-driven market.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompositeRow {
    pub tenor: infl_core::Tenor,
    /// The public composite at the open and at the end, bp.
    pub open_bp: f64,
    pub close_bp: f64,
    /// Dispersion of the dealers' opinions, bp: mean of the day, the largest and when.
    pub dispersion_bp: f64,
    pub most_bp: f64,
    pub most_at: SimTime,
}

/// Everything the debrief shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Debrief {
    pub recording: Recording,
    /// [`Sim::player_total_pnl`] at the end: the swaps, the bonds and the rate lines.
    pub pnl: f64,
    /// [`Sim::player_bond_pnl`] at the end; none with bonds off. The attribution is of the rest.
    pub bond_pnl: Option<f64>,
    /// [`Sim::player_rate_pnl`] at the end, the fixings' and the rolls'; none without them. Not
    /// attributed either.
    pub rate_pnl: Option<f64>,
    /// [`Sim::player_exit_pnl`] at the end: the swaps only.
    pub exit_pnl: f64,
    pub attribution: Attribution,
    /// Same order as `Book::trades`.
    pub trades: Vec<TradeRow>,
    /// The same trades, each package once, in time order.
    pub lines: Vec<LineRow>,
    /// One per agent intent, in time order.
    pub flows: Vec<FlowRow>,
    /// Sorted by label, uninformed first.
    pub groups: Vec<Group>,
    pub limits: LimitsReport,
    /// The prices given to brokers, in time order.
    pub brokers: Vec<BrokerLine>,
    /// What the traders' policies did and why, in time order; none without policies.
    pub policies: Vec<PolicyLine>,
    /// Each index print up to the end against what the curve priced at the open, in time order.
    pub prints: Vec<PricedPrint>,
    /// With `macro` on, one line per print that moved the curve or Brent; none off.
    pub moves: Vec<PrintMove>,
}

impl Debrief {
    /// Re-runs the fresh session `sim` with the player's `commands` up to `end_t`.
    pub fn run<S: MarketDataSource>(
        mut sim: Sim<S>,
        commands: &[(SimTime, Command)],
        end_t: SimTime,
    ) -> Result<Self, String> {
        let recording = record(&mut sim, commands, end_t)?;
        Ok(Self::build(&sim, recording))
    }

    /// The PnL of the swaps, which the attribution sums to.
    pub fn swap_pnl(&self) -> f64 {
        self.pnl - self.bond_pnl.unwrap_or(0.0) - self.rate_pnl.unwrap_or(0.0)
    }

    /// Fails unless the re-run produced exactly `original`.
    pub fn verify(&self, original: &[EventRecord]) -> Result<(), String> {
        let again = &self.recording.events;
        let first = original.iter().zip(again).position(|(a, b)| a != b);
        let at = match first {
            Some(k) => k,
            None if original.len() != again.len() => original.len().min(again.len()),
            None => return Ok(()),
        };
        Err(format!(
            "the replay diverges from the journal at event {at} ({} journaled, {} replayed)",
            original.len(),
            again.len()
        ))
    }

    /// The flows to list, in time order, and how many auction interests without a trade are
    /// left out of them (none with `untraded_auctions`).
    pub fn listed_flows(
        &self,
        informed_only: bool,
        untraded_auctions: bool,
    ) -> (Vec<&FlowRow>, usize) {
        let rows: Vec<&FlowRow> = self
            .flows
            .iter()
            .filter(|f| f.flow.informed || !informed_only)
            .collect();
        let all = rows.len();
        let listed: Vec<&FlowRow> = rows
            .into_iter()
            .filter(|f| untraded_auctions || !f.flow.untraded_auction())
            .collect();
        let hidden = all - listed.len();
        (listed, hidden)
    }

    /// One line per tenor; none when a latent fair made the market.
    pub fn composite(&self) -> Vec<CompositeRow> {
        let timeline = &self.recording.timeline;
        let samples: Vec<&Sample> = timeline.samples.iter().collect();
        let quoted = samples.iter().filter(|s| !s.dispersion_bp.is_empty());
        let quoted: Vec<&Sample> = quoted.copied().collect();
        let (Some(first), Some(last)) = (quoted.first(), quoted.last()) else {
            return Vec::new();
        };
        let row = |(i, tenor): (usize, &infl_core::Tenor)| {
            let mut most = (0.0, first.t);
            let mut sum = 0.0;
            for s in &quoted {
                let d = s.dispersion_bp[i];
                sum += d;
                if d > most.0 {
                    most = (d, s.t);
                }
            }
            CompositeRow {
                tenor: *tenor,
                open_bp: first.fair_bp[i],
                close_bp: last.fair_bp[i],
                dispersion_bp: sum / quoted.len() as f64,
                most_bp: most.0,
                most_at: most.1,
            }
        };
        timeline.pillars.iter().enumerate().map(row).collect()
    }

    /// The player's outright trades and packages.
    pub fn counts(&self) -> Counts {
        Counts::of(self.lines.iter().map(|l| &l.line))
    }

    /// `sim` must be the session `recording` comes from, at its end.
    fn build<S: MarketDataSource>(sim: &Sim<S>, recording: Recording) -> Self {
        let book = sim.player_book();
        let end = recording.end_t;
        let attribution = attribute(
            book,
            end,
            |i| sim.mark_bp(i),
            |from, onto, q, dt| {
                sim.impact_params()
                    .cross_bp(from.tenor(), onto.tenor(), q, dt)
            },
        );
        let markouts = |f: &Flow| {
            let bp = markouts_bp(f, end, |i, t| recording.timeline.mid_at(i, t));
            let pv01 = book.pv01_table().of(f.instr);
            (bp, bp.map(|m| m.map(|m| markout_eur(f, m, pv01))))
        };

        let done = fills(&recording.events);
        let packages = packages(&recording.events);
        let mut by_venue: BTreeMap<TradeVenue, usize> = BTreeMap::new();
        let mut flows: Vec<FlowRow> = Vec::new();
        for flow in reveal(&recording.events) {
            let keys: Vec<TradeVenue> = match &flow.outcome {
                FlowOutcome::RfqDone { rfq_id, .. } => vec![TradeVenue::Rfq(*rfq_id)],
                FlowOutcome::Idb { trade_ids, .. } => {
                    trade_ids.iter().map(|id| TradeVenue::Idb(*id)).collect()
                }
                FlowOutcome::Auction { trade_ids, .. } => trade_ids
                    .iter()
                    .map(|id| TradeVenue::Auction(*id))
                    .collect(),
                FlowOutcome::Spread { trade_ids, .. } => {
                    trade_ids.iter().map(|id| TradeVenue::Spread(*id)).collect()
                }
                _ => Vec::new(),
            };
            let parts: Vec<Part> = match flow.order {
                Some((Product::Outright(instr), side, rfq_mm)) => keys
                    .iter()
                    .filter_map(|k| {
                        let (t, px, fill_mm) = *done.get(k)?;
                        let size_mm = fill_mm.unwrap_or(rfq_mm);
                        let dealer = Flow {
                            t,
                            instr,
                            side: side.opposite(),
                            px,
                            size_mm,
                        };
                        Some((size_mm, markouts(&dealer)))
                    })
                    .collect(),
                Some((Product::Spread(_), ..)) => keys
                    .iter()
                    .filter_map(|k| {
                        let [short, long] = packages.get(k)?;
                        Some((long.size_mm, both(markouts(short), markouts(long))))
                    })
                    .collect(),
                // No client trades a fly (design of M7).
                Some((Product::Fly(_), ..)) | None => Vec::new(),
            };
            for k in keys {
                by_venue.insert(k, flows.len());
            }
            let (bp, eur) = combine(&parts);
            flows.push(FlowRow {
                flow,
                markouts_bp: bp,
                markouts_eur: eur,
                player_trades: Vec::new(),
            });
        }

        let mut trades = Vec::new();
        for (n, (t, split)) in book.trades().iter().zip(&attribution.by_trade).enumerate() {
            let (bp, eur) = markouts(&Flow {
                t: t.t,
                instr: t.instr,
                side: t.side,
                px: t.px,
                size_mm: t.size_mm,
            });
            let flow = match t.role {
                TradeRole::IdbAggressive | TradeRole::SpreadAggressive => None,
                _ => by_venue.get(&t.venue).copied(),
            };
            if let Some(k) = flow {
                flows[k].player_trades.push(n);
            }
            trades.push(TradeRow {
                trade: t.clone(),
                split: *split,
                markouts_bp: bp,
                markouts_eur: eur,
                flow,
            });
        }

        let mut lines = Vec::new();
        let mut groups: BTreeMap<(String, bool), Group> = BTreeMap::new();
        for line in trade_lines(book.trades()) {
            let row = line_row(line, &trades);
            let (label, informed) = match row.flow {
                Some(k) => {
                    let f = &flows[k].flow;
                    (f.archetype.clone(), f.informed)
                }
                None => {
                    let label = match row.line.role {
                        TradeRole::IdbAggressive => "own IDB orders",
                        TradeRole::SpreadAggressive if matches!(row.line.what, Product::Fly(_)) => {
                            "own fly orders"
                        }
                        TradeRole::SpreadAggressive => "own spread orders",
                        TradeRole::Auction => "auction",
                        TradeRole::Rfq | TradeRole::IdbPassive | TradeRole::SpreadPassive => {
                            "dealer quotes"
                        }
                    };
                    (label.into(), false)
                }
            };
            let g = groups
                .entry((label.clone(), informed))
                .or_insert_with(|| Group {
                    label,
                    informed,
                    trades: 0,
                    size_mm: 0,
                    packages: 0,
                    packages_mm: 0,
                    split: PnlSplit::default(),
                });
            if row.line.is_package() {
                g.packages += 1;
                g.packages_mm += row.line.size_mm;
            } else {
                g.trades += 1;
                g.size_mm += row.line.size_mm;
            }
            g.split += row.split;
            lines.push(row);
        }
        Self {
            pnl: sim.player_total_pnl(),
            bond_pnl: sim.bonds_on().then(|| sim.player_bond_pnl()),
            rate_pnl: (sim.fixings_on() || sim.rolls_on()).then(|| sim.player_rate_pnl()),
            exit_pnl: sim.player_exit_pnl(),
            attribution,
            trades,
            lines,
            flows,
            groups: groups.into_values().collect(),
            brokers: broker_lines(&recording.events),
            policies: policy_lines(&recording.events),
            prints: sim
                .priced_prints
                .iter()
                .filter(|p| p.t <= recording.end_t)
                .cloned()
                .collect(),
            limits: limits_report(&recording, book.pv01_table(), &sim.limits().cfg),
            moves: match sim.macro_on() {
                true => {
                    let tl = &recording.timeline;
                    let ea = tl.pillars.iter().map(|t| book.pv01_table().get(*t));
                    let fr = tl.fr_tenors.iter();
                    let fr = fr.map(|t| book.pv01_table().of(Instrument::FrZc(*t)));
                    let pv01: Vec<f64> = ea.chain(fr).collect();
                    print_moves(&recording.events, tl, &pv01, sim.market.params())
                }
                false => Vec::new(),
            },
            recording,
        }
    }
}

/// The line of `line`'s records.
fn line_row(line: TradeLine, trades: &[TradeRow]) -> LineRow {
    let rows = || line.legs.iter().map(|k| &trades[*k]);
    let mut split = PnlSplit::default();
    let mut marks: (Markouts, Markouts) = ([Some(0.0); 5], [Some(0.0); 5]);
    // In bp, a fly counts its belly twice: 2·B − A − C.
    let fly = matches!(line.what, Product::Fly(_));
    for (n, r) in rows().enumerate() {
        split += r.split;
        let times = if fly && n == 1 { 2.0 } else { 1.0 };
        let bp = r.markouts_bp.map(|m| m.map(|m| m * times));
        marks = both(marks, (bp, r.markouts_eur));
    }
    LineRow {
        split,
        markouts_bp: marks.0,
        markouts_eur: marks.1,
        flow: rows().next().and_then(|r| r.flow),
        line,
    }
}

/// Markouts of two legs done at once, summed: in bp, those of the spread.
fn both(a: (Markouts, Markouts), b: (Markouts, Markouts)) -> (Markouts, Markouts) {
    let sum = |a: Markouts, b: Markouts| -> Markouts {
        std::array::from_fn(|h| a[h].zip(b[h]).map(|(a, b)| a + b))
    };
    (sum(a.0, b.0), sum(a.1, b.1))
}

/// Size and markouts of one fill of a flow.
type Part = (i64, (Markouts, Markouts));

/// Markouts of a flow done in several fills: size-weighted bp, summed EUR. Auction fills
/// may be minutes apart: a horizon that some fill has not reached is undefined.
fn combine(parts: &[Part]) -> (Markouts, Markouts) {
    let size: i64 = parts.iter().map(|(mm, _)| mm).sum();
    let (mut bp, mut eur): (Markouts, Markouts) = ([None; 5], [None; 5]);
    for (n, (mm, (b, e))) in parts.iter().enumerate() {
        for h in 0..5 {
            // The sum so far: none before the first fill.
            let so_far = if n == 0 { Some(0.0) } else { bp[h] };
            bp[h] = so_far
                .zip(b[h])
                .map(|(sum, b)| sum + b * *mm as f64 / size as f64);
            let so_far = if n == 0 { Some(0.0) } else { eur[h] };
            eur[h] = so_far.zip(e[h]).map(|(sum, e)| sum + e);
        }
    }
    (bp, eur)
}

/// The (short, long) legs of every package, from the side of the dealer who was resting.
fn packages(events: &[EventRecord]) -> BTreeMap<TradeVenue, [Flow; 2]> {
    let legs = |r: &EventRecord| match &r.event {
        Event::SpreadTrade {
            trade_id,
            spread,
            aggressor_side,
            size_mm,
            short_mm,
            short_px,
            long_px,
            ..
        } => {
            let sized = [(*short_px, *short_mm), (*long_px, *size_mm)];
            let sides = spread.legs(aggressor_side.opposite());
            let leg = |n: usize| Flow {
                t: r.t,
                instr: sides[n].0,
                side: sides[n].1,
                px: sized[n].0,
                size_mm: sized[n].1,
            };
            Some((TradeVenue::Spread(*trade_id), [leg(0), leg(1)]))
        }
        _ => None,
    };
    events.iter().filter_map(legs).collect()
}

/// Time, price and (IDB, auction) size of every trade.
fn fills(events: &[EventRecord]) -> BTreeMap<TradeVenue, (SimTime, Bp8, Option<i64>)> {
    events
        .iter()
        .filter_map(|r| match &r.event {
            Event::RfqDone { rfq_id, px, .. } => Some((TradeVenue::Rfq(*rfq_id), (r.t, *px, None))),
            Event::IdbTrade {
                trade_id,
                px,
                size_mm,
                ..
            } => Some((TradeVenue::Idb(*trade_id), (r.t, *px, Some(*size_mm)))),
            Event::WorkupTrade {
                trade_id,
                px,
                size_mm,
                ..
            } => Some((TradeVenue::Idb(*trade_id), (r.t, *px, Some(*size_mm)))),
            Event::AuctionTrade {
                trade_id,
                px,
                size_mm,
                ..
            } => Some((TradeVenue::Auction(*trade_id), (r.t, *px, Some(*size_mm)))),
            Event::PlatformTrade {
                trade_id,
                line: PlatformLine::Outright(_),
                px,
                size_mm,
                ..
            } => Some((TradeVenue::Auction(*trade_id), (r.t, *px, Some(*size_mm)))),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::{Instrument, Side, Tenor};

    #[test]
    fn golden_markouts_of_a_flow_done_in_two_fills() {
        // Dealer sold 30mm at 245.0 and 10mm at 246.0. Toy markout: bp = 247 − px on every
        // horizon but the last; EUR = bp·mm·100.
        let leg = |px, size_mm| Flow {
            t: SimTime(0),
            instr: Instrument::HicpZc(Tenor::years(10).unwrap()),
            side: Side::Sell,
            px: Bp8(px),
            size_mm,
        };
        let toy = |f: &Flow| {
            let bp = 247.0 - f.px.as_bp();
            let mut b = [Some(bp); 5];
            b[4] = None;
            let mut e = [Some(bp * f.size_mm as f64 * 100.0); 5];
            e[4] = None;
            (b, e)
        };
        // bp: (2·30 + 1·10)/40 = 1.75. EUR: 2·30·100 + 1·10·100 = 7,000.
        let part = |f: Flow| (f.size_mm, toy(&f));
        let (bp, eur) = combine(&[part(leg(1960, 30)), part(leg(1968, 10))]);
        assert!((bp[0].unwrap() - 1.75).abs() < 1e-12);
        assert!((eur[0].unwrap() - 7_000.0).abs() < 1e-9);
        assert!(bp[4].is_none() && eur[4].is_none());
        assert_eq!(combine(&[]), ([None; 5], [None; 5]));
    }

    #[test]
    fn golden_markouts_of_fills_at_different_times() {
        // An auction interest of 40mm filled twice: the later fill's third horizon is past
        // the end of the session, so the flow has no third markout (not a partial one).
        let leg = |t, size_mm| Flow {
            t: SimTime(t),
            instr: Instrument::HicpZc(Tenor::years(10).unwrap()),
            side: Side::Sell,
            px: Bp8(1960),
            size_mm,
        };
        let toy = |f: &Flow| {
            let known = if f.t.0 == 0 { 3 } else { 2 };
            let m: Markouts = std::array::from_fn(|h| (h < known).then_some(2.0));
            (m, m.map(|x| x.map(|x| x * f.size_mm as f64 * 100.0)))
        };
        for legs in [[leg(0, 30), leg(60, 10)], [leg(60, 10), leg(0, 30)]] {
            // bp: (2·30 + 2·10)/40 = 2. EUR: 200·40 = 8,000.
            let (bp, eur) = combine(&legs.map(|f| (f.size_mm, toy(&f))));
            assert!((bp[1].unwrap() - 2.0).abs() < 1e-12);
            assert!((eur[1].unwrap() - 8_000.0).abs() < 1e-9);
            assert!(bp[2].is_none() && eur[2].is_none());
        }
    }
}
