//! What the broker reads back before anything is sent, for the screen and for the voice.

use infl_core::{Bp8, Instrument, Side, SpreadId, spread_px_text};

use super::phrase::{Ask, Quoted, Target, Unsure};
use crate::Lang;
use crate::said::{figures, instr_name};
use crate::words::{number, price, size_mm, spread_price};

/// A price this far from the mid is read back with a warning, bp (decision of 2026-11-25).
pub const WARN_BP: f64 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waits {
    /// Deal or repeat.
    Check,
    /// Private or spin.
    Repeat,
}

/// A question of a broker that is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Question {
    pub waits: Waits,
    pub id: u64,
    pub instr: Instrument,
    /// Of the price shown.
    pub side: Side,
    pub px: Bp8,
    pub mm: i64,
}

/// What the player sees, to check what is heard against.
pub trait Desk: Quoted {
    /// The best price of `side`: the bid (`Buy`) or the offer.
    fn best(&self, target: Target, side: Side) -> Option<Bp8>;
    fn questions(&self) -> Vec<Question>;
    /// Orders of the player: what they are on, side, number, price.
    fn own_orders(&self) -> Vec<(Target, Side, u64, Bp8)>;
    /// Prices can be given to brokers.
    fn brokers(&self) -> bool;
    /// Of a trade when none is said, EUR mm.
    fn default_mm(&self) -> i64;
}

/// What would be sent, and what is read back of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    /// For the parser of commands.
    pub line: String,
    pub what: What,
    /// How far from the mid, whole bp, if it is too far.
    pub off_bp: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    Price {
        target: Target,
        side: Side,
        px: Bp8,
        mm: i64,
        screen: bool,
    },
    TwoWay {
        target: Target,
        bid: Bp8,
        offer: Bp8,
        mm: i64,
    },
    /// At the best price there is.
    Aggress {
        target: Target,
        side: Side,
        px: Bp8,
        mm: i64,
    },
    /// The player would be on `side`.
    Deal {
        instr: Instrument,
        side: Side,
        px: Bp8,
        mm: i64,
    },
    Repeat(Question),
    Spin(Question),
    Private(Question),
    CancelAll,
    Pull {
        target: Target,
        side: Side,
        px: Bp8,
    },
}

