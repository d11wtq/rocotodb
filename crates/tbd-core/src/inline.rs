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
//! nesting, depth, nodes and copied text keep a hostile definition from
//! exhausting memory or the stack, which everything after this pass needs,
//! since it all recurses over the tree. Depth is checked on the way down as
//! well as on the way up, and this pass's own recursion, which replaced
//! calls deepen but the output does not, has a limit of its own. Nodes and
//! text count only what expansion adds, charged before each copy: an
//! expression without user calls passes through whatever its size.
//!
//! PoC shortcut: an argument used several times is copied, so it is also
//! computed several times, unless the engine notices the common
//! subexpression.

use crate::Span;
use crate::ir::{OperatorBody, OperatorDef, ScalarExpr, ScalarExprKind};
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
/// The most bytes of text (literals and names) that expansion may copy.
pub const MAX_BYTES: usize = 1 << 20;
/// How deeply this pass may recurse. Calls are replaced by their bodies, so
/// they add to the recursion but not to the output's depth.
pub const MAX_WALK: usize = 2 * MAX_DEPTH;

/// Expands every call of a user-defined operator in `e`. `e` must have
/// passed the type checker against the same catalog.
pub fn inline(e: &ScalarExpr, cat: &dyn Catalog) -> Result<ScalarExpr> {
    let mut inliner = Inliner {
        cat,
        nodes: 0,
        bytes: 0,
    };
    let at = At {
        nesting: 0,
        above: 0,
        walk: 0,
    };
    Ok(inliner.expr(e, None, at)?.expr)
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

/// Refuses to go into one more body (an operator's or a constraint's)
/// past [`MAX_NESTING`].
fn nesting_ok(at: At, span: Span) -> Result<()> {
    if at.nesting >= MAX_NESTING {
        return err(
            span,
            format!("calls of user-defined operators nest more than {MAX_NESTING} deep"),
        );
    }
    Ok(())
}

/// Where the walk is.
#[derive(Clone, Copy)]
struct At {
    /// Calls of user-defined operators being expanded.
    nesting: usize,
    /// Nodes being built above this point: each becomes an ancestor of what
    /// it expands to.
    above: usize,
    /// Recursive calls of this pass.
    walk: usize,
}

impl At {
    /// Under a node being built.
    fn child(self) -> At {
        At {
            above: self.above + 1,
            walk: self.walk + 1,
            ..self
        }
    }
    /// In an argument of a call that the body replaces.
    fn arg(self) -> At {
        At {
            walk: self.walk + 1,
            ..self
        }
    }
    /// In the body of a called operator.
    fn body(self) -> At {
        At {
            nesting: self.nesting + 1,
            walk: self.walk + 1,
            ..self
        }
    }
}

struct Inliner<'a> {
    cat: &'a dyn Catalog,
    nodes: usize,
    bytes: usize,
}

