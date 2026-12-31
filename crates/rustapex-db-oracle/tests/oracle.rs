//! The Oracle adapter against a real Oracle Database (E05-010, ADR-0041).
//!
//! Runs when `ORACLE_URL` is set (`oracle://user:password@host:port/service`); CI starts Oracle
//! Database Free for it. Without the variable every test returns early. The tests create their
//! tables through the driver directly, because the adapter itself is read-only.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use rust_decimal::Decimal;
use rustapex_db::{
    DatabaseAdapter, DatabaseError, Dialect, NamedQuery, QueryRequest, TableKind, TableRef,
    TransactionOptions, Value, ValueType,
};
use rustapex_db_oracle::{OracleAdapter, OracleSettings};
use time::macros::{date, datetime};

fn settings() -> Option<OracleSettings> {
    let Ok(url) = std::env::var("ORACLE_URL") else {
        eprintln!("ORACLE_URL is not set; skipping the Oracle tests");
        return None;
    };
    Some(OracleSettings::from_url(&url).expect("ORACLE_URL"))
}

/// Runs DDL and DML for a test's fixtures on a connection of its own.
fn setup(settings: &OracleSettings, statements: &[&str]) {
    let config = oracledb::Config::default()
        .set_credentials(&settings.user, &settings.password)
        .set_connect_string(&settings.connect_string)
        .unwrap();
    let conn = oracledb::connect(config).unwrap();
    for sql in statements {
        if let Err(e) = conn.execute(sql, &[]) {
            // Dropping a table that is not there yet is fine.
            assert!(
                sql.starts_with("drop") && e.to_string().contains("ORA-00942"),
                "{sql}: {e}"
            );
        }
    }
    conn.commit().unwrap();
}

fn adapter(settings: &OracleSettings) -> OracleAdapter {
    OracleAdapter::new(settings.clone()).unwrap()
}

/// The user's schema, named the RustAPEX way (lower case).
fn schema(settings: &OracleSettings) -> String {
    settings.user.to_lowercase()
}

#[tokio::test]
async fn health_check_reports_the_server() {
    let Some(s) = settings() else { return };
    let health = adapter(&s).health_check().await.unwrap();
    assert_eq!(health.adapter, "oracle");
    let major: u32 = health
        .server_version
        .split('.')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(major >= 19, "{}", health.server_version);
    assert!(!health.database.is_empty());
}

