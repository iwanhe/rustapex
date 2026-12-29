//! Query sources and lists of values at run time against a real PostgreSQL (#123, #124, #122):
//! statements are described, their parameters typed from the description and every value is
//! bound — never written into the SQL.
#![allow(clippy::unwrap_used)]

use rustapex_data::{
    DataError, LovAccess, LovScope, ParamSource, ReportAccess, ReportRequest, SortSpec,
    bind_values, render_query,
};
use rustapex_db::{DatabaseAdapter, Dialect, TableRef};
use rustapex_db_postgres::PostgresAdapter;
use rustapex_metadata::model::{Page, Query, QuerySource};
use serde_json::{Value as Json, json};
use sqlx::PgPool;

async fn setup(pool: PgPool) -> PostgresAdapter {
    sqlx::raw_sql(
        "create table departments (code text primary key, name text not null);
         create table cost_centers (
            code integer primary key,
            department_code text not null references departments,
            name text not null,
            owner text
         );
         create table requests (
            id bigint primary key,
            department text not null,
            amount numeric(18,2) not null,
            requested_by text not null,
            due_on date,
            attrs jsonb
         );
         insert into departments values ('IT', 'Information Technology'), ('FIN', 'Finance');
         insert into cost_centers values
            (100, 'IT', 'Servers', 'ana'), (101, 'IT', 'Laptops', 'budi'),
            (200, 'FIN', 'Audit', 'ana');
         insert into requests values
            (1, 'IT', 150.00, 'ana', '2026-12-01', '{}'),
            (2, 'IT', 50.00, 'budi', '2026-12-02', null),
            (3, 'FIN', 500.00, 'ana', null, null),
            (4, 'FIN', 900.00, 'ana', '2026-12-04', null);",
    )
    .execute(&pool)
    .await
    .unwrap();
    PostgresAdapter::new(pool)
}

fn page() -> Page {
    serde_json::from_value(json!({
        "id": "requests", "page_number": 10, "name": "Requests", "path": "/requests",
        "regions": [ { "id": "filters", "type": "region", "items": [
            { "name": "department", "type": "text" },
            { "name": "min_amount", "type": "number" } ] } ]
    }))
    .unwrap()
}

fn sql(statement: &str) -> Query {
    serde_json::from_value(json!({ "type": "sql", "dialect": "postgres", "statement": statement }))
        .unwrap()
}

/// Item values as the page state holds them (JSON), plus the signed-in user.
fn resolver(department: Json, min_amount: Json, user: Json) -> impl FnMut(&ParamSource) -> Json {
    move |p| match p {
        ParamSource::Item(name) if name == "department" => department.clone(),
        ParamSource::Item(name) if name == "min_amount" => min_amount.clone(),
        ParamSource::App(_) => user.clone(),
        other => panic!("unexpected {other:?}"),
    }
}

/// Renders, describes and plans `statement` as a report over the `requests` table.
async fn report(
    db: &PostgresAdapter,
    statement: &str,
    pk: Option<&str>,
) -> (ReportAccess, rustapex_data::RenderedQuery, Vec<String>) {
    let query = sql(statement);
    let rendered = render_query(Dialect::Postgres, &page(), &query, &[]).unwrap();
    let described = db.describe_query(&rendered.sql).await.unwrap();
    let source: QuerySource = serde_json::from_value(json!({
        "datasource": "primary",
        "query": query,
        "primary_key": pk,
        "order_by": [ { "column": "amount", "direction": "desc" } ],
        "page_size": 2
    }))
    .unwrap();
    let access = ReportAccess::for_query(
        db.dialect(),
        &source,
        &rendered.sql,
        rendered.params.len(),
        &described.columns,
    )
    .unwrap();
    (access, rendered, described.params)
}

