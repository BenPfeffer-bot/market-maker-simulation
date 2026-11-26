//! Government bonds: contractual terms and the synthetic inputs they are priced from.
//!
//! Plain data, written by the scenario loader and read by the pricing crate, which do not
//! know each other.

use chrono::NaiveDate;

/// A sovereign issuer of the universe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Issuer {
    France,
    Germany,
    Italy,
    Spain,
}

impl Issuer {
    pub const ALL: [Issuer; 4] = [
        Issuer::France,
        Issuer::Germany,
        Issuer::Italy,
        Issuer::Spain,
    ];

    /// Name in the data files.
    pub fn name(self) -> &'static str {
        match self {
            Issuer::France => "france",
            Issuer::Germany => "germany",
            Issuer::Italy => "italy",
            Issuer::Spain => "spain",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|i| i.name() == name)
    }
}

/// The price index a linker pays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LinkerIndex {
    /// Euro-area HICP ex-tobacco, not seasonally adjusted (Eurostat).
    HicpXt,
    /// French CPI ex-tobacco, all households (INSEE).
    FrCpiXt,
}

impl LinkerIndex {
    /// Name in the data files.
    pub fn name(self) -> &'static str {
        match self {
            LinkerIndex::HicpXt => "hicpxt",
            LinkerIndex::FrCpiXt => "frcpixt",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [LinkerIndex::HicpXt, LinkerIndex::FrCpiXt]
            .into_iter()
            .find(|i| i.name() == name)
    }
}

/// What makes a bond a linker.
#[derive(Clone, Debug, PartialEq)]
pub struct Indexation {
    pub index: LinkerIndex,
    /// Daily reference index of the bond's dated date, on the base of the fixings used.
    pub base_index: f64,
    /// Code of the nominal bond its breakeven is measured against.
    pub comparator: String,
}

/// Contractual terms of a bond. Amounts are per 100 of face.
#[derive(Clone, Debug, PartialEq)]
pub struct BondTerms {
    /// Short name on the desk, unique in the universe.
    pub code: String,
    pub isin: String,
    pub issuer: Issuer,
    /// Annual rate, decimal; real for a linker.
    pub coupon: f64,
    pub maturity: NaiveDate,
    /// Coupons per year: 1 or 2.
    pub frequency: u32,
    pub indexation: Option<Indexation>,
}

/// Points of a term structure: (years to maturity, basis points), increasing years.
pub type BpPoints = Vec<(f64, f64)>;

/// The SYNTHETIC levels bonds are priced from, and how they move.
#[derive(Clone, Debug, PartialEq)]
pub struct BondLevels {
    /// Z-spread of the nominal bonds of each issuer, over €STR.
    pub z_spread: Vec<(Issuer, BpPoints)>,
    /// Z-spread of the linkers of each issuer and index less that of their comparator.
    pub iota: Vec<(Issuer, LinkerIndex, BpPoints)>,
    /// FRCPIxT zero-coupon swap rate less the HICPxT one.
    pub frcpi_spread: BpPoints,
    /// Repo rate less the €STR of the same period, bp.
    pub repo_spread_bp: f64,
    /// Share of a driver's move of the breakeven that nominal rates take, 0 to 1.
    pub rate_pass_through: f64,
    /// Share of the rest of a swap move that iotas take, 0 to 1.
    pub iota_flow_share: f64,
}

/// The bonds of a scenario and their levels.
#[derive(Clone, Debug, PartialEq)]
pub struct BondSetup {
    pub bonds: Vec<BondTerms>,
    pub levels: BondLevels,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for i in Issuer::ALL {
            assert_eq!(Issuer::from_name(i.name()), Some(i));
        }
        for i in [LinkerIndex::HicpXt, LinkerIndex::FrCpiXt] {
            assert_eq!(LinkerIndex::from_name(i.name()), Some(i));
        }
        assert_eq!(Issuer::from_name("belgium"), None);
    }
}
