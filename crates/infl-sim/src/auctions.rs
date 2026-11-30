//! The broker's auctions: schedule, opening and closing, interests and fills.
//! Mechanics: reference/assumptions.md.

use infl_agents::{AuctionSeen, SeenLine};
use infl_core::{Bp8, Event, Instrument, Moot, Party, Segment, Side, SimTime};
use infl_market::MarketDataSource;
use infl_risk::{TradeRecord, TradeRole, TradeVenue};
use infl_venue::{MatchSession, VenueError};

use crate::Sim;

/// Opening times: segment, hour, minute (placeholder, PLAN.md Q9). None near the flash.
const SCHEDULE: [(Segment, i64, i64); 4] = [
    (Segment::Swaps, 8, 45),
    (Segment::Swaps, 10, 15),
    (Segment::Swaps, 14, 0),
    (Segment::Swaps, 16, 30),
];
/// How long a session stays open (decision of 2026-11-24; three minutes before that).
const DURATION: i64 = 5 * SimTime::MINUTE;

/// A scheduled session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub segment: Segment,
    pub open: SimTime,
    pub close: SimTime,
}

/// The sessions that open in the day `[start, end)`, cut at its end.
pub fn windows(start: SimTime, end: SimTime) -> Vec<Window> {
    SCHEDULE
        .iter()
        .map(|&(segment, h, m)| (segment, SimTime::from_hms(h, m, 0)))
        .filter(|(_, open)| start <= *open && *open < end)
        .map(|(segment, open)| Window {
            segment,
            open,
            close: open.plus(DURATION).min(end),
        })
        .collect()
}

/// The open auction as the player sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuctionView {
    pub session_id: u64,
    pub segment: Segment,
    pub closes_at: SimTime,
    /// By instrument.
    pub lines: Vec<AuctionLine>,
}

/// One instrument of the open auction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuctionLine {
    pub instr: Instrument,
    /// Frozen mid.
    pub mid: Bp8,
    /// Someone has an interest (possibly the player alone).
    pub flashing: bool,
    /// The player's own resting interest: side and remaining size.
    pub own: Option<(Side, i64)>,
}

impl<S: MarketDataSource> Sim<S> {
    /// The open auction, if any: the flash and the player's own interest, nothing else.
    pub fn auction(&self) -> Option<AuctionView> {
        let s = self.auction.as_ref()?;
        let lines = s
            .mids()
            .into_iter()
            .map(|(instr, mid)| AuctionLine {
                instr,
                mid,
                flashing: s.has_interest(instr),
                own: s.interest_of(Party::Player, instr),
            })
            .collect();
        Some(AuctionView {
            session_id: s.id,
            segment: s.segment,
            closes_at: s.closes_at,
            lines,
        })
    }

    /// Opening and closing times of the day's auctions; none if they are off, or if there are
    /// platforms instead.
    pub fn auction_windows(&self) -> Vec<(SimTime, SimTime)> {
        self.schedule().iter().map(|w| (w.open, w.close)).collect()
    }

    fn schedule(&self) -> Vec<Window> {
        if self.cfg.auctions && !self.platforms.on {
            windows(self.cfg.start, self.cfg.end)
        } else {
            Vec::new()
        }
    }

    /// What everyone sees, by pillar; `None` for an instrument not in an open auction.
    pub(crate) fn seen_lines(&self) -> Vec<Option<SeenLine>> {
        let mut flags = vec![None; self.books.len()];
        if let Some(s) = &self.auction {
            for (instr, frozen_mid) in s.mids() {
                if let Some(i) = self.pillar_of(instr) {
                    flags[i] = Some(SeenLine {
                        frozen_mid,
                        flashing: s.has_interest(instr),
                    });
                }
            }
        }
        flags
    }

