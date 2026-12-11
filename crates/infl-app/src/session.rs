//! A playing session: sim + pacer + journal + view model, driven by the UI loop.
//!
//! Single-threaded by design (M4 decision, deviation from PLAN.md §1.4): every frame
//! the UI passes the elapsed wall seconds to [`Session::tick`]; the pure [`Pacer`]
//! turns them into a sim-time target and the sim runs up to it. Every event the sim
//! emits is journaled before it reaches the view, and trading commands go through
//! `Sim::command`, which journals them at the sim time they were applied, so a UI
//! session replays exactly with `infl-cli replay`.

use std::path::{Path, PathBuf};

use infl_core::rng::StreamHash;
use infl_core::{
    Bp8, BrokerId, Command, Event, EventRecord, Instrument, Party, Side, SimTime, hash_record,
};
use infl_data::ReplaySource;
use infl_data::wire::{self, Lang};
use infl_journal::{Game, Header, JournalWriter, default_journal_path};
use infl_pricing::sheet::BondSheet;
use infl_scenario::Scenario;
use infl_scenario::calendar::MacroCalendar;
use infl_scenario::news::NewsItem;
use infl_sim::debrief::Debrief;
use infl_sim::pacer::MAX_ACCEL;
use infl_sim::{Inputs, Pacer, Sim, diverged, hash_events};
use infl_venue::{Order, OrderBook};
use infl_voice::{Announcer, Call, CallKey, Persona, Top, VoiceHandle, VoiceStats};
use serde::{Deserialize, Serialize};

use crate::autofill;
use crate::bonds::{DeskBonds, Drivers};
use crate::brokers::BrokerLog;
use crate::command_bar::{HELP, Routed, route};
use crate::panels::book::DeskBook;
use crate::reference::Reference;
use crate::tutor::{self, Tutor};
use crate::view::{DeskView, SquawkKind};
use crate::voice::{self, VoicePrefs, VoiceSetup};

/// PnL sampling period for the sparkline, sim ms.
const PNL_SAMPLE: i64 = 10 * SimTime::SECOND;

/// New sessions run with the broker's auctions.
const AUCTIONS: bool = true;

/// And with the brokers' colour and work-ups, when prices can be given to brokers.
const COLOUR: bool = true;

/// And with the broker's ZC spreads.
const SPREADS: bool = true;

/// What the player chooses for a session, before it starts: recorded in its journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionPrefs {
    /// Prices can be given to brokers, who check the orders of the player too.
    pub brokers: bool,
    /// The auctions are platforms, with a board of axes; or the four old ones.
    pub platforms: bool,
    /// Quotes make the market (experimental): no latent fair, marks at the brokers' composite.
    pub quotes: bool,
    /// The other banks' traders run the policy files `banks.toml` names for them; only for a
    /// player who trades for a bank.
    pub policies: bool,
    /// The broker quotes ZC flies (off by default until the desk agrees, design of M7).
    pub flies: bool,
    /// The FRCPI market: FR ZC swaps and the FR–EA spread (M8).
    pub frcpi: bool,
    /// Tradable linkers and cash breakevens (M9).
    pub bonds: bool,
    /// The nominal book, with the bonds only: the comparators on screens of their own.
    pub nominals: bool,
    /// An iota book per linker, with the bonds only.
    pub iotas: bool,
    /// Switches of bonds of a family, with the bonds only.
    pub switches: bool,
    /// The next twelve HICPxT prints, in year-on-year rate.
    pub fixings: bool,
    /// The ZC roll of each pillar.
    pub rolls: bool,
    /// The macro prints of the scenario's `macro.toml` move the curve (experimental, phase 2).
    pub macro_prints: bool,
    /// The language of the generated wire, with `macro` on. Display only: not journaled.
    pub wire_lang: Lang,
}

impl Default for SessionPrefs {
    fn default() -> Self {
        Self {
            brokers: true,
            platforms: true,
            quotes: false,
            policies: false,
            flies: false,
            frcpi: false,
            bonds: false,
            nominals: false,
            iotas: false,
            switches: false,
            fixings: false,
            rolls: false,
            macro_prints: false,
            wire_lang: Lang::En,
        }
    }
}

