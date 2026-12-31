// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Expressions (§6, §7.1), and how tightly their operators bind (§6.3).
//!
//! Every operator's precedence comes from one table, [`Prec`], which the
//! parser reads. A printer, to come, will read it too, so the two can't
//! disagree about how `a - b * c` groups.

use rocoto_ir::{Name, Span};

use crate::lexer::Radix;

/// An expression, and where it was written.
#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    /// What it is.
    pub kind: ExprKind,
    /// Where it was written, without any parentheses around it.
    pub span: Span,
}

/// What an expression is.
#[derive(Clone, Debug, PartialEq)]
pub enum ExprKind {
    /// A name, or a path such as `arrow::flint`.
    Path(Path),
    /// A number, such as `42`, `-12.50` or `1e6`.
    Number(Number),
    /// A request parameter, `$name` (§13.1), without its `$`.
    Param(Name),
    /// `self`: the value inside a type's `where` (§3.2).
    SelfValue,
    /// `-a` or `not a`.
    Unary {
        /// Which.
        op: UnaryOp,
        /// What it applies to.
        operand: Box<Expr>,
    },
    /// `a op b`.
    Binary {
        /// Which.
        op: BinaryOp,
        /// The left operand.
        lhs: Box<Expr>,
        /// The right operand.
        rhs: Box<Expr>,
    },
}

/// A name, or names joined by `::`: `email`, `shared::email`,
/// `weapon::rifle`. A name that ends in `?` or `!` (§2) has it in its
/// text: `empty?`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Path {
    /// The names, outermost first. Never empty.
    pub segments: Vec<Name>,
}

/// A number as written. Its value isn't worked out here: a literal takes
/// the type it is expected to have (§2), which only the checker knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Number {
    /// Which kind of literal.
    pub kind: NumberKind,
    /// Whether a `-` was written directly before it, so `-128` is one
    /// literal, an `i8`, and not `128` negated (§2).
    pub negative: bool,
    /// Its text, without the `-`: `0xff`, `1_000`, `12.50`.
    pub text: String,
}

/// Which kind of number literal (§2, "Literals").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberKind {
    /// An integer, in a radix.
    Int(Radix),
    /// A point and no exponent: exact.
    Decimal,
    /// An exponent: a float.
    Float,
}

/// A prefix operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    /// `-a`.
    Neg,
    /// `not a`.
    Not,
}

/// An infix operator. Some mean one thing on scalars and another on
/// relations (§7.1), and the parser doesn't know which: `-` is
/// subtraction or difference, and [`BinaryOp::Sub`] is both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BinaryOp {
    /// `*`: multiplication, or product.
    Mul,
    /// `/`.
    Div,
    /// `&`: intersection.
    Intersect,
    /// `join`.
    Join,
    /// `left join`.
    LeftJoin,
    /// `full join`.
    FullJoin,
    /// `compose`.
    Compose,
    /// `+`.
    Add,
    /// `-`: subtraction, or difference.
    Sub,
    /// `|`: union.
    Union,
    /// `^`: exclusive or, or exclusive union.
    Xor,
    /// `=~`: matching, a semi-join.
    Matching,
    /// `!~`: not matching, an anti-join.
    NotMatching,
    /// `??`: the value inside an option, or else the right operand.
    Coalesce,
    /// `..`: a range that includes its end.
    Range,
    /// `..<`: a range that leaves out its end.
    RangeExclusive,
    /// `=`.
    Eq,
    /// `!=`.
    Ne,
    /// `<`: less, or proper subset.
    Lt,
    /// `<=`.
    Le,
    /// `>`.
    Gt,
    /// `>=`.
    Ge,
    /// `and`.
    And,
    /// `or`.
    Or,
}

/// How tightly an operator binds, loosest first, as in the table of §6.3
/// (whose levels count the other way, from the tightest). The levels
/// above `Or`, the clauses and closures, come with those forms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Prec {
    /// `or`.
    Or,
    /// `and`.
    And,
    /// `not`.
    Not,
    /// The comparisons, which do not chain.
    Compare,
    /// `..` and `..<`, which do not chain.
    Range,
    /// `??`, which groups from the right.
    Coalesce,
    /// `=~` and `!~`.
    Matching,
    /// `+`, `-`, `|` and `^`.
    Add,
    /// `*`, `/`, `&`, `join`, `left join`, `full join` and `compose`.
    Mul,
    /// Unary `-`.
    Prefix,
    /// A whole operand: a name, a literal, or anything parenthesized.
    Atom,
}

/// How a chain of operators of one level groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Assoc {
    /// `a - b - c` is `(a - b) - c`.
    Left,
    /// `a ?? b ?? c` is `a ?? (b ?? c)`.
    Right,
    /// `a < b < c` is an error.
    None,
}

