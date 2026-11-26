//! The broker's board: interests shown anonymously and as indications, outside the auctions.
//!
//! Only the player shows some (D): the dealers answer, each once per axe, by a check at its
//! price, or by asking for a price when it has none. The owner has the last word. An axe
//! whose owner does not deal on an enquiry is taken down, and not shown again for a while, so
//! that it does not serve to find out who needs what. Board events are not orders: nothing of
//! it is on the screen. Conventions (D): reference/assumptions.md ("Axes").

use std::collections::BTreeMap;

use infl_agents::{AxeSeen, MarketView};
use infl_core::{
    AxeEnd, Bp8, EnquiryEnd, Event, Instrument, PLATFORM_MIN_MM, Party, Side, SimTime,
};
use infl_market::MarketDataSource;
use infl_risk::{TradeRole, TradeVenue};

use crate::{Leg, Sim};

/// An axe stays on the board this long.
const AXE_LIFE: i64 = 30 * SimTime::MINUTE;
/// And is not shown again this long after its owner did not deal.
const AXE_AGAIN: i64 = 5 * SimTime::MINUTE;
/// Time to answer an enquiry.
const ENQUIRY_MS: i64 = 30 * SimTime::SECOND;

#[derive(Clone, Debug)]
struct Axe {
    id: u64,
    by: Party,
    instr: Instrument,
    side: Side,
    size_mm: i64,
    px: Option<Bp8>,
    until: SimTime,
}

#[derive(Clone, Copy, Debug)]
struct Enquiry {
    id: u64,
    axe_id: u64,
    by: Party,
    size_mm: i64,
    px: Option<Bp8>,
    deadline: SimTime,
}

/// The board.
#[derive(Clone, Debug, Default)]
pub(crate) struct AxeBoard {
    axes: Vec<Axe>,
    /// At most one per axe.
    enquiries: Vec<Enquiry>,
    next_axe_id: u64,
    next_enquiry_id: u64,
    /// Not again before, by owner and instrument.
    again_at: BTreeMap<(Party, Instrument), SimTime>,
}

impl AxeBoard {
    pub(crate) fn is_empty(&self) -> bool {
        self.axes.is_empty()
    }

    fn axe(&self, id: u64) -> Option<&Axe> {
        self.axes.iter().find(|a| a.id == id)
    }
}

/// An axe on the board as the player sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AxeView {
    pub id: u64,
    pub instr: Instrument,
    pub side: Side,
    pub size_mm: i64,
    pub px: Option<Bp8>,
    pub until: SimTime,
    pub mine: bool,
}

/// An enquiry on an axe of the player, who is not told whose it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnquiryView {
    pub id: u64,
    pub axe_id: u64,
    pub instr: Instrument,
    /// What the player would do.
    pub side: Side,
    pub size_mm: i64,
    /// Its price, or none: the player is asked for one.
    pub px: Option<Bp8>,
    pub deadline: SimTime,
}

impl<S: MarketDataSource> Sim<S> {
    /// The board, oldest first.
    pub fn axes(&self) -> Vec<AxeView> {
        let view = |a: &Axe| AxeView {
            id: a.id,
            instr: a.instr,
            side: a.side,
            size_mm: a.size_mm,
            px: a.px,
            until: a.until,
            mine: a.by == Party::Player,
        };
        self.platforms.board.axes.iter().map(view).collect()
    }

    /// The enquiries that wait for the player.
    pub fn player_enquiries(&self) -> Vec<EnquiryView> {
        let board = &self.platforms.board;
        let view = |e: &Enquiry| {
            let a = board.axe(e.axe_id).filter(|a| a.by == Party::Player)?;
            Some(EnquiryView {
                id: e.id,
                axe_id: a.id,
                instr: a.instr,
                side: a.side,
                size_mm: e.size_mm,
                px: e.px,
                deadline: e.deadline,
            })
        };
        board.enquiries.iter().filter_map(view).collect()
    }

    /// The axes of others without an open enquiry.
    pub(crate) fn axes_seen(&self, who: Party) -> Vec<AxeSeen> {
        let board = &self.platforms.board;
        let free = |a: &&Axe| a.by != who && board.enquiries.iter().all(|e| e.axe_id != a.id);
        let seen = |a: &Axe| AxeSeen {
            id: a.id,
            instr: a.instr,
            side: a.side,
            size_mm: a.size_mm,
            px: a.px,
        };
        board.axes.iter().filter(free).map(seen).collect()
    }

