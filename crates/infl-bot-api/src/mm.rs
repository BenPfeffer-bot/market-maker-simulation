//! An example rule-based market maker.
//!
//! A pure function of the [`Observation`]: no RNG, no clock, so the same seed gives the same
//! journal. Every decision, for each outright:
//!
//! - reservation `r = mark_bp − skew_bp · u`, with `u` the signed use of the DV01 limit where the
//!   tenor's risk goes (`u = Σ_b w_b · sign(dv01_b) · usage_b` over the buckets the book splits the
//!   tenor into, clamped to [−1, 1]): the linear inventory skew of Avellaneda and Stoikov (2008),
//!   "High-frequency trading in a limit order book", *Quantitative Finance* 8(3);
//! - `bid = floor8(r − half_spread_bp)`, `offer = ceil8(r + half_spread_bp)`, in eighths of a bp;
//! - no bid when `u` or the signed total use reaches `max_usage` (no offer symmetrically); stopped
//!   out, or with the loss at `max_usage` of the stop, only the side that reduces, at most the
//!   position;
//! - from `quiet_before_ms` before a scheduled print (public calendar) to `quiet_after_ms` after
//!   it, no order and every new RFQ passed, as the dealers step away;
//! - one order per side of `size_mm`, cancelled and posted again when its target moves;
//! - an RFQ not yet quoted gets the side the client needs, or a pass if that side is not allowed
//!   or, reducing, if orders and RFQs together could trade past the position.

use infl_core::{Bp8, Command, DEFAULT_CLIP_MM, Instrument, Side, SimTime};
use infl_risk::bucket_weights;

use crate::{Action, Observation, Player, RfqObs, RiskObs, What};

/// The parameters of [`MarketMaker`]. (D): placeholders awaiting the desk.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MmParams {
    /// Half the width it quotes, bp (D: a 1 bp width, the IDB width of the 5y and 10y).
    pub half_spread_bp: f64,
    /// How far a whole limit of risk moves its prices, bp (D: the dealers' order).
    pub skew_bp: f64,
    /// Size of each order, EUR mm.
    pub size_mm: i64,
    /// Share of a limit, or of the stop-loss, beyond which it stops adding (the head of desk
    /// warns at 80 %).
    pub max_usage: f64,
    /// No quote from this long before a scheduled print, ms (D).
    pub quiet_before_ms: i64,
    /// … until this long after it, ms (D).
    pub quiet_after_ms: i64,
}

impl Default for MmParams {
    fn default() -> Self {
        Self {
            half_spread_bp: 0.5,
            skew_bp: 2.0,
            size_mm: DEFAULT_CLIP_MM,
            max_usage: 0.8,
            quiet_before_ms: 5 * SimTime::MINUTE,
            quiet_after_ms: 5 * SimTime::MINUTE,
        }
    }
}

/// Quotes both sides of every outright around the public mid, skewed by its inventory.
#[derive(Clone, Debug, Default)]
pub struct MarketMaker {
    pub params: MmParams,
    /// The times of the scheduled prints, from the public calendar.
    prints: Vec<SimTime>,
}

impl MarketMaker {
    pub fn new(params: MmParams) -> Self {
        Self {
            params,
            prints: Vec::new(),
        }
    }

    /// It stays away around these scheduled prints (their times are public: the calendar).
    pub fn with_prints(self, prints: impl IntoIterator<Item = SimTime>) -> Self {
        Self {
            prints: prints.into_iter().collect(),
            ..self
        }
    }

    /// Around a print: no order, no RFQ answered but passes.
    fn quiet(&self, t: SimTime) -> bool {
        let p = &self.params;
        self.prints
            .iter()
            .any(|at| at.0 - p.quiet_before_ms <= t.0 && t.0 <= at.0 + p.quiet_after_ms)
    }
}

/// Rounding slack, in ticks: a price on a tick stays on it despite the float error.
const TICK_SLACK: f64 = 1e-9;

fn floor8(bp: f64) -> Bp8 {
    Bp8((bp * Bp8::PER_BP as f64 + TICK_SLACK).floor() as i64)
}