/// Everything a session is started with: recorded in the header of its journal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    pub prefs: SessionPrefs,
    /// With the broker's auctions.
    pub auctions: bool,
    /// With the broker's ZC spreads.
    pub spreads: bool,
    /// The player's bank, by code; none: the dealers have no names.
    pub bank: Option<String>,
    /// The player's name.
    pub player: Option<String>,
    /// When the player arrives and when the session closes; none: as the scenario says.
    pub from: Option<SimTime>,
    pub to: Option<SimTime>,
    pub pace: Pace,
    /// Which tips are wanted, for the record.
    pub tips: Option<String>,
    /// The FRCPIxT fixings of the FR swaps and the French linkers, as `infl-cli play --fr-fixings`.
    pub fr_fixings: PathBuf,
    /// The scenario played instead of the one the game was opened on: the tutorial's own day.
    pub scenario: Option<String>,
}

/// How fast a session starts; the player changes it as it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pace {
    Accel(u32),
    /// The acceleration that lasts about as many wall minutes.
    Wall(u32),
}

impl Pace {
    /// The acceleration, from where `pacer` is to the close.
    pub fn accel(self, pacer: &Pacer, close: SimTime) -> u32 {
        match self {
            Pace::Accel(n) => n.clamp(1, MAX_ACCEL),
            Pace::Wall(min) => pacer.accel_for(close, f64::from(min) * 60.0),
        }
    }
}

impl Setup {
    /// Whether its auctions are platforms.
    fn platforms(&self) -> bool {
        self.auctions && self.prefs.platforms
    }

    /// Whether the other banks' traders run their policies: only with a bank.
    fn policies(&self) -> bool {
        self.bank.is_some() && self.prefs.policies
    }
}

impl Default for Setup {
    /// The whole day at ×1, for no bank.
    fn default() -> Self {
        Self {
            prefs: SessionPrefs::default(),
            auctions: AUCTIONS,
            spreads: SPREADS,
            bank: None,
            player: None,
            from: None,
            to: None,
            pace: Pace::Accel(1),
            tips: None,
            fr_fixings: infl_scenario::shipped::shipped("data/fixings/frcpixt_fr_i15.csv"),
            scenario: None,
        }
    }
}

impl Setup {
    /// The session's inputs, read in the order every replay reads them (`infl-cli replay`,
    /// the debrief), so that their fingerprint is the one pinned in the journal.
    fn inputs(&self, dir: &Path, inputs: Inputs, fixings: &Path) -> Result<Inputs, String> {
        inputs
            .with_bank(dir, self.bank.as_deref())?
            .with_policies(dir, self.prefs.policies)?
            .with_hours(self.from, self.to)?
            .with_platforms(dir, self.platforms())?
            .with_frcpi(dir, &self.fr_fixings, self.prefs.frcpi)?
            .with_bonds(dir, fixings, &self.fr_fixings, self.prefs.bonds)?
            .with_nominals(self.nominals())?
            .with_iotas(self.prefs.bonds && self.prefs.iotas)?
            .with_switches(self.prefs.bonds && self.prefs.switches)?
            .with_fixing_swaps(self.prefs.fixings)
            .with_rolls(self.prefs.rolls)
            .with_macro(dir, self.prefs.macro_prints)
    }

    /// The nominal book is asked for and has the bonds it needs.
    fn nominals(&self) -> bool {
        self.prefs.bonds && self.prefs.nominals
    }

    /// The options the sim takes once built.
    fn options(&self, sim: Sim<ReplaySource>) -> Sim<ReplaySource> {
        sim.with_spreads(self.spreads)
            .with_flies(self.prefs.flies)
            .with_brokers(self.prefs.brokers)
            .with_colour(COLOUR && self.prefs.brokers)
            .with_quotes(self.prefs.quotes)
    }

    /// The header of the journal of a session so set up.
    fn header(
        &self,
        sim: &Sim<ReplaySource>,
        id: &str,
        seed: u64,
        pinned: String,
        accel: u32,
    ) -> Header {
        Header::new(id, seed)
            .with_auctions(self.auctions)
            .with_spreads(self.spreads)
            .with_bank(sim.bank_of(Party::Player))
            .with_brokers(self.prefs.brokers)
            .with_colour(COLOUR && self.prefs.brokers)
            .with_platforms(self.platforms())
            .with_quotes(self.prefs.quotes)
            .with_policies(self.prefs.policies)
            .with_flies(self.prefs.flies)
            .with_frcpi(self.prefs.frcpi)
            .with_bonds(self.prefs.bonds)
            .with_nominals(self.nominals())
            .with_iotas(self.prefs.bonds && self.prefs.iotas)
            .with_switches(self.prefs.bonds && self.prefs.switches)
            .with_fixings(self.prefs.fixings)
            .with_rolls(self.prefs.rolls)
            .with_macro(self.prefs.macro_prints)
            .with_inputs(pinned)
            .with_game(self.game(accel))
    }

