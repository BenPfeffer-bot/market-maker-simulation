//! The quote-driven market: the brokers' curves, their composite and the marks.
//! Design: reference/assumptions.md.
//!
//! There is no latent fair: every agent has its own opinion of the curve, and the market is what
//! they show and trade. Two sets of curves are kept, reassessed at the end of every step:
//!
//! - the **public** ones hold every price on the screen; agents look at their composite;
//! - the **marks** hold them without the player's live prices: nobody marks its own book by
//!   posting. What the player trades counts, at its size.
//!
//! An order is at the broker that opened it; one posted directly is at its owner's usual broker
//! (assumption, reference/assumptions.md): dealers 1, 2, 3, 4… at brokers 1, 2, 3, 1…, the player at
//! the default one.

use std::collections::BTreeMap;

use infl_agents::Opinion;
use infl_agents::params::{idb_clip_mm, idb_width_bp};
use infl_core::{BROKERS, BrokerId, Event, Party, ShowEnd, Side, SimTime, Tenor};
use infl_implied::{Price, Product, Quote};
use infl_market::MarketDataSource;
use infl_market::composite::{Curves, Line, Shown};
use infl_venue::OrderBook;

use crate::Sim;

/// The state of a quote-driven market.
#[derive(Clone, Debug)]
pub(crate) struct QuoteMarket {
    public: Curves,
    marks: Curves,
    /// Who opened an order, when it is not its owner's usual broker.
    opened_by: BTreeMap<u64, BrokerId>,
    /// The broker of each price given and not ended.
    shows: BTreeMap<u64, BrokerId>,
    /// The last trade since the last update, by broker, by tenor.
    trades: Vec<BTreeMap<Tenor, (f64, i64)>>,
    /// A book has changed since the last update.
    changed: bool,
    /// Over the last [`CLOSE_MS`] of the session, by pillar: the sum of the marks at the end of
    /// each step, and how many.
    closing: (Vec<f64>, f64),
}

/// The books are marked at the close at the average of the composite over that long (D,
/// reference/assumptions.md): the last seconds alone could be banged.
pub(crate) const CLOSE_MS: i64 = 30 * SimTime::MINUTE;

/// Where a party posts directly.
fn usual_broker(who: Party) -> BrokerId {
    match who {
        Party::Dealer(i) => BrokerId((i.max(1) - 1) % BROKERS + 1),
        Party::Player | Party::Client(_) => BrokerId::DEFAULT,
    }
}

fn index(broker: BrokerId) -> usize {
    usize::from(broker.0 - 1)
}

impl QuoteMarket {
    pub(crate) fn public_bp(&self) -> &[f64] {
        self.public.composite_bp()
    }

    fn broker_of(&self, order_id: u64, owner: Party) -> BrokerId {
        let opened = self.opened_by.get(&order_id).copied();
        opened.unwrap_or_else(|| usual_broker(owner))
    }

    /// The best prices of one broker in a book, of the parties `counted`, and since when.
    fn best(
        &self,
        book: &OrderBook,
        broker: BrokerId,
        counted: impl Fn(Party) -> bool,
    ) -> Option<(Quote, SimTime)> {
        let side = |side: Side| {
            let mut there = book
                .orders(side)
                .filter(|o| counted(o.owner) && self.broker_of(o.id, o.owner) == broker);
            let first = there.next()?;
            let more = there.take_while(|o| o.px == first.px).map(|o| o.size_mm);
            Some((
                Price::at(first.px, first.size_mm + more.sum::<i64>()),
                first.t,
            ))
        };
        let (bid, offer) = (side(Side::Buy), side(Side::Sell));
        let since = bid.map(|x| x.1).max(offer.map(|x| x.1))?;
        let quote = Quote {
            bid: bid.map(|x| x.0),
            offer: offer.map(|x| x.0),
        };
        Some((quote, since))
    }
}

