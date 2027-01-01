//! OpenAPI 3.1 document of an application's REST API (E11-001, NFR-013).
//!
//! Built from the published metadata and the datasource catalogue: one tag per resource, a
//! record schema typed from the column types, create and update schemas with the writable
//! columns (create requires the ones the database cannot fill), and the list parameters of the
//! runtime reports. Both ways to call are described: a bearer API token and the session cookie.

use rustapex_db::{ColumnMetadata, DescribedColumn, TableMetadata};
use rustapex_metadata::model::{RestEndpoint, RestOperation, RestParameterType, RestResource};
use serde_json::Value;
use utoipa::openapi::path::{
    HttpMethod, OperationBuilder, ParameterBuilder, ParameterIn, ParameterStyle, PathItem,
};
use utoipa::openapi::request_body::RequestBodyBuilder;
use utoipa::openapi::schema::{
    AdditionalProperties, ArrayBuilder, KnownFormat, ObjectBuilder, Schema, SchemaFormat,
    SchemaType, Type,
};
use utoipa::openapi::security::{ApiKey, ApiKeyValue, HttpAuthScheme, SecurityScheme};
use utoipa::openapi::tag::TagBuilder;
use utoipa::openapi::{
    ComponentsBuilder, ContentBuilder, InfoBuilder, OpenApiBuilder, PathsBuilder, Ref, RefOr,
    Required, ResponseBuilder, SecurityRequirement, ServerBuilder,
};

use super::{op_name, table, writable};
use crate::error::{ApiError, ApiResult};
use crate::metadata_cache::PublishedApp;
use crate::state::AppState;

const JSON: &str = "application/json";

/// The document as JSON, for `GET /api/v1/rest/{slug}/openapi.json`.
pub async fn document(state: &AppState, record: &PublishedApp) -> ApiResult<Value> {
    let def = &record.definition;
    let resources = def
        .rest_api
        .as_ref()
        .map(|a| a.resources.as_slice())
        .unwrap_or_default();
    let mut described = Vec::with_capacity(resources.len());
    for r in resources {
        let (meta, _) = table(state, record, r).await?;
        described.push((r, (*meta).clone()));
    }
    let mut endpoints = Vec::new();
    for e in def.rest_api.iter().flat_map(|a| &a.endpoints) {
        let Some(source) = &e.source else {
            // Writing endpoints (E11-007) return the record or the workflow outcome.
            endpoints.push((e, Vec::new()));
            continue;
        };
        let planned = crate::queries::plan_for(
            state.datasources(),
            def,
            crate::queries::Binds::Endpoint(e),
            &source.datasource,
            &source.query,
            &[],
        )
        .await?;
        endpoints.push((e, planned.described.columns.clone()));
    }
    let doc = build(
        &def.application.name,
        &def.application.slug,
        &def.application.version,
        def.application.description.as_deref(),
        &described,
        &endpoints,
    );
    serde_json::to_value(doc).map_err(|e| ApiError::Internal(anyhow::Error::new(e)))
}