#[tokio::test]
async fn queries_bind_values_and_read_every_supported_type() {
    let Some(s) = settings() else { return };
    setup(
        &s,
        &[
            "drop table t_types purge",
            "create table t_types (
                id    number(10) primary key,
                amt   number(12,2),
                big   number,
                ratio binary_double,
                due   date,
                ts    timestamp(6),
                tz    timestamp(6) with time zone,
                note  clob,
                name  varchar2(50),
                raw16 raw(16)
             )",
            "insert into t_types values (1, 12.34, 123456789012345678901234567890123456, 1.5,
                to_date('2026-12-31 08:30:00', 'YYYY-MM-DD HH24:MI:SS'),
                timestamp '2026-12-31 10:11:12.123456', timestamp '2026-12-31 10:00:00 +07:00',
                'a long text', 'Kudus', hextoraw('0A0B'))",
            "insert into t_types (id, name) values (2, 'Jepara')",
        ],
    );
    let db = adapter(&s);
    let named = NamedQuery::parse(
        "select id, amt, big, ratio, due, ts, tz, note, name, raw16
           from t_types where id >= :P1_FROM and (name = :P1_NAME or :P1_NAME is null) order by id",
    )
    .unwrap();
    // Oracle binds positionally per occurrence: a name used twice takes two values.
    let request = QueryRequest::new(
        named.render(Dialect::Oracle),
        vec![Value::Int(1), Value::Null, Value::Null],
    );
    let result = db.query(request).await.unwrap();

    let types: Vec<Option<ValueType>> = result.columns.iter().map(|c| c.value_type).collect();
    assert_eq!(
        types,
        vec![
            Some(ValueType::Int),
            Some(ValueType::Decimal),
            Some(ValueType::Decimal),
            Some(ValueType::Float),
            Some(ValueType::Timestamp),
            Some(ValueType::Timestamp),
            Some(ValueType::TimestampTz),
            Some(ValueType::Text),
            Some(ValueType::Text),
            None,
        ]
    );
    assert_eq!(result.columns[1].db_type, "NUMBER(12,2)");
    assert_eq!(result.columns[0].name, "id");
    assert_eq!(result.rows.len(), 2);
    let first = &result.rows[0];
    assert_eq!(first[0], Value::Int(1));
    assert_eq!(first[1], Value::Decimal(Decimal::new(1234, 2)));
    // 36 digits do not fit a decimal: the exact digits come back as text.
    assert_eq!(
        first[2],
        Value::Text("123456789012345678901234567890123456".into())
    );
    assert_eq!(first[3], Value::Float(1.5));
    // An Oracle DATE keeps its time of day.
    assert_eq!(first[4], Value::Timestamp(datetime!(2026-12-31 08:30:00)));
    assert_eq!(
        first[5],
        Value::Timestamp(datetime!(2026-12-31 10:11:12.123456))
    );
    assert_eq!(
        first[6],
        Value::TimestampTz(datetime!(2026-12-31 03:00:00 UTC))
    );
    assert_eq!(first[7], Value::Text("a long text".into()));
    assert_eq!(first[8], Value::Text("Kudus".into()));
    assert_eq!(first[9], Value::Text("0A0B".into()));
    assert!(result.rows[1][1..8].iter().all(Value::is_null));

    // Every bindable type reaches the database as a value, never as SQL text. `count(*)` is an
    // unconstrained NUMBER, so it reads as a decimal.
    let request = QueryRequest::new(
        "select count(*) from t_types where id = :1 and amt = :2 and due < :3 and ts < :4 and tz < :5 and name = :6",
        vec![
            Value::Int(1),
            Value::Decimal(Decimal::new(1234, 2)),
            Value::Date(date!(2027 - 01 - 01)),
            Value::Timestamp(datetime!(2027-01-01 00:00:00)),
            Value::TimestampTz(datetime!(2027-01-01 00:00:00 UTC)),
            Value::Text("Kudus".into()),
        ],
    );
    assert_eq!(
        db.query(request).await.unwrap().rows,
        vec![vec![Value::Decimal(Decimal::from(1))]]
    );

    let injection = QueryRequest::new(
        "select count(*) from t_types where name = :1",
        vec![Value::Text("x' or '1'='1".into())],
    );
    assert_eq!(
        db.query(injection).await.unwrap().rows,
        vec![vec![Value::Decimal(Decimal::from(0))]]
    );
}

#[tokio::test]
async fn booleans_bind_on_every_release() {
    let Some(s) = settings() else { return };
    let db = adapter(&s);
    // 23ai binds a native BOOLEAN; earlier releases get 1/0, which this expression accepts too.
    let request = QueryRequest::new(
        "select count(*) from dual where :1 in (1, 'TRUE', 'true') or :2 = 1",
        vec![Value::Bool(true), Value::Bool(false)],
    );
    match db.query(request).await {
        Ok(result) => assert_eq!(result.rows, vec![vec![Value::Decimal(Decimal::from(1))]]),
        Err(e) => panic!("{e}"),
    }
}

#[tokio::test]
async fn max_rows_truncates() {
    let Some(s) = settings() else { return };
    let db = adapter(&s);
    let sql = "select level n from dual connect by level <= 25";
    let result = db
        .query(QueryRequest::new(sql, vec![]).with_max_rows(10))
        .await
        .unwrap();
    assert_eq!(result.rows.len(), 10);
    assert!(result.truncated);
    let all = db
        .query(QueryRequest::new(sql, vec![]).with_max_rows(25))
        .await
        .unwrap();
    assert_eq!(all.rows.len(), 25);
    assert!(!all.truncated);
}

