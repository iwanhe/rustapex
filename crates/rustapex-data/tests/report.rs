//! Paging, sorting and filtering against a real PostgreSQL (E05-007).
#![allow(clippy::unwrap_used)]

use std::collections::HashSet;

use rustapex_data::{DataError, Filter, FilterOp, ReportAccess, ReportRequest, SortSpec};
use rustapex_db::{DatabaseAdapter, TableRef, Value};
use rustapex_db_postgres::PostgresAdapter;
use rustapex_metadata::model::TableSource;
use sqlx::PgPool;

const PURCHASE_REQUEST: &str = include_str!("../../../examples/purchase-request/app.yaml");

/// 10,000 purchase requests across 4 departments and 2026 dates.
async fn setup(pool: PgPool) -> (PostgresAdapter, ReportAccess) {
    sqlx::raw_sql(
        "create table purchase_requests (
            id bigint primary key,
            request_number varchar(30) not null,
            request_date date not null,
            department varchar(10) not null,
            description varchar(200) not null,
            amount numeric(18,2) not null,
            status varchar(20) not null,
            secret_note text
         );
         insert into purchase_requests
         select g,
                'PR-' || lpad(g::text, 5, '0'),
                date '2026-01-01' + (g % 365),
                (array['FIN','IT','OPS','HR'])[1 + g % 4],
                'Item ' || g,
                (g * 1000)::numeric / 3,
                case when g % 10 = 0 then 'APPROVED' else 'DRAFT' end,
                'hidden'
           from generate_series(1, 10000) g;",
    )
    .execute(&pool)
    .await
    .unwrap();
    let db = PostgresAdapter::new(pool);
    let meta = db
        .describe_table(TableRef {
            schema: None,
            name: "purchase_requests",
        })
        .await
        .unwrap();
    let report = ReportAccess::new(db.dialect(), &source(), &meta, &[]).unwrap();
    (db, report)
}

fn source() -> TableSource {
    let def = rustapex_metadata::load(PURCHASE_REQUEST, rustapex_metadata::Format::Yaml)
        .unwrap()
        .definition;
    def.page("request_list").unwrap().regions[0]
        .table_source()
        .cloned()
        .unwrap()
}

fn text(v: &Value) -> &str {
    match v {
        Value::Text(s) => s,
        other => panic!("{other:?}"),
    }
}

#[sqlx::test(migrations = false)]
async fn pages_through_ten_thousand_rows_without_gaps_or_duplicates(pool: PgPool) {
    let (db, report) = setup(pool).await;
    let mut seen = HashSet::new();
    let mut page = 1;
    loop {
        let req = ReportRequest {
            page,
            page_size: Some(1000),
            sort: vec![SortSpec {
                column: "request_number".into(),
                descending: false,
            }],
            ..Default::default()
        };
        let p = report.fetch(&db, &req).await.unwrap();
        assert!(p.rows.len() <= 1000);
        for row in &p.rows {
            assert!(
                seen.insert(text(&row[0]).to_owned()),
                "duplicate {}",
                text(&row[0])
            );
        }
        if !p.has_more {
            break;
        }
        page += 1;
    }
    assert_eq!((seen.len(), page), (10_000, 10));
}

