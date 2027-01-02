// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Type declarations, checked into the catalog (§3.2).
//!
//! ```text
//!   type qty = i32;                          Base(i32)
//!   type arrow = enum { flint, steel };      Enum
//!   type a = tuple { next: a };              type.cycle, at `tuple …`
//!   type tree = enum {                       type.cycle, at the first
//!     leaf(i32),                             `tree`
//!     node { left: tree, right: tree },
//!   };
//! ```
//!
//! Version 1 has no recursive types (§3.5): a value is held as Arrow
//! columns, and a type that holds itself has no column type. Names are
//! read in order, so a declaration can name only types declared before
//! it, and no two types can name each other. That leaves a type naming
//! itself, which is `type.cycle`. So following names always ends, which
//! is what lets the catalog count what following them costs
//! ([`crate::catalog`]).
//!
//! **Not yet:** type parameters, a `where` on the type or a field, a
//! `default` and `derives` (§3.2, §3.5, §3.6), each `type.not_yet`, at
//! the text that has it.

use std::collections::HashSet;

use rocoto_ir::QualifiedName;
use rocoto_ir::types::{
    Heading, HeadingError, MAX_TYPE_DEPTH, MAX_TYPE_SIZE, Type, TypeBody, TypeDef, TypeDefError,
    Variant, VariantFields,
};
use rocoto_ir::{Name, Span};
use rocoto_syntax::ast::{self, TypeDecl};

use crate::catalog::{Catalog, Declared};
use crate::error::{CheckError, CheckErrorKind};
use crate::types::{TypeScope, resolve_type};

/// Checks `decl`, and adds the type it declares to `catalog`.
///
/// ```
/// use rocoto_check::{Catalog, check_type_decl};
/// use rocoto_syntax::{ast::StmtKind, parse_script};
///
/// let script = parse_script("type arrow = enum { flint, steel(u8) }").unwrap();
/// let StmtKind::Type(decl) = &script.stmts[0].kind else { unreachable!() };
/// let mut catalog = Catalog::new();
/// let name = check_type_decl(decl, &mut catalog).unwrap();
/// let def = &catalog.ty(&name).unwrap().def;
/// assert_eq!(def.to_string(), "type arrow = enum { flint, steel(u8) }");
/// ```
pub fn check_type_decl(
    decl: &TypeDecl,
    catalog: &mut Catalog,
) -> Result<QualifiedName, CheckError> {
    let at = |span: Span| move |kind| CheckError { kind, span };
    let Some(name) = QualifiedName::new(decl.name.segments.iter().cloned()) else {
        // A parsed path always has a name in it.
        return Err(at(decl.name_span)(CheckErrorKind::NotYet("an empty name")));
    };
    crate::relvar::not_stored_in_namespace(decl.stored, &decl.name, decl.name_span)?;
    if catalog.ty(&name).is_some() {
        let kind = CheckErrorKind::DuplicateType {
            name: name.to_string(),
        };
        return Err(at(decl.name_span)(kind));
    }
    let not_yet = |span, what| Err(at(span)(CheckErrorKind::NotYet(what)));
    if let Some(p) = decl.params.first() {
        return not_yet(p.name.span, "a type parameter");
    }
    if let Some(e) = &decl.restriction {
        return not_yet(e.span, "a type's `where`");
    }
    if let Some(e) = &decl.default {
        return not_yet(e.span, "a type's `default`");
    }
    if !decl.derives.is_empty() {
        return not_yet(decl.name_span, "`derives`");
    }
    let scope = Within {
        catalog,
        name: &name,
    };
    let body = match &decl.base {
        ast::TypeBody::Type(base) => TypeBody::Base(not_itself(base, &scope)?),
        ast::TypeBody::Enum(variants) => TypeBody::Enum(enum_variants(variants, &scope)?),
    };
    let (depth, size) = expanded_body(&body, catalog);
    if depth > MAX_TYPE_DEPTH {
        let kind = CheckErrorKind::Heading(HeadingError::TooDeep { depth });
        return Err(at(decl.name_span)(kind));
    }
    if size > MAX_TYPE_SIZE {
        let kind = CheckErrorKind::Heading(HeadingError::TooLarge { size });
        return Err(at(decl.name_span)(kind));
    }
    let def = TypeDef::new(name.clone(), body).map_err(|e| {
        at(decl.name_span)(match e {
            TypeDefError::TooLarge { size } => {
                CheckErrorKind::Heading(HeadingError::TooLarge { size })
            }
            // Found above, with a better span.
            TypeDefError::DuplicateVariant { name } => CheckErrorKind::DuplicateVariant { name },
            // The parser refuses both (§3.2).
            TypeDefError::NoFields { .. } => {
                CheckErrorKind::NotYet("a variant with empty brackets")
            }
            TypeDefError::DigitFieldName { .. } => {
                CheckErrorKind::NotYet("a named field named by digits")
            }
        })
    })?;
    catalog.add_type(Declared { def, depth, size });
    Ok(name)
}

/// The catalog, with the type being declared in it too, so a type that
/// names itself is a cycle, not an unknown name.
struct Within<'a> {
    catalog: &'a Catalog,
    name: &'a QualifiedName,
}

impl TypeScope for Within<'_> {
    fn declared(&self, path: &[Name]) -> Option<QualifiedName> {
        match self.name.path() == path {
            true => Some(self.name.clone()),
            false => self.catalog.declared(path),
        }
    }
}

