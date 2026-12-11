//! Reveals who was behind each flow and what it became.
//!
//! The link is the event order: the sim emits an intent immediately before the RFQ, the IDB
//! trades, the packages or the auction interest it causes. A dealer's new quotes emit their
//! order before any trade, so a trade right after an intent is always that intent's. An auction interest may trade until
//! it is pulled or replaced, or the auction closes.

use std::collections::{BTreeMap, BTreeSet};

use infl_core::{Bp8, Event, EventRecord, Instrument, Party, PlatformLine, Side, SimTime};

use super::Product;

/// What an agent's decision became.
#[derive(Clone, Debug, PartialEq)]
pub enum FlowOutcome {
    RfqDone {
        rfq_id: u64,
        winner: Party,
        px: Bp8,
        cover: Option<Bp8>,
    },
    RfqNoTrade {
        rfq_id: u64,
    },
    /// Cancelled by the client at a print.
    RfqCancelled {
        rfq_id: u64,
    },
    /// Not settled when the session stopped.
    RfqOpen {
        rfq_id: u64,
    },
    /// Traded on the IDB (possibly against several resting orders).
    Idb {
        trade_ids: Vec<u64>,
        /// Size-weighted average price, bp.
        avg_px_bp: f64,
    },
    /// Traded packages on the spread screen (possibly against several resting orders).
    Spread {
        trade_ids: Vec<u64>,
        /// Size-weighted average price, bp.
        avg_px_bp: f64,
    },
    /// Posted an auction interest, which may have traded several times at the frozen mid.
    Auction {
        trade_ids: Vec<u64>,
        filled_mm: i64,
        /// Frozen mid, if it traded.
        px: Option<Bp8>,
    },
    /// The order found no liquidity.
    Nothing,
}

/// An agent's decision and its flow.
#[derive(Clone, Debug, PartialEq)]
pub struct RevealedFlow {
    /// Sequence number of the intent.
    pub seq: u64,
    pub t: SimTime,
    pub agent: Party,
    pub archetype: String,
    pub informed: bool,
    pub reason: String,
    /// What, agent's side and size in EUR mm: the size asked on an RFQ, posted in an auction,
    /// traded on the IDB or on the spread screen. `None` when the order left no flow.
    pub order: Option<(Product, Side, i64)>,
    /// The player was on the RFQ panel.
    pub player_asked: bool,
    /// The player's last live quote (a pass or a print withdraws it).
    pub player_quote: Option<Bp8>,
    /// The player's last quote was withdrawn, by a print or the stop-out.
    pub player_withdrawn: bool,
    pub outcome: FlowOutcome,
}

impl RevealedFlow {
    /// An auction interest that never traded.
    pub fn untraded_auction(&self) -> bool {
        matches!(self.outcome, FlowOutcome::Auction { px: None, .. })
    }
}

/// One entry per agent intent but a policy's ([`super::PolicyLine`]: no order follows it), in
/// event order.
pub fn reveal(events: &[EventRecord]) -> Vec<RevealedFlow> {
    let rfqs = rfq_ends(events);
    events
        .iter()
        .enumerate()
        .filter(|(_, r)| super::PolicyLine::of(r).is_none())
        .filter_map(|(k, r)| match &r.event {
            Event::AgentIntent {
                agent,
                archetype,
                informed,
                text,
            } => {
                let mut flow = RevealedFlow {
                    seq: r.seq,
                    t: r.t,
                    agent: *agent,
                    archetype: archetype.clone(),
                    informed: *informed,
                    reason: text.clone(),
                    order: None,
                    player_asked: false,
                    player_quote: None,
                    player_withdrawn: false,
                    outcome: FlowOutcome::Nothing,
                };
                link(&mut flow, &events[k + 1..], &rfqs);
                Some(flow)
            }
            _ => None,
        })
        .collect()
}

