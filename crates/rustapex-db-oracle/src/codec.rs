//! Conversions between RustAPEX [`Value`]s and the driver, and error mapping.
//!
//! | Oracle | RustAPEX |
//! | --- | --- |
//! | `NUMBER(p)` with p ≤ 18, `BINARY_INTEGER` | `int` |
//! | other `NUMBER`, `FLOAT` | `decimal` (a value beyond 28 digits comes back as text) |
//! | `BINARY_FLOAT`, `BINARY_DOUBLE` | `float` |
//! | `VARCHAR2`, `NVARCHAR2`, `CHAR`, `NCHAR`, `CLOB`, `NCLOB`, `LONG`, `ROWID` | `text` |
//! | `DATE`, `TIMESTAMP` | `timestamp` (an Oracle `DATE` carries a time of day) |
//! | `TIMESTAMP WITH [LOCAL] TIME ZONE` | `timestamp_tz` (in UTC) |
//! | `BOOLEAN` (23ai) | `bool` |
//! | `RAW` | hexadecimal text, no logical type |

use std::str::FromStr as _;

use oracledb::{Connection, ErrorKind, Metadata, OracleNumber, OracleTimestamp, Row, ToDbValue};
use rust_decimal::Decimal;
use rustapex_db::{ConstraintKind, DatabaseError, Value, ValueType};
use time::{Date, Month, PrimitiveDateTime, Time, UtcOffset};

/// How a result column is decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Int,
    Decimal,
    Float,
    Text,
    Bool,
    Timestamp,
    TimestampTz,
    Raw,
    Unsupported,
}

impl Kind {
    pub(crate) fn of(meta: &Metadata) -> Self {
        match meta.db_type().name() {
            "DB_TYPE_NUMBER" if meta.scale() == 0 && (1..=18).contains(&meta.precision()) => {
                Self::Int
            }
            "DB_TYPE_BINARY_INTEGER" => Self::Int,
            "DB_TYPE_NUMBER" => Self::Decimal,
            "DB_TYPE_BINARY_FLOAT" | "DB_TYPE_BINARY_DOUBLE" => Self::Float,
            "DB_TYPE_VARCHAR"
            | "DB_TYPE_NVARCHAR"
            | "DB_TYPE_CHAR"
            | "DB_TYPE_NCHAR"
            | "DB_TYPE_LONG"
            | "DB_TYPE_LONG_NVARCHAR"
            | "DB_TYPE_CLOB"
            | "DB_TYPE_NCLOB"
            | "DB_TYPE_ROWID"
            | "DB_TYPE_UROWID" => Self::Text,
            "DB_TYPE_BOOLEAN" => Self::Bool,
            "DB_TYPE_DATE" | "DB_TYPE_TIMESTAMP" => Self::Timestamp,
            "DB_TYPE_TIMESTAMP_TZ" | "DB_TYPE_TIMESTAMP_LTZ" => Self::TimestampTz,
            "DB_TYPE_RAW" | "DB_TYPE_LONG_RAW" => Self::Raw,
            _ => Self::Unsupported,
        }
    }

    pub(crate) fn value_type(self) -> Option<ValueType> {
        Some(match self {
            Self::Int => ValueType::Int,
            Self::Decimal => ValueType::Decimal,
            Self::Float => ValueType::Float,
            Self::Text => ValueType::Text,
            Self::Bool => ValueType::Bool,
            Self::Timestamp => ValueType::Timestamp,
            Self::TimestampTz => ValueType::TimestampTz,
            Self::Raw | Self::Unsupported => return None,
        })
    }
}

