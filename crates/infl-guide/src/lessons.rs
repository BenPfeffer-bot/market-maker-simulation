//! The lessons, in the order to play them. Their text is in `content/fr.toml`.

use infl_core::Side;
use infl_core::SimTime;

use crate::guide::Lesson;
use crate::maths::Theme;
use crate::step::{Did, Look, Spot, Step, Waits};

/// Sim time before a hint.
pub(crate) const SOON: i64 = 2 * SimTime::MINUTE;
/// The same for what comes when it comes.
pub(crate) const LATE: i64 = 20 * SimTime::MINUTE;

pub(crate) const fn step(text_key: &'static str, waits_for: Waits) -> Step {
    Step {
        id: text_key,
        text_key,
        waits_for,
        hint_after: SOON,
        before_print: false,
        spots: &[],
        maths: None,
    }
}

pub(crate) const fn late(text_key: &'static str, waits_for: Waits) -> Step {
    Step {
        hint_after: LATE,
        ..step(text_key, waits_for)
    }
}

pub(crate) const fn before_print(text_key: &'static str, waits_for: Waits) -> Step {
    Step {
        before_print: true,
        ..step(text_key, waits_for)
    }
}

pub(crate) const fn lesson(id: &'static str, steps: &'static [Step]) -> Lesson {
    Lesson {
        id,
        brokers: false,
        macro_day: None,
        steps,
    }
}

/// Spots of the steps.
pub(crate) const BAR: Spot = Spot::CommandBar;
pub(crate) const ACT: &[Spot] = &[Spot::Action];
pub(crate) const SCREEN: Spot = Spot::View(Look::Screen);
pub(crate) const RFQS: &[Spot] = &[Spot::View(Look::Rfqs)];
const RESULT: &[Spot] = &[Spot::RfqResult, Spot::View(Look::Rfqs)];
pub(crate) const BID10: Spot = Spot::Price {
    years: 10,
    side: Side::Buy,
};
pub(crate) const OFFER10: Spot = Spot::Price {
    years: 10,
    side: Side::Sell,
};

