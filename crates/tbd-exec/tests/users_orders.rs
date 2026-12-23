//! End-to-end (in-process) tests: Tutorial D source -> IR -> DataFusion -> fjall.

use std::sync::Arc;

use datafusion::arrow::util::pretty::pretty_format_batches;
use tbd_exec::{ExecError, Outcome, Session};
use tbd_storage::Engine;

const SCHEMA: &str = include_str!("../../../examples/users_orders.td");

struct Db {
    _dir: tempfile::TempDir,
    engine: Arc<Engine>,
}

fn db() -> Db {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path()).unwrap();
    Db { _dir: dir, engine }
}

/// Runs a script, returning the rendered outcome of every statement.
async fn run(s: &mut Session, src: &str) -> Result<Vec<String>, ExecError> {
    let mut out = Vec::new();
    for stmt in tbd_lang::parse(src).unwrap_or_else(|e| panic!("{e}")) {
        out.push(match s.execute(&stmt).await? {
            Outcome::Done(msg) => msg,
            Outcome::Relation { batches, .. } => {
                pretty_format_batches(&batches).unwrap().to_string()
            }
        });
    }
    Ok(out)
}

/// Runs a single query, returning its rows sorted (relations are unordered).
async fn rows(s: &mut Session, src: &str) -> Vec<String> {
    let out = run(s, src).await.unwrap().pop().unwrap();
    let mut lines: Vec<String> = out
        .lines()
        .filter(|l| l.starts_with("| "))
        .skip(1) // header
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    lines.sort();
    lines
}

#[tokio::test]
async fn users_and_orders() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    let out = run(&mut s, SCHEMA).await.unwrap();
    assert_eq!(out[0], "relvar Users created");
    assert_eq!(out[3], "3 tuples inserted");

    // Result attributes come back in canonical (sorted) order.
    assert_eq!(
        rows(
            &mut s,
            "Users JOIN Orders WHERE total > 1000 { name, order_id, total }"
        )
        .await,
        ["| Alice | 100 | 2500 |", "| Alice | 101 | 1200 |"]
    );
    assert_eq!(
        rows(
            &mut s,
            "SUMMARIZE (Users JOIN Orders) BY { name } : { orders := COUNT(), spent := SUM(total) }"
        )
        .await,
        ["| Alice | 2 | 3700 |", "| Bob | 1 | 800 |"]
    );
    assert_eq!(
        rows(&mut s, "(Users NOT MATCHING Orders) { name }").await,
        ["| Carol |"]
    );
    assert_eq!(
        rows(&mut s, "(Users MATCHING Orders) { name }").await,
        ["| Alice |", "| Bob |"]
    );
}

#[tokio::test]
async fn projection_is_a_set() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SCHEMA).await.unwrap();
    // Alice has two orders, but appears once.
    assert_eq!(rows(&mut s, "Orders { user_id }").await, ["| 1 |", "| 2 |"]);
    assert_eq!(
        rows(
            &mut s,
            "(Orders WHERE user_id = 1) { user_id } UNION (Orders WHERE user_id = 1) { user_id }"
        )
        .await,
        ["| 1 |"]
    );
}

#[tokio::test]
async fn extend_rename_and_set_operators() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SCHEMA).await.unwrap();
    assert_eq!(
        rows(
            &mut s,
            "(EXTEND Orders WHERE order_id = 100 : { tax := total / 10, gross := tax + total }) { gross, tax }"
        )
        .await,
        ["| 2750 | 250 |"]
    );
    assert_eq!(
        rows(
            &mut s,
            "(Users RENAME { name AS who }) { who } MINUS RELATION { TUPLE { who \"Bob\" } }"
        )
        .await,
        ["| Alice |", "| Carol |"]
    );
}

#[tokio::test]
async fn foreign_key_constraint_is_enforced() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SCHEMA).await.unwrap();

    let err = run(
        &mut s,
        "INSERT Orders RELATION { TUPLE { order_id 200, user_id 99, total 1 } }",
    )
    .await
    .unwrap_err();
    assert_eq!(
        err.to_string(),
        "constraint `orders_user_fk` would be violated"
    );

    let err = run(&mut s, "DELETE Users WHERE name = \"Alice\"")
        .await
        .unwrap_err();
    assert!(matches!(err, ExecError::ConstraintViolation(_)));

    // Deleting the orders first, then the user, is fine.
    let out = run(
        &mut s,
        "DELETE Orders WHERE user_id = 1; DELETE Users WHERE user_id = 1",
    )
    .await
    .unwrap();
    assert_eq!(out, ["2 tuples deleted", "1 tuple deleted"]);
}

