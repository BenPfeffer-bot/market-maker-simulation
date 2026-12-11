//! Exercises drawn from a seed: the same seed and number give the same one.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use chrono::{Datelike, NaiveDate};
use infl_core::bond::{BondTerms, Indexation, Issuer, LinkerIndex};
use infl_core::rng::stream_seed;
use infl_core::{Bp8, BusinessDayConvention, Side, Target, Tenor, YearMonth};
use infl_curves::reference::{daily_reference, reference_months, round_reference};
use infl_curves::releases::hicp_final_release;
use infl_curves::{FixingSeries, InflationCurve, Seasonality};
use infl_implied::{Product, long_from_forward};
use infl_pricing::asw::iota;
use infl_pricing::bond::{Cashflows, settlement};
use infl_pricing::breakeven::fisher_breakeven;
use infl_pricing::linker::project;
use infl_pricing::{Direction, Zcis};

use super::linkers::SETUP;
use super::numbers::{MONTHS, date_name, month_name, of_month, published};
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
            Theme::Real => real(&mut d, text),
            Theme::Index => index(&mut d, text),
            Theme::Lag => lag(&mut d, text),
            Theme::Seasonality => seasonality(&mut d, text),
            Theme::Release => release(&mut d, text),
            Theme::Zc => zc(&mut d, text),
            Theme::Dv01 => dv01(&mut d, text),
            Theme::Spread => spread(&mut d, text),
            Theme::Sides => sides(&mut d, text),
            Theme::Fly => fly(&mut d, text),
            Theme::Forward => forward(&mut d, text),
            Theme::Implied => implied(&mut d, text),
            Theme::Legging => legging(&mut d, text),
            Theme::Carry => carry(&mut d, text),
            Theme::Issuers => issuers(&mut d, text),
            Theme::Bonds => bonds(&mut d, text),
            Theme::Floor => floor(&mut d, text),
            Theme::RealYield => real_yield(&mut d, text),
            Theme::Forecast => forecast(&mut d, text),
            Theme::Square => square(&mut d, text),
            Theme::Breakeven => breakeven(&mut d, text),
            Theme::ZeroPar => zero_par(&mut d, text),
            Theme::Beta => beta(&mut d, text),
            Theme::Hedge => hedge(&mut d, text),
            Theme::LinkerCarry => linker_carry(&mut d, text),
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

/// A month from January 2024 to December 2027.
fn some_month(d: &mut Draw) -> YearMonth {
    let first = YearMonth::new(2024, 1).expect("a month");
    first.add_months(d.int(0, 47) as i32)
}

fn real(d: &mut Draw, text: &MathsText) -> Exercise {
    let nominal = d.int(1_500, 4_500) as f64 / 1_000.0;
    let real = nominal - d.int(1_000, 3_000) as f64 / 1_000.0;
    let value = fisher_breakeven(nominal / 100.0, real / 100.0) * 10_000.0;
    let v = vars(&[
        ("nominal", format!("{nominal:.3}")),
        ("real", format!("{real:.3}")),
    ]);
    make(
        Theme::Real,
        text,
        "real.0",
        &v,
        number_answer(value, 0.05, "bp", 1),
    )
}

fn real_yield(d: &mut Draw, text: &MathsText) -> Exercise {
    // A real zero-coupon bought on an anniversary: n whole years of discounting.
    let n = d.int(2, 15) as i32;
    let y = (d.int(0, 300) as f64 - 50.0) / 100.0;
    let settle = some_month(d).first_day();
    let maturity = YearMonth::of(settle).add_months(12 * n).first_day();
    let terms = BondTerms {
        code: "EX".into(),
        isin: String::new(),
        issuer: Issuer::France,
        coupon: 0.0,
        maturity,
        frequency: 1,
        indexation: None,
    };
    let flows = Cashflows::new(&terms, settle).expect("before maturity");
    let value = flows.dirty(y / 100.0);
    let v = vars(&[("n", n.to_string()), ("y", format!("{y:.2}"))]);
    make(
        Theme::RealYield,
        text,
        "real-yield.0",
        &v,
        number_answer(value, 0.01, "", 3),
    )
}

fn forecast(d: &mut Draw, text: &MathsText) -> Exercise {
    let be = d.eighth(120, 260);
    // What each premium does to the breakeven against expected inflation.
    let (key, up) = d.pick(&[
        ("forecast.0", true),
        ("forecast.1", false),
        ("forecast.2", false),
    ]);
    let options = vec!["il monte".to_owned(), "il baisse".to_owned()];
    let v = vars(&[("be", bp(be))]);
    let answer = Answer::Choice {
        options,
        right: usize::from(!up),
    };
    make(Theme::Forecast, text, key, &v, answer)
}

