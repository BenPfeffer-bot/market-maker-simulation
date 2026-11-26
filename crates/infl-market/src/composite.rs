//! The brokers' curves and their composite, for one set of live prices.
//! Design: reference/assumptions.md.
//!
//! **A broker's curve**: the mids that fit its outrights and packages best (`infl_implied`): the
//! middle of its live two-way alone, moved within it by the packages that link it, or what they
//! say of a tenor it shows no two-way of; else the last price traded there; else the last level
//! moved by what the composite has moved since. A price on one side only bounds the level, which
//! moves only when the bound is crossed, to the bound.
//!
//! **The composite**, per tenor: the level where the brokers' pulls balance, each pulling by its
//! distance to it, capped, times its weight (Huber's estimate of a location, "Robust estimation
//! of a location parameter", Annals of Mathematical Statistics 1964): their weighted mean while
//! they are close, and no more than a capped pull from the one that is not. A weight is what
//! supports the point (a two-way, an implied one, a trade, a bound), its size and, of a trade, its
//! age.
//!
//! Nothing moves but on an event: a tenor is reassessed only when something that supports it has
//! changed, and ages are read then. So a quiet screen has a still composite.

use std::collections::BTreeMap;

use infl_core::{SimTime, Tenor};
use infl_implied::{Basis, Board, Mids, Product, Quote};

/// What the composite asks of a tenor (placeholders, reference/assumptions.md).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub tenor: Tenor,
    /// A typical size.
    pub clip_mm: i64,
    /// A broker further than this pulls no more.
    pub cap_bp: f64,
    /// A bid and an offer further apart than this are no two-way, only bounds.
    pub wide_bp: f64,
}

/// Weight of a point that nothing supports.
const NOTHING: f64 = 0.05;
/// Size counts in clips, within these.
const SIZE: (f64, f64) = (0.25, 2.0);
/// The age of a trade counts with that time constant, down to that share. A live price does not
/// age: it is firm for as long as it is shown, and a mid must not move because it gets older.
const AGE_MS: f64 = 30.0 * 60_000.0;
const AGE_LEAST: f64 = 0.25;

/// What one broker shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    /// The best prices of each product, and since when.
    pub quotes: BTreeMap<Product, (Quote, SimTime)>,
    /// By tenor, the last trade there since the last update: price in bp, size.
    pub trades: BTreeMap<Tenor, (f64, i64)>,
}

/// What supports a point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    TwoWay,
    Implied,
    Trade,
    Bound,
}

