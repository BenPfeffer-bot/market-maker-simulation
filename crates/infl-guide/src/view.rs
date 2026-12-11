//! What the guide may look at: the player's own state and the events the desk sees. Names
//! behind a price, intents, the latent fair and other people's interests never get in.

use std::collections::{BTreeMap, BTreeSet};

use infl_core::{
    BondBook, BondId, Bp8, Event, FlyId, Instrument, LimitState, Party, PlatformLine, Side,
    SimTime, SpreadId,
};
use infl_risk::{Book, Limits};

/// What an order rests on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Target {
    Outright(Instrument),
    Spread(SpreadId),
}

/// A resting order of the player.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Resting {
    pub on: Target,
    pub side: Side,
    pub px: Bp8,
}

/// An open RFQ the player has not answered, as shown on the desk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub id: u64,
    /// The label of the client, as shown.
    pub client: String,
    pub instr: Instrument,
    /// The player's side.
    pub side: Side,
    pub deadline: SimTime,
}

/// An auction platform of the day, as planned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlatformPlan {
    pub id: u64,
    /// When the invitations are sent.
    pub invites: SimTime,
    pub opens: SimTime,
    pub closes: SimTime,
    /// One of its lines.
    pub line: PlatformLine,
}

/// The known programme of the day and what is switched on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Day {
    pub start: SimTime,
    pub end: SimTime,
    /// Times of the scheduled prints, in order.
    pub prints: Vec<SimTime>,
    /// Opening and closing of the broker's auctions, in order; none if they are off.
    pub auctions: Vec<(SimTime, SimTime)>,
    /// The auctions are these platforms, to which one is invited, and there is a board of axes;
    /// none: they are the old ones.
    pub platforms: Vec<PlatformPlan>,
    pub spreads: bool,
    /// The broker lists flies.
    pub flies: bool,
    /// FR ZC and the FR–EA spread are on the IDB.
    pub frcpi: bool,
    /// Linkers and cash breakevens are on their screens.
    pub bonds: bool,
    /// The check / repeat / spin protocol.
    pub brokers: bool,
    /// Named banks.
    pub banks: bool,
    /// The macro prints of `macro.toml` are on: their cards, previews and debrief lines.
    pub macro_prints: bool,
    /// The id of the scenario played.
    pub scenario: String,
}

impl Day {
    /// The first print after `t`.
    pub fn next_print(&self, t: SimTime) -> Option<SimTime> {
        self.prints.iter().copied().find(|p| *p > t)
    }

    /// The first auction still to close after `t`, open or not.
    pub fn next_auction(&self, t: SimTime) -> Option<(SimTime, SimTime)> {
        self.auctions.iter().copied().find(|(_, close)| *close > t)
    }

    /// The first platform still to close after `t`.
    pub fn next_platform(&self, t: SimTime) -> Option<PlatformPlan> {
        self.platforms.iter().copied().find(|p| p.closes > t)
    }
}

/// The player's desk at one time, read-only.
#[derive(Clone, Debug)]
pub struct DeskView<'a> {
    pub t: SimTime,
    /// The session is over.
    pub over: bool,
    pub book: &'a Book,
    pub limits: &'a Limits,
    /// Official PnL, EUR.
    pub pnl: f64,
    /// The player's resting orders.
    pub orders: Vec<Resting>,
    /// Open RFQs the player has not answered.
    pub rfqs: Vec<Ticket>,
    /// For the player, who has joined it if it is a platform.
    pub auction_open: bool,
    /// What can be traded there.
    pub auction_lines: Vec<Instrument>,
    /// Nothing of the interests is shown there.
    pub dark: bool,
    /// A platform has invited the player, who has not answered.
    pub invited: bool,
    /// The player has joined a platform that is not over.
    pub joined: bool,
    /// The player's axes on the board.
    pub axes: usize,
    /// The player's prices given to brokers and not shown yet.
    pub at_brokers: usize,
    /// Best bid and offer of the others, where there are both.
    pub touch: BTreeMap<Instrument, (Bp8, Bp8)>,
    /// Best bid and offer of the broker's listed spreads, where there are both: the player's
    /// own included, as their rows on SPREADS show them. None when spreads are off.
    pub spreads: BTreeMap<SpreadId, (Bp8, Bp8)>,
    /// The same on the broker's listed flies; none when flies are off.
    pub flies: BTreeMap<FlyId, (Bp8, Bp8)>,
    /// The same on the FR lines, FR ZC and FR–EA; none when they are off.
    pub fr: BTreeMap<Instrument, (Bp8, Bp8)>,
    /// Bid and offer of the bond screens, by the line as the command bar names it (`DBRI33`,
    /// `DBRI33BE`), where there are both; none when bonds are off.
    pub bonds: BTreeMap<String, (Bp8, Bp8)>,
    /// The bonds the player has traded: code (`DBRI33`) and face now, EUR mm, zero once sold
    /// back; none when bonds are off.
    pub bonds_held: BTreeMap<BondId, (String, i64)>,
}

