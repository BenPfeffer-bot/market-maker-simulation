//! `infl-cli guide`: the tutor beside the terminal desk. It looks at the desk and prints; it
//! never sends a command.

use std::path::Path;

use infl_core::{Bp8, EventRecord, Instrument, Party, SimTime};
use infl_data::ReplaySource;
use infl_guide::content::amount;
use infl_guide::{
    Action, Blocked, Content, Cue, Day, DeskView, Guide, LESSONS, Lesson, Look, Notice,
    PlatformPlan, Resting, Review, Target, Ticket, Tips, Tracker, Vars, lesson_named,
};
use infl_scenario::Scenario;
use infl_scenario::calendar::MacroCalendar;
use infl_sim::{PlatformView, Sim};

use crate::AnyResult;

pub const HELP: &str = "\
guide     lecons  liste    lecon rfq  commencer    suite  texte lu    passer  sauter l'étape
          arreter  quitter la leçon    objectifs  où tu en es    glossaire [mot]
astuces   vu  lue    jamais [nom]  ne plus voir celle-ci    astuces [on|off]";

/// Entries of the calendar less important than this are left out of the brief.
const IMPORTANT: u8 = 2;

/// The lesson `id`, or what there is.
pub fn lesson(id: &str) -> Result<&'static Lesson, String> {
    lesson_named(id).filter(|l| !l.desk_only()).ok_or_else(|| {
        let terminal = LESSONS.iter().filter(|l| !l.desk_only());
        let all: Vec<&str> = terminal.map(|l| l.id).collect();
        format!("no lesson `{id}` ({})", all.join(", "))
    })
}

/// What the player may see of the session.
pub fn desk_view(sim: &Sim<ReplaySource>) -> DeskView<'_> {
    let outrights = sim.player_orders().into_iter();
    let spreads = sim.player_spread_orders().into_iter();
    let resting = |on, side, px| Resting { on, side, px };
    let orders = outrights.map(|(i, o)| resting(Target::Outright(i), o.side, o.px));
    let touch = sim.pillars().iter().enumerate().filter_map(|(i, t)| {
        let touch = sim.order_book(i).touch_excluding(Party::Player)?;
        Some((Instrument::HicpZc(*t), touch))
    });
    // The best bid and offer of the listed spreads and flies, the player's own included: the
    // prices of their rows on SPREADS, which the lessons point at.
    let listed = sim.spreads().into_iter();
    let listed = listed.filter_map(|s| Some((s, sim.spread_book(s)?.touch()?)));
    let flies = sim.flies().into_iter();
    let flies = flies.filter_map(|f| Some((f, sim.fly_book(f)?.touch()?)));
    // The FR lines and the bond screens, the player's own included.
    let fr = sim.fr_lines().into_iter();
    let fr = fr.filter_map(|i| Some((i, sim.fr_book(i)?.touch()?)));
    let bonds = sim
        .bond_linkers()
        .into_iter()
        .filter_map(|code| sim.bond_screen(&code));
    let bonds = bonds.flat_map(|s| {
        let two = |b: Option<(Bp8, i64)>, o: Option<(Bp8, i64)>| Some((b?.0, o?.0));
        let linker = two(s.linker_bid, s.linker_offer).map(|t| (s.code.clone(), t));
        let be = two(s.be_bid, s.be_offer).map(|t| (format!("{}BE", s.code), t));
        linker.into_iter().chain(be)
    });
    let unanswered = sim.player_rfqs().into_iter();
    let unanswered = unanswered.filter(|r| !r.quotes.contains_key(&Party::Player));
    let (auction, platforms) = (sim.player_auction(), sim.platforms());
    DeskView {
        t: sim.time(),
        over: sim.is_over(),
        book: sim.player_book(),
        limits: sim.limits(),
        pnl: sim.player_total_pnl(),
        orders: orders
            .chain(spreads.map(|(s, o)| resting(Target::Spread(s), o.side, o.px)))
            .collect(),
        rfqs: unanswered
            .map(|r| Ticket {
                id: r.id,
                client: sim.client_label(r.client),
                instr: r.instr,
                side: r.client_side.opposite(),
                deadline: r.deadline,
            })
            .collect(),
        auction_open: auction.is_some(),
        dark: auction.as_ref().is_some_and(|a| a.dark),
        auction_lines: auction.map(|a| a.lines).unwrap_or_default(),
        invited: platforms.iter().any(PlatformView::asks_player),
        joined: platforms.iter().any(PlatformView::has_player),
        axes: sim.axes().iter().filter(|a| a.mine).count(),
        at_brokers: sim.player_shows().len(),
        touch: touch.collect(),
        spreads: listed.collect(),
        flies: flies.collect(),
        fr: fr.collect(),
        bonds: bonds.collect(),
        bonds_held: sim
            .player_bond_risk()
            .positions
            .into_iter()
            .filter_map(|p| match p.instr {
                Instrument::Bond(id) => Some((id, (p.code, p.face_mm))),
                _ => None,
            })
            .collect(),
    }
}

