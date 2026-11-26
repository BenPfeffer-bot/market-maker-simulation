//! The mathematics of the curve: lessons, calculator, exercises, scores.

use std::collections::{BTreeMap, BTreeSet};

use infl_core::{Side, Tenor};
use infl_guide::maths::{
    Answer, Exercise, MASTERED, MathsPrefs, MathsText, Numbers, Theme, calculate,
};
use infl_implied::{Board, Price, Product, Quote, long_from_forward};

fn y(n: u32) -> Tenor {
    Tenor::years(n).unwrap()
}

/// 2y 200, 5y 205, 9y 209, 10y 210, 30y 223 bp, 1 bp wide; 195, 480, 840, 920, 2,430 EUR/bp.
fn numbers() -> Numbers {
    let mids = [(2, 200.0), (5, 205.0), (9, 209.0), (10, 210.0), (30, 223.0)];
    let pv01 = [
        (2, 195.0),
        (5, 480.0),
        (9, 840.0),
        (10, 920.0),
        (30, 2_430.0),
    ];
    Numbers::new(
        mids.into_iter()
            .map(|(n, z)| (y(n), (z - 0.5, z + 0.5)))
            .collect(),
        pv01.into_iter().map(|(n, x)| (y(n), x)).collect(),
    )
}

#[test]
fn every_theme_has_a_lesson_and_its_exercises() {
    let t = MathsText::french();
    let ids: BTreeSet<&str> = Theme::ALL.iter().map(|t| t.id()).collect();
    assert_eq!(ids.len(), Theme::ALL.len());
    assert_eq!(
        t.lessons
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        ids
    );
    for (id, l) in &t.lessons {
        assert!(l.steps.len() >= 3, "{id}: step by step");
        assert!(!l.title.is_empty() && !l.about.is_empty(), "{id}");
    }
}

#[test]
fn every_placeholder_of_a_lesson_is_filled_and_no_mark_is_left() {
    let t = MathsText::french();
    for n in [numbers(), Numbers::example()] {
        for theme in Theme::ALL {
            for step in t.lesson_steps(theme, &n) {
                assert!(!step.contains(['{', '}', '[', ']']), "{theme:?}: {step}");
                assert!(!step.trim().is_empty(), "{theme:?}");
            }
        }
    }
}

// 30y 222.5/223.5 and 10y 209.5/210.5: 10s30s bid 222.5 − 210.5 = 12, offer 223.5 − 209.5 = 14,
// the mids 13 apart. Fly 5s10s30s = 2 × 210 − 205 − 223 = −8. 25mm of 30y is 60,750 EUR/bp,
// 60,750 / 920 = 66.03 → 66mm of 10y. Breakeven year: (1.0210^10 / 1.0209^9) − 1: 10 × 0.0207825
// − 9 × 0.0206846 = 0.0216634 → 2.1900%.
// The bond lessons are on an example, the same whatever the screen: a linker of base index
// 104.475 and reference 128.81194: ratio 128.81194 / 104.475 = 1.2329451 → 1.23295; real clean
// 93.920 and accrued 0.089: cash (93.920 + 0.089) × 1.23295 = 115.9084 → 115.908. Comparator
// 2.722%, real yield 0.989%: cash breakeven 173.3 bp; swap 199.0: iota 25.7 bp; z-spreads 36.7
// and 12.7: 24.0. Fly 2 × 192.4 − 206.0 − 197.2 = −18.4; 25mm of a belly at 1,230 EUR/bp per
// mm, wings at 700 and 2,150: 25 × 1,230 / 2 / 700 = 21.96 → 22mm, / 2,150 = 7.15 → 7mm.
#[test]
fn golden_the_numbers_of_the_bond_lessons() {
    for n in [numbers(), Numbers::example()] {
        let v = n.vars();
        let got = |k: &str| v[k].clone();
        for (k, want) in [
            ("ratio", "1.23295"),
            ("cash", "115.908"),
            ("cash_be", "173.3"),
            ("iota_y", "25.7"),
            ("iota_z", "24.0"),
            ("bfly", "-18.4"),
            ("wing_short", "22"),
            ("wing_long", "7"),
        ] {
            assert_eq!(got(k), want, "{k}");
        }
    }
}

#[test]
fn golden_the_numbers_of_the_lessons() {
    let v = numbers().vars();
    assert_eq!(v["z10"], "210.000");
    assert_eq!(
        (
            v["s1030"].as_str(),
            v["s1030_bid"].as_str(),
            v["s1030_offer"].as_str()
        ),
        ("13.000", "12.000", "14.000")
    );
    assert_eq!(v["fly51030"], "-8.000");
    assert_eq!(v["mm10"], "66");
    assert!(v["breakeven"].starts_with("219.0"), "{}", v["breakeven"]);
    // 10 years at 2.10%: 1.021^10 − 1 = 23.10%.
    assert_eq!(v["cap10"], "23.1");
}