#[sqlx::test(migrations = false)]
async fn default_page_uses_metadata_order_and_size(pool: PgPool) {
    let (db, report) = setup(pool).await;
    let p = report
        .fetch(
            &db,
            &ReportRequest {
                include_total: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    // Metadata: columns [request_number, request_date, department, description, amount, status],
    // page_size 25, order_by request_date desc, request_number desc (then the primary key).
    assert_eq!(
        p.columns,
        [
            "request_number",
            "request_date",
            "department",
            "description",
            "amount",
            "status"
        ]
    );
    assert_eq!(
        (p.page, p.page_size, p.rows.len(), p.has_more, p.total),
        (1, 25, 25, true, Some(10_000))
    );
    assert_eq!(
        p.rows[0][1],
        Value::Date(time::macros::date!(2026 - 12 - 31))
    );
    assert!(
        !p.columns.contains(&"secret_note".to_owned()),
        "only source columns are returned"
    );

    let last = report
        .fetch(
            &db,
            &ReportRequest {
                page: 400,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!((last.rows.len(), last.has_more), (25, false));
    let beyond = report
        .fetch(
            &db,
            &ReportRequest {
                page: 401,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(beyond.rows.is_empty());
}

#[sqlx::test(migrations = false)]
async fn sorts_and_filters_on_allowlisted_columns(pool: PgPool) {
    let (db, report) = setup(pool).await;
    let req = ReportRequest {
        page_size: Some(5),
        sort: vec![SortSpec {
            column: "amount".into(),
            descending: true,
        }],
        filters: vec![
            Filter {
                column: "department".into(),
                op: FilterOp::Eq,
                value: "FIN".into(),
            },
            Filter {
                column: "request_date".into(),
                op: FilterOp::Gte,
                value: "2026-06-01".into(),
            },
            Filter {
                column: "request_date".into(),
                op: FilterOp::Lte,
                value: "2026-06-30".into(),
            },
            Filter {
                column: "status".into(),
                op: FilterOp::Contains,
                value: "approv".into(),
            },
        ],
        include_total: true,
        ..Default::default()
    };
    let p = report.fetch(&db, &req).await.unwrap();
    assert!(p.total.unwrap() > 0);
    for row in &p.rows {
        assert_eq!(text(&row[2]), "FIN");
        assert_eq!(text(&row[5]), "APPROVED");
    }
    let amounts: Vec<_> = p.rows.iter().map(|r| r[4].clone()).collect();
    let mut sorted = amounts.clone();
    sorted.sort_by(|a, b| match (a, b) {
        (Value::Decimal(x), Value::Decimal(y)) => y.cmp(x),
        _ => unreachable!(),
    });
    assert_eq!(amounts, sorted, "descending by amount");
}

#[sqlx::test(migrations = false)]
async fn rejects_columns_outside_the_allowlist(pool: PgPool) {
    let (db, report) = setup(pool).await;
    for column in [
        "secret_note",
        "id; drop table purchase_requests",
        "pg_sleep(5)",
    ] {
        let sort = ReportRequest {
            sort: vec![SortSpec {
                column: column.into(),
                descending: false,
            }],
            ..Default::default()
        };
        assert!(
            matches!(
                report.fetch(&db, &sort).await,
                Err(DataError::NotAllowed(_))
            ),
            "sort {column}"
        );
        let filter = ReportRequest {
            filters: vec![Filter {
                column: column.into(),
                op: FilterOp::Eq,
                value: "x".into(),
            }],
            ..Default::default()
        };
        assert!(
            matches!(
                report.fetch(&db, &filter).await,
                Err(DataError::NotAllowed(_))
            ),
            "filter {column}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn filter_values_are_data_not_sql(pool: PgPool) {
    let (db, report) = setup(pool).await;
    let filter = |op, value: &str| ReportRequest {
        filters: vec![Filter {
            column: "department".into(),
            op,
            value: value.into(),
        }],
        include_total: true,
        ..Default::default()
    };
    for payload in [
        "IT' or '1'='1",
        "x'; drop table purchase_requests; --",
        "%",
        "_",
        "\\",
    ] {
        let eq = report
            .fetch(&db, &filter(FilterOp::Eq, payload))
            .await
            .unwrap();
        assert_eq!(eq.total, Some(0), "eq {payload}");
        let like = report
            .fetch(&db, &filter(FilterOp::Contains, payload))
            .await
            .unwrap();
        assert_eq!(
            like.total,
            Some(0),
            "contains {payload} must match literally"
        );
    }
    // Typed columns reject malformed values instead of guessing.
    let bad = ReportRequest {
        filters: vec![Filter {
            column: "amount".into(),
            op: FilterOp::Gte,
            value: "1 or 1=1".into(),
        }],
        ..Default::default()
    };
    assert!(matches!(
        report.fetch(&db, &bad).await,
        Err(DataError::InvalidValue { .. })
    ));
    // Table still intact.
    let all = report
        .fetch(
            &db,
            &ReportRequest {
                include_total: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(all.total, Some(10_000));
}

#[sqlx::test(migrations = false)]
async fn page_size_is_capped(pool: PgPool) {
    let (db, report) = setup(pool).await;
    let p = report
        .fetch(
            &db,
            &ReportRequest {
                page_size: Some(1_000_000),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!((p.page_size, p.rows.len()), (1000, 1000));
}

#[sqlx::test(migrations = false)]
async fn search_matches_any_returned_column_literally(pool: PgPool) {
    let (db, report) = setup(pool).await;
    let search = |q: &str| ReportRequest {
        search: Some(q.to_owned()),
        include_total: true,
        ..Default::default()
    };
    // Matches `request_number` (PR-00420 … PR-00429).
    let p = report.fetch(&db, &search("pr-0042")).await.unwrap();
    assert_eq!(p.total, Some(10));
    // Matches `status` only, case-insensitively.
    let approved = report.fetch(&db, &search("aPpRoVeD")).await.unwrap();
    assert_eq!(approved.total, Some(1000));
    // A column that is not in `source.columns` is never searched.
    let hidden = report.fetch(&db, &search("hidden")).await.unwrap();
    assert_eq!((hidden.total, hidden.rows.len()), (Some(0), 0));
    // LIKE wildcards in the search text are literal.
    let wild = report.fetch(&db, &search("%")).await.unwrap();
    assert_eq!(wild.total, Some(0));
    // Search combines with filters (AND).
    let mut both = search("approved");
    both.filters.push(Filter {
        column: "department".into(),
        op: FilterOp::Eq,
        value: "FIN".into(),
    });
    let p = report.fetch(&db, &both).await.unwrap();
    assert_eq!(p.total, Some(500));
    // Over-long search text is refused.
    let err = report
        .fetch(&db, &search(&"x".repeat(201)))
        .await
        .unwrap_err();
    assert!(matches!(err, DataError::InvalidValue { .. }), "{err:?}");
}

#[sqlx::test(migrations = false)]
async fn row_keys_are_returned_only_on_request(pool: PgPool) {
    let (db, report) = setup(pool).await;
    let plain = report
        .fetch(
            &db,
            &ReportRequest {
                page_size: Some(3),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(plain.keys, None);
    let keyed = report
        .fetch(
            &db,
            &ReportRequest {
                page_size: Some(3),
                sort: vec![SortSpec {
                    column: "request_number".into(),
                    descending: false,
                }],
                include_keys: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        keyed.keys,
        Some(vec![
            Some("1".to_owned()),
            Some("2".to_owned()),
            Some("3".to_owned())
        ])
    );
    // The key column is not added to the returned columns or rows.
    assert_eq!(keyed.columns.len(), 6);
    assert!(keyed.rows.iter().all(|r| r.len() == 6));
    assert_eq!(text(&keyed.rows[0][0]), "PR-00001");
}

#[sqlx::test(migrations = false)]
async fn returns_only_the_chosen_columns_and_searches_them(pool: PgPool) {
    let (db, report) = setup(pool).await;
    // Chosen out of order: returned in the source's order, with every column still available.
    let req = ReportRequest {
        columns: vec!["status".into(), "request_number".into()],
        filters: vec![Filter {
            // A filter may use a column that is not shown.
            column: "department".into(),
            op: FilterOp::Eq,
            value: "IT".into(),
        }],
        include_total: true,
        ..Default::default()
    };
    let p = report.fetch(&db, &req).await.unwrap();
    assert_eq!(p.columns, ["request_number", "status"]);
    assert_eq!(
        p.available,
        [
            "request_number",
            "request_date",
            "department",
            "description",
            "amount",
            "status"
        ]
    );
    assert!(p.rows.iter().all(|r| r.len() == 2));
    assert_eq!(p.total, Some(2500));

    // The search looks only at the shown columns: "Item 1" is in `description`, now hidden.
    let hidden = ReportRequest {
        columns: vec!["request_number".into()],
        search: Some("Item 1".into()),
        include_total: true,
        ..Default::default()
    };
    assert_eq!(report.fetch(&db, &hidden).await.unwrap().total, Some(0));
    let shown = ReportRequest {
        columns: vec!["description".into()],
        ..hidden
    };
    assert!(report.fetch(&db, &shown).await.unwrap().total > Some(0));
}

#[sqlx::test(migrations = false)]
async fn refuses_unknown_or_repeated_chosen_columns(pool: PgPool) {
    let (db, report) = setup(pool).await;
    for column in ["secret_note", "id", "pg_sleep(5)", "amount; drop table x"] {
        let req = ReportRequest {
            columns: vec!["amount".into(), column.into()],
            ..Default::default()
        };
        assert!(
            matches!(report.fetch(&db, &req).await, Err(DataError::NotAllowed(_))),
            "{column}"
        );
    }
    let twice = ReportRequest {
        columns: vec!["amount".into(), "amount".into()],
        ..Default::default()
    };
    assert!(matches!(
        report.fetch(&db, &twice).await,
        Err(DataError::InvalidValue { .. })
    ));
}