impl Kind {
    fn weight(self) -> f64 {
        match self {
            Kind::TwoWay => 1.0,
            Kind::Implied | Kind::Trade => 0.5,
            Kind::Bound => 0.25,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Support {
    kind: Kind,
    size_mm: i64,
    since: SimTime,
}

impl Support {
    fn weight(&self, line: &Line, t: SimTime) -> f64 {
        let size = (self.size_mm as f64 / line.clip_mm as f64).clamp(SIZE.0, SIZE.1);
        let age = match self.kind {
            Kind::Trade => (t.0 - self.since.0) as f64 / AGE_MS,
            Kind::TwoWay | Kind::Implied | Kind::Bound => 0.0,
        };
        self.kind.weight() * size * (-age).exp().max(AGE_LEAST)
    }
}

/// One broker's point.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Point {
    bp: f64,
    support: Option<Support>,
}

impl Point {
    fn weight(&self, line: &Line, t: SimTime) -> f64 {
        self.support.map_or(NOTHING, |s| s.weight(line, t))
    }

    /// Once no price holds it: only a trade still supports it.
    fn left(self) -> Self {
        let support = self.support.filter(|s| s.kind == Kind::Trade);
        Self { support, ..self }
    }
}

/// The level where pulls of at most `cap` balance: Σ w·clip(x − m, ±cap) + `force` = 0, the
/// middle of them if there are several. `None` without points.
fn balance(points: &[(f64, f64)], force: f64, cap: f64) -> Option<f64> {
    let pull = |m: f64| -> f64 {
        let each = points.iter().map(|(x, w)| w * (x - m).clamp(-cap, cap));
        each.sum::<f64>() + force
    };
    let mut knots: Vec<f64> = points
        .iter()
        .flat_map(|(x, _)| [x - cap, x + cap])
        .collect();
    knots.sort_by(f64::total_cmp);
    let (first, last) = (*knots.first()?, *knots.last()?);
    // `pull` falls with m, linear between the knots: where it stops being above the level, and
    // where it starts being below.
    let cross = |past: &dyn Fn(f64) -> bool| {
        let Some(k) = knots.iter().position(|m| past(pull(*m))) else {
            return last;
        };
        if k == 0 {
            return first;
        }
        let (a, b) = (knots[k - 1], knots[k]);
        let (pa, pb) = (pull(a), pull(b));
        a + (b - a) * pa / (pa - pb)
    };
    const EPS: f64 = 1e-9;
    let low = cross(&|p| p <= EPS);
    let high = cross(&|p| p < -EPS);
    Some((low + high) / 2.0)
}

/// Where a broker's prices put a tenor, if anywhere.
type Target = Option<Point>;

/// Beyond this a price has moved, bp.
const MOVED: f64 = 1e-6;

fn same(a: Target, b: Target) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => (a.bp - b.bp).abs() < MOVED && a.support == b.support,
        (a, b) => a.is_none() && b.is_none(),
    }
}

/// One broker.
#[derive(Clone, Debug, PartialEq)]
struct Broker {
    quotes: BTreeMap<Product, (Quote, SimTime)>,
    points: Vec<Point>,
    targets: Vec<Target>,
}

fn crosses(quote: &Quote, level: f64) -> bool {
    quote.bid.is_some_and(|b| b.bp > level + MOVED)
        || quote.offer.is_some_and(|o| o.bp < level - MOVED)
}

/// Beyond this width a product has no two-way: the sum of what its tenors allow.
fn wide(lines: &[Line], product: Product) -> f64 {
    let of = |t: Tenor| {
        lines
            .iter()
            .find(|l| l.tenor == t)
            .map_or(0.0, |l| l.wide_bp)
    };
    product.tenors().into_iter().map(of).sum()
}

