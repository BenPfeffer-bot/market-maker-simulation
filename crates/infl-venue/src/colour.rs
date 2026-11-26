//! Colour: what a broker tells whoever asks about a tenor.
//!
//! Each broker remembers the trades it knows of (its reach), the prices given to it and who asks
//! it. Asked, it says which side trades, where, roughly how much, how many are behind it, whether
//! there is more, and that it is asked a lot. It never names a party nor gives a resting size. It
//! answers the parties it deals with more, more often and in more detail; it may refuse, be vague,
//! or be late with what it knew when it was asked. One that shades the truth rounds sizes up and
//! says that there is more behind on a price that is gone: but everything it says has a trade, a
//! price or a question behind it.
//!
//! What a broker says of a trade is never told to the parties of that trade, so nobody hears its
//! own flow back. Only trades make a side: a price shown and withdrawn makes none. Several
//! questions of one party count as one, and are answered once every [`ASK_EVERY_MS`] per tenor and
//! [`PATIENCE`] times in [`ASKS_MS`] in all.
//!
//! Every draw is a hash of the seed, the broker and the number of the question or of the trade:
//! the desk has no random stream and nothing perturbs another. Magnitudes and personas are
//! placeholders (reference/assumptions.md).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use infl_core::rng::stream_seed;
use infl_core::{Bp8, BrokerId, Colour, Instrument, Party, Said, Side, SimTime};

/// How far back a broker speaks of trades and of prices given to it: this market trades a tenor a
/// few times a day.
pub const WINDOW_MS: i64 = 30 * SimTime::MINUTE;
/// How far back it counts questions.
pub const ASKS_MS: i64 = 10 * SimTime::MINUTE;
/// The same party is answered on the same tenor at most this often by one broker.
pub const ASK_EVERY_MS: i64 = 2 * SimTime::MINUTE;
/// And this many times in all over [`ASKS_MS`].
pub const PATIENCE: usize = 6;
/// Sizes are told in multiples of this, EUR mm, up to [`ROUGH_MAX_MM`] ("a hundred or more").
pub const ROUGH_MM: i64 = 25;
pub const ROUGH_MAX_MM: i64 = 100;
/// Asked about by so many others, a tenor is asked about a lot.
pub const ASKED_LOT: usize = 2;
/// One side trades when it does this many times the other.
pub const ONE_SIDED: i64 = 2;
/// A late answer comes this much later again.
pub const LATE_MS: i64 = 45 * SimTime::SECOND;

/// How a broker talks, in percent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Persona {
    /// How often it answers at all, to the party it deals with most.
    pub candour: u64,
    /// How often it does not shade what it says.
    pub honesty: u64,
    /// Of the screen trades, those it knows who did.
    pub reach: u64,
    /// How often each detail comes, to the party it deals with most.
    pub detail: u64,
    /// How often it is late.
    pub late: u64,
    /// Seconds before it answers.
    pub delay_s: [i64; 2],
}

impl Persona {
    /// The first is straight and slow, the second talks a lot and shades, the third says little
    /// and knows most.
    pub fn of(broker: BrokerId) -> Self {
        let of = |candour, honesty, reach, detail, late, delay_s| Self {
            candour,
            honesty,
            reach,
            detail,
            late,
            delay_s,
        };
        match broker.0 {
            1 => of(85, 95, 60, 80, 15, [4, 12]),
            2 => of(95, 55, 45, 90, 10, [2, 6]),
            _ => of(55, 90, 80, 60, 25, [5, 20]),
        }
    }
}

/// A trade on the tape, with the parties, which only a broker that knows of it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Deal {
    pub t: SimTime,
    pub trade_id: u64,
    pub instr: Instrument,
    /// Of the aggressor.
    pub side: Side,
    pub px: Bp8,
    pub size_mm: i64,
    pub aggressor: Party,
    pub passive: Party,
}

#[derive(Clone, Copy, Debug)]
struct Asked {
    t: SimTime,
    broker: BrokerId,
    by: Party,
    instr: Instrument,
}

/// A price given to a broker.
#[derive(Clone, Copy, Debug)]
struct Shown {
    t: SimTime,
    broker: BrokerId,
    by: Party,
    instr: Instrument,
    side: Side,
}

