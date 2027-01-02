// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Expressions (§6, §7.1), and how tightly their operators bind (§6.3).
//!
//! Every operator's precedence comes from one table, [`Prec`], which the
//! parser and the printer both read, so they can't disagree about how
//! `a - b * c` groups.

use rocoto_ir::{Name, Span};

use super::braces::{BraceForm, Entry, Tuple};
use super::clause::Clause;
use super::closure::Closure;
use super::control::{For, If, Match, While};
use super::pattern::Pattern;
use super::postfix::{Call, Field, Index, MethodCall};
use super::stmt::{Block, Stmt};
use super::string::Str;
use crate::lexer::Radix;
use crate::stack;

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
    /// `true` or `false`, `bool`'s two values (§2).
    Bool(bool),
    /// A string, such as `"total: #{n}"` or `r"C:\temp"`.
    Str(Str),
    /// Bytes, such as `b"\x7fELF"` or `br"\d"`.
    Bytes(Vec<u8>),
    /// `{ let x = 1; x + 1 }` (§10).
    Block(Block),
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
    /// `a.f`.
    Field(Field),
    /// `f(a, b)`.
    Call(Call),
    /// `a.f(b)`.
    MethodCall(MethodCall),
    /// `a[i]`.
    Index(Index),
    /// `a { … }` (§7.2).
    BraceForm(BraceForm),
    /// `{ … }` or `tuple { … }` (§5).
    Tuple(Tuple),
    /// `if c { … } else { … }` (§6.1).
    If(If),
    /// `while c { … }` (§10).
    While(While),
    /// `match e { p => x, … }` (§6.2).
    Match(Match),
    /// `for p in e { … }` (§3.8).
    For(For),
    /// `break`, which leaves the innermost loop (§3.8).
    Break,
    /// `continue`, which goes on to the innermost loop's next turn.
    Continue,
    /// `return`, with the value to return, if one is written (§10).
    Return(Option<Box<Expr>>),
    /// `|p, q: T| e` (§10).
    Closure(Closure),
    /// A clause, such as `r where p` (§6.3).
    Clause(Clause),
    /// `x is p`: whether `x` matches the pattern `p` (§6.2).
    Is {
        /// What is tested.
        value: Box<Expr>,
        /// What it must match.
        pattern: Box<Pattern>,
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
/// (whose levels count the other way, from the tightest).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Prec {
    /// Level 13: `return` and closures, and later `commit` and
    /// `rollback`, prefix forms whose operand reaches as far to the right
    /// as it can.
    Reach,
    /// Level 12: the clauses, such as `where`, which apply to everything
    /// before them.
    Clause,
    /// `or`.
    Or,
    /// `and`.
    And,
    /// `not`.
    Not,
    /// The comparisons and `is`, which do not chain.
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
    /// `a.f`, `a.f(…)`, `f(…)` and `a[i]`, which apply to what is
    /// directly before them.
    Postfix,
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

impl Expr {
    /// The expressions directly inside this one, left to right.
    ///
    /// ```
    /// use rocoto_syntax::parse_expr;
    ///
    /// let e = parse_expr("f(a, b + c)").unwrap();
    /// assert_eq!(e.children().len(), 3);
    /// ```
    pub fn children(&self) -> Vec<&Expr> {
        match &self.kind {
            ExprKind::Path(_)
            | ExprKind::Number(_)
            | ExprKind::Param(_)
            | ExprKind::SelfValue
            | ExprKind::Bool(_)
            | ExprKind::Bytes(_)
            | ExprKind::Break
            | ExprKind::Continue => vec![],
            ExprKind::Unary { operand, .. } => vec![operand],
            ExprKind::Binary { lhs, rhs, .. } => vec![lhs, rhs],
            ExprKind::Field(f) => vec![&f.base],
            ExprKind::Call(c) => std::iter::once(&*c.callee).chain(&c.args).collect(),
            ExprKind::MethodCall(m) => std::iter::once(&*m.receiver).chain(&m.args).collect(),
            ExprKind::Index(i) => vec![&i.base, &i.index],
            ExprKind::BraceForm(b) => std::iter::once(&*b.base)
                .chain(b.entries.iter().filter_map(Entry::value))
                .collect(),
            ExprKind::Tuple(t) => t.entries.iter().filter_map(Entry::value).collect(),
            ExprKind::Str(s) => s.interps().collect(),
            ExprKind::Block(b) => b
                .stmts
                .iter()
                .flat_map(Stmt::exprs)
                .chain(b.value.as_deref())
                .collect(),
            ExprKind::If(i) => i.exprs().collect(),
            ExprKind::While(w) => vec![&w.cond, &w.body],
            ExprKind::For(f) => vec![&f.iter, &f.body],
            ExprKind::Return(value) => value.iter().map(|v| &**v).collect(),
            ExprKind::Match(m) => m.exprs().collect(),
            // A pattern is no expression: it is compared whole, below.
            ExprKind::Is { value, .. } => vec![value],
            // The parameters are patterns and types, compared whole.
            ExprKind::Closure(c) => vec![&c.body],
            ExprKind::Clause(c) => std::iter::once(&*c.base).chain(c.operands()).collect(),
        }
    }

    /// Whether `self` and `other` are the same tree, wherever each was
    /// written: what printing then parsing must keep.
    ///
    /// ```
    /// use rocoto_syntax::parse_expr;
    ///
    /// let a = parse_expr("(a + b) * c").unwrap();
    /// assert!(a.same_tree(&parse_expr("( a+b )*c").unwrap()));
    /// assert!(!a.same_tree(&parse_expr("a + b * c").unwrap()));
    /// // Names and operators count, not only the shape.
    /// let field = parse_expr("t.a").unwrap();
    /// assert!(!field.same_tree(&parse_expr("t.b").unwrap()));
    /// assert!(!field.same_tree(&parse_expr("t.a()").unwrap()));
    /// let method = parse_expr("t.a()").unwrap();
    /// assert!(!method.same_tree(&parse_expr("t.b()").unwrap()));
    /// assert!(!method.same_tree(&parse_expr("t.a(x)").unwrap()));
    /// assert!(!parse_expr("-a").unwrap().same_tree(&parse_expr("not a").unwrap()));
    /// assert!(!parse_expr("f(x)").unwrap().same_tree(&parse_expr("f[x]").unwrap()));
    /// let t = parse_expr("t { a, b: 1, ... }").unwrap();
    /// assert!(!t.same_tree(&parse_expr("t { a, c: 1, ... }").unwrap()));
    /// assert!(!t.same_tree(&parse_expr("t { a, b: 1, ...c }").unwrap()));
    /// assert!(!t.same_tree(&parse_expr("t { a, b: 1 }").unwrap()));
    /// assert!(!t.same_tree(&parse_expr("{ a, b: 1, ... }").unwrap()));
    /// assert!(!parse_expr("{ a }").unwrap().same_tree(&parse_expr("{ b }").unwrap()));
    /// let s = parse_expr(r#""a#{x}b""#).unwrap();
    /// assert!(s.same_tree(&parse_expr(r#""\u{61}#{(x)}b""#).unwrap()));
    /// assert!(!s.same_tree(&parse_expr(r#""a#{y}b""#).unwrap()));
    /// assert!(!s.same_tree(&parse_expr(r#""a#{x}c""#).unwrap()));
    /// assert!(!s.same_tree(&parse_expr(r#""a#{x}""#).unwrap()));
    /// assert!(!s.same_tree(&parse_expr(r#""a#{x}#{x}""#).unwrap()));
    /// assert!(!s.same_tree(&parse_expr(r##""#{a}#{x}b""##).unwrap()));
    /// assert!(!t.same_tree(&parse_expr("t { a: a, b: 1, ... }").unwrap()));
    /// assert!(!t.same_tree(&parse_expr("t { c, b: 1, ... }").unwrap()));
    /// let spreads = parse_expr("t { ...a, ... }").unwrap();
    /// assert!(!spreads.same_tree(&parse_expr("t { ..., ...a }").unwrap()));
    /// let except = parse_expr("t { ... except { a } }").unwrap();
    /// assert!(!except.same_tree(&parse_expr("t { ... except { b } }").unwrap()));
    /// assert!(!except.same_tree(&parse_expr("t { ... except { a, b } }").unwrap()));
    /// let block = parse_expr("{ let x = 1; x }").unwrap();
    /// assert!(block.same_tree(&parse_expr("{let x=(1);(x)}").unwrap()));
    /// assert!(!block.same_tree(&parse_expr("{ let x = 1; x; }").unwrap()));
    /// assert!(!block.same_tree(&parse_expr("{ let y = 1; x }").unwrap()));
    /// assert!(!block.same_tree(&parse_expr("{ x }").unwrap()));
    /// assert!(!block.same_tree(&parse_expr("{ let x = 1; let x = 1; x }").unwrap()));
    /// assert!(!block.same_tree(&parse_expr("{ let x = 2; x }").unwrap()));
    /// ```
    pub fn same_tree(&self, other: &Expr) -> bool {
        stack::guard(|| self.same_node(other))
    }

    /// The body of [`Expr::same_tree`], for one node.
    fn same_node(&self, other: &Expr) -> bool {
        let here = match (&self.kind, &other.kind) {
            (ExprKind::Unary { op, .. }, ExprKind::Unary { op: o, .. }) => op == o,
            (ExprKind::Binary { op, .. }, ExprKind::Binary { op: o, .. }) => op == o,
            (ExprKind::Field(a), ExprKind::Field(b)) => a.field.name == b.field.name,
            (ExprKind::Is { pattern: a, .. }, ExprKind::Is { pattern: b, .. }) => a.same_tree(b),
            (ExprKind::For(a), ExprKind::For(b)) => a.pattern.same_tree(&b.pattern),
            // The same clause: its operands are the children.
            (ExprKind::Clause(a), ExprKind::Clause(b)) => {
                std::mem::discriminant(&a.kind) == std::mem::discriminant(&b.kind)
            }
            (ExprKind::Closure(a), ExprKind::Closure(b)) => {
                a.params.len() == b.params.len()
                    && a.params.iter().zip(&b.params).all(|(x, y)| {
                        x.pattern.same_tree(&y.pattern)
                            && match (&x.ty, &y.ty) {
                                (Some(s), Some(t)) => s.same_tree(t),
                                (s, t) => s.is_none() && t.is_none(),
                            }
                    })
            }
            // The same patterns, and guards in the same arms: the guards
            // and bodies are the children, compared below. Every arm has
            // a child, so with the guards the same, a match with more
            // arms has more children.
            (ExprKind::Match(a), ExprKind::Match(b)) => a.arms.iter().zip(&b.arms).all(|(x, y)| {
                x.pattern.same_tree(&y.pattern) && x.guard.is_some() == y.guard.is_some()
            }),
            (ExprKind::MethodCall(a), ExprKind::MethodCall(b)) => a.method.name == b.method.name,
            (ExprKind::BraceForm(a), ExprKind::BraceForm(b)) => same_shape(&a.entries, &b.entries),
            (ExprKind::Tuple(a), ExprKind::Tuple(b)) => same_shape(&a.entries, &b.entries),
            (ExprKind::Str(a), ExprKind::Str(b)) => a.same_text(b),
            (ExprKind::Block(a), ExprKind::Block(b)) => {
                a.value.is_some() == b.value.is_some()
                    && a.stmts.len() == b.stmts.len()
                    && a.stmts.iter().zip(&b.stmts).all(|(x, y)| x.same_shape(y))
            }
            // An `if` has two children for each branch, and one for an
            // `else`, so the same number of children is the same shape.
            (ExprKind::Call(_), ExprKind::Call(_))
            | (ExprKind::Index(_), ExprKind::Index(_))
            | (ExprKind::If(_), ExprKind::If(_))
            | (ExprKind::While(_), ExprKind::While(_))
            | (ExprKind::Return(_), ExprKind::Return(_)) => true,
            // The rest hold no expressions, so compare whole.
            (
                a @ (ExprKind::Path(_)
                | ExprKind::Number(_)
                | ExprKind::Param(_)
                | ExprKind::SelfValue
                | ExprKind::Bool(_)
                | ExprKind::Bytes(_)
                | ExprKind::Break
                | ExprKind::Continue),
                b,
            ) => a == b,
            _ => false,
        };
        let (xs, ys) = (self.children(), other.children());
        here && xs.len() == ys.len() && xs.iter().zip(&ys).all(|(x, y)| x.same_tree(y))
    }
}

/// Whether two lists of entries are the same but for their values.
fn same_shape(a: &[Entry], b: &[Entry]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.same_shape(y))
}

impl Prec {
    /// The level that binds next most tightly: what the right operand of
    /// a left-grouping operator of this level may be without parentheses.
    pub fn tighter(self) -> Prec {
        match self {
            Prec::Reach => Prec::Clause,
            Prec::Clause => Prec::Or,
            Prec::Or => Prec::And,
            Prec::And => Prec::Not,
            Prec::Not => Prec::Compare,
            Prec::Compare => Prec::Range,
            Prec::Range => Prec::Coalesce,
            Prec::Coalesce => Prec::Matching,
            Prec::Matching => Prec::Add,
            Prec::Add => Prec::Mul,
            Prec::Mul => Prec::Prefix,
            Prec::Prefix => Prec::Postfix,
            Prec::Postfix | Prec::Atom => Prec::Atom,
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
        assert_eq!(Prec::Prefix.tighter(), Prec::Postfix);
        assert_eq!(Prec::Postfix.tighter(), Prec::Atom);
        assert_eq!(Prec::Atom.tighter(), Prec::Atom);
        // Levels 13 and 12 have no operators, only prefix forms and
        // clauses.
        assert_eq!(Prec::Reach.tighter(), Prec::Clause);
        assert_eq!(Prec::Clause.tighter(), Prec::Or);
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