impl<S: MarketDataSource> Sim<S> {
    /// Quotes make the market, or a latent fair does (the default). To be called before the
    /// session starts.
    pub fn with_quotes(mut self, on: bool) -> Self {
        assert!(!self.started, "the session has started");
        self.cfg.quotes = on;
        self
    }

    /// Everyone forms its own opinion. Once the parties are known, so at the start.
    pub(crate) fn open_quotes(&mut self) {
        if !self.cfg.quotes {
            return;
        }
        let pillars = self.market.pillars();
        let line = |t: &Tenor| Line {
            tenor: *t,
            clip_mm: idb_clip_mm(t.n_years()),
            cap_bp: idb_width_bp(t.n_years()) / 2.0,
            // Around a print they are twice as wide, and a wide dealer more (placeholder).
            wide_bp: 4.0 * idb_width_bp(t.n_years()),
        };
        let lines: Vec<Line> = pillars.iter().map(line).collect();
        let curves = Curves::new(&self.open_bp, lines, usize::from(BROKERS));
        let grid: Vec<_> = (0..pillars.len())
            .map(|i| (pillars[i], self.pv01[i], self.open_bp[i]))
            .collect();
        self.agents.opine(self.cfg.seed, self.t, &grid);
        self.quotes = Some(QuoteMarket {
            public: curves.clone(),
            marks: curves,
            opened_by: BTreeMap::new(),
            shows: BTreeMap::new(),
            trades: vec![BTreeMap::new(); usize::from(BROKERS)],
            changed: true,
            closing: (vec![0.0; grid.len()], 0.0),
        });
    }

    // ---------- read access ----------

    /// The published composite of the brokers' curves, bp by pillar; none if a latent fair makes
    /// the market.
    pub fn composite_bp(&self) -> Option<&[f64]> {
        self.quotes.as_ref().map(|q| q.public.composite_bp())
    }

    /// A broker's curve at a pillar, bp.
    pub fn broker_curve_bp(&self, broker: BrokerId, pillar: usize) -> Option<f64> {
        let quotes = self.quotes.as_ref().filter(|_| broker.exists())?;
        Some(quotes.public.broker_bp(index(broker), pillar))
    }

    /// The composite the books are marked at: without the player's live prices.
    pub(crate) fn composite_mark_bp(&self, pillar: usize) -> Option<f64> {
        let quotes = self.quotes.as_ref()?;
        Some(quotes.marks.composite_bp()[pillar])
    }

    /// The closing mark of a pillar, once the session is over: the average of
    /// [`Sim::composite_mark_bp`] over the last half hour.
    pub(crate) fn closing_mark_bp(&self, pillar: usize) -> Option<f64> {
        let quotes = self.quotes.as_ref().filter(|_| self.ended)?;
        let (sum, n) = &quotes.closing;
        (*n > 0.0).then(|| sum[pillar] / n)
    }

    /// Each dealer's opinion, bp by pillar. For the measures: hidden during a session.
    #[doc(hidden)]
    pub fn opinions_bp(&self) -> Vec<(Party, Vec<f64>)> {
        let dealers = self.agents.dealers.iter();
        let each = dealers.filter_map(|d| Some((d.party(), d.opinion_bp()?)));
        each.collect()
    }

    /// The mean of the dealers' opinions at each pillar, bp. For the debrief and the measures: hidden
    /// during a session. Empty when there are none.
    pub fn opinion_mean_bp(&self) -> Vec<f64> {
        let all: Vec<&Opinion> = self.agents.opinions().collect();
        let n = all.len() as f64;
        (0..self.pillars().len())
            .filter(|_| !all.is_empty())
            .map(|i| all.iter().map(|o| o.bp(i)).sum::<f64>() / n)
            .collect()
    }

    /// How far apart the dealers' opinions are at each pillar, bp (standard deviation). For the
    /// debrief: hidden during a session. Empty when there are none.
    pub fn dispersion_bp(&self) -> Vec<f64> {
        let all: Vec<&Opinion> = self.agents.opinions().collect();
        if all.is_empty() {
            return Vec::new();
        }
        let n = all.len() as f64;
        (0..self.pillars().len())
            .map(|i| {
                let mean = all.iter().map(|o| o.bp(i)).sum::<f64>() / n;
                let square = |o: &&Opinion| (o.bp(i) - mean).powi(2);
                (all.iter().map(square).sum::<f64>() / n).sqrt()
            })
            .collect()
    }

