//! Inlining: replaces each call of a user-defined operator with its body,
//! the parameters replaced by the call's arguments.
//!
//! ```text
//!   OPERATOR FULL_NAME (F CHAR, L CHAR) RETURNS CHAR;
//!     RETURN F || " " || L;
//!   END OPERATOR;
//!
//!   FULL_NAME(first, UPPER(last))
//!          │
//!          ▼ inline()
//!   first || " " || UPPER(last)      (built-ins only; spans of the call)
//! ```
//!
//! It runs after type checking and before lowering, so users see type
//! errors against the call as written. The engine sees only built-ins, so it
//! can optimise straight through user-defined operators: a filter on one is
//! an ordinary filter.
//!
//! Every node taken from an operator's body gets the call's span: the body's
//! own spans point into the source of the `OPERATOR` statement, not into the
//! statement being run.
//!
//! Expansion can grow without bound: an operator that uses its parameter
//! twice doubles its argument, and such operators can be stacked. Limits on
//! nesting, depth, nodes and copied bytes keep a hostile definition from
//! exhausting memory or the stack, which everything after this pass needs,
//! since it all recurses over the tree. Depth is checked on the way down as
//! well as on the way up, so this pass's own recursion is bounded too. Nodes
//! and bytes count only what expansion adds: an expression without user
//! calls passes through whatever its size.
//!
//! PoC shortcut: an argument used several times is copied, so it is also
//! computed several times, unless the engine notices the common
//! subexpression.

use crate::Span;
use crate::ir::{ScalarExpr, ScalarExprKind};
use crate::operators;
use crate::typecheck::{Catalog, TypeError};
use crate::types::{ScalarType, Value};

/// How deeply calls of user-defined operators may nest, counting calls
/// within operator bodies.
pub const MAX_NESTING: usize = 32;
/// The deepest expression tree that inlining may produce: the same as the
/// parser allows, since the engine sees no difference.
pub const MAX_DEPTH: usize = crate::ir::MAX_DEPTH;
/// The most nodes that inlining one expression may build, counting every
/// copy of an argument. This bounds the work, not just the result.
pub const MAX_NODES: usize = 10_000;
/// The most bytes of literals that copying arguments may duplicate.
pub const MAX_BYTES: usize = 1 << 20;

/// Expands every call of a user-defined operator in `e`. `e` must have
/// passed the type checker against the same catalog.
pub fn inline(e: &ScalarExpr, cat: &dyn Catalog) -> Result<ScalarExpr> {
    let mut inliner = Inliner {
        cat,
        nodes: 0,
        bytes: 0,
    };
    Ok(inliner.expr(e, None, 0, 0)?.expr)
}

/// An expression with the size and depth of its tree.
#[derive(Clone)]
struct Built {
    expr: ScalarExpr,
    nodes: usize,
    depth: usize,
}

/// The size and depth of a subtree.
type Stats = (usize, usize);

impl Built {
    fn stats(&self) -> Stats {
        (self.nodes, self.depth)
    }
}

/// The call whose body is being expanded.
struct Frame<'f> {
    params: &'f [(String, ScalarType)],
    args: &'f [Built],
    span: Span,
}

struct Inliner<'a> {
    cat: &'a dyn Catalog,
    nodes: usize,
    bytes: usize,
}