/// Builds the document from resources and their described tables.
pub fn build(
    name: &str,
    slug: &str,
    version: &str,
    description: Option<&str>,
    resources: &[(&RestResource, TableMetadata)],
    endpoints: &[(&RestEndpoint, Vec<DescribedColumn>)],
) -> utoipa::openapi::OpenApi {
    let mut paths = PathsBuilder::new();
    let mut components = ComponentsBuilder::new()
        .security_scheme(
            "bearerAuth",
            SecurityScheme::Http(
                utoipa::openapi::security::HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .bearer_format("rpx_ personal API token with the data:api scope")
                    .build(),
            ),
        )
        .security_scheme(
            "sessionCookie",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::with_description(
                rustapex_auth::SESSION_COOKIE,
                "A signed-in session. Changes also need its CSRF token in the `x-csrf-token` header.",
            ))),
        )
        .schema("Error", error_schema());
    for (code, text) in [
        ("BadRequest", "A parameter, column or value was refused."),
        ("Unauthorized", "No usable API token or session."),
        (
            "Forbidden",
            "The caller lacks the `data:api` scope or an authorized role, or the change would leave the caller's rows.",
        ),
        (
            "NotFound",
            "No such resource or record (records outside the caller's rows are not found).",
        ),
        (
            "MethodNotAllowed",
            "The resource does not offer this operation.",
        ),
        ("Conflict", "A database constraint refused the change."),
    ] {
        components = components.response(code, error_response(text));
    }
    let mut tags = Vec::new();

    for (r, meta) in resources {
        let schema_name = pascal(&r.name);
        let columns: Vec<&ColumnMetadata> = r
            .source
            .columns
            .iter()
            .filter_map(|c| meta.columns.iter().find(|m| &m.name == c))
            .collect();
        let writable = writable(r, meta);
        let pk = r.source.primary_key.as_deref().unwrap_or_default();
        let pk_meta = meta.columns.iter().find(|m| m.name == pk);

        // Record, create and update schemas.
        let mut record = ObjectBuilder::new().schema_type(Type::Object);
        let mut create = ObjectBuilder::new()
            .schema_type(Type::Object)
            .additional_properties(Some(AdditionalProperties::FreeForm(false)));
        let mut update = ObjectBuilder::new()
            .schema_type(Type::Object)
            .additional_properties(Some(AdditionalProperties::FreeForm(false)));
        for c in &columns {
            record = record
                .property(c.name.clone(), column_schema(c))
                .required(c.name.clone());
            if writable.contains(&c.name) {
                create = create.property(c.name.clone(), column_schema(c));
                update = update.property(c.name.clone(), column_schema(c));
                if !c.nullable && !c.has_default {
                    create = create.required(c.name.clone());
                }
            }
        }
        components = components
            .schema(schema_name.clone(), record.build())
            .schema(format!("{schema_name}Create"), create.build())
            .schema(format!("{schema_name}Update"), update.build())
            .schema(format!("{schema_name}Page"), page_schema(&schema_name));

        let roles = r.authorization.roles.join(", ");
        let write_roles = r
            .write_authorization
            .as_ref()
            .map(|w| format!(" Changes also need one of: {}.", w.roles.join(", ")))
            .unwrap_or_default();
        tags.push(
            TagBuilder::new()
                .name(r.name.clone())
                .description(Some(format!(
                    "{}Table `{}`. Roles: {roles}.{write_roles}",
                    r.description
                        .as_deref()
                        .map(|d| format!("{d}. "))
                        .unwrap_or_default(),
                    r.source.table
                )))
                .build(),
        );

        let op = |kind: RestOperation, summary: String| {
            let mut b = OperationBuilder::new()
                .tag(r.name.clone())
                .operation_id(Some(format!("{}_{}", op_name(kind), r.name)))
                .summary(Some(summary))
                .response("401", Ref::from_response_name("Unauthorized"))
                .response("403", Ref::from_response_name("Forbidden"));
            if kind != RestOperation::List && kind != RestOperation::Create {
                b = b.response("404", Ref::from_response_name("NotFound"));
            }
            if kind.writes() {
                b = b.response("409", Ref::from_response_name("Conflict"));
            }
            b.response("400", Ref::from_response_name("BadRequest"))
        };
        let body = |schema: String| {
            Some(
                RequestBodyBuilder::new()
                    .required(Some(Required::True))
                    .content(
                        JSON,
                        ContentBuilder::new()
                            .schema(Some(Ref::from_schema_name(schema)))
                            .build(),
                    )
                    .build(),
            )
        };
        let ok = |text: &str, schema: Option<String>| {
            let mut b = ResponseBuilder::new().description(text);
            if let Some(s) = schema {
                b = b.content(
                    JSON,
                    ContentBuilder::new()
                        .schema(Some(Ref::from_schema_name(s)))
                        .build(),
                );
            }
            b.build()
        };

        let mut collection: Option<PathItem> = None;
        let mut item: Option<PathItem> = None;
        let add = |slot: &mut Option<PathItem>,
                   method: HttpMethod,
                   op: utoipa::openapi::path::Operation| {
            match slot {
                Some(p) => p.merge_operations(PathItem::new(method, op)),
                None => *slot = Some(PathItem::new(method, op)),
            }
        };
        if r.allows(RestOperation::List) {
            let mut b = op(RestOperation::List, format!("List {}", r.name)).response(
                "200",
                ok("One page of records.", Some(format!("{schema_name}Page"))),
            );
            for p in list_parameters(&r.source.columns) {
                b = b.parameter(p);
            }
            add(&mut collection, HttpMethod::Get, b.build());
        }
        if r.allows(RestOperation::Create) {
            let b = op(RestOperation::Create, format!("Create a {} record", r.name))
                .request_body(body(format!("{schema_name}Create")))
                .response(
                    "201",
                    ok("The record as stored.", Some(schema_name.clone())),
                );
            add(&mut collection, HttpMethod::Post, b.build());
        }
        let key_param = || {
            ParameterBuilder::new()
                .name("key")
                .parameter_in(ParameterIn::Path)
                .required(Required::True)
                .description(Some(format!("Primary key `{pk}`.")))
                .schema(pk_meta.map(|m| column_type(m, false)))
                .build()
        };
        if r.allows(RestOperation::Get) {
            let b = op(RestOperation::Get, format!("Read a {} record", r.name))
                .parameter(key_param())
                .response("200", ok("The record.", Some(schema_name.clone())));
            add(&mut item, HttpMethod::Get, b.build());
        }
        if r.allows(RestOperation::Update) {
            let b = op(RestOperation::Update, format!("Change a {} record", r.name))
                .parameter(key_param())
                .request_body(body(format!("{schema_name}Update")))
                .response(
                    "200",
                    ok("The record as stored.", Some(schema_name.clone())),
                );
            add(&mut item, HttpMethod::Patch, b.build());
        }
        if r.allows(RestOperation::Delete) {
            let b = op(RestOperation::Delete, format!("Delete a {} record", r.name))
                .parameter(key_param())
                .response("204", ok("Deleted.", None));
            add(&mut item, HttpMethod::Delete, b.build());
        }
        if let Some(p) = collection {
            paths = paths.path(format!("/{}", r.name), p);
        }
        if let Some(p) = item {
            paths = paths.path(format!("/{}/{{key}}", r.name), p);
        }
    }

    for (e, columns) in endpoints {
        let schema_name = format!("{}V{}", pascal(&e.name), e.version);
        if !e.method.is_get() {
            let (path, item, schema) = writing_endpoint(e, &schema_name);
            components = components.schema(format!("{schema_name}Parameters"), schema);
            tags.push(
                TagBuilder::new()
                    .name(format!("{}_v{}", e.name, e.version))
                    .description(Some(format!(
                        "{}Writing endpoint, version {}. Roles: {}.",
                        e.description
                            .as_deref()
                            .map(|d| format!("{d}. "))
                            .unwrap_or_default(),
                        e.version,
                        e.authorization.roles.join(", ")
                    )))
                    .build(),
            );
            paths = paths.path(path, item);
            continue;
        }
        let mut row = ObjectBuilder::new().schema_type(Type::Object);
        for c in columns {
            // The database does not say whether a query column can be null.
            let meta = ColumnMetadata {
                name: c.name.clone(),
                data_type: c.data_type.clone(),
                nullable: true,
                primary_key: false,
                has_default: false,
                generated: false,
                references: None,
            };
            row = row
                .property(c.name.clone(), column_schema(&meta))
                .required(c.name.clone());
        }
        components = components
            .schema(schema_name.clone(), row.build())
            .schema(format!("{schema_name}Page"), page_schema(&schema_name));
        let tag = format!("{}_v{}", e.name, e.version);
        tags.push(
            TagBuilder::new()
                .name(tag.clone())
                .description(Some(format!(
                    "{}Custom endpoint, version {}. Roles: {}.",
                    e.description
                        .as_deref()
                        .map(|d| format!("{d}. "))
                        .unwrap_or_default(),
                    e.version,
                    e.authorization.roles.join(", ")
                )))
                .build(),
        );
        let names: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
        let mut op = OperationBuilder::new()
            .tag(tag)
            .operation_id(Some(format!("{}_v{}", e.name, e.version)))
            .summary(Some(e.description.clone().unwrap_or_else(|| {
                format!("Run {} (version {})", e.name, e.version)
            })))
            .deprecated(e.deprecated.then_some(utoipa::openapi::Deprecated::True))
            .response(
                "200",
                ResponseBuilder::new()
                    .description("One page of rows.")
                    .content(
                        JSON,
                        ContentBuilder::new()
                            .schema(Some(Ref::from_schema_name(format!("{schema_name}Page"))))
                            .build(),
                    )
                    .build(),
            )
            .response("400", Ref::from_response_name("BadRequest"))
            .response("401", Ref::from_response_name("Unauthorized"))
            .response("403", Ref::from_response_name("Forbidden"))
            .response("404", Ref::from_response_name("NotFound"));
        for p in &e.parameters {
            op = op.parameter(
                ParameterBuilder::new()
                    .name(p.name.clone())
                    .parameter_in(ParameterIn::Query)
                    .required(if p.required {
                        Required::True
                    } else {
                        Required::False
                    })
                    .description(p.description.clone())
                    .schema(Some(parameter_schema(p.kind))),
            );
        }
        for p in list_parameters(&names) {
            op = op.parameter(p);
        }
        paths = paths.path(
            format!("/v{}/{}", e.version, e.name),
            PathItem::new(HttpMethod::Get, op.build()),
        );
    }

    OpenApiBuilder::new()
        .info(
            InfoBuilder::new()
                .title(format!("{name} REST API"))
                .version(version)
                .description(Some(format!(
                    "{}Generated from the published metadata of `{slug}`. Every call needs a personal API token with the `data:api` scope or a signed-in session, and the application roles of the resource.",
                    description.map(|d| format!("{d}\n\n")).unwrap_or_default()
                )))
                .build(),
        )
        .servers(Some([ServerBuilder::new()
            .url(format!("/api/v1/rest/{slug}"))
            .build()]))
        .paths(paths.build())
        .components(Some(components.build()))
        .security(Some([
            SecurityRequirement::new("bearerAuth", Vec::<String>::new()),
            SecurityRequirement::new("sessionCookie", Vec::<String>::new()),
        ]))
        .tags(Some(tags))
        .build()
}

