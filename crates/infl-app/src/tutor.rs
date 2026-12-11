//! The tutor of a session: lessons, goals of the day and tips, over what the player may see.
//!
//! It is fed by [`desk_view`], never by the app's own view model, which holds the prints of the
//! day. It gives no command and writes no event: the journal is the same without it.

use std::collections::{BTreeSet, VecDeque};

use infl_core::{Bp8, EventRecord, Instrument, Party, SimTime};
use infl_data::ReplaySource;
use infl_guide::{
    Action, Blocked, COURSE, Content, Cue, Day, DeskView, Did, Guide, Kind, Lesson, Look, Notice,
    PlatformPlan, Resting, Review, SERIOUS, Target, Ticket, Tips, Tracker, Tutorial, Vars,
};
use infl_scenario::Scenario;
use infl_sim::{PlatformView, Sim};
use serde::{Deserialize, Serialize};

/// Lines kept of what the lesson said.
const SAID: usize = 4;

/// What the tutor may see of the session.
pub fn desk_view(sim: &Sim<ReplaySource>) -> DeskView<'_> {
    let resting = |on, side, px| Resting { on, side, px };
    let outrights = sim.player_orders().into_iter();
    let outrights = outrights.map(|(i, o)| resting(Target::Outright(i), o.side, o.px));
    let spreads = sim.player_spread_orders().into_iter();
    let spreads = spreads.map(|(s, o)| resting(Target::Spread(s), o.side, o.px));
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
    // The FR lines and the bond screens, the player's own included, as RUNS and BONDS show them.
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
        // Those left in the books at the close are no longer anybody's.
        orders: match sim.is_over() {
            true => Vec::new(),
            false => outrights.chain(spreads).collect(),
        },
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

/// When the auctions of the day open and close, platforms or not.
pub fn auctions(sim: &Sim<ReplaySource>, end: SimTime) -> Vec<(SimTime, SimTime)> {
    let platforms = plans(sim, end).into_iter().map(|p| (p.opens, p.closes));
    sim.auction_windows().into_iter().chain(platforms).collect()
}

/// The platforms that are over by `end`.
pub fn plans(sim: &Sim<ReplaySource>, end: SimTime) -> Vec<PlatformPlan> {
    let all = sim.platforms().into_iter().filter(|p| p.closes_at <= end);
    let plan = |p: PlatformView| PlatformPlan {
        id: p.id,
        invites: p.invites_at,
        opens: p.opens_at,
        closes: p.closes_at,
        line: p.lines[0],
    };
    all.map(plan).collect()
}

/// The programme of the day: when, never what.
pub fn programme(s: &Scenario, sim: &Sim<ReplaySource>) -> Day {
    let mut prints: Vec<SimTime> = s.prints.iter().map(|p| p.time).collect();
    prints.sort_unstable();
    prints.dedup();
    Day {
        start: s.session_start,
        end: s.session_end,
        prints,
        auctions: auctions(sim, s.session_end),
        platforms: plans(sim, s.session_end),
        spreads: !sim.spreads().is_empty(),
        flies: !sim.flies().is_empty(),
        frcpi: sim.frcpi(),
        bonds: sim.bonds_on(),
        brokers: sim.config().brokers,
        banks: sim.bank(Party::Player).is_some(),
        macro_prints: sim.macro_on(),
        scenario: s.id.clone(),
    }
}

/// Which tips the player wants.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Show {
    #[default]
    All,
    Serious,
    Off,
}

/// The settings of the tips.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TipPrefs {
    pub show: Show,
    /// Never again, until taken back. One this version does not know stays.
    pub silenced: BTreeSet<String>,
}

/// Where the tutorial is, in a session that plays it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The chapter waits for the player: an option to try or skip, or a chapter left.
    Offered(usize),
    Playing(usize),
    Done,
}

pub struct Tutor {
    guide: Guide,
    /// The tutorial, if this session plays it.
    course: Option<Place>,
    /// The lesson of the chapter played came to its end.
    ended: bool,
    tracker: Tracker,
    tips: Tips,
    /// In force in `tips`.
    prefs: TipPrefs,
    content: Content,
    /// The last lines of the lesson, the newest last.
    said: VecDeque<String>,
    /// The hint of the current step was given.
    hinted: bool,
}

impl Tutor {
    pub fn new(day: Day) -> Self {
        Self {
            guide: Guide::new(day.clone()),
            course: None,
            ended: false,
            tracker: Tracker::new(day.clone()),
            tips: Tips::new(day),
            prefs: TipPrefs::default(),
            content: Content::for_desk(),
            said: VecDeque::new(),
            hinted: false,
        }
    }

