//! The auction platforms: invitation pop-up, live window, and the AUCTIONS panel with the day's
//! list and the broker's board of axes.
//!
//! Reads `Sim::platforms()`, `Sim::axes()` and `Sim::player_enquiries()` only, so it knows no
//! more than the player. Its buttons send the same lines as the command bar.

use std::collections::{BTreeMap, BTreeSet};

use egui::{
    Align2, Context, Grid, Id, Rect, RichText, ScrollArea, TextEdit, TextStyle, Ui, Vec2, Window,
};
use infl_core::{Bp8, PlatformLine, Side, SimTime, side_word};
use infl_data::ReplaySource;
use infl_sim::{EnquiryView, PlatformPhase, PlatformRow, PlatformStatus, PlatformView, Sim};

use super::auction::countdown;
use super::market::{change_text, dash};
use super::{Viewer, pulsing};
use crate::command_bar::CommandBar;
use crate::prefs::palette;
use crate::question::ARM_S;
use crate::session::Session;
use crate::typing::Typing;

/// Size of a new interest unless typed over, EUR mm.
const DEFAULT_SIZE: &str = "10";
/// An invitation put off comes back this long before the window opens.
const REMIND_BEFORE: i64 = 30 * SimTime::SECOND;
/// Or this much later, once that is past.
const REMIND_LATER: i64 = SimTime::MINUTE;
const MARGIN: f32 = 8.0;
/// The live window, points: its width, and its height with no line and by line.
const SIZE: (f32, f32, f32) = (500.0, 90.0, 26.0);

/// What the pop-ups remember between frames.
#[derive(Default)]
pub struct PlatformPopups {
    /// Invitations put off, until when.
    later: BTreeMap<u64, SimTime>,
    minimised: BTreeSet<u64>,
    /// Size fields typed over.
    sizes: BTreeMap<(u64, PlatformLine), String>,
    /// When what is asked came in sight, wall seconds.
    since: BTreeMap<Asked, f64>,
    /// Where the windows are, and their layers.
    rects: Vec<(Rect, egui::LayerId)>,
    /// The pop-up in sight, where it was, and since when: its buttons wait for the player to see
    /// it there.
    seen: Option<(Asked, Rect, f64)>,
}

/// What waits for the player's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Asked {
    Enquiry(u64),
    Invitation(u64),
}

/// The first invitation to answer.
fn invitation(all: &[PlatformView], later: &BTreeMap<u64, SimTime>, now: SimTime) -> Option<u64> {
    let live = |p: &&PlatformView| {
        matches!(p.phase, PlatformPhase::Invited | PlatformPhase::Open)
            && p.status == PlatformStatus::None
            && later.get(&p.id).is_none_or(|t| *t <= now)
    };
    all.iter().find(live).map(|p| p.id)
}

/// When an invitation put off comes back.
fn remind_at(p: &PlatformView, now: SimTime) -> SimTime {
    let before = p.opens_at.plus(-REMIND_BEFORE);
    if now < before {
        before
    } else {
        now.plus(REMIND_LATER)
    }
}

impl PlatformPopups {
    /// Where the windows are, for what may not cover them.
    pub fn rects(&self) -> &[(Rect, egui::LayerId)] {
        &self.rects
    }

    /// What is asked first: an enquiry, which has seconds, then an invitation.
    pub(crate) fn asked(&self, sim: &Sim<ReplaySource>) -> Option<Asked> {
        let enquiry = sim.player_enquiries().first().map(|e| Asked::Enquiry(e.id));
        let first = || invitation(&sim.platforms(), &self.later, sim.time());
        enquiry.or_else(|| first().map(Asked::Invitation))
    }

    /// The line that answers it: yes or no. What has just come is not answered by a press
    /// meant for something else. None for a price, which is typed.
    pub fn answer(&self, session: &Session, yes: bool, now: f64) -> Option<String> {
        let asked = self.asked(session.sim())?;
        let seen = self.since.get(&asked)?;
        if now - seen < ARM_S {
            return None;
        }
        match asked {
            Asked::Invitation(id) if yes => Some(format!("join {id}")),
            Asked::Invitation(id) => Some(format!("decline {id}")),
            Asked::Enquiry(id) if !yes => Some(format!("axe pass {id}")),
            Asked::Enquiry(id) => {
                let all = session.sim().player_enquiries();
                let priced = all.iter().any(|e| e.id == id && e.px.is_some());
                priced.then(|| format!("axe deal {id}"))
            }
        }
    }

