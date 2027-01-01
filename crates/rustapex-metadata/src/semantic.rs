//! Semantic (cross-reference) validation that JSON Schema cannot express:
//! uniqueness of identifiers and integrity of references between objects.

use std::collections::{HashMap, HashSet};

use crate::mask::FormatMask;
use crate::model::{
    ActionEvent, ActionStep, ActionStepType, ApplicationDefinition, ButtonAction, ChartType,
    ConditionOperator, DynamicAction, Item, ItemType, Lov, Page, Query, QueryBuilder, QuerySource,
    Region, RegionSource, RegionType, RestEndpoint, Validation, ValidationType, Workflow,
    WorkflowAssignee, WorkflowCondition, WorkflowNext, WorkflowSla, WorkflowStep, WorkflowStepType,
};
use crate::workflow::Decision;
use crate::{Issue, IssueKind};

/// The shortest and longest schedule of an application job, in seconds (ADR-0049).
pub const MIN_JOB_EVERY: u32 = 60;
pub const MAX_JOB_EVERY: u32 = 30 * 86_400;

pub(crate) fn validate(def: &ApplicationDefinition) -> Vec<Issue> {
    let mut v = Checker {
        def,
        issues: Vec::new(),
    };
    v.application();
    v.pages();
    v.workflows();
    v.row_policies();
    v.rest_api();
    v.jobs();
    v.read_only_datasources();
    v.issues
}

/// What the bind variables of a query may name: items of a page, or parameters of a REST
/// endpoint (E11-002).
#[derive(Clone, Copy)]
enum Binds<'a> {
    Page(&'a Page),
    Endpoint(&'a RestEndpoint),
}

struct Checker<'a> {
    def: &'a ApplicationDefinition,
    issues: Vec<Issue>,
}

impl Checker<'_> {
    fn push(&mut self, path: impl Into<String>, message: impl Into<String>) {
        self.issues.push(Issue {
            kind: IssueKind::Semantic,
            path: path.into(),
            message: message.into(),
        });
    }

    fn page_exists(&self, id: &str) -> bool {
        self.def.pages.iter().any(|p| p.id == id)
    }

    fn application(&mut self) {
        let app = &self.def.application;
        if let Err(e) = rustapex_core::Slug::parse(app.slug.as_str()) {
            self.push("/application/slug", e.to_string());
        }
        if let Some(home) = &app.home_page
            && !self.page_exists(home)
        {
            self.push("/application/home_page", format!("unknown page `{home}`"));
        }
        let declared_roles: HashSet<&str> = app
            .security
            .as_ref()
            .map(|s| s.roles.iter().map(String::as_str).collect())
            .unwrap_or_default();
        self.check_roles_declared(&declared_roles);
        self.themes();

        for (name, ds) in &self.def.datasources {
            if !ds
                .connection_secret
                .starts_with(crate::DATASOURCE_SECRET_PREFIX)
            {
                self.push(
                    format!("/datasources/{name}/connection_secret"),
                    format!(
                        "connection secret `{}` must start with `{}`; platform secrets such as DATABASE_URL can never be used by applications",
                        ds.connection_secret,
                        crate::DATASOURCE_SECRET_PREFIX
                    ),
                );
            }
        }

        if let Some(tz) = app.settings.as_ref().and_then(|s| s.timezone.as_deref())
            && !known_time_zone(tz)
        {
            self.push(
                "/application/settings/timezone",
                format!(
                    "unknown time zone `{tz}`; use an IANA name such as `Asia/Jakarta` or `UTC`"
                ),
            );
        }

        if let Some(nav) = &app.navigation {
            for (i, item) in nav.items.iter().enumerate() {
                if !self.page_exists(&item.page) {
                    self.push(
                        format!("/application/navigation/items/{i}/page"),
                        format!("unknown page `{}`", item.page),
                    );
                }
            }
        }
    }

    /// Every role referenced by an authorization must be declared in `application.security.roles`.
    fn check_roles_declared(&mut self, declared: &HashSet<&str>) {
        let mut missing = Vec::new();
        for (pi, page) in self.def.pages.iter().enumerate() {
            let base = format!("/pages/{pi}");
            if let Some(auth) = &page.authorization {
                collect_unknown(
                    &auth.roles,
                    declared,
                    &format!("{base}/authorization"),
                    &mut missing,
                );
            }
            for region in page.all_regions() {
                let rbase = format!("{base}/regions[{}]", region.id);
                if let Some(auth) = &region.authorization {
                    collect_unknown(
                        &auth.roles,
                        declared,
                        &format!("{rbase}/authorization"),
                        &mut missing,
                    );
                }
                for item in &region.items {
                    if let Some(auth) = &item.authorization {
                        let p = format!("{rbase}/items[{}]/authorization", item.name);
                        collect_unknown(&auth.roles, declared, &p, &mut missing);
                    }
                }
                for button in &region.buttons {
                    if let Some(auth) = &button.authorization {
                        let p = format!("{rbase}/buttons[{}]/authorization", button.name);
                        collect_unknown(&auth.roles, declared, &p, &mut missing);
                    }
                }
            }
        }
        if let Some(api) = &self.def.rest_api {
            for r in &api.resources {
                let base = format!("/rest_api/resources[{}]", r.name);
                collect_unknown(
                    &r.authorization.roles,
                    declared,
                    &format!("{base}/authorization"),
                    &mut missing,
                );
                if let Some(w) = &r.write_authorization {
                    collect_unknown(
                        &w.roles,
                        declared,
                        &format!("{base}/write_authorization"),
                        &mut missing,
                    );
                }
            }
            for e in &api.endpoints {
                collect_unknown(
                    &e.authorization.roles,
                    declared,
                    &format!(
                        "/rest_api/endpoints[{}/v{}]/authorization",
                        e.name, e.version
                    ),
                    &mut missing,
                );
            }
        }
        for j in &self.def.jobs {
            collect_unknown(
                &j.roles,
                declared,
                &format!("/jobs[{}]/roles", j.id),
                &mut missing,
            );
        }
        for (path, role) in missing {
            self.push(
                path,
                format!("role `{role}` is not declared in application.security.roles"),
            );
        }
    }

    fn pages(&mut self) {
        let mut ids = HashSet::new();
        let mut numbers = HashSet::new();
        let mut paths = HashSet::new();
        // Region ids are unique across the whole application so they stay stable identities.
        let mut region_ids: HashMap<&str, usize> = HashMap::new();

        for (pi, page) in self.def.pages.iter().enumerate() {
            let base = format!("/pages/{pi}");
            if !ids.insert(page.id.as_str()) {
                self.push(
                    format!("{base}/id"),
                    format!("duplicate page id `{}`", page.id),
                );
            }
            if !numbers.insert(page.page_number) {
                self.push(
                    format!("{base}/page_number"),
                    format!("duplicate page number {}", page.page_number),
                );
            }
            if !paths.insert(page.path.as_str()) {
                self.push(
                    format!("{base}/path"),
                    format!("duplicate page path `{}`", page.path),
                );
            }
            for region in page.all_regions() {
                if region_ids.insert(region.id.as_str(), pi).is_some() {
                    self.push(
                        format!("{base}/regions[{}]", region.id),
                        format!("duplicate region id `{}`", region.id),
                    );
                }
            }
            self.page(page, &base);
        }
    }

    fn page(&mut self, page: &Page, base: &str) {
        let mut item_names = HashSet::new();
        for item in page.all_items() {
            if !item_names.insert(item.name.as_str()) {
                self.push(
                    format!("{base}/items[{}]", item.name),
                    format!("duplicate item name `{}` on page", item.name),
                );
            }
        }
        let region_ids: HashSet<&str> = page.all_regions().map(|r| r.id.as_str()).collect();

        for region in page.all_regions() {
            self.region(page, region, base);
        }
        self.lov_cycles(page, base);

        // Buttons are submitted by name (E04-011), so a name must identify one button.
        let mut button_names = HashSet::new();
        for region in page.all_regions() {
            for button in &region.buttons {
                if !button_names.insert(button.name.as_str()) {
                    self.push(
                        format!("{base}/regions[{}]/buttons[{}]", region.id, button.name),
                        format!("duplicate button name `{}` on page", button.name),
                    );
                }
            }
        }

        // One record per page: the page submit pipeline edits the record of one form region.
        let forms: Vec<&Region> = page
            .all_regions()
            .filter(|r| r.kind == RegionType::Form && r.table_source().is_some())
            .collect();
        for extra in forms.iter().skip(1) {
            self.push(
                format!("{base}/regions[{}]", extra.id),
                format!(
                    "a page has at most one form region with a source (`{}` is the first)",
                    forms[0].id
                ),
            );
        }

        for (i, validation) in page.validations.iter().enumerate() {
            let vpath = format!("{base}/validations/{i}");
            if !item_names.contains(validation.item.as_str()) {
                self.push(
                    format!("{vpath}/item"),
                    format!("unknown item `{}`", validation.item),
                );
            }
            self.validation(validation, &vpath);
        }

        self.plugin_steps_per_page(page, base);
        for (ai, action) in page.actions.iter().enumerate() {
            self.action(
                page,
                action,
                &format!("{base}/actions/{ai}"),
                &item_names,
                &region_ids,
            );
        }
    }

    /// Dynamic actions (ADR-0021): which steps an event may run, what each step targets, and
    /// that a condition has an item to test.
    fn action(
        &mut self,
        page: &Page,
        action: &DynamicAction,
        abase: &str,
        item_names: &HashSet<&str>,
        region_ids: &HashSet<&str>,
    ) {
        let target_is_item = action
            .target
            .as_deref()
            .is_some_and(|t| item_names.contains(t));
        match action.target.as_deref() {
            Some(t) if !item_names.contains(t) && !region_ids.contains(t) => {
                self.push(
                    format!("{abase}/target"),
                    format!("unknown item or region `{t}`"),
                );
            }
            Some(t) if action.event == ActionEvent::Change && !item_names.contains(t) => {
                self.push(
                    format!("{abase}/target"),
                    format!("a `change` action listens to an item; `{t}` is a region"),
                );
            }
            None if matches!(action.event, ActionEvent::Change | ActionEvent::Click) => {
                self.push(
                    format!("{abase}/target"),
                    format!("a `{}` action needs a target", event_name(action.event)),
                );
            }
            _ => {}
        }
        if action.condition.is_some() && !target_is_item && action.target.is_some() {
            self.push(
                format!("{abase}/condition"),
                "a condition tests the value of the action's target, which must be an item",
            );
        } else if action.condition.is_some() && action.target.is_none() {
            self.push(
                format!("{abase}/condition"),
                "a condition tests the value of the action's target item; set `target`",
            );
        }
        if let Some(c) = &action.condition {
            let unary = matches!(
                c.operator,
                ConditionOperator::IsNull | ConditionOperator::IsNotNull
            );
            match (unary, &c.value) {
                (true, Some(_)) => self.push(
                    format!("{abase}/condition/value"),
                    format!("operator `{:?}` takes no value", c.operator),
                ),
                (false, None) => self.push(
                    format!("{abase}/condition/value"),
                    format!("operator `{:?}` needs a value", c.operator),
                ),
                _ => {}
            }
        }

        let buttons: HashMap<&str, ButtonAction> = page
            .all_regions()
            .flat_map(|r| &r.buttons)
            .map(|b| (b.name.as_str(), b.action))
            .collect();
        for (si, step) in action.execute.iter().enumerate() {
            let spath = format!("{abase}/execute/{si}");
            let kind = step.kind;
            if kind == ActionStepType::Plugin {
                if !event_allows(action.event, kind) {
                    self.push(
                        format!("{spath}/type"),
                        format!(
                            "a `{}` action cannot run `plugin`; allowed: {}",
                            event_name(action.event),
                            allowed_steps(action.event)
                        ),
                    );
                }
                self.plugin_step(page, step, &spath);
                continue;
            }
            if step.plugin.is_some() || step.action.is_some() || !step.inputs.is_empty() {
                self.push(
                    spath.clone(),
                    format!(
                        "`plugin`, `action` and `inputs` belong to `plugin` steps, not to `{}`",
                        step_name(kind)
                    ),
                );
            }
            if kind == ActionStepType::ExecuteQuery {
                self.push(
                    format!("{spath}/type"),
                    "`execute_query` is not supported: a report reads its query again when the page is submitted, or with step `refresh`",
                );
                continue;
            }
            if !event_allows(action.event, kind) {
                self.push(
                    format!("{spath}/type"),
                    format!(
                        "a `{}` action cannot run `{}`; allowed: {}",
                        event_name(action.event),
                        step_name(kind),
                        allowed_steps(action.event)
                    ),
                );
            }
            let tpath = format!("{spath}/target");
            match (&step.target, kind) {
                (None, kind) if kind.requires_target() => {
                    self.push(
                        tpath,
                        format!("step `{}` requires a target", step_name(kind)),
                    );
                }
                (Some(_), ActionStepType::Alert | ActionStepType::Submit) => {
                    self.push(tpath, format!("step `{}` takes no target", step_name(kind)));
                }
                (Some(t), ActionStepType::Navigate) => {
                    if !self.page_exists(t) {
                        self.push(tpath, format!("unknown page `{t}`"));
                    }
                }
                (
                    Some(t),
                    ActionStepType::SetValue | ActionStepType::Enable | ActionStepType::Disable,
                ) => {
                    if !item_names.contains(t.as_str()) {
                        self.push(
                            tpath,
                            format!(
                                "step `{}` targets an item; `{t}` is not one",
                                step_name(kind)
                            ),
                        );
                    }
                }
                (Some(t), ActionStepType::Refresh) => {
                    if !region_ids.contains(t.as_str()) {
                        self.push(
                            tpath,
                            format!("step `refresh` targets a region; `{t}` is not one"),
                        );
                    }
                }
                (Some(t), _)
                    if !item_names.contains(t.as_str()) && !region_ids.contains(t.as_str()) =>
                {
                    self.push(tpath, format!("unknown item or region `{t}`"));
                }
                _ => {}
            }
            let vpath = format!("{spath}/value");
            match kind {
                ActionStepType::Alert => {
                    if !step
                        .value
                        .as_ref()
                        .and_then(|v| v.as_str())
                        .is_some_and(|v| !v.trim().is_empty())
                    {
                        self.push(vpath, "step `alert` needs the message text as `value`");
                    }
                }
                ActionStepType::Submit => match step.value.as_ref().and_then(|v| v.as_str()) {
                    Some(name) => match buttons.get(name) {
                        None => self.push(vpath, format!("unknown button `{name}`")),
                        Some(ButtonAction::Navigate | ButtonAction::Cancel) => {
                            self.push(vpath, format!("button `{name}` does not submit the page"))
                        }
                        Some(_) => {}
                    },
                    None => self.push(
                        vpath,
                        "step `submit` needs the name of the button to submit as `value`",
                    ),
                },
                ActionStepType::Show
                | ActionStepType::Hide
                | ActionStepType::Enable
                | ActionStepType::Disable
                | ActionStepType::Refresh
                | ActionStepType::Navigate
                    if step.value.is_some() =>
                {
                    self.push(vpath, format!("step `{}` takes no value", step_name(kind)));
                }
                _ => {}
            }
        }
    }

    fn region(&mut self, page: &Page, region: &Region, base: &str) {
        let rbase = format!("{base}/regions[{}]", region.id);
        self.workflow_history(page, region, &rbase);
        self.editable_grid(page, region, &rbase);
        self.file_items(region, &rbase);
        self.display_region(region, &rbase);
        match &region.source {
            None if region.kind.requires_source() => {
                self.push(
                    format!("{rbase}/source"),
                    format!("region type `{:?}` requires a source", region.kind),
                );
            }
            Some(source) => {
                if !self.def.datasources.contains_key(source.datasource()) {
                    self.push(
                        format!("{rbase}/source/datasource"),
                        format!("unknown datasource `{}`", source.datasource()),
                    );
                }
                match source {
                    RegionSource::Table(table) if !table.columns.is_empty() => {
                        for item in &region.items {
                            if let Some(col) = &item.source
                                && !table.columns.contains(col)
                            {
                                self.push(
                                    format!("{rbase}/items[{}]/source", item.name),
                                    format!(
                                        "column `{col}` is not listed in the region source columns"
                                    ),
                                );
                            }
                        }
                        // A report may only sort by a column it reads (#129): the server
                        // allowlists sort columns, so anything else fails at run time.
                        for (i, o) in table.order_by.iter().enumerate() {
                            if !table.columns.contains(&o.column) {
                                self.push(
                                    format!("{rbase}/source/order_by/{i}/column"),
                                    format!(
                                        "column `{}` is not listed in the region source columns",
                                        o.column
                                    ),
                                );
                            }
                        }
                    }
                    RegionSource::Table(_) => {}
                    RegionSource::Query(query) => {
                        self.query_source(page, region, query, &format!("{rbase}/source"));
                    }
                }
            }
            None => {}
        }
        if let Some(link) = &region.row_link {
            let lpath = format!("{rbase}/row_link/page");
            if !matches!(
                region.kind,
                RegionType::Report | RegionType::InteractiveReport
            ) {
                self.push(
                    format!("{rbase}/row_link"),
                    "only report regions may have a row link",
                );
            } else {
                match self.def.page(&link.page) {
                    None => self.push(lpath, format!("unknown page `{}`", link.page)),
                    Some(target)
                        if !target
                            .all_regions()
                            .any(|r| r.kind == RegionType::Form && r.table_source().is_some()) =>
                    {
                        self.push(
                            lpath,
                            format!(
                                "page `{}` has no form region with a source to open the row in",
                                link.page
                            ),
                        );
                    }
                    Some(_) => {}
                }
                if let Some(query) = region.query_source()
                    && query.primary_key.is_none()
                {
                    self.push(
                        format!("{rbase}/source/primary_key"),
                        "a report with a query source needs `primary_key` to link its rows",
                    );
                }
            }
        }
        if !region.regions.is_empty()
            && !matches!(
                region.kind,
                RegionType::Container | RegionType::Tabs | RegionType::Modal
            )
        {
            self.push(
                format!("{rbase}/regions"),
                "only container, tabs and modal regions may have child regions",
            );
        }

        let mut button_names = HashSet::new();
        for button in &region.buttons {
            let bpath = format!("{rbase}/buttons[{}]", button.name);
            if !button_names.insert(button.name.as_str()) {
                self.push(bpath.clone(), format!("duplicate button `{}`", button.name));
            }
            if button.action == ButtonAction::Navigate
                && let Some(target) = &button.target_page
                && !self.page_exists(target)
            {
                self.push(
                    format!("{bpath}/target_page"),
                    format!("unknown page `{target}`"),
                );
            }
        }

        for item in &region.items {
            self.format_mask(item, &format!("{rbase}/items[{}]/format_mask", item.name));
            if let Some(lov) = &item.lov {
                self.lov(
                    page,
                    item,
                    lov,
                    &format!("{rbase}/items[{}]/lov", item.name),
                );
            }
        }
    }
}

