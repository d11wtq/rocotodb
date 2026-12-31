// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The bidi controls, which comments and strings refuse (§2, "Quoted
//! names").
//!
//! These nine characters reorder the text around them when it is shown,
//! so code can display one way and run another. That is the Trojan
//! Source attack (CVE-2021-42574): a comment that seems to end a line,
//! or a string that seems to close, hiding code a reviewer never sees.
//! Stored views and functions run with their owner's rights (§12.2), and
//! are reviewed as text, so their text must read as it runs.
//!
//! ```text
//!   U+202A  LEFT-TO-RIGHT EMBEDDING    U+2066  LEFT-TO-RIGHT ISOLATE
//!   U+202B  RIGHT-TO-LEFT EMBEDDING    U+2067  RIGHT-TO-LEFT ISOLATE
//!   U+202C  POP DIRECTIONAL FORMATTING U+2068  FIRST STRONG ISOLATE
//!   U+202D  LEFT-TO-RIGHT OVERRIDE     U+2069  POP DIRECTIONAL ISOLATE
//!   U+202E  RIGHT-TO-LEFT OVERRIDE
//! ```
//!
//! They are the ones rustc refuses. Right-to-left text still works: a
//! string can hold them written as escapes, `"\u{202E}"`, which show as
//! what they are. Elsewhere outside strings every character is ASCII or
//! in a quoted name, which refuses them as format characters, so nothing
//! else needs this check.

/// Whether `c` is a bidi control.
pub fn is_control(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// The first bidi control in `text`, and its offset there.
pub(super) fn find(text: &str) -> Option<(usize, char)> {
    text.char_indices().find(|&(_, c)| is_control(c))
}

/// Whether a bidi control begins at byte `at` of `b`. In UTF-8 each is
/// `E2 80 AA` to `E2 80 AE`, or `E2 81 A6` to `E2 81 A9`.
pub(super) fn starts_at(b: &[u8], at: usize) -> bool {
    matches!(
        b.get(at..at + 3),
        Some([0xE2, 0x80, 0xAA..=0xAE] | [0xE2, 0x81, 0xA6..=0xA9])
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nine_controls_and_no_others() {
        let controls: Vec<char> = ('\0'..=char::MAX).filter(|&c| is_control(c)).collect();
        assert_eq!(controls.len(), 9);
        for c in ['\u{200E}', '\u{200F}', '\u{061C}', '\u{2029}', 'a'] {
            assert!(!is_control(c), "{c:?}");
        }
    }

    #[test]
    fn the_byte_check_agrees_with_the_char_check() {
        for c in '\u{2000}'..='\u{20FF}' {
            let text = c.to_string();
            assert_eq!(starts_at(text.as_bytes(), 0), is_control(c), "{c:?}");
        }
        assert!(!starts_at(&[0xE2, 0x80], 0));
    }

    #[test]
    fn find_gives_the_first() {
        assert_eq!(find("ab\u{202E}c\u{2066}"), Some((2, '\u{202E}')));
        assert_eq!(find("plain"), None);
    }
}
