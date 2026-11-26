//! Risk limits. Default values are placeholders (PLAN.md Q11).

use std::collections::BTreeMap;

use infl_core::LimitState;

use crate::BUCKETS;

/// Limit configuration, EUR.
#[derive(Clone, Debug, PartialEq)]
pub struct LimitsConfig {
    /// |DV01| per bucket, EUR/bp.
    pub bucket_dv01: f64,
    /// |DV01| total, EUR/bp.
    pub total_dv01: f64,
    /// Daily stop-loss (negative PnL), EUR.
    pub stop_loss: f64,
    /// Usage ratio from which a limit is in Warn.
    pub warn_ratio: f64,
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            bucket_dv01: 150_000.0,
            total_dv01: 300_000.0,
            stop_loss: 500_000.0,
            warn_ratio: 0.8,
        }
    }
}

/// Tracks limit states and reports transitions.
#[derive(Clone, Debug, Default)]
pub struct Limits {
    pub cfg: LimitsConfig,
    states: BTreeMap<String, LimitState>,
    stopped: bool,
}

impl Limits {
    pub fn new(cfg: LimitsConfig) -> Self {
        Self {
            cfg,
            ..Default::default()
        }
    }

    /// True once the stop-loss has been hit: reduce-only for the rest of the day.
    pub fn stopped_out(&self) -> bool {
        self.stopped
    }

    pub fn state(&self, name: &str) -> LimitState {
        self.states.get(name).copied().unwrap_or(LimitState::Ok)
    }

    fn classify(&self, usage: f64) -> LimitState {
        if usage >= 1.0 {
            LimitState::Breach
        } else if usage >= self.cfg.warn_ratio {
            LimitState::Warn
        } else {
            LimitState::Ok
        }
    }

    /// Evaluates every limit; returns (name, usage, new state) for those that changed.
    pub fn evaluate(
        &mut self,
        buckets: &[f64; 6],
        total: f64,
        pnl: f64,
    ) -> Vec<(String, f64, LimitState)> {
        let mut usages: Vec<(String, f64)> = BUCKETS
            .iter()
            .zip(buckets)
            .map(|(b, d)| (format!("dv01_{b}y"), d.abs() / self.cfg.bucket_dv01))
            .collect();
        usages.push(("dv01_total".into(), total.abs() / self.cfg.total_dv01));
        usages.push(("stop_loss".into(), (-pnl).max(0.0) / self.cfg.stop_loss));
        let mut changed = Vec::new();
        for (name, usage) in usages {
            let new = self.classify(usage);
            if self.state(&name) != new {
                self.states.insert(name.clone(), new);
                if name == "stop_loss" && new == LimitState::Breach {
                    self.stopped = true;
                }
                changed.push((name, usage, new));
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transitions_and_stop_out() {
        let mut l = Limits::new(LimitsConfig::default());
        let mut b = [0.0; 6];
        assert!(l.evaluate(&b, 0.0, 0.0).is_empty());
        b[2] = 126_000.0; // 84% of 150k
        let ch = l.evaluate(&b, 126_000.0, 0.0);
        assert_eq!(ch, vec![("dv01_10y".to_string(), 0.84, LimitState::Warn)]);
        assert!(
            l.evaluate(&b, 126_000.0, 0.0).is_empty(),
            "no repeat while unchanged"
        );
        let ch = l.evaluate(&b, 126_000.0, -510_000.0);
        assert_eq!(ch[0].0, "stop_loss");
        assert_eq!(ch[0].2, LimitState::Breach);
        assert!(l.stopped_out());
        l.evaluate(&b, 126_000.0, 0.0);
        assert!(l.stopped_out(), "stop-out lasts the day");
    }
}
