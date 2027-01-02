// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Types as written, resolved to IR types (§3).
//!
//! ```text
//!   written                       IR
//!   i32, decimal<12, 2>           Scalar
//!   timestamp                     Scalar(Timestamp(6)): 6 is the default
//!   relation { a: i32 }           Relation, its heading sorted by name
//!   str?, option<str>             Option(str)
//!   i32[]                         Array(i32)
//!   qty, app::qty                 Named(qty): a declared type
//! ```
//!
//! A name is looked up among the declared types first, through a
//! [`TypeScope`], and then among the built-in ones, as §12.1 looks in
//! the current namespace before the standard library. The checker's
//! catalog is one scope; a test can use a closure.
//!
//! The AST is at most [`rocoto_syntax::parser::MAX_DEPTH`] deep, and
//! each level goes through [`rocoto_syntax::stack::guard`], so no type
//! the parser gives can overflow the stack here. The IR's own limits
//! ([`rocoto_ir::types::MAX_TYPE_DEPTH`] and `MAX_TYPE_SIZE`) are
//! tighter, and a type past them is refused at the text that made it.
//!
//! **Not yet:** function types, shape spreads, type arguments to a
//! declared type, and a constant as a type argument (§3.4, §3.5), which
//! are refused as `type.not_yet`. `_` is a `let`'s to handle, not a type.

use std::collections::HashSet;

use rocoto_ir::QualifiedName;
use rocoto_ir::types::{
    DecimalType, Element, FloatType, Heading, HeadingError, IntType, ScalarType, TimePrecision,
    Type,
};
use rocoto_ir::{Name, Span};
use rocoto_syntax::ast::{self, HeadingEntry, NumberKind, TypeArg, TypeKind};
use rocoto_syntax::stack;

use crate::error::{CheckError, CheckErrorKind};

/// Where to find the declared types a name may mean.
pub trait TypeScope {
    /// The declared type `path` names, if any.
    fn declared(&self, path: &[Name]) -> Option<QualifiedName>;
}

/// A closure is a scope, for tests and simple callers.
impl<F: Fn(&[Name]) -> Option<QualifiedName>> TypeScope for F {
    fn declared(&self, path: &[Name]) -> Option<QualifiedName> {
        self(path)
    }
}

/// `ty` as an IR type, with its names found in `scope` or built in.
///
/// ```
/// use rocoto_check::resolve_type;
/// use rocoto_ir::Name;
/// use rocoto_ir::QualifiedName;
/// use rocoto_syntax::parse_type;
///
/// let none = |_: &[Name]| -> Option<QualifiedName> { None };
/// let ty = parse_type("relation { b: str?, a: decimal<12, 2> }").unwrap();
/// let ir = resolve_type(&ty, &none).unwrap();
/// assert_eq!(ir.to_string(), "relation { a: decimal<12, 2>, b: str? }");
/// ```
pub fn resolve_type(ty: &ast::Type, scope: &impl TypeScope) -> Result<Type, CheckError> {
    stack::guard(|| resolve(ty, scope))
}

/// The body of [`resolve_type`], for one level.
fn resolve(ty: &ast::Type, scope: &impl TypeScope) -> Result<Type, CheckError> {
    let error = |kind| CheckError {
        kind,
        span: ty.span,
    };
    let element = |inner: &ast::Type| {
        let inner = resolve_type(inner, scope)?;
        Element::new(inner).map_err(|e| error(CheckErrorKind::Heading(e)))
    };
    match &ty.kind {
        TypeKind::Named { path, args } => match scope.declared(&path.segments) {
            Some(_) if !args.is_empty() => Err(error(CheckErrorKind::NotYet(
                "a declared type with type arguments",
            ))),
            Some(name) => Ok(Type::Named(name)),
            None => built_in(path, args, ty.span, scope),
        },
        TypeKind::Tuple(h) => Ok(Type::Tuple(heading(h, ty.span, scope)?)),
        TypeKind::Relation(h) => Ok(Type::Relation(heading(h, ty.span, scope)?)),
        TypeKind::Fn { .. } => Err(error(CheckErrorKind::NotYet("a function type"))),
        TypeKind::Array(inner) => Ok(Type::Array(element(inner)?)),
        TypeKind::Optional(inner) => Ok(Type::Option(element(inner)?)),
        TypeKind::Inferred => Err(error(CheckErrorKind::NotYet(
            "`_` other than as a `let`'s type",
        ))),
    }
}