/// A writing endpoint (E11-007): its path, its operation and the schema of its parameters (the
/// JSON body; a `delete` may also take them from the query string).
fn writing_endpoint(e: &RestEndpoint, schema_name: &str) -> (String, PathItem, Schema) {
    use rustapex_metadata::model::{RestMethod, RestProcess};
    let mut params = ObjectBuilder::new()
        .schema_type(Type::Object)
        .additional_properties(Some(AdditionalProperties::FreeForm(false)));
    for p in &e.parameters {
        params = params.property(p.name.clone(), parameter_schema(p.kind));
        if p.required {
            params = params.required(p.name.clone());
        }
    }
    let (method, code, text) = match (e.method, &e.process) {
        (_, Some(RestProcess::Workflow { .. })) => (
            HttpMethod::Post,
            "200",
            "The workflow instance after the action.",
        ),
        (_, Some(RestProcess::Enqueue { .. })) => (
            HttpMethod::Post,
            "202",
            "The job was queued: `{job_id, job, status}`. It runs as the caller.",
        ),
        (RestMethod::Post, _) => (HttpMethod::Post, "201", "The record as stored."),
        (RestMethod::Put, _) => (HttpMethod::Put, "200", "The record as stored."),
        _ => (HttpMethod::Delete, "200", "The record as it was."),
    };
    let op = OperationBuilder::new()
        .tag(format!("{}_v{}", e.name, e.version))
        .operation_id(Some(format!("{}_v{}", e.name, e.version)))
        .summary(Some(e.description.clone().unwrap_or_else(|| {
            format!("Run {} (version {})", e.name, e.version)
        })))
        .deprecated(e.deprecated.then_some(utoipa::openapi::Deprecated::True))
        .request_body(Some(
            RequestBodyBuilder::new()
                .required(Some(if e.method == RestMethod::Delete {
                    Required::False
                } else {
                    Required::True
                }))
                .content(
                    JSON,
                    ContentBuilder::new()
                        .schema(Some(Ref::from_schema_name(format!(
                            "{schema_name}Parameters"
                        ))))
                        .build(),
                )
                .build(),
        ))
        .response(
            code,
            ResponseBuilder::new()
                .description(text)
                .content(
                    JSON,
                    ContentBuilder::new()
                        .schema(Some(ObjectBuilder::new().schema_type(Type::Object)))
                        .build(),
                )
                .build(),
        )
        .response("400", Ref::from_response_name("BadRequest"))
        .response("401", Ref::from_response_name("Unauthorized"))
        .response("403", Ref::from_response_name("Forbidden"))
        .response("404", Ref::from_response_name("NotFound"))
        .response("409", Ref::from_response_name("Conflict"))
        .response(
            "422",
            ResponseBuilder::new()
                .description("A parameter failed a validation; nothing was written.")
                .content(
                    JSON,
                    ContentBuilder::new()
                        .schema(Some(Ref::from_schema_name("Error")))
                        .build(),
                )
                .build(),
        );
    (
        format!("/v{}/{}", e.version, e.name),
        PathItem::new(method, op.build()),
        params.into(),
    )
}