fn index(d: &mut Draw, text: &MathsText) -> Exercise {
    let month = some_month(d);
    let before = d.int(10_000, 13_500) as f64 / 100.0;
    let now = (before * (1.0 + d.int(0, 600) as f64 / 10_000.0) * 100.0).round() / 100.0;
    let value = (now / before - 1.0) * 100.0;
    let v = vars(&[
        ("before", format!("{before:.2}")),
        ("now", format!("{now:.2}")),
        ("month", month_name(month)),
        ("month_before", month_name(month.add_months(-12))),
    ]);
    make(
        Theme::Index,
        text,
        "index.0",
        &v,
        number_answer(value, 0.01, "%", 2),
    )
}

fn lag(d: &mut Draw, text: &MathsText) -> Exercise {
    let month = some_month(d);
    let days = (month.add_months(1).first_day() - month.first_day()).num_days() as u64;
    let date = month.first_day() + chrono::Days::new(d.int(1, days - 1));
    if d.flip() {
        let (first, second, weight) = reference_months(date);
        let i1 = d.int(11_000, 13_500) as f64 / 100.0;
        let i2 = i1 + (d.int(0, 200) as f64 - 80.0) / 100.0;
        let fixings = FixingSeries::from_pairs([(first, i1), (second, i2)]);
        let value = daily_reference(&published(fixings), date).expect("both months published");
        let v = vars(&[
            ("date", date_name(date)),
            ("first", month_name(first)),
            ("second", month_name(second)),
            ("i1", format!("{i1:.2}")),
            ("i2", format!("{i2:.2}")),
            ("day", date.day().to_string()),
            ("days", days.to_string()),
            ("weight", format!("{weight:.4}")),
        ]);
        let answer = number_answer(value, 0.0005, "", 5);
        return make(Theme::Lag, text, "lag.0", &v, answer);
    }
    let base = Zcis::spot_start(date, years(1), Bp8(0), 1, Direction::PayFixed).base_month();
    // Three months in a row around the base, which may be any of them.
    let right = d.int(0, 2) as usize;
    let options: Vec<String> = (0..3)
        .map(|k| month_name(base.add_months(k - right as i32)))
        .collect();
    let v = vars(&[("date", date_name(date))]);
    let answer = Answer::Choice { options, right };
    make(Theme::Lag, text, "lag.1", &v, answer)
}

fn seasonality(d: &mut Draw, text: &MathsText) -> Exercise {
    // Hundredths of a percent, the last month making the year sum to zero.
    let mut raw = [0.0; 12];
    for f in raw.iter_mut().take(11) {
        *f = (d.int(0, 240) as f64 - 120.0) / 10_000.0;
    }
    raw[11] = -raw.iter().sum::<f64>();
    let s = Seasonality::from_factors(raw);
    let from = YearMonth::new(2026, 1)
        .expect("a month")
        .add_months(d.int(0, 11) as i32);
    let span = d.int(2, 5) as i32;
    let to = from.add_months(span);
    // The factors are log changes: they add, and the index moves by e^sum − 1.
    let sum = s.cumulative(from, to);
    let value = sum.exp_m1() * 100.0;
    let shown: Vec<String> = (1..=span)
        .map(|k| {
            let m = from.add_months(k);
            format!(
                "{} {:.2} %",
                MONTHS[m.month() as usize - 1],
                s.factor(m.month()) * 100.0
            )
        })
        .collect();
    let v = vars(&[
        ("from_of", of_month(from)),
        ("to_of", of_month(to)),
        ("factors", shown.join(", ")),
        ("sum", format!("{:.2}", sum * 100.0)),
    ]);
    let answer = number_answer(value, 0.01, "%", 2);
    make(Theme::Seasonality, text, "seasonality.0", &v, answer)
}

