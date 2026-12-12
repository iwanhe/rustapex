//! Mapping between RustAPEX [`Value`]s and PostgreSQL wire values.

use rust_decimal::Decimal;
use rustapex_db::{ConstraintKind, DatabaseError, ResultColumn, Value, ValueType};
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::types::Oid;
use sqlx::postgres::{PgArgumentBuffer, PgArguments, PgColumn, PgRow, PgTypeInfo, Postgres};
use sqlx::query::Query;
use sqlx::{Column, Row, TypeInfo};
use time::{Date, OffsetDateTime, PrimitiveDateTime};

/// A NULL parameter sent with type OID 0 ("unspecified"): PostgreSQL infers the type from the
/// statement, so `insert into t (amount) values ($1)` works for any column type.
struct UntypedNull;

impl sqlx::Type<Postgres> for UntypedNull {
    fn type_info() -> PgTypeInfo {
        PgTypeInfo::with_oid(Oid(0))
    }
}

impl sqlx::Encode<'_, Postgres> for UntypedNull {
    fn encode_by_ref(&self, _buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        Ok(IsNull::Yes)
    }
}

/// Binds every value as a typed parameter. This is the only way values reach the database.
pub(crate) fn bind_all<'q>(
    mut query: Query<'q, Postgres, PgArguments>,
    params: Vec<Value>,
) -> Query<'q, Postgres, PgArguments> {
    for value in params {
        query = match value {
            Value::Null => query.bind(UntypedNull),
            Value::Bool(v) => query.bind(v),
            Value::Int(v) => query.bind(v),
            Value::Float(v) => query.bind(v),
            Value::Decimal(v) => query.bind(v),
            Value::Text(v) => query.bind(v),
            Value::Date(v) => query.bind(v),
            Value::Timestamp(v) => query.bind(v),
            Value::TimestampTz(v) => query.bind(v),
            Value::Uuid(v) => query.bind(v),
            Value::Json(v) => query.bind(v),
        };
    }
    query
}

/// Logical type for a PostgreSQL type name, `None` when not (yet) supported.
pub(crate) fn value_type(db_type: &str) -> Option<ValueType> {
    Some(match db_type {
        "BOOL" => ValueType::Bool,
        "INT2" | "INT4" | "INT8" => ValueType::Int,
        "FLOAT4" | "FLOAT8" => ValueType::Float,
        "NUMERIC" => ValueType::Decimal,
        "TEXT" | "VARCHAR" | "BPCHAR" | "NAME" | "CHAR" => ValueType::Text,
        "DATE" => ValueType::Date,
        "TIMESTAMP" => ValueType::Timestamp,
        "TIMESTAMPTZ" => ValueType::TimestampTz,
        "UUID" => ValueType::Uuid,
        "JSON" | "JSONB" => ValueType::Json,
        _ => return None,
    })
}

/// The catalogue spelling (`information_schema.columns.data_type`) of a prepared statement's
/// column or parameter type, so callers coerce values the same way as for table columns.
pub(crate) fn catalog_type(info: &PgTypeInfo) -> String {
    let name = info.name();
    match name {
        "INT2" => "smallint",
        "INT4" => "integer",
        "INT8" => "bigint",
        "NUMERIC" => "numeric",
        "FLOAT4" => "real",
        "FLOAT8" => "double precision",
        "BOOL" => "boolean",
        "DATE" => "date",
        "TIMESTAMP" => "timestamp without time zone",
        "TIMESTAMPTZ" => "timestamp with time zone",
        "UUID" => "uuid",
        "JSON" => "json",
        "JSONB" => "jsonb",
        "TEXT" => "text",
        "VARCHAR" => "character varying",
        "BPCHAR" | "CHAR" => "character",
        "NAME" => "name",
        other => return other.to_ascii_lowercase(),
    }
    .to_owned()
}

pub(crate) fn result_column(column: &PgColumn) -> ResultColumn {
    let db_type = column.type_info().name().to_owned();
    ResultColumn {
        name: column.name().to_owned(),
        value_type: value_type(&db_type),
        db_type,
    }
}

/// Decodes one row. Unsupported column types are an explicit error rather than silent data loss.
pub(crate) fn decode_row(
    row: &PgRow,
    columns: &[ResultColumn],
) -> Result<Vec<Value>, DatabaseError> {
    columns
        .iter()
        .enumerate()
        .map(|(i, col)| {
            let Some(ty) = col.value_type else {
                return Err(DatabaseError::InvalidRequest(format!(
                    "column `{}` has unsupported type {}; cast it in SQL (for example `::text`)",
                    col.name, col.db_type
                )));
            };
            decode_cell(row, i, ty, &col.db_type).map_err(|e| {
                DatabaseError::Other(format!("cannot decode column `{}`: {e}", col.name))
            })
        })
        .collect()
}

fn decode_cell(row: &PgRow, i: usize, ty: ValueType, db_type: &str) -> Result<Value, sqlx::Error> {
    Ok(match ty {
        ValueType::Bool => row.try_get::<Option<bool>, _>(i)?.into(),
        ValueType::Int => match db_type {
            "INT2" => row.try_get::<Option<i16>, _>(i)?.map(i64::from).into(),
            "INT4" => row.try_get::<Option<i32>, _>(i)?.map(i64::from).into(),
            _ => row.try_get::<Option<i64>, _>(i)?.into(),
        },
        ValueType::Float => match db_type {
            "FLOAT4" => row.try_get::<Option<f32>, _>(i)?.map(f64::from).into(),
            _ => row.try_get::<Option<f64>, _>(i)?.into(),
        },
        ValueType::Decimal => row.try_get::<Option<Decimal>, _>(i)?.into(),
        ValueType::Text => row.try_get::<Option<String>, _>(i)?.into(),
        ValueType::Date => row.try_get::<Option<Date>, _>(i)?.into(),
        ValueType::Timestamp => row.try_get::<Option<PrimitiveDateTime>, _>(i)?.into(),
        ValueType::TimestampTz => row.try_get::<Option<OffsetDateTime>, _>(i)?.into(),
        ValueType::Uuid => row.try_get::<Option<uuid::Uuid>, _>(i)?.into(),
        ValueType::Json => row.try_get::<Option<serde_json::Value>, _>(i)?.into(),
    })
}

/// Maps a driver error to a [`DatabaseError`] without leaking connection details.
pub(crate) fn map_error(error: sqlx::Error) -> DatabaseError {
    match error {
        sqlx::Error::Database(db) => {
            let kind = match db.code().as_deref() {
                Some("23505") => Some(ConstraintKind::Unique),
                Some("23503") => Some(ConstraintKind::ForeignKey),
                Some("23502") => Some(ConstraintKind::NotNull),
                Some("23514") => Some(ConstraintKind::Check),
                _ => None,
            };
            if db.code().as_deref() == Some("57014") {
                return DatabaseError::Timeout; // query_canceled (statement_timeout)
            }
            match kind {
                Some(kind) => DatabaseError::Constraint {
                    kind,
                    constraint: db.constraint().map(str::to_owned),
                },
                None => DatabaseError::Query(db.message().to_owned()),
            }
        }
        sqlx::Error::PoolTimedOut => {
            DatabaseError::Unavailable("timed out acquiring a connection".to_owned())
        }
        sqlx::Error::Io(e) => DatabaseError::Unavailable(format!("i/o error: {}", e.kind())),
        sqlx::Error::Tls(_) => DatabaseError::Unavailable("tls error".to_owned()),
        sqlx::Error::PoolClosed => DatabaseError::Unavailable("connection pool closed".to_owned()),
        other => DatabaseError::Other(other.to_string()),
    }
}
