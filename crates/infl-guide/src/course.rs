//! The tutorial: the chapters to play before the first real game, in order. The core ones go
//! through every screen and command of a normal day; the others explore an option, which the
//! player may try or skip. Their text is in `content/fr.toml`.

use infl_core::{Command, Instrument};
use serde::{Deserialize, Serialize};

use crate::guide::Lesson;
use crate::lessons::{ACT, BAR, BID10, OFFER10, SCREEN, late, lesson, lesson_named, step};
use crate::maths::Theme;
use crate::step::{Did, Look, Menu, Spot, Waits};

/// What a chapter that may be skipped explores: an option of the game, or the basics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Feature {
    /// The market in four gestures, for a player who has never traded inflation. A player who
    /// skips it says they know it: what it teaches counts as taught for the chapters after.
    Basics,
    Spreads,
    Brokers,
    Platforms,
    Auctions,
    Voice,
    /// The broker's ZC flies.
    Flies,
    /// The French index, its swaps and the linkers.
    Linkers,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// To be played.
    Core,
    /// Tried or skipped, as the player wants.
    Explore(Feature),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Chapter {
    pub lesson: &'static Lesson,
    pub kind: Kind,
}

/// Where the player is in the tutorial, kept between two runs of the app.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tutorial {
    #[default]
    NotStarted,
    /// At this chapter, by id: a chapter is played again from its first step, on a new market.
    /// `replay`: played again after it was finished or skipped, so normal games stay open.
    Running {
        chapter: String,
        #[serde(default)]
        replay: bool,
    },
    Finished,
    Skipped,
}

impl Tutorial {
    /// Played to its end or skipped, once: normal games are open.
    pub fn opens_games(&self) -> bool {
        matches!(
            self,
            Self::Finished | Self::Skipped | Self::Running { replay: true, .. }
        )
    }

    /// Where the player is now, `next`, without closing again what this opened.
    pub fn then(&self, next: Tutorial) -> Tutorial {
        match next {
            Self::Running { chapter, .. } if self.opens_games() => Self::Running {
                chapter,
                replay: true,
            },
            next => next,
        }
    }

    /// The chapter to play first: the saved one, or the first one if this version has no such
    /// chapter.
    pub fn resume_at(&self) -> usize {
        match self {
            Self::Running { chapter, .. } => COURSE
                .iter()
                .position(|c| c.lesson.id == chapter)
                .unwrap_or(0),
            _ => 0,
        }
    }
}

const fn core(lesson: &'static Lesson) -> Chapter {
    Chapter {
        lesson,
        kind: Kind::Core,
    }
}

const fn explore(lesson: &'static Lesson, feature: Feature) -> Chapter {
    Chapter {
        lesson,
        kind: Kind::Explore(feature),
    }
}

const fn view(look: Look) -> Spot {
    Spot::View(look)
}

static PREMIERS: Lesson = lesson(
    "premiers",
    &[
        step("premiers.bienvenue", Waits::Read),
        step("premiers.swap", Waits::Read).learn(Theme::Zc),
        step("premiers.prix", Waits::Read).at(&[OFFER10, BID10]),
        step("premiers.euros", Waits::Read)
            .at(&[OFFER10])
            .learn(Theme::Dv01),
        step("premiers.acheter", Waits::FirstTrade).at(&[OFFER10, BAR]),
        step("premiers.position", Waits::Read).at(&[BID10]),
        step("premiers.pnl", Waits::Read).at(&[view(Look::Pnl), Spot::Pacer]),
        step("premiers.sortir", Waits::Flat).at(&[BID10, BAR]),
        step("premiers.suite", Waits::Read),
    ],
);

