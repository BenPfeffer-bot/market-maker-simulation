//! A dealer on the broker's flies: quotes them two-way from its own view of the three legs, and
//! takes a resting price that is richer than trading the legs.
//!
//! As on the spreads (`crate::spread`), it never quotes through its own view, nor at a price
//! someone could lock in against the outright and spread screens of the others. It uses the same
//! requote tolerance, pulls its quotes around a print and comes back wider and smaller, and links
//! its orders with its other ones through one budget per tenor and direction.

use std::collections::{BTreeMap, BTreeSet};

use infl_core::{Bp8, FlyId, Party, Side, SimTime, fly_lots, spread_px_text};
use rand::RngExt;
use rand_chacha::ChaCha8Rng;

use crate::budget::Budget;
use crate::params::{REQUOTE_TOLERANCE_EIGHTHS, SPREAD_TAKE_S, fly_clip_mm, fly_width_bp};
use crate::spread::{Requote, SpreadView};
use crate::{Action, ceil_tick, floor_tick};

/// One listed fly as one dealer sees it. Prices are the best (bid, offer).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlySeen {
    pub id: FlyId,
    /// Pillars of the (short, belly, long) legs.
    pub legs: [usize; 3],
    /// Implied by the outright and spread orders of everyone else.
    pub implied: (Option<Bp8>, Option<Bp8>),
    /// What trading the legs of it would cost: the same without the player's orders.
    pub hedge: (Option<Bp8>, Option<Bp8>),
    /// On the fly, from everyone else.
    pub best: (Option<Bp8>, Option<Bp8>),
}

/// (bid, offer), the side one trades against.
fn against(side: Side, (bid, offer): (Option<Bp8>, Option<Bp8>)) -> Option<Bp8> {
    match side {
        Side::Buy => offer,
        Side::Sell => bid,
    }
}

/// A dealer's behaviour on the flies. Its RNG is its own stream, drawn only when it sees a price
/// to take.
#[derive(Clone, Debug)]
pub(crate) struct Flier {
    by: Party,
    rng: ChaCha8Rng,
    resting: BTreeMap<(FlyId, Side), (u64, Bp8)>,
    /// The quotes it cut to what is left of its budget: replaced at the next requote.
    shrunk: BTreeSet<(FlyId, Side)>,
    /// When it takes the rich price it sees, by its own side.
    take_at: BTreeMap<(FlyId, Side), SimTime>,
}

