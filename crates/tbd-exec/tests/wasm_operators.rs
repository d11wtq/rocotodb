//! End-to-end tests of operators whose bodies are WASM modules:
//! `OPERATOR ... WASM FOREIGN "..." END OPERATOR`.

use datafusion::arrow::util::pretty::pretty_format_batches;
use tbd_exec::{ExecError, Outcome, Session};
use tbd_storage::Engine;

const COLLATZ: &str = include_str!("../wasm/collatz.wat");
const VOWELS: &str = include_str!("../wasm/vowels.wat");

/// A WASM operator's declaration, its module quoted as a string literal.
fn wasm_operator(signature: &str, module: &str) -> String {
    let quoted = module.replace('\\', "\\\\").replace('"', "\\\"");
    format!("OPERATOR {signature} WASM FOREIGN \"{quoted}\" END OPERATOR;")
}

fn setup() -> String {
    [
        wasm_operator("STEPS (N INTEGER) RETURNS INTEGER", COLLATZ),
        wasm_operator("VOWELS (S CHAR) RETURNS INTEGER", VOWELS),
        // An expression operator around a WASM one: inlined around it.
        "OPERATOR LONGER (N INTEGER) RETURNS BOOLEAN; RETURN STEPS(N) > 10; END OPERATOR;".into(),
        r#"VAR Nums REAL RELATION { n INTEGER, word CHAR } KEY { n };
        INSERT Nums RELATION {
            TUPLE { n 1, word "one" },
            TUPLE { n 6, word "six" },
            TUPLE { n 7, word "seven" },
            TUPLE { n 27, word "twenty-seven" }
        };"#
        .into(),
    ]
    .join("\n")
}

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

#[tokio::test]
async fn wasm_operators_are_called_from_queries() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new(Engine::open(dir.path()).unwrap());
    run(&mut s, &setup()).await.unwrap();

    assert_eq!(
        rows(
            &mut s,
            "EXTEND Nums : { steps := STEPS(n), vowels := VOWELS(word) } { n, steps, vowels }"
        )
        .await,
        [
            "| 1 | 0 | 2 |",
            "| 27 | 111 | 3 |",
            "| 6 | 8 | 1 |",
            "| 7 | 16 | 2 |"
        ]
    );
    // In a restriction, through an inlined operator, over an expression.
    assert_eq!(
        rows(&mut s, "(Nums WHERE LONGER(n + 1)) { n }").await,
        ["| 27 |", "| 6 |"]
    );
    // On a literal, which DataFusion may evaluate while planning.
    assert_eq!(
        rows(&mut s, "RELATION { TUPLE { s STEPS(27) } }").await,
        ["| 111 |"]
    );
}

#[tokio::test]
async fn wasm_operators_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut s = Session::new(Engine::open(dir.path()).unwrap());
        run(&mut s, &setup()).await.unwrap();
    }
    let mut s = Session::new(Engine::open(dir.path()).unwrap());
    assert_eq!(
        rows(
            &mut s,
            "(EXTEND Nums : { s := STEPS(n) } WHERE n = 7) { s }"
        )
        .await,
        ["| 16 |"]
    );
}

#[tokio::test]
async fn wasm_operator_errors() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new(Engine::open(dir.path()).unwrap());
    run(&mut s, &setup()).await.unwrap();

    // Refused at declaration: a signature the contract can't carry, a
    // module that doesn't meet it, and one that doesn't parse.
    let e = error(
        &mut s,
        &wasm_operator("F (N INTEGER) RETURNS CHAR", COLLATZ),
    )
    .await;
    assert!(
        e.contains("takes INTEGER and CHAR parameters and returns INTEGER"),
        "{e}"
    );
    let e = error(
        &mut s,
        &wasm_operator("F (S CHAR) RETURNS INTEGER", COLLATZ),
    )
    .await;
    assert!(e.contains("`run` must take 4 i32s"), "{e}");
    let e = error(&mut s, &wasm_operator("F () RETURNS INTEGER", "(module")).await;
    assert!(e.starts_with("invalid WASM operator"), "{e}");
    let big = r#"(module (memory (export "memory") 4097)
        (func (export "alloc") (param i32) (result i32) (i32.const 0))
        (func (export "run") (param i32 i32)))"#;
    let e = error(&mut s, &wasm_operator("BIG () RETURNS INTEGER", big)).await;
    assert!(e.contains("cannot be instantiated"), "{e}");
    assert!(
        error(&mut s, "RELATION { TUPLE { b BIG() } };")
            .await
            .contains("no operator")
    );

    // A trap at run time fails the statement, in our words.
    let boom = r#"(module (memory (export "memory") 1)
        (func (export "alloc") (param i32) (result i32) (i32.const 0))
        (func (export "run") (param i32 i32 i32) unreachable))"#;
    run(
        &mut s,
        &wasm_operator("BOOM (N INTEGER) RETURNS INTEGER", boom),
    )
    .await
    .unwrap();
    let e = error(&mut s, "EXTEND Nums : { b := BOOM(n) }").await;
    assert!(e.starts_with("operator `BOOM` failed:"), "{e}");
}

#[tokio::test]
async fn a_rolled_back_operator_can_be_declared_again_differently() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new(Engine::open(dir.path()).unwrap());
    run(&mut s, &setup()).await.unwrap();
    let src = |module: &str| {
        format!(
            "BEGIN TRANSACTION; {} {}",
            wasm_operator("F (N INTEGER) RETURNS INTEGER", module),
            "EXTEND Nums : { f := F(n) } WHERE n = 7;"
        )
    };
    let double = include_str!("../wasm/double.wat");
    // Compiled and cached, then rolled back.
    let out = run(&mut s, &format!("{} ROLLBACK;", src(COLLATZ)))
        .await
        .unwrap();
    assert!(out[2].contains("| 16 "), "{}", out[2]);
    // The same name, another module: not the cached one.
    let out = run(&mut s, &format!("{} COMMIT;", src(double)))
        .await
        .unwrap();
    assert!(out[2].contains("| 15 "), "{}", out[2]);
}
