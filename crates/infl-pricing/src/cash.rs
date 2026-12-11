//! What a bond trade pays: from the yield dealt to the cash that settles.
//!
//! Conventions:
//! - the quoted clean price (real for a linker) is the price at the yield less the accrued,
//!   rounded to 0.001 of a point, half away from zero (D; euro cash screens show three
//!   decimals);
//! - cash price = (rounded clean + accrued) × index ratio of settlement (AFT, OAT€i/OATi
//!   indexation; Finanzagentur Bund€i terms § 3), the ratio being 1 for a nominal;
//! - settlement amount = face / 100 × cash price, rounded to the cent (D).
//!
//! A mark uses the same arithmetic without the roundings, so that it moves smoothly.

use infl_core::{BondId, BondLeg, Bp8, Price};

use crate::PricingError;
use crate::bond::Cashflows;

/// Cents in 1mm of face per point of price: 1e6 EUR / 100 × 100 cents.
const CENTS_PER_MM_POINT: f64 = 1e6;

/// The leg of a trade of `face_mm` of `bond` at `yield_px`, settled by `flows`, with the index
/// ratio of settlement `ratio` (rounded as the issuer publishes it; 1 for a nominal).
pub fn cash_leg(
    bond: BondId,
    flows: &Cashflows,
    yield_px: Bp8,
    ratio: f64,
    face_mm: i64,
) -> Result<BondLeg, PricingError> {
    // Zero: a breakeven fill whose comparator, booked to the whole order, adds nothing.
    if face_mm < 0 {
        return Err(PricingError::Bond(format!("bad face {face_mm}mm")));
    }
    let clean = Price::nearest(flows.dirty(yield_px.as_rate()) - flows.accrued);
    let ratio_e5 = (ratio * 1e5).round() as i64;
    // Hundredths of a cent: the clean in thousandths × the ratio in 1e-5 is exact in integers,
    // so a half cent rounds as it should; only the accrued is a float.
    // In i128: a face the settlement fits in i64 cents can take the product beyond it.
    let exact = i128::from(face_mm) * i128::from(clean.0) * i128::from(ratio_e5);
    let accrued = face_mm as f64 * CENTS_PER_MM_POINT * 100.0 * flows.accrued * ratio_e5 as f64;
    let cents = ((exact as f64 + accrued / 1e5) / 100.0).round();
    let cash_cents = i64::try_from(cents as i128)
        .map_err(|_| PricingError::Bond(format!("{face_mm}mm settles beyond what a leg holds")))?;
    Ok(BondLeg {
        bond,
        yield_px,
        face_mm,
        clean,
        ratio_e5,
        cash_cents,
    })
}