impl Inliner<'_> {
    fn expr(&mut self, e: &ScalarExpr, frame: Option<&Frame>, at: At) -> Result<Built> {
        // Inside a body, everything takes the span of the outermost call.
        let span = frame.map_or(e.span, |f| f.span);
        if at.above >= MAX_DEPTH {
            return too_deep(span);
        }
        if at.walk >= MAX_WALK {
            return err(
                span,
                format!("expanding operator calls here goes more than {MAX_WALK} levels deep"),
            );
        }
        // Text copied out of a body is charged before it is copied.
        if frame.is_some() {
            self.charge(own_bytes(&e.kind), span)?;
        }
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
                let [inner] = self.children([inner], frame, at.child())?;
                let stats = vec![inner.stats()];
                (ScalarExprKind::Not(Box::new(inner.expr)), stats)
            }
            ScalarExprKind::Neg(inner) => {
                let [inner] = self.children([inner], frame, at.child())?;
                let stats = vec![inner.stats()];
                (ScalarExprKind::Neg(Box::new(inner.expr)), stats)
            }
            ScalarExprKind::Binary(op, l, r) => {
                let [l, r] = self.children([l, r], frame, at.child())?;
                let stats = vec![l.stats(), r.stats()];
                (
                    ScalarExprKind::Binary(*op, Box::new(l.expr), Box::new(r.expr)),
                    stats,
                )
            }
            ScalarExprKind::Possrep(fields) => {
                let mut stats = Vec::with_capacity(fields.len());
                let mut out = Vec::with_capacity(fields.len());
                for (c, e) in fields {
                    let b = self.expr(e, frame, at.child())?;
                    stats.push(b.stats());
                    out.push((c.clone(), b.expr));
                }
                (ScalarExprKind::Possrep(out), stats)
            }
            ScalarExprKind::Checked {
                value,
                condition,
                type_name,
            } => {
                let [value, condition] = self.children([value, condition], frame, at.child())?;
                let stats = vec![value.stats(), condition.stats()];
                let kind = ScalarExprKind::Checked {
                    value: Box::new(value.expr),
                    condition: Box::new(condition.expr),
                    type_name: type_name.clone(),
                };
                (kind, stats)
            }
            ScalarExprKind::After { first, value } => {
                let mut stats = Vec::with_capacity(first.len() + 1);
                let mut out = Vec::with_capacity(first.len());
                for e in first {
                    let b = self.expr(e, frame, at.child())?;
                    stats.push(b.stats());
                    out.push(b.expr);
                }
                let value = self.expr(value, frame, at.child())?;
                stats.push(value.stats());
                let kind = ScalarExprKind::After {
                    first: out,
                    value: Box::new(value.expr),
                };
                (kind, stats)
            }
            ScalarExprKind::Component(inner, c) => {
                let [inner] = self.children([inner], frame, at.child())?;
                let stats = vec![inner.stats()];
                (
                    ScalarExprKind::Component(Box::new(inner.expr), c.clone()),
                    stats,
                )
            }
            ScalarExprKind::Call(name, args) => return self.call(span, name, args, frame, at),
        };
        self.node(span, kind, children, frame.is_some())
    }

    /// A call: built-ins, selectors and THE_ become nodes of their own; a
    /// user-defined operator's body replaces its call. Kept out of
    /// [`Self::expr`] so that its locals don't enlarge every frame of the
    /// recursion.
    fn call(
        &mut self,
        span: Span,
        name: &str,
        args: &[ScalarExpr],
        frame: Option<&Frame>,
        at: At,
    ) -> Result<Built> {
        // Built-ins, selectors and THE_ become nodes of their own;
        // a user-defined operator's body replaces its call.
        // A WASM operator's calls stay calls, like a built-in's.
        let def = match operators::resolve(name, self.cat) {
            Some(operators::Operator::User(OperatorDef {
                params,
                body: OperatorBody::Expr(body),
                ..
            })) => Some((params, body)),
            _ => None,
        };
        let call_arg = if def.is_some() { at.arg() } else { at.child() };
        let args = args
            .iter()
            .map(|a| self.expr(a, frame, call_arg))
            .collect::<Result<Vec<_>>>()?;
        match def {
            Some((params, body)) => self.user_call(span, &params, &body, args, at),
            None => self.other_call(span, name, args, frame, at),
        }
    }

    /// A call of anything but a user-defined operator, its arguments
    /// expanded. A selector checks its type's constraint, inlined over the
    /// same arguments.
    fn other_call(
        &mut self,
        span: Span,
        name: &str,
        args: Vec<Built>,
        frame: Option<&Frame>,
        at: At,
    ) -> Result<Built> {
        let checked = self.cat.type_def(name).and_then(|d| {
            let c = d.constraint?;
            Some((d.ty.components, c))
        });
        let condition = match &checked {
            Some((params, c)) => {
                nesting_ok(at, span)?;
                let frame = Frame {
                    params,
                    args: &args,
                    span,
                };
                Some(self.expr(c, Some(&frame), at.body())?)
            }
            None => None,
        };
        let stats = args.iter().map(Built::stats).collect();
        let args: Vec<ScalarExpr> = args.into_iter().map(|a| a.expr).collect();
        let kind = self.call_node(span, name, args)?;
        let value = self.node(span, kind, stats, frame.is_some())?;
        let Some(condition) = condition else {
            return Ok(value);
        };
        self.charge(name.len(), span)?;
        let stats = vec![value.stats(), condition.stats()];
        let kind = ScalarExprKind::Checked {
            value: Box::new(value.expr),
            condition: Box::new(condition.expr),
            type_name: name.to_string(),
        };
        self.node(span, kind, stats, true)
    }

    /// A call of a user-defined operator, its arguments expanded: its body,
    /// the parameters replaced by the arguments.
    fn user_call(
        &mut self,
        span: Span,
        params: &[(String, ScalarType)],
        body: &ScalarExpr,
        args: Vec<Built>,
        at: At,
    ) -> Result<Built> {
        nesting_ok(at, span)?;
        // Arguments the body never uses are evaluated all the same,
        // for their errors (a selector's constraint, say). Those
        // that cannot fail are dropped.
        let unused: Vec<Built> = params
            .iter()
            .zip(&args)
            .filter(|((p, _), a)| {
                !mentions(body, p)
                    && !matches!(
                        a.expr.kind,
                        ScalarExprKind::Attr(_) | ScalarExprKind::Literal(_)
                    )
            })
            .map(|(_, a)| a.clone())
            .collect();
        let frame = Frame {
            params,
            args: &args,
            span,
        };
        // The body replaces the call: no node of its own, unless
        // some arguments go unused.
        let body = self.expr(body, Some(&frame), at.body())?;
        if unused.is_empty() {
            return Ok(body);
        }
        let stats = unused.iter().chain([&body]).map(Built::stats).collect();
        let kind = ScalarExprKind::After {
            first: unused.into_iter().map(|a| a.expr).collect(),
            value: Box::new(body.expr),
        };
        self.node(span, kind, stats, true)
    }

    /// The node for a call of anything but a user-defined operator.
    fn call_node(
        &mut self,
        span: Span,
        name: &str,
        args: Vec<ScalarExpr>,
    ) -> Result<ScalarExprKind> {
        // A built-in, or a WASM operator: user-defined operators with
        // expression bodies never get this far.
        if operators::builtin(name).is_some() || self.cat.operator(name).is_some() {
            return Ok(ScalarExprKind::Call(name.to_string(), args));
        }
        if let Some(t) = self.cat.user_type(name) {
            // The component names come from the catalog, not the source:
            // charge them like any other copied text.
            let names: usize = t.components.iter().map(|(c, _)| c.len()).sum();
            self.charge(names, span)?;
            let fields = t.components.into_iter().map(|(c, _)| c).zip(args);
            return Ok(ScalarExprKind::Possrep(fields.collect()));
        }
        if let (Some(c), [_]) = (name.strip_prefix("THE_"), &args[..]) {
            let arg = args.into_iter().next().expect("one argument");
            return Ok(ScalarExprKind::Component(Box::new(arg), c.to_string()));
        }
        err(span, format!("no operator named `{name}`"))
    }

    fn children<const N: usize>(
        &mut self,
        exprs: [&ScalarExpr; N],
        frame: Option<&Frame>,
        at: At,
    ) -> Result<[Built; N]> {
        let mut out = Vec::with_capacity(N);
        for e in exprs {
            out.push(self.expr(e, frame, at)?);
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

    /// A copy of an argument, substituted for a parameter. Its nodes and
    /// text are charged before the copy is made.
    fn grow(&mut self, arg: &Built, span: Span) -> Result<Built> {
        self.nodes += arg.nodes;
        self.check_nodes(span)?;
        self.charge(tree_bytes(&arg.expr), span)?;
        self.check(arg.clone(), span)
    }

    fn charge(&mut self, bytes: usize, span: Span) -> Result<()> {
        self.bytes += bytes;
        if self.bytes > MAX_BYTES {
            return err(
                span,
                format!("expanding operator calls here copies more than {MAX_BYTES} bytes"),
            );
        }
        Ok(())
    }

    fn check_nodes(&self, span: Span) -> Result<()> {
        if self.nodes > MAX_NODES {
            return err(
                span,
                format!("expanding operator calls here gives more than {MAX_NODES} nodes"),
            );
        }
        Ok(())
    }

    fn check(&self, built: Built, span: Span) -> Result<Built> {
        self.check_nodes(span)?;
        if built.depth > MAX_DEPTH {
            return too_deep(span);
        }
        Ok(built)
    }
}

/// The text a node holds itself, not counting its children.
fn own_bytes(kind: &ScalarExprKind) -> usize {
    match kind {
        ScalarExprKind::Literal(Value::Char(s)) => s.len(),
        ScalarExprKind::Attr(name)
        | ScalarExprKind::Call(name, _)
        | ScalarExprKind::Component(_, name)
        | ScalarExprKind::Checked {
            type_name: name, ..
        } => name.len(),
        ScalarExprKind::Possrep(fields) => fields.iter().map(|(c, _)| c.len()).sum(),
        _ => 0,
    }
}

/// The text held by all of `e`.
fn tree_bytes(e: &ScalarExpr) -> usize {
    own_bytes(&e.kind) + e.children().into_iter().map(tree_bytes).sum::<usize>()
}

/// Whether `e` refers to attribute (or parameter) `name`.
fn mentions(e: &ScalarExpr, name: &str) -> bool {
    matches!(&e.kind, ScalarExprKind::Attr(a) if a == name)
        || e.children().into_iter().any(|c| mentions(c, name))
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
    use crate::ir::{BinOp, RelvarDef};
    use crate::types::UserType;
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
            body: OperatorBody::Expr(body),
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
    fn wasm_calls_stay_calls() {
        // INC(STEPS(X + 1)), STEPS a WASM operator: its call is kept, its
        // argument inlined, and INC's body wraps it.
        let (name, mut steps) = op("STEPS", int(0));
        steps.body = OperatorBody::Wasm("(module)".into());
        let ops = Ops(HashMap::from([
            (name, steps),
            op("INC", add(attr("X"), int(1))),
        ]));
        let e = call(
            "INC",
            vec![call("STEPS", vec![call("INC", vec![attr("a")])])],
        );
        let want = add(call("STEPS", vec![add(attr("a"), int(1))]), int(1));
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
        let concat = |l, r| {
            sc(ScalarExprKind::Binary(
                BinOp::Concat,
                Box::new(l),
                Box::new(r),
            ))
        };
        let text = || "x".repeat(1 << 16);
        let too_much =
            |e: TypeError| assert!(e.message.contains("copies more than"), "{}", e.message);

        // DUP(X) = X || X, applied five times to 64 KiB of text: 2 MiB.
        let ops = Ops(HashMap::from([op("DUP", concat(attr("X"), attr("X")))]));
        let dup = |arg: ScalarExpr, n: usize| (0..n).fold(arg, |acc, _| call("DUP", vec![acc]));
        let literal = sc(ScalarExprKind::Literal(Value::Char(text())));
        assert!(inline(&dup(literal.clone(), 3), &ops).is_ok());
        too_much(inline(&dup(literal, 5), &ops).unwrap_err());
        // An attribute's name is text too.
        too_much(inline(&dup(attr(&text()), 5), &ops).unwrap_err());

        // B0() = 64 KiB of text; Bn() = B(n-1)() || B(n-1)(): no parameters.
        let mut defs = HashMap::from([op("B0", sc(ScalarExprKind::Literal(Value::Char(text()))))]);
        for n in 1..=5 {
            let prev = || call(&format!("B{}", n - 1), vec![]);
            defs.extend([op(&format!("B{n}"), concat(prev(), prev()))]);
        }
        let ops = Ops(defs);
        assert!(inline(&call("B3", vec![]), &ops).is_ok());
        too_much(inline(&call("B5", vec![]), &ops).unwrap_err());
    }

    #[test]
    fn selector_component_names_are_charged() {
        // T has one component with a 64 KiB name; each T(1) copies it.
        struct Types;
        impl Catalog for Types {
            fn relvar(&self, _: &str) -> Option<RelvarDef> {
                None
            }
            fn user_type(&self, name: &str) -> Option<UserType> {
                (name == "T").then(|| UserType {
                    name: "T".into(),
                    components: vec![("x".repeat(1 << 16), ScalarType::Integer)],
                })
            }
        }
        let bin = |op, l, r| sc(ScalarExprKind::Binary(op, Box::new(l), Box::new(r)));
        let same = || bin(BinOp::Eq, call("T", vec![int(1)]), call("T", vec![int(1)]));
        let ands = |n: usize| (1..n).fold(same(), |acc, _| bin(BinOp::And, acc, same()));
        assert!(inline(&ands(4), &Types).is_ok());
        let e = inline(&ands(16), &Types).unwrap_err();
        assert!(e.message.contains("copies more than"), "{}", e.message);
    }

    #[test]
    fn a_replaced_call_is_not_an_ancestor() {
        // B(X) = X; A(X) = B(X) + 1 + ... + 1 (62 times); 1 + A(1) is 64 deep.
        let body = (0..62).fold(call("B", vec![attr("X")]), |acc, _| add(acc, int(1)));
        let ops = Ops(HashMap::from([op("B", attr("X")), op("A", body)]));
        assert!(inline(&add(int(1), call("A", vec![int(1)])), &ops).is_ok());
    }

    #[test]
    fn recursion_through_replaced_calls_is_bounded() {
        // Q(X) = X; Pn(X) = Q(Q(...Q(P(n-1)(X)))): shallow output, but each
        // Q is a level of recursion here.
        let mut defs = HashMap::from([op("Q", attr("X")), op("P0", attr("X"))]);
        for n in 1..=4 {
            let prev = call(&format!("P{}", n - 1), vec![attr("X")]);
            let body = (0..60).fold(prev, |acc, _| call("Q", vec![acc]));
            defs.extend([op(&format!("P{n}"), body)]);
        }
        let ops = Ops(defs);
        assert!(inline(&call("P2", vec![attr("a")]), &ops).is_ok());
        let e = inline(&call("P4", vec![attr("a")]), &ops).unwrap_err();
        assert!(e.message.contains("more than 128 levels"), "{}", e.message);
    }

    #[test]
    fn expressions_without_user_calls_pass_whatever_their_size() {
        // A balanced tree of 2^15 additions: wide, but shallow.
        let wide = (0..15).fold(int(1), |acc, _| add(acc.clone(), acc));
        let ops = Ops(HashMap::new());
        assert!(inline(&wide, &ops).is_ok());
    }
}
