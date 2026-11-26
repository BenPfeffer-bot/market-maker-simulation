//! The desk's phrases: what a trader says to a broker, French, English and mixed.
//!
//! Strict on purpose: a word that is neither of the desk nor one of the small words around it,
//! two readings of the numbers, two sides, and it is asked again. Recognition of terse numbers
//! is far from perfect (reference/voice.md), so nothing here is ever sent as it is: what comes out is
//! read back first ([`super::dialogue`]).

use infl_core::{Bp8, Instrument, Side, SpreadId, Tenor};

use super::lex::{Tok, lex};
use super::numbers::{Level, PLAUSIBLE_BP, Val, readings};

/// What an order is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Outright(Instrument),
    Spread(SpreadId),
}

/// What a trader asks for, once heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// A price given to a broker, or put on the screen.
    Price {
        target: Target,
        side: Side,
        px: Bp8,
        mm: Option<i64>,
        /// "screen", "post": straight on the screen.
        screen: bool,
    },
    TwoWay {
        target: Target,
        bid: Bp8,
        offer: Bp8,
        mm: Option<i64>,
    },
    /// Trade at the best price, which may have been said.
    Aggress {
        target: Target,
        side: Side,
        mm: Option<i64>,
        said: Option<Bp8>,
    },
    /// "mine", "yours" alone, to the only check there is on that side.
    DealOnly(Side),
    /// "deal", "take it".
    Deal,
    Repeat,
    Spin,
    Private,
    CancelAll,
    /// "pull my ten year offer".
    Pull {
        target: Target,
        side: Option<Side>,
    },
}

/// Why it is asked again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unsure {
    Nothing,
    /// Not a word of the desk.
    Word(String),
    NoInstrument,
    /// Two instruments, or one that is not quoted.
    Instrument,
    NoSide,
    TwoSides,
    NoPrice,
    /// The numbers can be read in several ways.
    Numbers,
    /// Nobody is anywhere near that price.
    Far(Bp8),
    /// Listened to twice, heard twice otherwise.
    Twice,
    /// No question of a broker is open, or several are.
    Question,
    /// Nothing to trade with, or to pull.
    NoOrder,
    /// The price said is not the one on the screen.
    Best(Option<Bp8>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    Ask(Ask),
    /// "confirm", « oui ».
    Yes,
    /// "no", « annule ».
    No,
    Unsure(Unsure),
}

/// The market the phrase is said in.
pub trait Quoted {
    /// The middle of the market, bp; `None` if it is not quoted.
    fn mid(&self, target: Target) -> Option<f64>;
    fn is_quoted(&self, target: Target) -> bool;
}

/// Sizes said on the phone, EUR mm: another was misheard (« dix millions » is often heard as
/// "1 millions"). Any size can still be typed.
pub const SAID_MM: std::ops::RangeInclusive<i64> = 5..=500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kw {
    Bid,
    Offer,
    Lift,
    Hit,
    /// "mine", "yours": a trade, or a deal when alone.
    Mine,
    Yours,
    Take,
    Deal,
    Repeat,
    Spin,
    Private,
    Cancel,
    All,
    Screen,
    Yes,
    No,
    /// What follows is a size.
    SizeNext,
    /// What was before is a size.
    Unit,
    /// "my", « mes »: of one's own order.
    Small,
}

