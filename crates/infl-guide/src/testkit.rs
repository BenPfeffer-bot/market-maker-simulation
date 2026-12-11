//! A desk made by hand for the tests.

use std::collections::BTreeMap;

use infl_core::{Bp8, Event, EventRecord, Instrument, Party, Side, SimTime, Tenor};
use infl_risk::{Book, Limits, LimitsConfig, Pv01Table, TradeRecord, TradeRole, TradeVenue};

use crate::view::{Day, DeskView, PlatformPlan, Resting, Target, Ticket};

pub fn y(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

pub fn at(h: i64, m: i64) -> SimTime {
    SimTime::from_hms(h, m, 0)
}

pub fn rec(t: SimTime, event: Event) -> EventRecord {
    EventRecord { seq: 0, t, event }
}

pub fn resting(on: Target, side: Side) -> Resting {
    Resting {
        on,
        side,
        px: Bp8(1676),
    }
}

/// An RFQ of a pension fund; `side` is the player's.
pub fn ticket(id: u64, instr: Instrument, side: Side, deadline: SimTime) -> Ticket {
    Ticket {
        id,
        client: "LDI pension fund".into(),
        instr,
        side,
        deadline,
    }
}

/// A print at 11:00, platforms at 08:45 and 14:00.
pub fn day() -> Day {
    Day {
        start: at(7, 0),
        end: at(18, 30),
        prints: vec![at(11, 0)],
        auctions: vec![(at(8, 45), at(8, 50)), (at(14, 0), at(14, 5))],
        platforms: [(1, 8, 45), (2, 14, 0)]
            .map(|(id, h, m)| plan(id, at(h, m)))
            .to_vec(),
        spreads: true,
        flies: true,
        frcpi: true,
        bonds: true,
        brokers: false,
        banks: false,
        macro_prints: false,
        scenario: String::new(),
    }
}

fn plan(id: u64, opens: SimTime) -> PlatformPlan {
    PlatformPlan {
        id,
        invites: opens.plus(-5 * SimTime::MINUTE),
        opens,
        closes: opens.plus(5 * SimTime::MINUTE),
        line: y(10).into(),
    }
}

/// 100 EUR/bp per mm and year of tenor: 1k per mm in the 10y.
pub struct Desk {
    pub t: SimTime,
    pub book: Book,
    pub limits: Limits,
    pub pnl: f64,
    pub orders: Vec<Resting>,
    pub rfqs: Vec<Ticket>,
    pub auction_open: bool,
    pub dark: bool,
    pub invited: bool,
    pub joined: bool,
    pub axes: usize,
    pub at_brokers: usize,
    pub over: bool,
    pub touch: BTreeMap<Instrument, (Bp8, Bp8)>,
    pub spreads: BTreeMap<infl_core::SpreadId, (Bp8, Bp8)>,
    pub bonds_held: BTreeMap<infl_core::BondId, (String, i64)>,
    seq: u64,
}

impl Desk {
    pub fn new() -> Self {
        let years = [1, 2, 5, 7, 10, 20, 30];
        let pv01 = years
            .iter()
            .map(|n| (Tenor::years(*n).unwrap(), f64::from(*n) * 100.0))
            .collect();
        Self {
            t: at(9, 0),
            book: Book::new(Pv01Table::from_map(pv01)),
            limits: Limits::new(LimitsConfig::default()),
            pnl: 0.0,
            orders: Vec::new(),
            rfqs: Vec::new(),
            auction_open: false,
            dark: false,
            invited: false,
            joined: false,
            axes: 0,
            at_brokers: 0,
            over: false,
            // 209 / 210: a mid of 209.5 bp and a half width of 0.5.
            touch: years
                .iter()
                .map(|n| (y(*n), (Bp8(1672), Bp8(1680))))
                .collect(),
            spreads: BTreeMap::new(),
            bonds_held: BTreeMap::new(),
            seq: 0,
        }
    }

    /// A trade at `bp` with a mid at 209.5.
    pub fn trade(&mut self, instr: Instrument, side: Side, size_mm: i64, bp: f64, role: TradeRole) {
        self.seq += 1;
        let venue = match role {
            TradeRole::Rfq => TradeVenue::Rfq(self.seq),
            TradeRole::IdbAggressive | TradeRole::IdbPassive => TradeVenue::Idb(self.seq),
            TradeRole::Auction => TradeVenue::Auction(self.seq),
            TradeRole::SpreadAggressive | TradeRole::SpreadPassive => TradeVenue::Spread(self.seq),
        };
        self.book.add_trade(TradeRecord {
            t: self.t,
            instr,
            side,
            px: Bp8((bp * 8.0) as i64),
            size_mm,
            counterparty: Party::Dealer(1),
            venue,
            role,
            mid_bp: 209.5,
            fair_bp: f64::NAN, // hidden: nothing may read it
            mid_is_fair: false,
            order_seq: self.seq,
            impact_dv01: 0.0,
        });
    }

    pub fn take(&mut self, instr: Instrument, side: Side, size_mm: i64) {
        let bp = 209.5 + side.sign() as f64 * 0.5;
        self.trade(instr, side, size_mm, bp, TradeRole::IdbAggressive);
    }

    pub fn stop_out(&mut self) {
        self.limits.evaluate(&[0.0; 6], 0.0, -1e9);
    }

    pub fn view(&self) -> DeskView<'_> {
        DeskView {
            t: self.t,
            over: self.over,
            book: &self.book,
            limits: &self.limits,
            pnl: self.pnl,
            orders: self.orders.clone(),
            rfqs: self.rfqs.clone(),
            auction_open: self.auction_open,
            auction_lines: [5, 10].map(y).to_vec(),
            dark: self.dark,
            invited: self.invited,
            joined: self.joined,
            axes: self.axes,
            at_brokers: self.at_brokers,
            touch: self.touch.clone(),
            spreads: self.spreads.clone(),
            flies: BTreeMap::new(),
            fr: BTreeMap::new(),
            bonds: BTreeMap::new(),
            bonds_held: self.bonds_held.clone(),
        }
    }
}