/// Where the quotes put each tenor, from the levels `reference`.
fn targets(
    lines: &[Line],
    reference: &[f64],
    quotes: &BTreeMap<Product, (Quote, SimTime)>,
) -> Vec<Target> {
    let outright = |p: &Product| matches!(p, Product::Outright(_));
    let linked: Vec<(&Product, &(Quote, SimTime))> =
        quotes.iter().filter(|(p, _)| !outright(p)).collect();
    let mids: Option<Mids> = (!linked.is_empty()).then(|| {
        let levels = lines.iter().zip(reference).map(|(l, bp)| (l.tenor, *bp));
        let mut board = Board::new(levels.collect());
        for (product, (quote, _)) in quotes {
            // A bid and an offer that are no two-way would be one for the solver.
            let wide = wide(lines, *product);
            let apart = quote.bid.zip(quote.offer);
            if apart.is_some_and(|(b, o)| o.bp - b.bp > wide) {
                continue;
            }
            board.set(*product, *quote);
        }
        board.mids()
    });
    let target = |(line, reference): (&Line, &f64)| -> Target {
        let own = quotes.get(&Product::Outright(line.tenor));
        let links: Vec<_> = linked
            .iter()
            .filter(|(p, _)| p.tenors().contains(&line.tenor))
            .collect();
        let two_way = own.and_then(|(q, since)| {
            let (bid, offer) = (q.bid?, q.offer?);
            if offer.bp - bid.bp > line.wide_bp {
                return None;
            }
            let support = Support {
                kind: Kind::TwoWay,
                size_mm: bid.mm.min(offer.mm),
                since: *since,
            };
            Some(((bid.bp + offer.bp) / 2.0, support))
        });
        let fit = mids.as_ref().filter(|_| !links.is_empty());
        let fit = fit.and_then(|m| Some((m, m.get(line.tenor)?)));
        let Some((mids, mid)) = fit else {
            // Its own price is all there is.
            if let Some((bp, support)) = two_way {
                let support = Some(support);
                return Some(Point { bp, support });
            }
            let (q, since) = own.filter(|(q, _)| crosses(q, *reference))?;
            let bound = q.bid.filter(|b| b.bp > *reference).or(q.offer)?;
            return Some(Point {
                bp: bound.bp,
                support: Some(Support {
                    kind: Kind::Bound,
                    size_mm: bound.mm,
                    since: *since,
                }),
            });
        };
        let since = links.iter().map(|(_, (_, since))| *since);
        let since = since.chain(own.map(|x| x.1)).max()?;
        let support = match (mid.basis, two_way) {
            (Basis::TwoWay, Some((_, support))) => support,
            (Basis::Linked, _) => Support {
                kind: Kind::Implied,
                size_mm: line.clip_mm,
                since,
            },
            _ => {
                // The bounds around its reference, the others at their mids.
                let z = |t: Tenor| {
                    if t == line.tenor {
                        Some(*reference)
                    } else {
                        mids.bp(t)
                    }
                };
                let bounds = links.iter().map(|(p, (q, _))| (**p, *q));
                let bounds = bounds.chain(own.map(|(q, _)| (Product::Outright(line.tenor), *q)));
                let crossed = |(p, q): (Product, Quote)| p.level(z).is_some_and(|l| crosses(&q, l));
                let mut bounds = bounds;
                if !bounds.any(crossed) {
                    return None;
                }
                Support {
                    kind: Kind::Bound,
                    size_mm: line.clip_mm,
                    since,
                }
            }
        };
        Some(Point {
            bp: mid.bp,
            support: Some(support),
        })
    };
    lines.iter().zip(reference).map(target).collect()
}

/// The curves of some brokers and their composite.
#[derive(Clone, Debug, PartialEq)]
pub struct Curves {
    lines: Vec<Line>,
    brokers: Vec<Broker>,
    composite: Vec<f64>,
}

impl Curves {
    /// All at `open_bp`, the opening levels, which are public.
    pub fn new(open_bp: &[f64], lines: Vec<Line>, brokers: usize) -> Self {
        assert_eq!(open_bp.len(), lines.len());
        let at_open = |bp: &f64| Point {
            bp: *bp,
            support: None,
        };
        let broker = Broker {
            quotes: BTreeMap::new(),
            points: open_bp.iter().map(at_open).collect(),
            targets: vec![None; lines.len()],
        };
        Self {
            lines,
            brokers: vec![broker; brokers],
            composite: open_bp.to_vec(),
        }
    }

    /// The composite, bp by tenor.
    pub fn composite_bp(&self) -> &[f64] {
        &self.composite
    }

    /// A broker's curve at tenor `i`, bp.
    pub fn broker_bp(&self, broker: usize, i: usize) -> f64 {
        self.brokers[broker].points[i].bp
    }

