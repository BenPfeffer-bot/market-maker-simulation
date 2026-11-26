//! From what the recogniser wrote to words and numbers, French and English mixed.
//!
//! The recogniser may write a number in words or in figures ("two ten and a quarter", "210.25",
//! "2:10 1/4"): both come out the same. A whole number is read as far as it goes ("two hundred
//! and ten" is 210, "two ten" is 2 then 10); what they mean together is `numbers`' business.

/// A piece of what was said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tok {
    Int(u32),
    /// Figures with decimals, as written: whole part, decimals.
    Dec(u32, String),
    /// Eighths of a basis point: "three eighths", "et quart".
    Eighths(u8),
    /// "and", « et ».
    And,
    /// "point", « virgule ».
    Point,
    Minus,
    /// A tenor in years: "ten year", « dix ans », "10y", "tens".
    Years(u32),
    Word(String),
    /// A pause, as the recogniser punctuates it.
    Pause,
}

/// Lower case, without accents, split on what is neither a letter, a digit nor a decimal mark.
fn raw_words(text: &str) -> Vec<String> {
    let mut s = String::new();
    let chars: Vec<char> = text.to_lowercase().chars().collect();
    let digit = |i: Option<usize>| {
        i.and_then(|i| chars.get(i))
            .is_some_and(char::is_ascii_digit)
    };
    for (i, c) in chars.iter().enumerate() {
        let between_digits = digit(i.checked_sub(1)) && digit(Some(i + 1));
        match c {
            'à' | 'â' | 'ä' => s.push('a'),
            'é' | 'è' | 'ê' | 'ë' => s.push('e'),
            'î' | 'ï' => s.push('i'),
            'ô' | 'ö' => s.push('o'),
            'ù' | 'û' | 'ü' => s.push('u'),
            'ç' => s.push('c'),
            'œ' => s.push_str("oe"),
            '½' => s.push_str(" 1/2 "),
            '¼' => s.push_str(" 1/4 "),
            '¾' => s.push_str(" 3/4 "),
            '⅛' => s.push_str(" 1/8 "),
            '⅜' => s.push_str(" 3/8 "),
            '⅝' => s.push_str(" 5/8 "),
            '⅞' => s.push_str(" 7/8 "),
            // A French decimal comma, or a point.
            ',' | '.' if between_digits => s.push('.'),
            '/' if between_digits => s.push('/'),
            ',' | ';' | '.' | '?' | '!' | '/' => s.push_str(" , "),
            // A dash in front of a number, not inside a word.
            '-' | '−' if digit(Some(i + 1)) && !digit(i.checked_sub(1)) => {
                let start = i == 0 || chars[i - 1] == ' ';
                s.push_str(if start { " minus " } else { " " });
            }
            c if c.is_ascii_alphanumeric() => s.push(*c),
            _ => s.push(' '),
        }
    }
    s.split_whitespace().map(str::to_owned).collect()
}

fn unit(w: &str) -> Option<u32> {
    Some(match w {
        "zero" | "oh" | "o" => 0,
        "un" | "une" | "one" => 1,
        "deux" | "two" => 2,
        "trois" | "three" => 3,
        "quatre" | "four" => 4,
        "cinq" | "five" => 5,
        "six" => 6,
        "sept" | "seven" => 7,
        "huit" | "eight" => 8,
        "neuf" | "nine" => 9,
        _ => return None,
    })
}

/// 10 to 19, one word.
fn teen(w: &str) -> Option<u32> {
    Some(match w {
        "dix" | "ten" => 10,
        "onze" | "eleven" => 11,
        "douze" | "twelve" => 12,
        "treize" | "thirteen" => 13,
        "quatorze" | "fourteen" => 14,
        "quinze" | "fifteen" => 15,
        "seize" | "sixteen" => 16,
        "seventeen" => 17,
        "eighteen" => 18,
        "nineteen" => 19,
        _ => return None,
    })
}

fn tens(w: &str) -> Option<u32> {
    Some(match w {
        "vingt" | "vingts" | "twenty" => 20,
        "trente" | "thirty" => 30,
        "quarante" | "forty" | "fourty" => 40,
        "cinquante" | "fifty" => 50,
        "soixante" | "sixty" => 60,
        "septante" | "seventy" => 70,
        "huitante" | "octante" | "eighty" => 80,
        "nonante" | "ninety" => 90,
        _ => return None,
    })
}