/// Nothing on the screen: numbers of an example, said so.
#[test]
fn an_empty_screen_is_an_example_and_says_so() {
    assert!(numbers().live());
    let empty = Numbers::new(BTreeMap::new(), BTreeMap::new());
    assert!(!empty.live() && !Numbers::example().live());
    let t = MathsText::french();
    assert_eq!(
        t.lesson_steps(Theme::Zc, &empty),
        t.lesson_steps(Theme::Zc, &Numbers::example())
    );
}

#[test]
fn the_calculator_says_what_two_prices_imply() {
    let found = calculate("10y 210/212", "10s30s 13/15").unwrap();
    let line = |name: &str| {
        let wanted: Product = name.parse().unwrap();
        found.iter().find(|l| l.product == wanted).unwrap()
    };
    // Bid 210 + 13 = 223, offer 212 + 15 = 227.
    let l = line("30y");
    assert!((l.bid.as_ref().unwrap().bp - 223.0).abs() < 1e-9);
    assert!((l.offer.as_ref().unwrap().bp - 227.0).abs() < 1e-9);
    // Typed prices are not listed: they say nothing new.
    assert!(found.iter().all(|l| l.product != "10y".parse().unwrap()));
    // One price: its mid; a bid, an offer alone; any case; 10y and 30y give the forward.
    let one = calculate("10y 200", "30y 266.5582061591509").unwrap();
    let f = one
        .iter()
        .find(|l| l.product == "10y20y".parse().unwrap())
        .unwrap();
    assert!((f.bid.as_ref().unwrap().bp - 300.0).abs() < 1e-6);
    // Bids of the 30y and the spread imply no bid of the 10y: selling it needs the spread's offer.
    let half = calculate("30Y 224/", "10S30S 13/").unwrap();
    assert!(half.iter().all(|l| l.product != "10y".parse().unwrap()));
    let offer = calculate("10y /212", "10s30s /15").unwrap();
    let l = offer
        .iter()
        .find(|l| l.product == "30y".parse().unwrap())
        .unwrap();
    assert!(l.bid.is_none() && (l.offer.as_ref().unwrap().bp - 227.0).abs() < 1e-9);
    for (a, b, says) in [
        ("", "10y 210", "10y 210"),
        ("10y", "30y 223", "10y 210/212"),
        ("10y x", "30y 223", "10y 210/212"),
        ("10y 212/210", "30y 223", "bid"),
        ("10y 210", "10y 211", "deux"),
        ("10s10s 3", "30y 223", "10s10s"),
    ] {
        let e = calculate(a, b).unwrap_err();
        assert!(e.contains(says), "{a} | {b}: {e}");
    }
}

fn draw(theme: Theme, n: u32) -> Exercise {
    Exercise::draw(theme, 7, n, &MathsText::french())
}

#[test]
fn an_exercise_is_the_same_for_the_same_seed_and_another_for_the_next() {
    for theme in Theme::ALL {
        assert_eq!(draw(theme, 3), draw(theme, 3));
        assert_ne!(
            draw(theme, 3).question,
            draw(theme, 4).question,
            "{theme:?}"
        );
    }
    let mut seen = BTreeSet::new();
    for n in 0..60 {
        seen.insert(draw(Theme::Implied, n).question);
    }
    assert!(seen.len() > 20, "varied");
}

/// The answer typed with the format of its solution is right, and one a little off is wrong.
#[test]
fn an_exercise_accepts_its_own_answer_and_refuses_another() {
    for theme in Theme::ALL {
        for n in 0..40 {
            let e = draw(theme, n);
            match &e.answer {
                Answer::Number { value, within, .. } => {
                    for text in [format!("{value}"), format!("{value:.3}").replace('.', ",")] {
                        assert_eq!(e.check(&text), Some(true), "{theme:?} {n}: {text}");
                    }
                    let off = value + within * 2.0 + 1.0;
                    assert_eq!(e.check(&format!("{off}")), Some(false), "{theme:?} {n}");
                    assert_eq!(e.check("abc"), None, "{theme:?} {n}");
                }
                Answer::Choice { options, right } => {
                    assert!(options.len() >= 2);
                    assert_eq!(e.check(&options[*right]), Some(true), "{theme:?}");
                    let wrong = (right + 1) % options.len();
                    assert_eq!(e.check(&options[wrong]), Some(false), "{theme:?}");
                    assert_eq!(e.check("rien"), None);
                }
            }
        }
    }
}

