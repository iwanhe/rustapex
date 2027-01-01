//! Typed application definition, mirroring `schema/metadata/v1/application.schema.json`.
//!
//! The JSON Schema is the contract; these types are the ergonomic Rust view of a document
//! that has already passed schema validation. Optional fields are skipped when serialising
//! so that a parse → serialise round trip produces a stable, canonical document.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplicationDefinition {
    pub schema_version: String,
    pub application: Application,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub datasources: BTreeMap<String, Datasource>,
    pub pages: Vec<Page>,
    /// Approval workflows (schema 1.2, E09-001).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workflows: Vec<Workflow>,
    /// Row-level access policies (schema 1.3, E07-012).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub row_policies: Vec<RowPolicy>,
    /// REST API (schema 1.4, E11-001).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rest_api: Option<RestApi>,
    /// Themes (schema 1.6, E12-002): tokens only, chosen with `application.settings.theme`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub themes: Vec<Theme>,
    /// Application jobs (schema 1.11, E02-008, ADR-0049): background work on a schedule, or
    /// queued by a writing endpoint.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jobs: Vec<JobDefinition>,
}

/// A background job of the application (schema 1.11, ADR-0049). It runs `process` on its
/// `schedule` with the job's `roles`, or when a writing endpoint with an `enqueue` process
/// queues it, as the caller. Only the published version's jobs run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobDefinition {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// When to run it; without one the job runs only when an endpoint queues it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<JobSchedule>,
    /// The application roles a scheduled run holds; a caller who queues the job needs one of
    /// them.
    pub roles: Vec<String>,
    /// The job's inputs, given by the endpoint that queues it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<RestParameter>,
    /// Checks on the parameters before the process runs (`item` names a parameter).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub validations: Vec<Validation>,
    /// Attempts before a failed run is dead (1–10). Default: 1 for a schedule (the next slot
    /// follows), 3 for a queued run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_attempts: Option<u32>,
    pub process: JobProcess,
}

impl JobDefinition {
    /// How many attempts a run of this job gets.
    #[must_use]
    pub fn attempts(&self, scheduled: bool) -> u32 {
        self.max_attempts.unwrap_or(if scheduled { 1 } else { 3 })
    }
}

/// Every `every` seconds, in slots counted from the Unix epoch, shifted by `offset` seconds
/// (so `every: 86400, offset: 68400` runs at 19:00 UTC, 02:00 in Jakarta).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobSchedule {
    pub every: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u32>,
}

/// What an application job does (schema 1.11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum JobProcess {
    /// Writes one record like a writing endpoint (ADR-0048): `create`, or `update` or `delete`
    /// the record whose primary key is the `key` parameter.
    Write {
        operation: JobWriteOperation,
        datasource: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        schema: Option<String>,
        table: String,
        primary_key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        values: BTreeMap<String, RestValue>,
    },
    /// Submits a record for approval, or cancels its approval.
    Workflow {
        workflow: String,
        action: RestWorkflowAction,
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        comment: Option<String>,
    },
    /// Calls an installed action plugin (ADR-0039) with inputs from parameters or constants.
    Plugin {
        plugin: String,
        action: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        inputs: BTreeMap<String, JobInput>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobWriteOperation {
    Create,
    Update,
    Delete,
}

impl JobWriteOperation {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Update => "update",
            Self::Delete => "delete",
        }
    }
}

/// One input of a plugin process: exactly one of a job parameter and a constant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
}

/// The application's REST API (E11-001, ADR-0031).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestApi {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<RestResource>,
    /// Custom read-only endpoints over queries (E11-002).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub endpoints: Vec<RestEndpoint>,
}

/// A custom endpoint: `GET /api/v1/rest/{app}/v{version}/{name}` over a query (E11-002), or,
/// from schema 1.10, a `POST`, `PUT` or `DELETE` that runs a declared process (E11-007,
/// ADR-0048).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestEndpoint {
    pub name: String,
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deprecated: bool,
    /// Schema 1.10. Omitted: `get`.
    #[serde(default, skip_serializing_if = "RestMethod::is_get")]
    pub method: RestMethod,
    /// The query of a `get` endpoint; writing endpoints have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<QuerySource>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<RestParameter>,
    /// Schema 1.10: checks on the parameters of a writing endpoint, like a page's (`item` names
    /// a parameter).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub validations: Vec<Validation>,
    /// Schema 1.10: what a writing endpoint does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<RestProcess>,
    pub authorization: Authorization,
}