    fn game(&self, accel: u32) -> Game {
        Game {
            player: self.player.clone(),
            from: self.from,
            to: self.to,
            wall_min: match self.pace {
                Pace::Wall(min) => Some(min),
                Pace::Accel(_) => None,
            },
            accel: Some(accel),
            tips: self.tips.clone(),
        }
    }
}

/// The player's name and bank, if any.
pub(crate) fn who(player: Option<String>, bank: Option<String>) -> Option<String> {
    let parts: Vec<String> = player.into_iter().chain(bank).collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// Where a session writes its journal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JournalTo {
    /// No journal (tests, demos).
    Off,
    /// `runs/<scenario>_seed<seed>_<unix secs>_ui.jsonl`.
    Runs,
    At(PathBuf),
}

pub struct Session {
    sim: Sim<ReplaySource>,
    setup: Setup,
    /// The market runs, the player is not there yet.
    absent: bool,
    scenario: Scenario,
    /// Display only: never reaches the sim.
    calendar: MacroCalendar,
    reference: Reference,
    /// With `macro` on, the generated wire of the day, in time order; recomputed from the inputs,
    /// never journaled.
    wire: Vec<NewsItem>,
    /// Scenarios directory, fixings file and seed the session was loaded from.
    source: (PathBuf, PathBuf),
    seed: u64,
    /// Player commands as journaled and hash of every event so far, for the debrief.
    /// Kept here because the journal may be off.
    commands: Vec<(SimTime, Command)>,
    hash: StreamHash,
    pacer: Pacer,
    view: DeskView,
    journal: Option<JournalWriter>,
    journal_path: Option<PathBuf>,
    finished: Option<(PathBuf, u64)>,
    /// Fingerprint of the inputs, as pinned in the journal header.
    inputs: String,
    /// First IDB mid seen per swap line of [`crate::lines::swap_lines`] (Bp8 units), for
    /// "change vs open".
    open_mid: Vec<Option<f64>>,
    last_pnl_sample: Option<SimTime>,
    /// Player PnL as of the last flush (the sim only changes when it advances): swaps and
    /// bonds, and the swaps' alone, which the stop-loss is on.
    pnl: f64,
    swap_pnl: f64,
    exit_pnl: f64,
    /// Turns each observation of the IDB into broker calls (squawk text, voice).
    announcer: Announcer,
    tutor: Tutor,
    /// Display only: never reaches the sim.
    desk_book: DeskBook,
    /// The bonds of the scenario, if it has any; display only.
    bonds: Option<DeskBonds>,
    /// See [`Session::take_warning`].
    warning: Option<String>,
    voice: Option<(VoiceHandle, VoiceSetup, Option<String>)>,
}

impl Session {
    /// [`Session::open_with`] the default choices.
    pub fn open(
        dir: &Path,
        id: &str,
        fixings: &Path,
        seed: Option<u64>,
        journal: JournalTo,
        persona: Persona,
    ) -> Result<Self, String> {
        let prefs = SessionPrefs::default();
        Self::open_with(dir, id, fixings, seed, journal, persona, prefs)
    }

    /// Loads scenario `id` and starts it running at ×1, on the FRCPIxT fixings shipped beside
    /// the HICPxT `fixings` (`data/fixings/`).
    pub fn open_with(
        dir: &Path,
        id: &str,
        fixings: &Path,
        seed: Option<u64>,
        journal: JournalTo,
        persona: Persona,
        prefs: SessionPrefs,
    ) -> Result<Self, String> {
        let setup = Setup {
            prefs,
            fr_fixings: fixings.with_file_name("frcpixt_fr_i15.csv"),
            ..Setup::default()
        };
        Self::open_game(dir, id, fixings, seed, journal, persona, setup)
    }