/// Steps an event may run (ADR-0021). `change`/`load` decide what the page shows, `click`
/// only acts in the browser, `submit`/`before_save` only set values on the server.
fn event_allows(event: ActionEvent, step: ActionStepType) -> bool {
    use ActionStepType as S;
    match event {
        // `refresh` reloads the page's data and so the form: only a click may ask for that.
        ActionEvent::Change | ActionEvent::Load => matches!(
            step,
            S::Show | S::Hide | S::Enable | S::Disable | S::SetValue | S::Alert
        ),
        ActionEvent::Click => matches!(step, S::Alert | S::Navigate | S::Submit | S::Refresh),
        // A plugin runs once the submit has succeeded, never before the save.
        ActionEvent::Submit => matches!(step, S::SetValue | S::Plugin),
        ActionEvent::BeforeSave => step == S::SetValue,
    }
}

fn allowed_steps(event: ActionEvent) -> &'static str {
    match event {
        ActionEvent::Change | ActionEvent::Load => "show, hide, enable, disable, set_value, alert",
        ActionEvent::Click => "alert, navigate, submit, refresh",
        ActionEvent::Submit => "set_value, plugin",
        ActionEvent::BeforeSave => "set_value",
    }
}

fn event_name(event: ActionEvent) -> &'static str {
    match event {
        ActionEvent::Click => "click",
        ActionEvent::Change => "change",
        ActionEvent::Submit => "submit",
        ActionEvent::Load => "load",
        ActionEvent::BeforeSave => "before_save",
    }
}

fn step_name(step: ActionStepType) -> &'static str {
    use ActionStepType as S;
    match step {
        S::Show => "show",
        S::Hide => "hide",
        S::SetValue => "set_value",
        S::Enable => "enable",
        S::Disable => "disable",
        S::Refresh => "refresh",
        S::Navigate => "navigate",
        S::Submit => "submit",
        S::Alert => "alert",
        S::ExecuteQuery => "execute_query",
        S::Plugin => "plugin",
    }
}

/// An IANA time zone name, spelled exactly as the database spells it (`Asia/Jakarta`, `UTC`).
fn known_time_zone(name: &str) -> bool {
    jiff::tz::db()
        .get(name)
        .ok()
        .and_then(|tz| tz.iana_name().map(|n| n == name))
        .unwrap_or(false)
}

