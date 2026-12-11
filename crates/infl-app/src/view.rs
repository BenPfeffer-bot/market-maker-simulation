//! Desk view model: what the panels show, folded from the event stream.
//!
//! Live market state (books, positions, PnL) is read straight from the `Sim` getters;
//! this model only keeps what exists solely as events (RFQ lifecycle, squawk, HoD
//! chat, macro, Brent history, limit states). It is UI state and never feeds the sim.

use std::collections::{BTreeMap, VecDeque};

use infl_core::{
    BondBook, BondId, Bp8, DriverId, Event, EventRecord, Instrument, MacroPrint, Party, Side,
    SimTime,
};
use infl_sim::PlatformTape;
use infl_sim::debrief::{Product, humanise};

use crate::activity::Activity;
use crate::brokers::BrokerLog;
use crate::price::spread_px;

/// Squawk lines kept.
pub const SQUAWK_CAP: usize = 300;
/// Brent points kept for the chart: 24 h of the feed's 5 s ticks.
pub const BRENT_CAP: usize = 17_280;
/// IDB prints kept.
pub const TAPE_CAP: usize = 300;
/// PnL samples kept (10 s sampling: a full session is ~3 500).
pub const PNL_CAP: usize = 4_000;

/// Outcome of an RFQ as the player is allowed to see it (PLAN.md Q12: the winner sees
/// the cover; losers only learn that it was done away).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RfqStatus {
    Open,
    Passed,
    Won {
        px: Bp8,
        cover: Option<Bp8>,
    },
    DoneAway,
    NoTrade,
    /// The client cancelled it when a print came out.
    Cancelled,
}

/// One row of the RFQ blotter (RFQs sent to the player only).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RfqRow {
    pub id: u64,
    pub t: SimTime,
    pub client: Party,
    pub instr: Instrument,
    /// The client's side (Buy = the client buys inflation, you sell).
    pub client_side: Side,
    pub size_mm: i64,
    pub deadline: SimTime,
    pub dealers_in_comp: usize,
    pub my_quote: Option<Bp8>,
    pub status: RfqStatus,
}

impl RfqRow {
    /// Seconds left to answer at `now` (0 once expired or answered).
    pub fn seconds_left(&self, now: SimTime) -> i64 {
        if self.status != RfqStatus::Open {
            return 0;
        }
        ((self.deadline.0 - now.0) / SimTime::SECOND).max(0)
    }
}

/// Kind of a squawk line, used for colouring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SquawkKind {
    Market,
    Mine,
    Error,
    Info,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SquawkLine {
    pub t: SimTime,
    pub kind: SquawkKind,
    pub text: String,
    /// Of a package of the player: shown on demand.
    pub legs: Option<PackageLegs>,
}

/// The legs of a package, in words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageLegs {
    pub trade_id: u64,
    pub text: String,
}

/// A calendar entry: scheduled, then filled in when released.
#[derive(Clone, Debug, PartialEq)]
pub struct CalendarRow {
    pub t: SimTime,
    pub print: MacroPrint,
    pub released: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HodLine {
    pub t: SimTime,
    pub text: String,
    pub acked: bool,
}

/// A trade as seen on the screen, outright or package.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TapeTrade {
    pub t: SimTime,
    pub what: Product,
    pub aggressor_side: Side,
    pub px: Bp8,
    pub size_mm: i64,
    pub mine: bool,
}

/// An auction trade as the desk may see it: the parties are dropped, except which way the
/// player traded. Counterparties stay anonymous until the debrief.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AuctionPrint {
    instr: Instrument,
    px: Bp8,
    size_mm: i64,
    /// The player's side, if it is theirs.
    mine: Option<Side>,
}

impl AuctionPrint {
    /// The only place of the desk that reads the parties of an auction trade.
    pub(crate) fn of(e: &Event) -> Option<Self> {
        let Event::AuctionTrade {
            instr,
            buyer,
            seller,
            px,
            size_mm,
            ..
        } = e
        else {
            return None;
        };
        let mine = match (buyer, seller) {
            (Party::Player, _) => Some(Side::Buy),
            (_, Party::Player) => Some(Side::Sell),
            _ => None,
        };
        Some(Self {
            instr: *instr,
            px: *px,
            size_mm: *size_mm,
            mine,
        })
    }

    /// Its line in the activity log, and whether it is the player's.
    pub(crate) fn text(&self) -> (String, bool) {
        let (_, text) = self.squawk();
        let text = text.strip_prefix("auction ").unwrap_or(&text).to_string();
        (text, self.mine.is_some())
    }

    fn squawk(&self) -> (SquawkKind, String) {
        let Self {
            instr,
            px,
            size_mm,
            mine,
        } = self;
        match mine {
            Some(side) => (
                SquawkKind::Mine,
                format!("auction {instr} DONE with you: {side} {size_mm} at {px}"),
            ),
            None => (
                SquawkKind::Market,
                format!("auction {instr} {px} {size_mm}"),
            ),
        }
    }
}