/// A heading's attributes, resolved, in a heading of the IR's.
fn heading(h: &ast::Heading, span: Span, scope: &impl TypeScope) -> Result<Heading, CheckError> {
    let mut seen = HashSet::new();
    let mut attrs = Vec::with_capacity(h.entries.len());
    for entry in &h.entries {
        match entry {
            HeadingEntry::Attr { name, ty } => {
                // Found here, not by `Heading::new`, to point at the second.
                if !seen.insert(&name.name) {
                    let name_ = name.name.clone();
                    let kind =
                        CheckErrorKind::Heading(HeadingError::DuplicateAttribute { name: name_ });
                    return Err(CheckError {
                        kind,
                        span: name.span,
                    });
                }
                attrs.push((name.name.clone(), resolve_type(ty, scope)?));
            }
            HeadingEntry::Spread(s) => {
                let kind = CheckErrorKind::NotYet("a shape spread");
                return Err(CheckError { kind, span: s.span });
            }
        }
    }
    Heading::new(attrs).map_err(|e| CheckError {
        kind: CheckErrorKind::Heading(e),
        span,
    })
}

/// A built-in type by its name and arguments, or `name.unknown`.
fn built_in(
    path: &ast::Path,
    args: &[TypeArg],
    span: Span,
    scope: &impl TypeScope,
) -> Result<Type, CheckError> {
    let name = path
        .segments
        .iter()
        .map(|n| n.as_str())
        .collect::<Vec<_>>()
        .join("::");
    let error = |kind| CheckError { kind, span };
    let takes = |takes| {
        let ty = name.clone();
        error(CheckErrorKind::TypeArguments { ty, takes })
    };
    let scalar = |t: ScalarType| match args {
        [] => Ok(Type::Scalar(t)),
        _ => Err(takes("no arguments")),
    };
    let precision = |make: fn(TimePrecision) -> ScalarType| {
        let example = "at most a precision, as in `timestamp<3>`";
        let p = match args {
            [] => TimePrecision::new(6),
            [p] => TimePrecision::new(const_arg(p, scope)?.ok_or_else(|| takes(example))?),
            _ => return Err(takes(example)),
        };
        let p = p.map_err(|e| error(CheckErrorKind::TimePrecision(e)))?;
        Ok(Type::Scalar(make(p)))
    };
    match name.as_str() {
        "bool" => scalar(ScalarType::Bool),
        "str" => scalar(ScalarType::Str),
        "bytes" => scalar(ScalarType::Bytes),
        "date" => scalar(ScalarType::Date),
        "uuid" => scalar(ScalarType::Uuid),
        "f32" => scalar(FloatType::F32.into()),
        "f64" => scalar(FloatType::F64.into()),
        "time" => precision(ScalarType::Time),
        "timestamp" => precision(ScalarType::Timestamp),
        "duration" => precision(ScalarType::Duration),
        "decimal" => {
            let example = "a precision and a scale, as in `decimal<12, 2>`";
            let [p, s] = args else {
                return Err(takes(example));
            };
            let (Some(p), Some(s)) = (const_arg(p, scope)?, const_arg(s, scope)?) else {
                return Err(takes(example));
            };
            let d = DecimalType::new(p, s).map_err(|e| error(CheckErrorKind::Decimal(e)))?;
            Ok(Type::Scalar(d.into()))
        }
        "option" => {
            let [TypeArg::Type(inner)] = args else {
                return Err(takes("one type, as in `option<str>`"));
            };
            let inner = resolve_type(inner, scope)?;
            let e = Element::new(inner).map_err(|e| error(CheckErrorKind::Heading(e)))?;
            Ok(Type::Option(e))
        }
        other => match IntType::ALL.iter().find(|t| t.to_string() == other) {
            Some(t) => scalar((*t).into()),
            None => Err(error(CheckErrorKind::UnknownType { name })),
        },
    }
}

/// A const argument's value, or `None` if it is no non-negative integer.
/// A bare name there that is no type may be a constant, as `SCALE` in
/// `decimal<12, SCALE>` (§3.5), which is `type.not_yet`. One with
/// arguments of its own, as `Missing<i32>`, is no constant.
fn const_arg(arg: &TypeArg, scope: &impl TypeScope) -> Result<Option<u32>, CheckError> {
    match arg {
        TypeArg::Const(n, _) => Ok(number(n)),
        TypeArg::Type(t) if matches!(&t.kind, TypeKind::Named { args, .. } if !args.is_empty()) => {
            Ok(None)
        }
        TypeArg::Type(t) => match resolve_type(t, scope) {
            Err(e) if matches!(e.kind, CheckErrorKind::UnknownType { .. }) && e.span == t.span => {
                Err(CheckError {
                    kind: CheckErrorKind::NotYet("a constant as a type argument"),
                    span: t.span,
                })
            }
            _ => Ok(None),
        },
    }
}

/// A non-negative integer literal's value, as a `u32`, saturating: a
/// precision past `u32::MAX` is as out of range as any other.
fn number(n: &ast::Number) -> Option<u32> {
    let NumberKind::Int(radix) = n.kind else {
        return None;
    };
    if n.negative {
        return None;
    }
    let digits: String = n.text.chars().filter(|c| *c != '_').collect();
    // The lexer gives every radix but 10 its prefix, as `0x`.
    let digits = if radix.base() == 10 {
        Some(&digits[..])
    } else {
        digits.get(2..)
    }?;
    Some(u32::from_str_radix(digits, radix.base()).unwrap_or(u32::MAX))
}