impl Checker<'_> {
    /// Query sources (schema 1.1, ADR-0015): report regions only, valid SQL or builder, and
    /// every bind variable names an item on the same page.
    fn query_source(&mut self, page: &Page, region: &Region, source: &QuerySource, path: &str) {
        if self.def.schema_version == "1.0" {
            self.push(
                format!("{path}/query"),
                "query sources need `schema_version: \"1.1\"`",
            );
        }
        if !region.kind.reads_rows() {
            self.push(
                format!("{path}/query"),
                format!(
                    "a `{:?}` region cannot use a query source; only report, chart, KPI and cards regions can (forms need a table)",
                    region.kind
                ),
            );
        }
        let qpath = format!("{path}/query");
        // Output columns, when the metadata knows them (query builder).
        let known_columns =
            self.query(Binds::Page(page), &source.datasource, &source.query, &qpath);
        let known_columns = known_columns.as_deref();
        if let Some(columns) = known_columns {
            let unknown = |c: &String| !columns.contains(c);
            if let Some(pk) = source.primary_key.as_ref().filter(|c| unknown(c)) {
                self.push(
                    format!("{path}/primary_key"),
                    format!("column `{pk}` is not selected by the query"),
                );
            }
            for (i, o) in source.order_by.iter().enumerate() {
                if unknown(&o.column) {
                    self.push(
                        format!("{path}/order_by/{i}/column"),
                        format!("column `{}` is not selected by the query", o.column),
                    );
                }
            }
        }
    }

    /// Table and query lists of values (E06-012, #122, #124).
    fn lov(&mut self, page: &Page, item: &Item, lov: &Lov, lpath: &str) {
        if let Some(ds) = lov.datasource()
            && !self.def.datasources.contains_key(ds)
        {
            self.push(
                format!("{lpath}/datasource"),
                format!("unknown datasource `{ds}`"),
            );
        }
        match lov {
            Lov::Static { .. } => {}
            Lov::Table { parents, .. } => {
                let mut seen = HashSet::new();
                for (i, parent) in parents.iter().enumerate() {
                    let ppath = format!("{lpath}/parents/{i}");
                    if parent.item == item.name {
                        self.push(
                            format!("{ppath}/item"),
                            "a list of values cannot depend on its own item",
                        );
                    } else if !page.all_items().any(|i| i.name == parent.item) {
                        self.push(
                            format!("{ppath}/item"),
                            format!("unknown item `{}` on this page", parent.item),
                        );
                    }
                    if !seen.insert(parent.item.as_str()) {
                        self.push(
                            format!("{ppath}/item"),
                            format!("item `{}` is listed twice", parent.item),
                        );
                    }
                }
            }
            Lov::Query { datasource, query } => {
                let qpath = format!("{lpath}/query");
                if self.def.schema_version == "1.0" {
                    self.push(
                        qpath.clone(),
                        "lists of values from a query need `schema_version: \"1.1\"`",
                    );
                }
                if let Some(columns) = self.query(Binds::Page(page), datasource, query, &qpath)
                    && columns.len() != 2
                {
                    self.push(
                        format!("{qpath}/select"),
                        "a list of values selects exactly two columns: the label, then the value",
                    );
                }
                let own = page.qualified_item_name(&item.name);
                if query.binds().iter().any(|b| b.eq_ignore_ascii_case(&own)) {
                    self.push(qpath, "a list of values cannot depend on its own item");
                }
            }
        }
    }

    /// Lists of values that depend on each other in a circle can never be filled (#122).
    fn lov_cycles(&mut self, page: &Page, base: &str) {
        let deps: HashMap<&str, Vec<String>> = page
            .all_items()
            .filter_map(|i| {
                i.lov
                    .as_ref()
                    .map(|l| (i.name.as_str(), l.depends_on(page)))
            })
            .collect();
        let mut reported = HashSet::new();
        for start in deps.keys().copied() {
            // Depth-first walk from `start`; a path that returns to `start` is a cycle.
            let mut stack: Vec<(String, Vec<String>)> = vec![(start.to_owned(), vec![])];
            let mut visited = HashSet::new();
            while let Some((node, path)) = stack.pop() {
                for next in deps.get(node.as_str()).into_iter().flatten() {
                    let mut p = path.clone();
                    p.push(next.clone());
                    if next == start {
                        // Report each cycle once, at its alphabetically first item.
                        let mut members = p.clone();
                        members.sort();
                        if members.first().map(String::as_str) == Some(start)
                            && reported.insert(members.join(","))
                            && next != &node
                        {
                            self.push(
                                format!("{base}/items[{start}]/lov"),
                                format!(
                                    "lists of values depend on each other in a circle: {start} → {}",
                                    p.join(" → ")
                                ),
                            );
                        }
                    } else if visited.insert(next.clone()) {
                        stack.push((next.clone(), p));
                    }
                }
            }
        }
    }

    /// A query (region source or list of values): valid SQL in the datasource's dialect or a
    /// valid builder, and every bind names an item on `page` or is `:APP_USER`. Returns the
    /// output columns when the metadata knows them (query builder).
    fn query(
        &mut self,
        page: Binds<'_>,
        datasource: &str,
        query: &Query,
        qpath: &str,
    ) -> Option<Vec<String>> {
        let mut known_columns: Option<Vec<String>> = None;
        match query {
            Query::Sql(sql) => {
                if let Some(ds) = self.def.datasources.get(datasource)
                    && !sql.dialect.runs_on(ds.kind)
                {
                    self.push(
                        format!("{qpath}/dialect"),
                        format!(
                            "dialect `{:?}` does not match datasource `{}`",
                            sql.dialect, datasource
                        ),
                    );
                }
                match crate::sql::check(sql.dialect, &sql.statement) {
                    Ok(checked) => {
                        for bind in &checked.binds {
                            self.bind(page, bind, &format!("{qpath}/statement"));
                        }
                    }
                    Err(e) => self.push(format!("{qpath}/statement"), e),
                }
            }
            Query::QueryBuilder(builder) => {
                self.aggregates(builder, qpath);
                known_columns = Some(builder.output_columns());
                for (i, filter) in builder.filters.iter().enumerate() {
                    let fpath = format!("{qpath}/filters/{i}");
                    match (filter.operator.takes_operand(), &filter.bind, &filter.value) {
                        (true, Some(_), Some(_)) => self.push(
                            fpath.clone(),
                            "a filter takes either `bind` or `value`, not both",
                        ),
                        (true, None, None) => self.push(
                            fpath.clone(),
                            format!("operator `{:?}` needs `bind` or `value`", filter.operator),
                        ),
                        (false, None, None) => {}
                        (false, _, _) => self.push(
                            fpath.clone(),
                            format!(
                                "operator `{:?}` takes no `bind` or `value`",
                                filter.operator
                            ),
                        ),
                        _ => {}
                    }
                    if let Some(bind) = &filter.bind {
                        self.bind(page, bind, &format!("{fpath}/bind"));
                    }
                }
            }
        }
        known_columns
    }

    fn bind(&mut self, scope: Binds<'_>, bind: &str, path: &str) {
        if crate::is_application_bind(bind) {
            return;
        }
        match scope {
            Binds::Page(page) if page.item_for_bind(bind).is_none() => self.push(
                path,
                format!(
                    "unknown bind variable `:{}`: it must name an item on this page (P{}_<ITEM>) or be :APP_USER",
                    bind.to_ascii_uppercase(),
                    page.page_number
                ),
            ),
            Binds::Endpoint(endpoint) if endpoint.parameter_for_bind(bind).is_none() => self.push(
                path,
                format!(
                    "unknown bind variable `:{}`: it must name a parameter of the endpoint or be :APP_USER",
                    bind.trim_start_matches(':').to_ascii_lowercase()
                ),
            ),
            _ => {}
        }
    }

    /// Parameters each validation type needs at runtime (E04-012).
    fn validation(&mut self, v: &Validation, vpath: &str) {
        let value = v.value.as_ref();
        match v.kind {
            ValidationType::MinLength | ValidationType::MaxLength => {
                if value.and_then(length_param).is_none() {
                    self.push(
                        format!("{vpath}/value"),
                        "length validations need a whole number of characters (0 or more)",
                    );
                }
            }
            ValidationType::GreaterThan | ValidationType::LessThan => {
                if value.and_then(comparable_param).is_none() {
                    self.push(
                        format!("{vpath}/value"),
                        "comparison validations need a number or a date (YYYY-MM-DD)",
                    );
                }
            }
            ValidationType::Range => {
                if let (Some(min), Some(max)) = (v.min, v.max)
                    && min > max
                {
                    self.push(
                        format!("{vpath}/min"),
                        "`min` must not be greater than `max`",
                    );
                }
            }
            ValidationType::Pattern => match value {
                Some(serde_json::Value::String(p)) => {
                    if let Err(e) = crate::pattern::compile(p) {
                        self.push(format!("{vpath}/value"), e);
                    }
                }
                _ => self.push(
                    format!("{vpath}/value"),
                    "pattern validations need a regular expression as text",
                ),
            },
            ValidationType::Required | ValidationType::Email => {}
        }
    }

    /// Format masks must be supported and fit the item type (E04-007).
    fn format_mask(&mut self, item: &Item, path: &str) {
        let Some(text) = &item.format_mask else {
            return;
        };
        let mask = match FormatMask::parse(text) {
            Ok(m) => m,
            Err(e) => {
                self.push(path, e.to_string());
                return;
            }
        };
        let fits = matches!(
            (&mask, item.kind),
            (_, ItemType::DisplayOnly | ItemType::Hidden)
                | (FormatMask::Number(_), ItemType::Number)
                | (FormatMask::Date(_), ItemType::Date)
        );
        if !fits {
            self.push(
                path,
                format!("a {mask} cannot be used on a `{:?}` item", item.kind),
            );
        }
    }
}

/// A length parameter: a non-negative whole number (number or digit string).
#[must_use]
pub fn length_param(value: &serde_json::Value) -> Option<usize> {
    match value {
        serde_json::Value::Number(n) => n.as_u64().and_then(|n| usize::try_from(n).ok()),
        serde_json::Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// A comparable value of `greater_than`, `less_than` and `range` validations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Comparable {
    Number(rust_decimal::Decimal),
    Date(time::Date),
}

impl Comparable {
    /// Reads a decimal number (plain or scientific) or a `YYYY-MM-DD` date from text.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if let Ok(d) = text.parse::<rust_decimal::Decimal>() {
            return Some(Self::Number(d));
        }
        if let Ok(d) = rust_decimal::Decimal::from_scientific(text) {
            return Some(Self::Number(d));
        }
        let date_format = time::macros::format_description!("[year]-[month]-[day]");
        time::Date::parse(text, date_format).ok().map(Self::Date)
    }

    /// Reads a JSON number or string.
    #[must_use]
    pub fn from_json(value: &serde_json::Value) -> Option<Self> {
        match value {
            serde_json::Value::Number(n) => Self::parse(&n.to_string()),
            serde_json::Value::String(s) => Self::parse(s),
            _ => None,
        }
    }

    /// The same kind of value (both numbers or both dates) can be compared.
    #[must_use]
    pub fn same_kind(&self, other: &Self) -> bool {
        matches!(
            (self, other),
            (Self::Number(_), Self::Number(_)) | (Self::Date(_), Self::Date(_))
        )
    }
}

/// A comparison parameter: a decimal number or a `YYYY-MM-DD` date.
#[must_use]
pub fn comparable_param(value: &serde_json::Value) -> Option<Comparable> {
    Comparable::from_json(value)
}

