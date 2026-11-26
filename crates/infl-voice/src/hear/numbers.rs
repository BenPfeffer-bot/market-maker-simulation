//! What a run of numbers can mean: every reading of it as prices and sizes.
//!
//! "two ten twenty-five" is 210 for 25, or 210.25: both readings are given, and it is asked
//! again unless the rest of the phrase leaves one. The desk's ways of saying a price are in
//! `words` (the figure, then the eighth); a trader also says it in decimals ("two ten point two
//! five", « deux cent dix virgule vingt-cinq ») or without the big figure once the price has a
//! fraction ("ten and a quarter"), which the market of the moment completes.

use infl_core::Bp8;

use super::lex::Tok;

/// A price this far from the mid is another one, misheard, if a nearer reading exists, bp.
pub const PLAUSIBLE_BP: f64 = 50.0;
/// A price said without its big figure is this near the market, or it is not one, bp.
pub const SHORT_BP: f64 = 10.0;
/// The most a run is read into.
const MAX_READINGS: usize = 200;

/// Where the market is, to complete or to choose a price.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Level {
    /// bp.
    pub mid: Option<f64>,
    /// On a spread, whose price is said as a plain number of bp.
    pub spread: bool,
}

impl Level {
    fn plausible(&self, px: Bp8) -> bool {
        self.mid
            .is_some_and(|m| (px.as_bp() - m).abs() <= PLAUSIBLE_BP)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Val {
    Px(Bp8),
    /// A size.
    Mm(i64),
}

/// Every reading of `run` as prices and sizes, in the order they are said. If some hold only
/// plausible prices, only those.
pub fn readings(run: &[Tok], level: Level) -> Vec<Vec<Val>> {
    let mut out = Vec::new();
    go(run, level, &mut Vec::new(), &mut out);
    let near = |r: &Vec<Val>| {
        r.iter().all(|v| match v {
            Val::Px(px) => level.plausible(*px),
            Val::Mm(_) => true,
        })
    };
    let priced = |r: &Vec<Val>| r.iter().any(|v| matches!(v, Val::Px(_)));
    if out.iter().any(|r| priced(r) && near(r)) {
        out.retain(near);
    }
    let mut unique: Vec<Vec<Val>> = Vec::new();
    for r in out {
        if !unique.contains(&r) {
            unique.push(r);
        }
    }
    unique
}

fn go(run: &[Tok], level: Level, sofar: &mut Vec<Val>, out: &mut Vec<Vec<Val>>) {
    if out.len() >= MAX_READINGS {
        return;
    }
    let Some(first) = run.first() else {
        out.push(sofar.clone());
        return;
    };
    // « deux dix et deux dix et demi »: between two prices.
    if matches!(first, Tok::And) && !sofar.is_empty() {
        go(&run[1..], level, sofar, out);
        return;
    }
    // A digit in front of other numbers is the figure of a price ("two ten"), not a size.
    if let Tok::Int(n) = first
        && (*n > 9 || *n > 0 && run.len() == 1)
    {
        sofar.push(Val::Mm(i64::from(*n)));
        go(&run[1..], level, sofar, out);
        sofar.pop();
    }
    for (px, used) in prices(run, level) {
        sofar.push(Val::Px(px));
        go(&run[used..], level, sofar, out);
        sofar.pop();
    }
}

/// The prices that start `run`, and how many pieces each takes.
fn prices(run: &[Tok], level: Level) -> Vec<(Bp8, usize)> {
    let minus = usize::from(run.first() == Some(&Tok::Minus));
    let run = &run[minus..];
    let mut out = Vec::new();
    for base in bases(run, level) {
        let mut add = |eighths: i64, used: usize, whole: bool| {
            // A price without its figure is only told from a size by its fraction.
            if base.short && !whole {
                return;
            }
            let px = Bp8(base.bp * Bp8::PER_BP + base.eighths + eighths);
            let px = match (base.short, level.mid) {
                (false, _) => px,
                (true, Some(mid)) => with_figure(px, mid),
                (true, None) => return,
            };
            let far = |mid: f64| (px.as_bp() - mid).abs() > SHORT_BP;
            if base.short && level.mid.is_none_or(far) {
                return;
            }
            let px = if minus == 1 { Bp8(-px.0) } else { px };
            out.push((px, minus + used));
        };
        add(0, base.used, false);
        let after = &run[base.used..];
        // Already has its decimals.
        if base.fraction {
            continue;
        }
        match after {
            [Tok::And, Tok::Eighths(k), ..] => add(i64::from(*k), base.used + 2, true),
            [Tok::Eighths(k), ..] => add(i64::from(*k), base.used + 1, true),
            [Tok::Point, rest @ ..] => {
                for (text, n) in decimals(rest) {
                    if let Some(k) = eighths_of(&text) {
                        add(k, base.used + 1 + n, true);
                    }
                }
            }
            // "two ten twenty-five".
            [Tok::Int(n @ 25..=875), ..] if !base.short && !level.spread => {
                if let Some(k) = eighths_of(&n.to_string()) {
                    add(k, base.used + 1, true);
                }
            }
            _ => {}
        }
    }
    out
}

/// The whole part of a price.
struct Base {
    bp: i64,
    eighths: i64,
    used: usize,
    /// Without the big figure.
    short: bool,
    /// With its decimals.
    fraction: bool,
}

fn bases(run: &[Tok], level: Level) -> Vec<Base> {
    let whole = |bp: u32, used| Base {
        bp: i64::from(bp),
        eighths: 0,
        used,
        short: false,
        fraction: false,
    };
    let mut out = Vec::new();
    match run {
        [Tok::Dec(i, d), ..] => {
            if let Some(k) = eighths_of(d) {
                out.push(Base {
                    eighths: k,
                    fraction: true,
                    ..whole(*i, 1)
                });
            }
            // "2.10" for 210.
            if !level.spread && (1..=9).contains(i) && d.len() == 2 {
                let bp = d.parse().unwrap_or(0);
                out.push(whole(i * 100 + bp, 1));
            }
        }
        [Tok::Int(n), rest @ ..] => {
            if level.spread {
                out.push(whole(*n, 1));
                return out;
            }
            if (100..=999).contains(n) {
                out.push(whole(*n, 1));
            }
            // Below a figure, where the market is there too.
            let there = level.mid.is_some_and(|m| m < 100.0 + PLAUSIBLE_BP);
            if (1..100).contains(n) && there && level.plausible(Bp8(i64::from(*n) * 8)) {
                out.push(whole(*n, 1));
            }
            if (1..100).contains(n) {
                out.push(Base {
                    short: true,
                    ..whole(*n, 1)
                });
            }
            if *n <= 9 {
                match rest {
                    [Tok::Int(0), Tok::Int(u @ 0..=9), ..] => out.push(whole(n * 100 + u, 3)),
                    [Tok::Int(m @ 10..=99), ..] => out.push(whole(n * 100 + m, 2)),
                    _ => {}
                }
            }
        }
        _ => {}
    }
    out
}

/// `px`, said without its big figure, with the one that brings it nearest to `mid`.
fn with_figure(px: Bp8, mid: f64) -> Bp8 {
    let figure = |h: i64| Bp8(px.0 + h * 100 * Bp8::PER_BP);
    let off = |p: &Bp8| (p.as_bp() - mid).abs();
    (-2..=20)
        .map(figure)
        .min_by(|a, b| off(a).total_cmp(&off(b)))
        .unwrap_or(px)
}

/// Decimals after "point": figure by figure ("two five"), or one number ("twenty-five").
fn decimals(rest: &[Tok]) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    if let [Tok::Int(n @ 10..=999), ..] = rest {
        out.push((n.to_string(), 1));
    }
    let mut text = String::new();
    for (i, t) in rest.iter().take(3).enumerate() {
        match t {
            Tok::Int(d @ 0..=9) => text.push_str(&d.to_string()),
            _ => break,
        }
        out.push((text.clone(), i + 1));
    }
    out
}

/// Eighths in a decimal part, if it is a whole number of them.
fn eighths_of(decimals: &str) -> Option<i64> {
    if decimals.is_empty() || decimals.len() > 3 {
        return None;
    }
    let n: i64 = decimals.parse().ok()?;
    let thousandths = n * 10_i64.pow(3 - decimals.len() as u32);
    (thousandths % 125 == 0).then_some(thousandths / 125)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Lang;
    use crate::hear::lex::lex;
    use crate::words::{price, price_short};

    fn at(mid: f64) -> Level {
        Level {
            mid: Some(mid),
            spread: false,
        }
    }
    /// 210 bp + eighths.
    fn px(bp: i64, eighths: i64) -> Val {
        Val::Px(Bp8(bp * 8 + eighths))
    }
    fn read(text: &str, level: Level) -> Vec<Vec<Val>> {
        readings(&lex(text), level)
    }
    /// The readings as a single price.
    fn single(text: &str, level: Level) -> Vec<Val> {
        let all = read(text, level).into_iter();
        all.filter(|r| r.len() == 1 && matches!(r[0], Val::Px(_)))
            .map(|r| r[0])
            .collect()
    }

    #[test]
    fn every_price_the_broker_can_say_is_read_back() {
        for lang in [Lang::Fr, Lang::En] {
            for ticks in 150 * 8..260 * 8 {
                let p = Bp8(ticks);
                let said = price(p, lang);
                let level = at(p.as_bp() + 7.0);
                assert_eq!(single(&said, level), [Val::Px(p)], "{said}");
            }
        }
    }

    #[test]
    fn a_price_without_its_figure_is_the_nearest_to_the_market() {
        for lang in [Lang::Fr, Lang::En] {
            for ticks in (150 * 8..260 * 8).filter(|t| t % 8 != 0) {
                let p = Bp8(ticks);
                let said = price_short(p, lang);
                // « zéro huit cinq huitièmes » is read by the squawk's reader, not by a trader's.
                if p.as_bp() % 100.0 < 10.0 {
                    continue;
                }
                let level = at(p.as_bp() - 9.0);
                assert_eq!(single(&said, level), [Val::Px(p)], "{said}");
            }
        }
        // Without a fraction it could be a size.
        assert!(single("ten", at(210.0)).is_empty());
        // Nor far from the market: "21 and a half" is what is heard of "two eleven and a half".
        assert!(single("21 and a half", at(210.0)).is_empty());
        // Nor without a market.
        assert!(single("ten and a quarter", Level::default()).is_empty());
    }

    #[test]
    fn the_ways_of_saying_210_25() {
        for text in [
            "two ten and a quarter",
            "two ten a quarter",
            "deux dix et quart",
            "deux cent dix et quart",
            "two hundred and ten and a quarter",
            "two hundred ten point two five",
            "deux cent dix virgule vingt-cinq",
            "two ten point twenty-five",
            "two ten twenty-five",
            "210.25",
            "210,25",
            "210 1/4",
            "2:10 1/4",
            "2.10 and a quarter",
            "ten and a quarter",
        ] {
            assert_eq!(single(text, at(211.0)), [px(210, 2)], "{text}");
        }
        assert_eq!(
            single("two ten point one two five", at(211.0)),
            [px(210, 1)]
        );
        assert_eq!(
            single("deux cent dix virgule cent vingt-cinq", at(211.0)),
            [px(210, 1)]
        );
        // Off the grid of eighths.
        assert!(single("210.3", at(211.0)).is_empty());
    }

    #[test]
    fn what_can_be_two_things_is_both() {
        let mut all = read("two ten twenty-five", at(211.0));
        all.retain(|r| r.iter().any(|v| matches!(v, Val::Px(_))));
        all.retain(|r| r.iter().filter(|v| matches!(v, Val::Mm(_))).count() <= 1);
        assert_eq!(
            all,
            [vec![px(210, 0), Val::Mm(25)], vec![px(210, 2)]],
            "210 for 25, or 210.25"
        );
        // With its fraction, what follows is a size.
        let all = read("two ten and a quarter twenty-five", at(211.0));
        assert!(all.contains(&vec![px(210, 2), Val::Mm(25)]));
        assert!(!all.contains(&vec![px(210, 2)]));
    }

    #[test]
    fn the_market_chooses_between_a_price_and_its_look_alike() {
        // 2.50 bp is on the grid, but nobody is there.
        assert_eq!(single("2.50", at(248.0)), [px(250, 0)]);
        // Nobody knows where the market is: both.
        assert_eq!(single("2.50", Level::default()).len(), 2);
        let spread = Level {
            mid: Some(8.0),
            spread: true,
        };
        assert_eq!(single("8.5", spread), [px(8, 4)]);
        assert_eq!(single("eight and a half", spread), [px(8, 4)]);
        assert_eq!(single("minus one and a quarter", spread), [px(-1, -2)]);
    }
}
