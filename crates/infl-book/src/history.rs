//! The position of a line over the day.

use infl_core::SimTime;

use crate::{Fill, LineId};

/// After a trade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub t: SimTime,
    /// EUR mm, + = long inflation.
    pub net_mm: i64,
    /// The trade.
    pub fill: usize,
}

/// One point per trade of `line`, in order.
pub fn path(fills: &[Fill], line: &LineId) -> Vec<Point> {
    let mut net_mm = 0;
    let of = fills.iter().filter(|f| f.line == *line);
    of.map(|f| {
        net_mm += f.signed_mm();
        Point {
            t: f.t,
            net_mm,
            fill: f.n,
        }
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fill::testkit::fill;
    use infl_core::Side;

    #[test]
    fn the_path_of_a_line_is_its_own_trades() {
        let mut fills = vec![
            fill("10y", Side::Buy, 25, 200.0),
            fill("5y", Side::Sell, 10, 200.0),
            fill("10y", Side::Sell, 40, 200.0),
        ];
        for (n, f) in fills.iter_mut().enumerate() {
            (f.n, f.t) = (n, SimTime(n as i64));
        }
        let p = path(&fills, &LineId::new("10y"));
        let got: Vec<(i64, i64, usize)> = p.iter().map(|p| (p.t.0, p.net_mm, p.fill)).collect();
        assert_eq!(got, [(0, 25, 0), (2, -15, 2)]);
    }
}
