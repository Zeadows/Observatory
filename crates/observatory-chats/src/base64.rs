//! Standard base64 (RFC 4648, `+` and `/`, `=` padding) with std alone.
//!
//! Attachments travel from the page as base64 text (LOCAL's `POST /api/uploads {name, data}`)
//! and images go to Ollama as base64 in `images`. Decoding follows LOCAL: the text must match
//! `^[A-Za-z0-9+/]*={0,2}$` ([`is_base64_text`]), then it is read as Node's
//! `Buffer.from(text, 'base64')` reads it, which also accepts missing padding and ignores a
//! final lone character.

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `bytes` as base64 with padding, as Node's `buf.toString('base64')` writes it.
pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
        let sextet = |shift: u32| char::from(ALPHABET[(n >> shift & 63) as usize]);
        out.push(sextet(18));
        out.push(sextet(12));
        out.push(if chunk.len() > 1 { sextet(6) } else { '=' });
        out.push(if chunk.len() > 2 { sextet(0) } else { '=' });
    }
    out
}

/// LOCAL's check on uploaded data: `^[A-Za-z0-9+/]*={0,2}$`.
pub fn is_base64_text(text: &str) -> bool {
    let body = text.trim_end_matches('=');
    text.len() - body.len() <= 2
        && body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
}

fn value(b: u8) -> Option<u32> {
    Some(match b {
        b'A'..=b'Z' => b - b'A',
        b'a'..=b'z' => b - b'a' + 26,
        b'0'..=b'9' => b - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => return None,
    } as u32)
}

/// How many bytes [`decode`] will return for `text` (already checked by [`is_base64_text`]),
/// without decoding it. Lets a caller refuse an over-large file before allocating it.
pub fn decoded_len(text: &str) -> usize {
    let body = text.trim_end_matches('=').len();
    body / 4 * 3 + [0, 0, 1, 2][body % 4]
}

/// The bytes in `text`, or `None` if it is not base64 text ([`is_base64_text`]).
pub fn decode(text: &str) -> Option<Vec<u8>> {
    if !is_base64_text(text) {
        return None;
    }
    let body = text.trim_end_matches('=').as_bytes();
    let mut out = Vec::with_capacity(decoded_len(text));
    for chunk in body.chunks(4) {
        let mut n = 0u32;
        for (i, &b) in chunk.iter().enumerate() {
            n |= value(b)? << (18 - 6 * i);
        }
        // A lone final character holds fewer than 8 bits: Node drops it.
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..chunk.len().saturating_sub(1)]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc_4648_vectors() {
        for (plain, coded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(encode(plain.as_bytes()), coded);
            assert_eq!(decode(coded).unwrap(), plain.as_bytes());
            assert_eq!(decoded_len(coded), plain.len());
        }
    }

    #[test]
    fn round_trip_every_byte_and_length() {
        let all: Vec<u8> = (0..=255u8).cycle().take(1027).collect();
        for len in 0..all.len() {
            let coded = encode(&all[..len]);
            assert!(is_base64_text(&coded));
            assert_eq!(decoded_len(&coded), len);
            assert_eq!(decode(&coded).unwrap(), &all[..len], "length {len}");
        }
        assert_eq!(encode(&[0xfb, 0xff, 0xbf]), "+/+/");
    }

    #[test]
    fn reads_like_node_buffer_from() {
        // Missing padding is fine; a lone last character is dropped.
        assert_eq!(decode("Zm9vYg").unwrap(), b"foob");
        assert_eq!(decode("Zm9vY").unwrap(), b"foo");
        // LOCAL's pattern refuses anything else.
        for bad in ["Zm9v\n", "Zm 9v", "Zm9v===", "Zm-_", "=Zm9v", "Zm=9v"] {
            assert!(!is_base64_text(bad), "{bad:?}");
            assert_eq!(decode(bad), None, "{bad:?}");
        }
    }
}
