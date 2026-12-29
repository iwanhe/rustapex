//! CRUD over the purchase-request form region against a real PostgreSQL (E05-006).
#![allow(clippy::unwrap_used)]

use std::sync::Mutex;

use async_trait::async_trait;
use rustapex_data::{AuditSink, DataChange, DataError, DataOperation, FormAccess, Record};
use rustapex_db::{DatabaseAdapter, QueryRequest, TableRef, Value};
use rustapex_db_postgres::PostgresAdapter;
use rustapex_metadata::model::{Region, RegionSource};
use serde_json::json;
use sqlx::PgPool;

const PURCHASE_REQUEST: &str = include_str!("../../../examples/purchase-request/app.yaml");

const TABLE: &str = "create table purchase_requests (
    id               bigint generated always as identity primary key,
    request_number   varchar(30) not null default 'PR-' || nextval('pr_seq'),
    request_date     date not null,
    department       varchar(10) not null,
    amount           numeric(18,2) not null check (amount > 0),
    description      varchar(200),
    status           varchar(20) not null default 'DRAFT',
    attachment_id    uuid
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

fn form_region() -> Region {
    let def = rustapex_metadata::load(PURCHASE_REQUEST, rustapex_metadata::Format::Yaml)
        .unwrap()
        .definition;
    def.page("request_form").unwrap().regions[0].clone()
}

async fn setup(pool: PgPool) -> (PostgresAdapter, FormAccess) {
    sqlx::raw_sql("create sequence pr_seq")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(TABLE).execute(&pool).await.unwrap();
    let db = PostgresAdapter::new(pool);
    let meta = db
        .describe_table(TableRef {
            schema: None,
            name: "purchase_requests",
        })
        .await
        .unwrap();
    let form = FormAccess::new(db.dialect(), &form_region(), &meta, &[]).unwrap();
    (db, form)
}

fn input(v: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    v.as_object().unwrap().clone()
}

async fn count(db: &PostgresAdapter) -> i64 {
    match db
        .query(QueryRequest::new(
            "select count(*) from purchase_requests",
            vec![],
        ))
        .await
        .unwrap()
        .rows[0][0]
    {
        Value::Int(n) => n,
        _ => unreachable!(),
    }
}

#[sqlx::test(migrations = false)]
async fn create_read_update_delete_with_audit(pool: PgPool) {
    let (db, form) = setup(pool).await;
    let audit = MemoryAudit::default();

    // display_only/read_only items are not writable; everything else with a source is.
    let writable: Vec<_> = form.writable_items().collect();
    assert_eq!(
        writable,
        [
            "amount",
            "attachment",
            "department",
            "description",
            "request_date"
        ]
    );

    let values = form
        .coerce_input(&input(json!({
            "request_date": "2026-12-08", "department": "IT", "amount": "15000000.50",
            "description": "Laptops"
        })))
        .unwrap();
    let created = form.create(&db, &audit, &values).await.unwrap();
    let id = created["id"].clone();
    assert!(matches!(id, Value::Int(_)));
    assert!(
        matches!(&created["request_number"], Value::Text(n) if n.starts_with("PR-")),
        "default returned"
    );
    assert_eq!(
        created["amount"],
        Value::Decimal("15000000.50".parse().unwrap())
    );

    let fetched = form.fetch(&db, &id).await.unwrap();
    assert_eq!(fetched, created);

    let changes = form
        .coerce_input(&input(json!({ "amount": 9_000_000, "description": null })))
        .unwrap();
    let updated = form.update(&db, &audit, &id, &changes, None).await.unwrap();
    assert_eq!(
        updated["amount"],
        Value::Decimal("9000000".parse().unwrap())
    );
    assert_eq!(updated["description"], Value::Null);
    assert_eq!(
        updated["department"],
        Value::Text("IT".into()),
        "untouched columns keep their value"
    );

    let deleted = form.delete(&db, &audit, &id, None).await.unwrap();
    assert_eq!(deleted, updated);
    assert_eq!(count(&db).await, 0);
    assert!(matches!(
        form.fetch(&db, &id).await,
        Err(DataError::NotFound)
    ));

    let log = audit.0.lock().unwrap();
    let ops: Vec<_> = log.iter().map(|c| c.operation).collect();
    assert_eq!(
        ops,
        [
            DataOperation::Create,
            DataOperation::Update,
            DataOperation::Delete
        ]
    );
    assert!(
        log.iter()
            .all(|c| c.table == "public.purchase_requests" && c.record_id == log[0].record_id)
    );
    assert_eq!(log[0].old, None);
    assert_eq!(log[0].new.as_ref().unwrap()["amount"], json!("15000000.50"));
    assert_eq!(log[1].old.as_ref().unwrap()["amount"], json!("15000000.50"));
    assert_eq!(log[1].new.as_ref().unwrap()["amount"], json!("9000000.00"));
    assert_eq!(log[2].new, None);
}

