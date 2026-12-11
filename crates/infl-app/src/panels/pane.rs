//! A panel on the desk: what it shows, and the state of its own that is saved with the layout.

use egui::{Id, Rect, Ui, WidgetText};
use egui_dock::{NodePath, TabViewer};
use infl_guide::Look;
use infl_guide::maths::MathsPrefs;
use infl_sim::debrief::Product;
use serde::{Deserialize, Serialize};

use super::activity::ActivityView;
use super::blotter::BlotterView;
use super::book::{BookView, Notes};
use super::grid::GridView;
use super::matrix::MatrixView;
use super::news::NewsView;
use super::sheet::SheetView;
use super::{
    BrokersView, Ticks, activity, blotter, book, brent, brokers, feed, grid, guide, hod, macro_,
    market, maths, matrix, news, platforms, pnl, risk, saison, sheet, spreads,
};
use crate::brokers::{Question, questions};
use crate::command_bar::CommandBar;
use crate::keymap::{Action, Keymap};
use crate::question::QuestionLine;
use crate::session::Session;
use crate::typing::Typing;

/// What a panel shows, with the choices made in it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PaneKind {
    Runs,
    /// IDB depth of one line: see [`idb_line`].
    Idb {
        pillar: usize,
    },
    Grid(GridView),
    Blotter(BlotterView),
    Risk,
    Pnl,
    Squawk,
    Activity(ActivityView),
    Hod,
    Macro,
    Brent,
    Spreads,
    /// Lessons, goals, glossary.
    Guide,
    /// The talks with the brokers.
    Brokers(BrokersView),
    /// What the player holds.
    Book(BookView),
    /// Lessons, calculator and exercises of the mathematics of the curve.
    Maths,
    /// The auction platforms of the day and the board of axes.
    Auctions,
    News(NewsView),
    Matrix(MatrixView),
    Sheet(SheetView),
    /// Government bonds: with bonds on, the linker and breakeven screens to trade; then the
    /// read-only sheet.
    Bonds,
    /// The seasonal factors of the curve, the index carry month by month, raw and adjusted
    /// breakevens.
    Seasonality,
}

impl PaneKind {
    /// One of each, as new.
    pub fn all() -> Vec<PaneKind> {
        vec![
            Self::Runs,
            Self::Idb { pillar: 0 },
            Self::grid(),
            Self::blotter(),
            Self::Risk,
            Self::Pnl,
            Self::Squawk,
            Self::activity(),
            Self::Hod,
            Self::Macro,
            Self::Brent,
            Self::Spreads,
            Self::Guide,
            Self::brokers(),
            Self::book(),
            Self::Maths,
            Self::Auctions,
            Self::news(),
            Self::matrix(),
            Self::sheet(),
            Self::Bonds,
            Self::Seasonality,
        ]
    }

    pub fn grid() -> Self {
        Self::Grid(GridView::default())
    }

    pub fn activity() -> Self {
        Self::Activity(ActivityView::default())
    }

    pub fn blotter() -> Self {
        Self::Blotter(BlotterView::default())
    }

    pub fn brokers() -> Self {
        Self::Brokers(BrokersView::default())
    }

    pub fn book() -> Self {
        Self::Book(BookView::default())
    }

    pub fn news() -> Self {
        Self::News(NewsView::default())
    }

    pub fn matrix() -> Self {
        Self::Matrix(MatrixView::default())
    }

    pub fn sheet() -> Self {
        Self::Sheet(SheetView::default())
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Runs => "RUNS / CURVE",
            Self::Idb { .. } => "IDB",
            Self::Grid(_) => "BROKER GRID",
            Self::Blotter(_) => "BLOTTER",
            Self::Risk => "RISK",
            Self::Pnl => "PnL",
            Self::Squawk => "SQUAWK",
            Self::Activity(_) => "ACTIVITY",
            Self::Hod => "HoD CHAT",
            Self::Macro => "MACRO",
            Self::Spreads => "SPREADS / FWD",
            Self::Brent => "BRENT",
            Self::Guide => "GUIDE",
            Self::Brokers(_) => "BROKERS",
            Self::Book(_) => "BOOK",
            Self::Maths => "MATHS",
            Self::Auctions => "AUCTIONS",
            Self::News(_) => "NEWS",
            Self::Matrix(_) => "MATRIX",
            Self::Sheet(_) => "SHEETS",
            Self::Bonds => "BONDS",
            Self::Seasonality => "SAISONNALITÉ",
        }
    }
}

/// One panel. Its `id` is its own among the open ones: two panels of a kind are told apart by
/// it, and so are their egui ids.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pane {
    pub kind: PaneKind,
    pub id: u32,
}

impl Pane {
    pub fn new(kind: PaneKind, id: u32) -> Self {
        Self { kind, id }
    }

    /// An egui id of this panel, the same wherever it is.
    pub fn egui_id(&self) -> Id {
        Id::unique(("pane", self.kind.name(), self.id))
    }