fn is_french(w: &str) -> bool {
    matches!(
        w,
        "vingt"
            | "vingts"
            | "trente"
            | "quarante"
            | "cinquante"
            | "soixante"
            | "septante"
            | "huitante"
            | "octante"
            | "nonante"
            | "un"
            | "une"
            | "deux"
            | "trois"
            | "quatre"
            | "cinq"
            | "sept"
            | "huit"
            | "neuf"
            | "dix"
            | "onze"
            | "douze"
            | "treize"
            | "quatorze"
            | "quinze"
            | "seize"
    )
}

/// One that is written the same in both languages.
fn either(w: &str) -> bool {
    w == "six" || w == "zero"
}

/// A number does not change language halfway.
fn same_language(a: &str, b: &str) -> bool {
    either(a) || either(b) || is_french(a) == is_french(b)
}

/// 0 to 99 from `w`, and how many words it takes.
fn below_100(w: &[String]) -> Option<(u32, usize)> {
    let at = |i: usize| w.get(i).map_or("", String::as_str);
    // « quatre-vingt(s) », « quatre-vingt-seize ».
    if at(0) == "quatre" && matches!(at(1), "vingt" | "vingts") {
        let (n, used) = after_twenty(&w[2..], true);
        return Some((80 + n, 2 + used));
    }
    if let Some(t) = tens(at(0)) {
        let french = is_french(at(0));
        // « soixante-dix », « soixante et onze ».
        let (n, used) = after_twenty(&w[1..], t == 60 && french);
        let fits = used == 0 || same_language(at(0), at(used));
        return Some(if fits { (t + n, 1 + used) } else { (t, 1) });
    }
    if at(0) == "dix"
        && let Some(n) = unit(at(1)).filter(|n| (7..=9).contains(n) && is_french(at(1)))
        // « dix sept huitièmes » is 10 7/8.
        && denominator(at(2)).is_none()
    {
        return Some((10 + n, 2));
    }
    teen(at(0)).or_else(|| unit(at(0))).map(|n| (n, 1))
}

/// What follows a multiple of ten: a unit, or also 10 to 19.
fn after_twenty(w: &[String], teens: bool) -> (u32, usize) {
    let at = |i: usize| w.get(i).map_or("", String::as_str);
    // « vingt et un », « soixante et onze ».
    let skip = usize::from(at(0) == "et" && matches!(at(1), "un" | "une" | "onze"));
    // Not the numerator of a fraction: « vingt et un huitième » is 20 1/8.
    if skip == 1 && denominator(at(2)).is_some() {
        return (0, 0);
    }
    if teens && at(skip) == "dix" {
        if let Some((n, used)) = below_100(&w[skip..]) {
            return (n, skip + used);
        }
    } else if teens && let Some(n) = teen(at(skip)) {
        return (n, skip + 1);
    }
    match unit(at(skip)) {
        Some(n) if n > 0 && denominator(at(skip + 1)).is_none() => (n, skip + 1),
        _ => (0, 0),
    }
}

/// Eighths per part: "eighth" is 1, "quarter" is 2, "half" is 4.
fn denominator(w: &str) -> Option<u8> {
    Some(match w {
        "eighth" | "eighths" | "eights" | "huitieme" | "huitiemes" | "huisieme" | "huisiemes" => 1,
        "quarter" | "quarters" | "quart" | "quarts" => 2,
        "half" | "halves" | "demi" | "demie" | "demis" => 4,
        _ => return None,
    })
}

/// 0 to 999 from `w`.
fn below_1000(w: &[String]) -> Option<(u32, usize)> {
    let at = |i: usize| w.get(i).map_or("", String::as_str);
    let hundred = |s: &str| matches!(s, "cent" | "cents" | "hundred");
    let (hundreds, used) = if hundred(at(0)) {
        (100, 1)
    } else {
        let (n, used) = below_100(w)?;
        if !(1..=9).contains(&n) || !hundred(at(used)) {
            return Some((n, used));
        }
        (n * 100, used + 1)
    };
    // "two hundred and ten", but "two hundred and one eighth".
    let and = usize::from(at(used) == "and");
    let rest = below_100(&w[(used + and).min(w.len())..]);
    match rest {
        Some((n, more)) if n > 0 && denominator(at(used + and + more)).is_none() => {
            Some((hundreds + n, used + and + more))
        }
        _ => Some((hundreds, used)),
    }
}

