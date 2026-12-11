//! Simulation events. Every event is journaled in a single total order (`seq`).
//!
//! Events marked "debrief-only" are journaled but must not be shown to the player
//! during the session.

use serde::{Deserialize, Serialize};

use crate::{
    AxeEnd, BondBook, BondId, BondLeg, BondSwitch, Bp8, BrokerId, CheckEnd, Command, EnquiryEnd,
    FlyId, Instrument, Party, PlatformKind, PlatformLine, Said, Segment, ShowEnd, Side, SimTime,
    SpreadId, Tenor, WorkupOver,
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

/// Which measure a macro print refers to. The first two are those of `scenario.toml`; the others
/// come from `macro.toml`, with the header flag `macro` (phase 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PrintKind {
    /// Euro-area flash HICP, headline year-on-year rate.
    HicpFlashHeadline,
    /// Euro-area flash HICP, core (ex energy, food, alcohol & tobacco) year-on-year rate.
    HicpFlashCore,
    /// National flash HICP, y/y, pp: Destatis, INSEE, Istat, INE.
    DeHicpFlash,
    FrHicpFlash,
    ItHicpFlash,
    EsHicpFlash,
    /// Euro-area final HICP, headline y/y; its consensus and prior are the flash.
    HicpFinal,
    /// National final HICP, y/y; consensus and prior are the national flash.
    DeHicpFinal,
    FrHicpFinal,
    ItHicpFinal,
    EsHicpFinal,
    /// French CPI (the index of the FR swaps and OATi), flash and final, y/y.
    FrCpiFlash,
    FrCpiFinal,
    /// Euro-area PPI, m/m, pp (Eurostat `sts_inppd_m`).
    EaPpi,
    /// Negotiated wages, y/y, pp (ECB indicator; Destatis for DE).
    NegotiatedWages,
    /// Composite PMI flash, points.
    PmiCompositeFlash,
    /// ECB rate decision: change of the deposit facility rate, bp.
    EcbRate,
    /// ECB speech: tone −1 (dovish), 0, +1 (hawkish), typed from the text; consensus 0.
    EcbSpeech,
    /// US CPI core, m/m, pp (BLS, FRED `CPILFESL`).
    UsCpiCore,
    /// EIA weekly crude stocks change, million barrels.
    EiaCrudeStocks,
}

/// Name in `scenario.toml` / `macro.toml`, label, published decimals, of every kind.
const KINDS: [(PrintKind, &str, &str, u32); 20] = [
    (
        PrintKind::HicpFlashHeadline,
        "hicp_flash_headline",
        "EA HICP flash",
        1,
    ),
    (
        PrintKind::HicpFlashCore,
        "hicp_flash_core",
        "EA HICP core flash",
        1,
    ),
    (PrintKind::DeHicpFlash, "de_hicp_flash", "DE HICP flash", 1),
    (PrintKind::FrHicpFlash, "fr_hicp_flash", "FR HICP flash", 1),
    (PrintKind::ItHicpFlash, "it_hicp_flash", "IT HICP flash", 1),
    (PrintKind::EsHicpFlash, "es_hicp_flash", "ES HICP flash", 1),
    (PrintKind::HicpFinal, "hicp_final", "EA HICP final", 1),
    (PrintKind::DeHicpFinal, "de_hicp_final", "DE HICP final", 1),
    (PrintKind::FrHicpFinal, "fr_hicp_final", "FR HICP final", 1),
    (PrintKind::ItHicpFinal, "it_hicp_final", "IT HICP final", 1),
    (PrintKind::EsHicpFinal, "es_hicp_final", "ES HICP final", 1),
    (PrintKind::FrCpiFlash, "fr_cpi_flash", "FR CPI flash", 1),
    (PrintKind::FrCpiFinal, "fr_cpi_final", "FR CPI final", 1),
    (PrintKind::EaPpi, "ea_ppi", "EA PPI m/m", 1),
    (
        PrintKind::NegotiatedWages,
        "negotiated_wages",
        "Negotiated wages",
        1,
    ),
    (
        PrintKind::PmiCompositeFlash,
        "pmi_composite_flash",
        "PMI composite flash",
        1,
    ),
    (PrintKind::EcbRate, "ecb_rate", "ECB rate decision", 0),
    (PrintKind::EcbSpeech, "ecb_speech", "ECB speech", 0),
    (PrintKind::UsCpiCore, "us_cpi_core", "US CPI core m/m", 1),
    (
        PrintKind::EiaCrudeStocks,
        "eia_crude_stocks",
        "EIA crude stocks",
        1,
    ),
];

