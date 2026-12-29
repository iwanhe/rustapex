//! Editable grid batches against a real PostgreSQL (E06-010): one transaction, scoped to the
//! master record and the viewer's rows, audited per row, all or nothing.
#![allow(clippy::unwrap_used)]

use std::sync::Mutex;

use async_trait::async_trait;
use rustapex_data::{
    AuditSink, DataChange, DataError, DataOperation, Expected, FormAccess, GridChanges, GridDelete,
    GridRow, GridUpdate, Record, RowCondition, RowRule,
};
use rustapex_db::{DatabaseAdapter, QueryRequest, TableRef, Value};
use rustapex_db_postgres::PostgresAdapter;
use rustapex_metadata::model::Region;
use serde_json::json;
use sqlx::PgPool;

const TABLE: &str = "create table lines (
    id          bigint generated always as identity primary key,
    request_id  bigint not null,
    item        varchar(100) not null,
    quantity    numeric(12,2) not null check (quantity > 0),
    site        varchar(10) not null default 'HQ'
)";

#[derive(Default)]
struct MemoryAudit(Mutex<Vec<DataChange>>);

#[async_trait]
impl AuditSink for MemoryAudit {
    async fn record(
        &self,
        change: &DataChange,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.0.lock().unwrap().push(change.clone());
        Ok(())
    }
}

struct FailingAudit;

#[async_trait]
impl AuditSink for FailingAudit {
    async fn record(&self, _: &DataChange) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        Err("audit store down".into())
    }
}

fn region() -> Region {
    serde_json::from_value(json!({
        "id": "lines", "type": "editable_grid",
        "source": { "datasource": "primary", "table": "lines", "primary_key": "id" },
        "grid": { "parent_column": "request_id" },
        "items": [
            { "name": "item", "type": "text", "source": "item" },
            { "name": "quantity", "type": "number", "source": "quantity" },
            { "name": "site", "type": "display_only", "source": "site" }
        ]
    }))
    .unwrap()
}

async fn setup(pool: PgPool, rules: &[RowRule]) -> (PostgresAdapter, FormAccess) {
    sqlx::raw_sql(TABLE).execute(&pool).await.unwrap();
    sqlx::raw_sql(
        "insert into lines (request_id, item, quantity, site) values
           (1, 'Laptop', 2, 'HQ'), (1, 'Mouse', 2, 'HQ'), (2, 'Desk', 1, 'HQ'), (1, 'Chair', 4, 'PLANT')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let db = PostgresAdapter::new(pool);
    let meta = db
        .describe_table(TableRef {
            schema: None,
            name: "lines",
        })
        .await
        .unwrap();
    let grid = FormAccess::new(db.dialect(), &region(), &meta, rules)
        .unwrap()
        .with_parent(&meta, "request_id")
        .unwrap();
    (db, grid)
}

fn values(grid: &FormAccess, v: serde_json::Value) -> Record {
    grid.coerce_input(v.as_object().unwrap()).unwrap()
}

fn expected(record: &Record) -> Expected {
    record
        .iter()
        .map(|(k, v)| (k.clone(), v.to_json()))
        .collect()
}

async fn items(db: &PostgresAdapter) -> Vec<String> {
    db.query(QueryRequest::new(
        "select request_id || ':' || item || ':' || quantity from lines order by id",
        vec![],
    ))
    .await
    .unwrap()
    .rows
    .into_iter()
    .map(|r| match &r[0] {
        Value::Text(t) => t.clone(),
        other => panic!("{other:?}"),
    })
    .collect()
}

#[sqlx::test(migrations = false)]
async fn a_batch_inserts_updates_and_deletes_in_one_transaction(pool: PgPool) {
    let (db, grid) = setup(pool, &[]).await;
    let audit = MemoryAudit::default();
    let master = grid.parent_key("1").unwrap();

    let rows = grid.list(&db, Some(&master), 100).await.unwrap();
    assert_eq!(rows.len(), 3, "only the master's rows");
    let (laptop, mouse) = (&rows[0], &rows[1]);

    let changes = GridChanges {
        insert: vec![values(&grid, json!({ "item": "Monitor", "quantity": 1 }))],
        update: vec![GridUpdate {
            key: laptop["id"].clone(),
            values: values(&grid, json!({ "quantity": "3" })),
            expected: Some(expected(laptop)),
        }],
        delete: vec![GridDelete {
            key: mouse["id"].clone(),
            expected: Some(expected(mouse)),
        }],
    };
    let saved = grid
        .save_grid(&db, &audit, Some(&master), &changes)
        .await
        .unwrap();
    assert_eq!((saved.inserted, saved.updated, saved.deleted), (1, 1, 1));
    assert_eq!(
        items(&db).await,
        [
            "1:Laptop:3.00",
            "2:Desk:1.00",
            "1:Chair:4.00",
            "1:Monitor:1.00"
        ],
        "the new row got the master key"
    );
    let ops: Vec<_> = audit
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|c| c.operation)
        .collect();
    assert_eq!(
        ops,
        [
            DataOperation::Delete,
            DataOperation::Update,
            DataOperation::Create
        ]
    );

    // A grid capped at 2 rows lists 2.
    assert_eq!(grid.list(&db, Some(&master), 2).await.unwrap().len(), 2);
}