/// `ty`, resolved, if it doesn't hold the type being declared.
fn not_itself(ty: &ast::Type, scope: &Within) -> Result<Type, CheckError> {
    let resolved = resolve_type(ty, scope)?;
    if mentions(&resolved, scope.name) {
        let kind = CheckErrorKind::Cycle {
            name: scope.name.to_string(),
        };
        return Err(CheckError {
            kind,
            span: ty.span,
        });
    }
    Ok(resolved)
}

/// An enum's variants, with their fields' types resolved.
fn enum_variants(variants: &[ast::Variant], scope: &Within) -> Result<Vec<Variant>, CheckError> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(variants.len());
    for v in variants {
        let error = |span, kind| CheckError { kind, span };
        if !seen.insert(&v.name.name) {
            let name = v.name.name.clone();
            return Err(error(
                v.name.span,
                CheckErrorKind::DuplicateVariant { name },
            ));
        }
        let field = |f: &ast::VariantField| match &f.restriction {
            Some(e) => Err(error(e.span, CheckErrorKind::NotYet("a field's `where`"))),
            None => not_itself(&f.ty, scope),
        };
        let fields = match &v.fields {
            ast::VariantFields::Unit => VariantFields::Unit,
            ast::VariantFields::Positional(fields) => {
                VariantFields::Positional(fields.iter().map(field).collect::<Result<_, _>>()?)
            }
            ast::VariantFields::Named(fields) => {
                let mut names = HashSet::new();
                let mut attrs = Vec::with_capacity(fields.len());
                for f in fields {
                    if !names.insert(&f.name.name) {
                        let name = f.name.name.clone();
                        let kind =
                            CheckErrorKind::Heading(HeadingError::DuplicateAttribute { name });
                        return Err(error(f.name.span, kind));
                    }
                    attrs.push((f.name.name.clone(), field(&f.field)?));
                }
                let h = Heading::new(attrs)
                    .map_err(|e| error(v.name.span, CheckErrorKind::Heading(e)))?;
                VariantFields::Named(h)
            }
        };
        out.push(Variant {
            name: v.name.name.clone(),
            fields,
        });
    }
    Ok(out)
}

/// Whether `ty` holds `name` anywhere.
fn mentions(ty: &Type, name: &QualifiedName) -> bool {
    match ty {
        Type::Scalar(_) => false,
        Type::Named(n) => n == name,
        Type::Tuple(h) | Type::Relation(h) => h.iter().any(|a| mentions(&a.ty, name)),
        Type::Array(e) | Type::Option(e) => mentions(e.ty(), name),
    }
}

/// The depth and size of `body`, following the names in it, as the
/// catalog's entries say. An enum is a level, as a union of its
/// variants, and so are a variant's fields, positional or named, as a
/// struct of them.
fn expanded_body(body: &TypeBody, catalog: &Catalog) -> (u32, u64) {
    let ty = |t: &Type| expanded(t, catalog);
    match body {
        TypeBody::Base(t) => ty(t),
        TypeBody::Enum(variants) => {
            let (d, s) = variants.iter().fold((0u32, 1u64), |(depth, size), v| {
                let (d, s) = match &v.fields {
                    VariantFields::Unit => (0, 0),
                    VariantFields::Positional(fields) => {
                        let (d, s) = fields.iter().map(ty).fold((0, 0), add);
                        (d.saturating_add(1), s)
                    }
                    VariantFields::Named(h) => heading(h, catalog),
                };
                (
                    depth.max(d),
                    size.saturating_add(v.name.size()).saturating_add(s),
                )
            });
            (d.saturating_add(1), s)
        }
    }
}

/// The depth and size of `t`, following names (see [`expanded_body`]).
/// Following a name is a step a walk takes, so it is a level deeper
/// than what it names, and costs the name too: else a chain of aliases,
/// `type q1 = q0; type q2 = q1; …`, would nest without limit at no cost.
/// `t` is within the IR's depth limit, so this recurses at most that far.
fn expanded(t: &Type, catalog: &Catalog) -> (u32, u64) {
    match t {
        Type::Scalar(_) => (0, 1),
        Type::Named(n) => catalog.ty(n).map_or((0, n.size()), |d| {
            (d.depth.saturating_add(1), d.size.saturating_add(n.size()))
        }),
        Type::Tuple(h) | Type::Relation(h) => heading(h, catalog),
        Type::Array(e) | Type::Option(e) => {
            let (d, s) = expanded(e.ty(), catalog);
            (d.saturating_add(1), s.saturating_add(1))
        }
    }
}

/// A heading's depth and size, following names: 1 deeper than its
/// deepest attribute, and 1 plus each attribute's name and type.
fn heading(h: &Heading, catalog: &Catalog) -> (u32, u64) {
    let (d, s) = h
        .iter()
        .map(|a| {
            let (d, s) = expanded(&a.ty, catalog);
            (d, s.saturating_add(a.name.size()))
        })
        .fold((0, 0), add);
    (d.saturating_add(1), s.saturating_add(1))
}

/// Two parts side by side: the deeper's depth, and both sizes.
fn add((d1, s1): (u32, u64), (d2, s2): (u32, u64)) -> (u32, u64) {
    (d1.max(d2), s1.saturating_add(s2))
}