/// The HTTP method of a custom endpoint (schema 1.10).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestMethod {
    #[default]
    Get,
    Post,
    Put,
    Delete,
}

impl RestMethod {
    #[must_use]
    pub const fn is_get(&self) -> bool {
        matches!(self, Self::Get)
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "get",
            Self::Post => "post",
            Self::Put => "put",
            Self::Delete => "delete",
        }
    }
}

/// What a writing endpoint does (schema 1.10, ADR-0048).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum RestProcess {
    /// Writes one record of a table, as a form does: `post` creates, `put` updates, `delete`
    /// deletes the record whose primary key is the `key` parameter.
    Write {
        datasource: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        schema: Option<String>,
        table: String,
        primary_key: String,
        /// The parameter that holds the record's key (`put` and `delete`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        /// Column → where its value comes from (`post` and `put`).
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        values: BTreeMap<String, RestValue>,
    },
    /// Submits a record for approval, or cancels its approval (`post`).
    Workflow {
        workflow: String,
        action: RestWorkflowAction,
        /// The parameter that holds the record's key.
        key: String,
        /// The parameter that holds the comment, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        comment: Option<String>,
    },
    /// Queues an application job (schema 1.11, ADR-0049) with the endpoint's parameters, by
    /// name (`post`). The call answers `202` with the job's id; the job runs as the caller.
    Enqueue { job: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestWorkflowAction {
    Submit,
    Cancel,
}

/// Where a written column's value comes from: exactly one of a parameter, a fixed value or
/// the caller's user name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestValue {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<bool>,
}

impl RestEndpoint {
    /// The parameter a bind variable (`:department`, any case, colon optional) names.
    #[must_use]
    pub fn parameter_for_bind(&self, bind: &str) -> Option<&RestParameter> {
        let bind = bind.strip_prefix(':').unwrap_or(bind);
        self.parameters
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(bind))
    }
}

/// A query-string parameter of a custom endpoint, bound by name in its query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestParameter {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: RestParameterType,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestParameterType {
    String,
    Integer,
    Number,
    Boolean,
    Date,
}

/// Query-string names that list parameters of resources and endpoints use; an endpoint
/// parameter may not take them.
pub const RESERVED_REST_PARAMETERS: [&str; 7] = [
    "page",
    "page_size",
    "sort",
    "filter",
    "q",
    "columns",
    "total",
];

/// Generated CRUD endpoints over one table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestResource {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub source: TableSource,
    pub operations: Vec<RestOperation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read_only_columns: Vec<String>,
    pub authorization: Authorization,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_authorization: Option<Authorization>,
}

impl RestResource {
    #[must_use]
    pub fn allows(&self, op: RestOperation) -> bool {
        self.operations.contains(&op)
    }

    /// Columns create and update may set: the listed ones, minus the key and read-only ones.
    pub fn writable_columns(&self) -> impl Iterator<Item = &str> {
        self.source
            .columns
            .iter()
            .filter(|c| {
                Some(*c) != self.source.primary_key.as_ref() && !self.read_only_columns.contains(c)
            })
            .map(String::as_str)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestOperation {
    List,
    Get,
    Create,
    Update,
    Delete,
}

impl RestOperation {
    /// Whether the operation changes data (and so needs `write_authorization` too).
    #[must_use]
    pub const fn writes(self) -> bool {
        matches!(self, Self::Create | Self::Update | Self::Delete)
    }
}

/// Limits which rows of one table a viewer can read or write (E07-012, ADR-0029).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowPolicy {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub datasource: String,
    /// Omitted: every table of this name, whatever its schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub table: String,
    /// Schema 1.9 (E07-015, ADR-0047): what the policy limits. Omitted: reading and writing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applies_to: Vec<RowAccess>,
    /// Roles this policy does not limit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bypass_roles: Vec<String>,
    /// All must hold.
    pub conditions: Vec<RowCondition>,
}

impl RowPolicy {
    /// Whether the policy limits which rows a viewer can read.
    #[must_use]
    pub fn limits_reads(&self) -> bool {
        self.applies_to.is_empty() || self.applies_to.contains(&RowAccess::Read)
    }

