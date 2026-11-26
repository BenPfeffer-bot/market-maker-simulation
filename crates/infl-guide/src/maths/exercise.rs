//! Exercises drawn from a seed: the same seed and number give the same one.

use std::collections::BTreeMap;

use infl_core::rng::stream_seed;
use infl_core::{Side, Tenor};
use infl_implied::{Product, long_from_forward};

use super::{MathsText, Theme, bp, fill};
use crate::content::amount;

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Number {
        value: f64,
        /// How far off is still right.
        within: f64,
        unit: &'static str,
        decimals: usize,
    },
    Choice {
        options: Vec<String>,
        right: usize,
    },
}

/// A question with its check, a hint and the worked solution.
#[derive(Clone, Debug, PartialEq)]
pub struct Exercise {
    pub theme: Theme,
    pub question: String,
    pub answer: Answer,
    pub hint: String,
    pub solution: String,
    /// What is shown, name and `bid/offer`, when the question is about prices.
    pub quotes: Vec<(String, String)>,
    /// The price asked for: its product and side, bid or offer.
    pub asked: Option<(String, Side)>,
    /// Of a side question: the player sells the spread (hits a bid), and the leg asked for.
    pub sides: Option<(bool, Tenor)>,
    /// Of a forward question: the two outrights, and the forward if it is given.
    pub curve: Option<(Tenor, f64, Tenor, f64)>,
    pub forward: Option<f64>,
}

impl Exercise {
    /// The exercise number `n` of a theme under `seed`.
    pub fn draw(theme: Theme, seed: u64, n: u32, text: &MathsText) -> Self {
        let mut d = Draw(stream_seed(seed, &format!("maths/{}/{n}", theme.id())));
        match theme {
            Theme::Zc => zc(&mut d, text),
            Theme::Dv01 => dv01(&mut d, text),
            Theme::Spread => spread(&mut d, text),
            Theme::Sides => sides(&mut d, text),
            Theme::Fly => fly(&mut d, text),
            Theme::Forward => forward(&mut d, text),
            Theme::Implied => implied(&mut d, text),
            Theme::Legging => legging(&mut d, text),
            Theme::Carry => carry(&mut d, text),
            Theme::Bonds => bonds(&mut d, text),
            Theme::Breakeven => breakeven(&mut d, text),
            Theme::Bfly => bfly(&mut d, text),
        }
    }

    /// The answer as it is written.
    pub fn shown(&self) -> String {
        match &self.answer {
            Answer::Number {
                value,
                unit,
                decimals,
                ..
            } => written(*value, unit, *decimals),
            Answer::Choice { options, right } => options[*right].clone(),
        }
    }

    /// Whether what was typed is right, or `None` if it cannot be read. A decimal comma, spaces
    /// and a unit are fine.
    pub fn check(&self, typed: &str) -> Option<bool> {
        match &self.answer {
            Answer::Number { value, within, .. } => {
                let x = number(typed)?;
                Some((x - value).abs() <= *within + 1e-9)
            }
            Answer::Choice { options, right } => {
                let at = options
                    .iter()
                    .position(|o| o.eq_ignore_ascii_case(typed.trim()))?;
                Some(at == *right)
            }
        }
    }
}

fn number(typed: &str) -> Option<f64> {
    let mut text: String = typed
        .trim()
        .to_lowercase()
        .replace('−', "-")
        .replace(',', ".")
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{a0}' && *c != '\u{202f}')
        .collect();
    for unit in ["bp", "%", "mm", "eur", "€", "m"] {
        if let Some(rest) = text.strip_suffix(unit) {
            text = rest.to_owned();
            break;
        }
    }
    let x: f64 = text.strip_prefix('+').unwrap_or(&text).parse().ok()?;
    x.is_finite().then_some(x)
}

fn written(value: f64, unit: &str, decimals: usize) -> String {
    if unit == "EUR" {
        amount(value)
    } else {
        format!("{value:.decimals$}")
    }
}