    /// Status line: the countdown of the windows the player is on.
    pub fn status(&mut self, ui: &mut Ui, session: &Session) {
        let pal = palette(ui);
        let sim = session.sim();
        for p in sim.platforms().iter().filter(|p| p.window.is_some()) {
            let text = format!("{} {}", p.name, countdown(p.closes_at, sim.time()));
            let text = RichText::new(text).color(pal.alert).strong();
            let hidden = self.minimised.contains(&p.id);
            if ui.selectable_label(!hidden, text).clicked() {
                if hidden {
                    self.minimised.remove(&p.id);
                } else {
                    self.minimised.insert(p.id);
                }
            }
            ui.separator();
        }
    }

    /// Draws the pop-ups over `area`.
    pub fn show(
        &mut self,
        ctx: &Context,
        area: Rect,
        session: &Session,
        bar: &mut CommandBar,
        typing: &mut Typing,
        now: f64,
    ) {
        self.rects.clear();
        let sim = session.sim();
        if !sim.has_platforms() || session.is_over() {
            return;
        }
        if session.tutor().holds_platform_popups() {
            // Not shown, so not answered by a key either: new again when shown.
            self.since.clear();
            self.seen = None;
            return;
        }
        let all = sim.platforms();
        let asked = self.asked(sim);
        self.since.retain(|k, _| Some(*k) == asked);
        if let Some(k) = asked {
            self.since.entry(k).or_insert(now);
        }
        // As it was last drawn: armed if it has been there, unmoved, long enough.
        let armed = self
            .seen
            .is_some_and(|(k, _, t)| Some(k) == asked && now - t >= ARM_S);
        let mut send = match asked {
            Some(Asked::Invitation(id)) => {
                let p = all.iter().find(|p| p.id == id);
                p.and_then(|p| self.invitation_window(ctx, area, p, sim, armed))
            }
            Some(Asked::Enquiry(id)) => {
                let e = sim.player_enquiries().into_iter().find(|e| e.id == id);
                e.and_then(|e| self.enquiry_window(ctx, area, &e, sim.time(), bar, armed))
            }
            None => None,
        };
        let drawn = self.rects.first().map(|(r, _)| *r).zip(asked);
        self.seen = drawn.map(|(rect, k)| match self.seen {
            Some((was, at, t)) if was == k && (at.min - rect.min).length() < 0.5 => (k, at, t),
            _ => (k, rect, now),
        });
        for p in all.iter().filter(|p| p.window.is_some()) {
            if !self.minimised.contains(&p.id)
                && let Some(line) = self.live(ctx, area, p, session, typing, now)
            {
                send = Some(line);
            }
        }
        if let Some(line) = send {
            bar.send(line);
        }
    }

    fn invitation_window(
        &mut self,
        ctx: &Context,
        area: Rect,
        p: &PlatformView,
        sim: &Sim<ReplaySource>,
        armed: bool,
    ) -> Option<String> {
        let (mut send, t) = (None, sim.time());
        let shown = popup("INVITATION", area).show(ctx, |ui| {
            let pal = palette(ui);
            let title = format!("{} · {} · {}", p.name, p.kind, p.broker);
            ui.label(RichText::new(title).strong().color(pal.alert));
            let when = if t < p.opens_at {
                format!("opens in {}", countdown(p.opens_at, t))
            } else {
                format!("open, closes in {}", countdown(p.closes_at, t))
            };
            ui.label(format!("{} to {}, {when}", p.opens_at, p.closes_at));
            ui.label(RichText::new(lines_text(sim, p)).color(pal.dim));
            ui.horizontal(|ui| {
                if named(ui, "accept", &format!("accept #{}", p.id)) && armed {
                    send = Some(format!("join {}", p.id));
                }
                if named(ui, "decline", &format!("decline #{}", p.id)) && armed {
                    send = Some(format!("decline {}", p.id));
                }
                let at = remind_at(p, t);
                let remind = at < p.closes_at;
                if remind && named(ui, "remind me", &format!("remind #{}", p.id)) && armed {
                    self.later.insert(p.id, at);
                }
            });
            let hint = format!("or type join {0}, decline {0}", p.id);
            ui.label(RichText::new(hint).color(pal.dim));
        });
        self.rects
            .extend(shown.map(|w| (w.response.rect, w.response.layer_id)));
        send
    }