/// `v1`, `v2` …: the path segment of an endpoint version.
fn is_version_segment(name: &str) -> bool {
    name.strip_prefix('v')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn collect_unknown(
    roles: &[String],
    declared: &HashSet<&str>,
    path: &str,
    out: &mut Vec<(String, String)>,
) {
    for role in roles {
        if !declared.contains(role.as_str()) {
            out.push((path.to_owned(), role.clone()));
        }
    }
}

impl Checker<'_> {
    /// Workflow history regions (schema 1.2, E09-007): they name a declared workflow whose
    /// subject is the table of a form region on the same page (the record the page opened),
    /// and read nothing themselves. `workflow` belongs to these regions only.
    fn workflow_history(&mut self, page: &Page, region: &Region, rbase: &str) {
        if region.kind != RegionType::WorkflowHistory {
            if region.workflow.is_some() {
                self.push(
                    format!("{rbase}/workflow"),
                    "only workflow history regions may name a workflow",
                );
            }
            return;
        }
        if matches!(self.def.schema_version.as_str(), "1.0" | "1.1") {
            self.push(
                format!("{rbase}/type"),
                "workflow history regions need `schema_version: \"1.2\"`",
            );
        }
        if region.source.is_some() {
            self.push(
                format!("{rbase}/source"),
                "a workflow history region reads the workflow trail and takes no source",
            );
        }
        if !region.items.is_empty() || !region.buttons.is_empty() {
            self.push(
                rbase.to_owned(),
                "a workflow history region has no items or buttons",
            );
        }
        let wpath = format!("{rbase}/workflow");
        let Some(id) = &region.workflow else {
            self.push(wpath, "a workflow history region needs `workflow`");
            return;
        };
        let Some(wf) = self.def.workflows.iter().find(|w| &w.id == id) else {
            self.push(wpath, format!("unknown workflow `{id}`"));
            return;
        };
        let subject = &wf.subject;
        let on_page = page.all_regions().any(|r| {
            r.kind == RegionType::Form
                && r.table_source().is_some_and(|t| {
                    t.datasource == subject.datasource
                        && t.table == subject.table
                        && t.schema == subject.schema
                })
        });
        if !on_page {
            self.push(
                wpath,
                format!(
                    "page `{}` has no form region on `{}`, the subject of workflow `{id}`",
                    page.id, subject.table
                ),
            );
        }
    }

    /// Step service level (E09-009): a due time within a year, a declared escalation role, and
    /// an escalation that hands the task to someone else than the step's own assignee.
    fn workflow_sla(
        &mut self,
        step: &WorkflowStep,
        sla: &WorkflowSla,
        path: &str,
        declared: &HashSet<&str>,
    ) {
        match sla.due_in_seconds() {
            Some(s) if s <= WorkflowSla::MAX_SECONDS => {}
            _ => self.push(
                format!("{path}/due_in"),
                "`due_in` is hours (`48h`) or days (`2d`), at most 365 days",
            ),
        }
        match &sla.escalate_to {
            Some(WorkflowAssignee::Role { role }) if !declared.contains(role.as_str()) => {
                self.push(
                    format!("{path}/escalate_to/role"),
                    format!("role `{role}` is not declared in application.security.roles"),
                );
            }
            Some(WorkflowAssignee::Column { .. }) => self.push(
                format!("{path}/escalate_to"),
                "a task escalates to a role or named users",
            ),
            Some(to) if step.assignee.as_ref() == Some(to) => self.push(
                format!("{path}/escalate_to"),
                "`escalate_to` is the step's own assignee; escalation would change nothing",
            ),
            _ => {}
        }
    }

    /// Workflows (schema 1.2, E09-001, ADR-0023): ids, subject, roles, step kinds and a step
    /// graph that always ends — every reference resolves, every step is reachable from the
    /// start, every decision has a default route, and there is no loop.
    fn workflows(&mut self) {
        if self.def.workflows.is_empty() {
            return;
        }
        if matches!(self.def.schema_version.as_str(), "1.0" | "1.1") {
            self.push("/workflows", "workflows need `schema_version: \"1.2\"`");
        }
        let security = self.def.application.security.as_ref();
        if security.and_then(|s| s.authentication) == Some(false) {
            self.push(
                "/workflows",
                "workflows need signed-in users; remove `application.security.authentication: false`",
            );
        }
        let declared: HashSet<&str> = security
            .map(|s| s.roles.iter().map(String::as_str).collect())
            .unwrap_or_default();
        for (i, page) in self.def.pages.iter().enumerate() {
            if page.path == crate::INBOX_PATH {
                self.push(
                    format!("/pages/{i}/path"),
                    format!(
                        "path `{}` is the workflow inbox in applications with workflows; choose another path",
                        crate::INBOX_PATH
                    ),
                );
            }
        }
        let mut ids = HashSet::new();
        for wf in &self.def.workflows {
            let base = format!("/workflows[{}]", wf.id);
            if !ids.insert(wf.id.as_str()) {
                self.push(base.clone(), format!("duplicate workflow id `{}`", wf.id));
            }
            self.workflow(wf, &base, &declared);
        }
    }

    /// The REST API (schema 1.4, E11-001, ADR-0031): unique resource names, a known datasource,
    /// an explicit key and column list, and read-only columns among the listed ones.
    fn rest_api(&mut self) {
        let Some(api) = &self.def.rest_api else {
            return;
        };
        if matches!(
            self.def.schema_version.as_str(),
            "1.0" | "1.1" | "1.2" | "1.3"
        ) {
            self.push("/rest_api", "the REST API needs `schema_version: \"1.4\"`");
        }
        let mut names = HashSet::new();
        for r in &api.resources {
            let base = format!("/rest_api/resources[{}]", r.name);
            if !names.insert(r.name.as_str()) {
                self.push(base.clone(), format!("duplicate resource `{}`", r.name));
            }
            let src = &r.source;
            if !self.def.datasources.contains_key(&src.datasource) {
                self.push(
                    format!("{base}/source/datasource"),
                    format!("unknown datasource `{}`", src.datasource),
                );
            }
            if src.columns.is_empty() {
                self.push(
                    format!("{base}/source/columns"),
                    "list the columns the API exposes",
                );
            }
            match &src.primary_key {
                None => self.push(
                    format!("{base}/source/primary_key"),
                    "a REST resource needs `source.primary_key`",
                ),
                Some(pk) if !src.columns.is_empty() && !src.columns.contains(pk) => self.push(
                    format!("{base}/source/primary_key"),
                    format!("primary key `{pk}` must be one of `source.columns`"),
                ),
                Some(_) => {}
            }
            for (i, o) in src.order_by.iter().enumerate() {
                if !src.columns.contains(&o.column) {
                    self.push(
                        format!("{base}/source/order_by/{i}/column"),
                        format!("column `{}` is not in `source.columns`", o.column),
                    );
                }
            }
            for c in &r.read_only_columns {
                if !src.columns.contains(c) {
                    self.push(
                        format!("{base}/read_only_columns"),
                        format!("column `{c}` is not in `source.columns`"),
                    );
                }
            }
            if r.write_authorization.is_some() && !r.operations.iter().any(|o| o.writes()) {
                self.push(
                    format!("{base}/write_authorization"),
                    "the resource has no create, update or delete operation",
                );
            }
            if is_version_segment(&r.name) {
                self.push(
                    format!("{base}/name"),
                    format!(
                        "`{}` is reserved for endpoint versions (`v1`, `v2` …)",
                        r.name
                    ),
                );
            }
        }
        let mut endpoints = HashSet::new();
        for e in &api.endpoints {
            let base = format!("/rest_api/endpoints[{}/v{}]", e.name, e.version);
            if !endpoints.insert((e.name.as_str(), e.version)) {
                self.push(
                    base.clone(),
                    format!("duplicate endpoint `{}` version {}", e.name, e.version),
                );
            }
            if let Some(source) = &e.source
                && !self.def.datasources.contains_key(&source.datasource)
            {
                self.push(
                    format!("{base}/source/datasource"),
                    format!("unknown datasource `{}`", source.datasource),
                );
            }
            let mut params = HashSet::new();
            for (i, p) in e.parameters.iter().enumerate() {
                let path = format!("{base}/parameters/{i}/name");
                if !params.insert(p.name.as_str()) {
                    self.push(path.clone(), format!("duplicate parameter `{}`", p.name));
                }
                if crate::model::RESERVED_REST_PARAMETERS.contains(&p.name.as_str())
                    || crate::is_application_bind(&p.name)
                {
                    self.push(
                        path,
                        format!("`{}` is reserved for list parameters", p.name),
                    );
                }
            }
            self.endpoint_process(e, &base);
            let Some(source) = &e.source else {
                continue;
            };
            let qpath = format!("{base}/source/query");
            if let Some(columns) = self.query(
                Binds::Endpoint(e),
                &source.datasource,
                &source.query,
                &qpath,
            ) {
                let unknown = |c: &String| !columns.contains(c);
                if let Some(pk) = source.primary_key.as_ref().filter(|c| unknown(c)) {
                    self.push(
                        format!("{base}/source/primary_key"),
                        format!("column `{pk}` is not selected by the query"),
                    );
                }
                for (i, o) in source.order_by.iter().enumerate() {
                    if unknown(&o.column) {
                        self.push(
                            format!("{base}/source/order_by/{i}/column"),
                            format!("column `{}` is not selected by the query", o.column),
                        );
                    }
                }
            }
        }
    }

    /// Writing endpoints (schema 1.10, E11-007, ADR-0048): a `get` endpoint reads its query
    /// and runs no process; `post`, `put` and `delete` run exactly one process and have no
    /// query. The process names declared parameters, and its method fits what it does.
    fn endpoint_process(&mut self, e: &crate::model::RestEndpoint, base: &str) {
        use crate::model::{RestMethod, RestProcess};
        let before_1_10 = matches!(
            self.def.schema_version.as_str(),
            "1.0" | "1.1" | "1.2" | "1.3" | "1.4" | "1.5" | "1.6" | "1.7" | "1.8" | "1.9"
        );
        if before_1_10 && (!e.method.is_get() || e.process.is_some() || !e.validations.is_empty()) {
            self.push(
                base.to_owned(),
                "writing endpoints (`method`, `process`, `validations`) need `schema_version: \"1.10\"`",
            );
        }
        let declared: HashSet<&str> = e.parameters.iter().map(|p| p.name.as_str()).collect();
        let param = |name: &str| declared.contains(name);
        match (e.method, &e.process, &e.source) {
            (RestMethod::Get, None, Some(_)) => {}
            (RestMethod::Get, None, None) => {
                self.push(
                    format!("{base}/source"),
                    "a `get` endpoint needs a query `source`",
                );
            }
            (RestMethod::Get, Some(_), _) => self.push(
                format!("{base}/process"),
                "a `get` endpoint only reads; use `post`, `put` or `delete` to run a process",
            ),
            (_, None, _) => self.push(
                format!("{base}/process"),
                format!("a `{}` endpoint needs a `process`", e.method.as_str()),
            ),
            (_, Some(_), Some(_)) => self.push(
                format!("{base}/source"),
                "a writing endpoint has no query `source`",
            ),
            (method, Some(process), None) => {
                match process {
                    RestProcess::Write {
                        datasource,
                        key,
                        values,
                        primary_key,
                        ..
                    } => {
                        if values.contains_key(primary_key) {
                            self.push(
                            format!("{base}/process/values/{primary_key}"),
                            "the primary key is never written; a `put` or `delete` names the record with `key`",
                        );
                        }
                        if !self.def.datasources.contains_key(datasource) {
                            self.push(
                                format!("{base}/process/datasource"),
                                format!("unknown datasource `{datasource}`"),
                            );
                        }
                        let needs_key = matches!(method, RestMethod::Put | RestMethod::Delete);
                        match key {
                        Some(_) if !needs_key => self.push(
                            format!("{base}/process/key"),
                            format!("a `{}` endpoint creates a record: it takes no key", method.as_str()),
                        ),
                        Some(k) if !param(k) => self.push(
                            format!("{base}/process/key"),
                            format!("`{k}` is not a parameter of the endpoint"),
                        ),
                        None if needs_key => self.push(
                            format!("{base}/process/key"),
                            format!("a `{}` endpoint needs the parameter that holds the record's key", method.as_str()),
                        ),
                        _ => {}
                    }
                        if method == RestMethod::Delete && !values.is_empty() {
                            self.push(
                                format!("{base}/process/values"),
                                "a `delete` endpoint writes no values",
                            );
                        }
                        if method != RestMethod::Delete && values.is_empty() {
                            self.push(
                                format!("{base}/process/values"),
                                "say which columns the endpoint writes",
                            );
                        }
                        for (column, v) in values {
                            let path = format!("{base}/process/values/{column}");
                            let sources = usize::from(v.parameter.is_some())
                                + usize::from(v.value.is_some())
                                + usize::from(v.username.is_some());
                            if sources != 1 {
                                self.push(
                                path.clone(),
                                "a value comes from exactly one of `parameter`, `value` and `username: true`",
                            );
                            }
                            if let Some(p) = &v.parameter
                                && !param(p)
                            {
                                self.push(
                                    format!("{path}/parameter"),
                                    format!("`{p}` is not a parameter of the endpoint"),
                                );
                            }
                        }
                    }
                    RestProcess::Enqueue { job } => {
                        self.enqueue_process(e, job, base);
                    }
                    RestProcess::Workflow {
                        workflow,
                        key,
                        comment,
                        ..
                    } => {
                        if method != RestMethod::Post {
                            self.push(format!("{base}/method"), "a workflow endpoint is a `post`");
                        }
                        if self.def.workflow(workflow).is_none() {
                            self.push(
                                format!("{base}/process/workflow"),
                                format!("unknown workflow `{workflow}`"),
                            );
                        }
                        for (field, name) in [("key", Some(key)), ("comment", comment.as_ref())] {
                            if let Some(n) = name
                                && !param(n)
                            {
                                self.push(
                                    format!("{base}/process/{field}"),
                                    format!("`{n}` is not a parameter of the endpoint"),
                                );
                            }
                        }
                    }
                }
            }
        }
        if e.method.is_get() && !e.validations.is_empty() {
            self.push(
                format!("{base}/validations"),
                "validations belong to writing endpoints",
            );
        }
        let mut ids = HashSet::new();
        for (i, v) in e.validations.iter().enumerate() {
            let vpath = format!("{base}/validations/{i}");
            if !ids.insert(v.id.as_str()) {
                self.push(vpath.clone(), format!("duplicate validation `{}`", v.id));
            }
            if !param(&v.item) {
                self.push(
                    format!("{vpath}/item"),
                    format!("`{}` is not a parameter of the endpoint", v.item),
                );
            }
            self.validation(v, &vpath);
        }
    }

    /// An `enqueue` endpoint process (schema 1.11, ADR-0049): a `post` that names a declared
    /// job, whose every parameter it passes on by name and type, so the job's required
    /// parameters are required by the endpoint too.
    fn enqueue_process(&mut self, e: &RestEndpoint, job: &str, base: &str) {
        if e.method != crate::model::RestMethod::Post {
            self.push(
                format!("{base}/method"),
                "an `enqueue` endpoint is a `post`",
            );
        }
        if self.before("1.11") {
            self.push(
                format!("{base}/process"),
                "the `enqueue` process needs `schema_version: \"1.11\"`",
            );
        }
        let Some(j) = self.def.job(job) else {
            self.push(
                format!("{base}/process/job"),
                format!("unknown job `{job}`"),
            );
            return;
        };
        for (i, p) in e.parameters.iter().enumerate() {
            match j.parameters.iter().find(|q| q.name == p.name) {
                None => self.push(
                    format!("{base}/parameters/{i}/name"),
                    format!("job `{job}` has no parameter `{}`", p.name),
                ),
                Some(q) if q.kind != p.kind => self.push(
                    format!("{base}/parameters/{i}/type"),
                    format!("parameter `{}` of job `{job}` has another type", p.name),
                ),
                Some(q) if q.required && !p.required => self.push(
                    format!("{base}/parameters/{i}/required"),
                    format!("job `{job}` requires parameter `{}`", p.name),
                ),
                Some(_) => {}
            }
        }
        for q in j.parameters.iter().filter(|q| q.required) {
            if !e.parameters.iter().any(|p| p.name == q.name) {
                self.push(
                    format!("{base}/parameters"),
                    format!("job `{job}` requires parameter `{}`", q.name),
                );
            }
        }
    }

    /// Whether the document's schema version is older than `version` (both `1.x`).
    fn before(&self, version: &str) -> bool {
        let minor = |v: &str| {
            v.strip_prefix("1.")
                .and_then(|m| m.parse::<u32>().ok())
                .unwrap_or(0)
        };
        minor(&self.def.schema_version) < minor(version)
    }

    /// Application jobs (schema 1.11, E02-008, ADR-0049): unique ids, a schedule that fits in
    /// a slot, attempts in range, parameters and validations like a writing endpoint's, and a
    /// process whose references resolve and whose operation fits what it writes.
    fn jobs(&mut self) {
        use crate::model::{JobProcess, JobWriteOperation};
        let def = self.def;
        if !def.jobs.is_empty() && self.before("1.11") {
            self.push("/jobs", "application jobs need `schema_version: \"1.11\"`");
        }
        if def.jobs.len() > 50 {
            self.push("/jobs", "an application declares at most 50 jobs");
        }
        let mut ids = HashSet::new();
        for j in &def.jobs {
            let base = format!("/jobs[{}]", j.id);
            if !ids.insert(j.id.as_str()) {
                self.push(base.clone(), format!("duplicate job `{}`", j.id));
            }
            if j.roles.is_empty() {
                self.push(
                    format!("{base}/roles"),
                    "name the application roles the job runs with",
                );
            }
            if let Some(s) = &j.schedule {
                if !(MIN_JOB_EVERY..=MAX_JOB_EVERY).contains(&s.every) {
                    self.push(
                        format!("{base}/schedule/every"),
                        format!(
                            "a job runs every {MIN_JOB_EVERY} to {MAX_JOB_EVERY} seconds (30 days)"
                        ),
                    );
                }
                if s.offset.is_some_and(|o| o >= s.every) {
                    self.push(
                        format!("{base}/schedule/offset"),
                        "the offset is shorter than `every`",
                    );
                }
                for (i, p) in j.parameters.iter().enumerate() {
                    if p.required {
                        self.push(
                            format!("{base}/parameters/{i}/required"),
                            "a scheduled run gives no parameters, so a scheduled job requires none",
                        );
                    }
                }
            }
            if let Some(n) = j.max_attempts
                && !(1..=10).contains(&n)
            {
                self.push(format!("{base}/max_attempts"), "a job has 1 to 10 attempts");
            }
            let mut params = HashSet::new();
            for (i, p) in j.parameters.iter().enumerate() {
                if !params.insert(p.name.as_str()) {
                    self.push(
                        format!("{base}/parameters/{i}/name"),
                        format!("duplicate parameter `{}`", p.name),
                    );
                }
            }
            let param = |name: &str| params.contains(name);
            let mut vids = HashSet::new();
            for (i, v) in j.validations.iter().enumerate() {
                let vpath = format!("{base}/validations/{i}");
                if !vids.insert(v.id.as_str()) {
                    self.push(vpath.clone(), format!("duplicate validation `{}`", v.id));
                }
                if !param(&v.item) {
                    self.push(
                        format!("{vpath}/item"),
                        format!("`{}` is not a parameter of the job", v.item),
                    );
                }
                self.validation(v, &vpath);
            }
            let ppath = format!("{base}/process");
            match &j.process {
                JobProcess::Write {
                    operation,
                    datasource,
                    primary_key,
                    key,
                    values,
                    ..
                } => {
                    if !def.datasources.contains_key(datasource) {
                        self.push(
                            format!("{ppath}/datasource"),
                            format!("unknown datasource `{datasource}`"),
                        );
                    }
                    if values.contains_key(primary_key) {
                        self.push(
                            format!("{ppath}/values/{primary_key}"),
                            "the primary key is never written; `update` and `delete` name the record with `key`",
                        );
                    }
                    let needs_key = *operation != JobWriteOperation::Create;
                    match key {
                        Some(_) if !needs_key => self.push(
                            format!("{ppath}/key"),
                            "`create` makes a new record: it takes no key",
                        ),
                        Some(k) if !param(k) => self.push(
                            format!("{ppath}/key"),
                            format!("`{k}` is not a parameter of the job"),
                        ),
                        None if needs_key => self.push(
                            format!("{ppath}/key"),
                            format!(
                                "`{}` needs the parameter that holds the record's key",
                                operation.as_str()
                            ),
                        ),
                        _ => {}
                    }
                    if *operation == JobWriteOperation::Delete && !values.is_empty() {
                        self.push(format!("{ppath}/values"), "`delete` writes no values");
                    }
                    if *operation != JobWriteOperation::Delete && values.is_empty() {
                        self.push(
                            format!("{ppath}/values"),
                            "say which columns the job writes",
                        );
                    }
                    for (column, v) in values {
                        let path = format!("{ppath}/values/{column}");
                        let sources = usize::from(v.parameter.is_some())
                            + usize::from(v.value.is_some())
                            + usize::from(v.username.is_some());
                        if sources != 1 {
                            self.push(
                                path.clone(),
                                "a value comes from exactly one of `parameter`, `value` and `username: true`",
                            );
                        }
                        if let Some(p) = &v.parameter
                            && !param(p)
                        {
                            self.push(
                                format!("{path}/parameter"),
                                format!("`{p}` is not a parameter of the job"),
                            );
                        }
                    }
                }
                JobProcess::Workflow {
                    workflow,
                    key,
                    comment,
                    ..
                } => {
                    if def.workflow(workflow).is_none() {
                        self.push(
                            format!("{ppath}/workflow"),
                            format!("unknown workflow `{workflow}`"),
                        );
                    }
                    for (field, name) in [("key", Some(key)), ("comment", comment.as_ref())] {
                        if let Some(n) = name
                            && !param(n)
                        {
                            self.push(
                                format!("{ppath}/{field}"),
                                format!("`{n}` is not a parameter of the job"),
                            );
                        }
                    }
                }
                JobProcess::Plugin { inputs, .. } => {
                    for (name, input) in inputs {
                        let path = format!("{ppath}/inputs/{name}");
                        if usize::from(input.parameter.is_some())
                            + usize::from(input.value.is_some())
                            != 1
                        {
                            self.push(
                                path.clone(),
                                "an input comes from exactly one of `parameter` and `value`",
                            );
                        }
                        if let Some(p) = &input.parameter
                            && !param(p)
                        {
                            self.push(
                                format!("{path}/parameter"),
                                format!("`{p}` is not a parameter of the job"),
                            );
                        }
                    }
                }
            }
        }
    }

    /// Row policies (schema 1.3, E07-012, ADR-0029; 1.9, E07-015, ADR-0047): every reference
    /// resolves and every condition compares with exactly one thing, or with nothing for the
    /// null tests.
    fn row_policies(&mut self) {
        let security = self.def.application.security.as_ref();
        let attributes: HashSet<&str> = security
            .map(|s| s.user_attributes.iter().map(String::as_str).collect())
            .unwrap_or_default();
        let roles: HashSet<&str> = security
            .map(|s| s.roles.iter().map(String::as_str).collect())
            .unwrap_or_default();
        let old = matches!(self.def.schema_version.as_str(), "1.0" | "1.1" | "1.2");
        let before_1_9 = matches!(
            self.def.schema_version.as_str(),
            "1.0" | "1.1" | "1.2" | "1.3" | "1.4" | "1.5" | "1.6" | "1.7" | "1.8"
        );
        if old && !attributes.is_empty() {
            self.push(
                "/application/security/user_attributes",
                "user attributes need `schema_version: \"1.3\"`",
            );
        }
        if old && !self.def.row_policies.is_empty() {
            self.push(
                "/row_policies",
                "row policies need `schema_version: \"1.3\"`",
            );
        }
        let mut ids = HashSet::new();
        for policy in &self.def.row_policies {
            let base = format!("/row_policies[{}]", policy.id);
            if !ids.insert(policy.id.as_str()) {
                self.push(
                    base.clone(),
                    format!("duplicate row policy id `{}`", policy.id),
                );
            }
            if !self.def.datasources.contains_key(&policy.datasource) {
                self.push(
                    format!("{base}/datasource"),
                    format!("unknown datasource `{}`", policy.datasource),
                );
            }
            for role in &policy.bypass_roles {
                if !roles.contains(role.as_str()) {
                    self.push(
                        format!("{base}/bypass_roles"),
                        format!("role `{role}` is not declared in application.security.roles"),
                    );
                }
            }
            if before_1_9 && !policy.applies_to.is_empty() {
                self.push(
                    format!("{base}/applies_to"),
                    "read and write row policies need `schema_version: \"1.9\"`",
                );
            }
            for (i, c) in policy.conditions.iter().enumerate() {
                let path = format!("{base}/conditions/{i}");
                if before_1_9 && (c.operator.is_some() || c.values.is_some()) {
                    self.push(
                        path.clone(),
                        "row condition operators and fixed values need `schema_version: \"1.9\"`",
                    );
                }
                if let Some(name) = &c.attribute
                    && !attributes.contains(name.as_str())
                {
                    self.push(
                        format!("{path}/attribute"),
                        format!(
                            "attribute `{name}` is not declared in application.security.user_attributes"
                        ),
                    );
                }
                let sources = usize::from(c.attribute.is_some())
                    + usize::from(c.username.is_some())
                    + usize::from(c.values.is_some());
                let operator = c.operator();
                if operator.takes_values() && sources != 1 {
                    self.push(
                        path,
                        "a condition needs exactly one of `attribute`, `username: true` and `values`",
                    );
                } else if !operator.takes_values() && sources != 0 {
                    self.push(
                        path,
                        "`is_null` and `is_not_null` compare with nothing: remove `attribute`, `username` and `values`",
                    );
                }
            }
        }
    }

    fn workflow(&mut self, wf: &Workflow, base: &str, declared: &HashSet<&str>) {
        if !self.def.datasources.contains_key(&wf.subject.datasource) {
            self.push(
                format!("{base}/subject/datasource"),
                format!("unknown datasource `{}`", wf.subject.datasource),
            );
        }
        for role in &wf.start.roles {
            if !declared.contains(role.as_str()) {
                self.push(
                    format!("{base}/start/roles"),
                    format!("role `{role}` is not declared in application.security.roles"),
                );
            }
        }

        for (value, key) in [
            (&wf.return_status, "return_status"),
            (&wf.cancel_status, "cancel_status"),
        ] {
            if value.is_some() && wf.subject.status_column.is_none() {
                self.push(
                    format!("{base}/{key}"),
                    format!("`{key}` needs `subject.status_column` to write it to"),
                );
            }
        }

        let mut step_ids = HashSet::new();
        for step in &wf.steps {
            if !step_ids.insert(step.id.as_str()) {
                self.push(
                    format!("{base}/steps[{}]", step.id),
                    format!("duplicate step id `{}`", step.id),
                );
            }
        }
        match wf.step(&wf.start.step) {
            None => self.push(
                format!("{base}/start/step"),
                format!("unknown step `{}`", wf.start.step),
            ),
            Some(s) if s.is_terminal() => self.push(
                format!("{base}/start/step"),
                format!("the start step `{}` must be an approval step", s.id),
            ),
            Some(_) => {}
        }

        for step in &wf.steps {
            let spath = format!("{base}/steps[{}]", step.id);
            if step.status.is_some() && wf.subject.status_column.is_none() {
                self.push(
                    format!("{spath}/status"),
                    "a step status needs `subject.status_column` to write it to",
                );
            }
            match step.kind {
                WorkflowStepType::Approval => {
                    match &step.assignee {
                        None => self.push(
                            format!("{spath}/assignee"),
                            "an approval step needs an `assignee`",
                        ),
                        Some(WorkflowAssignee::Role { role })
                            if !declared.contains(role.as_str()) =>
                        {
                            self.push(
                                format!("{spath}/assignee/role"),
                                format!(
                                    "role `{role}` is not declared in application.security.roles"
                                ),
                            );
                        }
                        Some(_) => {}
                    }
                    if step.outcome.is_some() {
                        self.push(
                            format!("{spath}/outcome"),
                            "only terminal steps have an outcome",
                        );
                    }
                    if let Some(sla) = &step.sla {
                        self.workflow_sla(step, sla, &format!("{spath}/sla"), declared);
                    }
                    for decision in Decision::ALL {
                        let dpath = format!("{spath}/{}", decision.key());
                        match step.next(decision) {
                            None => self.push(
                                dpath,
                                format!("an approval step needs `{}`", decision.key()),
                            ),
                            Some(next) => self.workflow_next(wf, next, &step.id, &dpath),
                        }
                    }
                }
                WorkflowStepType::Terminal => {
                    for (present, key) in [
                        (step.assignee.is_some(), "assignee"),
                        (step.on_approve.is_some(), "on_approve"),
                        (step.on_reject.is_some(), "on_reject"),
                        (step.sla.is_some(), "sla"),
                    ] {
                        if present {
                            self.push(
                                format!("{spath}/{key}"),
                                format!("a terminal step has no `{key}`; the instance ends here"),
                            );
                        }
                    }
                    if step.outcome.is_none() {
                        self.push(
                            format!("{spath}/outcome"),
                            "a terminal step needs an `outcome` (approved or rejected)",
                        );
                    }
                }
            }
        }

        // The graph: only meaningful once the start step exists.
        if wf.step(&wf.start.step).is_some() {
            let reachable = wf.reachable();
            for step in &wf.steps {
                if !reachable.contains(step.id.as_str()) {
                    self.push(
                        format!("{base}/steps[{}]", step.id),
                        format!(
                            "step `{}` can never be reached from the start step",
                            step.id
                        ),
                    );
                }
            }
        }
        if let Some(cycle) = wf.find_cycle() {
            self.push(
                format!("{base}/steps"),
                format!(
                    "steps {} form a loop; every decision must move the request towards a terminal step",
                    cycle.join(" → ")
                ),
            );
        }
    }

    fn workflow_next(&mut self, wf: &Workflow, next: &WorkflowNext, from: &str, path: &str) {
        let routes = next.routes();
        let last = routes.len().saturating_sub(1);
        for (i, (when, to)) in routes.iter().enumerate() {
            let rpath = match next {
                WorkflowNext::Step(_) => path.to_owned(),
                WorkflowNext::Routes(_) => format!("{path}/{i}"),
            };
            if wf.step(to).is_none() {
                let npath = match next {
                    WorkflowNext::Step(_) => rpath.clone(),
                    WorkflowNext::Routes(_) => format!("{rpath}/next"),
                };
                self.push(npath, format!("unknown step `{to}`"));
            } else if *to == from {
                self.push(
                    rpath.clone(),
                    format!("step `{from}` cannot lead to itself"),
                );
            }
            match when {
                None if i < last => self.push(
                    format!("{rpath}/when"),
                    "only the last route may omit `when`; routes after it could never be taken",
                ),
                Some(_) if i == last => self.push(
                    format!("{rpath}/when"),
                    "the last route is the default and has no `when`; add a route without a condition",
                ),
                Some(cond) => self.workflow_condition(cond, &format!("{rpath}/when")),
                None => {}
            }
        }
    }

    fn workflow_condition(&mut self, cond: &WorkflowCondition, path: &str) {
        let needs_value = !matches!(
            cond.operator,
            ConditionOperator::IsNull | ConditionOperator::IsNotNull
        );
        match (&cond.value, needs_value) {
            (None, true) => self.push(
                format!("{path}/value"),
                format!("operator `{:?}` compares with a `value`", cond.operator),
            ),
            (Some(_), false) => self.push(
                format!("{path}/value"),
                format!("operator `{:?}` takes no `value`", cond.operator),
            ),
            (Some(v), true)
                if matches!(
                    cond.operator,
                    ConditionOperator::GreaterThan | ConditionOperator::LessThan
                ) && comparable_param(v).is_none() =>
            {
                self.push(
                    format!("{path}/value"),
                    "`greater_than` and `less_than` compare with a number or a date",
                );
            }
            _ => {}
        }
    }
}

