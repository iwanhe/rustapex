//! Transactions (E05-008) and catalogue discovery (E05-005) against a real PostgreSQL.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use rustapex_db::{
    DatabaseAdapter, DatabaseError, QueryRequest, TableKind, TableRef, TransactionOptions, Value,
};
use rustapex_db_postgres::PostgresAdapter;
use sqlx::PgPool;

async fn setup(pool: PgPool) -> PostgresAdapter {
    sqlx::raw_sql(
        "create table requests (id bigint primary key, amount numeric(18,2) not null);
         create table request_audit (id bigserial primary key, request_id bigint not null, action text not null);
         create table counter (id int primary key, n int not null);
         insert into counter values (1, 0);",
    )
    .execute(&pool)
    .await
    .unwrap();
    PostgresAdapter::new(pool)
}

fn q(sql: &'static str, params: Vec<Value>) -> QueryRequest {
    QueryRequest::new(sql, params)
}

async fn count(db: &PostgresAdapter, table: &'static str) -> i64 {
    let sql = match table {
        "requests" => "select count(*) from requests",
        _ => "select count(*) from request_audit",
    };
    match &db.query(q(sql, vec![])).await.unwrap().rows[0][0] {
        Value::Int(n) => *n,
        other => panic!("{other:?}"),
    }
}

#[sqlx::test(migrations = false)]
async fn commit_persists_data_and_audit_together(pool: PgPool) {
    let db = setup(pool).await;
    let mut tx = db.begin(TransactionOptions::default()).await.unwrap();
    tx.execute(q(
        "insert into requests values ($1, $2)",
        vec![Value::Int(1), Value::Int(100)],
    ))
    .await
    .unwrap();
    tx.execute(q(
        "insert into request_audit (request_id, action) values ($1, 'create')",
        vec![Value::Int(1)],
    ))
    .await
    .unwrap();
    // Reads inside the transaction see its own writes.
    let inside = tx
        .query(q("select count(*) from requests", vec![]))
        .await
        .unwrap();
    assert_eq!(inside.rows[0][0], Value::Int(1));
    tx.commit().await.unwrap();
    assert_eq!(
        (count(&db, "requests").await, count(&db, "audit").await),
        (1, 1)
    );
}

#[sqlx::test(migrations = false)]
async fn failure_after_dml_rolls_back_data_and_audit(pool: PgPool) {
    let db = setup(pool).await;
    let mut tx = db.begin(TransactionOptions::default()).await.unwrap();
    tx.execute(q("insert into requests values (1, 100)", vec![]))
        .await
        .unwrap();
    tx.execute(q(
        "insert into request_audit (request_id, action) values (1, 'create')",
        vec![],
    ))
    .await
    .unwrap();
    // Violates the primary key: the transaction is now failed.
    let err = tx
        .execute(q("insert into requests values (1, 200)", vec![]))
        .await
        .unwrap_err();
    assert!(matches!(err, DatabaseError::Constraint { .. }), "{err:?}");
    tx.rollback().await.unwrap();
    assert_eq!(
        (count(&db, "requests").await, count(&db, "audit").await),
        (0, 0)
    );
}

#[sqlx::test(migrations = false)]
async fn dropping_an_uncommitted_transaction_rolls_back(pool: PgPool) {
    let db = setup(pool).await;
    {
        let mut tx = db.begin(TransactionOptions::default()).await.unwrap();
        tx.execute(q("insert into requests values (7, 1)", vec![]))
            .await
            .unwrap();
        // dropped here without commit — e.g. a handler returned early with `?`
    }
    assert_eq!(count(&db, "requests").await, 0);
}

#[sqlx::test(migrations = false)]
async fn statement_timeout_cancels_long_statements(pool: PgPool) {
    let db = setup(pool).await;
    let options = TransactionOptions {
        statement_timeout: Some(Duration::from_millis(100)),
    };
    let mut tx = db.begin(options).await.unwrap();
    let err = tx.query(q("select pg_sleep(2)", vec![])).await.unwrap_err();
    assert!(matches!(err, DatabaseError::Timeout), "{err:?}");
    drop(tx);
    // The timeout was transaction-local: a fresh call is not limited.
    db.query(q("select pg_sleep(0.2)::text", vec![]))
        .await
        .unwrap();
}

#[sqlx::test(migrations = false)]
async fn concurrent_transactions_on_one_row_serialise_without_deadlock(pool: PgPool) {
    let db = Arc::new(setup(pool).await);
    let mut tasks = Vec::new();
    for _ in 0..10 {
        let db = Arc::clone(&db);
        tasks.push(tokio::spawn(async move {
            let mut tx = db.begin(TransactionOptions::default()).await.unwrap();
            tx.execute(q("update counter set n = n + 1 where id = 1", vec![]))
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(10)).await;
            tx.commit().await.unwrap();
        }));
    }
    tokio::time::timeout(Duration::from_secs(20), async {
        for t in tasks {
            t.await.unwrap();
        }
    })
    .await
    .expect("transactions did not finish (deadlock?)");
    let n = db.query(q("select n from counter", vec![])).await.unwrap();
    assert_eq!(n.rows[0][0], Value::Int(10));
}

#[sqlx::test(migrations = false)]
async fn lists_tables_and_views_and_describes_them(pool: PgPool) {
    sqlx::raw_sql(
        "create schema sales;
         create table sales.orders (id bigint primary key, customer text not null, note text);
         create view sales.open_orders as select id, customer from sales.orders;",
    )
    .execute(&pool)
    .await
    .unwrap();
    let db = setup(pool).await;

    let all = db.list_tables(None).await.unwrap();
    let names: Vec<_> = all
        .iter()
        .map(|t| format!("{}.{}", t.schema, t.name))
        .collect();
    for expected in ["public.requests", "sales.orders", "sales.open_orders"] {
        assert!(
            names.contains(&expected.to_owned()),
            "{expected} missing in {names:?}"
        );
    }
    assert!(
        names
            .iter()
            .all(|n| !n.starts_with("pg_catalog.") && !n.starts_with("information_schema."))
    );

    let sales = db.list_tables(Some("sales")).await.unwrap();
    assert_eq!(sales.len(), 2);
    assert_eq!(
        sales.iter().find(|t| t.name == "open_orders").unwrap().kind,
        TableKind::View
    );

    let orders = db
        .describe_table(TableRef {
            schema: Some("sales"),
            name: "orders",
        })
        .await
        .unwrap();
    let cols: Vec<_> = orders
        .columns
        .iter()
        .map(|c| (c.name.as_str(), c.nullable, c.primary_key))
        .collect();
    assert_eq!(
        cols,
        [
            ("id", false, true),
            ("customer", false, false),
            ("note", true, false)
        ]
    );

    let view = db
        .describe_table(TableRef {
            schema: Some("sales"),
            name: "open_orders",
        })
        .await
        .unwrap();
    assert_eq!(view.columns.len(), 2);

    let missing = db
        .describe_table(TableRef {
            schema: None,
            name: "nope",
        })
        .await;
    assert!(matches!(missing, Err(DatabaseError::NotFound(_))));
}