impl Prec {
    /// The level that binds next most tightly: what the right operand of
    /// a left-grouping operator of this level may be without parentheses.
    pub fn tighter(self) -> Prec {
        match self {
            Prec::Or => Prec::And,
            Prec::And => Prec::Not,
            Prec::Not => Prec::Compare,
            Prec::Compare => Prec::Range,
            Prec::Range => Prec::Coalesce,
            Prec::Coalesce => Prec::Matching,
            Prec::Matching => Prec::Add,
            Prec::Add => Prec::Mul,
            Prec::Mul => Prec::Prefix,
            Prec::Prefix | Prec::Atom => Prec::Atom,
        }
    }
}

impl BinaryOp {
    /// Every operator.
    pub const ALL: [BinaryOp; 24] = {
        use BinaryOp::*;
        [
            Mul,
            Div,
            Intersect,
            Join,
            LeftJoin,
            FullJoin,
            Compose,
            Add,
            Sub,
            Union,
            Xor,
            Matching,
            NotMatching,
            Coalesce,
            Range,
            RangeExclusive,
            Eq,
            Ne,
            Lt,
            Le,
            Gt,
            Ge,
            And,
            Or,
        ]
    };

    /// How tightly it binds.
    pub fn prec(self) -> Prec {
        use BinaryOp::*;
        match self {
            Mul | Div | Intersect | Join | LeftJoin | FullJoin | Compose => Prec::Mul,
            Add | Sub | Union | Xor => Prec::Add,
            Matching | NotMatching => Prec::Matching,
            Coalesce => Prec::Coalesce,
            Range | RangeExclusive => Prec::Range,
            Eq | Ne | Lt | Le | Gt | Ge => Prec::Compare,
            And => Prec::And,
            Or => Prec::Or,
        }
    }

    /// How a chain of it groups. Operators of one level always group
    /// the same way.
    pub fn assoc(self) -> Assoc {
        match self.prec() {
            Prec::Coalesce => Assoc::Right,
            Prec::Range | Prec::Compare => Assoc::None,
            _ => Assoc::Left,
        }
    }

    /// How it is written.
    pub fn as_str(self) -> &'static str {
        use BinaryOp::*;
        match self {
            Mul => "*",
            Div => "/",
            Intersect => "&",
            Join => "join",
            LeftJoin => "left join",
            FullJoin => "full join",
            Compose => "compose",
            Add => "+",
            Sub => "-",
            Union => "|",
            Xor => "^",
            Matching => "=~",
            NotMatching => "!~",
            Coalesce => "??",
            Range => "..",
            RangeExclusive => "..<",
            Eq => "=",
            Ne => "!=",
            Lt => "<",
            Le => "<=",
            Gt => ">",
            Ge => ">=",
            And => "and",
            Or => "or",
        }
    }
}

impl UnaryOp {
    /// How tightly it binds: what its operand may be without parentheses.
    pub fn prec(self) -> Prec {
        match self {
            UnaryOp::Neg => Prec::Prefix,
            UnaryOp::Not => Prec::Not,
        }
    }

    /// How it is written.
    pub fn as_str(self) -> &'static str {
        match self {
            UnaryOp::Neg => "-",
            UnaryOp::Not => "not",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_follow_the_table_of_6_3() {
        // Tightest first, as §6.3 writes it.
        use BinaryOp::*;
        let levels = [
            [Mul, Div, Intersect, Join, LeftJoin, FullJoin, Compose].as_slice(),
            &[Add, Sub, Union, Xor],
            &[Matching, NotMatching],
            &[Coalesce],
            &[Range, RangeExclusive],
            &[Eq, Ne, Lt, Le, Gt, Ge],
            &[And],
            &[Or],
        ];
        let mut seen = 0;
        for pair in levels.windows(2) {
            // `not` sits between `and` and the comparisons.
            let next = match pair[1][0].prec().tighter() {
                Prec::Not => Prec::Compare,
                p => p,
            };
            assert_eq!(next, pair[0][0].prec());
        }
        for level in levels {
            for op in level {
                assert_eq!(op.prec(), level[0].prec(), "{op:?}");
                seen += 1;
            }
        }
        assert_eq!(seen, BinaryOp::ALL.len());
        assert_eq!(Prec::Mul.tighter(), UnaryOp::Neg.prec());
        assert_eq!(Prec::And.tighter(), UnaryOp::Not.prec());
        assert_eq!(UnaryOp::Not.prec().tighter(), Prec::Compare);
        assert_eq!(Prec::Prefix.tighter(), Prec::Atom);
        assert_eq!(Prec::Atom.tighter(), Prec::Atom);
    }

    #[test]
    fn only_coalesce_groups_from_the_right_and_only_ranges_and_comparisons_do_not_chain() {
        for op in BinaryOp::ALL {
            let expected = match op {
                BinaryOp::Coalesce => Assoc::Right,
                BinaryOp::Range | BinaryOp::RangeExclusive => Assoc::None,
                op if op.prec() == Prec::Compare => Assoc::None,
                _ => Assoc::Left,
            };
            assert_eq!(op.assoc(), expected, "{op:?}");
        }
    }
}
