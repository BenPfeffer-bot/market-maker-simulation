//! The lessons, in the order to play them. Their text is in `content/fr.toml`.

use infl_core::Side;
use infl_core::SimTime;

use crate::guide::Lesson;
use crate::step::{Look, Step, Waits};

/// Sim time before a hint.
const SOON: i64 = 2 * SimTime::MINUTE;
/// The same for what comes when it comes.
const LATE: i64 = 20 * SimTime::MINUTE;

const fn step(text_key: &'static str, waits_for: Waits) -> Step {
    Step {
        id: text_key,
        text_key,
        waits_for,
        hint_after: SOON,
        before_print: false,
    }
}

const fn late(text_key: &'static str, waits_for: Waits) -> Step {
    Step {
        hint_after: LATE,
        ..step(text_key, waits_for)
    }
}

const fn before_print(text_key: &'static str, waits_for: Waits) -> Step {
    Step {
        before_print: true,
        ..step(text_key, waits_for)
    }
}

const fn lesson(id: &'static str, steps: &'static [Step]) -> Lesson {
    Lesson {
        id,
        brokers: false,
        steps,
    }
}

pub static LESSONS: &[Lesson] = &[
    lesson(
        "ecran",
        &[
            step("ecran.prix", Waits::Read),
            step("ecran.voir", Waits::Look(Look::Screen)),
            step("ecran.mine", Waits::Take(Side::Buy)),
            step("ecran.yours", Waits::Take(Side::Sell)),
            step("ecran.anonyme", Waits::Read),
        ],
    ),
    lesson(
        "risque",
        &[
            step("risque.dv01", Waits::Read),
            step("risque.prendre", Waits::AtRisk),
            step("risque.voir", Waits::Look(Look::Risk)),
            step("risque.limites", Waits::Read),
            step("risque.plat", Waits::Flat),
        ],
    ),
    lesson(
        "rfq",
        &[
            step("rfq.demande", Waits::Read),
            late("rfq.attendre", Waits::RfqOpen),
            step("rfq.coter", Waits::Quoted),
            step("rfq.fin", Waits::Settled),
            step("rfq.cover", Waits::Read),
        ],
    ),
    lesson(
        "couverture",
        &[
            step("couverture.idee", Waits::Read),
            step("couverture.depart", Waits::Flat),
            step("couverture.prendre", Waits::AtRisk),
            step("couverture.autre", Waits::HedgedElsewhere),
            step("couverture.reste", Waits::Look(Look::Risk)),
            step("couverture.spread", Waits::Read),
            step("couverture.traiter", Waits::SpreadTrade),
            step("couverture.plat", Waits::Flat),
        ],
    ),
    lesson(
        "flash",
        &[
            step("flash.quoi", Waits::Read),
            before_print("flash.couper", Waits::FlatFront),
            before_print("flash.retirer", Waits::NoOrders),
            late("flash.sortie", Waits::Print),
            step("flash.apres", Waits::Read),
            step("flash.revenir", Waits::TwoWay),
            step("flash.ranger", Waits::NoOrders),
        ],
    ),
    lesson(
        "carry",
        &[
            step("carry.indice", Waits::Read),
            step("carry.echeance", Waits::Read),
            step("carry.portage", Waits::Read),
            step("carry.mots", Waits::Look(Look::Glossary)),
        ],
    ),
    lesson(
        "enchere",
        &[
            step("enchere.quoi", Waits::Read),
            late("enchere.invitation", Waits::Invited),
            step("enchere.rejoindre", Waits::Joined),
            late("enchere.attendre", Waits::AuctionOpen),
            step("enchere.sombre", Waits::Read),
            step("enchere.interet", Waits::Interest),
            late("enchere.fin", Waits::AuctionClose),
            step("enchere.tester", Waits::Read),
            step("enchere.axe", Waits::Axe),
        ],
    ),
    Lesson {
        brokers: true,
        ..lesson(
            "courtiers",
            &[
                step("courtiers.montrer", Waits::Read),
                step("courtiers.donner", Waits::Shown),
                step("courtiers.suite", Waits::ShowOver),
                step("courtiers.check", Waits::Read),
                step("courtiers.repeat", Waits::Read),
                step("courtiers.spin", Waits::Read),
            ],
        )
    },
];

pub fn lesson_named(id: &str) -> Option<&'static Lesson> {
    LESSONS.iter().find(|l| l.id == id)
}
