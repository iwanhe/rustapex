//! Maps each APEX component to RustAPEX and puts it in one of the report's categories.

use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

use crate::parse::Call;

/// Where a component stands in a migration to RustAPEX.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// Maps to a RustAPEX component as it is.
    Supported,
    /// Maps, with a change the importer or a developer makes (a rewritten bind, a dropped
    /// template, a read-only form on Oracle).
    WithChanges,
    /// Needs a developer: PL/SQL and APEX API calls are not converted.
    Manual,
    /// RustAPEX has nothing to map it to.
    Unsupported,
    /// Needs a security review before the application goes live.
    SecurityReview,
}

impl Category {
    pub const ALL: [Category; 5] = [
        Category::Supported,
        Category::WithChanges,
        Category::Manual,
        Category::Unsupported,
        Category::SecurityReview,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::Supported => "Fully supported",
            Category::WithChanges => "Supported with changes",
            Category::Manual => "Manual conversion",
            Category::Unsupported => "Unsupported",
            Category::SecurityReview => "Security review",
        }
    }
}

/// One component of the export and what becomes of it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Finding {
    pub category: Category,
    /// The kind of component: `application`, `page`, `region`, `item`, `button`, `validation`,
    /// `process`, `computation`, `dynamic_action`, `lov`, `authorization`, `authentication`,
    /// `navigation`, `application_process`, `application_item`, `plugin`, `web_source`,
    /// `automation`, `theme`, `other`.
    pub object: String,
    /// The APEX type of the component (`NATIVE_IR`, `NATIVE_PLSQL`, …), when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apex_type: Option<String>,
    /// Its APEX name (or id when it has no name).
    pub name: String,
    /// The page it is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u64>,
    /// What it becomes in RustAPEX (`region:interactive_report`, `item:select`, …).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Why it is in this category, and what to do.
    pub message: String,
    /// Where the component starts in the export.
    pub file: String,
    pub line: u32,
}

/// What the export says about the application.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct ApplicationInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    /// The APEX release that wrote the export (`23.2.0`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apex_release: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub pages: usize,
}

#[derive(Default)]
struct Context {
    /// Page items by page.
    items: BTreeMap<u64, BTreeSet<String>>,
    /// Application items.
    app_items: BTreeSet<String>,
    /// Regions by id: (page, kind).
    regions: BTreeMap<String, (Option<u64>, String)>,
    /// Dynamic action events by id: (page, name).
    events: BTreeMap<String, (Option<u64>, String)>,
}

/// Page of each call: the page whose `create_page` came last in the same file, unless the call
/// names its page (`p_page_id`, older exports).
pub(crate) fn pages_of(calls: &[Call]) -> Vec<Option<u64>> {
    let mut current: Option<(String, u64)> = None;
    calls
        .iter()
        .map(|c| {
            if c.procedure == "create_page" {
                current = c.number("id").map(|id| (c.file.clone(), id));
                return current.as_ref().map(|(_, id)| *id);
            }
            if let Some(page) = c.number("page_id").or_else(|| c.number("flow_step_id")) {
                return Some(page);
            }
            match &current {
                Some((file, id)) if *file == c.file && is_page_component(&c.procedure) => Some(*id),
                _ => None,
            }
        })
        .collect()
}

fn is_page_component(procedure: &str) -> bool {
    matches!(
        procedure,
        "create_page_plug"
            | "create_report_region"
            | "create_page_item"
            | "create_page_button"
            | "create_page_validation"
            | "create_page_process"
            | "create_page_computation"
            | "create_page_branch"
            | "create_page_da_event"
            | "create_page_da_action"
            | "create_worksheet"
            | "create_worksheet_column"
            | "create_interactive_grid"
            | "create_region_column"
            | "create_jet_chart"
            | "create_jet_chart_series"
            | "create_jet_chart_axis"
            | "create_card"
            | "create_report_columns"
            | "create_region_column_group"
    )
}