#[tokio::test]
async fn key_constraint_and_update() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SCHEMA).await.unwrap();

    let err = run(
        &mut s,
        "INSERT Users RELATION { TUPLE { user_id 1, name \"X\", email \"x\" } }",
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("key constraint violated"), "{err}");

    let out = run(
        &mut s,
        "UPDATE Orders WHERE user_id = 1 : { total := total * 2 }",
    )
    .await
    .unwrap();
    assert_eq!(out, ["2 tuples updated"]);
    assert_eq!(
        rows(&mut s, "(Orders WHERE user_id = 1) { total }").await,
        ["| 2400 |", "| 5000 |"]
    );

    // Updating a key to collide with another tuple fails, atomically.
    let err = run(
        &mut s,
        "UPDATE Orders WHERE order_id = 100 : { order_id := 101 }",
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("key constraint violated"), "{err}");
    assert_eq!(rows(&mut s, "Orders { order_id }").await.len(), 3);
}

#[tokio::test]
async fn explicit_transactions_are_isolated() {
    let db = db();
    let mut a = Session::new(db.engine.clone());
    let mut b = Session::new(db.engine.clone());
    run(&mut a, SCHEMA).await.unwrap();

    run(
        &mut a,
        "BEGIN TRANSACTION; INSERT Users RELATION { TUPLE { user_id 4, name \"Dan\", email \"d\" } }",
    )
    .await
    .unwrap();
    // A sees its own write; B does not.
    assert_eq!(
        rows(&mut a, "Users WHERE user_id = 4 { name }").await,
        ["| Dan |"]
    );
    assert!(
        rows(&mut b, "Users WHERE user_id = 4 { name }")
            .await
            .is_empty()
    );

    // B begins before A commits, so B keeps its snapshot after the commit.
    run(&mut b, "BEGIN TRANSACTION").await.unwrap();
    run(&mut a, "COMMIT").await.unwrap();
    assert!(
        rows(&mut b, "Users WHERE user_id = 4 { name }")
            .await
            .is_empty()
    );
    run(&mut b, "ROLLBACK").await.unwrap();
    assert_eq!(
        rows(&mut b, "Users WHERE user_id = 4 { name }").await,
        ["| Dan |"]
    );
}

#[tokio::test]
async fn write_write_conflict_aborts_second_committer() {
    let db = db();
    let mut a = Session::new(db.engine.clone());
    let mut b = Session::new(db.engine.clone());
    run(&mut a, SCHEMA).await.unwrap();

    run(
        &mut a,
        "BEGIN TRANSACTION; UPDATE Orders WHERE order_id = 100 : { total := 1 }",
    )
    .await
    .unwrap();
    run(
        &mut b,
        "BEGIN TRANSACTION; UPDATE Orders WHERE order_id = 100 : { total := 2 }",
    )
    .await
    .unwrap();
    run(&mut a, "COMMIT").await.unwrap();
    let err = run(&mut b, "COMMIT").await.unwrap_err();
    assert!(err.to_string().contains("transaction conflict"), "{err}");
    assert_eq!(
        rows(&mut a, "Orders WHERE order_id = 100 { total }").await,
        ["| 1 |"]
    );
}

#[tokio::test]
async fn constraint_holds_across_concurrent_transactions() {
    // Classic SI write skew: A deletes a user with no orders while B inserts
    // an order for that user. Each is valid against its own snapshot. The
    // constraint re-check at commit (against the latest state) catches it.
    let db = db();
    let mut a = Session::new(db.engine.clone());
    let mut b = Session::new(db.engine.clone());
    run(&mut a, SCHEMA).await.unwrap();

    run(&mut a, "BEGIN TRANSACTION; DELETE Users WHERE user_id = 3")
        .await
        .unwrap();
    run(
        &mut b,
        "BEGIN TRANSACTION; INSERT Orders RELATION { TUPLE { order_id 300, user_id 3, total 5 } }",
    )
    .await
    .unwrap();
    run(&mut a, "COMMIT").await.unwrap();
    let err = run(&mut b, "COMMIT").await.unwrap_err();
    assert!(matches!(err, ExecError::ConstraintViolation(_)), "{err}");
}

#[tokio::test]
async fn type_errors_have_spans() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SCHEMA).await.unwrap();
    let src = "Users WHERE name = 1";
    let stmt = tbd_lang::parse(src).unwrap().remove(0);
    let err = s.execute(&stmt).await.unwrap_err();
    let span = err.span().unwrap();
    assert_eq!(&src[span.start..span.end], "name = 1");
    assert_eq!(err.to_string(), "cannot compare CHAR with INTEGER");
}

