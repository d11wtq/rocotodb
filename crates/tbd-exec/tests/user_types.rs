//! End-to-end tests of user-defined types: TYPE, selectors and THE_.

use std::sync::Arc;

use datafusion::arrow::util::pretty::pretty_format_batches;
use tbd_exec::{ExecError, Outcome, Session};
use tbd_storage::Engine;

const SHAPES: &str = r#"
    TYPE POINT POSSREP { X INTEGER, Y INTEGER };
    TYPE LABEL POSSREP { TEXT CHAR, AT POINT };
    VAR Shapes REAL RELATION { id INTEGER, at POINT } KEY { id };
    VAR Places REAL RELATION { at POINT, name CHAR } KEY { at };
    INSERT Shapes RELATION {
        TUPLE { id 1, at POINT(1, 2) },
        TUPLE { id 2, at POINT(3, 4) },
        TUPLE { id 3, at POINT(1, 2) }
    };
    INSERT Places RELATION {
        TUPLE { at POINT(1, 2), name "home" },
        TUPLE { at POINT(5, 5), name "away" }
    };
"#;

struct Db {
    _dir: tempfile::TempDir,
    engine: Arc<Engine>,
}

fn db() -> Db {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path()).unwrap();
    Db { _dir: dir, engine }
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

async fn shapes() -> (Db, Session) {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, SHAPES).await.unwrap();
    (db, s)
}

#[tokio::test]
async fn selectors_and_components() {
    let (_db, mut s) = shapes().await;
    assert_eq!(
        rows(
            &mut s,
            "EXTEND Shapes : { x := THE_X(at), y := THE_Y(at) } { id, x, y }"
        )
        .await,
        ["| 1 | 1 | 2 |", "| 2 | 3 | 4 |", "| 3 | 1 | 2 |"]
    );
    // Whole values compare for equality.
    assert_eq!(
        rows(&mut s, "(Shapes WHERE at = POINT(1, 1 + 1)) { id }").await,
        ["| 1 |", "| 3 |"]
    );
    assert_eq!(
        rows(&mut s, "(Shapes WHERE at <> POINT(1, 2)) { id }").await,
        ["| 2 |"]
    );
    // A projection on a user-typed attribute is a set.
    assert_eq!(
        rows(&mut s, "EXTEND Shapes { at } : { x := THE_X(at) } { x }").await,
        ["| 1 |", "| 3 |"]
    );
    // Join on a user-typed attribute.
    assert_eq!(
        rows(&mut s, "(Shapes JOIN Places) { id, name }").await,
        ["| 1 | home |", "| 3 | home |"]
    );
    // Types nest: a LABEL has a POINT.
    assert_eq!(
        rows(
            &mut s,
            r#"EXTEND RELATION { TUPLE { l LABEL("here", POINT(7, 8)) } } :
                { y := THE_Y(THE_AT(l)), t := THE_TEXT(l) } { t, y }"#
        )
        .await,
        ["| here | 8 |"]
    );
}

#[tokio::test]
async fn user_typed_values_are_returned_as_structs() {
    let (_db, mut s) = shapes().await;
    let Outcome::Relation { heading, batches } = s
        .execute(&tbd_lang::parse("Places WHERE name = \"home\"").unwrap()[0])
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(heading.to_string(), "{ at POINT, name CHAR }");
    let table = pretty_format_batches(&batches).unwrap().to_string();
    assert!(table.contains("{X: 1, Y: 2}"), "{table}");
}

#[tokio::test]
async fn keys_updates_and_operators_over_user_types() {
    let (_db, mut s) = shapes().await;
    let e = error(
        &mut s,
        r#"INSERT Places RELATION { TUPLE { at POINT(1, 2), name "dup" } }"#,
    )
    .await;
    assert!(e.contains("key constraint violated"), "{e}");

    run(
        &mut s,
        "OPERATOR SWAP (P POINT) RETURNS POINT; RETURN POINT(THE_Y(P), THE_X(P)); END OPERATOR;",
    )
    .await
    .unwrap();
    run(&mut s, "UPDATE Shapes WHERE id = 2 : { at := SWAP(at) }")
        .await
        .unwrap();
    assert_eq!(
        rows(&mut s, "(Shapes WHERE at = POINT(4, 3)) { id }").await,
        ["| 2 |"]
    );
    run(&mut s, "DELETE Shapes WHERE at = SWAP(POINT(2, 1))")
        .await
        .unwrap();
    assert_eq!(rows(&mut s, "Shapes { id }").await, ["| 2 |"]);
}