impl Checker<'_> {
    fn before_1_5(&self) -> bool {
        matches!(
            self.def.schema_version.as_str(),
            "1.0" | "1.1" | "1.2" | "1.3" | "1.4"
        )
    }

    /// Editable grids (schema 1.5, E06-010, ADR-0037): a table source, columns bound to its
    /// columns, and a parent column only where the page's form opens a record to be the
    /// master. `grid` belongs to these regions only.
    fn editable_grid(&mut self, page: &Page, region: &Region, rbase: &str) {
        if region.kind != RegionType::EditableGrid {
            if region.grid.is_some() {
                self.push(
                    format!("{rbase}/grid"),
                    "only editable grid regions may have `grid` options",
                );
            }
            return;
        }
        if self.before_1_5() {
            self.push(
                format!("{rbase}/type"),
                "editable grid regions need `schema_version: \"1.5\"`",
            );
        }
        if region.query_source().is_some() {
            self.push(
                format!("{rbase}/source"),
                "an editable grid edits a table: its source must be a table, not a query",
            );
        }
        if !region.buttons.is_empty() {
            self.push(
                format!("{rbase}/buttons"),
                "an editable grid saves with its own button and takes no buttons",
            );
        }
        if region.items.is_empty() {
            self.push(
                format!("{rbase}/items"),
                "an editable grid needs at least one column item",
            );
        }
        let options = region.grid.clone().unwrap_or_default();
        let mut names = HashSet::new();
        let mut columns = HashSet::new();
        for item in &region.items {
            let ipath = format!("{rbase}/items[{}]", item.name);
            if !names.insert(item.name.as_str()) {
                self.push(
                    ipath.clone(),
                    format!("duplicate column `{}` in the grid", item.name),
                );
            }
            match &item.source {
                None => self.push(
                    format!("{ipath}/source"),
                    "a grid column needs the table column it edits as `source`",
                ),
                Some(col) => {
                    if !columns.insert(col.as_str()) {
                        self.push(
                            format!("{ipath}/source"),
                            format!("column `{col}` is edited by two grid columns"),
                        );
                    }
                    if options.parent_column.as_deref() == Some(col.as_str()) {
                        self.push(
                            format!("{ipath}/source"),
                            format!("`{col}` is the parent column: the server sets it"),
                        );
                    }
                }
            }
            if item.kind == ItemType::File {
                self.push(
                    format!("{ipath}/type"),
                    "a grid column cannot be a file item",
                );
            }
            match &item.lov {
                Some(Lov::Query { .. }) => self.push(
                    format!("{ipath}/lov"),
                    "a grid column's list of values is static or read from a table",
                ),
                Some(Lov::Table { parents, .. }) if !parents.is_empty() => self.push(
                    format!("{ipath}/lov/parents"),
                    "a grid column's list of values cannot follow other items",
                ),
                _ => {}
            }
        }
        if let Some(parent) = &options.parent_column {
            let master = page
                .all_regions()
                .any(|r| r.kind == RegionType::Form && r.table_source().is_some());
            if !master {
                self.push(
                    format!("{rbase}/grid/parent_column"),
                    "a parent column needs a form region with a source on the page, whose record is the master",
                );
            }
            if let Some(table) = region.table_source()
                && !table.columns.is_empty()
                && !table.columns.contains(parent)
            {
                self.push(
                    format!("{rbase}/grid/parent_column"),
                    format!("column `{parent}` is not listed in the region source columns"),
                );
            }
        }
        if options.max_rows.is_some_and(|n| n == 0 || n > 1000) {
            self.push(
                format!("{rbase}/grid/max_rows"),
                "`max_rows` is between 1 and 1000",
            );
        }
        if !options.allows_insert() && !options.allows_update() && !options.allows_delete() {
            self.push(
                format!("{rbase}/grid"),
                "an editable grid that allows no insert, update or delete is a report",
            );
        }
    }

    /// File items (schema 1.5, E06-015, ADR-0037): in a form region with a source, stored
    /// in a column, with sensible limits. `file` belongs to these items only.
    fn file_items(&mut self, region: &Region, rbase: &str) {
        for item in &region.items {
            let ipath = format!("{rbase}/items[{}]", item.name);
            if item.kind != ItemType::File {
                if item.file.is_some() {
                    self.push(
                        format!("{ipath}/file"),
                        "only file items may have `file` options",
                    );
                }
                continue;
            }
            if self.before_1_5() {
                self.push(
                    format!("{ipath}/type"),
                    "file items need `schema_version: \"1.5\"`",
                );
            }
            if region.kind == RegionType::EditableGrid {
                continue; // reported by the grid check
            }
            if region.kind != RegionType::Form || region.table_source().is_none() {
                self.push(
                    format!("{ipath}/type"),
                    "a file item belongs to a form region with a table source",
                );
            }
            if item.source.is_none() {
                self.push(
                    format!("{ipath}/source"),
                    "a file item needs the column that stores the file reference as `source`",
                );
            }
            if item.lov.is_some() || item.default.is_some() || item.format_mask.is_some() {
                self.push(
                    ipath.clone(),
                    "a file item takes no list of values, default or format mask",
                );
            }
            if let Some(file) = &item.file {
                if file.max_size_mb.is_some_and(|n| n == 0 || n > 1024) {
                    self.push(
                        format!("{ipath}/file/max_size_mb"),
                        "`max_size_mb` is between 1 and 1024",
                    );
                }
                for (i, mime) in file.accept.iter().enumerate() {
                    if !crate::mime::is_pattern(mime) {
                        self.push(
                            format!("{ipath}/file/accept/{i}"),
                            format!(
                                "`{mime}` is not a MIME type such as `application/pdf` or `image/*`"
                            ),
                        );
                    } else if crate::mime::is_active(mime) {
                        self.push(
                            format!("{ipath}/file/accept/{i}"),
                            format!("`{mime}` can run in a browser and is never accepted"),
                        );
                    }
                }
            }
        }
    }
}

