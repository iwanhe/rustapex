//! Typed query binding against a real PostgreSQL (E05-004).
//! Each test gets a throw-away database from `DATABASE_URL` via `#[sqlx::test]`.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use rustapex_db::{
    ConstraintKind, DatabaseAdapter, DatabaseError, NamedQuery, QueryRequest, Value, ValueType,
};
use rustapex_db_postgres::PostgresAdapter;
use sqlx::PgPool;
use time::macros::{date, datetime};

async fn adapter_with_table(pool: PgPool) -> PostgresAdapter {
    sqlx::raw_sql(
        "create table items (
            id          bigint generated always as identity primary key,
            code        varchar(20) not null unique,
            qty         integer,
            small       smallint,
            ratio       real,
            price       numeric(18,2),
            active      boolean,
            due_on      date,
            local_ts    timestamp,
            created_at  timestamptz,
            ref         uuid,
            attrs       jsonb,
            note        text check (note is distinct from 'forbidden'),
            ip          inet
         )",
    )
    .execute(&pool)
    .await
    .unwrap();
    PostgresAdapter::new(pool)
}

fn named(adapter: &PostgresAdapter, sql: &str, values: &[(&str, Value)]) -> QueryRequest {
    let map: BTreeMap<String, Value> = values
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect();
    NamedQuery::parse(sql)
        .unwrap()
        .bind(adapter.dialect(), &map)
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn round_trips_every_supported_type(pool: PgPool) {
    let db = adapter_with_table(pool).await;
    let uuid = uuid::Uuid::now_v7();
    let price: Decimal = "1234567890123456.78".parse().unwrap();
    let insert = named(
        &db,
        "insert into items (code, qty, small, ratio, price, active, due_on, local_ts, created_at, ref, attrs, note)
         values (:CODE, :QTY, :SMALL, :RATIO, :PRICE, :ACTIVE, :DUE, :LOCAL, :CREATED, :REF, :ATTRS, :NOTE)",
        &[
            ("CODE", "A-1".into()),
            ("QTY", Value::Int(42)),
            ("SMALL", Value::Int(7)),
            ("RATIO", Value::Float(0.5)),
            ("PRICE", Value::Decimal(price)),
            ("ACTIVE", Value::Bool(true)),
            ("DUE", Value::Date(date!(2026 - 12 - 31))),
            ("LOCAL", Value::Timestamp(datetime!(2026-12-06 10:30:00))),
            ("CREATED", Value::TimestampTz(datetime!(2026-12-06 03:30:00 UTC))),
            ("REF", Value::Uuid(uuid)),
            ("ATTRS", Value::Json(serde_json::json!({"color": "red"}))),
            ("NOTE", "Catatan ✓ unicode".into()),
        ],
    );
    assert_eq!(db.execute(insert).await.unwrap().rows_affected, 1);

    let result = db
        .query(named(
            &db,
            "select code, qty, small, ratio, price, active, due_on, local_ts, created_at, ref, attrs, note
               from items where code = :code",
            &[("CODE", "A-1".into())],
        ))
        .await
        .unwrap();
    assert_eq!(result.rows.len(), 1);
    assert_eq!(
        result.rows[0],
        vec![
            Value::Text("A-1".into()),
            Value::Int(42),
            Value::Int(7),
            Value::Float(0.5),
            Value::Decimal(price),
            Value::Bool(true),
            Value::Date(date!(2026 - 12 - 31)),
            Value::Timestamp(datetime!(2026-12-06 10:30:00)),
            Value::TimestampTz(datetime!(2026-12-06 03:30:00 UTC)),
            Value::Uuid(uuid),
            Value::Json(serde_json::json!({"color": "red"})),
            Value::Text("Catatan ✓ unicode".into()),
        ]
    );
    let types: Vec<_> = result.columns.iter().map(|c| c.value_type).collect();
    assert_eq!(types[4], Some(ValueType::Decimal));
    assert_eq!(result.columns[8].db_type, "TIMESTAMPTZ");
}

#[sqlx::test(migrations = false)]
async fn untyped_null_works_for_any_column_type(pool: PgPool) {
    let db = adapter_with_table(pool).await;
    let insert = named(
        &db,
        "insert into items (code, qty, price, due_on, created_at, ref, attrs, active)
         values (:CODE, :N, :N, :N, :N, :N, :N, :N)",
        &[("CODE", "NULLS".into()), ("N", Value::Null)],
    );
    db.execute(insert).await.unwrap();
    let r = db
        .query(QueryRequest::new(
            "select qty, price, due_on, created_at, ref, attrs, active from items where qty is null",
            vec![],
        ))
        .await
        .unwrap();
    assert_eq!(r.rows, vec![vec![Value::Null; 7]]);
}

#[sqlx::test(migrations = false)]
async fn injection_payloads_are_stored_verbatim(pool: PgPool) {
    let db = adapter_with_table(pool).await;
    let payloads = [
        "x'); drop table items; --",
        "' or '1'='1",
        "$$; delete from items; $$",
        ":CODE",
        "\\'; select pg_sleep(5); --",
    ];
    for (i, p) in payloads.iter().enumerate() {
        let req = named(
            &db,
            "insert into items (code, note) values (:CODE, :NOTE)",
            &[("CODE", format!("P{i}").into()), ("NOTE", (*p).into())],
        );
        db.execute(req).await.unwrap();
    }
    for (i, p) in payloads.iter().enumerate() {
        let r = db
            .query(named(
                &db,
                "select note from items where code = :C",
                &[("C", format!("P{i}").into())],
            ))
            .await
            .unwrap();
        assert_eq!(r.rows, vec![vec![Value::Text((*p).into())]]);
    }
    let count = db
        .query(QueryRequest::new("select count(*) from items", vec![]))
        .await
        .unwrap();
    assert_eq!(count.rows[0][0], Value::Int(payloads.len() as i64));

    // A value that looks like a predicate matches nothing instead of everything.
    let none = db
        .query(named(
            &db,
            "select code from items where code = :C",
            &[("C", "' or '1'='1".into())],
        ))
        .await
        .unwrap();
    assert!(none.rows.is_empty());
}

#[sqlx::test(migrations = false)]
async fn max_rows_truncates_and_empty_results_keep_columns(pool: PgPool) {
    let db = adapter_with_table(pool).await;
    db.execute(QueryRequest::new(
        "insert into items (code) select 'C' || g from generate_series(1, 25) g",
        vec![],
    ))
    .await
    .unwrap();

    let r = db
        .query(QueryRequest::new("select code from items order by id", vec![]).with_max_rows(10))
        .await
        .unwrap();
    assert_eq!(r.rows.len(), 10);
    assert!(r.truncated);

    let all = db
        .query(QueryRequest::new("select code from items", vec![]).with_max_rows(25))
        .await
        .unwrap();
    assert_eq!(all.rows.len(), 25);
    assert!(!all.truncated);

    let empty = db
        .query(named(
            &db,
            "select code, price from items where code = :C",
            &[("C", "none".into())],
        ))
        .await
        .unwrap();
    assert!(empty.rows.is_empty());
    let names: Vec<_> = empty.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["code", "price"]);
}

