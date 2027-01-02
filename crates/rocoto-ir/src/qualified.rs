// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! The name of something in the catalog: a type, a relvar, a constant
//! (§9, §12.1). It is a path, from the outermost namespace in:
//!
//! ```text
//!   qty          [qty]
//!   app::users   [app, users]
//! ```
//!
//! It is the name as resolved, not as written: which namespace a name
//! written alone is in, or what `use` made it stand for, is for the
//! checker. Types and values have a name each way, so one name can be a
//! type's and a relvar's at once, as `type s = …; let s: relation { … }`.

use std::fmt;
use std::sync::Arc;

use crate::name::Name;

/// A catalog object's name: its path, as `qty` or `app::qty`, resolved.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct QualifiedName {
    path: Arc<[Name]>,
}

impl QualifiedName {
    /// The name made of `path`, or `None` if it is empty.
    ///
    /// ```
    /// use rocoto_ir::QualifiedName;
    ///
    /// let n = QualifiedName::new(["app".into(), "qty".into()]).unwrap();
    /// assert_eq!(n.to_string(), "app::qty");
    /// assert!(QualifiedName::new([]).is_none());
    /// ```
    pub fn new(path: impl IntoIterator<Item = Name>) -> Option<Self> {
        let path: Arc<[Name]> = path.into_iter().collect();
        (!path.is_empty()).then_some(QualifiedName { path })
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

impl From<Name> for QualifiedName {
    fn from(name: Name) -> Self {
        QualifiedName {
            path: Arc::new([name]),
        }
    }
}

impl From<&str> for QualifiedName {
    fn from(name: &str) -> Self {
        Name::from(name).into()
    }
}

impl fmt::Display for QualifiedName {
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