fn keyword(w: &str) -> Option<Kw> {
    Some(match w {
        // « bite » is what the recogniser writes of a French "bid".
        "bid" | "bids" | "bide" | "bite" | "acheteur" | "acheteurs" | "buyer" => Kw::Bid,
        "offer" | "offers" | "offered" | "offert" | "offerte" | "offerts" | "offre" | "offeur"
        | "offe" | "vendeur" | "vendeurs" | "seller" => Kw::Offer,
        "lift" | "lifts" | "leve" | "lever" | "buy" | "achete" | "acheter" => Kw::Lift,
        "hit" | "hits" | "tape" | "taper" | "sell" | "vends" | "vendre" => Kw::Hit,
        "mine" => Kw::Mine,
        // "your seven year" is what is heard of "yours".
        "yours" | "your" => Kw::Yours,
        "take" | "prends" => Kw::Take,
        "deal" | "done" => Kw::Deal,
        "repeat" | "repeats" | "repete" | "repeter" => Kw::Repeat,
        "spin" | "spins" => Kw::Spin,
        "private" | "prive" | "privee" => Kw::Private,
        "cancel" | "pull" | "pool" | "annule" | "annuler" | "annulez" | "retire" | "retirer"
        | "retirez" => Kw::Cancel,
        "all" | "everything" | "tout" | "tous" | "toutes" => Kw::All,
        "screen" | "post" | "ecran" => Kw::Screen,
        "yes" | "yep" | "yeah" | "oui" | "confirm" | "confirmed" | "confirme" | "confirmer"
        | "correct" => Kw::Yes,
        "no" | "non" | "nope" | "stop" | "wrong" | "faux" | "cancelled" => Kw::No,
        "for" | "pour" | "by" | "par" | "size" => Kw::SizeNext,
        "million" | "millions" | "mio" | "m" | "mm" => Kw::Unit,
        "the" | "a" | "an" | "at" | "to" | "in" | "on" | "of" | "is" | "i" | "m'" | "am" | "me"
        | "my" | "it" | "price" | "please" | "year" | "euro" | "euros" | "show" | "give"
        | "make" | "working" | "work" | "le" | "la" | "les" | "l" | "du" | "de" | "des" | "d"
        | "au" | "sur" | "en" | "je" | "j" | "ai" | "suis" | "fais" | "fait" | "mon" | "ma"
        | "mes" | "moi" | "vous" | "toi" | "te" | "ton" | "un" | "une" | "montre" | "donne"
        | "prix" | "svp" | "euh" | "uh" | "um" | "ok" | "okay" | "bp" => Kw::Small,
        _ => return None,
    })
}

/// Words that mean another thing together.
const TOGETHER: [(&[&str], &str); 5] = [
    (&["a", "moi"], "mine"),
    (&["a", "toi"], "yours"),
    (&["a", "vous"], "yours"),
    (&["au", "revoir"], "au revoir"),
    (&["d", "accord"], "oui"),
];

fn join(toks: Vec<Tok>) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let here = |words: &[&str]| {
            words
                .iter()
                .enumerate()
                .all(|(k, w)| matches!(toks.get(i + k), Some(Tok::Word(t)) if t == w))
        };
        if let Some((words, one)) = TOGETHER.iter().find(|(w, _)| here(w)) {
            out.push(Tok::Word((*one).into()));
            i += words.len();
            continue;
        }
        // "dix en bid": « dix ans » as it is often heard, when no size can follow.
        if let Some(Tok::Int(n)) = toks.get(i)
            && matches!(toks.get(i + 1), Some(Tok::Word(w)) if w == "en")
            && matches!(toks.get(i + 2), Some(Tok::Word(w)) if side_word(w).is_some())
        {
            out.push(Tok::Years(*n));
            i += 2;
            continue;
        }
        out.push(toks[i].clone());
        i += 1;
    }
    out
}

fn side_word(w: &str) -> Option<Side> {
    match keyword(w) {
        Some(Kw::Bid) => Some(Side::Buy),
        Some(Kw::Offer) => Some(Side::Sell),
        _ => None,
    }
}

/// A run of numbers, and what is said about it.
#[derive(Debug, Default)]
struct Run {
    toks: Vec<Tok>,
    /// After "for", « pour ».
    size: bool,
    /// Before "million".
    unit: bool,
}

/// The phrase, taken apart.
#[derive(Debug, Default)]
struct Parts {
    years: Vec<u32>,
    runs: Vec<Run>,
    words: Vec<Kw>,
    unknown: Option<String>,
    /// "for" or "million" without its number: it was not heard.
    lost: bool,
}