    fn enquiry_window(
        &mut self,
        ctx: &Context,
        area: Rect,
        e: &EnquiryView,
        t: SimTime,
        bar: &mut CommandBar,
        armed: bool,
    ) -> Option<String> {
        let mut send = None;
        let shown = popup("ENQUIRY ON YOUR AXE", area).show(ctx, |ui| {
            let pal = palette(ui);
            let you = side_word(e.side);
            let what = format!("you {you} {}mm {}", e.size_mm, e.instr);
            let what = match e.px {
                Some(px) => format!("{what} at {px}: still there?"),
                None => format!("{what}: your price?"),
            };
            ui.label(RichText::new(what).strong().color(pal.alert));
            ui.label(format!("{} left", countdown(e.deadline, t)));
            ui.horizontal(|ui| send = enquiry_buttons(ui, e, bar, armed));
        });
        self.rects
            .extend(shown.map(|w| (w.response.rect, w.response.layer_id)));
        send
    }

    /// The live window of a platform the player is on.
    fn live(
        &mut self,
        ctx: &Context,
        area: Rect,
        p: &PlatformView,
        session: &Session,
        typing: &mut Typing,
        now: f64,
    ) -> Option<String> {
        let room = (area.size() - Vec2::splat(2.0 * MARGIN)).max(Vec2::splat(60.0));
        let (width, height, by_line) = SIZE;
        let rows = p.window.as_ref().map_or(0, Vec::len);
        let size = Vec2::new(width, height + by_line * rows as f32);
        let mut send = None;
        let shown = Window::new(format!("PLATFORM #{} {}", p.id, p.name))
            .id(Id::unique(("platform", p.id)))
            .collapsible(false)
            .scroll([true, true])
            .default_size(size.min(room))
            .max_size(room)
            .pivot(Align2::RIGHT_TOP)
            .default_pos(area.right_top() + Vec2::new(-MARGIN, MARGIN))
            .constrain_to(area)
            .show(ctx, |ui| {
                let pal = palette(ui);
                let t = session.sim().time();
                ui.horizontal(|ui| {
                    let left = countdown(p.closes_at, t);
                    ui.label(RichText::new(left).strong().color(pal.alert));
                    ui.label(format!("{} · {}", p.kind, p.broker));
                    ui.separator();
                    if named(ui, "pull all", "pull all interests") {
                        send = Some(format!("pull #{}", p.id));
                    }
                    if named(ui, "leave", &format!("leave #{}", p.id)) {
                        send = Some(format!("leave {}", p.id));
                    }
                    if ui.small_button("minimise").clicked() {
                        self.minimised.insert(p.id);
                    }
                });
                Grid::new(("platform rows", p.id))
                    .striped(true)
                    .num_columns(6)
                    .spacing([8.0, pal.gap])
                    .show(ui, |ui| {
                        for h in ["", "frozen", "live bp", "you", "size mm", ""] {
                            ui.label(RichText::new(h).color(pal.dim));
                        }
                        ui.end_row();
                        for r in p.window.iter().flatten() {
                            let live = live_mid(session, r.line);
                            let name = session.sim().line_name(r.line);
                            let row = (r, name.as_str());
                            if let Some(line) = self.row(ui, p.id, row, live, typing, now) {
                                send = Some(line);
                            }
                            ui.end_row();
                        }
                    });
            });
        self.rects
            .extend(shown.map(|w| (w.response.rect, w.response.layer_id)));
        send
    }

