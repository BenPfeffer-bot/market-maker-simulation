//! What a call says, and its two forms: the voice says words, the screen writes figures.
//!
//! Both come from the same [`Said`], so they cannot disagree (a test reads both back). The
//! screen: `10y offer 210.25`, `lifted 10y 211.125, 25 mio, seller has more?`. The voice says
//! "millions", never "mio" (decision of 2026-11-25).

use infl_core::{Bp8, Instrument, Side};

use crate::Lang;
use crate::words::{price, price_short, size_mm, tenor};

/// One call, before it is put into words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    /// Both sides at once.
    TwoWay {
        instr: Instrument,
        bid: Bp8,
        offer: Bp8,
    },
    /// What became of one side, or of each.
    Sides {
        instr: Instrument,
        changes: Vec<Change>,
    },
    /// The levels dealt by one aggressor, who was on `side`.
    Trade {
        instr: Instrument,
        side: Side,
        levels: Vec<(Bp8, i64)>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub side: Side,
    pub what: What,
    /// « acheteur / vendeur » rather than bid / offer, in French, for a new price.
    pub french_words: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    New(Bp8),
    Improves(Bp8),
    BacksOff(Bp8),
    Gone,
}

/// The figures of a price on the squawk: the basis points and the eighth, two decimals at
/// least (`210.00`, `210.25`, `211.125`).
pub fn figures(px: Bp8) -> String {
    let s = px.to_bp_string();
    match s.strip_suffix('0') {
        Some(short) => short.to_string(),
        None => s,
    }
}

impl Said {
    pub fn instr(&self) -> Instrument {
        match self {
            Said::TwoWay { instr, .. } | Said::Sides { instr, .. } | Said::Trade { instr, .. } => {
                *instr
            }
        }
    }

    /// For the screen.
    pub fn written(&self, lang: Lang) -> String {
        match self {
            Said::TwoWay { instr, bid, offer } => {
                format!("{instr} {} / {}", figures(*bid), figures(*offer))
            }
            Said::Sides { instr, changes } => {
                let parts: Vec<String> = changes.iter().map(|c| c.written(lang)).collect();
                format!("{instr} {}", parts.join(", "))
            }
            Said::Trade {
                instr,
                side,
                levels,
            } => {
                let verb = match (lang, side) {
                    (Lang::Fr, Side::Buy) => "levé",
                    (Lang::Fr, Side::Sell) => "tapé",
                    (Lang::En, Side::Buy) => "lifted",
                    (Lang::En, Side::Sell) => "hit",
                };
                let levels: Vec<String> = levels
                    .iter()
                    .map(|(px, mm)| format!("{}, {mm} mio", figures(*px)))
                    .collect();
                format!(
                    "{verb} {instr} {}, {}",
                    levels.join("; "),
                    more(*side, lang)
                )
            }
        }
    }

    /// For the voice.
    pub fn spoken(&self, lang: Lang) -> String {
        let name = instr_name(self.instr(), lang);
        match self {
            Said::TwoWay { bid, offer, .. } => {
                format!("{name}, {}, {}", price(*bid, lang), price(*offer, lang))
            }
            Said::Sides { changes, .. } => {
                let parts: Vec<String> = changes.iter().map(|c| c.spoken(lang)).collect();
                format!("{name}, {}", parts.join(", "))
            }
            Said::Trade { side, levels, .. } => {
                // The big figure is known in a trade call, so prices are short.
                let more = more(*side, lang);
                match lang {
                    Lang::Fr => {
                        let verb = if *side == Side::Buy { "lever" } else { "taper" };
                        let levels: Vec<String> = levels
                            .iter()
                            .map(|(px, n)| {
                                format!("{} à {}", size_mm(*n, lang), price_short(*px, lang))
                            })
                            .collect();
                        format!(
                            "on se fait {verb} sur le {name}, on traite pour {}, {more}",
                            levels.join(", et ")
                        )
                    }
                    Lang::En => {
                        let verb = if *side == Side::Buy { "lifted" } else { "hit" };
                        let levels: Vec<String> = levels
                            .iter()
                            .enumerate()
                            .map(|(k, (px, n))| {
                                let trades = if k == 0 { " trades" } else { "" };
                                format!(
                                    "{}{trades} at {}",
                                    size_mm(*n, lang),
                                    price_short(*px, lang)
                                )
                            })
                            .collect();
                        format!("{name} {verb}, {}, {more}", levels.join(", "))
                    }
                }
            }
        }
    }
}