impl Inliner<'_> {
    /// `above` counts the nodes being built above `e`: each becomes an
    /// ancestor of what `e` expands to.
    fn expr(
        &mut self,
        e: &ScalarExpr,
        frame: Option<&Frame>,
        nesting: usize,
        above: usize,
    ) -> Result<Built> {
        // Inside a body, everything takes the span of the outermost call.
        let span = frame.map_or(e.span, |f| f.span);
        if above >= MAX_DEPTH {
            return too_deep(span);
        }
        let below = above + 1;
        let (kind, children): (ScalarExprKind, Vec<Stats>) = match &e.kind {
            ScalarExprKind::Attr(name) => {
                if let Some(f) = frame {
                    let i = f.params.iter().position(|(p, _)| p == name);
                    let arg = &f.args[i.expect("operator bodies refer only to parameters")];
                    return self.grow(arg, span);
                }
                (ScalarExprKind::Attr(name.clone()), vec![])
            }
            ScalarExprKind::Literal(v) => (ScalarExprKind::Literal(v.clone()), vec![]),
            ScalarExprKind::Not(inner) => {
                let [inner] = self.children([inner], frame, nesting, below)?;
                let stats = vec![inner.stats()];
                (ScalarExprKind::Not(Box::new(inner.expr)), stats)
            }
            ScalarExprKind::Neg(inner) => {
                let [inner] = self.children([inner], frame, nesting, below)?;
                let stats = vec![inner.stats()];
                (ScalarExprKind::Neg(Box::new(inner.expr)), stats)
            }
            ScalarExprKind::Binary(op, l, r) => {
                let [l, r] = self.children([l, r], frame, nesting, below)?;
                let stats = vec![l.stats(), r.stats()];
                (
                    ScalarExprKind::Binary(*op, Box::new(l.expr), Box::new(r.expr)),
                    stats,
                )
            }
            ScalarExprKind::Call(name, args) => {
                let args = args
                    .iter()
                    .map(|a| self.expr(a, frame, nesting, below))
                    .collect::<Result<Vec<_>>>()?;
                if operators::builtin(name).is_some() {
                    let stats = args.iter().map(Built::stats).collect();
                    let args = args.into_iter().map(|a| a.expr).collect();
                    let kind = ScalarExprKind::Call(name.clone(), args);
                    return self.node(span, kind, stats, frame.is_some());
                }
                let Some(def) = self.cat.operator(name) else {
                    return err(span, format!("no operator named `{name}`"));
                };
                if nesting >= MAX_NESTING {
                    return err(
                        span,
                        format!(
                            "calls of user-defined operators nest more than {MAX_NESTING} deep"
                        ),
                    );
                }
                let frame = Frame {
                    params: &def.params,
                    args: &args,
                    span,
                };
                // The body replaces the call: no node of its own.
                return self.expr(&def.body, Some(&frame), nesting + 1, above);
            }
        };
        self.node(span, kind, children, frame.is_some())
    }

    fn children<const N: usize>(
        &mut self,
        exprs: [&ScalarExpr; N],
        frame: Option<&Frame>,
        nesting: usize,
        above: usize,
    ) -> Result<[Built; N]> {
        let mut out = Vec::with_capacity(N);
        for e in exprs {
            out.push(self.expr(e, frame, nesting, above)?);
        }
        Ok(out.try_into().unwrap_or_else(|_| unreachable!()))
    }

    /// A new node over children with the given sizes and depths, `expanded`
    /// if it comes from an operator's body.
    fn node(
        &mut self,
        span: Span,
        kind: ScalarExprKind,
        children: Vec<Stats>,
        expanded: bool,
    ) -> Result<Built> {
        let built = Built {
            expr: ScalarExpr { kind, span },
            nodes: 1 + children.iter().map(|c| c.0).sum::<usize>(),
            depth: 1 + children.iter().map(|c| c.1).max().unwrap_or(0),
        };
        self.nodes += usize::from(expanded);
        self.check(built, span)
    }

    /// A copy of an argument, substituted for a parameter. The bytes are
    /// charged before the copy is made.
    fn grow(&mut self, arg: &Built, span: Span) -> Result<Built> {
        self.nodes += arg.nodes;
        self.bytes += literal_bytes(&arg.expr);
        if self.bytes > MAX_BYTES {
            return err(
                span,
                format!("expanding operator calls here copies more than {MAX_BYTES} bytes"),
            );
        }
        self.check(arg.clone(), span)
    }

    fn check(&self, built: Built, span: Span) -> Result<Built> {
        if self.nodes > MAX_NODES {
            return err(
                span,
                format!("expanding operator calls here gives more than {MAX_NODES} nodes"),
            );
        }
        if built.depth > MAX_DEPTH {
            return too_deep(span);
        }
        Ok(built)
    }
}

