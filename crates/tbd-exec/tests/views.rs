//! End-to-end tests of views (virtual relvars): `VAR name VIRTUAL (expr)`.

use datafusion::arrow::util::pretty::pretty_format_batches;
use tbd_exec::{ExecError, Outcome, Session};
use tbd_storage::Engine;

const SETUP: &str = r#"
    VAR Users REAL RELATION { id INTEGER, name CHAR } KEY { id };
    VAR Orders REAL RELATION { order_id INTEGER, id INTEGER, total INTEGER } KEY { order_id };
    INSERT Users RELATION {
        TUPLE { id 1, name "Alice" },
        TUPLE { id 2, name "Bob" }
    };
    INSERT Orders RELATION {
        TUPLE { order_id 10, id 1, total 2500 },
        TUPLE { order_id 11, id 1, total 300 },
        TUPLE { order_id 12, id 2, total 1200 }
    };
    OPERATOR BIG (T INTEGER) RETURNS BOOLEAN; RETURN T >= 1000; END OPERATOR;
    VAR BigOrders VIRTUAL (Orders WHERE BIG(total));
    VAR BigSpenders VIRTUAL ((BigOrders JOIN Users) { name });
"#;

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

/// A query's rows, sorted, with whitespace collapsed.
async fn rows(s: &mut Session, src: &str) -> Vec<String> {
    let out = run(s, src).await.unwrap().pop().unwrap();
    let mut lines: Vec<String> = out
        .lines()
        .filter(|l| l.starts_with("| "))
        .skip(1)
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    lines.sort();
    lines
}

async fn error(s: &mut Session, src: &str) -> String {
    run(s, src).await.unwrap_err().to_string()
}

async fn setup() -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new(Engine::open(dir.path()).unwrap());
    run(&mut s, SETUP).await.unwrap();
    (dir, s)
}

#[tokio::test]
async fn views_are_queried_like_relvars() {
    let (_dir, mut s) = setup().await;
    assert_eq!(
        rows(&mut s, "BigOrders").await,
        ["| 1 | 10 | 2500 |", "| 2 | 12 | 1200 |"]
    );
    // A view of a view, and a view used twice in one query.
    assert_eq!(rows(&mut s, "BigSpenders").await, ["| Alice |", "| Bob |"]);
    assert_eq!(
        rows(&mut s, "(BigOrders RENAME { total AS t }) JOIN BigOrders")
            .await
            .len(),
        2
    );
}

#[tokio::test]
async fn views_follow_the_data_they_are_defined_over() {
    let (_dir, mut s) = setup().await;
    run(
        &mut s,
        "UPDATE Orders WHERE order_id = 12 : { total := 5 };",
    )
    .await
    .unwrap();
    assert_eq!(rows(&mut s, "BigSpenders").await, ["| Alice |"]);
    // Inside a transaction, a view sees the transaction's own writes.
    let out = run(
        &mut s,
        r#"BEGIN TRANSACTION;
        INSERT Orders RELATION { TUPLE { order_id 13, id 2, total 9000 } };
        BigSpenders;
        ROLLBACK;"#,
    )
    .await
    .unwrap();
    assert!(out[2].contains("Bob"), "{}", out[2]);
    assert_eq!(rows(&mut s, "BigSpenders").await, ["| Alice |"]);
}

#[tokio::test]
async fn constraints_can_use_views() {
    let (_dir, mut s) = setup().await;
    run(
        &mut s,
        "CONSTRAINT no_big_for_bob IS_EMPTY (BigSpenders WHERE name = \"Carol\");",
    )
    .await
    .unwrap();
    run(
        &mut s,
        "INSERT Users RELATION { TUPLE { id 3, name \"Carol\" } };",
    )
    .await
    .unwrap();
    let e = error(
        &mut s,
        "INSERT Orders RELATION { TUPLE { order_id 14, id 3, total 4000 } };",
    )
    .await;
    assert_eq!(e, "constraint `no_big_for_bob` would be violated");
}