/// The dealt dealer is asked whether he has more: a lifted offer's seller, a hit bid's buyer.
fn more(aggressor: Side, lang: Lang) -> &'static str {
    match (lang, aggressor) {
        (Lang::Fr, Side::Buy) => "le vendeur a encore du volume ?",
        (Lang::Fr, Side::Sell) => "l'acheteur a encore du volume ?",
        (Lang::En, Side::Buy) => "seller has more?",
        (Lang::En, Side::Sell) => "buyer has more?",
    }
}

pub fn instr_name(instr: Instrument, lang: Lang) -> String {
    match instr {
        Instrument::HicpZc(t) => tenor(t, lang),
        // The brokers do not call FR prices yet (M8): written as typed.
        Instrument::FrZc(_) | Instrument::FrEa(_) => instr.to_string(),
        // Brokers do not call bonds yet (M9 increment 1): said as the desk writes it.
        Instrument::Bond(b) => b.to_string(),
    }
}

impl Change {
    fn bid(&self) -> bool {
        self.side == Side::Buy
    }

    /// The side in French, when the persona says it so.
    fn french(&self, lang: Lang) -> bool {
        self.french_words && lang == Lang::Fr
    }

    fn written(&self, lang: Lang) -> String {
        match self.what {
            What::Gone => gone(self.bid(), lang).into(),
            What::New(px) => {
                let side = match (self.french(lang), self.bid()) {
                    (true, true) => "acheteur",
                    (true, false) => "vendeur",
                    (false, true) => "bid",
                    (false, false) => "offer",
                };
                format!("{side} {}", figures(px))
            }
            What::Improves(px) => moved(self.bid(), true, lang, &figures(px)),
            What::BacksOff(px) => moved(self.bid(), false, lang, &figures(px)),
        }
    }

    fn spoken(&self, lang: Lang) -> String {
        match self.what {
            What::Gone => gone(self.bid(), lang).into(),
            What::New(px) => {
                let px = price(px, lang);
                match (self.french(lang), self.bid()) {
                    (true, true) => format!("acheteur à {px}"),
                    (true, false) => format!("vendeur à {px}"),
                    (false, true) => format!("{px} bid"),
                    (false, false) => format!("{px} offer"),
                }
            }
            What::Improves(px) => moved(self.bid(), true, lang, &price(px, lang)),
            What::BacksOff(px) => moved(self.bid(), false, lang, &price(px, lang)),
        }
    }
}

fn gone(bid: bool, lang: Lang) -> &'static str {
    match (lang, bid) {
        (Lang::Fr, true) => "plus de bid",
        (Lang::Fr, false) => "plus d'offre",
        (Lang::En, true) => "bid's gone",
        (Lang::En, false) => "offer's gone",
    }
}