    /// Whether the policy limits which rows a viewer can create, change, delete or submit.
    #[must_use]
    pub fn limits_writes(&self) -> bool {
        self.applies_to.is_empty() || self.applies_to.contains(&RowAccess::Write)
    }
}

/// What a row policy limits (schema 1.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RowAccess {
    Read,
    Write,
}

/// How a row condition compares its column (schema 1.9; before it, always `in`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RowOperator {
    /// The column equals one of the values.
    #[default]
    In,
    /// The column is not null and equals none of the values.
    NotIn,
    IsNull,
    IsNotNull,
}

impl RowOperator {
    /// Whether the operator compares with values (of an attribute, the user name or a list).
    #[must_use]
    pub const fn takes_values(self) -> bool {
        matches!(self, Self::In | Self::NotIn)
    }
}

/// A test on one column. `in` and `not_in` compare with exactly one of `attribute`,
/// `username` and `values`; `is_null` and `is_not_null` with none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowCondition {
    pub column: String,
    /// Schema 1.9. Omitted: `in`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<RowOperator>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribute: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<bool>,
    /// Schema 1.9: fixed values, compared as text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<Vec<String>>,
}

impl RowCondition {
    /// The operator, `in` when omitted.
    #[must_use]
    pub fn operator(&self) -> RowOperator {
        self.operator.unwrap_or_default()
    }
}

impl ApplicationDefinition {
    /// The theme `application.settings.theme` names (schema 1.6, E12-002); `None` for the
    /// built-in `default` look.
    #[must_use]
    pub fn theme(&self) -> Option<&Theme> {
        let id = self.application.settings.as_ref()?.theme.as_deref()?;
        self.themes.iter().find(|t| t.id == id)
    }

    /// The page opened at the application root: `home_page` if set, otherwise the first page.
    #[must_use]
    pub fn home_page(&self) -> Option<&Page> {
        match &self.application.home_page {
            Some(id) => self.page(id),
            None => self.pages.first(),
        }
    }

    #[must_use]
    pub fn page(&self, id: &str) -> Option<&Page> {
        self.pages.iter().find(|p| p.id == id)
    }

    /// Resolves a page by its URL path, e.g. `/purchase-request`.
    #[must_use]
    pub fn page_by_path(&self, path: &str) -> Option<&Page> {
        self.pages.iter().find(|p| p.path == path)
    }

    #[must_use]
    pub fn workflow(&self, id: &str) -> Option<&Workflow> {
        self.workflows.iter().find(|w| w.id == id)
    }