    /// Ends what is too old, or not answered.
    pub(crate) fn axe_clock(&mut self) {
        let t = self.t;
        let due = |e: &&Enquiry| e.deadline <= t;
        let late: Vec<Enquiry> = self
            .platforms
            .board
            .enquiries
            .iter()
            .filter(due)
            .copied()
            .collect();
        for e in late {
            self.end_enquiry(e.id, EnquiryEnd::NoAnswer);
            self.end_axe(e.axe_id, AxeEnd::NotFirm);
        }
        let print = self.in_print_window();
        let gone = |a: &&Axe| print || a.until <= t;
        let board = &self.platforms.board;
        let ids: Vec<u64> = board.axes.iter().filter(gone).map(|a| a.id).collect();
        let why = if print {
            AxeEnd::Print
        } else {
            AxeEnd::Expired
        };
        for id in ids {
            self.end_axe(id, why);
        }
    }

    fn end_enquiry(&mut self, enquiry_id: u64, end: EnquiryEnd) {
        let enquiries = &mut self.platforms.board.enquiries;
        enquiries.retain(|e| e.id != enquiry_id);
        self.emit(Event::AxeEnquiryClose { enquiry_id, end });
    }

    fn end_axe(&mut self, axe_id: u64, end: AxeEnd) {
        let board = &mut self.platforms.board;
        let Some(k) = board.axes.iter().position(|a| a.id == axe_id) else {
            return;
        };
        let axe = board.axes.remove(k);
        if end == AxeEnd::NotFirm {
            let again = self.t.plus(AXE_AGAIN);
            board.again_at.insert((axe.by, axe.instr), again);
        }
        let open = board.enquiries.iter().find(|e| e.axe_id == axe_id);
        if let Some(id) = open.map(|e| e.id) {
            self.end_enquiry(id, EnquiryEnd::Moot);
        }
        self.emit(Event::AxeClose { axe_id, end });
    }

    /// Its owner is stopped out.
    pub(crate) fn take_down_axes(&mut self, by: Party) {
        let board = &self.platforms.board;
        let own = board.axes.iter().filter(|a| a.by == by);
        let ids: Vec<u64> = own.map(|a| a.id).collect();
        for id in ids {
            self.end_axe(id, AxeEnd::StoppedOut);
        }
    }

    /// A dealer asks about an axe.
    pub(crate) fn enquire(&mut self, by: Party, axe_id: u64, size_mm: i64, px: Option<Bp8>) {
        let board = &mut self.platforms.board;
        let free = board.enquiries.iter().all(|e| e.axe_id != axe_id);
        let axe = board.axes.iter().find(|a| a.id == axe_id && a.by != by);
        let Some(axe) = axe.filter(|a| free && a.px == px) else {
            return;
        };
        let enquiry = Enquiry {
            id: board.next_enquiry_id + 1,
            axe_id,
            by,
            size_mm: size_mm.min(axe.size_mm),
            px,
            deadline: self.t.plus(ENQUIRY_MS),
        };
        board.next_enquiry_id = enquiry.id;
        board.enquiries.push(enquiry);
        self.emit(Event::AxeEnquiry {
            enquiry_id: enquiry.id,
            axe_id,
            by,
            size_mm: enquiry.size_mm,
            px,
            deadline: enquiry.deadline,
        });
    }

    // ---------- the player's ----------

    pub(crate) fn player_axe(
        &mut self,
        instr: Instrument,
        side: Side,
        size_mm: i64,
        px: Option<Bp8>,
    ) -> Result<(), String> {
        let me = Party::Player;
        if !self.platforms.on {
            return Err("no board in this session".into());
        }
        if self.pillar_of(instr).is_none() {
            return Err(format!("{instr} is not traded"));
        }
        if size_mm < PLATFORM_MIN_MM {
            return Err(format!("at least {PLATFORM_MIN_MM}mm on the board"));
        }
        if self.in_print_window() {
            return Err("no axe around a print".into());
        }
        let board = &self.platforms.board;
        let own = |a: &&Axe| a.by == me && a.instr == instr;
        if let Some(a) = board.axes.iter().find(own) {
            return Err(format!(
                "you show axe #{} in {instr}: axe off {}",
                a.id, a.id
            ));
        }
        let again = board.again_at.get(&(me, instr));
        if let Some(at) = again.filter(|at| self.t < **at) {
            return Err(format!(
                "you did not deal on an axe in {instr}: again at {at}"
            ));
        }
        let pending = self.pending_mm(instr, side, None, false);
        self.reduce_only(instr, side, size_mm, pending)?;
        if let Some(px) = px {
            self.check_limit(me, instr, side, px)?;
        }
        let axe = Axe {
            id: self.platforms.board.next_axe_id + 1,
            by: me,
            instr,
            side,
            size_mm,
            px,
            until: self.t.plus(AXE_LIFE),
        };
        self.emit(Event::AxePost {
            axe_id: axe.id,
            by: me,
            instr,
            side,
            size_mm,
            px,
        });
        self.platforms.board.next_axe_id = axe.id;
        self.platforms.board.axes.push(axe);
        Ok(())
    }

