//! Turns an APEX export into a RustAPEX draft (E13-003, ADR-0045).
//!
//! The importer builds a metadata document from the calls the analyzer reads: pages, regions,
//! items, lists of values, buttons, simple validations and dynamic actions, the navigation menu,
//! and authorization schemes as roles. SQL is rewritten to RustAPEX binds (`:P10_ITEM`,
//! `:APP_USER`); SQL that cannot be (it reads other pages' items or application items, or calls
//! the APEX API) is left out. The document is then validated, and whatever still does not
//! validate is left out too, so the result is always a valid draft. Every component left out or
//! changed is a [`Note`]. PL/SQL is never converted.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::parse::Call;

/// The kind of the datasource the imported queries run on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DatasourceKind {
    /// The APEX schema itself, read-only (forms and grids are left out).
    Oracle,
    /// The tables moved to PostgreSQL: forms are kept.
    Postgres,
}

impl DatasourceKind {
    fn name(self) -> &'static str {
        match self {
            DatasourceKind::Oracle => "oracle",
            DatasourceKind::Postgres => "postgres",
        }
    }
}

/// How to import.
#[derive(Debug, Clone)]
pub struct ImportOptions {
    /// The datasource's name in the document (`apex`).
    pub datasource: String,
    pub kind: DatasourceKind,
    /// The environment variable that holds its connection URL (`RUSTAPEX_DB_APEX`).
    pub connection_secret: String,
    /// The application's slug; by default from the APEX alias.
    pub slug: Option<String>,
}

impl Default for ImportOptions {
    fn default() -> Self {
        ImportOptions {
            datasource: "apex".to_owned(),
            kind: DatasourceKind::Oracle,
            connection_secret: "RUSTAPEX_DB_APEX".to_owned(),
            slug: None,
        }
    }
}

/// What the importer left out or changed.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Note {
    /// `left_out` or `changed`.
    pub action: &'static str,
    pub object: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u64>,
    pub message: String,
}

/// The imported draft.
#[derive(Debug, Clone)]
pub struct Imported {
    /// A valid metadata document (schema [`rustapex_metadata::SCHEMA_VERSION`]).
    pub document: Value,
    pub validated: rustapex_metadata::ValidatedDefinition,
    pub notes: Vec<Note>,
}

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("the export has no pages to import")]
    NoPages,
    #[error("{0}")]
    Option(String),
    #[error("the imported document does not validate: {0}")]
    Invalid(String),
}

/// A lowercase identifier (`^[a-z][a-z0-9_]*$`, at most 63 characters).
fn identifier(text: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut underscore = false;
    for c in text.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            underscore = false;
        } else if !underscore && !out.is_empty() {
            out.push('_');
            underscore = true;
        }
    }
    let out = out.trim_end_matches('_').to_owned();
    let out = if out.starts_with(|c: char| c.is_ascii_lowercase()) {
        out
    } else if out.is_empty() {
        fallback.to_owned()
    } else {
        format!("{fallback}_{out}")
    };
    out.chars()
        .take(63)
        .collect::<String>()
        .trim_end_matches('_')
        .to_owned()
}

fn role_name(text: &str) -> String {
    let id = identifier(text, "role");
    id.to_ascii_uppercase()
}

fn slug(text: &str, fallback: &str) -> String {
    let id = identifier(text, fallback);
    id.split('_')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn unique(base: String, taken: &mut BTreeSet<String>) -> String {
    let mut name = base.clone();
    let mut n = 2;
    while !taken.insert(name.clone()) {
        name = format!("{base}_{n}");
        n += 1;
    }
    name
}

/// Plain text of an HTML fragment: tags dropped, the common entities decoded.
fn plain_text(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    out.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(4000)
        .collect()
}

/// The page number in an APEX link such as `f?p=&APP_ID.:10:&SESSION.::` or a page alias.
fn link_page(target: &str, aliases: &BTreeMap<String, u64>) -> Option<u64> {
    let rest = target.split_once("f?p=").map(|(_, r)| r).unwrap_or(target);
    let mut parts = rest.split(':');
    let _app = parts.next();
    let page = parts.next()?.trim();
    page.parse()
        .ok()
        .or_else(|| aliases.get(&page.to_ascii_uppercase()).copied())
}

/// The id inside `wwv_flow_imp.id(n)` (or the literal) of an argument.
fn id_of(c: &Call, key: &str) -> Option<String> {
    c.text(key).filter(|s| !s.trim().is_empty())
}

/// Page items by their APEX name: the RustAPEX name on that page.
type PageItems = BTreeMap<String, String>;

/// Rewrites APEX SQL to RustAPEX binds, or says why it cannot.
fn rewrite_sql(sql: &str, page: u64, items: &PageItems) -> Result<(String, bool), String> {
    let lower = sql.to_ascii_lowercase();
    for api in ["apex_", "htmldb_", "wwv_flow", "htp.", "owa_util"] {
        if lower.contains(api) {
            return Err(format!("calls the APEX/PL/SQL API (`{api}…`)"));
        }
    }
    let bind = |name: &str| -> Result<String, String> {
        let upper = name.to_ascii_uppercase();
        if upper == "APP_USER" {
            return Ok(":APP_USER".to_owned());
        }
        match items.get(&upper) {
            Some(item) => Ok(format!(":P{page}_{}", item.to_ascii_uppercase())),
            None => Err(format!("binds :{upper}, which is not an item of this page")),
        }
    };
    let chars: Vec<char> = sql
        .trim()
        .trim_end_matches(';')
        .trim_end()
        .chars()
        .collect();
    let mut out = String::new();
    let mut changed = false;
    let mut i = 0;
    let n = chars.len();
    let word = |from: usize| -> usize {
        let mut j = from;
        while j < n
            && (chars[j].is_ascii_alphanumeric()
                || chars[j] == '_'
                || chars[j] == '$'
                || chars[j] == '#')
        {
            j += 1;
        }
        j
    };
    while i < n {
        let c = chars[i];
        // String literals and comments are copied as they are.
        if c == '\'' {
            let start = i;
            i += 1;
            while i < n {
                if chars[i] == '\'' {
                    if i + 1 < n && chars[i + 1] == '\'' {
                        i += 2;
                        continue;
                    }
                    break;
                }
                i += 1;
            }
            i = (i + 1).min(n);
            out.extend(&chars[start..i]);
            continue;
        }
        if c == '-' && i + 1 < n && chars[i + 1] == '-' {
            while i < n && chars[i] != '\n' {
                out.push(chars[i]);
                i += 1;
            }
            continue;
        }
        if c == ':'
            && i + 1 < n
            && chars[i + 1].is_ascii_alphabetic()
            && (i == 0 || chars[i - 1] != ':')
        {
            let end = word(i + 1);
            let name: String = chars[i + 1..end].iter().collect();
            let new = bind(&name)?;
            if new != format!(":{name}") {
                changed = true;
            }
            out.push_str(&new);
            i = end;
            continue;
        }
        if c == '&' && i + 1 < n && chars[i + 1].is_ascii_alphabetic() {
            let end = word(i + 1);
            if end < n && chars[end] == '.' {
                let name: String = chars[i + 1..end].iter().collect();
                out.push_str(&bind(&name)?);
                changed = true;
                i = end + 1;
                continue;
            }
        }
        if (c == 'v' || c == 'V' || c == 'n' || c == 'N')
            && (i == 0
                || !(chars[i - 1].is_ascii_alphanumeric()
                    || chars[i - 1] == '_'
                    || chars[i - 1] == '.'))
        {
            let rest: String = chars[i..(i + 4).min(n)]
                .iter()
                .collect::<String>()
                .to_ascii_lowercase();
            let skip = if rest.starts_with("v('") {
                3
            } else if rest.starts_with("nv('") {
                4
            } else {
                0
            };
            if skip > 0 {
                let end = word(i + skip);
                if end + 1 < n && chars[end] == '\'' && chars[end + 1] == ')' {
                    let name: String = chars[i + skip..end].iter().collect();
                    out.push_str(&bind(&name)?);
                    changed = true;
                    i = end + 2;
                    continue;
                }
            }
        }
        if c == '#' {
            let rest: String = chars[i..(i + 8).min(n)]
                .iter()
                .collect::<String>()
                .to_ascii_uppercase();
            if rest == "#OWNER#." {
                changed = true;
                i += 8;
                continue;
            }
            if rest.starts_with("#") {
                let mut end = i + 1;
                while end < n && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
                    end += 1;
                }
                if end < n && chars[end] == '#' {
                    let name: String = chars[i + 1..end].iter().collect();
                    return Err(format!("uses the substitution string #{name}#"));
                }
            }
        }
        out.push(c);
        i += 1;
    }
    Ok((out, changed))
}

