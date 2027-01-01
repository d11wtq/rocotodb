// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Reserved words (§2, "Keywords").
//!
//! A reserved word starts a statement or an expression, so it can never
//! be a name: `let let = 1` is an error. To use one as a name, quote it:
//! `` `let` ``. Contextual words, such as `key` and `join`, are not
//! here. They are special only where the parser expects them, and lex as
//! names.
//!
//! The list is written once, in the macro call below, and the enum, its
//! text and the lookup from text all come from it, so they can't drift.

/// Defines [`Keyword`] from a list of `Variant = "text"` pairs.
macro_rules! keywords {
    ($($variant:ident = $text:literal,)*) => {
        /// A reserved word.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Keyword {
            $(
                #[doc = concat!("`", $text, "`")]
                $variant,
            )*
        }

        impl Keyword {
            /// Every reserved word, in the order §2 lists them.
            pub const ALL: &[Keyword] = &[$(Keyword::$variant,)*];

            /// The word as it is written.
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Keyword::$variant => $text,)*
                }
            }

            /// The reserved word written `text`, if it is one.
            pub fn from_text(text: &str) -> Option<Keyword> {
                match text {
                    $($text => Some(Keyword::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

keywords! {
    Let = "let",
    Const = "const",
    Fn = "fn",
    If = "if",
    Else = "else",
    Match = "match",
    For = "for",
    While = "while",
    Break = "break",
    Continue = "continue",
    Return = "return",
    Where = "where",
    Is = "is",
    Insert = "insert",
    Update = "update",
    Delete = "delete",
    Drop = "drop",
    Alter = "alter",
    And = "and",
    Or = "or",
    Not = "not",
    Protocol = "protocol",
    Impl = "impl",
    SelfValue = "self",
    Grant = "grant",
    Revoke = "revoke",
    Use = "use",
    Ref = "ref",
    True = "true",
    False = "false",
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_word_is_found_by_its_text() {
        for &k in Keyword::ALL {
            assert_eq!(Keyword::from_text(k.as_str()), Some(k));
        }
    }

    #[test]
    fn contextual_words_are_not_reserved() {
        // §2: these are special in one position only.
        for word in ["key", "join", "transaction", "type", "enum", "with"] {
            assert_eq!(Keyword::from_text(word), None, "{word}");
        }
    }

    #[test]
    fn the_list_is_the_specs() {
        let words: Vec<_> = Keyword::ALL.iter().map(|k| k.as_str()).collect();
        let spec = "let const fn if else match for while break continue return where is \
                    insert update delete drop alter and or not protocol impl self \
                    grant revoke use ref true false";
        assert_eq!(words, spec.split_whitespace().collect::<Vec<_>>());
    }
}
