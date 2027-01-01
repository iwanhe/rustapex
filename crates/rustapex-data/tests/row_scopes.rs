//! Read and write row policies and condition operators (E07-015, ADR-0047) on a real
//! PostgreSQL: a viewer reads the rows the read rules admit and changes only those the write
//! rules admit too; a write outside is refused, rolled back and audited.
#![allow(clippy::unwrap_used)]

use std::sync::Mutex;

use async_trait::async_trait;
use rustapex_data::{
    AuditSink, DataChange, DataError, DataOperation, FormAccess, GridChanges, GridUpdate,
    ParamSource, Record, RecordAccess, RowCondition, RowOperator, RowRule, RowScope, record_access,
    render_query,
};
use rustapex_db::{DatabaseAdapter, QueryRequest, TableMetadata, TableRef, Value};
use rustapex_db_postgres::PostgresAdapter;
use rustapex_metadata::model::{Page, Query, Region};
use serde_json::json;
use sqlx::PgPool;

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

impl MemoryAudit {
    fn operations(&self) -> Vec<DataOperation> {
        self.0.lock().unwrap().iter().map(|c| c.operation).collect()
    }
}

/// Requests: 1 IT DRAFT, 2 IT SUBMITTED, 3 HR DRAFT, 4 IT DRAFT with no owner.
async fn table(pool: &PgPool) -> (PostgresAdapter, TableMetadata) {
    sqlx::raw_sql(
        "create table requests (
            id bigint primary key,
            department text not null,
            status text not null default 'DRAFT',
            owner text,
            title text not null
         );
         insert into requests values
            (1, 'IT', 'DRAFT', 'andi', 'Laptop'),
            (2, 'IT', 'SUBMITTED', 'andi', 'Monitor'),
            (3, 'HR', 'DRAFT', 'hana', 'Desk'),
            (4, 'IT', 'DRAFT', null, 'Chair');",
    )
    .execute(pool)
    .await
    .unwrap();
    let db = PostgresAdapter::new(pool.clone());
    let meta = db
        .describe_table(TableRef {
            schema: None,
            name: "requests",
        })
        .await
        .unwrap();
    (db, meta)
}

fn rule(scope: RowScope, conditions: Vec<RowCondition>) -> RowRule {
    RowRule {
        schema: None,
        table: "requests".into(),
        scope,
        conditions,
    }
}

fn condition(column: &str, operator: RowOperator, values: &[&str]) -> RowCondition {
    RowCondition {
        column: column.into(),
        operator,
        values: values.iter().map(|v| (*v).to_owned()).collect(),
    }
}

/// Reads IT; changes IT drafts.
fn it_drafts() -> Vec<RowRule> {
    vec![
        rule(
            RowScope::Read,
            vec![condition("department", RowOperator::In, &["IT"])],
        ),
        rule(
            RowScope::Write,
            vec![condition("status", RowOperator::In, &["DRAFT"])],
        ),
    ]
}

fn form() -> Region {
    serde_json::from_value(json!({
        "id": "request", "type": "form",
        "source": { "datasource": "primary", "table": "requests", "primary_key": "id" },
        "items": [
            { "name": "id", "type": "number", "source": "id" },
            { "name": "department", "type": "text", "source": "department" },
            { "name": "status", "type": "text", "source": "status" },
            { "name": "title", "type": "text", "source": "title" }
        ]
    }))
    .unwrap()
}