    /// Loads scenario `id` and starts it as set up, where the player arrives.
    pub fn open_game(
        dir: &Path,
        id: &str,
        fixings: &Path,
        seed: Option<u64>,
        journal: JournalTo,
        persona: Persona,
        setup: Setup,
    ) -> Result<Self, String> {
        let mut setup = setup;
        let id = setup.scenario.clone().unwrap_or_else(|| id.to_owned());
        let id = id.as_str();
        setup.prefs.policies = setup.policies();
        let inputs = Inputs::load(dir, id, fixings)?;
        // A scenario without them has the old auctions.
        setup.prefs.platforms &= inputs.has_platforms(dir);
        let inputs = setup.inputs(dir, inputs, fixings)?;
        let pinned = inputs.fingerprint().to_owned();
        let day_end = inputs.day_end();
        // The whole day, not the hours played: the wire of the session is that of its day.
        let whole_day = inputs.macro_on().then(|| inputs.clone());
        let (scenario, seed, sim) = inputs.session(seed, setup.auctions)?;
        let sim = setup.options(sim);
        let prints =
            infl_core::Window::by_time(scenario.prints.iter().map(|p| (p.time, p.importance)));
        let mut pacer =
            Pacer::new(scenario.session_start, &prints).with_auctions(&sim.auction_windows());
        pacer.set_accel(setup.pace.accel(&pacer, scenario.session_end));
        let calendar = MacroCalendar::load(&dir.join(id)).map_err(|e| e.to_string())?;
        let reference = Reference::load(&dir.join(id), &scenario, day_end, fixings)?;
        let wire = whole_day.map_or_else(Vec::new, |inputs| {
            wire::generate(&inputs.day(seed), &calendar, seed, setup.prefs.wire_lang)
        });
        let journal = match journal {
            JournalTo::Off => None,
            JournalTo::Runs => Some(default_journal_path(&scenario.id, seed, "_ui")),
            JournalTo::At(p) => Some(p),
        };
        let writer = match &journal {
            Some(p) => {
                if let Some(parent) = p.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                Some(
                    JournalWriter::create(
                        p,
                        setup.header(&sim, &scenario.id, seed, pinned.clone(), pacer.accel()),
                    )
                    .map_err(|e| e.to_string())?,
                )
            }
            None => None,
        };
        let view = DeskView::new(scenario.prints.iter().map(|p| (p.time, p.print.clone())));
        let instruments: Vec<Instrument> = sim
            .pillars()
            .iter()
            .map(|t| Instrument::HicpZc(*t))
            .collect();
        let mut view = view;
        view.brokers = BrokerLog::with_chatter(sim.colour());
        view.platforms = sim.platform_tape();
        let announcer = Announcer::new(persona, seed, instruments);
        let tutor = Tutor::new(tutor::programme(&scenario, &sim));
        let desk_book = DeskBook::load(&scenario, fixings);
        let bonds = DeskBonds::load(&dir.join(id), &scenario, fixings, &setup.fr_fixings)?;
        let absent = sim.time() < scenario.session_start;
        let mut s = Self {
            pacer,
            inputs: pinned,
            open_mid: vec![None; sim.pillars().len() + sim.fr_lines().len()],
            sim,
            setup,
            absent,
            scenario,
            calendar,
            reference,
            wire,
            source: (dir.to_path_buf(), fixings.to_path_buf()),
            seed,
            commands: Vec::new(),
            hash: StreamHash::default(),
            view,
            journal: writer,
            journal_path: journal,
            finished: None,
            last_pnl_sample: None,
            pnl: 0.0,
            swap_pnl: 0.0,
            exit_pnl: 0.0,
            announcer,
            tutor,
            desk_book,
            bonds,
            warning: None,
            voice: None,
        };
        // The market opens, and runs without the player until it arrives.
        s.sim.run_until(s.sim.time(), false);
        s.flush();
        while s.sim.step_toward(s.scenario.session_start) {
            s.flush();
        }
        s.absent = false;
        s.mark();
        Ok(s)
    }

    pub fn sim(&self) -> &Sim<ReplaySource> {
        &self.sim
    }
    /// What it was started with.
    pub fn prefs(&self) -> SessionPrefs {
        self.setup.prefs
    }
    pub fn setup(&self) -> &Setup {
        &self.setup
    }
    pub fn seed(&self) -> u64 {
        self.seed
    }
    /// The player's name and bank, if any.
    pub fn who(&self) -> Option<String> {
        let bank = self.sim.bank(Party::Player).map(|b| b.name.clone());
        who(self.setup.player.clone(), bank)
    }
    pub fn scenario(&self) -> &Scenario {
        &self.scenario
    }
    pub fn calendar(&self) -> &MacroCalendar {
        &self.calendar
    }
    /// The sheet of the bonds now, at the public mids; none without bonds.
    pub fn bond_sheet(&mut self) -> Option<&BondSheet> {
        let (sim, view) = (&self.sim, &self.view);
        let brent = view.brent.back().map(|(_, b)| *b);
        let drivers = Drivers::of(view.brent_open, brent, &view.calendar);
        let bonds = self.bonds.as_mut()?;
        bonds.sheet(sim.time(), |i| sim.mark_bp(i), &drivers)
    }