#[tokio::test]
async fn data_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut s = Session::new(Engine::open(dir.path()).unwrap());
        run(&mut s, SCHEMA).await.unwrap();
    }
    let mut s = Session::new(Engine::open(dir.path()).unwrap());
    assert_eq!(rows(&mut s, "Orders { order_id }").await.len(), 3);
}

#[tokio::test]
async fn insert_counts_only_new_tuples() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SCHEMA).await.unwrap();
    assert_eq!(
        run(&mut s, "INSERT Users Users").await.unwrap(),
        ["0 tuples inserted"]
    );
}

#[tokio::test]
async fn update_works_when_attribute_names_look_like_temporaries() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(
        &mut s,
        "VAR R REAL RELATION { a INTEGER, __new_a INTEGER } KEY { a };
         INSERT R RELATION { TUPLE { a 1, __new_a 10 } }",
    )
    .await
    .unwrap();
    assert_eq!(
        run(&mut s, "UPDATE R : { a := a + 1 }").await.unwrap(),
        ["1 tuple updated"]
    );
    assert_eq!(rows(&mut s, "R").await, ["| 10 | 2 |"]);
}

#[tokio::test]
async fn cancelled_statement_keeps_the_transaction() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SCHEMA).await.unwrap();
    run(
        &mut s,
        "BEGIN TRANSACTION; INSERT Users RELATION { TUPLE { user_id 4, name \"Dan\", email \"d\" } }",
    )
    .await
    .unwrap();

    // Drop a statement's future part way through, as a cancelled request
    // would. Whether or not it got far, the transaction must survive.
    let stmt = tbd_lang::parse("DELETE Orders WHERE user_id = 2")
        .unwrap()
        .remove(0);
    let _ = tokio::time::timeout(std::time::Duration::ZERO, s.execute(&stmt)).await;

    assert!(s.in_transaction());
    assert_eq!(
        rows(&mut s, "Users WHERE user_id = 4 { name }").await,
        ["| Dan |"]
    );
    run(&mut s, "ROLLBACK").await.unwrap();
}

#[tokio::test]
async fn moderately_deep_queries_execute() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SCHEMA).await.unwrap();
    // Close to the parser's depth limit: everything downstream (type
    // checking, lowering, DataFusion) must cope with it.
    let q = format!(
        "Users {{ user_id }}{}",
        " UNION Users { user_id }".repeat(tbd_lang::MAX_DEPTH / 2 - 1)
    );
    assert_eq!(rows(&mut s, &q).await.len(), 3);
}

#[tokio::test]
async fn queries_at_the_depth_limit_execute() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SCHEMA).await.unwrap();
    // As deep as the parser allows, in each of the shapes that recurse
    // hardest in the engine. This needs DataFusion's stack protection in a
    // debug build, where frames are large. The projections count towards
    // the depth, and so do EXTEND and the attribute at the bottom of the sum.
    let joins = format!(
        "Users {{ user_id }}{}",
        " JOIN Users { user_id }".repeat(tbd_lang::MAX_DEPTH - 2)
    );
    assert_eq!(rows(&mut s, &joins).await.len(), 3);
    let sum = format!(
        "EXTEND RELATION {{ TUPLE {{ i 0 }} }} : {{ p := i{} }} {{ p }}",
        " + 1".repeat(tbd_lang::MAX_DEPTH - 3)
    );
    assert_eq!(rows(&mut s, &sum).await, ["| 61 |"]);
    // Stacked restrictions: DataFusion merges stacked filters by recursing
    // once per filter, unprotected, so lowering merges them first.
    let wheres = format!(
        "Users{}",
        " WHERE user_id > 0".repeat(tbd_lang::MAX_DEPTH - 2)
    );
    assert_eq!(rows(&mut s, &wheres).await.len(), 3);
}

#[tokio::test]
async fn built_in_operators() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SCHEMA).await.unwrap();
    assert_eq!(
        rows(
            &mut s,
            "EXTEND Users WHERE LENGTH(name) = 5 : \
             { tag := UPPER(name) || \"/\" || LOWER(name), n := ABS(0 - user_id) } \
             { tag, n }"
        )
        .await,
        ["| 1 | ALICE/alice |", "| 3 | CAROL/carol |"]
    );
    // LENGTH counts characters, not bytes.
    assert_eq!(
        rows(
            &mut s,
            "EXTEND RELATION { TUPLE { s \"héllo\" } } : { n := LENGTH(s) } { n }"
        )
        .await,
        ["| 5 |"]
    );
}

