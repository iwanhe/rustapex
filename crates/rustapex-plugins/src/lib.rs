//! Action plugins over HTTP (E12-001, ADR-0039).
//!
//! A plugin is a service outside the platform that offers actions, such as sending a WhatsApp
//! message or an email. Its manifest ([`Manifest`]) declares the actions with their inputs,
//! the RustAPEX versions it works with, the hosts its endpoint may be on and the permissions
//! it needs. An administrator installs it with an endpoint and grants permissions (never more
//! than declared); applications call its actions from dynamic action steps of type `plugin`
//! (metadata schema 1.7), which run after a successful page submit.
//!
//! Each call is an invocation: a row in `plugin_invocations` with the request body fixed when
//! the step ran, and an [`INVOKE_JOB`] that sends it, signed like a Standard Webhooks request
//! with the plugin's secret, through `rustapex-outbound`. A plugin receives only what it was
//! granted: page item values with `item_values`, the signed-in user with `user_identity`.
//! Both are checked when an application is published ([`check_steps`]), when the step runs
//! ([`invocations_for`]) and again before every request ([`PluginStore::outgoing`]).
//!
//! An application job (schema 1.11, ADR-0049) may call a plugin action too: its `plugin`
//! process is checked on publish ([`check_jobs`]) and queues one invocation per run
//! ([`job_invocation`]), with the job's parameters as the bound inputs.