/// Something that happened, as the desk sees it.
#[derive(Clone, Debug, PartialEq)]
pub enum Fact {
    Asked {
        rfq_id: u64,
        instr: Instrument,
        /// The player's side.
        side: Side,
    },
    Quoted {
        rfq_id: u64,
        px: Bp8,
    },
    Passed {
        rfq_id: u64,
    },
    /// An RFQ to the player ended: won by the player or not, cancelled or not traded.
    Settled {
        rfq_id: u64,
        won: bool,
        /// No trade.
        none: bool,
        /// What the winner sees: its price and the cover.
        prices: Option<(Bp8, Bp8)>,
    },
    /// The player lifted or hit.
    Took(Side),
    SpreadTraded,
    /// The player traded a fly: which, and the player's side.
    FlyTraded {
        fly: FlyId,
        side: Side,
    },
    /// The player traded an FR line, FR ZC or FR–EA: which, and the player's side.
    FrTraded {
        instr: Instrument,
        side: Side,
    },
    /// The player traded a linker or a cash breakeven: which linker, on which screen, and the
    /// player's side of the bond.
    BondTraded {
        bond: BondId,
        book: BondBook,
        side: Side,
    },
    Interest,
    AuctionClosed,
    /// The player shows an axe.
    Axed,
    /// Actual less consensus, in points.
    Print {
        surprise: f64,
    },
    /// The player gave a price to a broker, and it ended: opened, dealt, private or moot.
    Shown {
        show_id: u64,
        instr: Instrument,
    },
    ShowOver {
        show_id: u64,
    },
    /// "Repeat" on it: private or spin?
    Told {
        show_id: u64,
        instr: Instrument,
    },
    /// A broker checks an order of the player, and it ended.
    Checked {
        show_id: u64,
        instr: Instrument,
    },
    CheckOver {
        show_id: u64,
    },
    /// A message of the head of desk.
    Hod,
    /// The player gave a command.
    Acted,
    Limit {
        name: String,
        state: LimitState,
    },
}

/// The player's side of a trade between `aggressor` and `passive`, if the player is in it.
fn mine(aggressor: Party, aggressor_side: Side, passive: Party) -> Option<Side> {
    match (aggressor, passive) {
        (Party::Player, _) => Some(aggressor_side),
        (_, Party::Player) => Some(aggressor_side.opposite()),
        _ => None,
    }
}

/// Keeps the facts of the player's own RFQs and drops what the player may not see.
#[derive(Clone, Debug, Default)]
pub struct Observer {
    mine: BTreeSet<u64>,
    /// The player's prices at the brokers.
    shows: BTreeMap<u64, Instrument>,
    /// The player was the last to say how much more it wants in a work-up.
    arrived: bool,
    /// The platforms the player has joined.
    joined: BTreeSet<u64>,
}