#[tokio::test]
async fn views_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut s = Session::new(Engine::open(dir.path()).unwrap());
        run(&mut s, SETUP).await.unwrap();
    }
    let mut s = Session::new(Engine::open(dir.path()).unwrap());
    assert_eq!(rows(&mut s, "BigSpenders").await, ["| Alice |", "| Bob |"]);
}

#[tokio::test]
async fn view_errors() {
    let (_dir, mut s) = setup().await;
    // Views are read-only, for now.
    for update in [
        "INSERT BigOrders RELATION { TUPLE { order_id 20, id 1, total 5000 } };",
        "DELETE BigOrders;",
        "UPDATE BigOrders : { total := 1 };",
    ] {
        let e = error(&mut s, update).await;
        assert_eq!(e, "`BigOrders` is a view, and views cannot be updated yet");
    }
    // Views and real relvars share one namespace.
    let e = error(&mut s, "VAR Users VIRTUAL (Orders);").await;
    assert_eq!(e, "relvar `Users` already exists");
    let e = error(
        &mut s,
        "VAR BigOrders REAL RELATION { a INTEGER } KEY { a };",
    )
    .await;
    assert_eq!(e, "relvar `BigOrders` already exists");
    // A view's expression is checked like a query.
    let e = error(&mut s, "VAR Bad VIRTUAL (Users JOIN Nope);").await;
    assert_eq!(e, "no relvar named `Nope`");
}

#[tokio::test]
async fn expansion_is_bounded() {
    let (_dir, mut s) = setup().await;
    // Each view one level deeper than the last: refused once the expanded
    // depth passes the limit.
    let mut last = "Users".to_string();
    let mut refused = None;
    for i in 0..100 {
        let src = format!("VAR D{i} VIRTUAL ({last} WHERE id > 0);");
        match run(&mut s, &src).await {
            Ok(_) => last = format!("D{i}"),
            Err(e) => {
                refused = Some(e.to_string());
                break;
            }
        }
    }
    let e = refused.expect("the chain is refused");
    assert!(
        e.contains("nested too deeply once views are expanded"),
        "{e}"
    );
    // A query that pushes the deepest view past the limit is refused too,
    // while the view alone still works.
    assert_eq!(rows(&mut s, &last).await.len(), 2);
    let e = error(&mut s, &format!("({last} WHERE id > 0) {{ id }}")).await;
    assert!(
        e.contains("nested too deeply once views are expanded"),
        "{e}"
    );

    // A chain of plain aliases adds nothing to the tree, but each link is a
    // step to follow: refused at the depth limit rather than left to
    // overflow the stack when queried.
    let mut last = "Users".to_string();
    let mut refused = None;
    for i in 0..200 {
        match run(&mut s, &format!("VAR A{i} VIRTUAL ({last});")).await {
            Ok(_) => last = format!("A{i}"),
            Err(e) => {
                refused = Some((i, e.to_string()));
                break;
            }
        }
    }
    let (i, e) = refused.expect("the alias chain is refused");
    assert!(i < 100, "{i}");
    assert!(
        e.contains("nested too deeply once views are expanded"),
        "{e}"
    );
    assert_eq!(rows(&mut s, &last).await.len(), 2);

    // Each view twice the size of the last: refused once the expanded size
    // passes the limit, long before the depth does.
    run(&mut s, "VAR S0 VIRTUAL (Users);").await.unwrap();
    let mut refused = None;
    for i in 1..30 {
        let src = format!("VAR S{i} VIRTUAL (S{} JOIN S{});", i - 1, i - 1);
        if let Err(e) = run(&mut s, &src).await {
            refused = Some((i, e.to_string()));
            break;
        }
    }
    let (i, e) = refused.expect("the doubling is refused");
    assert!(i < 20, "refused only at S{i}");
    assert!(e.contains("too large once views are expanded"), "{e}");
}