/// A package, spread or fly, as the desk may see it: the parties are dropped, except the
/// player's side. The legs are kept for the player's own only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PackagePrint {
    trade_id: u64,
    what: Product,
    aggressor_side: Side,
    px: Bp8,
    size_mm: i64,
    /// (EUR mm, price) of each leg, shortest first.
    legs: Vec<(i64, Bp8)>,
    /// The player's side, if it is theirs.
    mine: Option<Side>,
}

impl PackagePrint {
    /// The only place of the desk that reads the parties of a package.
    pub(crate) fn of(e: &Event) -> Option<Self> {
        let (trade_id, what, aggressor, aggressor_side, passive, px, size_mm, legs) = match e {
            Event::SpreadTrade {
                trade_id,
                spread,
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                short_mm,
                short_px,
                long_px,
                ..
            } => (
                trade_id,
                Product::Spread(*spread),
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                vec![(*short_mm, *short_px), (*size_mm, *long_px)],
            ),
            Event::FlyTrade {
                trade_id,
                fly,
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                short_mm,
                long_mm,
                short_px,
                belly_px,
                long_px,
                ..
            } => (
                trade_id,
                Product::Fly(*fly),
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                vec![
                    (*short_mm, *short_px),
                    (*size_mm, *belly_px),
                    (*long_mm, *long_px),
                ],
            ),
            _ => return None,
        };
        let mine = match (aggressor, passive) {
            (Party::Player, _) => Some(*aggressor_side),
            (_, Party::Player) => Some(aggressor_side.opposite()),
            _ => None,
        };
        Some(Self {
            trade_id: *trade_id,
            what,
            aggressor_side: *aggressor_side,
            px: *px,
            size_mm: *size_mm,
            legs,
            mine,
        })
    }

    fn tape(&self, t: SimTime) -> TapeTrade {
        TapeTrade {
            t,
            what: self.what,
            aggressor_side: self.aggressor_side,
            px: self.px,
            size_mm: self.size_mm,
            mine: self.mine.is_some(),
        }
    }

    /// Its line in the activity log, and whether it is the player's.
    pub(crate) fn text(&self) -> (String, bool) {
        let line = self.squawk(SimTime(0));
        (line.text, self.mine.is_some())
    }

    fn squawk(&self, t: SimTime) -> SquawkLine {
        let Self { what, size_mm, .. } = self;
        let px = spread_px(self.px);
        let Some(side) = self.mine else {
            let word = tape_word(self.aggressor_side);
            return SquawkLine {
                t,
                kind: SquawkKind::Market,
                text: format!("{what} {word} at {px}, {size_mm}"),
                legs: None,
            };
        };
        let instruments = match what {
            Product::Spread(s) => s.legs(side).to_vec(),
            Product::Fly(f) => f.legs(side).to_vec(),
            Product::Outright(_) => unreachable!("a package is a spread or a fly"),
        };
        let legs = instruments.iter().zip(&self.legs);
        let legs = legs.map(|((instr, side), (mm, px))| format!("{side} {mm} {instr} at {px}"));
        SquawkLine {
            t,
            kind: SquawkKind::Mine,
            text: format!("{what} DONE with you: {side} {size_mm} at {px}"),
            legs: Some(PackageLegs {
                trade_id: self.trade_id,
                text: legs.collect::<Vec<_>>().join(", "),
            }),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DeskView {
    /// IDB tape, outrights and spreads, newest last.
    pub tape: VecDeque<TapeTrade>,
    pub rfqs: BTreeMap<u64, RfqRow>,
    pub squawk: VecDeque<SquawkLine>,
    pub hod: Vec<HodLine>,
    pub calendar: Vec<CalendarRow>,
    pub headlines: Vec<(SimTime, String)>,
    /// All of it in one list.
    pub activity: Activity,
    /// The talks with the brokers.
    pub brokers: BrokerLog,
    pub brent: VecDeque<(SimTime, f64)>,
    /// First Brent value of the session, for the day's change.
    pub brent_open: Option<f64>,
    /// Low and high of the session so far.
    pub brent_range: Option<(f64, f64)>,
    /// (time, PnL) sampled by the session for the PnL sparkline.
    pub pnl: VecDeque<(SimTime, f64)>,
    /// When the last macro print came out.
    last_print: Option<SimTime>,
    /// Reads the events of the platforms and of the board.
    pub(crate) platforms: PlatformTape,
    /// The player's bond trades, oldest first: they are not in the swap book.
    pub bond_fills: Vec<BondFill>,
}

/// A bond trade of the player: a linker at its real yield, or a cash breakeven, in bp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BondFill {
    pub t: SimTime,
    /// The linker (of a breakeven, its linker).
    pub bond: BondId,
    pub book: BondBook,
    /// The player's side of the bond.
    pub side: Side,
    pub px: Bp8,
    /// EUR mm of face of the linker.
    pub size_mm: i64,
    /// The player took the price.
    pub took: bool,
}

impl BondFill {
    /// The player's fill in a bond event, if any.
    pub fn of(t: SimTime, e: &Event) -> Option<Self> {
        let (bond, book, aggressor, aggressor_side, passive, px, size_mm) = match e {
            Event::BondTrade {
                aggressor,
                aggressor_side,
                passive,
                leg,
                ..
            } => (
                leg.bond,
                BondBook::Linker,
                aggressor,
                aggressor_side,
                passive,
                leg.yield_px,
                leg.face_mm,
            ),
            Event::BreakevenTrade {
                linker,
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                ..
            } => (
                *linker,
                BondBook::Breakeven,
                aggressor,
                aggressor_side,
                passive,
                *px,
                *size_mm,
            ),
            Event::IotaTrade {
                linker,
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                ..
            } => (
                *linker,
                BondBook::Iota,
                aggressor,
                aggressor_side,
                passive,
                *px,
                *size_mm,
            ),
            _ => return None,
        };
        let (side, took) = match (aggressor, passive) {
            (Party::Player, _) => (*aggressor_side, true),
            (_, Party::Player) => (aggressor_side.opposite(), false),
            _ => return None,
        };
        Some(Self {
            t,
            bond,
            book,
            side,
            px,
            size_mm,
            took,
        })
    }

    /// Its line, as the command bar names it: `DBRI33`, `OATEI29BE`.
    pub fn line(&self, sim: &infl_sim::Sim<infl_data::ReplaySource>) -> crate::lines::Line {
        let code = sim.bond_code(self.bond).unwrap_or("?").to_owned();
        crate::lines::Line::Bond {
            code,
            book: self.book,
        }
    }

    /// What the broker says of it.
    pub fn squawk(&self, sim: &infl_sim::Sim<infl_data::ReplaySource>) -> String {
        let (line, side, mm) = (self.line(sim), self.side, self.size_mm);
        format!(
            "{line} DONE with you: {side} {mm} at {} bp",
            spread_px(self.px)
        )
    }
}

/// Tape wording for a trade (CONTEXT.md: an offer is lifted, a bid is hit).
pub fn tape_word(aggressor_side: Side) -> &'static str {
    match aggressor_side {
        Side::Buy => "lifted",
        Side::Sell => "hit",
    }
}

/// Appends `x`, dropping the oldest entry beyond `cap`.
fn push_capped<T>(q: &mut VecDeque<T>, x: T, cap: usize) {
    q.push_back(x);
    while q.len() > cap {
        q.pop_front();
    }
}

impl DeskView {
    /// `calendar`: scheduled prints of the scenario.
    pub fn new(calendar: impl IntoIterator<Item = (SimTime, MacroPrint)>) -> Self {
        let mut calendar: Vec<CalendarRow> = calendar
            .into_iter()
            .map(|(t, print)| CalendarRow {
                t,
                print,
                released: false,
            })
            .collect();
        calendar.sort_by_key(|c| c.t);
        Self {
            calendar,
            ..Self::default()
        }
    }