pub struct Coach {
    pub(crate) guide: Guide,
    pub(crate) tracker: Tracker,
    tips: Tips,
    /// The last tip printed, dismissed or not.
    last_tip: Option<&'static str>,
    content: Content,
    /// Today's entries: time, country, title.
    calendar: Vec<(Option<SimTime>, String, String)>,
}

impl Coach {
    pub fn new(s: &Scenario, sim: &Sim<ReplaySource>, dir: &Path) -> AnyResult<Self> {
        let mut prints: Vec<SimTime> = s.prints.iter().map(|p| p.time).collect();
        prints.sort_unstable();
        prints.dedup();
        let plan = |p: PlatformView| PlatformPlan {
            id: p.id,
            invites: p.invites_at,
            opens: p.opens_at,
            closes: p.closes_at,
            line: p.lines[0],
        };
        let platforms: Vec<PlatformPlan> = sim.platforms().into_iter().map(plan).collect();
        let windows = platforms.iter().map(|p| (p.opens, p.closes));
        let day = Day {
            start: s.session_start,
            end: s.session_end,
            prints,
            auctions: sim.auction_windows().into_iter().chain(windows).collect(),
            platforms,
            spreads: !sim.spreads().is_empty(),
            flies: !sim.flies().is_empty(),
            frcpi: sim.frcpi(),
            bonds: sim.bonds_on(),
            brokers: sim.config().brokers,
            banks: sim.bank(Party::Player).is_some(),
            macro_prints: sim.macro_on(),
            scenario: s.id.clone(),
        };
        let calendar = MacroCalendar::load(dir)?;
        let today = calendar.on(s.date);
        Ok(Self {
            guide: Guide::new(day.clone()),
            tracker: Tracker::new(day.clone()),
            tips: Tips::new(day),
            last_tip: None,
            content: Content::french(),
            // Titles only: no figure of the day.
            calendar: today
                .filter(|e| e.importance >= IMPORTANT)
                .map(|e| (e.time, e.country.clone(), e.title.clone()))
                .collect(),
        })
    }

    fn vars(&self, v: &DeskView) -> Vars {
        Vars::on(self.guide.day(), v)
    }

    /// Before the open.
    pub fn brief(&self, v: &DeskView) {
        let vars = self.vars(v);
        println!("── Brief du matin ──");
        println!("{}", vars.fill("Séance {open}–{close}."));
        let positions = v.book.positions();
        if positions.is_empty() {
            println!("Ta position : à plat.");
        }
        for (instr, mm) in positions {
            println!("Ta position : {instr} {mm:+} millions.");
        }
        println!("Calendrier :");
        for (t, country, title) in &self.calendar {
            let t = t.map_or("--:--".into(), |t| t.to_string()[..5].to_owned());
            println!("  {t}  {country}  {title}");
        }
        println!(
            "{}",
            vars.fill("  enchères du broker : {auctions} ; chiffres : {prints}")
        );
        println!(
            "{}",
            vars.fill(
                "Limites : {bucket_limit} euros par bp dans un bucket, {total_limit} au total, \
                 stop {stop_loss} euros, alerte à {warn} %."
            )
        );
        println!("Tes objectifs :");
        for g in self.tracker.review(v).goals {
            let name = self.content.say(&format!("{}.nom", g.id), &g.vars);
            let aim = self.content.say(&format!("{}.but", g.id), &g.vars);
            println!("  {name} ({:.0} points) : {aim}", g.max);
        }
        println!();
    }

