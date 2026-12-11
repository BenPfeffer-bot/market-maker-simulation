//! Monthly CPI fixings (index levels), e.g. Eurostat HICP ex-tobacco.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use infl_core::YearMonth;

use crate::CurveError;
use crate::releases::hicp_final_release;

/// Published monthly index levels, keyed by reference month.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FixingSeries {
    values: BTreeMap<YearMonth, f64>,
}

impl FixingSeries {
    /// Builds a series from `(month, level)` pairs.
    pub fn from_pairs(pairs: impl IntoIterator<Item = (YearMonth, f64)>) -> Self {
        Self {
            values: pairs.into_iter().collect(),
        }
    }

    /// Parses CSV text: optional `#` comment lines, an optional `month,index` header,
    /// then one `YYYY-MM,level` row per month.
    pub fn from_csv_str(text: &str) -> Result<Self, CurveError> {
        let mut values = BTreeMap::new();
        for (i, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("month") {
                continue;
            }
            let err = |reason: &str| CurveError::FixingsParse {
                line: i + 1,
                reason: reason.to_owned(),
            };
            let (m, v) = line
                .split_once(',')
                .ok_or_else(|| err("expected `YYYY-MM,level`"))?;
            let m: YearMonth = m.parse().map_err(|_| err("bad month"))?;
            let v: f64 = v.trim().parse().map_err(|_| err("bad level"))?;
            if !(v.is_finite() && v > 0.0) {
                return Err(err("level must be positive"));
            }
            values.insert(m, v);
        }
        Ok(Self { values })
    }

    /// Level for `month`, if published.
    pub fn get(&self, month: YearMonth) -> Option<f64> {
        self.values.get(&month).copied()
    }

    /// Latest published month and level.
    pub fn last(&self) -> Option<(YearMonth, f64)> {
        self.values.last_key_value().map(|(m, v)| (*m, *v))
    }

    /// Latest month published up to and including `month`, and its level.
    pub fn last_up_to(&self, month: YearMonth) -> Option<(YearMonth, f64)> {
        self.values
            .range(..=month)
            .next_back()
            .map(|(m, v)| (*m, *v))
    }

    /// Fixings that were known on the morning of `date`.
    ///
    /// A month in the table of HICP finals ([`crate::releases`]) is known from the day
    /// after its release: it comes out at 11:00, after the desk has opened. Any other
    /// month M is assumed known from the 1st of M+2; finals come out around mid-M+1 (end
    /// of M+1 for January), so that is conservative by up to ~2 weeks. The dates are
    /// exact, the levels are still today's vintage.
    pub fn known_as_of(&self, date: NaiveDate) -> Self {
        Self {
            values: self
                .values
                .iter()
                .filter(|(m, _)| match hicp_final_release(**m) {
                    Some(released) => released < date,
                    None => m.add_months(2).first_day() <= date,
                })
                .map(|(m, v)| (*m, *v))
                .collect(),
        }
    }

    /// Fixings known on the morning of `date` by the rule alone: month M from the 1st of M+2.
    /// For an index without a release table, as INSEE's FRCPI: its final index comes out
    /// around the middle of M+1 (insee.fr release calendar), so the rule is late by up to two
    /// weeks, never early.
    pub fn known_by_m_plus_2(&self, date: NaiveDate) -> Self {
        Self {
            values: self
                .values
                .iter()
                .filter(|(m, _)| m.add_months(2).first_day() <= date)
                .map(|(m, v)| (*m, *v))
                .collect(),
        }
    }

