//! Core domain types: ids, SimTime, Bp8 ticks, calendars, day counts, instruments,
//! Event and Command enums.

pub mod bond;
pub mod broker;
pub mod calendar;
pub mod colour;
pub mod command;
pub mod daycount;
pub mod event;
pub mod month;
pub mod notional;
pub mod platform;
pub mod rng;
pub mod spread;
pub mod tenor;
pub mod tick;
pub mod time;
pub mod trading;

pub use broker::{BROKERS, BrokerId, CheckEnd, Moot, ShowEnd};
pub use calendar::{BusinessDayConvention, Target};
pub use colour::{Colour, Said, WorkupOver};
pub use command::{Command, DEFAULT_CLIP_MM};
pub use event::{
    DriverId, Event, EventRecord, Headline, LimitState, MacroPrint, PackageLegs, PrintKind,
    hash_record,
};
pub use month::YearMonth;
pub use notional::parse_notional_eur;
pub use platform::{AxeEnd, EnquiryEnd, PLATFORM_MIN_MM, PlatformKind, PlatformLine, side_word};
pub use spread::{SpreadId, leg_prices, parse_spread_px, spread_legs, spread_px_text};
pub use tenor::Tenor;
pub use tick::Bp8;
pub use time::SimTime;
pub use trading::{Instrument, Party, Segment, Side};
