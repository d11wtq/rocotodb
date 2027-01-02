// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! What the checker refuses, with a code and the span it is about.
//!
//! Every error has a code (§14.3): `name.*` for a name that means
//! nothing, `type.*` for a type that is wrong. The code is the contract,
//! and the message, for people, can change. Each error points at the
//! text it is about, as the parser's do.
//!
//! ```text
//!   let r: relation { a: i32, a: str } = …
//!                             ^ type.duplicate_attribute:
//!                               the attribute `a` appears twice
//! ```

use std::fmt;

use rocoto_ir::Span;
use rocoto_ir::types::{DecimalTypeError, HeadingError, TimePrecisionError};

/// Something the checker refuses, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckError {
    /// What is wrong.
    pub kind: CheckErrorKind,
    /// The text it is about.
    pub span: Span,
}

/// What is wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckErrorKind {
    /// No type has this name.
    UnknownType {
        /// The name, as written.
        name: String,
    },
    /// A type given the wrong arguments, as `i32<3>` or `option`.
    TypeArguments {
        /// The type's name.
        ty: String,
        /// What it takes: "no arguments", or an example.
        takes: &'static str,
    },
    /// A decimal's precision or scale is out of range (§3.1).
    Decimal(DecimalTypeError),
    /// A time type's precision is not 0, 3, 6 or 9 (§3.1).
    TimePrecision(TimePrecisionError),
    /// A heading names an attribute twice, or a type nests too deep or is
    /// too large.
    Heading(HeadingError),
    /// A type is declared twice.
    DuplicateType {
        /// Its name.
        name: String,
    },
    /// Two variants of an enum have one name.
    DuplicateVariant {
        /// The name.
        name: rocoto_ir::Name,
    },
    /// A type whose base holds the type itself, as `type a = a[]`: only
    /// an enum can hold itself (§3.2).
    Cycle {
        /// The type's name.
        name: String,
    },
    /// Shortcut: something the language has, but the checker doesn't
    /// yet, as a function type or a shape spread. It says what.
    NotYet(&'static str),
}

impl CheckError {
    /// The error's code (§14.3).
    ///
    /// ```
    /// use rocoto_check::{CheckError, CheckErrorKind};
    /// use rocoto_ir::Span;
    ///
    /// let kind = CheckErrorKind::UnknownType { name: "qty".into() };
    /// let e = CheckError { kind, span: Span::empty(0) };
    /// assert_eq!(e.code(), "name.unknown");
    /// assert_eq!(e.to_string(), "no type is named `qty`");
    /// ```
    pub fn code(&self) -> &'static str {
        match &self.kind {
            CheckErrorKind::UnknownType { .. } => "name.unknown",
            CheckErrorKind::DuplicateType { .. } => "name.duplicate",
            CheckErrorKind::DuplicateVariant { .. } => "type.duplicate_variant",
            CheckErrorKind::Cycle { .. } => "type.cycle",
            CheckErrorKind::TypeArguments { .. }
            | CheckErrorKind::Decimal(_)
            | CheckErrorKind::TimePrecision(_) => "type.arguments",
            CheckErrorKind::Heading(HeadingError::DuplicateAttribute { .. }) => {
                "type.duplicate_attribute"
            }
            CheckErrorKind::Heading(HeadingError::TooDeep { .. }) => "type.too_deep",
            CheckErrorKind::Heading(HeadingError::TooLarge { .. }) => "type.too_large",
            CheckErrorKind::NotYet(_) => "type.not_yet",
        }
    }
}

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            CheckErrorKind::UnknownType { name } => write!(f, "no type is named `{name}`"),
            CheckErrorKind::DuplicateType { name } => {
                write!(f, "a type named `{name}` is already declared")
            }
            CheckErrorKind::DuplicateVariant { name } => {
                write!(f, "the variant `{name}` appears twice")
            }
            CheckErrorKind::Cycle { name } => write!(
                f,
                "`{name}` holds itself in its base type; only an enum can, \
                 as `type tree = enum {{ leaf(i32), node(tree, tree) }}` does"
            ),
            CheckErrorKind::TypeArguments { ty, takes } => write!(f, "`{ty}` takes {takes}"),
            CheckErrorKind::Decimal(e) => e.fmt(f),
            CheckErrorKind::TimePrecision(e) => e.fmt(f),
            CheckErrorKind::Heading(e) => e.fmt(f),
            CheckErrorKind::NotYet(what) => write!(f, "{what} can't be checked yet"),
        }
    }
}

impl std::error::Error for CheckError {}