    /// After the open: the lesson asked for, or the list.
    pub fn start(&mut self, lesson: Option<&'static Lesson>, v: &DeskView) {
        match lesson {
            Some(l) => {
                self.guide.begin(l, v);
                self.show(v);
            }
            None => self.list(),
        }
    }

    /// Takes in the events since the last call and the desk after them.
    pub fn update(&mut self, events: &[EventRecord], v: &DeskView) {
        self.guide.update(events, v);
        self.show(v);
        for check in self.tracker.update(events, v) {
            println!("── Point de {} ──", &check.t.to_string()[..5]);
            self.goals(&check);
        }
        self.tips.update(events, v);
        if let Some(cue) = self.tips.next_tip(v) {
            self.last_tip = Some(cue.tip.id);
            self.whisper(&cue, v);
        }
    }

    /// A view was opened by this line.
    pub fn looked(&mut self, words: &[&str], v: &DeskView) {
        let look = match words {
            ["s" | "screen"] => Look::Screen,
            ["r" | "risk" | "pnl"] => Look::Risk,
            ["rfqs"] => Look::Rfqs,
            ["orders"] => Look::Orders,
            _ => return,
        };
        self.guide.act(Action::Look(look), v);
        self.tips.looked(look);
        self.show(v);
    }

    /// Handles a line meant for the guide; false if it is not.
    pub fn handle(&mut self, words: &[&str], v: &DeskView) -> bool {
        match words {
            ["lecons"] => self.list(),
            ["lecon", id] => match lesson_named(id) {
                Some(l) if l.desk_only() => {
                    println!(
                        "  « {id} » se joue sur le bureau, `infl-app` : ses panneaux ne sont pas ici."
                    );
                }
                Some(l) => self.guide.begin(l, v),
                None => println!("  Pas de leçon « {id} » : tape `lecons`."),
            },
            ["suite" | "passer" | "arreter"] if self.guide.step().is_none() => {
                println!("  Aucune leçon en cours : tape `lecons`.");
            }
            ["suite"] => {
                let before = self.guide.step();
                self.guide.act(Action::Next, v);
                if self.guide.step() == before {
                    println!("  Cette étape attend un geste, pas une lecture (`passer` la saute).");
                }
            }
            ["passer"] => self.guide.skip_step(v),
            ["arreter"] => self.guide.leave(),
            ["objectifs"] => {
                let review = self.tracker.review(v);
                self.goals(&review);
            }
            ["glossaire"] => {
                let terms: Vec<&str> = self.content.glossary.iter().map(|e| &*e.term).collect();
                println!("  {}", terms.join(", "));
                self.guide.act(Action::Look(Look::Glossary), v);
            }
            ["glossaire", term @ ..] => {
                let term = term.join(" ");
                match self.content.lookup(&term) {
                    Some(e) => println!("  {} : {}", e.term, e.text),
                    None => println!("  Pas de « {term} » : tape `glossaire` pour la liste."),
                }
                self.guide.act(Action::Look(Look::Glossary), v);
            }
            ["vu"] => match self.tips.dismiss() {
                Some(_) => println!("  (astuce fermée)"),
                None => println!("  Aucune astuce affichée."),
            },
            ["jamais"] => match self.last_tip {
                Some(id) => self.never(id),
                None => println!("  Aucune astuce affichée."),
            },
            ["jamais", id] => self.never(id),
            ["astuces"] => {
                let on = if self.tips.is_on() {
                    "actives"
                } else {
                    "coupées"
                };
                println!("  Astuces {on}.");
                for id in self.tips.silenced() {
                    println!("    plus jamais : {id}");
                }
            }
            ["astuces", "on"] => self.tips.set_on(true),
            ["astuces", "off"] => self.tips.set_on(false),
            _ => {
                // A tip above the line typed for the desk has been read.
                self.tips.dismiss();
                return false;
            }
        }
        self.show(v);
        true
    }

