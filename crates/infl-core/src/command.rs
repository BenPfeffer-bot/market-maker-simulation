//! Player commands and the keyboard trader syntax.
//!
//! Prices are decimals in bp: `244.875`.
//! Sizes are EUR millions. Grammar:
//!
//! | Input | Meaning |
//! |---|---|
//! | `q 12 244.875` / `quote 12 244.875` | answer RFQ #12 at 244.875 |
//! | `pass 12` | decline RFQ #12 |
//! | `bid 10y 244.875 25` / `offer 10y 245.125 25` | post on the IDB |
//! | `10y 244.875/245.125 25` | post a two-way on the IDB |
//! | `lift 10y 25` / `mine 10y 25` | buy at the best IDB offer (IOC) |
//! | `hit 10y 25` / `yours 10y 25` | sell at the best IDB bid (IOC) |
//! | `cxl 7` / `cxl all` | cancel an order / all your orders |
//! | `int 10y buy 25` / `int 10y sell 25` | post (or replace) an auction interest |
//! | `pull 10y` / `pull all` | pull your auction interest / all of them |
//! | `join 3` / `decline 3` / `leave 3` | accept, decline, leave auction platform #3 |
//! | `int #3 5s10s buy 25` / `pull #3 5s10s` / `pull #3` | interests on platform #3 |
//! | `axe 10y buy 25` / `axe 10y buy 25 @244.875` | show an interest on the broker's board |
//! | `axe off 2` | take it down |
//! | `axe deal 4` / `axe pass 4` / `axe quote 4 244.875` | answer enquiry #4 on one's axe |
//! | `bid 5s10s 8.5 25` / `offer 5s10s 8.625 25` | post on a spread, price in bp (may be negative) |
//! | `5s10s 8.5/9 25` | post a two-way on a spread |
//! | `lift 5s10s 25` / `mine` / `hit` / `yours` | trade a spread at its best price (IOC) |
//! | `bid 2s5s10s -3.5 25` / `offer` / `2s5s10s -4/-3 25` / `lift 2s5s10s 25` / `hit` | the same on a fly |
//! | `show 10y 245 bid 25` / `10y 245 bid 25` | give a price to a broker (`@2` at the end: to another) |
//! | `deal 4` / `repeat 4` | answer check #4 of one's order |
//! | `mine` / `yours` | deal on the only open check on that side |
//! | `private 4` / `spin 4` | after a repeat on show #4 |
//! | `withdraw 4` | take back show #4 |
//! | `ask 10y` / `ask 10y @2` | ask a broker what is going on in a tenor |
//! | `more 25` / `more #3 25 buy` | one's turn in a work-up: how much more (the side if either) |
//! | `no` / `no #3` | no more; what one still wants there is off |
//! | `in` / `in #3` | ask to be the next asked in a work-up |
//! | `bid DBRI33 85.25 10` / `offer DBRI33 85.25 10` | post on a linker, real yield in bp on the quarter; size in mm of face (with bonds) |
//! | `bid DBRI33BE 120.5 10` | post on its cash breakeven, bp on the quarter |
//! | `lift DBRI33 10` / `hit DBRI33BE 10` | buy (sell) a linker or its breakeven at the best price |
//! | `bid mar27 215.25 25` / `lift mar27 25` | a fixing: the YoY HICPxT rate of a month, bp on the quarter (with fixings) |
//! | `bid roll10y 12.5 25` / `lift roll10y 25` | a ZC roll: next reference month's ZC rate less today's, bp on the quarter (with rolls) |
//!
//! Size defaults to [`DEFAULT_CLIP_MM`] when omitted for lift/hit/bid/offer/two-way/int/show.

use serde::{Deserialize, Serialize};

use crate::bond_trade::{on_quarter, parse_bond_target};
use crate::{
    BROKERS, BondBook, Bp8, BrokerId, DEFAULT_FLY_MM, FlyId, Instrument, PlatformLine, Side,
    SpreadId, parse_spread_px, spread_px_text,
};

/// Default clip in EUR mm (PLAN.md Q2: to confirm per tenor).
pub const DEFAULT_CLIP_MM: i64 = 25;

