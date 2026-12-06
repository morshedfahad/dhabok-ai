//! Prices as exact decimals: text like `"499.00"` to minor units and back.

/// Minor units (two decimals) of a price written as `123` or `123.4` or
/// `123.45`, up to 9,999,999.99. `None` for anything else, zero included.
#[must_use]
pub fn to_minor(price: &str) -> Option<i64> {
    let (int, frac) = price.trim().split_once('.').unwrap_or((price.trim(), ""));
    if int.is_empty()
        || int.len() > 7
        || frac.len() > 2
        || !int.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let whole: i64 = int.parse().ok()?;
    let cents: i64 = format!("{frac:0<2}").parse().ok()?;
    let minor = whole * 100 + cents;
    (minor > 0).then_some(minor)
}

/// `12345` → `"123.45"`.
#[must_use]
pub fn from_minor(minor: i64) -> String {
    format!("{}.{:02}", minor / 100, minor % 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices_convert_exactly() {
        assert_eq!(to_minor("499"), Some(49_900));
        assert_eq!(to_minor("4.5"), Some(450));
        assert_eq!(to_minor(" 0.07 "), Some(7));
        assert_eq!(to_minor("9999999.99"), Some(999_999_999));
        for bad in [
            "", "0", "0.00", "-1", "1.234", "1e3", "12345678", ".5", "1,000",
        ] {
            assert_eq!(to_minor(bad), None, "{bad}");
        }
        assert_eq!(from_minor(49_900), "499.00");
        assert_eq!(from_minor(7), "0.07");
    }
}