fn release(d: &mut Draw, text: &MathsText) -> Exercise {
    // The months whose final release day the engine knows.
    let first = YearMonth::new(2025, 11).expect("a month");
    let month = first.add_months(d.int(0, 11) as i32);
    let day = hicp_final_release(month).expect("in the table");
    let shift = chrono::Days::new(d.int(1, 12));
    let out = d.flip();
    let today = if out { day + shift } else { day - shift };
    let options = vec!["oui".to_owned(), "non".to_owned()];
    let v = vars(&[
        ("today", date_name(today)),
        ("month_of", of_month(month)),
        ("release", date_name(day)),
    ]);
    let answer = Answer::Choice {
        options,
        right: usize::from(!out),
    };
    make(Theme::Release, text, "release.0", &v, answer)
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
        let value = round_reference(reference / base);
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

fn issuers(d: &mut Draw, text: &MathsText) -> Exercise {
    let linkers: Vec<&BondTerms> = SETUP
        .bonds
        .iter()
        .filter(|b| b.indexation.is_some())
        .collect();
    let b = d.pick(&linkers);
    let v = vars(&[("code", b.code.clone())]);
    let (key, options, right) = match d.int(0, 2) {
        0 => {
            let frcpi = b
                .indexation
                .as_ref()
                .is_some_and(|i| i.index == LinkerIndex::FrCpiXt);
            ("issuers.0", vec!["HICPxT", "FRCPI"], usize::from(frcpi))
        }
        1 => (
            "issuers.1",
            vec!["un", "deux"],
            usize::from(b.frequency == 2),
        ),
        _ => {
            let at = Issuer::ALL.iter().position(|i| *i == b.issuer);
            let names = vec!["France", "Allemagne", "Italie", "Espagne"];
            ("issuers.2", names, at.expect("an issuer"))
        }
    };
    let options = options.into_iter().map(str::to_owned).collect();
    make(
        Theme::Issuers,
        text,
        key,
        &v,
        Answer::Choice { options, right },
    )
}

fn floor(d: &mut Draw, text: &MathsText) -> Exercise {
    let base = d.int(9_500, 12_500) as f64 / 100.0;
    // From a fall of 8% to a rise of 25%: the floor bites about a quarter of the time.
    let last = (base * (1.0 + (d.int(0, 330) as f64 - 80.0) / 1_000.0) * 100.0).round() / 100.0;
    // Repaid on the first of a month: the reference is that of three months before, alone.
    let maturity = some_month(d).add_months(12);
    let terms = BondTerms {
        code: "EX".into(),
        isin: String::new(),
        issuer: Issuer::France,
        coupon: 0.0,
        maturity: maturity.first_day(),
        frequency: 1,
        indexation: Some(Indexation {
            index: LinkerIndex::HicpXt,
            base_index: base,
            comparator: String::new(),
        }),
    };
    let settle = maturity.add_months(-1).first_day();
    let flows = Cashflows::new(&terms, settle).expect("before maturity");
    let fixings = FixingSeries::from_pairs([(maturity.add_months(-3), last)]);
    let paid = project(&flows, &published(fixings), base).expect("published reference");
    let value = paid.payments[0].1;
    let v = vars(&[
        ("base", format!("{base:.2}")),
        ("last", format!("{last:.2}")),
        ("maturity", date_name(maturity.first_day())),
    ]);
    make(
        Theme::Floor,
        text,
        "floor.0",
        &v,
        number_answer(value, 0.01, "", 3),
    )
}

fn square(d: &mut Draw, text: &MathsText) -> Exercise {
    // Over the curve, both: an iota from −5 to 45 bp.
    let comparator = 5.0 + d.int(0, 750) as f64 / 10.0;
    let linker = comparator + d.int(0, 500) as f64 / 10.0 - 5.0;
    let v = vars(&[
        ("linker", format!("{linker:.1}")),
        ("comparator", format!("{comparator:.1}")),
    ]);
    let answer = number_answer(iota(linker, comparator), 0.05, "bp", 1);
    make(Theme::Square, text, "square.0", &v, answer)
}

fn zero_par(d: &mut Draw, text: &MathsText) -> Exercise {
    let short = d.eighth(150, 250);
    // Never flat: the answer needs a slope.
    let slope = (d.int(1, 40) as f64 / 2.0) * if d.flip() { 1.0 } else { -1.0 };
    let long = short + slope;
    let options = vec!["au-dessus".to_owned(), "au-dessous".to_owned()];
    let v = vars(&[("z2", bp(short)), ("z10", bp(long))]);
    // A rising curve puts the coupon bond's average under its last zero-coupon rate.
    let answer = Answer::Choice {
        options,
        right: usize::from(slope > 0.0),
    };
    make(Theme::ZeroPar, text, "zero-par.0", &v, answer)
}

fn beta(d: &mut Draw, text: &MathsText) -> Exercise {
    if d.flip() {
        let dy = d.int(4, 20) as f64;
        let dr = (dy * d.int(30, 95) as f64 / 100.0).round();
        let v = vars(&[("dy", format!("{dy:.0}")), ("dr", format!("{dr:.0}"))]);
        let answer = number_answer(dr / dy, 0.01, "", 2);
        return make(Theme::Beta, text, "beta.0", &v, answer);
    }
    let mm = 5 * d.int(2, 10);
    let dv_linker = (600 + 10 * d.int(0, 40)) as f64;
    let dv_nominal = (400 + 10 * d.int(0, 40)) as f64;
    let beta = d.int(40, 90) as f64 / 100.0;
    let value = (beta * mm as f64 * dv_linker / dv_nominal).round();
    let v = vars(&[
        ("mm", mm.to_string()),
        ("dvl", amount(dv_linker)),
        ("dvn", amount(dv_nominal)),
        ("beta", format!("{beta:.2}")),
    ]);
    make(
        Theme::Beta,
        text,
        "beta.1",
        &v,
        number_answer(value, 1.0, "mm", 0),
    )
}

fn hedge(d: &mut Draw, text: &MathsText) -> Exercise {
    let n = d.pick(&[5, 10, 20]);
    let mm = 5 * d.int(2, 10);
    let pv = pv01(d, n);
    let dv_linker = (500 + 10 * d.int(0, 100)) as f64;
    let value = (mm as f64 * pv / dv_linker).round();
    let v = vars(&[
        ("mm", mm.to_string()),
        ("tenor", format!("{n}y")),
        ("pv", amount(pv)),
        ("dvl", amount(dv_linker)),
    ]);
    make(
        Theme::Hedge,
        text,
        "hedge.0",
        &v,
        number_answer(value, 1.0, "mm", 0),
    )
}

fn linker_carry(d: &mut Draw, text: &MathsText) -> Exercise {
    // Both references of a month later were published by the lesson day.
    let first = YearMonth::new(2017, 1).expect("a month");
    let month = first.add_months(d.int(0, 107) as i32);
    let day = d.int(2, 20);
    // A trade day, the same day of two months in a row; it settles in its month.
    let trade = |m: YearMonth| {
        let date = m.first_day() + chrono::Days::new(day - 1);
        Target.adjust(date, BusinessDayConvention::Following)
    };
    carry_between(trade(month), trade(month.add_months(1)), text)
}

/// The euro-area HICPxT published by the lesson day, read once: exercises are drawn every frame.
static HICPXT: LazyLock<InflationCurve> =
    LazyLock::new(|| published(super::linkers::known(super::numbers::HICPXT).fixings));

fn hicpxt() -> &'static InflationCurve {
    &HICPXT
}