impl Observer {
    /// The fact in `event`, if the desk sees one.
    pub fn see(&mut self, event: &Event) -> Option<Fact> {
        match event {
            Event::RfqIn {
                rfq_id,
                instr,
                client_side,
                panel,
                ..
            } if panel.contains(&Party::Player) => {
                self.mine.insert(*rfq_id);
                Some(Fact::Asked {
                    rfq_id: *rfq_id,
                    instr: *instr,
                    side: client_side.opposite(),
                })
            }
            Event::RfqQuote {
                rfq_id,
                by: Party::Player,
                px,
            } => Some(Fact::Quoted {
                rfq_id: *rfq_id,
                px: *px,
            }),
            Event::RfqPass {
                rfq_id,
                by: Party::Player,
            } => Some(Fact::Passed { rfq_id: *rfq_id }),
            Event::RfqDone {
                rfq_id,
                winner,
                px,
                cover,
            } if self.mine.contains(rfq_id) => {
                let won = *winner == Party::Player;
                Some(Fact::Settled {
                    rfq_id: *rfq_id,
                    won,
                    none: false,
                    // Not shown to the losers.
                    prices: cover.filter(|_| won).map(|cover| (*px, cover)),
                })
            }
            Event::RfqNoTrade { rfq_id } if self.mine.contains(rfq_id) => Some(Fact::Settled {
                rfq_id: *rfq_id,
                won: false,
                none: true,
                prices: None,
            }),
            Event::IdbTrade {
                aggressor: Party::Player,
                aggressor_side,
                ..
            } => Some(Fact::Took(*aggressor_side)),
            Event::WorkupSaid { who, want, .. } => {
                self.arrived = *who == Party::Player && want.is_some();
                None
            }
            // Like a trade on the IDB: what arrives takes what waits.
            Event::WorkupTrade { buyer, seller, .. } if self.arrived => match Party::Player {
                me if *buyer == me => Some(Fact::Took(Side::Buy)),
                me if *seller == me => Some(Fact::Took(Side::Sell)),
                _ => None,
            },
            Event::SpreadTrade {
                aggressor, passive, ..
            } if [aggressor, passive].contains(&&Party::Player) => Some(Fact::SpreadTraded),
            Event::FlyTrade {
                fly,
                aggressor,
                aggressor_side,
                passive,
                ..
            } if [aggressor, passive].contains(&&Party::Player) => {
                let mine = *aggressor == Party::Player;
                let side = if mine {
                    *aggressor_side
                } else {
                    aggressor_side.opposite()
                };
                Some(Fact::FlyTraded { fly: *fly, side })
            }
            Event::FrTrade {
                instr,
                aggressor,
                aggressor_side,
                passive,
                ..
            } => mine(*aggressor, *aggressor_side, *passive).map(|side| Fact::FrTraded {
                instr: *instr,
                side,
            }),
            Event::BondTrade {
                aggressor,
                aggressor_side,
                passive,
                leg,
                ..
            } => mine(*aggressor, *aggressor_side, *passive).map(|side| Fact::BondTraded {
                bond: leg.bond,
                book: BondBook::Linker,
                side,
            }),
            Event::BreakevenTrade {
                linker,
                aggressor,
                aggressor_side,
                passive,
                ..
            } => mine(*aggressor, *aggressor_side, *passive).map(|side| Fact::BondTraded {
                bond: *linker,
                book: BondBook::Breakeven,
                side,
            }),
            Event::AuctionInterest {
                by: Party::Player, ..
            } => Some(Fact::Interest),
            Event::AuctionClose { .. } => Some(Fact::AuctionClosed),
            Event::PlatformJoin {
                platform_id,
                by: Party::Player,
            } => {
                self.joined.insert(*platform_id);
                None
            }
            Event::PlatformInterest {
                by: Party::Player, ..
            } => Some(Fact::Interest),
            // Its own interests are pulled.
            Event::PlatformLeave {
                platform_id,
                by: Party::Player,
            }
            | Event::PlatformClose { platform_id } => self
                .joined
                .remove(platform_id)
                .then_some(Fact::AuctionClosed),
            Event::AxePost {
                by: Party::Player, ..
            } => Some(Fact::Axed),
            Event::MacroRelease(p) => Some(Fact::Print {
                surprise: p.surprise(),
            }),
            Event::BrokerShow {
                show_id,
                by: Party::Player,
                instr,
                ..
            } => {
                self.shows.insert(*show_id, *instr);
                Some(Fact::Shown {
                    show_id: *show_id,
                    instr: *instr,
                })
            }
            Event::BrokerRepeat {
                show_id,
                by: Party::Player,
                ..
            } => Some(Fact::Told {
                show_id: *show_id,
                instr: *self.shows.get(show_id)?,
            }),
            Event::BrokerShowEnd {
                show_id,
                by: Party::Player,
                ..
            } => {
                self.shows.remove(show_id);
                Some(Fact::ShowOver { show_id: *show_id })
            }
            Event::BrokerCheck {
                show_id,
                owner: Party::Player,
                instr,
                ..
            } => Some(Fact::Checked {
                show_id: *show_id,
                instr: *instr,
            }),
            Event::BrokerCheckEnd {
                show_id,
                owner: Party::Player,
                ..
            } => Some(Fact::CheckOver { show_id: *show_id }),
            Event::HodMessage { .. } => Some(Fact::Hod),
            Event::PlayerCommand { .. } => Some(Fact::Acted),
            Event::LimitStatus { limit, state, .. } => Some(Fact::Limit {
                name: limit.clone(),
                state: *state,
            }),
            _ => None,
        }
    }
}