mod manifest;
mod store;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rustapex_metadata::model::{ActionStepType, ApplicationDefinition, JobProcess, Page};
use rustapex_metadata::{Issue, IssueKind};
use serde_json::{Value as Json, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

pub use manifest::{
    ActionSpec, InputSpec, InputType, MANIFEST_VERSION, Manifest, PluginPermission, PluginType,
    is_plugin_id,
};
pub use store::{Install, Invocation, NewInvocation, Outgoing, Plugin, PluginPatch, PluginStore};

/// Sends one invocation. Payload `{"invocation_id": "…", "needs": ["item_values", …]}`.
pub const INVOKE_JOB: &str = "plugin.invoke";
/// Attempts per invocation: about 21 minutes of retries with the default backoff.
pub const INVOCATION_ATTEMPTS: i32 = 8;
/// Most plugins one server may have installed.
pub const MAX_PLUGINS: i64 = 50;
/// The `type` of every request body.
pub const EVENT_TYPE: &str = "plugin.action";

/// Why a plugin operation failed.
#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    #[error("{0}")]
    Invalid(String),
    #[error("plugin not found")]
    NotFound,
    #[error("{0}")]
    Conflict(String),
    #[error("could not generate a secret")]
    Random,
    #[error("could not queue the invocation: {0}")]
    Queue(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

impl From<rustapex_jobs::JobError> for PluginError {
    fn from(e: rustapex_jobs::JobError) -> Self {
        match e {
            rustapex_jobs::JobError::Database(d) => Self::Database(d),
            other => Self::Queue(other.to_string()),
        }
    }
}

/// The plugin ids the definition's plugin steps and plugin jobs name.
#[must_use]
pub fn referenced_plugins(def: &ApplicationDefinition) -> Vec<String> {
    let mut ids: BTreeSet<&str> = def
        .pages
        .iter()
        .flat_map(|p| &p.actions)
        .flat_map(|a| &a.execute)
        .filter(|s| s.kind == ActionStepType::Plugin)
        .filter_map(|s| s.plugin.as_deref())
        .collect();
    ids.extend(def.jobs.iter().filter_map(|j| match &j.process {
        JobProcess::Plugin { plugin, .. } => Some(plugin.as_str()),
        _ => None,
    }));
    ids.into_iter().map(str::to_owned).collect()
}

fn plugin_issue(path: String, message: String) -> Issue {
    Issue {
        kind: IssueKind::Plugin,
        path,
        message,
    }
}

/// What publishing needs of the plugin steps: each plugin is installed and enabled here,
/// offers the action, takes the inputs given (required ones included, constants of the
/// right type), and was granted what the bound inputs need. `installed` holds the
/// installed plugins the steps name (see [`referenced_plugins`]).
#[must_use]
pub fn check_steps(def: &ApplicationDefinition, installed: &HashMap<String, Plugin>) -> Vec<Issue> {
    let mut issues = Vec::new();
    for (pi, page) in def.pages.iter().enumerate() {
        for (ai, action) in page.actions.iter().enumerate() {
            for (si, step) in action.execute.iter().enumerate() {
                if step.kind != ActionStepType::Plugin {
                    continue;
                }
                let spath = format!("/pages/{pi}/actions/{ai}/execute/{si}");
                let (Some(id), Some(action_id)) = (&step.plugin, &step.action) else {
                    continue;
                };
                let Some(plugin) = installed.get(id) else {
                    issues.push(plugin_issue(
                        format!("{spath}/plugin"),
                        format!("plugin `{id}` is not installed on this server"),
                    ));
                    continue;
                };
                if !plugin.enabled {
                    issues.push(plugin_issue(
                        format!("{spath}/plugin"),
                        format!("plugin `{id}` is disabled on this server"),
                    ));
                }
                let Some(spec) = plugin.manifest.action(action_id) else {
                    issues.push(plugin_issue(
                        format!("{spath}/action"),
                        format!(
                            "plugin `{id}` {} has no action `{action_id}`",
                            plugin.version
                        ),
                    ));
                    continue;
                };
                for (name, input) in &step.inputs {
                    let ipath = format!("{spath}/inputs/{name}");
                    let Some(want) = spec.input(name) else {
                        issues.push(plugin_issue(
                            ipath,
                            format!("action `{action_id}` of `{id}` takes no input `{name}`"),
                        ));
                        continue;
                    };
                    if let Some(bind) = &input.bind {
                        let needed = needed_for_bind(bind);
                        if !plugin.has(needed) {
                            issues.push(plugin_issue(
                                format!("{ipath}/bind"),
                                format!(
                                    "plugin `{id}` is not granted `{}`, so it cannot receive :{}",
                                    needed.as_str(),
                                    bind.trim_start_matches(':').to_ascii_uppercase()
                                ),
                            ));
                        }
                    }
                    if let Some(value) = &input.value
                        && let Err(e) = want.coerce(value)
                    {
                        issues.push(plugin_issue(format!("{ipath}/value"), e));
                    }
                }
                for want in spec.inputs.iter().filter(|i| i.required) {
                    if !step.inputs.contains_key(&want.name) {
                        issues.push(plugin_issue(
                            format!("{spath}/inputs"),
                            format!("action `{action_id}` of `{id}` needs input `{}`", want.name),
                        ));
                    }
                }
            }
        }
    }
    issues
}

/// What publishing needs of the plugin jobs (ADR-0049): as for plugin steps, the plugin is
/// installed and enabled, offers the action and takes the inputs given (required ones included,
/// constants of the right type), and an input bound to a job parameter needs `item_values`.
#[must_use]
pub fn check_jobs(def: &ApplicationDefinition, installed: &HashMap<String, Plugin>) -> Vec<Issue> {
    let mut issues = Vec::new();
    for job in &def.jobs {
        let JobProcess::Plugin {
            plugin: id,
            action: action_id,
            inputs,
        } = &job.process
        else {
            continue;
        };
        let ppath = format!("/jobs[{}]/process", job.id);
        let Some(plugin) = installed.get(id) else {
            issues.push(plugin_issue(
                format!("{ppath}/plugin"),
                format!("plugin `{id}` is not installed on this server"),
            ));
            continue;
        };
        if !plugin.enabled {
            issues.push(plugin_issue(
                format!("{ppath}/plugin"),
                format!("plugin `{id}` is disabled on this server"),
            ));
        }
        let Some(spec) = plugin.manifest.action(action_id) else {
            issues.push(plugin_issue(
                format!("{ppath}/action"),
                format!(
                    "plugin `{id}` {} has no action `{action_id}`",
                    plugin.version
                ),
            ));
            continue;
        };
        for (name, input) in inputs {
            let ipath = format!("{ppath}/inputs/{name}");
            let Some(want) = spec.input(name) else {
                issues.push(plugin_issue(
                    ipath,
                    format!("action `{action_id}` of `{id}` takes no input `{name}`"),
                ));
                continue;
            };
            if input.parameter.is_some() && !plugin.has(PluginPermission::ItemValues) {
                issues.push(plugin_issue(
                    format!("{ipath}/parameter"),
                    format!(
                        "plugin `{id}` is not granted `item_values`, so it cannot receive job parameters"
                    ),
                ));
            }
            if let Some(value) = &input.value
                && let Err(e) = want.coerce(value)
            {
                issues.push(plugin_issue(format!("{ipath}/value"), e));
            }
        }
        for want in spec.inputs.iter().filter(|i| i.required) {
            if !inputs.contains_key(&want.name) {
                issues.push(plugin_issue(
                    format!("{ppath}/inputs"),
                    format!("action `{action_id}` of `{id}` needs input `{}`", want.name),
                ));
            }
        }
    }
    issues
}

/// One run of an application job, for [`job_invocation`].
#[derive(Debug, Clone)]
pub struct JobRun<'a> {
    pub application_id: Uuid,
    pub application: &'a str,
    /// The job's id in the metadata.
    pub job: &'a str,
    /// Who runs it: `job:<id>` for a scheduled run, the caller for a queued one.
    pub user: Submitter<'a>,
    /// The job's parameters, checked and typed.
    pub parameters: &'a BTreeMap<String, Json>,
}

/// The invocation one run of a plugin job queues, or why none can be sent: the plugin is
/// gone or disabled, the action or an input no longer fits, or a job parameter would go to a
/// plugin no longer granted `item_values`. The run fails with that reason.
pub fn job_invocation(
    run: &JobRun<'_>,
    process: &JobProcess,
    installed: &HashMap<String, Plugin>,
) -> Result<NewInvocation, String> {
    let JobProcess::Plugin {
        plugin: id,
        action: action_id,
        inputs: given,
    } = process
    else {
        return Err("not a plugin process".to_owned());
    };
    let plugin = installed
        .get(id)
        .filter(|p| p.enabled)
        .ok_or_else(|| format!("plugin `{id}` is not installed or is disabled"))?;
    let spec = plugin
        .manifest
        .action(action_id)
        .ok_or_else(|| format!("plugin `{id}` has no action `{action_id}`"))?;
    let mut needs = BTreeSet::from([PluginPermission::OutboundHttp]);
    let mut inputs = serde_json::Map::new();
    for (name, input) in given {
        let want = spec
            .input(name)
            .ok_or_else(|| format!("action `{action_id}` of `{id}` takes no input `{name}`"))?;
        let raw = match (&input.parameter, &input.value) {
            (Some(p), _) => {
                needs.insert(PluginPermission::ItemValues);
                if !plugin.has(PluginPermission::ItemValues) {
                    return Err(format!("plugin `{id}` is not granted `item_values`"));
                }
                run.parameters.get(p).cloned().unwrap_or(Json::Null)
            }
            (None, Some(v)) => v.clone(),
            (None, None) => Json::Null,
        };
        inputs.insert(name.clone(), want.coerce(&raw)?);
    }
    if let Some(missing) = spec
        .inputs
        .iter()
        .find(|i| i.required && inputs.get(&i.name).is_none_or(Json::is_null))
    {
        return Err(format!("required input `{}` is empty", missing.name));
    }
    let mut data = json!({
        "plugin": id,
        "plugin_version": plugin.version,
        "action": action_id,
        "inputs": inputs,
        "application": run.application,
        "job": run.job,
        "operation": "job",
    });
    if plugin.has(PluginPermission::UserIdentity) {
        needs.insert(PluginPermission::UserIdentity);
        if let Some(map) = data.as_object_mut() {
            map.insert(
                "user".to_owned(),
                json!({ "username": run.user.username, "email": run.user.email }),
            );
        }
    }
    Ok(NewInvocation {
        plugin_id: id.clone(),
        action: action_id.clone(),
        application_id: run.application_id,
        page_id: format!("job:{}", run.job),
        payload: json!({
            "type": EVENT_TYPE,
            "timestamp": OffsetDateTime::now_utc().format(&Rfc3339).unwrap_or_default(),
            "data": data,
        }),
        created_by: run.user.username.to_owned(),
        needs,
    })
}

/// The permission a bound input needs: `user_identity` for `APP_USER`, else `item_values`.
#[must_use]
pub fn needed_for_bind(bind: &str) -> PluginPermission {
    if rustapex_metadata::is_application_bind(bind) {
        PluginPermission::UserIdentity
    } else {
        PluginPermission::ItemValues
    }
}

/// Who submitted the page, as a plugin granted `user_identity` sees them.
#[derive(Debug, Clone)]
pub struct Submitter<'a> {
    pub username: &'a str,
    pub email: Option<&'a str>,
}