/// A whole number in words: 0 to 999 999.
fn cardinal(w: &[String]) -> Option<(u32, usize)> {
    let at = |i: usize| w.get(i).map_or("", String::as_str);
    let thousand = |s: &str| matches!(s, "mille" | "thousand");
    let (n, used) = if thousand(at(0)) {
        (1, 0)
    } else {
        below_1000(w)?
    };
    if n == 0 || !thousand(at(used)) {
        return Some((n, used));
    }
    let used = used + 1;
    match below_1000(&w[used.min(w.len())..]) {
        Some((rest, more)) if rest > 0 && denominator(at(used + more)).is_none() => {
            Some((n * 1_000 + rest, used + more))
        }
        _ => Some((n * 1_000, used)),
    }
}

/// "tens", "fives": a tenor in the desk's plural.
fn plural_tenor(w: &str) -> Option<u32> {
    Some(match w {
        "ones" => 1,
        "twos" => 2,
        "threes" => 3,
        "fours" => 4,
        "fives" => 5,
        "sixes" => 6,
        "sevens" => 7,
        "nines" => 9,
        "tens" => 10,
        "twelves" => 12,
        "fifteens" => 15,
        "twenties" => 20,
        "thirties" => 30,
        _ => return None,
    })
}

fn is_year(w: &str) -> bool {
    matches!(w, "year" | "years" | "yr" | "yrs" | "y" | "an" | "ans")
}

/// A word of digits: "210", "210.25", "7/8", "10y", "5s10s", "10s", "25mio".
fn digits(w: &str) -> Option<Vec<Tok>> {
    if !w.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    if let Some((n, d)) = w.split_once('/') {
        let (n, d): (u8, u8) = (n.parse().ok()?, d.parse().ok()?);
        let per = match d {
            8 => 1,
            4 => 2,
            2 => 4,
            _ => return None,
        };
        return (n < d).then(|| vec![Tok::Eighths(n * per)]);
    }
    let end = w
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(w.len());
    let (number, tail) = w.split_at(end);
    let number = match number.split_once('.') {
        Some((i, d)) if !d.contains('.') => Tok::Dec(i.parse().ok()?, d.to_owned()),
        Some(_) => return None,
        None => Tok::Int(number.parse().ok()?),
    };
    match (&number, tail) {
        (_, "") => Some(vec![number]),
        (Tok::Int(n), t) if is_year(t) || t == "s" => Some(vec![Tok::Years(*n)]),
        // "5s10s".
        (Tok::Int(n), t) if t.starts_with('s') => {
            let mut all = vec![Tok::Years(*n)];
            all.extend(digits(&t[1..])?);
            Some(all)
        }
        (_, "m" | "mm" | "mio" | "million" | "millions") => {
            Some(vec![number, Tok::Word(tail.to_owned())])
        }
        // "208e", "208mes": of a fraction that was run into the figure. Not a number.
        _ => None,
    }
}