#[sqlx::test(migrations = false)]
async fn crafted_requests_cannot_write_protected_columns(pool: PgPool) {
    let (db, form) = setup(pool).await;
    let audit = MemoryAudit::default();
    // request_number is display_only + read_only, id is the primary key, status has no item.
    for field in [
        "request_number",
        "id",
        "status",
        "unknown_item",
        "amount; drop table purchase_requests",
    ] {
        let err = form
            .coerce_input(&input(json!({ field: "x" })))
            .unwrap_err();
        assert!(
            matches!(err, DataError::NotAllowed(ref f) if f == field),
            "{field}: {err:?}"
        );
    }
    // The same rule holds when typed values are passed directly.
    let mut record = Record::new();
    record.insert("request_number".into(), Value::Text("FORGED".into()));
    assert!(matches!(
        form.create(&db, &audit, &record).await,
        Err(DataError::NotAllowed(_))
    ));
    assert_eq!(count(&db).await, 0);
    assert!(audit.0.lock().unwrap().is_empty());
}

#[sqlx::test(migrations = false)]
async fn audit_failure_rolls_the_change_back(pool: PgPool) {
    let (db, form) = setup(pool).await;
    let values = form
        .coerce_input(&input(
            json!({ "request_date": "2026-12-08", "department": "IT", "amount": 100 }),
        ))
        .unwrap();
    let err = form.create(&db, &FailingAudit, &values).await.unwrap_err();
    assert!(matches!(err, DataError::AuditFailed(_)), "{err:?}");
    assert_eq!(count(&db).await, 0, "no unaudited data change");

    // Update and delete as well.
    let id = form
        .create(&db, &MemoryAudit::default(), &values)
        .await
        .unwrap()["id"]
        .clone();
    let change = form.coerce_input(&input(json!({ "amount": 200 }))).unwrap();
    assert!(
        form.update(&db, &FailingAudit, &id, &change, None)
            .await
            .is_err()
    );
    assert!(form.delete(&db, &FailingAudit, &id, None).await.is_err());
    let still = form.fetch(&db, &id).await.unwrap();
    assert_eq!(still["amount"], Value::Decimal("100".parse().unwrap()));
}

#[sqlx::test(migrations = false)]
async fn invalid_values_and_constraints_write_nothing(pool: PgPool) {
    let (db, form) = setup(pool).await;
    let audit = MemoryAudit::default();
    assert!(matches!(
        form.coerce_input(&input(json!({ "amount": "lots" }))),
        Err(DataError::InvalidValue { .. })
    ));
    assert!(matches!(
        form.coerce_input(&input(json!({ "request_date": "08/12/2026" }))),
        Err(DataError::InvalidValue { .. })
    ));
    // Check constraint (amount > 0) fails inside the transaction: nothing written, nothing audited.
    let bad = form
        .coerce_input(&input(
            json!({ "request_date": "2026-12-08", "department": "IT", "amount": -1 }),
        ))
        .unwrap();
    let err = form.create(&db, &audit, &bad).await.unwrap_err();
    assert!(
        matches!(
            err,
            DataError::Database(rustapex_db::DatabaseError::Constraint { .. })
        ),
        "{err:?}"
    );
    assert_eq!(count(&db).await, 0);
    assert!(audit.0.lock().unwrap().is_empty());

    // Unknown primary key.
    let missing = form.primary_key("999999").unwrap();
    assert!(matches!(
        form.update(&db, &audit, &missing, &bad, None).await,
        Err(DataError::NotFound)
    ));
    assert!(matches!(
        form.delete(&db, &audit, &missing, None).await,
        Err(DataError::NotFound)
    ));
    assert!(matches!(
        form.primary_key("1 or 1=1"),
        Err(DataError::InvalidValue { .. })
    ));
}