/// Numbers of an exercise, one after the other.
struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 = stream_seed(self.0, "draw");
        self.0
    }

    /// From `low` to `high`, both included.
    fn int(&mut self, low: u64, high: u64) -> u64 {
        low + self.next() % (high - low + 1)
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.int(0, from.len() as u64 - 1) as usize]
    }

    /// On the eighths, from `low` to `high` bp.
    fn eighth(&mut self, low: u64, high: u64) -> f64 {
        self.int(low * 8, high * 8) as f64 / 8.0
    }

    fn flip(&mut self) -> bool {
        self.int(0, 1) == 1
    }
}

type Vars = BTreeMap<String, String>;

fn vars(pairs: &[(&str, String)]) -> Vars {
    let of = pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()));
    of.collect()
}

fn make(theme: Theme, text: &MathsText, key: &str, vars: &Vars, answer: Answer) -> Exercise {
    let t = text.template(key);
    let mut out = Exercise {
        theme,
        question: fill(&t.question, vars),
        answer,
        hint: fill(&t.hint, vars),
        solution: String::new(),
        quotes: Vec::new(),
        asked: None,
        sides: None,
        curve: None,
        forward: None,
    };
    let mut vars = vars.clone();
    vars.insert("answer".into(), out.shown());
    out.solution = fill(&t.solution, &vars);
    out
}

fn number_answer(value: f64, within: f64, unit: &'static str, decimals: usize) -> Answer {
    Answer::Number {
        value,
        within,
        unit,
        decimals,
    }
}

fn years(n: u32) -> Tenor {
    Tenor::years(n).unwrap_or(Tenor::years(1).expect("one year"))
}

/// EUR/bp per million, synthetic.
fn base_pv01(n: u32) -> u64 {
    match n {
        2 => 195,
        5 => 480,
        10 => 920,
        20 => 1_700,
        _ => 2_430,
    }
}

fn pv01(d: &mut Draw, n: u32) -> f64 {
    (base_pv01(n) / 5 * 5 + 5 * d.int(0, 6)) as f64
}

const PAIRS: [(u32, u32); 4] = [(2, 5), (5, 10), (10, 30), (2, 10)];

fn name(short: u32, long: u32) -> String {
    format!("{short}s{long}s")
}

fn zc(d: &mut Draw, text: &MathsText) -> Exercise {
    let n = d.pick(&[2, 5, 10, 15, 20, 30]);
    let z = d.eighth(150, 260);
    let value = ((1.0 + z / 10_000.0).powi(n) - 1.0) * 100.0;
    let v = vars(&[
        ("tenor", format!("{n}y")),
        ("n", n.to_string()),
        ("z", bp(z)),
    ]);
    make(
        Theme::Zc,
        text,
        "zc.0",
        &v,
        number_answer(value, 0.15, "%", 1),
    )
}

fn dv01(d: &mut Draw, text: &MathsText) -> Exercise {
    if d.flip() {
        let (short, long) = d.pick(&PAIRS);
        let (pv_short, pv_long) = (pv01(d, short), pv01(d, long));
        let mm = 5 * d.int(2, 20);
        let value = (mm as f64 * pv_long / pv_short).round();
        let v = vars(&[
            ("mm", mm.to_string()),
            ("long", format!("{long}y")),
            ("short", format!("{short}y")),
            ("pvlong", amount(pv_long)),
            ("pvshort", amount(pv_short)),
        ]);
        let answer = number_answer(value, 1.0, "mm", 0);
        return make(Theme::Dv01, text, "dv01.0", &v, answer);
    }
    let n = d.pick(&[2, 5, 10, 30]);
    let pv = pv01(d, n);
    let mm = 5 * d.int(2, 20);
    let move_bp = d.eighth(1, 12);
    let value = -(mm as f64) * pv * move_bp;
    let v = vars(&[
        ("mm", mm.to_string()),
        ("tenor", format!("{n}y")),
        ("pv", amount(pv)),
        ("bp", bp(move_bp)),
    ]);
    let answer = number_answer(value, (value.abs() * 0.01).max(50.0), "EUR", 0);
    make(Theme::Dv01, text, "dv01.1", &v, answer)
}

