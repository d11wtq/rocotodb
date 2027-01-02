// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 The rocotodb authors

//! Expressions in the IR: each node's type and depth, tuples sorted as
//! their headings are, the depth limit, and that the deepest trees can
//! be cloned, compared, printed and dropped on a small stack.

use rocoto_ir::expr::{BinaryOp, Expr, ExprError, ExprKind, MAX_EXPR_DEPTH, UnaryOp};
use rocoto_ir::types::{Heading, HeadingError, IntType, ScalarType, Type};
use rocoto_ir::values::IntValue;
use rocoto_ir::{Name, QualifiedName, Span};

fn at(n: usize) -> Span {
    Span::new(n, n + 1)
}

fn i32_ty() -> Type {
    IntType::I32.into()
}

fn one() -> Expr {
    Expr::value(IntValue::I32(1).into(), at(0))
}

fn qty() -> Expr {
    Expr::local("qty".into(), i32_ty(), at(1))
}

#[test]
fn each_node_keeps_its_type_span_and_depth() {
    let sum = Expr::binary(BinaryOp::Add, qty(), one(), i32_ty(), Span::new(0, 7)).unwrap();
    assert_eq!(sum.ty(), &i32_ty());
    assert_eq!(sum.span(), Span::new(0, 7));
    assert_eq!(sum.depth(), 2);
    let ExprKind::Binary { op, lhs, rhs } = sum.kind() else {
        panic!("{sum:?}");
    };
    assert_eq!((*op, &**lhs, &**rhs), (BinaryOp::Add, &qty(), &one()));

    let bool_ty = Type::from(ScalarType::Bool);
    let gt = Expr::binary(BinaryOp::Gt, sum, one(), bool_ty.clone(), at(0)).unwrap();
    let not = Expr::unary(UnaryOp::Not, gt, bool_ty.clone(), at(0)).unwrap();
    assert_eq!((not.ty(), not.depth()), (&bool_ty, 4));

    let name = QualifiedName::from("MAX");
    let max = Expr::constant(name.clone(), i32_ty(), at(2));
    assert_eq!(max.kind(), &ExprKind::Const(name));
    assert_eq!(max.depth(), 1);

    let heading = Heading::new([(Name::from("sno"), i32_ty())]).unwrap();
    let s = Expr::relvar("s".into(), heading.clone(), at(3));
    assert_eq!(s.ty(), &Type::Relation(heading));
    assert_eq!(s.kind(), &ExprKind::Relvar("s".into()));
}

#[test]
fn a_tuple_is_sorted_as_its_heading_is() {
    let t = Expr::tuple(vec![("b".into(), one()), ("a".into(), qty())], at(0)).unwrap();
    assert_eq!(t.ty().to_string(), "tuple { a: i32, b: i32 }");
    let ExprKind::Tuple(attrs) = t.kind() else {
        panic!("{t:?}");
    };
    let names: Vec<_> = attrs.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(attrs[0].1, qty());
    assert_eq!(t.depth(), 2);

    let empty = Expr::tuple(vec![], at(0)).unwrap();
    assert_eq!(
        (empty.ty().to_string().as_str(), empty.depth()),
        ("tuple {}", 1)
    );

    let twice = Expr::tuple(vec![("a".into(), one()), ("a".into(), qty())], at(0));
    assert_eq!(
        twice.unwrap_err(),
        ExprError::Heading(HeadingError::DuplicateAttribute { name: "a".into() })
    );
}

#[test]
fn a_field_takes_the_type_it_is_given() {
    let t = Expr::tuple(vec![("a".into(), qty())], at(0)).unwrap();
    let a = Expr::field(t.clone(), "a".into(), i32_ty(), at(0)).unwrap();
    assert_eq!((a.ty(), a.depth()), (&i32_ty(), 3));
    assert_eq!(
        a.kind(),
        &ExprKind::Field {
            of: Box::new(t),
            name: "a".into()
        }
    );
}

/// `-(-(…(-1)…))`, `depth` deep.
fn negations(depth: u32) -> Result<Expr, ExprError> {
    let mut e = one();
    for _ in 1..depth {
        e = Expr::unary(UnaryOp::Neg, e, i32_ty(), at(0))?;
    }
    Ok(e)
}

#[test]
fn no_tree_is_deeper_than_the_limit() {
    assert_eq!(negations(MAX_EXPR_DEPTH).unwrap().depth(), MAX_EXPR_DEPTH);
    let too_deep = ExprError::TooDeep {
        depth: MAX_EXPR_DEPTH + 1,
    };
    assert_eq!(negations(MAX_EXPR_DEPTH + 1).unwrap_err(), too_deep);
    assert_eq!(
        too_deep.to_string(),
        "an expression 257 deep is deeper than the 256 allowed"
    );

    // Each way to nest counts its deepest part, on either side.
    let deepest = || negations(MAX_EXPR_DEPTH).unwrap();
    let ty = i32_ty;
    for refused in [
        Expr::binary(BinaryOp::Add, deepest(), one(), ty(), at(0)),
        Expr::binary(BinaryOp::Add, one(), deepest(), ty(), at(0)),
        Expr::field(deepest(), "a".into(), ty(), at(0)),
        Expr::tuple(vec![("a".into(), one()), ("b".into(), deepest())], at(0)),
    ] {
        assert_eq!(refused.unwrap_err(), too_deep);
    }
}

#[test]
fn the_deepest_trees_are_walked_on_a_small_stack() {
    std::thread::Builder::new()
        .stack_size(32 * 1024)
        .spawn(|| {
            let mut trees = vec![negations(MAX_EXPR_DEPTH).unwrap()];
            // A tuple can't nest as deep, as its type would pass the
            // type limit first; a chain of fields can.
            let (mut sum, mut field) = (one(), one());
            for _ in 1..MAX_EXPR_DEPTH {
                sum = Expr::binary(BinaryOp::Add, sum, one(), i32_ty(), at(0)).unwrap();
                field = Expr::field(field, "a".into(), i32_ty(), at(0)).unwrap();
            }
            trees.extend([sum, field]);
            for e in trees {
                assert_eq!(e.depth(), MAX_EXPR_DEPTH);
                let copy = e.clone();
                assert_eq!(copy, e);
                assert!(format!("{e:?}").len() > MAX_EXPR_DEPTH as usize);
                // Both trees are dropped here, on the small stack too.
            }
        })
        .unwrap()
        .join()
        .unwrap();
}
