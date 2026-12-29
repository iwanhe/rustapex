//! Statement execution shared by pooled calls and transactions.

use async_trait::async_trait;
use futures_util::TryStreamExt as _;
use rustapex_db::{
    DatabaseError, DatabaseTransaction, DescribedColumn, ExecuteResult, QueryDescription,
    QueryRequest, QueryResult,
};
use sqlx::Column as _;
use sqlx::Either;
use sqlx::postgres::PgConnection;
use sqlx::{AssertSqlSafe, Executor as _, Postgres, Row as _, SqlSafeStr as _, Statement as _};

use crate::codec;

/// Runs a row-returning statement on one connection.
pub(crate) async fn query_on(
    conn: &mut PgConnection,
    request: QueryRequest,
) -> Result<QueryResult, DatabaseError> {
    let QueryRequest {
        sql,
        params,
        max_rows,
    } = request;
    // ADR-0008: `sql` carries placeholders only; every value is bound by `bind_all`.
    let sql = AssertSqlSafe(sql).into_sql_str();

    let mut columns = None;
    let mut rows = Vec::new();
    let mut truncated = false;
    {
        let mut stream = codec::bind_all(sqlx::query(sql.clone()), params).fetch(&mut *conn);
        while let Some(row) = stream.try_next().await.map_err(codec::map_error)? {
            if max_rows.is_some_and(|max| rows.len() >= max) {
                truncated = true;
                break;
            }
            let cols = columns.get_or_insert_with(|| {
                row.columns()
                    .iter()
                    .map(codec::result_column)
                    .collect::<Vec<_>>()
            });
            rows.push(codec::decode_row(&row, cols)?);
        }
    }

    let columns = match columns {
        Some(c) => c,
        // No rows: describe the statement so callers still get the column list.
        None => conn
            .prepare(sql)
            .await
            .map_err(codec::map_error)?
            .columns()
            .iter()
            .map(codec::result_column)
            .collect(),
    };
    Ok(QueryResult {
        columns,
        rows,
        truncated,
    })
}

/// Prepares a statement (never runs it) and reads its columns and parameter types.
pub(crate) async fn describe_on(
    conn: &mut PgConnection,
    sql: &str,
) -> Result<QueryDescription, DatabaseError> {
    // ADR-0008: the statement carries placeholders only; preparing it binds nothing.
    let statement = conn
        .prepare(AssertSqlSafe(sql.to_owned()).into_sql_str())
        .await
        .map_err(codec::map_error)?;
    let columns = statement
        .columns()
        .iter()
        .map(|c| DescribedColumn {
            name: c.name().to_owned(),
            data_type: codec::catalog_type(c.type_info()),
        })
        .collect();
    let params = match statement.parameters() {
        Some(Either::Left(types)) => types.iter().map(codec::catalog_type).collect(),
        Some(Either::Right(n)) => vec!["unknown".to_owned(); n],
        None => Vec::new(),
    };
    Ok(QueryDescription { columns, params })
}

/// Runs a data-changing statement on one connection.
pub(crate) async fn execute_on(
    conn: &mut PgConnection,
    request: QueryRequest,
) -> Result<ExecuteResult, DatabaseError> {
    let sql = AssertSqlSafe(request.sql).into_sql_str();
    let done = codec::bind_all(sqlx::query(sql), request.params)
        .execute(&mut *conn)
        .await
        .map_err(codec::map_error)?;
    Ok(ExecuteResult {
        rows_affected: done.rows_affected(),
    })
}

/// A PostgreSQL transaction. sqlx rolls back automatically when it is dropped uncommitted.
#[derive(Debug)]
pub(crate) struct PgTransaction {
    pub(crate) tx: sqlx::Transaction<'static, Postgres>,
}

#[async_trait]
impl DatabaseTransaction for PgTransaction {
    async fn query(&mut self, request: QueryRequest) -> Result<QueryResult, DatabaseError> {
        query_on(&mut self.tx, request).await
    }

    async fn execute(&mut self, request: QueryRequest) -> Result<ExecuteResult, DatabaseError> {
        execute_on(&mut self.tx, request).await
    }

    async fn run_script(&mut self, script: &str) -> Result<(), DatabaseError> {
        // `raw_sql` sends the text as one simple-protocol query: several statements, no binds.
        // The text is a deployment script authored as a whole (ADR-0033), never assembled here.
        sqlx::raw_sql(sqlx::AssertSqlSafe(script.to_owned()))
            .execute(&mut *self.tx)
            .await
            .map(|_| ())
            .map_err(codec::map_error)
    }

    async fn commit(self: Box<Self>) -> Result<(), DatabaseError> {
        self.tx.commit().await.map_err(codec::map_error)
    }

    async fn rollback(self: Box<Self>) -> Result<(), DatabaseError> {
        self.tx.rollback().await.map_err(codec::map_error)
    }
}