fn spread(d: &mut Draw, text: &MathsText) -> Exercise {
    let (short, long) = d.pick(&PAIRS);
    let a = d.eighth(185, 225);
    let b = a + d.int(0, 160) as f64 / 8.0 - 4.0;
    let s = b - a;
    let v = vars(&[
        ("short", format!("{short}y")),
        ("long", format!("{long}y")),
        ("name", name(short, long)),
        ("a", bp(a)),
        ("b", bp(b)),
        ("s", bp(s)),
    ]);
    if d.flip() {
        let answer = number_answer(s, 0.01, "bp", 3);
        make(Theme::Spread, text, "spread.0", &v, answer)
    } else {
        let answer = number_answer(b, 0.01, "bp", 3);
        make(Theme::Spread, text, "spread.1", &v, answer)
    }
}

fn sides(d: &mut Draw, text: &MathsText) -> Exercise {
    let (short, long) = d.pick(&PAIRS);
    let hits = d.flip();
    let on_long = d.flip();
    // Selling the spread sells the long leg and buys the short one.
    let buys = on_long != hits;
    let leg = if on_long { long } else { short };
    let s = d.eighth(3, 20);
    let v = vars(&[
        ("name", name(short, long)),
        ("s", bp(s)),
        ("side", if hits { "bid" } else { "offer" }.into()),
        ("act", if hits { "tapes" } else { "lèves" }.into()),
        ("deals", if hits { "vends" } else { "achètes" }.into()),
        ("tenor", format!("{leg}y")),
    ]);
    let options = vec!["tu l'achètes".to_owned(), "tu le vends".to_owned()];
    let answer = Answer::Choice {
        options,
        right: usize::from(!buys),
    };
    let mut e = make(Theme::Sides, text, "sides.0", &v, answer);
    e.sides = Some((hits, years(leg)));
    e.quotes = vec![(name(short, long), bp(s))];
    e
}

fn fly(d: &mut Draw, text: &MathsText) -> Exercise {
    let (a, b, c) = d.pick(&[(2, 5, 10), (5, 10, 30), (10, 20, 30)]);
    let named = format!("{a}s{b}s{c}s");
    if d.flip() {
        let za = d.eighth(195, 210);
        let zb = d.eighth(200, 220);
        let zc = d.eighth(205, 230);
        let v = vars(&[
            ("a", format!("{a}y")),
            ("b", format!("{b}y")),
            ("c", format!("{c}y")),
            ("za", bp(za)),
            ("zb", bp(zb)),
            ("zc", bp(zc)),
            ("name", named),
        ]);
        let answer = number_answer(2.0 * zb - za - zc, 0.01, "bp", 3);
        return make(Theme::Fly, text, "fly.0", &v, answer);
    }
    let wing = if d.flip() { a } else { c };
    let (pv_b, pv_w) = (pv01(d, b), pv01(d, wing));
    let mm = 5 * d.int(3, 20);
    let value = (mm as f64 * pv_b / 2.0 / pv_w).round().max(1.0);
    let v = vars(&[
        ("mm", mm.to_string()),
        ("name", named),
        ("wing", format!("{wing}y")),
        ("pvb", amount(pv_b)),
        ("pvwing", amount(pv_w)),
    ]);
    let answer = number_answer(value, 1.0, "mm", 0);
    make(Theme::Fly, text, "fly.1", &v, answer)
}

fn forward(d: &mut Draw, text: &MathsText) -> Exercise {
    let (na, nb) = d.pick(&[(5, 10), (10, 20), (10, 30), (5, 30)]);
    let (a, b) = (years(na), years(nb));
    let za = d.eighth(195, 225);
    let product = Product::Forward { start: a, end: b };
    if d.flip() {
        let zb = za + d.int(0, 200) as f64 / 8.0 - 5.0;
        let value = product
            .level(|t| Some(if t == a { za } else { zb }))
            .unwrap_or(0.0);
        let v = vars(&[
            ("a", a.to_string()),
            ("b", b.to_string()),
            ("na", na.to_string()),
            ("nb", nb.to_string()),
            ("years", (nb - na).to_string()),
            ("za", bp(za)),
            ("zb", bp(zb)),
            ("name", product.to_string()),
        ]);
        let mut e = make(
            Theme::Forward,
            text,
            "forward.0",
            &v,
            number_answer(value, 0.5, "bp", 3),
        );
        e.curve = Some((a, za, b, zb));
        e
    } else {
        let f = d.eighth(185, 265);
        let value = long_from_forward(a, za, b, f).unwrap_or(0.0);
        let v = vars(&[
            ("a", a.to_string()),
            ("b", b.to_string()),
            ("za", bp(za)),
            ("f", bp(f)),
            ("name", product.to_string()),
        ]);
        let mut e = make(
            Theme::Forward,
            text,
            "forward.1",
            &v,
            number_answer(value, 0.5, "bp", 3),
        );
        e.curve = Some((a, za, b, value));
        e.forward = Some(f);
        e
    }
}