static BUREAU: Lesson = lesson(
    "bureau",
    &[
        step("bureau.bienvenue", Waits::Read),
        step("bureau.horloge", Waits::Read).at(&[Spot::Pacer]),
        step("bureau.commande", Waits::Read).at(&[BAR]),
        step("bureau.vite", Waits::Did(Did::Accel)).at(&[BAR]),
        step("bureau.pause", Waits::Did(Did::Pause)).at(&[BAR]),
        step("bureau.reprendre", Waits::Did(Did::Resume)).at(&[BAR]),
        step("bureau.runs", Waits::Read).at(&[SCREEN]),
        step("bureau.prix", Waits::Read).at(&[BID10]),
        step("bureau.idb", Waits::Look(Look::Idb)).at(ACT),
        step("bureau.profondeur", Waits::Read).at(&[view(Look::Idb)]),
        step("bureau.grille", Waits::Look(Look::Grid)).at(ACT),
        step("bureau.blotter", Waits::Look(Look::Rfqs)).at(ACT),
        step("bureau.chef", Waits::Look(Look::Messages)).at(ACT),
        step("bureau.ack", Waits::Did(Did::Ack)).at(&[BAR]),
        step("bureau.squawk", Waits::Look(Look::Squawk)).at(ACT),
        step("bureau.aide", Waits::Did(Did::Help)).at(&[BAR]),
        step("bureau.panneaux", Waits::Read).at(&[Spot::Menu(Menu::Panels)]),
        step("bureau.espaces", Waits::Read).at(&[Spot::Menu(Menu::Workspace)]),
        step("bureau.reglages", Waits::Read).at(&[Spot::Menu(Menu::Settings)]),
    ],
);

static ORDRES: Lesson = lesson(
    "ordres",
    &[
        step("ordres.poser", Waits::Resting).at(&[BID10, BAR]),
        step("ordres.voir", Waits::Look(Look::Orders)).at(ACT),
        step("ordres.annuler", Waits::NoOrders).at(&[view(Look::Orders), BAR]),
        step("ordres.deux", Waits::TwoWay).at(&[BID10, BAR]),
        step("ordres.ranger", Waits::NoOrders).at(&[BAR]),
        step("ordres.trades", Waits::Look(Look::Trades)).at(ACT),
    ],
);

static SPREADS: Lesson = lesson(
    "spreads",
    &[
        step("spreads.panneau", Waits::Look(Look::Spreads)).at(ACT),
        step("spreads.prix", Waits::Read)
            .at(&[Spot::Spread, view(Look::Spreads)])
            .learn(Theme::Spread),
        step("spreads.traiter", Waits::SpreadTrade)
            .at(&[Spot::Spread, view(Look::Spreads), BAR])
            .learn(Theme::Sides),
        step("spreads.ordres", Waits::Read).at(&[Spot::Spread, view(Look::Spreads), BAR]),
        step("spreads.matrice", Waits::Look(Look::Matrix)).at(ACT),
        step("spreads.plat", Waits::Flat).at(&[Spot::Dv01, BAR]),
    ],
);

static FLIES: Lesson = lesson(
    "flies",
    &[
        step("flies.panneau", Waits::Read)
            .at(&[Spot::Flies, view(Look::Spreads)])
            .learn(Theme::Fly),
        step("flies.lots", Waits::Read).at(&[BAR]),
        step("flies.traiter", Waits::FlyTrade).at(&[Spot::Flies, view(Look::Spreads), BAR]),
        step("flies.ordres", Waits::Read).at(&[Spot::Flies, view(Look::Spreads), BAR]),
        step("flies.plat", Waits::Flat).at(&[Spot::Dv01, BAR]),
    ],
);

const FR: Spot = Spot::FrLine;
const LINKER: Spot = Spot::Linker;

static LINKERS: Lesson = lesson(
    "linkers",
    &[
        step("linkers.francais", Waits::Read)
            .at(&[FR, view(Look::Screen)])
            .learn(Theme::Index),
        step("linkers.fr_traiter", Waits::FrTrade).at(&[FR, view(Look::Screen), BAR]),
        step("linkers.fr_ordres", Waits::Read).at(&[FR, view(Look::Screen), BAR]),
        step("linkers.feuille", Waits::Look(Look::Bonds))
            .at(ACT)
            .learn(Theme::Bonds),
        step("linkers.obligations", Waits::BondTrade)
            .at(&[LINKER, view(Look::Bonds), BAR])
            .learn(Theme::RealYield),
        step("linkers.point_mort", Waits::Read)
            .at(&[LINKER, view(Look::Bonds), BAR])
            .learn(Theme::Breakeven),
        step("linkers.plat", Waits::Flat).at(&[Spot::Dv01, BAR]),
    ],
);