#[tokio::test]
async fn the_adapter_never_writes() {
    let Some(s) = settings() else { return };
    setup(
        &s,
        &[
            "drop table t_ro purge",
            "create table t_ro (id number(10) primary key)",
            "insert into t_ro values (1)",
        ],
    );
    let db = adapter(&s);

    let insert = QueryRequest::new("insert into t_ro values (:1)", vec![Value::Int(2)]);
    assert!(matches!(
        db.execute(insert.clone()).await,
        Err(DatabaseError::InvalidRequest(_))
    ));
    assert!(matches!(
        db.query(insert).await,
        Err(DatabaseError::InvalidRequest(_))
    ));
    for sql in [
        "delete from t_ro",
        "drop table t_ro",
        "begin delete from t_ro; end;",
    ] {
        assert!(
            matches!(
                db.query(QueryRequest::new(sql, vec![])).await,
                Err(DatabaseError::InvalidRequest(_))
            ),
            "{sql}"
        );
    }
    let mut tx = db.begin(TransactionOptions::default()).await.unwrap();
    // In a transaction the database refuses row locks: it is read-only (ORA-01456, or
    // ORA-01466 right after the table was created).
    let lock = tx
        .query(QueryRequest::new("select id from t_ro for update", vec![]))
        .await;
    assert!(matches!(lock, Err(DatabaseError::Query(_))), "{lock:?}");
    assert!(matches!(
        tx.execute(QueryRequest::new("delete from t_ro", vec![]))
            .await,
        Err(DatabaseError::InvalidRequest(_))
    ));
    assert!(matches!(
        tx.run_script("delete from t_ro").await,
        Err(DatabaseError::InvalidRequest(_))
    ));
    tx.commit().await.unwrap();

    let count = db
        .query(QueryRequest::new("select count(*) from t_ro", vec![]))
        .await
        .unwrap();
    assert_eq!(count.rows, vec![vec![Value::Decimal(Decimal::from(1))]]);
}

#[tokio::test]
async fn describe_parses_without_running() {
    let Some(s) = settings() else { return };
    setup(
        &s,
        &[
            "drop table t_desc purge",
            "create table t_desc (id number(10) primary key, label varchar2(30))",
            "drop table t_never purge",
        ],
    );
    let db = adapter(&s);
    let d = db
        .describe_query("select id, label from t_desc where id = :1 or label = :2")
        .await
        .unwrap();
    let cols: Vec<(&str, &str)> = d
        .columns
        .iter()
        .map(|c| (c.name.as_str(), c.data_type.as_str()))
        .collect();
    assert_eq!(cols, vec![("id", "NUMBER(10)"), ("label", "VARCHAR2(30)")]);
    assert_eq!(d.params, vec!["VARCHAR2", "VARCHAR2"]);

    let missing = db.describe_query("select nope from t_desc").await;
    assert!(
        matches!(missing, Err(DatabaseError::Query(ref m)) if m.contains("ORA-00904")),
        "{missing:?}"
    );

    // Describing DDL would run it: it is refused, and the table is not created.
    let ddl = db.describe_query("create table t_never (a number)").await;
    assert!(matches!(ddl, Err(DatabaseError::InvalidRequest(_))));
    let created = db
        .query(QueryRequest::new(
            "select count(*) from user_tables where table_name = 'T_NEVER'",
            vec![],
        ))
        .await
        .unwrap();
    assert_eq!(created.rows, vec![vec![Value::Decimal(Decimal::from(0))]]);
}

#[tokio::test]
async fn schema_discovery_lists_and_describes_tables() {
    let Some(s) = settings() else { return };
    setup(
        &s,
        &[
            "drop view v_disc_line",
            "drop table t_disc_line purge",
            "drop table t_disc_head purge",
            "create table t_disc_head (
                id     number(10) generated always as identity primary key,
                code   varchar2(20) not null,
                status varchar2(10) default 'NEW'
             )",
            "create table t_disc_line (
                head_id number(10) not null references t_disc_head (id),
                line_no number(5) not null,
                qty     number(12,3),
                total   number generated always as (qty * 2) virtual,
                primary key (head_id, line_no)
             )",
            "create view v_disc_line as select head_id, qty from t_disc_line",
        ],
    );
    let db = adapter(&s);
    let owner = schema(&s);

    let tables = db.list_tables(Some(&owner)).await.unwrap();
    let find = |name: &str| tables.iter().find(|t| t.name == name).map(|t| t.kind);
    assert_eq!(find("t_disc_head"), Some(TableKind::Table));
    assert_eq!(find("v_disc_line"), Some(TableKind::View));
    assert!(tables.iter().all(|t| t.schema == owner));

    let everything = db.list_tables(None).await.unwrap();
    assert!(everything.iter().any(|t| t.name == "t_disc_line"));
    assert!(
        everything
            .iter()
            .all(|t| t.schema != "sys" && t.schema != "system")
    );

    let head = db
        .describe_table(TableRef {
            schema: None,
            name: "t_disc_head",
        })
        .await
        .unwrap();
    assert_eq!(head.schema, owner);
    let id = &head.columns[0];
    assert!(id.primary_key && id.has_default && !id.nullable && !id.generated);
    let code = &head.columns[1];
    assert_eq!(code.data_type, "VARCHAR2(20)");
    assert!(!code.nullable && !code.has_default && !code.primary_key);
    assert!(head.columns[2].has_default);

    let line = db
        .describe_table(TableRef {
            schema: Some(&owner),
            name: "t_disc_line",
        })
        .await
        .unwrap();
    let names: Vec<&str> = line.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["head_id", "line_no", "qty", "total"]);
    assert!(line.columns[0].primary_key && line.columns[1].primary_key);
    let fk = line.columns[0].references.as_ref().unwrap();
    assert_eq!(
        (fk.schema.as_str(), fk.table.as_str(), fk.column.as_str()),
        (owner.as_str(), "t_disc_head", "id")
    );
    assert!(line.columns[3].generated);
    assert_eq!(line.columns[2].data_type, "NUMBER(12,3)");

    // Names come out in lower case, like metadata; Oracle's upper-case spelling works too.
    let upper = db
        .describe_table(TableRef {
            schema: None,
            name: "T_DISC_HEAD",
        })
        .await
        .unwrap();
    assert_eq!(upper.name, "t_disc_head");
    let none = db
        .describe_table(TableRef {
            schema: Some(&owner),
            name: "NO_SUCH_TABLE",
        })
        .await;
    assert!(matches!(none, Err(DatabaseError::NotFound(_))));
}

