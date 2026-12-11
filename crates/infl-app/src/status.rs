//! The status line: menus, clock, pace, voice.

use crate::marks::{self, Rank};
use egui::{Align, Layout, RichText, Sense, Ui, UiBuilder, Vec2};
use infl_guide::Spot;

use crate::app::{DeskApp, Screen};
use crate::brokers::Question;
use crate::panels::auction::opens_in;
use crate::panels::eur_k;
use crate::panels::risk::Status;
use crate::prefs::{Palette, palette};
use crate::session::Session;
use crate::view::RfqStatus;

/// What the status line says whatever is on the desk.
#[derive(Clone, Debug, PartialEq)]
pub struct Facts {
    pub pnl: String,
    /// With a word from the warning ratio on.
    pub stop_loss: (String, Status),
    /// Unread messages of the head of desk.
    pub hod: String,
    /// Open RFQs, and the shortest time left.
    pub rfq: String,
    unread: bool,
    /// Seconds left, if an RFQ is open.
    left: Option<i64>,
}

impl Facts {
    /// `limit`: the stop-loss, EUR; `warn`: its ratio; `stopped`: it was hit today.
    pub fn stop_loss(pnl: f64, limit: f64, warn: f64, stopped: bool) -> (String, Status) {
        let usage = (-pnl).max(0.0) / limit;
        let status = if stopped {
            Status::Breach
        } else {
            Status::of(usage, warn)
        };
        let word = match status {
            _ if stopped => " STOPPED OUT",
            Status::Ok => "",
            Status::Warn => " WARN",
            Status::Breach => " BREACH",
        };
        (format!("stop-loss {:.0}%{word}", usage * 100.0), status)
    }
}

pub fn facts(s: &Session) -> Facts {
    let now = s.sim().time();
    let open = s.view().rfqs.values();
    let left: Vec<i64> = open
        .filter(|r| r.status == RfqStatus::Open)
        .map(|r| r.seconds_left(now))
        .collect();
    let shortest = left.iter().min().copied();
    let limits = s.sim().limits();
    let unread = s.view().unacked_hod();
    Facts {
        pnl: format!("PnL {}", eur_k(s.pnl())),
        stop_loss: Facts::stop_loss(
            s.swap_pnl(),
            limits.cfg.stop_loss,
            limits.cfg.warn_ratio,
            limits.stopped_out(),
        ),
        hod: format!("HoD {unread}"),
        rfq: match shortest {
            Some(t) => format!("RFQ {} {}:{:02}", left.len(), t / 60, t % 60),
            None => "RFQ 0".into(),
        },
        unread: unread > 0,
        left: shortest,
    }
}

impl Facts {
    /// Returns whether the messages were clicked.
    fn show(&self, ui: &mut Ui, pal: &Palette, pnl: f64) -> bool {
        let colour = if pnl < 0.0 { pal.down } else { pal.up };
        ui.label(RichText::new(&self.pnl).color(colour).strong());
        let (text, status) = &self.stop_loss;
        ui.label(RichText::new(text).color(status.colour(pal)));
        let hod = RichText::new(&self.hod);
        let hod = if self.unread {
            hod.color(pal.alert).strong()
        } else {
            hod.color(pal.dim)
        };
        let clicked = ui.button(hod).on_hover_text("unread: open the chat");
        let colour = match self.left {
            Some(t) if t <= 5 => pal.bad,
            Some(_) => pal.alert,
            None => pal.dim,
        };
        ui.label(RichText::new(&self.rfq).color(colour));
        clicked.clicked()
    }
}

/// What a broker waits for. Returns whether it was clicked.
///
/// Its place is kept when there is none, so that nothing below moves when one comes or goes.
fn asked_button(ui: &mut Ui, questions: &[Question], s: &Session) -> bool {
    let pal = palette(ui);
    if !s.prefs().brokers || s.is_over() {
        return false;
    }
    let room = egui::Vec2::new(asked_width(ui), 0.0);
    let Some(q) = questions.first() else {
        let empty = egui::Button::new("").min_size(room);
        ui.add_visible(false, empty);
        ui.separator();
        return false;
    };
    let left = q.left(s.sim().time());
    let text = match questions.len() {
        1 => format!("{} {left}", q.word()),
        n => format!("{n} QUESTIONS {left}"),
    };
    let text = RichText::new(text).color(pal.on_tag).strong();
    let button = egui::Button::new(text)
        .fill(pal.alert)
        .min_size(room)
        .sense(Sense::CLICK);
    let clicked = ui
        .add(button)
        .on_hover_text("a broker waits: see above the command bar")
        .clicked();
    ui.separator();
    clicked
}

/// Of the widest it may say.
fn asked_width(ui: &Ui) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let text = "10 QUESTIONS 0:00".to_owned();
    let galley = ui.painter().layout_no_wrap(text, font, palette(ui).text);
    galley.size().x + 2.0 * ui.spacing().button_padding.x
}