    /// Iterator over `(month, level)` in chronological order.
    pub fn iter(&self) -> impl Iterator<Item = (YearMonth, f64)> + '_ {
        self.values.iter().map(|(m, v)| (*m, *v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CSV: &str = "# source: test\nmonth,index\n2025-11,128.68\n2025-12,128.91\n2026-01,128.15\n2026-02,128.98\n";

    #[test]
    fn parses_csv() {
        let s = FixingSeries::from_csv_str(CSV).unwrap();
        assert_eq!(s.get("2025-12".parse().unwrap()), Some(128.91));
        assert_eq!(s.last().unwrap().0.to_string(), "2026-02");
        assert!(FixingSeries::from_csv_str("2025-12;1").is_err());
        assert!(FixingSeries::from_csv_str("2025-12,-1").is_err());
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    /// Latest month known on `date`, from the committed series.
    fn last_known(date: NaiveDate) -> String {
        let s = FixingSeries::from_csv_str(include_str!("../../../data/fixings/hicpxt_ea_i15.csv"))
            .unwrap();
        s.known_as_of(date).last().unwrap().0.to_string()
    }

    #[test]
    fn golden_known_as_of_candidate_days() {
        // Finals (releases.rs): Jan on 25 Feb, Feb on 18 Mar, Mar on 16 Apr, Apr on 20 May.
        // 3 Mar: Jan is out (25 Feb), Feb is not (18 Mar).
        assert_eq!(last_known(day(2026, 3, 3)), "2026-01");
        // 31 Mar: Feb is out since 18 Mar; the M+2 rule hid it until 1 Apr.
        assert_eq!(last_known(day(2026, 3, 31)), "2026-02");
        // 30 Apr: Mar is out since 16 Apr; the M+2 rule hid it until 1 May.
        assert_eq!(last_known(day(2026, 4, 30)), "2026-03");
    }

    #[test]
    fn golden_a_final_is_known_the_day_after_its_release() {
        // Released at 11:00 CET on 18 Mar: the morning of the 18th must not see it.
        assert_eq!(last_known(day(2026, 3, 17)), "2026-01");
        assert_eq!(last_known(day(2026, 3, 18)), "2026-01");
        assert_eq!(last_known(day(2026, 3, 19)), "2026-02");
    }

    #[test]
    fn golden_months_outside_the_table_keep_the_m_plus_2_rule() {
        // Oct 2025 is before the table: known from 1 Dec 2025.
        assert_eq!(last_known(day(2025, 11, 30)), "2025-09");
        assert_eq!(last_known(day(2025, 12, 1)), "2025-10");
        // Nov 2026 is after it: known from 1 Jan 2027.
        let nov: YearMonth = "2026-11".parse().unwrap();
        let s = FixingSeries::from_pairs([(nov, 134.0)]);
        assert_eq!(s.known_as_of(day(2026, 12, 31)).last(), None);
        assert!(s.known_as_of(day(2027, 1, 1)).last().is_some());
    }

    #[test]
    fn golden_frcpi_months_are_known_from_the_first_of_m_plus_2() {
        // INSEE's final January 2026 came out on 18 Feb (data/fixings/SOURCES.md); the rule
        // shows it from 1 March, whatever the HICP table says.
        let jan: YearMonth = "2026-01".parse().unwrap();
        let s = FixingSeries::from_pairs([(jan, 119.30468)]);
        assert_eq!(s.known_by_m_plus_2(day(2026, 2, 28)).last(), None);
        assert_eq!(
            s.known_by_m_plus_2(day(2026, 3, 1)).last(),
            Some((jan, 119.30468))
        );
        let fr =
            FixingSeries::from_csv_str(include_str!("../../../data/fixings/frcpixt_fr_i15.csv"))
                .unwrap();
        assert_eq!(
            fr.known_by_m_plus_2(day(2026, 3, 3))
                .last()
                .unwrap()
                .0
                .to_string(),
            "2026-01"
        );
    }

    #[test]
    fn fixings_known_on_3_march_are_the_ones_of_the_m_plus_2_rule() {
        // Guards the PV01 table and every stream hash of the shipped scenario.
        let s = FixingSeries::from_csv_str(include_str!("../../../data/fixings/hicpxt_ea_i15.csv"))
            .unwrap();
        let date = day(2026, 3, 3);
        let m_plus_2 = s
            .iter()
            .filter(|(m, _)| m.add_months(2).first_day() <= date);
        assert_eq!(s.known_as_of(date), FixingSeries::from_pairs(m_plus_2));
    }
}