/// Reads cell `index` of `row`.
pub(crate) fn decode(
    row: &Row,
    index: usize,
    kind: Kind,
    meta: &Metadata,
) -> Result<Value, DatabaseError> {
    let conv = |e: oracledb::Error| {
        DatabaseError::Query(format!("cannot read column {}: {e}", meta.name()))
    };
    Ok(match kind {
        Kind::Int => row
            .get::<Option<i64>>(index)
            .map_err(conv)?
            .map_or(Value::Null, Value::Int),
        Kind::Decimal => match row.get::<Option<OracleNumber>>(index).map_err(conv)? {
            None => Value::Null,
            Some(n) => {
                let text = n.to_string();
                Decimal::from_str(&text)
                    .or_else(|_| Decimal::from_scientific(&text))
                    .map_or(Value::Text(text), Value::Decimal)
            }
        },
        Kind::Float => row
            .get::<Option<f64>>(index)
            .map_err(conv)?
            .map_or(Value::Null, Value::Float),
        Kind::Text => row
            .get::<Option<String>>(index)
            .map_err(conv)?
            .map_or(Value::Null, Value::Text),
        Kind::Bool => row
            .get::<Option<bool>>(index)
            .map_err(conv)?
            .map_or(Value::Null, Value::Bool),
        Kind::Timestamp => match row.get::<Option<OracleTimestamp>>(index).map_err(conv)? {
            None => Value::Null,
            Some(ts) => Value::Timestamp(to_primitive(&ts)?),
        },
        Kind::TimestampTz => match row.get::<Option<OracleTimestamp>>(index).map_err(conv)? {
            None => Value::Null,
            // The driver hands time-zone values over in UTC.
            Some(ts) => Value::TimestampTz(to_primitive(&ts)?.assume_utc()),
        },
        Kind::Raw => match row.get::<Option<Vec<u8>>>(index).map_err(conv)? {
            None => Value::Null,
            Some(bytes) => Value::Text(bytes.iter().map(|b| format!("{b:02X}")).collect()),
        },
        Kind::Unsupported => {
            return Err(DatabaseError::Query(format!(
                "column {} has type {}, which RustAPEX cannot read from Oracle yet",
                meta.name(),
                meta.data_type()
            )));
        }
    })
}

fn to_primitive(ts: &OracleTimestamp) -> Result<PrimitiveDateTime, DatabaseError> {
    let bad = || DatabaseError::Query("timestamp out of range".to_owned());
    let month = Month::try_from(ts.month()).map_err(|_| bad())?;
    let date =
        Date::from_calendar_date(i32::from(ts.year()), month, ts.day()).map_err(|_| bad())?;
    let time = Time::from_hms_nano(ts.hour(), ts.minute(), ts.second(), ts.nanoseconds())
        .map_err(|_| bad())?;
    Ok(PrimitiveDateTime::new(date, time))
}

/// Builds the driver's bind values. A `Null` is bound as a `VARCHAR2` null, which Oracle
/// converts to the column's type. `bool` is bound natively from 23ai on, as 1/0 before.
pub(crate) fn binds(
    params: &[Value],
    native_bool: bool,
) -> Result<Vec<Box<dyn ToDbValue>>, DatabaseError> {
    params
        .iter()
        .enumerate()
        .map(|(i, value)| {
            bind(value, native_bool).map_err(|e| match e {
                DatabaseError::InvalidRequest(m) => {
                    DatabaseError::InvalidRequest(format!("parameter {}: {m}", i + 1))
                }
                other => other,
            })
        })
        .collect()
}

fn bind(value: &Value, native_bool: bool) -> Result<Box<dyn ToDbValue>, DatabaseError> {
    let out_of_range = || DatabaseError::InvalidRequest("date outside Oracle's range".to_owned());
    Ok(match value {
        Value::Null => Box::new(oracledb::DB_TYPE_VARCHAR),
        Value::Bool(b) if native_bool => Box::new(*b),
        Value::Bool(b) => Box::new(i64::from(*b)),
        Value::Int(n) => Box::new(*n),
        Value::Float(f) => Box::new(*f),
        Value::Decimal(d) => Box::new(
            OracleNumber::from_str(&d.to_string())
                .map_err(|_| DatabaseError::InvalidRequest("decimal out of range".to_owned()))?,
        ),
        Value::Text(s) => Box::new(s.clone()),
        Value::Date(d) => Box::new(
            OracleTimestamp::new_date(
                i16::try_from(d.year()).map_err(|_| out_of_range())?,
                u8::from(d.month()),
                d.day(),
            )
            .map_err(|_| out_of_range())?,
        ),
        Value::Timestamp(ts) => Box::new(timestamp(*ts, false).ok_or_else(out_of_range)?),
        Value::TimestampTz(ts) => {
            let utc = ts.to_offset(UtcOffset::UTC);
            Box::new(
                timestamp(PrimitiveDateTime::new(utc.date(), utc.time()), true)
                    .ok_or_else(out_of_range)?,
            )
        }
        // Oracle has no UUID type; it is stored as text (or RAW(16), converted by the database).
        Value::Uuid(u) => Box::new(u.hyphenated().to_string()),
        Value::Json(j) => Box::new(j.to_string()),
    })
}