fn ceil8(bp: f64) -> Bp8 {
    Bp8((bp * Bp8::PER_BP as f64 - TICK_SLACK).ceil() as i64)
}

/// Signed use of a limit: positive when long inflation risk.
fn signed(dv01: f64, usage: f64) -> f64 {
    if dv01 < 0.0 { -usage } else { usage }
}

/// What it wants on one side of an outright: price and size.
type Target = Option<(Bp8, i64)>;

impl MarketMaker {
    /// Signed use of the limits where `instr`'s risk goes, clamped to [−1, 1].
    fn usage(risk: &RiskObs, instr: Instrument) -> f64 {
        let u: f64 = bucket_weights(instr.tenor().n_years())
            .into_iter()
            .map(|(b, w)| w * signed(risk.bucket_dv01[b], risk.bucket_usage[b]))
            .sum();
        u.clamp(-1.0, 1.0)
    }

    /// Stopped out, or near the stop: it only reduces.
    fn reducing(&self, risk: &RiskObs) -> bool {
        risk.stopped_out || risk.stop_usage >= self.params.max_usage
    }

    /// Its bid and offer on an outright of that mark; `have`: what its bid and its offer may
    /// still trade while it reduces, EUR mm.
    fn targets(
        &self,
        risk: &RiskObs,
        instr: Instrument,
        mark_bp: f64,
        have: [i64; 2],
    ) -> [Target; 2] {
        let p = &self.params;
        let u = Self::usage(risk, instr);
        let total = signed(risk.total_dv01, risk.total_usage);
        let r = mark_bp - p.skew_bp * u;
        let bid = (floor8(r - p.half_spread_bp), p.size_mm);
        let offer = (ceil8(r + p.half_spread_bp), p.size_mm);
        if self.reducing(risk) {
            let reduce = |(px, mm): (Bp8, i64), have: i64| (have > 0).then_some((px, mm.min(have)));
            return [reduce(bid, have[0]), reduce(offer, have[1])];
        }
        let max = p.max_usage;
        [
            (u < max && total < max).then_some(bid),
            (-u < max && -total < max).then_some(offer),
        ]
    }
}

impl Player for MarketMaker {
    fn act(&mut self, obs: &Observation) -> Action {
        // Every cancel goes before any post: a new bid may cross its own old offer.
        let mut commands = Vec::new();
        let mut posts = Vec::new();
        let mut quotes = Vec::new();
        let quiet = self.quiet(obs.t);
        let reducing = self.reducing(&obs.risk);
        // The client buys: it sells, at its offer (index 1).
        let side = |r: &RfqObs| match r.client_side {
            Side::Buy => 1,
            Side::Sell => 0,
        };
        for line in &obs.instruments {
            // Reducing, its live RFQ quotes are firm: they come first in the position it may
            // still trade, before its orders and new RFQs.
            let mut have = [-line.position_mm, line.position_mm];
            for r in obs
                .rfqs
                .iter()
                .filter(|r| r.instr == line.instr && r.quoted.is_some())
            {
                have[side(r)] -= r.size_mm;
            }
            let targets = match quiet {
                true => [None, None],
                false => self.targets(&obs.risk, line.instr, line.mark_bp, have),
            };
            for (side, target) in [Side::Buy, Side::Sell].into_iter().zip(targets) {
                let live = obs
                    .orders
                    .iter()
                    .filter(|o| o.what == What::Outright(line.instr) && o.side == side);
                let mut kept = false;
                for o in live {
                    if !kept && target == Some((o.px, o.size_mm)) {
                        kept = true;
                    } else {
                        commands.push(Command::Cancel {
                            order_id: o.order_id,
                        });
                    }
                }
                if let Some((px, size_mm)) = target.filter(|_| !kept) {
                    posts.push(Command::Post {
                        instr: line.instr,
                        side,
                        px,
                        size_mm,
                    });
                }
            }
            // Reducing, what each side may still trade once its order fills.
            let room = |k: usize| match reducing {
                true => have[k] - targets[k].map_or(0, |(_, mm)| mm),
                false => i64::MAX,
            };
            let rooms = [room(0), room(1)];
            quotes.push((line.instr, targets, rooms));
        }
        commands.append(&mut posts);
        for r in obs.rfqs.iter().filter(|r| r.quoted.is_none()) {
            let Some((_, targets, rooms)) = quotes.iter_mut().find(|(i, ..)| *i == r.instr) else {
                continue;
            };
            let k = side(r);
            commands.push(match targets[k] {
                Some((px, _)) if r.size_mm <= rooms[k] => {
                    rooms[k] -= r.size_mm;
                    Command::QuoteRfq {
                        rfq_id: r.rfq_id,
                        px,
                    }
                }
                _ => Command::PassRfq { rfq_id: r.rfq_id },
            });
        }
        Action::of(commands)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InstrumentObs, OBSERVATION_VERSION, OrderObs};
    use infl_core::{SimTime, Tenor};

