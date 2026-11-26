//! What the shortcuts do.

use egui::{Context, Key};

use crate::app::{DeskApp, Screen};
use crate::brokers::Question;
use crate::command_bar::Routed;
use crate::keymap::{Action, capture, pace};
use crate::question::KeyTarget;

impl DeskApp {
    /// Reads the shortcuts of the main window, before anything is drawn.
    pub(crate) fn shortcuts(&mut self, ctx: &Context) {
        // The settings are in the main window.
        if let Some(a) = self.settings.capturing.filter(|_| self.window == 0) {
            // A broker does not wait for a shortcut to be chosen.
            if !self.questions.is_empty() {
                for a in self.keymap.pressed_of(ctx, &[Action::Take, Action::Leave]) {
                    self.act(a);
                }
            }
            if let Some(s) = capture(ctx) {
                self.settings.capturing = None;
                if s.logical_key != Key::Escape
                    && let Err(e) = self.keymap.bind(a, s)
                {
                    self.bar.message = Some((e, true));
                }
            }
            return;
        }
        if self.typing_elsewhere() {
            // They type nothing, and a broker does not wait.
            for a in self.keymap.pressed_of(ctx, &[Action::Take, Action::Leave]) {
                self.act(a);
            }
            return;
        }
        for a in self.keymap.pressed(ctx) {
            self.act(a);
        }
    }

    /// The player types elsewhere than in the command bar of the window being drawn. The
    /// auctions are in the main one.
    pub(crate) fn typing_elsewhere(&self) -> bool {
        self.window == 0 && self.auction.editing() || self.typing.elsewhere()
    }

    pub(crate) fn act(&mut self, a: Action) {
        match a {
            Action::Pause => self.toggle_pause(),
            Action::Faster | Action::Slower => {
                let n = pace(self.session.pacer().accel(), a == Action::Faster);
                // In range.
                let _ = self.session.apply(Routed::Accel(n));
            }
            Action::Acknowledge => drop(self.session.apply(Routed::Ack)),
            Action::ClearBar => self.bar.input.clear(),
            Action::Settings => self.settings.open = !self.settings.open,
            Action::Workspace(n) => {
                let name = self.workspaces.numbered().into_iter().nth(n);
                if let Some(name) = name.filter(|n| *n != self.workspace()) {
                    self.switch_workspace(&name);
                }
            }
            Action::Take | Action::Leave => {
                let now = self.last_time.unwrap_or(0.0);
                let all = self.question_line.follow(&self.session, now);
                // What it answers must have been its target long enough.
                let target = self.key_target(&all);
                self.key_arming.follow(target, now);
                if !self.key_arming.armed(now) {
                    return;
                }
                let yes = a == Action::Take;
                let platform = || self.platforms.answer(&self.session, yes, now);
                let first = self.question_line.answer(&all, yes, now);
                // A broker waits seconds, an invitation minutes.
                let line = first.or_else(|| all.is_empty().then(platform).flatten());
                if let Some(line) = line {
                    self.run(&line);
                }
            }
            Action::NewWindow => self.new_window(),
            // Never submitted: the player does, by Enter.
            Action::Template(n) => {
                if let Some(line) = self.keymap.templates().get(&n) {
                    self.bar.set(line.clone());
                }
            }
        }
    }

    /// What a key that answers would answer: the broker's question first due, else what the
    /// platforms ask.
    pub(crate) fn key_target(&self, all: &[Question]) -> Option<KeyTarget> {
        match all.first() {
            Some(q) => Some(KeyTarget::Question(q.key())),
            None => self
                .platforms
                .asked(self.session.sim())
                .map(KeyTarget::Platform),
        }
    }

    /// The market, or the replay of the debrief when it is on screen.
    pub(crate) fn toggle_pause(&mut self) {
        match &mut self.debrief {
            Some(view) if self.screen == Screen::Debrief => view.toggle(),
            _ => self.session.toggle_pause(),
        }
    }
}
