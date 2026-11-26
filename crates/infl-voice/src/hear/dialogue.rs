//! The read-back: nothing that was heard is sent before the player confirms it.
//!
//! Heard, it is read back by the broker in text and by voice, and waits [`CONFIRM_S`] for
//! "confirm" (by voice or by key); "no", another phrase or silence, and nothing is sent. Time is
//! given, in seconds of the wall clock: the sim has no part in this.

use super::phrase::{Ask, Heard, Unsure, hear_all};
use super::readback::{Desk, Proposal, What, propose};
use crate::Lang;

/// To confirm, once the broker has finished reading back (decision of 2026-11-25).
pub const CONFIRM_S: f64 = 4.0;
/// How long a read-back is in sight before a key confirms it: one that was meant for something
/// else does not (the same as a broker's question).
pub const ARM_S: f64 = 0.4;
/// Of speech per character, measured on the local voices.
const SAID_S_PER_CHAR: f64 = 0.065;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Read back: waits for the player.
    Asks,
    /// Not understood, refused.
    Bad,
    Plain,
}

/// What the dialogue wants done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    /// The broker says this.
    Say {
        screen: String,
        spoken: String,
        tone: Tone,
    },
    /// The player has confirmed: a line for the parser of commands.
    Send(String),
}

#[derive(Clone, Debug)]
struct Pending {
    ask: Ask,
    proposal: Proposal,
    since: f64,
    deadline: f64,
}

#[derive(Debug, Default)]
pub struct Dialogue {
    pending: Option<Pending>,
    /// The key is held, or what was said is being recognised, since then.
    busy: Option<f64>,
    /// The read-back is heard, not only seen.
    pub aloud: bool,
}

fn words(lang: Lang, fr: &str, en: &str) -> String {
    match lang {
        Lang::Fr => fr.into(),
        Lang::En => en.into(),
    }
}

fn say(text: String, tone: Tone) -> Out {
    Out::Say {
        screen: text.clone(),
        spoken: text,
        tone,
    }
}

impl Dialogue {
    /// What waits for a confirmation.
    pub fn pending(&self) -> Option<&Proposal> {
        self.pending.as_ref().map(|p| &p.proposal)
    }

    /// Seconds left to confirm: at most [`CONFIRM_S`].
    pub fn left(&self, now: f64) -> Option<f64> {
        let p = self.pending.as_ref()?;
        let now = self.busy.unwrap_or(now);
        Some((p.deadline - now).clamp(0.0, CONFIRM_S))
    }

    /// The player starts to speak: the time to confirm stops.
    pub fn listen(&mut self, now: f64) {
        self.busy.get_or_insert(now);
    }

    /// Nothing came of it (too short, the microphone failed): the time goes on.
    pub fn unheard(&mut self, now: f64) {
        if let (Some(t), Some(p)) = (self.busy.take(), &mut self.pending) {
            p.deadline += (now - t).max(0.0);
        }
    }

    /// What was recognised, several times over of the same audio.
    pub fn heard(&mut self, texts: &[String], desk: &dyn Desk, lang: Lang, now: f64) -> Vec<Out> {
        self.busy = None;
        match hear_all(texts, desk) {
            Heard::Yes => self.confirm(desk, lang, now),
            Heard::No => self.refuse(lang),
            Heard::Ask(ask) => match propose(ask, desk) {
                Ok(proposal) => vec![self.read_back(ask, proposal, lang, now)],
                Err(u) => self.again(&u, texts, lang, now),
            },
            Heard::Unsure(u) => self.again(&u, texts, lang, now),
        }
    }

    fn read_back(&mut self, ask: Ask, proposal: Proposal, lang: Lang, now: f64) -> Out {
        let (screen, spoken) = (proposal.written(lang), proposal.spoken(lang));
        self.pending = Some(Pending {
            ask,
            proposal,
            since: now,
            deadline: now + self.time_to_answer(&spoken),
        });
        Out::Say {
            screen,
            spoken,
            tone: Tone::Asks,
        }
    }

