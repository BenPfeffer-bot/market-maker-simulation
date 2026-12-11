//! What the player chooses before a game, and the screen where it is chosen.

use std::path::Path;

use egui::{
    Align, Button, Checkbox, ComboBox, Grid, Id, Key, Layout, RichText, ScrollArea, TextEdit, Ui,
};
use infl_core::{PrintKind, SimTime, Window};
use infl_data::wire::Lang;
use infl_scenario::ScheduledPrint;
use infl_scenario::banks::{BankName, bank_file_from_str, read_banks};
use infl_sim::pacer::MAX_ACCEL;
use infl_sim::{Inputs, Pacer};
use serde::{Deserialize, Serialize};

use crate::prefs::palette;
use crate::session::{Pace, SessionPrefs, Setup};
use crate::store::Saved;
use crate::tutor::Show;
use infl_guide::{COURSE, Tutorial};

/// Characters of the player's name.
const MAX_NAME: usize = 40;
/// Wall minutes that can be asked for.
const WALL: std::ops::RangeInclusive<u32> = 1..=240;
/// The flash: from so long before the first print to so long after.
const BEFORE_PRINT: i64 = 30 * SimTime::MINUTE;
const AFTER_PRINT: i64 = 60 * SimTime::MINUTE;
const LAST: i64 = SimTime::HOUR;
/// Width of the screen at the normal font size, points.
const WIDTH: f32 = 700.0;

/// The option of the trader policies, here and in Settings > SESSION.
pub const POLICIES: &str = "trader policies (the other banks' traders run trained policies)";
pub const POLICIES_HOVER: &str = "The traders of the banks that banks.toml gives a policy file \
     set their lean, fade, take margin, width and requote from what they see, instead of their \
     temperament. The debrief tells what each did and why.";

/// The market the tutorial is written for: its seed and its hours, which hold the RFQs, the
/// auction platforms and the flash the course waits for.
pub const TUTORIAL_SEED: u64 = 11;
const TUTORIAL_HOURS: [&str; 2] = ["07:30", "12:00"];
/// Its day, whatever day the game was opened on: the training day has its flash only in its
/// macro prints, which the tutorial leaves off.
pub const TUTORIAL_DAY: &str = "2026-03-03";

/// What the screen says of the banks.
pub const FICTION: &str = "Bank names are public names and nothing else. Their behaviour, limits \
     and flow are fictional, drawn from the seed, and tied to no bank; traders are invented.";

/// Which part of the day.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Part {
    Whole,
    Morning,
    #[default]
    Flash,
    Afternoon,
    LastHour,
    /// The player's own hours.
    Own,
}

impl Part {
    pub const ALL: [Part; 6] = [
        Part::Whole,
        Part::Morning,
        Part::Flash,
        Part::Afternoon,
        Part::LastHour,
        Part::Own,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Part::Whole => "Whole day",
            Part::Morning => "Morning",
            Part::Flash => "The flash",
            Part::Afternoon => "Afternoon",
            Part::LastHour => "Last hour",
            Part::Own => "My own hours",
        }
    }
}

/// What is known of the day before it is played: when, never what.
#[derive(Clone, Debug)]
pub struct DayPlan {
    pub id: String,
    pub open: SimTime,
    pub close: SimTime,
    pub prints: Vec<SimTime>,
    /// The EA headline flash with `macro` ticked, which may be one of the macro prints.
    pub macro_flash: Option<SimTime>,
    /// The print times and windows the session's Pacer slows for with `macro` ticked.
    pub macro_windows: Vec<(SimTime, Window)>,
    /// After the day's id: `Scenario::synthetic_note` of the day with its macro prints.
    pub note: &'static str,
    pub auctions: Vec<(SimTime, SimTime)>,
    /// The real names a player can choose.
    pub names: Vec<BankName>,
    pub seed: u64,
}