    fn zc(y: u32) -> Instrument {
        Instrument::HicpZc(Tenor::years(y).unwrap())
    }

    fn line(y: u32, mark_bp: f64, position_mm: i64) -> InstrumentObs {
        InstrumentObs {
            instr: zc(y),
            bid: None,
            offer: None,
            mark_bp,
            position_mm,
        }
    }

    fn flat() -> RiskObs {
        RiskObs {
            bucket_dv01: [0.0; 6],
            bucket_usage: [0.0; 6],
            total_dv01: 0.0,
            total_usage: 0.0,
            pnl: 0.0,
            exit_pnl: 0.0,
            stop_usage: 0.0,
            stopped_out: false,
        }
    }

    fn obs(instruments: Vec<InstrumentObs>, risk: RiskObs) -> Observation {
        Observation {
            version: OBSERVATION_VERSION,
            t: SimTime(9 * SimTime::HOUR),
            end: SimTime(17 * SimTime::HOUR),
            instruments,
            spreads: vec![],
            rfqs: vec![],
            orders: vec![],
            auction: vec![],
            risk,
            brent: None,
            prints: vec![],
            tape: vec![],
            fills: vec![],
            refused: vec![],
        }
    }

    /// 10y risk, all in the 10y bucket (index 2): `dv01` EUR/bp at `usage` of the limit.
    fn long_10y(dv01: f64, usage: f64) -> RiskObs {
        let mut r = flat();
        r.bucket_dv01[2] = dv01;
        r.bucket_usage[2] = usage;
        r
    }

    fn post(y: u32, side: Side, ticks: i64, size_mm: i64) -> Command {
        Command::Post {
            instr: zc(y),
            side,
            px: Bp8(ticks),
            size_mm,
        }
    }

    fn mm() -> MarketMaker {
        MarketMaker::default()
    }

    #[test]
    fn a_flat_book_quotes_half_a_bp_each_side_of_the_mark() {
        // r = 245.0; bid = floor8(244.5) = 1956 ticks, offer = ceil8(245.5) = 1964 ticks.
        let o = obs(vec![line(10, 245.0, 0)], flat());
        assert_eq!(
            mm().act(&o).commands,
            vec![
                post(10, Side::Buy, 1956, 25),
                post(10, Side::Sell, 1964, 25)
            ]
        );
    }

    #[test]
    fn prices_round_away_from_the_reservation() {
        // mark 245.0625 (half a tick): r − 0.5 = 244.5625 = 1956.5 ticks → floor 1956;
        // r + 0.5 = 245.5625 = 1964.5 ticks → ceil 1965. Never narrower than asked.
        let o = obs(vec![line(10, 245.0625, 0)], flat());
        assert_eq!(
            mm().act(&o).commands,
            vec![
                post(10, Side::Buy, 1956, 25),
                post(10, Side::Sell, 1965, 25)
            ]
        );
    }