    fn time_to_answer(&self, spoken: &str) -> f64 {
        let said = match self.aloud {
            true => spoken.chars().count() as f64 * SAID_S_PER_CHAR,
            false => 0.0,
        };
        CONFIRM_S + said
    }

    /// Not understood: what waits still does, for its own time again.
    fn again(&mut self, u: &Unsure, texts: &[String], lang: Lang, now: f64) -> Vec<Out> {
        let spoken = u.spoken(lang);
        let wait = self.time_to_answer(&spoken);
        if let Some(p) = &mut self.pending {
            p.deadline = now + wait;
        }
        let heard = texts.first().map_or("", String::as_str).trim();
        let screen = match heard {
            "" => u.written(lang),
            h => format!("{}  (« {h} »)", u.written(lang)),
        };
        vec![Out::Say {
            screen,
            spoken,
            tone: Tone::Bad,
        }]
    }

    /// "confirm", by voice.
    fn confirm(&mut self, desk: &dyn Desk, lang: Lang, now: f64) -> Vec<Out> {
        let Some(p) = self.pending.take() else {
            let text = words(lang, "rien à confirmer", "nothing to confirm");
            return vec![say(text, Tone::Plain)];
        };
        // The market has moved meanwhile: what is sent is what was read back, or it is read
        // back again.
        match propose(p.ask, desk) {
            Ok(new) if same(&p.proposal, &new) => vec![Out::Send(new.line)],
            Ok(new) => vec![self.read_back(p.ask, new, lang, now)],
            Err(u) => {
                let spoken = u.spoken(lang);
                vec![Out::Say {
                    screen: u.written(lang),
                    spoken,
                    tone: Tone::Bad,
                }]
            }
        }
    }

    /// The key that confirms. Nothing happens unless something has waited long enough in sight.
    pub fn key_yes(&mut self, desk: &dyn Desk, lang: Lang, now: f64) -> Vec<Out> {
        let seen = self
            .pending
            .as_ref()
            .is_some_and(|p| now - p.since >= ARM_S);
        if !seen || self.busy.is_some() || self.late(now) {
            return Vec::new();
        }
        self.confirm(desk, lang, now)
    }

    /// The key that refuses.
    pub fn key_no(&mut self, lang: Lang) -> Vec<Out> {
        match self.pending {
            Some(_) => self.refuse(lang),
            None => Vec::new(),
        }
    }

    fn refuse(&mut self, lang: Lang) -> Vec<Out> {
        let text = match self.pending.take() {
            Some(_) => words(
                lang,
                "annulé, rien n'est parti",
                "cancelled, nothing was sent",
            ),
            None => words(lang, "rien à annuler", "nothing to cancel"),
        };
        vec![say(text, Tone::Plain)]
    }

    fn late(&self, now: f64) -> bool {
        self.pending.as_ref().is_some_and(|p| now >= p.deadline)
    }

    /// To call every frame: silence is no confirmation.
    pub fn tick(&mut self, lang: Lang, now: f64) -> Vec<Out> {
        if self.busy.is_some() || !self.late(now) {
            return Vec::new();
        }
        self.pending = None;
        let text = words(
            lang,
            "pas confirmé, rien n'est parti",
            "not confirmed, nothing was sent",
        );
        vec![say(text, Tone::Plain)]
    }

    /// The session is over, or another one starts.
    pub fn clear(&mut self) {
        self.pending = None;
        self.busy = None;
    }
}