fn implied(d: &mut Draw, text: &MathsText) -> Exercise {
    let (short, long) = d.pick(&PAIRS);
    let a = d.eighth(195, 215);
    let s = d.eighth(5, 20);
    // Half-widths of one to eight eighths.
    let (wa, ws, wl) = (
        d.int(2, 8) as f64 / 8.0,
        d.int(2, 8) as f64 / 8.0,
        d.int(2, 8) as f64 / 8.0,
    );
    let (bid_a, offer_a) = (a - wa, a + wa);
    let (bid_s, offer_s) = (s - ws, s + ws);
    let l = a + s;
    let (bid_l, offer_l) = (l - wl, l + wl);
    let (short_name, long_name, spread_name) =
        (format!("{short}y"), format!("{long}y"), name(short, long));
    let two = |bid: f64, offer: f64| format!("{}/{}", bp(bid), bp(offer));
    let kind = d.int(0, 5);
    let side = if kind.is_multiple_of(2) {
        Side::Buy
    } else {
        Side::Sell
    };
    let (target, quotes, value, work) = match kind {
        0 | 1 => {
            let (x, y) = if kind == 0 {
                (bid_s, bid_a)
            } else {
                (offer_s, offer_a)
            };
            let quotes = vec![
                (spread_name.clone(), two(bid_s, offer_s)),
                (short_name.clone(), two(bid_a, offer_a)),
            ];
            (long_name, quotes, x + y, format!("{} + {}", bp(x), bp(y)))
        }
        2 | 3 => {
            let (x, y) = if kind == 2 {
                (bid_l, offer_s)
            } else {
                (offer_l, bid_s)
            };
            let quotes = vec![
                (spread_name.clone(), two(bid_s, offer_s)),
                (long_name.clone(), two(bid_l, offer_l)),
            ];
            (short_name, quotes, x - y, format!("{} − {}", bp(x), bp(y)))
        }
        _ => {
            let (x, y) = if kind == 4 {
                (bid_l, offer_a)
            } else {
                (offer_l, bid_a)
            };
            let quotes = vec![
                (short_name.clone(), two(bid_a, offer_a)),
                (long_name.clone(), two(bid_l, offer_l)),
            ];
            (spread_name, quotes, x - y, format!("{} − {}", bp(x), bp(y)))
        }
    };
    let shown: Vec<String> = quotes.iter().map(|(n, q)| format!("{n} {q}")).collect();
    let v = vars(&[
        ("quotes", shown.join(" ; ")),
        ("target", target.clone()),
        (
            "side",
            if side == Side::Buy {
                "le bid"
            } else {
                "l'offer"
            }
            .into(),
        ),
        ("work", work),
    ]);
    let answer = number_answer(value, 0.01, "bp", 3);
    let mut e = make(Theme::Implied, text, "implied.0", &v, answer);
    e.quotes = quotes;
    e.asked = Some((target, side));
    e
}

fn legging(d: &mut Draw, text: &MathsText) -> Exercise {
    let p = d.eighth(215, 235);
    let s = d.eighth(8, 20);
    let v = vars(&[
        ("act", if d.flip() { "achètes" } else { "vends" }.into()),
        ("mm", (5 * d.int(2, 10)).to_string()),
        ("p", bp(p)),
        ("s", bp(s)),
    ]);
    let answer = number_answer(p - s, 0.01, "bp", 3);
    make(Theme::Legging, text, "legging.0", &v, answer)
}