    fn row(
        &mut self,
        ui: &mut Ui,
        id: u64,
        (r, name): (&PlatformRow, &str),
        live: Option<f64>,
        typing: &mut Typing,
        now: f64,
    ) -> Option<String> {
        let pal = palette(ui);
        let line = r.line;
        let mut send = None;
        ui.label(RichText::new(name).strong());
        let [mid, away, own] = cells(r, live);
        let text = RichText::new(mid).strong().color(pal.strong);
        ui.label(if r.flashing {
            pulsing(&pal, text, now)
        } else {
            text
        });
        ui.label(away);
        ui.label(RichText::new(own).color(pal.mine));
        let size = self
            .sizes
            .entry((id, line))
            .or_insert_with(|| DEFAULT_SIZE.into());
        let field = TextEdit::singleline(size)
            .id(Id::unique(("platform size", id, line)))
            .font(TextStyle::Monospace)
            .desired_width(40.0);
        let response = ui.add(field);
        typing.track(&response);
        label(ui, response.id, format!("size {name}"));
        let size = size.trim().to_owned();
        ui.horizontal(|ui| {
            for side in [Side::Buy, Side::Sell] {
                let word = side_word(side);
                if named(ui, word, &format!("{word} {name}")) {
                    send = Some(format!("int #{id} {name} {word} {size}"));
                }
            }
            if r.own.is_some() && named(ui, "pull", &format!("pull {name}")) {
                send = Some(format!("pull #{id} {name}"));
            }
        });
        send
    }
}

fn popup(title: &str, area: Rect) -> Window<'_> {
    Window::new(title)
        .id(Id::unique(("platform popup", title)))
        .collapsible(false)
        .resizable(false)
        .pivot(Align2::CENTER_TOP)
        .default_pos(area.center_top() + Vec2::new(0.0, MARGIN))
        .constrain_to(area)
}

fn lines_text(sim: &Sim<ReplaySource>, p: &PlatformView) -> String {
    let lines: Vec<String> = p.lines.iter().map(|l| sim.line_name(*l)).collect();
    lines.join(" ")
}

/// Deal and pass, or the line of a price put in the command bar.
/// `armed`: a click is taken.
fn enquiry_buttons(
    ui: &mut Ui,
    e: &EnquiryView,
    bar: &mut CommandBar,
    armed: bool,
) -> Option<String> {
    let mut send = None;
    match e.px {
        Some(_) => {
            if named(ui, "deal", &format!("deal enquiry {}", e.id)) && armed {
                send = Some(format!("axe deal {}", e.id));
            }
        }
        None => {
            if named(ui, "quote", &format!("quote enquiry {}", e.id)) && armed {
                bar.set(format!("axe quote {} ", e.id));
            }
        }
    }
    if named(ui, "pass", &format!("pass enquiry {}", e.id)) && armed {
        send = Some(format!("axe pass {}", e.id));
    }
    send
}

/// The mid of the screen of a line, ticks.
fn live_mid(session: &Session, line: PlatformLine) -> Option<f64> {
    let sim = session.sim();
    match line {
        PlatformLine::Outright(i) if !i.is_hicp() => Some(sim.fr_mid_bp(i)? * 8.0),
        PlatformLine::Outright(i) => sim.order_book(sim.pillar_of(i)?).mid_bp8(),
        PlatformLine::Spread(s) => sim.spread_book(s)?.mid_bp8(),
        PlatformLine::Fly(f) => sim.fly_book(f)?.mid_bp8(),
        PlatformLine::Bond(b, book) => sim.bond_platform_mid_bp8(b, book),
        PlatformLine::Switch(s) => sim.switch_platform_mid_bp8(s),
        PlatformLine::Fixing(_) | PlatformLine::Roll(_) => sim.rate_platform_mid_bp8(line),
    }
}

/// Frozen mid (marked when it flashes), live mid less frozen in bp, own interest.
fn cells(r: &PlatformRow, live: Option<f64>) -> [String; 3] {
    let mark = if r.flashing { "»" } else { " " };
    [
        format!("{mark} {:>8}", r.line.px_text(r.mid)),
        dash(live.map(|m| change_text((m - r.mid.0 as f64) / Bp8::PER_BP as f64))),
        r.own
            .map(|(side, size)| format!("{side} {size}"))
            .unwrap_or_default(),
    ]
}

