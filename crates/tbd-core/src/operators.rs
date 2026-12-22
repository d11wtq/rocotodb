//! Read-only scalar operators: the registry that operator calls resolve
//! against.
//!
//! An operator call in the IR names its operator, `LENGTH(name)`, and the
//! type checker resolves that name here. Each language layer meets the
//! registry at a different point:
//!
//! ```text
//!  tbd-lang                tbd-core                       tbd-exec
//!  ─────────               ──────────────────────         ──────────────────
//!  LENGTH(name)   ──►  Call("LENGTH", [name])
//!                          │
//!                          ▼ typecheck: resolve()
//!                      Operator::Builtin(Length)  ──►  character_length(name)
//!                      sig: (CHAR) -> INTEGER          cast to Int64
//! ```
//!
//! The type checker needs only a [`Signature`]. Lowering needs to know
//! *which* operator to run. Built-ins are a closed enum, so `tbd-exec` must
//! lower every one of them or fail to compile.
//!
//! User-defined operators resolve here too, from the catalog. Their
//! signatures are checked the same way. Before lowering, [`crate::inline`]
//! replaces each call of one with its body, so execution only ever sees
//! built-ins.
//!
//! So do selectors: a user-defined type's name is the operator that builds
//! its values, `POINT(1, 2)`. The `THE_` operators that read components are
//! resolved by the type checker from their argument's type, since one name
//! like `THE_X` can apply to several types.
//!
//! PoC shortcut: no overloading. One name, one signature. Tutorial D allows
//! several operators with the same name and different parameter types, which
//! user-defined types will need (e.g. `=` per type). Resolution will then
//! pick by argument types, and the checked IR will record the choice.

use crate::ir::OperatorDef;
use crate::typecheck::Catalog;
use crate::types::{ScalarType, UserType};

/// The parameter and result types of an operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub params: Vec<ScalarType>,
    pub returns: ScalarType,
}

/// What an operator name resolves to.
#[derive(Debug, Clone, PartialEq)]
pub enum Operator {
    Builtin(Builtin),
    User(OperatorDef),
    /// The selector of a user-defined type.
    Selector(UserType),
}

impl Operator {
    pub fn signature(&self) -> Signature {
        match self {
            Operator::Builtin(b) => b.signature(),
            Operator::User(def) => Signature {
                params: def.params.iter().map(|(_, t)| t.clone()).collect(),
                returns: def.returns.clone(),
            },
            Operator::Selector(t) => Signature {
                params: t.components.iter().map(|(_, t)| t.clone()).collect(),
                returns: ScalarType::User(Box::new(t.clone())),
            },
        }
    }
}

/// The built-in operators that are called by name.
///
/// Infix and prefix operators (`+`, `=`, `NOT`, `||`) have their own IR
/// nodes for now. They move here once overloading exists, so that a
/// user-defined type can define its own `=` and `<`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Builtin {
    /// `LENGTH(CHAR) -> INTEGER`, in characters (Unicode scalar values).
    Length,
    /// `UPPER(CHAR) -> CHAR`
    Upper,
    /// `LOWER(CHAR) -> CHAR`
    Lower,
    /// `ABS(INTEGER) -> INTEGER`
    Abs,
}

impl Builtin {
    pub const ALL: [Builtin; 4] = [
        Builtin::Length,
        Builtin::Upper,
        Builtin::Lower,
        Builtin::Abs,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Builtin::Length => "LENGTH",
            Builtin::Upper => "UPPER",
            Builtin::Lower => "LOWER",
            Builtin::Abs => "ABS",
        }
    }

    pub fn signature(self) -> Signature {
        use ScalarType::*;
        let (params, returns) = match self {
            Builtin::Length => (vec![Char], Integer),
            Builtin::Upper | Builtin::Lower => (vec![Char], Char),
            Builtin::Abs => (vec![Integer], Integer),
        };
        Signature { params, returns }
    }
}

/// Resolves an operator name: built-ins first, then the catalog's operators
/// and types. Names are case-sensitive, like keywords.
pub fn resolve(name: &str, cat: &dyn Catalog) -> Option<Operator> {
    builtin(name)
        .map(Operator::Builtin)
        .or_else(|| cat.operator(name).map(Operator::User))
        .or_else(|| cat.user_type(name).map(Operator::Selector))
}

pub fn builtin(name: &str) -> Option<Builtin> {
    Builtin::ALL.into_iter().find(|b| b.name() == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_resolves_by_its_name() {
        for b in Builtin::ALL {
            assert_eq!(builtin(b.name()), Some(b));
        }
        assert_eq!(builtin("length"), None);
        assert_eq!(builtin("NOPE"), None);
    }
}
