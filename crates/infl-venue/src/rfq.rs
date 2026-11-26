//! Client RFQ engine.
//!
//! A client asks a panel of dealers for a one-sided price on a size. Each panel member
//! may quote (replacing any earlier quote) or pass until the deadline. The RFQ settles at
//! the deadline, or earlier once every panel member has answered. The client trades with
//! the best quote inside its limit (lowest for a buyer, highest for a seller; ties go to
//! the earliest quote). Disclosure default (PLAN.md Q12 open): the winner learns the cover,
//! losers only learn "done away".

use std::collections::{BTreeMap, BTreeSet};

use infl_core::{Bp8, Instrument, Party, Side, SimTime};

use crate::VenueError;

/// An RFQ and its quotes.
#[derive(Clone, Debug, PartialEq)]
pub struct Rfq {
    pub id: u64,
    pub client: Party,
    pub instr: Instrument,
    pub client_side: Side,
    pub size_mm: i64,
    pub created: SimTime,
    pub deadline: SimTime,
    pub panel: Vec<Party>,
    /// Worst price the client accepts (private to the client).
    pub limit: Bp8,
    pub quotes: BTreeMap<Party, (Bp8, SimTime)>,
    pub passed: Vec<Party>,
}

impl Rfq {
    fn all_answered(&self) -> bool {
        self.panel
            .iter()
            .all(|p| self.quotes.contains_key(p) || self.passed.contains(p))
    }

    fn acceptable(&self, px: Bp8) -> bool {
        match self.client_side {
            Side::Buy => px <= self.limit,
            Side::Sell => px >= self.limit,
        }
    }
}

/// How an RFQ ended.
#[derive(Clone, Debug, PartialEq)]
pub enum RfqOutcome {
    Done {
        rfq: Rfq,
        winner: Party,
        px: Bp8,
        cover: Option<Bp8>,
    },
    NoTrade {
        rfq: Rfq,
    },
}

/// All open RFQs.
#[derive(Clone, Debug, Default)]
pub struct RfqEngine {
    open: BTreeMap<u64, Rfq>,
    cancelled: BTreeSet<u64>,
    next_id: u64,
}