/// A state-changing player command. Journaled verbatim.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    QuoteRfq {
        rfq_id: u64,
        px: Bp8,
    },
    PassRfq {
        rfq_id: u64,
    },
    Post {
        instr: Instrument,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    TwoWay {
        instr: Instrument,
        bid: Bp8,
        offer: Bp8,
        size_mm: i64,
    },
    Aggress {
        instr: Instrument,
        side: Side,
        size_mm: i64,
    },
    Cancel {
        order_id: u64,
    },
    CancelAll,
    /// Post an anonymous interest in the auction, replacing one's own on the same side.
    Interest {
        instr: Instrument,
        side: Side,
        size_mm: i64,
    },
    /// Pull one's auction interest on `instr`, or all of them.
    PullInterest {
        instr: Option<Instrument>,
    },
    /// Accept the invitation to an auction platform, before or during its window.
    JoinPlatform {
        platform_id: u64,
    },
    DeclinePlatform {
        platform_id: u64,
    },
    /// Leave a platform: one's interests are pulled.
    LeavePlatform {
        platform_id: u64,
    },
    /// Post an anonymous interest on a platform, replacing one's own on the same side.
    PlatformInterest {
        platform_id: u64,
        line: PlatformLine,
        side: Side,
        size_mm: i64,
    },
    /// Pull one's interest on a line of a platform, or all of them.
    PullPlatform {
        platform_id: u64,
        line: Option<PlatformLine>,
    },
    /// Post an interest in a linker or its cash breakeven on a platform (the one open that lists
    /// it when none is named). `side` is the bond's, as on its screens.
    BondInterest {
        platform_id: Option<u64>,
        /// The linker's code in capitals.
        code: String,
        book: BondBook,
        side: Side,
        size_mm: i64,
    },
    /// Pull one's interest in a linker or its cash breakeven on a platform.
    PullBondInterest {
        platform_id: Option<u64>,
        code: String,
        book: BondBook,
    },
    /// Show an interest on the broker's board, anonymous and indicative.
    Axe {
        instr: Instrument,
        side: Side,
        size_mm: i64,
        px: Option<Bp8>,
    },
    AxeOff {
        axe_id: u64,
    },
    /// Deal on an enquiry, at its price.
    AxeDeal {
        enquiry_id: u64,
    },
    AxePass {
        enquiry_id: u64,
    },
    /// Answer an enquiry with a price.
    AxeQuote {
        enquiry_id: u64,
        px: Bp8,
    },
    /// Post an order on a spread.
    PostSpread {
        spread: SpreadId,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    TwoWaySpread {
        spread: SpreadId,
        bid: Bp8,
        offer: Bp8,
        size_mm: i64,
    },
    /// Trade a spread at its best price.
    AggressSpread {
        spread: SpreadId,
        side: Side,
        size_mm: i64,
    },
    /// Give a price to a broker, who checks the other side before opening it.
    Show {
        broker: BrokerId,
        instr: Instrument,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    /// Deal on a check of one's order, at the price shown.
    Deal {
        check_id: u64,
    },
    /// The same on the only open check on which one would be on `side`.
    DealOnly {
        side: Side,
    },
    /// Keep one's order after a check.
    Repeat {
        check_id: u64,
    },
    /// After a repeat: the price was only for that order.
    Private {
        show_id: u64,
    },
    /// After a repeat: open the price to everyone.
    Spin {
        show_id: u64,
    },
    /// Take back a price given to a broker.
    Withdraw {
        show_id: u64,
    },
    /// Ask a broker what is going on in a tenor.
    AskColour {
        broker: BrokerId,
        instr: Instrument,
    },
    /// In a work-up, on one's turn: that much more. Without a number: in the only one that asks.
    /// `side` is for who may say either.
    More {
        workup_id: Option<u64>,
        size_mm: i64,
        side: Option<Side>,
    },
    /// No more in a work-up.
    NoMore {
        workup_id: Option<u64>,
    },
    /// Ask to be the next asked in a work-up.
    Join {
        workup_id: Option<u64>,
    },
    /// Post an order on a fly.
    PostFly {
        fly: FlyId,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    TwoWayFly {
        fly: FlyId,
        bid: Bp8,
        offer: Bp8,
        size_mm: i64,
    },
    /// Trade a fly at its best price.
    AggressFly {
        fly: FlyId,
        side: Side,
        size_mm: i64,
    },
    /// Post an order on a linker (real yield) or its breakeven (bp), on the quarter of a bp.
    /// `side` is the bond's: `Buy` buys the linker, or the breakeven (long inflation).
    BondPost {
        /// The linker's code in capitals.
        code: String,
        book: BondBook,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    /// Trade a linker or its breakeven at its best price.
    BondAggress {
        code: String,
        book: BondBook,
        side: Side,
        size_mm: i64,
    },
    /// Post an order on a rate line ([`PlatformLine::is_rate`]): a fixing (`mar27`, the
    /// year-on-year HICPxT rate of a month) or a roll (`roll10y`), bp on the quarter. `Buy` pays
    /// the rate.
    RatePost {
        line: PlatformLine,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    /// Trade a rate line at its best price.
    RateAggress {
        line: PlatformLine,
        side: Side,
        size_mm: i64,
    },
}

/// A size beyond this is a typo, EUR mm (placeholder, reference/assumptions.md).
pub const MAX_SIZE_MM: i64 = 10_000;
/// An outright rate beyond ± this is a typo: 2,000 bp, i.e. 20% (placeholder,
/// reference/assumptions.md), about twice the highest euro-area HICP annual rate on record, 10.6%
/// in October 2022 (Eurostat, `prc_hicp_manr`), as a short swap may annualise more than a
/// year's inflation.
pub const MAX_OUTRIGHT_PX: Bp8 = Bp8(2_000 * Bp8::PER_BP);
/// A spread beyond ± this is a typo: 1,000 bp (placeholder, reference/assumptions.md).
pub const MAX_SPREAD_PX: Bp8 = Bp8(1_000 * Bp8::PER_BP);

impl Command {
    /// Refuses what no market could mean, whatever its state: a price or a size out of any
    /// range, a crossed two-way. The parser and the sim both ask.
    pub fn check(&self) -> Result<(), String> {
        if let Some(Instrument::Bond(b)) = self.swap_instrument() {
            return Err(format!("{b} is not a swap: a bond trades by its code"));
        }
        let outright = |px: Bp8| in_range(px, MAX_OUTRIGHT_PX, |px| format!("{px} bp"));
        let bp = |px: Bp8| format!("{} bp", spread_px_text(px));
        let spread = |px: Bp8| in_range(px, MAX_SPREAD_PX, bp);
        match *self {
            Self::QuoteRfq { px, .. } => outright(px),
            Self::Post {
                instr, px, size_mm, ..
            } if instr.is_package() => spread(px).and(size_in_range(size_mm)),
            Self::Post { px, size_mm, .. } => outright(px).and(size_in_range(size_mm)),
            Self::PostSpread { px, size_mm, .. } | Self::PostFly { px, size_mm, .. } => {
                spread(px).and(size_in_range(size_mm))
            }
            Self::BondPost { px, size_mm, .. } => {
                spread(px).and(quarter(px)).and(size_in_range(size_mm))
            }
            Self::RatePost { px, size_mm, .. } => {
                outright(px).and(quarter(px)).and(size_in_range(size_mm))
            }
            Self::TwoWay {
                instr,
                bid,
                offer,
                size_mm,
            } if !instr.is_package() => outright(bid)
                .and(outright(offer))
                .and(size_in_range(size_mm))
                .and(not_crossed(bid, offer)),
            // An FR–EA package is priced like a spread.
            Self::TwoWay {
                bid,
                offer,
                size_mm,
                ..
            }
            | Self::TwoWaySpread {
                bid,
                offer,
                size_mm,
                ..
            }
            | Self::TwoWayFly {
                bid,
                offer,
                size_mm,
                ..
            } => spread(bid)
                .and(spread(offer))
                .and(size_in_range(size_mm))
                .and(not_crossed(bid, offer)),
            Self::Aggress { size_mm, .. }
            | Self::AggressSpread { size_mm, .. }
            | Self::AggressFly { size_mm, .. }
            | Self::BondAggress { size_mm, .. }
            | Self::RateAggress { size_mm, .. }
            | Self::Interest { size_mm, .. }
            | Self::PlatformInterest { size_mm, .. }
            | Self::BondInterest { size_mm, .. }
            | Self::More { size_mm, .. } => size_in_range(size_mm),
            Self::AskColour { broker, .. } => known_broker(broker),
            Self::Axe { px, size_mm, .. } => {
                px.map_or(Ok(()), outright).and(size_in_range(size_mm))
            }
            Self::AxeQuote { px, .. } => outright(px),
            Self::Show {
                broker,
                px,
                size_mm,
                ..
            } => known_broker(broker)
                .and(outright(px))
                .and(size_in_range(size_mm)),
            Self::PassRfq { .. }
            | Self::Cancel { .. }
            | Self::CancelAll
            | Self::PullInterest { .. }
            | Self::JoinPlatform { .. }
            | Self::DeclinePlatform { .. }
            | Self::LeavePlatform { .. }
            | Self::PullPlatform { .. }
            | Self::PullBondInterest { .. }
            | Self::AxeOff { .. }
            | Self::AxeDeal { .. }
            | Self::AxePass { .. }
            | Self::Deal { .. }
            | Self::DealOnly { .. }
            | Self::Repeat { .. }
            | Self::Private { .. }
            | Self::Spin { .. }
            | Self::Withdraw { .. }
            | Self::NoMore { .. }
            | Self::Join { .. } => Ok(()),
        }
    }
}

impl Command {
    /// The instrument of a command of the swap screens, if it names one.
    fn swap_instrument(&self) -> Option<Instrument> {
        match *self {
            Self::Post { instr, .. }
            | Self::TwoWay { instr, .. }
            | Self::Aggress { instr, .. }
            | Self::Interest { instr, .. }
            | Self::Axe { instr, .. }
            | Self::Show { instr, .. }
            | Self::AskColour { instr, .. } => Some(instr),
            Self::PullInterest { instr } => instr,
            Self::PlatformInterest {
                line: PlatformLine::Outright(instr),
                ..
            } => Some(instr),
            _ => None,
        }
    }
}

fn in_range(px: Bp8, max: Bp8, text: impl Fn(Bp8) -> String) -> Result<(), String> {
    if px.0.unsigned_abs() > max.0.unsigned_abs() {
        let (px, max) = (text(px), text(max));
        return Err(format!("price {px} is beyond ±{max}"));
    }
    Ok(())
}

/// Not larger than any size there is; the venues refuse one that is not positive.
fn size_in_range(size_mm: i64) -> Result<(), String> {
    if size_mm > MAX_SIZE_MM {
        return Err(format!("size {size_mm}mm is beyond {MAX_SIZE_MM}mm"));
    }
    Ok(())
}

fn known_broker(broker: BrokerId) -> Result<(), String> {
    if broker.exists() {
        Ok(())
    } else {
        Err(no_broker(&broker.0.to_string()))
    }
}

fn no_broker(s: &str) -> String {
    format!("no broker @{s} (1 to {BROKERS})")
}

/// Bond screens trade on the quarter of a bp (D).
fn quarter(px: Bp8) -> Result<(), String> {
    if on_quarter(px) {
        Ok(())
    } else {
        let px = spread_px_text(px);
        Err(format!("price {px} bp is not on the quarter of a bp"))
    }
}

fn not_crossed(bid: Bp8, offer: Bp8) -> Result<(), String> {
    if bid >= offer {
        return Err("bid must be below offer".into());
    }
    Ok(())
}

/// Error for input that is not a valid trading command.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ParseCommandError(pub String);

fn err(msg: impl Into<String>) -> ParseCommandError {
    ParseCommandError(msg.into())
}

fn instr(s: &str) -> Result<Instrument, ParseCommandError> {
    s.parse::<Instrument>().map_err(|e| err(e.to_string()))
}

/// A price on `instr`: an FR–EA spread is written like a spread, may be negative.
fn px_on(instr: Instrument, s: &str) -> Result<Bp8, ParseCommandError> {
    if instr.is_package() {
        spread_px(s)
    } else {
        px(s)
    }
}

fn px(s: &str) -> Result<Bp8, ParseCommandError> {
    s.parse().map_err(|e| err(format!("{e}")))
}

/// What an order is on.
enum Target {
    Outright(Instrument),
    Spread(SpreadId),
    Fly(FlyId),
    /// A linker or its breakeven, by code; the sim knows the universe.
    Bond(String, BondBook),
    /// A fixing or a roll.
    Rate(PlatformLine),
}

/// A fixing or a roll typed: `mar27`, `roll10y`.
fn rate_line(s: &str) -> Option<PlatformLine> {
    s.parse().ok().filter(|l: &PlatformLine| l.is_rate())
}

fn target(s: &str) -> Result<Target, ParseCommandError> {
    // Before the bonds: `mar27` and `roll10y` read as codes.
    if let Some(line) = rate_line(s) {
        return Ok(Target::Rate(line));
    }
    if let Ok(fly) = s.parse() {
        return Ok(Target::Fly(fly));
    }
    if let Ok(spread) = s.parse() {
        return Ok(Target::Spread(spread));
    }
    match (instr(s), parse_bond_target(s)) {
        (Ok(instr), _) => Ok(Target::Outright(instr)),
        (Err(_), Some((code, book))) => Ok(Target::Bond(code, book)),
        (Err(e), None) => Err(e),
    }
}

fn spread_px(s: &str) -> Result<Bp8, ParseCommandError> {
    parse_spread_px(s).map_err(|e| err(e.to_string()))
}

/// A fly's size: [`DEFAULT_FLY_MM`] when omitted (whole lots).
fn fly_size(s: Option<&&str>) -> Result<i64, ParseCommandError> {
    s.map_or(Ok(DEFAULT_FLY_MM), |s| size(Some(s)))
}

/// A yield or a breakeven on a bond screen: bp on the quarter, may be negative.
fn bond_px(s: &str) -> Result<Bp8, ParseCommandError> {
    let bad = || {
        err(format!(
            "bad price `{s}`: in bp, on the quarter (85.25, -25.5)"
        ))
    };
    parse_spread_px(s)
        .ok()
        .filter(|px| on_quarter(*px))
        .ok_or_else(bad)
}

fn size(s: Option<&&str>) -> Result<i64, ParseCommandError> {
    match s {
        None => Ok(DEFAULT_CLIP_MM),
        Some(s) => s
            .trim_end_matches("mm")
            .parse::<i64>()
            .ok()
            .filter(|v| *v > 0)
            .ok_or_else(|| err(format!("bad size `{s}` (EUR mm, positive integer)"))),
    }
}

fn id(s: Option<&&str>) -> Result<u64, ParseCommandError> {
    s.and_then(|s| s.trim_start_matches('#').parse().ok())
        .ok_or_else(|| err("expected an id"))
}

/// `10y 245 bid 25 @2`: a price given to a broker.
fn show(words: &[&str]) -> Result<Command, ParseCommandError> {
    let instr = match target(words[0])? {
        Target::Outright(instr) => instr,
        Target::Spread(_) | Target::Fly(_) | Target::Bond(..) | Target::Rate(_) => {
            return Err(err("only outrights are given to a broker"));
        }
    };
    let side = shown_side(words[2])
        .ok_or_else(|| err(format!("bad side `{}` (bid or offer)", words[2])))?;
    let (size_word, broker) = match words[3..] {
        [] => (None, None),
        [b] if b.starts_with('@') => (None, Some(b)),
        [s] => (Some(s), None),
        [s, b] => (Some(s), Some(b)),
        _ => return Err(err("a price given to a broker: wrong number of arguments")),
    };
    let broker = match broker {
        None => BrokerId::DEFAULT,
        Some(b) => {
            let b = b.trim_start_matches('@');
            BrokerId(b.parse().map_err(|_| err(no_broker(b)))?)
        }
    };
    Ok(Command::Show {
        broker,
        instr,
        side,
        px: px(words[1])?,
        size_mm: size(size_word.as_ref())?,
    })
}

/// `@2`.
fn broker(s: &str) -> Result<BrokerId, ParseCommandError> {
    let n = s
        .strip_prefix('@')
        .ok_or_else(|| err(format!("no broker @{s} without its @")))?;
    Ok(BrokerId(n.parse().map_err(|_| err(no_broker(n)))?))
}

/// `#3 25 buy`: the number of a work-up, a size, a side, any of them left out.
fn more(words: &[&str]) -> Result<Command, ParseCommandError> {
    let (workup_id, words) = match words {
        [n, rest @ ..] if n.starts_with('#') => (Some(id(Some(n))?), rest),
        _ => (None, words),
    };
    let side_of = |s: &str| match s.to_ascii_lowercase().as_str() {
        "buy" => Some(Side::Buy),
        "sell" => Some(Side::Sell),
        _ => None,
    };
    let (size_word, side) = match words {
        [] => (None, None),
        [w] => match side_of(w) {
            None => (Some(w), None),
            side => (None, side),
        },
        [w, s] => {
            let side = side_of(s).ok_or_else(|| err(format!("bad side `{s}` (buy or sell)")))?;
            (Some(w), Some(side))
        }
        _ => return Err(err("`more`: wrong number of arguments")),
    };
    Ok(Command::More {
        workup_id,
        size_mm: size(size_word)?,
        side,
    })
}

/// `10y buy 25 @244+7`, `off 2`, `deal 4`, `pass 4`, `quote 4 244+7`.
fn axe(words: &[&str]) -> Result<Command, ParseCommandError> {
    let wrong = || err("`axe`: wrong number of arguments");
    let verb = words.first().ok_or_else(wrong)?.to_ascii_lowercase();
    if matches!(verb.as_str(), "off" | "deal" | "pass" | "quote") {
        let n = if verb == "quote" { 3 } else { 2 };
        if words.len() != n {
            return Err(wrong());
        }
        let id = id(words.get(1))?;
        return Ok(match verb.as_str() {
            "off" => Command::AxeOff { axe_id: id },
            "deal" => Command::AxeDeal { enquiry_id: id },
            "pass" => Command::AxePass { enquiry_id: id },
            _ => Command::AxeQuote {
                enquiry_id: id,
                px: px(words[2])?,
            },
        });
    }
    let (words, at) = match words {
        [rest @ .., last] if last.starts_with('@') => (rest, Some(px(&last[1..])?)),
        _ => (words, None),
    };
    if !(2..=3).contains(&words.len()) {
        return Err(wrong());
    }
    Ok(Command::Axe {
        instr: instr(words[0])?,
        side: bought_or_sold(words[1])?,
        size_mm: size(words.get(2))?,
        px: at,
    })
}

fn bought_or_sold(s: &str) -> Result<Side, ParseCommandError> {
    match s.to_ascii_lowercase().as_str() {
        "buy" => Ok(Side::Buy),
        "sell" => Ok(Side::Sell),
        s => Err(err(format!("bad side `{s}` (buy or sell)"))),
    }
}

fn platform_line(s: &str) -> Result<PlatformLine, ParseCommandError> {
    s.parse().map_err(|e| err(format!("{e}")))
}

fn shown_side(s: &str) -> Option<Side> {
    match s.to_ascii_lowercase().as_str() {
        "bid" | "b" => Some(Side::Buy),
        "offer" | "o" => Some(Side::Sell),
        _ => None,
    }
}

impl std::str::FromStr for Command {
    type Err = ParseCommandError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let cmd = parse(input)?;
        cmd.check().map_err(err)?;
        Ok(cmd)
    }
}

/// A price typed with a fraction, `244 7/8`: two words, which no command takes. On a spread,
/// `spread_px` says how it is written.
fn no_fraction(t: &[&str]) -> Result<(), ParseCommandError> {
    let on_a_spread = t
        .iter()
        .any(|w| w.parse::<SpreadId>().is_ok() || w.parse::<FlyId>().is_ok());
    for pair in t.windows(2) {
        let bp = pair[0].trim_start_matches('-');
        let whole = !bp.is_empty() && bp.bytes().all(|b| b.is_ascii_digit());
        if whole && pair[1].contains('/') {
            let typed = pair.join(" ");
            let refusal = if on_a_spread {
                spread_px(&typed).err()
            } else {
                px(&typed).err()
            };
            return refusal.map_or(Ok(()), Err);
        }
    }
    Ok(())
}

fn parse(input: &str) -> Result<Command, ParseCommandError> {
    let t: Vec<&str> = input.split_whitespace().collect();
    no_fraction(&t)?;
    let Some(verb) = t.first() else {
        return Err(err("empty command"));
    };
    let arity = |min: usize, max: usize| {
        if t.len() < min || t.len() > max {
            Err(err(format!("`{verb}`: wrong number of arguments")))
        } else {
            Ok(())
        }
    };
    match verb.to_ascii_lowercase().as_str() {
        "q" | "quote" => {
            arity(3, 3)?;
            Ok(Command::QuoteRfq {
                rfq_id: id(t.get(1))?,
                px: px(t[2])?,
            })
        }
        "pass" => {
            arity(2, 2)?;
            Ok(Command::PassRfq {
                rfq_id: id(t.get(1))?,
            })
        }
        v @ ("bid" | "b" | "offer" | "o") => {
            arity(3, 4)?;
            let side = if v.starts_with('b') {
                Side::Buy
            } else {
                Side::Sell
            };
            Ok(match target(t[1])? {
                Target::Outright(instr) => Command::Post {
                    instr,
                    side,
                    px: px_on(instr, t[2])?,
                    size_mm: size(t.get(3))?,
                },
                Target::Spread(spread) => Command::PostSpread {
                    spread,
                    side,
                    px: spread_px(t[2])?,
                    size_mm: size(t.get(3))?,
                },
                Target::Fly(fly) => Command::PostFly {
                    fly,
                    side,
                    px: spread_px(t[2])?,
                    size_mm: fly_size(t.get(3))?,
                },
                Target::Bond(code, book) => Command::BondPost {
                    code,
                    book,
                    side,
                    px: bond_px(t[2])?,
                    size_mm: size(t.get(3))?,
                },
                Target::Rate(line) => Command::RatePost {
                    line,
                    side,
                    px: bond_px(t[2])?,
                    size_mm: size(t.get(3))?,
                },
            })
        }
        v @ ("mine" | "yours") if t.len() == 1 => Ok(Command::DealOnly {
            side: if v == "mine" { Side::Buy } else { Side::Sell },
        }),
        v @ ("lift" | "mine" | "hit" | "yours") => {
            arity(2, 3)?;
            let side = if matches!(v, "lift" | "mine") {
                Side::Buy
            } else {
                Side::Sell
            };
            let target = target(t[1])?;
            let size_mm = match target {
                Target::Fly(_) => fly_size(t.get(2))?,
                _ => size(t.get(2))?,
            };
            Ok(match target {
                Target::Outright(instr) => Command::Aggress {
                    instr,
                    side,
                    size_mm,
                },
                Target::Spread(spread) => Command::AggressSpread {
                    spread,
                    side,
                    size_mm,
                },
                Target::Fly(fly) => Command::AggressFly { fly, side, size_mm },
                Target::Bond(code, book) => Command::BondAggress {
                    code,
                    book,
                    side,
                    size_mm,
                },
                Target::Rate(line) => Command::RateAggress {
                    line,
                    side,
                    size_mm,
                },
            })
        }
        "cxl" | "cancel" => {
            arity(2, 2)?;
            if t[1].eq_ignore_ascii_case("all") {
                Ok(Command::CancelAll)
            } else {
                Ok(Command::Cancel {
                    order_id: id(t.get(1))?,
                })
            }
        }
        "show" => {
            arity(4, 6)?;
            show(&t[1..])
        }
        v @ ("deal" | "repeat" | "private" | "spin" | "withdraw") => {
            arity(2, 2)?;
            let id = id(t.get(1))?;
            Ok(match v {
                "deal" => Command::Deal { check_id: id },
                "repeat" => Command::Repeat { check_id: id },
                "private" => Command::Private { show_id: id },
                "spin" => Command::Spin { show_id: id },
                _ => Command::Withdraw { show_id: id },
            })
        }
        "ask" => {
            arity(2, 3)?;
            let broker = match t.get(2) {
                None => BrokerId::DEFAULT,
                Some(b) => broker(b)?,
            };
            Ok(Command::AskColour {
                broker,
                instr: instr(t[1])?,
            })
        }
        "more" => {
            arity(1, 4)?;
            more(&t[1..])
        }
        v @ ("no" | "in") => {
            arity(1, 2)?;
            let workup_id = t.get(1).map(|s| id(Some(s))).transpose()?;
            Ok(if v == "no" {
                Command::NoMore { workup_id }
            } else {
                Command::Join { workup_id }
            })
        }
        "int" if t.get(1).is_some_and(|w| w.starts_with('#')) => {
            arity(4, 5)?;
            let (platform_id, side, size_mm) =
                (id(t.get(1))?, bought_or_sold(t[3])?, size(t.get(4))?);
            Ok(match (platform_line(t[2]), parse_bond_target(t[2])) {
                (Err(_), Some((code, book))) => Command::BondInterest {
                    platform_id: Some(platform_id),
                    code,
                    book,
                    side,
                    size_mm,
                },
                (line, _) => Command::PlatformInterest {
                    platform_id,
                    line: line?,
                    side,
                    size_mm,
                },
            })
        }
        "pull" if t.get(1).is_some_and(|w| w.starts_with('#')) => {
            arity(2, 3)?;
            let platform_id = id(t.get(1))?;
            if let Some((code, book)) = t
                .get(2)
                .filter(|s| platform_line(s).is_err())
                .and_then(|s| parse_bond_target(s))
            {
                return Ok(Command::PullBondInterest {
                    platform_id: Some(platform_id),
                    code,
                    book,
                });
            }
            let line = t.get(2).map(|s| platform_line(s)).transpose()?;
            Ok(Command::PullPlatform { platform_id, line })
        }
        v @ ("join" | "decline" | "leave") => {
            arity(2, 2)?;
            let platform_id = id(t.get(1))?;
            Ok(match v {
                "join" => Command::JoinPlatform { platform_id },
                "decline" => Command::DeclinePlatform { platform_id },
                _ => Command::LeavePlatform { platform_id },
            })
        }
        "axe" => axe(&t[1..]),
        "int" | "pull" if t.get(1).is_some_and(|w| rate_line(w).is_some()) => Err(err(format!(
            "a fixing or a roll is on a platform by its id: {verb} #3 {} ...",
            t[1]
        ))),
        "int" => {
            arity(3, 4)?;
            let (side, size_mm) = (bought_or_sold(t[2])?, size(t.get(3))?);
            Ok(match (instr(t[1]), parse_bond_target(t[1])) {
                (Err(_), Some((code, book))) => Command::BondInterest {
                    platform_id: None,
                    code,
                    book,
                    side,
                    size_mm,
                },
                (instr, _) => Command::Interest {
                    instr: instr?,
                    side,
                    size_mm,
                },
            })
        }
        "pull" => {
            arity(2, 2)?;
            if t[1].eq_ignore_ascii_case("all") {
                return Ok(Command::PullInterest { instr: None });
            }
            Ok(match (instr(t[1]), parse_bond_target(t[1])) {
                (Err(_), Some((code, book))) => Command::PullBondInterest {
                    platform_id: None,
                    code,
                    book,
                },
                (instr, _) => Command::PullInterest {
                    instr: Some(instr?),
                },
            })
        }
        _ if t.get(2).is_some_and(|s| shown_side(s).is_some()) => show(&t),
        _ => {
            // Two-way: `10y 244.875/245.125 25` or `5s10s 8.5/9 25`
            arity(2, 3)?;
            let on = target(t[0])?;
            if let Target::Bond(..) | Target::Rate(_) = on {
                return Err(err(
                    "on a bond, a fixing or a roll, bid and offer one at a time",
                ));
            }
            let (b, o) = t[1]
                .split_once('/')
                .ok_or_else(|| err(format!("unknown command `{verb}`")))?;
            let (bid, offer) = match on {
                Target::Outright(instr) => (px_on(instr, b)?, px_on(instr, o)?),
                Target::Spread(_) | Target::Fly(_) | Target::Bond(..) | Target::Rate(_) => {
                    (spread_px(b)?, spread_px(o)?)
                }
            };
            let size_mm = match on {
                Target::Fly(_) => fly_size(t.get(2))?,
                _ => size(t.get(2))?,
            };
            Ok(match on {
                Target::Outright(instr) => Command::TwoWay {
                    instr,
                    bid,
                    offer,
                    size_mm,
                },
                Target::Spread(spread) => Command::TwoWaySpread {
                    spread,
                    bid,
                    offer,
                    size_mm,
                },
                Target::Fly(fly) => Command::TwoWayFly {
                    fly,
                    bid,
                    offer,
                    size_mm,
                },
                Target::Bond(..) | Target::Rate(_) => unreachable!("refused above"),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Tenor;

    fn c(s: &str) -> Command {
        s.parse().unwrap()
    }
    fn ten() -> Instrument {
        Instrument::HicpZc(Tenor::years(10).unwrap())
    }

    #[test]
    fn parses_trader_syntax() {
        assert_eq!(
            c("q 12 244.875"),
            Command::QuoteRfq {
                rfq_id: 12,
                px: Bp8(1959)
            }
        );
        assert_eq!(
            c("quote #12 244.875"),
            Command::QuoteRfq {
                rfq_id: 12,
                px: Bp8(1959)
            }
        );
        assert_eq!(c("pass 3"), Command::PassRfq { rfq_id: 3 });
        assert_eq!(
            c("bid 10y 244.875 50"),
            Command::Post {
                instr: ten(),
                side: Side::Buy,
                px: Bp8(1959),
                size_mm: 50
            }
        );
        assert_eq!(
            c("offer 10y 245.125"),
            Command::Post {
                instr: ten(),
                side: Side::Sell,
                px: Bp8(1961),
                size_mm: 25
            }
        );
        assert_eq!(
            c("10y 244.875/245.125 25"),
            Command::TwoWay {
                instr: ten(),
                bid: Bp8(1959),
                offer: Bp8(1961),
                size_mm: 25
            }
        );
        assert_eq!(
            c("lift 10y 25"),
            Command::Aggress {
                instr: ten(),
                side: Side::Buy,
                size_mm: 25
            }
        );
        assert_eq!(
            c("mine 10y"),
            Command::Aggress {
                instr: ten(),
                side: Side::Buy,
                size_mm: 25
            }
        );
        assert_eq!(
            c("yours 10y 10"),
            Command::Aggress {
                instr: ten(),
                side: Side::Sell,
                size_mm: 10
            }
        );
        assert_eq!(
            c("hit 10y 10mm"),
            Command::Aggress {
                instr: ten(),
                side: Side::Sell,
                size_mm: 10
            }
        );
        assert_eq!(c("cxl all"), Command::CancelAll);
        assert_eq!(c("cxl 7"), Command::Cancel { order_id: 7 });
    }

    #[test]
    fn parses_auction_interests() {
        let int = |side, size_mm| Command::Interest {
            instr: ten(),
            side,
            size_mm,
        };
        assert_eq!(c("int 10y buy 25"), int(Side::Buy, 25));
        assert_eq!(c("int 10y sell 50mm"), int(Side::Sell, 50));
        assert_eq!(c("INT 10Y SELL"), int(Side::Sell, DEFAULT_CLIP_MM));
        assert_eq!(c("pull 10y"), Command::PullInterest { instr: Some(ten()) });
        assert_eq!(c("pull all"), Command::PullInterest { instr: None });
        for cmd in [c("int 10y buy 25"), c("pull 10y"), c("pull all")] {
            let j = serde_json::to_string(&cmd).unwrap();
            assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), cmd);
        }
    }

    #[test]
    fn parses_platform_commands() {
        let platform_id = 3;
        let line = |s: &str| s.parse::<PlatformLine>().unwrap();
        for (text, cmd) in [
            ("join 3", Command::JoinPlatform { platform_id }),
            ("join #3", Command::JoinPlatform { platform_id }),
            ("DECLINE 3", Command::DeclinePlatform { platform_id }),
            ("leave 3", Command::LeavePlatform { platform_id }),
            (
                "int #3 5s10s sell 25",
                Command::PlatformInterest {
                    platform_id,
                    line: line("5s10s"),
                    side: Side::Sell,
                    size_mm: 25,
                },
            ),
            (
                "INT #3 10y buy",
                Command::PlatformInterest {
                    platform_id,
                    line: line("10y"),
                    side: Side::Buy,
                    size_mm: DEFAULT_CLIP_MM,
                },
            ),
            (
                "pull #3 5s10s",
                Command::PullPlatform {
                    platform_id,
                    line: Some(line("5s10s")),
                },
            ),
            (
                "pull #3",
                Command::PullPlatform {
                    platform_id,
                    line: None,
                },
            ),
            (
                "int #3 dbri33 buy 10",
                Command::BondInterest {
                    platform_id: Some(platform_id),
                    code: "DBRI33".into(),
                    book: BondBook::Linker,
                    side: Side::Buy,
                    size_mm: 10,
                },
            ),
            (
                "int oatei29be sell 20",
                Command::BondInterest {
                    platform_id: None,
                    code: "OATEI29".into(),
                    book: BondBook::Breakeven,
                    side: Side::Sell,
                    size_mm: 20,
                },
            ),
            (
                "pull #3 dbri33",
                Command::PullBondInterest {
                    platform_id: Some(platform_id),
                    code: "DBRI33".into(),
                    book: BondBook::Linker,
                },
            ),
            (
                "pull oatei29be",
                Command::PullBondInterest {
                    platform_id: None,
                    code: "OATEI29".into(),
                    book: BondBook::Breakeven,
                },
            ),
        ] {
            assert_eq!(c(text), cmd, "{text}");
            let j = serde_json::to_string(&cmd).unwrap();
            assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), cmd);
        }
        for bad in [
            "join",
            "join x",
            "leave 3 4",
            "int #3",
            "int #3 10y",
            "int #x 10y buy 25",
            "int #3 10y mine 25",
            "int #3 10y buy 0",
            "int #3 10y buy 25 8",
            "pull #x",
            "pull #3 bund",
            "pull #3 10y 25",
        ] {
            assert!(bad.parse::<Command>().is_err(), "{bad}");
        }
        assert!("int #3 10y buy 10001".parse::<Command>().is_err());
    }

    #[test]
    fn parses_axes() {
        let axe = |side, size_mm, px| Command::Axe {
            instr: ten(),
            side,
            size_mm,
            px,
        };
        for (text, cmd) in [
            ("axe 10y buy 25", axe(Side::Buy, 25, None)),
            ("axe 10y sell", axe(Side::Sell, DEFAULT_CLIP_MM, None)),
            (
                "axe 10y buy 25 @244.875",
                axe(Side::Buy, 25, Some(Bp8(1959))),
            ),
            (
                "AXE 10Y BUY @244.875",
                axe(Side::Buy, DEFAULT_CLIP_MM, Some(Bp8(1959))),
            ),
            ("axe off 2", Command::AxeOff { axe_id: 2 }),
            ("axe deal 4", Command::AxeDeal { enquiry_id: 4 }),
            ("axe pass #4", Command::AxePass { enquiry_id: 4 }),
            (
                "axe quote 4 244.875",
                Command::AxeQuote {
                    enquiry_id: 4,
                    px: Bp8(1959),
                },
            ),
        ] {
            assert_eq!(c(text), cmd, "{text}");
            let j = serde_json::to_string(&cmd).unwrap();
            assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), cmd);
        }
        for bad in [
            "axe",
            "axe 10y",
            "axe 10y 25",
            "axe 5s10s buy 25",
            "axe 10y buy 0",
            "axe 10y buy 25 244",
            "axe 10y buy 25 @2.45",
            "axe 10y buy 25 @244 1",
            "axe 10y buy 25 @16001+0",
            "axe off",
            "axe quote 4",
            "axe quote 4 2.45",
            "axe deal x",
        ] {
            assert!(bad.parse::<Command>().is_err(), "{bad}");
        }
    }

    #[test]
    fn parses_frcpi_commands() {
        let fr10 = Instrument::FrZc(Tenor::years(10).unwrap());
        let frea10 = Instrument::FrEa(Tenor::years(10).unwrap());
        assert_eq!(
            c("bid fr10y 190.5 10"),
            Command::Post {
                instr: fr10,
                side: Side::Buy,
                px: Bp8(1524),
                size_mm: 10
            }
        );
        assert_eq!(
            c("lift frea10y 10"),
            Command::Aggress {
                instr: frea10,
                side: Side::Buy,
                size_mm: 10
            }
        );
        // The FR–EA spread takes the spread syntax: negative prices.
        assert_eq!(
            c("offer FREA10Y -32.25 10"),
            Command::Post {
                instr: frea10,
                side: Side::Sell,
                px: Bp8(-258),
                size_mm: 10
            }
        );
        assert_eq!(
            c("frea10y -33/-32.5 10"),
            Command::TwoWay {
                instr: frea10,
                bid: Bp8(-264),
                offer: Bp8(-260),
                size_mm: 10
            }
        );
        assert_eq!(
            c("fr10y 190/190.5"),
            Command::TwoWay {
                instr: fr10,
                bid: Bp8(1520),
                offer: Bp8(1524),
                size_mm: DEFAULT_CLIP_MM
            }
        );
        // An FR–EA spread is bound like a spread, an FR outright like an outright.
        assert!("bid frea10y -1000.125 10".parse::<Command>().is_err());
        assert!("bid frea10y -999.875 10".parse::<Command>().is_ok());
        assert!("bid fr10y 2000.125 10".parse::<Command>().is_err());
        assert!("bid frx10y 190 10".parse::<Command>().is_err());
    }

    #[test]
    fn parses_spread_commands() {
        let s: SpreadId = "5s10s".parse().unwrap();
        let post = |side, px, size_mm| Command::PostSpread {
            spread: s,
            side,
            px: Bp8(px),
            size_mm,
        };
        assert_eq!(c("bid 5s10s 8.5 25"), post(Side::Buy, 68, 25));
        assert_eq!(c("offer 5s10s 8.5 10mm"), post(Side::Sell, 68, 10));
        assert_eq!(
            c("BID 5S10S -21.25"),
            post(Side::Buy, -170, DEFAULT_CLIP_MM)
        );
        let take = |side, size_mm| Command::AggressSpread {
            spread: s,
            side,
            size_mm,
        };
        assert_eq!(c("lift 5s10s 25"), take(Side::Buy, 25));
        assert_eq!(c("mine 5s10s"), take(Side::Buy, DEFAULT_CLIP_MM));
        assert_eq!(c("hit 5s10s 10"), take(Side::Sell, 10));
        assert_eq!(c("yours 5s10s 10"), take(Side::Sell, 10));
        let two_way = |bid, offer, size_mm| Command::TwoWaySpread {
            spread: s,
            bid: Bp8(bid),
            offer: Bp8(offer),
            size_mm,
        };
        assert_eq!(c("5s10s 8.5/9 25"), two_way(68, 72, 25));
        assert_eq!(
            c("5s10s -21.25/-20.5"),
            two_way(-170, -164, DEFAULT_CLIP_MM)
        );
        for cmd in [c("bid 5s10s 8.5 25"), c("lift 5s10s"), c("5s10s 8.5/9 25")] {
            let j = serde_json::to_string(&cmd).unwrap();
            assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), cmd);
        }
        for bad in [
            "bid 10s5s 8.5 25",
            "bid 5s10s 8.1 25",
            "bid 5s10s",
            "bid 5s10s 8.5 0",
            "bid 5s10s 8.5 25 1",
            "5s10s 9/8.5",
            "5s10s 8.5/8.5",
            "5s10s 8.5",
            "lift 5s10s 8.5",
            "int 5s10s buy 25",
            "pull 5s10s",
        ] {
            assert!(bad.parse::<Command>().is_err(), "{bad}");
        }
    }

    #[test]
    fn parses_bond_commands() {
        use crate::BondBook;
        let post = |code: &str, book, side, px, size_mm| Command::BondPost {
            code: code.into(),
            book,
            side,
            px: Bp8(px),
            size_mm,
        };
        // A linker in real yield (bp, may be negative), its breakeven in bp, face in mm.
        assert_eq!(
            c("bid dbri33 85.25 10"),
            post("DBRI33", BondBook::Linker, Side::Buy, 682, 10)
        );
        assert_eq!(
            c("offer DBRI30 -25.5"),
            post(
                "DBRI30",
                BondBook::Linker,
                Side::Sell,
                -204,
                DEFAULT_CLIP_MM
            )
        );
        assert_eq!(
            c("bid oatei36be 140.75 5"),
            post("OATEI36", BondBook::Breakeven, Side::Buy, 1126, 5)
        );
        let take = |code: &str, book, side, size_mm| Command::BondAggress {
            code: code.into(),
            book,
            side,
            size_mm,
        };
        assert_eq!(
            c("lift dbri33 10"),
            take("DBRI33", BondBook::Linker, Side::Buy, 10)
        );
        assert_eq!(
            c("hit btpei33be 5"),
            take("BTPEI33", BondBook::Breakeven, Side::Sell, 5)
        );
        assert_eq!(
            c("mine oatei29"),
            take("OATEI29", BondBook::Linker, Side::Buy, DEFAULT_CLIP_MM)
        );
        for cmd in [c("bid dbri33 85.25 10"), c("lift dbri33be 10")] {
            let j = serde_json::to_string(&cmd).unwrap();
            assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), cmd);
        }
        for (bad, says) in [
            ("bid dbri33 85.125 10", "quarter"),
            ("bid dbri33be 85.1 10", "on the quarter"),
            ("bid dbri33 2000 10", "beyond"),
            ("dbri33 85.5/85 10", "bid and offer"),
            ("show dbri33 85 bid 10", "only outrights"),
            ("int dbri33 buy 10 8", "wrong number"),
            ("lift dbri33 0", "bad size"),
        ] {
            let e = bad.parse::<Command>().unwrap_err();
            assert!(e.0.contains(says), "{bad}: {e}");
        }
    }

    #[test]
    fn parses_rate_commands() {
        let line: PlatformLine = "mar27".parse().unwrap();
        assert_eq!(
            c("bid Mar27 215.25 25"),
            Command::RatePost {
                line,
                side: Side::Buy,
                px: Bp8(1722),
                size_mm: 25
            }
        );
        // A negative rate is a rate.
        assert_eq!(
            c("offer mar27 -10.5"),
            Command::RatePost {
                line,
                side: Side::Sell,
                px: Bp8(-84),
                size_mm: DEFAULT_CLIP_MM
            }
        );
        assert_eq!(
            c("hit mar27 50"),
            Command::RateAggress {
                line,
                side: Side::Sell,
                size_mm: 50
            }
        );
        let roll: PlatformLine = "roll10y".parse().unwrap();
        assert_eq!(
            c("lift roll10y 25"),
            Command::RateAggress {
                line: roll,
                side: Side::Buy,
                size_mm: 25
            }
        );
        assert_eq!(
            c("bid roll10y 12.5 25"),
            Command::RatePost {
                line: roll,
                side: Side::Buy,
                px: Bp8(100),
                size_mm: 25
            }
        );
        assert_eq!(
            c("int #3 mar27 buy 25"),
            Command::PlatformInterest {
                platform_id: 3,
                line,
                side: Side::Buy,
                size_mm: 25
            }
        );
        assert_eq!(
            c("pull #9 roll10y"),
            Command::PullPlatform {
                platform_id: 9,
                line: Some(roll)
            }
        );
        for cmd in [c("bid mar27 215.25 25"), c("lift roll10y 25")] {
            let j = serde_json::to_string(&cmd).unwrap();
            assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), cmd);
        }
        for (bad, says) in [
            ("bid mar27 215.1 25", "quarter"),
            ("bid mar27 2500 25", "beyond"),
            ("mar27 215/215.5 25", "one at a time"),
            ("roll10y 12/12.5 25", "one at a time"),
            ("show mar27 215 bid 25", "only outrights"),
            ("int mar27 buy 25", "by its id"),
            ("pull roll10y", "by its id"),
        ] {
            let e = bad.parse::<Command>().unwrap_err();
            assert!(e.0.contains(says), "{bad}: {e}");
        }
    }

    #[test]
    fn a_swap_command_on_a_bond_is_refused() {
        // Only an edited journal can hold one: bonds trade by their code.
        let bond = Instrument::Bond(crate::BondId(3));
        for cmd in [
            Command::Post {
                instr: bond,
                side: Side::Buy,
                px: Bp8(8),
                size_mm: 10,
            },
            Command::Aggress {
                instr: bond,
                side: Side::Buy,
                size_mm: 10,
            },
            Command::Interest {
                instr: bond,
                side: Side::Buy,
                size_mm: 10,
            },
            Command::PullInterest { instr: Some(bond) },
            Command::AskColour {
                broker: BrokerId::DEFAULT,
                instr: bond,
            },
        ] {
            let e = cmd.check().unwrap_err();
            assert!(e.contains("by its code"), "{cmd:?}: {e}");
        }
    }

    #[test]
    fn parses_prices_given_to_a_broker() {
        let show = |broker, side, px, size_mm| Command::Show {
            broker: BrokerId(broker),
            instr: ten(),
            side,
            px: Bp8(px),
            size_mm,
        };
        assert_eq!(c("show 10y 245 bid 25"), show(1, Side::Buy, 1960, 25));
        assert_eq!(c("10y 245 bid 25"), c("show 10y 245 bid 25"));
        assert_eq!(c("10Y 245.125 OFFER 10mm"), show(1, Side::Sell, 1961, 10));
        assert_eq!(c("10y 244.875 offer"), show(1, Side::Sell, 1959, 25));
        assert_eq!(
            c("SHOW 10y 245 b"),
            show(1, Side::Buy, 1960, DEFAULT_CLIP_MM)
        );
        assert_eq!(c("10y 245 o 5"), show(1, Side::Sell, 1960, 5));
        // Another broker than the first.
        assert_eq!(c("show 10y 245 bid 25 @2"), show(2, Side::Buy, 1960, 25));
        assert_eq!(
            c("10y 245 bid @3"),
            show(3, Side::Buy, 1960, DEFAULT_CLIP_MM)
        );
    }

    #[test]
    fn parses_answers_to_a_broker() {
        for (text, cmd) in [
            ("deal 4", Command::Deal { check_id: 4 }),
            ("DEAL #4", Command::Deal { check_id: 4 }),
            ("repeat 4", Command::Repeat { check_id: 4 }),
            ("private 4", Command::Private { show_id: 4 }),
            ("spin 4", Command::Spin { show_id: 4 }),
            ("withdraw #4", Command::Withdraw { show_id: 4 }),
            ("mine", Command::DealOnly { side: Side::Buy }),
            ("Yours", Command::DealOnly { side: Side::Sell }),
        ] {
            assert_eq!(c(text), cmd, "{text}");
            let j = serde_json::to_string(&cmd).unwrap();
            assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), cmd);
        }
        let shown = c("show 10y 245 bid 25 @2");
        let j = serde_json::to_string(&shown).unwrap();
        assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), shown);
    }

    #[test]
    fn parses_colour_and_work_up_commands() {
        let ask = |b| Command::AskColour {
            broker: BrokerId(b),
            instr: ten(),
        };
        let more = |workup_id, size_mm, side| Command::More {
            workup_id,
            size_mm,
            side,
        };
        for (text, cmd) in [
            ("ask 10y", ask(1)),
            ("ASK 10Y @2", ask(2)),
            ("more 25", more(None, 25, None)),
            ("more", more(None, DEFAULT_CLIP_MM, None)),
            ("more 40mm buy", more(None, 40, Some(Side::Buy))),
            ("more sell", more(None, DEFAULT_CLIP_MM, Some(Side::Sell))),
            ("More #3 10", more(Some(3), 10, None)),
            ("more #3 10 SELL", more(Some(3), 10, Some(Side::Sell))),
            ("no", Command::NoMore { workup_id: None }),
            ("no #3", Command::NoMore { workup_id: Some(3) }),
            ("no 3", Command::NoMore { workup_id: Some(3) }),
            ("in", Command::Join { workup_id: None }),
            ("in #3", Command::Join { workup_id: Some(3) }),
        ] {
            assert_eq!(c(text), cmd, "{text}");
            let j = serde_json::to_string(&cmd).unwrap();
            assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), cmd);
        }
    }

    #[test]
    fn bad_broker_commands_are_refused_and_say_why() {
        for (bad, says) in [
            ("ask", "wrong number of arguments"),
            ("ask 10x", "unknown instrument"),
            ("ask 10y @4", "no broker @4 (1 to 3)"),
            ("ask 10y 2", "no broker @2 without its @"),
            ("more 0", "bad size"),
            ("more 10001", "size 10001mm is beyond"),
            ("more 25 up", "bad side `up` (buy or sell)"),
            ("more #x 25", "expected an id"),
            ("more #3 25 buy now", "wrong number of arguments"),
            ("no more", "expected an id"),
            ("in 10y", "expected an id"),
            ("show 10y 245", "wrong number of arguments"),
            ("show 10y 245 25", "bad side `25` (bid or offer)"),
            ("show 10y bid 245 25", "bad side `245` (bid or offer)"),
            ("show 5s10s 8 bid", "only outrights are given to a broker"),
            ("5s10s 8 bid 25", "only outrights are given to a broker"),
            ("show 10y 245 bid 0", "bad size"),
            ("show 10y 245 bid 10001", "size 10001mm is beyond"),
            ("show 10y 2000.125 bid", "beyond ±2000.000 bp"),
            ("show 10y 2.45 bid", "prices are in bp"),
            ("10y 2.45 bid 25", "prices are in bp"),
            ("show 10y 245 bid 25 @0", "no broker @0 (1 to 3)"),
            ("show 10y 245 bid 25 @4", "no broker @4 (1 to 3)"),
            ("show 10y 245 bid 25 @x", "no broker @x (1 to 3)"),
            ("show 10y 245 bid @2 25", "bad size `@2`"),
            ("show 10y 245 bid 25 @2 7", "wrong number of arguments"),
            ("10y 245 bid 25 @2 7", "wrong number of arguments"),
            ("10y 245", "unknown command"),
            ("10y 245 25", "unknown command"),
            ("deal", "wrong number of arguments"),
            ("deal x", "expected an id"),
            ("repeat", "wrong number of arguments"),
            ("private 4 5", "wrong number of arguments"),
            ("spin", "wrong number of arguments"),
            ("withdraw all", "expected an id"),
            ("lift", "wrong number of arguments"),
            ("hit", "wrong number of arguments"),
        ] {
            let e = bad.parse::<Command>().unwrap_err();
            assert!(e.0.contains(says), "{bad}: {e}");
        }
        // Not typed.
        let show = |broker, px, size_mm| Command::Show {
            broker: BrokerId(broker),
            instr: ten(),
            side: Side::Buy,
            px: Bp8(px),
            size_mm,
        };
        assert!(show(1, 1960, 25).check().is_ok());
        for bad in [
            show(0, 1960, 25),
            show(4, 1960, 25),
            show(1, 16_001, 25),
            show(1, 1960, 10_001),
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn prices_and_sizes_out_of_any_range_are_refused() {
        for ok in [
            "bid 5s10s 1000",
            "offer 5s10s -1000",
            "5s10s -1000/1000",
            "bid 10y 2000",
            "offer 10y -2000",
            "10y -2000/2000 10000",
            "q 1 2000",
            "lift 10y 10000",
            "hit 5s10s 10000",
            "int 10y sell 10000",
        ] {
            assert!(ok.parse::<Command>().is_ok(), "{ok}");
        }
        for (bad, says) in [
            ("bid 5s10s 1000.125", "1000.125 bp"),
            ("offer 5s10s -1000.125", "1000.125 bp"),
            ("5s10s -1000.125/8", "beyond"),
            ("5s10s 8/1000.125", "beyond"),
            ("bid 5s10s 1000000000000000.000 25", "beyond"),
            ("bid 5s10s 9223372036854775.000 25", "beyond"),
            ("bid 10y 2000.125", "2000.125 bp is beyond ±2000.000 bp"),
            ("offer 10y -2000.125", "-2000.125 bp"),
            ("10y -2000.125/2", "beyond"),
            ("10y 2/2000.125", "beyond"),
            ("q 1 2000.125", "beyond"),
            ("q 1 9223372036854775807.875", "price"),
            ("bid 10y 9223372036854775807.875", "price"),
            ("bid 10y -9223372036854775807", "price"),
            ("lift 10y 10001", "size"),
            ("hit 5s10s 10001", "size"),
            ("bid 10y 2 10001", "size"),
            ("5s10s 8/9 10001", "size"),
            ("bid 5s10s 8 9223372036854775807", "size"),
            ("int 10y buy 10001", "size"),
        ] {
            let e = bad.parse::<Command>().unwrap_err();
            assert!(e.0.contains(says), "{bad}: {e}");
        }
    }

    #[test]
    fn commands_that_are_not_typed_are_checked_too() {
        let s: SpreadId = "5s10s".parse().unwrap();
        for px in [Bp8(i64::MAX), Bp8(i64::MIN), Bp8(8_001), Bp8(-8_001)] {
            for size_mm in [1, i64::MAX] {
                let two = |bid, offer| Command::TwoWaySpread {
                    spread: s,
                    bid,
                    offer,
                    size_mm,
                };
                let post = Command::PostSpread {
                    spread: s,
                    side: Side::Buy,
                    px,
                    size_mm,
                };
                for cmd in [post, two(px, Bp8(8_000)), two(Bp8(-8_000), px)] {
                    assert!(cmd.check().is_err(), "{cmd:?}");
                }
            }
        }
        for px in [Bp8(i64::MAX), Bp8(i64::MIN), Bp8(16_001), Bp8(-16_001)] {
            let post = Command::Post {
                instr: ten(),
                side: Side::Sell,
                px,
                size_mm: 1,
            };
            let quote = Command::QuoteRfq { rfq_id: 1, px };
            assert!(post.check().is_err() && quote.check().is_err());
        }
        for size_mm in [10_001, i64::MAX] {
            let (instr, side) = (ten(), Side::Buy);
            for cmd in [
                Command::Aggress {
                    instr,
                    side,
                    size_mm,
                },
                Command::AggressSpread {
                    spread: s,
                    side,
                    size_mm,
                },
                Command::Interest {
                    instr,
                    side,
                    size_mm,
                },
            ] {
                assert!(cmd.check().unwrap_err().contains("size"));
            }
        }
    }

    #[test]
    fn a_crossed_two_way_is_refused() {
        let s: SpreadId = "5s10s".parse().unwrap();
        for (bid, offer, ok) in [(8, 9, true), (8, 8, false), (9, 8, false)] {
            let (bid, offer, size_mm) = (Bp8(bid), Bp8(offer), 10);
            let outright = Command::TwoWay {
                instr: ten(),
                bid,
                offer,
                size_mm,
            };
            let spread = Command::TwoWaySpread {
                spread: s,
                bid,
                offer,
                size_mm,
            };
            for cmd in [outright, spread] {
                assert_eq!(cmd.check().is_ok(), ok, "{cmd:?}");
            }
        }
    }

    #[test]
    fn rejects_bad_input() {
        for bad in [
            "int",
            "int 10y",
            "int 10y 25",
            "int 10y mine 25",
            "int 10y buy 0",
            "int 10y buy -5",
            "int 10y buy 25 244",
            "pull",
            "pull 7",
            "pull 10y 25",
            "",
            "q 12",
            "q x 245",
            "bid 10y 244.81 25",
            "10y 246/245 25",
            "hit 10y -5",
            "lift 11m",
            "foo bar",
        ] {
            assert!(bad.parse::<Command>().is_err(), "{bad}");
        }
    }

    // 2.45 bp is 19.6 ticks and 2.0875 bp has four decimals: no percent gets through by habit.
    #[test]
    fn a_percent_typed_by_habit_is_refused_in_every_outright_command() {
        for bad in [
            "q 12 2.45",
            "bid 10y 2.45 25",
            "offer 10y 2.0875",
            "10y 2.44875/2.45125 25",
            "10y 2.44/2.45 25",
        ] {
            let e = bad.parse::<Command>().unwrap_err();
            assert!(e.0.contains("prices are in bp"), "{bad}: {e}");
        }
    }

    // Decision of 2026-11-25: only decimals, and the refusal shows them.
    #[test]
    fn a_short_form_is_refused_in_every_command_and_told_how_to_write_it() {
        for (bad, says) in [
            ("q 12 244+7", "write 244.875"),
            ("q 12 244 7/8", "write 244.875"),
            ("bid 10y 244+7 25", "write 244.875"),
            ("bid 10y 244 7/8", "write 244.875"),
            ("bid 10y 244 7/8 25", "write 244.875"),
            ("10y 244+7/245+1 25", "write 244.875"),
            ("10y 244 7/8 / 245 1/8 25", "write 244.875"),
            ("show 10y 245+1 bid 25", "write 245.125"),
            ("show 10y 245 1/8 bid 25", "write 245.125"),
            ("offer 5s10s 8+4 25", "write 8.5"),
            ("offer 5s10s 8 1/2 25", "write 8.5"),
            ("5s10s -21+2/-20 25", "write -21.25"),
        ] {
            let e = bad.parse::<Command>().unwrap_err();
            assert!(e.0.contains(says), "{bad}: {e}");
        }
        // A two-way is no fraction.
        assert!("5s10s 1/2 25".parse::<Command>().is_ok());
        assert!("10y 1/8 25".parse::<Command>().is_ok());
    }

    // -0.125 bp = -1 tick, 0.125 = 1: a short rate may be negative.
    #[test]
    fn negative_outrights_parse() {
        assert_eq!(
            c("1y -0.125/0.125 10"),
            Command::TwoWay {
                instr: Instrument::HicpZc(Tenor::years(1).unwrap()),
                bid: Bp8(-1),
                offer: Bp8(1),
                size_mm: 10
            }
        );
    }

    #[test]
    fn serde_round_trip() {
        let cmd = c("10y 244.875/245.125 25");
        let j = serde_json::to_string(&cmd).unwrap();
        assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), cmd);
    }
    #[test]
    fn parses_fly_commands() {
        let f: FlyId = "2s5s10s".parse().unwrap();
        let post = |side, px, size_mm| Command::PostFly {
            fly: f,
            side,
            px: Bp8(px),
            size_mm,
        };
        // −3.5 bp = −28 eighths; 1.25 bp = 10.
        assert_eq!(c("bid 2s5s10s -3.5 25"), post(Side::Buy, -28, 25));
        assert_eq!(
            c("offer 2S5S10S 1.25"),
            post(Side::Sell, 10, DEFAULT_FLY_MM)
        );
        let take = |side, size_mm| Command::AggressFly {
            fly: f,
            side,
            size_mm,
        };
        assert_eq!(c("lift 2s5s10s 25"), take(Side::Buy, 25));
        assert_eq!(c("mine 2s5s10s"), take(Side::Buy, DEFAULT_FLY_MM));
        assert_eq!(c("hit 2s5s10s 10"), take(Side::Sell, 10));
        assert_eq!(c("yours 2s5s10s 10mm"), take(Side::Sell, 10));
        assert_eq!(
            c("2s5s10s -4/-3 25"),
            Command::TwoWayFly {
                fly: f,
                bid: Bp8(-32),
                offer: Bp8(-24),
                size_mm: 25,
            }
        );
        for cmd in [
            c("bid 2s5s10s -3.5 25"),
            c("lift 2s5s10s"),
            c("2s5s10s -4/-3"),
        ] {
            let j = serde_json::to_string(&cmd).unwrap();
            assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), cmd);
        }
        for bad in [
            "bid 5s2s10s -3.5 25",
            "bid 2s5s10s -3.1 25",
            "bid 2s5s10s -3+4 25",
            "bid 2s5s10s 3 1/2 25",
            "bid 2s5s10s 1000.125 25",
            "bid 2s5s10s -3.5 0",
            "2s5s10s -3/-4",
            "2s5s10s -3/-3",
            "lift 2s5s10s -3.5",
            "int 2s5s10s buy 25",
            "2s5s10s 3 bid 25",
        ] {
            assert!(bad.parse::<Command>().is_err(), "{bad}");
        }
    }
}
