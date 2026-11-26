//! Calls waiting to be spoken. Audio must not lag the market: a quote call is replaced
//! by a newer call on the same instrument, and calls that waited too long are dropped
//! (the squawk text keeps everything). What answers the player comes first, then the trades, then
//! the prices. Time is passed in, so the policy is testable.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::announcer::{Call, CallKey};

/// A quote call older than this is not worth saying any more (placeholder, assumptions.md).
pub const QUOTE_MAX_AGE: Duration = Duration::from_secs(3);
/// Trades are said a little later still (placeholder, assumptions.md).
pub const TRADE_MAX_AGE: Duration = Duration::from_secs(8);
/// An answer to the player is said at once, or it is about something past.
pub const REPLY_MAX_AGE: Duration = Duration::from_secs(4);

/// What is said first, 0 the first. A call cuts one of a later rank.
pub fn rank(key: &CallKey) -> u8 {
    match key {
        CallKey::Reply => 0,
        CallKey::Trade(_) => 1,
        CallKey::Quote(_) => 2,
    }
}

#[derive(Default)]
pub struct Queue {
    items: VecDeque<(Instant, Call)>,
    dropped: u64,
}

impl Queue {
    pub fn push(&mut self, call: Call, now: Instant) {
        if matches!(call.key, CallKey::Quote(_) | CallKey::Reply) {
            let before = self.items.len();
            self.items.retain(|(_, c)| c.key != call.key);
            self.dropped += (before - self.items.len()) as u64;
        }
        let rank = rank(&call.key);
        let at = self
            .items
            .iter()
            .position(|(_, c)| self::rank(&c.key) > rank);
        self.items
            .insert(at.unwrap_or(self.items.len()), (now, call));
    }

    /// Next call still worth saying, with the time it was pushed.
    pub fn pop(&mut self, now: Instant) -> Option<(Call, Instant)> {
        while let Some((at, call)) = self.items.pop_front() {
            let max = match call.key {
                CallKey::Quote(_) => QUOTE_MAX_AGE,
                CallKey::Trade(_) => TRADE_MAX_AGE,
                CallKey::Reply => REPLY_MAX_AGE,
            };
            if now.saturating_duration_since(at) <= max {
                return Some((call, at));
            }
            self.dropped += 1;
        }
        None
    }

    /// Drops everything pending (mute).
    pub fn clear(&mut self) {
        self.dropped += self.items.len() as u64;
        self.items.clear();
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Calls superseded or dropped as stale so far.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Lang;
    use infl_core::{Instrument, SimTime, Tenor};

    fn instr(y: u32) -> Instrument {
        Instrument::HicpZc(Tenor::years(y).unwrap())
    }
    fn quote(y: u32, text: &str) -> Call {
        Call {
            key: CallKey::Quote(instr(y)),
            t: SimTime(0),
            lang: Lang::Fr,
            screen: String::new(),
            text: text.into(),
            mine: false,
        }
    }
    fn trade(id: u64) -> Call {
        Call {
            key: CallKey::Trade(id),
            ..quote(5, &format!("trade {id}"))
        }
    }
    fn texts(q: &mut Queue, now: Instant) -> Vec<String> {
        std::iter::from_fn(|| q.pop(now))
            .map(|(c, _)| c.text)
            .collect()
    }

    #[test]
    fn newer_quote_on_the_same_instrument_supersedes() {
        let t0 = Instant::now();
        let mut q = Queue::default();
        q.push(quote(5, "5y a"), t0);
        q.push(quote(10, "10y a"), t0);
        q.push(quote(5, "5y b"), t0);
        assert_eq!(q.len(), 2);
        assert_eq!(texts(&mut q, t0), ["10y a", "5y b"]);
        assert_eq!(q.dropped(), 1);
    }

    #[test]
    fn trades_are_never_superseded() {
        let t0 = Instant::now();
        let mut q = Queue::default();
        q.push(trade(1), t0);
        q.push(trade(2), t0);
        q.push(quote(5, "5y"), t0);
        assert_eq!(texts(&mut q, t0), ["trade 1", "trade 2", "5y"]);
    }

    #[test]
    fn a_trade_is_said_before_the_prices_that_wait() {
        let t0 = Instant::now();
        let mut q = Queue::default();
        q.push(quote(5, "5y"), t0);
        q.push(trade(1), t0);
        q.push(quote(10, "10y"), t0);
        q.push(trade(2), t0);
        assert_eq!(texts(&mut q, t0), ["trade 1", "trade 2", "5y", "10y"]);
    }

    #[test]
    fn the_last_answer_to_the_player_comes_first() {
        let t0 = Instant::now();
        let mut q = Queue::default();
        let reply = |text: &str| Call {
            key: CallKey::Reply,
            ..quote(5, text)
        };
        q.push(trade(1), t0);
        q.push(quote(5, "5y"), t0);
        q.push(reply("old"), t0);
        q.push(reply("new"), t0);
        assert_eq!(texts(&mut q, t0), ["new", "trade 1", "5y"]);
        assert_eq!(q.dropped(), 1);
    }

    #[test]
    fn stale_calls_are_dropped() {
        let t0 = Instant::now();
        let mut q = Queue::default();
        q.push(quote(5, "old quote"), t0);
        q.push(trade(1), t0);
        q.push(quote(10, "fresh quote"), t0 + Duration::from_secs(3));
        // 4 s later: the first quote is 4 s old (> 3 s), the trade 4 s (< 8 s).
        let now = t0 + Duration::from_secs(4);
        assert_eq!(texts(&mut q, now), ["trade 1", "fresh quote"]);
        assert_eq!(q.dropped(), 1);
        q.push(trade(2), t0);
        assert!(q.pop(t0 + Duration::from_secs(9)).is_none());
        assert_eq!(q.dropped(), 2);
    }
}
