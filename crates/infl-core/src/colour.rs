//! What a broker tells whoever asks (colour), and how a work-up ends. Integers only: no level of
//! a hidden price fits through.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{Bp8, Moot, Side};

/// What a broker saw of a tenor and says of it. It never names a party.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Colour {
    /// `Buy`: offers are being lifted; `Sell`: bids are being hit. `None`: both ways, or nothing
    /// traded and it is only asked about.
    pub side: Option<Side>,
    /// Both ways. Never with a `side`.
    pub both: bool,
    /// Where, roughly: the last such trade.
    pub px: Option<Bp8>,
    /// How much in all, roughly: a multiple of 25 EUR mm, 0 for less than that.
    pub rough_mm: Option<i64>,
    /// How many are behind it: 1, 2, or 3 for three or more.
    pub involved: Option<u8>,
    /// Whether there is more behind.
    pub behind: Option<bool>,
    /// The broker is being asked a lot in the tenor.
    pub asked: bool,
}

/// A broker's answer to who asks for colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Said {
    /// Would rather not.
    Refused,
    /// Was asked the same a moment ago.
    Again,
    /// Has seen nothing.
    Quiet,
    Told(Colour),
}

impl fmt::Display for Colour {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts: Vec<String> = Vec::new();
        let mut first = match self.side {
            Some(Side::Buy) => "lifted".to_string(),
            Some(Side::Sell) => "hit".to_string(),
            None if self.both => "both ways".to_string(),
            None => String::new(),
        };
        if let Some(px) = self.px {
            first += &format!(" around {px}");
        }
        if !first.is_empty() {
            parts.push(first);
        }
        match self.rough_mm {
            Some(0) => parts.push("small".into()),
            Some(mm) if mm >= 100 => parts.push("a hundred or more".into()),
            Some(mm) => parts.push(format!("about {mm} done")),
            None => {}
        }
        match self.involved {
            Some(1) => parts.push("one name".into()),
            Some(2) => parts.push("two names".into()),
            Some(_) => parts.push("several names".into()),
            None => {}
        }
        match self.behind {
            Some(true) => parts.push("more behind".into()),
            Some(false) => parts.push("done for now".into()),
            None => {}
        }
        if self.asked {
            parts.push("I am asked about it a lot".into());
        }
        f.write_str(&parts.join(", "))
    }
}

impl fmt::Display for Said {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Said::Refused => f.write_str("I would rather not say"),
            Said::Again => f.write_str("nothing new since you asked"),
            Said::Quiet => f.write_str("quiet, I have seen nothing"),
            Said::Told(c) => c.fmt(f),
        }
    }
}

/// How a work-up ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkupOver {
    /// Nobody is left to ask.
    NobodyLeft,
    /// Its time is up.
    Time,
    /// The market has left the price.
    Moved,
    Moot(Moot),
}

impl fmt::Display for WorkupOver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WorkupOver::NobodyLeft => f.write_str("nobody left"),
            WorkupOver::Time => f.write_str("time is up"),
            WorkupOver::Moved => f.write_str("the market has moved"),
            WorkupOver::Moot(why) => write!(f, "over: {why}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_reads_like_a_broker_and_names_nobody() {
        let c = Colour {
            side: Some(Side::Buy),
            px: Some(Bp8(1682)),
            rough_mm: Some(50),
            involved: Some(2),
            behind: Some(true),
            asked: true,
            ..Colour::default()
        };
        assert_eq!(
            Said::Told(c).to_string(),
            "lifted around 210.250, about 50 done, two names, more behind, I am asked about it a lot"
        );
        let c = Colour {
            side: Some(Side::Sell),
            rough_mm: Some(0),
            involved: Some(1),
            behind: Some(false),
            ..Colour::default()
        };
        assert_eq!(c.to_string(), "hit, small, one name, done for now");
        let c = Colour {
            both: true,
            px: Some(Bp8(1682)),
            ..Colour::default()
        };
        assert_eq!(c.to_string(), "both ways around 210.250");
        let c = Colour {
            side: Some(Side::Sell),
            rough_mm: Some(100),
            involved: Some(3),
            ..Colour::default()
        };
        assert_eq!(c.to_string(), "hit, a hundred or more, several names");
        let asked = Colour {
            asked: true,
            ..Colour::default()
        };
        assert_eq!(asked.to_string(), "I am asked about it a lot");
        assert_eq!(Said::Quiet.to_string(), "quiet, I have seen nothing");
    }

    #[test]
    fn a_work_up_says_why_it_is_over() {
        assert_eq!(WorkupOver::NobodyLeft.to_string(), "nobody left");
        assert_eq!(WorkupOver::Moot(Moot::Print).to_string(), "over: print");
    }
}