/// What `ask` would send.
pub fn propose(ask: Ask, desk: &dyn Desk) -> Result<Proposal, Unsure> {
    let plain = |line: String, what: What| Proposal {
        line,
        what,
        off_bp: None,
    };
    Ok(match ask {
        Ask::Price {
            target,
            side,
            px,
            mm,
            screen,
        } => {
            let mm = mm.unwrap_or(desk.default_mm());
            let word = side_word(side);
            // Only outrights are given to a broker.
            let shown = match target {
                Target::Outright(instr) if desk.brokers() && !screen => Some(instr),
                _ => None,
            };
            let line = match shown {
                Some(instr) => format!("show {instr} {px} {word} {mm}"),
                None => format!("{word} {} {} {mm}", name(target), px_text(target, px)),
            };
            Proposal {
                line,
                what: What::Price {
                    target,
                    side,
                    px,
                    mm,
                    screen: shown.is_none(),
                },
                off_bp: off(desk.mid(target), &[px]),
            }
        }
        Ask::TwoWay {
            target,
            bid,
            offer,
            mm,
        } => {
            let mm = mm.unwrap_or(desk.default_mm());
            let line = format!(
                "{} {}/{} {mm}",
                name(target),
                px_text(target, bid),
                px_text(target, offer)
            );
            Proposal {
                line,
                what: What::TwoWay {
                    target,
                    bid,
                    offer,
                    mm,
                },
                off_bp: off(desk.mid(target), &[bid, offer]),
            }
        }
        Ask::Aggress {
            target,
            side,
            mm,
            said,
        } => {
            let mm = mm.unwrap_or(desk.default_mm());
            let best = desk.best(target, side.opposite());
            let Some(px) = best.filter(|b| said.is_none_or(|s| s == *b)) else {
                return Err(match said {
                    Some(_) => Unsure::Best(best),
                    None => Unsure::NoOrder,
                });
            };
            let verb = if side == Side::Buy { "lift" } else { "hit" };
            Proposal {
                line: format!("{verb} {} {mm}", name(target)),
                what: What::Aggress {
                    target,
                    side,
                    px,
                    mm,
                },
                off_bp: off(desk.mid(target), &[px]),
            }
        }
        Ask::Deal => deal(only(desk, Waits::Check, |_| true)?),
        Ask::DealOnly(side) => deal(only(desk, Waits::Check, |q| q.side.opposite() == side)?),
        Ask::Repeat => {
            let q = only(desk, Waits::Check, |_| true)?;
            plain(format!("repeat {}", q.id), What::Repeat(q))
        }
        Ask::Spin => {
            let q = only(desk, Waits::Repeat, |_| true)?;
            plain(format!("spin {}", q.id), What::Spin(q))
        }
        Ask::Private => {
            let q = only(desk, Waits::Repeat, |_| true)?;
            plain(format!("private {}", q.id), What::Private(q))
        }
        Ask::CancelAll => plain("cxl all".into(), What::CancelAll),
        Ask::Pull { target, side } => {
            let mine = desk.own_orders().into_iter();
            let mut mine = mine.filter(|(t, s, ..)| *t == target && side.is_none_or(|w| w == *s));
            match (mine.next(), mine.next()) {
                (Some((target, side, id, px)), None) => {
                    plain(format!("cxl {id}"), What::Pull { target, side, px })
                }
                (None, _) => return Err(Unsure::NoOrder),
                _ => return Err(Unsure::Question),
            }
        }
    })
}

fn deal(q: Question) -> Proposal {
    Proposal {
        line: format!("deal {}", q.id),
        what: What::Deal {
            instr: q.instr,
            side: q.side.opposite(),
            px: q.px,
            mm: q.mm,
        },
        off_bp: None,
    }
}

/// The only open question that fits.
fn only(
    desk: &dyn Desk,
    waits: Waits,
    fits: impl Fn(&Question) -> bool,
) -> Result<Question, Unsure> {
    let all = desk.questions().into_iter();
    let mut all = all.filter(|q| q.waits == waits && fits(q));
    match (all.next(), all.next()) {
        (Some(q), None) => Ok(q),
        _ => Err(Unsure::Question),
    }
}

/// How far the furthest of `px` is from the mid, if it is worth a warning.
fn off(mid: Option<f64>, px: &[Bp8]) -> Option<u32> {
    let mid = mid?;
    let far = px
        .iter()
        .map(|p| (p.as_bp() - mid).abs())
        .fold(0.0, f64::max);
    (far > WARN_BP).then_some(far.round() as u32)
}

fn name(target: Target) -> String {
    match target {
        Target::Outright(i) => i.to_string(),
        Target::Spread(s) => s.to_string(),
    }
}

/// As the parser takes it.
fn px_text(target: Target, px: Bp8) -> String {
    match target {
        Target::Outright(_) => px.to_string(),
        Target::Spread(_) => spread_px_text(px),
    }
}

/// On the screen.
fn px_screen(target: Target, px: Bp8) -> String {
    match target {
        Target::Outright(_) => figures(px),
        Target::Spread(_) => spread_px_text(px),
    }
}

fn px_spoken(target: Target, px: Bp8, lang: Lang) -> String {
    match target {
        Target::Outright(_) => price(px, lang),
        Target::Spread(_) => spread_price(px, lang),
    }
}

fn spoken_name(target: Target, lang: Lang) -> String {
    match target {
        Target::Outright(i) => instr_name(i, lang),
        Target::Spread(s) => spread_name(s, lang),
    }
}