fn parts(toks: &[Tok]) -> Parts {
    let mut p = Parts::default();
    let mut run = Run::default();
    let mut size_next = false;
    for (i, t) in toks.iter().enumerate() {
        let number = match t {
            Tok::Int(_) | Tok::Dec(..) | Tok::Eighths(_) | Tok::Minus => true,
            Tok::Point => !run.toks.is_empty(),
            // « et quart »: not the one that starts a phrase.
            Tok::And => !run.toks.is_empty(),
            // No pause inside a price: « 2, 11 », « 210 virgule, 25 », "two ten, and a half".
            Tok::Pause => {
                let goes_on = match (run.toks.last(), toks.get(i + 1), toks.get(i + 2)) {
                    (Some(_), Some(Tok::Eighths(_)), _) => true,
                    (Some(_), Some(Tok::And), Some(Tok::Eighths(_))) => true,
                    (Some(Tok::Point), Some(Tok::Int(_)), _) => true,
                    (Some(Tok::Int(1..=9)), Some(Tok::Int(10..=99)), _) => run.toks.len() == 1,
                    _ => false,
                };
                if goes_on {
                    continue;
                }
                false
            }
            _ => false,
        };
        if number {
            if run.toks.is_empty() {
                run.size = std::mem::take(&mut size_next);
            }
            run.toks.push(t.clone());
            continue;
        }
        let kw = match t {
            Tok::Word(w) => keyword(w),
            _ => None,
        };
        if run.toks.is_empty() {
            // Not the "m" of "I'm bid".
            p.lost |= kw == Some(Kw::Unit) && *t != Tok::Word("m".into());
        } else {
            while run.toks.last() == Some(&Tok::And) {
                run.toks.pop();
            }
            run.unit = kw == Some(Kw::Unit);
            p.runs.push(std::mem::take(&mut run));
        }
        match (t, kw) {
            (Tok::Years(y), _) => {
                p.years.push(*y);
                // « vendeur pour le dix ans »
                size_next = false;
            }
            (_, Some(Kw::SizeNext)) => size_next = true,
            (_, Some(Kw::Unit | Kw::Small)) | (Tok::And | Tok::Pause | Tok::Point, _) => {}
            (_, Some(kw)) => p.words.push(kw),
            (Tok::Word(w), None) => {
                p.unknown.get_or_insert_with(|| w.clone());
            }
            _ => {}
        }
    }
    while run.toks.last() == Some(&Tok::And) {
        run.toks.pop();
    }
    if !run.toks.is_empty() {
        p.runs.push(run);
    }
    p.lost |= size_next;
    p
}

impl Parts {
    fn has(&self, kw: Kw) -> bool {
        self.words.contains(&kw)
    }

    /// No number and no instrument, and only these words.
    fn only(&self, kws: &[Kw]) -> bool {
        self.years.is_empty()
            && self.runs.is_empty()
            && !self.words.is_empty()
            && self.words.iter().all(|w| kws.contains(w))
    }

    fn target(&self, market: &dyn Quoted) -> Result<Target, Unsure> {
        let tenor = |y: u32| Tenor::years(y).ok_or(Unsure::Instrument);
        let target = match self.years[..] {
            [] => return Err(Unsure::NoInstrument),
            [y] => Target::Outright(Instrument::HicpZc(tenor(y)?)),
            [a, b] => {
                Target::Spread(SpreadId::new(tenor(a)?, tenor(b)?).ok_or(Unsure::Instrument)?)
            }
            _ => return Err(Unsure::Instrument),
        };
        market
            .is_quoted(target)
            .then_some(target)
            .ok_or(Unsure::Instrument)
    }

    /// Every way to read the numbers: prices, then sizes.
    fn numbers(&self, level: Level) -> Vec<(Vec<Bp8>, Vec<i64>)> {
        let mut all = vec![(Vec::new(), Vec::new())];
        for run in &self.runs {
            let mut each = readings(&run.toks, level);
            each.retain(|r| match (run.size, run.unit) {
                (true, _) => matches!(r[..], [Val::Mm(_)]),
                (false, true) => matches!(r.last(), Some(Val::Mm(_))),
                (false, false) => true,
            });
            let mut next = Vec::new();
            for (px, mm) in &all {
                for r in &each {
                    let (mut px, mut mm): (Vec<Bp8>, Vec<i64>) = (px.clone(), mm.clone());
                    let sizes = r.iter().filter_map(|v| match v {
                        Val::Mm(n) => Some(*n),
                        Val::Px(_) => None,
                    });
                    if sizes.into_iter().any(|n| !SAID_MM.contains(&n)) {
                        continue;
                    }
                    for v in r {
                        match v {
                            Val::Px(p) => px.push(*p),
                            Val::Mm(n) => mm.push(*n),
                        }
                    }
                    next.push((px, mm));
                }
            }
            all = next;
        }
        all
    }
}