/// The output column names of a simple query, lower case.
fn select_columns(sql: &str, kind: DatasourceKind) -> Option<Vec<String>> {
    use sqlparser::ast::{Expr, SelectItem, SetExpr, Statement};
    use sqlparser::dialect::{OracleDialect, PostgreSqlDialect};
    use sqlparser::parser::Parser;
    let statements = match kind {
        DatasourceKind::Oracle => Parser::parse_sql(&OracleDialect {}, sql).ok()?,
        DatasourceKind::Postgres => Parser::parse_sql(&PostgreSqlDialect {}, sql).ok()?,
    };
    let Some(Statement::Query(query)) = statements.into_iter().next() else {
        return None;
    };
    let SetExpr::Select(select) = *query.body else {
        return None;
    };
    select
        .projection
        .iter()
        .map(|item| match item {
            SelectItem::ExprWithAlias { alias, .. } => Some(alias.value.to_ascii_lowercase()),
            SelectItem::UnnamedExpr(Expr::Identifier(ident)) => {
                Some(ident.value.to_ascii_lowercase())
            }
            SelectItem::UnnamedExpr(Expr::CompoundIdentifier(parts)) => {
                parts.last().map(|p| p.value.to_ascii_lowercase())
            }
            _ => None,
        })
        .collect()
}

struct Lov {
    kind: String,
    query: Option<String>,
    table: Option<String>,
    value: Option<String>,
    label: Option<String>,
    statics: Vec<(String, String)>,
}

struct Builder<'a> {
    options: &'a ImportOptions,
    notes: Vec<Note>,
}

impl Builder<'_> {
    fn note(
        &mut self,
        action: &'static str,
        object: &str,
        name: &str,
        page: Option<u64>,
        message: impl Into<String>,
    ) {
        self.notes.push(Note {
            action,
            object: object.to_owned(),
            name: name.to_owned(),
            page,
            message: message.into(),
        });
    }

    fn sql_query(&self, statement: String) -> Value {
        json!({ "type": "sql", "dialect": self.options.kind.name(), "statement": statement })
    }

    /// A list of values for an item, from a shared LOV or the item's own `p_lov`.
    fn lov(
        &mut self,
        c: &Call,
        page: u64,
        items: &PageItems,
        lovs: &BTreeMap<String, Lov>,
        item: &str,
    ) -> Option<Value> {
        let named = c.text("named_lov").map(|n| n.to_ascii_uppercase());
        let inline = c.text("lov").filter(|l| !l.trim().is_empty());
        if let Some(lov) = named.as_ref().and_then(|n| lovs.get(n)) {
            if !lov.statics.is_empty() {
                return Some(
                    json!({ "static": lov.statics.iter().map(|(l, v)| json!({ "value": v, "label": l })).collect::<Vec<_>>() }),
                );
            }
            if lov.kind == "TABLE"
                && let (Some(table), Some(value), Some(label)) =
                    (&lov.table, &lov.value, &lov.label)
            {
                return Some(json!({
                    "datasource": self.options.datasource,
                    "table": table.to_ascii_lowercase(),
                    "value_column": value.to_ascii_lowercase(),
                    "label_column": label.to_ascii_lowercase(),
                }));
            }
            if matches!(lov.kind.as_str(), "SQL" | "LEGACY_SQL")
                && let Some(query) = &lov.query
            {
                return match rewrite_sql(query, page, items) {
                    Ok((sql, _)) => Some(
                        json!({ "datasource": self.options.datasource, "query": self.sql_query(sql) }),
                    ),
                    Err(why) => {
                        self.note(
                            "left_out",
                            "lov",
                            named.as_deref().unwrap_or(item),
                            Some(page),
                            format!("its query {why}"),
                        );
                        None
                    }
                };
            }
        }
        let inline = inline?;
        if let Some(rest) = inline
            .trim()
            .strip_prefix("STATIC")
            .and_then(|r| r.strip_prefix(':').or_else(|| r.strip_prefix("2:")))
        {
            let entries: Vec<Value> = rest
                .split(',')
                .filter_map(|e| {
                    let (label, value) = e.split_once(';').unwrap_or((e, e));
                    (!label.trim().is_empty())
                        .then(|| json!({ "value": value.trim(), "label": label.trim() }))
                })
                .collect();
            return (!entries.is_empty()).then(|| json!({ "static": entries }));
        }
        match rewrite_sql(&inline, page, items) {
            Ok((sql, _)) => {
                Some(json!({ "datasource": self.options.datasource, "query": self.sql_query(sql) }))
            }
            Err(why) => {
                self.note(
                    "left_out",
                    "lov",
                    item,
                    Some(page),
                    format!("the list of values {why}"),
                );
                None
            }
        }
    }
}