#[sqlx::test(migrations = false)]
async fn query_reports_bind_typed_page_values_and_page_sort_search(pool: PgPool) {
    let db = setup(pool).await;
    let (access, rendered, types) = report(
        &db,
        "select id, department, amount, due_on, attrs from requests \
         where (:P10_DEPARTMENT::text is null or department = :P10_DEPARTMENT) \
           and amount >= coalesce(:P10_MIN_AMOUNT::numeric, 0) and requested_by = :APP_USER",
        Some("id"),
    )
    .await;
    // One parameter per distinct name (APEX binds by name).
    assert_eq!(types, ["text", "numeric", "text"]);

    // Page-state values arrive as JSON text; they are coerced to the described types.
    let bound = bind_values(
        &rendered,
        &types,
        resolver(json!(null), json!("100"), json!("ana")),
    )
    .unwrap();
    let req = ReportRequest {
        include_total: true,
        include_keys: true,
        ..ReportRequest::default()
    };
    let p = access.fetch_with(&db, &req, bound.clone()).await.unwrap();
    assert_eq!(p.columns, ["id", "department", "amount", "due_on", "attrs"]);
    // ana's requests ≥ 100, highest amount first, 2 per page.
    let ids: Vec<Json> = p.rows.iter().map(|r| r[0].to_json()).collect();
    assert_eq!(ids, [json!(4), json!(3)]);
    assert!(p.has_more);
    assert_eq!(p.total, Some(3));
    assert_eq!(p.keys, Some(vec![Some("4".into()), Some("3".into())]));

    // Sort, filter and search run on the described columns, after the query's parameters.
    let req = ReportRequest {
        sort: vec![SortSpec {
            column: "id".into(),
            descending: false,
        }],
        filters: vec![rustapex_data::Filter {
            column: "department".into(),
            op: rustapex_data::FilterOp::Eq,
            value: "FIN".into(),
        }],
        search: Some("90".into()),
        ..ReportRequest::default()
    };
    let p = access.fetch_with(&db, &req, bound).await.unwrap();
    assert_eq!(p.rows.len(), 1);
    assert_eq!(p.rows[0][0].to_json(), json!(4));

    // Another user sees other rows; an anonymous viewer (null) sees none.
    let budi = bind_values(
        &rendered,
        &types,
        resolver(json!("IT"), json!(null), json!("budi")),
    )
    .unwrap();
    let p = access
        .fetch_with(&db, &ReportRequest::default(), budi)
        .await
        .unwrap();
    assert_eq!(p.rows.len(), 1);
    let nobody = bind_values(
        &rendered,
        &types,
        resolver(json!(null), json!(null), json!(null)),
    )
    .unwrap();
    assert!(
        access
            .fetch_with(&db, &ReportRequest::default(), nobody)
            .await
            .unwrap()
            .rows
            .is_empty()
    );

    // Columns that are not returned stay out of reach.
    let req = ReportRequest {
        sort: vec![SortSpec {
            column: "requested_by".into(),
            descending: false,
        }],
        ..ReportRequest::default()
    };
    let bound = bind_values(
        &rendered,
        &types,
        resolver(json!(null), json!(null), json!("ana")),
    )
    .unwrap();
    assert!(matches!(
        access.fetch_with(&db, &req, bound).await,
        Err(DataError::NotAllowed(_))
    ));
}

#[sqlx::test(migrations = false)]
async fn injection_shaped_values_are_bound_not_interpolated(pool: PgPool) {
    let db = setup(pool).await;
    let (access, rendered, types) = report(
        &db,
        "select id, amount from requests where department = :P10_DEPARTMENT",
        None,
    )
    .await;
    for payload in [
        "IT' or '1'='1",
        "IT; drop table requests",
        "IT\") or true --",
    ] {
        let bound = bind_values(
            &rendered,
            &types,
            resolver(json!(payload), json!(null), json!(null)),
        )
        .unwrap();
        let p = access
            .fetch_with(&db, &ReportRequest::default(), bound)
            .await
            .unwrap();
        assert!(p.rows.is_empty(), "{payload}");
    }
    // The table is still there and the statement keeps its placeholders.
    assert!(rendered.sql.contains("$1"));
    let bound = bind_values(
        &rendered,
        &types,
        resolver(json!("IT"), json!(null), json!(null)),
    )
    .unwrap();
    assert_eq!(
        access
            .fetch_with(&db, &ReportRequest::default(), bound)
            .await
            .unwrap()
            .rows
            .len(),
        2
    );
}

#[sqlx::test(migrations = false)]
async fn values_that_do_not_fit_a_parameter_are_refused(pool: PgPool) {
    let db = setup(pool).await;
    let (access, rendered, types) = report(
        &db,
        "select id, amount from requests where amount >= :P10_MIN_AMOUNT",
        None,
    )
    .await;
    assert_eq!(types, ["numeric"]);
    let err = bind_values(
        &rendered,
        &types,
        resolver(json!(null), json!("1 or 1=1"), json!(null)),
    )
    .unwrap_err();
    assert!(matches!(err, DataError::InvalidValue { .. }), "{err:?}");
    // Wrong number of parameters is a planning error, not a database error.
    assert!(matches!(
        access
            .fetch_with(&db, &ReportRequest::default(), vec![])
            .await,
        Err(DataError::Unsupported(_))
    ));
    assert!(
        bind_values(
            &rendered,
            &[],
            resolver(json!(null), json!(null), json!(null))
        )
        .is_err()
    );
}

#[sqlx::test(migrations = false)]
async fn query_reports_refuse_ambiguous_or_unnamed_columns(pool: PgPool) {
    let db = setup(pool).await;
    for statement in [
        "select r.id, d.code as id from requests r join departments d on d.code = r.department",
        "select id, amount * 2 from requests",
    ] {
        let rendered = render_query(Dialect::Postgres, &page(), &sql(statement), &[]).unwrap();
        let described = db.describe_query(&rendered.sql).await.unwrap();
        let source: QuerySource = serde_json::from_value(json!({
            "datasource": "primary", "query": sql(statement)
        }))
        .unwrap();
        let err =
            ReportAccess::for_query(db.dialect(), &source, &rendered.sql, 0, &described.columns)
                .unwrap_err();
        assert!(
            matches!(err, DataError::Unsupported(_)),
            "{statement}: {err:?}"
        );
    }
    // A query that references a column that does not exist fails when it is described.
    assert!(
        db.describe_query("select nope from requests")
            .await
            .is_err()
    );
}

