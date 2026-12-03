//! Brand colour checks: WCAG 2.2 contrast between a brand colour and the
//! surfaces it is drawn on, and the text colour that goes on top of it.

/// Minimum contrast for normal-size text (WCAG 2.2 AA, 1.4.3).
pub const MIN_CONTRAST: f64 = 4.5;

/// The page and card backgrounds of each theme (`packages/ui/src/theme.css`).
pub const LIGHT_SURFACES: [&str; 2] = ["#ffffff", "#f7f8fa"];
pub const DARK_SURFACES: [&str; 2] = ["#171b23", "#0f1218"];
/// Text colours for buttons filled with the brand colour.
pub const TEXT_ON_BRAND: [&str; 2] = ["#ffffff", "#0b1020"];

/// Parses `#rrggbb` (any letter case). Short forms and names are refused so
/// the value can go into CSS as is.
#[must_use]
pub fn parse_hex(value: &str) -> Option<[u8; 3]> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// `#rrggbb` in lower case.
#[must_use]
pub fn normalize(value: &str) -> Option<String> {
    parse_hex(value).map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}"))
}

fn channel(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG relative luminance.
#[must_use]
pub fn luminance([r, g, b]: [u8; 3]) -> f64 {
    0.0722f64.mul_add(
        channel(b),
        0.2126f64.mul_add(channel(r), 0.7152 * channel(g)),
    )
}

/// WCAG contrast ratio, 1 to 21.
#[must_use]
pub fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Why a brand colour can't be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrandColorError {
    /// Not `#rrggbb`.
    Invalid,
    /// Links or button text in this colour would be hard to read.
    LowContrast,
}

/// Checks a brand colour for one theme and returns the text colour for
/// buttons filled with it.
///
/// # Errors
/// `Invalid` or `LowContrast`.
pub fn check_brand(value: &str, surfaces: &[&str]) -> Result<&'static str, BrandColorError> {
    let color = parse_hex(value).ok_or(BrandColorError::Invalid)?;
    let readable_on_surfaces = surfaces
        .iter()
        .filter_map(|s| parse_hex(s))
        .all(|s| contrast(color, s) >= MIN_CONTRAST);
    if !readable_on_surfaces {
        return Err(BrandColorError::LowContrast);
    }
    TEXT_ON_BRAND
        .iter()
        .copied()
        .filter_map(|t| parse_hex(t).map(|rgb| (t, contrast(color, rgb))))
        .filter(|(_, c)| *c >= MIN_CONTRAST)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(t, _)| t)
        .ok_or(BrandColorError::LowContrast)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_six_digit_hex() {
        assert_eq!(parse_hex("#1F5fd1"), Some([0x1f, 0x5f, 0xd1]));
        assert_eq!(normalize("#1F5FD1").as_deref(), Some("#1f5fd1"));
        for bad in ["1f5fd1", "#fff", "#1f5fd1;", "red", "#gggggg", ""] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
    }

    #[test]
    fn contrast_matches_known_values() {
        let white = [255, 255, 255];
        let black = [0, 0, 0];
        assert!((contrast(white, black) - 21.0).abs() < 1e-9);
        assert!((contrast(white, white) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn todays_colours_pass_and_pale_or_dark_ones_do_not() {
        assert_eq!(check_brand("#1f5fd1", &LIGHT_SURFACES), Ok("#ffffff"));
        assert_eq!(check_brand("#7aa7ff", &DARK_SURFACES), Ok("#0b1020"));
        assert_eq!(
            check_brand("#ffd400", &LIGHT_SURFACES),
            Err(BrandColorError::LowContrast)
        );
        assert_eq!(
            check_brand("#1f2a44", &DARK_SURFACES),
            Err(BrandColorError::LowContrast)
        );
        assert_eq!(
            check_brand("blue", &LIGHT_SURFACES),
            Err(BrandColorError::Invalid)
        );
    }
}