pub static LESSONS: &[Lesson] = &[
    lesson(
        "ecran",
        &[
            step("ecran.prix", Waits::Read)
                .at(&[BID10, OFFER10])
                .learn(Theme::Zc),
            step("ecran.voir", Waits::Look(Look::Screen)).at(ACT),
            step("ecran.mine", Waits::Take(Side::Buy)).at(&[OFFER10, BAR]),
            step("ecran.yours", Waits::Take(Side::Sell)).at(&[BID10, BAR]),
            step("ecran.anonyme", Waits::Read).at(&[Spot::View(Look::Idb), SCREEN]),
        ],
    ),
    lesson(
        "risque",
        &[
            step("risque.dv01", Waits::Read)
                .at(&[Spot::Dv01])
                .learn(Theme::Dv01),
            step("risque.prendre", Waits::AtRisk).at(&[OFFER10, BAR]),
            step("risque.voir", Waits::Look(Look::Risk)).at(ACT),
            step("risque.limites", Waits::Read).at(&[Spot::View(Look::Risk)]),
            step("risque.plat", Waits::Flat).at(&[Spot::Dv01, BAR]),
        ],
    ),
    lesson(
        "rfq",
        &[
            step("rfq.demande", Waits::Read).at(RFQS),
            late("rfq.attendre", Waits::RfqOpen).at(&[Spot::View(Look::Rfqs), Spot::Pacer]),
            step("rfq.coter", Waits::Quoted).at(&[Spot::Rfq, Spot::View(Look::Rfqs), BAR]),
            step("rfq.fin", Waits::Settled).at(RESULT),
            step("rfq.cover", Waits::Read).at(RESULT),
        ],
    ),
    lesson(
        "couverture",
        &[
            step("couverture.idee", Waits::Read),
            step("couverture.depart", Waits::Flat).at(&[Spot::Dv01, BAR]),
            step("couverture.prendre", Waits::AtRisk).at(&[OFFER10, BAR]),
            step("couverture.autre", Waits::HedgedElsewhere)
                .at(&[Spot::Dv01, BAR])
                .learn(Theme::Dv01),
            step("couverture.reste", Waits::Look(Look::Risk)).at(ACT),
            step("couverture.spread", Waits::Read).learn(Theme::Spread),
            step("couverture.traiter", Waits::SpreadTrade).at(&[
                Spot::Spread,
                Spot::View(Look::Spreads),
                BAR,
            ]),
            step("couverture.plat", Waits::Flat).at(&[Spot::Dv01, BAR]),
        ],
    ),
    lesson(
        "flash",
        &[
            step("flash.quoi", Waits::Read)
                .at(&[Spot::View(Look::Macro), Spot::Pacer])
                .learn(Theme::Release),
            before_print("flash.couper", Waits::FlatFront).at(&[Spot::Dv01, BAR]),
            before_print("flash.retirer", Waits::NoOrders).at(&[BAR]),
            late("flash.sortie", Waits::Print).at(&[Spot::Pacer]),
            step("flash.apres", Waits::Read).at(&[SCREEN]),
            step("flash.revenir", Waits::TwoWay).at(&[BID10, BAR]),
            step("flash.ranger", Waits::NoOrders).at(&[BAR]),
        ],
    ),
    // The training day of synthetic prints (scenarios/2026-03-03-training), with `macro` on.
    Lesson {
        macro_day: Some("2026-03-03-training"),
        ..lesson(
            "macro",
            &[
                // For the next print, as `macro.couper`: too late once it is out.
                before_print("macro.carte", Waits::Did(Did::NextCard))
                    .at(&[Spot::View(Look::Macro)]),
                before_print("macro.fil", Waits::Look(Look::News)).at(ACT),
                before_print("macro.couper", Waits::FlatFront).at(&[Spot::Dv01, BAR]),
                late("macro.sortie", Waits::Print).at(&[Spot::Pacer]),
                step("macro.lire", Waits::Read).at(&[SCREEN, Spot::View(Look::Macro)]),
                step("macro.read_across", Waits::Read).at(&[Spot::View(Look::Macro)]),
                late("macro.debrief", Waits::Did(Did::Debrief)).at(&[BAR]),
            ],
        )
    },
    lesson(
        "carry",
        &[
            step("carry.indice", Waits::Read).learn(Theme::Lag),
            step("carry.echeance", Waits::Read),
            step("carry.portage", Waits::Read).learn(Theme::Carry),
            step("carry.mots", Waits::Look(Look::Glossary)).at(ACT),
        ],
    ),
    lesson(
        "enchere",
        &[
            step("enchere.quoi", Waits::Read).at(&[Spot::View(Look::Auction)]),
            late("enchere.invitation", Waits::Invited).at(&[Spot::Pacer]),
            step("enchere.rejoindre", Waits::Joined).at(&[BAR]),
            late("enchere.attendre", Waits::AuctionOpen).at(&[Spot::Pacer]),
            step("enchere.sombre", Waits::Read).at(&[Spot::View(Look::Auction)]),
            step("enchere.interet", Waits::Interest).at(&[Spot::View(Look::Auction), BAR]),
            late("enchere.fin", Waits::AuctionClose).at(&[Spot::View(Look::Auction), Spot::Pacer]),
            step("enchere.tester", Waits::Read),
            step("enchere.axe", Waits::Axe).at(&[BAR]),
            step("enchere.questions", Waits::Read).at(&[Spot::View(Look::Auction)]),
        ],
    ),
    Lesson {
        brokers: true,
        ..lesson(
            "courtiers",
            &[
                step("courtiers.montrer", Waits::Read),
                step("courtiers.donner", Waits::Shown).at(&[BID10, BAR]),
                step("courtiers.suite", Waits::ShowOver).at(&[Spot::View(Look::Brokers), BAR]),
                step("courtiers.check", Waits::Read),
                step("courtiers.repeat", Waits::Read),
                step("courtiers.spin", Waits::Read),
                step("courtiers.repondre", Waits::Read).at(&[BAR]),
            ],
        )
    },
];

pub fn lesson_named(id: &str) -> Option<&'static Lesson> {
    LESSONS.iter().find(|l| l.id == id)
}

#[cfg(test)]
mod tests {
    use infl_core::{Event, MacroPrint, PrintKind};

    use super::*;
    use crate::guide::{Guide, Notice};
    use crate::step::{Action, Blocked};
    use crate::testkit::{Desk, at, day, rec, y};

    /// Only the lesson `macro` needs the macro prints, those of the day it names.
    #[test]
    fn only_the_macro_lesson_needs_the_macro_prints() {
        let off = crate::view::Day {
            scenario: "2026-03-03-training".into(),
            ..day()
        };
        let on = crate::view::Day {
            macro_prints: true,
            ..off.clone()
        };
        // 3 March has a macro.toml, without a print.
        let other = crate::view::Day {
            scenario: "2026-03-03".into(),
            ..on.clone()
        };
        let t = at(10, 30);
        assert!(!lesson_named("macro").unwrap().playable(&other, t));
        let not_now: Vec<&str> = LESSONS
            .iter()
            .filter(|l| !l.playable(&off, t))
            .map(|l| l.id)
            .collect();
        assert_eq!(not_now, ["macro"]);
        assert!(LESSONS.iter().all(|l| l.playable(&on, t)));
        let macro_day = lesson_named("macro").and_then(|l| l.macro_day);
        assert_eq!(macro_day, Some("2026-03-03-training"));
    }