fn moved(bid: bool, improves: bool, lang: Lang, px: &str) -> String {
    match (lang, bid, improves) {
        (Lang::Fr, true, true) => format!("le bid s'améliore à {px}"),
        (Lang::Fr, true, false) => format!("le bid recule à {px}"),
        (Lang::Fr, false, true) => format!("l'offre s'améliore à {px}"),
        (Lang::Fr, false, false) => format!("l'offre recule à {px}"),
        (Lang::En, true, true) => format!("bid improves to {px}"),
        (Lang::En, true, false) => format!("bid backs off to {px}"),
        (Lang::En, false, true) => format!("offer improves to {px}"),
        (Lang::En, false, false) => format!("offer backs off to {px}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hear::lex::{Tok, lex};
    use crate::hear::numbers::{Level, Val, readings};
    use infl_core::Tenor;

    /// What either form tells: years, then prices and sizes in order, then the word of the side.
    type Told = (u32, Vec<Val>);

    fn calls() -> Vec<Said> {
        let mut out = Vec::new();
        let ticks = (150 * 8..260 * 8).step_by(7).map(Bp8);
        for (k, px) in ticks.enumerate() {
            let years = [1, 2, 5, 7, 10, 12, 20, 25, 30][k % 9];
            let instr = Instrument::HicpZc(Tenor::years(years).unwrap());
            let side = if k % 2 == 0 { Side::Buy } else { Side::Sell };
            let mm = [1, 10, 25, 50, 75, 100, 250][k % 7];
            let up = Bp8(px.0 + 3);
            out.push(Said::TwoWay {
                instr,
                bid: px,
                offer: up,
            });
            for what in [
                What::New(px),
                What::Improves(px),
                What::BacksOff(px),
                What::Gone,
            ] {
                let change = Change {
                    side,
                    what,
                    french_words: k % 3 == 0,
                };
                out.push(Said::Sides {
                    instr,
                    changes: vec![change],
                });
                let other = Change {
                    side: side.opposite(),
                    what: What::New(up),
                    french_words: false,
                };
                out.push(Said::Sides {
                    instr,
                    changes: vec![change, other],
                });
            }
            for levels in [vec![(px, mm)], vec![(px, mm), (up, 25)]] {
                out.push(Said::Trade {
                    instr,
                    side,
                    levels,
                });
            }
        }
        out
    }

    fn truth(s: &Said) -> Told {
        let vals = match s {
            Said::TwoWay { bid, offer, .. } => vec![Val::Px(*bid), Val::Px(*offer)],
            Said::Sides { changes, .. } => changes
                .iter()
                .filter_map(|c| match c.what {
                    What::New(px) | What::Improves(px) | What::BacksOff(px) => Some(Val::Px(px)),
                    What::Gone => None,
                })
                .collect(),
            Said::Trade { levels, .. } => {
                let each = levels.iter();
                each.flat_map(|(px, mm)| [Val::Px(*px), Val::Mm(*mm)])
                    .collect()
            }
        };
        (s.instr().tenor().n_years(), vals)
    }

    /// The tenor and the numbers of a text, `size` telling where the sizes are.
    fn read(text: &str, level: Level) -> Told {
        let toks = lex(text);
        let mut years = Vec::new();
        let mut vals = Vec::new();
        let mut run: Vec<Tok> = Vec::new();
        for t in toks.iter().chain([&Tok::Pause]) {
            match t {
                Tok::Int(_) | Tok::Dec(..) | Tok::Eighths(_) | Tok::Point => run.push(t.clone()),
                Tok::And if !run.is_empty() => run.push(t.clone()),
                other => {
                    let size =
                        matches!(other, Tok::Word(w) if w.starts_with("million") || w == "mio");
                    if !run.is_empty() {
                        vals.push(number(&run, size, level));
                        run.clear();
                    }
                    if let Tok::Years(y) = other {
                        years.push(*y);
                    }
                }
            }
        }
        assert_eq!(years.len(), 1, "{text}");
        (years[0], vals)
    }

    fn number(run: &[Tok], size: bool, level: Level) -> Val {
        if size {
            // "…at oh eight and a quarter and twenty-five": the last is the size.
            let Some(Tok::Int(n)) = run.last() else {
                panic!("{run:?}")
            };
            assert_eq!(run.len(), 1, "{run:?}");
            return Val::Mm(i64::from(*n));
        }
        // A trade is said without the big figure: « zéro huit cinq huitièmes », « dix ».
        let short = match run {
            [Tok::Int(0), Tok::Int(n), rest @ ..] | [Tok::Int(n), rest @ ..] if *n < 100 => {
                let eighths = match rest {
                    [] => Some(0),
                    [Tok::Eighths(k)] | [Tok::And, Tok::Eighths(k)] => Some(i64::from(*k)),
                    _ => None,
                };
                eighths.map(|k| Bp8(i64::from(*n) * 8 + k))
            }
            _ => None,
        };
        if let Some(px) = short {
            let mid = level.mid.unwrap();
            let h = ((mid - px.as_bp()) / 100.0).round() as i64;
            return Val::Px(Bp8(px.0 + h * 800));
        }
        let mut all = readings(run, level);
        all.retain(|r| matches!(r[..], [Val::Px(_)]));
        assert_eq!(all.len(), 1, "{run:?}");
        all[0][0]
    }

    /// The words of the direction: none is on one form only.
    fn direction(text: &str) -> Vec<&'static str> {
        let t = format!(" {} ", text.replace([',', '\'', '?'], " "));
        let has = |words: &[&str]| words.iter().any(|w| t.contains(&format!(" {w} ")));
        let mut out = Vec::new();
        for (name, words) in [
            ("lifted", &["lever", "levé", "lifted"][..]),
            ("hit", &["taper", "tapé", "hit"]),
            ("improves", &["améliore", "improves"]),
            ("backs off", &["recule", "backs"]),
            ("gone", &["plus", "gone"]),
            ("more", &["encore", "more"]),
            ("bid", &["bid"]),
            ("offer", &["offer", "offre"]),
            ("acheteur", &["acheteur", "buyer"]),
            ("vendeur", &["vendeur", "seller"]),
        ] {
            if has(words) {
                out.push(name);
            }
        }
        out
    }

    #[test]
    fn the_screen_and_the_voice_say_the_same_thing() {
        for said in calls() {
            for lang in [Lang::Fr, Lang::En] {
                let (written, spoken) = (said.written(lang), said.spoken(lang));
                let first = truth(&said).1.into_iter().find_map(|v| match v {
                    Val::Px(px) => Some(px.as_bp()),
                    Val::Mm(_) => None,
                });
                let level = Level {
                    mid: Some(first.unwrap_or(200.0)),
                    spread: false,
                };
                let both = format!("{written} | {spoken}");
                let mut told = read(&written, level);
                assert_eq!(told, truth(&said), "{both}");
                told = read(&spoken, level);
                // The voice says the size first, the screen last.
                if let Said::Trade { .. } = said {
                    told.1.chunks_mut(2).for_each(|c| c.reverse());
                }
                assert_eq!(told, truth(&said), "{both}");
                assert_eq!(direction(&written), direction(&spoken), "{both}");
            }
        }
    }

    #[test]
    fn the_screen_has_figures_and_the_voice_has_none() {
        for said in calls() {
            for lang in [Lang::Fr, Lang::En] {
                let (written, spoken) = (said.written(lang), said.spoken(lang));
                assert!(
                    !spoken.contains(|c: char| c.is_ascii_digit()) && !spoken.contains("mio"),
                    "{spoken}"
                );
                for word in ["quatre", "deux", "ninety", "two", "million"] {
                    assert!(!written.contains(word), "{written}");
                }
            }
        }
    }

    #[test]
    fn the_forms_the_user_gave() {
        let ten = Instrument::HicpZc(Tenor::years(10).unwrap());
        // 210.25 bp = 210 × 8 + 2 eighths; 211.125 = 211 × 8 + 1.
        let offer = Said::Sides {
            instr: ten,
            changes: vec![Change {
                side: Side::Sell,
                what: What::New(Bp8(1682)),
                french_words: false,
            }],
        };
        assert_eq!(offer.written(Lang::En), "10y offer 210.25");
        assert_eq!(offer.written(Lang::Fr), "10y offer 210.25");
        assert_eq!(
            offer.spoken(Lang::En),
            "ten year, two ten and a quarter offer"
        );
        let lifted = Said::Trade {
            instr: ten,
            side: Side::Buy,
            levels: vec![(Bp8(1689), 25)],
        };
        assert_eq!(
            lifted.written(Lang::En),
            "lifted 10y 211.125, 25 mio, seller has more?"
        );
        assert_eq!(
            lifted.written(Lang::Fr),
            "levé 10y 211.125, 25 mio, le vendeur a encore du volume ?"
        );
        assert_eq!(
            lifted.spoken(Lang::Fr),
            "on se fait lever sur le dix ans, on traite pour vingt-cinq millions à onze un \
             huitième, le vendeur a encore du volume ?"
        );
        assert_eq!(
            [1680, 1682, 1684, 1689].map(|t| figures(Bp8(t))),
            ["210.00", "210.25", "210.50", "211.125"]
        );
    }
}
