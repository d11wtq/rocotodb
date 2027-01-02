// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! User-defined types: their names, and what they are declared as (§3.2).
//!
//! A declared type is *nominal*. `type qty = i32` makes a new type,
//! and a `qty` is not an `i32`, though it holds one. So where a type is
//! used, the IR names it, [`Type::Named`], and its definition is kept
//! once, in a [`TypeDef`]:
//!
//! ```text
//!   type qty = i32;                       TypeDef { qty, Base(i32) }
//!   type weapon = enum {                  TypeDef { weapon, Enum [
//!     crossbow(arrow),                      crossbow: Positional [arrow],
//!     rifle { caliber: f32 },               rifle: Named { caliber: f32 },
//!     knife,                                knife: Unit ] }
//!   };
//! ```
//!
//! A definition holds the names of the types it uses, not those types,
//! so nothing here stops one from naming itself, as
//! `type tree = enum { leaf(i32), node { left: tree, right: tree } }`
//! would, or running in a circle, as `type a = b; type b = a` would.
//! Version 1 has no recursive types (§3.5): a value is held as Arrow
//! columns, and a type that holds itself has no column type. Whether a
//! name means a declared type, and whether it leads back to the type
//! being declared, is for the checker, which has the catalog.
//!
//! A named field's name cannot be all digits (§3.2): `` `0` `` would be
//! a positional field, so [`TypeDef::new`] refuses one.
//!
//! A variant's named fields are a heading, so they are sorted by name,
//! as a tuple's are (§3.3). Its positional fields keep their order,
//! which is what they are named by.
//!
//! A definition's size counts as a type's does, with the same limit
//! ([`MAX_TYPE_SIZE`]), so an enum can't grow without bound either. It
//! counts the names it holds as names: `type t1 = tuple { a: t0, b: t0 }`
//! is small, however large `t0` is. What following those names costs,
//! as a chain of such definitions doubles at each step, is for the
//! checker to bound as it adds definitions to the catalog
//! (ARCHITECTURE.md, on how types nest).
//!
//! **Not yet:** a type's `where`, a field's `where`, a `default` and
//! `derives` (§3.2, §3.6), which need expressions and protocols in the
//! IR; and type parameters (§3.5).

use std::fmt;
use std::sync::Arc;

use crate::name::Name;
use crate::types::{Attribute, Heading, MAX_TYPE_SIZE, Type};

/// A declared type's name: its path, as `qty` or `app::qty`, resolved.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeName {
    path: Arc<[Name]>,
}

impl TypeName {
    /// The name made of `path`, or `None` if it is empty.
    ///
    /// ```
    /// use rocoto_ir::types::TypeName;
    ///
    /// let n = TypeName::new(["app".into(), "qty".into()]).unwrap();
    /// assert_eq!(n.to_string(), "app::qty");
    /// assert!(TypeName::new([]).is_none());
    /// ```
    pub fn new(path: impl IntoIterator<Item = Name>) -> Option<Self> {
        let path: Arc<[Name]> = path.into_iter().collect();
        (!path.is_empty()).then_some(TypeName { path })
    }

    /// Its names, from the outermost namespace in.
    pub fn path(&self) -> &[Name] {
        &self.path
    }

    /// The work a walk over it does: its names' sizes.
    pub fn size(&self) -> u64 {
        self.path
            .iter()
            .fold(0u64, |sum, n| sum.saturating_add(n.size()))
    }
}

impl From<Name> for TypeName {
    fn from(name: Name) -> Self {
        TypeName {
            path: Arc::new([name]),
        }
    }
}

impl From<&str> for TypeName {
    fn from(name: &str) -> Self {
        Name::from(name).into()
    }
}

impl fmt::Display for TypeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, name) in self.path.iter().enumerate() {
            if i > 0 {
                f.write_str("::")?;
            }
            name.fmt(f)?;
        }
        Ok(())
    }
}

/// A declared type: its name and what it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeDef {
    name: TypeName,
    body: TypeBody,
    size: u64,
}

/// What a type is declared as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeBody {
    /// Another type's values: `type qty = i32`.
    Base(Type),
    /// One of its variants: `enum { … }`.
    Enum(Vec<Variant>),
}

/// One of an enum's variants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    /// Its name.
    pub name: Name,
    /// Its fields.
    pub fields: VariantFields,
}

