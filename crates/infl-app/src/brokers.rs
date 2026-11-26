//! What the player and each broker told each other, and what a broker waits for.
//!
//! Folded from the events of the player's side only: the prices it gave, the checks of its own
//! orders, what it asked and was told, its turns in work-ups. Who is opposite is never read. With
//! colour each broker also talks of its part of the curve (see [`crate::chatter`]).

use std::collections::{BTreeMap, VecDeque};

use infl_core::{
    BROKERS, Bp8, BrokerId, CheckEnd, Command, Event, EventRecord, Instrument, Moot, Party,
    ShowEnd, Side, SimTime,
};

use infl_core::DEFAULT_CLIP_MM;
use infl_venue::workup::WORKUP_MAX_CLIPS;

use crate::chatter::Chatter;
use crate::session::Session;
use crate::view::SquawkKind;

/// Messages kept per broker.
pub const CAP: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    Me,
    Broker,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub seq: u64,
    pub t: SimTime,
    pub broker: BrokerId,
    pub from: From,
    /// Number of the show, the check, the question or the work-up it is about.
    pub about: u64,
    /// What it asks, if it does.
    pub ask: Option<Ask>,
    pub text: String,
    pub tone: Tone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    /// The broker asks something.
    Asks,
    /// An order killed, a price refused.
    Bad,
    Traded,
    /// What a broker says to everyone.
    Chatter,
}

/// A price of the player at a broker, or one shown against its order.
#[derive(Clone, Copy, Debug)]
struct Price {
    broker: BrokerId,
    instr: Instrument,
    side: Side,
    px: Bp8,
    size_mm: i64,
    /// The player's order that is checked.
    order_id: Option<u64>,
}

/// `bid` or `offer`.
pub fn word(side: Side) -> &'static str {
    match side {
        Side::Buy => "bid",
        Side::Sell => "offer",
    }
}

fn price_text(instr: Instrument, px: Bp8, side: Side, mm: i64) -> String {
    format!("{instr} {px} {} {mm}", word(side))
}

impl Price {
    fn text(&self) -> String {
        price_text(self.instr, self.px, self.side, self.size_mm)
    }

    /// The player's order that is checked, in words.
    fn order(&self) -> String {
        let id = self.order_id.unwrap_or_default();
        format!("{} #{id}", word(self.side.opposite()))
    }
}

#[derive(Clone, Debug, Default)]
pub struct BrokerLog {
    talks: BTreeMap<BrokerId, VecDeque<Message>>,
    prices: BTreeMap<u64, Price>,
    unread: BTreeMap<BrokerId, usize>,
    /// The open work-ups: broker, instrument, price.
    workups: BTreeMap<u64, (BrokerId, Instrument, Bp8)>,
    /// With colour.
    chatter: Option<Chatter>,
    /// What each broker said to everyone.
    said: BTreeMap<BrokerId, VecDeque<Message>>,
}

/// A message before it has its place: broker, what about, from whom, how, the words.
type Said = (BrokerId, u64, From, Tone, String);

impl BrokerLog {
    /// Each broker also talks of its part of the curve.
    pub fn with_chatter(on: bool) -> Self {
        Self {
            chatter: on.then(Chatter::default),
            ..Self::default()
        }
    }

    /// What the player and a broker told each other, the oldest first.
    pub fn messages(&self, b: BrokerId) -> impl DoubleEndedIterator<Item = &Message> {
        self.talks.get(&b).into_iter().flatten()
    }

    /// The same with what the broker said to everyone.
    pub fn lines(&self, b: BrokerId) -> Vec<&Message> {
        let said = self.said.get(&b).into_iter().flatten();
        let mut all: Vec<&Message> = said.chain(self.messages(b)).collect();
        // What everyone heard first.
        all.sort_by_key(|m| m.seq);
        all
    }

    pub fn unread(&self, b: BrokerId) -> usize {
        self.unread.get(&b).copied().unwrap_or(0)
    }

    pub fn read(&mut self, b: BrokerId) {
        self.unread.remove(&b);
    }

