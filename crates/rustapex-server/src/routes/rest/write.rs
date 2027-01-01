//! Writing and process endpoints (E11-007, ADR-0048).
//!
//! ```text
//! POST   /api/v1/rest/{slug}/v{version}/{endpoint}   create a record, or submit / cancel its approval
//! PUT    /api/v1/rest/{slug}/v{version}/{endpoint}   update the record named by the key parameter
//! DELETE /api/v1/rest/{slug}/v{version}/{endpoint}   delete it
//! ```
//!
//! The parameters come from a JSON object body (a `DELETE` may send them as the query string
//! instead); every member must be a declared parameter of the right type. Then, in order, as a
//! form submit: the endpoint's roles, its `validations` and required parameters (`422
//! validation_failed`, nothing written), and the process. A `write` process runs through
//! [`FormAccess`] over the columns it names, so the row policies (reading and writing, E07-015),
//! the transaction and the audit record are a form's. A `workflow` process takes the checks of
//! the workflow buttons.

use std::collections::BTreeMap;

use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use rustapex_data::FormAccess;
use rustapex_data::validate::RuleSet;
use rustapex_metadata::model::{
    Region, RestEndpoint, RestMethod, RestParameter, RestParameterType, RestProcess, RestValue,
    RestWorkflowAction,
};
use serde_json::{Map, Value, json};

use super::{Call, object, utf8_percent_encode};
use crate::error::{ApiError, ApiResult, ItemError};
use crate::security::RequestContext;
use crate::state::AppState;

/// Where the parameters of a call came from.
pub(super) enum Input<'a> {
    Body(&'a HeaderMap, &'a [u8]),
    Query(&'a [(String, String)]),
}

/// Runs the writing endpoint `name` version `version` for `method`.
pub(super) async fn run(
    state: &AppState,
    call: &Call,
    context: Option<Extension<RequestContext>>,
    name: &str,
    version: u32,
    method: RestMethod,
    input: Input<'_>,
) -> ApiResult<Response> {
    let def = &call.record.definition;
    let endpoint = def
        .rest_api
        .as_ref()
        .and_then(|a| {
            a.endpoints
                .iter()
                .find(|e| e.name == name && e.version == version)
        })
        .ok_or_else(|| {
            ApiError::NotFound(format!("endpoint `{name}` version {version} not found"))
        })?;
    if endpoint.method != method {
        return Err(ApiError::MethodNotAllowed(format!(
            "endpoint `{name}` version {version} is called with `{}`",
            endpoint.method.as_str().to_uppercase()
        )));
    }
    if !call.viewer.may(Some(&endpoint.authorization)) {
        return Err(call.viewer.denied("endpoint"));
    }
    let given = match input {
        Input::Body(headers, body) => body_parameters(headers, body)?,
        Input::Query(pairs) => query_parameters(pairs)?,
    };
    let values = parameters(&endpoint.parameters, given)?;
    check(&endpoint.parameters, &endpoint.validations, &values)?;
    let process = endpoint.process.as_ref().ok_or_else(|| {
        ApiError::NotFound(format!("endpoint `{name}` version {version} not found"))
    })?;
    let mut response = match process {
        RestProcess::Write { .. } => {
            write(state, call, context, endpoint, process, &values).await?
        }
        RestProcess::Enqueue { job } => {
            let ctx = context.map(|Extension(c)| c).unwrap_or_default();
            super::super::app_jobs::enqueue(
                state,
                &call.record,
                &call.viewer,
                &call.identity,
                job,
                values,
                &ctx,
            )
            .await?
        }
        RestProcess::Workflow {
            workflow,
            action,
            key,
            comment,
        } => {
            let key = text(&values, key)
                .ok_or_else(|| ApiError::BadRequest(format!("parameter `{key}` is required")))?;
            let comment = comment.as_ref().and_then(|c| text(&values, c));
            let outcome = super::super::workflow::rest_action(
                state,
                &call.record,
                &call.viewer,
                context,
                workflow,
                &key,
                *action == RestWorkflowAction::Submit,
                comment.as_deref(),
            )
            .await?;
            Json(outcome).into_response()
        }
    };
    if endpoint.deprecated {
        response
            .headers_mut()
            .insert("deprecation", HeaderValue::from_static("true"));
    }
    Ok(response)
}

