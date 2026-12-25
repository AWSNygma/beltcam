//! Number formatting that matches GORDIX Studio's JavaScript, so text the user sees (and the
//! adjusted G-code) reads the same as before.

/// JavaScript `x.toFixed(d)`: rounds the exact binary value half away from zero (ties go to
/// the larger magnitude), unlike Rust's `{:.d}`, which rounds exact ties to even.
pub fn js_to_fixed(x: f64, d: usize) -> String {
    if !x.is_finite() {
        return if x.is_nan() {
            "NaN".into()
        } else if x > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    let d = d.min(20);
    // Enough digits to see whether the value is an exact tie at position d + 1.
    let exact = format!("{:.*}", d + 30, x.abs());
    let (int_part, frac_part) = match exact.split_once('.') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (exact.clone(), String::new()),
    };
    let mut digits: Vec<u8> = int_part.bytes().chain(frac_part.bytes().take(d)).map(|c| c - b'0').collect();
    let rest = frac_part.as_bytes().get(d..).unwrap_or(&[]);
    let round_up = rest.first().is_some_and(|&c| c >= b'5');
    if round_up {
        let mut k = digits.len();
        loop {
            if k == 0 {
                digits.insert(0, 1);
                break;
            }
            k -= 1;
            if digits[k] == 9 {
                digits[k] = 0;
            } else {
                digits[k] += 1;
                break;
            }
        }
    }
    let int_len = digits.len() - d;
    let mut s = String::new();
    let all_zero = digits.iter().all(|&c| c == 0);
    if x < 0.0 && !all_zero {
        s.push('-');
    }
    for (k, c) in digits.iter().enumerate() {
        if k == int_len {
            s.push('.');
        }
        s.push((b'0' + c) as char);
    }
    if int_len == 0 {
        s.insert(if s.starts_with('-') { 1 } else { 0 }, '0');
    }
    s
}

/// JavaScript `String(n)` for the numbers beltcam shows (shortest round-trip form, `-0` as `0`).
pub fn js_num(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    if !x.is_finite() {
        return js_to_fixed(x, 0);
    }
    format!("{x}")
}

/// GORDIX Studio's `formatNum(v, d)`: round to `d` decimals, then drop trailing zeros
/// (`parseFloat(v.toFixed(d)).toString()`), with `-0` written as `0`.
pub fn format_num(x: f64, d: usize) -> String {
    if !x.is_finite() {
        return "0".into();
    }
    let s = js_to_fixed(x, d);
    match s.parse::<f64>() {
        Ok(v) => js_num(v),
        Err(_) => "0".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_fixed_like_js() {
        assert_eq!(js_to_fixed(0.25, 1), "0.3");
        assert_eq!(js_to_fixed(0.35, 1), "0.3"); // 0.35 is 0.34999.. in binary
        assert_eq!(js_to_fixed(2.5, 0), "3");
        assert_eq!(js_to_fixed(-2.5, 0), "-3");
        assert_eq!(js_to_fixed(-0.0001, 2), "0.00"); // JS gives "-0.00"; we never show -0
        assert_eq!(js_to_fixed(3.0, 4), "3.0000");
        assert_eq!(js_to_fixed(9.99, 1), "10.0");
        assert_eq!(js_to_fixed(0.05, 1), "0.1");
        assert_eq!(js_to_fixed(1234.5678, 2), "1234.57");
        assert_eq!(js_to_fixed(0.004, 2), "0.00");
    }

    #[test]
    fn format_num_trims() {
        assert_eq!(format_num(3.175_000_000_1, 4), "3.175");
        assert_eq!(format_num(-0.00001, 4), "0");
        assert_eq!(format_num(1000.0, 2), "1000");
        assert_eq!(format_num(0.1 + 0.2, 4), "0.3");
        assert_eq!(format_num(-60.0, 4), "-60");
        assert_eq!(format_num(f64::NAN, 4), "0");
    }
}
