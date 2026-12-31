//! Turns user input (URL parameters, JSON form values) into typed [`Value`]s using the
//! column's catalogue type, so binds always carry the right type.

use rust_decimal::Decimal;
use rustapex_db::Value;
use time::format_description::well_known::{Iso8601, Rfc3339};
use time::macros::format_description;
use time::{Date, OffsetDateTime, PrimitiveDateTime};

use crate::DataError;

/// The PostgreSQL catalogue name of an Oracle type as the Oracle adapter spells it
/// (`NUMBER(10)`, `VARCHAR2(50)`, `TIMESTAMP(6) WITH TIME ZONE`; ADR-0041), so values are coerced
/// the same way. An Oracle `DATE` holds a time of day and becomes `oracle date`, which takes a
/// date or a timestamp. Other names are returned unchanged.
#[must_use]
pub fn canonical_type(data_type: &str) -> &str {
    let (base, args) = match data_type.split_once('(') {
        Some((base, rest)) => (base, rest.split_once(')').map(|(a, tail)| (a, tail.trim()))),
        None => (data_type, None),
    };
    match (base, args) {
        ("NUMBER", Some((args, _))) => match args.split_once(',') {
            None if args.trim().parse::<u32>().is_ok_and(|p| p <= 18) => "bigint",
            Some((p, sc)) if sc.trim() == "0" && p.trim().parse::<u32>().is_ok_and(|p| p <= 18) => {
                "bigint"
            }
            _ => "numeric",
        },
        ("NUMBER" | "FLOAT" | "INTEGER", _) => "numeric",
        ("BINARY_FLOAT" | "BINARY_DOUBLE", _) => "double precision",
        ("VARCHAR2" | "NVARCHAR2" | "CHAR" | "NCHAR" | "CLOB" | "NCLOB" | "LONG" | "ROWID", _) => {
            "text"
        }
        ("DATE", None) => "oracle date",
        ("TIMESTAMP", Some((_, ""))) => "timestamp without time zone",
        ("TIMESTAMP", Some((_, tail))) if tail.contains("TIME ZONE") => "timestamp with time zone",
        ("TIMESTAMP", None) => "timestamp without time zone",
        ("BOOLEAN", None) => "boolean",
        _ => data_type,
    }
}

/// Whether values can be coerced for a column or parameter of this type (the types
/// [`coerce_str`] understands).
#[must_use]
pub fn supported_type(data_type: &str) -> bool {
    matches!(
        canonical_type(data_type),
        "oracle date"
            | "smallint"
            | "integer"
            | "bigint"
            | "numeric"
            | "decimal"
            | "real"
            | "double precision"
            | "boolean"
            | "date"
            | "timestamp without time zone"
            | "timestamp with time zone"
            | "uuid"
            | "json"
            | "jsonb"
            | "text"
            | "character varying"
            | "character"
            | "name"
            | "citext"
    )
}

/// Coerces a text value for a column of PostgreSQL `information_schema` type `data_type`.
pub fn coerce_str(column: &str, data_type: &str, raw: &str) -> Result<Value, DataError> {
    let bad = |expected: &str| DataError::InvalidValue {
        column: column.to_owned(),
        message: format!("expected {expected}"),
    };
    Ok(match canonical_type(data_type) {
        "smallint" | "integer" | "bigint" => {
            Value::Int(raw.trim().parse().map_err(|_| bad("an integer"))?)
        }
        "numeric" | "decimal" => {
            Value::Decimal(raw.trim().parse::<Decimal>().map_err(|_| bad("a number"))?)
        }
        "real" | "double precision" => {
            Value::Float(raw.trim().parse().map_err(|_| bad("a number"))?)
        }
        "boolean" => Value::Bool(match raw.trim().to_ascii_lowercase().as_str() {
            "true" | "t" | "1" | "yes" | "y" => true,
            "false" | "f" | "0" | "no" | "n" => false,
            _ => return Err(bad("true or false")),
        }),
        "date" => Value::Date(
            Date::parse(raw.trim(), format_description!("[year]-[month]-[day]"))
                .map_err(|_| bad("a date (YYYY-MM-DD)"))?,
        ),
        "oracle date" => {
            let raw = raw.trim();
            match Date::parse(raw, format_description!("[year]-[month]-[day]")) {
                Ok(d) => Value::Timestamp(d.midnight()),
                Err(_) => Value::Timestamp(
                    PrimitiveDateTime::parse(&raw.replacen(' ', "T", 1), &Iso8601::DEFAULT)
                        .map_err(|_| bad("a date (YYYY-MM-DD) or a timestamp"))?,
                ),
            }
        }
        "timestamp without time zone" => {
            let s = raw.trim().replacen(' ', "T", 1);
            Value::Timestamp(
                PrimitiveDateTime::parse(&s, &Iso8601::DEFAULT).map_err(|_| bad("a timestamp"))?,
            )
        }
        "timestamp with time zone" => Value::TimestampTz(
            OffsetDateTime::parse(raw.trim(), &Rfc3339)
                .map_err(|_| bad("an RFC 3339 timestamp"))?,
        ),
        "uuid" => Value::Uuid(raw.trim().parse().map_err(|_| bad("a UUID"))?),
        "json" | "jsonb" => Value::Json(serde_json::from_str(raw).map_err(|_| bad("JSON"))?),
        "text" | "character varying" | "character" | "name" | "citext" => {
            Value::Text(raw.to_owned())
        }
        other => {
            return Err(DataError::InvalidValue {
                column: column.to_owned(),
                message: format!("columns of type `{other}` cannot be written or filtered yet"),
            });
        }
    })
}