    pub fn reference(&self) -> &Reference {
        &self.reference
    }
    /// The generated wire public at `now`, oldest first; empty with `macro` off.
    pub fn wire_seen(&self, now: SimTime) -> &[NewsItem] {
        let n = self.wire.partition_point(|i| i.time <= now);
        &self.wire[..n]
    }
    pub fn pacer(&self) -> &Pacer {
        &self.pacer
    }
    pub fn view(&self) -> &DeskView {
        &self.view
    }
    pub fn journal_path(&self) -> Option<&Path> {
        self.journal_path.as_deref()
    }
    /// What the book panel needs beyond the trades and the marks.
    pub fn desk_book(&self) -> &DeskBook {
        &self.desk_book
    }
    /// IDB mid of swap line `k` of [`crate::lines::swap_lines`] at the first moment it existed,
    /// Bp8 units.
    pub fn open_mid(&self, k: usize) -> Option<f64> {
        self.open_mid.get(k).copied().flatten()
    }
    /// Player PnL marked at IDB mid, bonds at the screens' mids, as of the last time the market
    /// moved.
    pub fn pnl(&self) -> f64 {
        self.pnl
    }
    /// The swaps' alone: what the stop-loss is on.
    pub fn swap_pnl(&self) -> f64 {
        self.swap_pnl
    }
    /// The swaps' if the player had to close everything.
    pub fn exit_pnl(&self) -> f64 {
        self.exit_pnl
    }
    pub fn persona(&self) -> &Persona {
        self.announcer.persona()
    }
    pub fn voice_stats(&self) -> Option<VoiceStats> {
        self.voice.as_ref().map(|(h, _, _)| h.stats())
    }

    /// Starts speaking the calls (`key`: the ElevenLabs key, if any).
    pub fn attach_voice(&mut self, setup: VoiceSetup, key: Option<String>) {
        let handle = voice::start(&setup, self.announcer.persona(), key.clone());
        self.voice = Some((handle, setup, key));
    }

    /// Who speaks.
    pub fn voice_status(&self) -> voice::Status {
        let (setup, key) = match &self.voice {
            Some((_, setup, key)) => (Some(setup), key.as_ref()),
            None => (None, None),
        };
        voice::status(setup, self.announcer.persona(), key)
    }

    /// The calls are spoken: an engine, a device, not muted.
    pub fn is_heard(&self) -> bool {
        let spoken = matches!(
            self.voice_status(),
            voice::Status::Local | voice::Status::Eleven
        );
        let stats = self.voice_stats().unwrap_or_default();
        spoken && stats.audio_device && !stats.muted
    }

    /// Takes the settings of the voice at once, keeping the budget of the session.
    pub fn set_voice_prefs(&mut self, prefs: &VoicePrefs) {
        if let Some((handle, setup, key)) = &mut self.voice {
            setup.voices = prefs.voices();
            setup.eleven = prefs.eleven;
            *key = prefs.key();
            voice::switch(handle, setup, self.announcer.persona(), key.clone());
        }
    }

    /// Nothing is said while the player speaks.
    pub fn hush(&self, on: bool) {
        if let Some((h, _, _)) = &self.voice {
            h.hush(on);
        }
    }

    /// A broker answers what the player said: on the squawk, and aloud. Display only.
    pub fn broker_replies(&mut self, kind: SquawkKind, screen: String, spoken: String) {
        let t = self.sim.time();
        self.view.say(t, kind, screen.clone());
        if let Some((h, _, _)) = &self.voice {
            h.say(Call {
                key: CallKey::Reply,
                t,
                lang: self.announcer.persona().lang,
                screen,
                text: spoken,
                mine: true,
            });
        }
    }

    pub fn is_over(&self) -> bool {
        self.sim.is_over()
    }

    /// The player's live orders in `book`: none once the session is closed, though the sim
    /// leaves them there.
    pub fn own_orders(&self, book: &OrderBook) -> Vec<Order> {
        if self.is_over() {
            return Vec::new();
        }
        book.orders_of(Party::Player)
    }

