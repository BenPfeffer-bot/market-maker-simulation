//! Trading venues: client RFQ engine, IDB order book, matching sessions, auctions,
//! prices given to a broker.

pub mod auction;
pub mod book;
pub mod broker;
pub mod colour;
pub mod platform;
pub mod rfq;
pub mod workup;

pub use auction::{Cross, Interest, MatchSession, Posted};
pub use book::{Fill, Order, OrderBook};
pub use broker::{Act, Answer, BrokerDesk, Reply, Screen, Show, ShowState};
pub use colour::ColourDesk;
pub use platform::{LineResult, PlatformPosted, PlatformSession};
pub use rfq::{Rfq, RfqEngine, RfqOutcome};
pub use workup::Workup;

use infl_core::{Instrument, PlatformLine, SimTime};

/// Why a venue operation was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VenueError {
    #[error("unknown RFQ #{0}")]
    UnknownRfq(u64),
    #[error("RFQ #{0} is closed")]
    RfqClosed(u64),
    #[error("RFQ #{0} was cancelled by the client when the print came out")]
    RfqCancelled(u64),
    #[error("not in the panel of RFQ #{0}")]
    NotInPanel(u64),
    #[error("unknown order #{0}")]
    UnknownOrder(u64),
    #[error("order #{0} is not yours")]
    NotYourOrder(u64),
    #[error("would cross your own resting order")]
    SelfCross,
    #[error("nothing to trade against")]
    NoLiquidity,
    #[error("the best price is beyond the limit")]
    BeyondLimit,
    #[error("size must be positive")]
    BadSize,
    #[error("no open check #{0} for you")]
    NoCheck(u64),
    #[error("show #{0} is not waiting for your answer")]
    NoReply(u64),
    #[error("you have no show #{0}")]
    NoShow(u64),
    #[error(
        "order #{0} is firm until {1}: a price opened after a check may be dealt or improved, \
         not pulled or worsened"
    )]
    Firm(u64, SimTime),
    #[error("no auction now")]
    NoAuction,
    #[error("{0} is not in the auction")]
    NotInAuction(Instrument),
    #[error("opposite to your own interest in {0}: pull it first")]
    OppositeInterest(Instrument),
    #[error("you have no interest in {0}")]
    NoInterest(Instrument),
    #[error("no work-up #{0} asks you now")]
    NoTurn(u64),
    #[error("you are on the other side of work-up #{0}")]
    OtherSide(u64),
    #[error("work-up #{0} takes either side from you: buy or sell?")]
    WhichSide(u64),
    #[error("at most {1}mm at once in work-up #{0}")]
    TooMuch(u64, i64),
    #[error("work-up #{0} has asked you, or has you already")]
    NoJoin(u64),
    #[error("{0} is not on the platform")]
    NotOnPlatform(PlatformLine),
    #[error("at least {0}mm on a platform")]
    BelowMinimum(i64),
    #[error("opposite to your own interest in {0}: pull it first")]
    OppositeOnPlatform(PlatformLine),
    #[error("you have no interest in {0}")]
    NoInterestOnPlatform(PlatformLine),
    #[error("your interest in {0} rests until {1}: it may be raised, or you leave the platform")]
    InterestRests(PlatformLine, SimTime),
}
