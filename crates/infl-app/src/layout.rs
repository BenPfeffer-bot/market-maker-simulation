//! A desk layout as it is saved: which panels, where, and which are in their own OS window.
//!
//! Its own format rather than egui_dock's: a tree that was tampered with or comes from another
//! version must never reach egui_dock, which trusts its indices.

use egui_dock::{DockState, Node, NodeIndex, Split, Tree};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::panels::blotter::{BlotterView, Tab};
use crate::panels::{Pane, PaneKind};
use crate::windows::{Detached, Windows};

/// Splits on top of each other: egui_dock stores whole levels, so a tree of `n` takes 2^n nodes.
pub const MAX_DEPTH: usize = 14;
/// Panels of a layout.
pub const MAX_PANES: usize = 100;
/// Higher ids are given anew: there is always room for the next one.
const MAX_ID: u32 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dir {
    Right,
    Below,
}

/// Part of the main window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Area {
    Tabs {
        panes: Vec<Pane>,
        active: usize,
    },
    /// `fraction`: the share of `first`, on the left or on top.
    Split {
        dir: Dir,
        fraction: f32,
        first: Box<Area>,
        second: Box<Area>,
    },
}

impl Area {
    pub fn tabs(panes: Vec<Pane>) -> Self {
        Self::Tabs { panes, active: 0 }
    }

    pub fn right(fraction: f32, first: Area, second: Area) -> Self {
        Self::split(Dir::Right, fraction, first, second)
    }

    pub fn below(fraction: f32, first: Area, second: Area) -> Self {
        Self::split(Dir::Below, fraction, first, second)
    }

    fn split(dir: Dir, fraction: f32, first: Area, second: Area) -> Self {
        Self::Split {
            dir,
            fraction,
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    /// Without its empty parts, values in range; `Err` if it nests too deep to be real.
    fn repaired(self, depth: usize) -> Result<Option<Area>, String> {
        if depth > MAX_DEPTH {
            return Err("splits nested too deep".into());
        }
        match self {
            Self::Tabs { panes, .. } if panes.is_empty() => Ok(None),
            Self::Tabs { panes, active } => {
                let active = active.min(panes.len() - 1);
                Ok(Some(Self::Tabs { panes, active }))
            }
            Self::Split {
                dir,
                fraction,
                first,
                second,
            } => {
                let fraction = if fraction.is_finite() {
                    fraction.clamp(0.05, 0.95)
                } else {
                    0.5
                };
                Ok(
                    match (first.repaired(depth + 1)?, second.repaired(depth + 1)?) {
                        (Some(a), Some(b)) => Some(Self::split(dir, fraction, a, b)),
                        (one, None) | (None, one) => one,
                    },
                )
            }
        }
    }

    /// Splits on top of each other.
    fn depth(&self) -> usize {
        match self {
            Self::Tabs { .. } => 0,
            Self::Split { first, second, .. } => 1 + first.depth().max(second.depth()),
        }
    }

    fn panes_mut<'a>(&'a mut self, out: &mut Vec<&'a mut Pane>) {
        match self {
            Self::Tabs { panes, .. } => out.extend(panes),
            Self::Split { first, second, .. } => {
                first.panes_mut(out);
                second.panes_mut(out);
            }
        }
    }

    /// The first tabs, and which is in front.
    fn corner(&self) -> (&[Pane], usize) {
        match self {
            Self::Tabs { panes, active } => (panes, *active),
            Self::Split { first, .. } => first.corner(),
        }
    }

    fn leaf(&self) -> Node<Pane> {
        let (panes, active) = self.corner();
        let mut node = Node::leaf_with(panes.to_vec());
        if let Some(leaf) = node.get_leaf_mut() {
            // Repaired: in range.
            let _ = leaf.set_active_tab(active);
        }
        node
    }

    /// Splits the leaf at `node`, which holds `self.corner()`.
    fn place(&self, tree: &mut Tree<Pane>, node: NodeIndex) {
        if let Self::Split {
            dir,
            fraction,
            first,
            second,
        } = self
        {
            let split = match dir {
                Dir::Right => Split::Right,
                Dir::Below => Split::Below,
            };
            let [a, b] = tree.split(node, split, *fraction, second.leaf());
            first.place(tree, a);
            second.place(tree, b);
        }
    }

    fn of(nodes: &[&Node<Pane>], at: NodeIndex) -> Option<Area> {
        let split = |dir, fraction| {
            let first = Self::of(nodes, at.left());
            let second = Self::of(nodes, at.right());
            match (first, second) {
                (Some(a), Some(b)) => Some(Self::split(dir, fraction, a, b)),
                (one, None) | (None, one) => one,
            }
        };
        match nodes.get(at.0)? {
            Node::Empty => None,
            Node::Leaf(l) if l.tabs.is_empty() => None,
            Node::Leaf(l) => Some(Self::Tabs {
                panes: l.tabs.clone(),
                active: l.active.0,
            }),
            Node::Horizontal(s) => split(Dir::Right, s.fraction),
            Node::Vertical(s) => split(Dir::Below, s.fraction),
        }
    }
}

/// Everything on the player's screens.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    /// The main window; `None`: every panel is closed.
    pub dock: Option<Area>,
    pub windows: Vec<Detached>,
}

