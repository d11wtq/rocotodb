// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Text encodings: `str` and `bytes`, escaped and terminated.
//!
//! Text has no fixed width, so its end must be marked, and the marker
//! must sort below every byte a longer text could have there: "ab" must
//! come before "abc", whatever follows each in a key. The marker is
//! `00 00`. A `00` in the text itself is escaped as `00 FF`, so a `00`
//! followed by anything but `00` or `FF` never occurs:
//!
//! ```text
//!   ""          00 00
//!   "a"         61 00 00
//!   "a\0"       61 00 FF 00 00
//!   "ab"        61 62 00 00
//!
//!   "a" < "a\0" < "ab":   at the second byte, 00 00 < 00 FF < 62
//! ```
//!
//! The escaped byte `00 FF` still sorts below every other byte but `00`,
//! as a plain `00` would, so the order of the texts is kept. A `str` is
//! encoded as its UTF-8 bytes, which sort in code-point order, the order
//! [`rocoto_ir::values::ScalarValue`] uses.

use super::DecodeError;

/// Appends `bytes`, each `00` escaped as `00 FF`, then the end marker
/// `00 00`.
pub fn put(bytes: &[u8], out: &mut Vec<u8>) {
    for &b in bytes {
        out.push(b);
        if b == 0 {
            out.push(0xff);
        }
    }
    out.extend_from_slice(&[0, 0]);
}

/// Reads text up to and including its end marker, undoing the escapes.
pub fn take(input: &mut &[u8]) -> Result<Vec<u8>, DecodeError> {
    let mut out = Vec::new();
    let mut bytes = input.iter();
    loop {
        match bytes.next() {
            None => return Err(DecodeError::UnexpectedEnd),
            Some(0) => match bytes.next() {
                Some(0) => break,
                Some(0xff) => out.push(0),
                Some(&byte) => return Err(DecodeError::BadEscape { byte }),
                None => return Err(DecodeError::UnexpectedEnd),
            },
            Some(&b) => out.push(b),
        }
    }
    *input = bytes.as_slice();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        put(bytes, &mut out);
        out
    }

    #[test]
    fn zeros_are_escaped_and_the_end_is_marked() {
        assert_eq!(enc(b""), [0, 0]);
        assert_eq!(enc(b"a\0"), [0x61, 0, 0xff, 0, 0]);
    }

    #[test]
    fn stops_at_the_end_marker_and_leaves_the_rest() {
        let mut input = &[0x61, 0, 0, 0x99][..];
        assert_eq!(take(&mut input), Ok(b"a".to_vec()));
        assert_eq!(input, [0x99]);
    }

    #[test]
    fn refuses_a_bad_escape_or_a_missing_end() {
        assert_eq!(
            take(&mut &[0x61, 0, 0x01][..]),
            Err(DecodeError::BadEscape { byte: 1 })
        );
        assert_eq!(take(&mut &[0x61][..]), Err(DecodeError::UnexpectedEnd));
        assert_eq!(take(&mut &[0x61, 0][..]), Err(DecodeError::UnexpectedEnd));
    }
}