    /// Folds one event in. Returns the message, if it is of the player's interest.
    pub fn apply(&mut self, r: &EventRecord) -> Option<Message> {
        let (broker, about, from, tone, text) = match self.talked(&r.event) {
            Some(said) => said,
            None => {
                let (about, from, tone, text) = self.told(&r.event)?;
                (self.prices.get(&about)?.broker, about, from, tone, text)
            }
        };
        if matches!(
            r.event,
            Event::BrokerCheckEnd { .. } | Event::BrokerShowEnd { .. }
        ) {
            self.prices.remove(&about);
        }
        let m = Message {
            seq: r.seq,
            t: r.t,
            broker,
            from,
            about,
            ask: match r.event {
                Event::BrokerCheck { .. } => Some(Ask::Check),
                Event::BrokerRepeat { .. } => Some(Ask::Repeat),
                Event::WorkupAsk { .. } => Some(Ask::Workup),
                _ => None,
            },
            text,
            tone,
        };
        keep(&mut self.talks, m.clone());
        if from == From::Broker {
            *self.unread.entry(broker).or_default() += 1;
        }
        Some(m)
    }

    /// What the brokers say to everyone of one event; never to be read. Returns what is said
    /// aloud.
    pub fn overhear(&mut self, r: &EventRecord) -> Vec<Message> {
        let lines = match &mut self.chatter {
            Some(chatter) => chatter.apply(r),
            None => return Vec::new(),
        };
        let mut aloud = Vec::new();
        for line in lines {
            let m = Message {
                seq: r.seq,
                t: r.t,
                broker: line.broker,
                from: From::Broker,
                about: 0,
                ask: None,
                text: line.text,
                tone: Tone::Chatter,
            };
            if line.aloud {
                aloud.push(m.clone());
            }
            keep(&mut self.said, m);
        }
        aloud
    }

    /// Colour asked and given, and the player's side of the work-ups.
    fn talked(&mut self, e: &Event) -> Option<Said> {
        let me = Party::Player;
        match e {
            Event::ColourAsk {
                ask_id,
                broker,
                by,
                instr,
            } if *by == me => {
                let text = format!("{instr}: what is going on?");
                Some((*broker, *ask_id, From::Me, Tone::Plain, text))
            }
            Event::Colour {
                ask_id,
                broker,
                to,
                instr,
                said,
                ..
            } if to.contains(&me) => {
                let text = format!("{instr}: {said}");
                Some((*broker, *ask_id, From::Broker, Tone::Plain, text))
            }
            Event::WorkupOpen {
                workup_id,
                broker,
                instr,
                px,
                ..
            } => {
                self.workups.insert(*workup_id, (*broker, *instr, *px));
                None
            }
            Event::WorkupEnd { workup_id, .. } => {
                self.workups.remove(workup_id);
                None
            }
            Event::WorkupAsk {
                workup_id,
                who,
                side,
                ..
            } if *who == me => {
                let (broker, instr, px) = *self.workups.get(workup_id)?;
                let text = format!("{instr} {px}: {}", workup_question(*side));
                Some((broker, *workup_id, From::Broker, Tone::Asks, text))
            }
            Event::WorkupSaid {
                workup_id,
                who,
                want,
            } if *who == me => {
                let (broker, instr, px) = *self.workups.get(workup_id)?;
                let text = match want {
                    Some((Side::Buy, mm)) => format!("{instr} {px}: {mm} more to buy"),
                    Some((Side::Sell, mm)) => format!("{instr} {px}: {mm} more to sell"),
                    None => format!("{instr} {px}: no more"),
                };
                Some((broker, *workup_id, From::Me, Tone::Plain, text))
            }
            Event::WorkupTrade {
                workup_id,
                instr,
                buyer,
                seller,
                px,
                size_mm,
                ..
            } if *buyer == me || *seller == me => {
                let (broker, ..) = *self.workups.get(workup_id)?;
                let verb = if *buyer == me { "buy" } else { "sell" };
                let text = format!("{instr} {px}: you {verb} {size_mm} more");
                Some((broker, *workup_id, From::Broker, Tone::Traded, text))
            }
            _ => None,
        }
    }