#[tokio::test]
async fn operator_errors_point_at_the_argument() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SCHEMA).await.unwrap();
    let src = "Users WHERE LENGTH(user_id) > 1";
    let stmt = tbd_lang::parse(src).unwrap().remove(0);
    let err = s.execute(&stmt).await.unwrap_err();
    let span = err.span().unwrap();
    assert_eq!(&src[span.start..span.end], "user_id");
    assert_eq!(
        err.to_string(),
        "argument 1 of LENGTH must be CHAR, found INTEGER"
    );
}

#[tokio::test]
async fn abs_overflow_is_an_evaluation_error() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    let err = run(
        &mut s,
        "EXTEND RELATION { TUPLE { i -9223372036854775808 } } : { a := ABS(i) }",
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ExecError::Evaluation(_)), "{err:?}");
    assert!(err.to_string().contains("overflow"), "{err}");
}

#[tokio::test]
async fn aggregates_outside_summarize_get_a_hint() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SCHEMA).await.unwrap();
    for (src, want) in [
        (
            "Users WHERE COUNT() > 0",
            "COUNT is an aggregate: use it in SUMMARIZE",
        ),
        (
            "EXTEND Users : { m := MAX(user_id) }",
            "MAX is an aggregate: use it in SUMMARIZE",
        ),
    ] {
        let stmt = tbd_lang::parse(src)
            .unwrap_or_else(|e| panic!("{src}: {e}"))
            .remove(0);
        let err = s.execute(&stmt).await.unwrap_err();
        assert_eq!(err.to_string(), want);
    }
    // A bare aggregate name is still not an expression.
    assert!(tbd_lang::parse("Users WHERE COUNT > 0").is_err());
}

const OPERATORS: &str = r#"
OPERATOR BIG (TOTAL INTEGER) RETURNS BOOLEAN; RETURN TOTAL >= 1000; END OPERATOR;
OPERATOR SHOUT (S CHAR) RETURNS CHAR; RETURN UPPER(S) || "!"; END OPERATOR;
OPERATOR GREETING (NAME CHAR) RETURNS CHAR; RETURN SHOUT("hi " || NAME); END OPERATOR;
OPERATOR LONG (S CHAR) RETURNS BOOLEAN; RETURN LENGTH(S) > 10; END OPERATOR;
"#;

#[tokio::test]
async fn user_defined_operators() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SCHEMA).await.unwrap();
    let out = run(&mut s, OPERATORS).await.unwrap();
    assert_eq!(out[0], "operator BIG created");

    // In WHERE and EXTEND, calling each other and built-ins.
    assert_eq!(
        rows(
            &mut s,
            "EXTEND Orders WHERE BIG(total) : { g := GREETING(\"#\") } { order_id, g }"
        )
        .await,
        ["| HI #! | 100 |", "| HI #! | 101 |"]
    );
    // In UPDATE.
    run(
        &mut s,
        "UPDATE Users WHERE user_id = 2 : { name := SHOUT(name) }",
    )
    .await
    .unwrap();
    assert_eq!(
        rows(&mut s, "Users WHERE user_id = 2 { name }").await,
        ["| BOB! |"]
    );
    // In a constraint, which is checked against every later write.
    run(
        &mut s,
        "CONSTRAINT short_names IS_EMPTY ( Users WHERE LONG(name) )",
    )
    .await
    .unwrap();
    let err = run(
        &mut s,
        "INSERT Users RELATION { TUPLE { user_id 9, name \"Bartholomew Jr\", email \"b@x\" } }",
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ExecError::ConstraintViolation(_)), "{err}");
}