    /// Takes one's axe down. With an enquiry open that is a pass.
    pub(crate) fn player_axe_off(&mut self, axe_id: u64) -> Result<(), String> {
        let board = &self.platforms.board;
        let own = board.axe(axe_id).filter(|a| a.by == Party::Player);
        own.ok_or_else(|| format!("you have no axe #{axe_id}"))?;
        let open = board.enquiries.iter().find(|e| e.axe_id == axe_id);
        match open.map(|e| e.id) {
            Some(id) => self.player_axe_pass(id),
            None => {
                self.end_axe(axe_id, AxeEnd::Withdrawn);
                Ok(())
            }
        }
    }

    /// The open enquiry of that number on an axe of the player.
    fn enquiry(&self, id: u64) -> Result<(Enquiry, Axe), String> {
        let board = &self.platforms.board;
        let e = board.enquiries.iter().find(|e| e.id == id);
        let found = e.and_then(|e| Some((*e, board.axe(e.axe_id)?.clone())));
        found
            .filter(|(_, a)| a.by == Party::Player)
            .ok_or_else(|| format!("no open enquiry #{id} for you"))
    }

    pub(crate) fn player_axe_pass(&mut self, id: u64) -> Result<(), String> {
        let (e, _) = self.enquiry(id)?;
        self.end_enquiry(e.id, EnquiryEnd::Passed);
        self.end_axe(e.axe_id, AxeEnd::NotFirm);
        Ok(())
    }

    pub(crate) fn player_axe_deal(&mut self, id: u64) -> Result<(), String> {
        let (e, axe) = self.enquiry(id)?;
        let Some(px) = e.px else {
            return Err(format!("you are asked for a price: axe quote {id} <price>"));
        };
        self.check_axe_trade(&axe, e.size_mm, px)?;
        self.axe_trade(e, axe, px);
        Ok(())
    }

    /// The player's price, taken or not at once.
    pub(crate) fn player_axe_quote(&mut self, id: u64, px: Bp8) -> Result<(), String> {
        let (e, axe) = self.enquiry(id)?;
        if e.px.is_some() {
            return Err(format!("enquiry #{id} is at your price: axe deal {id}"));
        }
        self.check_axe_trade(&axe, e.size_mm, px)?;
        let side = axe.side.opposite();
        let (fair, best) = self.view_parts();
        let (lines, spreads) = (self.seen_lines(), self.spreads());
        let view = MarketView {
            t: self.t,
            pillars: self.market.pillars(),
            fair_bp: &fair,
            open_bp: &self.open_bp,
            best: &best,
            pv01: &self.pv01,
            brent: self.market.brent(),
            auction: self.auction_seen(&lines),
            spreads: &spreads,
        };
        let agents = &self.agents;
        if agents.takes_quote(e.by, &view, axe.instr, side, px, e.size_mm) {
            self.axe_trade(e, axe, px);
        } else {
            self.end_enquiry(e.id, EnquiryEnd::Away);
            self.end_axe(axe.id, AxeEnd::NotFirm);
        }
        Ok(())
    }

    fn check_axe_trade(&self, axe: &Axe, size_mm: i64, px: Bp8) -> Result<(), String> {
        let (instr, side) = (axe.instr, axe.side);
        let pending = self.pending_mm(instr, side, None, false);
        self.reduce_only(instr, side, size_mm, pending)?;
        self.check_limit(axe.by, instr, side, px)
    }

    /// Done with whoever asked: it is the aggressor, so its risk only changes hands.
    fn axe_trade(&mut self, e: Enquiry, axe: Axe, px: Bp8) {
        let Some(pillar) = self.pillar_of(axe.instr) else {
            return;
        };
        let pre = self.pre_trade(axe.instr, pillar);
        self.next_trade_id += 1;
        let trade_id = self.next_trade_id;
        let (buyer, seller) = match axe.side {
            Side::Buy => (axe.by, e.by),
            Side::Sell => (e.by, axe.by),
        };
        self.emit(Event::AxeTrade {
            trade_id,
            enquiry_id: e.id,
            instr: axe.instr,
            buyer,
            seller,
            px,
            size_mm: e.size_mm,
        });
        let leg = Leg {
            instr: axe.instr,
            pillar,
            side: axe.side.opposite(),
            px,
            size_mm: e.size_mm,
            venue: TradeVenue::Idb(trade_id),
            roles: [TradeRole::IdbAggressive, TradeRole::IdbPassive],
            pre,
        };
        let flow_mm = self.book_fill(e.by, axe.by, leg);
        self.add_flow(pillar, flow_mm);
        self.end_enquiry(e.id, EnquiryEnd::Dealt);
        let left = axe.size_mm - e.size_mm;
        if left < PLATFORM_MIN_MM {
            self.end_axe(axe.id, AxeEnd::Done);
        } else if let Some(a) = self
            .platforms
            .board
            .axes
            .iter_mut()
            .find(|a| a.id == axe.id)
        {
            a.size_mm = left;
        }
    }
}
