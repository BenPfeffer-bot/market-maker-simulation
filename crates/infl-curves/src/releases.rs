//! Release dates of the euro-area HICP finals, the day the HICPxT index of a month is set.
//!
//! Source: Eurostat "Annual inflation" Euro indicators releases (finals, not flashes), at
//! `https://ec.europa.eu/eurostat/web/products-euro-indicators/w/2-DDMMYYYY-ap`; the
//! release code carries the date. All twelve pages were opened on 2026-11-24: the date on the
//! page and the month it reports match this table. Finals come out at 11:00 CET/CEST.

use chrono::NaiveDate;
use infl_core::YearMonth;

/// Year and month.
type Month = (i32, u32);
/// Year, month and day.
type Day = (i32, u32, u32);

/// (reference month, release day).
const HICP_FINALS: [(Month, Day); 12] = [
    ((2025, 11), (2025, 12, 17)), // 2-17122025-ap
    ((2025, 12), (2026, 1, 19)),  // 2-19012026-ap
    ((2026, 1), (2026, 2, 25)),   // 2-25022026-ap
    ((2026, 2), (2026, 3, 18)),   // 2-18032026-ap
    ((2026, 3), (2026, 4, 16)),   // 2-16042026-ap
    ((2026, 4), (2026, 5, 20)),   // 2-20052026-ap
    ((2026, 5), (2026, 6, 17)),   // 2-17062026-ap
    ((2026, 6), (2026, 7, 17)),   // 2-17072026-ap
    ((2026, 7), (2026, 8, 19)),   // 2-19082026-ap
    ((2026, 8), (2026, 9, 17)),   // 2-17092026-ap
    ((2026, 9), (2026, 10, 16)),  // 2-16102026-ap
    ((2026, 10), (2026, 11, 18)), // 2-18112026-ap
];

/// Day Eurostat released the final HICP of `month`, if it is in the table.
pub fn hicp_final_release(month: YearMonth) -> Option<NaiveDate> {
    HICP_FINALS
        .iter()
        .find(|((y, m), _)| (*y, *m) == (month.year(), month.month()))
        .and_then(|(_, (y, m, d))| NaiveDate::from_ymd_opt(*y, *m, *d))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_release_dates_are_valid_and_before_the_fallback() {
        for ((y, m), _) in HICP_FINALS {
            let month = YearMonth::new(y, m).unwrap();
            let day = hicp_final_release(month).unwrap();
            assert!(day >= month.add_months(1).first_day(), "{month}");
            assert!(day < month.add_months(2).first_day(), "{month}");
        }
        let march: YearMonth = "2026-03".parse().unwrap();
        assert_eq!(
            hicp_final_release(march),
            NaiveDate::from_ymd_opt(2026, 4, 16)
        );
        assert_eq!(hicp_final_release(march.add_months(-12)), None);
    }
}
