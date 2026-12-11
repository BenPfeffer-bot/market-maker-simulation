//! Command bar: input routing and history.
//!
//! Trading input is parsed by [`infl_core::Command`]'s `FromStr` (same grammar as
//! `infl-cli play`) and journaled by the sim. A few UI meta commands control pacing;
//! they never reach the sim, since pausing or accelerating does not change the event
//! stream (only when the player gets to act on it, which the journal records).

use infl_core::Command;
use infl_voice::Lang;

/// What a line of input asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Routed {
    Trade(Command),
    Pause,
    Resume,
    /// Acknowledge head-of-desk messages.
    Ack,
    Mute(bool),
    Voice(Lang),
    Accel(u32),
    Help,
    /// Show the debrief (once the session is over).
    Debrief,
    /// Back to the desk panels.
    Desk,
    Empty,
}

/// Help text shown in the squawk panel.
pub const HELP: &str = "\
format only, the prices are examples: type those of the screen.  \
trade: q 12 244.875 | pass 12 | bid 10y 244.875 25 | offer 10y 245.125 25 | 10y 244.875/245.125 25 | \
lift 10y 25 (mine) | hit 10y 25 (yours) | cxl 7 | cxl all.  \
spreads: bid 5s10s 8.5 25 | offer 5s10s 8.5 25 | 5s10s 8.5/9 25 | lift 5s10s 25 (buy: long 10y, short 5y) | hit 5s10s 25 \
(price in bp, long tenor less short one, may be negative; size of the long leg; a click on a price prepares the line).  \
colour: ask 10y (@2: the second broker) | in a work-up: more 25 | more 25 buy | no | in.  \
auction: int 10y buy 25 | int 10y sell 25 (post or replace an anonymous interest) | pull 10y | pull all.  \
platforms: join 2 | decline 2 | leave 2 | int #2 10y buy 25 | int #2 5s10s sell 20 | pull #2.  \
axes: axe 10y buy 25 [@244.875] | axe off 1 | axe quote 4 244.875 | axe deal 4 | axe pass 4.  \
brokers: show 10y 245 bid 25 (@2: to the second) | withdraw 4 | deal 4 | repeat 4 (your order is checked) | private 4 | spin 4 (they repeat on your price) | F2 and F3 answer.  \
pace: pause (p) | go | space toggles when the bar is empty | x1..x60.  ack: acknowledge HoD.  voice: mute | unmute | voice fr | voice en.  after the close: debrief | desk.  \
desk: Panels opens them (right-click a tab to duplicate or detach it), Workspace switches, Settings has the \
appearance and the shortcuts (F8 pause, F7/F10 pace).  \
prices: decimals in bp, on the eighths (244.875). Sizes EUR mm. BUY = buy inflation (pay fixed).";

/// Routes one line of input.
pub fn route(line: &str) -> Result<Routed, String> {
    let t = line.trim();
    let lower = t
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    match lower.as_str() {
        "" => return Ok(Routed::Empty),
        "pause" | "p" => return Ok(Routed::Pause),
        "go" | "resume" | "play" => return Ok(Routed::Resume),
        "help" | "?" => return Ok(Routed::Help),
        "debrief" => return Ok(Routed::Debrief),
        "desk" => return Ok(Routed::Desk),
        "ack" => return Ok(Routed::Ack),
        "mute" => return Ok(Routed::Mute(true)),
        "unmute" => return Ok(Routed::Mute(false)),
        "voice fr" => return Ok(Routed::Voice(Lang::Fr)),
        "voice en" => return Ok(Routed::Voice(Lang::En)),
        _ => {}
    }
    if let Some(rest) = lower.strip_prefix('x').or_else(|| lower.strip_prefix('×')) {
        return match rest.trim().parse::<u32>() {
            Ok(n) if (1..=infl_sim::pacer::MAX_ACCEL).contains(&n) => Ok(Routed::Accel(n)),
            _ => Err(format!("bad acceleration `{t}` (x1..60, e.g. x10)")),
        };
    }
    t.parse::<Command>().map(Routed::Trade).map_err(|e| e.0)
}

/// Input line with history (newest last) and the last feedback message.
#[derive(Clone, Debug, Default)]
pub struct CommandBar {
    pub input: String,
    history: Vec<String>,
    /// Position while browsing history (index into `history`).
    cursor: Option<usize>,
    /// Feedback for the last submission: (text, is_error).
    pub message: Option<(String, bool)>,
    /// Set when `input` was replaced from outside the text field; the UI then moves
    /// the text cursor to the end so typing appends.
    pub cursor_to_end: bool,
    /// How many times it was.
    fills: u32,
    /// Lines of buttons, to run as if typed.
    sent: Vec<String>,
    /// The completion picked in the list, and the input it was picked on.
    pub(crate) pick: (String, usize),
    /// The input the completion list was closed on; it opens again once the input changes.
    pub(crate) closed: Option<String>,
}