/// `{ items: [Row], page, page_size, has_more, total? }`.
fn page_schema(row: &str) -> Schema {
    ObjectBuilder::new()
        .schema_type(Type::Object)
        .property(
            "items",
            ArrayBuilder::new().items(Ref::from_schema_name(row)),
        )
        .required("items")
        .property("page", integer())
        .required("page")
        .property("page_size", integer())
        .required("page_size")
        .property("has_more", ObjectBuilder::new().schema_type(Type::Boolean))
        .required("has_more")
        .property(
            "total",
            ObjectBuilder::new()
                .schema_type(Type::Integer)
                .description(Some("With `total=true` only.")),
        )
        .into()
}

fn parameter_schema(kind: RestParameterType) -> Schema {
    let b = ObjectBuilder::new();
    match kind {
        RestParameterType::String => b.schema_type(Type::String),
        RestParameterType::Integer => b.schema_type(Type::Integer),
        RestParameterType::Number => b.schema_type(Type::Number),
        RestParameterType::Boolean => b.schema_type(Type::Boolean),
        RestParameterType::Date => b
            .schema_type(Type::String)
            .format(Some(SchemaFormat::KnownFormat(KnownFormat::Date))),
    }
    .into()
}

fn integer() -> ObjectBuilder {
    ObjectBuilder::new().schema_type(Type::Integer)
}