impl PrintKind {
    fn row(self) -> &'static (PrintKind, &'static str, &'static str, u32) {
        KINDS
            .iter()
            .find(|r| r.0 == self)
            .expect("every kind has a row")
    }

    /// Every kind.
    pub fn all() -> impl Iterator<Item = PrintKind> {
        KINDS.iter().map(|r| r.0)
    }

    /// Its name in the scenario files, e.g. `it_hicp_flash`.
    pub fn name(self) -> &'static str {
        self.row().1
    }

    pub fn from_name(s: &str) -> Option<Self> {
        KINDS.iter().find(|r| r.1 == s).map(|r| r.0)
    }

    /// A short label, e.g. "IT HICP flash".
    pub fn label(self) -> &'static str {
        self.row().2
    }

    /// Decimals the publisher prints its figure with.
    pub fn decimals(self) -> u32 {
        self.row().3
    }

    /// Unit of its figures, and of its surprise.
    pub fn units(self) -> (&'static str, &'static str) {
        match self {
            PrintKind::PmiCompositeFlash => ("", "pt"),
            PrintKind::EcbRate => ("bp", "bp"),
            PrintKind::EcbSpeech => ("", "tone"),
            PrintKind::EiaCrudeStocks => ("mb", "mb"),
            _ => ("%", "pp"),
        }
    }

    /// A figure of this kind as the desk shows it: `1.9%`, `25.0bp`, `-2.1mb`, `51.2`.
    pub fn figure(self, x: f64) -> String {
        // + 0.0: a draw rounded to zero from below is -0.0, shown unsigned.
        format!("{:.1}{}", x + 0.0, self.units().0)
    }

    /// A final: its consensus and prior are the flash it revises.
    pub fn is_final(self) -> bool {
        use PrintKind::*;
        matches!(
            self,
            HicpFinal | DeHicpFinal | FrHicpFinal | ItHicpFinal | EsHicpFinal | FrCpiFinal
        )
    }

    /// A national flash HICP, whose surprise the EA flash of the same month reads across.
    pub fn is_national_flash(self) -> bool {
        use PrintKind::*;
        matches!(self, DeHicpFlash | FrHicpFlash | ItHicpFlash | EsHicpFlash)
    }

    /// A print whose surprise the EA flash of the same month reads across: the national flashes
    /// and the French CPI flash. They come before the EA flash within a second.
    pub fn reads_across(self) -> bool {
        self.is_national_flash() || self == PrintKind::FrCpiFlash
    }

    /// The EA flash, headline or core.
    pub fn is_ea_flash(self) -> bool {
        matches!(
            self,
            PrintKind::HicpFlashHeadline | PrintKind::HicpFlashCore
        )
    }

    /// The region whose figure it is, as the calendar's country column writes it: EA for the
    /// euro-area kinds and the ECB, US for US CPI and the EIA's crude stocks.
    pub fn region(self) -> &'static str {
        use PrintKind::*;
        match self {
            DeHicpFlash | DeHicpFinal => "DE",
            FrHicpFlash | FrHicpFinal | FrCpiFlash | FrCpiFinal => "FR",
            ItHicpFlash | ItHicpFinal => "IT",
            EsHicpFlash | EsHicpFinal => "ES",
            UsCpiCore | EiaCrudeStocks => "US",
            HicpFlashHeadline | HicpFlashCore | HicpFinal | EaPpi | NegotiatedWages
            | PmiCompositeFlash | EcbRate | EcbSpeech => "EA",
        }
    }
}

