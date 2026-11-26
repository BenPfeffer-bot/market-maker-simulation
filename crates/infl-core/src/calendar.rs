//! TARGET2 / T2 business-day calendar and date rolling.
//!
//! Source: ECB, "TARGET2 closing days" — closed on Saturdays, Sundays, New Year's
//! Day, Good Friday, Easter Monday, 1 May, 25 and 26 December (rule in force since 2002).

use chrono::{Datelike, Days, NaiveDate, Weekday};

/// Business-day adjustment conventions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusinessDayConvention {
    Unadjusted,
    Following,
    /// Following, unless that crosses into the next month, then Preceding.
    ModifiedFollowing,
    Preceding,
}

/// The TARGET calendar.
#[derive(Clone, Copy, Debug, Default)]
pub struct Target;

/// Easter Sunday (Gregorian), anonymous Gregorian algorithm (Meeus/Jones/Butcher).
pub fn easter_sunday(year: i32) -> NaiveDate {
    let a = year % 19;
    let b = year / 100;
    let c = year % 100;
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let day = (h + l - 7 * m + 114) % 31 + 1;
    NaiveDate::from_ymd_opt(year, month as u32, day as u32).expect("valid Easter date")
}

impl Target {
    /// True if TARGET is open on `date`.
    pub fn is_business_day(self, date: NaiveDate) -> bool {
        if matches!(date.weekday(), Weekday::Sat | Weekday::Sun) {
            return false;
        }
        let (m, d) = (date.month(), date.day());
        if matches!((m, d), (1, 1) | (5, 1) | (12, 25) | (12, 26)) {
            return false;
        }
        let easter = easter_sunday(date.year());
        date != easter - Days::new(2) && date != easter + Days::new(1)
    }

    fn step(self, date: NaiveDate, forward: bool) -> NaiveDate {
        let mut d = date;
        while !self.is_business_day(d) {
            d = if forward {
                d + Days::new(1)
            } else {
                d - Days::new(1)
            };
        }
        d
    }

    /// Rolls `date` to a business day according to `conv`.
    pub fn adjust(self, date: NaiveDate, conv: BusinessDayConvention) -> NaiveDate {
        match conv {
            BusinessDayConvention::Unadjusted => date,
            BusinessDayConvention::Following => self.step(date, true),
            BusinessDayConvention::Preceding => self.step(date, false),
            BusinessDayConvention::ModifiedFollowing => {
                let f = self.step(date, true);
                if f.month() == date.month() {
                    f
                } else {
                    self.step(date, false)
                }
            }
        }
    }

    /// `date` plus `n` business days (n ≥ 0). Starting on a holiday counts from the
    /// next business day, as standard spot-date logic does.
    pub fn add_business_days(self, date: NaiveDate, n: u32) -> NaiveDate {
        let mut d = date;
        for _ in 0..n {
            d = self.step(d + Days::new(1), true);
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, dd).unwrap()
    }

    #[test]
    fn golden_easter() {
        // Published Easter Sundays.
        assert_eq!(easter_sunday(2025), d(2025, 4, 20));
        assert_eq!(easter_sunday(2026), d(2026, 4, 5));
        assert_eq!(easter_sunday(2027), d(2027, 3, 28));
        assert_eq!(easter_sunday(2036), d(2036, 4, 13));
    }

    #[test]
    fn golden_target_holidays_2026() {
        let t = Target;
        for h in [
            d(2026, 1, 1),
            d(2026, 4, 3),
            d(2026, 4, 6),
            d(2026, 5, 1),
            d(2026, 12, 25),
            d(2026, 12, 26),
        ] {
            assert!(!t.is_business_day(h), "{h} should be a holiday");
        }
        assert!(t.is_business_day(d(2026, 3, 3)));
        assert!(!t.is_business_day(d(2026, 3, 7))); // Saturday
    }

    #[test]
    fn golden_spot_dates() {
        let t = Target;
        // Tue 2026-03-03 → T+2 = Thu 2026-03-05.
        assert_eq!(t.add_business_days(d(2026, 3, 3), 2), d(2026, 3, 5));
        // Thu 2026-04-02 → skips Good Friday 04-03, weekend, Easter Monday 04-06 → Wed 04-08.
        assert_eq!(t.add_business_days(d(2026, 4, 2), 2), d(2026, 4, 8));
        // Wed 2026-12-23 → Thu 24 (T+1), 25/26 closed, weekend → Mon 28 (T+2).
        assert_eq!(t.add_business_days(d(2026, 12, 23), 2), d(2026, 12, 28));
    }

    #[test]
    fn golden_adjustments() {
        let t = Target;
        use BusinessDayConvention::*;
        // Sat 2036-05-31: Following → Mon 06-02 (next month) so ModFollowing → Fri 05-30.
        assert_eq!(t.adjust(d(2036, 5, 31), Following), d(2036, 6, 2));
        assert_eq!(t.adjust(d(2036, 5, 31), ModifiedFollowing), d(2036, 5, 30));
        assert_eq!(t.adjust(d(2036, 5, 31), Preceding), d(2036, 5, 30));
        assert_eq!(t.adjust(d(2036, 5, 31), Unadjusted), d(2036, 5, 31));
        // Thu 2036-03-05 is a business day.
        assert_eq!(t.adjust(d(2036, 3, 5), ModifiedFollowing), d(2036, 3, 5));
    }
}