/// Fills `flow` from the events right after its intent.
fn link(flow: &mut RevealedFlow, after: &[EventRecord], rfqs: &BTreeMap<u64, RfqEnd>) {
    if let Some(EventRecord {
        event:
            Event::RfqIn {
                rfq_id,
                client,
                instr,
                client_side,
                size_mm,
                panel,
                ..
            },
        ..
    }) = after.first()
        && *client == flow.agent
    {
        flow.order = Some(((*instr).into(), *client_side, *size_mm));
        flow.player_asked = panel.contains(&Party::Player);
        let end = rfqs.get(rfq_id);
        flow.player_quote = end.and_then(|e| e.player_quote);
        flow.player_withdrawn = end.is_some_and(|e| e.player_withdrawn);
        flow.outcome = end
            .and_then(|e| e.outcome.clone())
            .unwrap_or(FlowOutcome::RfqOpen { rfq_id: *rfq_id });
        return;
    }

    // A replacement withdraws the previous interest first.
    let replaced = matches!(
        after.first().map(|r| &r.event),
        Some(Event::AuctionPull { .. })
    );
    let posted = &after[usize::from(replaced)..];
    if let Some(EventRecord {
        event:
            Event::AuctionInterest {
                interest_id,
                by,
                instr,
                side,
                size_mm,
                ..
            },
        ..
    }) = posted.first()
        && *by == flow.agent
    {
        flow.order = Some(((*instr).into(), *side, *size_mm));
        flow.outcome = auction_fills(*interest_id, *by, *instr, &posted[1..]);
        return;
    }

    if let Some(Event::PlatformInterest {
        platform_id,
        interest_id,
        by,
        line,
        side,
        size_mm,
    }) = after.first().map(|r| &r.event)
        && *by == flow.agent
    {
        let what = match *line {
            PlatformLine::Outright(i) => i.into(),
            PlatformLine::Spread(s) => Product::Spread(s),
            PlatformLine::Fly(f) => Product::Fly(f),
            PlatformLine::Bond(b, _) => Instrument::Bond(b).into(),
            // shortcut: a fixing, a roll or a bond switch is no product of the reveal; add one
            // when it explains them.
            PlatformLine::Fixing(_) | PlatformLine::Roll(_) | PlatformLine::Switch(_) => return,
        };
        flow.order = Some((what, *side, *size_mm));
        flow.outcome = platform_fills(*platform_id, *interest_id, *by, *line, &after[1..]);
        return;
    }

    // All its trades are on one screen: the first one says which.
    let mut trade_ids = Vec::new();
    let mut notional_bp = 0.0;
    for r in after {
        let (trade_id, what, aggressor, side, px, size_mm) = match &r.event {
            Event::IdbTrade {
                trade_id,
                instr,
                aggressor,
                aggressor_side,
                px,
                size_mm,
                ..
            } => {
                let what = Product::from(*instr);
                (trade_id, what, aggressor, aggressor_side, px, size_mm)
            }
            Event::SpreadTrade {
                trade_id,
                spread,
                aggressor,
                aggressor_side,
                px,
                size_mm,
                ..
            } => {
                let what = Product::Spread(*spread);
                (trade_id, what, aggressor, aggressor_side, px, size_mm)
            }
            _ => break,
        };
        if *aggressor != flow.agent {
            break;
        }
        trade_ids.push(*trade_id);
        notional_bp += px.as_bp() * *size_mm as f64;
        let done = flow.order.map_or(0, |(_, _, q)| q);
        flow.order = Some((what, *side, done + size_mm));
    }
    if let Some((what, _, size_mm)) = flow.order {
        let avg_px_bp = notional_bp / size_mm as f64;
        flow.outcome = match what {
            Product::Outright(_) => FlowOutcome::Idb {
                trade_ids,
                avg_px_bp,
            },
            // No client trades a fly: none is revealed (design of M7).
            Product::Spread(_) | Product::Fly(_) => FlowOutcome::Spread {
                trade_ids,
                avg_px_bp,
            },
        };
    }
}