/// A linker bought on `bought` and sold on `sold`, trade days: its index ratio follows the
/// reference of each settlement day, two TARGET days later.
fn carry_between(bought: NaiveDate, sold: NaiveDate, text: &MathsText) -> Exercise {
    let (in_on, out_on) = (settlement(bought), settlement(sold));
    let at = |date| daily_reference(hicpxt(), date).expect("published");
    let (from, to) = (at(in_on), at(out_on));
    // Every month the two references read, oldest first.
    let (mut month, _, _) = reference_months(in_on);
    let (_, last, _) = reference_months(out_on);
    let mut fixings = Vec::new();
    while month <= last {
        let x = hicpxt().fixings().get(month).expect("published");
        fixings.push(format!("{x:.2} en {}", month_name(month)));
        month = month.add_months(1);
    }
    let options = vec!["il monte".to_owned(), "il baisse".to_owned()];
    let v = vars(&[
        ("bought", date_name(bought)),
        ("sold", date_name(sold)),
        ("bought_settle", date_name(in_on)),
        ("sold_settle", date_name(out_on)),
        ("fixings", fixings.join(", ")),
        ("from", format!("{from:.5}")),
        ("to", format!("{to:.5}")),
    ]);
    let answer = Answer::Choice {
        options,
        right: usize::from(to < from),
    };
    make(Theme::LinkerCarry, text, "linker-carry.0", &v, answer)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    /// Bought on Tuesday 10 January 2017, sold on Friday 10 February. The index ratio moves on
    /// settlement days, two TARGET days later: Thursday 12 January reads October 2016 (100.91)
    /// plus 11/31 of the way to November (100.54), 100.7787097 → 100.77871; Tuesday 14 February
    /// reads November plus 13/28 of the way to December (101.08), 100.7907143 → 100.79071: it
    /// rises. On the trade days it would fall, 100.80258 to 100.71357. The question gives the
    /// three fixings the player needs.
    #[test]
    fn golden_the_linker_carry_reads_the_settlement_days() {
        let e = carry_between(date(2017, 1, 10), date(2017, 2, 10), &MathsText::french());
        assert_eq!(e.shown(), "il monte", "{}", e.solution);
        for part in [
            "12 janvier 2017",
            "14 février 2017",
            "100.91",
            "100.54",
            "101.08",
        ] {
            assert!(e.question.contains(part), "{part}: {}", e.question);
        }
        assert!(e.solution.contains("100.77871") && e.solution.contains("100.79071"));
    }

    /// The fixings are read once, not at each draw (the exercise is drawn at every frame).
    #[test]
    fn the_shipped_hicpxt_is_read_once() {
        assert!(std::ptr::eq(hicpxt(), hicpxt()));
    }
}