    /// After the last print there is no card to open: the lesson is not offered. Begun all the
    /// same, or with its print let pass on the card, it goes on with that print, what was for
    /// before it too late, as the flash lesson does.
    #[test]
    fn the_macro_lesson_needs_a_print_still_to_come() {
        let on = crate::view::Day {
            macro_prints: true,
            scenario: "2026-03-03-training".into(),
            ..day()
        };
        let lesson = lesson_named("macro").unwrap();
        assert!(lesson.playable(&on, at(10, 30)));
        assert!(!lesson.playable(&on, at(11, 0)), "its last print is out");
        let late = |n: &[Notice]| -> Vec<&str> {
            n.iter()
                .filter_map(|n| match n {
                    Notice::Skipped {
                        step,
                        why: Some(Blocked::TooLate),
                    } => Some(step.id),
                    _ => None,
                })
                .collect()
        };
        let mut d = Desk::new();
        d.t = at(10, 30);
        let mut g = Guide::new(on.clone());
        g.begin(lesson, &d.view());
        assert_eq!(g.step().map(|s| s.id), Some("macro.carte"));
        d.t = at(11, 0);
        let print = MacroPrint {
            id: "SYN_DE_FLASH".into(),
            kind: PrintKind::DeHicpFlash,
            actual: 2.2,
            consensus: 2.0,
            prior: 2.1,
        };
        g.update(&[rec(d.t, Event::MacroRelease(print))], &d.view());
        assert_eq!(g.step().map(|s| s.id), Some("macro.lire"));
        let before = ["macro.carte", "macro.fil", "macro.couper"];
        assert_eq!(late(&g.take_notices()), before);
        d.t = at(12, 0);
        let mut g = Guide::new(on);
        g.begin(lesson, &d.view());
        assert_eq!(g.step().map(|s| s.id), Some("macro.lire"), "not stuck");
        let n = g.take_notices();
        assert_eq!(late(&n), [&before[..], &["macro.sortie"]].concat());
    }

    /// The lesson `macro` played as a player would on the testkit's desk (a print at 11:00):
    /// every step done, none skipped.
    #[test]
    fn lesson_macro_runs_to_the_end() {
        let mut d = Desk::new();
        // 100mm of 5y: 50 000 EUR/bp in the front, over what the head of desk accepts.
        d.take(y(5), Side::Buy, 100);
        d.t = at(10, 30);
        let lesson = lesson_named("macro").unwrap();
        // Its card, wire and debrief are the desk's: the terminal does not offer it.
        let desk_only: Vec<&str> = LESSONS
            .iter()
            .filter(|l| l.desk_only())
            .map(|l| l.id)
            .collect();
        assert_eq!(desk_only, ["macro"]);
        let mut g = Guide::new(day());
        g.begin(lesson, &d.view());
        let now = |g: &Guide| g.step().map(|s| s.id);
        assert_eq!(now(&g), Some("macro.carte"));
        g.act(Action::Next, &d.view());
        assert_eq!(
            now(&g),
            Some("macro.carte"),
            "reading is not opening the card"
        );
        g.act(Action::Look(Look::Macro), &d.view());
        assert_eq!(
            now(&g),
            Some("macro.carte"),
            "opening the panel is not opening the card"
        );
        g.act(Action::Did(Did::NextCard), &d.view());
        assert_eq!(now(&g), Some("macro.fil"));
        g.act(Action::Look(Look::News), &d.view());
        assert_eq!(now(&g), Some("macro.couper"));
        d.take(y(5), Side::Sell, 100);
        g.update(&[], &d.view());
        assert_eq!(now(&g), Some("macro.sortie"));
        d.t = at(11, 0);
        let print = MacroPrint {
            id: "SYN_DE_FLASH".into(),
            kind: PrintKind::DeHicpFlash,
            actual: 2.2,
            consensus: 2.0,
            prior: 2.1,
        };
        g.update(&[rec(d.t, Event::MacroRelease(print))], &d.view());
        assert_eq!(now(&g), Some("macro.lire"));
        g.act(Action::Next, &d.view());
        assert_eq!(now(&g), Some("macro.read_across"));
        g.act(Action::Next, &d.view());
        assert_eq!(now(&g), Some("macro.debrief"));
        (d.t, d.over) = (at(18, 30), true);
        g.update(&[], &d.view());
        assert_eq!(
            now(&g),
            Some("macro.debrief"),
            "the close is not the debrief"
        );
        g.act(Action::Did(Did::Debrief), &d.view());
        assert_eq!(now(&g), None);
        assert!(g.is_done("macro"));
        let n = g.take_notices();
        assert!(
            !n.iter().any(|n| matches!(n, Notice::Skipped { .. })),
            "{n:?}"
        );
        let done = n
            .iter()
            .filter(|n| matches!(n, Notice::Done { .. }))
            .count();
        assert_eq!(done, lesson.steps.len());
        assert_eq!(
            n.last(),
            Some(&Notice::End {
                lesson,
                complete: true
            })
        );
    }
}