    fn told(&mut self, e: &Event) -> Option<(u64, From, Tone, String)> {
        match e {
            Event::BrokerShow {
                show_id,
                broker,
                by: Party::Player,
                instr,
                side,
                px,
                size_mm,
            } => {
                let p = Price {
                    broker: *broker,
                    instr: *instr,
                    side: *side,
                    px: *px,
                    size_mm: *size_mm,
                    order_id: None,
                };
                self.prices.insert(*show_id, p);
                Some((
                    *show_id,
                    From::Me,
                    Tone::Plain,
                    format!("{}  (#{show_id})", p.text()),
                ))
            }
            Event::BrokerCheck {
                show_id,
                broker,
                owner: Party::Player,
                order_id,
                instr,
                side,
                px,
                size_mm,
                ..
            } => {
                let p = Price {
                    broker: *broker,
                    instr: *instr,
                    side: *side,
                    px: *px,
                    size_mm: *size_mm,
                    order_id: Some(*order_id),
                };
                self.prices.insert(*show_id, p);
                let text = format!("{}: your {}, still there?", p.text(), p.order());
                Some((*show_id, From::Broker, Tone::Asks, text))
            }
            Event::BrokerCheckEnd {
                show_id,
                owner: Party::Player,
                end,
            } => {
                let p = self.prices.get(show_id)?;
                let (from, tone, text) = match end {
                    CheckEnd::Dealt => (From::Me, Tone::Traded, format!("deal on {}", p.text())),
                    CheckEnd::Repeated => (
                        From::Me,
                        Tone::Plain,
                        format!("repeat: my {} stays", p.order()),
                    ),
                    CheckEnd::NoAnswer => (
                        From::Broker,
                        Tone::Bad,
                        format!("no answer: your {} is killed", p.order()),
                    ),
                    CheckEnd::Filled => (
                        From::Broker,
                        Tone::Plain,
                        format!("your {} has traded", p.order()),
                    ),
                    CheckEnd::Pulled => (
                        From::Broker,
                        Tone::Plain,
                        format!("you pulled your {}", p.order()),
                    ),
                    CheckEnd::Refused => (
                        From::Broker,
                        Tone::Plain,
                        format!("the price is off: your {} stays", p.order()),
                    ),
                    CheckEnd::Moot(why) => (
                        From::Broker,
                        Tone::Plain,
                        format!("over ({}): your {} stays", moot(*why), p.order()),
                    ),
                };
                Some((*show_id, from, tone, text))
            }
            Event::BrokerRepeat {
                show_id,
                by: Party::Player,
                ..
            } => {
                let p = self.prices.get(show_id)?;
                let text = format!("repeat on your {}: private or spin?", p.text());
                Some((*show_id, From::Broker, Tone::Asks, text))
            }
            Event::BrokerShowEnd {
                show_id,
                by: Party::Player,
                end,
            } => {
                let p = self.prices.get(show_id)?.text();
                let (tone, text) = match end {
                    ShowEnd::Dealt => (Tone::Traded, format!("your {p} dealt")),
                    ShowEnd::Opened { order_id } => {
                        (Tone::Plain, format!("your {p} is open, order #{order_id}"))
                    }
                    ShowEnd::Private => (Tone::Plain, format!("your {p}: private, nothing shown")),
                    ShowEnd::Refused { reason } => {
                        (Tone::Bad, format!("your {p} is refused: {reason}"))
                    }
                    ShowEnd::Moot(why) => (Tone::Plain, format!("your {p} is off: {}", moot(*why))),
                };
                Some((*show_id, From::Broker, tone, text))
            }
            _ => None,
        }
    }
}

fn keep(talks: &mut BTreeMap<BrokerId, VecDeque<Message>>, m: Message) {
    let talk = talks.entry(m.broker).or_default();
    talk.push_back(m);
    if talk.len() > CAP {
        talk.pop_front();
    }
}

