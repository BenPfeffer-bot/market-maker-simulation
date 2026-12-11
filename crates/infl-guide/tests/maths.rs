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
// The bond lessons read the engine's opening sheet of the shipped scenario (the BONDS panel),
// whose own golden is `infl-pricing/tests/bond_sheet.rs::golden_one_pair_from_the_scenario_files`:
// DBRI33 clean 93.920380, dirty (cash) 115.908578, real yield 0.989443 %, ratio 1.23295, z 36.68;
// DBR33 2.721908 %, z 12.68; iota 24.0, yield iota 25.39, swap breakeven 1.986332 %, breakeven
// 1.732465 %, breakeven carry −8.548 bp, the linker's carry −7.698 bp, the comparator's +0.850.
// Shown rounded: 93.920, 115.909, 0.989, 2.722, 173.2, 198.6, 25.4, 24.0, −7.7, 0.8, −8.5.
// Accrued 0.1 × 324/365 = 0.089. Fisher 1.027219 / 1.009894 − 1 = 171.5 bp, 1.7 under. The floor
// bites after a fall of 1 − 1/1.23295 = 18.9 %. The HICPxT linker of lowest ratio is BONOEI36,
// base 124.04667: 128.81194 / 124.04667 = 1.03842, 3.7 % from its floor. Eight linkers: France 4
// (OATI36 on the French CPI), Germany 2, Italy 1 (BTPEI33, two coupons a year), Spain 1. Fly
// 2 × 192.4 − 206.0 − 197.2 = −18.4; 25mm of a belly at 1,230 EUR/bp per mm, wings at 700 and
// 2,150: 25 × 1,230 / 2 / 700 = 21.96 → 22mm, / 2,150 = 7.15 → 7mm.
#[test]
fn golden_the_numbers_of_the_bond_lessons() {
    for n in [numbers(), Numbers::example()] {
        let v = n.vars();
        let got = |k: &str| v[k].clone();
        for (k, want) in [
            ("ex_coupon", "0.10"),
            ("ex_maturity", "15 avril 2033"),
            ("ratio", "1.23295"),
            ("clean", "93.920"),
            ("accrued", "0.089"),
            ("cash", "115.909"),
            ("floor_fall", "18.9"),
            ("young_code", "BONOEI36"),
            ("young_ratio", "1.03842"),
            ("young_fall", "3.7"),
            ("n_linkers", "8"),
            ("n_fr", "4"),
            ("n_de", "2"),
            ("n_it", "1"),
            ("n_es", "1"),
            ("frcpi_codes", "OATI36"),
            ("semiannual_codes", "BTPEI33"),
            ("cash_be", "173.2"),
            ("iota_y", "25.4"),
            ("iota_z", "24.0"),
            ("bfly", "-18.4"),
            ("wing_short", "22"),
            ("wing_long", "7"),
        ] {
            assert_eq!(got(k), want, "{k}");
        }
    }
}