/// The only size of a list, `None` if there is none; of a two-way, "25 by 25" is 25.
fn one_size(mm: &[i64], two_way: bool) -> Option<Option<i64>> {
    match mm {
        [] => Some(None),
        [a] => Some(Some(*a)),
        [a, b] if two_way && a == b => Some(Some(*a)),
        _ => None,
    }
}

/// What `text`, as recognised, asks for.
pub fn hear(text: &str, market: &dyn Quoted) -> Heard {
    match ask(text, market) {
        Ok(h) => h,
        Err(u) => Heard::Unsure(u),
    }
}

fn ask(text: &str, market: &dyn Quoted) -> Result<Heard, Unsure> {
    let toks = join(lex(text));
    let p = parts(&toks);
    if let Some(w) = p.unknown.clone() {
        return Err(Unsure::Word(w));
    }
    if p.words.is_empty() && p.runs.is_empty() && p.years.is_empty() {
        return Err(Unsure::Nothing);
    }
    // Answers: alone, or with one another when they agree.
    if p.only(&[Kw::Yes]) {
        return Ok(Heard::Yes);
    }
    if p.only(&[Kw::No, Kw::Cancel]) {
        return Ok(Heard::No);
    }
    if p.has(Kw::No) || p.has(Kw::Yes) {
        return Err(Unsure::Numbers);
    }
    let alone = [
        (&[Kw::Deal][..], Ask::Deal),
        (&[Kw::Take], Ask::Deal),
        (&[Kw::Repeat], Ask::Repeat),
        (&[Kw::Spin], Ask::Spin),
        (&[Kw::Private], Ask::Private),
        (&[Kw::Mine], Ask::DealOnly(Side::Buy)),
        (&[Kw::Yours], Ask::DealOnly(Side::Sell)),
        (&[Kw::Cancel, Kw::All], Ask::CancelAll),
    ];
    if let Some((_, a)) = alone.iter().find(|(kws, _)| p.only(kws)) {
        return Ok(Heard::Ask(*a));
    }
    if [Kw::Deal, Kw::Repeat, Kw::Spin, Kw::Private, Kw::All]
        .iter()
        .any(|kw| p.has(*kw))
    {
        // With a number or an instrument: not a phrase of the desk.
        return Err(Unsure::Numbers);
    }
    if p.lost {
        return Err(Unsure::Numbers);
    }
    let target = p.target(market)?;
    let level = Level {
        mid: market.mid(target),
        spread: matches!(target, Target::Spread(_)),
    };
    let side = match (p.has(Kw::Bid), p.has(Kw::Offer)) {
        (true, false) => Some(Side::Buy),
        (false, true) => Some(Side::Sell),
        _ => None,
    };
    let both = p.has(Kw::Bid) && p.has(Kw::Offer);
    if p.has(Kw::Cancel) {
        if !p.runs.is_empty() || both {
            return Err(Unsure::Numbers);
        }
        return Ok(Heard::Ask(Ask::Pull { target, side }));
    }
    let buys = p.has(Kw::Lift) || p.has(Kw::Mine);
    let sells = p.has(Kw::Hit) || p.has(Kw::Yours);
    let asks: Vec<Ask> = if buys || sells || p.has(Kw::Take) {
        let side = match (buys, sells, p.has(Kw::Take), side, both) {
            (true, false, _, None, false) => Side::Buy,
            (false, true, _, None, false) => Side::Sell,
            // "lift the offer", "hit the bid", "take the ten year offer".
            (_, false, _, Some(Side::Sell), false) => Side::Buy,
            (false, _, false, Some(Side::Buy), false) => Side::Sell,
            (false, false, true, None, false) => return Err(Unsure::NoSide),
            _ => return Err(Unsure::TwoSides),
        };
        let each = p.numbers(level).into_iter();
        each.filter_map(|(px, mm)| {
            let said = match px[..] {
                [] => None,
                [px] => Some(px),
                _ => return None,
            };
            Some(Ask::Aggress {
                target,
                side,
                mm: one_size(&mm, false)?,
                said,
            })
        })
        .collect()
    } else {
        let screen = p.has(Kw::Screen);
        let each = p.numbers(level).into_iter();
        each.filter_map(|(px, mm)| {
            let mm = one_size(&mm, px.len() == 2)?;
            match (px[..].as_ref(), side) {
                ([px], Some(side)) => Some(Ask::Price {
                    target,
                    side,
                    px: *px,
                    mm,
                    screen,
                }),
                ([bid, offer], None) if bid < offer => Some(Ask::TwoWay {
                    target,
                    bid: *bid,
                    offer: *offer,
                    mm,
                }),
                _ => None,
            }
        })
        .collect()
    };
    let mut asks = asks;
    let mut unique: Vec<Ask> = Vec::new();
    asks.retain(|a| {
        let new = !unique.contains(a);
        unique.push(*a);
        new
    });
    let one = match asks[..] {
        [one] => one,
        [] if p.runs.is_empty() => return Err(Unsure::NoPrice),
        [] if side.is_none() && !both && !buys && !sells => return Err(Unsure::NoSide),
        _ => return Err(Unsure::Numbers),
    };
    let prices: &[Bp8] = match &one {
        Ask::Price { px, .. } => &[*px],
        Ask::TwoWay { bid, offer, .. } => &[*bid, *offer],
        _ => &[],
    };
    if let Some(mid) = level.mid
        && let Some(px) = prices
            .iter()
            .find(|px| (px.as_bp() - mid).abs() > PLAUSIBLE_BP)
    {
        return Err(Unsure::Far(*px));
    }
    Ok(Heard::Ask(one))
}

