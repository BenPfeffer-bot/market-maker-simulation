//! The auction popup: a window over the dock while the broker holds a session.
//!
//! Reads `Sim::auction()` only, so it knows no more than the flash of each instrument and
//! the player's own interests. Its buttons send the same lines as the command bar.

use std::collections::BTreeMap;

use egui::{Align2, Context, Grid, Id, Rect, RichText, TextEdit, TextStyle, Ui, Vec2, Window};
use infl_core::{Bp8, Instrument, Segment, Side, SimTime};
use infl_sim::{AuctionLine, AuctionView};

use super::market::{change_text, dash};
use super::pulsing;
use crate::command_bar::CommandBar;
use crate::prefs::palette;
use crate::session::Session;

/// Size of a new interest unless typed over, EUR mm.
const DEFAULT_SIZE: &str = "10";
/// The status line announces a session this long before it opens.
const HINT: i64 = 30 * SimTime::SECOND;

/// The window, points: all rows, with room for the three buttons.
const SIZE: Vec2 = Vec2::new(500.0, 400.0);
/// Kept clear around it.
const MARGIN: f32 = 8.0;

const TABS: [(Segment, &str); 4] = [
    (Segment::Swaps, "SWAPS"),
    (Segment::Nominals, "NOMINALS"),
    (Segment::Fixings, "FIXINGS"),
    (Segment::IlBonds, "IL BONDS"),
];

/// Columns: header and width in characters (0: a widget).
const COLUMNS: [(&str, usize); 6] = [
    ("", 4),
    ("frozen", 9),
    ("live bp", 7),
    ("you", 9),
    ("size mm", 0),
    ("", 0),
];

/// What the popup remembers between frames.
pub struct AuctionPopup {
    /// Session the rest is about.
    session_id: Option<u64>,
    minimised: bool,
    tab: Segment,
    /// Size fields typed over.
    sizes: BTreeMap<Instrument, String>,
    /// The size field with the keyboard.
    editing: Option<Id>,
    /// Where the window is, if it is in sight.
    rect: Option<Rect>,
    /// The layer of the window, with its rect.
    layer: Option<egui::LayerId>,
}

impl Default for AuctionPopup {
    fn default() -> Self {
        Self {
            session_id: None,
            minimised: false,
            tab: Segment::Swaps,
            sizes: BTreeMap::new(),
            editing: None,
            rect: None,
            layer: None,
        }
    }
}

impl AuctionPopup {
    /// The player is typing a size: the command bar leaves the keyboard alone.
    pub fn editing(&self) -> bool {
        self.editing.is_some()
    }

    /// Where the window is, if it is in sight.
    pub fn rect(&self) -> Option<Rect> {
        self.rect
    }

    pub fn layer(&self) -> Option<egui::LayerId> {
        self.layer
    }

    /// Status line: the countdown button, or what is about to open.
    pub fn status(&mut self, ui: &mut Ui, session: &Session) {
        let pal = palette(ui);
        let sim = session.sim();
        let now = sim.time();
        if let Some(a) = sim.auction() {
            self.follow(&a);
            let text = format!("AUCTION {}", countdown(a.closes_at, now));
            let text = RichText::new(text).color(pal.alert).strong();
            if ui.selectable_label(!self.minimised, text).clicked() {
                self.minimised = !self.minimised;
            }
            ui.separator();
        } else if let Some(s) = opens_in(&sim.auction_windows(), now) {
            ui.label(RichText::new(format!("auction in {s} s")).color(pal.alert));
            ui.separator();
        }
    }

    /// A new session starts afresh and shows on its own.
    fn follow(&mut self, a: &AuctionView) {
        if self.session_id != Some(a.session_id) {
            *self = Self {
                session_id: Some(a.session_id),
                tab: a.segment,
                ..Self::default()
            };
        }
    }