fn values(pairs: &[(&str, Value)]) -> Record {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

async fn title(pool: &PgPool, id: i64) -> Option<String> {
    sqlx::query_scalar("select title from requests where id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn record_access_tells_hidden_read_only_and_writable_apart(pool: PgPool) {
    let (db, meta) = table(&pool).await;
    let access = |key: &'static str, rules: Vec<RowRule>| {
        let (db, meta) = (&db, &meta);
        async move { record_access(db, meta, "id", key, &rules).await.unwrap() }
    };
    assert_eq!(access("1", it_drafts()).await, RecordAccess::Writable);
    assert_eq!(access("2", it_drafts()).await, RecordAccess::ReadOnly);
    assert_eq!(access("3", it_drafts()).await, RecordAccess::Hidden);
    assert_eq!(access("99", it_drafts()).await, RecordAccess::Hidden);
    // Only a write rule: every row can be read.
    let writes = vec![it_drafts().remove(1)];
    assert_eq!(access("3", writes.clone()).await, RecordAccess::Writable);
    assert_eq!(access("2", writes).await, RecordAccess::ReadOnly);
    // No rules: no query, every key is writable.
    assert_eq!(access("99", Vec::new()).await, RecordAccess::Writable);
}

#[sqlx::test(migrations = false)]
async fn a_form_changes_only_rows_the_write_rules_admit(pool: PgPool) {
    let (db, meta) = table(&pool).await;
    let form = FormAccess::new(db.dialect(), &form(), &meta, &it_drafts()).unwrap();
    let audit = MemoryAudit::default();

    // A read-only row is read, but not changed or deleted.
    let submitted = form.fetch(&db, &Value::Int(2)).await.unwrap();
    assert_eq!(submitted["title"], Value::Text("Monitor".into()));
    let change = values(&[("title", Value::Text("Changed".into()))]);
    let err = form
        .update(&db, &audit, &Value::Int(2), &change, None)
        .await
        .unwrap_err();
    assert!(matches!(err, DataError::RowDenied), "{err:?}");
    let err = form
        .delete(&db, &audit, &Value::Int(2), None)
        .await
        .unwrap_err();
    assert!(matches!(err, DataError::RowDenied), "{err:?}");
    assert_eq!(title(&pool, 2).await.as_deref(), Some("Monitor"));
    let denied = audit.0.lock().unwrap().clone();
    assert_eq!(denied.len(), 2);
    assert!(
        denied
            .iter()
            .all(|c| c.operation == DataOperation::RowDenied)
    );
    assert_eq!(denied[0].record_id, "2");
    assert_eq!(denied[0].old.as_ref().unwrap()["status"], "SUBMITTED");
    assert_eq!(denied[0].new.as_ref().unwrap()["title"], "Changed");

    // A hidden row stays not found, and is not audited as a denial.
    let err = form
        .update(&db, &audit, &Value::Int(3), &change, None)
        .await
        .unwrap_err();
    assert!(matches!(err, DataError::NotFound), "{err:?}");
    assert_eq!(audit.operations().len(), 2);

    // Moving a draft out of the write rules, or creating a row outside them, is rolled back.
    let submit = values(&[("status", Value::Text("SUBMITTED".into()))]);
    let err = form
        .update(&db, &audit, &Value::Int(1), &submit, None)
        .await
        .unwrap_err();
    assert!(matches!(err, DataError::RowDenied), "{err:?}");
    let status: String = sqlx::query_scalar("select status from requests where id = 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "DRAFT");
    let outside = values(&[
        ("id", Value::Int(10)),
        ("department", Value::Text("IT".into())),
        ("status", Value::Text("SUBMITTED".into())),
        ("title", Value::Text("New".into())),
    ]);
    let err = form.create(&db, &audit, &outside).await.unwrap_err();
    assert!(matches!(err, DataError::RowDenied), "{err:?}");
    assert_eq!(title(&pool, 10).await, None);
    assert_eq!(
        audit.operations(),
        [DataOperation::RowDenied; 4],
        "nothing was recorded as a change"
    );

    // Inside both: saved and audited as usual.
    form.update(&db, &audit, &Value::Int(1), &change, None)
        .await
        .unwrap();
    let inside = values(&[
        ("id", Value::Int(11)),
        ("department", Value::Text("IT".into())),
        ("title", Value::Text("Draft".into())),
    ]);
    form.create(&db, &audit, &inside).await.unwrap();
    assert_eq!(
        audit.operations()[4..],
        [DataOperation::Update, DataOperation::Create]
    );
}

#[sqlx::test(migrations = false)]
async fn a_grid_batch_with_one_read_only_row_saves_nothing(pool: PgPool) {
    let (db, meta) = table(&pool).await;
    let mut region = form();
    region.kind = rustapex_metadata::model::RegionType::EditableGrid;
    let grid = FormAccess::new(db.dialect(), &region, &meta, &it_drafts()).unwrap();
    let audit = MemoryAudit::default();
    let list = grid.list(&db, None, 100).await.unwrap();
    assert_eq!(
        list.len(),
        3,
        "the three IT rows, the submitted one included"
    );
    let changes = GridChanges {
        update: [1, 2]
            .into_iter()
            .map(|id| GridUpdate {
                key: Value::Int(id),
                values: values(&[("title", Value::Text("Batch".into()))]),
                expected: None,
            })
            .collect(),
        ..GridChanges::default()
    };
    let err = grid
        .save_grid(&db, &audit, None, &changes)
        .await
        .unwrap_err();
    assert!(matches!(err.error, DataError::RowDenied), "{err:?}");
    assert_eq!(
        title(&pool, 1).await.as_deref(),
        Some("Laptop"),
        "rolled back"
    );
    assert_eq!(audit.operations(), [DataOperation::RowDenied]);
}

fn page() -> Page {
    serde_json::from_value(json!({
        "id": "home", "page_number": 1, "name": "Home", "path": "/"
    }))
    .unwrap()
}

/// Runs `query` as a viewer limited by `rules` and returns the ids it finds.
async fn ids(db: &PostgresAdapter, query: &Query, rules: &[RowRule]) -> Vec<i64> {
    let rendered = render_query(db.dialect(), &page(), query, rules).unwrap();
    let params = rendered
        .params
        .iter()
        .map(|p| match p {
            ParamSource::Constant(v) => v.clone(),
            other => panic!("unexpected parameter {other:?}"),
        })
        .collect();
    let sql = format!("select id from ({}) q order by id", rendered.sql);
    let result = db
        .query(QueryRequest::new(sql.clone(), params))
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
    result
        .rows
        .iter()
        .map(|r| match &r[0] {
            Value::Int(n) => *n,
            other => panic!("{other:?}"),
        })
        .collect()
}

#[sqlx::test(migrations = false)]
async fn operators_limit_sql_and_builder_queries(pool: PgPool) {
    let (db, _) = table(&pool).await;
    let sql: Query = serde_json::from_value(json!({
        "type": "sql", "dialect": "postgres", "statement": "select id, title from requests"
    }))
    .unwrap();
    let builder: Query = serde_json::from_value(json!({
        "type": "query_builder", "source": { "table": "requests" },
        "select": ["id", "title"]
    }))
    .unwrap();
    let read = |conditions| vec![rule(RowScope::Read, conditions)];
    let cases: Vec<(Vec<RowRule>, Vec<i64>)> = vec![
        (
            read(vec![condition("department", RowOperator::NotIn, &["HR"])]),
            vec![1, 2, 4],
        ),
        // `not_in` with no values admits nothing, like `in`.
        (
            read(vec![condition("department", RowOperator::NotIn, &[])]),
            vec![],
        ),
        // A null column matches neither `in` nor `not_in`.
        (
            read(vec![condition("owner", RowOperator::NotIn, &["hana"])]),
            vec![1, 2],
        ),
        (
            read(vec![condition("owner", RowOperator::IsNull, &[])]),
            vec![4],
        ),
        (
            read(vec![condition("owner", RowOperator::IsNotNull, &[])]),
            vec![1, 2, 3],
        ),
        (
            read(vec![
                condition("department", RowOperator::In, &["IT"]),
                condition("status", RowOperator::NotIn, &["SUBMITTED"]),
            ]),
            vec![1, 4],
        ),
        // Write rules do not limit what queries read.
        (
            vec![rule(
                RowScope::Write,
                vec![condition("department", RowOperator::In, &[])],
            )],
            vec![1, 2, 3, 4],
        ),
    ];
    for (rules, expected) in cases {
        for query in [&sql, &builder] {
            assert_eq!(ids(&db, query, &rules).await, expected, "{rules:?}");
        }
    }
}

/// The statement does not depend on the viewer's values (ADR-0008): its description is shared.
#[test]
fn the_sql_is_the_same_whatever_the_values() {
    let sql: Query = serde_json::from_value(json!({
        "type": "sql", "dialect": "postgres", "statement": "select id from requests"
    }))
    .unwrap();
    let render = |values: &[&str]| {
        let rules = vec![rule(
            RowScope::All,
            vec![condition("department", RowOperator::NotIn, values)],
        )];
        render_query(rustapex_db::Dialect::Postgres, &page(), &sql, &rules)
            .unwrap()
            .sql
    };
    assert_eq!(render(&[]), render(&["IT", "HR"]));
}