impl CommandBar {
    /// Replaces the input (history recall, click-to-quote).
    pub fn set(&mut self, line: String) {
        self.input = line;
        self.cursor_to_end = true;
        self.fills = self.fills.wrapping_add(1);
    }

    /// Runs a line as if it were typed, leaving what is being typed alone.
    pub fn send(&mut self, line: String) {
        self.sent.push(line);
    }

    /// Takes the lines to run.
    pub fn sent(&mut self) -> Vec<String> {
        std::mem::take(&mut self.sent)
    }

    /// Changes whenever `set` is called.
    pub fn fills(&self) -> u32 {
        self.fills
    }

    /// Takes the current input, records it in history, and returns it.
    pub fn take(&mut self) -> String {
        let line = std::mem::take(&mut self.input);
        if !line.trim().is_empty() && self.history.last() != Some(&line) {
            self.history.push(line.clone());
        }
        self.cursor = None;
        line
    }

    /// Recalls the previous history entry (arrow up).
    pub fn older(&mut self) {
        let i = match self.cursor {
            None => self.history.len().checked_sub(1),
            Some(i) => Some(i.saturating_sub(1)),
        };
        if let Some(i) = i {
            self.cursor = Some(i);
            self.set(self.history[i].clone());
        }
    }

    /// Recalls the next history entry, or clears the input past the newest (arrow down).
    pub fn newer(&mut self) {
        match self.cursor {
            Some(i) if i + 1 < self.history.len() => {
                self.cursor = Some(i + 1);
                self.set(self.history[i + 1].clone());
            }
            Some(_) => {
                self.cursor = None;
                self.input.clear();
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::{Instrument, Side, Tenor};

    #[test]
    fn meta_commands() {
        assert_eq!(route("pause"), Ok(Routed::Pause));
        assert_eq!(route(" P "), Ok(Routed::Pause));
        assert_eq!(route("go"), Ok(Routed::Resume));
        assert_eq!(route("Resume"), Ok(Routed::Resume));
        assert_eq!(route("x5"), Ok(Routed::Accel(5)));
        assert_eq!(route("x 60"), Ok(Routed::Accel(60)));
        assert_eq!(route("×10"), Ok(Routed::Accel(10)));
        assert_eq!(route("help"), Ok(Routed::Help));
        assert_eq!(route("?"), Ok(Routed::Help));
        assert_eq!(route("ack"), Ok(Routed::Ack));
        assert_eq!(route("mute"), Ok(Routed::Mute(true)));
        assert_eq!(route("Unmute"), Ok(Routed::Mute(false)));
        assert_eq!(route("voice EN"), Ok(Routed::Voice(Lang::En)));
        assert_eq!(route("debrief"), Ok(Routed::Debrief));
        assert_eq!(route(" Desk "), Ok(Routed::Desk));
        assert_eq!(route("   "), Ok(Routed::Empty));
    }

    #[test]
    fn bad_acceleration() {
        assert!(route("x0").unwrap_err().contains("1..60"));
        assert!(route("x61").unwrap_err().contains("1..60"));
        assert!(route("x fast").is_err());
    }

    #[test]
    fn trading_goes_through_the_core_parser() {
        assert_eq!(
            route("lift 10y 25"),
            Ok(Routed::Trade(Command::Aggress {
                instr: Instrument::HicpZc(Tenor::years(10).unwrap()),
                side: Side::Buy,
                size_mm: 25,
            }))
        );
        assert_eq!(route("cxl all"), Ok(Routed::Trade(Command::CancelAll)));
        let e = route("lift 99q").unwrap_err();
        assert_eq!(e, "lift 99q".parse::<Command>().unwrap_err().0);
    }

    #[test]
    fn help_lists_the_auction_commands() {
        for c in ["int 10y buy 25", "int 10y sell 25", "pull 10y", "pull all"] {
            assert!(HELP.contains(c), "{c}");
            assert!(matches!(route(c), Ok(Routed::Trade(_))), "{c}");
        }
    }

    #[test]
    fn history_navigation() {
        let mut b = CommandBar {
            input: "lift 10y".into(),
            ..Default::default()
        };
        assert_eq!(b.take(), "lift 10y");
        assert_eq!(b.input, "");
        b.input = "x5".into();
        b.take();
        b.input = "  ".into();
        assert_eq!(b.take(), "  "); // blank lines are not recorded
        assert!(!b.cursor_to_end);
        b.older();
        assert_eq!(b.input, "x5");
        assert!(b.cursor_to_end, "recalled text gets the cursor at its end");
        b.older();
        assert_eq!(b.input, "lift 10y");
        b.older();
        assert_eq!(b.input, "lift 10y");
        b.newer();
        assert_eq!(b.input, "x5");
        b.newer();
        assert_eq!(b.input, "");
    }
}