/// Analyses the calls of an export, in file order.
pub fn analyze(calls: &[Call]) -> (ApplicationInfo, Vec<Finding>) {
    let pages = pages_of(calls);
    let mut ctx = Context::default();
    let mut info = ApplicationInfo::default();
    for (c, page) in calls.iter().zip(&pages) {
        match c.procedure.as_str() {
            "create_page_item" => {
                if let (Some(page), Some(name)) = (page, c.text("name")) {
                    ctx.items
                        .entry(*page)
                        .or_default()
                        .insert(name.to_ascii_uppercase());
                }
            }
            "create_flow_item" => {
                if let Some(name) = c.text("name") {
                    ctx.app_items.insert(name.to_ascii_uppercase());
                }
            }
            "create_page_plug" | "create_report_region" => {
                if let Some(id) = c.text("id") {
                    let kind = c
                        .flag("plug_source_type")
                        .unwrap_or_else(|| "NATIVE_STATIC".to_owned());
                    ctx.regions.insert(id, (*page, kind));
                }
            }
            "create_page_da_event" => {
                if let Some(id) = c.text("id") {
                    ctx.events
                        .insert(id, (*page, c.text("name").unwrap_or_default()));
                }
            }
            "import_begin" => {
                info.apex_release = c.text("release");
                info.id = c.number("default_application_id");
                info.owner = c.text("default_owner");
            }
            "create_flow" => {
                info.name = c.text("name");
                info.alias = c.text("alias");
                if info.id.is_none() {
                    info.id = c.number("id");
                }
            }
            "create_page" => info.pages += 1,
            _ => {}
        }
    }

    let mut out = Vec::new();
    let mut themes = false;
    for (c, page) in calls.iter().zip(&pages) {
        let mut f = |category: Category,
                     object: &str,
                     apex_type: Option<String>,
                     name: String,
                     target: Option<&str>,
                     message: String| {
            out.push(Finding {
                category,
                object: object.to_owned(),
                apex_type,
                name,
                page: *page,
                target: target.map(str::to_owned),
                message,
                file: c.file.clone(),
                line: c.line,
            });
        };
        let name = |key: &str| {
            c.text(key)
                .or_else(|| c.text("id"))
                .unwrap_or_else(|| "(unnamed)".to_owned())
        };
        match c.procedure.as_str() {
            "create_flow" => {
                f(
                    Category::Supported,
                    "application",
                    None,
                    name("name"),
                    Some("application"),
                    "becomes the application: id, name, slug from the alias, version".to_owned(),
                );
            }
            "create_page" => page_finding(c, &mut f),
            "create_page_plug" | "create_report_region" => region_finding(c, *page, &ctx, &mut f),
            "create_page_item" => item_finding(c, *page, &ctx, &mut f),
            "create_page_button" => button_finding(c, &mut f),
            "create_page_validation" => validation_finding(c, *page, &ctx, &mut f),
            "create_page_process" => process_finding(c, &mut f),
            "create_page_computation" => {
                let kind = c.flag("computation_type");
                let (category, message) = match kind.as_deref() {
                    Some("STATIC_ASSIGNMENT") | Some("ITEM_VALUE") => (Category::WithChanges, "becomes the item's default or a set_value step".to_owned()),
                    _ => (Category::Manual, "computations with SQL or PL/SQL are not converted; set the value with a dynamic action or the item's source".to_owned()),
                };
                f(category, "computation", kind, name("computation_item"), Some("item:default"), message);
            }
            "create_page_da_action" => da_finding(c, &ctx, &mut f),
            "create_list_of_values" => lov_finding(c, *page, &ctx, &mut f),
            "create_security_scheme" => {
                let kind = c.flag("scheme_type");
                f(
                    Category::SecurityReview,
                    "authorization",
                    kind,
                    name("name"),
                    Some("application.security.roles"),
                    "an authorization scheme becomes a role (or a row policy); review who holds it, because PL/SQL conditions are not converted".to_owned(),
                );
            }
            "create_acl_role" => f(
                Category::Supported,
                "authorization",
                Some("ACL_ROLE".to_owned()),
                name("static_id"),
                Some("application.security.roles"),
                "an application role becomes a RustAPEX role; assign users again".to_owned(),
            ),
            "create_authentication" => {
                let kind = c.flag("scheme_type");
                let message = match kind.as_deref() {
                    Some("NATIVE_APEX_ACCOUNTS") | Some("NATIVE_DB_ACCOUNTS") => "RustAPEX signs users in itself (local accounts, OIDC); create the users, passwords are not exported",
                    Some("NATIVE_IAS_SSO") | Some("NATIVE_SOCIAL") => "maps to RustAPEX's OpenID Connect sign-in; register the client again",
                    _ => "custom or LDAP sign-in is not converted; choose a RustAPEX sign-in and review it",
                };
                f(Category::SecurityReview, "authentication", kind, name("name"), Some("application.security"), message.to_owned());
            }
            "create_list" => {
                let n = name("name");
                let nav = n.to_ascii_lowercase().contains("navigation");
                f(
                    if nav { Category::Supported } else { Category::WithChanges },
                    "navigation",
                    None,
                    n,
                    Some(if nav { "application.navigation" } else { "region:region" }),
                    if nav { "becomes the application menu".to_owned() } else { "a list becomes a menu or links in a region".to_owned() },
                );
            }
            "create_flow_process" => f(
                Category::Manual,
                "application_process",
                c.flag("process_type"),
                name("process_name"),
                None,
                "application processes run PL/SQL; rewrite as a REST endpoint, a job or a workflow step".to_owned(),
            ),
            "create_flow_item" => f(
                Category::WithChanges,
                "application_item",
                None,
                name("name"),
                None,
                "RustAPEX has no application items; keep the value in a page item or the user's session (APP_USER)".to_owned(),
            ),
            "create_flow_computation" => f(
                Category::Manual,
                "application_process",
                c.flag("computation_type"),
                name("computation_item"),
                None,
                "application computations are not converted".to_owned(),
            ),
            "create_plugin" => f(
                Category::Unsupported,
                "plugin",
                c.flag("plugin_type"),
                name("name"),
                Some("plugins"),
                "APEX plug-ins (PL/SQL and JavaScript) do not run in RustAPEX; rewrite as a RustAPEX plugin".to_owned(),
            ),
            "create_web_source_module" | "create_remote_server" | "create_restful_module" => f(
                Category::Unsupported,
                "web_source",
                None,
                name("name"),
                Some("outbound"),
                "REST data sources and RESTful services are not imported; declare outbound calls or a REST API by hand".to_owned(),
            ),
            "create_automation" | "create_task_def" | "create_workflow" => f(
                Category::Manual,
                "automation",
                c.flag("trigger_type"),
                name("name"),
                Some("workflow"),
                "automations, approvals and workflows become RustAPEX jobs or workflows by hand".to_owned(),
            ),
            "create_app_static_file" | "create_workspace_static_file" => f(
                Category::Unsupported,
                "other",
                None,
                name("file_name"),
                None,
                "static files (often JavaScript or CSS) are not used; RustAPEX renders its own components".to_owned(),
            ),
            p if (p == "create_theme" || p.ends_with("_template")) && !themes => {
                themes = true;
                    f(
                        Category::WithChanges,
                        "theme",
                        None,
                        "themes and templates".to_owned(),
                        Some("application.theme"),
                        "APEX themes and templates are replaced by the RustAPEX theme; template options are dropped".to_owned(),
                    );
            }
            _ => {}
        }
        // Security findings that come on top of the component's own category.
        security_findings(c, *page, &mut out);
    }
    (info, out)
}