/// The accessible name tells the buttons apart, the visible text stays short.
fn named(ui: &mut Ui, what: &str, name: &str) -> bool {
    let r = ui.small_button(what);
    label(ui, r.id, name.to_owned());
    r.clicked()
}

fn label(ui: &Ui, id: Id, label: String) {
    ui.ctx()
        .accesskit_node_builder(id, |node| node.set_label(label));
}

/// What the list says of a platform.
fn state(p: &PlatformView) -> &'static str {
    match (p.phase, p.status) {
        (PlatformPhase::Planned, _) => "planned",
        (PlatformPhase::Closed, PlatformStatus::Joined | PlatformStatus::Left) => "closed, joined",
        (PlatformPhase::Closed, _) => "closed",
        (_, PlatformStatus::Joined) => "joined",
        (_, PlatformStatus::Left) => "left",
        (_, PlatformStatus::Declined) => "declined",
        (PlatformPhase::Invited, PlatformStatus::None) => "invited",
        (PlatformPhase::Open, PlatformStatus::None) => "open",
    }
}

/// The AUCTIONS panel.
pub fn auctions(ui: &mut Ui, v: &mut Viewer<'_>, pane: Id) {
    let pal = palette(ui);
    let sim = v.session.sim();
    if !sim.has_platforms() {
        let text = "this session is without auction platforms: see Settings, SESSION";
        ui.label(RichText::new(text).color(pal.dim));
        return;
    }
    let (all, axes, asked) = (sim.platforms(), sim.axes(), sim.player_enquiries());
    let t = sim.time();
    let over = v.session.is_over();
    let mut send = None;
    ScrollArea::both()
        .id_salt(pane.with("auctions"))
        .auto_shrink(false)
        .show(ui, |ui| {
            Grid::new(pane.with("platforms"))
                .striped(true)
                .num_columns(7)
                .spacing([10.0, pal.gap])
                .show(ui, |ui| {
                    for h in ["#", "window", "platform", "kind", "broker", "", ""] {
                        ui.label(RichText::new(h).color(pal.dim));
                    }
                    ui.end_row();
                    for p in &all {
                        platform_row(ui, sim, p, t, over, &mut send);
                        ui.end_row();
                    }
                });
            ui.separator();
            ui.label(RichText::new("BOARD").strong());
            if axes.is_empty() {
                let text = "nothing: axe 10y buy 25 [@price] shows an interest, anonymously";
                ui.label(RichText::new(text).color(pal.dim));
            }
            for a in &axes {
                ui.horizontal(|ui| {
                    let who = match a.side {
                        Side::Buy => "buyer",
                        Side::Sell => "seller",
                    };
                    let at = a.px.map(|p| format!(" at {p}")).unwrap_or_default();
                    let text = format!(
                        "#{} {} {who} of {}mm{at}, until {}",
                        a.id, a.instr, a.size_mm, a.until
                    );
                    let colour = if a.mine { pal.mine } else { pal.text };
                    ui.label(RichText::new(text).color(colour));
                    if a.mine && !over && named(ui, "take down", &format!("take down axe {}", a.id))
                    {
                        send = Some(format!("axe off {}", a.id));
                    }
                });
            }
            for e in &asked {
                ui.horizontal(|ui| {
                    let at = e.px.map_or(" your price?".into(), |p| format!(" at {p}?"));
                    let text = format!(
                        "enquiry #{}: you {} {}mm {}{at} {}",
                        e.id,
                        side_word(e.side),
                        e.size_mm,
                        e.instr,
                        countdown(e.deadline, t)
                    );
                    ui.label(RichText::new(text).color(pal.alert).strong());
                    // Its row has just come: not a click meant for what was there.
                    let now = ui.input(|i| i.time);
                    let key = Id::unique(("enquiry row", e.id));
                    let since = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(key, || now));
                    let armed = now - since >= ARM_S;
                    if let Some(line) = enquiry_buttons(ui, e, v.bar, armed) {
                        send = Some(line);
                    }
                });
            }
        });
    if let Some(line) = send {
        v.bar.send(line);
    }
}

