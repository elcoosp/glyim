//! Integer-to-string conversions (§3.5.22).
//!
//! `format!("{}", x)` and `x.to_string()` on integer primitives route
//! through these free functions. `String` has no inherent `push(char)`;
//! digits are appended with `push_str` on a one-char `&str`.

/// String concatenation seam for `String`/`&str` `+` (desugared in typeck):
/// owned left operand cloned by the caller shape, right borrowed.
fn __glyim_str_concat(mut s: String, suffix: &str) -> String {
    s.push_str(suffix);
    s
}

/// HTML text escaper for GSX SSR holes (G6): `&`, `<`, `>` become entity
/// references; every other byte passes through (byte-wise, so multi-byte
/// UTF-8 sequences survive intact). Built as a byte vector (per-byte
/// `&str` slicing is avoided) and converted with `String::from_utf8`.
fn __glyim_escape_html_text(s: &str) -> String {
    let mut out: Vec<u8> = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == 38 {
            out.push(38); out.push(97); out.push(109); out.push(112); out.push(59);
        } else if c == 60 {
            out.push(38); out.push(108); out.push(116); out.push(59);
        } else if c == 62 {
            out.push(38); out.push(103); out.push(116); out.push(59);
        } else {
            out.push(c);
        }
        i = i + 1;
    }
    String::from_utf8(out).unwrap_or_default()
}

/// HTML attribute-value escaper for GSX SSR attr holes (G6): like the
/// text escaper, plus `"` -> `&quot;` and `'` -> `&#39;` so the value
/// cannot break out of its double-quoted attribute.
fn __glyim_escape_html_attr(s: &str) -> String {
    let mut out: Vec<u8> = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == 38 {
            out.push(38); out.push(97); out.push(109); out.push(112); out.push(59);
        } else if c == 60 {
            out.push(38); out.push(108); out.push(116); out.push(59);
        } else if c == 62 {
            out.push(38); out.push(103); out.push(116); out.push(59);
        } else if c == 34 {
            out.push(38); out.push(113); out.push(117); out.push(111); out.push(116); out.push(59);
        } else if c == 39 {
            out.push(38); out.push(35); out.push(51); out.push(57); out.push(59);
        } else {
            out.push(c);
        }
        i = i + 1;
    }
    String::from_utf8(out).unwrap_or_default()
}

/// URL escaper for GSX SSR url-attr holes (G6): mirrors
/// `glyim_gsx::emit::escape_url` — `[A-Za-z0-9\-_.~/]` pass through,
/// every other byte percent-encodes as uppercase `%XX`.
fn __glyim_escape_html_url(s: &str) -> String {
    let mut out: Vec<u8> = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let keep = (c >= 97 && c <= 122) || (c >= 65 && c <= 90) || (c >= 48 && c <= 57)
            || c == 45 || c == 95 || c == 46 || c == 126 || c == 47;
        if keep {
            out.push(c);
        } else {
            out.push(37);
            let hi = c / 16;
            let lo = c % 16;
            if hi < 10 { out.push(48 + hi); } else { out.push(55 + hi); }
            if lo < 10 { out.push(48 + lo); } else { out.push(55 + lo); }
        }
        i = i + 1;
    }
    String::from_utf8(out).unwrap_or_default()
}

/// Formats a signed 32-bit integer in base 10.
///
/// ```glyim
/// assert_eq!(i32_to_string(-42), "-42");
/// ```
fn i32_to_string(n: i32) -> String {
    let mut s = String::new();
    if n == 0 { s.push_str("0"); return s; }
    if n == -2147483648 { s.push_str("-2147483648"); return s; }
    let mut neg = false;
    let mut v = n;
    if v < 0 { neg = true; v = -v; }
    let mut digits: Vec<u8> = Vec::new();
    while v > 0 {
        digits.push((v % 10) as u8);
        v = v / 10;
    }
    if neg { s.push_str("-"); }
    let mut i = digits.len();
    while i > 0 {
        i = i - 1;
        let d = digits[i];
        match d {
            0 => s.push_str("0"), 1 => s.push_str("1"),
            2 => s.push_str("2"), 3 => s.push_str("3"),
            4 => s.push_str("4"), 5 => s.push_str("5"),
            6 => s.push_str("6"), 7 => s.push_str("7"),
            8 => s.push_str("8"), _ => s.push_str("9"),
        }
    }
    s
}

/// Formats an unsigned 32-bit integer in base 10.
///
/// ```glyim
/// assert_eq!(u32_to_string(42), "42");
/// ```
fn u32_to_string(n: u32) -> String {
    let mut s = String::new();
    if n == 0 { s.push_str("0"); return s; }
    let mut v = n;
    let mut digits: Vec<u8> = Vec::new();
    while v > 0 {
        digits.push((v % 10) as u8);
        v = v / 10;
    }
    let mut i = digits.len();
    while i > 0 {
        i = i - 1;
        let d = digits[i];
        match d {
            0 => s.push_str("0"), 1 => s.push_str("1"),
            2 => s.push_str("2"), 3 => s.push_str("3"),
            4 => s.push_str("4"), 5 => s.push_str("5"),
            6 => s.push_str("6"), 7 => s.push_str("7"),
            8 => s.push_str("8"), _ => s.push_str("9"),
        }
    }
    s
}