/// A `write` process: create (`post`), update (`put`) or delete (`delete`) one record.
async fn write(
    state: &AppState,
    call: &Call,
    context: Option<Extension<RequestContext>>,
    endpoint: &RestEndpoint,
    process: &RestProcess,
    values: &BTreeMap<String, Value>,
) -> ApiResult<Response> {
    let RestProcess::Write {
        datasource,
        schema,
        table,
        primary_key,
        key,
        values: columns,
    } = process
    else {
        return Err(ApiError::Internal(anyhow::anyhow!("not a write process")));
    };
    let operation = match endpoint.method {
        RestMethod::Post => WriteOperation::Create,
        RestMethod::Put => WriteOperation::Update,
        RestMethod::Delete => WriteOperation::Delete,
        RestMethod::Get => {
            return Err(ApiError::Internal(anyhow::anyhow!(
                "endpoint `{}` has an invalid process",
                endpoint.name
            )));
        }
    };
    let spec = WriteSpec {
        region: format!("rest_{}_v{}", endpoint.name, endpoint.version),
        operation,
        datasource,
        schema: schema.as_deref(),
        table,
        primary_key,
        key: key.as_deref(),
        columns,
    };
    let audit = call.audit(state, context);
    let written = write_record(
        state,
        &call.record.definition,
        &call.viewer,
        &audit,
        &call.identity.username,
        &spec,
        values,
    )
    .await?;
    let status = if operation == WriteOperation::Create {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    let mut response = (
        status,
        Json(json!({ "operation": operation.as_str(), "record": object(&written.record) })),
    )
        .into_response();
    if status == StatusCode::CREATED
        && let Some(key) = written.key
        && let Ok(v) = HeaderValue::from_str(&utf8_percent_encode(&key))
    {
        response.headers_mut().insert("x-record-key", v);
    }
    Ok(response)
}

/// What a `write` process does to one record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::routes) enum WriteOperation {
    Create,
    Update,
    Delete,
}

impl WriteOperation {
    pub(in crate::routes) const fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Update => "update",
            Self::Delete => "delete",
        }
    }
}

/// A `write` process of a writing endpoint or an application job (ADR-0048, ADR-0049).
pub(in crate::routes) struct WriteSpec<'a> {
    /// The id of the form the process runs as (audit, errors).
    pub region: String,
    pub operation: WriteOperation,
    pub datasource: &'a str,
    pub schema: Option<&'a str>,
    pub table: &'a str,
    pub primary_key: &'a str,
    /// The parameter that holds the record's key (`update` and `delete`).
    pub key: Option<&'a str>,
    pub columns: &'a BTreeMap<String, RestValue>,
}

/// The record a `write` process wrote (deleted: as it was), and its key as text.
pub(in crate::routes) struct Written {
    pub record: rustapex_data::Record,
    pub key: Option<String>,
}

/// Runs a `write` process as `viewer`: one record through [`FormAccess`] over the columns it
/// names, so the row policies (reading and writing), the transaction and the audit record are
/// a form's. `username` is what `username: true` writes.
pub(in crate::routes) async fn write_record(
    state: &AppState,
    def: &rustapex_metadata::ApplicationDefinition,
    viewer: &crate::routes::runtime::Viewer,
    audit: &crate::data_audit::PlatformAuditSink,
    username: &str,
    spec: &WriteSpec<'_>,
    values: &BTreeMap<String, Value>,
) -> ApiResult<Written> {
    let ds = def
        .datasources
        .get(spec.datasource)
        .ok_or_else(|| ApiError::NotFound(format!("datasource `{}` not found", spec.datasource)))?;
    let meta = state
        .datasources()
        .describe(ds, spec.schema, spec.table)
        .await
        .map_err(|e| {
            tracing::warn!(process = %spec.region, error = %e, "catalogue lookup failed");
            ApiError::DatasourceUnavailable("the datasource is unavailable".to_owned())
        })?;
    let db = state.datasources().adapter(ds)?;
    // A form over the columns the process writes: one item per column, named like it.
    let items: Vec<Value> = spec
        .columns
        .keys()
        .filter(|c| c.as_str() != spec.primary_key)
        .map(|c| json!({ "name": c, "type": "text", "source": c }))
        .collect();
    let region: Region = serde_json::from_value(json!({
        "id": spec.region,
        "type": "form",
        "source": {
            "datasource": spec.datasource, "schema": spec.schema, "table": spec.table,
            "primary_key": spec.primary_key
        },
        "items": items,
    }))
    .map_err(|e| ApiError::Internal(anyhow::Error::new(e)))?;
    let rules = viewer.row_rules(def, spec.datasource);
    let access = FormAccess::new(db.dialect(), &region, &meta, &rules)?;
    let pk = match spec.key {
        Some(k) => {
            let raw = text(values, k)
                .ok_or_else(|| ApiError::BadRequest(format!("parameter `{k}` is required")))?;
            Some(access.primary_key(&raw)?)
        }
        None => None,
    };
    let record = || -> ApiResult<rustapex_data::Record> {
        let input: Map<String, Value> = spec
            .columns
            .iter()
            .filter(|(c, _)| c.as_str() != spec.primary_key)
            .map(|(c, v)| (c.clone(), column_value(v, values, username)))
            .collect();
        Ok(access.coerce_input(&input)?)
    };
    let stored = match (spec.operation, pk) {
        (WriteOperation::Create, None) => access.create(db.as_ref(), audit, &record()?).await?,
        (WriteOperation::Update, Some(pk)) => {
            access
                .update(db.as_ref(), audit, &pk, &record()?, None)
                .await?
        }
        (WriteOperation::Delete, Some(pk)) => access.delete(db.as_ref(), audit, &pk, None).await?,
        // Publish refuses every other combination.
        _ => {
            return Err(ApiError::Internal(anyhow::anyhow!(
                "`{}` has an invalid write process",
                spec.region
            )));
        }
    };
    let key = access.key_text(&stored);
    Ok(Written {
        record: stored,
        key,
    })
}