/// `text` in pieces.
pub fn lex(text: &str) -> Vec<Tok> {
    let w = raw_words(text);
    let mut out: Vec<Tok> = Vec::new();
    let mut i = 0;
    while i < w.len() {
        let at = |k: usize| w.get(i + k).map_or("", String::as_str);
        // "a quarter", "an eighth", « un huitième », "three quarters", "5 eighths".
        let count = match at(0) {
            "a" | "an" => Some(1),
            s => unit(s).or_else(|| s.parse().ok()),
        };
        if let (Some(n @ 1..=7), Some(per)) = (count, denominator(at(1)))
            && n * u32::from(per) < 8
        {
            out.push(Tok::Eighths(n as u8 * per));
            i += 2;
            continue;
        }
        // « et quart », "and half", also as it is misheard (« et car »). Not without the « et »:
        // « 243 quart » is what is heard of « 240 trois quarts ».
        let per = match at(1) {
            "car" | "kart" | "cart" => Some(2),
            w if w.ends_with('s') => None,
            w => denominator(w).filter(|per| *per > 1),
        };
        if let (true, Some(per)) = (matches!(at(0), "et" | "and"), per) {
            out.extend([Tok::And, Tok::Eighths(per)]);
            i += 2;
            continue;
        }
        // "and 78": seven eighths, in figures.
        let figures = at(1).trim_end_matches('s');
        if at(0) == "and"
            && let Some(k) = figures.strip_suffix('8').and_then(|k| k.parse().ok())
            && matches!(k, 1 | 3 | 5 | 7)
        {
            out.extend([Tok::And, Tok::Eighths(k)]);
            i += 2;
            continue;
        }
        if let Some(n) = plural_tenor(at(0)) {
            out.push(Tok::Years(n));
            i += 1;
            continue;
        }
        if let Some(toks) = digits(at(0)) {
            let years = match toks[..] {
                [Tok::Int(n)] if is_year(at(1)) => Some(n),
                _ => None,
            };
            match years {
                Some(n) => {
                    out.push(Tok::Years(n));
                    i += 2;
                }
                None => {
                    out.extend(toks);
                    i += 1;
                }
            }
            continue;
        }
        if let Some((n, used)) = cardinal(&w[i..]) {
            if is_year(at(used)) {
                out.push(Tok::Years(n));
                i += used + 1;
            } else {
                out.push(Tok::Int(n));
                i += used;
            }
            continue;
        }
        out.push(match at(0) {
            "and" | "et" => Tok::And,
            "point" | "virgule" | "comma" | "dot" => Tok::Point,
            "minus" | "moins" => Tok::Minus,
            "," => Tok::Pause,
            s => Tok::Word(s.to_owned()),
        });
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Lang;
    use crate::words::number;

    #[test]
    fn every_number_the_broker_can_say_is_read_back() {
        for lang in [Lang::Fr, Lang::En] {
            for n in (0..=1_100).chain([1_250, 2_000, 10_000, 21_000]) {
                let said = number(n, lang);
                assert_eq!(lex(&said), [Tok::Int(n)], "{said}");
            }
        }
    }

    #[test]
    fn numbers_said_one_after_the_other_stay_apart() {
        use Tok::{And, Eighths, Int};
        let cases: &[(&str, &[Tok])] = &[
            ("two ten", &[Int(2), Int(10)]),
            ("two oh five", &[Int(2), Int(0), Int(5)]),
            ("deux quarante-cinq", &[Int(2), Int(45)]),
            ("deux quatre-vingt-seize", &[Int(2), Int(96)]),
            ("un quatre-vingts", &[Int(1), Int(80)]),
            ("deux soixante-dix", &[Int(2), Int(70)]),
            ("deux cent dix", &[Int(210)]),
            ("two hundred and ten", &[Int(210)]),
            ("two hundred and an eighth", &[Int(200), And, Eighths(1)]),
            ("two ten and a quarter", &[Int(2), Int(10), And, Eighths(2)]),
            ("deux dix et quart", &[Int(2), Int(10), And, Eighths(2)]),
            (
                "deux vingt et un huitième",
                &[Int(2), Int(20), And, Eighths(1)],
            ),
            ("deux vingt trois huitièmes", &[Int(2), Int(20), Eighths(3)]),
            ("deux dix trois quarts", &[Int(2), Int(10), Eighths(6)]),
            ("two ten three-eighths", &[Int(2), Int(10), Eighths(3)]),
            ("198 and 78", &[Int(198), And, Eighths(7)]),
            ("205 and 38s", &[Int(205), And, Eighths(3)]),
            ("210 et car", &[Int(210), And, Eighths(2)]),
            ("210 1/4", &[Int(210), Eighths(2)]),
            ("210¼", &[Int(210), Eighths(2)]),
            ("2:10", &[Int(2), Int(10)]),
            // Of 240 3/4: neither 243 1/4 nor anything else.
            ("243 quart", &[Int(243), Tok::Word("quart".into())]),
            ("253 huisième", &[Int(253), Tok::Word("huisieme".into())]),
            ("208e", &[Tok::Word("208e".into())]),
            ("208mes", &[Tok::Word("208mes".into())]),
            // Not one number in two languages.
            ("vingt five", &[Int(20), Int(5)]),
        ];
        for (text, want) in cases {
            assert_eq!(&lex(text), want, "{text}");
        }
    }

    #[test]
    fn figures_and_tenors() {
        use Tok::{Dec, Int, Word, Years};
        let w = |s: &str| Word(s.into());
        assert_eq!(lex("10y"), [Years(10)]);
        assert_eq!(lex("10 ans"), [Years(10)]);
        assert_eq!(lex("ten-year"), [Years(10)]);
        assert_eq!(lex("dix ans"), [Years(10)]);
        assert_eq!(lex("vingt-cinq ans"), [Years(25)]);
        assert_eq!(lex("5s10s"), [Years(5), Years(10)]);
        assert_eq!(lex("fives tens"), [Years(5), Years(10)]);
        assert_eq!(lex("210.25"), [Dec(210, "25".into())]);
        assert_eq!(lex("210,25"), [Dec(210, "25".into())]);
        assert_eq!(lex("25mio"), [Int(25), w("mio")]);
        assert_eq!(
            lex("Offert, 25."),
            [w("offert"), Tok::Pause, Int(25), Tok::Pause]
        );
        assert_eq!(lex("-8.5"), [Tok::Minus, Dec(8, "5".into())]);
    }
}