    #[test]
    fn long_risk_skews_both_prices_down() {
        // u = +1 · 0.5 (10y wholly in the 10y bucket); skew = 2.0 · 0.5 = 1.0 bp; r = 244.0;
        // bid = floor8(243.5) = 1948, offer = ceil8(244.5) = 1956.
        let o = obs(vec![line(10, 245.0, 50)], long_10y(75_000.0, 0.5));
        assert_eq!(
            mm().act(&o).commands,
            vec![
                post(10, Side::Buy, 1948, 25),
                post(10, Side::Sell, 1956, 25)
            ]
        );
    }

    #[test]
    fn short_risk_skews_both_prices_up() {
        // u = −1 · 0.5; skew = −1.0 bp; r = 246.0; bid = floor8(245.5) = 1964,
        // offer = ceil8(246.5) = 1972.
        let o = obs(vec![line(10, 245.0, -50)], long_10y(-75_000.0, 0.5));
        assert_eq!(
            mm().act(&o).commands,
            vec![
                post(10, Side::Buy, 1964, 25),
                post(10, Side::Sell, 1972, 25)
            ]
        );
    }

    #[test]
    fn a_tenor_between_buckets_takes_its_share_of_each() {
        // 12y splits linearly in years over 10y (3/5) and 15y (2/5) (`bucket_weights`).
        // u = 0.6 · (+0.5) + 0.4 · (−0.25) = 0.2; skew = 0.4 bp; r = 249.6;
        // bid = floor8(249.1) = floor(1992.8) = 1992, offer = ceil8(250.1) = ceil(2000.8) = 2001.
        let mut risk = flat();
        risk.bucket_dv01[2] = 75_000.0;
        risk.bucket_usage[2] = 0.5;
        risk.bucket_dv01[3] = -37_500.0;
        risk.bucket_usage[3] = 0.25;
        let o = obs(vec![line(12, 250.0, 0)], risk);
        assert_eq!(
            mm().act(&o).commands,
            vec![
                post(12, Side::Buy, 1992, 25),
                post(12, Side::Sell, 2001, 25)
            ]
        );
    }

    #[test]
    fn at_the_warning_level_it_stops_adding() {
        // u = 0.8 = max_usage: no bid. skew = 1.6; r = 243.4; offer = ceil8(243.9) =
        // ceil(1951.2) = 1952.
        let o = obs(vec![line(10, 245.0, 80)], long_10y(120_000.0, 0.8));
        assert_eq!(mm().act(&o).commands, vec![post(10, Side::Sell, 1952, 25)]);
    }

    #[test]
    fn a_short_total_at_the_warning_level_stops_offers_everywhere() {
        // Total −240k at 0.8 of its limit; the 5y alone is flat: u = 0, r = 230.0, bid 1836.
        let mut risk = flat();
        risk.total_dv01 = -240_000.0;
        risk.total_usage = 0.8;
        let o = obs(vec![line(5, 230.0, 0)], risk);
        assert_eq!(mm().act(&o).commands, vec![post(5, Side::Buy, 1836, 25)]);
    }

    #[test]
    fn stopped_out_it_only_reduces_and_no_more_than_the_position() {
        // Long 10mm of 10y, stopped out: an offer of 10mm only. u = 0.1, skew 0.2, r = 244.8,
        // offer = ceil8(245.3) = ceil(1962.4) = 1963. The flat 5y gets nothing.
        let mut risk = long_10y(15_000.0, 0.1);
        risk.stopped_out = true;
        let o = obs(vec![line(5, 230.0, 0), line(10, 245.0, 10)], risk);
        assert_eq!(mm().act(&o).commands, vec![post(10, Side::Sell, 1963, 10)]);
    }

    #[test]
    fn near_its_stop_it_only_reduces() {
        // stop_usage 0.8 = max_usage: as if stopped out. Short 30mm of 10y: a bid of 25mm;
        // u = −0.2, skew −0.4, r = 245.4, bid = floor8(244.9) = floor(1959.2) = 1959.
        let mut risk = long_10y(-30_000.0, 0.2);
        risk.stop_usage = 0.8;
        let o = obs(vec![line(10, 245.0, -30)], risk);
        assert_eq!(mm().act(&o).commands, vec![post(10, Side::Buy, 1959, 25)]);
    }