/// What dealers, brokers and the pacer do around a print, by its importance. (D) placeholders,
/// PLAN Q13, awaiting the desk; importance 3 keeps the values the EA flash always had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    /// The print's importance, 1 to 3.
    pub importance: u8,
    /// Dealers pull their quotes this long before, ms.
    pub pull_ms: i64,
    /// Each dealer is back this many seconds after, drawn per dealer and print (inclusive).
    pub back_s: (i64, i64),
    /// Dealers who are back quote wide until this long after, ms.
    pub wide_ms: i64,
    /// The pacer slows from this long before to this long after, ms; none: it does not.
    pub pacer_ms: Option<(i64, i64)>,
}

impl Window {
    /// The window of the EA flash, importance 3.
    pub const FLASH: Window = Window {
        importance: 3,
        pull_ms: 60_000,
        back_s: (5, 60),
        wide_ms: 5 * 60_000,
        pacer_ms: Some((5 * 60_000, 10 * 60_000)),
    };

    /// The window of a print of `importance` (1 to 3; above 3 is 3, below 1 is 1).
    pub fn of(importance: u8) -> Window {
        match importance {
            3.. => Window::FLASH,
            2 => Window {
                importance: 2,
                pull_ms: 20_000,
                back_s: (3, 20),
                wide_ms: 2 * 60_000,
                pacer_ms: Some((2 * 60_000, 3 * 60_000)),
            },
            _ => Window {
                importance: 1,
                pull_ms: 5_000,
                back_s: (2, 8),
                wide_ms: 30_000,
                pacer_ms: None,
            },
        }
    }

    /// From the pull to the last dealer's return: nothing is checked, coloured, axed or worked up.
    pub fn quiet(&self, print: SimTime, t: SimTime) -> bool {
        t >= print.plus(-self.pull_ms) && t < print.plus(self.back_s.1 * SimTime::SECOND)
    }

    /// The strictest window of each print time of `prints` (time, importance), in time order: one
    /// per second, as the dealers draw one return per time.
    pub fn by_time(prints: impl IntoIterator<Item = (SimTime, u8)>) -> Vec<(SimTime, Window)> {
        let mut out: Vec<(SimTime, Window)> = Vec::new();
        let mut all: Vec<(SimTime, u8)> = prints.into_iter().collect();
        all.sort_by_key(|p| p.0);
        for (t, importance) in all {
            match out.last_mut() {
                Some((last, w)) if *last == t => {
                    if importance > w.importance {
                        *w = Window::of(importance);
                    }
                }
                _ => out.push((t, Window::of(importance))),
            }
        }
        out
    }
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