/// The context of one page submit, for [`invocations_for`].
#[derive(Debug, Clone)]
pub struct SubmitContext<'a> {
    pub application_id: Uuid,
    pub application: &'a str,
    pub page: &'a Page,
    /// `create`, `update` or `none` (a page without a form).
    pub operation: &'a str,
    pub user: Submitter<'a>,
    /// The page's item values after the submit, by item name.
    pub values: &'a BTreeMap<String, Json>,
}

/// The invocations a successful submit queues: one per `plugin` step of the page's `submit`
/// actions whose condition holds, for plugins that are installed and enabled. A step whose
/// plugin, action or inputs no longer fit what is installed (it changed after publishing) is
/// left out and reported in the second list, as is a step that needs a permission the plugin
/// is no longer granted: nothing is sent without it.
#[must_use]
pub fn invocations_for(
    ctx: &SubmitContext<'_>,
    installed: &HashMap<String, Plugin>,
) -> (Vec<NewInvocation>, Vec<String>) {
    let mut out = Vec::new();
    let mut skipped = Vec::new();
    let page = ctx.page;
    for action in page.actions.iter().filter(|a| {
        a.event == rustapex_metadata::model::ActionEvent::Submit
            && rustapex_metadata::actions::condition_holds_for(a, ctx.values)
    }) {
        for step in action
            .execute
            .iter()
            .filter(|s| s.kind == ActionStepType::Plugin)
        {
            let (Some(id), Some(action_id)) = (&step.plugin, &step.action) else {
                continue;
            };
            let what = format!("{}: plugin `{id}` action `{action_id}`", action.id);
            let Some(plugin) = installed.get(id).filter(|p| p.enabled) else {
                skipped.push(format!("{what}: not installed or disabled"));
                continue;
            };
            let Some(spec) = plugin.manifest.action(action_id) else {
                skipped.push(format!("{what}: the plugin has no such action"));
                continue;
            };
            let mut needs = BTreeSet::from([PluginPermission::OutboundHttp]);
            let mut inputs = serde_json::Map::new();
            let mut problem = None;
            for (name, input) in &step.inputs {
                let Some(want) = spec.input(name) else {
                    problem = Some(format!("input `{name}` is not taken"));
                    break;
                };
                let raw = match (&input.bind, &input.value) {
                    (Some(bind), _) => {
                        let needed = needed_for_bind(bind);
                        needs.insert(needed);
                        if !plugin.has(needed) {
                            problem = Some(format!("`{}` is not granted", needed.as_str()));
                            break;
                        }
                        if needed == PluginPermission::UserIdentity {
                            json!(ctx.user.username)
                        } else {
                            page.item_for_bind(bind)
                                .and_then(|item| ctx.values.get(&item.name))
                                .cloned()
                                .unwrap_or(Json::Null)
                        }
                    }
                    (None, Some(value)) => value.clone(),
                    (None, None) => Json::Null,
                };
                match want.coerce(&raw) {
                    Ok(v) => {
                        inputs.insert(name.clone(), v);
                    }
                    Err(e) => {
                        problem = Some(e);
                        break;
                    }
                }
            }
            if problem.is_none()
                && let Some(missing) = spec
                    .inputs
                    .iter()
                    .find(|i| i.required && inputs.get(&i.name).is_none_or(Json::is_null))
            {
                problem = Some(format!("required input `{}` is empty", missing.name));
            }
            if let Some(problem) = problem {
                skipped.push(format!("{what}: {problem}"));
                continue;
            }
            let user = plugin.has(PluginPermission::UserIdentity).then(|| {
                needs.insert(PluginPermission::UserIdentity);
                json!({ "username": ctx.user.username, "email": ctx.user.email })
            });
            let mut data = json!({
                "plugin": id,
                "plugin_version": plugin.version,
                "action": action_id,
                "inputs": inputs,
                "application": ctx.application,
                "page": page.id,
                "operation": ctx.operation,
            });
            if let (Some(user), Some(map)) = (user, data.as_object_mut()) {
                map.insert("user".to_owned(), user);
            }
            out.push(NewInvocation {
                plugin_id: id.clone(),
                action: action_id.clone(),
                application_id: ctx.application_id,
                page_id: page.id.clone(),
                payload: json!({
                    "type": EVENT_TYPE,
                    "timestamp": OffsetDateTime::now_utc().format(&Rfc3339).unwrap_or_default(),
                    "data": data,
                }),
                created_by: ctx.user.username.to_owned(),
                needs,
            });
        }
    }
    (out, skipped)
}