    /// The application job `id` (schema 1.11).
    #[must_use]
    pub fn job(&self, id: &str) -> Option<&JobDefinition> {
        self.jobs.iter().find(|j| j.id == id)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Application {
    pub id: String,
    pub name: String,
    pub slug: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_page: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Settings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security: Option<Security>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub navigation: Option<Navigation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Security {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authentication: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    /// Attributes administrators give the application's users (schema 1.3).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub user_attributes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Navigation {
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<NavigationType>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<NavigationItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavigationType {
    SideMenu,
    TopMenu,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NavigationItem {
    pub label: String,
    pub page: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Datasource {
    #[serde(rename = "type")]
    pub kind: DatasourceType,
    pub connection_secret: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatasourceType {
    Postgres,
    /// Oracle Database 19c and later, read-only (schema 1.8, E05-010, ADR-0041).
    Oracle,
}

impl DatasourceType {
    /// Whether applications may write through datasources of this type (forms, grids,
    /// workflows, REST resources). Oracle datasources are read-only (ADR-0041).
    #[must_use]
    pub fn writable(self) -> bool {
        matches!(self, Self::Postgres)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Authorization {
    pub roles: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub id: String,
    pub page_number: u32,
    pub name: String,
    pub path: String,
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<PageType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization: Option<Authorization>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<Region>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub validations: Vec<Validation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<DynamicAction>,
}

impl Page {
    /// Iterates over every region on the page, depth-first, including nested children.
    pub fn all_regions(&self) -> impl Iterator<Item = &Region> {
        let mut stack: Vec<&Region> = self.regions.iter().rev().collect();
        std::iter::from_fn(move || {
            let region = stack.pop()?;
            stack.extend(region.regions.iter().rev());
            Some(region)
        })
    }

    /// Iterates over every page item across all regions. An editable grid's items are its
    /// columns, bound per row, so they are not page items and are left out.
    pub fn all_items(&self) -> impl Iterator<Item = &Item> {
        self.all_regions()
            .filter(|r| r.kind != RegionType::EditableGrid)
            .flat_map(|r| r.items.iter())
    }

    /// The page's editable grid regions (schema 1.5).
    pub fn grids(&self) -> impl Iterator<Item = &Region> {
        self.all_regions()
            .filter(|r| r.kind == RegionType::EditableGrid)
    }

    /// APEX-style qualified item name, e.g. `P10_AMOUNT` for item `amount` on page 10.
    #[must_use]
    pub fn qualified_item_name(&self, item: &str) -> String {
        format!("P{}_{}", self.page_number, item.to_ascii_uppercase())
    }

    /// The item a bind variable names, e.g. `P10_DEPARTMENT` (case-insensitive) → item
    /// `department` on page 10. Binds naming another page's items resolve to nothing.
    #[must_use]
    pub fn item_for_bind(&self, bind: &str) -> Option<&Item> {
        let bind = bind.strip_prefix(':').unwrap_or(bind);
        self.all_items()
            .find(|i| self.qualified_item_name(&i.name).eq_ignore_ascii_case(bind))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageType {
    Dashboard,
    Report,
    Form,
    Detail,
    Landing,
    Blank,
    Wizard,
    Modal,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<LayoutType>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutType {
    SingleColumn,
    TwoColumn,
    ThreeColumn,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: RegionType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<AlertVariant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<RegionSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization: Option<Authorization>,
    /// Workflow history regions (schema 1.2, E09-007): the workflow whose trail is shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    /// Report regions: links each row to a form page that opens the row's record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_link: Option<RowLink>,
    /// Editable grid regions (schema 1.5, E06-010): how the grid edits its table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<GridOptions>,
    /// Chart regions (schema 1.6, E06-011): how the source's rows are drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chart: Option<ChartOptions>,
    /// KPI regions (schema 1.6, E06-011): the figure read from the source's first row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kpi: Option<KpiOptions>,
    /// Cards regions (schema 1.6, E06-014): which columns make up a card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cards: Option<CardsOptions>,
    /// Modal regions (schema 1.6, E06-014): the button that opens the dialog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modal: Option<ModalOptions>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Item>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<Button>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<Region>,
}

impl Region {
    /// The region's table source, if it reads from a table.
    #[must_use]
    pub fn table_source(&self) -> Option<&TableSource> {
        match &self.source {
            Some(RegionSource::Table(t)) => Some(t),
            _ => None,
        }
    }

    /// The region's query source (schema 1.1), if it reads from a query.
    #[must_use]
    pub fn query_source(&self) -> Option<&QuerySource> {
        match &self.source {
            Some(RegionSource::Query(q)) => Some(q),
            _ => None,
        }
    }
}

/// Allowlisted component types. Anything else is rejected at validation time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionType {
    Container,
    Region,
    Form,
    Report,
    InteractiveReport,
    Breadcrumb,
    Alert,
    /// The approval trail of the page's record for one workflow (schema 1.2, E09-007).
    WorkflowHistory,
    /// Rows of a table edited in place and saved in one transaction (schema 1.5, E06-010).
    /// Its items are the grid's columns; they are not page items.
    EditableGrid,
    /// A bar, line or pie chart of a source's rows (schema 1.6, E06-011).
    Chart,
    /// One figure from a source's first row (schema 1.6, E06-011).
    Kpi,
    /// A source's rows as cards (schema 1.6, E06-014).
    Cards,
    /// Child regions shown one at a time; each child is a tab (schema 1.6, E06-014).
    Tabs,
    /// Child regions in a dialog opened by a button (schema 1.6, E06-014).
    Modal,
}

impl RegionType {
    /// Component types that read from a datasource and therefore need a `source`.
    #[must_use]
    pub fn requires_source(self) -> bool {
        matches!(
            self,
            Self::Form
                | Self::Report
                | Self::InteractiveReport
                | Self::EditableGrid
                | Self::Chart
                | Self::Kpi
                | Self::Cards
        )
    }

    /// Read-only components whose rows come from the report endpoint (a page of the source,
    /// in its order, under the viewer's row policies).
    #[must_use]
    pub fn reads_rows(self) -> bool {
        matches!(
            self,
            Self::Report | Self::InteractiveReport | Self::Chart | Self::Kpi | Self::Cards
        )
    }

    /// Components introduced by schema 1.6.
    #[must_use]
    pub fn since_1_6(self) -> bool {
        matches!(
            self,
            Self::Chart | Self::Kpi | Self::Cards | Self::Tabs | Self::Modal
        )
    }
}

/// How a chart region draws its rows (schema 1.6, E06-011).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChartOptions {
    #[serde(rename = "type")]
    pub kind: ChartType,
    pub label_column: String,
    pub value_columns: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_points: Option<u32>,
}

impl ChartOptions {
    /// Default and upper bound of [`Self::max_points`].
    pub const DEFAULT_MAX_POINTS: u32 = 50;
    pub const MAX_POINTS: u32 = 500;

    #[must_use]
    pub fn point_limit(&self) -> u32 {
        self.max_points.unwrap_or(Self::DEFAULT_MAX_POINTS)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartType {
    Bar,
    Line,
    Pie,
}

/// The figure of a KPI region (schema 1.6, E06-011).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KpiOptions {
    pub value_column: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption_column: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_mask: Option<String>,
}

/// The columns of a card (schema 1.6, E06-014).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardsOptions {
    pub title_column: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_column: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge_column: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub meta_columns: Vec<String>,
}

impl CardsOptions {
    /// Every column a card shows, title first.
    pub fn columns(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.title_column)
            .chain(self.body_column.iter())
            .chain(self.badge_column.iter())
            .chain(self.meta_columns.iter())
    }
}

/// The button of a modal region (schema 1.6, E06-014).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModalOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_label: Option<String>,
}

/// A theme (schema 1.6, E12-002): colour, font and radius tokens. No CSS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub colors: ThemeColors,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<ThemeFont>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<ThemeRadius>,
}

/// Colours of a theme as `#rrggbb`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeColors {
    pub primary: String,
    pub on_primary: String,
    pub background: String,
    pub surface: String,
    pub text: String,
    pub muted: String,
    pub border: String,
    pub danger: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeFont {
    System,
    Serif,
    Monospace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeRadius {
    None,
    Small,
    Medium,
    Large,
}

/// How an editable grid edits its table (schema 1.5, E06-010).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GridOptions {
    /// Master-detail: rows whose column equals the page form's record key; new rows get it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_column: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub insert: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_rows: Option<u32>,
}

impl GridOptions {
    /// Default and upper bound of [`Self::max_rows`].
    pub const DEFAULT_MAX_ROWS: u32 = 100;

    #[must_use]
    pub fn allows_insert(&self) -> bool {
        self.insert.unwrap_or(true)
    }

    #[must_use]
    pub fn allows_update(&self) -> bool {
        self.update.unwrap_or(true)
    }

    #[must_use]
    pub fn allows_delete(&self) -> bool {
        self.delete.unwrap_or(true)
    }

    #[must_use]
    pub fn row_limit(&self) -> u32 {
        self.max_rows.unwrap_or(Self::DEFAULT_MAX_ROWS)
    }
}

/// A link from every report row to a page with a form region; the row's primary key is
/// passed as the record key (`?key=`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowLink {
    /// Target page id.
    pub page: String,
    /// Accessible text of the link (default: "Edit").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertVariant {
    Info,
    Success,
    Warning,
    Danger,
}

/// Where a region's rows come from. The JSON Schema makes the two shapes exclusive: a table
/// source has `table`, a query source has `query`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RegionSource {
    Table(TableSource),
    Query(QuerySource),
}

impl RegionSource {
    #[must_use]
    pub fn datasource(&self) -> &str {
        match self {
            Self::Table(t) => &t.datasource,
            Self::Query(q) => &q.datasource,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableSource {
    pub datasource: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub table: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_key: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order_by: Vec<OrderBy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_size: Option<u32>,
}

/// A read-only query source for report regions (schema 1.1, ADR-0015).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuerySource {
    pub datasource: String,
    pub query: Query,
    /// Output column that identifies a row (needed for a `row_link`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_key: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order_by: Vec<OrderBy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_size: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Query {
    /// One SELECT statement in an explicit dialect, with `:P10_ITEM` bind variables only.
    Sql(SqlQuery),
    /// Portable declarative query rendered by each adapter in its own dialect.
    QueryBuilder(QueryBuilder),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SqlQuery {
    pub dialect: SqlDialect,
    pub statement: String,
}

/// SQL dialect a statement is written in. It must match the datasource's type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SqlDialect {
    Postgres,
    /// Oracle SQL (schema 1.8).
    Oracle,
}

impl SqlDialect {
    /// Whether statements in this dialect can run on a datasource of `kind`.
    #[must_use]
    pub fn runs_on(self, kind: DatasourceType) -> bool {
        matches!(
            (self, kind),
            (Self::Postgres, DatasourceType::Postgres) | (Self::Oracle, DatasourceType::Oracle)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueryBuilder {
    pub source: QueryTable,
    #[serde(default)]
    pub select: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<QueryFilter>,
    /// Grouping columns (schema 1.6, E06-011).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub group_by: Vec<String>,
    /// Aggregated output columns (schema 1.6, E06-011), after the selected ones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aggregates: Vec<Aggregate>,
}

impl QueryBuilder {
    /// The query's output columns, in order: the selected ones, then the aggregates.
    #[must_use]
    pub fn output_columns(&self) -> Vec<String> {
        self.select
            .iter()
            .cloned()
            .chain(self.aggregates.iter().map(|a| a.alias.clone()))
            .collect()
    }

    /// Whether the query groups its rows (schema 1.6).
    #[must_use]
    pub fn is_aggregate(&self) -> bool {
        !self.group_by.is_empty() || !self.aggregates.is_empty()
    }
}

/// `function(column) as alias` in a query builder (schema 1.6, E06-011).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Aggregate {
    pub function: AggregateFunction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    #[serde(rename = "as")]
    pub alias: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AggregateFunction {
    Count,
    Sum,
    Avg,
    Min,
    Max,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueryTable {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub table: String,
}

/// `column operator operand`; filters are combined with AND.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueryFilter {
    pub column: String,
    pub operator: FilterOperator,
    /// Qualified page item name, e.g. `P10_DEPARTMENT`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind: Option<String>,
    /// Constant operand (string, number or boolean); bound like any other value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterOperator {
    Equals,
    NotEquals,
    GreaterThan,
    GreaterThanOrEqual,
    LessThan,
    LessThanOrEqual,
    /// Case-insensitive substring match on the column's text form.
    Contains,
    IsNull,
    IsNotNull,
}

impl FilterOperator {
    /// `is_null` / `is_not_null` compare with nothing; every other operator needs an operand.
    #[must_use]
    pub fn takes_operand(self) -> bool {
        !matches!(self, Self::IsNull | Self::IsNotNull)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrderBy {
    pub column: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<SortDirection>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortDirection {
    Asc,
    Desc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: ItemType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_mask: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub css_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lov: Option<Lov>,
    /// File items (schema 1.5, E06-015): what may be uploaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization: Option<Authorization>,
}

/// What a file item accepts (schema 1.5, E06-015).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileOptions {
    /// Largest file in MiB; the server's upload limit is the upper bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_size_mb: Option<u32>,
    /// Allowed MIME types (`application/pdf`, `image/*`), checked against the content.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accept: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemType {
    Text,
    Textarea,
    Number,
    Date,
    Checkbox,
    Select,
    Hidden,
    DisplayOnly,
    Lov,
    /// An uploaded file (schema 1.5, E06-015); its column stores a reference.
    File,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Lov {
    Static {
        #[serde(rename = "static")]
        values: Vec<LovEntry>,
    },
    Table {
        datasource: String,
        table: String,
        value_column: String,
        label_column: String,
        /// Cascading list (#122): rows are limited to those whose `column` equals the current
        /// value of `item` (an item on the same page). Empty for an independent list.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        parents: Vec<LovParent>,
    },
    /// A list read from a query (schema 1.1): the first selected column is the label, the
    /// second the stored value. Bind variables name items on the same page or `:APP_USER`.
    Query { datasource: String, query: Query },
}

impl Lov {
    /// The datasource a table or query list reads from (`None` for a static list).
    #[must_use]
    pub fn datasource(&self) -> Option<&str> {
        match self {
            Self::Static { .. } => None,
            Self::Table { datasource, .. } | Self::Query { datasource, .. } => Some(datasource),
        }
    }

    /// Names of the page items this list depends on: the parents of a cascading table list
    /// and the item bind variables of a query list (`:APP_USER` is not an item). In order,
    /// without duplicates; names that are not items on `page` are left out.
    #[must_use]
    pub fn depends_on(&self, page: &Page) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut add = |name: &str| {
            if !out.iter().any(|n| n == name) {
                out.push(name.to_owned());
            }
        };
        match self {
            Self::Static { .. } => {}
            Self::Table { parents, .. } => {
                for p in parents {
                    if page.all_items().any(|i| i.name == p.item) {
                        add(&p.item);
                    }
                }
            }
            Self::Query { query, .. } => {
                for bind in query.binds() {
                    if let Some(item) = page.item_for_bind(&bind) {
                        add(&item.name);
                    }
                }
            }
        }
        out
    }
}

impl Query {
    /// Bind variable names (uppercase, without the colon) in order of first appearance.
    /// A SQL statement that does not parse has none.
    #[must_use]
    pub fn binds(&self) -> Vec<String> {
        match self {
            Self::Sql(sql) => crate::sql::check(sql.dialect, &sql.statement)
                .map(|c| c.binds)
                .unwrap_or_default(),
            Self::QueryBuilder(b) => {
                let mut out: Vec<String> = Vec::new();
                for f in &b.filters {
                    if let Some(bind) = &f.bind {
                        let name = bind.trim_start_matches(':').to_ascii_uppercase();
                        if !out.contains(&name) {
                            out.push(name);
                        }
                    }
                }
                out
            }
        }
    }
}

/// One parent of a cascading table list: the child's `column` must equal `item`'s value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LovParent {
    pub item: String,
    pub column: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LovEntry {
    pub value: serde_json::Value,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Button {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub action: ButtonAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_page: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<ButtonStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization: Option<Authorization>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonAction {
    Save,
    Submit,
    Delete,
    Cancel,
    Navigate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonStyle {
    Primary,
    Secondary,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Validation {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: ValidationType,
    pub item: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationType {
    Required,
    MinLength,
    MaxLength,
    GreaterThan,
    LessThan,
    Range,
    Pattern,
    Email,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DynamicAction {
    pub id: String,
    pub event: ActionEvent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<ActionCondition>,
    pub execute: Vec<ActionStep>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionEvent {
    Click,
    Change,
    Submit,
    Load,
    BeforeSave,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionCondition {
    pub operator: ConditionOperator,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConditionOperator {
    Equals,
    NotEquals,
    GreaterThan,
    LessThan,
    IsNull,
    IsNotNull,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionStep {
    #[serde(rename = "type")]
    pub kind: ActionStepType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
    /// Step `plugin` (schema 1.7, E12-001): the id of an installed action plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
    /// Step `plugin`: the plugin action to run, as its manifest names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// Step `plugin`: the action's inputs, each a page item (`bind`) or a constant (`value`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<String, PluginInput>,
}

impl ActionStep {
    /// A step without the plugin fields.
    #[must_use]
    pub fn new(
        kind: ActionStepType,
        target: Option<String>,
        value: Option<serde_json::Value>,
    ) -> Self {
        Self {
            kind,
            target,
            value,
            plugin: None,
            action: None,
            inputs: BTreeMap::new(),
        }
    }
}

/// One input of a plugin step (schema 1.7): exactly one of a page item, by its qualified
/// bind name (`P10_PHONE`, or `APP_USER`), or a constant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionStepType {
    Show,
    Hide,
    SetValue,
    Enable,
    Disable,
    Refresh,
    Navigate,
    Submit,
    Alert,
    ExecuteQuery,
    /// Calls an installed action plugin after a successful submit (schema 1.7, E12-001).
    Plugin,
}

impl ActionStepType {
    /// Steps that operate on a specific item or region and therefore need a `target`.
    #[must_use]
    pub fn requires_target(self) -> bool {
        matches!(
            self,
            Self::Show
                | Self::Hide
                | Self::SetValue
                | Self::Enable
                | Self::Disable
                | Self::Refresh
                | Self::Navigate
                | Self::ExecuteQuery
        )
    }
}

/// An approval workflow (E09-001): moves one row of a table through approval steps to a
/// terminal step. See `workflow.rs` for the step graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub subject: WorkflowSubject,
    pub start: WorkflowStart,
    pub steps: Vec<WorkflowStep>,
    /// Status written when an approver returns the request to its initiator (E09-002).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_status: Option<String>,
    /// Status written when the initiator cancels a running request (E09-002).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_status: Option<String>,
}

/// The table row a workflow instance approves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowSubject {
    pub datasource: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub table: String,
    pub primary_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_column: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowStart {
    pub step: String,
    /// Roles allowed to start an instance; empty = any signed-in user of the application.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowStep {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: WorkflowStepType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<WorkflowAssignee>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_approve: Option<WorkflowNext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_reject: Option<WorkflowNext>,
    /// Approval steps: due date and escalation of the step's task (E09-009).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sla: Option<WorkflowSla>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<WorkflowOutcome>,
}

/// Service level of an approval step (E09-009): the task is due `due_in` after it is created;
/// once overdue it is marked so and, with `escalate_to`, reassigned. The schema allows only a
/// role or named users as `escalate_to` (not a column of the row).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowSla {
    /// `48h` or `2d`.
    pub due_in: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalate_to: Option<WorkflowAssignee>,
}

impl WorkflowSla {
    /// Longest `due_in` publish accepts.
    pub const MAX_SECONDS: i64 = 365 * 86_400;

    /// `due_in` in seconds, or `None` when it is not `<n>h` / `<n>d` with n ≥ 1.
    #[must_use]
    pub fn due_in_seconds(&self) -> Option<i64> {
        let text = self.due_in.as_str();
        let (number, unit) = text.split_at(text.len().checked_sub(1)?);
        let n: i64 = number.parse().ok().filter(|n| *n > 0)?;
        match unit {
            "h" => n.checked_mul(3_600),
            "d" => n.checked_mul(86_400),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowStepType {
    Approval,
    Terminal,
}

/// Result of a terminal step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowOutcome {
    Approved,
    Rejected,
}

/// Who may act on an approval step. The schema allows exactly one key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum WorkflowAssignee {
    /// Every user holding this application role.
    Role { role: String },
    /// These platform users.
    Users { users: Vec<String> },
    /// The user named in this column of the subject row.
    Column { column: String },
}

/// The next step: one step id, or routes tried in order (the last one is the default).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum WorkflowNext {
    Step(String),
    Routes(Vec<WorkflowRoute>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowRoute {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<WorkflowCondition>,
    pub next: String,
}

/// Compares a column of the subject row with a constant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowCondition {
    pub column: String,
    pub operator: ConditionOperator,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
}