    fn never(&mut self, id: &str) {
        if self.tips.never(id) {
            println!("  L'astuce {id} ne reviendra plus.");
        } else {
            println!("  Pas d'astuce « {id} ».");
        }
    }

    fn whisper(&self, cue: &Cue, v: &DeskView) {
        let w = self.content.tip(cue, &self.vars(v));
        println!("── Astuce ({}) ──", cue.tip.id);
        println!("  Situation : {}", w.situation);
        println!("  Réflexe : {}", w.reflex);
        println!("  Piège : {}", w.trap);
        println!("  Pourquoi : {}", w.why);
        println!("  ({})", w.grounds);
        println!("  `vu` la ferme, `jamais` ne la montre plus, `astuces off` les coupe toutes.");
    }

    /// After the close, or where the session was stopped.
    pub fn close(&mut self, v: &DeskView) {
        self.guide.leave();
        self.show(v);
        let review = self.tracker.review(v);
        println!("── Bilan ──");
        self.goals(&review);
        match review.score {
            Some(score) => println!("Note : {score:.0} sur 100."),
            None => println!("Séance arrêtée avant la clôture : pas de note."),
        }
    }

    fn goals(&self, r: &Review) {
        for g in &r.goals {
            let say = |part: &str| self.content.say(&format!("{}.{part}", g.id), &g.vars);
            println!(
                "  {} : {} points sur {:.0}. {}",
                say("nom"),
                amount(g.points),
                g.max,
                say("chiffres")
            );
            let line = |key: Option<&str>| key.map(|key| self.content.say(key, &g.vars));
            if let Some(well) = line(g.well) {
                println!("    bien : {well}");
            }
            if let Some(next) = line(g.try_next) {
                println!("    à essayer : {next}");
            }
        }
    }

    fn list(&self) {
        println!("Leçons (`lecon rfq` pour commencer) :");
        for l in LESSONS.iter().filter(|l| !l.desk_only()) {
            let text = self.content.lesson(l);
            let done = if self.guide.is_done(l.id) { "x" } else { " " };
            println!(
                "  [{done}] {:<11} {}{}. {}",
                l.id,
                text.title,
                self.mark(l),
                text.about
            );
        }
    }

    /// What is said after the title of a lesson on the protocol while it is off.
    fn mark(&self, l: &Lesson) -> &'static str {
        if l.brokers && !self.guide.day().brokers {
            " (quand les courtiers seront actifs)"
        } else {
            ""
        }
    }

    /// Prints what the guide has to say.
    fn show(&mut self, v: &DeskView) {
        let vars = self.vars(v);
        for n in self.guide.take_notices() {
            match n {
                Notice::Begin(l) => {
                    let text = self.content.lesson(l);
                    println!("── Leçon : {}{} ──", text.title, self.mark(l));
                    let terms = self.content.lesson_terms(l);
                    let terms: Vec<&str> = terms.iter().map(|e| &*e.term).collect();
                    println!("  Mots : {} (`glossaire mot`)", terms.join(", "));
                }
                Notice::Step(s) => {
                    println!("  Étape : {}", self.content.step_text(s.text_key, &vars));
                }
                Notice::Done { already: true, .. } => println!("  (c'est déjà le cas)"),
                Notice::Done { .. } => println!("  (fait)"),
                Notice::Skipped { why: None, .. } => println!("  (étape passée)"),
                Notice::Skipped { why: Some(why), .. } => println!("  (sauté : {})", reason(why)),
                Notice::Hint(s) => println!("  Indice : {}", self.content.hint(s.text_key, &vars)),
                Notice::Print => {
                    println!("  Un chiffre vient de sortir : les prix donnés avant sont retirés.");
                }
                Notice::End { lesson, complete } => {
                    let title = &self.content.lesson(lesson).title;
                    if complete {
                        println!("── Leçon terminée : {title} ──");
                    } else {
                        println!("── Leçon finie, des étapes manquent : {title} ──");
                    }
                }
                Notice::Left(l) => {
                    println!("── Leçon quittée : {} ──", self.content.lesson(l).title);
                }
            }
        }
    }
}