/// What is heard of the same audio listened to several times. Two different things: neither is
/// certain. One that is understood once only is: it will be read back.
pub fn hear_all(texts: &[String], market: &dyn Quoted) -> Heard {
    let all: Vec<Heard> = texts.iter().map(|t| hear(t, market)).collect();
    let mut sure = all.iter().filter(|h| !matches!(h, Heard::Unsure(_)));
    let Some(first) = sure.next() else {
        return all
            .into_iter()
            .next()
            .unwrap_or(Heard::Unsure(Unsure::Nothing));
    };
    if sure.any(|h| h != first) {
        return Heard::Unsure(Unsure::Twice);
    }
    first.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 10y at 210, 5y at 205, 7y 199, 30y 240, 2y 195, 12y 212; 5s10s at 5.
    struct Desk;
    impl Quoted for Desk {
        fn mid(&self, t: Target) -> Option<f64> {
            match t {
                Target::Outright(i) => Some(match i.tenor().n_years() {
                    2 => 195.0,
                    5 => 205.0,
                    7 => 199.0,
                    12 => 212.0,
                    30 => 240.0,
                    _ => 210.0,
                }),
                Target::Spread(_) => Some(5.0),
            }
        }
        fn is_quoted(&self, t: Target) -> bool {
            match t {
                Target::Outright(i) => i.tenor().n_years() <= 30,
                Target::Spread(s) => SpreadId::listed().contains(&s),
            }
        }
    }

    fn out(y: u32) -> Target {
        Target::Outright(Instrument::HicpZc(Tenor::years(y).unwrap()))
    }
    /// bp + eighths.
    fn p(bp: i64, k: i64) -> Bp8 {
        Bp8(bp * 8 + k)
    }
    fn price(y: u32, side: Side, px: Bp8, mm: Option<i64>) -> Heard {
        Heard::Ask(Ask::Price {
            target: out(y),
            side,
            px,
            mm,
            screen: false,
        })
    }
    fn trade(y: u32, side: Side, mm: Option<i64>) -> Heard {
        Heard::Ask(Ask::Aggress {
            target: out(y),
            side,
            mm,
            said: None,
        })
    }
    fn two_way(y: u32, bid: Bp8, offer: Bp8, mm: Option<i64>) -> Heard {
        Heard::Ask(Ask::TwoWay {
            target: out(y),
            bid,
            offer,
            mm,
        })
    }
    fn unsure(u: Unsure) -> Heard {
        Heard::Unsure(u)
    }
    use Side::{Buy, Sell};

    #[test]
    fn prices_to_a_broker() {
        let want = price(10, Buy, p(210, 2), Some(25));
        for text in [
            "ten year bid two ten and a quarter for twenty-five",
            "10 year bid two ten and a quarter for twenty five.",
            "dix ans bid deux dix et quart pour vingt-cinq",
            "dix ans deux dix et quart acheteur en vingt-cinq",
            "10 en bite deux dix et quart pour 25",
            "acheteur à deux dix et quart sur le dix ans pour vingt-cinq millions",
            "I'm bid 210.25 in the ten year, twenty-five million",
            "two ten twenty-five bid ten year for twenty-five",
        ] {
            assert_eq!(hear(text, &Desk), want, "{text}");
        }
        let want = price(10, Sell, p(210, 2), Some(25));
        for text in [
            "je fais 210.25 offert 25 sur le dix ans",
            "Je fais 210,25 offert 25 sur le 10 ans.",
            "ten year offered at two ten and a quarter, twenty-five",
        ] {
            assert_eq!(hear(text, &Desk), want, "{text}");
        }
        assert_eq!(
            hear("ten year two forty-five bid", &Desk),
            price(10, Buy, p(245, 0), None)
        );
        assert_eq!(
            hear("10 ans 2, 11 acheteurs.", &Desk),
            price(10, Buy, p(211, 0), None)
        );
        assert_eq!(
            hear("Je fais 210 virgule, 25 offert 25 sur le 10 ans.", &Desk),
            price(10, Sell, p(210, 2), Some(25))
        );
        assert_eq!(
            hear("five year offer two oh five and three-eighths", &Desk),
            price(5, Sell, p(205, 3), None)
        );
        assert_eq!(
            hear(
                "post ten year offer two eleven for fifty on the screen",
                &Desk
            ),
            Heard::Ask(Ask::Price {
                target: out(10),
                side: Sell,
                px: p(211, 0),
                mm: Some(50),
                screen: true
            })
        );
    }

    #[test]
    fn two_ways_and_spreads() {
        let want = two_way(30, p(240, 0), p(241, 0), Some(25));
        for text in [
            "thirty year two forty bid, two forty-one offered, twenty-five by twenty-five",
            "30 ans 240. 241. pour 25",
            "trente ans deux quarante et deux quarante et un, vingt-cinq millions",
        ] {
            assert_eq!(hear(text, &Desk), want, "{text}");
        }
        assert_eq!(
            hear("fives tens four and a half bid for fifty", &Desk),
            Heard::Ask(Ask::Price {
                target: Target::Spread("5s10s".parse().unwrap()),
                side: Buy,
                px: p(4, 4),
                mm: Some(50),
                screen: false
            })
        );
        assert_eq!(
            hear("fives sevens two bid", &Desk),
            unsure(Unsure::Instrument)
        );
    }

    #[test]
    fn trades() {
        for text in [
            "lift 10y 25",
            "Lift ten year twenty five.",
            "je lève le dix ans, vingt-cinq",
            "je lève l'offre pour le dix ans, vingt-cinq millions",
            "mine ten year for twenty-five",
            "à moi le dix ans pour vingt-cinq",
            "lift the ten year offer, 25 million",
        ] {
            assert_eq!(hear(text, &Desk), trade(10, Buy, Some(25)), "{text}");
        }
        for text in [
            "hit the five year for fifty",
            "je tape le cinq ans pour cinquante",
            "cinq ans à toi, cinquante",
            "hit the five year bid for fifty",
        ] {
            assert_eq!(hear(text, &Desk), trade(5, Sell, Some(50)), "{text}");
        }
        assert_eq!(hear("take the ten year", &Desk), unsure(Unsure::NoSide));
        assert_eq!(
            hear("I take the ten year offer", &Desk),
            trade(10, Buy, None)
        );
        assert_eq!(
            hear("lift ten year at two ten and a half", &Desk),
            Heard::Ask(Ask::Aggress {
                target: out(10),
                side: Buy,
                mm: None,
                said: Some(p(210, 4))
            })
        );
    }

    #[test]
    fn answers() {
        let cases = [
            ("deal", Heard::Ask(Ask::Deal)),
            ("Take it.", Heard::Ask(Ask::Deal)),
            ("repeat", Heard::Ask(Ask::Repeat)),
            ("Répète.", Heard::Ask(Ask::Repeat)),
            ("spin", Heard::Ask(Ask::Spin)),
            ("private", Heard::Ask(Ask::Private)),
            ("mine", Heard::Ask(Ask::DealOnly(Buy))),
            ("À toi.", Heard::Ask(Ask::DealOnly(Sell))),
            ("cancel all", Heard::Ask(Ask::CancelAll)),
            ("Tout annulé.", Heard::Ask(Ask::CancelAll)),
            (
                "pull my ten year offer",
                Heard::Ask(Ask::Pull {
                    target: out(10),
                    side: Some(Sell),
                }),
            ),
            ("Oui confirmé.", Heard::Yes),
            ("confirm", Heard::Yes),
            ("Et non.", Heard::No),
            ("annule", Heard::No),
        ];
        for (text, want) in cases {
            assert_eq!(hear(text, &Desk), want, "{text}");
        }
    }

    /// As recognised of French and English synthetic speech: none may pass for something else.
    #[test]
    fn what_is_not_certain_is_asked_again() {
        let cases = [
            ("", Unsure::Nothing),
            ("Dale.", Unsure::Word("dale".into())),
            ("10 ans de 45 acheteurs.", Unsure::Numbers),
            ("Je tape le 50 pour 50.", Unsure::NoInstrument),
            (
                "30 ans acheteurs à 243 quart pour 10 millions.",
                Unsure::Word("quart".into()),
            ),
            ("7 ans à 98e vendeur.", Unsure::Word("98e".into())),
            ("Je lève le 3 ans pour 1 millions.", Unsure::Numbers),
            ("ten year two four to five bid.", Unsure::Numbers),
            ("10 en bite de 10 et 425.", Unsure::Far(p(425, 0))),
            // 210 for 25, or 210.25.
            ("ten year bid two ten twenty-five", Unsure::Numbers),
            ("ten year two ten and a quarter", Unsure::NoSide),
            ("ten year bid", Unsure::NoPrice),
            ("bid two ten and a quarter", Unsure::NoInstrument),
            ("ten year bid offer two ten", Unsure::Numbers),
            ("not ten year bid two ten", Unsure::Word("not".into())),
            ("lift ten year hit", Unsure::TwoSides),
            (
                "ten year bid two ten for twenty-five for fifty",
                Unsure::Numbers,
            ),
            ("ten year bid two ten no", Unsure::Numbers),
            ("ten year bid two ten point three", Unsure::Numbers),
            ("forty year bid two ten", Unsure::Instrument),
            // The size was lost: not the one by default.
            ("Je tape le 30 ans millions.", Unsure::Numbers),
            ("lift ten year for", Unsure::Numbers),
            ("lift ten year million", Unsure::Numbers),
            // Of "seven-eighths, five million".
            (
                "Offer five year 205 and 785 million, please.",
                Unsure::Numbers,
            ),
            ("deal ten year", Unsure::Numbers),
        ];
        for (text, want) in cases {
            assert_eq!(hear(text, &Desk), unsure(want), "{text}");
        }
    }

    #[test]
    fn heard_twice_otherwise_is_asked_again() {
        let all = |a: &str, b: &str| hear_all(&[a.into(), b.into()], &Desk);
        assert_eq!(
            all("lift ten year 25", "Lift the 10 year, twenty-five."),
            trade(10, Buy, Some(25))
        );
        assert_eq!(
            all("lift ten year 25", "lift ten year 50"),
            unsure(Unsure::Twice)
        );
        assert_eq!(all("confirm", "cancel"), unsure(Unsure::Twice));
        assert_eq!(
            all("lift ten year 25", "left ten year 25"),
            trade(10, Buy, Some(25))
        );
        assert_eq!(
            all("left ten year 25", "lift year 25"),
            unsure(Unsure::Word("left".into()))
        );
    }
}