impl Layout {
    pub fn docked(area: Area) -> Self {
        Self {
            dock: Some(area),
            windows: Vec::new(),
        }
    }

    pub fn of(dock: &DockState<Pane>, windows: &Windows) -> Self {
        Self {
            dock: area(dock),
            windows: windows.list().to_vec(),
        }
    }

    /// A saved layout, repaired, without the panels that cannot be read: their names. `Err` if
    /// nothing is left of it.
    pub fn read(mut value: Value) -> Result<(Self, Vec<String>), String> {
        let mut dropped = Vec::new();
        if let Some(dock) = value.get_mut("dock") {
            drop_unknown(dock, &mut dropped);
        }
        if let Some(windows) = value.get_mut("windows").and_then(Value::as_array_mut) {
            windows.retain(|w| is_known(&w["pane"], &mut dropped));
        }
        let layout: Layout = serde_json::from_value(value).map_err(|e| e.to_string())?;
        let layout = layout.repaired()?;
        if !dropped.is_empty() && layout == Layout::default() {
            return Err(format!("no panel `{}`", dropped.join("`, `")));
        }
        Ok((layout, dropped))
    }

    /// In range, every panel with its own id. `Err`: not a layout that a desk could have made.
    pub fn repaired(self) -> Result<Self, String> {
        let Self { dock, windows } = self;
        let mut dock = match dock {
            Some(a) => a.repaired(0)?,
            None => None,
        };
        let mut windows: Vec<Detached> = windows.into_iter().map(Detached::repaired).collect();
        let mut panes = Vec::new();
        if let Some(a) = &mut dock {
            a.panes_mut(&mut panes);
        }
        panes.extend(windows.iter_mut().map(|w| &mut w.pane));
        if panes.len() > MAX_PANES {
            return Err(format!("{} panels", panes.len()));
        }
        let mut seen = std::collections::BTreeSet::new();
        for p in panes {
            if p.id > MAX_ID {
                p.id = 1;
            }
            // At most MAX_PANES are taken.
            while !seen.insert(p.id) {
                p.id += 1;
            }
        }
        Ok(Self { dock, windows })
    }

    /// A repaired layout on the screen.
    pub fn build(&self) -> (DockState<Pane>, Windows) {
        let mut dock = DockState::new(Vec::new());
        let tree = dock.main_surface_mut();
        match &self.dock {
            Some(area) => {
                *tree = Tree::new(area.corner().0.to_vec());
                let _ = tree.set_active_tab(NodeIndex::root(), area.corner().1);
                area.place(tree, NodeIndex::root());
                // `split` gives the focus to what it adds: the first panel is as good.
                if let Some(first) = tree.iter().position(Node::is_leaf) {
                    tree.set_focused_node(NodeIndex(first));
                }
            }
            None => *tree = Tree::default(),
        }
        (dock, Windows::new(self.windows.clone()))
    }
}

fn area(dock: &DockState<Pane>) -> Option<Area> {
    let nodes: Vec<&Node<Pane>> = dock.main_surface().iter().collect();
    Area::of(&nodes, NodeIndex::root())
}

/// More splits on top of each other than a saved layout may have.
pub fn too_deep(dock: &DockState<Pane>) -> bool {
    area(dock).is_some_and(|a| a.depth() > MAX_DEPTH)
}

/// Whether a saved panel can be read; else its name goes to `dropped`.
fn is_known(pane: &Value, dropped: &mut Vec<String>) -> bool {
    let known = Pane::deserialize(pane).is_ok();
    if !known {
        let kind = &pane["kind"];
        let of = kind.as_object().and_then(|o| o.keys().next());
        let name = of.map(String::as_str).or(kind.as_str());
        dropped.push(name.unwrap_or("?").into());
    }
    known
}

/// Takes the panels that cannot be read out of a saved area.
fn drop_unknown(area: &mut Value, dropped: &mut Vec<String>) {
    if let Some(split) = area.get_mut("Split") {
        for part in ["first", "second"] {
            if let Some(part) = split.get_mut(part) {
                drop_unknown(part, dropped);
            }
        }
    }
    let Some(tabs) = area.get_mut("Tabs") else {
        return;
    };
    let active = tabs.get("active").and_then(Value::as_u64);
    let mut before = 0;
    if let Some(panes) = tabs.get_mut("panes").and_then(Value::as_array_mut) {
        let mut n = 0;
        panes.retain(|p| {
            let known = is_known(p, dropped);
            before += u64::from(!known && active.is_some_and(|a| n < a));
            n += 1;
            known
        });
    }
    // The one in front stays there.
    if let Some(active) = active.filter(|_| before > 0) {
        tabs["active"] = (active - before).into();
    }
}