fn reason(why: Blocked) -> &'static str {
    match why {
        Blocked::StoppedOut => "ton stop est touché, tu ne peux plus que réduire",
        Blocked::TooLate => "trop tard aujourd'hui",
        Blocked::NothingToDo => "rien à faire ici",
        Blocked::DayOver => "la journée est finie",
        Blocked::Off => "pas dans cette séance",
    }
}

#[cfg(test)]
mod tests {
    use infl_core::{Bp8, Side};
    use infl_guide::Waits;

    use super::*;
    use crate::play::{Desk, PlayArgs, open};

    fn args(name: &str, seed: u64) -> PlayArgs {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let journal = format!("infl_guide_{}_{name}.jsonl", std::process::id());
        PlayArgs {
            no_platforms: false,
            scenario: "2026-03-03".into(),
            seed: Some(seed),
            scenarios_dir: root.join("scenarios"),
            fixings: root.join("data/fixings/hicpxt_ea_i15.csv"),
            journal: Some(std::env::temp_dir().join(journal)),
            no_auctions: false,
            no_spreads: false,
            bank: None,
            no_brokers: false,
            colour: false,
            quotes: false,
            policies: false,
            flies: false,
            frcpi: false,
            fr_fixings: root.join("data/fixings/frcpixt_fr_i15.csv"),
            bonds: false,
            nominals: false,
            iotas: false,
            switches: false,
            fixing_swaps: false,
            rolls: false,
            macro_prints: false,
        }
    }

    fn guided(name: &str, seed: u64) -> (Desk, PlayArgs) {
        let args = args(name, seed);
        (open(&args, Some(None)).unwrap(), args)
    }

    fn coach(d: &Desk) -> &Coach {
        d.coach.as_ref().unwrap()
    }