    pub fn title(&self, s: &Session) -> String {
        match &self.kind {
            PaneKind::Idb { pillar } => {
                let name = idb_line(s, *pillar).map(|l| l.to_string());
                format!("IDB {}", name.unwrap_or_default())
            }
            PaneKind::Hod if s.view().unacked_hod() > 0 => {
                format!("HoD CHAT ({})", s.view().unacked_hod())
            }
            PaneKind::Brokers(_) => {
                let log = &s.view().brokers;
                let unread: usize = crate::brokers::all().map(|b| log.unread(b)).sum();
                match unread {
                    _ if !questions(s).is_empty() => "BROKERS (!)".into(),
                    0 => "BROKERS".into(),
                    n => format!("BROKERS ({n})"),
                }
            }
            PaneKind::News(view) => view.title(s),
            k => k.name().into(),
        }
    }
}

/// What an IDB panel shows: an index into the swap lines (the pillars, then the FR lines), then
/// into the listed spreads and flies.
pub fn idb_line(s: &Session, index: usize) -> Option<Product> {
    let sim = s.sim();
    let swaps = crate::lines::swap_lines(s);
    match swaps.get(index) {
        Some(i) => Some((*i).into()),
        None => {
            let k = index - swaps.len();
            let spreads = sim.spreads().into_iter().map(Product::Spread);
            let flies = sim.flies().into_iter().map(Product::Fly);
            spreads.chain(flies).nth(k)
        }
    }
}

/// What the menu of a tab asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Duplicate(u32),
    Detach(u32),
}

/// Everything a panel may use while drawing.
pub struct Viewer<'a> {
    pub session: &'a mut Session,
    pub bar: &'a mut CommandBar,
    pub ticks: &'a Ticks,
    pub keymap: &'a Keymap,
    /// What the brokers wait for.
    pub(crate) questions: &'a [Question],
    pub(crate) question_line: &'a QuestionLine,
    /// To follow the text fields with.
    pub(crate) typing: &'a mut Typing,
    /// The player's, on the lines of the book.
    pub(crate) notes: &'a mut Notes,
    /// Scores of the exercises, kept with the settings.
    pub(crate) maths: &'a mut MathsPrefs,
    /// egui time (wall seconds), for flashes only.
    pub now: f64,
    /// Parts of the main window a tip may not cover.
    pub(crate) clear: Vec<Rect>,
    pub wanted: Wanted,
}

/// What the panels ask for, done once they are drawn.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    /// The line an IDB panel should show.
    pub idb: Option<usize>,
    /// A view to put before the player.
    pub look: Option<Look>,
    pub asks: Vec<Ask>,
    /// Shortcuts pressed in a detached window.
    pub actions: Vec<Action>,
    /// The line of the book to open.
    pub book: Option<String>,
    /// The lessons of mathematics.
    pub maths: bool,
}

impl Viewer<'_> {
    /// Draws a panel, docked or in its own window.
    pub fn show(&mut self, ui: &mut Ui, pane: &mut Pane) {
        let id = pane.egui_id();
        match &mut pane.kind {
            PaneKind::Runs => market::runs(ui, self),
            PaneKind::Idb { pillar } => market::idb(ui, self, pillar, id),
            PaneKind::Brent => brent::brent(ui, self, id),
            PaneKind::Grid(view) => grid::grid(ui, self, view, id),
            PaneKind::Blotter(view) => blotter::blotter(ui, self, view, id),
            PaneKind::Risk => risk::risk(ui, self),
            PaneKind::Pnl => pnl::pnl(ui, self),
            PaneKind::Hod => hod::hod(ui, self, id),
            PaneKind::Squawk => feed::squawk(ui, self, id),
            PaneKind::Activity(view) => activity::activity(ui, self, view, id),
            PaneKind::Spreads => spreads::spreads(ui, self),
            PaneKind::Macro => macro_::macro_(ui, self, id),
            PaneKind::Guide => guide::guide(ui, self, id),
            PaneKind::Brokers(view) => brokers::brokers(ui, self, view, id),
            PaneKind::Book(view) => book::book(ui, self, view, id),
            PaneKind::Bonds => super::bonds::bonds(ui, self, id),
            PaneKind::Maths => maths::maths(ui, self, id),
            PaneKind::Auctions => platforms::auctions(ui, self, id),
            PaneKind::News(view) => news::news(ui, self, view, id),
            PaneKind::Matrix(view) => matrix::matrix(ui, self, view, id),
            PaneKind::Sheet(view) => sheet::sheet(ui, self, view, id),
            PaneKind::Seasonality => saison::saison(ui, self, id),
        }
    }
}

impl TabViewer for Viewer<'_> {
    type Tab = Pane;

    fn id(&mut self, pane: &mut Pane) -> Id {
        pane.egui_id()
    }

    fn title(&mut self, pane: &mut Pane) -> WidgetText {
        pane.title(self.session).into()
    }

    fn ui(&mut self, ui: &mut Ui, pane: &mut Pane) {
        self.show(ui, pane);
    }

    fn context_menu(&mut self, ui: &mut Ui, pane: &mut Pane, _path: NodePath) {
        for (text, ask) in [
            ("Duplicate", Ask::Duplicate(pane.id)),
            ("Detach in its own window", Ask::Detach(pane.id)),
        ] {
            if ui.button(text).clicked() {
                self.wanted.asks.push(ask);
                ui.close();
            }
        }
    }

    /// Windows are the OS's: see [`crate::windows`].
    fn allowed_in_windows(&self, _pane: &mut Pane) -> bool {
        false
    }
}