    #[test]
    fn around_a_scheduled_print_it_pulls_and_passes() {
        // Print at 11:00; quiet from 10:55 to 11:05 (inclusive). At 10:56 its bid #5 goes and
        // the RFQ is passed; at 10:54 and 11:06 it quotes as usual (1956 / 1964).
        let print = SimTime(11 * SimTime::HOUR);
        let mut bot = MarketMaker::default().with_prints([print]);
        let mut o = obs(vec![line(10, 245.0, 0)], flat());
        o.orders = vec![order(5, Side::Buy, 1956, 25)];
        o.rfqs = vec![rfq(31, Side::Buy, None)];
        o.t = SimTime(print.0 - 4 * SimTime::MINUTE);
        assert_eq!(
            bot.act(&o).commands,
            vec![
                Command::Cancel { order_id: 5 },
                Command::PassRfq { rfq_id: 31 }
            ]
        );
        for t in [print.0 - 6 * SimTime::MINUTE, print.0 + 6 * SimTime::MINUTE] {
            o.t = SimTime(t);
            assert_eq!(
                bot.act(&o).commands,
                vec![
                    post(10, Side::Sell, 1964, 25),
                    Command::QuoteRfq {
                        rfq_id: 31,
                        px: Bp8(1964)
                    }
                ]
            );
        }
    }

    fn order(id: u64, side: Side, ticks: i64, size_mm: i64) -> OrderObs {
        OrderObs {
            order_id: id,
            what: What::Outright(zc(10)),
            side,
            px: Bp8(ticks),
            size_mm,
        }
    }

    #[test]
    fn an_order_on_target_stays_and_one_off_target_is_replaced() {
        // Targets 1956 / 1964 (flat, mark 245). The bid #3 is there; the offer #4 at 1966 moves.
        let mut o = obs(vec![line(10, 245.0, 0)], flat());
        o.orders = vec![
            order(3, Side::Buy, 1956, 25),
            order(4, Side::Sell, 1966, 25),
        ];
        assert_eq!(
            mm().act(&o).commands,
            vec![
                Command::Cancel { order_id: 4 },
                post(10, Side::Sell, 1964, 25)
            ]
        );
    }

    #[test]
    fn a_side_no_longer_wanted_is_cancelled() {
        // At the warning level the resting bid #7 goes; the offer is posted at 1952.
        let mut o = obs(vec![line(10, 245.0, 80)], long_10y(120_000.0, 0.8));
        o.orders = vec![order(7, Side::Buy, 1948, 25)];
        assert_eq!(
            mm().act(&o).commands,
            vec![
                Command::Cancel { order_id: 7 },
                post(10, Side::Sell, 1952, 25)
            ]
        );
    }

    fn rfq(id: u64, client_side: Side, quoted: Option<Bp8>) -> RfqObs {
        RfqObs {
            rfq_id: id,
            client: "real money".into(),
            instr: zc(10),
            client_side,
            size_mm: 50,
            ms_left: 5_000,
            rivals: 3,
            quoted,
        }
    }

    #[test]
    fn rfqs_get_its_price_for_the_side_the_client_needs() {
        // Flat, mark 245: the buying client gets the offer 1964, the selling one the bid
        // 1956; the one already quoted is left alone. Screen orders come first.
        let mut o = obs(vec![line(10, 245.0, 0)], flat());
        o.orders = vec![
            order(1, Side::Buy, 1956, 25),
            order(2, Side::Sell, 1964, 25),
        ];
        o.rfqs = vec![
            rfq(11, Side::Buy, None),
            rfq(12, Side::Sell, None),
            rfq(13, Side::Buy, Some(Bp8(1970))),
        ];
        assert_eq!(
            mm().act(&o).commands,
            vec![
                Command::QuoteRfq {
                    rfq_id: 11,
                    px: Bp8(1964)
                },
                Command::QuoteRfq {
                    rfq_id: 12,
                    px: Bp8(1956)
                },
            ]
        );
    }

