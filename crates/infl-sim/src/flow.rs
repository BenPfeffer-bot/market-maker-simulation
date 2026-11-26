//! What the player's trades bring into the market, one ledger per pillar.
//!
//! Risk moves the fair once, when a client or the player takes it. A client trade the player
//! won and the player's own aggression the same way are one transfer, whichever came first:
//! hedging client flow moves nothing more, and client flow met from what the player bought
//! before only moves the fair by what exceeds it. What the player trades passively with
//! dealers, or in an auction, never moves the fair; it takes over client flow (the hedge is
//! done), or is there to meet the next one.
//!
//! What has been moved is a function of the net trades, so any order of the same client and
//! own trades moves the fair by the same amount, up to decay, and a round trip moves it there
//! and back.

/// Net trades of one pillar, EUR mm.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FlowLedger {
    /// What clients traded with the player, signed as they traded.
    client: i64,
    /// What the player aggressed on the IDB.
    own: i64,
    /// What the player traded with dealers passively or in auctions.
    silent: i64,
}

/// Part of `a` that `b` covers: nothing unless they have the same sign.
fn covered(a: i64, b: i64) -> i64 {
    if a.signum() == b.signum() {
        a.signum() * a.abs().min(b.abs())
    } else {
        0
    }
}

impl FlowLedger {
    /// Client flow left after what silent trades took over.
    fn left(self) -> i64 {
        self.client - covered(self.client, self.silent)
    }

    /// Client flow the player holds and has not hedged, signed as the clients traded. The
    /// position is at least as large, on the other side.
    #[cfg(test)]
    pub fn unhedged(self) -> i64 {
        self.left() - covered(self.left(), self.own)
    }

    /// What has moved the fair so far.
    fn moved(self) -> i64 {
        self.client + self.own - covered(self.left(), self.own)
    }

    fn moves(&mut self, f: impl FnOnce(&mut Self)) -> i64 {
        let before = self.moved();
        f(self);
        self.moved() - before
    }

    /// A client traded `mm` with the player; returns what moves the fair.
    pub fn client_trade(&mut self, mm: i64) -> i64 {
        self.moves(|l| l.client += mm)
    }

    /// The player aggressed `mm`; returns what moves the fair.
    pub fn own_trade(&mut self, mm: i64) -> i64 {
        self.moves(|l| l.own += mm)
    }

    /// The player traded `mm` with a dealer, without aggressing on the IDB: nothing moves.
    pub fn silent_trade(&mut self, mm: i64) {
        self.silent += mm;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_hedge_before_and_after_the_client() {
        // Bought 50, sold 100 to a client (50 more than it had bought), bought 100 (50 hedge),
        // sold 100 back.
        let mut l = FlowLedger::default();
        assert_eq!(l.own_trade(50), 50);
        assert_eq!((l.client_trade(100), l.unhedged()), (50, 50));
        assert_eq!((l.own_trade(100), l.unhedged()), (50, 0));
        assert_eq!((l.own_trade(-100), l.unhedged()), (-50, 50));
        // The other order: the client first, then 50: the same 100 in all.
        let mut l = FlowLedger::default();
        assert_eq!((l.client_trade(100), l.own_trade(50)), (100, 0));
        // Own trades the other way are new risk: nothing is hedged.
        assert_eq!((l.own_trade(-70), l.unhedged()), (-20, 100));
    }

    #[test]
    fn golden_silent_trades_take_over_client_flow_and_move_nothing() {
        // A client bought 100; 60 are bought back in an auction: 40 left to hedge, so a clip
        // of 50 is 10 of new risk.
        let mut l = FlowLedger::default();
        l.client_trade(100);
        l.silent_trade(60);
        assert_eq!(l.unhedged(), 40);
        assert_eq!((l.own_trade(50), l.unhedged()), (10, 0));
        // Bought before the client: the client moves the fair in full, 40 are left.
        let mut l = FlowLedger::default();
        l.silent_trade(60);
        assert_eq!((l.client_trade(100), l.unhedged()), (100, 40));
    }

    #[test]
    fn the_unhedged_flow_is_bounded_by_the_position_whatever_the_trades() {
        for seed in 0..2_000 {
            let mut l = FlowLedger::default();
            let mut position = 0;
            for k in 0..12 {
                let draw = |what: &str, below: u64| {
                    infl_core::rng::stream_seed(seed, &format!("{what}/{k}")) % below
                };
                let mm = draw("mm", 21) as i64 - 10;
                match draw("who", 3) {
                    0 => {
                        let moved = l.client_trade(mm);
                        assert!(moved * mm >= 0 && moved.abs() <= mm.abs());
                        position -= mm;
                    }
                    1 => {
                        let moved = l.own_trade(mm);
                        assert!(moved * mm >= 0 && moved.abs() <= mm.abs());
                        position += mm;
                    }
                    _ => {
                        l.silent_trade(mm);
                        position += mm;
                    }
                }
                let held = l.unhedged();
                assert!(
                    held == 0 || (held * position < 0 && held.abs() <= position.abs()),
                    "seed {seed}: {held} unhedged with a position of {position}"
                );
            }
        }
    }
}