/// A variant's fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VariantFields {
    /// None: the variant is a value by itself.
    Unit,
    /// At least one, in order: `crossbow(arrow)`.
    Positional(Vec<Type>),
    /// At least one, by name: `rifle { caliber: f32 }`.
    Named(Heading),
}

/// Why a definition could not be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeDefError {
    /// Two variants of an enum have this name.
    DuplicateVariant {
        /// The name.
        name: Name,
    },
    /// A variant's named field is named by digits only, as a positional
    /// field is.
    DigitFieldName {
        /// The variant.
        variant: Name,
        /// The field.
        field: Name,
    },
    /// A variant has brackets but no fields in them.
    NoFields {
        /// The variant.
        variant: Name,
    },
    /// The definition is larger than [`MAX_TYPE_SIZE`].
    TooLarge {
        /// Its size.
        size: u64,
    },
}

impl TypeDef {
    /// The definition of `name` as `body`, if its variants' names are
    /// all different, each with brackets has a field, no named field is
    /// named by digits only, and it is within the size limit.
    ///
    /// ```
    /// use rocoto_ir::types::{TypeBody, TypeDef, Variant, VariantFields};
    ///
    /// let unit = |n: &str| Variant { name: n.into(), fields: VariantFields::Unit };
    /// let arrow = TypeDef::new("arrow".into(), TypeBody::Enum(vec![unit("flint"), unit("steel")]));
    /// assert_eq!(arrow.unwrap().to_string(), "type arrow = enum { flint, steel }");
    /// ```
    pub fn new(name: TypeName, body: TypeBody) -> Result<Self, TypeDefError> {
        let mut size = 1u64.saturating_add(name.size());
        match &body {
            TypeBody::Base(ty) => size = size.saturating_add(ty.size()),
            TypeBody::Enum(variants) => {
                let mut names: Vec<&Name> = variants.iter().map(|v| &v.name).collect();
                names.sort();
                if let Some(pair) = names.windows(2).find(|p| p[0] == p[1]) {
                    let name = pair[0].clone();
                    return Err(TypeDefError::DuplicateVariant { name });
                }
                for v in variants {
                    if let VariantFields::Named(fields) = &v.fields {
                        // A name is never empty, so this is one of digits only.
                        let digits =
                            |a: &&Attribute| a.name.as_str().bytes().all(|b| b.is_ascii_digit());
                        if let Some(a) = fields.iter().find(digits) {
                            return Err(TypeDefError::DigitFieldName {
                                variant: v.name.clone(),
                                field: a.name.clone(),
                            });
                        }
                    }
                    size = size.saturating_add(v.name.size());
                    size = size.saturating_add(match &v.fields {
                        VariantFields::Unit => 0,
                        VariantFields::Positional(fields) if !fields.is_empty() => fields
                            .iter()
                            .fold(0u64, |sum, t| sum.saturating_add(t.size())),
                        VariantFields::Named(fields) if !fields.is_empty() => fields.size(),
                        _ => {
                            let variant = v.name.clone();
                            return Err(TypeDefError::NoFields { variant });
                        }
                    });
                }
            }
        }
        if size > MAX_TYPE_SIZE {
            return Err(TypeDefError::TooLarge { size });
        }
        Ok(TypeDef { name, body, size })
    }

    /// Its name.
    pub fn name(&self) -> &TypeName {
        &self.name
    }

    /// What it is declared as.
    pub fn body(&self) -> &TypeBody {
        &self.body
    }

    /// The work a walk over it does.
    pub fn size(&self) -> u64 {
        self.size
    }
}

/// Prints it as it is declared: `type weapon = enum { knife, … }`.
impl fmt::Display for TypeDef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "type {} = ", self.name)?;
        let variants = match &self.body {
            TypeBody::Base(ty) => return ty.fmt(f),
            TypeBody::Enum(variants) if variants.is_empty() => return f.write_str("enum {}"),
            TypeBody::Enum(variants) => variants,
        };
        f.write_str("enum { ")?;
        for (i, v) in variants.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            v.name.fmt(f)?;
            match &v.fields {
                VariantFields::Unit => {}
                VariantFields::Positional(fields) => {
                    f.write_str("(")?;
                    for (i, t) in fields.iter().enumerate() {
                        if i > 0 {
                            f.write_str(", ")?;
                        }
                        t.fmt(f)?;
                    }
                    f.write_str(")")?;
                }
                VariantFields::Named(fields) => write!(f, " {fields}")?,
            }
        }
        f.write_str(" }")
    }
}