#[sqlx::test(migrations = false)]
async fn constraint_violations_are_classified(pool: PgPool) {
    let db = adapter_with_table(pool).await;
    let insert = |code: Value, note: Value| {
        named(
            &db,
            "insert into items (code, note) values (:C, :N)",
            &[("C", code), ("N", note)],
        )
    };
    db.execute(insert("DUP".into(), Value::Null)).await.unwrap();

    let cases = [
        (insert("DUP".into(), Value::Null), ConstraintKind::Unique),
        (insert(Value::Null, Value::Null), ConstraintKind::NotNull),
        (
            insert("CHK".into(), "forbidden".into()),
            ConstraintKind::Check,
        ),
    ];
    for (req, expected) in cases {
        match db.execute(req).await {
            Err(DatabaseError::Constraint { kind, .. }) => assert_eq!(kind, expected),
            other => panic!("expected {expected:?}, got {other:?}"),
        }
    }
}

#[sqlx::test(migrations = false)]
async fn type_mismatch_and_unsupported_types_are_clear_errors(pool: PgPool) {
    let db = adapter_with_table(pool).await;
    // A text value is not silently coerced into an integer comparison.
    let mismatch = db
        .query(named(
            &db,
            "select code from items where qty = :Q",
            &[("Q", "abc".into())],
        ))
        .await;
    assert!(
        matches!(mismatch, Err(DatabaseError::Query(_))),
        "{mismatch:?}"
    );

    db.execute(QueryRequest::new(
        "insert into items (code, ip) values ('IP', '10.0.0.1')",
        vec![],
    ))
    .await
    .unwrap();
    let unsupported = db
        .query(QueryRequest::new("select ip from items", vec![]))
        .await;
    match unsupported {
        Err(DatabaseError::InvalidRequest(msg)) => assert!(msg.contains("::text"), "{msg}"),
        other => panic!("expected unsupported-type error, got {other:?}"),
    }
    let cast = db
        .query(QueryRequest::new("select ip::text from items", vec![]))
        .await
        .unwrap();
    assert_eq!(cast.rows[0][0], Value::Text("10.0.0.1/32".into()));
}

#[sqlx::test(migrations = false)]
async fn parameter_count_mismatch_is_rejected(pool: PgPool) {
    let db = adapter_with_table(pool).await;
    let r = db
        .query(QueryRequest::new(
            "select $1::int, $2::int",
            vec![Value::Int(1)],
        ))
        .await;
    assert!(r.is_err());
}

#[sqlx::test]
async fn describe_query_reads_columns_and_parameter_types_without_running(pool: PgPool) {
    let db = adapter_with_table(pool).await;
    let d = db
        .describe_query(
            "select id, code, price, due_on, created_at, attrs from items \
             where qty > $1 and due_on <= $2 and code = $3",
        )
        .await
        .unwrap();
    let cols: Vec<(&str, &str)> = d
        .columns
        .iter()
        .map(|c| (c.name.as_str(), c.data_type.as_str()))
        .collect();
    assert_eq!(
        cols,
        [
            ("id", "bigint"),
            ("code", "character varying"),
            ("price", "numeric"),
            ("due_on", "date"),
            ("created_at", "timestamp with time zone"),
            ("attrs", "jsonb"),
        ]
    );
    assert_eq!(d.params, ["integer", "date", "text"]);

    // A column that does not exist fails like the query would, and nothing ran.
    let err = db
        .describe_query("select missing_column from items")
        .await
        .unwrap_err();
    assert!(!matches!(err, DatabaseError::Unavailable(_)), "{err:?}");
    assert!(
        db.describe_query("select * from no_such_table")
            .await
            .is_err()
    );
}
