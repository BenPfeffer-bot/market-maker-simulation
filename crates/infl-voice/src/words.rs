//! Spoken words for numbers, prices, tenors and sizes (FR / EN).
//!
//! Desk convention (user, 2026-11-22; CONTEXT.md "Figure"): a price is always said with
//! the full figure, then the eighth: 196 ¾ bp → « un quatre-vingt-seize trois quarts ».
//! Numbers are written out because ElevenLabs Flash does not normalise digits.
//! French spelling: traditional hyphenation (« vingt et un », « quatre-vingts », « deux cents »).

use infl_core::{Bp8, Tenor};
use serde::{Deserialize, Serialize};

/// Language of a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Fr,
    En,
}

impl Lang {
    /// ISO 639-1 code ("fr", "en").
    pub fn code(self) -> &'static str {
        match self {
            Lang::Fr => "fr",
            Lang::En => "en",
        }
    }

    /// English name, for UI feedback.
    pub fn name(self) -> &'static str {
        match self {
            Lang::Fr => "French",
            Lang::En => "English",
        }
    }
}

const FR_UNITS: [&str; 17] = [
    "zéro", "un", "deux", "trois", "quatre", "cinq", "six", "sept", "huit", "neuf", "dix", "onze",
    "douze", "treize", "quatorze", "quinze", "seize",
];
const FR_TENS: [&str; 7] = [
    "",
    "dix",
    "vingt",
    "trente",
    "quarante",
    "cinquante",
    "soixante",
];
const EN_UNITS: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const EN_TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

fn fr_below_100(n: u32) -> String {
    match n {
        0..=16 => FR_UNITS[n as usize].to_string(),
        17..=19 => format!("dix-{}", FR_UNITS[(n - 10) as usize]),
        20..=69 => {
            let (t, u) = (n / 10, n % 10);
            match u {
                0 => FR_TENS[t as usize].to_string(),
                1 => format!("{} et un", FR_TENS[t as usize]),
                _ => format!("{}-{}", FR_TENS[t as usize], FR_UNITS[u as usize]),
            }
        }
        // 70..79 = soixante + 10..19.
        70 => "soixante-dix".into(),
        71 => "soixante et onze".into(),
        72..=79 => format!("soixante-{}", fr_below_100(n - 60)),
        // 80..99 = quatre-vingt + 0..19; « quatre-vingts » takes an s only when alone.
        80 => "quatre-vingts".into(),
        81..=99 => format!("quatre-vingt-{}", fr_below_100(n - 80)),
        _ => unreachable!(),
    }
}

fn fr(n: u32) -> String {
    let (h, r) = (n / 100, n % 100);
    match (h, r) {
        (0, _) => fr_below_100(r),
        (1, 0) => "cent".into(),
        (1, _) => format!("cent {}", fr_below_100(r)),
        (_, 0) => format!("{} cents", FR_UNITS[h as usize]),
        _ => format!("{} cent {}", FR_UNITS[h as usize], fr_below_100(r)),
    }
}

fn en_below_100(n: u32) -> String {
    match n {
        0..=19 => EN_UNITS[n as usize].to_string(),
        _ if n.is_multiple_of(10) => EN_TENS[(n / 10) as usize].to_string(),
        _ => format!(
            "{}-{}",
            EN_TENS[(n / 10) as usize],
            EN_UNITS[(n % 10) as usize]
        ),
    }
}

fn en(n: u32) -> String {
    let (h, r) = (n / 100, n % 100);
    match (h, r) {
        (0, _) => en_below_100(r),
        (_, 0) => format!("{} hundred", EN_UNITS[h as usize]),
        _ => format!("{} hundred {}", EN_UNITS[h as usize], en_below_100(r)),
    }
}

/// `n` in words, 0..=999 999 (« mille » is invariable; « vingt et un mille »).
pub fn number(n: u32, lang: Lang) -> String {
    assert!(n < 1_000_000, "number words cover 0..=999 999, got {n}");
    let (th, rest) = (n / 1000, n % 1000);
    let below = |x| match lang {
        Lang::Fr => fr(x),
        Lang::En => en(x),
    };
    let thousands = match (lang, th) {
        (_, 0) => return below(rest),
        (Lang::Fr, 1) => "mille".to_string(),
        (Lang::Fr, _) => format!("{} mille", below(th)),
        (Lang::En, _) => format!("{} thousand", below(th)),
    };
    if rest == 0 {
        thousands
    } else {
        format!("{thousands} {}", below(rest))
    }
}