impl DayPlan {
    pub fn load(dir: &Path, id: &str, fixings: &Path, seed: Option<u64>) -> Result<Self, String> {
        let inputs = Inputs::load(dir, id, fixings)?;
        let with_macro = inputs.clone().with_macro(dir, true);
        let (s, seed, sim) = inputs.session(seed, true)?;
        // A bad macro.toml is told when a session opens with `macro`; until then, the flash.
        let flash = |prints: &[ScheduledPrint]| {
            let headline = prints
                .iter()
                .filter(|p| p.print.kind == PrintKind::HicpFlashHeadline);
            headline.map(|p| p.time).min()
        };
        let (macro_windows, note, macro_flash) = match with_macro {
            Ok(on) => {
                let day = on.day(seed);
                let windows = Window::by_time(day.prints.iter().map(|p| (p.time, p.importance)));
                (windows, day.synthetic_note(), flash(&day.prints))
            }
            Err(_) => (
                s.prints.iter().map(|p| (p.time, Window::FLASH)).collect(),
                s.synthetic_note(),
                flash(&s.prints),
            ),
        };
        // Without the file there are no names, and the game is the same.
        let names = match read_banks(dir) {
            Ok(text) => bank_file_from_str(&text).map_err(|e| e.to_string())?.names,
            Err(_) => Vec::new(),
        };
        Ok(Self {
            id: s.id,
            open: s.session_start,
            close: s.session_end,
            prints: s.prints.iter().map(|p| p.time).collect(),
            macro_flash,
            macro_windows,
            note,
            auctions: sim.auction_windows(),
            names,
            seed,
        })
    }

    fn noonish(&self) -> SimTime {
        SimTime::from_hms(12, 30, 0).clamp(self.open, self.close)
    }

    /// The hours of a part of the day but the player's own, with `macro` ticked or not; none if
    /// the day has no such part.
    pub fn hours(&self, part: Part, macro_on: bool) -> Option<(SimTime, SimTime)> {
        let cut = |from: SimTime, to: SimTime| (from.max(self.open), to.min(self.close));
        let (from, to) = match part {
            Part::Whole => (self.open, self.close),
            Part::Morning => cut(self.open, self.noonish()),
            Part::Flash => {
                let print = match macro_on {
                    true => self.macro_flash?,
                    false => *self.prints.iter().min()?,
                };
                cut(print.plus(-BEFORE_PRINT), print.plus(AFTER_PRINT))
            }
            Part::Afternoon => cut(self.noonish(), self.close),
            Part::LastHour => cut(self.close.plus(-LAST), self.close),
            Part::Own => return None,
        };
        (from < to).then_some((from, to))
    }
}

/// What the player chose last, remembered; the brokers and the tips have settings of their own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    pub player: String,
    /// Code; none: dealers without names.
    pub bank: Option<String>,
    pub part: Part,
    /// Start and end as typed, for [`Part::Own`].
    pub own: [String; 2],
    pub pace: Pace,
    pub auctions: bool,
    pub spreads: bool,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            player: String::new(),
            bank: None,
            part: Part::default(),
            own: ["10:30".into(), "12:00".into()],
            pace: Pace::Wall(15),
            auctions: true,
            spreads: true,
        }
    }
}

impl Choices {
    /// The session of before there was a screen: the whole day at ×1, for no bank.
    pub fn plain() -> Self {
        Self {
            part: Part::Whole,
            pace: Pace::Accel(1),
            ..Self::default()
        }
    }

    /// Start and end, with `macro` ticked or not.
    pub fn hours(&self, day: &DayPlan, macro_on: bool) -> Result<(SimTime, SimTime), String> {
        if self.part != Part::Own {
            let none = || format!("no such part of the day: {}", self.part.name());
            return day.hours(self.part, macro_on).ok_or_else(none);
        }
        let time = |s: &str| -> Result<SimTime, String> {
            s.parse()
                .map_err(|_| format!("`{s}` is not a time: write 10:30"))
        };
        let (from, to) = (time(&self.own[0])?, time(&self.own[1])?);
        if from < day.open || to > day.close || from >= to {
            return Err(format!(
                "from {} to {} at most, the end after the start",
                clock(day.open),
                clock(day.close)
            ));
        }
        Ok((from, to))
    }

    /// The pacer at the start of these hours, with the windows of the macro prints if `macro_on`.
    fn pacer(
        &self,
        day: &DayPlan,
        (from, to): (SimTime, SimTime),
        platforms: bool,
        macro_on: bool,
    ) -> Pacer {
        let prints: Vec<_> = match macro_on {
            true => day.macro_windows.clone(),
            false => day.prints.iter().map(|t| (*t, Window::FLASH)).collect(),
        };
        let mut p = Pacer::new(from, &prints);
        // A platform slows the market only once joined.
        if self.auctions && !platforms {
            p = p.with_auctions(&day.auctions);
        }
        p.set_accel(self.pace.accel(&p, to));
        p
    }