/// Most plugin steps on one page: each submit queues one request per step.
pub const MAX_PLUGIN_STEPS_PER_PAGE: usize = 10;

/// Schema 1.7: plugin steps (E12-001, ADR-0039). Whether the plugin is installed, has the
/// action and was granted what the inputs need is checked by the server on publish.
impl Checker<'_> {
    fn plugin_step(&mut self, page: &Page, step: &ActionStep, spath: &str) {
        if matches!(
            self.def.schema_version.as_str(),
            "1.0" | "1.1" | "1.2" | "1.3" | "1.4" | "1.5" | "1.6"
        ) {
            self.push(
                format!("{spath}/type"),
                "plugin steps need `schema_version: \"1.7\"`",
            );
        }
        if step.plugin.is_none() {
            self.push(
                format!("{spath}/plugin"),
                "step `plugin` needs the id of the plugin as `plugin`",
            );
        }
        if step.action.is_none() {
            self.push(
                format!("{spath}/action"),
                "step `plugin` needs the plugin action to run as `action`",
            );
        }
        if step.target.is_some() {
            self.push(format!("{spath}/target"), "step `plugin` takes no target");
        }
        if step.value.is_some() {
            self.push(
                format!("{spath}/value"),
                "step `plugin` takes no value: give the action its `inputs`",
            );
        }
        for (name, input) in &step.inputs {
            let ipath = format!("{spath}/inputs/{name}");
            match (&input.bind, &input.value) {
                (Some(bind), None) => self.bind(Binds::Page(page), bind, &format!("{ipath}/bind")),
                (None, Some(_)) => {}
                _ => self.push(
                    ipath,
                    "an input is a page item (`bind`) or a constant (`value`)",
                ),
            }
        }
    }

    fn plugin_steps_per_page(&mut self, page: &Page, base: &str) {
        let count = page
            .actions
            .iter()
            .flat_map(|a| &a.execute)
            .filter(|s| s.kind == ActionStepType::Plugin)
            .count();
        if count > MAX_PLUGIN_STEPS_PER_PAGE {
            self.push(
                format!("{base}/actions"),
                format!(
                    "a page has at most {MAX_PLUGIN_STEPS_PER_PAGE} plugin steps ({count} here)"
                ),
            );
        }
    }
}

