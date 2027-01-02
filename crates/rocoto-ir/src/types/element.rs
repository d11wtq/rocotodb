// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The type an array or an option holds (§3.3, §3.5).
//!
//! `i32[]` is an array of `i32`, and `option<str>`, written `str?`, is a
//! `str` or nothing. Each holds one other type, which can hold another:
//! `i32?[][]`. So they nest as headings do, and the same two limits
//! apply ([`crate::types::heading`]): [`Element::new`] refuses a type
//! deeper than [`MAX_TYPE_DEPTH`] or larger than [`MAX_TYPE_SIZE`].
//!
//! ```text
//!   i32            depth 0, size 1
//!   i32[]          depth 1, size 2
//!   i32?[]         depth 2, size 3
//! ```
//!
//! Every way to make an array or option type goes through it, so the
//! limits hold however a type is built.

use std::sync::Arc;

use crate::types::{HeadingError, MAX_TYPE_DEPTH, MAX_TYPE_SIZE, Type};

/// The type an array or an option holds, with its depth and size.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Element {
    ty: Arc<Type>,
    depth: u32,
    size: u64,
}

impl Element {
    /// `ty`, as what an array or an option holds, if the type that makes
    /// is within the limits.
    ///
    /// ```
    /// use rocoto_ir::types::{Element, IntType, Type};
    ///
    /// let e = Element::new(IntType::I32.into()).unwrap();
    /// assert_eq!(Type::Array(e.clone()).to_string(), "i32[]");
    /// assert_eq!(Type::Option(e).to_string(), "i32?");
    /// ```
    pub fn new(ty: Type) -> Result<Self, HeadingError> {
        let depth = 1 + ty.depth();
        if depth > MAX_TYPE_DEPTH {
            return Err(HeadingError::TooDeep { depth });
        }
        let size = ty.size().saturating_add(1);
        if size > MAX_TYPE_SIZE {
            return Err(HeadingError::TooLarge { size });
        }
        Ok(Element {
            ty: Arc::new(ty),
            depth,
            size,
        })
    }

    /// The type held.
    pub fn ty(&self) -> &Type {
        &self.ty
    }

    /// How deeply types nest in the array or option: 1 more than in
    /// what it holds.
    pub fn depth(&self) -> u32 {
        self.depth
    }

    /// The work a walk over the array or option type does.
    pub fn size(&self) -> u64 {
        self.size
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::name::Name;
    use crate::types::{Heading, IntType};

    #[test]
    fn each_level_adds_one_to_depth_and_size() {
        let a = Element::new(IntType::I32.into()).unwrap();
        assert_eq!((a.depth(), a.size()), (1, 2));
        let b = Element::new(Type::Array(a.clone())).unwrap();
        assert_eq!((b.depth(), b.size()), (2, 3));
        assert_eq!(b.ty(), &Type::Array(a));
        let t = Type::Tuple(Heading::empty());
        let c = Element::new(t).unwrap();
        assert_eq!((c.depth(), c.size()), (2, 2));
    }

    #[test]
    fn too_deep_is_refused_at_the_limit() {
        let mut ty = Type::from(IntType::I32);
        for _ in 0..MAX_TYPE_DEPTH {
            ty = Type::Option(Element::new(ty).unwrap());
        }
        let depth = MAX_TYPE_DEPTH + 1;
        assert_eq!(Element::new(ty), Err(HeadingError::TooDeep { depth }));
    }

    #[test]
    fn too_large_is_refused_past_the_limit() {
        // A heading's size is 1 and 2 for each attribute, so this one's is
        // one less than the limit.
        let attrs =
            (0..MAX_TYPE_SIZE / 2 - 1).map(|i| (Name::new(format!("a{i}")), IntType::I8.into()));
        let h = Heading::new(attrs).unwrap();
        assert_eq!(h.size(), MAX_TYPE_SIZE - 1);
        let at_limit = Element::new(Type::Relation(h)).unwrap();
        assert_eq!(at_limit.size(), MAX_TYPE_SIZE);
        let size = MAX_TYPE_SIZE + 1;
        assert_eq!(
            Element::new(Type::Array(at_limit)),
            Err(HeadingError::TooLarge { size })
        );
    }
}