    /// The acceleration and about how many wall seconds it lasts. `platforms`: the auctions are
    /// platforms; `macro_on`: the macro prints are ticked.
    pub fn estimate(
        &self,
        day: &DayPlan,
        platforms: bool,
        macro_on: bool,
    ) -> Result<(u32, f64), String> {
        let hours = self.hours(day, macro_on)?;
        let p = self.pacer(day, hours, platforms, macro_on);
        Ok((p.accel(), p.wall_s(hours.1)))
    }

    /// The game of the tutorial: its hours, every option on, at ×1, for no bank.
    pub fn tutorial(&self) -> Self {
        Self {
            player: self.player.clone(),
            bank: None,
            part: Part::Own,
            own: TUTORIAL_HOURS.map(String::from),
            pace: Pace::Accel(1),
            auctions: true,
            spreads: true,
        }
    }

    /// The seed and set-up of the tutorial's game.
    pub fn tutorial_setup(&self, day: &DayPlan) -> Result<(u64, Setup), String> {
        let prefs = SessionPrefs {
            brokers: true,
            platforms: true,
            quotes: false,
            policies: false,
            // The tutorial has a chapter on each.
            flies: true,
            frcpi: true,
            bonds: true,
            macro_prints: false,
            ..SessionPrefs::default()
        };
        let setup = Setup {
            scenario: Some(TUTORIAL_DAY.into()),
            ..self.tutorial().setup(day, prefs, Show::Off)?
        };
        Ok((TUTORIAL_SEED, setup))
    }

    pub fn setup(&self, day: &DayPlan, prefs: SessionPrefs, tips: Show) -> Result<Setup, String> {
        let (from, to) = self.hours(day, prefs.macro_prints)?;
        let player: String = self.player.trim().chars().take(MAX_NAME).collect();
        Ok(Setup {
            prefs,
            auctions: self.auctions,
            spreads: self.spreads,
            bank: self.bank.clone(),
            player: (!player.is_empty()).then_some(player),
            from: (from != day.open).then_some(from),
            to: (to != day.close).then_some(to),
            pace: self.pace,
            tips: Some(format!("{tips:?}").to_lowercase()),
            ..Setup::default()
        })
    }
}

/// `10:30`.
fn clock(t: SimTime) -> String {
    let s = t.to_string();
    s.strip_suffix(":00").unwrap_or(&s).to_owned()
}

/// The screen before a game.
pub struct StartScreen {
    pub choices: Choices,
    /// Of the day, as typed.
    pub seed: String,
    /// What the desk will open with: the brokers' and the tips' settings are changed here.
    pub saved: Saved,
    pub message: Option<String>,
    /// Start was asked for: drawn once before the market runs.
    asked: u8,
    /// The game asked for is the tutorial, from this chapter.
    pub course: Option<usize>,
    /// Skipping the tutorial was asked for, not yet confirmed.
    skipping: bool,
}

impl StartScreen {
    pub fn new(day: &DayPlan, saved: Saved) -> Self {
        let mut choices = saved.choices.clone().unwrap_or_default();
        let mut message = None;
        let known = |code: &String| day.names.iter().any(|n| n.code == *code);
        if let Some(code) = choices.bank.take_if(|c| !known(c)) {
            message = Some(format!("no bank {code} any more"));
        }
        let macro_on = saved.session.macro_prints;
        if choices.part == Part::Flash && day.hours(Part::Flash, macro_on).is_none() {
            choices.part = Part::Whole;
        }
        Self {
            choices,
            seed: day.seed.to_string(),
            saved,
            message,
            asked: 0,
            course: None,
            skipping: false,
        }
    }