/// Coerces a JSON value (e.g. a submitted form field) for a column. `null` and, for
/// non-text columns, the empty string become `Null`.
pub fn coerce_json(
    column: &str,
    data_type: &str,
    value: &serde_json::Value,
) -> Result<Value, DataError> {
    use serde_json::Value as J;
    let is_text = matches!(
        canonical_type(data_type),
        "text" | "character varying" | "character" | "name" | "citext"
    );
    match value {
        J::Null => Ok(Value::Null),
        J::String(s) if s.is_empty() && !is_text => Ok(Value::Null),
        J::String(s) => coerce_str(column, data_type, s),
        J::Bool(b) => coerce_str(column, data_type, if *b { "true" } else { "false" }),
        J::Number(n) => coerce_str(column, data_type, &n.to_string()),
        J::Array(_) | J::Object(_) if matches!(data_type, "json" | "jsonb") => {
            Ok(Value::Json(value.clone()))
        }
        _ => Err(DataError::InvalidValue {
            column: column.to_owned(),
            message: "unexpected JSON value".to_owned(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coerces_by_catalogue_type() {
        assert_eq!(coerce_str("a", "integer", " 42 ").unwrap(), Value::Int(42));
        assert_eq!(
            coerce_str("a", "numeric", "10000000.50").unwrap(),
            Value::Decimal("10000000.50".parse().unwrap())
        );
        assert_eq!(
            coerce_str("a", "boolean", "Yes").unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            coerce_str("a", "date", "2026-12-08").unwrap(),
            Value::Date(time::macros::date!(2026 - 12 - 08))
        );
        assert_eq!(
            coerce_str("a", "timestamp without time zone", "2026-12-08 10:30:00").unwrap(),
            Value::Timestamp(time::macros::datetime!(2026-12-08 10:30:00))
        );
        assert_eq!(
            coerce_str("a", "character varying", "x' or 1=1").unwrap(),
            Value::Text("x' or 1=1".into())
        );
    }

    #[test]
    fn rejects_values_of_the_wrong_shape() {
        for (ty, raw) in [
            ("integer", "1; drop"),
            ("numeric", "abc"),
            ("date", "08/12/2026"),
            ("boolean", "maybe"),
            ("uuid", "nope"),
        ] {
            let err = coerce_str("col", ty, raw).unwrap_err();
            assert!(matches!(err, DataError::InvalidValue { .. }), "{ty} {raw}");
        }
        assert!(coerce_str("col", "inet", "10.0.0.1").is_err());
    }

    #[test]
    fn oracle_types_coerce_like_their_postgres_counterparts() {
        use time::macros::datetime;
        for (ty, canonical) in [
            ("NUMBER(10)", "bigint"),
            ("NUMBER(18,0)", "bigint"),
            ("NUMBER(19)", "numeric"),
            ("NUMBER(12,2)", "numeric"),
            ("NUMBER", "numeric"),
            ("BINARY_DOUBLE", "double precision"),
            ("VARCHAR2(50)", "text"),
            ("VARCHAR2", "text"),
            ("CLOB", "text"),
            ("DATE", "oracle date"),
            ("TIMESTAMP(6)", "timestamp without time zone"),
            ("TIMESTAMP(6) WITH TIME ZONE", "timestamp with time zone"),
            (
                "TIMESTAMP(6) WITH LOCAL TIME ZONE",
                "timestamp with time zone",
            ),
            ("BOOLEAN", "boolean"),
            ("integer", "integer"),
        ] {
            assert_eq!(canonical_type(ty), canonical, "{ty}");
            assert!(supported_type(ty), "{ty}");
        }
        assert!(!supported_type("INTERVAL DAY(2) TO SECOND(6)"));
        assert!(!supported_type("BLOB"));
        assert_eq!(coerce_str("a", "NUMBER(10)", "42").unwrap(), Value::Int(42));
        assert_eq!(
            coerce_str("a", "NUMBER(12,2)", "12.50").unwrap(),
            Value::Decimal("12.50".parse().unwrap())
        );
        assert_eq!(
            coerce_str("a", "DATE", "2026-12-31").unwrap(),
            Value::Timestamp(datetime!(2026-12-31 00:00:00))
        );
        assert_eq!(
            coerce_str("a", "DATE", "2026-12-31 08:30:00").unwrap(),
            Value::Timestamp(datetime!(2026-12-31 08:30:00))
        );
        assert!(coerce_str("a", "DATE", "31-DEC-26").is_err());
        assert!(coerce_str("a", "NUMBER(10)", "1 or 1=1").is_err());
        assert_eq!(
            coerce_json("a", "VARCHAR2(10)", &serde_json::json!("")).unwrap(),
            Value::Text(String::new())
        );
    }

    #[test]
    fn json_empty_string_is_null_except_for_text() {
        assert_eq!(
            coerce_json("a", "integer", &serde_json::json!("")).unwrap(),
            Value::Null
        );
        assert_eq!(
            coerce_json("a", "text", &serde_json::json!("")).unwrap(),
            Value::Text(String::new())
        );
        assert_eq!(
            coerce_json("a", "numeric", &serde_json::json!(12.5)).unwrap(),
            Value::Decimal("12.5".parse().unwrap())
        );
        assert_eq!(
            coerce_json("a", "boolean", &serde_json::json!(true)).unwrap(),
            Value::Bool(true)
        );
        assert!(coerce_json("a", "integer", &serde_json::json!([1])).is_err());
    }
}