    #[test]
    fn every_cancel_goes_before_any_post() {
        // Mark 245 → 246.5: the new bid floor8(246.0) = 1968 is above the old offer #2 at 1964,
        // so #2 must go before the bid is posted (else the book refuses a self-cross).
        // Offer = ceil8(247.0) = 1976.
        let mut o = obs(vec![line(10, 246.5, 0)], flat());
        o.orders = vec![
            order(1, Side::Buy, 1956, 25),
            order(2, Side::Sell, 1964, 25),
        ];
        assert_eq!(
            mm().act(&o).commands,
            vec![
                Command::Cancel { order_id: 1 },
                Command::Cancel { order_id: 2 },
                post(10, Side::Buy, 1968, 25),
                post(10, Side::Sell, 1976, 25)
            ]
        );
    }

    #[test]
    fn reducing_it_quotes_an_rfq_only_within_the_position_left() {
        // Near the stop, short 30mm of 10y: its bid takes 25mm (as in `near_its_stop_it_only_reduces`),
        // 5mm are left; a client selling 50mm would flip it to long 45mm: pass. Short 80mm:
        // 55mm left after the bid, the 50mm RFQ fits and gets the bid 1959.
        let mut risk = long_10y(-30_000.0, 0.2);
        risk.stop_usage = 0.8;
        let mut o = obs(vec![line(10, 245.0, -30)], risk);
        o.orders = vec![order(1, Side::Buy, 1959, 25)];
        o.rfqs = vec![rfq(41, Side::Sell, None)];
        assert_eq!(mm().act(&o).commands, vec![Command::PassRfq { rfq_id: 41 }]);
        o.instruments = vec![line(10, 245.0, -80)];
        assert_eq!(
            mm().act(&o).commands,
            vec![Command::QuoteRfq {
                rfq_id: 41,
                px: Bp8(1959)
            }]
        );
    }

    #[test]
    fn reducing_an_rfq_already_quoted_takes_its_share_of_the_position() {
        // Short 80mm near the stop: bid 25mm, a live quote on a 50mm RFQ, 5mm left: the new
        // 50mm RFQ is passed.
        let mut risk = long_10y(-30_000.0, 0.2);
        risk.stop_usage = 0.8;
        let mut o = obs(vec![line(10, 245.0, -80)], risk);
        o.orders = vec![order(1, Side::Buy, 1959, 25)];
        o.rfqs = vec![
            rfq(41, Side::Sell, Some(Bp8(1959))),
            rfq(42, Side::Sell, None),
        ];
        assert_eq!(mm().act(&o).commands, vec![Command::PassRfq { rfq_id: 42 }]);
    }

    #[test]
    fn reducing_a_quoted_rfq_comes_before_its_bid() {
        // Short 60mm near the stop with a live quote to buy 50mm on an RFQ: 10mm left for the
        // bid (not 25), which replaces #1; nothing left for the new 50mm RFQ.
        let mut risk = long_10y(-30_000.0, 0.2);
        risk.stop_usage = 0.8;
        let mut o = obs(vec![line(10, 245.0, -60)], risk);
        o.orders = vec![order(1, Side::Buy, 1959, 25)];
        o.rfqs = vec![
            rfq(41, Side::Sell, Some(Bp8(1959))),
            rfq(42, Side::Sell, None),
        ];
        assert_eq!(
            mm().act(&o).commands,
            vec![
                Command::Cancel { order_id: 1 },
                post(10, Side::Buy, 1959, 10),
                Command::PassRfq { rfq_id: 42 }
            ]
        );
    }

    #[test]
    fn an_rfq_on_a_side_not_allowed_is_passed() {
        // At the warning level long: a client selling to it would add; pass. Offer 1952 stays.
        let mut o = obs(vec![line(10, 245.0, 80)], long_10y(120_000.0, 0.8));
        o.orders = vec![order(2, Side::Sell, 1952, 25)];
        o.rfqs = vec![rfq(21, Side::Sell, None)];
        assert_eq!(mm().act(&o).commands, vec![Command::PassRfq { rfq_id: 21 }]);
    }
}
