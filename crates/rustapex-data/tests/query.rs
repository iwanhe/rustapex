//! Golden tests: query sources (schema 1.1) → PostgreSQL SQL with positional parameters
//! (E03-011).
//!
//! Each `tests/golden/query/<case>.json` holds a page and a query; `<case>.sql` holds the
//! expected statement followed by one `-- $n: …` line per parameter. Regenerate the expected
//! files after an intended change with `RUSTAPEX_BLESS=1 cargo test -p rustapex-data --test query`
//! and review the diff.
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use rustapex_data::{DataError, ParamSource, RenderedQuery, render_query};
use rustapex_db::{Dialect, Value};
use rustapex_metadata::model::{Page, Query};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
struct Case {
    page: Page,
    query: Query,
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/query")
}

fn describe(rendered: &RenderedQuery) -> String {
    let mut out = format!("{}\n", rendered.sql);
    for (i, param) in rendered.params.iter().enumerate() {
        let what = match param {
            ParamSource::Item(name) => format!("item {name}"),
            ParamSource::Constant(value) => format!(
                "constant {}",
                serde_json::to_string(value).unwrap_or_else(|e| e.to_string())
            ),
            ParamSource::App(app) => format!("application {app:?}"),
        };
        let _ = writeln!(out, "-- ${}: {what}", i + 1);
    }
    out
}

