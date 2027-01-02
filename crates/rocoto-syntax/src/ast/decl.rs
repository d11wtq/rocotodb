// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Type declarations (§3.2, §3.5), enums among them.
//!
//! ```text
//!   stored type qty = i32 where self >= 0 derives { ordered } default qty(0);
//!
//!   TypeDecl { stored, qty, i32, where: self >= 0, derives [ordered],
//!              default: qty(0) }
//!
//!   type pair<T> = tuple { left: T, right: T };
//!
//!   TypeDecl { pair, params [T], tuple { left: T, right: T } }
//!
//!   type weapon = enum { crossbow(arrow), rifle { caliber: f32 where caliber > 0.0 } };
//!
//!   TypeDecl { weapon, Enum [crossbow (arrow),
//!                            rifle { caliber: f32 where caliber > 0.0 }] }
//! ```
//!
//! A type is a base type, restricted by its `where` if it has one, in
//! which `self` is the value. `derives` asks for the obvious
//! implementation of each protocol (§3.6), and `default` gives the value
//! a relvar's attribute of the type starts with.

use rocoto_ir::Span;

use super::{Expr, Ident, Path, Type};

/// `type name<T> = base where e derives { p } default d`.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeDecl {
    /// Whether it was written `stored`: in the catalog (§9).
    pub stored: bool,
    /// The name declared, which can be a path (§12.1).
    pub name: Path,
    /// Where the name was written.
    pub name_span: Span,
    /// Its type parameters, in `<…>`: none if there were no `<…>`.
    pub params: Vec<TypeParam>,
    /// The base type, or the variants of an enum.
    pub base: TypeBody,
    /// The `where` that restricts it, if written.
    pub restriction: Option<Expr>,
    /// The protocols in its `derives { … }`, in order.
    pub derives: Vec<Path>,
    /// Its `default`, if written.
    pub default: Option<Expr>,
}

/// What a type is declared as.
#[derive(Clone, Debug, PartialEq)]
pub enum TypeBody {
    /// A base type: `i32`, `tuple { … }`.
    Type(Type),
    /// `enum { … }`: a sum of its variants (§3.2).
    Enum(Vec<Variant>),
}

/// One of an enum's variants.
#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    /// Its name.
    pub name: Ident,
    /// Its fields.
    pub fields: VariantFields,
}

/// A variant's fields: none, positional or named.
#[derive(Clone, Debug, PartialEq)]
pub enum VariantFields {
    /// None, as in `flint`: the variant is a value by itself.
    Unit,
    /// `crossbow(arrow)`, at least one.
    Positional(Vec<VariantField>),
    /// `rifle { caliber: f32 }`, at least one.
    Named(Vec<NamedField>),
}

/// A field's type, and its own `where` if it has one, as in
/// `i32 where self >= 0`. A positional field's value is `self` there,
/// and a named field's is its name.
#[derive(Clone, Debug, PartialEq)]
pub struct VariantField {
    /// Its type.
    pub ty: Type,
    /// The `where` that restricts it, if written.
    pub restriction: Option<Expr>,
}

/// A named field: `caliber: f32 where caliber > 0.0`.
#[derive(Clone, Debug, PartialEq)]
pub struct NamedField {
    /// Its name.
    pub name: Ident,
    /// Its type and `where`.
    pub field: VariantField,
}

/// A type parameter: `T`, or `T: ordered + numeric`, or `S: shape`
/// (§3.5).
#[derive(Clone, Debug, PartialEq)]
pub struct TypeParam {
    /// Its name.
    pub name: Ident,
    /// What it must implement, or `shape`, in order.
    pub bounds: Vec<Path>,
}

impl TypeDecl {
    /// Its expressions, in order: its fields' `where`s, its own, then the
    /// default.
    pub fn exprs(&self) -> Vec<&Expr> {
        let fields = match &self.base {
            TypeBody::Type(_) => Vec::new(),
            TypeBody::Enum(variants) => variants.iter().flat_map(Variant::fields).collect(),
        };
        (fields.into_iter().filter_map(|f| f.restriction.as_ref()))
            .chain(&self.restriction)
            .chain(&self.default)
            .collect()
    }

    /// Whether `other` is the same but for its expressions and where
    /// each part was written.
    pub fn same_shape(&self, other: &TypeDecl) -> bool {
        self.stored == other.stored
            && self.name == other.name
            && self.params.len() == other.params.len()
            && (self.params.iter().zip(&other.params))
                .all(|(a, b)| a.name.name == b.name.name && a.bounds == b.bounds)
            && self.base.same_shape(&other.base)
            && self.restriction.is_some() == other.restriction.is_some()
            && self.derives == other.derives
            && self.default.is_some() == other.default.is_some()
    }
}

impl TypeBody {
    /// Whether `other` is the same but for the fields' `where`s, beyond
    /// whether each has one.
    fn same_shape(&self, other: &TypeBody) -> bool {
        match (self, other) {
            (TypeBody::Type(a), TypeBody::Type(b)) => a.same_tree(b),
            (TypeBody::Enum(a), TypeBody::Enum(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.same_shape(y))
            }
            _ => false,
        }
    }
}

impl Variant {
    /// Its fields, named or not, in order.
    pub fn fields(&self) -> Vec<&VariantField> {
        match &self.fields {
            VariantFields::Unit => Vec::new(),
            VariantFields::Positional(fields) => fields.iter().collect(),
            VariantFields::Named(fields) => fields.iter().map(|f| &f.field).collect(),
        }
    }

    fn same_shape(&self, other: &Variant) -> bool {
        let same = |a: &VariantField, b: &VariantField| {
            a.ty.same_tree(&b.ty) && a.restriction.is_some() == b.restriction.is_some()
        };
        self.name.name == other.name.name
            && match (&self.fields, &other.fields) {
                (VariantFields::Unit, VariantFields::Unit) => true,
                (VariantFields::Positional(a), VariantFields::Positional(b)) => {
                    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x, y))
                }
                (VariantFields::Named(a), VariantFields::Named(b)) => {
                    a.len() == b.len()
                        && (a.iter().zip(b))
                            .all(|(x, y)| x.name.name == y.name.name && same(&x.field, &y.field))
                }
                _ => false,
            }
    }
}