    /// Draws the window over `area`, if a session is open.
    pub fn show(
        &mut self,
        ctx: &Context,
        area: Rect,
        session: &mut Session,
        bar: &mut CommandBar,
        now: f64,
    ) {
        self.rect = None;
        let Some(a) = session.sim().auction() else {
            self.editing = None;
            return;
        };
        self.follow(&a);
        if self.minimised {
            self.editing = None;
            return;
        }
        let room = (area.size() - Vec2::splat(2.0 * MARGIN)).max(Vec2::splat(60.0));
        let mut send = None;
        let shown = Window::new("AUCTION")
            .id(Id::unique("auction"))
            .collapsible(false)
            .scroll([true, true])
            .default_size(SIZE.min(room))
            .max_size(room)
            .pivot(Align2::RIGHT_TOP)
            .default_pos(area.right_top() + Vec2::new(-MARGIN, MARGIN))
            .constrain_to(area)
            .show(ctx, |ui| send = self.content(ui, &a, session, now));
        self.layer = shown.as_ref().map(|w| w.response.layer_id);
        self.rect = shown.map(|w| w.response.rect);
        if let Some(line) = send {
            bar.message = Some(match session.submit(&line) {
                Ok(m) => (format!("{line}: {m}"), false),
                Err(e) => (format!("{line}: {e}"), true),
            });
        }
    }

    /// The line to send, if a button was clicked.
    fn content(
        &mut self,
        ui: &mut Ui,
        a: &AuctionView,
        session: &Session,
        now: f64,
    ) -> Option<String> {
        let pal = palette(ui);
        ui.horizontal(|ui| {
            for (segment, name) in TABS {
                ui.selectable_value(&mut self.tab, segment, name);
            }
            ui.separator();
            if ui.button("minimise").clicked() {
                self.minimised = true;
            }
        });
        if self.tab != a.segment {
            self.editing = None;
            ui.label(RichText::new(format!("{}: not modelled yet", self.tab)).color(pal.dim));
            return None;
        }
        let left = countdown(a.closes_at, session.sim().time());
        ui.label(RichText::new(format!("closes {} ({left})", a.closes_at)).color(pal.dim));
        let mut send = None;
        Grid::new("auction")
            .striped(true)
            .num_columns(COLUMNS.len())
            .spacing([8.0, pal.gap])
            .show(ui, |ui| {
                for (h, w) in COLUMNS {
                    ui.label(RichText::new(format!("{h:>w$}")).color(pal.dim));
                }
                ui.end_row();
                for l in &a.lines {
                    let live = session
                        .sim()
                        .pillar_of(l.instr)
                        .and_then(|i| session.sim().order_book(i).mid_bp8());
                    if let Some(line) = self.row(ui, l, live, now) {
                        send = Some(line);
                    }
                    ui.end_row();
                }
            });
        send
    }

    fn row(&mut self, ui: &mut Ui, l: &AuctionLine, live: Option<f64>, now: f64) -> Option<String> {
        let pal = palette(ui);
        let instr = l.instr;
        let mut send = None;
        ui.label(RichText::new(format!("{instr:<w$}", w = COLUMNS[0].1)).strong());
        let [mid, away, own] = cells(l, live);
        let text = RichText::new(mid).strong().color(pal.strong);
        ui.label(if l.flashing {
            pulsing(&pal, text, now)
        } else {
            text
        });
        ui.label(RichText::new(format!("{away:>w$}", w = COLUMNS[2].1)));
        ui.label(RichText::new(format!("{own:>w$}", w = COLUMNS[3].1)).color(pal.mine));
        let size = self.size_field(ui, instr);
        ui.horizontal(|ui| {
            for (side, what) in [(Side::Buy, "buy"), (Side::Sell, "sell")] {
                if named_button(ui, what, instr) {
                    send = Some(interest_line(instr, side, &size));
                }
            }
            if l.own.is_some() && named_button(ui, "pull", instr) {
                send = Some(format!("pull {instr}"));
            }
        });
        send
    }

    /// Returns the size to post.
    fn size_field(&mut self, ui: &mut Ui, instr: Instrument) -> String {
        let text = self
            .sizes
            .entry(instr)
            .or_insert_with(|| DEFAULT_SIZE.into());
        let id = Id::unique(("auction_size", instr));
        let r = ui.add(
            TextEdit::singleline(text)
                .id(id)
                .font(TextStyle::Monospace)
                .desired_width(40.0),
        );
        label_for_access(ui, id, format!("size {instr}"));
        // The bar takes the keyboard back every frame unless told not to, so only a click
        // in the field gets here, until Enter, Escape or a click elsewhere.
        if r.has_focus() {
            self.editing = Some(id);
        } else if self.editing == Some(id) {
            self.editing = None;
        }
        text.clone()
    }
}

/// The accessible name tells rows apart, the visible text stays short.
fn named_button(ui: &mut Ui, what: &str, instr: Instrument) -> bool {
    let r = ui.small_button(what);
    label_for_access(ui, r.id, format!("{what} {instr}"));
    r.clicked()
}