static ENCHERES: Lesson = lesson(
    "encheres",
    &[
        step("encheres.panneau", Waits::Look(Look::Auction)).at(ACT),
        step("encheres.simples", Waits::Read).at(&[BAR]),
    ],
);

static COULEUR: Lesson = lesson(
    "couleur",
    &[
        step("couleur.panneau", Waits::Look(Look::Brokers)).at(ACT),
        step("couleur.demander", Waits::Read).at(&[BAR]),
        step("couleur.workup", Waits::Read).at(&[BAR]),
    ],
);

static VOIX: Lesson = lesson(
    "voix",
    &[
        step("voix.appels", Waits::Read).at(&[view(Look::Squawk)]),
        step("voix.langue", Waits::Did(Did::Voice)).at(&[BAR]),
        step("voix.muet", Waits::Read).at(&[BAR]),
    ],
);

static OUTILS: Lesson = lesson(
    "outils",
    &[
        step("outils.pnl", Waits::Look(Look::Pnl)).at(ACT),
        step("outils.livre", Waits::Look(Look::Book)).at(ACT),
        step("outils.activite", Waits::Look(Look::Activity)).at(ACT),
        step("outils.macro", Waits::Look(Look::Macro)).at(ACT),
        step("outils.news", Waits::Look(Look::News)).at(ACT),
        step("outils.brent", Waits::Look(Look::Brent)).at(ACT),
        step("outils.fiches", Waits::Look(Look::Sheets)).at(ACT),
        step("outils.bonds", Waits::Look(Look::Bonds)).at(ACT),
        step("outils.saison", Waits::Look(Look::Seasonality))
            .at(ACT)
            .learn(Theme::Seasonality),
        step("outils.maths", Waits::Look(Look::Maths)).at(ACT),
        step("outils.guide", Waits::Look(Look::Glossary)).at(ACT),
    ],
);

static CLOTURE: Lesson = lesson(
    "cloture",
    &[
        late("cloture.attendre", Waits::Over).at(&[Spot::Pacer]),
        step("cloture.debrief", Waits::Did(Did::Debrief)).at(&[BAR]),
        step("cloture.lire", Waits::Read),
        step("cloture.retour", Waits::Did(Did::Desk)).at(&[BAR]),
        step("cloture.fin", Waits::Read),
    ],
);

/// The course, in the order of the day: what waits for the flash comes before it.
pub static COURSE: &[Chapter] = &[
    explore(&PREMIERS, Feature::Basics),
    core(&BUREAU),
    core(&crate::LESSONS[0]), // ecran
    core(&ORDRES),
    core(&crate::LESSONS[1]), // risque
    core(&crate::LESSONS[2]), // rfq
    explore(&SPREADS, Feature::Spreads),
    explore(&FLIES, Feature::Flies),
    explore(&crate::LESSONS[7], Feature::Platforms), // enchere
    explore(&ENCHERES, Feature::Auctions),
    explore(&crate::LESSONS[8], Feature::Brokers), // courtiers
    explore(&COULEUR, Feature::Brokers),
    explore(&VOIX, Feature::Voice),
    explore(&LINKERS, Feature::Linkers),
    core(&crate::LESSONS[4]), // flash
    core(&OUTILS),
    core(&CLOTURE),
];

pub fn chapter_named(id: &str) -> Option<&'static Chapter> {
    COURSE.iter().find(|c| c.lesson.id == id)
}

/// The lessons of the course that are not in [`crate::LESSONS`].
pub fn own_lessons() -> impl Iterator<Item = &'static Lesson> {
    COURSE
        .iter()
        .map(|c| c.lesson)
        .filter(|l| lesson_named(l.id).is_none())
}