    /// What agents see of the auction, given its [`Sim::seen_lines`].
    pub(crate) fn auction_seen<'a>(
        &self,
        lines: &'a [Option<SeenLine>],
    ) -> Option<AuctionSeen<'a>> {
        let session_id = self.auction.as_ref()?.id;
        Some(AuctionSeen { session_id, lines })
    }

    /// Closes the auction if it is over, then opens the one that is due.
    pub(crate) fn auction_step(&mut self) {
        let t = self.t;
        if let Some(s) = self.auction.take_if(|s| s.closes_at <= t) {
            let session_id = s.id;
            s.close();
            self.emit(Event::AuctionClose { session_id });
        }
        for w in self.schedule().into_iter().skip(self.auctions_due) {
            if t < w.open {
                break;
            }
            self.auctions_due += 1;
            if t < w.close {
                self.open_auction(w.segment, w.close);
            }
        }
    }

    /// Freezes the IDB mids (the player's own orders excluded) and opens the session, if
    /// the segment has any instrument with a two-sided book.
    pub(crate) fn open_auction(&mut self, segment: Segment, closes_at: SimTime) {
        let mids: Vec<(Instrument, Option<f64>)> = match segment {
            Segment::Swaps => self
                .books
                .iter()
                .zip(self.market.pillars())
                .enumerate()
                .map(|(i, (b, t))| {
                    // When quotes make the market, the composite without the player's prices.
                    let composite = self.composite_mark_bp(i).map(|bp| bp * 8.0);
                    let mid = composite.or_else(|| b.mid_excluding_bp8(Party::Player));
                    (Instrument::HicpZc(*t), mid)
                })
                .collect(),
            // Not modelled yet.
            Segment::Nominals | Segment::Fixings | Segment::IlBonds => Vec::new(),
        };
        let id = self.next_auction_id + 1;
        let Some(s) = MatchSession::freeze(id, segment, closes_at, mids) else {
            return;
        };
        self.next_auction_id = id;
        self.emit(Event::AuctionOpen {
            session_id: id,
            segment,
            mids: s.mids(),
            closes_at,
        });
        let mids = s.mids();
        self.brokers.end_where(Moot::Auction, |show| {
            mids.iter().any(|(instr, _)| *instr == show.instr)
        });
        self.auction = Some(s);
    }

    pub(crate) fn post_interest(
        &mut self,
        by: Party,
        instr: Instrument,
        side: Side,
        size_mm: i64,
    ) -> Result<(), VenueError> {
        let interest_id = self.next_interest_id + 1;
        let session_id = self.auction.as_ref().ok_or(VenueError::NoAuction)?.id;
        let pillar = self
            .pillar_of(instr)
            .ok_or(VenueError::NotInAuction(instr))?;
        let pre = self.pre_trade(instr, pillar);
        let session = self.auction.as_mut().ok_or(VenueError::NoAuction)?;
        let posted = session.post(interest_id, by, instr, side, size_mm)?;
        self.next_interest_id = interest_id;
        if let Some(old) = posted.replaced {
            self.emit(Event::AuctionPull { interest_id: old });
            self.agents.on_interest_pulled(by, pillar, self.t);
        }
        self.emit(Event::AuctionInterest {
            session_id,
            interest_id,
            by,
            instr,
            side,
            size_mm,
        });
        self.agents.on_interest_ack(by, pillar, side, size_mm);
        for c in posted.crosses {
            self.next_trade_id += 1;
            let trade_id = self.next_trade_id;
            self.emit(Event::AuctionTrade {
                session_id,
                trade_id,
                instr,
                buyer: c.buyer,
                seller: c.seller,
                px: c.px,
                size_mm: c.size_mm,
            });
            // Buyer and seller offset each other: no flow reaches the market.
            for (who, side, counterparty) in [
                (c.buyer, Side::Buy, c.seller),
                (c.seller, Side::Sell, c.buyer),
            ] {
                self.agents
                    .on_auction_fill(who, pillar, side, c.size_mm, self.t);
                self.record_trade(
                    who,
                    TradeRecord {
                        t: self.t,
                        instr,
                        side,
                        px: c.px,
                        size_mm: c.size_mm,
                        counterparty,
                        venue: TradeVenue::Auction(trade_id),
                        role: TradeRole::Auction,
                        mid_bp: pre.mid_bp,
                        fair_bp: pre.fair_bp,
                        mid_is_fair: pre.mid_is_fair,
                        order_seq: pre.order_seq,
                        impact_dv01: 0.0,
                    },
                );
                if who == Party::Player {
                    self.flows[pillar].silent_trade(side.sign() * c.size_mm);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn pull_interest(&mut self, by: Party, instr: Instrument) -> Result<(), VenueError> {
        let session = self.auction.as_mut().ok_or(VenueError::NoAuction)?;
        let interest_id = session.pull(by, instr)?;
        self.emit(Event::AuctionPull { interest_id });
        if let Some(pillar) = self.pillar_of(instr) {
            self.agents.on_interest_pulled(by, pillar, self.t);
        }
        Ok(())
    }

    pub(crate) fn pull_player_interests(
        &mut self,
        instr: Option<Instrument>,
    ) -> Result<(), VenueError> {
        match instr {
            Some(instr) => self.pull_interest(Party::Player, instr),
            None => {
                let session = self.auction.as_mut().ok_or(VenueError::NoAuction)?;
                for interest_id in session.pull_all(Party::Player) {
                    self.emit(Event::AuctionPull { interest_id });
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load_session;
    use infl_core::{Command, EventRecord, Tenor};
    use infl_data::ReplaySource;
    use std::path::Path;

    fn session(seed: u64, auctions: bool) -> Sim<ReplaySource> {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        load_session(
            &root.join("scenarios"),
            "2026-03-03",
            &root.join("data/fixings/hicpxt_ea_i15.csv"),
            Some(seed),
            auctions,
        )
        .unwrap()
        .2
    }

    fn zc(years: u32) -> Instrument {
        Instrument::HicpZc(Tenor::years(years).unwrap())
    }

    fn at(h: i64, m: i64, s: i64) -> SimTime {
        SimTime::from_hms(h, m, s)
    }

    /// A session at `t`, events so far dropped.
    fn run_to(t: SimTime) -> Sim<ReplaySource> {
        let mut sim = session(42, true);
        sim.run_until(t, false);
        sim.take_events();
        sim
    }

    /// Just after the opening of the first auction, the dealers' interests (none yet) left
    /// to the tests: no step is taken after this.
    fn opened() -> Sim<ReplaySource> {
        run_to(at(8, 45, 0))
    }

    fn int(years: u32, side: Side, size_mm: i64) -> Command {
        Command::Interest {
            instr: zc(years),
            side,
            size_mm,
        }
    }

    fn line(sim: &Sim<ReplaySource>, years: u32) -> AuctionLine {
        let v = sim.auction().unwrap();
        *v.lines.iter().find(|l| l.instr == zc(years)).unwrap()
    }

    /// Time, frozen mids and closing time.
    type Opening = (SimTime, Vec<(Instrument, Bp8)>, SimTime);

    fn opening(events: &[EventRecord]) -> Option<Opening> {
        events.iter().find_map(|r| match &r.event {
            Event::AuctionOpen {
                mids, closes_at, ..
            } => Some((r.t, mids.clone(), *closes_at)),
            _ => None,
        })
    }

    // ---------- schedule ----------

    #[test]
    fn four_swap_sessions_of_five_minutes() {
        let w = windows(at(7, 0, 0), at(18, 30, 0));
        let times: Vec<_> = w.iter().map(|w| (w.open, w.close)).collect();
        assert_eq!(
            times,
            [
                (at(8, 45, 0), at(8, 50, 0)),
                (at(10, 15, 0), at(10, 20, 0)),
                (at(14, 0, 0), at(14, 5, 0)),
                (at(16, 30, 0), at(16, 35, 0)),
            ]
        );
        assert!(w.iter().all(|w| w.segment == Segment::Swaps));
    }

    #[test]
    fn only_sessions_that_open_during_the_day_and_they_end_with_it() {
        let w = windows(at(9, 0, 0), at(14, 1, 0));
        let times: Vec<_> = w.iter().map(|w| (w.open, w.close)).collect();
        assert_eq!(
            times,
            [(at(10, 15, 0), at(10, 20, 0)), (at(14, 0, 0), at(14, 1, 0)),]
        );
        assert!(windows(at(9, 0, 0), at(10, 15, 0)).is_empty());
    }

    #[test]
    fn the_pacer_windows_are_the_sessions_if_auctions_are_on() {
        assert!(session(42, false).auction_windows().is_empty());
        let w = session(42, true).auction_windows();
        assert_eq!(w.len(), 4);
        assert_eq!(w[0], (at(8, 45, 0), at(8, 50, 0)));
    }

    // ---------- opening and closing ----------

    #[test]
    fn opens_on_time_with_the_frozen_idb_mids_and_closes_five_minutes_later() {
        let mut sim = run_to(at(8, 44, 59));
        assert!(sim.auction().is_none());
        let mids: Vec<(Instrument, Bp8)> = (0..sim.pillars().len())
            .map(|i| {
                let mid = sim.order_book(i).mid_excluding_bp8(Party::Player).unwrap();
                let instr = Instrument::HicpZc(sim.pillars()[i]);
                (instr, Bp8(mid.round() as i64))
            })
            .collect();
        sim.run_until(at(8, 45, 0), false);
        let (t, frozen, closes_at) = opening(&sim.take_events()).unwrap();
        assert_eq!((t, closes_at), (at(8, 45, 0), at(8, 50, 0)));
        assert_eq!(frozen, mids);
        let v = sim.auction().unwrap();
        assert_eq!((v.segment, v.closes_at), (Segment::Swaps, closes_at));
        let shown: Vec<_> = v.lines.iter().map(|l| (l.instr, l.mid)).collect();
        assert_eq!(shown, mids);

        sim.run_until(at(8, 49, 59), false);
        assert!(sim.auction().is_some());
        let still: Vec<_> = sim.auction().unwrap().lines.iter().map(|l| l.mid).collect();
        assert!(still.iter().zip(&mids).all(|(a, (_, b))| a == b), "frozen");
        sim.take_events();
        sim.run_until(at(8, 50, 0), false);
        assert!(sim.auction().is_none());
        let closes: Vec<_> = sim
            .take_events()
            .iter()
            .filter(|r| matches!(r.event, Event::AuctionClose { .. }))
            .map(|r| r.t)
            .collect();
        assert_eq!(closes, [at(8, 50, 0)]);
    }

    #[test]
    fn the_auction_opens_and_closes_before_the_agents_of_its_step() {
        // The session a dealer knows of, as its debug form shows it.
        let knows = |t: SimTime, session: &str| {
            format!("{:?}", run_to(t).agents.dealers[0]).contains(&format!("session: {session}"))
        };
        assert!(knows(at(8, 44, 59), "None"));
        assert!(knows(at(8, 45, 0), "Some(1)"));
        assert!(knows(at(8, 49, 59), "Some(1)"));
        assert!(knows(at(8, 50, 0), "None"));
    }

    #[test]
    fn the_players_orders_do_not_move_the_frozen_mid() {
        let frozen = |post: bool| {
            let mut sim = run_to(at(8, 44, 59));
            if post {
                let i = sim.pillar_of(zc(10)).unwrap();
                let bid = sim.order_book(i).best(Side::Buy).unwrap().0;
                sim.command(Command::Post {
                    instr: zc(10),
                    side: Side::Buy,
                    px: Bp8(bid.0 + 1),
                    size_mm: 25,
                })
                .unwrap();
                assert!(sim.player_book().trades().is_empty(), "it rests");
            }
            sim.run_until(at(8, 45, 0), false);
            line(&sim, 10).mid
        };
        assert_eq!(frozen(true), frozen(false));
    }

    #[test]
    fn an_instrument_without_a_two_sided_book_is_not_in_the_session() {
        let mut sim = run_to(at(8, 44, 59));
        let i = sim.pillar_of(zc(10)).unwrap();
        let bids: Vec<u64> = (1..=3)
            .flat_map(|d| sim.books[i].orders_of(Party::Dealer(d)))
            .filter(|o| o.side == Side::Buy)
            .map(|o| o.id)
            .collect();
        for id in bids {
            sim.books[i].cancel(id);
        }
        // The player's own bid does not make the book two-sided.
        let ask = sim.books[i].best(Side::Sell).unwrap().0;
        sim.command(Command::Post {
            instr: zc(10),
            side: Side::Buy,
            px: Bp8(ask.0 - 8),
            size_mm: 25,
        })
        .unwrap();
        sim.open_auction(Segment::Swaps, at(8, 50, 0));
        let v = sim.auction().unwrap();
        assert_eq!(v.lines.len(), sim.pillars().len() - 1);
        assert!(v.lines.iter().all(|l| l.instr != zc(10)));
        assert_eq!(
            sim.command(int(10, Side::Buy, 25)).unwrap_err(),
            "10y is not in the auction"
        );
    }

    #[test]
    fn segments_not_modelled_open_no_session() {
        let mut sim = run_to(at(9, 0, 0));
        for segment in [Segment::Nominals, Segment::Fixings, Segment::IlBonds] {
            sim.open_auction(segment, at(9, 5, 0));
            assert!(sim.auction().is_none());
            assert!(sim.take_events().is_empty());
        }
        sim.open_auction(Segment::Swaps, at(9, 5, 0));
        assert!(sim.auction().is_some());
    }

    #[test]
    fn a_session_the_clock_stepped_over_never_opens() {
        let mut sim = run_to(at(8, 44, 0));
        sim.cfg.step_ms = 7 * SimTime::MINUTE;
        sim.run_until(at(8, 51, 0), false);
        assert_eq!(sim.time(), at(8, 51, 0));
        assert!(sim.auction().is_none() && opening(&sim.take_events()).is_none());
    }

    #[test]
    fn a_session_day_that_ends_in_an_auction_closes_it_first() {
        let mut sim = session(42, true);
        sim.cfg.end = at(8, 46, 0);
        sim.run_until(at(8, 45, 30), false);
        sim.command(int(10, Side::Buy, 25)).unwrap();
        assert_eq!(sim.run_until(at(9, 0, 0), false), crate::Stop::End);
        assert!(sim.auction().is_none());
        let events = sim.take_events();
        let last = &events[events.len() - 1];
        assert!(matches!(last.event, Event::SessionEnd));
        let close = events
            .iter()
            .find(|r| matches!(r.event, Event::AuctionClose { .. }))
            .unwrap();
        assert_eq!(close.t, at(8, 46, 0));
        assert!(sim.command(int(10, Side::Buy, 25)).is_err());
    }

    // ---------- player commands ----------

    #[test]
    fn commands_outside_a_session_are_refused_and_journaled() {
        for auctions in [true, false] {
            let mut sim = session(42, auctions);
            sim.run_until(at(8, if auctions { 44 } else { 46 }, 0), false);
            sim.take_events();
            for cmd in [
                int(10, Side::Buy, 25),
                Command::PullInterest {
                    instr: Some(zc(10)),
                },
                Command::PullInterest { instr: None },
            ] {
                assert_eq!(sim.command(cmd.clone()).unwrap_err(), "no auction now");
                let events = sim.take_events();
                assert!(matches!(&events[0].event, Event::PlayerCommand { cmd: c } if *c == cmd));
                assert!(matches!(events[1].event, Event::CommandRejected { .. }));
                assert_eq!(events.len(), 2);
            }
        }
        // After the close, and with interest left resting at the close.
        let mut sim = opened();
        sim.command(int(10, Side::Buy, 25)).unwrap();
        sim.run_until(at(8, 50, 0), false);
        assert!(sim.command(int(10, Side::Buy, 25)).is_err());
        sim.run_until(at(10, 15, 0), false);
        assert_eq!(line(&sim, 10).own, None, "cancelled at the close");
    }

    #[test]
    fn the_player_posts_replaces_and_pulls() {
        let mut sim = opened();
        assert_eq!((line(&sim, 10).own, line(&sim, 10).flashing), (None, false));
        sim.command(int(10, Side::Buy, 25)).unwrap();
        assert_eq!(line(&sim, 10).own, Some((Side::Buy, 25)));
        assert!(line(&sim, 10).flashing && !line(&sim, 5).flashing);
        sim.command(int(10, Side::Buy, 40)).unwrap();
        assert_eq!(line(&sim, 10).own, Some((Side::Buy, 40)));
        assert!(sim.command(int(10, Side::Sell, 5)).is_err());
        sim.command(int(5, Side::Sell, 10)).unwrap();
        sim.command(Command::PullInterest {
            instr: Some(zc(10)),
        })
        .unwrap();
        assert_eq!((line(&sim, 10).own, line(&sim, 10).flashing), (None, false));
        assert!(
            sim.command(Command::PullInterest {
                instr: Some(zc(10))
            })
            .is_err()
        );
        sim.command(Command::PullInterest { instr: None }).unwrap();
        assert_eq!(line(&sim, 5).own, None);
        sim.command(Command::PullInterest { instr: None }).unwrap();
        // Every withdrawal is journaled, the replacement's too.
        let events = sim.take_events();
        let ids = |pulls: bool| -> Vec<u64> {
            let id = |r: &EventRecord| match r.event {
                Event::AuctionPull { interest_id } if pulls => Some(interest_id),
                Event::AuctionInterest { interest_id, .. } if !pulls => Some(interest_id),
                _ => None,
            };
            events.iter().filter_map(id).collect()
        };
        assert_eq!(ids(false), [1, 2, 3]);
        assert_eq!(ids(true), [1, 2, 3]);
    }

    #[test]
    fn reduce_only_when_stopped_out() {
        let mut sim = opened();
        let long = |sim: &mut Sim<ReplaySource>| {
            sim.post_interest(Party::Dealer(1), zc(10), Side::Sell, 25)
                .unwrap();
            sim.command(int(10, Side::Buy, 25)).unwrap();
        };
        long(&mut sim);
        assert_eq!(sim.player_book().position(zc(10)), 25);
        sim.limits.evaluate(&[0.0; 6], 0.0, -1e9);
        assert!(sim.limits().stopped_out());
        assert_eq!(
            sim.command(int(10, Side::Buy, 10)).unwrap_err(),
            "stopped out: reduce-only"
        );
        assert!(sim.command(int(5, Side::Sell, 10)).is_err());
        sim.command(int(10, Side::Sell, 25)).unwrap();
        sim.command(Command::PullInterest { instr: None }).unwrap();
    }

    // ---------- fills ----------

    #[test]
    fn a_fill_goes_to_both_books_at_the_frozen_mid_without_impact() {
        for (player_first, side) in [
            (true, Side::Buy),
            (true, Side::Sell),
            (false, Side::Buy),
            (false, Side::Sell),
        ] {
            let mut sim = opened();
            let i = sim.pillar_of(zc(10)).unwrap();
            let (fair, mid) = (sim.market().fair_bp(i), sim.mark_bp(zc(10)));
            let frozen = line(&sim, 10).mid;
            let before = sim.agents.dealers[0].inventory()[i];
            let dealer = |sim: &mut Sim<ReplaySource>, size| {
                sim.post_interest(Party::Dealer(1), zc(10), side.opposite(), size)
                    .unwrap();
            };
            if player_first {
                sim.command(int(10, side, 25)).unwrap();
                dealer(&mut sim, 10);
                assert_eq!(line(&sim, 10).own, Some((side, 15)), "the rest stays");
            } else {
                dealer(&mut sim, 10);
                sim.command(int(10, side, 25)).unwrap();
            }
            let trades = sim.player_book().trades();
            assert_eq!(trades.len(), 1);
            let t = &trades[0];
            assert_eq!((t.role, t.side, t.px), (TradeRole::Auction, side, frozen));
            assert_eq!((t.size_mm, t.counterparty), (10, Party::Dealer(1)));
            assert!((t.mid_bp - mid).abs() < 1e-9 && (t.fair_bp - fair).abs() < 1e-9);
            assert!(
                (sim.market().fair_bp(i) - fair).abs() < 1e-12,
                "a cross leaves no net flow"
            );
            assert_eq!(
                sim.agents.dealers[0].inventory()[i],
                before - side.sign() * 10
            );
            let (buyer, seller) = match side {
                Side::Buy => (Party::Player, Party::Dealer(1)),
                Side::Sell => (Party::Dealer(1), Party::Player),
            };
            let trades: Vec<Event> = sim
                .take_events()
                .into_iter()
                .filter(|r| matches!(r.event, Event::AuctionTrade { .. }))
                .map(|r| r.event)
                .collect();
            let [Event::AuctionTrade { trade_id, .. }] = trades[..] else {
                panic!("{trades:?}")
            };
            assert_eq!(
                trades[0],
                Event::AuctionTrade {
                    session_id: 1,
                    trade_id,
                    instr: zc(10),
                    buyer,
                    seller,
                    px: frozen,
                    size_mm: 10,
                }
            );
        }
    }

    #[test]
    fn a_fill_hedges_the_client_flow_the_player_holds() {
        // A client bought 100mm from the player, who buys 40 back in the auction: the next
        // 60 on the screen are a hedge, what follows is the player's own.
        for with_auction in [true, false] {
            let mut sim = opened();
            let i = sim.pillar_of(zc(10)).unwrap();
            sim.flows[i].client_trade(100);
            if with_auction {
                sim.post_interest(Party::Dealer(1), zc(10), Side::Sell, 40)
                    .unwrap();
                sim.command(int(10, Side::Buy, 40)).unwrap();
                assert_eq!(sim.player_book().position(zc(10)), 40);
            }
            let left = if with_auction { 60 } else { 100 };
            assert_eq!(sim.flows[i].unhedged(), left);
            // Enough to lift in one clip.
            let offer = sim.order_book(i).best(Side::Sell).unwrap().0;
            sim.post(Party::Dealer(2), zc(10), Side::Sell, offer, 200)
                .unwrap();
            let before = sim.market().fair_bp(i);
            sim.command(Command::Aggress {
                instr: zc(10),
                side: Side::Buy,
                size_mm: 110,
            })
            .unwrap();
            let pv01 = sim.player_book().pv01_table().get(zc(10).tenor());
            let want = sim.impact_params().kernel_bp((110 - left) as f64 * pv01, 0);
            let got = sim.market().fair_bp(i) - before;
            assert!((got - want).abs() < 1e-9, "{got} vs {want}");
        }
    }

    // ---------- anonymity ----------

    /// The auction as the player and the dealers see it after `dealers` posted.
    fn seen_after(
        posts: &[(u8, Side, i64)],
        player: Option<(Side, i64)>,
    ) -> (AuctionView, Vec<Option<SeenLine>>) {
        let mut sim = opened();
        for (d, side, size) in posts {
            sim.post_interest(Party::Dealer(*d), zc(10), *side, *size)
                .unwrap();
        }
        if let Some((side, size)) = player {
            sim.command(int(10, side, size)).unwrap();
        }
        (sim.auction().unwrap(), sim.seen_lines())
    }

    #[test]
    fn nothing_is_visible_but_the_flash_and_ones_own_interest() {
        let one_buyer = seen_after(&[(1, Side::Buy, 25)], None);
        for posts in [
            &[(2, Side::Buy, 25)][..],
            &[(1, Side::Buy, 100)],
            &[(1, Side::Sell, 25)],
            &[
                (1, Side::Sell, 10),
                (2, Side::Sell, 10),
                (3, Side::Sell, 50),
            ],
            // A partial cross leaves a seller.
            &[(1, Side::Buy, 10), (2, Side::Sell, 25)],
        ] {
            assert_eq!(seen_after(posts, None), one_buyer, "{posts:?}");
        }
        let (view, flashing) = &one_buyer;
        assert_eq!(view.lines.iter().filter(|l| l.flashing).count(), 1);
        assert!(view.lines.iter().all(|l| l.own.is_none()));
        // What agents get is the same flags.
        let seen = AuctionSeen {
            session_id: view.session_id,
            lines: flashing,
        };
        assert_eq!(
            seen.lines.iter().flatten().filter(|l| l.flashing).count(),
            1
        );
        // With an own interest: same picture whoever is on the same side, and alone.
        let alone = seen_after(&[], Some((Side::Buy, 10)));
        for posts in [
            &[(1, Side::Buy, 25)][..],
            &[(1, Side::Buy, 5), (2, Side::Buy, 100)],
        ] {
            assert_eq!(seen_after(posts, Some((Side::Buy, 10))), alone);
        }
    }

    #[test]
    fn a_test_tells_the_side_only_by_trading_or_not() {
        // An interest that does not trade while the instrument flashes: same side.
        let mut sim = opened();
        sim.post_interest(Party::Dealer(1), zc(10), Side::Buy, 25)
            .unwrap();
        assert!(line(&sim, 10).flashing);
        sim.command(int(10, Side::Buy, 10)).unwrap();
        assert!(sim.player_book().trades().is_empty());
        sim.command(Command::PullInterest { instr: None }).unwrap();
        assert!(line(&sim, 10).flashing, "the buyer is still there");
        // One that trades: opposite side. The test costs a position.
        let mut sim = opened();
        sim.post_interest(Party::Dealer(1), zc(10), Side::Sell, 25)
            .unwrap();
        sim.command(int(10, Side::Buy, 10)).unwrap();
        assert_eq!(sim.player_book().position(zc(10)), 10);
        assert!(line(&sim, 10).flashing && line(&sim, 10).own.is_none());
    }

    #[test]
    fn agents_see_the_open_auction_and_only_then() {
        let sim = opened();
        assert!(
            sim.seen_lines()
                .iter()
                .all(|l| l.is_some_and(|l| !l.flashing))
        );
        let sim = run_to(at(8, 40, 0));
        assert!(sim.seen_lines().iter().all(Option::is_none));
    }
}
