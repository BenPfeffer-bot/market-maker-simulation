//! Scripted head of desk. Rules fire at most once each (except limit messages, which
//! follow limit transitions).

use std::collections::BTreeSet;

use infl_core::{LimitState, SimTime};

/// The release label of the EA flash headline.
pub const FLASH: &str = "Flash HICP";

/// Head-of-desk rule engine.
#[derive(Clone, Debug, Default)]
pub struct HeadOfDesk {
    fired: BTreeSet<String>,
    /// Scheduled macro releases (time, label) the HoD watches.
    releases: Vec<(SimTime, String)>,
    /// |2y + 5y bucket DV01| above which the HoD asks to cut before a release, EUR/bp.
    pub front_threshold: f64,
}

impl HeadOfDesk {
    pub fn new(releases: Vec<(SimTime, String)>) -> Self {
        Self {
            fired: BTreeSet::new(),
            releases,
            front_threshold: 15_000.0,
        }
    }

    fn once(&mut self, key: String) -> bool {
        self.fired.insert(key)
    }

    /// Messages to send at time `t`.
    pub fn evaluate(
        &mut self,
        t: SimTime,
        buckets: &[f64; 6],
        limit_changes: &[(String, f64, LimitState)],
    ) -> Vec<String> {
        let mut out = Vec::new();
        let front = buckets[0] + buckets[1];
        for (rt, label) in self.releases.clone() {
            let lead = rt.0 - t.0;
            // At the print itself it is already out.
            if (1..=15 * SimTime::MINUTE).contains(&lead)
                && front.abs() > self.front_threshold
                && self.once(format!("pre:{label}"))
            {
                // The EA flash keeps the words every journal recorded; another print is named.
                let before = match label.as_str() {
                    FLASH => "the flash".into(),
                    _ => format!("the {label}"),
                };
                out.push(format!(
                    "{label} in {} min and you're running {:+.0}k/bp in 2s-5s. Cut your front end before {before}.",
                    lead / SimTime::MINUTE,
                    front / 1000.0
                ));
            }
        }
        for (name, usage, state) in limit_changes {
            let msg = match (name.as_str(), state) {
                ("stop_loss", LimitState::Breach) => {
                    "You're stopped out for the day. Reduce only from here.".to_string()
                }
                ("stop_loss", LimitState::Warn) => format!(
                    "PnL drawdown at {:.0}% of your stop. Slow down.",
                    usage * 100.0
                ),
                (_, LimitState::Breach) => format!(
                    "{name} limit breached ({:.0}%). Get it back inside now.",
                    usage * 100.0
                ),
                (_, LimitState::Warn) => {
                    format!("{name} at {:.0}% of limit. Watch it.", usage * 100.0)
                }
                (_, LimitState::Ok) => continue,
            };
            out.push(msg);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pre_flash_warning_fires_once() {
        let flash = SimTime::from_hms(11, 0, 0);
        let mut h = HeadOfDesk::new(vec![(flash, "Flash HICP".into())]);
        let mut b = [0.0; 6];
        b[0] = 20_000.0;
        assert!(
            h.evaluate(SimTime::from_hms(10, 40, 0), &b, &[]).is_empty(),
            "too early"
        );
        let m = h.evaluate(SimTime::from_hms(10, 50, 0), &b, &[]);
        assert_eq!(m.len(), 1);
        assert!(m[0].contains("Cut your front end"));
        assert!(h.evaluate(SimTime::from_hms(10, 51, 0), &b, &[]).is_empty());
    }

    /// With `macro` on, an importance-3 print need not be the flash: the warning names it. The
    /// flash keeps the text the journals recorded.
    #[test]
    fn the_warning_names_a_print_other_than_the_flash() {
        let mut b = [0.0; 6];
        b[0] = 20_000.0;
        let warn = |label: &str| {
            let at = SimTime::from_hms(14, 15, 0);
            let mut h = HeadOfDesk::new(vec![(at, label.into())]);
            h.evaluate(SimTime::from_hms(14, 5, 0), &b, &[])
        };
        let tail = "in 10 min and you're running +20k/bp in 2s-5s. Cut your front end before";
        assert_eq!(warn(FLASH), [format!("Flash HICP {tail} the flash.")]);
        assert_eq!(
            warn("ECB rate decision"),
            [format!("ECB rate decision {tail} the ECB rate decision.")]
        );
    }

    /// Once the flash is out there is nothing left to cut before it.
    #[test]
    fn no_pre_flash_warning_once_the_flash_is_out() {
        let flash = SimTime::from_hms(11, 0, 0);
        let mut b = [0.0; 6];
        b[0] = 20_000.0;
        let mut h = HeadOfDesk::new(vec![(flash, "Flash HICP".into())]);
        assert!(h.evaluate(flash, &b, &[]).is_empty(), "at the print");
        let before = SimTime::from_hms(10, 59, 59);
        assert_eq!(h.evaluate(before, &b, &[]).len(), 1);
    }
}
