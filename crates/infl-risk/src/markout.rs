//! Markouts: where the mid went after a flow, from the dealer's side.

use infl_core::{Bp8, Instrument, Side, SimTime};

/// When a markout is measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Horizon {
    /// This many ms after the flow.
    After(i64),
    /// At the end of the session.
    Close,
}

/// Markout horizons, in display order.
pub const HORIZONS: [Horizon; 5] = [
    Horizon::After(SimTime::MINUTE),
    Horizon::After(5 * SimTime::MINUTE),
    Horizon::After(15 * SimTime::MINUTE),
    Horizon::After(30 * SimTime::MINUTE),
    Horizon::Close,
];

impl Horizon {
    /// Short label: `5m`, `Close`.
    pub fn label(&self) -> String {
        match *self {
            Horizon::Close => "Close".into(),
            Horizon::After(ms) if ms % SimTime::MINUTE == 0 => format!("{}m", ms / SimTime::MINUTE),
            Horizon::After(ms) => format!("{}s", ms / SimTime::SECOND),
        }
    }
}

/// A flow to follow: a trade, or an RFQ someone else won.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flow {
    pub t: SimTime,
    pub instr: Instrument,
    /// The dealer's side.
    pub side: Side,
    pub px: Bp8,
    pub size_mm: i64,
}

/// Dealer-side markout sign·(mid(t + h) − px) in bp at each of [`HORIZONS`]. `None` when
/// the horizon is past `end` (it is not zero) or there is no mid at that time.
pub fn markouts_bp(
    flow: &Flow,
    end: SimTime,
    mid_at: impl Fn(Instrument, SimTime) -> Option<f64>,
) -> [Option<f64>; 5] {
    HORIZONS.map(|h| {
        let at = match h {
            Horizon::After(ms) => flow.t.plus(ms),
            Horizon::Close => end,
        };
        if at > end || at < flow.t {
            return None;
        }
        mid_at(flow.instr, at).map(|m| flow.side.sign() as f64 * (m - flow.px.as_bp()))
    })
}

/// EUR value of a markout of `bp` on `flow`.
pub fn markout_eur(flow: &Flow, bp: f64, pv01_per_mm: f64) -> f64 {
    bp * flow.size_mm as f64 * pv01_per_mm
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::Tenor;

    fn flow(side: Side) -> Flow {
        Flow {
            t: SimTime::from_hms(10, 0, 0),
            instr: Instrument::HicpZc(Tenor::years(10).unwrap()),
            side,
            px: Bp8(1962), // 245.25 bp
            size_mm: 25,
        }
    }

    /// 245.0 bp at 10:00, +0.1 bp per minute.
    fn mid(_: Instrument, t: SimTime) -> Option<f64> {
        Some(245.0 + 0.1 * (t.0 - SimTime::from_hms(10, 0, 0).0) as f64 / 60_000.0)
    }

    #[track_caller]
    fn assert_markouts(got: [Option<f64>; 5], want: [Option<f64>; 5]) {
        let ok = got.iter().zip(&want).all(|(g, w)| match (g, w) {
            (Some(g), Some(w)) => (g - w).abs() < 1e-9,
            (None, None) => true,
            _ => false,
        });
        assert!(ok, "got {got:?}, want {want:?}");
    }

    #[test]
    fn golden_markouts() {
        // The dealer sold at 245.25: −(mid − 245.25), mids 245.1, 245.5, 246.5, 248.0 and
        // 251.0 at the 11:00 close.
        let end = SimTime::from_hms(11, 0, 0);
        assert_markouts(
            markouts_bp(&flow(Side::Sell), end, mid),
            [
                Some(0.15),
                Some(-0.25),
                Some(-1.25),
                Some(-2.75),
                Some(-5.75),
            ],
        );
        // The same flow bought is the opposite.
        assert_markouts(
            markouts_bp(&flow(Side::Buy), end, mid),
            [Some(-0.15), Some(0.25), Some(1.25), Some(2.75), Some(5.75)],
        );
    }

    #[test]
    fn horizons_past_the_end_are_empty() {
        // Stopped at 10:05: the 5 min horizon is exactly the end and still defined.
        assert_markouts(
            markouts_bp(&flow(Side::Buy), SimTime::from_hms(10, 5, 0), mid),
            [Some(-0.15), Some(0.25), None, None, Some(0.25)],
        );
        // A flow after the end has no markout at all, not even at the close.
        assert_markouts(
            markouts_bp(&flow(Side::Buy), SimTime::from_hms(9, 0, 0), mid),
            [None; 5],
        );
    }

    #[test]
    fn missing_mid_is_empty() {
        let only_first =
            |i: Instrument, t: SimTime| mid(i, t).filter(|_| t <= SimTime::from_hms(10, 1, 0));
        assert_markouts(
            markouts_bp(&flow(Side::Buy), SimTime::from_hms(11, 0, 0), only_first),
            [Some(-0.15), None, None, None, None],
        );
    }

    #[test]
    fn golden_markout_eur() {
        // 25mm · 900 EUR/bp/mm · (−0.25 bp) = −5,625 EUR; the sign is already the dealer's.
        for side in [Side::Buy, Side::Sell] {
            assert!((markout_eur(&flow(side), -0.25, 900.0) + 5_625.0).abs() < 1e-9);
        }
    }

    #[test]
    fn horizon_labels() {
        let labels: Vec<String> = HORIZONS.iter().map(Horizon::label).collect();
        assert_eq!(labels, ["1m", "5m", "15m", "30m", "Close"]);
        assert_eq!(Horizon::After(90_000).label(), "90s");
    }
}