    pub fn guide(&self) -> &Guide {
        &self.guide
    }

    pub fn content(&self) -> &Content {
        &self.content
    }

    /// Words of the desk with nothing to fill in.
    pub fn ui(&self, key: &str) -> String {
        self.content.ui(key).to_owned()
    }

    /// The last lines of the lesson.
    pub fn said(&self) -> impl Iterator<Item = &str> {
        self.said.iter().map(String::as_str)
    }

    pub fn hinted(&self) -> bool {
        self.hinted
    }

    pub fn vars(&self, v: &DeskView) -> Vars {
        Vars::on(self.guide.day(), v)
    }

    pub fn review(&self, v: &DeskView) -> Review {
        self.tracker.review(v)
    }

    /// Takes in the events since the last call and the desk after them: after every step of
    /// the sim and every command.
    pub fn update(&mut self, events: &[EventRecord], v: &DeskView) {
        self.guide.update(events, v);
        self.tracker.update(events, v);
        self.tips.update(events, v);
        self.listen();
        self.follow(v);
    }

    // ---------- lessons ----------

    /// Begins a lesson of the player's choice. Not during the tutorial: its strip would hide it;
    /// nor on a day without what it watches.
    pub fn begin(&mut self, lesson: &'static Lesson, v: &DeskView) {
        if self.coaching() || !lesson.playable(self.guide.day(), v.t) {
            return;
        }
        self.guide.begin(lesson, v);
        self.listen();
        self.follow(v);
    }

    pub fn read(&mut self, v: &DeskView) {
        self.guide.act(Action::Next, v);
        self.listen();
        self.follow(v);
    }

    pub fn skip(&mut self, v: &DeskView) {
        self.guide.skip_step(v);
        self.listen();
        self.follow(v);
    }

    pub fn leave(&mut self) {
        self.guide.leave();
        self.listen();
        if let Some(Place::Playing(i)) = self.course {
            self.course = Some(Place::Offered(i));
        }
    }

    /// The player opened a view.
    pub fn looked(&mut self, look: Look, v: &DeskView) {
        self.guide.act(Action::Look(look), v);
        self.tips.looked(look);
        self.listen();
        self.follow(v);
    }

    /// The desk did what the player asked, without the market.
    pub fn did(&mut self, did: Did, v: &DeskView) {
        self.guide.act(Action::Did(did), v);
        self.listen();
        self.follow(v);
    }

    // ---------- the tutorial ----------

    pub fn course(&self) -> Option<Place> {
        self.course
    }

    /// Plays the tutorial from chapter `at`.
    pub fn start_course(&mut self, at: usize, v: &DeskView) {
        self.guide.leave();
        self.listen();
        self.enter(at, v);
    }

    /// Plays the chapter offered.
    pub fn try_chapter(&mut self, v: &DeskView) {
        if let Some(Place::Offered(i)) = self.course {
            self.play(i, v);
        }
    }

    /// Passes the chapter offered, an option.
    pub fn skip_chapter(&mut self, v: &DeskView) {
        if let Some(Place::Offered(i)) = self.course
            && COURSE[i].kind != Kind::Core
        {
            self.enter(i + 1, v);
        }
    }

    /// Stops the tutorial for good.
    pub fn skip_course(&mut self) {
        if self.course.take().is_some() {
            self.guide.leave();
            self.listen();
        }
    }

    /// What to remember of it; none if this session does not play it.
    pub fn progress(&self) -> Option<Tutorial> {
        Some(match self.course? {
            Place::Done => Tutorial::Finished,
            Place::Offered(i) | Place::Playing(i) => Tutorial::Running {
                chapter: COURSE[i].lesson.id.into(),
                replay: false,
            },
        })
    }

    /// The tutorial runs: a chapter is offered or played.
    pub fn coaching(&self) -> bool {
        matches!(self.course, Some(Place::Offered(_) | Place::Playing(_)))
    }

    /// The tutorial runs, but not its chapter on the platforms: their pop-ups would float over
    /// what it points at. What they ask stays in AUCTIONS.
    pub fn holds_platform_popups(&self) -> bool {
        match self.course {
            Some(Place::Playing(i)) => COURSE[i].lesson.id != "enchere",
            Some(Place::Offered(_)) => true,
            _ => false,
        }
    }