#[sqlx::test(migrations = false)]
async fn one_bad_row_writes_nothing(pool: PgPool) {
    let (db, grid) = setup(pool, &[]).await;
    let audit = MemoryAudit::default();
    let master = grid.parent_key("1").unwrap();
    let before = items(&db).await;
    let rows = grid.list(&db, Some(&master), 100).await.unwrap();

    // The second insert breaks a check constraint: the first insert and the update roll back.
    let changes = GridChanges {
        insert: vec![
            values(&grid, json!({ "item": "Monitor", "quantity": 1 })),
            values(&grid, json!({ "item": "Broken", "quantity": -1 })),
        ],
        update: vec![GridUpdate {
            key: rows[0]["id"].clone(),
            values: values(&grid, json!({ "quantity": 9 })),
            expected: None,
        }],
        delete: vec![],
    };
    let err = grid
        .save_grid(&db, &audit, Some(&master), &changes)
        .await
        .unwrap_err();
    assert_eq!(err.row, Some(GridRow::Insert(1)));
    assert!(
        matches!(err.error, DataError::Database(_)),
        "{:?}",
        err.error
    );
    assert_eq!(items(&db).await, before);
    assert!(
        audit.0.lock().unwrap().is_empty(),
        "nothing audited as done"
    );

    // A failing audit rolls the whole batch back too.
    let ok = GridChanges {
        insert: vec![values(&grid, json!({ "item": "Monitor", "quantity": 1 }))],
        ..GridChanges::default()
    };
    let err = grid
        .save_grid(&db, &FailingAudit, Some(&master), &ok)
        .await
        .unwrap_err();
    assert!(matches!(err.error, DataError::AuditFailed(_)));
    assert_eq!(items(&db).await, before);
}

#[sqlx::test(migrations = false)]
async fn rows_of_another_master_cannot_be_touched(pool: PgPool) {
    let (db, grid) = setup(pool, &[]).await;
    let audit = MemoryAudit::default();
    let master = grid.parent_key("1").unwrap();
    let other = grid.parent_key("2").unwrap();
    let desk = grid.list(&db, Some(&other), 100).await.unwrap()[0]["id"].clone();
    let before = items(&db).await;

    for changes in [
        GridChanges {
            update: vec![GridUpdate {
                key: desk.clone(),
                values: values(&grid, json!({ "item": "Hijacked" })),
                expected: None,
            }],
            ..GridChanges::default()
        },
        GridChanges {
            delete: vec![GridDelete {
                key: desk.clone(),
                expected: None,
            }],
            ..GridChanges::default()
        },
    ] {
        let err = grid
            .save_grid(&db, &audit, Some(&master), &changes)
            .await
            .unwrap_err();
        assert!(matches!(err.error, DataError::NotFound), "{:?}", err.error);
    }
    assert_eq!(items(&db).await, before);

    // The parent column and display-only columns are not writable from a grid row.
    for crafted in [
        json!({ "request_id": 2 }),
        json!({ "site": "PLANT" }),
        json!({ "id": 99 }),
    ] {
        assert!(matches!(
            grid.coerce_input(crafted.as_object().unwrap()),
            Err(DataError::NotAllowed(_))
        ));
    }
    // Without the master key nothing is read or written.
    assert!(grid.list(&db, None, 10).await.is_err());
    assert!(
        grid.save_grid(&db, &audit, None, &GridChanges::default())
            .await
            .is_err()
    );
}

#[sqlx::test(migrations = false)]
async fn a_stale_row_refuses_the_batch(pool: PgPool) {
    let (db, grid) = setup(pool, &[]).await;
    let audit = MemoryAudit::default();
    let master = grid.parent_key("1").unwrap();
    let rows = grid.list(&db, Some(&master), 100).await.unwrap();
    sqlx::query("update lines set quantity = 7 where item = 'Mouse'")
        .execute(db.pool())
        .await
        .unwrap();
    let before = items(&db).await;
    let changes = GridChanges {
        insert: vec![values(&grid, json!({ "item": "Monitor", "quantity": 1 }))],
        update: vec![GridUpdate {
            key: rows[1]["id"].clone(),
            values: values(&grid, json!({ "quantity": 1 })),
            expected: Some(expected(&rows[1])),
        }],
        ..GridChanges::default()
    };
    let err = grid
        .save_grid(&db, &audit, Some(&master), &changes)
        .await
        .unwrap_err();
    assert_eq!(err.row, Some(GridRow::Update(0)));
    assert!(matches!(&err.error, DataError::Conflict(c) if c == &["quantity".to_owned()]));
    assert_eq!(items(&db).await, before);
    assert_eq!(
        audit.0.lock().unwrap()[0].operation,
        DataOperation::Conflict
    );
}

#[sqlx::test(migrations = false)]
async fn row_policies_limit_what_a_grid_sees_and_changes(pool: PgPool) {
    let rules = [RowRule {
        schema: None,
        table: "lines".into(),
        conditions: vec![RowCondition {
            column: "site".into(),
            values: vec!["HQ".into()],
        }],
    }];
    let (db, grid) = setup(pool, &rules).await;
    let audit = MemoryAudit::default();
    let master = grid.parent_key("1").unwrap();
    let rows = grid.list(&db, Some(&master), 100).await.unwrap();
    assert_eq!(rows.len(), 2, "the PLANT chair is hidden");
    let chair: i64 = sqlx::query_scalar("select id from lines where item = 'Chair'")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let err = grid
        .save_grid(
            &db,
            &audit,
            Some(&master),
            &GridChanges {
                delete: vec![GridDelete {
                    key: Value::Int(chair),
                    expected: None,
                }],
                ..GridChanges::default()
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(err.error, DataError::NotFound));
}