    pub fn say(&mut self, t: SimTime, kind: SquawkKind, text: impl Into<String>) {
        let line = SquawkLine {
            t,
            kind,
            text: text.into(),
            legs: None,
        };
        self.push_squawk(line);
    }

    fn push_squawk(&mut self, line: SquawkLine) {
        push_capped(&mut self.squawk, line, SQUAWK_CAP);
    }

    pub fn last_brent(&self) -> Option<f64> {
        self.brent.back().map(|(_, v)| *v)
    }

    pub fn unacked_hod(&self) -> usize {
        self.hod.iter().filter(|h| !h.acked).count()
    }

    pub fn ack_hod(&mut self) {
        for h in &mut self.hod {
            h.acked = true;
        }
    }

    pub fn push_pnl(&mut self, t: SimTime, pnl: f64) {
        push_capped(&mut self.pnl, (t, pnl), PNL_CAP);
    }

    /// Folds one event in.
    pub fn apply(&mut self, r: &EventRecord) {
        self.fold(r);
        // After, so that it knows of the RFQ.
        self.activity.apply(r, &self.rfqs);
        if let Some(l) = self.platforms.read(&r.event) {
            let kind = if l.mine {
                SquawkKind::Mine
            } else {
                SquawkKind::Market
            };
            self.say(r.t, kind, l.text.clone());
            self.activity.platform(r, l);
        }
        if let Some(m) = self.brokers.apply(r) {
            self.say(r.t, m.squawk(), m.full_text());
            self.activity.broker(&m);
        }
        for m in self.brokers.overhear(r) {
            self.say(r.t, m.squawk(), m.full_text());
        }
    }