fn carry(d: &mut Draw, text: &MathsText) -> Exercise {
    let z10 = d.eighth(195, 225);
    let z9 = z10 + d.int(0, 48) as f64 / 8.0 - 3.0;
    let i = d.eighth(120, 260);
    let v = vars(&[("z10", bp(z10)), ("z9", bp(z9)), ("i", bp(i))]);
    let value = (i - z10) + 9.0 * (z9 - z10);
    let answer = number_answer(value, 0.5, "bp", 3);
    make(Theme::Carry, text, "carry.0", &v, answer)
}

/// Hundredths, from `low` to `high`.
fn hundredth(d: &mut Draw, low: u64, high: u64) -> f64 {
    d.int(low * 100, high * 100) as f64 / 100.0
}

fn bonds(d: &mut Draw, text: &MathsText) -> Exercise {
    let base = d.int(100_000, 112_000) as f64 / 1_000.0;
    let ratio = 1.0 + d.int(2_000, 30_000) as f64 / 100_000.0;
    let reference = (base * ratio * 1e5).round() / 1e5;
    if d.flip() {
        let value = (reference / base * 1e5).round() / 1e5;
        let v = vars(&[
            ("base", format!("{base:.3}")),
            ("reference", format!("{reference:.5}")),
        ]);
        return make(
            Theme::Bonds,
            text,
            "bonds.0",
            &v,
            number_answer(value, 0.0005, "", 5),
        );
    }
    let clean = hundredth(d, 85, 110);
    let accrued = d.int(0, 1_500) as f64 / 1_000.0;
    let value = (clean + accrued) * ratio;
    let v = vars(&[
        ("clean", format!("{clean:.2}")),
        ("accrued", format!("{accrued:.3}")),
        ("ratio", format!("{ratio:.5}")),
    ]);
    let answer = number_answer(value, 0.01, "", 3);
    make(Theme::Bonds, text, "bonds.1", &v, answer)
}

fn breakeven(d: &mut Draw, text: &MathsText) -> Exercise {
    let nominal = d.int(2_000, 3_800) as f64 / 1_000.0;
    let real = nominal - d.int(1_200, 2_400) as f64 / 1_000.0;
    let cash_be = (nominal - real) * 100.0;
    if d.flip() {
        let v = vars(&[
            ("nominal", format!("{nominal:.3}")),
            ("real", format!("{real:.3}")),
        ]);
        let answer = number_answer(cash_be, 0.05, "bp", 1);
        return make(Theme::Breakeven, text, "breakeven.0", &v, answer);
    }
    let swap = cash_be + d.int(0, 400) as f64 / 10.0 - 5.0;
    let v = vars(&[
        ("nominal", format!("{nominal:.3}")),
        ("real", format!("{real:.3}")),
        ("swap", format!("{swap:.1}")),
    ]);
    let answer = number_answer(swap - cash_be, 0.1, "bp", 1);
    make(Theme::Breakeven, text, "breakeven.1", &v, answer)
}

fn bfly(d: &mut Draw, text: &MathsText) -> Exercise {
    if d.flip() {
        let short = d.int(1_700, 2_200) as f64 / 10.0;
        let belly = d.int(1_700, 2_200) as f64 / 10.0;
        let long = d.int(1_700, 2_200) as f64 / 10.0;
        let v = vars(&[
            ("short", format!("{short:.1}")),
            ("belly", format!("{belly:.1}")),
            ("long", format!("{long:.1}")),
        ]);
        let answer = number_answer(2.0 * belly - short - long, 0.05, "bp", 1);
        return make(Theme::Bfly, text, "bfly.0", &v, answer);
    }
    let mm = 5 * d.int(2, 20);
    let belly = (50 * d.int(16, 30)) as f64;
    let wing = (50 * d.pick(&[10, 12, 14, 36, 40, 46])) as f64;
    let value = (mm as f64 * belly / 2.0 / wing).round().max(1.0);
    let v = vars(&[
        ("mm", mm.to_string()),
        ("dvbelly", amount(belly)),
        ("dvwing", amount(wing)),
    ]);
    let answer = number_answer(value, 1.0, "mm", 0);
    make(Theme::Bfly, text, "bfly.1", &v, answer)
}