    /// One frame. Returns the seed and the set-up once the player starts.
    pub fn show(&mut self, ui: &mut Ui, day: &DayPlan) -> Option<(u64, Setup)> {
        let pal = palette(ui);
        let open = self.saved.tutorial.opens_games();
        let ready = if open {
            self.ready(day)
        } else {
            Err(String::new())
        };
        let mut start = false;
        let mut course = None;
        egui::CentralPanel::default().show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let width = (WIDTH * pal.scale).min(ui.available_width());
                let side = (ui.available_width() - width) / 2.0;
                ui.horizontal_top(|ui| {
                    ui.add_space(side);
                    ui.allocate_ui_with_layout(
                        egui::vec2(width, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            if open {
                                start = self.contents(ui, day, &ready);
                                ui.add_space(16.0);
                            }
                            course = self.tutorial(ui);
                        },
                    );
                });
            });
        });
        let enter = ui.input(|i| i.key_pressed(Key::Enter)) && !egui::Popup::is_any_open(ui.ctx());
        if self.asked == 0 && course.is_some() {
            self.course = course;
            self.asked = 1;
            self.message = Some("the market of the tutorial opens...".into());
            ui.ctx().request_repaint();
            return None;
        }
        if self.asked == 0 && (start || enter) && ready.is_ok() {
            self.asked = 1;
            self.message = Some("the market opens...".into());
            ui.ctx().request_repaint();
            return None;
        }
        // Drawn with its message first: the headless market takes a while.
        if self.asked == 1 {
            self.asked = 2;
            ui.ctx().request_repaint();
            return None;
        }
        if self.asked == 2 {
            self.asked = 0;
            if self.course.is_some() {
                let setup = self.choices.tutorial_setup(day);
                if let Err(e) = &setup {
                    self.course = None;
                    self.message = Some(e.clone());
                }
                return setup.ok();
            }
            return ready.ok();
        }
        None
    }

    /// The tutorial: to play or skip before any other game, then to play again. Returns the
    /// chapter to start at, once asked for.
    fn tutorial(&mut self, ui: &mut Ui) -> Option<usize> {
        let pal = palette(ui);
        let at = self.saved.tutorial.resume_at();
        if self.saved.tutorial.opens_games() {
            let text = match &self.saved.tutorial {
                Tutorial::Running { .. } => format!(
                    "resume the replay of the tutorial (chapter {} of {})",
                    at + 1,
                    COURSE.len()
                ),
                _ => "replay the tutorial".into(),
            };
            return ui.add(Button::new(text)).clicked().then_some(at);
        }
        ui.add_space(24.0);
        ui.label(RichText::new("TUTORIAL").size(pal.size(26.0)).strong());
        ui.label(
            "Before your first game, the tutorial walks you through the desk step by step: \
             every screen and command of a trading day, and the options to try or skip. It \
             stops where you leave it and resumes there.",
        );
        ui.add_space(12.0);
        let text = match &self.saved.tutorial {
            Tutorial::Running { .. } => {
                format!(
                    "RESUME THE TUTORIAL (chapter {} of {})",
                    at + 1,
                    COURSE.len()
                )
            }
            _ => "START THE TUTORIAL".into(),
        };
        let start = Button::new(RichText::new(text).size(pal.size(18.0)).strong());
        let start = ui.add(start).clicked();
        ui.add_space(12.0);
        if self.skipping {
            ui.label(
                RichText::new("Skip it? Normal games open, and the tutorial stays here to replay.")
                    .color(pal.alert),
            );
            ui.horizontal(|ui| {
                if ui.button("yes, skip the tutorial").clicked() {
                    self.saved.tutorial = Tutorial::Skipped;
                    self.skipping = false;
                }
                if ui.button("no").clicked() {
                    self.skipping = false;
                }
            });
        } else if ui.button("skip the tutorial").clicked() {
            self.skipping = true;
        }
        if let Some(m) = &self.message {
            ui.label(RichText::new(m).color(pal.alert));
        }
        start.then_some(at)
    }

    fn ready(&self, day: &DayPlan) -> Result<(u64, Setup), String> {
        let seed = self.seed.trim().parse();
        let seed = seed.map_err(|_| format!("`{}` is not a seed: a whole number", self.seed))?;
        let (prefs, tips) = (self.saved.session, self.saved.tips.show);
        Ok((seed, self.choices.setup(day, prefs, tips)?))
    }

    /// It failed.
    pub fn refused(&mut self, why: String) {
        self.message = Some(why);
    }

    fn contents(
        &mut self,
        ui: &mut Ui,
        day: &DayPlan,
        ready: &Result<(u64, Setup), String>,
    ) -> bool {
        let pal = palette(ui);
        ui.add_space(24.0);
        ui.label(RichText::new("NEW GAME").size(pal.size(26.0)).strong());
        // Not the title of the day: it tells its prints.
        ui.label(
            RichText::new(format!("EUR inflation desk, {}{}", day.id, day.note)).color(pal.dim),
        );
        ui.add_space(12.0);
        Grid::new("start")
            .num_columns(2)
            .spacing([18.0, 10.0])
            .show(ui, |ui| {
                ui.label("Your name");
                field(ui, &mut self.choices.player, "player name", 260.0);
                ui.end_row();
                ui.label("Your bank");
                self.bank(ui, day);
                ui.end_row();
                ui.label("Part of the day");
                self.part(ui, day);
                ui.end_row();
                ui.label("Pace");
                self.pace(ui);
                ui.end_row();
                ui.label("With");
                ui.vertical(|ui| {
                    ui.checkbox(&mut self.choices.auctions, "the broker's auctions");
                    let platforms = "as platforms with a board of axes (or four plain ones)";
                    let platforms = Checkbox::new(&mut self.saved.session.platforms, platforms);
                    ui.add_enabled(self.choices.auctions, platforms);
                    ui.checkbox(&mut self.choices.spreads, "ZC spreads on the screen");
                    let flies = "ZC flies on the screen (2s5s10s, 5s10s30s)";
                    ui.checkbox(&mut self.saved.session.flies, flies);
                    let frcpi = "FR ZC and the FR–EA spread (fr10y, frea10y)";
                    ui.checkbox(&mut self.saved.session.frcpi, frcpi);
                    let bonds = "linkers and cash breakevens (DBRI33, OATEI29BE)";
                    ui.checkbox(&mut self.saved.session.bonds, bonds);
                    let nominals = "a nominal book (OAT36, DBR33), with the linkers";
                    let check = Checkbox::new(&mut self.saved.session.nominals, nominals);
                    ui.add_enabled(self.saved.session.bonds, check);
                    // One row, as the rate lines': the start button stays in sight.
                    ui.horizontal(|ui| {
                        let bonds = self.saved.session.bonds;
                        let iotas = "iotas (DBRI33IO), with the linkers";
                        let check = Checkbox::new(&mut self.saved.session.iotas, iotas);
                        ui.add_enabled(bonds, check);
                        let switches = "switches and flies (OATEI29/36)";
                        let check = Checkbox::new(&mut self.saved.session.switches, switches);
                        ui.add_enabled(bonds, check);
                    });
                    // One row: the start screen keeps its button in sight.
                    ui.horizontal(|ui| {
                        let fixings = "HICPxT fixings in YoY (mar26)";
                        ui.checkbox(&mut self.saved.session.fixings, fixings);
                        let rolls = "ZC rolls (roll10y)";
                        ui.checkbox(&mut self.saved.session.rolls, rolls);
                    });
                    let macro_prints = "macro prints (experimental)";
                    ui.checkbox(&mut self.saved.session.macro_prints, macro_prints);
                    wire_lang(ui, &mut self.saved.session);
                    let brokers = "prices given to brokers (show, check, repeat, spin)";
                    ui.checkbox(&mut self.saved.session.brokers, brokers);
                    let quotes = "quote-driven market (experimental)";
                    ui.checkbox(&mut self.saved.session.quotes, quotes)
                        .on_hover_text(
                            "No hidden fair: every dealer has its own opinion, the brokers' curves \
                             and their COMPOSITE come from what is quoted and traded, and your book \
                             is marked at the composite without your own prices.",
                        );
                    let policies = Checkbox::new(&mut self.saved.session.policies, POLICIES);
                    ui.add_enabled(self.choices.bank.is_some(), policies)
                        .on_hover_text(POLICIES_HOVER)
                        .on_disabled_hover_text("only when you trade for a bank");
                });
                ui.end_row();
                ui.label("Tips");
                ui.horizontal(|ui| {
                    for (show, text) in [
                        (Show::All, "all"),
                        (Show::Serious, "serious ones"),
                        (Show::Off, "none"),
                    ] {
                        ui.selectable_value(&mut self.saved.tips.show, show, text);
                    }
                });
                ui.end_row();
                ui.label("Seed");
                ui.horizontal(|ui| {
                    field(ui, &mut self.seed, "seed", 120.0);
                    ui.label(RichText::new("same seed, same market").color(pal.dim));
                });
                ui.end_row();
            });
        ui.add_space(10.0);
        let session = &self.saved.session;
        match self
            .choices
            .estimate(day, session.platforms, session.macro_prints)
        {
            Ok((accel, wall)) => {
                let min = (wall / 60.0).round().max(1.0);
                let text = format!("starts at ×{accel}, about {min:.0} min");
                ui.label(RichText::new(text).strong());
                let slow = "slower around prints and auctions, and while a broker waits for you";
                ui.label(RichText::new(slow).color(pal.dim));
                if let Pace::Wall(wanted) = self.choices.pace
                    && min > f64::from(wanted) + 1.0
                {
                    let text = "these hours cannot go faster than that";
                    ui.label(RichText::new(text).color(pal.alert));
                }
            }
            Err(_) => {
                ui.label("");
            }
        }
        ui.add_space(10.0);
        let start = egui::Button::new(RichText::new("START").size(pal.size(18.0)).strong());
        let start = ui.add_enabled(ready.is_ok(), start).clicked();
        if let Some(m) = &self.message {
            ui.label(RichText::new(m).color(pal.alert));
        }
        if let Err(e) = ready {
            ui.label(RichText::new(e).color(pal.bad));
        }
        for n in &self.saved.notices {
            ui.label(RichText::new(n).color(pal.alert));
        }
        ui.add_space(16.0);
        ui.label(RichText::new(FICTION).color(pal.dim));
        start
    }

    fn bank(&mut self, ui: &mut Ui, day: &DayPlan) {
        const NONE: &str = "none (dealers without names)";
        let chosen = self.choices.bank.as_ref();
        let found = chosen.and_then(|code| day.names.iter().find(|n| n.code == *code));
        let shown = found.map_or(NONE, |n| n.name.as_str());
        let r = ComboBox::from_id_salt("bank")
            .width(260.0)
            .height(500.0)
            .selected_text(shown)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.choices.bank, None, NONE);
                for n in &day.names {
                    let code = Some(n.code.clone());
                    ui.selectable_value(&mut self.choices.bank, code, &n.name);
                }
            });
        ui.ctx()
            .accesskit_node_builder(r.response.id, |node| node.set_label("bank"));
    }

    fn part(&mut self, ui: &mut Ui, day: &DayPlan) {
        ui.vertical(|ui| {
            for part in Part::ALL {
                let hours = day.hours(part, self.saved.session.macro_prints);
                if hours.is_none() && part != Part::Own {
                    continue;
                }
                ui.horizontal(|ui| {
                    let text = match hours {
                        Some((a, b)) => format!("{}  {} - {}", part.name(), clock(a), clock(b)),
                        None => part.name().into(),
                    };
                    ui.radio_value(&mut self.choices.part, part, text);
                    if part == Part::Own && self.choices.part == Part::Own {
                        field(ui, &mut self.choices.own[0], "start", 60.0);
                        ui.label("to");
                        field(ui, &mut self.choices.own[1], "end", 60.0);
                    }
                });
            }
        });
    }

    fn pace(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                let by_wall = matches!(self.choices.pace, Pace::Wall(_));
                if ui.radio(by_wall, "to last about").clicked() && !by_wall {
                    self.choices.pace = Pace::Wall(15);
                }
                if let Pace::Wall(min) = &mut self.choices.pace {
                    ui.add(egui::DragValue::new(min).range(WALL).suffix(" min"));
                    for n in [5, 10, 15, 20, 30, 45, 60] {
                        ui.selectable_value(min, n, n.to_string());
                    }
                }
            });
            ui.horizontal(|ui| {
                let by_hand = matches!(self.choices.pace, Pace::Accel(_));
                if ui.radio(by_hand, "a pace of my own").clicked() && !by_hand {
                    self.choices.pace = Pace::Accel(10);
                }
                if let Pace::Accel(n) = &mut self.choices.pace {
                    ui.add(egui::DragValue::new(n).range(1..=MAX_ACCEL).prefix("×"));
                }
                ui.label("(it can be changed at any time)");
            });
        });
    }
}

/// A field whose name is `label`.
fn field(ui: &mut Ui, value: &mut String, label: &str, width: f32) {
    let field = TextEdit::singleline(value)
        .id(Id::unique(("start field", label)))
        .char_limit(MAX_NAME)
        .desired_width(width);
    let r = ui.add(field);
    ui.ctx()
        .accesskit_node_builder(r.id, |node| node.set_label(label));
}

/// The language of the generated wire, beside the macro prints that bring it.
fn wire_lang(ui: &mut Ui, prefs: &mut SessionPrefs) {
    ui.add_enabled_ui(prefs.macro_prints, |ui| {
        ui.horizontal(|ui| {
            ui.label("    wire in");
            for (lang, name) in [(Lang::En, "English"), (Lang::Fr, "French")] {
                let r = ui.selectable_label(prefs.wire_lang == lang, name);
                ui.ctx()
                    .accesskit_node_builder(r.id, |n| n.set_label(format!("wire in {name}")));
                if r.clicked() {
                    prefs.wire_lang = lang;
                }
            }
        });
    });
}