/// Value in EUR of `face_mm` (signed) at `yield_bp` (any level, unrounded), with `ratio`.
pub fn value_eur(flows: &Cashflows, yield_bp: f64, ratio: f64, face_mm: f64) -> f64 {
    face_mm * CENTS_PER_MM_POINT / 100.0 * flows.dirty(yield_bp * 1e-4) * ratio
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use infl_core::bond::{BondTerms, Issuer};

    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn terms(coupon: f64, maturity: NaiveDate) -> BondTerms {
        BondTerms {
            code: "TEST".into(),
            isin: "XX0000000000".into(),
            issuer: Issuer::Germany,
            coupon,
            maturity,
            frequency: 1,
            indexation: None,
        }
    }

    /// Traded Tuesday 3 March 2026, settled Thursday 5 March (T+2 TARGET). A 1% annual bond
    /// maturing 5 March 2028 has just paid: accrued 0, flows of 1 at one year and 101 at two.
    /// At a yield of 50 bp: 1/1.005 + 101/1.005² = 0.995025 + 99.997525 = 100.9925497,
    /// clean 100.993. Index ratio 1.12345: cash price 100.993 × 1.12345 = 113.46058585;
    /// 10mm settle 10 × 10⁶ × 113.46058585 cents = 1,134,605,858.5 → 1,134,605,859, half
    /// away from zero.
    #[test]
    fn golden_cash_of_a_linker_at_par_date() {
        let flows = Cashflows::new(&terms(0.01, date(2028, 3, 5)), date(2026, 3, 5)).unwrap();
        assert!(flows.accrued.abs() < 1e-12);
        let leg = cash_leg(BondId(3), &flows, Bp8(400), 1.12345, 10).unwrap();
        assert_eq!(leg.clean, Price(100_993));
        assert_eq!(leg.ratio_e5, 112_345);
        assert_eq!(leg.face_mm, 10);
        assert_eq!(leg.yield_px, Bp8(400));
        assert_eq!(leg.cash_cents, 1_134_605_859);
    }

    /// The same bond at 50 bp (clean 100.993, as above) with a ratio of 1.00050: cash price
    /// 100.993 × 1.0005 = 101.0434965; 1mm settles 101,043,496.5 cents, a half cent exactly,
    /// → 101,043,497. The product of the floats puts it at …496.49999999.
    #[test]
    fn golden_cash_rounds_an_exact_half_cent_away_from_zero() {
        let flows = Cashflows::new(&terms(0.01, date(2028, 3, 5)), date(2026, 3, 5)).unwrap();
        let leg = cash_leg(BondId(3), &flows, Bp8(400), 1.0005, 1).unwrap();
        assert_eq!((leg.clean, leg.ratio_e5), (Price(100_993), 100_050));
        assert_eq!(leg.cash_cents, 101_043_497);
    }

    /// A 2% annual bond maturing 5 September 2028, settled 5 March 2026: last coupon 5 Sept
    /// 2025, next 5 Sept 2026 (365 days); 181 days accrued: 2 × 181/365 = 0.9917808; the first
    /// flow is 184/365 = 0.5041096 of a period away, then 2027 and 2028 (three flows). At a real
    /// yield of −25 bp, with v = 0.9975: 2·v^−0.5041096 + 2·v^−1.5041096 + 102·v^−2.5041096 =
    /// 2.0025253 + 2.0075442 + 102.6413554 = 106.6514249 dirty, clean 105.6596440 → 105.660.
    /// Ratio 1.04321: cash price (105.660 + 0.9917808) × 1.04321 = 111.2602043; 7mm settle
    /// 7 × 10⁶ × 111.2602043 = 778,821,430 cents.
    #[test]
    fn golden_cash_with_accrued_and_a_negative_real_yield() {
        let flows = Cashflows::new(&terms(0.02, date(2028, 9, 5)), date(2026, 3, 5)).unwrap();
        assert_eq!(flows.flows.len(), 3);
        assert!((flows.accrued - 2.0 * 181.0 / 365.0).abs() < 1e-12);
        let leg = cash_leg(BondId(0), &flows, Bp8(-200), 1.04321, 7).unwrap();
        assert_eq!(leg.clean, Price(105_660));
        assert_eq!(leg.cash_cents, 778_821_430);
        let dirty = flows.dirty(-0.0025);
        assert!((dirty - 106.651_424_9).abs() < 1e-6);
        // The mark: same arithmetic, unrounded.
        let v = value_eur(&flows, -25.0, 1.04321, 7.0);
        assert!((v - 7.0 * 1e4 * 106.651_424_861_022_1 * 1.04321).abs() < 1e-6);
        assert!((value_eur(&flows, -25.0, 1.04321, -7.0) + v).abs() < 1e-9);
    }

    /// 10⁹mm at a clean of 100 and a ratio of 1 settles 10⁹ × 10⁶ × 100 = 10¹⁷ cents, which
    /// fits an i64; the product of face, clean in thousandths and ratio in 1e-5 (10¹⁹) does not.
    #[test]
    fn golden_cash_of_a_huge_face() {
        let flows = Cashflows::new(&terms(0.0, date(2028, 3, 5)), date(2026, 3, 5)).unwrap();
        // A zero coupon at a zero yield: dirty 100, no accrued.
        let leg = cash_leg(BondId(0), &flows, Bp8(0), 1.0, 1_000_000_000).unwrap();
        assert_eq!(leg.clean, Price(100_000));
        assert_eq!(leg.cash_cents, 100_000_000_000_000_000);
        // 10¹¹mm settles 10¹⁹ cents: beyond an i64, refused.
        assert!(cash_leg(BondId(0), &flows, Bp8(0), 1.0, 100_000_000_000).is_err());
    }

    /// No face pays nothing; a negative face is refused.
    #[test]
    fn nothing_pays_nothing() {
        let flows = Cashflows::new(&terms(0.01, date(2028, 3, 5)), date(2026, 3, 5)).unwrap();
        let leg = cash_leg(BondId(0), &flows, Bp8(400), 1.0, 0).unwrap();
        assert_eq!((leg.face_mm, leg.cash_cents), (0, 0));
        assert!(cash_leg(BondId(0), &flows, Bp8(400), 1.0, -1).is_err());
    }
}