    /// Goes to chapter `at`: a core one begins, an option waits for the player.
    fn enter(&mut self, at: usize, v: &DeskView) {
        match COURSE.get(at) {
            None => self.course = Some(Place::Done),
            Some(c) if c.kind == Kind::Core => self.play(at, v),
            Some(_) => self.course = Some(Place::Offered(at)),
        }
    }

    fn play(&mut self, at: usize, v: &DeskView) {
        self.course = Some(Place::Playing(at));
        self.ended = false;
        self.guide.begin(COURSE[at].lesson, v);
        self.listen();
        self.follow(v);
    }

    /// After the guide moved: the next chapter once the one played is over.
    fn follow(&mut self, v: &DeskView) {
        let Some(Place::Playing(i)) = self.course else {
            return;
        };
        if self
            .guide
            .lesson()
            .is_some_and(|l| l.id == COURSE[i].lesson.id)
        {
            return;
        }
        if std::mem::take(&mut self.ended) {
            self.enter(i + 1, v);
        } else {
            self.course = Some(Place::Offered(i));
        }
    }

    /// The player has the messages of the head of desk before the eyes.
    pub fn read_messages(&mut self) {
        self.tips.looked(Look::Messages);
    }

    fn listen(&mut self) {
        for n in self.guide.take_notices() {
            if let Notice::Begin(_) = n {
                self.said.clear();
            }
            if matches!(n, Notice::Step(_)) {
                self.hinted = false;
            }
            if let (Notice::End { lesson, .. }, Some(Place::Playing(i))) = (&n, self.course) {
                self.ended |= lesson.id == COURSE[i].lesson.id;
            }
            self.hinted |= matches!(n, Notice::Hint(_));
            if let Some(line) = self.line(&n) {
                self.said.push_back(line);
                if self.said.len() > SAID {
                    self.said.pop_front();
                }
            }
        }
    }

    /// A notice in words, unless the panel shows it by itself.
    fn line(&self, n: &Notice) -> Option<String> {
        let ui = |key: &str| self.content.ui(key);
        let titled = |key: &str, l: &Lesson| {
            let title = &self.content.lesson(l).title;
            ui(key).replace("{title}", title)
        };
        match n {
            Notice::Begin(_) | Notice::Step(_) | Notice::Hint(_) => None,
            Notice::Done { already: true, .. } => Some(ui("said.already").into()),
            Notice::Done { .. } => Some(ui("said.done").into()),
            Notice::Skipped { why: None, .. } => Some(ui("said.skipped").into()),
            Notice::Skipped { why: Some(why), .. } => {
                let why = match why {
                    Blocked::StoppedOut => ui("blocked.stopped"),
                    Blocked::TooLate => ui("blocked.late"),
                    Blocked::NothingToDo => ui("blocked.nothing"),
                    Blocked::DayOver => ui("blocked.over"),
                    Blocked::Off => ui("blocked.off"),
                };
                Some(ui("said.blocked").replace("{why}", why))
            }
            Notice::Print => Some(ui("said.print").into()),
            Notice::End {
                lesson,
                complete: true,
            } => Some(titled("said.end", lesson)),
            Notice::End { lesson, .. } => Some(titled("said.missing", lesson)),
            Notice::Left(l) => Some(titled("said.left", l)),
        }
    }

    // ---------- tips ----------

    /// Puts the settings in force.
    pub fn set_prefs(&mut self, prefs: &TipPrefs) {
        if self.prefs == *prefs {
            return;
        }
        for id in prefs.silenced.difference(&self.prefs.silenced) {
            self.tips.never(id);
        }
        for id in self.prefs.silenced.difference(&prefs.silenced) {
            self.tips.allow(id);
        }
        self.tips.set_on(prefs.show != Show::Off);
        let least = if prefs.show == Show::Serious {
            SERIOUS
        } else {
            0
        };
        self.tips.set_least(least);
        self.prefs = prefs.clone();
    }

    /// The tip to show, a new one if its time has come; none while an RFQ expires.
    pub fn tip(&mut self, v: &DeskView) -> Option<Cue> {
        self.tips.next_tip(v);
        self.tips.shown(v).cloned()
    }

    /// The id of the tip that is up, hidden or not.
    pub fn up(&self) -> Option<&'static str> {
        self.tips.up().map(|c| c.tip.id)
    }

    pub fn dismiss(&mut self) {
        self.tips.dismiss();
    }

    /// The title of a tip; its id if this version does not know it.
    pub fn title<'a>(&'a self, id: &'a str) -> &'a str {
        self.content.tips.get(id).map_or(id, |t| &t.title)
    }
}