/// The value written to a column: a parameter's (null when not given), a fixed one, or the
/// caller's user name.
fn column_value(v: &RestValue, values: &BTreeMap<String, Value>, username: &str) -> Value {
    if let Some(p) = &v.parameter {
        return values.get(p).cloned().unwrap_or(Value::Null);
    }
    if v.username == Some(true) {
        return Value::String(username.to_owned());
    }
    v.value.clone().unwrap_or(Value::Null)
}

/// A given parameter as text (keys and comments); `None` when not given.
fn text(values: &BTreeMap<String, Value>, name: &str) -> Option<String> {
    match values.get(name)? {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

/// The members of a JSON object body.
fn body_parameters(headers: &HeaderMap, body: &[u8]) -> ApiResult<Map<String, Value>> {
    if body.is_empty() {
        return Ok(Map::new());
    }
    let json_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .is_some_and(|t| t.trim() == "application/json")
        });
    if !json_type {
        return Err(ApiError::UnsupportedMediaType(
            "send the parameters as an `application/json` object".to_owned(),
        ));
    }
    match serde_json::from_slice(body) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err(ApiError::BadRequest(
            "the body must be a JSON object of parameters".to_owned(),
        )),
        Err(e) => Err(ApiError::BadRequest(format!("invalid JSON: {e}"))),
    }
}

/// Query-string parameters of a `DELETE`, as JSON strings; a name given twice is refused.
fn query_parameters(pairs: &[(String, String)]) -> ApiResult<Map<String, Value>> {
    let mut map = Map::new();
    for (k, v) in pairs {
        if map.insert(k.clone(), Value::String(v.clone())).is_some() {
            return Err(ApiError::BadRequest(format!(
                "parameter `{k}` is given twice"
            )));
        }
    }
    Ok(map)
}

/// The given parameters, checked against their declared types: unknown names are refused, and
/// `null` or an empty string means "not given".
pub(in crate::routes) fn parameters(
    declared: &[RestParameter],
    given: Map<String, Value>,
) -> ApiResult<BTreeMap<String, Value>> {
    let mut values = BTreeMap::new();
    for (name, raw) in given {
        let p = declared
            .iter()
            .find(|p| p.name == name)
            .ok_or_else(|| ApiError::BadRequest(format!("unknown parameter `{name}`")))?;
        values.insert(name, parameter(p, raw)?);
    }
    Ok(values)
}

/// The required parameters and the validations (ADR-0048): every failure at once as `422
/// validation_failed`.
pub(in crate::routes) fn check(
    declared: &[RestParameter],
    validations: &[rustapex_metadata::model::Validation],
    values: &BTreeMap<String, Value>,
) -> ApiResult<()> {
    let required: Vec<&str> = declared
        .iter()
        .filter(|p| p.required)
        .map(|p| p.name.as_str())
        .collect();
    let errors = RuleSet::for_parameters(validations, &required).validate(values, None);
    if errors.is_empty() {
        return Ok(());
    }
    Err(ApiError::ValidationFailed(
        errors
            .into_iter()
            .map(|e| ItemError {
                item: e.item,
                validation: e.validation,
                message: e.message,
                row: None,
            })
            .collect(),
    ))
}

