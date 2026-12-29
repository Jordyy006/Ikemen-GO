//! Lenient number parsing used by M.U.G.E.N data files.
//!
//! Ported from `atoi`, `atof`, `is_numeric` and `is_int` in `src/common.go`.
//! These are intentionally *not* `str::parse`: the engine accepts trailing
//! garbage ("12abc" is 12) and clamps instead of failing.

use std::fmt::Write as _;

/// `math.MaxInt32`, the value `atoi` returns on positive overflow.
pub const I_MAX: i32 = i32::MAX;
/// `math.MinInt32`, the value `atoi` returns on negative overflow.
pub const I_ERR: i32 = i32::MIN;

/// Reports whether `s` is a valid floating point literal (`IsNumeric`).
pub fn is_numeric(s: &str) -> bool {
    s.trim().parse::<f64>().is_ok()
}

/// Reports whether `s` is a valid base-10 integer literal with an optional sign.
pub fn is_int(s: &str) -> bool {
    let s = s.trim();
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let digits = if bytes[0] == b'+' || bytes[0] == b'-' {
        &bytes[1..]
    } else {
        bytes
    };
    !digits.is_empty() && digits.iter().all(u8::is_ascii_digit)
}

/// Lenient decimal integer parser (`Atoi`).
///
/// Leading whitespace is skipped, an optional sign is honoured, parsing stops at
/// the first non-digit and overflow clamps to [`I_MAX`] / [`I_ERR`].
pub fn atoi(s: &str) -> i32 {
    let s = s.trim();
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return 0;
    }
    let negative = bytes[0] == b'-';
    let digits = if negative || bytes[0] == b'+' {
        &bytes[1..]
    } else {
        bytes
    };
    // The replay-v100 branch clamps both signs at MaxInt32; an overflowing
    // negative literal then returns I_ERR, which is MinInt32.
    let limit: i64 = i64::from(i32::MAX);
    let mut n: i64 = 0;
    for &b in digits {
        if !b.is_ascii_digit() {
            break;
        }
        n = n * 10 + i64::from(b - b'0');
        if n > limit {
            return if negative { I_ERR } else { I_MAX };
        }
    }
    if negative {
        n = -n;
    }
    n as i32
}

/// Lenient float parser (`Atof`).
///
/// Accepts digits, one decimal point and an `e`/`E` exponent. Deliberately
/// keeps the Go implementation's quirks (for example `-1e-3` parses as `-1000`
/// because the exponent sign is read from the original string).
pub fn atof(s: &str) -> f64 {
    let s = s.trim();
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return 0.0;
    }
    let negative = bytes[0] == b'-';
    let a: &[u8] = if negative || bytes[0] == b'+' {
        &bytes[1..]
    } else {
        bytes
    };

    let mut f: f64 = 0.0;
    let mut i: usize = 0;
    let mut p: usize = 0;
    while i < a.len() {
        let c = a[i];
        if c == b'.' {
            if p != 0 {
                break;
            }
            p = i + 1;
            i += 1;
            continue;
        }
        if !c.is_ascii_digit() {
            break;
        }
        f = f * 10.0 + f64::from(c - b'0');
        i += 1;
    }

    let mut e: f64 = 0.0;
    if i + 1 < a.len() && (a[i] == b'e' || a[i] == b'E') {
        let mut j = i + 1;
        if a[j] == b'-' || a[j] == b'+' {
            j += 1;
        }
        while j < a.len() && a[j].is_ascii_digit() {
            e = e * 10.0 + f64::from(a[j] - b'0');
            j += 1;
        }
        if e != 0.0 {
            // Same index arithmetic as the Go source: this reads the byte after
            // 'e' in the *signed* string, not in the sign-stripped slice.
            if bytes[i + 1] == b'-' {
                e = -e;
            }
            if p == 0 {
                p = i;
            }
        }
    }

    if p > 0 {
        let exp = p as i32 - i as i32 + e as i32;
        f *= pow10(exp);
    }
    if negative {
        f = -f;
    }
    f
}

/// Correctly rounded power of ten, matching `math.Pow10`'s table values.
fn pow10(n: i32) -> f64 {
    if n < -323 {
        return 0.0;
    }
    if n > 308 {
        return f64::INFINITY;
    }
    let mut buf = String::new();
    let _ = write!(buf, "1e{n}");
    buf.parse::<f64>().unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atoi_accepts_trailing_garbage() {
        assert_eq!(atoi("12abc"), 12);
        assert_eq!(atoi("  -7,5"), -7);
        assert_eq!(atoi("+3"), 3);
    }

    #[test]
    fn atoi_returns_zero_without_digits() {
        assert_eq!(atoi(""), 0);
        assert_eq!(atoi("abc"), 0);
        assert_eq!(atoi("-"), 0);
    }

    #[test]
    fn atoi_clamps_on_overflow() {
        assert_eq!(atoi("2147483647"), i32::MAX);
        assert_eq!(atoi("99999999999"), I_MAX);
        assert_eq!(atoi("-99999999999"), I_ERR);
        assert_eq!(atoi("-2147483648"), I_ERR);
    }

    #[test]
    fn atof_parses_plain_numbers() {
        assert_eq!(atof("1.5"), 1.5);
        assert_eq!(atof("  -0.25 "), -0.25);
        assert_eq!(atof(".5"), 0.5);
        assert_eq!(atof("2e3"), 2000.0);
        assert_eq!(atof("1.5e-2"), 0.015);
    }

    #[test]
    fn atof_keeps_go_exponent_sign_quirk() {
        assert_eq!(atof("-1e-3"), -1000.0);
        assert_eq!(atof("+1e-3"), 1000.0);
    }

    #[test]
    fn is_numeric_accepts_floats_only() {
        assert!(is_numeric("1.25"));
        assert!(is_numeric(" 2e5 "));
        assert!(!is_numeric("1.2.3"));
        assert!(!is_numeric("abc"));
    }

    #[test]
    fn is_int_checks_digits() {
        assert!(is_int("-12"));
        assert!(is_int("+12"));
        assert!(!is_int("12.0"));
        assert!(!is_int(""));
        assert!(!is_int("-"));
    }
}
