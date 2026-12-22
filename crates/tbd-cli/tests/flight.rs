//! End-to-end over the network: client -> Flight/gRPC -> server -> storage.

use tbd_cli::{Client, Response, render};

const SCHEMA: &str = include_str!("../../../examples/users_orders.td");

async fn start_server() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let engine = tbd_storage::Engine::open(dir.path()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(tbd_server::serve(engine, listener));
    (dir, url)
}

#[tokio::test]
async fn users_and_orders_over_flight() {
    let (_dir, url) = start_server().await;
    let mut c = Client::connect(&url).await.unwrap();

    let (responses, err) = c.execute(SCHEMA).await;
    assert!(err.is_none(), "{err:?}");
    assert_eq!(responses.len(), 19);
    let Response::Relation { heading, batches } = &responses[5] else {
        panic!("expected a relation")
    };
    assert_eq!(heading, "{ name CHAR, order_id INTEGER, total INTEGER }");
    assert_eq!(batches.iter().map(|b| b.num_rows()).sum::<usize>(), 2);
    assert!(render(&responses[7]).contains("Carol"));
    c.close().await.unwrap();
}

#[tokio::test]
async fn errors_are_rendered_against_the_source() {
    let (_dir, url) = start_server().await;
    let mut c = Client::connect(&url).await.unwrap();
    c.execute(SCHEMA).await;

    let (ok, err) = c
        .execute("Users { name };\nUsers WHERE name = 1;\nUsers;")
        .await;
    assert_eq!(ok.len(), 1, "statements before the error ran");
    let msg = err.unwrap().0;
    assert!(msg.contains("cannot compare CHAR with INTEGER"), "{msg}");
    assert!(msg.contains("2 │ Users WHERE name = 1"), "{msg}");

    let (_, err) = c.execute("Users JOIN").await;
    assert!(
        err.unwrap()
            .0
            .contains("expected a relation expression, found end of input")
    );
}

#[tokio::test]
async fn sessions_have_independent_transactions() {
    let (_dir, url) = start_server().await;
    let mut a = Client::connect(&url).await.unwrap();
    let mut b = Client::connect(&url).await.unwrap();
    a.execute(SCHEMA).await;

    let (_, err) = a
        .execute(
            "BEGIN TRANSACTION; DELETE Orders WHERE user_id = 2; DELETE Users WHERE user_id = 2;",
        )
        .await;
    assert!(err.is_none(), "{err:?}");

    let count = |r: &Response| match r {
        Response::Relation { batches, .. } => batches.iter().map(|b| b.num_rows()).sum::<usize>(),
        _ => panic!(),
    };
    let (r, _) = b.execute("Users;").await;
    assert_eq!(count(&r[0]), 3, "uncommitted delete is invisible to b");

    a.execute("COMMIT;").await;
    let (r, _) = b.execute("Users;").await;
    assert_eq!(count(&r[0]), 2);
}