/// Formats an unsigned 16-bit integer in base 10.
///
/// Widens through `u32` since `u16` has no dedicated intrinsic.
fn u16_to_string(n: u16) -> String {
    // `u16` has no dedicated intrinsic; widen through the supported `u32`
    // conversion (same digits).
    u32_to_string(n as u32)
}

/// Formats a signed 64-bit integer in base 10.
///
/// ```glyim
/// assert_eq!(i64_to_string(-9_000_000_000), "-9000000000");
/// ```
fn i64_to_string(n: i64) -> String {
    let mut s = String::new();
    if n == 0 { s.push_str("0"); return s; }
    if n == -9223372036854775808 { s.push_str("-9223372036854775808"); return s; }
    let mut neg = false;
    let mut v = n;
    if v < 0 { neg = true; v = -v; }
    let mut digits: Vec<u8> = Vec::new();
    while v > 0 {
        digits.push((v % 10) as u8);
        v = v / 10;
    }
    if neg { s.push_str("-"); }
    let mut i = digits.len();
    while i > 0 {
        i = i - 1;
        let d = digits[i];
        match d {
            0 => s.push_str("0"), 1 => s.push_str("1"),
            2 => s.push_str("2"), 3 => s.push_str("3"),
            4 => s.push_str("4"), 5 => s.push_str("5"),
            6 => s.push_str("6"), 7 => s.push_str("7"),
            8 => s.push_str("8"), _ => s.push_str("9"),
        }
    }
    s
}

/// Formats an unsigned 64-bit integer in base 10.
///
/// ```glyim
/// assert_eq!(u64_to_string(9_000_000_000), "9000000000");
/// ```
fn u64_to_string(n: u64) -> String {
    let mut s = String::new();
    if n == 0 { s.push_str("0"); return s; }
    let mut v = n;
    let mut digits: Vec<u8> = Vec::new();
    while v > 0 {
        digits.push((v % 10) as u8);
        v = v / 10;
    }
    let mut i = digits.len();
    while i > 0 {
        i = i - 1;
        let d = digits[i];
        match d {
            0 => s.push_str("0"), 1 => s.push_str("1"),
            2 => s.push_str("2"), 3 => s.push_str("3"),
            4 => s.push_str("4"), 5 => s.push_str("5"),
            6 => s.push_str("6"), 7 => s.push_str("7"),
            8 => s.push_str("8"), _ => s.push_str("9"),
        }
    }
    s
}

/// Formats an unsigned 128-bit integer in base 10.
///
/// ```glyim
/// assert_eq!(u128_to_string(340282366920938463463374607431768211455), "340282366920938463463374607431768211455");
/// ```
fn u128_to_string(n: u128) -> String {
    let mut s = String::new();
    if n == 0 { s.push_str("0"); return s; }
    let mut v = n;
    let mut digits: Vec<u8> = Vec::new();
    while v > 0 {
        digits.push((v % 10) as u8);
        v = v / 10;
    }
    let mut i = digits.len();
    while i > 0 {
        i = i - 1;
        let d = digits[i];
        match d {
            0 => s.push_str("0"), 1 => s.push_str("1"),
            2 => s.push_str("2"), 3 => s.push_str("3"),
            4 => s.push_str("4"), 5 => s.push_str("5"),
            6 => s.push_str("6"), 7 => s.push_str("7"),
            8 => s.push_str("8"), _ => s.push_str("9"),
        }
    }
    s
}

/// Formats a signed 128-bit integer in base 10.
///
/// The magnitude is computed through `u128`, so `i128::MIN` needs no
/// special case.
fn i128_to_string(n: i128) -> String {
    // Magnitude via u128 (`0 - bits` wraps to the absolute value), so
    // i128::MIN needs no special case literal.
    let mut s = String::new();
    if n == 0 { s.push_str("0"); return s; }
    let neg = n < 0;
    let mut v: u128 = if neg { 0u128 - (n as u128) } else { n as u128 };
    let mut digits: Vec<u8> = Vec::new();
    while v > 0 {
        digits.push((v % 10) as u8);
        v = v / 10;
    }
    if neg { s.push_str("-"); }
    let mut i = digits.len();
    while i > 0 {
        i = i - 1;
        let d = digits[i];
        match d {
            0 => s.push_str("0"), 1 => s.push_str("1"),
            2 => s.push_str("2"), 3 => s.push_str("3"),
            4 => s.push_str("4"), 5 => s.push_str("5"),
            6 => s.push_str("6"), 7 => s.push_str("7"),
            8 => s.push_str("8"), _ => s.push_str("9"),
        }
    }
    s
}
