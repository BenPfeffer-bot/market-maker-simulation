//! A line of the book: one instrument, by what can be done with a position in it.
//!
//! Everything else in this crate goes through [`Line`]: a bond becomes a line by implementing
//! it, with its price in points and its DV01 to the breakeven.

use std::fmt;

use infl_core::{Side, Tenor};

use crate::carry::CarryTerms;

/// Name of a line, unique in a book: `10y`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineId(String);

impl LineId {
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for LineId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// EUR per calendar day.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CarryRoll {
    /// With the forwards realised.
    pub carry: f64,
    /// With the curve unchanged by tenor, beyond the carry.
    pub roll: f64,
}

impl CarryRoll {
    pub fn total(self) -> f64 {
        self.carry + self.roll
    }

    pub fn scaled(self, by: f64) -> Self {
        Self {
            carry: self.carry * by,
            roll: self.roll * by,
        }
    }
}

impl std::ops::AddAssign for CarryRoll {
    fn add_assign(&mut self, o: Self) {
        self.carry += o.carry;
        self.roll += o.roll;
    }
}

/// An instrument a position can be in. Everything is per EUR mm, long inflation.
pub trait Line {
    fn id(&self) -> &LineId;

    /// What it is, in a word or two.
    fn kind(&self) -> &str;

    /// Years to maturity: where its risk sits on the curve.
    fn years(&self) -> f64;

    /// Unit of its price: `bp`, or points for a bond.
    fn unit(&self) -> &str;

    /// EUR for +1 unit of its price.
    fn value_per_unit(&self) -> f64;

    /// EUR for +1 bp of its breakeven.
    fn dv01(&self) -> f64;

    /// A price of it, as the desk writes it.
    fn px_text(&self, px: f64) -> String;

    /// The command line that trades it at the screen; `None`: it has none.
    fn order(&self, side: Side, mm: i64) -> Option<String>;

    /// Carry and roll-down from entry at `px`; `None`: not known.
    fn carry(&self, px: f64) -> Option<CarryRoll>;
}

/// A zero-coupon inflation swap, price in bp: on the HICPxT, or on the FRCPIxT.
#[derive(Clone, Debug)]
pub struct ZcLine {
    id: LineId,
    kind: &'static str,
    tenor: Tenor,
    pv01: f64,
    carry: Option<CarryTerms>,
}

impl ZcLine {
    /// On the HICPxT, named by its tenor (`10y`). `pv01`: EUR per bp per mm, of the day.
    pub fn new(tenor: Tenor, pv01: f64, carry: Option<CarryTerms>) -> Self {
        Self {
            id: LineId::new(tenor.to_string()),
            kind: "HICPxT ZC",
            tenor,
            pv01,
            carry,
        }
    }

    /// On the FRCPIxT, named as the command bar names it (`fr10y`); no carry is computed on it.
    pub fn french(tenor: Tenor, pv01: f64) -> Self {
        Self {
            id: LineId::new(format!("fr{tenor}")),
            kind: "FRCPIxT ZC",
            tenor,
            pv01,
            carry: None,
        }
    }
}

impl Line for ZcLine {
    fn id(&self) -> &LineId {
        &self.id
    }
    fn kind(&self) -> &str {
        self.kind
    }
    fn years(&self) -> f64 {
        f64::from(self.tenor.n_years())
    }
    fn unit(&self) -> &str {
        "bp"
    }
    fn value_per_unit(&self) -> f64 {
        self.pv01
    }
    fn dv01(&self) -> f64 {
        self.pv01
    }
    fn px_text(&self, px: f64) -> String {
        format!("{px:.3}")
    }
    fn order(&self, side: Side, mm: i64) -> Option<String> {
        let verb = match side {
            Side::Buy => "lift",
            Side::Sell => "hit",
        };
        (mm > 0).then(|| format!("{verb} {} {mm}", self.id))
    }
    fn carry(&self, px: f64) -> Option<CarryRoll> {
        self.carry.as_ref().map(|c| c.per_day(px / 10_000.0))
    }
}

/// The line called `id`.
pub fn find<'a>(lines: &'a [Box<dyn Line>], id: &LineId) -> Option<&'a dyn Line> {
    lines.iter().map(Box::as_ref).find(|l| l.id() == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bond is a line without this crate knowing it: 100 points, price 1 point of 1mm is
    /// 10,000 EUR.
    struct Linker(LineId);

    impl Line for Linker {
        fn id(&self) -> &LineId {
            &self.0
        }
        fn kind(&self) -> &str {
            "linker"
        }
        fn years(&self) -> f64 {
            9.4
        }
        fn unit(&self) -> &str {
            "pt"
        }
        fn value_per_unit(&self) -> f64 {
            10_000.0
        }
        fn dv01(&self) -> f64 {
            870.0
        }
        fn px_text(&self, px: f64) -> String {
            format!("{px:.2}")
        }
        fn order(&self, _: Side, _: i64) -> Option<String> {
            None
        }
        fn carry(&self, _: f64) -> Option<CarryRoll> {
            None
        }
    }

    #[test]
    fn a_bond_is_a_line_like_a_swap() {
        let ten = Tenor::years(10).unwrap();
        let lines: Vec<Box<dyn Line>> = vec![
            Box::new(Linker(LineId::new("LINKER 35"))),
            Box::new(ZcLine::new(ten, 900.0, None)),
        ];
        let fill = |line: &str, side, mm, px| crate::Fill {
            mid: px,
            ..crate::fill::testkit::fill(line, side, mm, px)
        };
        // 10mm bought at 98.50, 4 sold at 99.00: 4·10,000·0.5 = 20,000 realised; at 98.75 the
        // 6 left are worth 6·10,000·0.25 = 15,000.
        let fills = [
            fill("LINKER 35", Side::Buy, 10, 98.5),
            fill("LINKER 35", Side::Sell, 4, 99.0),
        ];
        let p = crate::positions(&fills, &lines);
        assert_eq!(p.len(), 1);
        assert!((p[0].realised - 20_000.0).abs() < 1e-9);
        assert!((p[0].open_pnl(lines[0].as_ref(), 98.75) - 15_000.0).abs() < 1e-9);
        // 6mm · 870 at 9.4y: 12% in the 5y bucket, 88% in the 10y.
        let b = crate::ladder_buckets(&[(9.4, 6.0 * 870.0)]);
        assert!((b[1] - 626.4).abs() < 1e-9 && (b[2] - 4_593.6).abs() < 1e-9);
    }

    #[test]
    fn a_swap_is_traded_by_the_command_of_its_side() {
        let l = ZcLine::new(Tenor::years(10).unwrap(), 900.0, None);
        assert_eq!(l.order(Side::Buy, 25).as_deref(), Some("lift 10y 25"));
        assert_eq!(l.order(Side::Sell, 7).as_deref(), Some("hit 10y 7"));
        assert_eq!(l.order(Side::Sell, 0), None);
        assert_eq!(l.px_text(208.75), "208.750");
    }
}