/// Imports the calls of an export.
pub fn import(calls: &[Call], options: &ImportOptions) -> Result<Imported, ImportError> {
    if !options
        .connection_secret
        .starts_with(rustapex_metadata::DATASOURCE_SECRET_PREFIX)
    {
        return Err(ImportError::Option(format!(
            "the connection secret must be an environment variable named {}…",
            rustapex_metadata::DATASOURCE_SECRET_PREFIX
        )));
    }
    if identifier(&options.datasource, "x") != options.datasource {
        return Err(ImportError::Option(
            "the datasource name is lowercase letters, digits and underscores".to_owned(),
        ));
    }
    let pages_of = crate::analyze::pages_of(calls);
    let mut b = Builder {
        options,
        notes: Vec::new(),
    };

    // Shared components.
    let mut app_name = None;
    let mut alias = None;
    let mut app_id = None;
    let mut lovs: BTreeMap<String, Lov> = BTreeMap::new();
    let mut lov_ids: BTreeMap<String, String> = BTreeMap::new();
    let mut last_lov: Option<String> = None;
    let mut schemes: BTreeMap<String, String> = BTreeMap::new();
    let mut roles: BTreeSet<String> = BTreeSet::new();
    let mut menu: Vec<(String, String)> = Vec::new();
    let mut in_menu = false;
    let mut aliases: BTreeMap<String, u64> = BTreeMap::new();
    for c in calls {
        match c.procedure.as_str() {
            "import_begin" => app_id = c.number("default_application_id"),
            "create_flow" => {
                app_name = c.text("name");
                alias = c.text("alias");
            }
            "create_list_of_values" => {
                let name = c.text("lov_name").unwrap_or_default().to_ascii_uppercase();
                let static_location = c.flag("location").as_deref() == Some("STATIC");
                lovs.insert(
                    name.clone(),
                    Lov {
                        kind: if static_location {
                            "STATIC".to_owned()
                        } else {
                            c.flag("source_type")
                                .unwrap_or_else(|| "LEGACY_SQL".to_owned())
                        },
                        query: c
                            .text("lov_query")
                            .filter(|q| !static_location && !q.trim().is_empty()),
                        table: c.text("query_table"),
                        value: c.text("return_column_name"),
                        label: c.text("display_column_name"),
                        statics: Vec::new(),
                    },
                );
                if let Some(id) = id_of(c, "id") {
                    lov_ids.insert(id, name.clone());
                }
                last_lov = Some(name);
            }
            "create_static_lov_data" => {
                let owner = id_of(c, "lov_id")
                    .and_then(|id| lov_ids.get(&id).cloned())
                    .or_else(|| last_lov.clone());
                if let (Some(owner), Some(label), Some(value)) =
                    (owner, c.text("lov_disp_value"), c.text("lov_return_value"))
                    && let Some(lov) = lovs.get_mut(&owner)
                {
                    lov.statics.push((label, value));
                }
            }
            "create_security_scheme" => {
                if let (Some(id), Some(name)) = (id_of(c, "id"), c.text("name")) {
                    let role = role_name(&name);
                    roles.insert(role.clone());
                    schemes.insert(id, role);
                }
            }
            "create_acl_role" => {
                if let Some(id) = c.text("static_id").or_else(|| c.text("name")) {
                    roles.insert(role_name(&id));
                }
            }
            "create_list" => {
                in_menu = c
                    .text("name")
                    .is_some_and(|n| n.to_ascii_lowercase().contains("navigation"))
            }
            "create_list_item" if in_menu => {
                if let (Some(label), Some(target)) = (
                    c.text("list_item_link_text"),
                    c.text("list_item_link_target"),
                ) {
                    menu.push((label, target));
                }
            }
            "create_page" => {
                if let (Some(id), Some(a)) = (c.number("id"), c.text("alias")) {
                    aliases.insert(a.to_ascii_uppercase(), id);
                }
            }
            _ => {}
        }
    }

    // Pages, with their ids and paths.
    let mut page_ids: BTreeMap<u64, String> = BTreeMap::new();
    let mut taken_ids = BTreeSet::new();
    let mut taken_paths = BTreeSet::new();
    let mut page_calls: Vec<&Call> = Vec::new();
    for c in calls.iter().filter(|c| c.procedure == "create_page") {
        let Some(number) = c.number("id") else {
            continue;
        };
        let name = c.text("name").unwrap_or_else(|| format!("Page {number}"));
        if number == 0 {
            b.note("left_out", "page", &name, Some(0), "the global page (page 0) has no RustAPEX counterpart; put shared regions on each page");
            continue;
        }
        let base = identifier(&c.text("alias").unwrap_or_else(|| name.clone()), "page");
        page_ids.insert(number, unique(base, &mut taken_ids));
        page_calls.push(c);
    }
    if page_calls.is_empty() {
        return Err(ImportError::NoPages);
    }
    let home = if page_ids.contains_key(&1) {
        1
    } else {
        page_calls[0].number("id").unwrap_or(1)
    };

    // Page items by page: APEX name -> RustAPEX name.
    let mut page_items: BTreeMap<u64, PageItems> = BTreeMap::new();
    for (c, page) in calls.iter().zip(&pages_of) {
        if c.procedure != "create_page_item" {
            continue;
        }
        let (Some(page), Some(name)) = (page, c.text("name")) else {
            continue;
        };
        let upper = name.to_ascii_uppercase();
        let short = upper.strip_prefix(&format!("P{page}_")).unwrap_or(&upper);
        let items = page_items.entry(*page).or_default();
        let taken: BTreeSet<String> = items.values().cloned().collect();
        let mut taken = taken;
        let id = unique(identifier(short, "item"), &mut taken);
        items.insert(upper, id);
    }

    let mut pages_json = Vec::new();
    for pc in &page_calls {
        let number = pc.number("id").unwrap_or_default();
        let page_name = pc.text("name").unwrap_or_else(|| format!("Page {number}"));
        let page_id = page_ids[&number].clone();
        let items = page_items.get(&number).cloned().unwrap_or_default();
        let path = if number == home {
            "/".to_owned()
        } else {
            let mut p = format!("/{}", slug(&page_id, "page"));
            let mut n = 2;
            while taken_paths.contains(&p) {
                p = format!("/{}-{n}", slug(&page_id, "page"));
                n += 1;
            }
            p
        };
        taken_paths.insert(path.clone());
        let mut page = Map::new();
        page.insert("id".into(), json!(page_id));
        page.insert("page_number".into(), json!(number));
        page.insert(
            "name".into(),
            json!(page_name.chars().take(200).collect::<String>()),
        );
        page.insert("path".into(), json!(path));
        if matches!(
            pc.flag("page_mode").as_deref(),
            Some("MODAL") | Some("NON_MODAL")
        ) {
            page.insert("type".into(), json!("modal"));
        }
        if let Some(role) = pc.text("required_role").and_then(|r| schemes.get(&r)) {
            page.insert("authorization".into(), json!({ "roles": [role] }));
        }
        if pc.flag("page_is_public_y_n").as_deref() == Some("Y") {
            b.note(
                "changed",
                "page",
                &page_name,
                Some(number),
                "it was public in APEX; in RustAPEX it needs sign-in like the rest of the application",
            );
        }
        if pc
            .text("javascript_code")
            .is_some_and(|s| !s.trim().is_empty())
            || pc.text("inline_css").is_some_and(|s| !s.trim().is_empty())
        {
            b.note(
                "changed",
                "page",
                &page_name,
                Some(number),
                "its JavaScript and CSS were dropped",
            );
        }

        // Regions of this page, in display order.
        let here: Vec<&Call> = calls
            .iter()
            .zip(&pages_of)
            .filter(|(_, p)| **p == Some(number))
            .map(|(c, _)| c)
            .collect();
        let mut region_calls: Vec<&Call> = here
            .iter()
            .copied()
            .filter(|c| {
                matches!(
                    c.procedure.as_str(),
                    "create_page_plug" | "create_report_region"
                )
            })
            .collect();
        region_calls.sort_by_key(|c| c.number("plug_display_sequence").unwrap_or(u64::MAX));
        let mut taken_regions = BTreeSet::new();
        let mut regions: Vec<(String, Map<String, Value>)> = Vec::new();
        let mut region_ids: BTreeMap<String, usize> = BTreeMap::new();
        let mut dropped_regions: BTreeSet<String> = BTreeSet::new();
        for rc in region_calls {
            if let Some(id) = id_of(rc, "id") {
                // Taken out again once the region is imported.
                dropped_regions.insert(id);
            }
            let name = rc
                .text("plug_name")
                .or_else(|| rc.text("name"))
                .unwrap_or_else(|| "Region".to_owned());
            let kind = rc
                .flag("plug_source_type")
                .unwrap_or_else(|| "NATIVE_STATIC".to_owned());
            let source = rc
                .text("plug_source")
                .or_else(|| rc.text("source"))
                .unwrap_or_default();
            let mut region = Map::new();
            let left_out = |b: &mut Builder<'_>, why: String| {
                b.note("left_out", "region", &name, Some(number), why)
            };
            let table_source = || {
                rc.text("query_table").map(|t| {
                    let mut s = json!({ "datasource": options.datasource, "table": t.to_ascii_lowercase() });
                    if let Some(owner) = rc.text("query_owner").filter(|o| !o.trim().is_empty()) {
                        s["schema"] = json!(owner.to_ascii_lowercase());
                    }
                    s
                })
            };
            let query_source = |b: &mut Builder<'_>, sql: &str| -> Result<Value, String> {
                let (statement, changed) = rewrite_sql(sql, number, &items)?;
                if changed {
                    b.note(
                        "changed",
                        "region",
                        &name,
                        Some(number),
                        "its SQL was rewritten to RustAPEX binds",
                    );
                }
                Ok(json!({ "datasource": options.datasource, "query": b.sql_query(statement) }))
            };
            let rtype = match kind.as_str() {
                "NATIVE_IR" | "NATIVE_SQL_REPORT" => {
                    let src = match rc.flag("query_type").as_deref() {
                        Some("TABLE") => {
                            table_source().ok_or_else(|| "it names no table".to_owned())
                        }
                        Some("FUNC_BODY_RETURNING_SQL") => {
                            Err("its query is built by PL/SQL".to_owned())
                        }
                        _ => query_source(&mut b, &source),
                    };
                    match src {
                        Ok(src) => {
                            region.insert("source".into(), src);
                            if kind == "NATIVE_IR" {
                                "interactive_report"
                            } else {
                                "report"
                            }
                        }
                        Err(why) => {
                            left_out(&mut b, why);
                            continue;
                        }
                    }
                }
                "NATIVE_JET_CHART" => {
                    let rid = id_of(rc, "id");
                    let chart = here.iter().find(|c| {
                        c.procedure == "create_jet_chart" && id_of(c, "region_id") == rid
                    });
                    let series = chart.and_then(|ch| {
                        let cid = id_of(ch, "id");
                        here.iter().find(|c| {
                            c.procedure == "create_jet_chart_series" && id_of(c, "chart_id") == cid
                        })
                    });
                    let sql = series.and_then(|s| s.text("data_source"));
                    let Some(sql) = sql else {
                        left_out(&mut b, "its series has no SQL query".to_owned());
                        continue;
                    };
                    let src = match query_source(&mut b, &sql) {
                        Ok(s) => s,
                        Err(why) => {
                            left_out(&mut b, why);
                            continue;
                        }
                    };
                    let Some(columns) = select_columns(
                        src["query"]["statement"].as_str().unwrap_or_default(),
                        options.kind,
                    )
                    .filter(|c| c.len() >= 2) else {
                        left_out(
                            &mut b,
                            "the columns of its query could not be read; give each one a name"
                                .to_owned(),
                        );
                        continue;
                    };
                    let chart_type = match chart.and_then(|c| c.text("chart_type")).as_deref() {
                        Some("line") | Some("lineWithArea") => "line",
                        Some("pie") | Some("donut") => "pie",
                        _ => "bar",
                    };
                    let values: Vec<String> = if chart_type == "pie" {
                        vec![columns[1].clone()]
                    } else {
                        columns[1..].iter().take(5).cloned().collect()
                    };
                    region.insert("source".into(), src);
                    region.insert("chart".into(), json!({ "type": chart_type, "label_column": columns[0], "value_columns": values }));
                    "chart"
                }
                "NATIVE_FORM" => {
                    if options.kind == DatasourceKind::Oracle {
                        left_out(&mut b, "forms write to PostgreSQL only and Oracle datasources are read-only; import with a PostgreSQL datasource once the table has moved".to_owned());
                        continue;
                    }
                    let Some(mut src) = table_source() else {
                        left_out(
                            &mut b,
                            "a form needs a table; its SQL or PL/SQL source is not converted"
                                .to_owned(),
                        );
                        continue;
                    };
                    let pk = here
                        .iter()
                        .find(|c| {
                            c.procedure == "create_page_item"
                                && c.boolean("is_primary_key")
                                && id_of(c, "item_source_plug_id") == id_of(rc, "id")
                        })
                        .and_then(|c| c.text("source"));
                    match pk {
                        Some(pk) => src["primary_key"] = json!(pk.to_ascii_lowercase()),
                        None => {
                            left_out(&mut b, "the form has no primary key item".to_owned());
                            continue;
                        }
                    }
                    region.insert("source".into(), src);
                    "form"
                }
                "NATIVE_STATIC" | "NATIVE_HELP_TEXT" => {
                    let text = plain_text(&source);
                    if !text.is_empty() {
                        let message = if crate::analyze::has_substitution(&text) {
                            "its HTML is shown as plain text, and substitution strings such as &APP_USER. as they are written"
                        } else {
                            "its HTML is shown as plain text"
                        };
                        region.insert("text".into(), json!(text));
                        b.note("changed", "region", &name, Some(number), message);
                    }
                    if kind == "NATIVE_HELP_TEXT" {
                        region.insert("variant".into(), json!("info"));
                        "alert"
                    } else {
                        "region"
                    }
                }
                "NATIVE_BREADCRUMB" => "breadcrumb",
                other => {
                    left_out(&mut b, format!("region type {other} is not imported"));
                    continue;
                }
            };
            let id = unique(identifier(&name, "region"), &mut taken_regions);
            region.insert("id".into(), json!(id));
            region.insert("type".into(), json!(rtype));
            if rtype != "breadcrumb" {
                region.insert(
                    "title".into(),
                    json!(name.chars().take(200).collect::<String>()),
                );
            }
            if let Some(role) = rc.text("plug_required_role").and_then(|r| schemes.get(&r)) {
                region.insert("authorization".into(), json!({ "roles": [role] }));
            }
            if let Some(apex_id) = id_of(rc, "id") {
                dropped_regions.remove(&apex_id);
                region_ids.insert(apex_id, regions.len());
            }
            regions.push((id, region));
        }

        // Required items, from ITEM_NOT_NULL validations.
        let mut required = BTreeSet::new();
        let mut validations = Vec::new();
        let mut taken_validations = BTreeSet::new();
        for vc in here
            .iter()
            .filter(|c| c.procedure == "create_page_validation")
        {
            let vname = vc.text("validation_name").unwrap_or_default();
            let kind = vc.flag("validation_type").unwrap_or_default();
            let target = vc.text("validation").map(|v| v.trim().to_ascii_uppercase());
            match kind.as_str() {
                "ITEM_NOT_NULL" | "ITEM_NOT_NULL_OR_ZERO" if target.as_ref().is_some_and(|t| items.contains_key(t)) => {
                    required.insert(target.unwrap_or_default());
                }
                "REGULAR_EXPRESSION" if target.as_ref().is_some_and(|t| items.contains_key(t)) => {
                    let item = items[&target.unwrap_or_default()].clone();
                    let mut v = json!({ "id": unique(identifier(&vname, "validation"), &mut taken_validations), "type": "pattern", "item": item, "value": vc.text("validation2").unwrap_or_default() });
                    if let Some(m) = vc.text("error_message") {
                        v["message"] = json!(m.replace("#LABEL#", "The value"));
                    }
                    validations.push(v);
                }
                _ => b.note("left_out", "validation", &vname, Some(number), "only required and regular-expression validations are imported; PL/SQL and SQL checks are not converted"),
            }
        }

        // Items, into their regions.
        let holder = |t: &str| matches!(t, "region" | "form");
        for ic in here.iter().filter(|c| c.procedure == "create_page_item") {
            let Some(apex_name) = ic.text("name").map(|n| n.to_ascii_uppercase()) else {
                continue;
            };
            let Some(item_name) = items.get(&apex_name).cloned() else {
                continue;
            };
            let display = ic
                .flag("display_as")
                .unwrap_or_else(|| "NATIVE_TEXT_FIELD".to_owned());
            let itype = match display.as_str() {
                "NATIVE_TEXT_FIELD" => "text",
                "NATIVE_TEXTAREA" | "NATIVE_RICH_TEXT_EDITOR" | "NATIVE_MARKDOWN_EDITOR" => {
                    "textarea"
                }
                "NATIVE_NUMBER_FIELD" => "number",
                "NATIVE_DATE_PICKER" | "NATIVE_DATE_PICKER_APEX" | "NATIVE_DATE_PICKER_JET" => {
                    "date"
                }
                "NATIVE_SELECT_LIST" | "NATIVE_RADIOGROUP" => "select",
                "NATIVE_POPUP_LOV" => "lov",
                "NATIVE_CHECKBOX" | "NATIVE_SINGLE_CHECKBOX" | "NATIVE_YES_NO" => "checkbox",
                "NATIVE_HIDDEN" => "hidden",
                "NATIVE_DISPLAY_ONLY" => "display_only",
                other => {
                    b.note(
                        "left_out",
                        "item",
                        &apex_name,
                        Some(number),
                        format!("item type {other} is not imported"),
                    );
                    continue;
                }
            };
            let mut item = Map::new();
            item.insert("name".into(), json!(item_name));
            let mut itype = itype.to_owned();
            if matches!(itype.as_str(), "select" | "lov") {
                match b.lov(ic, number, &items, &lovs, &apex_name) {
                    Some(lov) => {
                        if lov.get("static").is_some() && itype == "lov" {
                            itype = "select".to_owned();
                        }
                        item.insert("lov".into(), lov);
                    }
                    None => {
                        b.note(
                            "changed",
                            "item",
                            &apex_name,
                            Some(number),
                            "without its list of values it became a text item",
                        );
                        itype = "text".to_owned();
                    }
                }
            }
            item.insert("type".into(), json!(itype));
            if let Some(label) = ic
                .text("prompt")
                .map(|p| plain_text(&p))
                .filter(|p| !p.is_empty())
            {
                item.insert(
                    "label".into(),
                    json!(label.chars().take(200).collect::<String>()),
                );
            }
            if required.contains(&apex_name) {
                item.insert("required".into(), json!(true));
            }
            if ic.flag("item_default_type").is_none_or(|t| t == "STATIC")
                && let Some(default) = ic.text("item_default").filter(|d| !d.is_empty())
            {
                item.insert("default".into(), json!(default));
            } else if ic.text("item_default").is_some() {
                b.note(
                    "changed",
                    "item",
                    &apex_name,
                    Some(number),
                    "its SQL or PL/SQL default was dropped",
                );
            }
            let plug = id_of(ic, "item_plug_id");
            if plug.as_ref().is_some_and(|p| dropped_regions.contains(p)) {
                b.note(
                    "left_out",
                    "item",
                    &apex_name,
                    Some(number),
                    "the region it is in is not imported",
                );
                continue;
            }
            let mut at = plug.as_ref().and_then(|p| region_ids.get(p).copied());
            let host_type = at.and_then(|i| {
                regions[i]
                    .1
                    .get("type")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            });
            if host_type.as_deref() == Some("form")
                && matches!(
                    ic.flag("source_type").as_deref(),
                    Some("REGION_SOURCE_COLUMN") | Some("DB_COLUMN")
                )
                && let Some(col) = ic.text("source")
            {
                item.insert("source".into(), json!(col.to_ascii_lowercase()));
            } else if host_type.as_deref() == Some("form") {
                // Unbound items cannot sit in a form; they go to a region of their own.
                at = None;
            }
            if matches!(
                ic.flag("source_type").as_deref(),
                Some("FUNCTION_BODY")
                    | Some("QUERY")
                    | Some("EXPRESSION")
                    | Some("PLSQL_EXPRESSION")
            ) {
                b.note(
                    "changed",
                    "item",
                    &apex_name,
                    Some(number),
                    "its SQL or PL/SQL source was dropped",
                );
            }
            let at = match at.filter(|i| {
                host_type.as_deref().is_some_and(holder)
                    && regions[*i]
                        .1
                        .get("type")
                        .and_then(Value::as_str)
                        .is_some_and(holder)
            }) {
                Some(i) => i,
                None => {
                    // An item outside a region that can hold items goes to the page's `items` region.
                    if let Some(i) = regions.iter().position(|(id, _)| id == "page_items") {
                        i
                    } else {
                        let mut r = Map::new();
                        r.insert(
                            "id".into(),
                            json!(unique("page_items".to_owned(), &mut taken_regions)),
                        );
                        r.insert("type".into(), json!("region"));
                        regions.insert(0, ("page_items".to_owned(), r));
                        for v in region_ids.values_mut() {
                            *v += 1;
                        }
                        0
                    }
                }
            };
            let list = regions[at].1.entry("items").or_insert_with(|| json!([]));
            if let Some(list) = list.as_array_mut() {
                list.push(Value::Object(item));
            }
        }

        // Buttons.
        for bc in here.iter().filter(|c| c.procedure == "create_page_button") {
            let bname = bc
                .text("button_name")
                .unwrap_or_default()
                .to_ascii_uppercase();
            let action = bc
                .flag("button_action")
                .unwrap_or_else(|| "SUBMIT".to_owned());
            let at = id_of(bc, "button_plug_id").and_then(|p| region_ids.get(&p).copied());
            let Some(at) = at else {
                b.note(
                    "left_out",
                    "button",
                    &bname,
                    Some(number),
                    "the region it is in is not imported",
                );
                continue;
            };
            let host = regions[at]
                .1
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let mut button = json!({ "name": role_name(&bname) });
            let label = bc
                .text("button_image_alt")
                .filter(|l| !l.is_empty())
                .unwrap_or_else(|| bname.clone());
            button["label"] = json!(label.chars().take(200).collect::<String>());
            let db = bc.flag("database_action");
            match (action.as_str(), db.as_deref()) {
                ("SUBMIT", Some("DELETE")) if host == "form" => {
                    button["action"] = json!("delete");
                    button["style"] = json!("danger");
                }
                ("SUBMIT", Some("INSERT") | Some("UPDATE")) if host == "form" => {
                    button["action"] = json!("save")
                }
                ("SUBMIT", None) if host == "region" || host == "form" => {
                    button["action"] = json!("submit")
                }
                ("REDIRECT_PAGE", _) => {
                    let target = bc
                        .text("button_redirect_url")
                        .and_then(|u| link_page(&u, &aliases))
                        .and_then(|p| page_ids.get(&p));
                    let Some(target) = target else {
                        b.note(
                            "left_out",
                            "button",
                            &bname,
                            Some(number),
                            "the page it opens is not imported",
                        );
                        continue;
                    };
                    button["action"] = json!("navigate");
                    button["target_page"] = json!(target);
                }
                _ => {
                    b.note(
                        "left_out",
                        "button",
                        &bname,
                        Some(number),
                        format!("a {action} button is not imported here"),
                    );
                    continue;
                }
            }
            if bc.flag("button_is_hot").as_deref() == Some("Y") && button.get("style").is_none() {
                button["style"] = json!("primary");
            }
            let list = regions[at].1.entry("buttons").or_insert_with(|| json!([]));
            if let Some(list) = list.as_array_mut() {
                list.push(button);
            }
        }

        // Dynamic actions: the declarative steps only.
        let mut actions = Vec::new();
        let mut taken_actions = BTreeSet::new();
        for ec in here
            .iter()
            .filter(|c| c.procedure == "create_page_da_event")
        {
            let ename = ec
                .text("name")
                .unwrap_or_else(|| "Dynamic action".to_owned());
            let event = match ec
                .text("bind_event_type")
                .map(|e| e.to_ascii_lowercase())
                .as_deref()
            {
                Some("change") => "change",
                Some("click") => "click",
                Some("ready") => "load",
                _ => {
                    b.note(
                        "left_out",
                        "dynamic_action",
                        &ename,
                        Some(number),
                        "its event is not one RustAPEX has (change, click, page load)",
                    );
                    continue;
                }
            };
            let mut da = json!({ "id": unique(identifier(&ename, "action"), &mut taken_actions), "event": event });
            if event != "load" {
                let trigger = ec
                    .text("triggering_element")
                    .map(|t| t.trim().to_ascii_uppercase());
                let target = trigger
                    .as_ref()
                    .and_then(|t| items.get(t))
                    .cloned()
                    .or_else(|| {
                        id_of(ec, "triggering_region_id")
                            .and_then(|r| region_ids.get(&r))
                            .map(|i| regions[*i].0.clone())
                    });
                let Some(target) = target else {
                    b.note(
                        "left_out",
                        "dynamic_action",
                        &ename,
                        Some(number),
                        "the element it listens to is not imported",
                    );
                    continue;
                };
                da["target"] = json!(target);
            }
            let eid = id_of(ec, "id");
            let mut steps = Vec::new();
            for ac in here
                .iter()
                .filter(|c| c.procedure == "create_page_da_action" && id_of(c, "event_id") == eid)
            {
                let kind = ac.flag("action").unwrap_or_default();
                let step = match kind.as_str() {
                    "NATIVE_SHOW" | "NATIVE_HIDE" | "NATIVE_ENABLE" | "NATIVE_DISABLE"
                    | "NATIVE_REFRESH" => {
                        let t = id_of(ac, "affected_region_id")
                            .and_then(|r| region_ids.get(&r))
                            .map(|i| regions[*i].0.clone())
                            .or_else(|| {
                                ac.text("affected_elements").and_then(|e| {
                                    items
                                        .get(
                                            &e.split(',')
                                                .next()
                                                .unwrap_or_default()
                                                .trim()
                                                .to_ascii_uppercase(),
                                        )
                                        .cloned()
                                })
                            });
                        match t {
                            Some(t) => Some(json!({
                                "type": kind.trim_start_matches("NATIVE_").to_ascii_lowercase(),
                                "target": t
                            })),
                            None => {
                                b.note(
                                    "left_out",
                                    "dynamic_action",
                                    &format!("{ename} / {kind}"),
                                    Some(number),
                                    "the region or item it acts on is not imported",
                                );
                                continue;
                            }
                        }
                    }
                    "NATIVE_SUBMIT_PAGE" => Some(json!({ "type": "submit" })),
                    "NATIVE_ALERT" => ac
                        .text("attribute_01")
                        .map(|t| json!({ "type": "alert", "value": plain_text(&t) })),
                    _ => None,
                };
                match step {
                    Some(s) => steps.push(s),
                    None => b.note("left_out", "dynamic_action", &format!("{ename} / {kind}"), Some(number), "only show, hide, enable, disable, refresh, submit and alert steps are imported; JavaScript and PL/SQL are not"),
                }
            }
            if steps.is_empty() {
                continue;
            }
            da["execute"] = json!(steps);
            actions.push(da);
        }

        let regions: Vec<Value> = regions.into_iter().map(|(_, r)| Value::Object(r)).collect();
        if !regions.is_empty() {
            page.insert("regions".into(), json!(regions));
        }
        if !validations.is_empty() {
            page.insert("validations".into(), json!(validations));
        }
        if !actions.is_empty() {
            page.insert("actions".into(), json!(actions));
        }
        pages_json.push(Value::Object(page));
    }

    // Processes and other page logic are reported, never converted.
    for (c, page) in calls.iter().zip(&pages_of) {
        if c.procedure == "create_page_process" {
            let kind = c.flag("process_type").unwrap_or_default();
            if !matches!(
                kind.as_str(),
                "NATIVE_FORM_DML"
                    | "NATIVE_FORM_INIT"
                    | "NATIVE_FORM_FETCH"
                    | "NATIVE_FORM_PROCESS"
                    | "NATIVE_IG_DML"
            ) {
                b.note(
                    "left_out",
                    "process",
                    &c.text("process_name").unwrap_or_default(),
                    *page,
                    if kind == "NATIVE_PLSQL" {
                        "PL/SQL processes are not imported; convert them by hand"
                    } else {
                        "processes of this type are not imported"
                    },
                );
            }
        }
    }

    let name = app_name.unwrap_or_else(|| "APEX application".to_owned());
    let alias_text = alias
        .clone()
        .unwrap_or_else(|| format!("f{}", app_id.unwrap_or(100)));
    let slug_text = match &options.slug {
        Some(s) => s.clone(),
        None => slug(&alias_text, "apex"),
    };
    let mut navigation = Vec::new();
    for (label, target) in menu {
        match link_page(&target, &aliases).and_then(|p| page_ids.get(&p)) {
            Some(page) => navigation.push(json!({ "label": plain_text(&label), "page": page })),
            None => b.note(
                "left_out",
                "navigation",
                &label,
                None,
                "the menu entry does not open an imported page",
            ),
        }
    }
    let mut application = json!({
        "id": identifier(&format!("apex_{alias_text}"), "apex"),
        "name": name.chars().take(200).collect::<String>(),
        "slug": slug_text,
        "version": "1.0.0",
        "home_page": page_ids[&home],
        "security": { "authentication": true, "roles": roles.into_iter().collect::<Vec<_>>() },
    });
    if !navigation.is_empty() {
        application["navigation"] = json!({ "type": "side_menu", "items": navigation });
    }
    let mut document = json!({
        "schema_version": rustapex_metadata::SCHEMA_VERSION,
        "application": application,
        "datasources": { options.datasource.clone(): { "type": options.kind.name(), "connection_secret": options.connection_secret } },
        "pages": pages_json,
    });

    // Whatever does not validate is left out, one component at a time.
    for _ in 0..500 {
        let issues = match rustapex_metadata::validate(&document) {
            Ok(validated) => {
                return Ok(Imported {
                    document,
                    validated,
                    notes: b.notes,
                });
            }
            Err(e) => e.issues,
        };
        let mut pruned = false;
        for issue in &issues {
            if let Some((object, name, page)) = prune(&mut document, &issue.path) {
                b.note(
                    "left_out",
                    &object,
                    &name,
                    page,
                    format!("it did not validate: {}", issue.message),
                );
                pruned = true;
                break;
            }
        }
        if !pruned {
            let text = issues
                .iter()
                .map(|i| format!("{}: {}", i.path, i.message))
                .collect::<Vec<_>>()
                .join("; ");
            return Err(ImportError::Invalid(text));
        }
    }
    Err(ImportError::Invalid(
        "too many components did not validate".to_owned(),
    ))
}