// The lessons on the index are worked by the engine on the shipped fixings
// (`data/fixings/*.csv`), whatever the screen. January 2026 is the last month both indices have:
// HICPxT 128.15 against 126.11 in January 2025, 128.15 / 126.11 − 1 = 1.6176 %; FRCPI 119.30468
// against 119.01, 0.2476 %. A linker traded on Tuesday 3 March 2026 settles two TARGET days later,
// Thursday 5 March: day 5 of 31 reads December 2025 (128.91) plus (5 − 1)/31 = 0.1290 of the way
// to January 2026 (128.15), 128.91 − 0.129032 × 0.76 = 128.8119355, truncated at the sixth
// decimal and rounded at the fifth: 128.81194. A 10y swap traded that day starts on 5 March:
// base December 2025 (128.91), end December 2035. Seasonality over the ten years to January
// 2026, the last print out on 3 March, as the desk estimates it: the mean log change of each
// calendar month minus the mean of the twelve, January −0.7184 %, March +0.8139 %, July
// −0.4372 %; January to June sum to +0.6438 % in logs, an index rise of e^0.006438 − 1 =
// 0.6459 %, and half the log sum a year over two years, 32 bp. The January final came out on 25 February 2026, February's on
// 18 March (Eurostat release table, `infl-curves/src/releases.rs`).
#[test]
fn golden_the_numbers_of_the_index_lessons() {
    for n in [numbers(), Numbers::example()] {
        let v = n.vars();
        for (k, want) in [
            ("index_month", "janvier 2026"),
            ("hicp_last", "128.15"),
            ("hicp_yoy", "1.62"),
            ("fr_last", "119.30"),
            ("fr_yoy", "0.25"),
            ("day", "3 mars 2026"),
            ("settle", "5 mars 2026"),
            ("ref_first_of", "de décembre 2025"),
            ("ref_second_of", "de janvier 2026"),
            ("ref_first", "128.91"),
            ("ref_second", "128.15"),
            ("ref_weight", "0.1290"),
            ("ref_index", "128.81194"),
            ("swap_base_of", "de décembre 2025"),
            ("swap_base", "128.91"),
            ("swap_end_of", "de décembre 2035"),
            ("release_next_of", "de février 2026"),
            ("season_jan", "-0.72"),
            ("season_mar", "0.81"),
            ("season_jul", "-0.44"),
            ("season_june", "0.65"),
            ("season_be2", "32"),
            ("release_second", "25 février 2026"),
            ("release_next", "18 mars 2026"),
        ] {
            assert_eq!(v[k], want, "{k}");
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

/// Draws of the exercises on the index under seed 7, worked by hand. Index 3: 129.51 / 127.84 −
/// 1 = 1.3063 %. Lag: 10 October 2025 is day 10 of 31, July 2025 116.87 and August 117.17:
/// 116.87 + 9/31 × 0.30 = 116.9570968, truncated and rounded 116.95710. A swap traded on Thursday 9 September 2027
/// starts on Monday 13 September (TARGET), base June 2027. Seasonality 2: November −0.48 % and
/// December +0.93 % sum to 0.45 % in logs, a rise of e^0.0045 − 1 = 0.45101 %. Release 1: February 2026's final came out on 18 March, so on
/// 19 March it is out.
#[test]
fn golden_the_index_exercises() {
    let number = |t: Theme, n: u32| match draw(t, n).answer {
        Answer::Number { value, .. } => value,
        Answer::Choice { .. } => panic!("{t:?} {n}: a number"),
    };
    let choice = |t: Theme, n: u32| draw(t, n).shown();
    assert!((number(Theme::Index, 3) - 1.3063).abs() < 1e-3);
    let e = draw(Theme::Lag, 0);
    assert!(
        e.question.contains("10 octobre 2025") && e.question.contains("116.87 en juillet 2025")
    );
    assert!(
        (number(Theme::Lag, 0) - 116.95710).abs() < 1e-6,
        "{}",
        e.solution
    );
    assert!(draw(Theme::Lag, 2).question.contains("9 septembre 2027"));
    assert_eq!(choice(Theme::Lag, 2), "juin 2027");
    assert!((number(Theme::Seasonality, 2) - 0.451_014).abs() < 1e-6);
    assert!(draw(Theme::Release, 1).question.contains("19 mars 2026"));
    assert_eq!(choice(Theme::Release, 1), "oui");
}

/// Draws of the bond exercises under seed 7, worked by hand. Floor 0: base 106.23, reference
/// 129.18, 100 × 129.18 / 106.23 = 121.604. A reference under the base repays 100 exactly.
/// Issuers 4: DBRI33 is German.
#[test]
fn golden_the_bond_exercises() {
    let number = |e: &Exercise| match e.answer {
        Answer::Number { value, .. } => value,
        Answer::Choice { .. } => panic!("a number"),
    };
    let e = draw(Theme::Floor, 0);
    assert!(e.question.contains("106.23") && e.question.contains("129.18"));
    assert!((number(&e) - 121.604).abs() < 1e-3);
    let floored = (0..40).map(|n| draw(Theme::Floor, n));
    let floored: Vec<Exercise> = floored
        .filter(|e| (number(e) - 100.0).abs() < 1e-9)
        .collect();
    assert!(!floored.is_empty(), "the floor bites in some draws");
    let e = draw(Theme::Issuers, 4);
    assert!(e.question.contains("DBRI33"));
    assert_eq!(e.shown(), "Allemagne");
}

// The lessons on swaps and bonds, on the same sheet. DBRI33's DV01 per mm, ratio included,
// `dv01_per_mm` 812.95 → 813; 25 mm = 20,324. DBR33's 615.68 → 616 per mm. Point for point
// 20,324 / 615.68 = 33.0 mm; at a beta of 6 / 10 = 0.60, 19.8 → 20 mm. A 25 mm 10y swap at
// 920 EUR/bp per mm is 23,000: 23,000 / 812.95 = 28.3 → 28 mm of linker. DBRI33 has 7.1 years to
// run. Carry over a month at the repo, from the sheet: linker −7.7 bp, comparator 0.8, breakeven
// −8.5 (see the bond lessons above).
#[test]
fn golden_the_numbers_of_the_swap_and_bond_lessons() {
    for n in [numbers(), Numbers::example()] {
        let v = n.vars();
        for (k, want) in [
            ("ex_years", "7.1"),
            ("repo_spread", "0"),
            ("beta", "0.60"),
            ("beta_dv_linker", "20 324"),
            ("beta_dv_nominal", "616"),
            ("beta_full", "33"),
            ("beta_hedge", "20"),
            ("hedge_swap_dv", "23 000"),
            ("hedge_linker_dv", "813"),
            ("hedge_mm", "28"),
            ("carry_real", "-7.7"),
            ("carry_nominal", "0.8"),
            ("carry_be", "-8.5"),
        ] {
            assert_eq!(v[k], want, "{k}");
        }
    }
}

/// Draws of the swap-and-bond exercises under seed 7, worked by hand. Square 1: 88.2 − 57.0 =
/// 31.2 bp. Linker carry 1: bought Tuesday 20 February 2018, settled Thursday 22 February, the
/// reference is November 2017 102.02 + 21/28 × 0.35 = 102.28250; sold Tuesday 20 March, settled
/// Thursday 22 March, December 102.37 + 21/31 × (101.42 − 102.37) = 101.7264516 → 101.72645: it
/// falls, the January sales entering. Zero-par 1: 2y 199.5 over 10y 182.5, a falling curve: the coupon bond is
/// above. Hedge 0: 45 × 930 / 520 = 80.48 → 80 mm.
#[test]
fn golden_the_swap_and_bond_exercises() {
    let number = |e: &Exercise| match e.answer {
        Answer::Number { value, .. } => value,
        Answer::Choice { .. } => panic!("a number"),
    };
    let e = draw(Theme::Square, 1);
    assert!(e.question.contains("88.2") && e.question.contains("57.0"));
    assert!((number(&e) - 31.2).abs() < 1e-9);
    let e = draw(Theme::LinkerCarry, 1);
    for part in [
        "20 février 2018",
        "22 février 2018",
        "22 mars 2018",
        "102.02",
        "101.42",
    ] {
        assert!(e.question.contains(part), "{part}: {}", e.question);
    }
    assert!(e.solution.contains("102.28250"), "{}", e.solution);
    assert!(e.solution.contains("101.72645"), "{}", e.solution);
    assert_eq!(e.shown(), "il baisse");
    assert_eq!(draw(Theme::ZeroPar, 1).shown(), "au-dessus");
    let e = draw(Theme::Hedge, 0);
    assert!(e.question.contains("45 millions") && e.question.contains("930"));
    assert!((number(&e) - 80.0).abs() < 1e-9);
}

// Real and nominal, on the sheet: Fisher 171.5 bp, 1.7 under the simple 173.2 (see the bond
// lessons). DBRI33's `real_dv01_per_mm` 812.95 / 1.23295 = 659.4 → 659; 813 with its ratio. Draws under seed 7: Real 1,
// 1.03842 / 1.01441 − 1 = 236.7 bp; Real-yield 2, 100 / 1.0068⁵ = 96.668; Forecast 2, a higher
// risk premium lifts the breakeven.
#[test]
fn golden_the_real_yield_lessons_and_exercises() {
    for n in [numbers(), Numbers::example()] {
        let v = n.vars();
        for (k, want) in [
            ("fisher_be", "171.5"),
            ("fisher_gap", "1.7"),
            ("real_dv01", "659"),
            ("cash_dv01", "813"),
        ] {
            assert_eq!(v[k], want, "{k}");
        }
    }
    let number = |e: &Exercise| match e.answer {
        Answer::Number { value, .. } => value,
        Answer::Choice { .. } => panic!("a number"),
    };
    let e = draw(Theme::Real, 1);
    assert!(e.question.contains("3.842") && e.question.contains("1.441"));
    assert!((number(&e) - 236.69).abs() < 0.01);
    let e = draw(Theme::RealYield, 2);
    assert!(e.question.contains("5 ans") && e.question.contains("0.68"));
    assert!((number(&e) - 96.668).abs() < 1e-3);
    assert_eq!(draw(Theme::Forecast, 2).shown(), "il monte");
}

/// The seasonal factors are log changes: they add up, and the index moves by e^sum − 1. A sum
/// of 2 % is a rise of 2.0201 %: the checker wants the rise, and some draws are wide enough to
/// tell the two apart.
#[test]
fn the_seasonality_exercise_wants_the_move_of_the_index() {
    let mut apart = 0;
    for n in 0..80 {
        let e = draw(Theme::Seasonality, n);
        let words: Vec<&str> = e.question.split_whitespace().collect();
        let sum: f64 = words
            .windows(2)
            .filter(|w| w[1].trim_end_matches([',', '.']) == "%")
            .filter_map(|w| w[0].parse::<f64>().ok())
            .sum();
        let rise = 100.0 * (sum / 100.0).exp_m1();
        assert_eq!(e.check(&format!("{rise:.2}")), Some(true), "{}", e.question);
        if (rise - sum).abs() > 0.02 {
            apart += 1;
            assert_eq!(e.check(&format!("{sum:.2}")), Some(false), "{}", e.question);
        }
    }
    assert!(apart > 0, "no draw tells the sum from the rise");
}

/// The zero-par lesson reads the side off the screen. The shipped day opens inverted, 2y 225
/// over 10y 209: every rate before ten years above the 10y puts the coupon bond's breakeven,
/// an average of them, above the 10y zero-coupon. A curve on both sides of the 10y needs the
/// flows.
#[test]
fn the_zero_par_lesson_follows_the_curve_on_the_screen() {
    let t = MathsText::french();
    let says = |mids: [(u32, f64); 5]| {
        let pv01 = mids.map(|(n, _)| (y(n), 100.0 * f64::from(n)));
        let n = Numbers::new(
            mids.into_iter()
                .map(|(n, z)| (y(n), (z - 0.5, z + 0.5)))
                .collect(),
            pv01.into_iter().collect(),
        );
        assert!(n.live());
        t.lesson_steps(Theme::ZeroPar, &n).join(" ")
    };
    let rising = says([(2, 200.0), (5, 205.0), (9, 209.0), (10, 210.0), (30, 223.0)]);
    assert!(
        rising.contains("breakeven sous le zéro-coupon 10y"),
        "{rising}"
    );
    let inverted = says([(2, 225.0), (5, 215.0), (9, 210.0), (10, 209.0), (30, 212.0)]);
    assert!(
        inverted.contains("breakeven au-dessus du zéro-coupon 10y"),
        "{inverted}"
    );
    assert!(!inverted.contains("breakeven sous"), "{inverted}");
    let humped = says([(2, 200.0), (5, 215.0), (9, 212.0), (10, 210.0), (30, 220.0)]);
    assert!(!humped.contains("breakeven sous") && !humped.contains("breakeven au-dessus"));
    assert!(humped.contains("flux"), "{humped}");
}