/// The steps that teach a command: by an example in their text or hint. Exhaustive, so that a
/// new command does not compile before it is taught.
pub fn teaches(c: &Command) -> &'static [&'static str] {
    let french = |i: &Instrument| matches!(i, Instrument::FrZc(_) | Instrument::FrEa(_));
    match c {
        Command::Post { instr, .. } | Command::TwoWay { instr, .. } if french(instr) => {
            &["linkers.fr_ordres"]
        }
        Command::Aggress { instr, .. } if french(instr) => &["linkers.fr_traiter"],
        Command::QuoteRfq { .. } | Command::PassRfq { .. } => &["rfq.coter"],
        Command::Post { .. } => &["ordres.poser"],
        Command::TwoWay { .. } => &["ordres.deux", "flash.revenir"],
        Command::Aggress { .. } => &["ecran.mine", "ecran.yours"],
        Command::Cancel { .. } => &["ordres.annuler"],
        Command::CancelAll => &["ordres.annuler", "flash.retirer"],
        Command::Interest { .. } | Command::PullInterest { .. } => &["encheres.simples"],
        Command::JoinPlatform { .. }
        | Command::DeclinePlatform { .. }
        | Command::LeavePlatform { .. } => &["enchere.rejoindre"],
        Command::PlatformInterest { .. }
        | Command::PullPlatform { .. }
        | Command::BondInterest { .. }
        | Command::PullBondInterest { .. } => &["enchere.interet"],
        Command::Axe { .. } => &["enchere.axe"],
        Command::AxeOff { .. }
        | Command::AxeDeal { .. }
        | Command::AxePass { .. }
        | Command::AxeQuote { .. } => &["enchere.questions"],
        Command::PostSpread { .. } | Command::TwoWaySpread { .. } => &["spreads.ordres"],
        Command::AggressSpread { .. } => &["spreads.traiter"],
        Command::PostFly { .. } | Command::TwoWayFly { .. } => &["flies.ordres"],
        Command::AggressFly { .. } => &["flies.traiter"],
        Command::BondPost { .. } => &["linkers.point_mort"],
        Command::BondAggress { .. } => &["linkers.obligations"],
        // shortcut: the fixings and rolls are not in the course yet; give them a step when a
        // lesson covers their platforms.
        Command::RatePost { .. } | Command::RateAggress { .. } => &[],
        Command::Show { .. } => &["courtiers.donner"],
        Command::Deal { .. } | Command::DealOnly { .. } | Command::Repeat { .. } => {
            &["courtiers.repondre"]
        }
        Command::Private { .. } | Command::Spin { .. } | Command::Withdraw { .. } => {
            &["courtiers.suite"]
        }
        Command::AskColour { .. } => &["couleur.demander"],
        Command::More { .. } | Command::NoMore { .. } | Command::Join { .. } => &["couleur.workup"],
    }
}

/// The steps that teach what the desk does without the market. Exhaustive.
pub fn teaches_did(d: Did) -> &'static [&'static str] {
    match d {
        Did::Pause => &["bureau.pause"],
        Did::Resume => &["bureau.reprendre"],
        Did::Accel => &["bureau.vite"],
        Did::Ack => &["bureau.ack"],
        Did::Help => &["bureau.aide"],
        Did::Voice => &["voix.langue"],
        Did::Mute => &["voix.muet"],
        Did::Debrief => &["cloture.debrief"],
        Did::Desk => &["cloture.retour"],
        // A click on a card, taught by the free lesson `macro`, not by the course.
        Did::NextCard => &[],
    }
}