#[sqlx::test(migrations = false)]
async fn query_lists_use_the_first_column_as_label_and_bind_parent_values(pool: PgPool) {
    let db = setup(pool).await;
    // A parameter whose first use gives it no type cannot be described.
    let untyped = render_query(
        Dialect::Postgres,
        &page(),
        &sql("select id from requests where (:P10_DEPARTMENT is null or department = :P10_DEPARTMENT)"), &[])
    .unwrap();
    assert!(db.describe_query(&untyped.sql).await.is_err());
    let query = sql(
        "select name || ' (' || code || ')', code from cost_centers \
         where department_code = :P10_DEPARTMENT and (owner = :APP_USER or :APP_USER is null)",
    );
    let rendered = render_query(Dialect::Postgres, &page(), &query, &[]).unwrap();
    let described = db.describe_query(&rendered.sql).await.unwrap();
    let lov = LovAccess::for_query(
        db.dialect(),
        &rendered.sql,
        rendered.params.len(),
        &described.columns,
    )
    .unwrap();
    assert_eq!(lov.value_type(), "integer");
    let scope = |dept: Json, user: Json| LovScope {
        query_params: bind_values(
            &rendered,
            &described.params,
            resolver(dept, json!(null), user),
        )
        .unwrap(),
        parents: vec![],
    };

    let it = lov
        .fetch(&db, &scope(json!("IT"), json!(null)), None, 10)
        .await
        .unwrap();
    let labels: Vec<&str> = it.entries.iter().map(|e| e.label.as_str()).collect();
    assert_eq!(labels, ["Laptops (101)", "Servers (100)"]);
    assert_eq!(it.entries[0].value, json!(101));
    let anas = lov
        .fetch(&db, &scope(json!("IT"), json!("ana")), Some("serv"), 10)
        .await
        .unwrap();
    assert_eq!(anas.entries.len(), 1);

    // Lookup stays within the scope: 200 is a Finance cost center.
    assert!(
        lov.lookup(&db, &scope(json!("IT"), json!(null)), &json!("100"))
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        lov.lookup(&db, &scope(json!("IT"), json!(null)), &json!(200))
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        lov.lookup(&db, &scope(json!("IT"), json!(null)), &json!("100 or 1=1"))
            .await
            .unwrap()
            .is_none()
    );

    // Not exactly two columns: refused.
    let three = db
        .describe_query("select name, code, owner from cost_centers")
        .await
        .unwrap();
    assert!(
        LovAccess::for_query(
            db.dialect(),
            "select name, code, owner from cost_centers",
            0,
            &three.columns
        )
        .is_err()
    );
}

#[sqlx::test(migrations = false)]
async fn cascading_table_lists_follow_their_parent_and_are_empty_without_one(pool: PgPool) {
    let db = setup(pool).await;
    let meta = db
        .describe_table(TableRef {
            schema: None,
            name: "cost_centers",
        })
        .await
        .unwrap();
    let lov = LovAccess::table(
        db.dialect(),
        &meta,
        "code",
        "name",
        &["department_code".to_owned()],
        &[],
    )
    .unwrap();
    let scope = |dept: Json| LovScope {
        query_params: vec![],
        parents: vec![dept],
    };

    let fin = lov
        .fetch(&db, &scope(json!("FIN")), None, 10)
        .await
        .unwrap();
    assert_eq!(fin.entries.len(), 1);
    assert_eq!(fin.entries[0].label, "Audit");
    assert!(
        lov.fetch(&db, &scope(json!(null)), None, 10)
            .await
            .unwrap()
            .entries
            .is_empty()
    );
    assert!(
        lov.fetch(&db, &scope(json!("IT' or '1'='1")), None, 10)
            .await
            .unwrap()
            .entries
            .is_empty()
    );

    assert!(
        lov.lookup(&db, &scope(json!("IT")), &json!(100))
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        lov.lookup(&db, &scope(json!("FIN")), &json!(100))
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        lov.lookup(&db, &scope(json!(null)), &json!(100))
            .await
            .unwrap()
            .is_none()
    );

    // The scope must match the plan.
    assert!(matches!(
        lov.fetch(&db, &LovScope::default(), None, 10).await,
        Err(DataError::Unsupported(_))
    ));
    assert!(
        LovAccess::table(
            db.dialect(),
            &meta,
            "code",
            "name",
            &["nope".to_owned()],
            &[]
        )
        .is_err()
    );
}