/// What became of an auction interest, from the events after it was posted.
fn auction_fills(id: u64, agent: Party, on: Instrument, after: &[EventRecord]) -> FlowOutcome {
    let mut trade_ids = Vec::new();
    let mut filled_mm = 0;
    let mut at = None;
    for r in after {
        match &r.event {
            Event::AuctionTrade {
                trade_id,
                instr,
                buyer,
                seller,
                px,
                size_mm,
                ..
            } if *instr == on && (*buyer == agent || *seller == agent) => {
                trade_ids.push(*trade_id);
                filled_mm += size_mm;
                at = Some(*px);
            }
            Event::AuctionPull { interest_id } if *interest_id == id => break,
            Event::AuctionInterest { by, instr, .. } if *by == agent && *instr == on => break,
            Event::AuctionClose { .. } => break,
            _ => {}
        }
    }
    FlowOutcome::Auction {
        trade_ids,
        filled_mm,
        px: at,
    }
}

/// What became of an interest on a platform, from the events after it was posted.
fn platform_fills(
    platform: u64,
    id: u64,
    agent: Party,
    on: PlatformLine,
    after: &[EventRecord],
) -> FlowOutcome {
    let mut trade_ids = Vec::new();
    let mut filled_mm = 0;
    let mut at = None;
    for r in after {
        match &r.event {
            Event::PlatformTrade {
                platform_id,
                trade_id,
                line,
                buyer,
                seller,
                px,
                size_mm,
                ..
            } if (*platform_id, *line) == (platform, on)
                && (*buyer == agent || *seller == agent) =>
            {
                trade_ids.push(*trade_id);
                filled_mm += size_mm;
                at = Some(*px);
            }
            Event::PlatformPull { interest_id, .. } if *interest_id == id => break,
            Event::PlatformInterest {
                platform_id,
                by,
                line,
                ..
            } if (*platform_id, *by, *line) == (platform, agent, on) => break,
            Event::PlatformClose { platform_id } if *platform_id == platform => break,
            _ => {}
        }
    }
    FlowOutcome::Auction {
        trade_ids,
        filled_mm,
        px: at,
    }
}

/// How an RFQ ended (`outcome` is `None` while open).
#[derive(Default)]
struct RfqEnd {
    player_quote: Option<Bp8>,
    player_withdrawn: bool,
    outcome: Option<FlowOutcome>,
}

/// The RFQs the player quoted or that settled, by id.
fn rfq_ends(events: &[EventRecord]) -> BTreeMap<u64, RfqEnd> {
    let mut ends: BTreeMap<u64, RfqEnd> = BTreeMap::new();
    let mut last_print = None;
    let mut asked_since = BTreeSet::new();
    for r in events {
        match &r.event {
            Event::MacroRelease(_) => {
                last_print = Some(r.t);
                asked_since.clear();
            }
            Event::RfqIn { rfq_id, .. } => {
                asked_since.insert(*rfq_id);
            }
            Event::RfqQuote {
                rfq_id,
                by: Party::Player,
                px,
            } => {
                let end = ends.entry(*rfq_id).or_default();
                (end.player_quote, end.player_withdrawn) = (Some(*px), false);
            }
            Event::RfqPass {
                rfq_id,
                by: Party::Player,
            } => {
                let end = ends.entry(*rfq_id).or_default();
                (end.player_quote, end.player_withdrawn) = (None, false);
            }
            Event::RfqWithdrawn {
                rfq_id,
                by: Party::Player,
            } => {
                let end = ends.entry(*rfq_id).or_default();
                (end.player_quote, end.player_withdrawn) = (None, true);
            }
            Event::RfqDone {
                rfq_id,
                winner,
                px,
                cover,
            } => {
                ends.entry(*rfq_id).or_default().outcome = Some(FlowOutcome::RfqDone {
                    rfq_id: *rfq_id,
                    winner: *winner,
                    px: *px,
                    cover: *cover,
                });
            }
            // A print ends the RFQs then open; one asked after it may settle in its second.
            Event::RfqNoTrade { rfq_id } => {
                let rfq_id = *rfq_id;
                let outcome = if last_print == Some(r.t) && !asked_since.contains(&rfq_id) {
                    FlowOutcome::RfqCancelled { rfq_id }
                } else {
                    FlowOutcome::RfqNoTrade { rfq_id }
                };
                ends.entry(rfq_id).or_default().outcome = Some(outcome);
            }
            _ => {}
        }
    }
    ends
}