/// Two-digit basis-point part of a figure: 5 → « zéro cinq » / “oh five”.
fn basis_points(bp: u32, lang: Lang) -> String {
    match (lang, bp) {
        (Lang::Fr, 0..=9) => format!("zéro {}", number(bp, lang)),
        (Lang::En, 0) => "oh-oh".into(),
        (Lang::En, 1..=9) => format!("oh {}", number(bp, lang)),
        _ => number(bp, lang),
    }
}

fn eighth(k: i64, lang: Lang) -> &'static str {
    match (lang, k) {
        (_, 0) => "",
        (Lang::Fr, 1) => "un huitième",
        (Lang::Fr, 2) => "et quart",
        (Lang::Fr, 3) => "trois huitièmes",
        (Lang::Fr, 4) => "et demi",
        (Lang::Fr, 5) => "cinq huitièmes",
        (Lang::Fr, 6) => "trois quarts",
        (Lang::Fr, _) => "sept huitièmes",
        (Lang::En, 1) => "and an eighth",
        (Lang::En, 2) => "and a quarter",
        (Lang::En, 3) => "and three-eighths",
        (Lang::En, 4) => "and a half",
        (Lang::En, 5) => "and five-eighths",
        (Lang::En, 6) => "and three-quarters",
        (Lang::En, _) => "and seven-eighths",
    }
}

/// (sign, whole percent, basis points 0..=99, eighth 0..=7).
fn parts(px: Bp8) -> (bool, u32, u32, i64) {
    let a = px.0.unsigned_abs();
    let per_bp = Bp8::PER_BP as u64;
    let (bp, k) = (a / per_bp, (a % per_bp) as i64);
    (px.0 < 0, (bp / 100) as u32, (bp % 100) as u32, k)
}

fn minus(neg: bool, lang: Lang) -> &'static str {
    match (neg, lang) {
        (false, _) => "",
        (true, Lang::Fr) => "moins ",
        (true, Lang::En) => "minus ",
    }
}

fn with_eighth(mut s: String, k: i64, lang: Lang) -> String {
    let e = eighth(k, lang);
    if !e.is_empty() {
        s.push(' ');
        s.push_str(e);
    }
    s
}

/// A price with the full figure and the eighth.
pub fn price(px: Bp8, lang: Lang) -> String {
    let (neg, whole, bp, k) = parts(px);
    let s = format!(
        "{}{} {}",
        minus(neg, lang),
        number(whole, lang),
        basis_points(bp, lang)
    );
    with_eighth(s, k, lang)
}

/// A price without the big figure, once it is known (trade calls): 208 ⅝ →
/// « zéro huit cinq huitièmes » (user, 2026-11-22).
pub fn price_short(px: Bp8, lang: Lang) -> String {
    let (neg, _, bp, k) = parts(px);
    with_eighth(
        format!("{}{}", minus(neg, lang), basis_points(bp, lang)),
        k,
        lang,
    )
}

/// A spread's price, a plain number of bp: 8 ½ → « huit et demi ».
pub fn spread_price(px: Bp8, lang: Lang) -> String {
    let a = px.0.unsigned_abs();
    let per_bp = Bp8::PER_BP as u64;
    let bp = number((a / per_bp).min(999_999) as u32, lang);
    with_eighth(
        format!("{}{bp}", minus(px.0 < 0, lang)),
        (a % per_bp) as i64,
        lang,
    )
}

/// A tenor as the broker names the instrument: « cinq ans », “five year”.
pub fn tenor(t: Tenor, lang: Lang) -> String {
    let n = t.n_years();
    match lang {
        Lang::Fr if n == 1 => "un an".into(),
        Lang::Fr => format!("{} ans", number(n, lang)),
        Lang::En => format!("{} year", number(n, lang)),
    }
}