/// The layouts that come with the desk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    MarketMaking,
    Risk,
    Broker,
    Tutorial,
}

impl Preset {
    pub const ALL: [Preset; 4] = [
        Preset::MarketMaking,
        Preset::Risk,
        Preset::Broker,
        Preset::Tutorial,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Preset::MarketMaking => "Market making",
            Preset::Risk => "Risk",
            Preset::Broker => "Broker",
            Preset::Tutorial => "Tutorial",
        }
    }

    /// `ten`: the 10y line of an IDB panel.
    pub fn layout(self, ten: usize) -> Layout {
        let mut next = 0;
        let mut one = |kind: PaneKind| {
            next += 1;
            Pane::new(kind, next)
        };
        let mut tabs =
            |kinds: Vec<PaneKind>| Area::tabs(kinds.into_iter().map(&mut one).collect::<Vec<_>>());
        use PaneKind as K;
        let area = match self {
            Preset::MarketMaking => {
                let runs = tabs(vec![K::Runs, K::grid()]);
                let spreads = tabs(vec![K::Spreads, K::matrix()]);
                let blotter = tabs(vec![K::blotter()]);
                let risk = tabs(vec![K::Risk]);
                let idb = tabs(vec![K::Idb { pillar: ten }]);
                let pnl = tabs(vec![K::Pnl]);
                let macro_ = tabs(vec![K::Macro, K::news()]);
                let brent = tabs(vec![K::Brent]);
                let squawk = tabs(vec![K::Squawk, K::activity()]);
                let hod = tabs(vec![K::Hod]);
                let left = Area::below(
                    0.62,
                    Area::right(0.5, runs, spreads),
                    Area::right(0.74, blotter, risk),
                );
                let right = Area::right(
                    0.4,
                    Area::below(0.6, idb, pnl),
                    Area::below(0.5, macro_, brent),
                );
                Area::below(
                    0.82,
                    Area::right(0.58, left, right),
                    Area::right(0.7, squawk, hod),
                )
            }
            Preset::Risk => {
                let risk = tabs(vec![K::Risk, K::book()]);
                let pnl = tabs(vec![K::Pnl]);
                let hod = tabs(vec![K::Hod]);
                let trades = tabs(vec![K::Blotter(BlotterView {
                    tab: Tab::Trades,
                    ..BlotterView::default()
                })]);
                let runs = tabs(vec![K::Runs]);
                let activity = tabs(vec![K::activity(), K::Squawk]);
                let macro_ = tabs(vec![K::Macro]);
                let middle = Area::below(0.5, trades, activity);
                let right = Area::below(0.55, runs, macro_);
                Area::right(
                    0.36,
                    Area::below(0.7, risk, Area::right(0.5, pnl, hod)),
                    Area::right(0.5, middle, right),
                )
            }
            Preset::Broker => {
                let grid = tabs(vec![K::grid()]);
                let spreads = tabs(vec![K::Spreads]);
                let idb = tabs(vec![K::Idb { pillar: ten }]);
                let orders = tabs(vec![K::Blotter(BlotterView {
                    tab: Tab::Orders,
                    ..BlotterView::default()
                })]);
                let activity = tabs(vec![K::brokers(), K::activity()]);
                let squawk = tabs(vec![K::Squawk]);
                let right = Area::below(0.55, Area::right(0.62, spreads, idb), orders);
                Area::below(
                    0.75,
                    Area::right(0.52, grid, right),
                    Area::right(0.5, activity, squawk),
                )
            }
            Preset::Tutorial => {
                let runs = tabs(vec![K::Runs, K::grid()]);
                let spreads = tabs(vec![K::Spreads, K::Macro]);
                let blotter = tabs(vec![K::blotter()]);
                let risk = tabs(vec![K::Risk]);
                let squawk = tabs(vec![K::Squawk, K::activity()]);
                let hod = tabs(vec![K::Hod]);
                let guide = tabs(vec![K::Guide, K::Maths]);
                let left = Area::below(
                    0.82,
                    Area::below(
                        0.62,
                        Area::right(0.5, runs, spreads),
                        Area::right(0.74, blotter, risk),
                    ),
                    Area::right(0.6, squawk, hod),
                );
                Area::right(0.7, left, guide)
            }
        };
        Layout::docked(area)
    }
}
