// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Operators and punctuation.
//!
//! Several of these begin with another: `.` begins `..`, which begins
//! `..<` and `...`. The lexer takes the longest that fits (§3.7), so the
//! list is kept longest first and the first match wins:
//!
//! ```text
//!   input     tries, in order              takes
//!   ...s      ...  ✓                       ...
//!   ..<n      ...  ✗   ..<  ✓              ..<
//!   ..n       ...  ✗   ..<  ✗   ..  ✓      ..
//!   a!=b      !=   ✓                       !=   (not `!` then `=`)
//! ```
//!
//! Each symbol's meaning is the parser's: `|` is union and also opens a
//! closure, `-` subtracts and, before a literal, negates (§2).
//!
//! There is no `%`, no `~` alone, no `#` outside strings, no `@`, and
//! users can't define symbols (§10, "No user-defined operator symbols"),
//! so anything else is an error.

/// Defines [`Punct`] from a list of `Variant = "text"` pairs, longest
/// first.
macro_rules! puncts {
    ($($variant:ident = $text:literal,)*) => {
        /// An operator or punctuation symbol.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Punct {
            $(
                #[doc = concat!("`", $text, "`")]
                $variant,
            )*
        }

        impl Punct {
            /// Every symbol, longest first.
            pub const ALL: &[Punct] = &[$(Punct::$variant,)*];

            /// The symbol as it is written.
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Punct::$variant => $text,)*
                }
            }
        }
    };
}

puncts! {
    Ellipsis = "...",
    DotDotLt = "..<",
    DotDot = "..",
    PathSep = "::",
    Arrow = "->",
    FatArrow = "=>",
    Ne = "!=",
    Le = "<=",
    Ge = ">=",
    Assign = ":=",
    Matching = "=~",
    NotMatching = "!~",
    Coalesce = "??",
    LBrace = "{",
    RBrace = "}",
    LParen = "(",
    RParen = ")",
    LBracket = "[",
    RBracket = "]",
    Comma = ",",
    Semi = ";",
    Colon = ":",
    Dot = ".",
    Eq = "=",
    Lt = "<",
    Gt = ">",
    Plus = "+",
    Minus = "-",
    Star = "*",
    Slash = "/",
    Caret = "^",
    Amp = "&",
    Pipe = "|",
    Question = "?",
    Bang = "!",
    At = "@",
}

/// The longest symbol `rest` starts with, if any.
pub(super) fn scan(rest: &[u8]) -> Option<Punct> {
    Punct::ALL
        .iter()
        .copied()
        .find(|p| rest.starts_with(p.as_str().as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_longest_first() {
        let lens: Vec<_> = Punct::ALL.iter().map(|p| p.as_str().len()).collect();
        assert!(lens.is_sorted_by(|a, b| a >= b), "{lens:?}");
    }

    #[test]
    fn each_symbol_is_found_by_its_text() {
        for &p in Punct::ALL {
            assert_eq!(scan(p.as_str().as_bytes()), Some(p));
        }
    }

    #[test]
    fn the_longest_match_wins() {
        // §3.7: the lexer tells `..` and `..<` from `...`.
        assert_eq!(scan(b"...s"), Some(Punct::Ellipsis));
        assert_eq!(scan(b"..<n"), Some(Punct::DotDotLt));
        assert_eq!(scan(b"..n"), Some(Punct::DotDot));
        assert_eq!(scan(b"!=b"), Some(Punct::Ne));
        assert_eq!(scan(b"!(x)"), Some(Punct::Bang));
    }

    #[test]
    fn other_symbols_are_not_tokens() {
        for s in ["%", "~", "#", "`", "\\"] {
            assert_eq!(scan(s.as_bytes()), None, "{s}");
        }
    }
}