type Emit<'a> = dyn FnMut(Category, &str, Option<String>, String, Option<&str>, String) + 'a;

fn page_finding(c: &Call, f: &mut Emit<'_>) {
    let mode = c.flag("page_mode");
    let name = c.text("name").unwrap_or_default();
    // `MUST_NOT_BE_PUBLIC_USER` only asks for a signed-in user, which RustAPEX does too.
    let authorization = c
        .text("required_role")
        .filter(|r| !r.eq_ignore_ascii_case("MUST_NOT_BE_PUBLIC_USER"));
    let mut f = |category: Category,
                 object: &str,
                 apex_type: Option<String>,
                 name: String,
                 target: Option<&str>,
                 mut message: String| {
        let category = if authorization.is_some() {
            message.push_str("; its authorization scheme becomes a role");
            category.max(Category::WithChanges)
        } else {
            category
        };
        f(category, object, apex_type, name, target, message);
    };
    if c.text("javascript_code")
        .is_some_and(|s| !s.trim().is_empty())
        || c.text("javascript_code_onload")
            .is_some_and(|s| !s.trim().is_empty())
        || c.text("inline_css").is_some_and(|s| !s.trim().is_empty())
    {
        f(
            Category::WithChanges,
            "page",
            mode,
            name,
            Some("page"),
            "the page's JavaScript and CSS are dropped; use dynamic actions and the theme"
                .to_owned(),
        );
        return;
    }
    match mode.as_deref() {
        Some("MODAL") | Some("NON_MODAL") => f(
            Category::WithChanges,
            "page",
            mode,
            name,
            Some("page:modal"),
            "a dialog page becomes a modal page; dialog templates and close actions change"
                .to_owned(),
        ),
        _ => f(
            Category::Supported,
            "page",
            mode,
            name,
            Some("page"),
            "becomes a page with the same number, name and path".to_owned(),
        ),
    }
}

/// What SQL text needs before it runs in RustAPEX.
struct SqlNotes {
    category: Category,
    notes: Vec<String>,
}

