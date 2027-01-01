// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Strings and bytes, written so that they read back as the same value.
//!
//! The AST keeps a literal's value, not its text, so the printer picks
//! one way to write each: never raw, with an escape only where one is
//! needed, or where a character would not show for what it is.
//!
//! ```text
//!   "  \    newline  tab  #{      bidi controls, other controls
//!   \"  \\   \n       \t   \#{     \u{202e}       \u{7}
//! ```
//!
//! Bytes are written as ASCII where they are printable ASCII, and as
//! `\x7f` where they are not.

use std::fmt::{self, Write};

use super::expr::write;
use crate::ast::{Str, StrPart};
use crate::lexer::bidi;

/// Writes the string `s`.
pub fn string(out: &mut impl Write, s: &Str) -> fmt::Result {
    out.write_char('"')?;
    for part in &s.parts {
        match part {
            StrPart::Text(text) => {
                let mut chars = text.chars().peekable();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => out.write_str("\\\"")?,
                        '\\' => out.write_str("\\\\")?,
                        '\n' => out.write_str("\\n")?,
                        '\r' => out.write_str("\\r")?,
                        '\t' => out.write_str("\\t")?,
                        '\0' => out.write_str("\\0")?,
                        // `#{` would begin an interpolation.
                        '#' if chars.peek() == Some(&'{') => out.write_str("\\#")?,
                        c if c.is_control() || bidi::is_control(c) => {
                            write!(out, "\\u{{{:x}}}", u32::from(c))?;
                        }
                        c => out.write_char(c)?,
                    }
                }
            }
            StrPart::Interp(e) => {
                out.write_str("#{")?;
                super::control::in_head(false, || write(out, e))?;
                out.write_char('}')?;
            }
        }
    }
    out.write_char('"')
}

/// Writes the bytes `bytes`.
pub fn bytes(out: &mut impl Write, bytes: &[u8]) -> fmt::Result {
    out.write_str("b\"")?;
    for &b in bytes {
        match b {
            b'"' => out.write_str("\\\"")?,
            b'\\' => out.write_str("\\\\")?,
            b'\n' => out.write_str("\\n")?,
            b'\r' => out.write_str("\\r")?,
            b'\t' => out.write_str("\\t")?,
            b'\0' => out.write_str("\\0")?,
            b' '..=b'~' => out.write_char(char::from(b))?,
            _ => write!(out, "\\x{b:02x}")?,
        }
    }
    out.write_char('"')
}