#[tokio::test]
async fn user_typed_data_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut s = Session::new(Engine::open(dir.path()).unwrap());
        run(&mut s, SHAPES).await.unwrap();
    }
    let mut s = Session::new(Engine::open(dir.path()).unwrap());
    assert_eq!(
        rows(&mut s, "EXTEND Places : { x := THE_X(at) } { name, x }").await,
        ["| away | 5 |", "| home | 1 |"]
    );
}

#[tokio::test]
async fn type_errors() {
    let (_db, mut s) = shapes().await;
    for (src, want) in [
        (
            "VAR R REAL RELATION { p SPOT } KEY { p };",
            "no type named `SPOT`",
        ),
        (
            "TYPE POINT POSSREP { Z INTEGER };",
            "type `POINT` already exists",
        ),
        (
            "TYPE INTEGER POSSREP { Z INTEGER };",
            "type `INTEGER` already exists",
        ),
        (
            "TYPE LENGTH POSSREP { Z INTEGER };",
            "operator `LENGTH` already exists",
        ),
        (
            "TYPE P2 POSSREP { Z INTEGER, Z CHAR };",
            "component `Z` is declared twice",
        ),
        (
            "OPERATOR POINT (X INTEGER) RETURNS INTEGER; RETURN X; END OPERATOR;",
            "operator `POINT` already exists",
        ),
        (
            "OPERATOR THE_Z (X INTEGER) RETURNS INTEGER; RETURN X; END OPERATOR;",
            "names starting with THE_",
        ),
        (
            "TYPE THE_X POSSREP { V INTEGER };",
            "names starting with THE_",
        ),
        (
            "Shapes WHERE at = POINT(1)",
            "POINT takes 2 arguments, but 1 were given",
        ),
        (
            r#"Shapes WHERE at = POINT(1, "2")"#,
            "argument 2 of POINT must be INTEGER, found CHAR",
        ),
        ("Shapes WHERE THE_Z(at) = 1", "POINT has no component `Z`"),
        ("Shapes WHERE THE_X(id) = 1", "INTEGER has no components"),
        ("Shapes WHERE at = 1", "cannot compare POINT with INTEGER"),
        (
            "Shapes WHERE at < POINT(0, 0)",
            "values of POINT have no order",
        ),
        (
            "SUMMARIZE Shapes BY { } : { m := MAX(at) }",
            "values of POINT have no order",
        ),
        (
            r#"Shapes WHERE at = LABEL("a", POINT(1, 2))"#,
            "cannot compare POINT with LABEL",
        ),
    ] {
        let e = error(&mut s, src).await;
        assert!(e.contains(want), "{src}: {e}");
    }
}

#[tokio::test]
async fn nesting_is_bounded() {
    // T0 has one component; each Tn has two of T(n-1), doubling in size.
    let (_db, mut s) = shapes().await;
    run(&mut s, "TYPE T0 POSSREP { A INTEGER };").await.unwrap();
    for n in 1..=8 {
        let src = format!("TYPE T{n} POSSREP {{ A T{p}, B T{p} }};", p = n - 1);
        run(&mut s, &src).await.unwrap();
    }
    let e = error(&mut s, "TYPE T9 POSSREP { A T8, B T8 };").await;
    assert!(e.contains("nests more than 1024 components"), "{e}");
}

const RANGES: &str = r#"
    OPERATOR WIDTH (LO INTEGER, HI INTEGER) RETURNS INTEGER; RETURN HI - LO; END OPERATOR;
    TYPE RANGE POSSREP { LO INTEGER, HI INTEGER CONSTRAINT LO <= HI AND WIDTH(LO, HI) <= 100 };
    TYPE SPAN POSSREP { R RANGE, NAME CHAR CONSTRAINT LENGTH(NAME) > 0 };
    VAR Ranges REAL RELATION { id INTEGER, r RANGE } KEY { id };
    INSERT Ranges RELATION { TUPLE { id 1, r RANGE(1, 5) }, TUPLE { id 2, r RANGE(10, 10) } };
"#;

fn violates(e: ExecError, type_name: &str) {
    assert!(matches!(e, ExecError::TypeConstraint(_)), "{e:?}");
    let want = format!("a value of type {type_name} would violate the type's constraint");
    assert_eq!(e.to_string(), want);
}

