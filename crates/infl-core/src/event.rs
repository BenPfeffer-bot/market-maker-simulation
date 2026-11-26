//! Simulation events. Every event is journaled in a single total order (`seq`).
//!
//! Events marked "debrief-only" are journaled but must not be shown to the player
//! during the session.

use serde::{Deserialize, Serialize};

use crate::{
    AxeEnd, Bp8, BrokerId, CheckEnd, Command, EnquiryEnd, Instrument, Party, PlatformKind,
    PlatformLine, Said, Segment, ShowEnd, Side, SimTime, SpreadId, Tenor, WorkupOver,
};

/// Exogenous market drivers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum DriverId {
    /// ICE Brent front-month, USD/bbl.
    Brent,
    /// Risk-off indicator (z-score, 0 = neutral).
    RiskOff,
}

impl DriverId {
    pub fn name(self) -> &'static str {
        match self {
            DriverId::Brent => "brent",
            DriverId::RiskOff => "risk_off",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        match s {
            "brent" => Some(DriverId::Brent),
            "risk_off" => Some(DriverId::RiskOff),
            _ => None,
        }
    }
}

/// Which measure a macro print refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrintKind {
    /// Euro-area flash HICP, headline year-on-year rate.
    HicpFlashHeadline,
    /// Euro-area flash HICP, core (ex energy, food, alcohol & tobacco) year-on-year rate.
    HicpFlashCore,
}

/// A scheduled macro release.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MacroPrint {
    pub id: String,
    pub kind: PrintKind,
    /// Values in percent (year-on-year).
    pub actual: f64,
    pub consensus: f64,
    pub prior: f64,
}

impl MacroPrint {
    /// actual − consensus, in percentage points.
    pub fn surprise(&self) -> f64 {
        self.actual - self.consensus
    }
}

/// A news headline (paraphrased; never copied from paywalled wires).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Headline {
    pub text: String,
    pub tags: Vec<String>,
}

/// State of a risk limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LimitState {
    Ok,
    Warn,
    Breach,
}

/// The legs of a spread crossed on a platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageLegs {
    pub short_mm: i64,
    pub short_px: Bp8,
    pub long_px: Bp8,
}