/// What a broker asks in a work-up.
fn workup_question(side: Option<Side>) -> &'static str {
    match side {
        Some(Side::Buy) => "you bought, more to buy?",
        Some(Side::Sell) => "you sold, more to sell?",
        None => "choice, do you buy or sell any?",
    }
}

fn moot(why: Moot) -> String {
    match why {
        // Of a check, the other side's doing.
        Moot::Withdrawn => "taken back".into(),
        Moot::StoppedOut => "a limit".into(),
        why => why.to_string(),
    }
}

/// The commands of colour and work-ups, as they could be typed.
pub fn talk_text(cmd: &Command) -> String {
    let no = |id: &Option<u64>| id.map(|id| format!(" #{id}")).unwrap_or_default();
    match cmd {
        Command::AskColour { broker, instr } => match broker {
            BrokerId(1) => format!("ask {instr}"),
            b => format!("ask {instr} @{}", b.0),
        },
        Command::More {
            workup_id,
            size_mm,
            side,
        } => {
            let side = match side {
                Some(Side::Buy) => " buy",
                Some(Side::Sell) => " sell",
                None => "",
            };
            format!("more{} {size_mm}{side}", no(workup_id))
        }
        Command::NoMore { workup_id } => format!("no{}", no(workup_id)),
        Command::Join { workup_id } => format!("in{}", no(workup_id)),
        _ => String::new(),
    }
}

impl Message {
    /// Of both sides, for a list that mixes them.
    pub fn full_text(&self) -> String {
        match self.from {
            From::Me => format!("to {}: {}", self.broker, self.text),
            From::Broker => format!("{}: {}", self.broker, self.text),
        }
    }

    pub fn squawk(&self) -> SquawkKind {
        match self.tone {
            Tone::Asks | Tone::Bad => SquawkKind::Error,
            Tone::Traded => SquawkKind::Mine,
            Tone::Plain => SquawkKind::Info,
            Tone::Chatter => SquawkKind::Market,
        }
    }
}

/// Every broker, in order.
pub fn all() -> impl Iterator<Item = BrokerId> {
    (1..=BROKERS).map(BrokerId)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Ask {
    /// Deal or repeat.
    Check,
    /// Private or spin.
    Repeat,
    /// How much more.
    Workup,
}

/// What a broker waits for from the player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub ask: Ask,
    /// Of the check or the show.
    pub id: u64,
    pub broker: BrokerId,
    pub deadline: SimTime,
    /// The price and the player's order.
    pub text: String,
    /// The instrument, the price, and for a price its side and size.
    pub price: String,
    /// The rest of `text`.
    pub about: String,
    /// In a work-up, the clip and the side the player may say (none: either).
    pub more: Option<(i64, Option<Side>)>,
}

/// The answers to a question: their word, and the line that gives them.
pub type Answers = Vec<(String, String)>;

impl Question {
    /// Of these words, the rest to be filled.
    fn of(price: String, about: String) -> Self {
        Self {
            ask: Ask::Check,
            id: 0,
            broker: BrokerId::DEFAULT,
            deadline: SimTime(0),
            text: format!("{price} {about}"),
            price,
            about,
            more: None,
        }
    }

    pub fn word(&self) -> &'static str {
        match self.ask {
            Ask::Check => "CHECK",
            Ask::Repeat => "REPEAT",
            Ask::Workup => "WORK-UP",
        }
    }

    /// First what trades or shows, the last one trades and shows nothing.
    pub fn answers(&self) -> Answers {
        let id = self.id;
        match (self.ask, self.more) {
            (Ask::Check, _) => words(["deal", "repeat"], id),
            (Ask::Repeat, _) => words(["spin", "private"], id),
            (Ask::Workup, more) => {
                let (mm, side) = more.unwrap_or((DEFAULT_CLIP_MM, None));
                let mut out = match side {
                    Some(_) => vec![(format!("more {mm}"), format!("more #{id} {mm}"))],
                    None => ["buy", "sell"]
                        .map(|w| (format!("{w} {mm}"), format!("more #{id} {mm} {w}")))
                        .to_vec(),
                };
                out.push(("no".into(), format!("no #{id}")));
                out
            }
        }
    }

    /// Who it is: the same from frame to frame.
    pub fn key(&self) -> (Ask, u64) {
        (self.ask, self.id)
    }

    pub fn left(&self, now: SimTime) -> String {
        left(self.deadline, now)
    }
}

