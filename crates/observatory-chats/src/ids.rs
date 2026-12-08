//! Ids, timestamps and the bits of JavaScript string behaviour the format depends on.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// 64 unpredictable bits from std alone: a freshly keyed SipHash (std seeds its keys from the
/// operating system) over the time, a process-wide counter, the process id and the thread.
pub(crate) fn random_u64() -> u64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut h = RandomState::new().build_hasher();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    h.write_u128(nanos);
    h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    h.write_u32(std::process::id());
    std::thread::current().id().hash(&mut h);
    h.finish()
}

/// A new chat id: 24 lowercase hex characters, like LOCAL's `crypto.randomBytes(12)`.
pub fn new_chat_id() -> String {
    format!("{:016x}{:08x}", random_u64(), random_u64() as u32)
}

/// A new message id: 16 lowercase hex characters, like LOCAL's `crypto.randomBytes(8)`.
pub fn new_message_id() -> String {
    format!("{:016x}", random_u64())
}

fn is_hex_id(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether `s` is a chat id (`^[a-f0-9]{24}$`). Only such ids ever become file names.
pub fn is_valid_chat_id(s: &str) -> bool {
    is_hex_id(s, 24)
}

/// Whether `s` has the shape of a message id LOCAL generates (16 lowercase hex characters).
pub fn is_valid_message_id(s: &str) -> bool {
    is_hex_id(s, 16)
}

/// The current time as JavaScript's `new Date().toISOString()` writes it:
/// `2026-12-09T14:03:07.250Z` (UTC, milliseconds).
pub fn now_iso() -> String {
    iso_timestamp(SystemTime::now())
}

/// `time` in the `toISOString()` format. Times before 1970 are written as 1970.
pub fn iso_timestamp(time: SystemTime) -> String {
    let ms = time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let secs = (ms / 1000) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        ms % 1000
    )
}

/// Milliseconds since 1970 for a `toISOString()` time (`2026-12-09T14:03:07.250Z`; the
/// fraction may be missing). `None` for anything else, as `Date.parse` gives `NaN`.
pub fn parse_iso_ms(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    let num = |from: usize, len: usize| -> Option<i64> {
        let part = text.get(from..from + len)?;
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' {
        return None;
    }
    if b[16] != b':' || b.last() != Some(&b'Z') {
        return None;
    }
    let (y, mo, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (h, mi, s) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    let ms = match &text[19..text.len() - 1] {
        "" => 0,
        frac if frac.len() == 4 && frac.starts_with('.') => num(20, 3)?,
        _ => return None,
    };
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 59 {
        return None;
    }
    let days = days_from_civil(y, mo as u32, d as u32);
    Some(((days * 24 + h) * 60 + mi) * 60_000 + s * 1000 + ms)
}

/// A calendar date to days since 1970-01-01 (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = i64::from((m + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Days since 1970-01-01 to a calendar date (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// The characters JavaScript's `\s` and `String.prototype.trim` treat as white space.
pub(crate) fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// JavaScript's `s.trim()`.
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// JavaScript's `s.replace(/\s+/g, ' ')`.
pub(crate) fn js_collapse_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_space = false;
    for c in s.chars() {
        if is_js_space(c) {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

/// A chat title made from the first message, as LOCAL's `defaultTitle` does: one line,
/// at most 60 characters (57 and `...` when cut), or `New chat` when there is no text.
/// Lengths are counted in UTF-16 units, as JavaScript counts them.
pub fn default_title(text: &str) -> String {
    let one_line = js_collapse_spaces(text);
    let one_line = js_trim(&one_line);
    if one_line.is_empty() {
        return "New chat".to_owned();
    }
    let units: Vec<u16> = one_line.encode_utf16().collect();
    if units.len() > 60 {
        format!("{}...", String::from_utf16_lossy(&units[..57]))
    } else {
        one_line.to_owned()
    }
}