/// Filled, and the solution is there for all to read while the question and the hint do not
/// give it away.
#[test]
fn an_exercise_is_filled_and_its_hint_does_not_give_the_answer() {
    for theme in Theme::ALL {
        for n in 0..40 {
            let e = draw(theme, n);
            for text in [&e.question, &e.hint, &e.solution] {
                assert!(!text.contains(['{', '}']), "{theme:?}: {text}");
                assert!(!text.trim().is_empty());
            }
            if let Answer::Number { value, .. } = &e.answer {
                let shown = format!("{value:.3}");
                assert!(!e.hint.contains(&shown), "{theme:?}: {}", e.hint);
                assert!(e.solution.contains(&e.shown()), "{theme:?}: {}", e.solution);
            }
        }
    }
}

fn quote(text: &str) -> Quote {
    let (bid, offer) = text.split_once('/').unwrap();
    let price = |s: &str| s.parse().ok().map(|bp| Price { bp, mm: 1_000 });
    Quote {
        bid: price(bid),
        offer: price(offer),
    }
}

/// The exercises' answers are those of the engine: the arithmetic is written twice.
#[test]
fn answers_agree_with_the_implied_engine() {
    for n in 0..60 {
        let e = draw(Theme::Implied, n);
        let mut b = Board::new(BTreeMap::new());
        for (name, q) in &e.quotes {
            b.set(name.parse().unwrap(), quote(q));
        }
        let (target, side) = e.asked.clone().unwrap();
        let chain = b.implied(target.parse().unwrap(), side).unwrap();
        let Answer::Number { value, .. } = e.answer else {
            panic!()
        };
        assert!(
            (chain.bp - value).abs() < 1e-9,
            "{}: {}",
            e.question,
            chain.bp
        );
        let e = draw(Theme::Forward, n);
        if let (Answer::Number { value, .. }, Some((a, za, b, zb))) = (&e.answer, e.curve) {
            let f = infl_implied::Product::Forward { start: a, end: b }
                .level(|t| Some(if t == a { za } else { zb }))
                .unwrap();
            let long = long_from_forward(a, za, b, e.forward.unwrap_or(f)).unwrap();
            assert!(
                (value - f).abs() < 1e-6 || (value - long).abs() < 1e-6,
                "{e:?}"
            );
        }
    }
}

#[test]
fn a_score_is_mastered_by_five_first_try_answers_in_a_row_and_stays() {
    let mut p = MathsPrefs::default();
    let theme = Theme::Spread;
    for _ in 0..MASTERED - 1 {
        p.record(theme, true, false);
    }
    assert!(!p.mastered(theme));
    // Helped by a hint: it counts as an exercise, not towards the row, and does not break it.
    p.record(theme, true, true);
    assert!(!p.mastered(theme));
    p.record(theme, true, false);
    assert!(p.mastered(theme));
    p.record(theme, false, false);
    assert!(p.mastered(theme), "once mastered");
    let s = p.score(theme);
    assert_eq!((s.seen, s.right, s.run), (7, 6, 0));
    // A wrong answer starts the row again.
    for right in [true, true, false, true] {
        p.record(Theme::Zc, right, false);
    }
    assert_eq!(p.score(Theme::Zc).run, 1);
    assert!(!p.mastered(Theme::Zc));
}

#[test]
fn scores_are_kept_by_theme_and_an_unknown_one_stays() {
    let mut p = MathsPrefs::default();
    p.record(Theme::Fly, true, false);
    let text = serde_json::to_string(&p).unwrap();
    assert_eq!(serde_json::from_str::<MathsPrefs>(&text).unwrap(), p);
    let old: MathsPrefs = serde_json::from_str("{}").unwrap();
    assert_eq!(old, MathsPrefs::default());
    let newer: MathsPrefs = serde_json::from_str(
        r#"{"seed":5,"themes":{"later":{"seen":3,"right":2,"run":1,"mastered":false}}}"#,
    )
    .unwrap();
    assert!(serde_json::to_string(&newer).unwrap().contains("later"));
}

/// Who does what: a dealer bid for the 10s30s at 13 buys the spread from whoever hits it: the
/// hitter sells the 30y and buys the 10y.
#[test]
fn the_sides_of_a_spread_are_the_legs_of_the_spread() {
    let mut asked = BTreeSet::new();
    for n in 0..60 {
        let e = draw(Theme::Sides, n);
        let Answer::Choice { options, right } = &e.answer else {
            panic!()
        };
        let (bid_hit, leg) = e.sides.unwrap();
        let side = if bid_hit { Side::Sell } else { Side::Buy };
        let product: Product = e.quotes[0].0.parse().unwrap();
        let does = product
            .legs(side, 10, numbers().pv01(), |_| Some(210.0))
            .unwrap()
            .into_iter()
            .find(|l| l.tenor == leg)
            .unwrap()
            .side;
        let want = if does == Side::Buy {
            "achète"
        } else {
            "vends"
        };
        assert!(
            options[*right].contains(want),
            "{}: {}",
            e.question,
            options[*right]
        );
        asked.insert((bid_hit, leg));
    }
    assert!(asked.len() >= 4, "every case is drawn: {asked:?}");
}