/// The step of the course with this id, and its chapter.
pub fn step_named(id: &str) -> Option<(usize, &'static crate::Step)> {
    COURSE.iter().enumerate().find_map(|(i, c)| {
        let s = c.lesson.steps.iter().find(|s| s.id == id)?;
        Some((i, s))
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use infl_core::Side;

    use crate::step::Baseline;
    use crate::testkit::{Desk, y};
    use crate::view::Fact;

    /// The beginner's first trade: the step waits for ten millions long the 10y, however many
    /// fills it took. Another tenor bought is not it: the next steps speak of +10 on the 10y and
    /// sell it back.
    #[test]
    fn the_first_trade_waits_for_ten_millions_of_10y() {
        let step = PREMIERS.steps.iter().find(|s| s.id == "premiers.acheter");
        let waits = step.unwrap().waits_for;
        let holds = |d: &Desk| {
            let v = d.view();
            waits.by_state(&v, &Baseline::at(&v))
        };
        let mut d = Desk::new();
        let v = d.view();
        assert!(!waits.by_fact(&Fact::Took(Side::Buy), &v), "any lift");
        d.take(y(5), Side::Buy, 10);
        assert!(!holds(&d), "the 5y");
        d.take(y(10), Side::Buy, 6);
        assert!(!holds(&d), "six of the ten");
        d.take(y(10), Side::Buy, 4);
        assert!(holds(&d), "the other four");
    }

    #[test]
    fn every_chapter_is_there_once_and_the_shared_ones_are_the_right_ones() {
        let ids: Vec<&str> = COURSE.iter().map(|c| c.lesson.id).collect();
        let unique: BTreeSet<&str> = ids.iter().copied().collect();
        assert_eq!(unique.len(), ids.len());
        for (id, at) in [("ecran", 2), ("risque", 4), ("rfq", 5), ("flash", 14)] {
            assert_eq!(COURSE[at].lesson.id, id);
        }
        assert_eq!(
            chapter_named("enchere").unwrap().kind,
            Kind::Explore(Feature::Platforms)
        );
        assert_eq!(
            chapter_named("courtiers").unwrap().kind,
            Kind::Explore(Feature::Brokers)
        );
        assert_eq!(COURSE.last().unwrap().lesson.id, "cloture");
        // A fresh profile starts with the basics, which a player may skip.
        assert_eq!(
            COURSE[Tutorial::NotStarted.resume_at()].lesson.id,
            "premiers"
        );
        assert_eq!(COURSE[0].kind, Kind::Explore(Feature::Basics));
    }

    #[test]
    fn every_feature_has_a_chapter_to_try() {
        use Feature::*;
        for f in [
            Basics, Spreads, Brokers, Platforms, Auctions, Voice, Flies, Linkers,
        ] {
            assert!(COURSE.iter().any(|c| c.kind == Kind::Explore(f)), "{f:?}");
        }
    }

    #[test]
    fn every_step_said_to_teach_is_in_the_course() {
        let dids = [
            Did::Pause,
            Did::Resume,
            Did::Accel,
            Did::Ack,
            Did::Help,
            Did::Voice,
            Did::Mute,
            Did::Debrief,
            Did::Desk,
            Did::NextCard,
        ];
        for id in dids.iter().flat_map(|d| teaches_did(*d)) {
            assert!(step_named(id).is_some(), "{id}");
        }
    }

    /// One of each command; a new one fails to compile in [`teaches`] before it comes here.
    const EVERY: &[&str] = &[
        "q 12 244.875",
        "pass 12",
        "bid 10y 244.875 25",
        "10y 244.875/245.125 25",
        "lift 10y 25",
        "cxl 7",
        "cxl all",
        "int 10y buy 25",
        "pull 10y",
        "join 2",
        "decline 2",
        "leave 2",
        "int #2 10y buy 25",
        "pull #2",
        "axe 10y buy 25",
        "axe off 1",
        "axe deal 4",
        "axe pass 4",
        "axe quote 4 244.875",
        "bid 5s10s 8.5 25",
        "5s10s 8.5/9 25",
        "lift 5s10s 25",
        "bid 5s10s30s -3.5 10",
        "5s10s30s -4/-3 10",
        "lift 5s10s30s 10",
        "bid fr10y 190.5 10",
        "fr10y 190/190.5 10",
        "lift frea10y 10",
        "bid DBRI33 85.25 10",
        "hit OATEI29BE 10",
        "show 10y 245 bid 25",
        "deal 4",
        "mine",
        "repeat 4",
        "private 4",
        "spin 4",
        "withdraw 4",
        "ask 10y",
        "more 25",
        "no",
        "in",
    ];

    /// The commands between backticks of a step, as the desk shows it.
    fn shown(c: &crate::Content, id: &str) -> Vec<Command> {
        let s = &c.steps[id];
        let both = format!("{} {}", s.text, s.hint);
        let both = crate::content::Vars::example().fill(&both);
        let ticks = both.split('`').skip(1).step_by(2);
        ticks.filter_map(|t| t.parse().ok()).collect()
    }

    /// A step whose example trades or prices a line of this desk points at that line, not only
    /// at its panel: the row or price the player is to read.
    #[test]
    fn a_step_that_names_a_line_points_at_its_row() {
        let c = crate::Content::for_desk();
        let ours = |i: &Instrument| !matches!(i, Instrument::Bond(_));
        let names_a_line = |cmd: &Command| match cmd {
            Command::Post { instr, .. }
            | Command::TwoWay { instr, .. }
            | Command::Aggress { instr, .. } => ours(instr),
            Command::QuoteRfq { .. }
            | Command::PassRfq { .. }
            | Command::PostSpread { .. }
            | Command::TwoWaySpread { .. }
            | Command::AggressSpread { .. }
            | Command::PostFly { .. }
            | Command::TwoWayFly { .. }
            | Command::AggressFly { .. }
            | Command::BondPost { .. }
            | Command::BondAggress { .. }
            | Command::Show { .. } => true,
            _ => false,
        };
        let mut blind = Vec::new();
        let all = crate::LESSONS.iter().chain(own_lessons());
        for s in all.flat_map(|l| l.steps) {
            let named = shown(&c, s.text_key).iter().any(names_a_line);
            if named && !s.spots.iter().any(|p| p.is_row()) {
                blind.push(s.id);
            }
        }
        assert!(blind.is_empty(), "{blind:?}");
    }

    #[test]
    fn every_command_is_taught_by_an_example_in_its_steps() {
        let c = crate::Content::for_desk();
        let mut kinds = BTreeSet::new();
        for line in EVERY {
            let cmd: Command = line.parse().unwrap_or_else(|e| panic!("{line}: {e:?}"));
            // The French lines are taught apart from the euro ones.
            let market = match &cmd {
                Command::Post { instr, .. }
                | Command::TwoWay { instr, .. }
                | Command::Aggress { instr, .. } => format!("{:?}", instr.index()),
                _ => String::new(),
            };
            kinds.insert(format!("{:?}{market}", std::mem::discriminant(&cmd)));
            for id in teaches(&cmd) {
                assert!(step_named(id).is_some(), "{id}");
                let same = |s: &Command| std::mem::discriminant(s) == std::mem::discriminant(&cmd);
                assert!(shown(&c, id).iter().any(same), "{id} shows no `{line}`");
            }
        }
        assert_eq!(kinds.len(), EVERY.len(), "one example per command");
    }

    #[test]
    fn progress_resumes_at_its_chapter_or_at_the_start() {
        let running = |c: &str, replay| Tutorial::Running {
            chapter: c.into(),
            replay,
        };
        let at = |c: &str| running(c, false).resume_at();
        assert_eq!(at("rfq"), 5);
        assert_eq!(at("gone"), 0);
        assert_eq!(Tutorial::NotStarted.resume_at(), 0);
        assert!(!Tutorial::NotStarted.opens_games() && !running("rfq", false).opens_games());
        assert!(Tutorial::Skipped.opens_games() && Tutorial::Finished.opens_games());
        let json = serde_json::to_string(&running("rfq", false)).unwrap();
        let back = serde_json::from_str::<Tutorial>(&json).unwrap();
        assert_eq!(back, running("rfq", false));
        // Saved before a replay was told apart.
        let old = serde_json::from_str::<Tutorial>(r#"{"Running":{"chapter":"rfq"}}"#);
        assert_eq!(old.unwrap(), running("rfq", false));
    }

    #[test]
    fn a_replay_keeps_normal_games_open_to_its_end() {
        let replay = Tutorial::Finished.then(Tutorial::Running {
            chapter: "rfq".into(),
            replay: false,
        });
        assert!(replay.opens_games());
        assert_eq!(replay.then(Tutorial::Finished), Tutorial::Finished);
        let first = Tutorial::NotStarted.then(Tutorial::Running {
            chapter: "rfq".into(),
            replay: false,
        });
        assert!(!first.opens_games());
    }
}