/// An answer, when it is time to give it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub due: SimTime,
    pub ask_id: u64,
    pub broker: BrokerId,
    pub to: Party,
    pub instr: Instrument,
    pub said: Said,
    /// The trades behind it.
    pub trades: Vec<u64>,
}

/// What the brokers know, and the answers on their way.
#[derive(Clone, Debug, Default)]
pub struct ColourDesk {
    seed: u64,
    deals: VecDeque<Deal>,
    asks: VecDeque<Asked>,
    shown: VecDeque<Shown>,
    /// Risk done through a broker, EUR mm × years.
    business: BTreeMap<(Party, BrokerId), i64>,
    replies: Vec<Reply>,
    last_id: u64,
}

impl ColourDesk {
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            ..Self::default()
        }
    }

    /// A trade is on the tape.
    pub fn on_deal(&mut self, deal: Deal) {
        self.deals.push_back(deal);
    }

    /// A price is given to a broker.
    pub fn on_show(
        &mut self,
        t: SimTime,
        broker: BrokerId,
        by: Party,
        instr: Instrument,
        side: Side,
    ) {
        self.shown.push_back(Shown {
            t,
            broker,
            by,
            instr,
            side,
        });
    }

    /// `who` traded that much through a broker.
    pub fn on_business(&mut self, who: Party, broker: BrokerId, instr: Instrument, size_mm: i64) {
        let risk = size_mm * i64::from(instr.tenor().n_years());
        *self.business.entry((who, broker)).or_default() += risk;
    }

    /// `parties` in the order a broker calls them: those it deals with more first.
    pub fn call_order(&self, broker: BrokerId, parties: &mut [Party]) {
        let of = |who: Party| self.business.get(&(who, broker)).copied().unwrap_or(0);
        parties.sort_by_key(|who| (-of(*who), *who));
    }

    /// The last number given, 0 if none.
    pub fn last_id(&self) -> u64 {
        self.last_id
    }

    /// `by` asks a broker about a tenor; the number of the question. `mute`: nobody talks now.
    /// `live`: has that party anything on that side of the tenor, resting or given?
    pub fn ask(
        &mut self,
        now: SimTime,
        broker: BrokerId,
        by: Party,
        instr: Instrument,
        mute: bool,
        live: impl Fn(Party, Side) -> bool,
    ) -> u64 {
        self.forget(now);
        self.last_id += 1;
        let ask_id = self.last_id;
        let persona = Persona::of(broker);
        let chance = |what: &str, percent: u64| self.chance(broker, what, ask_id, percent);
        let [from, to] = persona.delay_s;
        let spread = (to - from + 1).unsigned_abs();
        let delay_s = from + (self.draw(broker, "delay", ask_id) % spread).cast_signed();
        let late_ms = if chance("late", persona.late) {
            LATE_MS
        } else {
            0
        };
        let due = now.plus(delay_s * SimTime::SECOND + late_ms);
        let mine = self
            .asks
            .iter()
            .filter(|a| (a.broker, a.by) == (broker, by));
        let recent = |a: &&Asked| a.instr == instr && now.0 - a.t.0 < ASK_EVERY_MS;
        let again = mine.clone().count() >= PATIENCE || mine.clone().any(|a| recent(&a));
        // From all that it deals with the one it deals with most, down to a stranger.
        let favour = self.favour(broker, by);
        let of = |percent: u64| percent * (70 + 30 * favour / 100) / 100;
        let (said, trades) = if again {
            (Said::Again, Vec::new())
        } else if mute || !chance("candour", of(persona.candour)) {
            (Said::Refused, Vec::new())
        } else {
            let shades = !chance("honesty", persona.honesty);
            let keeps = |what: &str| chance(what, of(persona.detail));
            self.summary(broker, by, instr, shades, keeps, live)
        };
        let same = |r: &&Reply| (r.broker, r.to, r.instr) == (broker, by, instr);
        let before = self.replies.iter().filter(same).map(|r| r.due).max();
        let due = before.map_or(due, |t| t.max(due));
        if !again {
            self.asks.push_back(Asked {
                t: now,
                broker,
                by,
                instr,
            });
        }
        self.replies.push(Reply {
            due,
            ask_id,
            broker,
            to: by,
            instr,
            said,
            trades,
        });
        ask_id
    }

    /// The next answer that is due.
    pub fn poll(&mut self, now: SimTime) -> Option<Reply> {
        let due = self.replies.iter().enumerate();
        let due = due.filter(|(_, r)| r.due <= now);
        let (k, _) = due.min_by_key(|(_, r)| (r.due, r.ask_id))?;
        Some(self.replies.remove(k))
    }

    /// What a broker has to say of a tenor to `to`, and the trades behind it.
    fn summary(
        &self,
        broker: BrokerId,
        to: Party,
        instr: Instrument,
        shades: bool,
        keeps: impl Fn(&str) -> bool,
        live: impl Fn(Party, Side) -> bool,
    ) -> (Said, Vec<u64>) {
        let reach = Persona::of(broker).reach;
        let known: Vec<&Deal> = self
            .deals
            .iter()
            .filter(|d| d.instr == instr && d.aggressor != to && d.passive != to)
            .filter(|d| self.chance(broker, "knows", d.trade_id, reach))
            .collect();
        let others: BTreeSet<Party> = self
            .asks
            .iter()
            .filter(|a| (a.broker, a.instr) == (broker, instr) && a.by != to)
            .map(|a| a.by)
            .collect();
        let mut colour = Colour {
            asked: others.len() >= ASKED_LOT,
            ..Colour::default()
        };
        let mm = |side| -> i64 {
            let of = known.iter().filter(|d| d.side == side);
            of.map(|d| d.size_mm).sum()
        };
        let (buys, sells) = (mm(Side::Buy), mm(Side::Sell));
        colour.side = if buys >= ONE_SIDED * sells && buys > 0 {
            Some(Side::Buy)
        } else if sells >= ONE_SIDED * buys && sells > 0 {
            Some(Side::Sell)
        } else {
            None
        };
        colour.both = colour.side.is_none() && !known.is_empty();
        if known.is_empty() && !colour.asked {
            return (Said::Quiet, Vec::new());
        }
        let told = |d: &&&Deal| colour.side.is_none_or(|side| d.side == side);
        let behind_it: Vec<&Deal> = known.iter().filter(told).copied().collect();
        if keeps("px") {
            colour.px = behind_it.last().map(|d| d.px);
        }
        if let Some(side) = colour.side {
            let names: BTreeSet<Party> = behind_it.iter().map(|d| d.aggressor).collect();
            if keeps("size") {
                colour.rough_mm = Some(rough(buys.max(sells), shades));
            }
            if keeps("involved") {
                colour.involved = Some(names.len().min(3) as u8);
            }
            if keeps("behind") {
                let was_there = |who: Party| {
                    let of = |x: &Shown| (x.broker, x.by, x.instr, x.side);
                    let gone = (broker, who, instr, side);
                    self.shown.iter().any(|x| of(x) == gone)
                };
                let more = |who: &Party| live(*who, side) || (shades && was_there(*who));
                colour.behind = Some(names.iter().any(more));
            }
        }
        let trades = behind_it.iter().map(|d| d.trade_id).collect();
        (Said::Told(colour), trades)
    }

    fn forget(&mut self, now: SimTime) {
        let old = |t: SimTime| now.0 - t.0 > WINDOW_MS;
        let old_ask = |t: SimTime| now.0 - t.0 > ASKS_MS;
        while self.deals.front().is_some_and(|d| old(d.t)) {
            self.deals.pop_front();
        }
        while self.asks.front().is_some_and(|a| old_ask(a.t)) {
            self.asks.pop_front();
        }
        while self.shown.front().is_some_and(|x| old(x.t)) {
            self.shown.pop_front();
        }
    }

    /// What a party is to a broker, in percent of the one it deals with most; all are the same
    /// until it has dealt.
    fn favour(&self, broker: BrokerId, who: Party) -> u64 {
        let of = |(key, risk): (&(Party, BrokerId), &i64)| (key.1 == broker).then_some(*risk);
        let most = self.business.iter().filter_map(of).max().unwrap_or(0);
        if most <= 0 {
            return 100;
        }
        let own = self.business.get(&(who, broker)).copied().unwrap_or(0);
        (100 * own / most).unsigned_abs()
    }

    fn draw(&self, broker: BrokerId, what: &str, n: u64) -> u64 {
        stream_seed(self.seed, &format!("colour/{}/{what}/{n}", broker.0))
    }

    fn chance(&self, broker: BrokerId, what: &str, n: u64, percent: u64) -> bool {
        self.draw(broker, what, n) % 100 < percent
    }
}