impl Flier {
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
        lines: &[(FlySeen, SpreadView)],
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
            let clip = fly_lots(budget.clip(fly_clip_mm(seen.id.belly().n_years()), divisor));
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
        seen: &FlySeen,
        view: &SpreadView,
        width: f64,
        clip: i64,
        budget: &Budget,
        out: &mut Vec<Action>,
    ) {
        let id = seen.id;
        let [a, b, c] = [id.short(), id.belly(), id.long()].map(|t| t.n_years());
        let half = width * fly_width_bp(a, b, c) / 2.0;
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
            let size_mm = clip.min(budget.fly_mm(id, side));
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
            let trades = against(side, seen.best).is_some_and(|best| !side.prefers(px, best));
            if size_mm < clip || trades {
                self.shrunk.insert((id, side));
            } else {
                self.shrunk.remove(&(id, side));
            }
            if size_mm > 0 {
                posts.push(Action::PostFly {
                    by: self.by,
                    fly: id,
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
        seen: &FlySeen,
        view: &SpreadView,
        side: Side,
        size_mm: i64,
        out: &mut Vec<Action>,
    ) {
        let key = (seen.id, side);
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
        out.push(Action::AggressFly {
            by: self.by,
            fly: seen.id,
            side,
            size_mm,
            limit,
        });
    }

    /// Its quote was accepted.
    pub fn on_ack(&mut self, fly: FlyId, side: Side, order_id: u64, px: Bp8) {
        self.resting.insert((fly, side), (order_id, px));
    }

    /// Its orders but `filled` show at most what is left of its budget; `filled`, if one of its
    /// fly orders and still resting, is replaced at the next requote.
    pub fn shrink(
        &mut self,
        filled: u64,
        budget: &Budget,
        size_mm: impl Fn(u64) -> i64,
        out: &mut Vec<Action>,
    ) {
        let by = self.by;
        for ((fly, side), (order_id, px)) in &self.resting {
            if *order_id == filled {
                self.shrunk.insert((*fly, *side));
                continue;
            }
            let most = budget.fly_mm(*fly, *side);
            if size_mm(*order_id) <= most {
                continue;
            }
            self.shrunk.insert((*fly, *side));
            out.push(Action::Cancel {
                by,
                order_id: *order_id,
            });
            if most > 0 {
                out.push(Action::PostFly {
                    by,
                    fly: *fly,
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
    use crate::{Action, Dealer, MarketView, Top};
    use infl_core::{Party, Side, SimTime, Tenor};
    use rand::SeedableRng;
    use rand_chacha::ChaCha8Rng;

    const YEARS: [u32; 4] = [2, 5, 10, 30];
    /// EUR/bp per mm: 100mm of any tenor skew an outright by 1 bp.
    const PV01: [f64; 4] = [500.0; 4];
    /// 2s5s10s = 2 × 200 − 195 − 210 = −5 bp; 5s10s30s = 2 × 210 − 200 − 200 = +20 bp.
    const FAIR: [f64; 4] = [195.0, 200.0, 210.0, 200.0];
    const BEST: [(Top, Top); 4] = [(None, None); 4];

    fn id(s: &str) -> FlyId {
        s.parse().unwrap()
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
        Dealer::new(0, 4, rng(1), rng(2), &prints, &mut rng(3), rng(4)).with_flies(rng(seed))
    }

    fn holding(positions: &[(usize, i64)]) -> Dealer {
        let mut d = dealer(&[], 5);
        for (pillar, mm) in positions {
            let side = if *mm > 0 { Side::Buy } else { Side::Sell };
            d.on_fill(*pillar, side, mm.abs());
        }
        d
    }

    fn seen(fly: &str) -> FlySeen {
        let id = id(fly);
        let pillar = |t: Tenor| YEARS.iter().position(|y| *y == t.n_years()).unwrap();
        FlySeen {
            id,
            legs: [id.short(), id.belly(), id.long()].map(pillar),
            implied: (None, None),
            hedge: (None, None),
            best: (None, None),
        }
    }

    /// What the dealer sends on the flies at second `t`, after its outright step, with the quotes
    /// it posts acknowledged.
    fn step(d: &mut Dealer, t: i64, seen: &[FlySeen]) -> Vec<Action> {
        let pillars: Vec<Tenor> = YEARS.iter().map(|y| Tenor::years(*y).unwrap()).collect();
        let view = MarketView {
            t: SimTime(t * 1000),
            pillars: &pillars,
            fair_bp: &FAIR,
            open_bp: &FAIR,
            best: &BEST,
            pv01: &PV01,
            brent: None,
            auction: None,
            spreads: &[],
        };
        d.on_step(&view, 1000, &mut Vec::new());
        let mut out = Vec::new();
        d.on_flies(&view, seen, &mut out);
        for (k, a) in out.iter().enumerate() {
            match a {
                Action::PostFly { fly, side, px, .. } => {
                    d.on_fly_ack(*fly, *side, 1_000 + 100 * t as u64 + k as u64, *px)
                }
                Action::Cancel { order_id, .. } => d.on_order_closed(*order_id),
                _ => {}
            }
        }
        out
    }

    /// Posted (fly, side, eighths, mm).
    fn posts(out: &[Action]) -> Vec<(String, Side, i64, i64)> {
        out.iter()
            .filter_map(|a| match a {
                Action::PostFly {
                    by,
                    fly,
                    side,
                    px,
                    size_mm,
                } => {
                    assert_eq!(*by, Party::Dealer(0));
                    Some((fly.to_string(), *side, px.0, *size_mm))
                }
                _ => None,
            })
            .collect()
    }

    fn two_way(d: &mut Dealer, seen: FlySeen) -> (i64, i64) {
        let p = posts(&step(d, 0, &[seen]));
        let [(_, Side::Buy, bid, _), (_, Side::Sell, offer, _)] = p[..] else {
            panic!("{p:?}");
        };
        (bid, offer)
    }

    #[test]
    fn golden_quotes_of_a_flat_dealer() {
        // 2s5s10s fair −5 bp, width 0.3 × (1.5 + 2 × 1 + 1) = 1.35: −5.675 / −4.325, out to the
        // eighths −5.75 (−46) and −4.25 (−34), 20mm of 5y. 5s10s30s fair +20, width
        // 0.3 × (1 + 2 × 1 + 2) = 1.5: 19.25 (154) / 20.75 (166), 20mm of 10y.
        let mut d = dealer(&[], 5);
        assert_eq!(
            posts(&step(&mut d, 0, &[seen("2s5s10s"), seen("5s10s30s")])),
            [
                ("2s5s10s".into(), Side::Buy, -46, 20),
                ("2s5s10s".into(), Side::Sell, -34, 20),
                ("5s10s30s".into(), Side::Buy, 154, 20),
                ("5s10s30s".into(), Side::Sell, 166, 20),
            ]
        );
    }

    #[test]
    fn the_inventory_in_the_legs_shows_through_twice_in_the_belly() {
        // Short 20mm of 5y: its 5y mid is 0.2 bp up, twice that in the fly: −4.6 ± 0.675 =
        // −5.275 (−43) / −3.925 (−31).
        assert_eq!(
            two_way(&mut holding(&[(1, -20)]), seen("2s5s10s")),
            (-43, -31)
        );
        // Short 20mm of 2y, a wing: 0.2 bp off the fly: −5.875 (−47) / −4.525 (−36).
        assert_eq!(
            two_way(&mut holding(&[(0, -20)]), seen("2s5s10s")),
            (-47, -36)
        );
        // Long as much of all three: no skew in the fly.
        let mut parallel = holding(&[(0, 20), (1, 20), (2, 20)]);
        assert_eq!(two_way(&mut parallel, seen("2s5s10s")), (-46, -34));
    }

    #[test]
    fn a_fly_never_goes_through_the_dealers_own_view() {
        // Its own view of 2s5s10s is −5 bp = −40 eighths, whatever it holds.
        for held in [
            [(1, 300), (0, -300), (2, -300)],
            [(1, -300), (0, 300), (2, 300)],
            [(1, 500), (0, 0), (2, 0)],
            [(1, -500), (0, 0), (2, 0)],
        ] {
            let (bid, offer) = two_way(&mut holding(&held), seen("2s5s10s"));
            assert!(bid <= -40 && -40 <= offer, "{held:?}: {bid} / {offer}");
        }
    }

    #[test]
    fn a_quote_never_locks_or_crosses_the_implied_price() {
        let at = |bid: i64, offer: i64| FlySeen {
            implied: (Some(Bp8(bid)), Some(Bp8(offer))),
            ..seen("2s5s10s")
        };
        let quote = |s| two_way(&mut dealer(&[], 5), s);
        assert_eq!(quote(at(-60, -20)), (-46, -34), "wide of it");
        assert_eq!(
            quote(at(-60, -46)),
            (-47, -34),
            "an eighth inside the implied offer"
        );
        assert_eq!(
            quote(at(-34, -20)),
            (-46, -33),
            "an eighth inside the implied bid"
        );
        let half = FlySeen {
            implied: (None, Some(Bp8(-50))),
            ..seen("2s5s10s")
        };
        assert_eq!(quote(half), (-51, -34));
    }

    /// Second at which a dealer takes the resting price of another: (second, side, mm, limit).
    fn takes(d: &mut Dealer, s: FlySeen) -> Option<(i64, Side, i64, Bp8)> {
        (1..30).find_map(|t| {
            let out = step(d, t, &[s]);
            out.iter().find_map(|a| match a {
                Action::AggressFly {
                    side,
                    size_mm,
                    limit,
                    ..
                } => Some((t, *side, *size_mm, *limit)),
                _ => None,
            })
        })
    }

    /// 2s5s10s fair −40 eighths, hedged at −48 / −32.
    fn rests(bid: Option<i64>, offer: Option<i64>) -> FlySeen {
        FlySeen {
            implied: (Some(Bp8(-48)), Some(Bp8(-32))),
            hedge: (Some(Bp8(-48)), Some(Bp8(-32))),
            best: (bid.map(Bp8), offer.map(Bp8)),
            ..seen("2s5s10s")
        }
    }

    #[test]
    fn a_price_richer_than_its_legs_is_taken_within_two_to_ten_seconds() {
        let mut after = std::collections::BTreeSet::new();
        for seed in 0..60 {
            for (s, side, limit) in [
                (rests(Some(-31), None), Side::Sell, -31),
                (rests(None, Some(-49)), Side::Buy, -49),
            ] {
                let (t, got, mm, px) = takes(&mut dealer(&[], seed), s).unwrap();
                assert_eq!((got, mm, px), (side, 20, Bp8(limit)));
                after.insert(t - 1);
            }
        }
        assert_eq!(after, (2..=10).collect());
    }

    #[test]
    fn a_price_at_its_hedge_cost_or_through_its_own_view_is_not_taken() {
        let not = |s| assert_eq!(takes(&mut dealer(&[], 5), s), None, "{s:?}");
        not(rests(Some(-32), None));
        not(rests(None, Some(-48)));
        not(FlySeen {
            hedge: (None, None),
            ..rests(Some(100), None)
        });
        // The legs look cheap (−50 offer) but its own view is −40: −41 is not rich, −40 is.
        let cheap = |bid| FlySeen {
            implied: (Some(Bp8(-60)), Some(Bp8(-50))),
            hedge: (Some(Bp8(-60)), Some(Bp8(-50))),
            ..rests(Some(bid), None)
        };
        not(cheap(-41));
        let (_, side, _, limit) = takes(&mut dealer(&[], 5), cheap(-40)).unwrap();
        assert_eq!((side, limit), (Side::Sell, Bp8(-40)));
        // Away around a print, it takes nothing.
        let mut d = dealer(&[SimTime(15_000)], 5);
        assert_eq!(takes(&mut d, rests(Some(-31), None)), None);
    }

    #[test]
    fn a_dealer_without_flies_does_nothing_on_them() {
        let mut d = Dealer::new(0, 4, rng(1), rng(2), &[], &mut rng(3), rng(4));
        assert!(step(&mut d, 0, &[seen("2s5s10s")]).is_empty());
    }
}
