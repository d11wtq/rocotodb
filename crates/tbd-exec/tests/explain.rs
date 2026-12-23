//! End-to-end tests of `EXPLAIN [ANALYZE] expr`.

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
    VAR BigOrders VIRTUAL (Orders WHERE total >= 1000);
"#;

async fn run(s: &mut Session, src: &str) -> Result<String, ExecError> {
    let mut last = String::new();
    for stmt in tbd_lang::parse(src).unwrap_or_else(|e| panic!("{e}")) {
        last = match s.execute(&stmt).await? {
            Outcome::Done(msg) => msg,
            Outcome::Relation { .. } => panic!("EXPLAIN returned a relation"),
        };
    }
    Ok(last)
}

async fn setup() -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new(Engine::open(dir.path()).unwrap());
    run(&mut s, SETUP).await.unwrap();
    (dir, s)
}

#[tokio::test]
async fn explain_shows_each_plan() {
    let (_dir, mut s) = setup().await;
    let out = run(&mut s, "EXPLAIN (BigOrders JOIN Users) { name };")
        .await
        .unwrap();
    for section in ["logical plan:", "optimised logical plan:", "physical plan:"] {
        assert!(out.contains(section), "{out}");
    }
    // The view is expanded: its filter shows.
    assert!(out.contains("Filter"), "{out}");
}

#[tokio::test]
async fn only_analyze_runs_the_query() {
    let (_dir, mut s) = setup().await;
    // Plans fine, but fails when run: dividing by zero.
    let q = "EXTEND Users : { x := id / 0 }";
    let out = run(&mut s, &format!("EXPLAIN {q};")).await.unwrap();
    assert!(!out.contains("output_rows"), "{out}");
    let e = run(&mut s, &format!("EXPLAIN ANALYZE {q};"))
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("zero"), "{e}");
}

#[tokio::test]
async fn analyze_runs_the_query() {
    let (_dir, mut s) = setup().await;
    let out = run(&mut s, "EXPLAIN ANALYZE BigOrders;").await.unwrap();
    assert!(out.contains("output_rows=2"), "{out}");
}

#[tokio::test]
async fn explain_checks_the_query() {
    let (_dir, mut s) = setup().await;
    let e = run(&mut s, "EXPLAIN Nope;").await.unwrap_err().to_string();
    assert!(e.contains("no relvar named `Nope`"), "{e}");
}