fn error_schema() -> Schema {
    ObjectBuilder::new()
        .schema_type(Type::Object)
        .property(
            "error",
            ObjectBuilder::new()
                .schema_type(Type::Object)
                .property("code", ObjectBuilder::new().schema_type(Type::String))
                .required("code")
                .property("message", ObjectBuilder::new().schema_type(Type::String))
                .required("message"),
        )
        .required("error")
        .into()
}

fn error_response(text: &str) -> utoipa::openapi::Response {
    ResponseBuilder::new()
        .description(text)
        .content(
            JSON,
            ContentBuilder::new()
                .schema(Some(Ref::from_schema_name("Error")))
                .build(),
        )
        .build()
}

/// The list parameters, the same as the runtime report rows (E05-007, E06-013).
fn list_parameters(columns: &[String]) -> Vec<utoipa::openapi::path::Parameter> {
    let query = |name: &str, text: String, schema: Schema| {
        ParameterBuilder::new()
            .name(name)
            .parameter_in(ParameterIn::Query)
            .required(Required::False)
            .description(Some(text))
            .schema(Some(schema))
            .build()
    };
    let names = columns.join(", ");
    vec![
        query(
            "page",
            "1-based page number.".to_owned(),
            integer().minimum(Some(1)).into(),
        ),
        query(
            "page_size",
            "Records per page (at most 1000).".to_owned(),
            integer().minimum(Some(1)).maximum(Some(1000)).into(),
        ),
        query(
            "sort",
            format!("Comma list of columns, `-` for descending. Columns: {names}."),
            ObjectBuilder::new().schema_type(Type::String).into(),
        ),
        ParameterBuilder::new()
            .name("filter")
            .parameter_in(ParameterIn::Query)
            .required(Required::False)
            .description(Some(format!(
                "`column:op:value`, repeated; `op` is eq, contains, gte or lte. Columns: {names}."
            )))
            .schema(Some(
                ArrayBuilder::new()
                    .items(ObjectBuilder::new().schema_type(Type::String))
                    .max_items(Some(20)),
            ))
            .style(Some(ParameterStyle::Form))
            .explode(Some(true))
            .build(),
        query(
            "q",
            "Text any returned column contains (case-insensitive).".to_owned(),
            ObjectBuilder::new()
                .schema_type(Type::String)
                .max_length(Some(200))
                .into(),
        ),
        query(
            "columns",
            "Comma list of the columns to return (default all).".to_owned(),
            ObjectBuilder::new().schema_type(Type::String).into(),
        ),
        query(
            "total",
            "Also count all matching records.".to_owned(),
            ObjectBuilder::new().schema_type(Type::Boolean).into(),
        ),
    ]
}