fn label_for_access(ui: &Ui, id: Id, label: String) {
    ui.ctx()
        .accesskit_node_builder(id, |node| node.set_label(label));
}

/// The command bar's line for a click on buy or sell.
fn interest_line(instr: Instrument, side: Side, size: &str) -> String {
    let side = match side {
        Side::Buy => "buy",
        Side::Sell => "sell",
    };
    format!("int {instr} {side} {}", size.trim())
}

/// Frozen mid (marked when it flashes), live IDB mid (ticks) less frozen in bp, own interest.
fn cells(l: &AuctionLine, live: Option<f64>) -> [String; 3] {
    let mark = if l.flashing { "»" } else { " " };
    [
        format!("{mark} {}", l.mid),
        dash(live.map(|m| change_text((m - l.mid.0 as f64) / Bp8::PER_BP as f64))),
        l.own
            .map(|(side, size)| format!("{side} {size}"))
            .unwrap_or_default(),
    ]
}

/// Whole seconds from `now` until `t`, rounded up.
fn seconds_until(t: SimTime, now: SimTime) -> i64 {
    ((t.0 - now.0).max(0) + SimTime::SECOND - 1) / SimTime::SECOND
}

pub(crate) fn countdown(t: SimTime, now: SimTime) -> String {
    let s = seconds_until(t, now);
    format!("{}:{:02}", s / 60, s % 60)
}

/// Seconds until the next of `windows` (opening, closing) opens, if that is soon.
pub fn opens_in(windows: &[(SimTime, SimTime)], now: SimTime) -> Option<i64> {
    windows
        .iter()
        .map(|(open, _)| *open)
        .filter(|open| now < *open && open.0 - now.0 <= HINT)
        .min()
        .map(|open| seconds_until(open, now))
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::Tenor;

    const T: SimTime = SimTime(10 * SimTime::HOUR);

    fn ten() -> Instrument {
        Instrument::HicpZc(Tenor::years(10).unwrap())
    }

    // Frozen at 1672 ticks = 209.000 bp; live mid 1674.5 ticks: +2.5 eighths = +0.3125 bp.
    #[test]
    fn cells_of_a_line() {
        let l = AuctionLine {
            instr: ten(),
            mid: Bp8(1672),
            flashing: false,
            own: None,
        };
        assert_eq!(cells(&l, Some(1674.5)), ["  209.000", "+0.31", ""]);
        assert_eq!(cells(&l, None), ["  209.000", "-", ""]);
        // The mark of a flash is the same whoever is behind it.
        let l = AuctionLine {
            flashing: true,
            ..l
        };
        assert_eq!(cells(&l, Some(1672.0)), ["» 209.000", "0.00", ""]);
        let l = AuctionLine {
            own: Some((Side::Sell, 25)),
            ..l
        };
        assert_eq!(cells(&l, Some(1668.0)), ["» 209.000", "-0.50", "SELL 25"]);
    }

    #[test]
    fn countdown_rounds_up() {
        let left = |ms: i64| countdown(T.plus(ms), T);
        assert_eq!(left(300_000), "5:00");
        assert_eq!(left(299_001), "5:00");
        assert_eq!(left(61_000), "1:01");
        assert_eq!(left(1), "0:01");
        assert_eq!(left(0), "0:00");
        assert_eq!(left(-5_000), "0:00");
    }

    #[test]
    fn a_session_is_announced_thirty_seconds_ahead() {
        let w = |open: i64| (T.plus(open), T.plus(open + 300_000));
        assert_eq!(opens_in(&[w(30_001)], T), None);
        assert_eq!(opens_in(&[w(30_000)], T), Some(30));
        assert_eq!(opens_in(&[w(-1_000), w(20_500)], T), Some(21));
        assert_eq!(opens_in(&[w(0)], T), None, "it is open");
        assert_eq!(opens_in(&[], T), None);
    }

    #[test]
    fn a_click_is_the_line_one_would_type() {
        assert_eq!(interest_line(ten(), Side::Buy, " 25 "), "int 10y buy 25");
        assert_eq!(interest_line(ten(), Side::Sell, "5"), "int 10y sell 5");
        for side in [Side::Buy, Side::Sell] {
            assert_eq!(
                crate::command_bar::route(&interest_line(ten(), side, "5")),
                Ok(crate::command_bar::Routed::Trade(
                    infl_core::Command::Interest {
                        instr: ten(),
                        side,
                        size_mm: 5
                    }
                ))
            );
        }
    }
}