    /// Price levels of `side`, best first, with their sizes: without the player's once the
    /// session is closed, as in [`Self::own_orders`].
    pub fn levels(&self, book: &OrderBook, side: Side) -> Vec<(Bp8, i64)> {
        let mut levels = book.levels(side);
        if self.is_over() {
            let mine = book.orders_of(Party::Player);
            for (px, mm) in &mut levels {
                let here = mine.iter().filter(|o| o.side == side && o.px == *px);
                *mm -= here.map(|o| o.size_mm).sum::<i64>();
            }
            levels.retain(|(_, mm)| *mm > 0);
        }
        levels
    }

    /// The first of [`Self::levels`].
    pub fn best(&self, book: &OrderBook, side: Side) -> Option<(Bp8, i64)> {
        if self.is_over() {
            self.levels(book, side).first().copied()
        } else {
            book.best(side)
        }
    }

    /// Advances the market for `wall_dt_s` elapsed wall seconds.
    pub fn tick(&mut self, wall_dt_s: f64) {
        if self.sim.is_over() {
            self.pacer.set_paused(true);
            self.finish();
            return;
        }
        // One sim step at a time, observed after each, so broker calls depend on sim
        // time only, never on frame timing; the market never runs ahead of the pacer.
        self.pacer.advance(wall_dt_s);
        let before_tick = self.sim.time();
        // Read again at each step: a question of a broker takes back what was released past it.
        while self.sim.step_toward(self.pacer.released()) {
            self.flush();
            self.ask_the_pacer();
        }
        if self.sim.time() != before_tick {
            self.mark();
        }
        if self.sim.is_over() {
            self.finish();
        }
    }

    /// Real time to answer a broker that waits for the player, and on the platforms it is on.
    fn ask_the_pacer(&mut self) {
        let asked = self.sim.player_question().map(|q| q.last_deadline);
        let enquiries = self.sim.player_enquiries();
        let question = asked.max(enquiries.iter().map(|e| e.deadline).max());
        self.pacer.set_joined(&self.sim.joined_windows());
        self.pacer.set_question(self.sim.time(), question);
    }

    fn mark(&mut self) {
        // The bonds at the screens' mids beside the swaps, as `infl-cli play` counts them.
        self.swap_pnl = self.sim.player_pnl();
        self.pnl = self.sim.player_total_pnl();
        self.exit_pnl = self.sim.player_exit_pnl();
    }

    /// Pause/resume (space bar on an empty command line).
    pub fn toggle_pause(&mut self) {
        self.pacer.set_paused(!self.pacer.paused());
    }

    /// Handles one line from the command bar. Returns feedback for the bar.
    pub fn submit(&mut self, line: &str) -> Result<String, String> {
        self.apply(route(line)?)
    }

    /// Like [`Session::submit`], for a line already routed.
    pub fn apply(&mut self, routed: Routed) -> Result<String, String> {
        let now = self.sim.time();
        // Of the line before.
        self.warning = None;
        match routed {
            // What is on screen is the window's business, not the session's.
            Routed::Debrief | Routed::Desk => Err("only in the desk window".into()),
            Routed::Empty => Ok(String::new()),
            Routed::Trade(cmd) => {
                if self.is_over() {
                    // The journal is closed: the sim must not see it either.
                    return Err("the session is over: type `debrief`".into());
                }
                if self.pacer.paused() {
                    // Not journaled: the sim never saw it.
                    return Err("paused: type `go` (or space) to trade".into());
                }
                let all = cmd == Command::CancelAll;
                let res = self.sim.command(cmd);
                self.flush();
                self.ask_the_pacer();
                if all && res.is_ok() {
                    self.say_what_is_firm();
                }
                res.map(|()| "ok".into())
            }
            Routed::Pause => {
                self.pacer.set_paused(true);
                Ok("paused".into())
            }
            Routed::Resume => {
                self.pacer.set_paused(false);
                Ok("running".into())
            }
            Routed::Accel(n) => {
                self.pacer.set_accel(n);
                Ok(format!("×{}", self.pacer.accel()))
            }
            Routed::Ack => {
                self.view.ack_hod();
                self.tutor.read_messages();
                Ok("acknowledged".into())
            }
            Routed::Mute(m) => match &self.voice {
                Some((h, _, _)) => {
                    h.set_muted(m);
                    Ok(if m { "muted" } else { "unmuted" }.into())
                }
                None => Err("no voice (started with --voice off)".into()),
            },
            Routed::Voice(lang) => {
                let persona = self
                    .voice
                    .as_ref()
                    .and_then(|(_, setup, _)| setup.config.persona_for(lang).cloned())
                    .unwrap_or_else(|| Persona::plain(lang));
                if let Some((handle, setup, key)) = &self.voice {
                    voice::switch(handle, setup, &persona, key.clone());
                }
                self.announcer.set_persona(persona);
                Ok(format!("broker calls in {}", lang.name()))
            }
            Routed::Help => {
                self.view.say(now, SquawkKind::Info, HELP);
                Ok("help in squawk".into())
            }
        }
    }

