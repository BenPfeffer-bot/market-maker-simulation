//! A dealer on the broker's spreads: quotes them two-way from its own view of the legs, and
//! takes a resting price that is richer than trading the legs.
//!
//! It never quotes through its own view, nor at a price someone could lock in against the
//! outright screen of the others. It quotes like on the outrights: same requote tolerance, out
//! around a print, back wider and smaller. Its orders are linked with its outright ones, see
//! `Dealer::on_passive_fill`.

use std::collections::{BTreeMap, BTreeSet};

use infl_core::{Bp8, Party, Side, SimTime, SpreadId, spread_px_text};
use rand::RngExt;
use rand_chacha::ChaCha8Rng;

use crate::budget::Budget;
use crate::params::{REQUOTE_TOLERANCE_EIGHTHS, SPREAD_TAKE_S, spread_clip_mm, spread_width_bp};
use crate::{Action, ceil_tick, floor_tick};

/// One listed spread as one dealer sees it. Prices are the best (bid, offer).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpreadSeen {
    pub id: SpreadId,
    /// Pillars of the (short, long) legs.
    pub legs: [usize; 2],
    /// Implied by the outright orders of everyone else.
    pub implied: (Option<Bp8>, Option<Bp8>),
    /// What trading the legs of it would cost: the same without the player's orders, as the
    /// player's own outright quotes are no hedge for a spread done with the player.
    pub hedge: (Option<Bp8>, Option<Bp8>),
    /// On the spread, from everyone else.
    pub best: (Option<Bp8>, Option<Bp8>),
}

/// What a dealer thinks of a spread, bp.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SpreadView {
    /// Whatever it holds.
    pub own_bp: f64,
    /// Middle of its bid and of its offer, skewed by its inventory in the legs.
    pub skewed_bp: [f64; 2],
}

/// When it acts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Requote {
    pub t: SimTime,
    /// Every quote is replaced.
    pub all: bool,
    /// Quotes too far from their target are replaced.
    pub due: bool,
}

/// A dealer's behaviour on the spreads. Its RNG is its own stream, drawn only when it sees a
/// price to take.
#[derive(Clone, Debug)]
pub(crate) struct Spreader {
    by: Party,
    rng: ChaCha8Rng,
    resting: BTreeMap<(SpreadId, Side), (u64, Bp8)>,
    /// The quotes it cut to what is left of its budget: replaced at the next requote.
    shrunk: BTreeSet<(SpreadId, Side)>,
    /// When it takes the rich price it sees, by its own side.
    take_at: BTreeMap<(SpreadId, Side), SimTime>,
}

/// (bid, offer), the side one trades against.
fn against(side: Side, (bid, offer): (Option<Bp8>, Option<Bp8>)) -> Option<Bp8> {
    match side {
        Side::Buy => offer,
        Side::Sell => bid,
    }
}

impl Spreader {
    pub fn new(by: Party, rng: ChaCha8Rng) -> Self {
        Self {
            by,
            rng,
            resting: BTreeMap::new(),
            shrunk: BTreeSet::new(),
            take_at: BTreeMap::new(),
        }
    }

