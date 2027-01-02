// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Relvar declarations, checked into the catalog (§9).
//!
//! ```text
//!   let sp: relation { sno: sno, pno: pno, qty: qty }
//!     key { sno, pno }               each a name in the heading,
//!                                    irreducible, holding no relation
//!     foreign key { sno } in s       s is a relvar declared before, or
//!                                    sp itself, and { sno } holds one
//!                                    of its keys, of the same type
//! ```
//!
//! The heading is resolved as any type is ([`crate::types`]), and
//! [`RelvarDef::new`] checks the keys against it. What needs the
//! catalog is checked here: whether a declared type in a key holds a
//! relation, and each foreign key's target. Each refusal points at the
//! key, or the attribute in it, that has it.
//!
//! A relvar's type can be a declared one whose base is a relation, as
//! `type srel = relation { … }; let s: srel key { … }` has, and its
//! heading is that relation's. Only a stored relvar can be in a
//! namespace, as `app::s` is (§12.1).
//!
//! **Not yet:** a relvar's initial value, `= …`, needs expressions, so
//! the relvar is added and its value refused as `type.not_yet`. So are a
//! view, a `let` with no type or with `_`, and a variable that isn't a
//! relation. Shortcut: a stored relvar may name a type, or a foreign key
//! a relvar, that isn't stored (§9's "stored objects depend only on
//! stored objects"), as the catalog doesn't yet say which are.

use std::collections::HashSet;

use rocoto_ir::relvar::{Key, KeyDecl, RelvarDef, RelvarDefError, RelvarDefErrorKind};
use rocoto_ir::types::{TypeBody, VariantFields};
use rocoto_ir::{Heading, Name, QualifiedName, Span, Type};
use rocoto_syntax::ast::{self, Let};

use crate::catalog::Catalog;
use crate::error::{CheckError, CheckErrorKind};
use crate::types::resolve_type;

/// Checks `decl`, a relvar's declaration, and adds the relvar to
/// `catalog`. Its value, if it has one, is then refused as not yet.
///
/// ```
/// use rocoto_check::{Catalog, check_let};
/// use rocoto_syntax::{ast::StmtKind, parse_script};
///
/// let script = parse_script("let s: relation { sno: i32, city: str } key { sno }").unwrap();
/// let StmtKind::Let(decl) = &script.stmts[0].kind else { unreachable!() };
/// let mut catalog = Catalog::new();
/// let name = check_let(decl, &mut catalog).unwrap();
/// let def = catalog.relvar(&name).unwrap();
/// assert_eq!(def.to_string(), "let s: relation { city: str, sno: i32 } key { sno }");
/// ```
pub fn check_let(decl: &Let, catalog: &mut Catalog) -> Result<QualifiedName, CheckError> {
    let at = |span: Span| move |kind| CheckError { kind, span };
    let Some(name) = QualifiedName::new(decl.name.segments.iter().cloned()) else {
        // A parsed path always has a name in it.
        return Err(at(decl.name_span)(CheckErrorKind::NotYet("an empty name")));
    };
    not_stored_in_namespace(decl.stored, &decl.name, decl.name_span)?;
    if decl.view {
        return Err(at(decl.name_span)(CheckErrorKind::NotYet("a view")));
    }
    let Some(ty) = &decl.ty else {
        return Err(at(decl.name_span)(CheckErrorKind::NotYet(
            "a `let` with no type",
        )));
    };
    let resolved = resolve_type(ty, catalog)?;
    let Some(heading) = relation_heading(&resolved, catalog) else {
        if let Some(k) = decl.keys.first() {
            return Err(at(k.span)(CheckErrorKind::KeysNotRelation));
        }
        let kind = CheckErrorKind::NotYet("a variable that isn't a relation");
        return Err(at(ty.span)(kind));
    };
    if catalog.relvar(&name).is_some() {
        let kind = CheckErrorKind::DuplicateRelvar {
            name: name.to_string(),
        };
        return Err(at(decl.name_span)(kind));
    }
    let keys = decl.keys.iter().map(|k| KeyDecl {
        names: k.names.iter().map(|i| i.name.clone()).collect(),
        foreign: k
            .foreign
            .as_ref()
            .and_then(|p| QualifiedName::new(p.segments.iter().cloned())),
    });
    let def = RelvarDef::new(name.clone(), heading.clone(), keys)
        .map_err(|e| key_error(e, decl, ty.span))?;

    // A declared type in a key may hold a relation, which only the
    // catalog can say.
    let holds = |n: &Name| {
        heading
            .get(n.as_str())
            .is_some_and(|a| holds_relation(&a.ty, catalog))
    };
    if decl.keys.iter().all(|k| k.foreign.is_some())
        && let Some(a) = heading.iter().find(|a| holds(&a.name))
    {
        let kind = CheckErrorKind::NeedsKey {
            name: a.name.clone(),
        };
        return Err(at(ty.span)(kind));
    }
    for k in &decl.keys {
        if let Some(i) = k.names.iter().find(|i| holds(&i.name)) {
            let kind = RelvarDefErrorKind::RelationInKey {
                name: i.name.clone(),
            };
            return Err(at(i.span)(CheckErrorKind::Key(kind)));
        }
    }

    for (k, fk) in decl
        .keys
        .iter()
        .filter(|k| k.foreign.is_some())
        .zip(def.foreign_keys())
    {
        // A foreign key can name the relvar itself, as the relvar's own
        // keys are all it can be checked against.
        let own = (&fk.target == def.name()).then_some(&def);
        let target = own.or_else(|| catalog.relvar(&fk.target)).ok_or_else(|| {
            at(k.span)(CheckErrorKind::UnknownRelvar {
                name: fk.target.to_string(),
            })
        })?;
        foreign_key(k, &fk.key, &heading, target)?;
    }

    catalog.add_relvar(def);
    if let Some(value) = &decl.value {
        let kind = CheckErrorKind::NotYet("a relvar's initial value");
        return Err(at(value.span)(kind));
    }
    Ok(name)
}

