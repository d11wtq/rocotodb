// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! What the checker refuses, with a code and the span it is about.
//!
//! Every error has a code (§14.3), whose first part is its category:
//! `name.*` for a name that means nothing, and `type.*` for anything
//! else that is wrong, a key included. The code is the contract, and the
//! message, for people, can change. Each error points at the
//! text it is about, as the parser's do.
//!
//! ```text
//!   let r: relation { a: i32, a: str } = …
//!                             ^ type.duplicate_attribute:
//!                               the attribute `a` appears twice
//! ```

use std::fmt;

use rocoto_ir::Span;
use rocoto_ir::relvar::RelvarDefErrorKind;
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
    /// A type that holds itself, as `type a = a[]` does: version 1 has
    /// no recursive types (§3.5).
    Cycle {
        /// The type's name.
        name: String,
    },
    /// No relvar has this name.
    UnknownRelvar {
        /// The name, as written.
        name: String,
    },
    /// A relvar is declared twice.
    DuplicateRelvar {
        /// Its name.
        name: String,
    },
    /// A relvar or constant has a constant's name.
    DuplicateConst {
        /// Its name.
        name: String,
    },
    /// A key that can't be one (§9).
    Key(RelvarDefErrorKind),
    /// A relvar with no key declared, whose whole heading, the default
    /// key, holds a relation.
    NeedsKey {
        /// An attribute that holds one.
        name: rocoto_ir::Name,
    },
    /// A name in a namespace, as `app::s`, on an object that isn't stored.
    NotStored,
    /// Keys on a variable that isn't a relation.
    KeysNotRelation,
    /// A foreign key whose attributes hold none of its target's keys, so
    /// they may name more than one of its tuples.
    ForeignNotUnique {
        /// The attributes.
        key: String,
        /// The target.
        target: String,
    },
    /// A foreign key attribute whose type differs in the target.
    ForeignType {
        /// The attribute.
        name: rocoto_ir::Name,
        /// Its type here.
        here: String,
        /// Its type in the target.
        there: String,
        /// The target.
        target: String,
    },
    /// An expression of another type than the one expected.
    Mismatch {
        /// The type expected.
        expected: String,
        /// The type found.
        found: String,
    },
    /// A number literal that the type it takes can't hold, as `300` for
    /// a `u8` (§2).
    LiteralRange {
        /// The literal, as written.
        literal: String,
        /// The type, in backticks, or a description such as "any
        /// decimal type".
        ty: String,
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
            CheckErrorKind::UnknownRelvar { .. } => "name.unknown",
            CheckErrorKind::DuplicateRelvar { .. } => "name.duplicate",
            CheckErrorKind::DuplicateConst { .. } => "name.duplicate",
            CheckErrorKind::Key(k) => match k {
                RelvarDefErrorKind::UnknownAttribute { .. } => "type.key_unknown_attribute",
                RelvarDefErrorKind::DuplicateAttribute { .. } => "type.key_duplicate_attribute",
                RelvarDefErrorKind::RelationInKey { .. } => "type.key_relation",
                RelvarDefErrorKind::DuplicateKey => "type.key_duplicate",
                RelvarDefErrorKind::Reducible { .. } => "type.key_reducible",
                RelvarDefErrorKind::TooMany => "type.key_too_many",
            },
            CheckErrorKind::NeedsKey { .. } => "type.key_needed",
            CheckErrorKind::KeysNotRelation => "type.key_not_relation",
            CheckErrorKind::NotStored => "name.not_stored",
            CheckErrorKind::ForeignNotUnique { .. } => "type.foreign_key_not_unique",
            CheckErrorKind::ForeignType { .. } => "type.foreign_key_type",
            CheckErrorKind::Mismatch { .. } => "type.mismatch",
            CheckErrorKind::LiteralRange { .. } => "type.literal_range",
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
                "`{name}` holds itself, and version 1 has no recursive types; \
                 a tree is better as a relation, walked with `traverse`"
            ),
            CheckErrorKind::TypeArguments { ty, takes } => write!(f, "`{ty}` takes {takes}"),
            CheckErrorKind::Decimal(e) => e.fmt(f),
            CheckErrorKind::TimePrecision(e) => e.fmt(f),
            CheckErrorKind::Heading(e) => e.fmt(f),
            CheckErrorKind::UnknownRelvar { name } => write!(f, "no relvar is named `{name}`"),
            CheckErrorKind::DuplicateRelvar { name } => {
                write!(f, "a relvar named `{name}` is already declared")
            }
            CheckErrorKind::DuplicateConst { name } => {
                write!(f, "a constant named `{name}` is already declared")
            }
            CheckErrorKind::Key(k) => k.fmt(f),
            CheckErrorKind::NeedsKey { name } => write!(
                f,
                "`{name}` holds a relation, so the whole heading can't be the key; \
                 declare one, as in `key {{ id }}`"
            ),
            CheckErrorKind::KeysNotRelation => f.write_str("only a relation has keys"),
            CheckErrorKind::NotStored => f.write_str(
                "only a stored object is in a namespace; write `stored` before it, \
                 or a name without `::`",
            ),
            CheckErrorKind::ForeignNotUnique { key, target } => {
                write!(
                    f,
                    "`{key}` holds none of `{target}`'s keys, so it may name more than one of its tuples"
                )
            }
            CheckErrorKind::ForeignType {
                name,
                here,
                there,
                target,
            } => write!(f, "`{name}` is `{here}` here, but `{there}` in `{target}`"),
            CheckErrorKind::Mismatch { expected, found } => {
                write!(f, "expected `{expected}`, found `{found}`")
            }
            CheckErrorKind::LiteralRange { literal, ty } => {
                write!(f, "`{literal}` doesn't fit {ty}")
            }
            CheckErrorKind::NotYet(what) => write!(f, "{what} can't be checked yet"),
        }
    }
}

impl std::error::Error for CheckError {}