fn platform_row(
    ui: &mut Ui,
    sim: &Sim<ReplaySource>,
    p: &PlatformView,
    t: SimTime,
    over: bool,
    send: &mut Option<String>,
) {
    let pal = palette(ui);
    let live = matches!(p.phase, PlatformPhase::Invited | PlatformPhase::Open) && !over;
    ui.label(p.id.to_string());
    ui.label(format!("{} – {}", hm(p.opens_at), hm(p.closes_at)));
    ui.label(RichText::new(&p.name).strong())
        .on_hover_text(lines_text(sim, p));
    ui.label(p.kind.to_string());
    ui.label(p.broker.to_string());
    let state = match (p.phase, live) {
        (PlatformPhase::Invited, true) => {
            format!("{}, in {}", state(p), countdown(p.opens_at, t))
        }
        (PlatformPhase::Open, true) => format!("{}, {}", state(p), countdown(p.closes_at, t)),
        _ => state(p).to_owned(),
    };
    let colour = if live { pal.alert } else { pal.dim };
    ui.label(RichText::new(state).color(colour));
    ui.horizontal(|ui| {
        if live && p.status == PlatformStatus::Joined {
            if named(ui, "leave", &format!("list leave {}", p.id)) {
                *send = Some(format!("leave {}", p.id));
            }
        } else if live && p.status != PlatformStatus::Left {
            if named(ui, "join", &format!("list join {}", p.id)) {
                *send = Some(format!("join {}", p.id));
            }
            if p.status == PlatformStatus::None
                && named(ui, "decline", &format!("list decline {}", p.id))
            {
                *send = Some(format!("decline {}", p.id));
            }
        }
        for r in &p.results {
            let (line, px) = (sim.line_name(r.line), r.line.px_text(r.px));
            let text = format!("{line} {px} {}mm", r.size_mm);
            ui.label(RichText::new(text).color(pal.dim));
        }
    });
}

/// `08:30`.
fn hm(t: SimTime) -> String {
    let text = t.to_string();
    text.get(..5).unwrap_or(&text).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::{BrokerId, PlatformKind};

    const T: SimTime = SimTime(10 * SimTime::HOUR);

    fn view(id: u64, phase: PlatformPhase, status: PlatformStatus) -> PlatformView {
        PlatformView {
            id,
            name: "Belly".into(),
            kind: PlatformKind::SwapsFlash,
            broker: BrokerId(1),
            invites_at: T,
            opens_at: T.plus(300_000),
            closes_at: T.plus(600_000),
            lines: vec!["10y".parse().unwrap()],
            phase,
            status,
            window: None,
            results: vec![],
        }
    }

    #[test]
    fn the_first_unanswered_invitation_shows_unless_it_is_put_off() {
        use PlatformPhase as P;
        use PlatformStatus as S;
        let all = [
            view(1, P::Closed, S::None),
            view(2, P::Open, S::Declined),
            view(3, P::Open, S::None),
            view(4, P::Invited, S::None),
            view(5, P::Planned, S::None),
        ];
        let mut later = BTreeMap::new();
        assert_eq!(invitation(&all, &later, T), Some(3));
        later.insert(3, T.plus(1));
        assert_eq!(invitation(&all, &later, T), Some(4));
        assert_eq!(invitation(&all, &later, T.plus(1)), Some(3));
        assert_eq!(invitation(&all[4..], &later, T), None);
    }

    #[test]
    fn a_reminder_comes_before_the_opening_then_every_minute() {
        let p = view(1, PlatformPhase::Invited, PlatformStatus::None);
        assert_eq!(remind_at(&p, T), T.plus(270_000));
        assert_eq!(remind_at(&p, T.plus(270_000)), T.plus(330_000));
    }

    // Frozen at 68 ticks = 8.5 bp, live 70: +0.25 bp.
    #[test]
    fn cells_of_a_spread() {
        let r = PlatformRow {
            line: "5s10s".parse().unwrap(),
            mid: Bp8(68),
            flashing: true,
            own: Some((Side::Sell, 25)),
        };
        assert_eq!(cells(&r, Some(70.0)), ["»      8.5", "+0.25", "SELL 25"]);
    }
}