#[tokio::test]
async fn selectors_check_type_constraints() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, RANGES).await.unwrap();

    // Literal arguments, computed arguments, and a user operator in the
    // constraint.
    violates(
        run(&mut s, "RELATION { TUPLE { r RANGE(5, 1) } }")
            .await
            .unwrap_err(),
        "RANGE",
    );
    violates(
        run(&mut s, "RELATION { TUPLE { r RANGE(0, 101) } }")
            .await
            .unwrap_err(),
        "RANGE",
    );
    assert_eq!(
        rows(&mut s, "EXTEND RELATION { TUPLE { r RANGE(0, 100) } } : { w := WIDTH(THE_LO(r), THE_HI(r)) } { w }").await,
        ["| 100 |"]
    );
    // One failing row fails the whole query.
    violates(
        run(&mut s, "EXTEND Ranges : { s := RANGE(THE_HI(r), 6) }")
            .await
            .unwrap_err(),
        "RANGE",
    );
    // Nested selectors check each type.
    violates(
        run(&mut s, r#"RELATION { TUPLE { s SPAN(RANGE(1, 2), "") } }"#)
            .await
            .unwrap_err(),
        "SPAN",
    );
    violates(
        run(&mut s, r#"RELATION { TUPLE { s SPAN(RANGE(2, 1), "a") } }"#)
            .await
            .unwrap_err(),
        "RANGE",
    );

    // Updates and inserts that would store a bad value change nothing.
    violates(
        run(
            &mut s,
            "UPDATE Ranges : { r := RANGE(THE_LO(r), THE_HI(r) - 3) }",
        )
        .await
        .unwrap_err(),
        "RANGE",
    );
    violates(
        run(
            &mut s,
            "INSERT Ranges RELATION { TUPLE { id 3, r RANGE(3, 1) } }",
        )
        .await
        .unwrap_err(),
        "RANGE",
    );
    assert_eq!(
        rows(
            &mut s,
            "EXTEND Ranges : { lo := THE_LO(r), hi := THE_HI(r) } { id, lo, hi }"
        )
        .await,
        ["| 10 | 2 | 10 |", "| 5 | 1 | 1 |"]
    );
}

#[tokio::test]
async fn type_constraints_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut s = Session::new(Engine::open(dir.path()).unwrap());
        run(&mut s, RANGES).await.unwrap();
    }
    let mut s = Session::new(Engine::open(dir.path()).unwrap());
    violates(
        run(&mut s, "RELATION { TUPLE { r RANGE(5, 1) } }")
            .await
            .unwrap_err(),
        "RANGE",
    );
}

#[tokio::test]
async fn type_constraint_errors() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    for (src, want) in [
        (
            "TYPE T POSSREP { X INTEGER CONSTRAINT X + 1 };",
            "a type constraint must be BOOLEAN, found INTEGER",
        ),
        (
            "TYPE T POSSREP { X INTEGER CONSTRAINT Y > 0 };",
            "no attribute `Y`",
        ),
        // A type cannot use its own selector: it does not exist yet.
        ("TYPE T POSSREP { X INTEGER CONSTRAINT T(X) = T(0) };", "T"),
    ] {
        let e = error(&mut s, src).await;
        assert!(e.contains(want), "{src}: {e}");
    }
}
#[tokio::test]
async fn components_read_after_a_join() {
    // DataFusion's optimizer pushes field access towards the scans; it
    // must not do so through the projection that renames a join's columns.
    let (_db, mut s) = shapes().await;
    run(
        &mut s,
        r#"VAR Names REAL RELATION { id INTEGER, name CHAR } KEY { id };
           INSERT Names RELATION { TUPLE { id 1, name "one" } };"#,
    )
    .await
    .unwrap();
    assert_eq!(
        rows(
            &mut s,
            "EXTEND (Names JOIN Shapes) : { x := THE_X(at) } { name, x }"
        )
        .await,
        ["| one | 1 |"]
    );
}

#[tokio::test]
async fn unused_arguments_are_still_checked() {
    let db = db();
    let mut s = Session::new(db.engine.clone());
    run(&mut s, RANGES).await.unwrap();
    run(
        &mut s,
        "OPERATOR ONE (X RANGE) RETURNS INTEGER; RETURN 1; END OPERATOR;
         OPERATOR FIRST (A INTEGER, X RANGE) RETURNS INTEGER; RETURN A; END OPERATOR;",
    )
    .await
    .unwrap();
    violates(
        run(&mut s, "EXTEND Ranges : { n := ONE(RANGE(5, 1)) }")
            .await
            .unwrap_err(),
        "RANGE",
    );
    // Nested: the unused argument is itself a call whose argument fails.
    violates(
        run(
            &mut s,
            "EXTEND Ranges : { n := FIRST(2, RANGE(THE_HI(r), 0)) }",
        )
        .await
        .unwrap_err(),
        "RANGE",
    );
    assert_eq!(
        rows(
            &mut s,
            "EXTEND Ranges : { n := FIRST(THE_LO(r), RANGE(0, 1)) } { n }"
        )
        .await,
        ["| 1 |", "| 10 |"]
    );
}