/// To the nearest multiple of [`ROUGH_MM`], up for who shades.
fn rough(mm: i64, shades: bool) -> i64 {
    let plus = if shades { ROUGH_MM - 1 } else { ROUGH_MM / 2 };
    ((mm + plus) / ROUGH_MM * ROUGH_MM).min(ROUGH_MAX_MM)
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::Tenor;

    const A: Party = Party::Dealer(1);
    const B: Party = Party::Dealer(2);
    const C: Party = Party::Dealer(3);
    const P: Party = Party::Player;
    const K: Party = Party::Client(4);
    const T: SimTime = SimTime(9 * SimTime::HOUR);
    const ONE: BrokerId = BrokerId(1);

    fn zc(years: u32) -> Instrument {
        Instrument::HicpZc(Tenor::years(years).unwrap())
    }

    fn s(n: i64) -> SimTime {
        T.plus(n * SimTime::SECOND)
    }

    fn deal(id: u64, t: SimTime, side: Side, mm: i64, aggressor: Party, passive: Party) -> Deal {
        Deal {
            t,
            trade_id: id,
            instr: zc(10),
            side,
            px: Bp8(1680 + id as i64),
            size_mm: mm,
            aggressor,
            passive,
        }
    }

    fn nothing(_: Party, _: Side) -> bool {
        false
    }

    /// What the player is told by a broker of a desk made by `make`, over many seeds.
    fn told(broker: BrokerId, make: impl Fn(&mut ColourDesk)) -> Vec<Reply> {
        (0..400)
            .map(|seed| {
                let mut d = ColourDesk::new(seed);
                make(&mut d);
                d.ask(s(60), broker, P, zc(10), false, nothing);
                let r = d.poll(s(3600)).expect("an answer");
                assert_eq!((r.to, r.broker, r.instr), (P, broker, zc(10)));
                assert_eq!(d.poll(s(3600)), None);
                r
            })
            .collect()
    }

    fn colours(replies: &[Reply]) -> Vec<Colour> {
        let told = |r: &Reply| match r.said {
            Said::Told(c) => Some(c),
            _ => None,
        };
        replies.iter().filter_map(told).collect()
    }

    #[test]
    fn it_says_which_side_trades_where_and_roughly_how_much() {
        for side in [Side::Buy, Side::Sell] {
            let all = told(ONE, |d| {
                d.on_deal(deal(1, s(0), side, 25, A, B));
                d.on_deal(deal(2, s(10), side, 20, K, B));
                d.on_deal(deal(3, s(20), side.opposite(), 10, C, A));
            });
            // A broker that knows of the last one only says what it knows.
            let all: Vec<Reply> = all.into_iter().filter(|r| r.trades != [3]).collect();
            let cs = colours(&all);
            assert!(cs.len() > 200, "{}", cs.len());
            for c in cs.iter().filter(|c| c.side.is_some()) {
                assert_eq!((c.side, c.both), (Some(side), false));
                // Seen in part, 25, 20 or 45 (rounded 25, 25, 50), shaded up 25, 25, 50.
                assert!(c.rough_mm.is_none_or(|mm| [25, 50].contains(&mm)), "{c:?}");
                assert!(c.px.is_none_or(|px| [1681, 1682].contains(&px.0)));
                assert!(c.involved.is_none_or(|n| n == 1 || n == 2));
            }
            for wanted in [
                cs.iter().any(|c| c.rough_mm == Some(50)),
                cs.iter().any(|c| c.px == Some(Bp8(1682))),
                cs.iter().any(|c| c.involved == Some(2)),
                // Vague, at times.
                cs.iter().any(|c| c.rough_mm.is_none()),
            ] {
                assert!(wanted, "{side}");
            }
        }
    }

    #[test]
    fn both_ways_is_no_side() {
        let all = told(ONE, |d| {
            for id in 0..20 {
                let side = if id % 2 == 0 { Side::Buy } else { Side::Sell };
                d.on_deal(deal(id, s(id as i64), side, 25, A, B));
            }
        });
        let cs = colours(&all);
        let both = cs.iter().filter(|c| c.both).count();
        assert!(both * 10 > cs.len() * 7, "{both} of {}", cs.len());
        for c in cs.iter().filter(|c| c.both) {
            assert_eq!((c.side, c.rough_mm, c.behind), (None, None, None));
        }
    }

    #[test]
    fn sizes_are_multiples_of_25_and_a_hundred_is_the_most() {
        for (mm, honest, shaded) in [
            (5, 0, 25),
            (13, 25, 25),
            (37, 25, 50),
            (38, 50, 50),
            (90, 100, 100),
            (500, 100, 100),
        ] {
            let all = told(ONE, |d| {
                d.on_deal(deal(1, s(0), Side::Buy, mm, A, B));
            });
            let mut got: Vec<i64> = colours(&all).iter().filter_map(|c| c.rough_mm).collect();
            got.sort_unstable();
            got.dedup();
            let mut want = vec![honest, shaded];
            want.dedup();
            assert_eq!(got, want, "{mm}");
        }
    }

    #[test]
    fn with_nothing_to_say_it_says_so() {
        for said in told(ONE, |_| {}).iter().map(|r| r.said) {
            assert!(matches!(said, Said::Quiet | Said::Refused), "{said:?}");
        }
        // What is old is not colour any more, nor another tenor's.
        let old = told(ONE, |d| {
            d.on_deal(deal(1, s(59 - 1800), Side::Buy, 25, A, B));
            d.on_deal(Deal {
                instr: zc(5),
                ..deal(2, s(0), Side::Buy, 25, A, B)
            });
        });
        assert!(colours(&old).is_empty());
    }

    #[test]
    fn nobody_is_told_of_its_own_trades() {
        for own in [
            deal(1, s(0), Side::Buy, 25, P, B),
            deal(1, s(0), Side::Buy, 25, B, P),
        ] {
            assert!(colours(&told(ONE, |d| d.on_deal(own))).is_empty());
        }
    }

    #[test]
    fn a_price_shown_makes_no_side_and_no_more_behind_by_itself() {
        for broker in [1, 2, 3].map(BrokerId) {
            let all = told(broker, |d| {
                for k in 0..10 {
                    d.on_show(s(k), broker, A, zc(10), Side::Buy);
                }
            });
            assert!(colours(&all).is_empty(), "{broker}");
        }
        // With a trade of another party, it adds nothing either.
        let all = told(BrokerId(2), |d| {
            d.on_deal(deal(1, s(0), Side::Buy, 25, B, C));
            d.on_show(s(1), BrokerId(2), A, zc(10), Side::Buy);
        });
        let cs = colours(&all);
        assert!(!cs.is_empty() && cs.iter().all(|c| c.behind != Some(true)));
    }

    #[test]
    fn there_is_more_behind_when_who_traded_is_still_there_or_a_shader_says_so() {
        let behind = |broker: BrokerId, shown: bool, here: bool| {
            let mut n = [0, 0];
            for seed in 0..400 {
                let mut d = ColourDesk::new(seed);
                d.on_deal(deal(1, s(0), Side::Buy, 25, A, B));
                if shown {
                    d.on_show(s(1), broker, A, zc(10), Side::Buy);
                }
                let live = |p: Party, side: Side| here && (p, side) == (A, Side::Buy);
                d.ask(s(60), broker, P, zc(10), false, live);
                if let Said::Told(c) = d.poll(s(3600)).unwrap().said
                    && let Some(b) = c.behind
                {
                    n[usize::from(b)] += 1;
                }
            }
            n
        };
        let [no, yes] = behind(ONE, false, true);
        assert!(no == 0 && yes > 50);
        let [no, yes] = behind(ONE, false, false);
        assert!(yes == 0 && no > 50);
        // A price that is gone: rarely from the first, often from the second.
        let [no, yes] = behind(ONE, true, false);
        assert!(yes * 10 < no, "{yes} of {no}");
        let [no, yes] = behind(BrokerId(2), true, false);
        assert!(yes * 2 > no && no > 0, "{yes} of {no}");
    }

    #[test]
    fn it_is_asked_a_lot_by_others_only() {
        let asked = |by: &[Party]| {
            let mut n = 0;
            for seed in 0..200 {
                let mut d = ColourDesk::new(seed);
                for (k, who) in by.iter().enumerate() {
                    d.ask(s(k as i64), ONE, *who, zc(10), false, nothing);
                }
                let id = d.ask(s(60), ONE, P, zc(10), false, nothing);
                while let Some(r) = d.poll(s(3600)) {
                    if r.ask_id == id
                        && let Said::Told(c) = r.said
                    {
                        assert!(c.asked && c.side.is_none() && c.rough_mm.is_none());
                        n += 1;
                    }
                }
            }
            n
        };
        assert_eq!(asked(&[A]), 0);
        assert_eq!(asked(&[A, A, A, A]), 0, "one party however often");
        assert_eq!(asked(&[P, P, P, A]), 0, "the one that asks does not count");
        assert!(asked(&[A, B]) > 50);
    }

    #[test]
    fn the_same_question_is_answered_every_two_minutes_and_not_for_ever() {
        let mut d = ColourDesk::new(1);
        let mut said = Vec::new();
        for k in 0..600 {
            d.ask(s(k), ONE, P, zc(10), false, nothing);
            while let Some(r) = d.poll(s(k)) {
                said.push(r.said);
            }
        }
        let fresh = said.iter().filter(|x| **x != Said::Again).count();
        assert!((4..=5).contains(&fresh), "{fresh}");
        // All tenors together.
        let mut d = ColourDesk::new(1);
        let mut fresh = 0;
        for k in 0..30 {
            d.ask(s(k), ONE, P, zc(1 + k as u32), false, nothing);
        }
        while let Some(r) = d.poll(s(3600)) {
            fresh += usize::from(r.said != Said::Again);
        }
        assert_eq!(fresh, PATIENCE);
        // Another broker, another party: their own.
        let mut d = ColourDesk::new(1);
        for (broker, who) in [(1, P), (2, P), (3, P), (1, A), (1, B)] {
            d.ask(T, BrokerId(broker), who, zc(10), false, nothing);
        }
        while let Some(r) = d.poll(s(3600)) {
            assert_ne!(r.said, Said::Again);
        }
    }

    #[test]
    fn who_deals_more_is_told_more() {
        let answers = |business: i64| {
            let mut answered = 0;
            let mut details = 0;
            for seed in 0..1000 {
                let mut d = ColourDesk::new(seed);
                d.on_deal(deal(1, s(0), Side::Buy, 25, A, B));
                d.on_business(C, BrokerId(3), zc(10), 100);
                if business > 0 {
                    d.on_business(P, BrokerId(3), zc(10), business);
                }
                d.ask(s(60), BrokerId(3), P, zc(10), false, nothing);
                if let Said::Told(c) = d.poll(s(3600)).unwrap().said {
                    answered += 1;
                    details += usize::from(c.px.is_some()) + usize::from(c.rough_mm.is_some());
                }
            }
            (answered, details)
        };
        let (none, some, most) = (answers(0), answers(50), answers(100));
        assert!(
            none.0 + 30 < some.0 && some.0 + 30 < most.0,
            "{none:?} {some:?} {most:?}"
        );
        assert!(none.1 + 60 < some.1 && some.1 + 60 < most.1);
        assert!(none.0 > 100, "a stranger is told something");
    }

    #[test]
    fn each_broker_is_itself() {
        let one_deal = |d: &mut ColourDesk| d.on_deal(deal(1, s(0), Side::Buy, 25, A, B));
        let [a, b, c] = [1, 2, 3].map(|n| {
            let all = told(BrokerId(n), one_deal);
            let refused = all.iter().filter(|r| r.said == Said::Refused).count();
            let quiet = all.iter().filter(|r| r.said == Said::Quiet).count();
            let late = all.iter().filter(|r| r.due >= s(60 + 45)).count();
            (refused, quiet, late)
        });
        println!("refused, quiet, late: {a:?} {b:?} {c:?}");
        assert!(c.0 > a.0 && a.0 > b.0, "the third refuses most");
        assert!(b.1 > a.1 && a.1 > c.1, "and knows most");
        assert!(a.2 > 20 && b.2 > 10 && c.2 > 40, "late at times");
    }

    #[test]
    fn a_late_answer_is_what_was_known_when_it_was_asked() {
        for seed in 0..100 {
            let mut d = ColourDesk::new(seed);
            d.ask(T, ONE, P, zc(10), false, nothing);
            assert_eq!(d.poll(T), None, "not at once");
            d.on_deal(deal(1, s(1), Side::Buy, 25, A, B));
            let r = d.poll(s(3600)).unwrap();
            assert!(!matches!(r.said, Said::Told(_)));
            assert!(r.due >= s(4) && r.due <= s(12 + 45));
        }
    }

    #[test]
    fn asked_again_it_says_so_after_its_answer_not_before() {
        for seed in 0..200 {
            let mut d = ColourDesk::new(seed);
            let first = d.ask(T, ONE, P, zc(10), false, nothing);
            let again = d.ask(T, ONE, P, zc(10), false, nothing);
            let order: Vec<u64> = std::iter::from_fn(|| d.poll(s(3600)))
                .map(|r| r.ask_id)
                .collect();
            assert_eq!(order, [first, again]);
        }
    }

    #[test]
    fn nobody_talks_when_it_is_mute() {
        for seed in 0..50 {
            let mut d = ColourDesk::new(seed);
            d.on_deal(deal(1, s(0), Side::Buy, 25, A, B));
            d.ask(s(60), BrokerId(2), P, zc(10), true, nothing);
            assert_eq!(d.poll(s(3600)).unwrap().said, Said::Refused);
        }
    }

    #[test]
    fn answers_come_when_due_and_the_trades_behind_them_are_those_of_the_side_told() {
        let mut d = ColourDesk::new(3);
        for id in 1..6 {
            let side = if id == 3 { Side::Sell } else { Side::Buy };
            d.on_deal(deal(id, s(id as i64), side, 25, A, B));
        }
        let mut due = Vec::new();
        for (k, who) in [P, C].into_iter().enumerate() {
            d.ask(s(60 + k as i64), BrokerId(2), who, zc(10), false, nothing);
        }
        for now in 60..200 {
            while let Some(r) = d.poll(s(now)) {
                assert_eq!(r.due, s(now));
                due.push(r.due);
                if let Said::Told(c) = r.said
                    && c.side == Some(Side::Buy)
                {
                    assert!(!r.trades.is_empty() && !r.trades.contains(&3));
                }
            }
        }
        assert_eq!(due.len(), 2);
    }

    #[test]
    fn it_calls_those_it_deals_with_more_first() {
        let mut d = ColourDesk::new(1);
        d.on_business(C, ONE, zc(10), 10);
        d.on_business(P, ONE, zc(5), 30);
        d.on_business(A, BrokerId(2), zc(10), 500);
        let mut all = [P, A, B, C];
        d.call_order(ONE, &mut all);
        assert_eq!(all, [P, C, A, B]);
    }

    #[test]
    fn what_is_old_is_forgotten() {
        let mut d = ColourDesk::new(1);
        for k in 0..10_000 {
            d.on_deal(deal(k, s(k as i64), Side::Buy, 25, A, B));
            d.on_show(s(k as i64), ONE, A, zc(10), Side::Buy);
            if k % 100 == 0 {
                d.ask(s(k as i64), ONE, P, zc(10), false, nothing);
            }
        }
        assert!(d.deals.len() <= 1901 && d.shown.len() <= 1901 && d.asks.len() <= 7);
    }
}