    /// What `cxl all` has left, and why.
    fn say_what_is_firm(&mut self) {
        let orders = self.sim.player_orders().into_iter();
        let why = orders.filter_map(|(_, o)| self.sim.firm_reason(o.id));
        let texts: Vec<String> = why.map(|w| format!("not cancelled: {w}")).collect();
        for text in &texts {
            self.view.activity.note(self.sim.time(), text.clone());
        }
        self.warning = (!texts.is_empty()).then(|| texts.join("; "));
    }

    /// What an accepted command did not do, once.
    pub fn take_warning(&mut self) -> Option<String> {
        self.warning.take()
    }

    /// Journals and folds every pending sim event.
    fn flush(&mut self) {
        let events = self.sim.take_events();
        for r in &events {
            hash_record(&mut self.hash, r);
            if let Event::PlayerCommand { cmd } = &r.event {
                self.commands.push((r.t, cmd.clone()));
            }
            if let Some(j) = &mut self.journal
                && let Err(e) = j.write(r)
            {
                self.view
                    .say(r.t, SquawkKind::Error, format!("journal disabled: {e}"));
                self.journal = None;
                self.journal_path = None;
            }
            self.view.apply(r);
            if let Some(fill) = crate::view::BondFill::of(r.t, &r.event) {
                self.view.say(r.t, SquawkKind::Mine, fill.squawk(&self.sim));
            }
            self.desk_book.apply(r);
        }
        let fr = self.sim.fr_lines();
        let n = self.sim.pillars().len();
        for (i, m) in self.open_mid.iter_mut().enumerate() {
            if m.is_none() {
                *m = match fr.get(i.wrapping_sub(n)) {
                    Some(instr) => self.sim.fr_book(*instr).and_then(|b| b.mid_bp8()),
                    None => self.sim.order_book(i).mid_bp8(),
                };
            }
        }
        let now = self.sim.time();
        self.reference.samples.update(now, &events, || {
            let mid = |i| self.sim.order_book(i).mid_bp8();
            (0..self.sim.pillars().len())
                .map(|i| mid(i).map(|m| m / Bp8::PER_BP as f64))
                .collect()
        });
        // Marking the book is not free: only on sampling steps (tick refreshes the
        // displayed value once per frame).
        if self
            .last_pnl_sample
            .is_none_or(|t| now.0 - t.0 >= PNL_SAMPLE)
            || events.iter().any(|r| {
                matches!(
                    r.event,
                    Event::IdbTrade { .. }
                        | Event::RfqDone { .. }
                        | Event::AuctionTrade { .. }
                        | Event::PlatformTrade { .. }
                        | Event::AxeTrade { .. }
                        | Event::SpreadTrade { .. }
                        | Event::FlyTrade { .. }
                        | Event::WorkupTrade { .. }
                        | Event::FrTrade { .. }
                        | Event::BondTrade { .. }
                        | Event::BreakevenTrade { .. }
                        | Event::IotaTrade { .. }
                        | Event::SwitchTrade { .. }
                        | Event::RateTrade { .. }
                )
            })
        {
            self.mark();
            self.view.push_pnl(now, self.pnl);
            self.last_pnl_sample = Some(now);
        }
        self.announce(now, &events);
        let view = tutor::desk_view(&self.sim);
        if self.absent {
            // What clients asked an empty chair is not held against the player.
            let mut seen = events;
            seen.retain(|r| !matches!(r.event, Event::RfqIn { .. }));
            self.tutor.update(&seen, &view);
        } else {
            self.tutor.update(&events, &view);
        }
    }

    /// The player has what broker `b` said before the eyes.
    pub fn read_broker(&mut self, b: BrokerId) {
        self.view.brokers.read(b);
    }

    pub fn tutor(&self) -> &Tutor {
        &self.tutor
    }

