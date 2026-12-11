//! Typed values exchanged with datasources — as bind parameters and as result cells.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime, PrimitiveDateTime};

/// Logical type of a value, independent of any database dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueType {
    Bool,
    Int,
    Float,
    Decimal,
    Text,
    Date,
    Timestamp,
    TimestampTz,
    Uuid,
    Json,
}

/// A single typed value.
///
/// Values are always sent to the database as bound parameters — never spliced into SQL text
/// (ADR-0008). `Null` is sent untyped so the database infers its type from context (an
/// `insert` into a numeric column, `col = $1`, …).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    /// Exact decimal (money, quantities). Serialised as a string to avoid float rounding.
    Decimal(#[serde(with = "rust_decimal::serde::str")] Decimal),
    Text(String),
    Date(Date),
    /// Timestamp without time zone.
    Timestamp(PrimitiveDateTime),
    #[serde(with = "time::serde::rfc3339")]
    TimestampTz(OffsetDateTime),
    Uuid(uuid::Uuid),
    Json(serde_json::Value),
}

impl Value {
    /// The value's logical type; `None` for `Null`.
    #[must_use]
    pub fn value_type(&self) -> Option<ValueType> {
        Some(match self {
            Self::Null => return None,
            Self::Bool(_) => ValueType::Bool,
            Self::Int(_) => ValueType::Int,
            Self::Float(_) => ValueType::Float,
            Self::Decimal(_) => ValueType::Decimal,
            Self::Text(_) => ValueType::Text,
            Self::Date(_) => ValueType::Date,
            Self::Timestamp(_) => ValueType::Timestamp,
            Self::TimestampTz(_) => ValueType::TimestampTz,
            Self::Uuid(_) => ValueType::Uuid,
            Self::Json(_) => ValueType::Json,
        })
    }

    #[must_use]
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// Plain JSON for display and audit: numbers stay numbers, decimals and dates become
    /// strings (decimals keep every digit), `Null` becomes `null`.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::Value as J;
        match self {
            Self::Null => J::Null,
            Self::Bool(v) => J::Bool(*v),
            Self::Int(v) => J::from(*v),
            Self::Float(v) => serde_json::Number::from_f64(*v).map_or(J::Null, J::Number),
            Self::Decimal(v) => J::String(v.to_string()),
            Self::Text(v) => J::String(v.clone()),
            Self::Date(v) => J::String(v.to_string()),
            Self::Timestamp(v) => J::String(
                v.format(&time::format_description::well_known::Iso8601::DATE_TIME)
                    .unwrap_or_else(|_| v.to_string()),
            ),
            Self::TimestampTz(v) => J::String(
                v.format(&time::format_description::well_known::Rfc3339)
                    .unwrap_or_else(|_| v.to_string()),
            ),
            Self::Uuid(v) => J::String(v.to_string()),
            Self::Json(v) => v.clone(),
        }
    }
}

macro_rules! from_impl {
    ($($t:ty => $variant:ident),* $(,)?) => {
        $(impl From<$t> for Value {
            fn from(v: $t) -> Self {
                Self::$variant(v.into())
            }
        })*
    };
}

from_impl!(
    bool => Bool,
    i32 => Int,
    i64 => Int,
    f64 => Float,
    Decimal => Decimal,
    String => Text,
    &str => Text,
    Date => Date,
    PrimitiveDateTime => Timestamp,
    OffsetDateTime => TimestampTz,
    uuid::Uuid => Uuid,
    serde_json::Value => Json,
);

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Self {
        v.map_or(Self::Null, Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_serialises_as_exact_string() {
        let v = Value::Decimal("12345678901234567890.12".parse().unwrap());
        let json = serde_json::to_string(&v).unwrap();
        assert_eq!(
            json,
            r#"{"type":"decimal","value":"12345678901234567890.12"}"#
        );
        assert_eq!(serde_json::from_str::<Value>(&json).unwrap(), v);
    }

    #[test]
    fn plain_json_keeps_decimals_exact() {
        let d: Decimal = "10000000.50".parse().unwrap();
        assert_eq!(
            Value::Decimal(d).to_json(),
            serde_json::json!("10000000.50")
        );
        assert_eq!(Value::Int(7).to_json(), serde_json::json!(7));
        assert_eq!(Value::Null.to_json(), serde_json::Value::Null);
        let date = time::macros::date!(2026 - 12 - 08);
        assert_eq!(Value::Date(date).to_json(), serde_json::json!("2026-12-08"));
    }

    #[test]
    fn options_map_to_null() {
        assert_eq!(Value::from(None::<i64>), Value::Null);
        assert_eq!(Value::from(Some("x")), Value::Text("x".into()));
        assert_eq!(Value::Null.value_type(), None);
        assert_eq!(Value::from(5_i32).value_type(), Some(ValueType::Int));
    }
}
