//! The tutor of a session: lessons, goals of the day and tips, over what the player may see.
//!
//! It is fed by [`desk_view`], never by the app's own view model, which holds the prints of the
//! day. It gives no command and writes no event: the journal is the same without it.

use std::collections::{BTreeSet, VecDeque};

use infl_core::{EventRecord, Instrument, Party, SimTime};
use infl_data::ReplaySource;
use infl_guide::{
    Action, Blocked, Content, Cue, Day, DeskView, Guide, Lesson, Look, Notice, PlatformPlan,
    Resting, Review, SERIOUS, Target, Ticket, Tips, Tracker, Vars,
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
    let unanswered = sim.player_rfqs().into_iter();
    let unanswered = unanswered.filter(|r| !r.quotes.contains_key(&Party::Player));
    let (auction, platforms) = (sim.player_auction(), sim.platforms());
    DeskView {
        t: sim.time(),
        over: sim.is_over(),
        book: sim.player_book(),
        limits: sim.limits(),
        pnl: sim.player_pnl(),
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
        brokers: sim.config().brokers,
        banks: sim.bank(Party::Player).is_some(),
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

pub struct Tutor {
    guide: Guide,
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
        Vars::of(&v.limits.cfg, self.guide.day(), v.t)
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
    }

    // ---------- lessons ----------

    pub fn begin(&mut self, lesson: &'static Lesson, v: &DeskView) {
        self.guide.begin(lesson, v);
        self.listen();
    }

    pub fn read(&mut self, v: &DeskView) {
        self.guide.act(Action::Next, v);
        self.listen();
    }

    pub fn skip(&mut self, v: &DeskView) {
        self.guide.skip_step(v);
        self.listen();
    }

    pub fn leave(&mut self) {
        self.guide.leave();
        self.listen();
    }

    /// The player opened a view.
    pub fn looked(&mut self, look: Look, v: &DeskView) {
        self.guide.act(Action::Look(look), v);
        self.tips.looked(look);
        self.listen();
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