fn spread_name(s: SpreadId, lang: Lang) -> String {
    let n = |t: infl_core::Tenor| number(t.n_years(), lang);
    match lang {
        Lang::Fr => format!("spread {} ans {} ans", n(s.short()), n(s.long())),
        Lang::En => format!("{} year {} year spread", n(s.short()), n(s.long())),
    }
}

fn side_word(side: Side) -> &'static str {
    match side {
        Side::Buy => "bid",
        Side::Sell => "offer",
    }
}

/// `[French, English]` in the language of the broker.
fn pick(lang: Lang, words: [&str; 2]) -> &str {
    match lang {
        Lang::Fr => words[0],
        Lang::En => words[1],
    }
}

impl Proposal {
    /// With `figures`, for the screen; in words, for the voice.
    fn text(&self, lang: Lang, screen: bool) -> String {
        let name = |t: Target| {
            if screen {
                name(t)
            } else {
                spoken_name(t, lang)
            }
        };
        let px = |t: Target, p: Bp8| {
            if screen {
                px_screen(t, p)
            } else {
                px_spoken(t, p, lang)
            }
        };
        let size = |mm: i64| {
            if screen {
                format!("{mm} mio")
            } else {
                size_mm(mm, lang)
            }
        };
        let outright = Target::Outright;
        let on_your = |q: &Question| {
            let t = outright(q.instr);
            format!(
                "{} {} {}, {}",
                name(t),
                px(t, q.px),
                side_word(q.side),
                size(q.mm)
            )
        };
        match &self.what {
            What::Price {
                target,
                side,
                px: p,
                mm,
                screen: on_screen,
            } => {
                let at = pick(lang, [" à l'écran", " on the screen"]);
                format!(
                    "{}, {} {}, {}{}",
                    name(*target),
                    px(*target, *p),
                    side_word(*side),
                    size(*mm),
                    if *on_screen { at } else { "" }
                )
            }
            What::TwoWay {
                target,
                bid,
                offer,
                mm,
            } => format!(
                "{}, {} bid, {} offer, {}",
                name(*target),
                px(*target, *bid),
                px(*target, *offer),
                size(*mm)
            ),
            What::Aggress {
                target,
                side,
                px: p,
                mm,
            } => {
                let (name, px, size) = (name(*target), px(*target, *p), size(*mm));
                match (lang, side) {
                    (Lang::Fr, Side::Buy) => format!("tu lèves l'offer, {name}, {px}, {size}"),
                    (Lang::Fr, Side::Sell) => format!("tu tapes le bid, {name}, {px}, {size}"),
                    (Lang::En, Side::Buy) => format!("you lift the offer, {name}, {px}, {size}"),
                    (Lang::En, Side::Sell) => format!("you hit the bid, {name}, {px}, {size}"),
                }
            }
            What::Deal {
                instr,
                side,
                px: p,
                mm,
            } => {
                let t = outright(*instr);
                let verb = match (lang, side) {
                    (Lang::Fr, Side::Buy) => "deal, tu achètes",
                    (Lang::Fr, Side::Sell) => "deal, tu vends",
                    (Lang::En, Side::Buy) => "deal, you buy",
                    (Lang::En, Side::Sell) => "deal, you sell",
                };
                format!("{verb}, {}, {}, {}", name(t), px(t, *p), size(*mm))
            }
            What::Repeat(q) => {
                let words = ["repeat, tu ne traites pas", "repeat, you do not deal"];
                format!("{}, {}", pick(lang, words), on_your(q))
            }
            What::Spin(q) => {
                let words = ["spin, montré à tous", "spin, shown to all"];
                format!("{}, {}", pick(lang, words), on_your(q))
            }
            What::Private(q) => {
                let words = ["private, montré à personne", "private, shown to nobody"];
                format!("{}, {}", pick(lang, words), on_your(q))
            }
            What::CancelAll => {
                pick(lang, ["annuler tous tes ordres", "cancel all your orders"]).into()
            }
            What::Pull {
                target,
                side,
                px: p,
            } => {
                let verb = pick(lang, ["annuler ton ordre", "cancel your order"]);
                format!(
                    "{verb}, {}, {} {}",
                    name(*target),
                    px(*target, *p),
                    side_word(*side)
                )
            }
        }
    }