    fn fold(&mut self, r: &EventRecord) {
        let t = r.t;
        match &r.event {
            Event::DriverTick {
                driver: DriverId::Brent,
                value,
            } => {
                self.brent_open.get_or_insert(*value);
                let (lo, hi) = self.brent_range.unwrap_or((*value, *value));
                self.brent_range = Some((lo.min(*value), hi.max(*value)));
                push_capped(&mut self.brent, (t, *value), BRENT_CAP);
            }
            Event::MacroRelease(p) => {
                self.last_print = Some(t);
                if let Some(c) = self
                    .calendar
                    .iter_mut()
                    .find(|c| c.print.id == p.id && !c.released)
                {
                    c.print = p.clone();
                    c.released = true;
                } else {
                    self.calendar.push(CalendarRow {
                        t,
                        print: p.clone(),
                        released: true,
                    });
                }
                self.say(t, SquawkKind::Info, p.summary());
            }
            Event::Headline(h) => self.headlines.push((t, h.text.clone())),
            Event::RfqIn {
                rfq_id,
                client,
                instr,
                client_side,
                size_mm,
                deadline,
                panel,
            } if panel.contains(&Party::Player) => {
                self.rfqs.insert(
                    *rfq_id,
                    RfqRow {
                        id: *rfq_id,
                        t,
                        client: *client,
                        instr: *instr,
                        client_side: *client_side,
                        size_mm: *size_mm,
                        deadline: *deadline,
                        dealers_in_comp: panel.len().saturating_sub(1),
                        my_quote: None,
                        status: RfqStatus::Open,
                    },
                );
            }
            Event::RfqQuote {
                rfq_id,
                by: Party::Player,
                px,
            } => {
                if let Some(row) = self.rfqs.get_mut(rfq_id) {
                    row.my_quote = Some(*px);
                }
            }
            Event::RfqWithdrawn {
                rfq_id,
                by: Party::Player,
            } => {
                if let Some(row) = self.rfqs.get_mut(rfq_id) {
                    row.my_quote = None;
                    let line = format!("RFQ #{rfq_id} {}: your quote is withdrawn", row.instr);
                    self.say(t, SquawkKind::Info, line);
                }
            }
            Event::RfqPass {
                rfq_id,
                by: Party::Player,
            } => {
                if let Some(row) = self.rfqs.get_mut(rfq_id) {
                    row.status = RfqStatus::Passed;
                }
            }
            Event::RfqDone {
                rfq_id,
                winner,
                px,
                cover,
            } => {
                if let Some(row) = self.rfqs.get_mut(rfq_id) {
                    let (status, line) = if *winner == Party::Player {
                        let cover_txt = cover.map(|c| format!(", cover {c}")).unwrap_or_default();
                        (
                            RfqStatus::Won {
                                px: *px,
                                cover: *cover,
                            },
                            format!(
                                "RFQ #{rfq_id} {} DONE with you at {px}{cover_txt}",
                                row.instr
                            ),
                        )
                    } else {
                        (
                            RfqStatus::DoneAway,
                            format!("RFQ #{rfq_id} {} done away", row.instr),
                        )
                    };
                    let kind = if matches!(status, RfqStatus::Won { .. }) {
                        SquawkKind::Mine
                    } else {
                        SquawkKind::Market
                    };
                    if row.status != RfqStatus::Passed || kind == SquawkKind::Mine {
                        row.status = status;
                    }
                    self.say(t, kind, line);
                }
            }
            Event::RfqNoTrade { rfq_id } => {
                // As in the sim: at a print the clients cancel what is open, at once.
                let cancelled = self.last_print == Some(t);
                if let Some(row) = self.rfqs.get_mut(rfq_id) {
                    let (status, what) = if cancelled {
                        (RfqStatus::Cancelled, "cancelled by the client at the print")
                    } else {
                        (RfqStatus::NoTrade, "no trade")
                    };
                    if row.status == RfqStatus::Open {
                        row.status = status;
                    }
                    let line = format!("RFQ #{rfq_id} {} {what}", row.instr);
                    self.say(t, SquawkKind::Market, line);
                }
            }
            Event::IdbTrade {
                instr,
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                ..
            } => {
                let mine = *aggressor == Party::Player || *passive == Party::Player;
                let print = TapeTrade {
                    t,
                    what: (*instr).into(),
                    aggressor_side: *aggressor_side,
                    px: *px,
                    size_mm: *size_mm,
                    mine,
                };
                // The squawk line is the broker's call (session → announcer).
                push_capped(&mut self.tape, print, TAPE_CAP);
            }
            Event::FrTrade {
                instr,
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                ..
            } => {
                let mine = match (aggressor, passive) {
                    (Party::Player, _) => Some(*aggressor_side),
                    (_, Party::Player) => Some(aggressor_side.opposite()),
                    _ => None,
                };
                let what = Product::from(*instr);
                let print = TapeTrade {
                    t,
                    what,
                    aggressor_side: *aggressor_side,
                    px: *px,
                    size_mm: *size_mm,
                    mine: mine.is_some(),
                };
                push_capped(&mut self.tape, print, TAPE_CAP);
                // The announcer calls the HICPxT pillars only: the player hears of its own here.
                if let Some(side) = mine {
                    let px = crate::price::product_px(what, *px);
                    let text = format!("{instr} DONE with you: {side} {size_mm} at {px}");
                    self.say(t, SquawkKind::Mine, text);
                }
            }
            e @ (Event::BondTrade { .. }
            | Event::BreakevenTrade { .. }
            | Event::IotaTrade { .. }) => {
                if let Some(fill) = BondFill::of(t, e) {
                    self.bond_fills.push(fill);
                }
            }
            // A fixing or a roll is said (review C3); the grid's `yours` holds the position.
            Event::RateTrade {
                line,
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                ..
            } => {
                let mine = match (aggressor, passive) {
                    (Party::Player, _) => Some(*aggressor_side),
                    (_, Party::Player) => Some(aggressor_side.opposite()),
                    _ => None,
                };
                if let Some(side) = mine {
                    let px = infl_core::spread_px_text(*px);
                    let text = format!("{line} DONE with you: {side} {size_mm} at {px} bp");
                    self.say(t, SquawkKind::Mine, text);
                }
            }
            // shortcut: a switch is said, not listed with the bond fills (one bond a fill);
            // list it there when the panel shows packages.
            Event::SwitchTrade {
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                ..
            } => {
                let mine = match (aggressor, passive) {
                    (Party::Player, _) => Some(*aggressor_side),
                    (_, Party::Player) => Some(aggressor_side.opposite()),
                    _ => None,
                };
                if let Some(side) = mine {
                    let px = infl_core::spread_px_text(*px);
                    let text = format!("switch DONE with you: {side} {size_mm} at {px} bp");
                    self.say(t, SquawkKind::Mine, text);
                }
            }
            Event::CommandRejected { reason, .. } => {
                self.say(t, SquawkKind::Error, format!("rejected: {reason}"));
            }
            Event::HodMessage { text } => {
                self.hod.push(HodLine {
                    t,
                    text: humanise(text),
                    acked: false,
                });
            }
            Event::AuctionOpen {
                segment, closes_at, ..
            } => {
                let line = format!("auction {segment} open until {closes_at}");
                self.say(t, SquawkKind::Info, line);
            }
            e @ Event::AuctionTrade { .. } => {
                if let Some((kind, line)) = AuctionPrint::of(e).map(|p| p.squawk()) {
                    self.say(t, kind, line);
                }
            }
            e @ (Event::SpreadTrade { .. } | Event::FlyTrade { .. }) => {
                if let Some(p) = PackagePrint::of(e) {
                    push_capped(&mut self.tape, p.tape(t), TAPE_CAP);
                    self.push_squawk(p.squawk(t));
                }
            }
            Event::AuctionClose { .. } => {
                self.say(t, SquawkKind::Info, "auction closed");
            }
            Event::SessionEnd => {
                // Nobody is left to answer: what is open has not traded.
                for row in self.rfqs.values_mut() {
                    if row.status == RfqStatus::Open {
                        row.status = RfqStatus::NoTrade;
                    }
                }
                self.say(t, SquawkKind::Info, "session closed");
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::{Headline, PrintKind, Tenor};

    const T: SimTime = SimTime(10 * SimTime::HOUR);

    fn rec(event: Event) -> EventRecord {
        EventRecord {
            seq: 0,
            t: T,
            event,
        }
    }

    fn ten() -> Instrument {
        Instrument::HicpZc(Tenor::years(10).unwrap())
    }

    fn rfq_in(id: u64, panel: Vec<Party>) -> Event {
        Event::RfqIn {
            rfq_id: id,
            client: Party::Client(3),
            instr: ten(),
            client_side: Side::Buy,
            size_mm: 50,
            deadline: SimTime(T.0 + 20 * SimTime::SECOND),
            panel,
        }
    }

    fn print(actual: f64) -> MacroPrint {
        MacroPrint {
            id: "EA flash HICP".into(),
            kind: PrintKind::HicpFlashHeadline,
            actual,
            consensus: 1.7,
            prior: 1.8,
        }
    }

    #[test]
    fn rfq_lifecycle_won_shows_cover() {
        let mut v = DeskView::default();
        v.apply(&rec(rfq_in(4, vec![Party::Dealer(1), Party::Player])));
        v.apply(&rec(rfq_in(5, vec![Party::Dealer(1)])));
        assert_eq!(v.rfqs.len(), 1, "RFQs not sent to the player are hidden");
        let row = &v.rfqs[&4];
        assert_eq!(row.dealers_in_comp, 1);
        assert_eq!(row.seconds_left(T), 20);
        assert_eq!(row.seconds_left(SimTime(T.0 + 25 * SimTime::SECOND)), 0);
        v.apply(&rec(Event::RfqQuote {
            rfq_id: 4,
            by: Party::Player,
            px: Bp8(1958),
        }));
        v.apply(&rec(Event::RfqDone {
            rfq_id: 4,
            winner: Party::Player,
            px: Bp8(1958),
            cover: Some(Bp8(1960)),
        }));
        let row = &v.rfqs[&4];
        assert_eq!(row.my_quote, Some(Bp8(1958)));
        assert_eq!(
            row.status,
            RfqStatus::Won {
                px: Bp8(1958),
                cover: Some(Bp8(1960))
            }
        );
        assert_eq!(row.seconds_left(T), 0);
        assert_eq!(v.squawk.back().unwrap().kind, SquawkKind::Mine);
    }

    #[test]
    fn rfq_done_away_hides_price() {
        let mut v = DeskView::default();
        v.apply(&rec(rfq_in(4, vec![Party::Player])));
        v.apply(&rec(Event::RfqDone {
            rfq_id: 4,
            winner: Party::Dealer(2),
            px: Bp8(1958),
            cover: Some(Bp8(1960)),
        }));
        assert_eq!(v.rfqs[&4].status, RfqStatus::DoneAway);
        let line = &v.squawk.back().unwrap().text;
        assert!(
            line.contains("done away") && !line.contains("244"),
            "{line}"
        );
    }

    #[test]
    fn a_withdrawn_quote_leaves_the_rfq_open_and_unquoted() {
        let mut v = DeskView::default();
        v.apply(&rec(rfq_in(4, vec![Party::Player])));
        v.apply(&rec(Event::RfqQuote {
            rfq_id: 4,
            by: Party::Player,
            px: Bp8(1958),
        }));
        v.apply(&rec(Event::RfqWithdrawn {
            rfq_id: 4,
            by: Party::Dealer(1),
        }));
        assert_eq!(v.rfqs[&4].my_quote, Some(Bp8(1958)));
        v.apply(&rec(Event::RfqWithdrawn {
            rfq_id: 4,
            by: Party::Player,
        }));
        let row = &v.rfqs[&4];
        assert_eq!((row.my_quote, row.status.clone()), (None, RfqStatus::Open));
        let line = v.squawk.back().unwrap();
        assert!(line.text.contains("#4") && line.text.contains("withdrawn"));
        assert_eq!(line.kind, SquawkKind::Info);
    }

    #[test]
    fn an_rfq_ended_by_a_print_reads_cancelled_and_others_no_trade() {
        let end = |print_first: bool| {
            let mut v = DeskView::new([(T, print(1.9))]);
            v.apply(&rec(rfq_in(4, vec![Party::Player])));
            if print_first {
                v.apply(&rec(Event::MacroRelease(print(1.9))));
            }
            v.apply(&rec(Event::RfqNoTrade { rfq_id: 4 }));
            let line = v.squawk.back().unwrap().text.clone();
            (v.rfqs[&4].status.clone(), line)
        };
        let (status, line) = end(true);
        assert_eq!(status, RfqStatus::Cancelled);
        assert!(line.contains("cancelled by the client"), "{line}");
        let (status, line) = end(false);
        assert_eq!(status, RfqStatus::NoTrade);
        assert!(line.contains("no trade"), "{line}");
    }

    #[test]
    fn passed_rfq_stays_passed() {
        let mut v = DeskView::default();
        v.apply(&rec(rfq_in(4, vec![Party::Player])));
        v.apply(&rec(Event::RfqPass {
            rfq_id: 4,
            by: Party::Player,
        }));
        v.apply(&rec(Event::RfqNoTrade { rfq_id: 4 }));
        assert_eq!(v.rfqs[&4].status, RfqStatus::Passed);
    }

    #[test]
    fn idb_trades_go_to_the_tape_and_rejections_to_squawk() {
        let mut v = DeskView::default();
        v.apply(&rec(Event::IdbTrade {
            trade_id: 1,
            instr: ten(),
            aggressor: Party::Dealer(1),
            aggressor_side: Side::Buy,
            passive: Party::Player,
            passive_order: 9,
            px: Bp8(1960),
            size_mm: 25,
        }));
        assert!(
            v.squawk.is_empty(),
            "the broker's call is added by the session"
        );
        assert!(v.tape.back().unwrap().mine);
        assert_eq!(tape_word(Side::Buy), "lifted");
        v.apply(&rec(Event::CommandRejected {
            cmd: infl_core::Command::CancelAll,
            reason: "paused".into(),
        }));
        assert_eq!(v.squawk.back().unwrap().kind, SquawkKind::Error);
        for _ in 0..SQUAWK_CAP + 5 {
            v.say(T, SquawkKind::Info, "x");
        }
        assert_eq!(v.squawk.len(), SQUAWK_CAP);
    }

    #[test]
    fn a_release_is_announced_in_the_unit_of_its_kind() {
        let said = |p: MacroPrint| {
            let mut v = DeskView::default();
            v.apply(&rec(Event::MacroRelease(p)));
            v.squawk.back().unwrap().text.clone()
        };
        // The EA flash as it always read.
        assert_eq!(
            said(print(1.9)),
            "EA flash HICP: 1.9% vs 1.7% exp. (prior 1.8%)"
        );
        let other = |kind, actual, consensus| MacroPrint {
            id: "X".into(),
            kind,
            actual,
            consensus,
            prior: consensus,
        };
        assert_eq!(
            said(other(PrintKind::EcbRate, 25.0, 0.0)),
            "X: 25.0bp vs 0.0bp exp. (prior 0.0bp)"
        );
        assert_eq!(
            said(other(PrintKind::EiaCrudeStocks, -2.1, 1.0)),
            "X: -2.1mb vs 1.0mb exp. (prior 1.0mb)"
        );
        assert_eq!(
            said(other(PrintKind::PmiCompositeFlash, 51.2, 50.5)),
            "X: 51.2 vs 50.5 exp. (prior 50.5)"
        );
    }

    #[test]
    fn macro_calendar_fills_in_on_release() {
        let mut v = DeskView::new([(SimTime(11 * SimTime::HOUR), print(f64::NAN))]);
        assert!(!v.calendar[0].released);
        v.apply(&rec(Event::MacroRelease(print(1.9))));
        assert!(v.calendar[0].released);
        assert!((v.calendar[0].print.actual - 1.9).abs() < 1e-12);
        assert_eq!(v.calendar.len(), 1);
        v.apply(&rec(Event::Headline(Headline {
            text: "Brent spikes".into(),
            tags: vec![],
        })));
        assert_eq!(v.headlines, vec![(T, "Brent spikes".to_string())]);
    }

    #[test]
    fn brent_history_holds_a_whole_day_of_ticks() {
        // Feed ticks every 5 s; high and low come at the start of the day.
        let mut v = DeskView::default();
        let day = SimTime::DAY / (5 * SimTime::SECOND);
        for k in 0..day {
            let value = match k {
                0 => 90.0,
                1 => 70.0,
                _ => 80.0,
            };
            v.apply(&EventRecord {
                seq: 0,
                t: SimTime(k * 5 * SimTime::SECOND),
                event: Event::DriverTick {
                    driver: DriverId::Brent,
                    value,
                },
            });
        }
        assert_eq!(v.brent.len() as i64, day);
        assert_eq!(v.brent.front().unwrap().0, SimTime(0));
        let (lo, hi) = v.brent_range.unwrap();
        assert!((lo - 70.0).abs() < 1e-12 && (hi - 90.0).abs() < 1e-12);
    }

    #[test]
    fn brent_hod_and_end() {
        let mut v = DeskView::default();
        v.apply(&rec(Event::DriverTick {
            driver: DriverId::Brent,
            value: 77.7,
        }));
        assert!((v.last_brent().unwrap() - 77.7).abs() < 1e-12);
        v.apply(&rec(Event::DriverTick {
            driver: DriverId::Brent,
            value: 78.0,
        }));
        assert!((v.brent_open.unwrap() - 77.7).abs() < 1e-12);
        let (lo, hi) = v.brent_range.unwrap();
        assert!((lo - 77.7).abs() < 1e-12 && (hi - 78.0).abs() < 1e-12);
        v.apply(&rec(Event::HodMessage {
            text: "cut your front end".into(),
        }));
        assert_eq!(v.unacked_hod(), 1);
        v.ack_hod();
        assert_eq!(v.unacked_hod(), 0);
        // The journal has the limit's key, the desk its name.
        v.apply(&rec(Event::HodMessage {
            text: "dv01_30y limit breached (115%).".into(),
        }));
        assert_eq!(v.hod[1].text, "30y DV01 limit breached (115%).");
        v.apply(&rec(Event::SessionEnd));
        assert_eq!(v.squawk.back().unwrap().text, "session closed");
    }

    fn auction_trade(buyer: Party, seller: Party) -> Event {
        Event::AuctionTrade {
            session_id: 1,
            trade_id: 7,
            instr: ten(),
            buyer,
            seller,
            px: Bp8(1672),
            size_mm: 25,
        }
    }

    // 1672 eighths of a bp = 209.000 bp.
    #[test]
    fn auction_opening_tape_and_close_go_to_the_squawk() {
        let mut v = DeskView::default();
        v.apply(&rec(Event::AuctionOpen {
            session_id: 1,
            segment: infl_core::Segment::Swaps,
            mids: vec![(ten(), Bp8(1672))],
            closes_at: T.plus(5 * SimTime::MINUTE),
        }));
        v.apply(&rec(auction_trade(Party::Dealer(1), Party::Dealer(2))));
        v.apply(&rec(Event::AuctionClose { session_id: 1 }));
        let lines: Vec<_> = v.squawk.iter().map(|l| (l.kind, l.text.as_str())).collect();
        assert_eq!(
            lines,
            [
                (SquawkKind::Info, "auction swaps open until 10:05:00"),
                (SquawkKind::Market, "auction 10y 209.000 25"),
                (SquawkKind::Info, "auction closed"),
            ]
        );
        assert!(v.tape.is_empty(), "not an IDB print");
    }

    #[test]
    fn own_auction_fills_are_mine_and_do_not_name_the_counterparty() {
        for (buyer, seller, side) in [
            (Party::Player, Party::Dealer(2), "BUY"),
            (Party::Dealer(2), Party::Player, "SELL"),
        ] {
            let mut v = DeskView::default();
            v.apply(&rec(auction_trade(buyer, seller)));
            let l = v.squawk.back().unwrap();
            assert_eq!(l.kind, SquawkKind::Mine);
            assert_eq!(
                l.text,
                format!("auction 10y DONE with you: {side} 25 at 209.000")
            );
        }
    }

    // Which two dealers traded, and which way, makes no difference on the desk.
    #[test]
    fn the_auction_tape_does_not_depend_on_the_parties() {
        let line = |buyer, seller| {
            let mut v = DeskView::default();
            v.apply(&rec(auction_trade(buyer, seller)));
            v.squawk.back().cloned().unwrap()
        };
        let a = line(Party::Dealer(1), Party::Dealer(2));
        assert_eq!(a, line(Party::Dealer(2), Party::Dealer(1)));
        assert_eq!(a, line(Party::Dealer(3), Party::Dealer(1)));
    }

    #[test]
    fn resting_interests_say_nothing() {
        let mut v = DeskView::default();
        v.apply(&rec(Event::AuctionInterest {
            session_id: 1,
            interest_id: 3,
            by: Party::Dealer(1),
            instr: ten(),
            side: Side::Buy,
            size_mm: 50,
        }));
        v.apply(&rec(Event::AuctionPull { interest_id: 3 }));
        assert!(v.squawk.is_empty());
    }

    fn package(aggressor: Party, passive: Party) -> Event {
        Event::SpreadTrade {
            trade_id: 9,
            spread: "2s5s".parse().unwrap(),
            aggressor,
            aggressor_side: Side::Buy,
            passive,
            passive_order: 4,
            px: Bp8(-170),
            size_mm: 25,
            short_mm: 62,
            short_px: Bp8(1792),
            long_px: Bp8(1622),
        }
    }

    // -170 eighths of a bp = -21.25 bp; 1792 = 224.000 bp, 1622 = 202.750 bp.
    #[test]
    fn own_packages_are_one_line_with_the_legs_aside_and_no_counterparty() {
        for (aggressor, passive, text, legs) in [
            (
                Party::Player,
                Party::Dealer(2),
                "2s5s DONE with you: BUY 25 at -21.250",
                "SELL 62 2y at 224.000, BUY 25 5y at 202.750",
            ),
            (
                Party::Client(4),
                Party::Player,
                "2s5s DONE with you: SELL 25 at -21.250",
                "BUY 62 2y at 224.000, SELL 25 5y at 202.750",
            ),
        ] {
            let mut v = DeskView::default();
            v.apply(&rec(package(aggressor, passive)));
            assert_eq!(v.squawk.len(), 1);
            let l = v.squawk.back().unwrap();
            assert_eq!((l.kind, l.text.as_str()), (SquawkKind::Mine, text));
            assert_eq!(l.legs.as_ref().map(|l| l.text.as_str()), Some(legs));
            assert!(v.tape.back().unwrap().mine);
        }
    }

    // 2·1706 − 1792 − 1680 = −60 eighths = −7.5 bp; 1706 = 213.250 bp, 1680 = 210.000 bp.
    fn fly_package(aggressor: Party, passive: Party) -> Event {
        Event::FlyTrade {
            trade_id: 11,
            fly: "2s5s10s".parse().unwrap(),
            aggressor,
            aggressor_side: Side::Buy,
            passive,
            passive_order: 5,
            px: Bp8(-60),
            size_mm: 20,
            short_mm: 24,
            long_mm: 5,
            short_px: Bp8(1792),
            belly_px: Bp8(1706),
            long_px: Bp8(1680),
        }
    }

    #[test]
    fn fly_packages_print_on_the_tape_and_the_squawk() {
        let mut v = DeskView::default();
        v.apply(&rec(fly_package(Party::Player, Party::Dealer(2))));
        let l = v.squawk.back().unwrap();
        let mine = "2s5s10s DONE with you: BUY 20 at -7.500";
        assert_eq!((l.kind, l.text.as_str()), (SquawkKind::Mine, mine));
        let legs = "SELL 24 2y at 224.000, BUY 20 5y at 213.250, SELL 5 10y at 210.000";
        assert_eq!(l.legs.as_ref().map(|l| l.text.as_str()), Some(legs));
        let tape = v.tape.back().unwrap();
        assert!(tape.mine && tape.what == Product::Fly("2s5s10s".parse().unwrap()));
        let mut v = DeskView::default();
        v.apply(&rec(fly_package(Party::Dealer(1), Party::Dealer(2))));
        let l = v.squawk.back().unwrap();
        let market = "2s5s10s lifted at -7.500, 20";
        assert_eq!((l.kind, l.text.as_str()), (SquawkKind::Market, market));
        assert!(!v.tape.back().unwrap().mine);
    }

    // Who they were makes no difference on the desk, and their legs are theirs.
    #[test]
    fn the_spread_tape_does_not_depend_on_the_parties() {
        let seen = |aggressor, passive| {
            let mut v = DeskView::default();
            v.apply(&rec(package(aggressor, passive)));
            (v.squawk.back().cloned().unwrap(), *v.tape.back().unwrap())
        };
        let a = seen(Party::Dealer(1), Party::Dealer(2));
        assert_eq!(a, seen(Party::Client(4), Party::Dealer(3)));
        assert_eq!(a.0.text, "2s5s lifted at -21.250, 25");
        assert_eq!((a.0.kind, &a.0.legs), (SquawkKind::Market, &None));
        assert!(!a.1.mine);
        assert_eq!(crate::price::product_px(a.1.what, a.1.px), "-21.250");
    }
}