/// Schema 1.6: dashboards (E06-011), layout regions (E06-014) and themes (E12-002).
impl Checker<'_> {
    fn before_1_6(&self) -> bool {
        matches!(
            self.def.schema_version.as_str(),
            "1.0" | "1.1" | "1.2" | "1.3" | "1.4" | "1.5"
        )
    }

    /// Aggregate query builders (schema 1.6): every selected column is grouped, every
    /// function but `count` names a column, and output column names are unique.
    fn aggregates(&mut self, builder: &QueryBuilder, qpath: &str) {
        if builder.is_aggregate() && self.before_1_6() {
            self.push(
                qpath,
                "`group_by` and `aggregates` need `schema_version: \"1.6\"`",
            );
        }
        if builder.select.is_empty() && builder.aggregates.is_empty() {
            self.push(
                format!("{qpath}/select"),
                "select at least one column (or, from schema 1.6, an aggregate)",
            );
        }
        if builder.is_aggregate() {
            for (i, column) in builder.select.iter().enumerate() {
                if !builder.group_by.contains(column) {
                    self.push(
                        format!("{qpath}/select/{i}"),
                        format!("column `{column}` is selected but not in `group_by`"),
                    );
                }
            }
        }
        if builder.aggregates.len() > 10 {
            self.push(
                format!("{qpath}/aggregates"),
                "a query reads at most 10 aggregates",
            );
        }
        let mut names: HashSet<&str> = builder.select.iter().map(String::as_str).collect();
        for (i, a) in builder.aggregates.iter().enumerate() {
            let apath = format!("{qpath}/aggregates/{i}");
            if a.column.is_none() && a.function != crate::model::AggregateFunction::Count {
                self.push(
                    format!("{apath}/column"),
                    format!("`{:?}` needs a column", a.function).to_lowercase(),
                );
            }
            if !names.insert(a.alias.as_str()) {
                self.push(
                    format!("{apath}/as"),
                    format!("output column `{}` is named twice", a.alias),
                );
            }
        }
    }

    /// The columns a region's rows carry, when the metadata names them: a table source's
    /// listed columns or a query builder's output columns.
    fn region_columns(region: &Region) -> Option<Vec<String>> {
        match region.source.as_ref()? {
            RegionSource::Table(t) if !t.columns.is_empty() => Some(t.columns.clone()),
            RegionSource::Table(_) => None,
            RegionSource::Query(q) => match &q.query {
                Query::QueryBuilder(b) => Some(b.output_columns()),
                Query::Sql(_) => None,
            },
        }
    }

    /// Charts, KPIs, cards, tabs and modals: their options belong to their type only, name
    /// columns the source reads, and the regions show data only (no items or buttons).
    fn display_region(&mut self, region: &Region, rbase: &str) {
        let kind = region.kind;
        let own = [
            ("chart", region.chart.is_some(), RegionType::Chart),
            ("kpi", region.kpi.is_some(), RegionType::Kpi),
            ("cards", region.cards.is_some(), RegionType::Cards),
            ("modal", region.modal.is_some(), RegionType::Modal),
        ];
        for (name, present, owner) in own {
            if present && kind != owner {
                self.push(
                    format!("{rbase}/{name}"),
                    format!("only {name} regions may have `{name}` options"),
                );
            }
        }
        if !kind.since_1_6() {
            return;
        }
        if self.before_1_6() {
            self.push(
                format!("{rbase}/type"),
                format!("`{kind:?}` regions need `schema_version: \"1.6\"`").to_lowercase(),
            );
        }
        let reads = matches!(
            kind,
            RegionType::Chart | RegionType::Kpi | RegionType::Cards
        );
        if reads && !region.items.is_empty() {
            self.push(
                format!("{rbase}/items"),
                "this region shows data and takes no items",
            );
        }
        if reads && !region.buttons.is_empty() {
            self.push(
                format!("{rbase}/buttons"),
                "this region shows data and takes no buttons",
            );
        }
        let known = Self::region_columns(region);
        let column = |checker: &mut Self, path: String, name: &str| {
            if let Some(cols) = &known
                && !cols.iter().any(|c| c == name)
            {
                checker.push(
                    path,
                    format!("column `{name}` is not read by the region source"),
                );
            }
        };
        match kind {
            RegionType::Chart => {
                let Some(chart) = &region.chart else {
                    self.push(
                        format!("{rbase}/chart"),
                        "a chart region needs `chart` options",
                    );
                    return;
                };
                column(
                    self,
                    format!("{rbase}/chart/label_column"),
                    &chart.label_column,
                );
                for (i, c) in chart.value_columns.iter().enumerate() {
                    column(self, format!("{rbase}/chart/value_columns/{i}"), c);
                }
                if chart.value_columns.is_empty() {
                    self.push(
                        format!("{rbase}/chart/value_columns"),
                        "a chart needs at least one value column",
                    );
                }
                if chart.value_columns.len() > 5 {
                    self.push(
                        format!("{rbase}/chart/value_columns"),
                        "a chart draws at most 5 value columns",
                    );
                }
                if chart.kind == ChartType::Pie && chart.value_columns.len() > 1 {
                    self.push(
                        format!("{rbase}/chart/value_columns"),
                        "a pie chart draws one value column",
                    );
                }
                if chart
                    .max_points
                    .is_some_and(|n| n == 0 || n > crate::model::ChartOptions::MAX_POINTS)
                {
                    self.push(
                        format!("{rbase}/chart/max_points"),
                        format!(
                            "`max_points` is between 1 and {}",
                            crate::model::ChartOptions::MAX_POINTS
                        ),
                    );
                }
            }
            RegionType::Kpi => {
                let Some(kpi) = &region.kpi else {
                    self.push(format!("{rbase}/kpi"), "a KPI region needs `kpi` options");
                    return;
                };
                column(self, format!("{rbase}/kpi/value_column"), &kpi.value_column);
                if let Some(c) = &kpi.caption_column {
                    column(self, format!("{rbase}/kpi/caption_column"), c);
                }
                if let Some(mask) = &kpi.format_mask {
                    match FormatMask::parse(mask) {
                        Ok(FormatMask::Number(_)) => {}
                        Ok(other) => self.push(
                            format!("{rbase}/kpi/format_mask"),
                            format!("a KPI figure takes a number mask, not a {other}"),
                        ),
                        Err(e) => self.push(format!("{rbase}/kpi/format_mask"), e.to_string()),
                    }
                }
            }
            RegionType::Cards => {
                let Some(cards) = &region.cards else {
                    self.push(
                        format!("{rbase}/cards"),
                        "a cards region needs `cards` options",
                    );
                    return;
                };
                if cards.meta_columns.len() > 4 {
                    self.push(
                        format!("{rbase}/cards/meta_columns"),
                        "a card shows at most 4 meta columns",
                    );
                }
                let mut seen = HashSet::new();
                for c in cards.columns() {
                    column(self, format!("{rbase}/cards"), c);
                    if !seen.insert(c.as_str()) {
                        self.push(
                            format!("{rbase}/cards"),
                            format!("column `{c}` is shown twice on a card"),
                        );
                    }
                }
            }
            RegionType::Tabs | RegionType::Modal => {
                if region.source.is_some() {
                    self.push(
                        format!("{rbase}/source"),
                        "tabs and modal regions only hold other regions and take no source",
                    );
                }
                if !region.items.is_empty() || !region.buttons.is_empty() {
                    self.push(
                        format!("{rbase}/items"),
                        "tabs and modal regions only hold other regions: put items and buttons in a child region",
                    );
                }
                if region.regions.is_empty() {
                    self.push(
                        format!("{rbase}/regions"),
                        format!(
                            "a {} region needs at least one child region",
                            if kind == RegionType::Tabs {
                                "tabs"
                            } else {
                                "modal"
                            }
                        ),
                    );
                }
                if kind == RegionType::Tabs {
                    for child in &region.regions {
                        if child.title.as_deref().is_none_or(|t| t.trim().is_empty()) {
                            self.push(
                                format!("{rbase}/regions[{}]/title", child.id),
                                "each tab is a child region with a `title`, its label",
                            );
                        }
                    }
                }
                if kind == RegionType::Modal
                    && region.title.as_deref().is_none_or(|t| t.trim().is_empty())
                {
                    self.push(
                        format!("{rbase}/title"),
                        "a modal region needs a `title`: the dialog's accessible name",
                    );
                }
                // A dialog inside a dialog traps keyboard users; tabs inside a modal are fine.
                if kind == RegionType::Modal {
                    let mut stack: Vec<&Region> = region.regions.iter().collect();
                    while let Some(r) = stack.pop() {
                        if r.kind == RegionType::Modal {
                            self.push(
                                format!("{rbase}/regions[{}]", r.id),
                                "a modal region cannot hold another modal region",
                            );
                        }
                        stack.extend(r.regions.iter());
                    }
                }
            }
            _ => {}
        }
    }

    /// Themes (schema 1.6, E12-002): unique ids, `settings.theme` names one (or `default`),
    /// and every text colour pair meets WCAG AA contrast (4.5:1).
    fn themes(&mut self) {
        let themes = &self.def.themes;
        if !themes.is_empty() && self.before_1_6() {
            self.push("/themes", "themes need `schema_version: \"1.6\"`");
        }
        if themes.len() > 20 {
            self.push("/themes", "an application has at most 20 themes");
        }
        let mut ids = HashSet::new();
        for (i, theme) in themes.iter().enumerate() {
            let base = format!("/themes/{i}");
            if theme.id == "default" {
                self.push(format!("{base}/id"), "`default` is the built-in theme's id");
            }
            if !ids.insert(theme.id.as_str()) {
                self.push(
                    format!("{base}/id"),
                    format!("duplicate theme id `{}`", theme.id),
                );
            }
            let c = &theme.colors;
            let fields = [
                ("primary", &c.primary),
                ("on_primary", &c.on_primary),
                ("background", &c.background),
                ("surface", &c.surface),
                ("text", &c.text),
                ("muted", &c.muted),
                ("border", &c.border),
                ("danger", &c.danger),
            ];
            let mut parsed = HashMap::new();
            for (name, value) in fields {
                match crate::color::Rgb::parse(value) {
                    Some(rgb) => {
                        parsed.insert(name, rgb);
                    }
                    None => self.push(
                        format!("{base}/colors/{name}"),
                        format!("`{value}` is not a colour; use `#rrggbb`"),
                    ),
                }
            }
            // Text pairs the runtime draws (ADR-0038).
            let pairs = [
                ("text", "background"),
                ("text", "surface"),
                ("muted", "background"),
                ("muted", "surface"),
                ("on_primary", "primary"),
                ("danger", "surface"),
                ("on_primary", "danger"),
            ];
            for (fg, bg) in pairs {
                let (Some(f), Some(b)) = (parsed.get(fg), parsed.get(bg)) else {
                    continue;
                };
                let ratio = crate::color::contrast(*f, *b);
                if ratio < crate::color::AA_TEXT {
                    self.push(
                        format!("{base}/colors/{fg}"),
                        format!(
                            "`{fg}` on `{bg}` has a contrast of {ratio:.2}:1; WCAG AA needs at least 4.5:1"
                        ),
                    );
                }
            }
        }
        if self.before_1_6() {
            return;
        }
        if let Some(theme) = self
            .def
            .application
            .settings
            .as_ref()
            .and_then(|s| s.theme.as_deref())
            && theme != "default"
            && !ids.contains(theme)
        {
            self.push(
                "/application/settings/theme",
                format!("unknown theme `{theme}`: use `default` or the id of one of `themes`"),
            );
        }
    }
}

