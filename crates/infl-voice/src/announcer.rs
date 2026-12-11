//! The broker's calls (CONTEXT.md "Call"), derived from the IDB.
//!
//! The session observes the market at every sim step and after every player command:
//! it passes the step's events and the current top of book per instrument. Calls depend
//! only on those observations, the seed and the persona, so they are identical whatever
//! the pacing and in replay.
//!
//! Desk practice (user, 2026-11-22): the broker repeats every price a dealer gives;
//! a two-way is called « cinq ans, <bid>, <offer> »; a single side that moves is called
//! with its direction (« l'offre s'améliore à … », « le bid recule à … »); a trade is
//! « on se fait lever / taper sur le cinq ans, on traite pour … à …, le vendeur / l'acheteur
//! a encore du volume ? » (big figure dropped: it is known),
//! and the dealt side's change in the same step is not called (the dealer is asked
//! whether he does more; the next price on that side is called as a new one).

use infl_core::rng::stream_seed;
use infl_core::{Bp8, Event, EventRecord, Instrument, Party, Side, SimTime};
use rand::{RngExt, SeedableRng};
use rand_chacha::ChaCha8Rng;

use crate::Lang;
use crate::persona::Persona;
use crate::said::{Change, Said, What};

/// Best bid and best offer of one instrument.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Top {
    pub bid: Option<Bp8>,
    pub offer: Option<Bp8>,
}

/// What a call is about; a newer quote call supersedes a pending one with the same key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CallKey {
    Quote(Instrument),
    /// First trade id of the call.
    Trade(u64),
    /// The broker answers the player (push to talk).
    Reply,
}

/// One broker call.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub key: CallKey,
    pub t: SimTime,
    pub lang: Lang,
    /// For the screen, in figures.
    pub screen: String,
    /// For the voice, in words.
    pub text: String,
    /// The player is a party to this trade.
    pub mine: bool,
}

impl Call {
    /// `said` in both forms.
    pub fn new(key: CallKey, t: SimTime, lang: Lang, said: &Said, mine: bool) -> Self {
        Self {
            key,
            t,
            lang,
            screen: said.written(lang),
            text: said.spoken(lang),
            mine,
        }
    }
}

pub struct Announcer {
    persona: Persona,
    seed: u64,
    instruments: Vec<Instrument>,
    prev: Vec<Top>,
}

impl Announcer {
    /// `instruments`: the order of the tops passed to [`Announcer::observe`].
    pub fn new(persona: Persona, seed: u64, instruments: Vec<Instrument>) -> Self {
        let n = instruments.len();
        Self {
            persona,
            seed: stream_seed(seed, "announcer"),
            instruments,
            prev: vec![Top::default(); n],
        }
    }

    pub fn persona(&self) -> &Persona {
        &self.persona
    }

    /// Switches persona for the next calls.
    pub fn set_persona(&mut self, persona: Persona) {
        self.persona = persona;
    }

