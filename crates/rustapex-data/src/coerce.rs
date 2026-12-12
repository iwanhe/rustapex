//! Turns user input (URL parameters, JSON form values) into typed [`Value`]s using the
//! column's catalogue type, so binds always carry the right type.

use rust_decimal::Decimal;
use rustapex_db::Value;
use time::format_description::well_known::{Iso8601, Rfc3339};
use time::macros::format_description;
use time::{Date, OffsetDateTime, PrimitiveDateTime};

use crate::DataError;

/// Whether values can be coerced for a column or parameter of this type (the types
/// [`coerce_str`] understands).
#[must_use]
pub fn supported_type(data_type: &str) -> bool {
    matches!(
        data_type,
        "smallint"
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
    Ok(match data_type {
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
        data_type,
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