impl fmt::Display for TypeDefError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TypeDefError::DuplicateVariant { name } => {
                write!(f, "the variant `{name}` appears twice")
            }
            TypeDefError::DigitFieldName { variant, field } => write!(
                f,
                "the variant `{variant}` has a field named `{field}`, \
                 but a name of digits only is a position; \
                 write the field as a positional one"
            ),
            TypeDefError::NoFields { variant } => write!(
                f,
                "the variant `{variant}` has brackets but no fields; \
                 a variant with none is written without them"
            ),
            TypeDefError::TooLarge { size } => write!(
                f,
                "a type of size {size} is larger than the {MAX_TYPE_SIZE} allowed"
            ),
        }
    }
}

impl std::error::Error for TypeDefError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Element, IntType, ScalarType};

    fn variant(name: &str, fields: VariantFields) -> Variant {
        Variant {
            name: name.into(),
            fields,
        }
    }

    fn heading(attrs: &[(&str, Type)]) -> Heading {
        Heading::new(attrs.iter().map(|(n, t)| (Name::from(*n), t.clone()))).unwrap()
    }

    #[test]
    fn a_definition_prints_as_declared() {
        let qty = TypeDef::new("qty".into(), TypeBody::Base(IntType::I32.into())).unwrap();
        assert_eq!(qty.to_string(), "type qty = i32");
        let arrow = Type::Named("arrow".into());
        let weapon = TypeDef::new(
            TypeName::new(["app".into(), "weapon".into()]).unwrap(),
            TypeBody::Enum(vec![
                variant(
                    "crossbow",
                    VariantFields::Positional(vec![arrow.clone(), arrow]),
                ),
                variant(
                    "rifle",
                    VariantFields::Named(heading(&[
                        ("caliber", ScalarType::Str.into()),
                        ("auto", ScalarType::Bool.into()),
                    ])),
                ),
                variant("knife", VariantFields::Unit),
            ]),
        )
        .unwrap();
        assert_eq!(
            weapon.to_string(),
            "type app::weapon = enum { crossbow(arrow, arrow), \
             rifle { auto: bool, caliber: str }, knife }"
        );
        let never = TypeDef::new("never".into(), TypeBody::Enum(vec![])).unwrap();
        assert_eq!(never.to_string(), "type never = enum {}");
        assert_eq!(never.name().path(), &[Name::from("never")]);
        assert_eq!(never.body(), &TypeBody::Enum(vec![]));
    }

    #[test]
    fn variants_are_named_once_and_brackets_hold_a_field() {
        let unit = |n| variant(n, VariantFields::Unit);
        let twice = TypeBody::Enum(vec![unit("a"), unit("b"), unit("a")]);
        let err = TypeDef::new("t".into(), twice).unwrap_err();
        assert_eq!(err, TypeDefError::DuplicateVariant { name: "a".into() });
        assert_eq!(err.to_string(), "the variant `a` appears twice");
        for fields in [
            VariantFields::Positional(vec![]),
            VariantFields::Named(Heading::empty()),
        ] {
            let body = TypeBody::Enum(vec![unit("a"), variant("b", fields)]);
            let err = TypeDef::new("t".into(), body).unwrap_err();
            assert_eq!(
                err,
                TypeDefError::NoFields {
                    variant: "b".into()
                }
            );
            assert_eq!(
                err.to_string(),
                "the variant `b` has brackets but no fields; a variant with none is written without them"
            );
        }
    }

    #[test]
    fn a_named_field_is_not_named_by_digits() {
        let i = Type::from(IntType::I32);
        let fields = heading(&[("x", i.clone()), ("0", i.clone())]);
        let body = TypeBody::Enum(vec![variant("v", VariantFields::Named(fields))]);
        let err = TypeDef::new("t".into(), body).unwrap_err();
        assert_eq!(
            err,
            TypeDefError::DigitFieldName {
                variant: "v".into(),
                field: "0".into()
            }
        );
        assert_eq!(
            err.to_string(),
            "the variant `v` has a field named `0`, but a name of digits only \
             is a position; write the field as a positional one"
        );
        // Digits among other characters are fine, and so is a digit-only
        // attribute of a tuple, which has no positions.
        let fields = heading(&[("x0", i.clone()), ("_1", i.clone())]);
        let body = TypeBody::Enum(vec![variant("v", VariantFields::Named(fields))]);
        assert!(TypeDef::new("t".into(), body).is_ok());
        let tuple = Type::Tuple(heading(&[("0", i)]));
        assert!(TypeDef::new("t".into(), TypeBody::Base(tuple)).is_ok());
    }

    #[test]
    fn a_definition_counts_its_size_and_has_a_limit() {
        let qty = TypeDef::new("qty".into(), TypeBody::Base(IntType::I32.into())).unwrap();
        assert_eq!(qty.size(), 3);
        let i = Type::from(IntType::I32);
        let body = TypeBody::Enum(vec![
            variant("a", VariantFields::Unit),
            variant("b", VariantFields::Positional(vec![i.clone(), i.clone()])),
            variant("c", VariantFields::Named(heading(&[("x", i)]))),
        ]);
        // 1, the name, and then each variant's name and fields.
        assert_eq!(
            TypeDef::new("t".into(), body).unwrap().size(),
            1 + 1 + 1 + 3 + 4
        );
        // Each variant of one field of a large type costs its size again:
        // a quarter of the limit, so three fit and four don't.
        let attrs =
            (0..MAX_TYPE_SIZE / 8).map(|i| (Name::new(format!("a{i}")), IntType::I8.into()));
        let big = Type::Relation(Heading::new(attrs).unwrap());
        assert_eq!(big.size(), MAX_TYPE_SIZE / 4 + 1);
        let variants = |n: usize| {
            let v = |i: usize| {
                variant(
                    &format!("v{i}"),
                    VariantFields::Positional(vec![big.clone()]),
                )
            };
            TypeBody::Enum((0..n).map(v).collect())
        };
        assert!(TypeDef::new("t".into(), variants(3)).is_ok());
        let size = 1 + 1 + 4 * (1 + big.size());
        assert_eq!(
            TypeDef::new("t".into(), variants(4)),
            Err(TypeDefError::TooLarge { size })
        );
        // The limit itself is allowed: an array of a heading of n
        // attributes has size 2 + 2n, and the definition 2 more.
        let at = |n: u64| {
            let attrs = (0..n).map(|i| (Name::new(format!("a{i}")), IntType::I8.into()));
            let array =
                Type::Array(Element::new(Type::Relation(Heading::new(attrs).unwrap())).unwrap());
            TypeDef::new("t".into(), TypeBody::Base(array))
        };
        assert_eq!(at(MAX_TYPE_SIZE / 2 - 2).unwrap().size(), MAX_TYPE_SIZE);
        let size = MAX_TYPE_SIZE + 2;
        assert_eq!(
            at(MAX_TYPE_SIZE / 2 - 1),
            Err(TypeDefError::TooLarge { size })
        );
        // And one past it is not: a heading of n attributes has size
        // 1 + 2n, and its definition 2 more.
        let attrs =
            (0..MAX_TYPE_SIZE / 2 - 1).map(|i| (Name::new(format!("a{i}")), IntType::I8.into()));
        let base = TypeBody::Base(Type::Relation(Heading::new(attrs).unwrap()));
        let size = MAX_TYPE_SIZE + 1;
        assert_eq!(
            TypeDef::new("t".into(), base),
            Err(TypeDefError::TooLarge { size })
        );
        assert_eq!(
            TypeDefError::TooLarge { size: 70000 }.to_string(),
            "a type of size 70000 is larger than the 65536 allowed"
        );
        let deep = Type::Array(Element::new(IntType::I8.into()).unwrap());
        let body = TypeBody::Base(deep);
        assert_eq!(TypeDef::new("t".into(), body).unwrap().size(), 4);
    }

    #[test]
    fn a_name_is_its_path() {
        let n = TypeName::new(["a".into(), "b".into()]).unwrap();
        assert_eq!(n.path(), &[Name::from("a"), Name::from("b")]);
        assert_eq!(n.size(), 2);
        assert_eq!(TypeName::from("qty").to_string(), "qty");
        assert!(TypeName::new([]).is_none());
    }
}