    /// Calls for one observation: `events` since the previous observation, `tops` now.
    pub fn observe(&mut self, t: SimTime, events: &[EventRecord], tops: &[Top]) -> Vec<Call> {
        let lang = self.persona.lang;
        let mut calls = Vec::new();
        // Trades: one call per (instrument, aggressor, side), listing the levels dealt.
        let mut groups: Vec<TradeGroup> = Vec::new();
        for r in events {
            if let Event::IdbTrade {
                trade_id,
                instr,
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                ..
            } = &r.event
            {
                let mine = *aggressor == Party::Player || *passive == Party::Player;
                match groups.iter_mut().find(|g| {
                    g.instr == *instr && g.aggressor == *aggressor && g.side == *aggressor_side
                }) {
                    Some(g) => {
                        g.levels.push((*px, *size_mm));
                        g.mine |= mine;
                    }
                    None => groups.push(TradeGroup {
                        first_id: *trade_id,
                        instr: *instr,
                        aggressor: *aggressor,
                        side: *aggressor_side,
                        levels: vec![(*px, *size_mm)],
                        mine,
                    }),
                }
            }
        }
        for g in &groups {
            let said = Said::Trade {
                instr: g.instr,
                side: g.side,
                levels: g.levels.clone(),
            };
            calls.push(Call::new(
                CallKey::Trade(g.first_id),
                t,
                lang,
                &said,
                g.mine,
            ));
        }
        // Quotes: compare with the previous observation; the dealt side is not called
        // and its next price counts as new.
        for (i, instr) in self.instruments.iter().enumerate() {
            let Some(&now) = tops.get(i) else { continue };
            let mut before = self.prev[i];
            let mut after = now;
            for g in groups.iter().filter(|g| g.instr == *instr) {
                // A buyer lifts the offer; a seller hits the bid.
                match g.side {
                    Side::Buy => (before.offer, after.offer) = (None, None),
                    Side::Sell => (before.bid, after.bid) = (None, None),
                }
            }
            self.prev[i] = after;
            if before == after {
                continue;
            }
            // One stream per (time, instrument): independent of what else changed.
            let mut rng =
                ChaCha8Rng::seed_from_u64(stream_seed(self.seed, &format!("{}/{i}", t.0)));
            let p = self.persona.french_side_words.clamp(0.0, 1.0);
            let mut side_words = || lang == Lang::Fr && rng.random_bool(p);
            let said = match (before.bid != after.bid, before.offer != after.offer, after) {
                (
                    true,
                    true,
                    Top {
                        bid: Some(bid),
                        offer: Some(offer),
                    },
                ) => Said::TwoWay {
                    instr: *instr,
                    bid,
                    offer,
                },
                (bid_changed, offer_changed, _) => {
                    let mut changes = Vec::new();
                    if bid_changed {
                        changes.push(change(Side::Buy, before.bid, after.bid, &mut side_words));
                    }
                    if offer_changed {
                        let (b, a) = (before.offer, after.offer);
                        changes.push(change(Side::Sell, b, a, &mut side_words));
                    }
                    Said::Sides {
                        instr: *instr,
                        changes,
                    }
                }
            };
            calls.push(Call::new(CallKey::Quote(*instr), t, lang, &said, false));
        }
        calls
    }
}

struct TradeGroup {
    first_id: u64,
    instr: Instrument,
    aggressor: Party,
    side: Side,
    levels: Vec<(Bp8, i64)>,
    mine: bool,
}

