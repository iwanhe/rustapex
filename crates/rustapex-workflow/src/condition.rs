//! Route conditions on the instance payload (E09-006 routing, evaluated by the engine).
//!
//! The payload is the subject row as JSON ([`rustapex_db::Value::to_json`]): numbers of
//! `numeric` columns and dates arrive as strings, so comparisons go through
//! [`rustapex_metadata::Comparable`] (decimal numbers and `YYYY-MM-DD` dates).
//!
//! - `is_null` / `is_not_null` test for SQL null (a missing column counts as null).
//! - `equals` / `not_equals` compare numbers and dates by value, booleans as booleans and
//!   everything else as text. Null equals nothing, so `not_equals` holds for null.
//! - `greater_than` / `less_than` hold only when both sides are numbers or both are dates.

use rustapex_metadata::Comparable;
use rustapex_metadata::model::{ConditionOperator, WorkflowCondition, WorkflowNext};
use serde_json::{Map, Value};

/// Whether `condition` holds for `payload`.
#[must_use]
pub fn holds(condition: &WorkflowCondition, payload: &Map<String, Value>) -> bool {
    let actual = payload.get(&condition.column).unwrap_or(&Value::Null);
    let expected = condition.value.as_ref().unwrap_or(&Value::Null);
    match condition.operator {
        ConditionOperator::IsNull => actual.is_null(),
        ConditionOperator::IsNotNull => !actual.is_null(),
        ConditionOperator::Equals => equal(actual, expected),
        ConditionOperator::NotEquals => !equal(actual, expected),
        ConditionOperator::GreaterThan => {
            compare(actual, expected) == Some(std::cmp::Ordering::Greater)
        }
        ConditionOperator::LessThan => compare(actual, expected) == Some(std::cmp::Ordering::Less),
    }
}

/// The step a decision leads to: the first route whose condition holds. Publish guarantees the
/// last route has no condition, so this only returns `None` for an invalid definition.
#[must_use]
pub fn next_step<'a>(next: &'a WorkflowNext, payload: &Map<String, Value>) -> Option<&'a str> {
    next.routes()
        .into_iter()
        .find(|(when, _)| when.is_none_or(|c| holds(c, payload)))
        .map(|(_, step)| step)
}

fn compare(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    let (a, b) = (Comparable::from_json(a)?, Comparable::from_json(b)?);
    a.same_kind(&b).then(|| a.cmp(&b))
}

fn equal(a: &Value, b: &Value) -> bool {
    if a.is_null() || b.is_null() {
        return false;
    }
    if let Some(order) = compare(a, b) {
        return order == std::cmp::Ordering::Equal;
    }
    match (a, b) {
        (Value::Bool(x), Value::Bool(y)) => x == y,
        _ => text(a) == text(b),
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;

    fn cond(column: &str, operator: &str, value: Option<Value>) -> WorkflowCondition {
        serde_json::from_value(json!({ "column": column, "operator": operator, "value": value }))
            .unwrap()
    }

    fn row(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn numbers_and_dates_compare_by_value() {
        // `numeric` columns arrive as strings.
        let r = row(json!({ "amount": "50000000.00", "due": "2026-12-31", "qty": 3 }));
        assert!(!holds(
            &cond("amount", "greater_than", Some(json!(50_000_000))),
            &r
        ));
        assert!(holds(
            &cond("amount", "greater_than", Some(json!(49_999_999.99))),
            &r
        ));
        assert!(holds(
            &cond("amount", "equals", Some(json!(50_000_000))),
            &r
        ));
        assert!(holds(&cond("qty", "less_than", Some(json!("3.5"))), &r));
        assert!(holds(
            &cond("due", "greater_than", Some(json!("2026-12-30"))),
            &r
        ));
        // A number is never greater or less than a date.
        assert!(!holds(&cond("due", "greater_than", Some(json!(1))), &r));
        assert!(!holds(&cond("due", "less_than", Some(json!(1))), &r));
    }

    #[test]
    fn text_booleans_and_nulls() {
        let r = row(json!({ "dept": "FIN", "urgent": true, "note": null }));
        assert!(holds(&cond("dept", "equals", Some(json!("FIN"))), &r));
        assert!(!holds(&cond("dept", "equals", Some(json!("fin"))), &r));
        assert!(holds(&cond("urgent", "equals", Some(json!(true))), &r));
        assert!(holds(&cond("note", "is_null", None), &r));
        assert!(holds(&cond("missing", "is_null", None), &r));
        assert!(holds(&cond("dept", "is_not_null", None), &r));
        assert!(!holds(&cond("note", "equals", Some(json!(""))), &r));
        assert!(holds(&cond("note", "not_equals", Some(json!("x"))), &r));
        assert!(!holds(&cond("note", "greater_than", Some(json!(0))), &r));
    }

    #[test]
    fn first_matching_route_wins() {
        let next: WorkflowNext = serde_json::from_value(json!([
            { "when": { "column": "amount", "operator": "greater_than", "value": 1000 }, "next": "big" },
            { "when": { "column": "amount", "operator": "greater_than", "value": 100 }, "next": "medium" },
            { "next": "small" }
        ]))
        .unwrap();
        assert_eq!(
            next_step(&next, &row(json!({ "amount": "5000" }))),
            Some("big")
        );
        assert_eq!(
            next_step(&next, &row(json!({ "amount": 500 }))),
            Some("medium")
        );
        assert_eq!(
            next_step(&next, &row(json!({ "amount": null }))),
            Some("small")
        );
        let plain: WorkflowNext = serde_json::from_value(json!("done")).unwrap();
        assert_eq!(next_step(&plain, &Map::new()), Some("done"));
    }
}