/// The bytes held by the literals in `e`.
fn literal_bytes(e: &ScalarExpr) -> usize {
    match &e.kind {
        ScalarExprKind::Literal(Value::Char(s)) => s.len(),
        ScalarExprKind::Attr(_) | ScalarExprKind::Literal(_) => 0,
        ScalarExprKind::Not(e) | ScalarExprKind::Neg(e) => literal_bytes(e),
        ScalarExprKind::Binary(_, l, r) => literal_bytes(l) + literal_bytes(r),
        ScalarExprKind::Call(_, args) => args.iter().map(literal_bytes).sum(),
    }
}

fn too_deep<T>(span: Span) -> Result<T> {
    err(
        span,
        format!("expanding operator calls here nests more than {MAX_DEPTH} deep"),
    )
}

type Result<T> = std::result::Result<T, TypeError>;

fn err<T>(span: Span, message: String) -> Result<T> {
    Err(TypeError { message, span })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BinOp, OperatorDef, RelvarDef};
    use std::collections::HashMap;

    struct Ops(HashMap<String, OperatorDef>);
    impl Catalog for Ops {
        fn relvar(&self, _: &str) -> Option<RelvarDef> {
            None
        }
        fn operator(&self, name: &str) -> Option<OperatorDef> {
            self.0.get(name).cloned()
        }
    }

    fn at(kind: ScalarExprKind, span: Span) -> ScalarExpr {
        ScalarExpr { kind, span }
    }
    fn sc(kind: ScalarExprKind) -> ScalarExpr {
        at(kind, Span::NONE)
    }
    fn attr(n: &str) -> ScalarExpr {
        sc(ScalarExprKind::Attr(n.into()))
    }
    fn int(i: i64) -> ScalarExpr {
        sc(ScalarExprKind::Literal(Value::Integer(i)))
    }
    fn call(name: &str, args: Vec<ScalarExpr>) -> ScalarExpr {
        sc(ScalarExprKind::Call(name.into(), args))
    }
    fn add(l: ScalarExpr, r: ScalarExpr) -> ScalarExpr {
        sc(ScalarExprKind::Binary(BinOp::Add, Box::new(l), Box::new(r)))
    }
    fn op(name: &str, body: ScalarExpr) -> (String, OperatorDef) {
        let def = OperatorDef {
            name: name.into(),
            params: vec![("X".into(), ScalarType::Integer)],
            returns: ScalarType::Integer,
            body,
        };
        (name.into(), def)
    }

    /// Drops spans, to compare shapes.
    fn shape(e: &ScalarExpr) -> String {
        format!("{:?}", e.kind).replace("span: Span { start: 0, end: 0 }, ", "")
    }

    #[test]
    fn calls_become_their_bodies() {
        // INC(X) = X + 1; TWICE(X) = INC(INC(X)), which calls ABS too.
        let ops = Ops(HashMap::from([
            op("INC", add(attr("X"), int(1))),
            op(
                "TWICE",
                call("ABS", vec![call("INC", vec![call("INC", vec![attr("X")])])]),
            ),
        ]));
        let e = call("TWICE", vec![add(attr("a"), int(2))]);
        let want = call(
            "ABS",
            vec![add(add(add(attr("a"), int(2)), int(1)), int(1))],
        );
        assert_eq!(shape(&inline(&e, &ops).unwrap()), shape(&want));
    }

    #[test]
    fn body_nodes_take_the_span_of_the_call() {
        let ops = Ops(HashMap::from([op("INC", add(attr("X"), int(1)))]));
        let call_span = Span::new(10, 16);
        let arg_span = Span::new(14, 15);
        let e = at(
            ScalarExprKind::Call(
                "INC".into(),
                vec![at(ScalarExprKind::Attr("a".into()), arg_span)],
            ),
            call_span,
        );
        let out = inline(&e, &ops).unwrap();
        assert_eq!(out.span, call_span);
        let ScalarExprKind::Binary(_, l, r) = out.kind else {
            panic!()
        };
        assert_eq!(l.span, arg_span, "the argument keeps its own span");
        assert_eq!(r.span, call_span);
    }

    #[test]
    fn expansion_is_bounded() {
        // DOUBLE_n(X) = DOUBLE_{n-1}(X) + DOUBLE_{n-1}(X): 2^n nodes.
        let mut defs = HashMap::from([op("D0", attr("X"))]);
        for n in 1..=20 {
            let prev = || call(&format!("D{}", n - 1), vec![attr("X")]);
            defs.extend([op(&format!("D{n}"), add(prev(), prev()))]);
        }
        let ops = Ops(defs);
        let e = inline(&call("D20", vec![attr("a")]), &ops).unwrap_err();
        assert!(e.message.contains("more than 10000 nodes"), "{}", e.message);

        // CHAIN_n(X) = CHAIN_{n-1}(X): no growth, but nests deeply.
        let mut defs = HashMap::from([op("C0", attr("X"))]);
        for n in 1..=100 {
            defs.extend([op(
                &format!("C{n}"),
                call(&format!("C{}", n - 1), vec![attr("X")]),
            )]);
        }
        let ops = Ops(defs);
        assert!(inline(&call("C30", vec![attr("a")]), &ops).is_ok());
        let e = inline(&call("C100", vec![attr("a")]), &ops).unwrap_err();
        assert!(
            e.message.contains("nest more than 32 deep"),
            "{}",
            e.message
        );

        // DEEP_n(X) = DEEP_{n-1}(X) + 1 + ... + 1: a deep tree from few calls.
        let deep = |ones: usize, levels: usize| {
            let mut defs = HashMap::from([op("P0", attr("X"))]);
            for n in 1..=levels {
                let prev = call(&format!("P{}", n - 1), vec![attr("X")]);
                let body = (0..ones).fold(prev, |acc, _| add(acc, int(1)));
                defs.extend([op(&format!("P{n}"), body)]);
            }
            Ops(defs)
        };
        let ops = deep(30, 3);
        assert!(inline(&call("P2", vec![attr("a")]), &ops).is_ok());
        let e = inline(&call("P3", vec![attr("a")]), &ops).unwrap_err();
        assert!(
            e.message.contains("nests more than 64 deep"),
            "{}",
            e.message
        );
        // Stopped on the way down: walking all 1920 levels first would
        // overflow the stack before the depth on the way up was checked.
        let ops = deep(60, 32);
        let e = inline(&call("P32", vec![attr("a")]), &ops).unwrap_err();
        assert!(
            e.message.contains("nests more than 64 deep"),
            "{}",
            e.message
        );
    }

    #[test]
    fn copied_bytes_are_bounded() {
        // DUP(X) = X || X, applied five times to a 64 KiB literal: 2 MiB.
        let concat = |l, r| {
            sc(ScalarExprKind::Binary(
                BinOp::Concat,
                Box::new(l),
                Box::new(r),
            ))
        };
        let ops = Ops(HashMap::from([op("DUP", concat(attr("X"), attr("X")))]));
        let big = sc(ScalarExprKind::Literal(Value::Char("x".repeat(1 << 16))));
        let dup = |n: usize| (0..n).fold(big.clone(), |acc, _| call("DUP", vec![acc]));
        assert!(inline(&dup(3), &ops).is_ok());
        let e = inline(&dup(5), &ops).unwrap_err();
        assert!(e.message.contains("copies more than"), "{}", e.message);
    }

    #[test]
    fn expressions_without_user_calls_pass_whatever_their_size() {
        // A balanced tree of 2^15 additions: wide, but shallow.
        let wide = (0..15).fold(int(1), |acc, _| add(acc.clone(), acc));
        let ops = Ops(HashMap::new());
        assert!(inline(&wide, &ops).is_ok());
    }
}