/// A size in EUR millions: « vingt-cinq millions », “twenty-five million” (never "mio": the
/// user, 2026-11-25).
pub fn size_mm(n: i64, lang: Lang) -> String {
    let n = n.clamp(0, 999_999) as u32;
    let w = number(n, lang);
    match lang {
        Lang::Fr if n < 2 => format!("{w} million"),
        Lang::Fr => format!("{w} millions"),
        Lang::En => format!("{w} million"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Lang::{En, Fr};

    /// Bp8 from bp + eighths: 196 ¾ = 196 bp + 6/8 → 196 × 8 + 6 = 1574.
    fn px(bp: i64, eighths: i64) -> Bp8 {
        Bp8(bp * 8 + eighths)
    }

    #[test]
    fn french_numbers() {
        let cases = [
            (0, "zéro"),
            (1, "un"),
            (16, "seize"),
            (17, "dix-sept"),
            (21, "vingt et un"),
            (22, "vingt-deux"),
            (70, "soixante-dix"),
            (71, "soixante et onze"),
            (77, "soixante-dix-sept"),
            (80, "quatre-vingts"),
            (81, "quatre-vingt-un"),
            (91, "quatre-vingt-onze"),
            (96, "quatre-vingt-seize"),
            (99, "quatre-vingt-dix-neuf"),
            (100, "cent"),
            (101, "cent un"),
            (200, "deux cents"),
            (201, "deux cent un"),
            (280, "deux cent quatre-vingts"),
        ];
        for (n, w) in cases {
            assert_eq!(number(n, Fr), w, "{n}");
        }
    }

    #[test]
    fn english_numbers() {
        let cases = [
            (0, "zero"),
            (13, "thirteen"),
            (21, "twenty-one"),
            (96, "ninety-six"),
            (100, "one hundred"),
            (125, "one hundred twenty-five"),
        ];
        for (n, w) in cases {
            assert_eq!(number(n, En), w, "{n}");
        }
    }

    #[test]
    fn every_eighth_on_one_ninety_six() {
        let fr = [
            "un quatre-vingt-seize",
            "un quatre-vingt-seize un huitième",
            "un quatre-vingt-seize et quart",
            "un quatre-vingt-seize trois huitièmes",
            "un quatre-vingt-seize et demi",
            "un quatre-vingt-seize cinq huitièmes",
            "un quatre-vingt-seize trois quarts",
            "un quatre-vingt-seize sept huitièmes",
        ];
        let en = [
            "one ninety-six",
            "one ninety-six and an eighth",
            "one ninety-six and a quarter",
            "one ninety-six and three-eighths",
            "one ninety-six and a half",
            "one ninety-six and five-eighths",
            "one ninety-six and three-quarters",
            "one ninety-six and seven-eighths",
        ];
        for k in 0..8 {
            assert_eq!(price(px(196, k), Fr), fr[k as usize]);
            assert_eq!(price(px(196, k), En), en[k as usize]);
        }
    }

    #[test]
    fn figures_around_zero_basis_points() {
        // 205: two digits of bp are always said, a leading zero as « zéro » / “oh”.
        assert_eq!(price(px(205, 0), Fr), "deux zéro cinq");
        assert_eq!(price(px(205, 0), En), "two oh five");
        // 200 ¼ = 200 bp + 2/8.
        assert_eq!(price(px(200, 2), Fr), "deux zéro zéro et quart");
        assert_eq!(price(px(200, 2), En), "two oh-oh and a quarter");
        // 199 ¾ = 199 bp + 6/8; 210; 180 (« quatre-vingts » with s).
        assert_eq!(
            price(px(199, 6), Fr),
            "un quatre-vingt-dix-neuf trois quarts"
        );
        assert_eq!(price(px(210, 0), Fr), "deux dix");
        assert_eq!(price(px(210, 0), En), "two ten");
        assert_eq!(price(px(180, 0), Fr), "un quatre-vingts");
    }

    #[test]
    fn short_price_once_the_figure_is_known() {
        // In a trade call the big figure is known: 208 ⅝ → « zéro huit cinq huitièmes ».
        assert_eq!(price_short(px(208, 5), Fr), "zéro huit cinq huitièmes");
        assert_eq!(price_short(px(208, 5), En), "oh eight and five-eighths");
        assert_eq!(
            price_short(px(197, 2), Fr),
            "quatre-vingt-dix-sept et quart"
        );
        assert_eq!(price_short(px(200, 0), Fr), "zéro zéro");
    }

    #[test]
    fn tenors_and_sizes() {
        let y = |n| Tenor::years(n).unwrap();
        assert_eq!(tenor(y(1), Fr), "un an");
        assert_eq!(tenor(y(5), Fr), "cinq ans");
        assert_eq!(tenor(y(10), Fr), "dix ans");
        assert_eq!(tenor(y(30), Fr), "trente ans");
        assert_eq!(tenor(y(1), En), "one year");
        assert_eq!(tenor(y(10), En), "ten year");
        assert_eq!(size_mm(1, Fr), "un million");
        assert_eq!(size_mm(25, Fr), "vingt-cinq millions");
        assert_eq!(size_mm(100, Fr), "cent millions");
        assert_eq!(size_mm(25, En), "twenty-five million");
        assert_eq!(size_mm(1000, Fr), "mille millions");
        assert_eq!(size_mm(1250, Fr), "mille deux cent cinquante millions");
        assert_eq!(size_mm(21_000, Fr), "vingt et un mille millions");
        assert_eq!(size_mm(2000, En), "two thousand million");
    }
}
