//! The game: the start screen, then the desk, then the start screen again.

use eframe::Storage;
use egui::Ui;

use crate::app::DeskApp;
use crate::session::{Session, Setup};
use crate::start::{DayPlan, StartScreen};
use crate::store::{self, Saved};

/// Opens a session of a seed as set up.
pub type Opener = Box<dyn FnMut(u64, Setup) -> Result<Session, String>>;

pub enum Screen {
    Start(Box<StartScreen>),
    Desk(Box<DeskApp>),
}

pub struct GameApp {
    opener: Opener,
    pub day: DayPlan,
    pub screen: Screen,
}

impl GameApp {
    /// The start screen.
    pub fn new(opener: Opener, day: DayPlan, saved: Saved, ctx: &egui::Context) -> Self {
        saved.prefs.apply(ctx);
        let screen = Screen::Start(Box::new(StartScreen::new(&day, saved)));
        Self {
            opener,
            day,
            screen,
        }
    }

    /// Straight to the desk, as the player chose last time, or else as `Setup::default` is.
    pub fn quick(mut opener: Opener, day: DayPlan, mut saved: Saved) -> Result<Self, String> {
        let first = saved.choices.is_none();
        let mut start = StartScreen::new(&day, std::mem::take(&mut saved));
        if first {
            start.choices = crate::start::Choices::plain();
        }
        let (prefs, tips) = (start.saved.session, start.saved.tips.show);
        let setup = start.choices.setup(&day, prefs, tips)?;
        let session = opener(day.seed, setup)?;
        // Not chosen by the player: nothing new to remember.
        let desk = DeskApp::restored(session, start.saved);
        Ok(Self {
            opener,
            day,
            screen: Screen::Desk(Box::new(desk)),
        })
    }

    /// One frame. Returns whether a new game is wanted: [`GameApp::start_again`].
    pub fn show(&mut self, ui: &mut Ui) -> bool {
        match &mut self.screen {
            Screen::Desk(desk) => {
                desk.show(ui);
                desk.new_game
            }
            Screen::Start(start) => {
                if let Some((seed, setup)) = start.show(ui, &self.day) {
                    match (self.opener)(seed, setup) {
                        Ok(session) => {
                            let mut saved = std::mem::take(&mut start.saved);
                            saved.choices = Some(start.choices.clone());
                            let course = start.course.take();
                            if course.is_none() {
                                // The one after has another market.
                                self.day.seed = seed.wrapping_add(1);
                            }
                            let mut desk = DeskApp::restored(session, saved);
                            if let Some(at) = course {
                                desk.start_course(at);
                            }
                            self.screen = Screen::Desk(Box::new(desk));
                        }
                        Err(e) => {
                            start.course = None;
                            start.refused(e);
                        }
                    }
                }
                false
            }
        }
    }

    /// Ends the game on the desk, remembers it in `storage`, and goes back to the start screen.
    pub fn start_again(&mut self, storage: &mut dyn Storage) {
        self.store(storage);
        if let Screen::Desk(desk) = &mut self.screen {
            desk.finish();
        }
        let saved = Saved::load(storage);
        self.screen = Screen::Start(Box::new(StartScreen::new(&self.day, saved)));
    }

    /// Writes what is remembered. The start screen only writes what it changes: the rest stays
    /// as it was found.
    pub fn store(&self, storage: &mut dyn Storage) {
        match &self.screen {
            Screen::Desk(desk) => desk.store(storage),
            Screen::Start(start) => {
                for a in &start.saved.aside {
                    a.keep(storage);
                }
                store::write(storage, store::GAME_KEY, &start.choices);
                store::write(storage, store::SESSION_KEY, &start.saved.session);
                store::write(storage, store::TIPS_KEY, &start.saved.tips);
                store::write(storage, store::TUTORIAL_KEY, &start.saved.tutorial);
            }
        }
    }
}

impl eframe::App for GameApp {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        if self.show(ui) {
            match frame.storage_mut() {
                Some(storage) => self.start_again(storage),
                None => self.start_again(&mut store::Memory::default()),
            }
        }
    }

    fn save(&mut self, storage: &mut dyn Storage) {
        self.store(storage);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Screen::Desk(desk) = &mut self.screen {
            desk.finish();
        }
    }
}