/// Schema 1.8: Oracle datasources (E05-010, ADR-0041). They need 1.8, and they are read-only:
/// forms, editable grids, workflows and the REST API, which write or expose rows by key, may
/// not use them. Reports, lists of values, charts, KPIs and cards may.
impl Checker<'_> {
    fn read_only_datasources(&mut self) {
        let def = self.def;
        let old = matches!(
            def.schema_version.as_str(),
            "1.0" | "1.1" | "1.2" | "1.3" | "1.4" | "1.5" | "1.6" | "1.7"
        );
        for (name, ds) in &def.datasources {
            if ds.kind == crate::model::DatasourceType::Oracle && old {
                self.push(
                    format!("/datasources/{name}/type"),
                    "Oracle datasources need `schema_version: \"1.8\"`",
                );
            }
        }
        let read_only = |name: &str| {
            def.datasources
                .get(name)
                .is_some_and(|ds| !ds.kind.writable())
        };
        let refused = |what: &str, name: &str| {
            format!(
                "datasource `{name}` is an Oracle datasource, which is read-only: {what} cannot use it; use a report, chart, KPI or cards region"
            )
        };
        for (pi, page) in def.pages.iter().enumerate() {
            for region in page.all_regions() {
                let Some(source) = &region.source else {
                    continue;
                };
                let what = match region.kind {
                    RegionType::Form => "a form",
                    RegionType::EditableGrid => "an editable grid",
                    _ => continue,
                };
                if read_only(source.datasource()) {
                    self.push(
                        format!("/pages/{pi}/regions[{}]/source/datasource", region.id),
                        refused(what, source.datasource()),
                    );
                }
            }
        }
        for wf in &def.workflows {
            if read_only(&wf.subject.datasource) {
                self.push(
                    format!("/workflows[{}]/subject/datasource", wf.id),
                    refused("a workflow", &wf.subject.datasource),
                );
            }
        }
        if let Some(api) = &def.rest_api {
            for r in &api.resources {
                if read_only(&r.source.datasource) {
                    self.push(
                        format!("/rest_api/resources[{}]/source/datasource", r.name),
                        refused("a REST resource", &r.source.datasource),
                    );
                }
            }
            for e in &api.endpoints {
                if let Some(source) = &e.source
                    && read_only(&source.datasource)
                {
                    self.push(
                        format!(
                            "/rest_api/endpoints[{}/v{}]/source/datasource",
                            e.name, e.version
                        ),
                        refused(
                            "a REST endpoint (not available on Oracle yet)",
                            &source.datasource,
                        ),
                    );
                }
                if let Some(crate::model::RestProcess::Write { datasource, .. }) = &e.process
                    && read_only(datasource)
                {
                    self.push(
                        format!(
                            "/rest_api/endpoints[{}/v{}]/process/datasource",
                            e.name, e.version
                        ),
                        refused("a writing REST endpoint", datasource),
                    );
                }
            }
        }
        for j in &def.jobs {
            if let crate::model::JobProcess::Write { datasource, .. } = &j.process
                && read_only(datasource)
            {
                self.push(
                    format!("/jobs[{}]/process/datasource", j.id),
                    refused("a writing job", datasource),
                );
            }
        }
    }
}