    /// What each broker shows now, in order.
    pub fn update(&mut self, t: SimTime, shown: &[Shown]) {
        assert_eq!(shown.len(), self.brokers.len());
        let news = |(s, b): (&Shown, &Broker)| !s.trades.is_empty() || s.quotes != b.quotes;
        if !shown.iter().zip(&self.brokers).any(news) {
            return;
        }
        let n = self.lines.len();
        let mut moves = vec![0.0; n];
        let mut all: Vec<Vec<Target>> = Vec::new();
        // What the composite moves carries the levels nothing supports, which may cross a bound.
        const PASSES: usize = 4;
        for _ in 0..PASSES {
            let again: Vec<Vec<Target>> = (shown.iter().zip(&self.brokers))
                .map(|(s, b)| self.broker_targets(t, s, b, &moves))
                .collect();
            // What a pass places stays: a bound that moved the composite is not left by it.
            all = if all.is_empty() {
                again
            } else {
                let kept = all.into_iter().zip(again);
                let kept = kept.map(|(a, b)| a.into_iter().zip(b).map(|(a, b)| a.or(b)).collect());
                kept.collect()
            };
            let next: Vec<f64> = (0..n).map(|i| self.balance(t, i, shown, &all)).collect();
            let still = next.iter().zip(&moves).all(|(a, b)| (a - b).abs() < 1e-9);
            moves = next;
            if still {
                break;
            }
        }
        for ((b, s), targets) in self.brokers.iter_mut().zip(shown).zip(all) {
            for (i, target) in targets.iter().enumerate() {
                let p = b.points[i].left();
                b.points[i] = target.unwrap_or(Point {
                    bp: p.bp + moves[i],
                    ..p
                });
            }
            b.quotes.clone_from(&s.quotes);
            b.targets = targets;
        }
        for (c, moved) in self.composite.iter_mut().zip(&moves) {
            *c += moved;
        }
    }

    /// Where a broker's prices and trades put each tenor, once the composite has moved by `moves`.
    fn broker_targets(&self, t: SimTime, s: &Shown, b: &Broker, moves: &[f64]) -> Vec<Target> {
        // Placed by quotes that have not changed: where it was.
        let held = |p: &Target| p.is_some_and(|p| p.support.is_none_or(|s| s.kind != Kind::Trade));
        let mut out = if s.quotes == b.quotes && b.targets.iter().all(held) {
            b.targets.clone()
        } else {
            let levels = b.points.iter().zip(moves).map(|(p, m)| p.bp + m);
            targets(&self.lines, &levels.collect::<Vec<f64>>(), &s.quotes)
        };
        for ((line, target), p) in self.lines.iter().zip(&mut out).zip(&b.points) {
            let kind = target.and_then(|t| t.support).map(|s| s.kind);
            // Its own two-way is the level; a trade says more than what packages imply, until a
            // two-way shows there again.
            let weaker = !matches!(kind, Some(Kind::TwoWay));
            let Some((bp, size_mm)) = s.trades.get(&line.tenor).filter(|_| weaker) else {
                let traded = p.support.is_some_and(|s| s.kind == Kind::Trade);
                if traded && kind == Some(Kind::Implied) {
                    *target = None;
                }
                continue;
            };
            let own = s.quotes.get(&Product::Outright(line.tenor));
            let own = own.map(|x| x.0).unwrap_or_default();
            let least = own.bid.map_or(*bp, |b| bp.max(b.bp));
            let bp = own.offer.map_or(least, |o| least.min(o.bp));
            let support = Support {
                kind: Kind::Trade,
                size_mm: *size_mm,
                since: t,
            };
            let support = Some(support);
            *target = Some(Point { bp, support });
        }
        out
    }