    /// The release as the squawk and the activity log write it, in the unit of its kind:
    /// `ECB: 25.0bp vs 0.0bp exp. (prior 0.0bp)`.
    pub fn summary(&self) -> String {
        let f = |x| self.kind.figure(x);
        format!(
            "{}: {} vs {} exp. (prior {})",
            self.id,
            f(self.actual),
            f(self.consensus),
            f(self.prior)
        )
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

/// The legs of a spread or a fly crossed on a platform: the short leg (a fly's short wing), the
/// long one (its long wing), and of a fly its belly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageLegs {
    pub short_mm: i64,
    pub short_px: Bp8,
    pub long_px: Bp8,
    /// Absent from the journals of spreads, which keep their bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fly: Option<FlyBelly>,
}

/// Of a fly crossed on a platform: the belly, whose size is the trade's, and the long wing's size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlyBelly {
    pub belly_px: Bp8,
    pub long_mm: i64,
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
    /// does `size_mm` of the long leg and sells `legs.short_mm` of the short one; of a fly, the
    /// buyer does `size_mm` of the belly and sells both wings.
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
    FlyOrder {
        order_id: u64,
        by: Party,
        fly: FlyId,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    FlyCancel {
        order_id: u64,
    },
    /// A fly package: three legs at once, off the outright books (no `IdbTrade`). The aggressor
    /// does `size_mm` of the belly on `aggressor_side`, and `short_mm` and `long_mm` of the
    /// wings on the other side.
    FlyTrade {
        trade_id: u64,
        fly: FlyId,
        aggressor: Party,
        aggressor_side: Side,
        passive: Party,
        passive_order: u64,
        px: Bp8,
        size_mm: i64,
        short_mm: i64,
        long_mm: i64,
        short_px: Bp8,
        belly_px: Bp8,
        long_px: Bp8,
    },

    // ---------- FRCPI swaps and the FR–EA spread (journal header flag `frcpi`) ----------
    /// An order on an FR line of the broker screen: an FR ZC outright or an FR–EA spread.
    FrOrder {
        order_id: u64,
        by: Party,
        instr: Instrument,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    FrCancel {
        order_id: u64,
    },
    /// A trade on an FR line. For an FR–EA package `legs` holds the (FR, EA) leg prices: the
    /// aggressor does `size_mm` of the FR swap on `aggressor_side` and as much of the EA swap on
    /// the other side.
    FrTrade {
        trade_id: u64,
        instr: Instrument,
        aggressor: Party,
        aggressor_side: Side,
        passive: Party,
        passive_order: u64,
        px: Bp8,
        size_mm: i64,
        legs: Option<(Bp8, Bp8)>,
    },

    /// An order on a linker's screen (real yield) or its breakeven's (bp); `side` is the bond's
    /// (see `infl_core::bond_trade`). Only with bonds on.
    BondOrder {
        order_id: u64,
        by: Party,
        bond: BondId,
        book: BondBook,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    BondCancel {
        order_id: u64,
    },
    /// An outright linker, at its cash price: what is paid is in the event.
    BondTrade {
        trade_id: u64,
        aggressor: Party,
        aggressor_side: Side,
        passive: Party,
        passive_order: u64,
        leg: BondLeg,
    },
    /// A cash breakeven: the aggressor does `size_mm` of the linker on `aggressor_side` and
    /// the comparator on the other side, legs at their cash prices (linker, then comparator).
    BreakevenTrade {
        trade_id: u64,
        linker: BondId,
        aggressor: Party,
        aggressor_side: Side,
        passive: Party,
        passive_order: u64,
        px: Bp8,
        size_mm: i64,
        legs: [BondLeg; 2],
    },
    /// An iota (`iotas`): the aggressor does the cash breakeven of `size_mm` of the linker at
    /// `be_px` on `aggressor_side` (legs as a breakeven's) and the ZC swaps the other way, each
    /// at its price and notional; `px` is the iota.
    IotaTrade {
        trade_id: u64,
        linker: BondId,
        aggressor: Party,
        aggressor_side: Side,
        passive: Party,
        passive_order: u64,
        px: Bp8,
        size_mm: i64,
        be_px: Bp8,
        legs: [BondLeg; 2],
        /// (swap, price, notional EUR mm), the aggressor's side the other way.
        swaps: Vec<(Instrument, Bp8, i64)>,
    },
    /// An order on a switch or a fly of bonds (`switches`), bp; `side` is the switch's: `Buy`
    /// buys the long (the belly). Cancelled by [`Event::BondCancel`].
    SwitchOrder {
        order_id: u64,
        by: Party,
        switch: BondSwitch,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    /// A switch or a fly of bonds: the aggressor does `size_mm` of the long (the belly) on
    /// `aggressor_side` and the other bonds the other way, `legs` at their cash prices short to
    /// long (a breakeven switch's: each linker, then its comparator).
    SwitchTrade {
        trade_id: u64,
        switch: BondSwitch,
        aggressor: Party,
        aggressor_side: Side,
        passive: Party,
        passive_order: u64,
        px: Bp8,
        size_mm: i64,
        legs: Vec<BondLeg>,
    },
    /// An order on a rate line, a fixing or a roll (`fixings`, `rolls`), bp; `Buy` pays it.
    RateOrder {
        order_id: u64,
        by: Party,
        line: PlatformLine,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    RateCancel {
        order_id: u64,
    },
    RateTrade {
        trade_id: u64,
        line: PlatformLine,
        aggressor: Party,
        aggressor_side: Side,
        passive: Party,
        passive_order: u64,
        px: Bp8,
        size_mm: i64,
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
    #[test]
    fn every_print_kind_maps_to_its_region() {
        use super::PrintKind;
        // A label that names its region starts with it; the others, by their publisher.
        for kind in PrintKind::all() {
            let named = kind.label().split(' ').next().filter(|w| w.len() == 2);
            let want = match (named, kind) {
                (Some(r), _) => r,
                (None, PrintKind::EiaCrudeStocks) => "US",
                (None, _) => "EA", // negotiated wages, PMI, ECB rate and speech
            };
            assert_eq!(kind.region(), want, "{kind:?}");
        }
    }

    use super::*;

    #[test]
    fn a_figure_reads_in_the_unit_of_its_kind() {
        // The EA flash as the CLI and the squawk always printed it: `{:.1}%`.
        assert_eq!(
            PrintKind::HicpFlashHeadline.figure(1.9),
            format!("{:.1}%", 1.9)
        );
        assert_eq!(PrintKind::EcbRate.figure(25.0), "25.0bp");
        assert_eq!(PrintKind::EiaCrudeStocks.figure(-2.1), "-2.1mb");
        assert_eq!(PrintKind::PmiCompositeFlash.figure(51.2), "51.2");
        assert_eq!(PrintKind::EcbSpeech.figure(1.0), "1.0");
        // A draw rounded to zero from below is -0.0 in the journal: shown as zero, unsigned.
        assert_eq!(PrintKind::EcbSpeech.figure(-0.0), "0.0");
        let speech = MacroPrint {
            id: "SPEECH".into(),
            kind: PrintKind::EcbSpeech,
            actual: -0.0,
            consensus: 0.0,
            prior: 0.0,
        };
        assert_eq!(speech.summary(), "SPEECH: 0.0 vs 0.0 exp. (prior 0.0)");
    }

    #[test]
    fn fr_events_round_trip_through_json() {
        let instr = Instrument::FrEa(Tenor::years(10).unwrap());
        for event in [
            Event::FrOrder {
                order_id: 3,
                by: Party::Dealer(1),
                instr,
                side: Side::Sell,
                px: Bp8(-258),
                size_mm: 10,
            },
            Event::FrCancel { order_id: 3 },
            Event::FrTrade {
                trade_id: 9,
                instr,
                aggressor: Party::Player,
                aggressor_side: Side::Buy,
                passive: Party::Dealer(1),
                passive_order: 3,
                px: Bp8(-258),
                size_mm: 10,
                legs: Some((Bp8(1414), Bp8(1672))),
            },
        ] {
            let rec = EventRecord {
                seq: 1,
                t: SimTime::from_hms(9, 0, 0),
                event,
            };
            let j = serde_json::to_string(&rec).unwrap();
            assert_eq!(serde_json::from_str::<EventRecord>(&j).unwrap(), rec);
        }
    }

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
    fn bond_events_round_trip_through_json() {
        use crate::{BondBook, BondId, BondLeg, Price};
        let leg = |bond, yield_px, face_mm| BondLeg {
            bond: BondId(bond),
            yield_px: Bp8(yield_px),
            face_mm,
            clean: Price(100_993),
            ratio_e5: 112_345,
            cash_cents: 1_134_605_858,
        };
        for event in [
            Event::BondOrder {
                order_id: 3,
                by: Party::Dealer(1),
                bond: BondId(9),
                book: BondBook::Linker,
                side: Side::Sell,
                px: Bp8(-204),
                size_mm: 10,
            },
            Event::BondCancel { order_id: 3 },
            Event::RateOrder {
                order_id: 8,
                by: Party::Dealer(1),
                line: "mar27".parse().unwrap(),
                side: Side::Buy,
                px: Bp8(1722),
                size_mm: 25,
            },
            Event::RateTrade {
                trade_id: 9,
                line: "roll10y".parse().unwrap(),
                aggressor: Party::Player,
                aggressor_side: Side::Sell,
                passive: Party::Dealer(1),
                passive_order: 8,
                px: Bp8(1722),
                size_mm: 25,
            },
            Event::BondTrade {
                trade_id: 4,
                aggressor: Party::Player,
                aggressor_side: Side::Buy,
                passive: Party::Dealer(0),
                passive_order: 3,
                leg: leg(9, -204, 10),
            },
            Event::BreakevenTrade {
                trade_id: 5,
                linker: BondId(9),
                aggressor: Party::Player,
                aggressor_side: Side::Buy,
                passive: Party::Dealer(2),
                passive_order: 7,
                px: Bp8(964),
                size_mm: 10,
                legs: [leg(9, 682, 10), leg(10, 1646, 13)],
            },
            Event::SwitchTrade {
                trade_id: 6,
                switch: "bond#0/2be".parse().unwrap(),
                aggressor: Party::Player,
                aggressor_side: Side::Sell,
                passive: Party::Dealer(1),
                passive_order: 9,
                px: Bp8(40),
                size_mm: 10,
                legs: vec![leg(0, 600, 16), leg(1, 1500, 20)],
            },
        ] {
            let rec = EventRecord {
                seq: 1,
                t: SimTime::from_hms(9, 0, 0),
                event,
            };
            let j = serde_json::to_string(&rec).unwrap();
            assert_eq!(serde_json::from_str::<EventRecord>(&j).unwrap(), rec);
        }
        assert_eq!(Instrument::Bond(BondId(9)).to_string(), "bond#9");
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
                    fly: None,
                }),
            },
            Event::PlatformTrade {
                platform_id: 1,
                trade_id: 7,
                line: "5s10s30s".parse().unwrap(),
                buyer: Party::Player,
                seller: Party::Dealer(1),
                px: Bp8(-40),
                size_mm: 20,
                legs: Some(PackageLegs {
                    short_mm: 19,
                    short_px: Bp8(1_656),
                    long_px: Bp8(1_720),
                    fly: Some(FlyBelly {
                        belly_px: Bp8(1_668),
                        long_mm: 7,
                    }),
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
    #[test]
    fn the_legs_of_a_spread_crossed_on_a_platform_keep_their_bytes() {
        let legs = PackageLegs {
            short_mm: 48,
            short_px: Bp8(1_656),
            long_px: Bp8(1_672),
            fly: None,
        };
        let j = r#"{"short_mm":48,"short_px":1656,"long_px":1672}"#;
        assert_eq!(serde_json::to_string(&legs).unwrap(), j);
        assert_eq!(serde_json::from_str::<PackageLegs>(j).unwrap(), legs);
    }

    #[test]
    fn fly_events_round_trip_through_json_under_their_names() {
        let fly: crate::FlyId = "2s5s10s".parse().unwrap();
        for (event, name) in [
            (
                Event::FlyOrder {
                    order_id: 9,
                    by: Party::Player,
                    fly,
                    side: Side::Sell,
                    px: Bp8(-28),
                    size_mm: 25,
                },
                "FlyOrder",
            ),
            (Event::FlyCancel { order_id: 9 }, "FlyCancel"),
            (
                // 25mm of 5y against 31mm of 2y and 7mm of 10y (fly::tests).
                Event::FlyTrade {
                    trade_id: 10,
                    fly,
                    aggressor: Party::Dealer(1),
                    aggressor_side: Side::Buy,
                    passive: Party::Player,
                    passive_order: 9,
                    px: Bp8(-28),
                    size_mm: 25,
                    short_mm: 31,
                    long_mm: 7,
                    short_px: Bp8(1_792),
                    belly_px: Bp8(1_844),
                    long_px: Bp8(1_924),
                },
                "FlyTrade",
            ),
        ] {
            let rec = EventRecord {
                seq: 8,
                t: SimTime::from_hms(9, 0, 0),
                event,
            };
            let j = serde_json::to_string(&rec).unwrap();
            assert!(j.contains(&format!("{{\"{name}\":")), "{j}");
            assert_eq!(serde_json::from_str::<EventRecord>(&j).unwrap(), rec);
        }
    }
}