impl RfqEngine {
    /// Opens an RFQ and returns its id.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        &mut self,
        client: Party,
        instr: Instrument,
        client_side: Side,
        size_mm: i64,
        created: SimTime,
        deadline: SimTime,
        panel: Vec<Party>,
        limit: Bp8,
    ) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.open.insert(
            id,
            Rfq {
                id,
                client,
                instr,
                client_side,
                size_mm,
                created,
                deadline,
                panel,
                limit,
                quotes: BTreeMap::new(),
                passed: Vec::new(),
            },
        );
        id
    }

    /// The RFQ `id`, if `by` may still answer it at `t`. The panel comes first: who is not on
    /// it learns nothing of the state of the RFQ.
    pub fn answerable(&self, id: u64, by: Party, t: SimTime) -> Result<&Rfq, VenueError> {
        let rfq = self.open.get(&id).ok_or_else(|| self.missing(id))?;
        if !rfq.panel.contains(&by) {
            return Err(VenueError::NotInPanel(id));
        }
        if t >= rfq.deadline || rfq.passed.contains(&by) {
            return Err(VenueError::RfqClosed(id));
        }
        Ok(rfq)
    }

    fn live(&mut self, id: u64, by: Party, t: SimTime) -> Result<&mut Rfq, VenueError> {
        self.answerable(id, by, t)?;
        self.open.get_mut(&id).ok_or(VenueError::UnknownRfq(id))
    }

    pub fn quote(&mut self, id: u64, by: Party, px: Bp8, t: SimTime) -> Result<(), VenueError> {
        self.live(id, by, t)?.quotes.insert(by, (px, t));
        Ok(())
    }

    pub fn pass(&mut self, id: u64, by: Party, t: SimTime) -> Result<(), VenueError> {
        let rfq = self.live(id, by, t)?;
        rfq.quotes.remove(&by);
        rfq.passed.push(by);
        Ok(())
    }

    /// Withdraws every quote of the parties `who` accepts, and returns (RFQ, party), in
    /// order. They may quote again until the deadline.
    pub fn withdraw(&mut self, who: impl Fn(Party) -> bool) -> Vec<(u64, Party)> {
        let mut out = Vec::new();
        for r in self.open.values_mut() {
            out.extend(r.quotes.keys().filter(|p| who(**p)).map(|p| (r.id, *p)));
            r.quotes.retain(|p, _| !who(*p));
        }
        out
    }

    /// The clients cancel every open RFQ, without a trade; returns them in order.
    pub fn cancel_all(&mut self) -> Vec<u64> {
        let ids: Vec<u64> = std::mem::take(&mut self.open).into_keys().collect();
        self.cancelled.extend(&ids);
        ids
    }

    /// Why there is no open RFQ `id`.
    pub fn missing(&self, id: u64) -> VenueError {
        if self.cancelled.contains(&id) {
            VenueError::RfqCancelled(id)
        } else {
            VenueError::UnknownRfq(id)
        }
    }

    pub fn get(&self, id: u64) -> Option<&Rfq> {
        self.open.get(&id)
    }

    /// Open RFQs whose panel includes `who`, oldest first.
    pub fn open_for(&self, who: Party) -> Vec<&Rfq> {
        self.open
            .values()
            .filter(|r| r.panel.contains(&who))
            .collect()
    }

    /// Settles RFQs past their deadline or fully answered, in id order.
    pub fn settle_due(&mut self, t: SimTime) -> Vec<RfqOutcome> {
        let due: Vec<u64> = self
            .open
            .values()
            .filter(|r| r.deadline <= t || r.all_answered())
            .map(|r| r.id)
            .collect();
        due.into_iter()
            .map(|id| {
                let rfq = self.open.remove(&id).expect("due id exists");
                Self::settle(rfq)
            })
            .collect()
    }

    fn settle(rfq: Rfq) -> RfqOutcome {
        let mut ranked: Vec<(Bp8, SimTime, Party)> = rfq
            .quotes
            .iter()
            .filter(|(_, (px, _))| rfq.acceptable(*px))
            .map(|(p, (px, t))| (*px, *t, *p))
            .collect();
        match rfq.client_side {
            Side::Buy => ranked.sort(),
            Side::Sell => {
                ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)))
            }
        }
        match ranked.first() {
            None => RfqOutcome::NoTrade { rfq },
            Some(&(px, _, winner)) => {
                let cover = ranked.get(1).map(|x| x.0);
                RfqOutcome::Done {
                    rfq,
                    winner,
                    px,
                    cover,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::Tenor;

    fn engine(side: Side, limit: i64) -> (RfqEngine, u64) {
        let mut e = RfqEngine::default();
        let id = e.open(
            Party::Client(1),
            Instrument::HicpZc(Tenor::years(10).unwrap()),
            side,
            50,
            SimTime(0),
            SimTime(30_000),
            vec![Party::Player, Party::Dealer(1), Party::Dealer(2)],
            Bp8(limit),
        );
        (e, id)
    }

    #[test]
    fn buyer_takes_lowest_inside_limit_winner_gets_cover() {
        let (mut e, id) = engine(Side::Buy, 1965);
        e.quote(id, Party::Player, Bp8(1962), SimTime(1)).unwrap();
        e.quote(id, Party::Dealer(1), Bp8(1961), SimTime(2))
            .unwrap();
        e.quote(id, Party::Dealer(2), Bp8(1966), SimTime(3))
            .unwrap(); // outside limit
        let out = e.settle_due(SimTime(5));
        assert_eq!(out.len(), 1, "all answered → settles early");
        match &out[0] {
            RfqOutcome::Done {
                winner, px, cover, ..
            } => {
                assert_eq!(
                    (*winner, *px, *cover),
                    (Party::Dealer(1), Bp8(1961), Some(Bp8(1962)))
                );
            }
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn seller_takes_highest_ties_to_earliest() {
        let (mut e, id) = engine(Side::Sell, 1950);
        e.quote(id, Party::Dealer(2), Bp8(1958), SimTime(1))
            .unwrap();
        e.quote(id, Party::Player, Bp8(1958), SimTime(2)).unwrap();
        assert!(e.settle_due(SimTime(10)).is_empty());
        let out = e.settle_due(SimTime(30_000));
        match &out[0] {
            RfqOutcome::Done { winner, px, .. } => {
                assert_eq!((*winner, *px), (Party::Dealer(2), Bp8(1958)))
            }
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn withdrawn_quotes_do_not_trade_until_refreshed() {
        let (mut e, id) = engine(Side::Buy, 1965);
        e.quote(id, Party::Player, Bp8(1960), SimTime(1)).unwrap();
        e.quote(id, Party::Dealer(1), Bp8(1961), SimTime(1))
            .unwrap();
        e.pass(id, Party::Dealer(2), SimTime(1)).unwrap();
        assert_eq!(
            e.withdraw(|_| true),
            [(id, Party::Player), (id, Party::Dealer(1))]
        );
        // Not answered any more: it waits for its deadline, and may be quoted again.
        assert!(e.settle_due(SimTime(5)).is_empty());
        e.quote(id, Party::Dealer(1), Bp8(1963), SimTime(6))
            .unwrap();
        assert_eq!(e.withdraw(|p| p == Party::Player), []);
        match &e.settle_due(SimTime(30_000))[0] {
            RfqOutcome::Done {
                winner, px, cover, ..
            } => assert_eq!((*winner, *px, *cover), (Party::Dealer(1), Bp8(1963), None)),
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn cancelled_rfqs_never_trade_and_say_why() {
        let (mut e, id) = engine(Side::Buy, 1965);
        e.quote(id, Party::Player, Bp8(1960), SimTime(1)).unwrap();
        assert_eq!(e.cancel_all(), [id]);
        assert!(e.get(id).is_none() && e.open_for(Party::Player).is_empty());
        assert!(e.settle_due(SimTime(30_000)).is_empty());
        let closed = Err(VenueError::RfqCancelled(id));
        assert_eq!(e.quote(id, Party::Player, Bp8(1960), SimTime(2)), closed);
        assert_eq!(e.pass(id, Party::Player, SimTime(2)), closed);
        assert_eq!(e.missing(id), VenueError::RfqCancelled(id));
        assert_eq!(e.missing(id + 1), VenueError::UnknownRfq(id + 1));
        // Once: the next print finds nothing, and a new RFQ has its own id.
        assert_eq!(e.cancel_all(), []);
        let t = SimTime(3);
        let c = Party::Client(1);
        let i = Instrument::HicpZc(Tenor::years(10).unwrap());
        let next = e.open(c, i, Side::Buy, 25, t, SimTime(9), vec![c], Bp8(1965));
        assert!(next != id && e.get(next).is_some());
    }

    #[test]
    fn no_trade_and_closed_rules() {
        let (mut e, id) = engine(Side::Buy, 1960);
        e.quote(id, Party::Player, Bp8(1962), SimTime(1)).unwrap();
        assert_eq!(
            e.quote(id, Party::Client(9), Bp8(1950), SimTime(1)),
            Err(VenueError::NotInPanel(id))
        );
        e.pass(id, Party::Dealer(1), SimTime(2)).unwrap();
        assert_eq!(
            e.quote(id, Party::Dealer(1), Bp8(1950), SimTime(3)),
            Err(VenueError::RfqClosed(id))
        );
        assert_eq!(
            e.quote(id, Party::Player, Bp8(1950), SimTime(30_000)),
            Err(VenueError::RfqClosed(id))
        );
        let out = e.settle_due(SimTime(30_000));
        assert!(matches!(out[0], RfqOutcome::NoTrade { .. }));
        assert_eq!(
            e.quote(id, Party::Player, Bp8(1950), SimTime(1)),
            Err(VenueError::UnknownRfq(id))
        );
    }
}