/// A column's JSON schema; nullable columns also accept `null`.
fn column_schema(c: &ColumnMetadata) -> RefOr<Schema> {
    RefOr::T(column_type(c, c.nullable))
}

fn column_type(c: &ColumnMetadata, nullable: bool) -> Schema {
    let (kind, format): (Type, Option<SchemaFormat>) = match c.data_type.as_str() {
        "smallint" | "integer" => (
            Type::Integer,
            Some(SchemaFormat::KnownFormat(KnownFormat::Int32)),
        ),
        "bigint" => (
            Type::Integer,
            Some(SchemaFormat::KnownFormat(KnownFormat::Int64)),
        ),
        "real" => (
            Type::Number,
            Some(SchemaFormat::KnownFormat(KnownFormat::Float)),
        ),
        "double precision" => (
            Type::Number,
            Some(SchemaFormat::KnownFormat(KnownFormat::Double)),
        ),
        // Exact numbers travel as strings so no precision is lost.
        "numeric" => (
            Type::String,
            Some(SchemaFormat::Custom("decimal".to_owned())),
        ),
        "boolean" => (Type::Boolean, None),
        "date" => (
            Type::String,
            Some(SchemaFormat::KnownFormat(KnownFormat::Date)),
        ),
        "timestamp with time zone" => (
            Type::String,
            Some(SchemaFormat::KnownFormat(KnownFormat::DateTime)),
        ),
        "timestamp without time zone" => (
            Type::String,
            Some(SchemaFormat::Custom("local-date-time".to_owned())),
        ),
        "uuid" => (Type::String, Some(SchemaFormat::Custom("uuid".to_owned()))),
        "json" | "jsonb" => {
            return ObjectBuilder::new()
                .schema_type(SchemaType::AnyValue)
                .description(Some("JSON".to_owned()))
                .into();
        }
        _ => (Type::String, None),
    };
    let schema_type = if nullable {
        SchemaType::Array(vec![kind, Type::Null])
    } else {
        SchemaType::Type(kind)
    };
    ObjectBuilder::new()
        .schema_type(schema_type)
        .format(format)
        .into()
}

/// `purchase_requests` → `PurchaseRequests`.
fn pascal(name: &str) -> String {
    name.split('_')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut c = p.chars();
            c.next()
                .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                .unwrap_or_default()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_names_are_pascal_case() {
        assert_eq!(pascal("purchase_requests"), "PurchaseRequests");
        assert_eq!(pascal("x2_y"), "X2Y");
    }
}