/// The event payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    SessionStart {
        scenario_id: String,
        seed: u64,
    },
    DriverTick {
        driver: DriverId,
        value: f64,
    },
    MacroRelease(MacroPrint),
    Headline(Headline),
    /// Debrief-only: latent fair HICPxT ZC curve, (tenor, rate in percent).
    FairCurveSnapshot {
        pillars: Vec<(Tenor, f64)>,
    },

    /// A client asks for a price. `panel` lists the dealers asked (may include Player).
    RfqIn {
        rfq_id: u64,
        client: Party,
        instr: Instrument,
        /// The client's side: Buy = client buys inflation, so the dealer sells.
        client_side: Side,
        size_mm: i64,
        deadline: SimTime,
        panel: Vec<Party>,
    },
    RfqQuote {
        rfq_id: u64,
        by: Party,
        px: Bp8,
    },
    RfqPass {
        rfq_id: u64,
        by: Party,
    },
    /// `by`'s quote is no longer live: a print came out (the client then cancels the RFQ, see
    /// `RfqNoTrade`), or the player was stopped out (it may be refreshed until the deadline).
    RfqWithdrawn {
        rfq_id: u64,
        by: Party,
    },
    /// Trade done with `winner`. `cover` (second best) is revealed only to the winner.
    RfqDone {
        rfq_id: u64,
        winner: Party,
        px: Bp8,
        cover: Option<Bp8>,
    },
    /// No trade: no quote inside the client's limit, or cancelled by the client at a print.
    RfqNoTrade {
        rfq_id: u64,
    },

    IdbOrder {
        order_id: u64,
        by: Party,
        instr: Instrument,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    IdbCancel {
        order_id: u64,
    },
    IdbTrade {
        trade_id: u64,
        instr: Instrument,
        aggressor: Party,
        aggressor_side: Side,
        passive: Party,
        passive_order: u64,
        px: Bp8,
        size_mm: i64,
    },

    /// The broker opens an auction: one frozen mid per instrument.
    AuctionOpen {
        session_id: u64,
        segment: Segment,
        mids: Vec<(Instrument, Bp8)>,
        closes_at: SimTime,
    },
    /// Debrief-only (the desk sees only whether an instrument flashes): an interest posted.
    AuctionInterest {
        session_id: u64,
        interest_id: u64,
        by: Party,
        instr: Instrument,
        side: Side,
        size_mm: i64,
    },
    /// Debrief-only: an interest withdrawn or replaced.
    AuctionPull {
        interest_id: u64,
    },
    /// Two interests crossed at the frozen mid. On the tape without names or sides; the
    /// parties know their own fill, the counterparty is debrief-only.
    AuctionTrade {
        session_id: u64,
        trade_id: u64,
        instr: Instrument,
        buyer: Party,
        seller: Party,
        px: Bp8,
        size_mm: i64,
    },
    /// End of the auction: the interests still resting are cancelled.
    AuctionClose {
        session_id: u64,
    },

    /// Every trader is invited to a platform.
    PlatformInvite {
        platform_id: u64,
        name: String,
        kind: PlatformKind,
        broker: BrokerId,
        opens_at: SimTime,
        closes_at: SimTime,
    },
    /// Debrief-only unless `by` is the player, like the next two.
    PlatformJoin {
        platform_id: u64,
        by: Party,
    },
    PlatformDecline {
        platform_id: u64,
        by: Party,
    },
    /// `by`'s interests are pulled.
    PlatformLeave {
        platform_id: u64,
        by: Party,
    },
    /// The mids are frozen: for those who joined only, whenever they do.
    PlatformOpen {
        platform_id: u64,
        mids: Vec<(PlatformLine, Bp8)>,
        closes_at: SimTime,
    },
    /// Debrief-only unless `by` is the player.
    PlatformInterest {
        platform_id: u64,
        interest_id: u64,
        by: Party,
        line: PlatformLine,
        side: Side,
        size_mm: i64,
    },
    /// Debrief-only unless it is the player's: an interest withdrawn or replaced.
    PlatformPull {
        platform_id: u64,
        interest_id: u64,
    },
    /// Two interests crossed at the frozen mid. Not on the tape (see `PlatformResult`): the
    /// parties know their own fill, the counterparty is debrief-only. Of a spread: the buyer
    /// does `size_mm` of the long leg and sells `legs.short_mm` of the short one.
    PlatformTrade {
        platform_id: u64,
        trade_id: u64,
        line: PlatformLine,
        buyer: Party,
        seller: Party,
        px: Bp8,
        size_mm: i64,
        legs: Option<PackageLegs>,
    },
    /// Tape, at the close: what a line has traded in all.
    PlatformResult {
        platform_id: u64,
        line: PlatformLine,
        px: Bp8,
        size_mm: i64,
    },
    /// End of the window: the interests still resting are cancelled.
    PlatformClose {
        platform_id: u64,
    },

    /// An interest on the broker's board, anonymous and indicative (`by` is debrief-only).
    AxePost {
        axe_id: u64,
        by: Party,
        instr: Instrument,
        side: Side,
        size_mm: i64,
        px: Option<Bp8>,
    },
    AxeClose {
        axe_id: u64,
        end: AxeEnd,
    },
    /// Debrief-only unless the axe is the player's, who is never told who asks: at `px`, a
    /// check of the axe; without, a price is asked for.
    AxeEnquiry {
        enquiry_id: u64,
        axe_id: u64,
        by: Party,
        size_mm: i64,
        px: Option<Bp8>,
        deadline: SimTime,
    },
    AxeEnquiryClose {
        enquiry_id: u64,
        end: EnquiryEnd,
    },
    /// Done off the screen, through the broker, who then gives up the names.
    AxeTrade {
        trade_id: u64,
        enquiry_id: u64,
        instr: Instrument,
        buyer: Party,
        seller: Party,
        px: Bp8,
        size_mm: i64,
    },

    SpreadOrder {
        order_id: u64,
        by: Party,
        spread: SpreadId,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    SpreadCancel {
        order_id: u64,
    },
    /// A package: both legs trade at once, off the outright books (no `IdbTrade`). The
    /// aggressor does `size_mm` of the long leg on `aggressor_side`, and `short_mm` of the
    /// short leg on the other side.
    SpreadTrade {
        trade_id: u64,
        spread: SpreadId,
        aggressor: Party,
        aggressor_side: Side,
        passive: Party,
        passive_order: u64,
        px: Bp8,
        size_mm: i64,
        short_mm: i64,
        short_px: Bp8,
        long_px: Bp8,
    },

    /// Debrief-only unless `by` is the player: a price given to a broker, not on the screen.
    BrokerShow {
        show_id: u64,
        broker: BrokerId,
        by: Party,
        instr: Instrument,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    /// Debrief-only unless `owner` is the player, who is told the price, never who gave it: is
    /// the order still there?
    BrokerCheck {
        show_id: u64,
        broker: BrokerId,
        owner: Party,
        order_id: u64,
        instr: Instrument,
        /// Of the price shown.
        side: Side,
        px: Bp8,
        size_mm: i64,
        deadline: SimTime,
    },
    /// Debrief-only unless `owner` is the player.
    BrokerCheckEnd {
        show_id: u64,
        owner: Party,
        end: CheckEnd,
    },
    /// Debrief-only unless `by` is the player: the other side repeats, private or spin?
    BrokerRepeat {
        show_id: u64,
        by: Party,
        deadline: SimTime,
    },
    /// Debrief-only unless `by` is the player.
    BrokerShowEnd {
        show_id: u64,
        by: Party,
        end: ShowEnd,
    },

    PlayerCommand {
        cmd: Command,
    },
    CommandRejected {
        cmd: Command,
        reason: String,
    },
    LimitStatus {
        limit: String,
        usage: f64,
        state: LimitState,
    },
    HodMessage {
        text: String,
    },
    /// Debrief-only: why an agent acted.
    AgentIntent {
        agent: Party,
        archetype: String,
        informed: bool,
        text: String,
    },

    SessionEnd,

    // ---------- brokers' colour and work-ups (journal header flag `colour`) ----------
    /// Debrief-only unless `by` is the player: it asks a broker what is going on in a tenor.
    ColourAsk {
        ask_id: u64,
        broker: BrokerId,
        by: Party,
        instr: Instrument,
    },
    /// The answer, for those it is told to only: debrief-only unless the player is one of them.
    Colour {
        ask_id: u64,
        broker: BrokerId,
        to: Vec<Party>,
        instr: Instrument,
        said: Said,
        /// Debrief-only: the trades behind it.
        trades: Vec<u64>,
    },
    /// After a trade through a broker, more can be done at the same price. `between`: the two
    /// sides of that trade, the aggressor first, each told only that it was one (debrief-only).
    WorkupOpen {
        workup_id: u64,
        broker: BrokerId,
        instr: Instrument,
        px: Bp8,
        ends: SimTime,
        between: [(Party, Side); 2],
    },
    /// Debrief-only unless `who` is the player: the broker asks it how much more. `side`: the only
    /// one it may say; none: either.
    WorkupAsk {
        workup_id: u64,
        who: Party,
        side: Option<Side>,
        deadline: SimTime,
    },
    /// Debrief-only unless `who` is the player: what it wants, none for "no" or no answer.
    WorkupSaid {
        workup_id: u64,
        who: Party,
        want: Option<(Side, i64)>,
    },
    /// Debrief-only unless the player is one of them (it knows its own side only): more was done.
    /// Not on the tape, which has the total of the work-up at its end.
    WorkupTrade {
        workup_id: u64,
        trade_id: u64,
        instr: Instrument,
        buyer: Party,
        seller: Party,
        px: Bp8,
        size_mm: i64,
    },
    /// The total that was done, one line on the tape without names.
    WorkupEnd {
        workup_id: u64,
        broker: BrokerId,
        instr: Instrument,
        px: Bp8,
        volume_mm: i64,
        why: WorkupOver,
    },
}

/// An event with its position in the total order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventRecord {
    pub seq: u64,
    pub t: SimTime,
    pub event: Event,
}

/// Adds an event record to a stream hash. `Debug` prints floats in shortest round-trip
/// form, so the hash is sensitive to every bit of every value.
pub fn hash_record(h: &mut crate::rng::StreamHash, rec: &EventRecord) {
    h.update(format!("{rec:?}\n").as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_round_trip_through_json_exactly() {
        let rec = EventRecord {
            seq: 7,
            t: SimTime::from_hms(11, 0, 0),
            event: Event::FairCurveSnapshot {
                pillars: vec![
                    (Tenor::years(10).unwrap(), 2.117_234_567_891_234_5),
                    (Tenor::years(1).unwrap(), 0.1 + 0.2),
                ],
            },
        };
        let j = serde_json::to_string(&rec).unwrap();
        assert_eq!(serde_json::from_str::<EventRecord>(&j).unwrap(), rec);
    }

    #[test]
    fn broker_events_round_trip_through_json() {
        use crate::{Moot, Tenor};
        let instr = Instrument::HicpZc(Tenor::years(10).unwrap());
        let (owner, by) = (Party::Dealer(1), Party::Player);
        let deadline = SimTime::from_hms(9, 0, 10);
        let check_end = |end| Event::BrokerCheckEnd {
            show_id: 4,
            owner,
            end,
        };
        let show_end = |end| Event::BrokerShowEnd {
            show_id: 4,
            by,
            end,
        };
        for event in [
            Event::BrokerShow {
                show_id: 4,
                broker: BrokerId(2),
                by,
                instr,
                side: Side::Buy,
                px: Bp8(1960),
                size_mm: 25,
            },
            Event::BrokerCheck {
                show_id: 4,
                broker: BrokerId(2),
                owner,
                order_id: 9,
                instr,
                side: Side::Buy,
                px: Bp8(1960),
                size_mm: 25,
                deadline,
            },
            check_end(CheckEnd::Dealt),
            check_end(CheckEnd::Moot(Moot::Print)),
            Event::BrokerRepeat {
                show_id: 4,
                by,
                deadline,
            },
            show_end(ShowEnd::Opened { order_id: 10 }),
            show_end(ShowEnd::Refused {
                reason: "fat finger".into(),
            }),
            show_end(ShowEnd::Moot(Moot::Withdrawn)),
        ] {
            let rec = EventRecord {
                seq: 7,
                t: SimTime::from_hms(9, 0, 0),
                event,
            };
            let j = serde_json::to_string(&rec).unwrap();
            assert_eq!(serde_json::from_str::<EventRecord>(&j).unwrap(), rec);
        }
    }

    #[test]
    fn auction_and_spread_events_round_trip_through_json() {
        let instr = Instrument::HicpZc(Tenor::years(10).unwrap());
        for event in [
            Event::AuctionOpen {
                session_id: 1,
                segment: Segment::Swaps,
                mids: vec![(instr, Bp8(1959))],
                closes_at: SimTime::from_hms(8, 50, 0),
            },
            Event::AuctionInterest {
                session_id: 1,
                interest_id: 2,
                by: Party::Dealer(1),
                instr,
                side: Side::Sell,
                size_mm: 25,
            },
            Event::AuctionPull { interest_id: 2 },
            Event::AuctionTrade {
                session_id: 1,
                trade_id: 3,
                instr,
                buyer: Party::Player,
                seller: Party::Dealer(1),
                px: Bp8(1959),
                size_mm: 25,
            },
            Event::AuctionClose { session_id: 1 },
            Event::PlatformInvite {
                platform_id: 1,
                name: "Belly".into(),
                kind: PlatformKind::SwapsFlash,
                broker: BrokerId(2),
                opens_at: SimTime::from_hms(8, 50, 0),
                closes_at: SimTime::from_hms(8, 55, 0),
            },
            Event::PlatformTrade {
                platform_id: 1,
                trade_id: 6,
                line: "5s10s".parse().unwrap(),
                buyer: Party::Player,
                seller: Party::Dealer(1),
                px: Bp8(16),
                size_mm: 25,
                legs: Some(PackageLegs {
                    short_mm: 48,
                    short_px: Bp8(1_656),
                    long_px: Bp8(1_672),
                }),
            },
            Event::AxeClose {
                axe_id: 1,
                end: AxeEnd::NotFirm,
            },
            Event::AxeEnquiryClose {
                enquiry_id: 1,
                end: EnquiryEnd::Away,
            },
            Event::SpreadOrder {
                order_id: 4,
                by: Party::Player,
                spread: "5s10s".parse().unwrap(),
                side: Side::Buy,
                px: Bp8(-170),
                size_mm: 25,
            },
            Event::SpreadCancel { order_id: 4 },
            Event::SpreadTrade {
                trade_id: 5,
                spread: "5s10s".parse().unwrap(),
                aggressor: Party::Client(7),
                aggressor_side: Side::Sell,
                passive: Party::Player,
                passive_order: 4,
                px: Bp8(-170),
                size_mm: 25,
                short_mm: 48,
                short_px: Bp8(1_792),
                long_px: Bp8(1_622),
            },
        ] {
            let rec = EventRecord {
                seq: 7,
                t: SimTime::from_hms(8, 45, 0),
                event,
            };
            let j = serde_json::to_string(&rec).unwrap();
            assert_eq!(serde_json::from_str::<EventRecord>(&j).unwrap(), rec);
        }
    }
}
