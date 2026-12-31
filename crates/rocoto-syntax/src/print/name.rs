// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Names: bare where they can be, quoted where they must be (§2).
//!
//! ```text
//!   email        email
//!   empty?       empty?          the parser joins the `?` back on
//!   where        `where`         a reserved word
//!   Temp (°C)    `Temp (°C)`
//!   a`b          `a\`b`          a backtick, and a backslash, are escaped
//! ```

use std::fmt::{self, Write};

use rocoto_ir::Name;

use crate::lexer::is_bare;

/// Writes `name` as a name is written in code.
pub fn name(out: &mut impl Write, name: &Name) -> fmt::Result {
    let text = name.as_str();
    if is_bare(text) {
        return out.write_str(text);
    }
    quoted(out, name)
}

/// Writes `name` quoted, as a contextual word must be where it would
/// otherwise begin a form: `` `tuple` { a } `` (§6.3).
pub fn quoted(out: &mut impl Write, name: &Name) -> fmt::Result {
    let text = name.as_str();
    out.write_char('`')?;
    for c in text.chars() {
        if matches!(c, '`' | '\\') {
            out.write_char('\\')?;
        }
        out.write_char(c)?;
    }
    out.write_char('`')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn printed(text: &str) -> String {
        let mut out = String::new();
        name(&mut out, &Name::new(text)).unwrap();
        out
    }

    #[test]
    fn a_name_is_quoted_only_where_it_must_be() {
        for (text, written) in [
            ("email", "email"),
            ("save!", "save!"),
            ("where", "`where`"),
            ("where?", "`where?`"),
            ("_", "`_`"),
            ("9lives", "`9lives`"),
            ("ready??", "`ready??`"),
            ("Temp (°C)", "`Temp (°C)`"),
            ("a`b\\c", "`a\\`b\\\\c`"),
        ] {
            assert_eq!(printed(text), written, "{text}");
        }
    }
}