/// Checks that `key`, written as `k`, holds one of `target`'s keys, so
/// it names one tuple there, each of its attributes of the same type
/// there as in `heading`. It need not be a key itself (§9), so a key made
/// smaller leaves the foreign keys into it as they were.
fn foreign_key(
    k: &ast::Key,
    key: &Key,
    heading: &Heading,
    target: &RelvarDef,
) -> Result<(), CheckError> {
    let not_key = || CheckError {
        kind: CheckErrorKind::ForeignNotUnique {
            key: key.to_string(),
            target: target.name().to_string(),
        },
        span: k.span,
    };
    for i in &k.names {
        let here = heading.get(i.name.as_str());
        let there = target.heading().get(i.name.as_str()).ok_or_else(not_key)?;
        if let Some(here) = here.filter(|h| h.ty != there.ty) {
            let kind = CheckErrorKind::ForeignType {
                name: i.name.clone(),
                here: here.ty.to_string(),
                there: there.ty.to_string(),
                target: target.name().to_string(),
            };
            return Err(CheckError { kind, span: i.span });
        }
    }
    match target.keys().iter().any(|t| key.holds(t)) {
        true => Ok(()),
        false => Err(not_key()),
    }
}

/// The heading of `ty` if it is a relation, written out or through the
/// declared types it names. No type leads back to itself (the checker
/// refuses one as `type.cycle`), so this ends.
fn relation_heading<'a>(mut ty: &'a Type, catalog: &'a Catalog) -> Option<Heading> {
    loop {
        match ty {
            Type::Relation(h) => return Some(h.clone()),
            Type::Named(n) => match catalog.ty(n)?.def.body() {
                TypeBody::Base(t) => ty = t,
                TypeBody::Enum(_) => return None,
            },
            _ => return None,
        }
    }
}

/// Refuses a name with a namespace, as `app::s`, on an object that isn't
/// stored: only a stored object is in a namespace (§12.1).
pub(crate) fn not_stored_in_namespace(
    stored: bool,
    name: &ast::Path,
    span: Span,
) -> Result<(), CheckError> {
    match stored || name.segments.len() < 2 {
        true => Ok(()),
        false => Err(CheckError {
            kind: CheckErrorKind::NotStored,
            span,
        }),
    }
}

/// `e`, at the key, or the attribute in it, that it is about.
fn key_error(e: RelvarDefError, decl: &Let, ty: Span) -> CheckError {
    let Some(k) = e.at.and_then(|i| decl.keys.get(i)) else {
        let kind = match e.kind {
            RelvarDefErrorKind::RelationInKey { name } => CheckErrorKind::NeedsKey { name },
            kind => CheckErrorKind::Key(kind),
        };
        return CheckError { kind, span: ty };
    };
    let named = |name: &Name, nth: usize| {
        let mut them = k.names.iter().filter(|i| &i.name == name);
        them.nth(nth).map_or(k.span, |i| i.span)
    };
    let span = match &e.kind {
        RelvarDefErrorKind::UnknownAttribute { name }
        | RelvarDefErrorKind::RelationInKey { name } => named(name, 0),
        RelvarDefErrorKind::DuplicateAttribute { name } => named(name, 1),
        _ => k.span,
    };
    CheckError {
        kind: CheckErrorKind::Key(e.kind),
        span,
    }
}

/// Whether a value of `ty` can hold a relation, following declared
/// types through the catalog.
fn holds_relation(ty: &Type, catalog: &Catalog) -> bool {
    fn walk<'a>(ty: &'a Type, catalog: &'a Catalog, seen: &mut HashSet<&'a QualifiedName>) -> bool {
        match ty {
            Type::Scalar(_) => false,
            Type::Relation(_) => true,
            Type::Tuple(h) => h.iter().any(|a| walk(&a.ty, catalog, seen)),
            Type::Array(e) | Type::Option(e) => walk(e.ty(), catalog, seen),
            // Each declared type once, since a type can name another
            // several times: one seen before held no relation, or the
            // walk would have stopped there. The catalog bounds how
            // deeply names lead, and how large a type is with them
            // followed, so this recursion is bounded too.
            Type::Named(n) => {
                let Some(d) = catalog.ty(n).filter(|_| seen.insert(n)) else {
                    return false;
                };
                match d.def.body() {
                    TypeBody::Base(t) => walk(t, catalog, seen),
                    TypeBody::Enum(variants) => variants.iter().any(|v| match &v.fields {
                        VariantFields::Unit => false,
                        VariantFields::Positional(ts) => ts.iter().any(|t| walk(t, catalog, seen)),
                        VariantFields::Named(h) => h.iter().any(|a| walk(&a.ty, catalog, seen)),
                    }),
                }
            }
        }
    }
    walk(ty, catalog, &mut HashSet::new())
}