fn parameter(p: &RestParameter, raw: Value) -> ApiResult<Value> {
    let bad = || {
        ApiError::BadRequest(format!(
            "parameter `{}` must be {}",
            p.name,
            match p.kind {
                RestParameterType::String => "text",
                RestParameterType::Integer => "a whole number",
                RestParameterType::Number => "a number",
                RestParameterType::Boolean => "`true` or `false`",
                RestParameterType::Date => "a date (YYYY-MM-DD)",
            }
        ))
    };
    let value = match raw {
        Value::Null => return Ok(Value::Null),
        Value::String(s) if s.trim().is_empty() => return Ok(Value::Null),
        Value::String(s) if s.chars().count() > 10_000 => {
            return Err(ApiError::BadRequest(format!(
                "parameter `{}` is longer than 10000 characters",
                p.name
            )));
        }
        other => other,
    };
    match (p.kind, &value) {
        (RestParameterType::String, Value::String(_)) => Ok(value),
        (RestParameterType::Integer, Value::Number(n)) if n.is_i64() => Ok(value),
        (RestParameterType::Integer, Value::String(s)) => {
            s.trim().parse::<i64>().map(Value::from).map_err(|_| bad())
        }
        (RestParameterType::Number, Value::Number(_)) => Ok(value),
        (RestParameterType::Number, Value::String(s)) => {
            let t = s.trim();
            match t.parse::<f64>() {
                // Kept as text: an exact decimal column gets it without rounding.
                Ok(f) if f.is_finite() => Ok(Value::String(t.to_owned())),
                _ => Err(bad()),
            }
        }
        (RestParameterType::Boolean, Value::Bool(_)) => Ok(value),
        (RestParameterType::Boolean, Value::String(s)) => match s.trim() {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            _ => Err(bad()),
        },
        (RestParameterType::Date, Value::String(s)) => {
            let t = s.trim();
            let shaped = t.len() == 10
                && t.bytes().enumerate().all(|(i, b)| {
                    if i == 4 || i == 7 {
                        b == b'-'
                    } else {
                        b.is_ascii_digit()
                    }
                });
            if shaped {
                Ok(Value::String(t.to_owned()))
            } else {
                Err(bad())
            }
        }
        _ => Err(bad()),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn p(kind: RestParameterType) -> RestParameter {
        RestParameter {
            name: "x".into(),
            kind,
            required: false,
            description: None,
        }
    }

    #[test]
    fn parameters_are_typed_and_empty_means_not_given() {
        use RestParameterType as T;
        assert_eq!(parameter(&p(T::Integer), json!("42")).unwrap(), json!(42));
        assert_eq!(parameter(&p(T::Integer), json!(7)).unwrap(), json!(7));
        assert!(parameter(&p(T::Integer), json!(1.5)).is_err());
        assert!(parameter(&p(T::Integer), json!("x")).is_err());
        assert_eq!(
            parameter(&p(T::Number), json!("1.50")).unwrap(),
            json!("1.50")
        );
        assert!(parameter(&p(T::Number), json!("NaN")).is_err());
        assert_eq!(
            parameter(&p(T::Boolean), json!("true")).unwrap(),
            json!(true)
        );
        assert!(parameter(&p(T::Boolean), json!(1)).is_err());
        assert_eq!(
            parameter(&p(T::Date), json!("2027-01-01")).unwrap(),
            json!("2027-01-01")
        );
        assert!(parameter(&p(T::Date), json!("01/01/2027")).is_err());
        assert!(parameter(&p(T::String), json!(5)).is_err());
        assert!(parameter(&p(T::String), json!({ "a": 1 })).is_err());
        for empty in [json!(null), json!(""), json!("  ")] {
            assert_eq!(parameter(&p(T::Integer), empty).unwrap(), Value::Null);
        }
    }

    #[test]
    fn column_values_come_from_one_place() {
        let values = BTreeMap::from([("amount".to_owned(), json!(5))]);
        let from = |v: Value| serde_json::from_value::<RestValue>(v).unwrap();
        assert_eq!(
            column_value(&from(json!({ "parameter": "amount" })), &values, "andi"),
            json!(5)
        );
        assert_eq!(
            column_value(&from(json!({ "parameter": "other" })), &values, "andi"),
            Value::Null
        );
        assert_eq!(
            column_value(&from(json!({ "value": "DRAFT" })), &values, "andi"),
            json!("DRAFT")
        );
        assert_eq!(
            column_value(&from(json!({ "username": true })), &values, "andi"),
            json!("andi")
        );
    }
}