#[tokio::test]
async fn transactions_hold_a_connection_and_give_it_back() {
    let Some(mut s) = settings() else { return };
    s.max_connections = 1;
    s.acquire_timeout = Duration::from_millis(300);
    let db = adapter(&s);

    let mut tx = db.begin(TransactionOptions::default()).await.unwrap();
    let one = tx
        .query(QueryRequest::new("select 1 n from dual", vec![]))
        .await
        .unwrap();
    assert_eq!(one.rows, vec![vec![Value::Decimal(Decimal::from(1))]]);
    // The only connection is taken: other callers time out instead of waiting forever.
    let busy = db
        .query(QueryRequest::new("select 1 from dual", vec![]))
        .await;
    assert!(
        matches!(busy, Err(DatabaseError::Unavailable(_))),
        "{busy:?}"
    );
    drop(tx);

    // Dropping the transaction returned the connection.
    tokio::time::sleep(Duration::from_millis(100)).await;
    db.query(QueryRequest::new("select 1 from dual", vec![]))
        .await
        .unwrap();
    let tx = db.begin(TransactionOptions::default()).await.unwrap();
    tx.rollback().await.unwrap();
    db.query(QueryRequest::new("select 1 from dual", vec![]))
        .await
        .unwrap();
}

#[tokio::test]
async fn slow_statements_time_out_and_the_pool_recovers() {
    let Some(mut s) = settings() else { return };
    s.statement_timeout = Duration::from_millis(500);
    let db = adapter(&s);
    let slow = QueryRequest::new(
        "select count(*) from all_objects a, all_objects b, all_objects c",
        vec![],
    );
    let result = db.query(slow).await;
    assert!(matches!(result, Err(DatabaseError::Timeout)), "{result:?}");
    db.query(QueryRequest::new("select 1 from dual", vec![]))
        .await
        .unwrap();
}

#[tokio::test]
async fn columns_of_unsupported_types_are_named_in_the_error() {
    let Some(s) = settings() else { return };
    let db = adapter(&s);
    let result = db
        .query(QueryRequest::new(
            "select numtodsinterval(1, 'DAY') as span from dual",
            vec![],
        ))
        .await;
    assert!(
        matches!(result, Err(DatabaseError::Query(ref m)) if m.contains("SPAN")),
        "{result:?}"
    );
}

#[tokio::test]
async fn wrong_credentials_do_not_leak_the_password() {
    let Some(mut s) = settings() else { return };
    s.password = "not-the-password-xyz".into();
    let err = adapter(&s).health_check().await.unwrap_err();
    assert!(matches!(err, DatabaseError::Unavailable(_)), "{err:?}");
    assert!(!err.to_string().contains("not-the-password-xyz"));
}

#[tokio::test]
async fn an_unreachable_server_is_unavailable() {
    let mut s = OracleSettings::new("127.0.0.1:1/NOPE", "u", "p");
    s.connect_timeout = Duration::from_secs(2);
    let err = OracleAdapter::new(s)
        .unwrap()
        .health_check()
        .await
        .unwrap_err();
    assert!(matches!(err, DatabaseError::Unavailable(_)), "{err:?}");
}