    /// `terms`: its width as a multiple of the usual one, what its size is divided by; none
    /// when it is out of the market.
    pub fn on_step(
        &mut self,
        when: Requote,
        terms: Option<(f64, i64)>,
        lines: &[(SpreadSeen, SpreadView)],
        budget: &Budget,
        out: &mut Vec<Action>,
    ) {
        let Some((width, divisor)) = terms else {
            out.extend(self.resting.values().map(|(order_id, _)| Action::Cancel {
                by: self.by,
                order_id: *order_id,
            }));
            self.take_at.clear();
            return;
        };
        for (seen, view) in lines {
            let clip = budget.clip(spread_clip_mm(seen.id.long().n_years()), divisor);
            self.quote(when, seen, view, width, clip, budget, out);
            for side in [Side::Buy, Side::Sell] {
                self.take(when.t, seen, view, side, clip, out);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn quote(
        &mut self,
        when: Requote,
        seen: &SpreadSeen,
        view: &SpreadView,
        width: f64,
        clip: i64,
        budget: &Budget,
        out: &mut Vec<Action>,
    ) {
        let id = seen.id;
        let half = width * spread_width_bp(id.short().n_years(), id.long().n_years()) / 2.0;
        let mut posts = Vec::new();
        let requotes = when.all || when.due;
        for (side, skewed) in [Side::Buy, Side::Sell].into_iter().zip(view.skewed_bp) {
            // What it would lock or cross by trading the legs the other way round.
            let implied = against(side, seen.implied);
            let px = match side {
                Side::Buy => floor_tick((skewed - half).min(view.own_bp)),
                Side::Sell => ceil_tick((skewed + half).max(view.own_bp)),
            };
            let px = match (side, implied) {
                (Side::Buy, Some(offer)) => px.min(Bp8(offer.0 - 1)),
                (Side::Sell, Some(bid)) => px.max(Bp8(bid.0 + 1)),
                (_, None) => px,
            };
            let cut = requotes && self.shrunk.contains(&(id, side));
            let resting = self.resting.get(&(id, side));
            let size_mm = clip.min(budget.spread_mm(id, side));
            let caught = |cur: Bp8| implied.is_some_and(|i| !side.prefers(cur, i));
            let moves = match resting {
                Some((_, cur)) => {
                    let off = (cur.0 - px.0).abs() >= REQUOTE_TOLERANCE_EIGHTHS;
                    when.all || cut || (when.due && off) || caught(*cur)
                }
                None => requotes,
            };
            if !moves {
                continue;
            }
            if let Some((order_id, _)) = resting {
                out.push(Action::Cancel {
                    by: self.by,
                    order_id: *order_id,
                });
            }
            // Small for want of budget, or trading on entry with a quote of the other side: to
            // be replaced at its next requote.
            let trades = against(side, seen.best).is_some_and(|best| !side.prefers(px, best));
            if size_mm < clip || trades {
                self.shrunk.insert((id, side));
            } else {
                self.shrunk.remove(&(id, side));
            }
            if size_mm > 0 {
                posts.push(Action::PostSpread {
                    by: self.by,
                    spread: id,
                    side,
                    px,
                    size_mm,
                });
            }
        }
        out.extend(posts);
    }

    /// Trades on `side` against a price better than both what hedging in the legs costs and its
    /// own view, some seconds after it first sees one.
    fn take(
        &mut self,
        t: SimTime,
        seen: &SpreadSeen,
        view: &SpreadView,
        side: Side,
        size_mm: i64,
        out: &mut Vec<Action>,
    ) {
        let key = (seen.id, side);
        // Having bought the spread it would sell the legs at the implied bid, and conversely.
        let limit = against(side.opposite(), seen.hedge).map(|cost| match side {
            Side::Buy => Bp8(cost.0 - 1).min(floor_tick(view.own_bp)),
            Side::Sell => Bp8(cost.0 + 1).max(ceil_tick(view.own_bp)),
        });
        let rich = limit.zip(against(side, seen.best));
        let Some((limit, best)) = rich.filter(|(limit, best)| !side.prefers(*limit, *best)) else {
            self.take_at.remove(&key);
            return;
        };
        let rng = &mut self.rng;
        let at = *self
            .take_at
            .entry(key)
            .or_insert_with(|| t.plus(rng.random_range(SPREAD_TAKE_S) * SimTime::SECOND));
        if t < at {
            return;
        }
        self.take_at.remove(&key);
        out.push(Action::Intent {
            agent: self.by,
            archetype: "dealer".into(),
            informed: false,
            text: format!(
                "taking {} at {} bp, better than its legs",
                seen.id,
                spread_px_text(best)
            ),
        });
        out.push(Action::AggressSpread {
            by: self.by,
            spread: seen.id,
            side,
            size_mm,
            limit,
        });
    }

    /// Its quote was accepted.
    pub fn on_ack(&mut self, spread: SpreadId, side: Side, order_id: u64, px: Bp8) {
        self.resting.insert((spread, side), (order_id, px));
    }

    /// Its orders but `filled` show at most what is left of its budget. `filled`, if one of
    /// its spread orders and still resting, is what is left of its clip: like a cut quote, it
    /// is replaced at the next requote.
    pub fn shrink(
        &mut self,
        filled: u64,
        budget: &Budget,
        size_mm: impl Fn(u64) -> i64,
        out: &mut Vec<Action>,
    ) {
        let by = self.by;
        for ((spread, side), (order_id, px)) in &self.resting {
            if *order_id == filled {
                self.shrunk.insert((*spread, *side));
                continue;
            }
            let most = budget.spread_mm(*spread, *side);
            if size_mm(*order_id) <= most {
                continue;
            }
            self.shrunk.insert((*spread, *side));
            out.push(Action::Cancel {
                by,
                order_id: *order_id,
            });
            if most > 0 {
                out.push(Action::PostSpread {
                    by,
                    spread: *spread,
                    side: *side,
                    px: *px,
                    size_mm: most,
                });
            }
        }
    }

    /// Its order left the book.
    pub fn on_closed(&mut self, order_id: u64) {
        self.resting.retain(|_, (id, _)| *id != order_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, Archetype, Client, Dealer, MarketView, Top};
    use infl_core::{Instrument, Party, Side, SimTime, Tenor};
    use rand::SeedableRng;
    use rand_chacha::ChaCha8Rng;

    const YEARS: [u32; 4] = [2, 5, 10, 30];
    /// EUR/bp per mm: 100mm of any tenor skew an outright by 1 bp.
    const PV01: [f64; 4] = [500.0; 4];
    /// 5s10s +10 bp, 10s30s −10 bp.
    const FAIR: [f64; 4] = [195.0, 200.0, 210.0, 200.0];
    const BEST: [(Top, Top); 4] = [(None, None); 4];

    fn id(s: &str) -> SpreadId {
        s.parse().unwrap()
    }

    fn pillars() -> Vec<Tenor> {
        YEARS.iter().map(|y| Tenor::years(*y).unwrap()).collect()
    }

    fn rng(seed: u64) -> ChaCha8Rng {
        ChaCha8Rng::seed_from_u64(seed)
    }

    /// Flat, acting at t ≡ 0 modulo 10 s.
    fn dealer(prints: &[SimTime], seed: u64) -> Dealer {
        let prints: Vec<_> = prints
            .iter()
            .map(|t| (*t, infl_core::Window::FLASH))
            .collect();
        Dealer::new(0, 4, rng(1), rng(2), &prints, &mut rng(3), rng(seed))
    }

    /// Holding `mm` of the tenor of `pillar`.
    fn holding(positions: &[(usize, i64)]) -> Dealer {
        let mut d = dealer(&[], 4);
        for (pillar, mm) in positions {
            let side = if *mm > 0 { Side::Buy } else { Side::Sell };
            d.on_fill(*pillar, side, mm.abs());
        }
        d
    }

    fn seen(spread: &str) -> SpreadSeen {
        let id = id(spread);
        let pillar = |t: Tenor| YEARS.iter().position(|y| *y == t.n_years()).unwrap();
        SpreadSeen {
            id,
            legs: [pillar(id.short()), pillar(id.long())],
            implied: (None, None),
            hedge: (None, None),
            best: (None, None),
        }
    }

    /// What the dealer sends on the spreads at second `t`, after its outright step, with the
    /// quotes it posts acknowledged.
    fn step(d: &mut Dealer, t: i64, seen: &[SpreadSeen]) -> Vec<Action> {
        step_around(d, t, &FAIR, seen)
    }

    fn step_around(d: &mut Dealer, t: i64, fair: &[f64], seen: &[SpreadSeen]) -> Vec<Action> {
        let pillars = pillars();
        let spreads = [id("5s10s"), id("10s30s")];
        let view = MarketView {
            t: SimTime(t * 1000),
            pillars: &pillars,
            fair_bp: fair,
            open_bp: &FAIR,
            best: &BEST,
            pv01: &PV01,
            brent: None,
            auction: None,
            spreads: &spreads,
        };
        d.on_step(&view, 1000, &mut Vec::new());
        let mut out = Vec::new();
        d.on_spreads(&view, seen, &mut out);
        for (k, a) in out.iter().enumerate() {
            match a {
                Action::PostSpread {
                    spread, side, px, ..
                } => d.on_spread_ack(*spread, *side, order(t, k), *px),
                Action::Cancel { order_id, .. } => d.on_order_closed(*order_id),
                _ => {}
            }
        }
        out
    }

    fn order(t: i64, k: usize) -> u64 {
        1_000 + 100 * t as u64 + k as u64
    }

    /// Posted (spread, side, eighths, mm).
    fn posts(out: &[Action]) -> Vec<(String, Side, i64, i64)> {
        out.iter()
            .filter_map(|a| match a {
                Action::PostSpread {
                    by,
                    spread,
                    side,
                    px,
                    size_mm,
                } => {
                    assert_eq!(*by, Party::Dealer(0));
                    Some((spread.to_string(), *side, px.0, *size_mm))
                }
                _ => None,
            })
            .collect()
    }

    fn cancels(out: &[Action]) -> usize {
        out.iter()
            .filter(|a| matches!(a, Action::Cancel { .. }))
            .count()
    }

    /// (bid, offer) posted on one spread.
    fn two_way(d: &mut Dealer, seen: SpreadSeen) -> (i64, i64) {
        let p = posts(&step(d, 0, &[seen]));
        let [(_, Side::Buy, bid, _), (_, Side::Sell, offer, _)] = p[..] else {
            panic!("{p:?}");
        };
        (bid, offer)
    }

    // ---------- quotes ----------

    #[test]
    fn golden_quotes_of_a_flat_dealer() {
        // 5s10s fair 10 bp, width 0.6 × 2 = 1.2: 9.4 / 10.6, out to the eighths 9.375 (75) and
        // 10.625 (85), 20mm. 10s30s −10, width 1.8: −10.9 / −9.1, −11 (−88) and −9 (−72), 10mm.
        // The dealer's bias is the same in every tenor.
        let mut d = dealer(&[], 4);
        assert_eq!(
            posts(&step(&mut d, 0, &[seen("5s10s"), seen("10s30s")])),
            [
                ("5s10s".into(), Side::Buy, 75, 20),
                ("5s10s".into(), Side::Sell, 85, 20),
                ("10s30s".into(), Side::Buy, -88, 10),
                ("10s30s".into(), Side::Sell, -72, 10),
            ]
        );
    }

    #[test]
    fn the_inventory_in_the_legs_shows_through() {
        // Short 20mm of 10y: its 10y mid is 0.2 bp up, so 9.6 / 10.8 (9.5 = 76, 10.875 = 87).
        assert_eq!(two_way(&mut holding(&[(2, -20)]), seen("5s10s")), (76, 87));
        // Short 20mm of 5y: 0.2 bp down, 9.2 / 10.4 (9.125 = 73, 10.5 = 84).
        assert_eq!(two_way(&mut holding(&[(1, -20)]), seen("5s10s")), (73, 84));
        // Long as much of both: no skew in the spread.
        assert_eq!(
            two_way(&mut holding(&[(1, 20), (2, 20)]), seen("5s10s")),
            (75, 85)
        );
    }

    #[test]
    fn a_spread_never_goes_through_the_dealers_own_view() {
        // 300mm short of 10y and long of 5y: each leg's reducing side is at the dealer's own
        // view (+0.5 each), so 10 + 1 − 0.6 = 10.4 without the bound: it bids its view, 10.
        // The adding sides are shaded by 1 bp each: 10 + 2 + 0.6 = 12.6 (101).
        let (bid, offer) = two_way(&mut holding(&[(1, 300), (2, -300)]), seen("5s10s"));
        assert_eq!((bid, offer), (80, 101));
        let (bid, offer) = two_way(&mut holding(&[(1, -300), (2, 300)]), seen("5s10s"));
        assert_eq!((bid, offer), (59, 80));
    }

    #[test]
    fn a_quote_never_locks_or_crosses_the_implied_price() {
        let at = |bid: i64, offer: i64| SpreadSeen {
            implied: (Some(Bp8(bid)), Some(Bp8(offer))),
            ..seen("5s10s")
        };
        let quote = |s| two_way(&mut dealer(&[], 4), s);
        assert_eq!(quote(at(70, 90)), (75, 85), "wide of it");
        assert_eq!(quote(at(74, 76)), (75, 85));
        assert_eq!(
            quote(at(70, 75)),
            (74, 85),
            "one eighth inside the implied offer"
        );
        assert_eq!(quote(at(60, 65)), (64, 85));
        assert_eq!(quote(at(85, 100)), (75, 86));
        // One-sided legs imply nothing.
        let half = SpreadSeen {
            implied: (None, Some(Bp8(70))),
            ..seen("5s10s")
        };
        assert_eq!(quote(half), (69, 85));
    }

    #[test]
    fn a_resting_quote_that_the_outrights_caught_up_with_moves_at_once() {
        let mut d = dealer(&[], 4);
        assert_eq!(two_way(&mut d, seen("5s10s")), (75, 85));
        let at = |bid: i64, offer: i64| SpreadSeen {
            implied: (Some(Bp8(bid)), Some(Bp8(offer))),
            ..seen("5s10s")
        };
        // Between two requotes, nothing to do.
        assert!(step(&mut d, 3, &[at(60, 76)]).is_empty());
        // The implied offer is at its bid.
        let out = step(&mut d, 4, &[at(60, 75)]);
        assert_eq!(cancels(&out), 1);
        assert_eq!(posts(&out), [("5s10s".into(), Side::Buy, 74, 20)]);
        let out = step(&mut d, 5, &[at(86, 120)]);
        assert_eq!(cancels(&out), 1);
        assert_eq!(posts(&out), [("5s10s".into(), Side::Sell, 87, 20)]);
    }

    #[test]
    fn quotes_move_when_their_target_is_two_eighths_away() {
        let mut d = dealer(&[], 4);
        step(&mut d, 0, &[seen("5s10s")]);
        let fair = |bp: f64| [195.0, 200.0, bp, 200.0];
        // One eighth: they stay. A bp: both are replaced.
        assert!(step_around(&mut d, 10, &fair(210.1), &[seen("5s10s")]).is_empty());
        assert!(step_around(&mut d, 15, &fair(211.0), &[seen("5s10s")]).is_empty());
        let out = step_around(&mut d, 20, &fair(211.0), &[seen("5s10s")]);
        assert_eq!(
            (cancels(&out), posts(&out)),
            (
                2,
                vec![
                    ("5s10s".into(), Side::Buy, 83, 20),
                    ("5s10s".into(), Side::Sell, 93, 20)
                ]
            )
        );
        // A filled one comes back at the next requote.
        let bid = order(20, 2);
        d.on_order_closed(bid);
        assert!(step_around(&mut d, 25, &fair(211.0), &[seen("5s10s")]).is_empty());
        let out = step_around(&mut d, 30, &fair(211.0), &[seen("5s10s")]);
        assert_eq!(posts(&out).len(), 1);
    }

    #[test]
    fn around_a_print_spreads_are_pulled_then_wider_and_smaller() {
        let print = 1_000;
        let mut d = dealer(&[SimTime(print * 1000)], 4);
        let s = [seen("5s10s"), seen("10s30s")];
        assert_eq!(posts(&step(&mut d, print - 70, &s)).len(), 4);
        // A minute before, at once.
        assert!(step(&mut d, print - 61, &s).is_empty());
        let out = step(&mut d, print - 60, &s);
        assert_eq!((cancels(&out), posts(&out).len()), (4, 0));
        // Back 5 to 60 s after.
        let mut back = None;
        for t in print - 59..print + 62 {
            let p = posts(&step(&mut d, t, &s));
            if !p.is_empty() {
                back = Some((t, p));
                break;
            }
        }
        let (t, p) = back.unwrap();
        assert!((print + 5..=print + 60).contains(&t), "{t}");
        // Twice the width: 8.8 / 11.2 (8.75 = 70, 11.25 = 90), half of 20mm; 10s30s −11.8 /
        // −8.2 (−11.875 = −95, −8.125 = −65), half of 10mm.
        assert_eq!(
            p,
            [
                ("5s10s".into(), Side::Buy, 70, 10),
                ("5s10s".into(), Side::Sell, 90, 10),
                ("10s30s".into(), Side::Buy, -95, 5),
                ("10s30s".into(), Side::Sell, -65, 5),
            ]
        );
        let mut normal = None;
        for t in t + 1..print + 310 {
            let out = step(&mut d, t, &s);
            if !posts(&out).is_empty() {
                assert_eq!((cancels(&out), posts(&out).len()), (4, 4));
                assert_eq!(posts(&out)[0], ("5s10s".into(), Side::Buy, 75, 20));
                normal = Some(t);
                break;
            }
        }
        assert_eq!(normal, Some(print + 300));
    }

    // ---------- linked orders ----------

    /// An order of a dealer: an outright (`10y`) or a spread, and its side.
    type Key = (&'static str, Side);

    /// A dealer at its requote with an order on everything, and their ids.
    fn quoting() -> (Dealer, BTreeMap<Key, u64>) {
        let mut d = dealer(&[], 4);
        step(&mut d, 0, &[]);
        let mut ids = BTreeMap::new();
        for what in ["2y", "5y", "10y", "30y", "2s5s", "2s10s", "5s10s", "10s30s"] {
            for side in [Side::Buy, Side::Sell] {
                let order_id = 1 + ids.len() as u64;
                ids.insert((what, side), order_id);
                match what.parse().map(Instrument::HicpZc) {
                    Ok(instr) => d.on_order_ack(instr, side, order_id, Bp8(7)),
                    Err(_) => d.on_spread_ack(id(what), side, order_id, Bp8(7)),
                }
            }
        }
        (d, ids)
    }

    /// What its other orders show after `mm` of its order `key` trade: those that changed.
    fn left_by(key: Key, mm: i64) -> BTreeMap<Key, i64> {
        let (mut d, ids) = quoting();
        let of = |order_id| *ids.iter().find(|(_, v)| **v == order_id).unwrap().0;
        let legs: Vec<(Instrument, Side, i64)> = match key.0.parse().map(Instrument::HicpZc) {
            Ok(instr) => vec![(instr, key.1, mm)],
            // One PV01 for every tenor here, so as much of both legs.
            Err(_) => id(key.0).legs(key.1).map(|(i, s)| (i, s, mm)).to_vec(),
        };
        let size = |order_id| match of(order_id).0 {
            "30y" | "10s30s" => 10,
            outright if outright.ends_with('y') => 25,
            _ => 20,
        };
        let mut out = Vec::new();
        d.on_passive_fill(ids[&key], &legs, size, &mut out);
        let mut left = BTreeMap::new();
        for a in &out {
            let (key, mm) = match a {
                Action::Cancel { order_id, .. } => (of(*order_id), 0),
                // At the price it had.
                Action::Post {
                    instr,
                    side,
                    px: Bp8(7),
                    size_mm,
                    ..
                } => {
                    let years = instr.tenor().n_years();
                    let what = ids.keys().find(|k| k.0 == format!("{years}y")).unwrap().0;
                    ((what, *side), *size_mm)
                }
                Action::PostSpread {
                    spread,
                    side,
                    px: Bp8(7),
                    size_mm,
                    ..
                } => {
                    let what = ids.keys().find(|k| k.0 == spread.to_string()).unwrap().0;
                    ((what, *side), *size_mm)
                }
                other => panic!("{other:?}"),
            };
            left.insert(key, mm);
        }
        left
    }

    #[test]
    fn orders_that_would_add_to_the_risk_just_taken_show_what_is_left_of_the_budget() {
        use Side::{Buy, Sell};
        let check = |key: Key, mm: i64, want: &[(&'static str, Side, i64)]| {
            let want: BTreeMap<Key, i64> = want.iter().map(|w| ((w.0, w.1), w.2)).collect();
            assert_eq!(left_by(key, mm), want, "{key:?} {mm}mm");
        };
        // Its 10y offer is lifted: the spreads that sell 10y too are its offers of 5s10s and
        // 2s10s and its bid of 10s30s. A clip is 25mm of 10y: nothing is left.
        check(
            ("10y", Sell),
            25,
            &[("5s10s", Sell, 0), ("2s10s", Sell, 0), ("10s30s", Buy, 0)],
        );
        check(
            ("10y", Buy),
            25,
            &[("5s10s", Buy, 0), ("2s10s", Buy, 0), ("10s30s", Sell, 0)],
        );
        // 1mm: 24mm are left, so all of them stay. 10mm: 15. 18mm: 7.
        check(("10y", Sell), 1, &[]);
        check(
            ("10y", Sell),
            10,
            &[("5s10s", Sell, 15), ("2s10s", Sell, 15)],
        );
        check(
            ("10y", Sell),
            18,
            &[("5s10s", Sell, 7), ("2s10s", Sell, 7), ("10s30s", Buy, 7)],
        );
        // Its 5s10s offer: long 5y and short 10y, 5 of 25mm left of each.
        check(
            ("5s10s", Sell),
            20,
            &[
                ("5y", Buy, 5),
                ("10y", Sell, 5),
                ("2s5s", Buy, 5),
                ("2s10s", Sell, 5),
                ("10s30s", Buy, 5),
            ],
        );
        // Its 10s30s bid: short 10y (15 of 25mm left), long 30y (none of 10mm).
        check(
            ("10s30s", Buy),
            10,
            &[
                ("10y", Sell, 15),
                ("30y", Buy, 0),
                ("2s10s", Sell, 15),
                ("5s10s", Sell, 15),
            ],
        );
        // Its 2s5s bid: short 2y, long 5y.
        check(
            ("2s5s", Buy),
            20,
            &[
                ("2y", Sell, 5),
                ("5y", Buy, 5),
                ("5s10s", Sell, 5),
                ("2s10s", Buy, 5),
            ],
        );
    }

    #[test]
    fn a_cut_quote_comes_back_at_the_next_requote_from_the_new_inventory() {
        let mut d = dealer(&[], 4);
        let s = [seen("5s10s"), seen("10s30s")];
        let first = step(&mut d, 0, &s);
        assert_eq!(posts(&first).len(), 4);
        // 17mm of its 5s10s offer (the second post) are lifted and it lets the rest go: 8mm of
        // 10y are left to sell, so of its 10s30s bid (the third). 12mm of each leg come back
        // from clients: it is short 5mm of 10y and long 5mm of 5y.
        d.on_order_closed(order(0, 1));
        d.on_fill(1, Side::Buy, 5);
        d.on_fill(2, Side::Sell, 5);
        let mut out = Vec::new();
        let legs = id("5s10s").legs(Side::Sell).map(|(i, side)| (i, side, 17));
        let size = |order_id| if order_id < order(0, 2) { 20 } else { 10 };
        d.on_passive_fill(order(0, 1), &legs, size, &mut out);
        let by = Party::Dealer(0);
        let cut = Action::PostSpread {
            by,
            spread: id("10s30s"),
            side: Side::Buy,
            px: Bp8(-88),
            size_mm: 8,
        };
        let cancel = Action::Cancel {
            by,
            order_id: order(0, 2),
        };
        assert_eq!(out, [cancel, cut]);
        d.on_order_closed(order(0, 2));
        d.on_spread_ack(id("10s30s"), Side::Buy, 77, Bp8(-88));
        for t in 1..10 {
            assert!(step(&mut d, t, &s).is_empty(), "{t}");
        }
        // 0.05 bp a leg: the 5s10s offer is 10 + 0.1 + 0.6
        // (10.75 = 86), the 10s30s bid −10 − 0.05 − 0.9 (−11 = −88). The others are within a
        // tick: they stay.
        let out = step(&mut d, 10, &s);
        assert_eq!(cancels(&out), 1);
        assert_eq!(
            posts(&out),
            [
                ("5s10s".into(), Side::Sell, 86, 20),
                ("10s30s".into(), Side::Buy, -88, 10),
            ]
        );
    }

    #[test]
    fn a_quote_that_moves_between_two_requotes_shows_what_is_left() {
        let mut d = dealer(&[], 4);
        assert_eq!(two_way(&mut d, seen("5s10s")), (75, 85));
        // 20mm of its 10y offer are lifted: 5mm are left to sell.
        let ten = Instrument::HicpZc(Tenor::years(10).unwrap());
        d.on_passive_fill(9, &[(ten, Side::Sell, 20)], |_| 5, &mut Vec::new());
        let at = |bid: i64, offer: i64| SpreadSeen {
            implied: (Some(Bp8(bid)), Some(Bp8(offer))),
            ..seen("5s10s")
        };
        let out = step(&mut d, 5, &[at(86, 120)]);
        assert_eq!(posts(&out), [("5s10s".into(), Side::Sell, 87, 5)]);
    }

    #[test]
    fn a_quote_posted_small_is_whole_again_at_the_next_requote() {
        let ten = Instrument::HicpZc(Tenor::years(10).unwrap());
        let s = [seen("5s10s")];
        // Moved between two requotes with 5mm left, as above.
        let mut d = dealer(&[], 4);
        two_way(&mut d, s[0]);
        d.on_passive_fill(9, &[(ten, Side::Sell, 20)], |_| 5, &mut Vec::new());
        let caught = SpreadSeen {
            implied: (Some(Bp8(84)), Some(Bp8(120))),
            ..s[0]
        };
        // 85 is still above the implied bid: nothing. At 85 it is caught, and posts 5mm at 86.
        assert!(step(&mut d, 4, &[caught]).is_empty());
        let caught = SpreadSeen {
            implied: (Some(Bp8(85)), Some(Bp8(120))),
            ..s[0]
        };
        let small = posts(&step(&mut d, 5, &[caught]));
        assert_eq!(small, [("5s10s".into(), Side::Sell, 86, 5)]);
        // One eighth from its target: near, but small.
        let whole = posts(&step(&mut d, 10, &s));
        assert_eq!(whole, [("5s10s".into(), Side::Sell, 85, 20)]);
        assert!(step(&mut d, 20, &s).is_empty());

        // Its 10y trades in the second of its requote, once the budget is renewed: what it
        // posts in that second is small, and whole ten seconds later.
        let mut d = dealer(&[], 4);
        two_way(&mut d, s[0]);
        let (pillars, spreads) = (pillars(), [id("5s10s"), id("10s30s")]);
        let view = MarketView {
            t: SimTime(10_000),
            pillars: &pillars,
            fair_bp: &FAIR,
            open_bp: &FAIR,
            best: &BEST,
            pv01: &PV01,
            brent: None,
            auction: None,
            spreads: &spreads,
        };
        d.on_step(&view, 1000, &mut Vec::new());
        let mut out = Vec::new();
        d.on_passive_fill(9, &[(ten, Side::Sell, 20)], |_| 20, &mut out);
        d.on_order_closed(order(0, 1));
        d.on_spread_ack(id("5s10s"), Side::Sell, 77, Bp8(85));
        assert_eq!(posts(&out), [("5s10s".into(), Side::Sell, 85, 5)]);
        d.on_spreads(&view, &s, &mut Vec::new());
        assert_eq!(
            posts(&step(&mut d, 20, &s)),
            [("5s10s".into(), Side::Sell, 85, 20)]
        );
        assert!(step(&mut d, 30, &s).is_empty());
    }

    #[test]
    fn a_partly_filled_quote_is_whole_again_at_the_next_requote() {
        let mut d = dealer(&[], 4);
        let s = [seen("5s10s")];
        assert_eq!(two_way(&mut d, s[0]), (75, 85));
        // 5mm of its 5s10s offer (the second post) are lifted: 15mm rest. 20 of 25mm of each
        // leg are left, a whole clip of the spread, so its bid stays as it is.
        let legs = id("5s10s").legs(Side::Sell).map(|(i, side)| (i, side, 5));
        let size = |order_id| if order_id == order(0, 1) { 15 } else { 20 };
        let mut out = Vec::new();
        d.on_passive_fill(order(0, 1), &legs, size, &mut out);
        assert!(out.is_empty(), "{out:?}");
        for t in 1..10 {
            assert!(step(&mut d, t, &s).is_empty(), "{t}");
        }
        // At its target, but 15 of 20mm: replaced at the requote, from the new budget.
        let out = step(&mut d, 10, &s);
        assert_eq!(cancels(&out), 1);
        assert_eq!(posts(&out), [("5s10s".into(), Side::Sell, 85, 20)]);
        assert!(step(&mut d, 20, &s).is_empty());
    }

    #[test]
    fn a_quote_that_trades_on_entry_is_replaced_at_the_next_requote() {
        // Another dealer offers 5s10s at 75, its own bid: posted there, it trades on entry and
        // what is left rests (rev-f, seed 52003: 19 of 20mm for 899 s).
        let mut d = dealer(&[], 4);
        let s = [SpreadSeen {
            best: (None, Some(Bp8(75))),
            ..seen("5s10s")
        }];
        assert_eq!(posts(&step(&mut d, 0, &s)).len(), 2);
        for t in 1..10 {
            assert!(step(&mut d, t, &s).is_empty(), "{t}");
        }
        let out = step(&mut d, 10, &s);
        assert_eq!(cancels(&out), 1);
        assert_eq!(posts(&out), [("5s10s".into(), Side::Buy, 75, 20)]);
        // Once the offer is gone, it stays.
        let s = [seen("5s10s")];
        step(&mut d, 20, &s);
        assert!(step(&mut d, 30, &s).is_empty());
    }

    // ---------- taking ----------

    /// Second (of 30) at which a dealer takes the resting price of another, if it does:
    /// (second, its side, mm, limit).
    fn takes(d: &mut Dealer, s: SpreadSeen) -> Option<(i64, Side, i64, Bp8)> {
        (1..30).find_map(|t| {
            let out = step(d, t, &[s]);
            let k = out
                .iter()
                .position(|a| matches!(a, Action::AggressSpread { .. }))?;
            assert!(matches!(out[k - 1], Action::Intent { .. }), "{out:?}");
            match &out[k] {
                Action::AggressSpread {
                    by,
                    side,
                    size_mm,
                    limit,
                    ..
                } => {
                    assert_eq!(*by, Party::Dealer(0));
                    Some((t, *side, *size_mm, *limit))
                }
                _ => None,
            }
        })
    }

    /// 5s10s fair 80 eighths, hedged at 72 / 88.
    fn rests(bid: Option<i64>, offer: Option<i64>) -> SpreadSeen {
        SpreadSeen {
            implied: (Some(Bp8(72)), Some(Bp8(88))),
            hedge: (Some(Bp8(72)), Some(Bp8(88))),
            best: (bid.map(Bp8), offer.map(Bp8)),
            ..seen("5s10s")
        }
    }

    #[test]
    fn a_price_richer_than_its_legs_is_taken_within_two_to_ten_seconds() {
        let mut after = std::collections::BTreeSet::new();
        for seed in 0..60 {
            for (s, side, limit) in [
                (rests(Some(89), None), Side::Sell, 89),
                (rests(None, Some(71)), Side::Buy, 71),
            ] {
                let mut d = dealer(&[], seed);
                let (t, got, mm, px) = takes(&mut d, s).unwrap();
                assert_eq!((got, mm, px), (side, 20, Bp8(limit)));
                after.insert(t - 1);
            }
        }
        assert_eq!(after, (2..=10).collect());
    }

    #[test]
    fn a_price_at_its_hedge_cost_or_through_its_own_view_is_not_taken() {
        let not = |s| assert_eq!(takes(&mut dealer(&[], 4), s), None, "{s:?}");
        not(rests(Some(88), None));
        not(rests(None, Some(72)));
        // Nothing to hedge with.
        for bid in [100, 400] {
            not(SpreadSeen {
                hedge: (None, None),
                ..rests(Some(bid), None)
            });
        }
        // The legs look cheap (70) but its own view is 80: 79 is not rich, 80 is.
        let cheap = |bid| SpreadSeen {
            implied: (Some(Bp8(60)), Some(Bp8(70))),
            hedge: (Some(Bp8(60)), Some(Bp8(70))),
            ..rests(Some(bid), None)
        };
        not(cheap(79));
        let (_, side, _, limit) = takes(&mut dealer(&[], 4), cheap(80)).unwrap();
        assert_eq!((side, limit), (Side::Sell, Bp8(80)));
        // Away around a print, it takes nothing.
        let mut d = dealer(&[SimTime(15_000)], 4);
        assert_eq!(takes(&mut d, rests(Some(89), None)), None);
    }

    #[test]
    fn its_own_view_bounds_what_it_takes_on_both_sides() {
        // Its view is 80. The legs look 10 cheaper, then 10 dearer, than that: what beats them
        // by an eighth is not rich, down to the eighth through its view.
        let legs = |bid, offer| SpreadSeen {
            implied: (Some(Bp8(bid)), Some(Bp8(offer))),
            hedge: (Some(Bp8(bid)), Some(Bp8(offer))),
            ..seen("5s10s")
        };
        let take = |best: (Option<i64>, Option<i64>), l: SpreadSeen| {
            let best = (best.0.map(Bp8), best.1.map(Bp8));
            let taken = takes(&mut dealer(&[], 4), SpreadSeen { best, ..l });
            taken.map(|(_, side, _, limit)| (side, limit.0))
        };
        // It would sell at 71 (hedge offer 70) if it did not think it worth 80.
        for bid in [71, 75, 79] {
            assert_eq!(take((Some(bid), None), legs(60, 70)), None, "{bid}");
        }
        assert_eq!(take((Some(80), None), legs(60, 70)), Some((Side::Sell, 80)));
        // It would buy at 89 (hedge bid 90).
        for offer in [89, 85, 81] {
            assert_eq!(take((None, Some(offer)), legs(90, 100)), None, "{offer}");
        }
        assert_eq!(take((None, Some(80)), legs(90, 100)), Some((Side::Buy, 80)));
    }

    #[test]
    fn a_rich_price_seen_before_a_print_is_seen_afresh_after_it() {
        let print = 1_000;
        for seed in 0..20 {
            let mut d = dealer(&[SimTime(print * 1000)], seed);
            // Seen a second before it leaves, too late to be taken.
            let out = step(&mut d, print - 61, &[rests(Some(92), None)]);
            assert!(!out.iter().any(is_take));
            let mut back = None;
            for t in print - 60..print + 80 {
                let out = step(&mut d, t, &[rests(Some(92), None)]);
                if back.is_none() && !posts(&out).is_empty() {
                    back = Some(t);
                }
                if out.iter().any(is_take) {
                    let after = t - back.unwrap();
                    assert!((2..=10).contains(&after), "seed {seed}: {after} s");
                    break;
                }
                assert!(t < print + 75, "seed {seed}: never taken");
            }
        }
    }

    fn is_take(a: &Action) -> bool {
        matches!(a, Action::AggressSpread { .. })
    }

    #[test]
    fn a_rich_price_that_leaves_in_time_is_not_taken_and_the_next_one_starts_afresh() {
        let mut d = dealer(&[], 4);
        for t in 1..200 {
            // Rich for two seconds out of three.
            let s = rests((t % 3 != 0).then_some(89), None);
            let out = step(&mut d, t, &[s]);
            assert!(
                !out.iter()
                    .any(|a| matches!(a, Action::AggressSpread { .. })),
                "{t}"
            );
        }
    }

    // ---------- the RV fund ----------

    /// What the RV fund sends with this much move of the 2y since the open.
    fn rv(move_2y: f64, spreads: &[SpreadId]) -> Vec<Action> {
        rv_with(&PV01, move_2y, spreads)
    }

    fn rv_with(pv01: &[f64], move_2y: f64, spreads: &[SpreadId]) -> Vec<Action> {
        let pillars = pillars();
        let fair = [FAIR[0] + move_2y, FAIR[1], FAIR[2], FAIR[3]];
        let view = MarketView {
            t: SimTime::from_hms(12, 0, 0),
            pillars: &pillars,
            fair_bp: &fair,
            open_bp: &FAIR,
            best: &BEST,
            pv01,
            brent: None,
            auction: None,
            spreads,
        };
        let mut out = Vec::new();
        let mut c = Client::new(7, Archetype::RvHf, false, Vec::new(), rng(5));
        c.on_step(&view, 8 * 3_600_000, &mut out);
        out
    }

    #[test]
    fn golden_size_of_the_rv_fund() {
        // The risk of the 25mm of 2y it trades by RFQ: 25 × 196 = 4,900 EUR/bp, 5.3mm of 10y at
        // 920. At least 1mm.
        for (pv01, mm) in [
            ([196.0, 480.0, 920.0, 2_434.0], 5),
            ([196.0, 480.0, 9_200.0, 2_434.0], 1),
            (PV01, 25),
        ] {
            let out = rv_with(&pv01, 6.0, &[id("2s10s")]);
            let [
                Action::Intent { text, .. },
                Action::AggressSpread { size_mm, .. },
            ] = &out[..]
            else {
                panic!("{out:?}");
            };
            assert_eq!(*size_mm, mm);
            assert!(text.contains(&format!(" {mm}mm ")), "{text}");
        }
    }

    #[test]
    fn the_rv_fund_fades_2s10s_on_the_spread_screen() {
        // The 2y is up 6 bp: 2s10s, 15 bp at the open, is 9 bp. It buys up to fair + half the
        // width (0.75) + its tolerance (0.5) = 10.25 bp (82); down, it sells at 21 − 1.25.
        for (moved, side, limit) in [(6.0, Side::Buy, 82), (-6.0, Side::Sell, 158)] {
            let out = rv(moved, &[id("2s5s"), id("2s10s")]);
            let [Action::Intent { text, .. }, order] = &out[..] else {
                panic!("{out:?}");
            };
            assert!(
                text.contains("2s10s") && text.contains(&side.to_string()),
                "{text}"
            );
            assert_eq!(
                *order,
                Action::AggressSpread {
                    by: Party::Client(7),
                    spread: id("2s10s"),
                    side,
                    size_mm: 25,
                    limit: Bp8(limit),
                }
            );
        }
        assert!(rv(4.0, &[id("2s10s")]).is_empty());
        // Without the spread, the 2y outright as before.
        for spreads in [vec![], vec![id("5s10s")]] {
            let out = rv(6.0, &spreads);
            assert!(
                matches!(
                    &out[1],
                    Action::OpenRfq { side: Side::Sell, size_mm: 25, instr, .. }
                        if instr.tenor().n_years() == 2
                ),
                "{out:?}"
            );
        }
    }
}
