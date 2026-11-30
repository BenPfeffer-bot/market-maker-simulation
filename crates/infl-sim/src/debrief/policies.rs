//! What the traders' policies did, and why, told after the close.
//!
//! A trader running a policy other than its rules says so (an agent intent of archetype
//! "dealer", `infl-agents/src/trader.rs`) whenever its take margin, width or requote moves into
//! another third of its range: `"<CODE> policy <name>: <what>; <reasons>"`. These are hidden
//! state like every intent: the desk never shows them live, the debrief lists them under their
//! bank and keeps them out of the flows, since no order follows them.

use infl_core::{Event, EventRecord, SimTime};

/// One knob of one bank's policy crossing into another third of its range.
#[derive(Clone, Debug, PartialEq)]
pub struct PolicyLine {
    pub t: SimTime,
    /// Code of the bank whose trader runs the policy.
    pub bank: String,
    /// The policy's name (that of its weights file).
    pub policy: String,
    /// What it now does, then the features that weigh most: `"quotes 1.12 times the typical
    /// width (mid); stale +0.40, move +0.30"`.
    pub text: String,
}

impl PolicyLine {
    /// Reads a trader's intent text; none unless it is a policy line.
    pub fn parse(t: SimTime, text: &str) -> Option<Self> {
        let (bank, rest) = text.split_once(' ')?;
        let rest = rest.strip_prefix("policy ")?;
        let (policy, what) = rest.split_once(": ")?;
        if bank.is_empty() || policy.is_empty() || policy.contains(' ') {
            return None;
        }
        Some(Self {
            t,
            bank: bank.to_owned(),
            policy: policy.to_owned(),
            text: what.to_owned(),
        })
    }

    /// The line of an event, if it is one.
    pub fn of(r: &EventRecord) -> Option<Self> {
        match &r.event {
            Event::AgentIntent {
                archetype, text, ..
            } if archetype == "dealer" => Self::parse(r.t, text),
            _ => None,
        }
    }
}

/// Every policy line of `events`, in event order.
pub fn policy_lines(events: &[EventRecord]) -> Vec<PolicyLine> {
    events.iter().filter_map(PolicyLine::of).collect()
}