fn timestamp(ts: PrimitiveDateTime, utc: bool) -> Option<OracleTimestamp> {
    let year = i16::try_from(ts.year()).ok()?;
    let make = if utc {
        OracleTimestamp::new_utc_timestamp
    } else {
        OracleTimestamp::new_timestamp
    };
    make(
        year,
        u8::from(ts.month()),
        ts.day(),
        ts.hour(),
        ts.minute(),
        ts.second(),
        ts.nanosecond(),
    )
    .ok()
}

/// Whether the server binds `BOOLEAN` natively (Oracle Database 23ai and later).
pub(crate) fn native_bool(conn: &Connection) -> bool {
    conn.version().is_ok_and(|v| v.0 >= 23)
}

/// Maps a driver error. Messages never contain the password or bound values: Oracle error
/// texts name objects and limits, not data.
pub(crate) fn map_error(error: &oracledb::Error) -> DatabaseError {
    match error.kind() {
        ErrorKind::DbError(db) => {
            let message = db.message().to_owned();
            match db.code() {
                1 => constraint(ConstraintKind::Unique, &message),
                2291 | 2292 => constraint(ConstraintKind::ForeignKey, &message),
                1400 | 1407 => constraint(ConstraintKind::NotNull, &message),
                2290 => constraint(ConstraintKind::Check, &message),
                1013 => DatabaseError::Timeout,
                1017 | 28000 | 28001 => DatabaseError::Unavailable(
                    "invalid user name or password, or the account is locked".to_owned(),
                ),
                942 | 4043 => DatabaseError::Query(message),
                3113 | 3114 | 3135 | 12170 | 12505 | 12514 | 12541 => {
                    DatabaseError::Unavailable(message)
                }
                _ => DatabaseError::Query(message),
            }
        }
        ErrorKind::CallTimeoutExceeded => DatabaseError::Timeout,
        ErrorKind::DeadConnection
        | ErrorKind::NotConnected
        | ErrorKind::ListenerRefusedConnection(..)
        | ErrorKind::StreamOperation
        | ErrorKind::TlsOperation
        | ErrorKind::InvalidServiceName(..)
        | ErrorKind::InvalidSid(..)
        | ErrorKind::UnexpectedRefuse(..) => DatabaseError::Unavailable(error.to_string()),
        ErrorKind::WrongNumPositionalBinds(..) | ErrorKind::MissingBindValue(..) => {
            DatabaseError::InvalidRequest(error.to_string())
        }
        _ => DatabaseError::Other(error.to_string()),
    }
}

/// The constraint name between the parentheses of an ORA- message, without its schema.
fn constraint(kind: ConstraintKind, message: &str) -> DatabaseError {
    let name = message
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(inside, _)| {
            inside
                .rsplit('.')
                .next()
                .unwrap_or(inside)
                .trim_matches('"')
                .to_owned()
        })
        .filter(|n| !n.is_empty());
    DatabaseError::Constraint {
        kind,
        constraint: name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::OffsetDateTime;

    #[test]
    fn constraint_name_is_taken_from_the_message() {
        let e = constraint(
            ConstraintKind::Unique,
            "ORA-00001: unique constraint (HR.EMP_EMAIL_UK) violated on table HR.EMPLOYEES",
        );
        assert!(matches!(
            e,
            DatabaseError::Constraint { kind: ConstraintKind::Unique, constraint: Some(ref n) } if n == "EMP_EMAIL_UK"
        ));
        let e = constraint(
            ConstraintKind::Check,
            "ORA-02290: check constraint violated",
        );
        assert!(matches!(
            e,
            DatabaseError::Constraint {
                constraint: None,
                ..
            }
        ));
    }

    #[test]
    fn values_bind_and_out_of_range_dates_are_refused() {
        let ts = PrimitiveDateTime::new(
            Date::from_calendar_date(2026, Month::December, 31).unwrap(),
            Time::from_hms(10, 0, 0).unwrap(),
        );
        let params = vec![
            Value::Null,
            Value::Bool(true),
            Value::Int(7),
            Value::Float(1.5),
            Value::Decimal(Decimal::new(1234, 2)),
            Value::Text("x".into()),
            Value::Date(ts.date()),
            Value::Timestamp(ts),
            Value::TimestampTz(OffsetDateTime::now_utc()),
        ];
        assert_eq!(binds(&params, true).unwrap().len(), params.len());
        assert_eq!(binds(&params, false).unwrap().len(), params.len());

        let far = Date::from_calendar_date(-5000, Month::January, 1).unwrap();
        let err = binds(&[Value::Int(1), Value::Date(far)], true)
            .err()
            .unwrap();
        assert!(err.to_string().contains("parameter 2"), "{err}");
    }
}