#[tokio::test]
async fn operator_definitions_are_checked() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SCHEMA).await.unwrap();
    run(&mut s, OPERATORS).await.unwrap();
    let cases = [
        // Operators can call only operators that exist already, so calls
        // between them never form a cycle.
        (
            "OPERATOR F (X INTEGER) RETURNS INTEGER; RETURN F(X); END OPERATOR",
            "no operator named `F`",
        ),
        (
            "OPERATOR BIG (X INTEGER) RETURNS BOOLEAN; RETURN TRUE; END OPERATOR",
            "operator `BIG` already exists",
        ),
        (
            "OPERATOR LENGTH (S CHAR) RETURNS INTEGER; RETURN 0; END OPERATOR",
            "operator `LENGTH` already exists",
        ),
        (
            "OPERATOR F (X INTEGER, X CHAR) RETURNS INTEGER; RETURN 0; END OPERATOR",
            "parameter `X` is declared twice",
        ),
        (
            "OPERATOR F (X INTEGER) RETURNS CHAR; RETURN X + 1; END OPERATOR",
            "`F` returns CHAR, but its body is INTEGER",
        ),
        // The body sees its parameters only, not any relvar's attributes.
        (
            "OPERATOR F (X INTEGER) RETURNS CHAR; RETURN name; END OPERATOR",
            "no attribute `name` in heading { X INTEGER }",
        ),
    ];
    for (src, want) in cases {
        let err = run(&mut s, src).await.unwrap_err();
        assert_eq!(err.to_string(), want, "{src}");
    }

    // Calls are checked against the signature, at the argument.
    let src = "Users WHERE SHOUT(user_id) = \"X\"";
    let stmt = tbd_lang::parse(src).unwrap().remove(0);
    let err = s.execute(&stmt).await.unwrap_err();
    let span = err.span().unwrap();
    assert_eq!(&src[span.start..span.end], "user_id");
    assert_eq!(
        err.to_string(),
        "argument 1 of SHOUT must be CHAR, found INTEGER"
    );
}

#[tokio::test]
async fn operators_are_transactional() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SCHEMA).await.unwrap();
    run(
        &mut s,
        "BEGIN TRANSACTION; \
         OPERATOR TWICE (X INTEGER) RETURNS INTEGER; RETURN X * 2; END OPERATOR; \
         EXTEND Orders WHERE order_id = 102 : { t := TWICE(total) } { t }",
    )
    .await
    .unwrap();
    run(&mut s, "ROLLBACK").await.unwrap();
    let err = run(&mut s, "Orders WHERE TWICE(total) > 0")
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "no operator named `TWICE`");
}

#[tokio::test]
async fn deeply_inlined_operators_execute() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    // P2 inlines to 61 levels, just under the limit, to show the engine
    // copes with the deepest tree we allow (in a debug build too).
    let ones = " + 1".repeat(30);
    let mut src = format!("OPERATOR P1 (X INTEGER) RETURNS INTEGER; RETURN X{ones}; END OPERATOR;");
    for n in 2..=3 {
        src += &format!(
            "OPERATOR P{n} (X INTEGER) RETURNS INTEGER; RETURN P{}(X){ones}; END OPERATOR;",
            n - 1
        );
    }
    run(&mut s, &src).await.unwrap();
    assert_eq!(
        rows(
            &mut s,
            "EXTEND RELATION { TUPLE { i 0 } } : { p := P2(i) } { p }"
        )
        .await,
        ["| 60 |"]
    );
    let err = run(&mut s, "EXTEND RELATION { TUPLE { i 0 } } : { p := P3(i) }")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("nests more than 64 deep"), "{err}");
}

#[tokio::test]
async fn relation_literals_hold_expressions() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SCHEMA).await.unwrap();
    run(
        &mut s,
        "OPERATOR TWICE (X INTEGER) RETURNS INTEGER; RETURN X * 2; END OPERATOR;",
    )
    .await
    .unwrap();
    // Two spellings of the same tuple, in different attribute orders.
    let q = r#"RELATION {
        TUPLE { n 1 + 2, s UPPER("a") },
        TUPLE { s "A", n TWICE(1) + 1 },
        TUPLE { n -4, s "b" || "c" }
    }"#;
    assert_eq!(rows(&mut s, q).await, ["| -4 | bc |", "| 3 | A |"]);
    run(
        &mut s,
        r#"INSERT Users RELATION { TUPLE { user_id 2 + 2, name UPPER("dee"), email "dee@" || "example.com" } }"#,
    )
    .await
    .unwrap();
    assert_eq!(
        rows(&mut s, "(Users WHERE user_id = 4) { name }").await,
        ["| DEE |"]
    );
    // A literal has no input, so its expressions see no attributes.
    let e = run(&mut s, "RELATION { TUPLE { n user_id } }")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("no attribute `user_id`"), "{e}");
    let e = run(&mut s, r#"RELATION { TUPLE { n 1 }, TUPLE { n "1" } }"#)
        .await
        .unwrap_err();
    assert!(e.to_string().contains("must share a heading"), "{e}");
    // TABLE_DEE: one tuple with no attributes.
    let Outcome::Relation { batches, .. } = s
        .execute(&tbd_lang::parse("RELATION { TUPLE { }, TUPLE { } }").unwrap()[0])
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(batches.iter().map(|b| b.num_rows()).sum::<usize>(), 1);
}
