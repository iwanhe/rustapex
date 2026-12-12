//! Table-based lists of values against a real PostgreSQL (E06-012).
#![allow(clippy::unwrap_used)]

use rustapex_data::{DataError, LovAccess, LovScope, MAX_LOV_ROWS};
use rustapex_db::{DatabaseAdapter, TableRef};
use rustapex_db_postgres::PostgresAdapter;
use serde_json::json;
use sqlx::PgPool;

/// 1,200 departments with integer codes; one has a null code and one a label with LIKE wildcards.
async fn setup(pool: PgPool) -> (PostgresAdapter, LovAccess) {
    sqlx::raw_sql(
        "create table departments (
            id bigint generated always as identity primary key,
            code integer,
            name varchar(60) not null,
            secret text default 'hidden'
         );
         insert into departments (code, name)
         select g, 'Department ' || lpad(g::text, 4, '0') from generate_series(1, 1200) g;
         insert into departments (code, name) values (null, 'Aaa no code'), (5000, '100% _special_');",
    )
    .execute(&pool)
    .await
    .unwrap();
    let db = PostgresAdapter::new(pool);
    let meta = db
        .describe_table(TableRef {
            schema: None,
            name: "departments",
        })
        .await
        .unwrap();
    let lov = LovAccess::new(db.dialect(), &meta, "code", "name").unwrap();
    (db, lov)
}

fn all() -> LovScope {
    LovScope::default()
}

#[sqlx::test(migrations = false)]
async fn lists_are_bounded_ordered_by_label_and_skip_null_values(pool: PgPool) {
    let (db, lov) = setup(pool).await;
    let page = lov.fetch(&db, &all(), None, 10).await.unwrap();
    assert_eq!(page.entries.len(), 10);
    assert!(page.has_more);
    assert_eq!(page.entries[0].label, "100% _special_");
    assert_eq!(page.entries[0].value, json!(5000));
    assert_eq!(page.entries[1].label, "Department 0001");
    assert!(page.entries.iter().all(|e| !e.value.is_null()));

    let capped = lov.fetch(&db, &all(), None, 100_000).await.unwrap();
    assert_eq!(capped.entries.len(), MAX_LOV_ROWS as usize);
    assert!(capped.has_more);
}

#[sqlx::test(migrations = false)]
async fn search_matches_labels_literally(pool: PgPool) {
    let (db, lov) = setup(pool).await;
    let found = lov
        .fetch(&db, &all(), Some("department 011"), 50)
        .await
        .unwrap();
    assert_eq!(found.entries.len(), 10);
    assert!(!found.has_more);
    assert!(
        found
            .entries
            .iter()
            .all(|e| e.label.starts_with("Department 011"))
    );

    let wild = lov.fetch(&db, &all(), Some("%"), 50).await.unwrap();
    assert_eq!(wild.entries.len(), 1, "`%` is matched literally");
    assert_eq!(wild.entries[0].label, "100% _special_");

    let none = lov.fetch(&db, &all(), Some("no such"), 50).await.unwrap();
    assert!(none.entries.is_empty());

    let err = lov
        .fetch(&db, &all(), Some(&"x".repeat(201)), 50)
        .await
        .unwrap_err();
    assert!(matches!(err, DataError::InvalidValue { .. }), "{err:?}");
}

#[sqlx::test(migrations = false)]
async fn lookup_accepts_only_values_in_the_list(pool: PgPool) {
    let (db, lov) = setup(pool).await;
    let hit = lov
        .lookup(&db, &all(), &json!("42"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (hit.value, hit.label.as_str()),
        (json!(42), "Department 0042")
    );
    assert!(lov.lookup(&db, &all(), &json!(42)).await.unwrap().is_some());
    // Not in the table, not an integer, null: not in the list.
    assert!(
        lov.lookup(&db, &all(), &json!(9999))
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        lov.lookup(&db, &all(), &json!("4x"))
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        lov.lookup(&db, &all(), &json!("1 or 1=1"))
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        lov.lookup(&db, &all(), &json!(null))
            .await
            .unwrap()
            .is_none()
    );
}

#[sqlx::test(migrations = false)]
async fn unknown_columns_are_refused(pool: PgPool) {
    let (db, _) = setup(pool).await;
    let meta = db
        .describe_table(TableRef {
            schema: None,
            name: "departments",
        })
        .await
        .unwrap();
    for (value, label) in [
        ("code", "nope"),
        ("nope", "name"),
        ("code", "name; drop table x"),
    ] {
        let err = LovAccess::new(db.dialect(), &meta, value, label).unwrap_err();
        assert!(matches!(err, DataError::Unsupported(_)), "{err:?}");
    }
}