    /// « 10y, 210.25 bid, 25 mio, confirmé ? »
    pub fn written(&self, lang: Lang) -> String {
        let warning = self.off_bp.map(|n| match lang {
            Lang::Fr => format!("ATTENTION à {n} bp du mid : "),
            Lang::En => format!("CAREFUL {n} bp off the mid: "),
        });
        format!(
            "{}{}, {}",
            warning.unwrap_or_default(),
            self.text(lang, true),
            pick(lang, ["confirmé ?", "confirm?"])
        )
    }

    /// « dix ans, deux dix et quart bid, vingt-cinq millions, confirmé ? »
    pub fn spoken(&self, lang: Lang) -> String {
        let warning = self.off_bp.map(|n| {
            let n = number(n.min(999_999), lang);
            match lang {
                Lang::Fr => format!("attention, à {n} points du milieu, "),
                Lang::En => format!("careful, {n} basis points off the mid, "),
            }
        });
        format!(
            "{}{}, {}",
            warning.unwrap_or_default(),
            self.text(lang, false),
            pick(lang, ["confirmé ?", "confirm?"])
        )
    }
}

impl Unsure {
    /// What the broker asks, on the screen.
    pub fn written(&self, lang: Lang) -> String {
        let fr = lang == Lang::Fr;
        match self {
            Unsure::Word(w) if fr => format!("« {w} » ? répète"),
            Unsure::Word(w) => format!("\"{w}\"? say again"),
            Unsure::Far(px) if fr => {
                format!("{} ? personne n'est là, répète", figures(*px))
            }
            Unsure::Far(px) => format!("{}? nobody is there, say again", figures(*px)),
            Unsure::Best(Some(px)) if fr => {
                format!("ce n'est pas le prix, c'est {}", figures(*px))
            }
            Unsure::Best(Some(px)) => format!("not the price, it is {}", figures(*px)),
            other => other.spoken(lang),
        }
    }

    /// And by voice.
    pub fn spoken(&self, lang: Lang) -> String {
        let words = match self {
            Unsure::Nothing => ["rien entendu, répète", "nothing heard, say again"],
            Unsure::Word(_) => ["pas compris, répète", "say again"],
            Unsure::NoInstrument => ["quel tenor ? répète", "which tenor? say again"],
            Unsure::Instrument => [
                "ce tenor ou ce spread n'est pas coté, répète",
                "not quoted, say again",
            ],
            Unsure::NoSide => ["bid ou offer ? répète", "bid or offer? say again"],
            Unsure::TwoSides => ["bid ou offer ? répète", "which side? say again"],
            Unsure::NoPrice => ["à quel prix ? répète", "what price? say again"],
            Unsure::Numbers => [
                "le prix ou la taille n'est pas clair, répète",
                "price or size not clear, say again",
            ],
            Unsure::Far(_) => [
                "personne n'est à ce prix, répète",
                "nobody is at that price, say again",
            ],
            Unsure::Twice => ["pas sûr d'avoir compris, répète", "not sure, say again"],
            Unsure::Question => [
                "laquelle ? réponds sur l'écran des brokers",
                "which one? answer on the brokers' screen",
            ],
            Unsure::NoOrder => ["il n'y a rien là", "there is nothing there"],
            Unsure::Best(Some(_)) => ["ce n'est pas le prix", "that is not the price"],
            Unsure::Best(None) => ["il n'y a pas de prix", "there is no price"],
        };
        pick(lang, words).into()
    }
}
