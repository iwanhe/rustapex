//! Statement execution on one connection.

use oracledb::{Connection, ToDbValue};
use rustapex_db::{
    DatabaseError, DescribedColumn, HealthStatus, QueryDescription, QueryRequest, QueryResult,
    ResultColumn, from_oracle_name,
};

use crate::codec::{self, Kind, map_error};

/// Oracle cannot describe the type of a bind variable. Parameters are described as
/// `VARCHAR2`, the way Oracle APEX binds page items, and Oracle converts them where needed.
pub(crate) const PARAM_TYPE: &str = "VARCHAR2";

fn not_a_query() -> DatabaseError {
    DatabaseError::InvalidRequest("only queries can run on an Oracle datasource".to_owned())
}

pub(crate) fn health(conn: &Connection) -> Result<HealthStatus, DatabaseError> {
    conn.ping().map_err(|e| map_error(&e))?;
    let version = conn.version().map_err(|e| map_error(&e))?;
    let service = conn.service_name().map_err(|e| map_error(&e))?;
    Ok(HealthStatus {
        adapter: "oracle",
        server_version: version.to_string(),
        database: service.to_owned(),
    })
}

pub(crate) fn query(
    conn: &Connection,
    request: &QueryRequest,
) -> Result<QueryResult, DatabaseError> {
    let binds = codec::binds(&request.params, codec::native_bool(conn))?;
    let refs: Vec<&dyn ToDbValue> = binds.iter().map(AsRef::as_ref).collect();

    let mut builder = conn.statement(&request.sql).map_err(|e| map_error(&e))?;
    if let Some(max) = request.max_rows {
        // Fetch just past the limit to know whether rows were cut off.
        let size = u32::try_from(max.saturating_add(1).clamp(1, 1000)).unwrap_or(1000);
        builder = builder.fetch_array_size(size).prefetch_rows(size);
    }
    let statement = builder.build().map_err(|e| map_error(&e))?;
    // ADR-0008: `sql` carries placeholders only, and the adapter runs nothing but queries.
    if !statement.is_query() {
        return Err(not_a_query());
    }
    let cursor = statement.query(&refs).map_err(|e| map_error(&e))?;

    let metas = cursor.columns().to_vec();
    let kinds: Vec<Kind> = metas.iter().map(Kind::of).collect();
    let columns = metas
        .iter()
        .zip(&kinds)
        .map(|(m, k)| ResultColumn {
            name: from_oracle_name(m.name()),
            value_type: k.value_type(),
            db_type: m.data_type(),
        })
        .collect();

    let mut rows = Vec::new();
    let mut truncated = false;
    for row in cursor {
        if request.max_rows.is_some_and(|max| rows.len() >= max) {
            truncated = true;
            break;
        }
        let row = row.map_err(|e| map_error(&e))?;
        let cells = metas
            .iter()
            .zip(&kinds)
            .enumerate()
            .map(|(i, (m, k))| codec::decode(&row, i, *k, m))
            .collect::<Result<Vec<_>, _>>()?;
        rows.push(cells);
    }
    Ok(QueryResult {
        columns,
        rows,
        truncated,
    })
}

/// Has the database parse `sql` without running it.
pub(crate) fn describe(conn: &Connection, sql: &str) -> Result<QueryDescription, DatabaseError> {
    let mut statement = conn
        .statement(sql)
        .and_then(|b| b.build())
        .map_err(|e| map_error(&e))?;
    // Parsing a DDL statement would run it: only queries are described.
    if !statement.is_query() {
        return Err(not_a_query());
    }
    statement.ensure_fully_parsed().map_err(|e| map_error(&e))?;
    let columns = statement
        .out_metadata()
        .iter()
        .map(|m| DescribedColumn {
            name: from_oracle_name(m.name()),
            data_type: m.data_type(),
        })
        .collect();
    let params = vec![PARAM_TYPE.to_owned(); statement.bind_names().len()];
    Ok(QueryDescription { columns, params })
}