    /// What the composite of tenor `i` moves by: nothing unless something there has changed.
    fn balance(&self, t: SimTime, i: usize, shown: &[Shown], all: &[Vec<Target>]) -> f64 {
        let line = &self.lines[i];
        let traded = shown.iter().any(|s| s.trades.contains_key(&line.tenor));
        let moved = all
            .iter()
            .zip(&self.brokers)
            .any(|(now, b)| !same(now[i], b.targets[i]));
        if !traded && !moved {
            return 0.0;
        }
        let was = self.composite[i];
        let placed: Vec<(f64, f64)> = (all.iter().filter_map(|b| b[i]))
            .map(|p| (p.bp, p.weight(line, t)))
            .collect();
        let free = all
            .iter()
            .zip(&self.brokers)
            .filter(|(b, _)| b[i].is_none());
        let force: f64 = free
            .map(|(_, b)| {
                let p = b.points[i].left();
                p.weight(line, t) * (p.bp - was).clamp(-line.cap_bp, line.cap_bp)
            })
            .sum();
        balance(&placed, force, line.cap_bp).unwrap_or(was) - was
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_implied::Price;

    fn ty(n: u32) -> Tenor {
        Tenor::years(n).unwrap()
    }

    /// Three brokers; 10y and 30y, 219 at the open; clips of 25mm, cap 0.5 bp.
    fn curves() -> Curves {
        let line = |n| Line {
            tenor: ty(n),
            clip_mm: 25,
            cap_bp: 0.5,
            wide_bp: 5.0,
        };
        Curves::new(&[219.0, 222.0], vec![line(10), line(30)], 3)
    }

    fn quote(bid: Option<f64>, offer: Option<f64>, mm: i64) -> Quote {
        let price = |bp: Option<f64>| bp.map(|bp| Price { bp, mm });
        Quote {
            bid: price(bid),
            offer: price(offer),
        }
    }

    fn on(product: Product, q: Quote, since_s: i64) -> Shown {
        Shown {
            quotes: BTreeMap::from([(product, (q, SimTime(since_s * 1000)))]),
            ..Shown::default()
        }
    }

    const TEN: fn() -> Product = || Product::Outright(ty(10));

    fn live(bid: Option<f64>, offer: Option<f64>) -> Shown {
        on(TEN(), quote(bid, offer, 25), 0)
    }

    fn two_way(bid: f64, offer: f64) -> Shown {
        live(Some(bid), Some(offer))
    }

    /// One bp wide.
    fn at(bp: f64) -> Shown {
        two_way(bp - 0.5, bp + 0.5)
    }

    fn none() -> Shown {
        Shown::default()
    }

    #[track_caller]
    fn assert_bp(c: &Curves, brokers: [f64; 3], composite: f64) {
        let got: Vec<f64> = (0..3).map(|b| c.broker_bp(b, 0)).collect();
        let ok = got.iter().zip(brokers).all(|(g, w)| (g - w).abs() < 1e-6);
        assert!(ok, "brokers {got:?}, want {brokers:?}");
        let got = c.composite_bp()[0];
        assert!((got - composite).abs() < 1e-6, "{got}, want {composite}");
    }

    #[test]
    fn golden_220_220_5_is_220_25_and_the_others_follow() {
        let mut c = curves();
        assert_bp(&c, [219.0; 3], 219.0);
        // Nobody else quotes: the composite is that broker, and the two others move with it.
        c.update(SimTime(0), &[two_way(220.0, 220.5), none(), none()]);
        assert_bp(&c, [220.25; 3], 220.25);
        assert!((c.composite_bp()[1] - 222.0).abs() < 1e-12, "the 30y stays");
        // Bid 220.25, offer unchanged: 220.375.
        c.update(SimTime(0), &[two_way(220.25, 220.5), none(), none()]);
        assert_bp(&c, [220.375; 3], 220.375);
        // It leaves: its last level stands, and so does the composite.
        c.update(SimTime(0), &[none(), none(), none()]);
        assert_bp(&c, [220.375; 3], 220.375);
    }

    #[test]
    fn golden_composite_is_a_weighted_mean_of_the_brokers() {
        let mut c = curves();
        // 220.25 in 25mm (weight 1), 220.75 in 50mm (weight 2); the third is unsupported and
        // pulls by 0.05 × clip(219 − 219) = 0.
        let big = on(TEN(), quote(Some(220.5), Some(221.0), 50), 0);
        c.update(SimTime(0), &[two_way(220.0, 220.5), big, none()]);
        // (220.25 + 2 × 220.75) / 3 = 220.583333.
        let m = (220.25 + 2.0 * 220.75) / 3.0;
        assert_bp(&c, [220.25, 220.75, m], m);
    }

    #[test]
    fn golden_the_pull_of_a_broker_far_from_the_others_is_capped() {
        let mut c = curves();
        c.update(SimTime(0), &[at(220.0), at(220.0), at(220.0)]);
        // The first goes to 230: 2 × (m − 220) = 0.5, m = 220.25; so would it at 2,300.
        for off in [230.0, 2_300.0] {
            c.update(SimTime(0), &[at(off), at(220.0), at(220.0)]);
            assert_bp(&c, [off, 220.0, 220.0], 220.25);
        }
        // Two against one: theirs, less what the third pulls.
        c.update(SimTime(0), &[at(230.0), at(230.0), at(220.0)]);
        assert_bp(&c, [230.0, 230.0, 220.0], 229.75);
    }

    #[test]
    fn golden_one_side_only_bounds_the_level() {
        let mut c = curves();
        c.update(SimTime(0), &[at(220.0), at(220.0), none()]);
        assert_bp(&c, [220.0; 3], 220.0);
        // The third shows a bid at 219.5: 220 is above it. Nothing moves.
        c.update(SimTime(0), &[at(220.0), at(220.0), live(Some(219.5), None)]);
        assert_bp(&c, [220.0; 3], 220.0);
        // At 220.5 it is crossed: the level is 220.5, with a weight of 0.25:
        // 2 × (m − 220) = 0.25 × (220.5 − m): m = 220.055556.
        c.update(SimTime(0), &[at(220.0), at(220.0), live(Some(220.5), None)]);
        let m = (2.0 * 220.0 + 0.25 * 220.5) / 2.25;
        assert_bp(&c, [220.0, 220.0, 220.5], m);
        // The others rise to 221: so does the third, from 220.5, by what the composite moves,
        // which solves 2 × (221 − m) + 0.05 × (220.5 − 220.055556) = 0: 221.0111. Its bid, 220.5,
        // no longer holds it.
        c.update(SimTime(0), &[at(221.0), at(221.0), live(Some(220.5), None)]);
        let up = 221.0 + 0.05 * (220.5 - m) / 2.0;
        assert_bp(&c, [221.0, 221.0, 220.5 + up - m], up);
        // An offer at 220 does: the level is 220, capped: 2 × (221 − m) = 0.25 × 0.5.
        c.update(SimTime(0), &[at(221.0), at(221.0), live(None, Some(220.0))]);
        assert_bp(&c, [221.0, 221.0, 220.0], 220.9375);
    }

    #[test]
    fn a_bid_and_an_offer_too_far_apart_are_only_bounds() {
        let mut c = curves();
        c.update(SimTime(0), &[at(220.0), none(), none()]);
        // Offered at 900: the level stays at 220, inside; a bid at 221 takes it to 221.
        c.update(SimTime(0), &[two_way(219.5, 900.0), none(), none()]);
        assert_bp(&c, [220.0; 3], 220.0);
        c.update(SimTime(0), &[two_way(221.0, 900.0), none(), none()]);
        assert_bp(&c, [221.0; 3], 221.0);
    }

    #[test]
    fn golden_a_trade_counts_at_its_size_where_there_is_no_two_way() {
        let mut c = curves();
        c.update(SimTime(0), &[at(220.0), at(220.0), none()]);
        let traded = |s: Shown, mm| Shown {
            trades: BTreeMap::from([(ty(10), (220.5, mm))]),
            ..s
        };
        // 25mm at 220.5 there: weight 0.5. 2 × (m − 220) = 0.5 × (220.5 − m): m = 220.1.
        c.update(SimTime(0), &[at(220.0), at(220.0), traded(none(), 25)]);
        assert_bp(&c, [220.0, 220.0, 220.5], 220.1);
        // Of 5mm: 0.5 × 0.25 (the least size) = 0.125.
        let mut c = curves();
        c.update(SimTime(0), &[at(220.0), at(220.0), none()]);
        c.update(SimTime(0), &[at(220.0), at(220.0), traded(none(), 5)]);
        let m = (2.0 * 220.0 + 0.125 * 220.5) / 2.125;
        assert_bp(&c, [220.0, 220.0, 220.5], m);
        // With a two-way there, the two-way is the level.
        c.update(SimTime(0), &[at(220.0), at(220.0), traded(at(220.0), 25)]);
        assert_bp(&c, [220.0; 3], 220.0);
    }

    fn spread(bid: Option<f64>, offer: Option<f64>) -> (Product, (Quote, SimTime)) {
        let product = Product::spread(ty(10), ty(30)).unwrap();
        (product, (quote(bid, offer, 25), SimTime(0)))
    }

    fn outright(years: u32, bid: f64, offer: f64) -> (Product, (Quote, SimTime)) {
        let q = quote(Some(bid), Some(offer), 25);
        (Product::Outright(ty(years)), (q, SimTime(0)))
    }

    fn shows<const N: usize>(quotes: [(Product, (Quote, SimTime)); N]) -> Shown {
        Shown {
            quotes: BTreeMap::from(quotes),
            ..Shown::default()
        }
    }

    #[test]
    fn golden_a_10s30s_bid_moves_the_30y_that_nobody_quotes() {
        let mut c = curves();
        // 10y 209.5 / 210.5: 210. The 30y is 222 at the open, 12 over. A 10s30s bid at 11.5
        // bounds it at 221.5: nothing. At 13, the 30y is at least 210 + 13 = 223.
        let ten = outright(10, 209.5, 210.5);
        for (bid, thirty) in [(11.5, 222.0), (13.0, 223.0)] {
            c.update(
                SimTime(0),
                &[shows([ten, spread(Some(bid), None)]), none(), none()],
            );
            let got = [c.broker_bp(0, 0), c.broker_bp(0, 1), c.composite_bp()[1]];
            let want = [210.0, thirty, thirty];
            let mut off = want.iter().zip(got).map(|(w, g)| (w - g).abs());
            assert!(off.all(|x| x < 1e-3), "{got:?}");
        }
        // Offered at 13.5 too: 13.25 over, 223.25.
        c.update(
            SimTime(0),
            &[shows([ten, spread(Some(13.0), Some(13.5))]), none(), none()],
        );
        let got = c.composite_bp()[1];
        assert!((got - 223.25).abs() < 1e-3, "{got}");
    }

    #[test]
    fn golden_a_10s30s_two_way_moves_wide_outrights() {
        // 10y 209 / 211 (210, weight 1/2² = 0.25), 30y 221 / 225 (223, weight 1/4² = 0.0625),
        // 10s30s 14.5 / 15.5 (15, weight 1) against 13 between the mids. The moves x and y make
        // 0.25 x² + 0.0625 y² + d² least, d = y − x − 2: x = 4 d, y = −16 d, so d = −2/21:
        // x = −0.380952, y = +1.523810, inside every quote.
        let mut c = curves();
        let wide = [outright(10, 209.0, 211.0), outright(30, 221.0, 225.0)];
        c.update(SimTime(0), &[shows(wide), none(), none()]);
        assert_bp(&c, [210.0; 3], 210.0);
        assert!((c.composite_bp()[1] - 223.0).abs() < 1e-9);
        let [ten, thirty] = wide;
        let linked = shows([ten, thirty, spread(Some(14.5), Some(15.5))]);
        c.update(SimTime(0), &[linked, none(), none()]);
        let got = c.composite_bp();
        assert!((got[0] - 209.619_048).abs() < 1e-3, "{got:?}");
        assert!((got[1] - 224.523_810).abs() < 1e-3, "{got:?}");
    }

    #[test]
    fn golden_a_trade_says_more_than_what_packages_imply() {
        let mut c = curves();
        // 30y 224.5 / 225.5, 10s30s 4.5 / 5.5: the 10y is 220 there. No 10y price.
        let linked = || shows([outright(30, 224.5, 225.5), spread(Some(4.5), Some(5.5))]);
        c.update(SimTime(0), &[linked(), none(), none()]);
        assert!((c.broker_bp(0, 0) - 220.0).abs() < 1e-3);
        // The last offer was lifted at 220.75: that is the level, for as long as no two-way shows.
        let traded = Shown {
            trades: BTreeMap::from([(ty(10), (220.75, 25))]),
            ..linked()
        };
        c.update(SimTime(0), &[traded, none(), none()]);
        assert!((c.broker_bp(0, 0) - 220.75).abs() < 1e-9);
        c.update(SimTime(1_000), &[linked(), none(), none()]);
        assert!((c.broker_bp(0, 0) - 220.75).abs() < 1e-9);
        let mut back = linked();
        let ten = outright(10, 220.0, 220.5);
        back.quotes.insert(ten.0, ten.1);
        c.update(SimTime(2_000), &[back, none(), none()]);
        assert!(
            (c.broker_bp(0, 0) - 220.75).abs() > 0.2,
            "{}",
            c.broker_bp(0, 0)
        );
    }

    #[test]
    fn golden_a_live_price_does_not_age_and_a_trade_does() {
        let at = |bp: f64, since| on(TEN(), quote(Some(bp - 0.5), Some(bp + 0.5), 25), since);
        let mut c = curves();
        c.update(SimTime(0), &[at(220.0, 0), at(220.4, 0), none()]);
        assert!((c.composite_bp()[0] - 220.2).abs() < 1e-9);
        // Half an hour goes by, then the second price is renewed: nothing moves.
        let later = SimTime(1_800_000);
        c.update(later, &[at(220.0, 0), at(220.4, 0), none()]);
        assert!((c.composite_bp()[0] - 220.2).abs() < 1e-9);
        c.update(later, &[at(220.0, 0), at(220.4, 1_800), none()]);
        assert!((c.composite_bp()[0] - 220.2).abs() < 1e-9);
        // A trade at 220.4 in the place of the second price, then half an hour, then the first
        // one moves to 220.1: the trade, 0.4 − 0.0667 = 0.2667 above the composite it left at
        // (220 + 0.5 × 0.4 / 1.5 = 220.1333), now weighs 0.5 × e⁻¹ = 0.18394, and pulls by it:
        // m = 220.1 + 0.18394 × 0.26667.
        let mut c = curves();
        let traded = Shown {
            trades: BTreeMap::from([(ty(10), (220.4, 25))]),
            ..none()
        };
        c.update(SimTime(0), &[at(220.0, 0), traded, none()]);
        assert!((c.composite_bp()[0] - 220.133_333).abs() < 1e-5);
        c.update(later, &[at(220.1, 1_800), none(), none()]);
        let third = 0.05 * (c.broker_bp(2, 0) - c.composite_bp()[0]);
        let m = 220.1 + 0.5 * (-1.0_f64).exp() * 0.266_667;
        assert!(
            (c.composite_bp()[0] - m).abs() < 1e-4 + third.abs(),
            "{}",
            c.composite_bp()[0]
        );
    }

    #[test]
    fn balance_is_the_middle_of_where_pulls_balance() {
        // Two equal points further apart than the caps: anywhere between 1 and 9 balances.
        let m = balance(&[(0.0, 1.0), (10.0, 1.0)], 0.0, 1.0).unwrap();
        assert!((m - 5.0).abs() < 1e-6, "{m}");
        assert!(balance(&[], 1.0, 1.0).is_none());
        // A force beyond what the points can pull: the end of their reach.
        let m = balance(&[(0.0, 0.1)], 5.0, 1.0).unwrap();
        assert!((m - 1.0).abs() < 1e-9, "{m}");
    }
}
