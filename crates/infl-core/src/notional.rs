//! Notional parsing in desk shorthand.

/// Parses a EUR notional: `25mm` / `25m` (millions), `1.5bn` / `1.5b` (billions),
/// or a plain integer amount in EUR. Returns whole euros.
pub fn parse_notional_eur(s: &str) -> Option<i64> {
    let s = s.trim().to_ascii_lowercase();
    let (num, mult) = if let Some(n) = s.strip_suffix("mm").or_else(|| s.strip_suffix('m')) {
        (n, 1_000_000.0)
    } else if let Some(n) = s.strip_suffix("bn").or_else(|| s.strip_suffix('b')) {
        (n, 1_000_000_000.0)
    } else {
        return s.parse::<i64>().ok().filter(|v| *v > 0);
    };
    let v: f64 = num.parse().ok()?;
    let eur = (v * mult).round();
    // A float cast is cut to the range of the integer.
    (1.0..i64::MAX as f64).contains(&eur).then_some(eur as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_notionals() {
        assert_eq!(parse_notional_eur("25mm"), Some(25_000_000));
        assert_eq!(parse_notional_eur("25m"), Some(25_000_000));
        assert_eq!(parse_notional_eur("2.5mm"), Some(2_500_000));
        assert_eq!(parse_notional_eur("1.5bn"), Some(1_500_000_000));
        assert_eq!(parse_notional_eur("10000000"), Some(10_000_000));
        assert_eq!(parse_notional_eur("-5mm"), None);
        assert_eq!(parse_notional_eur("abc"), None);
    }

    #[test]
    fn a_notional_that_is_no_whole_number_of_eur_there_is_is_refused() {
        // 1e23 EUR would be cut to the largest i64, and 0.1 EUR to nothing.
        assert_eq!(parse_notional_eur("99999999999999bn"), None);
        assert_eq!(parse_notional_eur("9300000000bn"), None);
        assert_eq!(parse_notional_eur("9223372036854775808"), None);
        assert_eq!(parse_notional_eur("0.0000001mm"), None);
        assert_eq!(parse_notional_eur("nanmm"), None);
    }
}