/// One side's change: new, pulled, improved or backed off.
fn change(
    side: Side,
    before: Option<Bp8>,
    after: Option<Bp8>,
    side_words: &mut dyn FnMut() -> bool,
) -> Change {
    let mut french_words = false;
    let what = match (before, after) {
        (_, None) => What::Gone,
        (None, Some(px)) => {
            french_words = side_words();
            What::New(px)
        }
        // A bid improves upwards, an offer downwards.
        (Some(b), Some(a)) if (a > b) == (side == Side::Buy) => What::Improves(a),
        (Some(_), Some(a)) => What::BacksOff(a),
    };
    Change {
        side,
        what,
        french_words,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::Tenor;

    const T: SimTime = SimTime(10 * SimTime::HOUR);

    fn five() -> Instrument {
        Instrument::HicpZc(Tenor::years(5).unwrap())
    }
    fn ten() -> Instrument {
        Instrument::HicpZc(Tenor::years(10).unwrap())
    }
    /// 196 bp + eighths.
    fn p(eighths: i64) -> Bp8 {
        Bp8(196 * 8 + eighths)
    }
    fn top(bid: Option<i64>, offer: Option<i64>) -> Top {
        Top {
            bid: bid.map(p),
            offer: offer.map(p),
        }
    }
    fn ann(lang: Lang) -> Announcer {
        Announcer::new(Persona::plain(lang), 42, vec![five(), ten()])
    }
    fn texts(calls: &[Call]) -> Vec<&str> {
        calls.iter().map(|c| c.text.as_str()).collect()
    }
    fn trade(id: u64, side: Side, eighths: i64, size: i64, aggressor: Party) -> EventRecord {
        EventRecord {
            seq: id,
            t: T,
            event: Event::IdbTrade {
                trade_id: id,
                instr: five(),
                aggressor,
                aggressor_side: side,
                passive: Party::Dealer(2),
                passive_order: 100 + id,
                px: p(eighths),
                size_mm: size,
            },
        }
    }
    const EMPTY: Top = Top {
        bid: None,
        offer: None,
    };

    #[test]
    fn two_way_when_both_sides_change() {
        let mut a = ann(Lang::Fr);
        let c = a.observe(T, &[], &[top(Some(6), Some(10)), EMPTY]);
        assert_eq!(
            texts(&c),
            ["cinq ans, un quatre-vingt-seize trois quarts, un quatre-vingt-dix-sept et quart"]
        );
        assert_eq!(c[0].key, CallKey::Quote(five()));
        let mut a = ann(Lang::En);
        let c = a.observe(T, &[], &[top(Some(6), Some(10)), EMPTY]);
        assert_eq!(
            texts(&c),
            ["five year, one ninety-six and three-quarters, one ninety-seven and a quarter"]
        );
    }

    #[test]
    fn single_side_improves_or_backs_off() {
        let mut a = ann(Lang::Fr);
        a.observe(T, &[], &[top(Some(6), Some(10)), EMPTY]);
        let c = a.observe(T, &[], &[top(Some(6), Some(8)), EMPTY]);
        assert_eq!(
            texts(&c),
            ["cinq ans, l'offre s'améliore à un quatre-vingt-dix-sept"]
        );
        let c = a.observe(T, &[], &[top(Some(4), Some(8)), EMPTY]);
        assert_eq!(
            texts(&c),
            ["cinq ans, le bid recule à un quatre-vingt-seize et demi"]
        );
        let c = a.observe(T, &[], &[top(Some(5), Some(8)), EMPTY]);
        assert_eq!(
            texts(&c),
            ["cinq ans, le bid s'améliore à un quatre-vingt-seize cinq huitièmes"]
        );
        let c = a.observe(T, &[], &[top(Some(5), Some(9)), EMPTY]);
        assert_eq!(
            texts(&c),
            ["cinq ans, l'offre recule à un quatre-vingt-dix-sept un huitième"]
        );

        let mut a = ann(Lang::En);
        a.observe(T, &[], &[top(Some(6), Some(10)), EMPTY]);
        let c = a.observe(T, &[], &[top(Some(4), Some(10)), EMPTY]);
        assert_eq!(
            texts(&c),
            ["five year, bid backs off to one ninety-six and a half"]
        );
        let c = a.observe(T, &[], &[top(Some(4), Some(9)), EMPTY]);
        assert_eq!(
            texts(&c),
            ["five year, offer improves to one ninety-seven and an eighth"]
        );
    }

    #[test]
    fn new_and_pulled_sides() {
        let mut a = ann(Lang::Fr);
        let c = a.observe(T, &[], &[top(Some(6), None), EMPTY]);
        assert_eq!(
            texts(&c),
            ["cinq ans, un quatre-vingt-seize trois quarts bid"]
        );
        let c = a.observe(T, &[], &[top(None, None), EMPTY]);
        assert_eq!(texts(&c), ["cinq ans, plus de bid"]);
        let c = a.observe(T, &[], &[top(None, Some(10)), EMPTY]);
        assert_eq!(
            texts(&c),
            ["cinq ans, un quatre-vingt-dix-sept et quart offer"]
        );
        let c = a.observe(T, &[], &[top(None, None), EMPTY]);
        assert_eq!(texts(&c), ["cinq ans, plus d'offre"]);

        let mut a = ann(Lang::En);
        a.observe(T, &[], &[top(Some(6), Some(10)), EMPTY]);
        let c = a.observe(T, &[], &[top(Some(6), None), EMPTY]);
        assert_eq!(texts(&c), ["five year, offer's gone"]);
    }

    #[test]
    fn french_side_words_when_the_persona_uses_them() {
        let mut persona = Persona::plain(Lang::Fr);
        persona.french_side_words = 1.0;
        let mut a = Announcer::new(persona, 1, vec![five()]);
        let c = a.observe(T, &[], &[top(Some(6), None)]);
        assert_eq!(
            texts(&c),
            ["cinq ans, acheteur à un quatre-vingt-seize trois quarts"]
        );
        let c = a.observe(T, &[], &[top(None, Some(10))]);
        assert_eq!(
            texts(&c),
            ["cinq ans, plus de bid, vendeur à un quatre-vingt-dix-sept et quart"]
        );
    }

    #[test]
    fn unchanged_prices_are_not_called() {
        let mut a = ann(Lang::Fr);
        a.observe(T, &[], &[top(Some(6), Some(10)), top(Some(1), Some(3))]);
        assert!(
            a.observe(T, &[], &[top(Some(6), Some(10)), top(Some(1), Some(3))])
                .is_empty()
        );
    }

    #[test]
    fn trade_with_levels_and_no_back_off_call_on_the_dealt_side() {
        let mut a = ann(Lang::Fr);
        a.observe(T, &[], &[top(Some(6), Some(10)), EMPTY]);
        // A dealer lifts 25 at 197 ¼ and 25 at 197 ½; the offer then shows 197 ¾.
        let ev = [
            trade(7, Side::Buy, 10, 25, Party::Dealer(1)),
            trade(8, Side::Buy, 12, 25, Party::Dealer(1)),
        ];
        let c = a.observe(T, &ev, &[top(Some(6), Some(14)), EMPTY]);
        assert_eq!(
            texts(&c),
            [
                "on se fait lever sur le cinq ans, on traite pour vingt-cinq millions à quatre-vingt-dix-sept et quart, et vingt-cinq millions à quatre-vingt-dix-sept et demi, le vendeur a encore du volume ?"
            ]
        );
        assert_eq!(c[0].key, CallKey::Trade(7));
        assert!(!c[0].mine);
        // The next price on that side is called as a new one.
        let c = a.observe(T, &[], &[top(Some(6), Some(13)), EMPTY]);
        assert_eq!(
            texts(&c),
            ["cinq ans, un quatre-vingt-dix-sept cinq huitièmes offer"]
        );
    }

    #[test]
    fn hit_in_english_and_the_other_side_still_called() {
        let mut a = ann(Lang::En);
        a.observe(T, &[], &[top(Some(6), Some(10)), EMPTY]);
        let ev = [trade(3, Side::Sell, 6, 25, Party::Player)];
        let c = a.observe(T, &ev, &[top(Some(4), Some(9)), EMPTY]);
        assert_eq!(
            texts(&c),
            [
                "five year hit, twenty-five million trades at ninety-six and three-quarters, buyer has more?",
                "five year, offer improves to one ninety-seven and an eighth",
            ]
        );
        assert!(c[0].mine);
    }

    #[test]
    fn deterministic_for_the_same_observations() {
        let run = || {
            let mut persona = Persona::plain(Lang::Fr);
            persona.french_side_words = 0.5;
            let mut a = Announcer::new(persona, 9, vec![five(), ten()]);
            let mut out = Vec::new();
            for k in 0..20 {
                let side = if k % 2 == 0 {
                    top(Some(k), None)
                } else {
                    top(None, Some(k + 8))
                };
                out.extend(a.observe(SimTime(T.0 + k * 1000), &[], &[side, side]));
            }
            out
        };
        assert_eq!(run(), run());
    }
}