    /// Changes a dealer's private view, for tests.
    #[doc(hidden)]
    pub fn nudge_opinion(&mut self, who: Party, bp: f64) {
        self.agents.nudge(who, bp);
    }

    // ---------- clock ----------

    /// What the curves need of an event.
    pub(crate) fn quotes_see(&mut self, event: &Event) {
        let Some(quotes) = &mut self.quotes else {
            return;
        };
        quotes.changed |= matches!(
            event,
            Event::IdbOrder { .. }
                | Event::IdbCancel { .. }
                | Event::IdbTrade { .. }
                | Event::SpreadOrder { .. }
                | Event::SpreadCancel { .. }
                | Event::SpreadTrade { .. }
        );
        match event {
            Event::BrokerShow {
                show_id, broker, ..
            } => {
                quotes.shows.insert(*show_id, *broker);
            }
            Event::BrokerShowEnd { show_id, end, .. } => {
                let broker = quotes.shows.remove(show_id);
                if let (Some(broker), ShowEnd::Opened { order_id }) = (broker, end) {
                    quotes.opened_by.insert(*order_id, broker);
                }
            }
            Event::IdbTrade {
                instr,
                passive,
                passive_order,
                px,
                size_mm,
                ..
            } => {
                let broker = index(quotes.broker_of(*passive_order, *passive));
                // Several at once: what they traded in all, at the last price.
                let trades = &mut quotes.trades[broker];
                let before = trades.get(&instr.tenor());
                let before = before.filter(|(bp, _)| (bp - px.as_bp()).abs() < 1e-9);
                let mm = before.map_or(0, |x| x.1) + size_mm;
                trades.insert(instr.tenor(), (px.as_bp(), mm));
            }
            _ => {}
        }
    }

    /// The curves at the end of a step.
    pub(crate) fn update_quotes(&mut self) {
        let Some(mut quotes) = self.quotes.take() else {
            return;
        };
        if std::mem::take(&mut quotes.changed) {
            self.reassess(&mut quotes);
        }
        if self.started && self.t > self.cfg.end.plus(-CLOSE_MS) {
            let (sums, n) = &mut quotes.closing;
            for (sum, bp) in sums.iter_mut().zip(quotes.marks.composite_bp()) {
                *sum += bp;
            }
            *n += 1.0;
        }
        self.quotes = Some(quotes);
    }

    fn reassess(&self, quotes: &mut QuoteMarket) {
        let live = |id: &u64, _: &mut BrokerId| self.order_owner.contains_key(id);
        quotes.opened_by.retain(live);
        let trades = std::mem::take(&mut quotes.trades);
        quotes.trades = vec![BTreeMap::new(); trades.len()];
        let shown = |counted: &dyn Fn(Party) -> bool| -> Vec<Shown> {
            let brokers = (1..=BROKERS).map(BrokerId).zip(&trades);
            let one = |(broker, trades): (BrokerId, &BTreeMap<Tenor, (f64, i64)>)| {
                let outrights = self.market.pillars().iter().zip(&self.books);
                let outrights = outrights.map(|(t, book)| (Product::Outright(*t), book));
                let spreads = self
                    .spreads
                    .iter()
                    .map(|s| (Product::Spread(s.id()), s.book()));
                let quotes = outrights.chain(spreads).filter_map(|(product, book)| {
                    Some((product, quotes.best(book, broker, counted)?))
                });
                Shown {
                    quotes: quotes.collect(),
                    trades: trades.clone(),
                }
            };
            brokers.map(one).collect()
        };
        let (all, others) = (shown(&|_| true), shown(&|who| who != Party::Player));
        quotes.public.update(self.t, &all);
        quotes.marks.update(self.t, &others);
    }
}