/// `new` is no worse than what was read back.
fn same(old: &Proposal, new: &Proposal) -> bool {
    let better = match (&old.what, &new.what) {
        (
            What::Aggress {
                target: a,
                side,
                px: was,
                mm: m,
            },
            What::Aggress {
                target: b,
                side: s,
                px: is,
                mm: n,
            },
        ) => a == b && side == s && m == n && (is == was || side.prefers(*is, *was)),
        (a, b) => a == b,
    };
    // A warning that was not read back is read back; one that was needs no other.
    better && old.line == new.line && (new.off_bp.is_none() || old.off_bp.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hear::phrase::{Quoted, Target, hear};
    use crate::hear::readback::{Question, Waits};
    use infl_core::{Bp8, Command, Instrument, Side, SpreadId, Tenor};

    #[derive(Clone)]
    struct Market {
        /// Added to every mid, bp.
        moved: f64,
        questions: Vec<Question>,
        orders: Vec<(Target, Side, u64, Bp8)>,
        brokers: bool,
    }

    fn market() -> Market {
        Market {
            moved: 0.0,
            questions: Vec::new(),
            orders: Vec::new(),
            brokers: true,
        }
    }

    impl Quoted for Market {
        fn mid(&self, t: Target) -> Option<f64> {
            Some(
                self.moved
                    + if matches!(t, Target::Spread(_)) {
                        5.0
                    } else {
                        210.0
                    },
            )
        }
        fn is_quoted(&self, t: Target) -> bool {
            match t {
                Target::Outright(i) => i.tenor().n_years() <= 30,
                Target::Spread(s) => SpreadId::listed().contains(&s),
            }
        }
    }
    impl Desk for Market {
        /// Half a bp on each side of the mid.
        fn best(&self, t: Target, side: Side) -> Option<Bp8> {
            let half = 0.5 * -(side.sign() as f64);
            Some(Bp8(((self.mid(t)? + half) * 8.0).round() as i64))
        }
        fn questions(&self) -> Vec<Question> {
            self.questions.clone()
        }
        fn own_orders(&self) -> Vec<(Target, Side, u64, Bp8)> {
            self.orders.clone()
        }
        fn brokers(&self) -> bool {
            self.brokers
        }
        fn default_mm(&self) -> i64 {
            25
        }
    }

    const L: Lang = Lang::Fr;
    fn ten() -> Instrument {
        Instrument::HicpZc(Tenor::years(10).unwrap())
    }
    fn hear_it(d: &mut Dialogue, text: &str, m: &Market, now: f64) -> Vec<Out> {
        d.listen(now);
        d.heard(&[text.into(), text.into()], m, L, now)
    }
    fn sent(out: &[Out]) -> Vec<&str> {
        out.iter()
            .filter_map(|o| match o {
                Out::Send(l) => Some(l.as_str()),
                Out::Say { .. } => None,
            })
            .collect()
    }
    fn screen(out: &[Out]) -> &str {
        match out {
            [Out::Say { screen, .. }] => screen,
            o => panic!("{o:?}"),
        }
    }

    const BID: &str = "dix ans bid deux dix et quart pour vingt-cinq";

    #[test]
    fn a_price_is_read_back_and_sent_only_when_confirmed() {
        let m = market();
        for how in ["key", "voice"] {
            let mut d = Dialogue::default();
            let out = hear_it(&mut d, BID, &m, 0.0);
            assert_eq!(screen(&out), "10y, 210.25 bid, 25 mio, confirmé ?");
            assert!(sent(&out).is_empty());
            let out = match how {
                "key" => d.key_yes(&m, L, 1.0),
                _ => hear_it(&mut d, "confirme", &m, 1.0),
            };
            assert_eq!(sent(&out), ["show 10y 210.250 bid 25"], "{how}");
            assert!(d.pending().is_none());
            // Once.
            assert!(d.key_yes(&m, L, 2.0).is_empty());
            assert!(sent(&hear_it(&mut d, "oui", &m, 2.0)).is_empty());
        }
    }

    #[test]
    fn silence_and_no_send_nothing() {
        let m = market();
        let mut d = Dialogue::default();
        hear_it(&mut d, BID, &m, 0.0);
        assert!(d.tick(L, CONFIRM_S - 0.01).is_empty());
        assert!(sent(&d.tick(L, CONFIRM_S)).is_empty());
        assert!(d.pending().is_none());
        assert!(d.key_yes(&m, L, CONFIRM_S + 0.1).is_empty());
        for no in ["non", "annule", "no"] {
            let mut d = Dialogue::default();
            hear_it(&mut d, BID, &m, 0.0);
            assert!(sent(&hear_it(&mut d, no, &m, 1.0)).is_empty());
            assert!(d.key_yes(&m, L, 1.5).is_empty(), "{no}");
        }
        let mut d = Dialogue::default();
        hear_it(&mut d, BID, &m, 0.0);
        d.key_no(L);
        assert!(d.key_yes(&m, L, 1.0).is_empty());
    }

    #[test]
    fn a_late_key_is_too_late_even_before_the_next_frame() {
        let m = market();
        let mut d = Dialogue::default();
        hear_it(&mut d, BID, &m, 0.0);
        assert!(d.key_yes(&m, L, CONFIRM_S + 0.01).is_empty());
    }

    #[test]
    fn a_key_meant_for_something_else_confirms_nothing() {
        let m = market();
        let mut d = Dialogue::default();
        hear_it(&mut d, BID, &m, 0.0);
        assert!(d.key_yes(&m, L, ARM_S - 0.01).is_empty());
        assert!(d.pending().is_some());
        // Nor while the player speaks.
        d.listen(1.0);
        assert!(d.key_yes(&m, L, 1.5).is_empty());
    }

    #[test]
    fn the_time_stops_while_the_player_speaks() {
        let m = market();
        let mut d = Dialogue::default();
        hear_it(&mut d, BID, &m, 0.0);
        d.listen(3.5);
        assert!(d.tick(L, 9.0).is_empty());
        d.unheard(9.0);
        assert!(d.tick(L, 9.4).is_empty(), "half a second was left");
        assert!(!d.tick(L, 9.6).is_empty());
    }

    #[test]
    fn it_is_read_aloud_before_the_time_runs() {
        let m = market();
        let mut d = Dialogue {
            aloud: true,
            ..Dialogue::default()
        };
        hear_it(&mut d, BID, &m, 0.0);
        assert!(d.tick(L, CONFIRM_S + 1.0).is_empty());
        assert!(!d.tick(L, CONFIRM_S + 8.0).is_empty());
    }

    #[test]
    fn another_phrase_takes_the_place_of_what_waits() {
        let m = market();
        let mut d = Dialogue::default();
        hear_it(&mut d, BID, &m, 0.0);
        hear_it(&mut d, "dix ans offer deux onze pour dix", &m, 1.0);
        let out = d.key_yes(&m, L, 2.0);
        assert_eq!(sent(&out), ["show 10y 211.000 offer 10"]);
    }

    #[test]
    fn what_is_not_understood_leaves_what_waits_unsent() {
        let m = market();
        let mut d = Dialogue::default();
        hear_it(&mut d, BID, &m, 0.0);
        let out = hear_it(&mut d, "confirme bonjour", &m, 1.0);
        assert!(sent(&out).is_empty());
        assert_eq!(screen(&out), "« bonjour » ? répète  (« confirme bonjour »)");
        assert!(d.pending().is_some());
    }

    #[test]
    fn far_from_the_mid_it_is_read_back_with_a_warning() {
        let m = market();
        let mut d = Dialogue::default();
        // 5 bp is not more than 5.
        let out = hear_it(&mut d, "dix ans bid deux zéro cinq", &m, 0.0);
        assert_eq!(screen(&out), "10y, 205.00 bid, 25 mio, confirmé ?");
        let out = hear_it(
            &mut d,
            "dix ans bid deux zéro quatre sept huitièmes",
            &m,
            0.0,
        );
        assert_eq!(
            screen(&out),
            "ATTENTION à 5 bp du mid : 10y, 204.875 bid, 25 mio, confirmé ?"
        );
        let out = hear_it(&mut d, "dix ans bid deux quarante", &m, 0.0);
        assert!(screen(&out).starts_with("ATTENTION à 30 bp du mid"));
        // Where nobody is, it is not even proposed: the one before still waits.
        let out = hear_it(&mut d, "dix ans bid quatre vingt", &m, 0.0);
        assert!(!screen(&out).contains("confirmé"), "{out:?}");
    }

    #[test]
    fn a_trade_is_read_back_with_the_price_there_is_and_again_if_it_got_worse() {
        let mut m = market();
        let mut d = Dialogue::default();
        let out = hear_it(&mut d, "je lève le dix ans pour vingt-cinq", &m, 0.0);
        assert_eq!(
            screen(&out),
            "tu lèves l'offer, 10y, 210.50, 25 mio, confirmé ?"
        );
        m.moved = 0.25;
        let out = d.key_yes(&m, L, 1.0);
        assert!(sent(&out).is_empty());
        assert_eq!(
            screen(&out),
            "tu lèves l'offer, 10y, 210.75, 25 mio, confirmé ?"
        );
        // Cheaper: no reason to ask again.
        m.moved = 0.125;
        assert_eq!(sent(&d.key_yes(&m, L, 2.0)), ["lift 10y 25"]);
        // A price that is said must be the one there is.
        let out = hear_it(&mut d, "hit ten year at two ten and a half", &m, 3.0);
        assert_eq!(
            screen(&out),
            "ce n'est pas le prix, c'est 209.625  (« hit ten year at two ten and a half »)"
        );
    }

    #[test]
    fn a_warning_that_came_meanwhile_is_read_back() {
        let mut m = market();
        let mut d = Dialogue::default();
        hear_it(&mut d, BID, &m, 0.0);
        m.moved = -8.0;
        let out = d.key_yes(&m, L, 1.0);
        assert!(sent(&out).is_empty());
        assert!(screen(&out).starts_with("ATTENTION à 8 bp"), "{out:?}");
        assert_eq!(sent(&d.key_yes(&m, L, 2.0)).len(), 1);
    }

    fn check(id: u64, side: Side) -> Question {
        Question {
            waits: Waits::Check,
            id,
            instr: ten(),
            side,
            px: Bp8(1682),
            mm: 10,
        }
    }

    #[test]
    fn answers_go_to_the_only_question_there_is() {
        let mut m = market();
        let mut d = Dialogue::default();
        assert!(sent(&hear_it(&mut d, "deal", &m, 0.0)).is_empty());
        assert!(d.pending().is_none());
        m.questions = vec![check(4, Side::Sell)];
        for (text, line, back) in [
            (
                "deal",
                "deal 4",
                "deal, tu achètes, 10y, 210.25, 10 mio, confirmé ?",
            ),
            (
                "à moi",
                "deal 4",
                "deal, tu achètes, 10y, 210.25, 10 mio, confirmé ?",
            ),
            (
                "take it",
                "deal 4",
                "deal, tu achètes, 10y, 210.25, 10 mio, confirmé ?",
            ),
            (
                "repeat",
                "repeat 4",
                "repeat, tu ne traites pas, 10y 210.25 offer, 10 mio, confirmé ?",
            ),
        ] {
            let out = hear_it(&mut d, text, &m, 0.0);
            assert_eq!(screen(&out), back);
            assert_eq!(sent(&d.key_yes(&m, L, 1.0)), [line]);
        }
        // "yours" is not the answer to an offer, and there is nothing to spin.
        for text in ["à toi", "spin", "private"] {
            hear_it(&mut d, text, &m, 0.0);
            assert!(d.pending().is_none(), "{text}");
        }
        // Which of two?
        m.questions.push(check(5, Side::Buy));
        hear_it(&mut d, "deal", &m, 0.0);
        assert!(d.pending().is_none());
        hear_it(&mut d, "à toi", &m, 0.0);
        assert_eq!(sent(&d.key_yes(&m, L, 1.0)), ["deal 5"]);
        // Over before the confirmation.
        m.questions = vec![check(6, Side::Sell)];
        hear_it(&mut d, "deal", &m, 0.0);
        m.questions = vec![check(7, Side::Sell)];
        assert!(sent(&d.key_yes(&m, L, 1.0)).is_empty(), "another one");
        m.questions[0].waits = Waits::Repeat;
        d.clear();
        hear_it(&mut d, "spin", &m, 0.0);
        assert_eq!(sent(&d.key_yes(&m, L, 1.0)), ["spin 7"]);
    }

    #[test]
    fn orders_are_pulled_by_name_and_only_the_one_meant() {
        let mut m = market();
        let t = Target::Outright(ten());
        m.orders = vec![
            (t, Side::Buy, 11, Bp8(1672)),
            (t, Side::Sell, 12, Bp8(1688)),
        ];
        let mut d = Dialogue::default();
        let out = hear_it(&mut d, "pull my ten year offer", &m, 0.0);
        assert_eq!(
            screen(&out),
            "annuler ton ordre, 10y, 211.00 offer, confirmé ?"
        );
        assert_eq!(sent(&d.key_yes(&m, L, 1.0)), ["cxl 12"]);
        hear_it(&mut d, "pull ten year", &m, 0.0);
        assert!(d.pending().is_none(), "which of the two?");
        hear_it(&mut d, "cancel all", &m, 0.0);
        assert_eq!(sent(&d.key_yes(&m, L, 1.0)), ["cxl all"]);
    }

    #[test]
    fn without_brokers_or_for_a_spread_the_price_goes_to_the_screen() {
        let mut m = market();
        let mut d = Dialogue::default();
        let out = hear_it(&mut d, "fives tens four and a half bid for fifty", &m, 0.0);
        assert_eq!(screen(&out), "5s10s, 4.5 bid, 50 mio à l'écran, confirmé ?");
        assert_eq!(sent(&d.key_yes(&m, L, 1.0)), ["bid 5s10s 4.5 50"]);
        m.brokers = false;
        hear_it(&mut d, BID, &m, 0.0);
        assert_eq!(sent(&d.key_yes(&m, L, 1.0)), ["bid 10y 210.250 25"]);
    }

    /// Every phrase that can wait: its line is a command, and what is read back by voice says
    /// the same as the screen: heard again, it is the same ask.
    #[test]
    fn what_is_read_back_tells_exactly_what_is_sent() {
        let m = market();
        let mut lines = std::collections::BTreeMap::new();
        for lang in [Lang::Fr, Lang::En] {
            for years in [1, 2, 5, 7, 10, 12, 15, 20, 25, 30] {
                let target = Target::Outright(Instrument::HicpZc(Tenor::years(years).unwrap()));
                for (k, ticks) in (206 * 8..214 * 8).enumerate() {
                    let px = Bp8(ticks);
                    let mm = [5, 10, 25, 50, 100, 150][k % 6];
                    let side = if k % 2 == 0 { Side::Buy } else { Side::Sell };
                    let asks = [
                        Ask::Price {
                            target,
                            side,
                            px,
                            mm: Some(mm),
                            screen: k % 5 == 0,
                        },
                        Ask::TwoWay {
                            target,
                            bid: px,
                            offer: Bp8(px.0 + 4),
                            mm: Some(mm),
                        },
                    ];
                    for ask in asks {
                        let p = propose(ask, &m).unwrap();
                        p.line.parse::<Command>().unwrap();
                        for text in [p.spoken(lang), p.written(lang)] {
                            let body = text
                                .rsplit_once(", confirm")
                                .map_or(text.as_str(), |(b, _)| b);
                            assert_eq!(hear(body, &m), Heard::Ask(ask), "{text}");
                        }
                        // Two lines are never read back the same.
                        let was = lines.insert((lang.code(), p.written(lang)), p.line.clone());
                        assert!(was.is_none_or(|l| l == p.line));
                        let was = lines.insert((lang.code(), p.spoken(lang)), p.line.clone());
                        assert!(was.is_none_or(|l| l == p.line));
                    }
                }
            }
        }
        assert!(lines.len() > 5_000, "{}", lines.len());
    }
}
