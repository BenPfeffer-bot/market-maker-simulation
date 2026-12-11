//! What happened and what the player did, in one list in the order of time.
//!
//! It knows what the desk may show and no more: a party is read only to tell the player's own,
//! or the client of an RFQ sent to them.

use std::collections::{BTreeMap, VecDeque};

use infl_core::{BrokerId, Command, Event, EventRecord, Party, Side, SimTime, spread_px_text};
use infl_sim::TapeLine;
use infl_sim::debrief::humanise;
use serde::{Deserialize, Serialize};

use crate::brokers::{From, Message};
use crate::view::{AuctionPrint, PackagePrint, RfqRow, RfqStatus, tape_word};

/// Lines kept.
pub const CAP: usize = 4_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Command,
    Trade,
    Rfq,
    Print,
    Hod,
    Auction,
    Broker,
}

impl Kind {
    pub const ALL: [Kind; 7] = [
        Kind::Command,
        Kind::Trade,
        Kind::Rfq,
        Kind::Print,
        Kind::Hod,
        Kind::Auction,
        Kind::Broker,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Kind::Command => "COMMAND",
            Kind::Trade => "TRADE",
            Kind::Rfq => "RFQ",
            Kind::Print => "PRINT",
            Kind::Hod => "HoD",
            Kind::Auction => "AUCTION",
            Kind::Broker => "BROKER",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub seq: u64,
    pub t: SimTime,
    pub kind: Kind,
    pub text: String,
    /// The player's doing, or their trade.
    pub mine: bool,
    /// The client of an RFQ sent to the player, named in front of the text.
    pub client: Option<Party>,
}

impl Line {
    pub fn full_text(&self, label: impl Fn(Party) -> String) -> String {
        match self.client {
            Some(c) => format!("{} {}", label(c), self.text),
            None => self.text.clone(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Activity {
    lines: VecDeque<Line>,
}

impl Activity {
    /// The oldest first.
    pub fn lines(&self) -> impl DoubleEndedIterator<Item = &Line> {
        self.lines.iter()
    }

    /// Folds one event in. `rfqs`: those sent to the player, this event included.
    pub fn apply(&mut self, r: &EventRecord, rfqs: &BTreeMap<u64, RfqRow>) {
        let Some((kind, text, mine, client)) = read(&r.event, rfqs) else {
            return;
        };
        self.push(Line {
            seq: r.seq,
            t: r.t,
            kind,
            text,
            mine,
            client,
        });
    }

    /// Adds what the player and a broker told each other.
    pub fn broker(&mut self, m: &Message) {
        self.push(Line {
            seq: m.seq,
            t: m.t,
            kind: Kind::Broker,
            text: m.full_text(),
            mine: m.from == From::Me,
            client: None,
        });
    }

    /// Adds what the player may read of a platform or of the board.
    pub fn platform(&mut self, r: &EventRecord, line: TapeLine) {
        self.push(Line {
            seq: r.seq,
            t: r.t,
            kind: Kind::Auction,
            text: line.text,
            mine: line.mine,
            client: None,
        });
    }

    /// Adds what a command of the player left undone.
    pub fn note(&mut self, t: SimTime, text: String) {
        let seq = self.lines.back().map_or(0, |l| l.seq);
        self.push(Line {
            seq,
            t,
            kind: Kind::Command,
            text,
            mine: false,
            client: None,
        });
    }

    fn push(&mut self, line: Line) {
        self.lines.push_back(line);
        while self.lines.len() > CAP {
            self.lines.pop_front();
        }
    }
}

type Read = (Kind, String, bool, Option<Party>);

fn read(e: &Event, rfqs: &BTreeMap<u64, RfqRow>) -> Option<Read> {
    let theirs = |kind, text: String| Some((kind, text, false, None));
    let asked = |id: &u64, what: String| {
        let row = rfqs.get(id)?;
        let text = format!("RFQ #{id} {} {what}", row.instr);
        let mine = what.contains("with you");
        Some((Kind::Rfq, text, mine, Some(row.client)))
    };
    match e {
        Event::PlayerCommand { cmd } => Some((Kind::Command, command_text(cmd), true, None)),
        Event::CommandRejected { cmd, reason } => {
            let text = format!("rejected: {}: {reason}", command_text(cmd));
            theirs(Kind::Command, text)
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
            let word = tape_word(*aggressor_side);
            let you = if mine { " with you" } else { "" };
            let text = format!("{instr} {word} at {px}, {size_mm}{you}");
            Some((Kind::Trade, text, mine, None))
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
            let mine = *aggressor == Party::Player || *passive == Party::Player;
            let word = tape_word(*aggressor_side);
            let you = if mine { " with you" } else { "" };
            let px = crate::price::product_px((*instr).into(), *px);
            let text = format!("{instr} {word} at {px}, {size_mm}{you}");
            Some((Kind::Trade, text, mine, None))
        }
        Event::SpreadTrade { .. } | Event::FlyTrade { .. } => {
            let p = PackagePrint::of(e)?;
            let (text, mine) = p.text();
            Some((Kind::Trade, text, mine, None))
        }
        Event::RfqIn {
            rfq_id,
            client_side,
            size_mm,
            deadline,
            ..
        } => {
            let verb = match client_side {
                Side::Buy => "to buy",
                Side::Sell => "to sell",
            };
            asked(
                rfq_id,
                format!("asks you {verb} {size_mm} until {deadline}"),
            )
        }
        Event::RfqWithdrawn {
            rfq_id,
            by: Party::Player,
        } => asked(rfq_id, "your quote is withdrawn".into()),
        Event::RfqDone {
            rfq_id,
            winner: Party::Player,
            px,
            cover,
        } => {
            let cover = cover.map(|c| format!(", cover {c}")).unwrap_or_default();
            asked(rfq_id, format!("DONE with you at {px}{cover}"))
        }
        Event::RfqDone { rfq_id, .. } => asked(rfq_id, "done away".into()),
        Event::RfqNoTrade { rfq_id } => {
            let cancelled = rfqs.get(rfq_id)?.status == RfqStatus::Cancelled;
            let what = if cancelled {
                "cancelled by the client at the print"
            } else {
                "no trade"
            };
            asked(rfq_id, what.into())
        }
        Event::MacroRelease(p) => theirs(Kind::Print, p.summary()),
        Event::Headline(h) => theirs(Kind::Print, h.text.clone()),
        Event::HodMessage { text } => theirs(Kind::Hod, humanise(text)),
        Event::AuctionOpen {
            segment, closes_at, ..
        } => theirs(Kind::Auction, format!("{segment} open until {closes_at}")),
        Event::AuctionTrade { .. } => {
            let (text, mine) = AuctionPrint::of(e)?.text();
            Some((Kind::Auction, text, mine, None))
        }
        Event::AuctionClose { .. } => theirs(Kind::Auction, "closed".into()),
        _ => None,
    }
}

/// A command as it could be typed.
pub fn command_text(cmd: &Command) -> String {
    let verb = |side: &Side, buy: &'static str, sell: &'static str| match side {
        Side::Buy => buy,
        Side::Sell => sell,
    };
    match cmd {
        Command::QuoteRfq { rfq_id, px } => format!("q {rfq_id} {px}"),
        Command::PassRfq { rfq_id } => format!("pass {rfq_id}"),
        Command::Post {
            instr,
            side,
            px,
            size_mm,
        } => format!("{} {instr} {px} {size_mm}", verb(side, "bid", "offer")),
        Command::TwoWay {
            instr,
            bid,
            offer,
            size_mm,
        } => format!("{instr} {bid}/{offer} {size_mm}"),
        Command::Aggress {
            instr,
            side,
            size_mm,
        } => format!("{} {instr} {size_mm}", verb(side, "lift", "hit")),
        Command::Cancel { order_id } => format!("cxl {order_id}"),
        Command::CancelAll => "cxl all".into(),
        Command::Interest {
            instr,
            side,
            size_mm,
        } => format!("int {instr} {} {size_mm}", verb(side, "buy", "sell")),
        Command::PullInterest { instr: Some(i) } => format!("pull {i}"),
        Command::PullInterest { instr: None } => "pull all".into(),
        Command::JoinPlatform { platform_id } => format!("join {platform_id}"),
        Command::DeclinePlatform { platform_id } => format!("decline {platform_id}"),
        Command::LeavePlatform { platform_id } => format!("leave {platform_id}"),
        Command::PlatformInterest {
            platform_id,
            line,
            side,
            size_mm,
        } => format!(
            "int #{platform_id} {line} {} {size_mm}",
            verb(side, "buy", "sell")
        ),
        Command::PullPlatform {
            platform_id,
            line: Some(l),
        } => format!("pull #{platform_id} {l}"),
        Command::PullPlatform {
            platform_id,
            line: None,
        } => format!("pull #{platform_id}"),
        Command::Axe {
            instr,
            side,
            size_mm,
            px,
        } => {
            let at = px.map(|p| format!(" @{p}")).unwrap_or_default();
            format!("axe {instr} {} {size_mm}{at}", verb(side, "buy", "sell"))
        }
        Command::AxeOff { axe_id } => format!("axe off {axe_id}"),
        Command::AxeDeal { enquiry_id } => format!("axe deal {enquiry_id}"),
        Command::AxePass { enquiry_id } => format!("axe pass {enquiry_id}"),
        Command::AxeQuote { enquiry_id, px } => format!("axe quote {enquiry_id} {px}"),
        Command::PostSpread {
            spread,
            side,
            px,
            size_mm,
        } => {
            let verb = verb(side, "bid", "offer");
            format!("{verb} {spread} {px} {size_mm}")
        }
        Command::TwoWaySpread {
            spread,
            bid,
            offer,
            size_mm,
        } => {
            format!("{spread} {bid}/{offer} {size_mm}")
        }
        Command::AggressSpread {
            spread,
            side,
            size_mm,
        } => format!("{} {spread} {size_mm}", verb(side, "lift", "hit")),
        Command::PostFly {
            fly,
            side,
            px,
            size_mm,
        } => {
            let verb = verb(side, "bid", "offer");
            let px = spread_px_text(*px);
            format!("{verb} {fly} {px} {size_mm}")
        }
        Command::TwoWayFly {
            fly,
            bid,
            offer,
            size_mm,
        } => {
            let (bid, offer) = (spread_px_text(*bid), spread_px_text(*offer));
            format!("{fly} {bid}/{offer} {size_mm}")
        }
        Command::AggressFly { fly, side, size_mm } => {
            format!("{} {fly} {size_mm}", verb(side, "lift", "hit"))
        }
        Command::Show {
            broker,
            instr,
            side,
            px,
            size_mm,
        } => {
            let to = match broker {
                BrokerId(1) => String::new(),
                BrokerId(n) => format!(" @{n}"),
            };
            format!(
                "show {instr} {px} {} {size_mm}{to}",
                verb(side, "bid", "offer")
            )
        }
        Command::Deal { check_id } => format!("deal {check_id}"),
        Command::DealOnly { side } => verb(side, "mine", "yours").into(),
        Command::Repeat { check_id } => format!("repeat {check_id}"),
        Command::Private { show_id } => format!("private {show_id}"),
        Command::Spin { show_id } => format!("spin {show_id}"),
        Command::Withdraw { show_id } => format!("withdraw {show_id}"),
        Command::AskColour { .. }
        | Command::More { .. }
        | Command::NoMore { .. }
        | Command::Join { .. } => crate::brokers::talk_text(cmd),
        Command::BondInterest {
            platform_id,
            code,
            book,
            side,
            size_mm,
        } => {
            let on = platform_id.map(|id| format!("#{id} ")).unwrap_or_default();
            let be = be_suffix(*book);
            format!("int {on}{code}{be} {} {size_mm}", verb(side, "buy", "sell"))
        }
        Command::PullBondInterest {
            platform_id,
            code,
            book,
        } => {
            let on = platform_id.map(|id| format!("#{id} ")).unwrap_or_default();
            format!("pull {on}{code}{}", be_suffix(*book))
        }
        Command::BondPost {
            code,
            book,
            side,
            px,
            size_mm,
        } => format!(
            "{} {code}{} {} {size_mm}",
            verb(side, "bid", "offer"),
            be_suffix(*book),
            infl_core::spread_px_text(*px)
        ),
        Command::BondAggress {
            code,
            book,
            side,
            size_mm,
        } => format!(
            "{} {code}{} {size_mm}",
            verb(side, "lift", "hit"),
            be_suffix(*book)
        ),
        Command::RatePost {
            line,
            side,
            px,
            size_mm,
        } => format!(
            "{} {line} {} {size_mm}",
            verb(side, "bid", "offer"),
            spread_px_text(*px)
        ),
        Command::RateAggress {
            line,
            side,
            size_mm,
        } => format!("{} {line} {size_mm}", verb(side, "lift", "hit")),
    }
}

/// How a cash breakeven or an iota is typed after the linker's code: `BE`, `IO`.
fn be_suffix(book: infl_core::BondBook) -> &'static str {
    book.suffix()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_print_is_written_in_its_own_unit() {
        // An ECB hike of 25 bp: the squawk says `25.0bp`, so must the activity log.
        use infl_core::{MacroPrint, PrintKind};
        let ecb = MacroPrint {
            id: "ECB".into(),
            kind: PrintKind::EcbRate,
            actual: 25.0,
            consensus: 0.0,
            prior: 0.0,
        };
        let read = read(&Event::MacroRelease(ecb), &BTreeMap::new()).unwrap();
        assert_eq!(read.1, "ECB: 25.0bp vs 0.0bp exp. (prior 0.0bp)");
    }

    #[test]
    fn bond_commands_are_written_as_they_are_typed() {
        for line in [
            "bid DBRI33 -25.5 10",
            "offer OATEI36BE 140.75 5",
            "lift DBRI33 10",
            "hit BTPEI33BE 5",
        ] {
            let cmd: Command = line.parse().unwrap();
            assert_eq!(command_text(&cmd), line);
        }
    }
}