fn sql_notes(sql: &str, page: Option<u64>, ctx: &Context) -> SqlNotes {
    let lower = sql.to_ascii_lowercase();
    let mut category = Category::Supported;
    let mut notes = Vec::new();
    let mut raise = |to: Category, note: String, category: &mut Category| {
        if to > *category {
            *category = to;
        }
        notes.push(note);
    };
    for pkg in ["apex_", "htmldb_", "wwv_flow", "owa_util", "htp."] {
        if lower.contains(pkg) {
            raise(
                Category::Manual,
                format!("calls the APEX/PL/SQL API (`{pkg}…`), which RustAPEX does not have"),
                &mut category,
            );
            break;
        }
    }
    if lower.contains("v('") || lower.contains("nv('") || lower.contains("v(\"") {
        raise(
            Category::WithChanges,
            "reads session state with v(…); use a bind such as :P10_ITEM".to_owned(),
            &mut category,
        );
    }
    if lower.contains("#owner#") || lower.contains("#app_id#") || lower.contains("#workspace") {
        raise(
            Category::WithChanges,
            "uses substitution strings such as #OWNER#; name the schema in the datasource"
                .to_owned(),
            &mut category,
        );
    }
    let mut foreign = BTreeSet::new();
    let chars: Vec<char> = sql.chars().collect();
    let mut i = 0;
    let mut quoted = false;
    while i < chars.len() {
        if chars[i] == '\'' {
            quoted = !quoted;
            i += 1;
            continue;
        }
        if !quoted
            && chars[i] == ':'
            && i + 1 < chars.len()
            && (chars[i + 1].is_ascii_alphabetic())
            && (i == 0 || chars[i - 1] != ':')
        {
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            let bind: String = chars[i + 1..j]
                .iter()
                .collect::<String>()
                .to_ascii_uppercase();
            let on_page = page
                .and_then(|p| ctx.items.get(&p))
                .is_some_and(|items| items.contains(&bind));
            if bind != "APP_USER" && !on_page {
                foreign.insert(bind);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    if !foreign.is_empty() {
        let list: Vec<String> = foreign.into_iter().map(|b| format!(":{b}")).collect();
        raise(
            Category::WithChanges,
            format!(
                "binds {} are not items of this page; RustAPEX binds only the page's items and :APP_USER",
                list.join(", ")
            ),
            &mut category,
        );
    }
    SqlNotes { category, notes }
}

fn region_finding(c: &Call, page: Option<u64>, ctx: &Context, f: &mut Emit<'_>) {
    let kind = c
        .flag("plug_source_type")
        .unwrap_or_else(|| "NATIVE_STATIC".to_owned());
    let name = c
        .text("plug_name")
        .or_else(|| c.text("name"))
        .unwrap_or_else(|| "(unnamed)".to_owned());
    let query_type = c.flag("query_type");
    let source = c
        .text("plug_source")
        .or_else(|| c.text("source"))
        .unwrap_or_default();
    let location = c.flag("location");
    let (mut category, target, mut message): (Category, Option<&str>, String) = match kind.as_str() {
        "NATIVE_IR" => (Category::Supported, Some("region:interactive_report"), "becomes an interactive report".to_owned()),
        "NATIVE_SQL_REPORT" => (Category::Supported, Some("region:report"), "becomes a report".to_owned()),
        "NATIVE_FORM" => (
            Category::WithChanges,
            Some("region:form"),
            "becomes a form; RustAPEX forms write to PostgreSQL, so over an Oracle datasource the form is read-only or its table moves".to_owned(),
        ),
        "NATIVE_IG" => (
            Category::WithChanges,
            Some("region:editable_grid"),
            "becomes an editable grid (PostgreSQL), or a report when the grid is read-only".to_owned(),
        ),
        "NATIVE_JET_CHART" => (Category::Supported, Some("region:chart"), "becomes a bar, line or pie chart; other chart types become bar".to_owned()),
        "NATIVE_CARDS" => (Category::Supported, Some("region:cards"), "becomes a cards region".to_owned()),
        "NATIVE_BREADCRUMB" => (Category::Supported, Some("region:breadcrumb"), "becomes a breadcrumb".to_owned()),
        "NATIVE_STATIC" if source.trim().is_empty() => (
            Category::Supported,
            Some("region:region"),
            "becomes a region that holds the items and regions inside it".to_owned(),
        ),
        "NATIVE_STATIC" => (
            Category::WithChanges,
            Some("region:region"),
            "static content becomes a text region; RustAPEX never renders HTML from metadata, so markup is shown as text".to_owned(),
        ),
        "NATIVE_LIST" => (Category::WithChanges, Some("region:region"), "a list region becomes links or the menu".to_owned()),
        "NATIVE_DISPLAY_SELECTOR" => (Category::WithChanges, Some("region:tabs"), "a display selector becomes tabs".to_owned()),
        "NATIVE_HELP_TEXT" => (Category::WithChanges, Some("region:alert"), "help text becomes an info alert".to_owned()),
        "NATIVE_PLSQL" | "NATIVE_DYNAMIC_CONTENT" => (
            Category::Manual,
            None,
            "PL/SQL dynamic content (htp.p) is not converted; rebuild it as a report or cards region".to_owned(),
        ),
        "NATIVE_FACETED_SEARCH" | "NATIVE_SMART_FILTERS" => (
            Category::WithChanges,
            Some("region:interactive_report"),
            "faceted search becomes the filters of an interactive report".to_owned(),
        ),
        "NATIVE_MAP_REGION" | "NATIVE_CSS_CALENDAR" | "NATIVE_JSTREE" | "NATIVE_URL" => {
            (Category::Unsupported, None, "RustAPEX has no map, calendar, tree or URL region yet".to_owned())
        }
        k if k.starts_with("PLUGIN_") => (Category::Unsupported, Some("plugins"), "region plug-ins do not run in RustAPEX".to_owned()),
        _ => (Category::Unsupported, None, "this region type has no RustAPEX counterpart".to_owned()),
    };
    if matches!(location.as_deref(), Some("WEB_SOURCE") | Some("REMOTE")) {
        category = Category::Unsupported;
        message = "the region reads a REST data source or a remote database; declare a datasource instead".to_owned();
    } else if matches!(query_type.as_deref(), Some("FUNC_BODY_RETURNING_SQL")) {
        category = category.max(Category::Manual);
        message.push_str("; its query is built by a PL/SQL function, which is not converted");
    } else if category < Category::Manual
        && kind != "NATIVE_STATIC"
        && kind != "NATIVE_HELP_TEXT"
        && !source.trim().is_empty()
    {
        let notes = sql_notes(&source, page, ctx);
        if notes.category > category {
            category = notes.category;
        }
        for note in notes.notes {
            message.push_str("; ");
            message.push_str(&note);
        }
    }
    if c.text("plug_required_role").is_some() && category == Category::Supported {
        category = Category::WithChanges;
        message.push_str("; its authorization scheme becomes a role");
    }
    if c.flag("plug_display_condition_type")
        .is_some_and(|t| t.contains("PLSQL") || t.contains("SQL"))
    {
        category = category.max(Category::Manual);
        message.push_str("; its SQL/PL/SQL display condition is not converted");
    }
    f(category, "region", Some(kind), name, target, message);
}

fn item_finding(c: &Call, page: Option<u64>, ctx: &Context, f: &mut Emit<'_>) {
    let kind = c
        .flag("display_as")
        .unwrap_or_else(|| "NATIVE_TEXT_FIELD".to_owned());
    let name = c.text("name").unwrap_or_else(|| "(unnamed)".to_owned());
    let (mut category, target, mut message): (Category, Option<&str>, String) = match kind.as_str() {
        "NATIVE_TEXT_FIELD" => (Category::Supported, Some("item:text"), "becomes a text item".to_owned()),
        "NATIVE_TEXTAREA" => (Category::Supported, Some("item:textarea"), "becomes a textarea".to_owned()),
        "NATIVE_NUMBER_FIELD" => (Category::Supported, Some("item:number"), "becomes a number item".to_owned()),
        "NATIVE_DATE_PICKER" | "NATIVE_DATE_PICKER_APEX" | "NATIVE_DATE_PICKER_JET" => {
            (Category::Supported, Some("item:date"), "becomes a date item; format masks are dropped".to_owned())
        }
        "NATIVE_SELECT_LIST" => (Category::Supported, Some("item:select"), "becomes a select list with its list of values".to_owned()),
        "NATIVE_POPUP_LOV" => (Category::Supported, Some("item:lov"), "becomes a searchable list of values".to_owned()),
        "NATIVE_CHECKBOX" | "NATIVE_SINGLE_CHECKBOX" | "NATIVE_YES_NO" => (Category::Supported, Some("item:checkbox"), "becomes a checkbox".to_owned()),
        "NATIVE_RADIOGROUP" => (Category::WithChanges, Some("item:select"), "a radio group becomes a select list".to_owned()),
        "NATIVE_HIDDEN" => (Category::Supported, Some("item:hidden"), "becomes a hidden item".to_owned()),
        "NATIVE_DISPLAY_ONLY" => (Category::Supported, Some("item:display_only"), "becomes a display-only item".to_owned()),
        "NATIVE_FILE" => (Category::WithChanges, Some("item:file"), "becomes a file item; files move to RustAPEX storage".to_owned()),
        "NATIVE_RICH_TEXT_EDITOR" | "NATIVE_MARKDOWN_EDITOR" => {
            (Category::WithChanges, Some("item:textarea"), "becomes a textarea; markup is kept as text".to_owned())
        }
        "NATIVE_SHUTTLE" | "NATIVE_CHECKBOX_GROUP" | "NATIVE_LIST_MANAGER" | "NATIVE_COMBOBOX" => {
            (Category::WithChanges, Some("item:select"), "a multi-value item becomes a select list; values that held several choices need a child table".to_owned())
        }
        "NATIVE_COLOR_PICKER" | "NATIVE_STAR_RATING" | "NATIVE_PCT_GRAPH" | "NATIVE_IMAGE" | "NATIVE_QRCODE" | "NATIVE_GEOCODED_ADDRESS" => {
            (Category::Unsupported, None, "RustAPEX has no item of this type".to_owned())
        }
        k if k.starts_with("PLUGIN_") => (Category::Unsupported, Some("plugins"), "item plug-ins do not run in RustAPEX".to_owned()),
        _ => (Category::WithChanges, Some("item:text"), "an item of this type becomes a text item".to_owned()),
    };
    if let Some(lov) = c.text("lov").filter(|l| !l.trim().is_empty()) {
        let notes = sql_notes(&lov, page, ctx);
        if lov.trim_start().to_ascii_uppercase().starts_with("STATIC") {
            // `STATIC:Yes;Y,No;N`: becomes static options.
        } else if notes.category > category {
            category = notes.category;
            for note in notes.notes {
                message.push_str("; list of values ");
                message.push_str(&note);
            }
        }
    }
    match c.flag("source_type").as_deref() {
        Some("FUNCTION_BODY")
        | Some("EXPRESSION")
        | Some("PLSQL_EXPRESSION")
        | Some("QUERY")
        | Some("QUERY_COLON") => {
            category = category.max(Category::Manual);
            message.push_str("; its source is SQL or PL/SQL, which is not converted");
        }
        _ => {}
    }
    if c.flag("item_default_type")
        .is_some_and(|t| t.contains("PLSQL") || t.contains("SQL") || t == "FUNCTION_BODY")
    {
        category = category.max(Category::Manual);
        message.push_str("; its default is SQL or PL/SQL, which is not converted");
    }
    f(category, "item", Some(kind), name, target, message);
}

fn button_finding(c: &Call, f: &mut Emit<'_>) {
    let action = c
        .flag("button_action")
        .unwrap_or_else(|| "SUBMIT".to_owned());
    let db = c.flag("database_action");
    let name = c
        .text("button_name")
        .unwrap_or_else(|| "(unnamed)".to_owned());
    let target = match (action.as_str(), db.as_deref()) {
        ("SUBMIT", Some("DELETE")) => "button:delete",
        ("SUBMIT", Some("INSERT") | Some("UPDATE")) => "button:save",
        ("SUBMIT", _) => "button:submit",
        ("REDIRECT_PAGE", _) | ("REDIRECT_APP", _) => "button:navigate",
        ("REDIRECT_URL", _) => "button:navigate",
        ("DEFINED_BY_DA", _) => "button:submit",
        _ => "button:submit",
    };
    let (category, message) = match action.as_str() {
        "SUBMIT" | "REDIRECT_PAGE" => (Category::Supported, "becomes a button with the same action".to_owned()),
        "REDIRECT_URL" | "REDIRECT_APP" => (Category::WithChanges, "a link to a URL or another application becomes a navigate button to a page of this application".to_owned()),
        "DEFINED_BY_DA" => (Category::WithChanges, "its dynamic action is converted with the page's dynamic actions".to_owned()),
        _ => (Category::WithChanges, "becomes a submit button".to_owned()),
    };
    f(
        category,
        "button",
        Some(action),
        name,
        Some(target),
        message,
    );
}

fn validation_finding(c: &Call, page: Option<u64>, ctx: &Context, f: &mut Emit<'_>) {
    let kind = c.flag("validation_type").unwrap_or_default();
    let name = c
        .text("validation_name")
        .unwrap_or_else(|| "(unnamed)".to_owned());
    let language = c.flag("validation2").unwrap_or_default();
    let (mut category, target, mut message): (Category, Option<&str>, String) = match kind.as_str() {
        "ITEM_NOT_NULL" | "ITEM_NOT_NULL_OR_ZERO" => (Category::Supported, Some("validation:required"), "becomes a required validation".to_owned()),
        "REGULAR_EXPRESSION" => (Category::Supported, Some("validation:pattern"), "becomes a pattern validation; check that the expression means the same in JavaScript and Rust regex syntax".to_owned()),
        "ITEM_IS_NUMERIC" | "ITEM_IS_DATE" | "ITEM_IS_TIMESTAMP" => {
            (Category::Supported, None, "is covered by the item's type (number or date), which the server checks".to_owned())
        }
        "EXPRESSION" if language == "SQL" => (Category::WithChanges, None, "a SQL expression becomes a comparison validation (greater_than, range, …) or a database check".to_owned()),
        "EXISTS" | "NOT_EXISTS" | "SQL_EXPRESSION" => (
            Category::WithChanges,
            None,
            "a SQL check becomes a database constraint or a rule on the server; RustAPEX validations do not run SQL".to_owned(),
        ),
        _ => (Category::Manual, None, "PL/SQL validations are not converted".to_owned()),
    };
    if category == Category::WithChanges
        && let Some(sql) = c.text("validation")
    {
        let notes = sql_notes(&sql, page, ctx);
        if notes.category > category {
            category = notes.category;
            for note in notes.notes {
                message.push_str("; ");
                message.push_str(&note);
            }
        }
    }
    f(category, "validation", Some(kind), name, target, message);
}

fn process_finding(c: &Call, f: &mut Emit<'_>) {
    let kind = c
        .flag("process_type")
        .unwrap_or_else(|| "NATIVE_PLSQL".to_owned());
    let name = c
        .text("process_name")
        .unwrap_or_else(|| "(unnamed)".to_owned());
    let (category, target, message): (Category, Option<&str>, &str) = match kind.as_str() {
        "NATIVE_FORM_DML" | "NATIVE_FORM_INIT" | "NATIVE_FORM_FETCH" | "NATIVE_FORM_PROCESS" => (
            Category::Supported,
            Some("region:form"),
            "is done by the RustAPEX form itself (load, insert, update, delete)",
        ),
        "NATIVE_IG_DML" => (
            Category::Supported,
            Some("region:editable_grid"),
            "is done by the editable grid itself",
        ),
        "NATIVE_CLOSE_WINDOW" => (
            Category::WithChanges,
            Some("dynamic_action:navigate"),
            "closing a dialog becomes navigation back to the calling page",
        ),
        "NATIVE_SESSION_STATE" => (
            Category::WithChanges,
            None,
            "clearing session state happens when the page is opened again",
        ),
        "NATIVE_SEND_EMAIL" => (
            Category::WithChanges,
            Some("workflow:notify"),
            "becomes a notification of a workflow step or a job",
        ),
        "NATIVE_WORKFLOW" | "NATIVE_HUMAN_TASK_CREATE" => (
            Category::Manual,
            Some("workflow"),
            "APEX workflows and approvals become RustAPEX workflows by hand",
        ),
        "NATIVE_INVOKE_API"
        | "NATIVE_WEB_SERVICE"
        | "NATIVE_DATA_LOADING"
        | "NATIVE_EXECUTION_CHAIN" => {
            (Category::Manual, None, "this process type is not converted")
        }
        k if k.starts_with("PLUGIN_") => (
            Category::Unsupported,
            Some("plugins"),
            "process plug-ins do not run in RustAPEX",
        ),
        _ => (
            Category::Manual,
            None,
            "PL/SQL is not converted; move the logic into the database or a RustAPEX workflow or REST endpoint",
        ),
    };
    f(
        category,
        "process",
        Some(kind),
        name,
        target,
        message.to_owned(),
    );
}

fn da_finding(c: &Call, ctx: &Context, f: &mut Emit<'_>) {
    let action = c.flag("action").unwrap_or_default();
    let event = c
        .text("event_id")
        .and_then(|id| ctx.events.get(&id))
        .map(|(_, n)| n.clone());
    let name = match event {
        Some(e) if !e.is_empty() => format!("{e} / {action}"),
        _ => action.clone(),
    };
    let (category, target, message): (Category, Option<&str>, &str) = match action.as_str() {
        "NATIVE_SHOW" => (
            Category::Supported,
            Some("dynamic_action:show"),
            "becomes a show step",
        ),
        "NATIVE_HIDE" => (
            Category::Supported,
            Some("dynamic_action:hide"),
            "becomes a hide step",
        ),
        "NATIVE_ENABLE" => (
            Category::Supported,
            Some("dynamic_action:enable"),
            "becomes an enable step",
        ),
        "NATIVE_DISABLE" => (
            Category::Supported,
            Some("dynamic_action:disable"),
            "becomes a disable step",
        ),
        "NATIVE_REFRESH" => (
            Category::Supported,
            Some("dynamic_action:refresh"),
            "becomes a refresh step",
        ),
        "NATIVE_SUBMIT_PAGE" => (
            Category::Supported,
            Some("dynamic_action:submit"),
            "becomes a submit step",
        ),
        "NATIVE_ALERT" | "NATIVE_CONFIRM" => (
            Category::Supported,
            Some("dynamic_action:alert"),
            "becomes an alert step",
        ),
        "NATIVE_SET_VALUE" => (
            Category::WithChanges,
            Some("dynamic_action:set_value"),
            "becomes a set_value step; values from SQL or PL/SQL become an execute_query step",
        ),
        "NATIVE_CLEAR" => (
            Category::WithChanges,
            Some("dynamic_action:set_value"),
            "clearing becomes a set_value step with an empty value",
        ),
        "NATIVE_DIALOG_CLOSE" | "NATIVE_DIALOG_CANCEL" => (
            Category::WithChanges,
            Some("dynamic_action:navigate"),
            "closing a dialog becomes navigation",
        ),
        "NATIVE_EXECUTE_PLSQL_CODE" => (Category::Manual, None, "PL/SQL code is not converted"),
        "NATIVE_JAVASCRIPT_CODE"
        | "NATIVE_ADD_CLASS"
        | "NATIVE_REMOVE_CLASS"
        | "NATIVE_SET_CSS"
        | "NATIVE_JQUERY" => (
            Category::Unsupported,
            None,
            "RustAPEX runs no custom JavaScript or CSS; use the declarative steps",
        ),
        k if k.starts_with("PLUGIN_") => (
            Category::Unsupported,
            Some("plugins"),
            "dynamic action plug-ins do not run in RustAPEX",
        ),
        _ => (
            Category::WithChanges,
            None,
            "has no exact counterpart; rebuild it from the declarative steps",
        ),
    };
    f(
        category,
        "dynamic_action",
        Some(action),
        name,
        target,
        message.to_owned(),
    );
}

fn lov_finding(c: &Call, page: Option<u64>, ctx: &Context, f: &mut Emit<'_>) {
    let kind = c
        .flag("source_type")
        .unwrap_or_else(|| "LEGACY_SQL".to_owned());
    let name = c.text("lov_name").unwrap_or_else(|| "(unnamed)".to_owned());
    let query = c.text("lov_query").unwrap_or_default();
    let (mut category, mut message) = match kind.as_str() {
        "TABLE" => (
            Category::Supported,
            "becomes a list of values over the table".to_owned(),
        ),
        "SQL" | "LEGACY_SQL" => (
            Category::Supported,
            "becomes a list of values over its query".to_owned(),
        ),
        "STATIC" => (Category::Supported, "becomes static options".to_owned()),
        "FUNC_BODY_RETURNING_SQL" => (
            Category::Manual,
            "its query is built by PL/SQL, which is not converted".to_owned(),
        ),
        "WEB_SOURCE" => (
            Category::Unsupported,
            "a list of values over a REST data source is not imported".to_owned(),
        ),
        _ => (
            Category::WithChanges,
            "becomes a list of values; check its source".to_owned(),
        ),
    };
    if category == Category::Supported && !query.trim().is_empty() {
        let notes = sql_notes(&query, page, ctx);
        if notes.category > category {
            category = notes.category;
        }
        for note in notes.notes {
            message.push_str("; ");
            message.push_str(&note);
        }
    }
    if c.flag("location").as_deref() == Some("STATIC")
        || query
            .trim_start()
            .to_ascii_uppercase()
            .starts_with("STATIC")
    {
        category = Category::Supported;
        message = "becomes static options".to_owned();
        return f(
            category,
            "lov",
            Some("STATIC".to_owned()),
            name,
            Some("lov"),
            message,
        );
    }
    f(category, "lov", Some(kind), name, Some("lov"), message);
}

/// Security findings on any component: public pages, output that is not escaped, SQL built
/// from substitution strings or run dynamically.
fn security_findings(c: &Call, page: Option<u64>, out: &mut Vec<Finding>) {
    let mut add = |object: &str, name: String, message: &str| {
        out.push(Finding {
            category: Category::SecurityReview,
            object: object.to_owned(),
            apex_type: None,
            name,
            page,
            target: None,
            message: message.to_owned(),
            file: c.file.clone(),
            line: c.line,
        });
    };
    let object = match c.procedure.as_str() {
        "create_page" => "page",
        "create_page_plug" | "create_report_region" => "region",
        "create_page_item" => "item",
        "create_worksheet_column" | "create_region_column" | "create_report_columns" => "column",
        "create_page_process" => "process",
        "create_page_validation" => "validation",
        "create_page_computation" => "computation",
        "create_list_of_values" => "lov",
        "create_flow_process" => "application_process",
        "create_page_da_action" => "dynamic_action",
        _ => return,
    };
    let name = [
        "name",
        "plug_name",
        "process_name",
        "validation_name",
        "lov_name",
        "column_alias",
        "db_column_name",
        "computation_item",
        "action",
    ]
    .iter()
    .find_map(|k| c.text(k))
    .or_else(|| c.text("id"))
    .unwrap_or_else(|| "(unnamed)".to_owned());
    if object == "page" && c.flag("page_is_public_y_n").as_deref() == Some("Y") {
        add(
            object,
            name.clone(),
            "the page is public (no sign-in); confirm it should be anonymous in RustAPEX",
        );
    }
    if c.flag("escape_on_http_output").as_deref() == Some("N")
        || c.flag("display_as").as_deref() == Some("WITHOUT_MODIFICATION")
        || c.flag("display_text_as").as_deref() == Some("WITHOUT_MODIFICATION")
    {
        add(
            object,
            name.clone(),
            "output is not escaped in APEX (possible cross-site scripting); RustAPEX always escapes, check the value does not rely on markup",
        );
    }
    // Code: SQL sources, PL/SQL bodies, LOV queries, validation expressions.
    let code: String = [
        "plug_source",
        "source",
        "process_sql_clob",
        "validation",
        "lov_query",
        "lov",
        "computation",
        "attribute_01",
        "plsql_code",
    ]
    .iter()
    .filter_map(|k| c.text(k))
    .collect::<Vec<_>>()
    .join("\n");
    if code.is_empty() {
        return;
    }
    let lower = code.to_ascii_lowercase();
    // Static content is shown as text in RustAPEX, so only code counts.
    let static_text = object == "region"
        && c.flag("plug_source_type")
            .is_none_or(|t| t == "NATIVE_STATIC" || t == "NATIVE_HELP_TEXT");
    if !static_text && has_substitution(&code) {
        add(
            object,
            name.clone(),
            "SQL or PL/SQL contains a substitution string (&ITEM.), which is open to SQL injection; RustAPEX uses bind parameters",
        );
    }
    if lower.contains("execute immediate") || lower.contains("dbms_sql") {
        add(
            object,
            name,
            "runs dynamic SQL; check that no input is concatenated into it",
        );
    }
}

/// `&ITEM.` substitution in code (not `&amp;` style HTML entities).
pub(crate) fn has_substitution(code: &str) -> bool {
    let chars: Vec<char> = code.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '&' {
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            if j > i + 1 && j < chars.len() && chars[j] == '.' && chars[i + 1].is_ascii_alphabetic()
            {
                return true;
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitution_strings_are_found() {
        assert!(has_substitution("where id = &P10_ID."));
        assert!(!has_substitution("a &amp; b"));
        assert!(!has_substitution("x && y"));
    }

    #[test]
    fn binds_of_other_pages_need_a_change() {
        let mut ctx = Context::default();
        ctx.items
            .entry(10)
            .or_default()
            .insert("P10_STATUS".to_owned());
        let ok = sql_notes(
            "select * from t where status = :P10_STATUS and owner = :APP_USER",
            Some(10),
            &ctx,
        );
        assert_eq!(ok.category, Category::Supported);
        let other = sql_notes(
            "select * from t where id = :P20_ID and x = to_date(:P10_STATUS, 'HH24:MI')",
            Some(10),
            &ctx,
        );
        assert_eq!(other.category, Category::WithChanges);
        assert!(other.notes[0].contains(":P20_ID"));
        assert!(!other.notes[0].contains(":MI"), "{:?}", other.notes);
        let api = sql_notes("select apex_util.get_since(created) from t", Some(10), &ctx);
        assert_eq!(api.category, Category::Manual);
    }
}