    /// What the command bar completes from: the tradable lines as the screen shows them (the
    /// pillars, the FR lines, the listed spreads and flies, the bond screens) and the open RFQs
    /// priced like `{rfq_quote}`.
    pub fn autofill(&self) -> autofill::Context {
        use autofill::{Kind, Line, Rfq};
        let v = tutor::desk_view(&self.sim);
        let line = |name: String, kind, touch: Option<&(Bp8, Bp8)>| Line {
            name,
            kind,
            touch: touch.copied(),
        };
        let pillars = self.sim.pillars().iter().map(|t| {
            let i = Instrument::HicpZc(*t);
            line(i.to_string(), Kind::Outright, v.touch.get(&i))
        });
        let spreads = self.sim.spreads().into_iter();
        let spreads = spreads.map(|s| line(s.to_string(), Kind::Spread, v.spreads.get(&s)));
        let flies = self.sim.flies().into_iter();
        let flies = flies.map(|f| line(f.to_string(), Kind::Fly, v.flies.get(&f)));
        let fr = self.sim.fr_lines().into_iter();
        let fr = fr.map(|i| line(i.to_string(), Kind::Other, v.fr.get(&i)));
        let bonds = crate::lines::lines(self)
            .into_iter()
            .filter_map(|l| match l {
                crate::lines::Line::Bond { .. } => {
                    let name = l.to_string();
                    let touch = v.bonds.get(&name);
                    Some(line(name, Kind::Bond, touch))
                }
                crate::lines::Line::Swap(_) => None,
            });
        let rfqs = v.rfqs.iter().map(|r| Rfq {
            id: r.id,
            instr: r.instr.to_string(),
            client: r.client.clone(),
            side: r.side,
            px: v.touch.get(&r.instr).map(|&(b, o)| match r.side {
                Side::Sell => o,
                Side::Buy => b,
            }),
        });
        autofill::Context {
            lines: pillars
                .chain(fr)
                .chain(spreads)
                .chain(flies)
                .chain(bonds)
                .collect(),
            rfqs: rfqs.collect(),
        }
    }

    /// The tutor, with what it may see. Nothing it does reaches the sim.
    pub fn with_tutor<R>(
        &mut self,
        f: impl FnOnce(&mut Tutor, &infl_guide::DeskView<'_>) -> R,
    ) -> R {
        f(&mut self.tutor, &tutor::desk_view(&self.sim))
    }

    /// Broker calls for this observation: to the squawk, and to the voice if attached.
    fn announce(&mut self, now: SimTime, events: &[EventRecord]) {
        let tops: Vec<Top> = (0..self.sim.pillars().len())
            .map(|i| {
                let b = self.sim.order_book(i);
                Top {
                    bid: b.best(Side::Buy).map(|(p, _)| p),
                    offer: b.best(Side::Sell).map(|(p, _)| p),
                }
            })
            .collect();
        for call in self.announcer.observe(now, events, &tops) {
            let kind = if call.mine {
                SquawkKind::Mine
            } else {
                SquawkKind::Market
            };
            self.view.say(now, kind, call.screen.clone());
            if let Some((h, _, _)) = &self.voice {
                h.say(call);
            }
        }
    }

    /// Re-runs the finished session from its player commands. Refused before the close:
    /// the fair curve and the agents' intents must stay hidden until then.
    pub fn debrief(&self) -> Result<Debrief, String> {
        if !self.is_over() {
            return Err("the debrief opens after the close".into());
        }
        let (dir, fixings) = &self.source;
        let setup = &self.setup;
        let inputs = setup.inputs(
            dir,
            Inputs::load_recorded(dir, &self.scenario.id, fixings)?,
            fixings,
        )?;
        let why = diverged(Some(&self.inputs), inputs.fingerprint());
        let (_, _, sim) = inputs
            .session(Some(self.seed), setup.auctions)
            .map_err(|e| format!("{e}: {why}"))?;
        let d = Debrief::run(setup.options(sim), &self.commands, self.sim.time())
            .map_err(|e| format!("{e}: {why}"))?;
        let (live, again) = (self.hash.finish(), hash_events(&d.recording.events));
        if live != again {
            return Err(format!(
                "the debrief's re-run diverges from the session ({again:016x}, played {live:016x}): \
                 {why}"
            ));
        }
        Ok(d)
    }

    /// Closes the journal (idempotent). Returns its path and hash.
    pub fn finish(&mut self) -> Option<(PathBuf, u64)> {
        if let (Some(j), Some(p)) = (self.journal.take(), &self.journal_path) {
            match j.finish(self.sim.time()) {
                Ok(h) => self.finished = Some((p.clone(), h)),
                Err(e) => {
                    self.view
                        .say(self.sim.time(), SquawkKind::Error, format!("journal: {e}"))
                }
            }
        }
        self.finished.clone()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.finish();
    }
}