fn load(path: &Path) -> Case {
    let text = std::fs::read_to_string(path).unwrap();
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn query_sources_render_to_golden_postgres_sql() {
    let bless = std::env::var_os("RUSTAPEX_BLESS").is_some();
    let mut cases: Vec<PathBuf> = std::fs::read_dir(golden_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    cases.sort();
    assert!(cases.len() >= 8, "golden cases are missing");

    let mut failures = Vec::new();
    for case_path in &cases {
        let case = load(case_path);
        let rendered = render_query(Dialect::Postgres, &case.page, &case.query, &[])
            .unwrap_or_else(|e| panic!("{}: {e}", case_path.display()));
        let actual = describe(&rendered);
        let expected_path = case_path.with_extension("sql");
        if bless {
            std::fs::write(&expected_path, &actual).unwrap();
            continue;
        }
        let expected = std::fs::read_to_string(&expected_path).unwrap_or_default();
        if expected != actual {
            failures.push(format!(
                "{}\n--- expected\n{expected}--- actual\n{actual}",
                case_path.display()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn rendered_sql_never_contains_constant_values() {
    let case = load(&golden_dir().join("builder_injection_shaped_value.json"));
    let rendered = render_query(Dialect::Postgres, &case.page, &case.query, &[]).unwrap();
    assert!(!rendered.sql.contains("drop table"), "{}", rendered.sql);
    assert_eq!(
        rendered.params,
        [ParamSource::Constant(Value::Text(
            "x'); drop table purchase_requests; --".to_owned()
        ))]
    );
}

#[test]
fn every_placeholder_has_exactly_one_parameter() {
    for case_path in std::fs::read_dir(golden_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
    {
        if case_path.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let case = load(&case_path);
        let rendered = render_query(Dialect::Postgres, &case.page, &case.query, &[]).unwrap();
        for n in 1..=rendered.params.len() {
            assert!(
                rendered.sql.contains(&format!("${n}")),
                "{}",
                case_path.display()
            );
        }
        let next = format!("${}", rendered.params.len() + 1);
        assert!(!rendered.sql.contains(&next), "{}", case_path.display());
    }
}

fn page() -> Page {
    load(&golden_dir().join("builder_select_only.json")).page
}

fn sql(statement: &str) -> Query {
    serde_json::from_value(serde_json::json!({
        "type": "sql", "dialect": "postgres", "statement": statement
    }))
    .unwrap()
}

#[test]
fn invalid_sql_is_refused_at_render_time_too() {
    for statement in [
        "select 1; drop table t",
        "delete from t",
        "select * from t where id = $1",
        "select pg_sleep(1)",
    ] {
        assert!(
            matches!(
                render_query(Dialect::Postgres, &page(), &sql(statement), &[]),
                Err(DataError::Unsupported(_))
            ),
            "{statement}"
        );
    }
}

/// Oracle datasources (ADR-0041): statements must be in the `oracle` dialect, builder SQL
/// uses Oracle syntax with upper-case names, and a bind used twice takes two parameters.
#[test]
fn queries_render_for_oracle() {
    let err = render_query(Dialect::Oracle, &page(), &sql("select a from t"), &[]).unwrap_err();
    assert!(matches!(err, DataError::Unsupported(_)), "{err}");

    let contains: Query = serde_json::from_value(serde_json::json!({
        "type": "query_builder", "source": { "schema": "ap", "table": "suppliers" }, "select": ["name"],
        "filters": [ { "column": "name", "operator": "contains", "value": "x" } ]
    }))
    .unwrap();
    let r = render_query(Dialect::Oracle, &page(), &contains, &[]).unwrap();
    assert_eq!(
        r.sql,
        r#"select "NAME" from "AP"."SUPPLIERS" where instr(lower("NAME"), lower(:1)) > 0"#
    );

    let oracle: Query = serde_json::from_value(serde_json::json!({
        "type": "sql", "dialect": "oracle",
        "statement": "select a from t where (:P10_DEPARTMENT is null or d = :P10_DEPARTMENT) and e = :P10_DEPARTMENT"
    }))
    .unwrap();
    let r = render_query(Dialect::Oracle, &page(), &oracle, &[]).unwrap();
    assert!(
        r.sql.contains(":1") && r.sql.contains(":2") && r.sql.contains(":3"),
        "{}",
        r.sql
    );
    assert_eq!(r.params, vec![ParamSource::Item("department".into()); 3]);
    // The same statement on PostgreSQL shares one parameter.
    let pg: Query = serde_json::from_value(serde_json::json!({
        "type": "sql", "dialect": "postgres",
        "statement": "select a from t where (:P10_DEPARTMENT is null or d = :P10_DEPARTMENT) and e = :P10_DEPARTMENT"
    }))
    .unwrap();
    assert_eq!(
        render_query(Dialect::Postgres, &page(), &pg, &[])
            .unwrap()
            .params
            .len(),
        1
    );
    // A PostgreSQL statement never runs on Oracle, nor the other way round.
    assert!(render_query(Dialect::Postgres, &page(), &oracle, &[]).is_err());
}

#[test]
fn binds_must_name_items_on_the_page() {
    let err = render_query(
        Dialect::Postgres,
        &page(),
        &sql("select * from t where a = :P11_DEPARTMENT"),
        &[],
    )
    .unwrap_err();
    assert!(err.to_string().contains(":P11_DEPARTMENT"), "{err}");

    let builder: Query = serde_json::from_value(serde_json::json!({
        "type": "query_builder", "source": { "table": "t" }, "select": ["a"],
        "filters": [ { "column": "a", "operator": "equals", "bind": "P10_UNKNOWN" } ]
    }))
    .unwrap();
    assert!(render_query(Dialect::Postgres, &page(), &builder, &[]).is_err());
}

/// The rendered statements run on a real PostgreSQL with typed parameters.
#[sqlx::test]
async fn rendered_queries_run_on_postgres(pool: sqlx::PgPool) {
    use rustapex_db::{DatabaseAdapter, QueryRequest};
    sqlx::raw_sql(
        "create table purchase_requests (
            id bigint primary key,
            department text not null,
            amount numeric(18,2) not null,
            status text not null,
            urgent boolean not null default false,
            title text not null,
            approved_at timestamptz,
            created_at timestamptz not null default now()
         );
         insert into purchase_requests (id, department, amount, status, urgent, title) values
            (1, 'IT', 150.00, 'OPEN', true, 'New Laptop'),
            (2, 'IT', 50.00, 'OPEN', true, 'Mouse'),
            (3, 'FIN', 500.00, 'CANCELLED', false, 'Laptop stand'),
            (4, 'FIN', 900.00, 'OPEN', true, 'laptop bag');",
    )
    .execute(&pool)
    .await
    .unwrap();
    let db = rustapex_db_postgres::PostgresAdapter::new(pool);
    let values = |name: &str| match name {
        "department" => Value::Text("IT".into()),
        "min_amount" => Value::Decimal("100".parse().unwrap()),
        "search" => Value::Text("LAPTOP".into()),
        other => panic!("unexpected item {other}"),
    };
    let mut ids = Vec::new();
    for case in [
        "builder_every_operator",
        "builder_bind_filters",
        "sql_binds",
        "sql_literals_and_casts",
    ] {
        let case = load(&golden_dir().join(format!("{case}.json")));
        let rendered = render_query(Dialect::Postgres, &case.page, &case.query, &[]).unwrap();
        let params = rendered
            .params
            .iter()
            .map(|p| match p {
                ParamSource::Item(name) => values(name),
                ParamSource::Constant(v) => v.clone(),
                ParamSource::App(app) => panic!("unexpected application value {app:?}"),
            })
            .collect();
        let result = db
            .query(QueryRequest::new(rendered.sql.clone(), params))
            .await;
        let result = result.unwrap_or_else(|e| panic!("{}: {e}", rendered.sql));
        ids.push(result.rows.len());
    }
    // every_operator: OPEN, not cancelled, 100 < amount ≤ 100 (min_amount) → none;
    // bind_filters: IT and ≥ 100 → 1; sql_binds: IT and ≥ 100 or IT → 2;
    // literals: OPEN and title contains LAPTOP (case-insensitive) → 2.
    assert_eq!(ids, [0, 1, 2, 2]);
}

/// Aggregate queries (schema 1.6, E06-011) group and aggregate on a real PostgreSQL.
#[sqlx::test]
async fn aggregate_queries_run_on_postgres(pool: sqlx::PgPool) {
    use rustapex_db::{DatabaseAdapter, QueryRequest};
    sqlx::raw_sql(
        "create table purchase_requests (
            id bigint primary key, department text not null,
            amount numeric(18,2) not null, status text not null);
         insert into purchase_requests values
            (1, 'IT', 150.00, 'OPEN'), (2, 'IT', 50.00, 'OPEN'),
            (3, 'IT', 500.00, 'APPROVED'), (4, 'FIN', 900.00, 'OPEN');",
    )
    .execute(&pool)
    .await
    .unwrap();
    let db = rustapex_db_postgres::PostgresAdapter::new(pool);
    let case = load(&golden_dir().join("builder_aggregate.json"));
    let rendered = render_query(Dialect::Postgres, &case.page, &case.query, &[]).unwrap();
    assert_eq!(rendered.params, [ParamSource::Item("department".into())]);
    let sql = format!("{} order by 1", rendered.sql);
    let result = db
        .query(QueryRequest::new(sql, vec![Value::Text("IT".into())]))
        .await
        .unwrap();
    let rows: Vec<String> = result
        .rows
        .iter()
        .map(|r| {
            r.iter()
                .map(|v| v.to_json().to_string())
                .collect::<Vec<_>>()
                .join("|")
        })
        .collect();
    assert_eq!(rows, [r#""APPROVED"|1|"500.00""#, r#""OPEN"|2|"200.00""#]);
}

#[test]
fn aggregate_queries_refuse_ungrouped_columns_and_missing_arguments() {
    let refused = |query: serde_json::Value| {
        let query: Query = serde_json::from_value(query).unwrap();
        render_query(Dialect::Postgres, &page(), &query, &[]).unwrap_err()
    };
    let e = refused(json!({ "type": "query_builder", "source": { "table": "t" },
        "select": ["status", "department"], "group_by": ["status"],
        "aggregates": [ { "function": "count", "as": "n" } ] }));
    assert!(e.to_string().contains("not grouped"), "{e}");
    let e = refused(json!({ "type": "query_builder", "source": { "table": "t" },
        "select": [], "aggregates": [ { "function": "sum", "as": "total" } ] }));
    assert!(e.to_string().contains("needs a column"), "{e}");
    let e = refused(json!({ "type": "query_builder", "source": { "table": "t" }, "select": [] }));
    assert!(e.to_string().contains("at least one"), "{e}");
    // Aliases are identifiers: quoted (embedded quotes doubled), never written raw.
    let query: Query = serde_json::from_value(json!({ "type": "query_builder",
        "source": { "table": "t" }, "select": [],
        "aggregates": [ { "function": "count", "as": "n\" from x; --" } ] }))
    .unwrap();
    let rendered = render_query(Dialect::Postgres, &page(), &query, &[]).unwrap();
    assert_eq!(
        rendered.sql,
        r#"select count(*) as "n"" from x; --" from "t""#
    );
}