/// Removes the smallest component an issue path points into: an item, button, validation,
/// dynamic action, region, menu entry or list of values. Returns what was removed.
fn prune(document: &mut Value, path: &str) -> Option<(String, String, Option<u64>)> {
    // Segments such as `pages`, `0`, `regions[asset_list]`.
    let mut steps: Vec<(String, Option<String>)> = Vec::new();
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        if let Some((name, key)) = seg.split_once('[') {
            steps.push((name.to_owned(), Some(key.trim_end_matches(']').to_owned())));
        } else if seg.chars().all(|c| c.is_ascii_digit()) {
            if let Some(last) = steps.last_mut()
                && last.1.is_none()
            {
                last.1 = Some(seg.to_owned());
                continue;
            }
            steps.push((seg.to_owned(), None));
        } else {
            steps.push((seg.to_owned(), None));
        }
    }
    // The deepest prunable list entry.
    let prunable = [
        "items",
        "buttons",
        "validations",
        "actions",
        "regions",
        "pages",
    ];
    let mut depth = None;
    for (i, (name, key)) in steps.iter().enumerate() {
        if key.is_some() && prunable.contains(&name.as_str()) {
            depth = Some(i);
        }
        if name == "lov" {
            depth = Some(i);
        }
    }
    if steps
        .first()
        .is_some_and(|(n, k)| n == "application" && k.is_none())
        && steps.get(1).is_some_and(|(n, _)| n == "navigation")
    {
        let index: usize = steps
            .get(2)
            .and_then(|(_, k)| k.as_ref())
            .and_then(|k| k.parse().ok())?;
        let items = document["application"]["navigation"]["items"].as_array_mut()?;
        if index >= items.len() {
            return None;
        }
        let gone = items.remove(index);
        return Some((
            "navigation".to_owned(),
            gone["label"].as_str().unwrap_or_default().to_owned(),
            None,
        ));
    }
    let depth = depth?;
    let mut node = &mut *document;
    let mut page = None;
    for (i, (name, key)) in steps.iter().enumerate().take(depth + 1) {
        if i == depth && name == "lov" {
            let parent = node.as_object_mut()?;
            parent.remove("lov");
            parent.insert("type".into(), json!("text"));
            let item = parent
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            return Some(("lov".to_owned(), item, page));
        }
        let arr = node.get_mut(name)?.as_array_mut()?;
        let k = key.as_ref()?;
        let index = match k.parse::<usize>() {
            Ok(n) => n,
            Err(_) => arr.iter().position(|e| {
                e.get("id").and_then(Value::as_str) == Some(k.as_str())
                    || e.get("name").and_then(Value::as_str) == Some(k.as_str())
            })?,
        };
        if index >= arr.len() {
            return None;
        }
        if name == "pages" {
            page = arr[index].get("page_number").and_then(Value::as_u64);
        }
        if i == depth {
            if name == "pages" && arr.len() == 1 {
                return None;
            }
            let gone = arr.remove(index);
            let label = gone
                .get("id")
                .or_else(|| gone.get("name"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let object = match name.as_str() {
                "items" => "item",
                "buttons" => "button",
                "validations" => "validation",
                "actions" => "dynamic_action",
                "regions" => "region",
                _ => "page",
            };
            return Some((object.to_owned(), label, page));
        }
        node = &mut arr[index];
    }
    None
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn sql_is_rewritten_to_binds() {
        let mut items = PageItems::new();
        items.insert("P10_LOCATION".to_owned(), "location".to_owned());
        items.insert("SEARCH".to_owned(), "search".to_owned());
        let (sql, changed) = rewrite_sql(
            "select * from #OWNER#.assets where location = :P10_LOCATION and name like '%'||&SEARCH.||'%' and owner = v('APP_USER') and note <> ':X'; ",
            10,
            &items,
        )
        .unwrap();
        assert!(changed);
        assert_eq!(
            sql,
            "select * from assets where location = :P10_LOCATION and name like '%'||:P10_SEARCH||'%' and owner = :APP_USER and note <> ':X'"
        );
        assert!(
            rewrite_sql("select * from t where d = :G_DEPARTMENT", 10, &items)
                .unwrap_err()
                .contains(":G_DEPARTMENT")
        );
        assert!(rewrite_sql("select apex_util.x from dual", 10, &items).is_err());
        assert!(
            rewrite_sql(
                "select * from t where a = '#APP_ID#' or b = #APP_ID#",
                10,
                &items
            )
            .is_err()
        );
        assert_eq!(
            rewrite_sql("select 1 from dual", 10, &items).unwrap(),
            ("select 1 from dual".to_owned(), false)
        );
    }

    #[test]
    fn names_follow_the_patterns() {
        assert_eq!(identifier("Assets by status", "region"), "assets_by_status");
        assert_eq!(identifier("10 things", "page"), "page_10_things");
        assert_eq!(identifier("!!!", "page"), "page");
        assert_eq!(role_name("Is asset admin"), "IS_ASSET_ADMIN");
        assert_eq!(slug("ASSET_REGISTER", "apex"), "asset-register");
        assert_eq!(
            plain_text("<p>Welcome, <b>you</b> &amp; me</p>"),
            "Welcome, you & me"
        );
        let aliases = BTreeMap::from([("HOME".to_owned(), 1)]);
        assert_eq!(
            link_page("f?p=&APP_ID.:10:&SESSION.::&DEBUG.:::", &aliases),
            Some(10)
        );
        assert_eq!(link_page("f?p=&APP_ID.:HOME:&SESSION.", &aliases), Some(1));
        assert_eq!(
            select_columns(
                "select status, count(*) n from assets group by status",
                DatasourceKind::Oracle
            )
            .unwrap(),
            ["status", "n"]
        );
        assert!(
            select_columns(
                "select status, count(*) from assets group by status",
                DatasourceKind::Oracle
            )
            .is_none()
        );
    }
}