/// Why the market is slower than the player set. Its place is kept, like that of the question.
fn slow_label(ui: &mut Ui, pal: &Palette, s: &Session, asked: bool) {
    let p = s.pacer();
    if p.accel() == 1 {
        return;
    }
    let t = s.sim().time();
    let auction = s.sim().auction().is_some()
        || opens_in(&s.sim().auction_windows(), t).is_some()
        || opens_in(&s.sim().joined_windows(), t).is_some()
        || s.sim().platforms().iter().any(|p| p.window.is_some());
    let why = if asked {
        "a broker waits"
    } else if auction {
        "auction"
    } else {
        "print window"
    };
    let text = |why: &str| format!("SLOW (×{} set, {why})", p.accel());
    let slow = p.effective_accel(p.released()) < p.accel();
    if !s.prefs().brokers && !slow {
        return;
    }
    let widest = RichText::new(text("a broker waits")).color(pal.alert);
    if !slow {
        ui.add_visible(false, egui::Label::new(widest));
    } else {
        ui.label(RichText::new(text(why)).color(pal.alert));
    }
}

impl DeskApp {
    /// Debrief/desk button, once the session is over.
    fn screen_button(&mut self, ui: &mut Ui) {
        match self.screen {
            Screen::Desk => {
                if ui.button("debrief").clicked()
                    && let Err(e) = self.open_debrief()
                {
                    self.bar.message = Some((e, true));
                }
            }
            Screen::Debrief => {
                if ui.button("desk").clicked() {
                    self.screen = Screen::Desk;
                }
            }
        }
        if ui.button("new game").clicked() {
            self.new_game = true;
        }
    }

    pub(crate) fn status(&mut self, ui: &mut Ui) {
        let pal = palette(ui);
        let over = self.session.is_over();
        let facts = facts(&self.session);
        let mut chat = false;
        let mut asked = false;
        ui.horizontal_wrapped(|ui| {
            // What does not fit goes to the next line, whole.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            if over {
                self.screen_button(ui);
                ui.separator();
            }
            self.menus(ui);
            ui.separator();
            self.auction.status(ui, &self.session);
            self.platforms.status(ui, &self.session);
            asked = asked_button(ui, &self.questions, &self.session);
            let s = &self.session;
            let t = s.sim().time();
            let p = s.pacer();
            let clock = ui.label(RichText::new(t.to_string()).size(pal.size(18.0)).strong());
            let eff = p.effective_accel(p.released());
            // As wide whatever it is, called by what it says.
            let pace = ui.label(RichText::new(format!("×{eff:<2}")).strong());
            let both = clock.rect.union(pace.rect);
            marks::mark(ui, Spot::Pacer, Rank::First, both);
            ui.ctx()
                .accesskit_node_builder(pace.id, |node| node.set_value(format!("×{eff}")));
            if s.is_over() {
                ui.label(RichText::new("CLOSED").color(pal.bad).strong());
            } else if p.paused() {
                ui.label(RichText::new("PAUSED").color(pal.alert).strong());
            } else {
                ui.label(RichText::new("LIVE").color(pal.up).strong());
            }
            slow_label(ui, &pal, s, !self.questions.is_empty());
            ui.separator();
            chat = facts.show(ui, &pal, s.pnl());
            self.background(ui);
        });
        if asked {
            self.look_at(infl_guide::Look::Brokers);
        }
        if chat {
            let ctx = ui.ctx().clone();
            self.show_hod(&ctx);
        }
    }

    /// What can be cut: what is left of the line, if it is worth it.
    fn background(&self, ui: &mut Ui) {
        let pal = palette(ui);
        let s = &self.session;
        let room = ui.available_size_before_wrap().x;
        if room < pal.size(120.0) {
            return;
        }
        let text = ui.text_style_height(&egui::TextStyle::Monospace);
        let size = Vec2::new(room, ui.spacing().interact_size.y.max(text + 2.0));
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let mut line = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let ui = &mut line;
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        ui.separator();
        // The title tells the prints of the day: not before the close.
        let day = if s.is_over() {
            format!("{}  {}", s.scenario().id, s.scenario().title)
        } else {
            format!("{}{}", s.scenario().id, s.scenario().synthetic_note())
        };
        ui.label(RichText::new(day).color(pal.dim));
        ui.separator();
        if let Some(who) = s.who() {
            ui.label(RichText::new(who).color(pal.dim));
            ui.separator();
        }
        ui.label(RichText::new(format!("broker {}", s.persona().id)).color(pal.dim));
        let voice = s.voice_status();
        let stats = s.voice_stats().unwrap_or_default();
        let text = [voice.text(), &crate::voice::detail(&stats)].join(" ");
        let colour = match voice {
            crate::voice::Status::NoModel => pal.alert,
            _ => pal.dim,
        };
        let r = ui.label(RichText::new(text.trim_end()).color(colour));
        if let Some(note) = &stats.note {
            r.on_hover_text(note);
        }
        if stats.alive && !stats.audio_device {
            ui.label(RichText::new("no audio device").color(pal.bad));
        }
        if let Some(j) = s.journal_path() {
            ui.separator();
            ui.label(RichText::new(format!("journal {}", j.display())).color(pal.dim));
        }
    }
}