    fn step(d: &Desk) -> Option<&'static infl_guide::Step> {
        coach(d).guide.step()
    }

    /// Lines that close every position at market.
    fn flatten(d: &Desk) -> Vec<String> {
        let close = |(instr, mm): (Instrument, i64)| {
            let verb = if mm > 0 { "yours" } else { "mine" };
            format!("{verb} {instr} {}", mm.abs())
        };
        let positions = d.sim.player_book().positions();
        positions.into_iter().map(close).collect()
    }

    /// The touch of the others.
    fn touch(d: &Desk, instr: Instrument) -> Option<(Bp8, Bp8)> {
        desk_view(&d.sim).touch.get(&instr).copied()
    }

    /// The player's price at the touch on an RFQ.
    fn quote(d: &Desk, id: u64) -> Option<String> {
        let r = d.sim.rfq(id)?;
        let (bid, offer) = touch(d, r.instr)?;
        let px = match r.client_side {
            Side::Buy => offer,
            Side::Sell => bid,
        };
        Some(format!("q {id} {px}"))
    }

    /// What a player would type at this step.
    fn answer(d: &Desk, w: Waits) -> Vec<String> {
        let day = coach(d).guide.day().clone();
        let t = d.sim.time();
        let plan = || day.next_platform(t).expect("ahead");
        match w {
            Waits::Read => vec!["suite".into()],
            Waits::Look(l) => vec![
                match l {
                    Look::Screen => "s",
                    Look::Risk => "r",
                    Look::Rfqs => "rfqs",
                    Look::Orders => "orders",
                    Look::Glossary => "glossaire carry",
                    // No lesson of the terminal waits for them.
                    _ => "help",
                }
                .into(),
            ],
            Waits::AtRisk | Waits::FirstTrade => vec!["mine 10y 10".into()],
            Waits::Take(side) => vec![format!(
                "{} 10y 10",
                if side == Side::Buy { "mine" } else { "yours" }
            )],
            Waits::Flat | Waits::FlatFront => flatten(d),
            Waits::HedgedElsewhere => vec!["yours 7y 12".into()],
            Waits::SpreadTrade => vec!["yours 5s10s 10".into()],
            Waits::FlyTrade => vec!["lift 5s10s30s 10".into()],
            Waits::FrTrade => vec!["lift fr10y 10".into()],
            Waits::BondTrade => vec!["lift DBRI33 10".into()],
            Waits::TwoWay => {
                let ten: Instrument = Instrument::HicpZc("10y".parse().unwrap());
                let quote =
                    |(b, o): (Bp8, Bp8)| format!("10y {}/{} 10", Bp8(b.0 - 8), Bp8(o.0 + 8));
                touch(d, ten).map(quote).into_iter().collect()
            }
            Waits::NoOrders => vec!["cxl all".into()],
            // Of the desk's tutorial only.
            Waits::Did(_) | Waits::Resting | Waits::Over => vec!["help".into()],
            Waits::RfqOpen => vec!["n".into()],
            Waits::Quoted => {
                let open = desk_view(&d.sim).rfqs;
                let quotes: Vec<String> = open.iter().filter_map(|r| quote(d, r.id)).collect();
                if quotes.is_empty() {
                    vec!["n".into()]
                } else {
                    quotes
                }
            }
            Waits::Shown => {
                let ten: Instrument = Instrument::HicpZc("10y".parse().unwrap());
                let better = |(bid, _): (Bp8, Bp8)| format!("show 10y {} bid 25", Bp8(bid.0 + 1));
                touch(d, ten).map(better).into_iter().collect()
            }
            Waits::ShowOver => {
                let shows = d.sim.player_shows();
                let told = shows.iter().find(|s| s.told.is_some());
                vec![told.map_or("w 1s".into(), |s| format!("spin {}", s.id))]
            }
            Waits::Invited => vec![format!("until {}", plan().invites)],
            Waits::Joined => vec![format!("join {}", plan().id)],
            Waits::Interest if day.platforms.is_empty() => vec!["int 10y sell 10".into()],
            Waits::Interest => vec![format!("int #{} {} sell 10", plan().id, plan().line)],
            Waits::Axe => vec!["axe 10y sell 25".into()],
            Waits::AuctionOpen => {
                let (open, _) = day.next_auction(t).expect("ahead");
                vec![format!("until {open}")]
            }
            Waits::Print => vec![format!("until {}", day.next_print(t).expect("ahead"))],
            Waits::Settled | Waits::AuctionClose => vec!["w 30s".into()],
        }
    }

    /// Plays `lesson` to its end; returns every line typed.
    fn play_lesson(d: &mut Desk, lesson: &str) -> Vec<String> {
        let mut typed = vec![format!("lecon {lesson}")];
        d.handle(&typed[0]).unwrap();
        for _ in 0..400 {
            let Some(s) = step(d) else { return typed };
            let mut lines = answer(d, s.waits_for);
            lines.truncate(1);
            for line in &lines {
                d.handle(line).unwrap();
            }
            // Nothing came of it: no price, the market is thin.
            if step(d) == Some(s) {
                let more = "w 5s".to_owned();
                d.handle(&more).unwrap();
                lines.push(more);
            }
            typed.extend(lines);
        }
        panic!("{lesson}: stuck at {:?} at {}", step(d), d.sim.time());
    }

    #[test]
    fn a_scripted_player_completes_every_lesson() {
        for seed in [42, 84] {
            let name = format!("lessons{seed}");
            let (mut d, args) = guided(&name, seed);
            let mut typed = Vec::new();
            for l in LESSONS.iter().filter(|l| !l.desk_only()) {
                typed.extend(play_lesson(&mut d, l.id));
                assert!(
                    coach(&d).guide.is_done(l.id),
                    "seed {seed}: {} not complete at {}",
                    l.id,
                    d.sim.time()
                );
            }
            // The same commands without the guide give the same journal.
            let path = args.journal.clone().unwrap();
            let t = d.sim.time();
            let hash = d.finish().unwrap();
            let mut plain = args.clone();
            plain.journal = Some(path.with_extension("plain.jsonl"));
            let mut p = open(&plain, None).unwrap();
            let guide_only = ["lecon", "suite", "glossaire"];
            for line in &typed {
                let first = line.split_whitespace().next().unwrap_or("");
                if !guide_only.contains(&first) {
                    p.handle(line).unwrap();
                }
            }
            assert_eq!(p.sim.time(), t);
            assert_eq!(p.finish().unwrap(), hash, "seed {seed}");
            for path in [path, plain.journal.unwrap()] {
                std::fs::remove_file(path).unwrap();
            }
        }
    }

    /// Day of a player who does `turn` at each RFQ and at least every ten minutes.
    fn day_of(name: &str, seed: u64, turn: impl Fn(&mut Desk)) -> Review {
        let (mut d, args) = guided(name, seed);
        while !d.sim.is_over() {
            turn(&mut d);
            d.handle("w 10m").unwrap();
        }
        let review = coach(&d).tracker.review(&desk_view(&d.sim));
        std::fs::remove_file(args.journal.unwrap()).unwrap();
        review
    }

    /// Quotes at the touch the tickets it can carry, works out of its positions with resting
    /// orders at the touch, and in small clips when heavy, before the flash or late.
    fn diligent(d: &mut Desk) {
        const CARRIED: f64 = 60_000.0;
        for id in desk_view(&d.sim).rfqs.into_iter().map(|r| r.id) {
            let r = d.sim.rfq(id).expect("open").clone();
            let pv01 = d.sim.player_book().pv01_table().of(r.instr);
            let after = d.sim.player_book().dv01(r.instr)
                - r.client_side.sign() as f64 * r.size_mm as f64 * pv01;
            if after.abs() <= CARRIED
                && let Some(line) = quote(d, id)
            {
                d.handle(&line).unwrap();
            }
        }
        d.handle("cxl all").unwrap();
        let t = d.sim.time();
        let late = t > SimTime::from_hms(17, 0, 0);
        let flash = SimTime::from_hms(10, 0, 0) < t && t < SimTime::from_hms(10, 58, 0);
        let around = t >= SimTime::from_hms(10, 50, 0) && t < SimTime::from_hms(11, 6, 0);
        let book = d.sim.player_book();
        let carried: Vec<(Instrument, i64, f64)> = book
            .positions()
            .into_iter()
            .map(|(i, mm)| (i, mm, book.dv01(i).abs()))
            .collect();
        for (i, mm, dv01) in carried {
            let clip = mm.abs().min(10);
            let hurry = dv01 > 40_000.0 || late || (flash && i.tenor().n_years() < 10);
            if hurry {
                let verb = if mm > 0 { "yours" } else { "mine" };
                d.handle(&format!("{verb} {i} {clip}")).unwrap();
            } else if !around && let Some((bid, offer)) = touch(d, i) {
                let (verb, px) = if mm > 0 {
                    ("offer", offer)
                } else {
                    ("bid", bid)
                };
                d.handle(&format!("{verb} {i} {px} {}", mm.abs().min(25)))
                    .unwrap();
            }
        }
    }

    /// Does nothing.
    fn idle(_: &mut Desk) {}

    /// Builds 120mm of 10y (110k EUR/bp, under the warning) and holds it to the close.
    fn lucky(d: &mut Desk) {
        let ten = Instrument::HicpZc("10y".parse().unwrap());
        let held = d.sim.player_book().position(ten);
        if held < 120 {
            d.handle(&format!("mine 10y {}", 120 - held)).unwrap();
        }
    }

    #[test]
    fn on_the_shipped_day_work_scores_and_idling_or_betting_does_not() {
        for seed in [42, 7] {
            let work = day_of(&format!("work{seed}"), seed, diligent);
            let none = day_of(&format!("idle{seed}"), seed, idle);
            let most = std::cell::Cell::new(0);
            let bet = day_of(&format!("bet{seed}"), seed, |d| {
                let ten = Instrument::HicpZc("10y".parse().unwrap());
                most.set(d.sim.player_book().position(ten));
                lucky(d);
            });
            assert_eq!(most.get(), 120, "seed {seed}: the bet was not on");
            let score = |r: &Review| r.score.unwrap();
            assert!(score(&work) > 45.0, "seed {seed}: {work:?}");
            assert!(score(&none) < 1.0, "seed {seed}: {none:?}");
            assert!(score(&bet) < 5.0, "seed {seed}: {bet:?}");
        }
    }

    /// With the player's orders in it, its own quotes would be graded against themselves.
    #[test]
    fn the_touch_of_the_desk_is_that_of_the_others() {
        let (mut d, args) = guided("touch", 42);
        d.handle("until 08:30").unwrap();
        while d.sim.time() < SimTime::from_hms(8, 30, 0) {
            d.handle("until 08:30").unwrap();
        }
        let ten: Instrument = Instrument::HicpZc("10y".parse().unwrap());
        let (bid, offer) = touch(&d, ten).expect("two-sided");
        assert!(offer.0 - bid.0 > 2, "room for a better two-way");
        let (mine, theirs) = (Bp8(bid.0 + 1), Bp8(offer.0 - 1));
        d.handle(&format!("10y {mine}/{theirs} 10")).unwrap();
        // The player is the best of the whole book on both sides, and not in its touch.
        let book = d.sim.order_book(d.sim.pillar_of(ten).unwrap());
        assert_eq!(book.best(Side::Buy).map(|b| b.0), Some(mine));
        assert_eq!(book.best(Side::Sell).map(|b| b.0), Some(theirs));
        assert_eq!(touch(&d, ten), Some((bid, offer)));
        std::fs::remove_file(args.journal.unwrap()).unwrap();
    }

    /// The tips of a real day, all of it within the rules.
    #[test]
    fn tips_come_on_the_shipped_day() {
        let old = tips_of_the_day("tips", true);
        // A dealer showed a price against one of its orders.
        assert!(old.contains("courtier.check"), "{old:?}");
        let ids = tips_of_the_day("tips_platforms", false);
        for id in ["enchere.invitation", "axe.montrer"] {
            assert!(ids.contains(id), "{ids:?}");
        }
    }

    fn tips_of_the_day(name: &str, no_platforms: bool) -> std::collections::BTreeSet<&'static str> {
        let mut args = args(name, 42);
        args.no_platforms = no_platforms;
        let mut d = open(&args, Some(None)).unwrap();
        let mut seen: Vec<(SimTime, &'static str)> = Vec::new();
        while !d.sim.is_over() {
            diligent(&mut d);
            d.handle("w 1m").unwrap();
            let t = d.sim.time();
            let last = coach(&d).last_tip;
            if let Some(id) = last.filter(|id| seen.last().is_none_or(|(_, l)| l != id)) {
                seen.push((t, id));
            }
        }
        std::fs::remove_file(args.journal.unwrap()).unwrap();
        let ids: std::collections::BTreeSet<&str> = seen.iter().map(|(_, id)| *id).collect();
        eprintln!("{} tips, {ids:?}", seen.len());
        assert!(ids.len() >= 8, "{ids:?}");
        // The label of the client is the one the tip waits for.
        assert!(ids.contains("rfq.sait"), "{ids:?}");
        assert!(ids.contains("chiffre.surprise"), "{ids:?}");
        ids
    }

    /// The table of reference/assumptions.md.
    #[test]
    #[ignore = "measurement, run by hand: --ignored --nocapture measured"]
    fn measured_scores() {
        for seed in [42, 7, 1, 2, 3, 101, 102, 103, 104, 105] {
            let row = |r: Review| {
                let goals: Vec<String> =
                    r.goals.iter().map(|g| format!("{:.1}", g.points)).collect();
                let score = r.score.unwrap();
                eprintln!("{seed} {score:.1} pnl {:.0} [{}]", r.pnl, goals.join(" "));
            };
            row(day_of(&format!("mwork{seed}"), seed, diligent));
            row(day_of(&format!("midle{seed}"), seed, idle));
            row(day_of(&format!("mbet{seed}"), seed, lucky));
        }
    }
}