#[sqlx::test(migrations = false)]
async fn injection_payloads_are_stored_as_data(pool: PgPool) {
    let (db, form) = setup(pool).await;
    let audit = MemoryAudit::default();
    let payload = "IT'); delete from purchase_requests; --";
    let values = form
        .coerce_input(&input(json!({ "request_date": "2026-12-08", "department": "IT", "amount": 1, "description": payload })))
        .unwrap();
    let row = form.create(&db, &audit, &values).await.unwrap();
    assert_eq!(row["description"], Value::Text(payload.into()));
    assert_eq!(count(&db).await, 1);
}

#[sqlx::test(migrations = false)]
async fn tables_without_a_usable_key_are_rejected(pool: PgPool) {
    sqlx::raw_sql("create table no_pk (request_number text, request_date date, department text, amount numeric, description text)")
        .execute(&pool)
        .await
        .unwrap();
    let db = PostgresAdapter::new(pool);
    let meta = db
        .describe_table(TableRef {
            schema: None,
            name: "no_pk",
        })
        .await
        .unwrap();
    let mut region = form_region();
    match region.source.as_mut() {
        Some(RegionSource::Table(t)) => t.primary_key = None,
        other => panic!("expected a table source, got {other:?}"),
    }
    assert!(matches!(
        FormAccess::new(db.dialect(), &region, &meta, &[]),
        Err(DataError::Unsupported(_))
    ));
}

/// FR-DATA-012: two readers of the same record; the second write loses and nothing changes.
#[sqlx::test(migrations = false)]
async fn a_change_since_reading_refuses_update_and_delete(pool: PgPool) {
    let (db, form) = setup(pool).await;
    let audit = MemoryAudit::default();
    let values = form
        .coerce_input(&input(json!({
            "request_date": "2026-12-08", "department": "IT", "amount": "100", "description": "Desk"
        })))
        .unwrap();
    let created = form.create(&db, &audit, &values).await.unwrap();
    let id = created["id"].clone();
    // What both sessions read.
    let read: rustapex_data::Expected = created
        .iter()
        .map(|(k, v)| (k.clone(), v.to_json()))
        .collect();

    let first = form
        .coerce_input(&input(json!({ "amount": "200" })))
        .unwrap();
    let saved = form
        .update(&db, &audit, &id, &first, Some(&read))
        .await
        .unwrap();
    assert_eq!(saved["amount"], Value::Decimal("200.00".parse().unwrap()));

    let second = form
        .coerce_input(&input(json!({ "description": "Chair" })))
        .unwrap();
    match form.update(&db, &audit, &id, &second, Some(&read)).await {
        Err(DataError::Conflict(items)) => assert_eq!(items, ["amount"]),
        other => panic!("expected a conflict, got {other:?}"),
    }
    match form.delete(&db, &audit, &id, Some(&read)).await {
        Err(DataError::Conflict(items)) => assert_eq!(items, ["amount"]),
        other => panic!("expected a conflict, got {other:?}"),
    }
    let now = form.fetch(&db, &id).await.unwrap();
    assert_eq!(now, saved, "the row keeps the first save");

    // Items the reader did not read are not compared; a fresh read may write again.
    let partial: rustapex_data::Expected = [("description".to_owned(), json!("Desk"))]
        .into_iter()
        .collect();
    form.update(&db, &audit, &id, &second, Some(&partial))
        .await
        .unwrap();

    let log = audit.0.lock().unwrap();
    let ops: Vec<_> = log.iter().map(|c| c.operation).collect();
    assert_eq!(
        ops,
        [
            DataOperation::Create,
            DataOperation::Update,
            DataOperation::Conflict,
            DataOperation::Conflict,
            DataOperation::Update
        ]
    );
    assert_eq!(log[2].old.as_ref().unwrap()["amount"], json!("200.00"));
    assert_eq!(log[2].new.as_ref().unwrap()["description"], json!("Chair"));
    assert_eq!(log[3].new, None, "a refused delete records no new values");
}