fn words(all: [&str; 2], id: u64) -> Answers {
    all.map(|w| (w.to_string(), format!("{w} {id}"))).to_vec()
}

/// `0:07`.
pub fn left(deadline: SimTime, now: SimTime) -> String {
    let s = ((deadline.0 - now.0) / SimTime::SECOND).max(0);
    format!("{}:{:02}", s / 60, s % 60)
}

/// What waits for the player, the first to fall due first.
pub fn questions(s: &Session) -> Vec<Question> {
    if s.is_over() {
        return Vec::new();
    }
    let checks = s.sim().player_checks().into_iter().map(|c| Question {
        ask: Ask::Check,
        id: c.id,
        broker: c.broker,
        deadline: c.deadline,
        more: None,
        ..Question::of(
            price_text(c.instr, c.px, c.side, c.size_mm),
            format!("on your {} #{}", word(c.side.opposite()), c.order_id),
        )
    });
    let shows = s.sim().player_shows().into_iter();
    let told = shows.filter_map(|w| {
        Some(Question {
            ask: Ask::Repeat,
            id: w.id,
            broker: w.broker,
            deadline: w.told?,
            more: None,
            ..Question::of(
                price_text(w.instr, w.px, w.side, w.size_mm),
                "is yours".into(),
            )
        })
    });
    let workups = s.sim().player_workups().into_iter();
    let turns = workups.filter_map(|w| {
        let (deadline, side) = w.turn?;
        Some(Question {
            ask: Ask::Workup,
            id: w.id,
            broker: w.broker,
            deadline,
            more: Some((w.max_mm / WORKUP_MAX_CLIPS, side)),
            ..Question::of(
                format!("{} {}", w.instr, w.px),
                workup_question(side).into(),
            )
        })
    });
    first_due(checks.chain(told).chain(turns).collect())
}

/// The first to fall due first, then in order of arrival.
fn first_due(mut all: Vec<Question>) -> Vec<Question> {
    all.sort_by_key(|q| (q.deadline, q.id));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_due_is_first_whatever_it_is() {
        let q = |ask, id, s| Question {
            ask,
            id,
            broker: BrokerId(1),
            deadline: SimTime::from_hms(9, 0, s),
            more: None,
            ..Question::of(String::new(), String::new())
        };
        let all = vec![
            q(Ask::Check, 4, 9),
            q(Ask::Check, 6, 3),
            q(Ask::Repeat, 5, 3),
        ];
        let ids: Vec<u64> = first_due(all).iter().map(|q| q.id).collect();
        assert_eq!(ids, [5, 6, 4]);
    }

    #[test]
    fn a_turn_in_a_work_up_is_answered_by_a_clip_or_no() {
        let q = |side| Question {
            ask: Ask::Workup,
            id: 3,
            broker: BrokerId(1),
            deadline: SimTime::from_hms(9, 0, 0),
            more: Some((25, side)),
            ..Question::of(String::new(), String::new())
        };
        let lines = |q: Question| -> Vec<String> {
            let lines = q.answers().into_iter().map(|a| a.1);
            lines.collect()
        };
        assert_eq!(lines(q(Some(Side::Buy))), ["more #3 25", "no #3"]);
        assert_eq!(
            lines(q(None)),
            ["more #3 25 buy", "more #3 25 sell", "no #3"]
        );
        for line in lines(q(None)).into_iter().chain(lines(q(Some(Side::Sell)))) {
            let cmd: Command = line.parse().unwrap();
            assert_eq!(talk_text(&cmd), line);
        }
    }

    #[test]
    fn the_time_left_is_never_negative() {
        let t = SimTime::from_hms(9, 0, 0);
        assert_eq!(left(t.plus(9_999), t), "0:09");
        assert_eq!(left(t, t.plus(5_000)), "0:00");
    }
}
