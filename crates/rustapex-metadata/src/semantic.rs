//! Semantic (cross-reference) validation that JSON Schema cannot express:
//! uniqueness of identifiers and integrity of references between objects.

use std::collections::{HashMap, HashSet};

use crate::mask::FormatMask;
use crate::model::{
    ActionStepType, ApplicationDefinition, ButtonAction, Item, ItemType, Lov, Page, Query,
    QuerySource, Region, RegionSource, RegionType, Validation, ValidationType,
};
use crate::{Issue, IssueKind};

pub(crate) fn validate(def: &ApplicationDefinition) -> Vec<Issue> {
    let mut v = Checker {
        def,
        issues: Vec::new(),
    };
    v.application();
    v.pages();
    v.issues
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

        for (ai, action) in page.actions.iter().enumerate() {
            let abase = format!("{base}/actions/{ai}");
            if let Some(target) = &action.target
                && !item_names.contains(target.as_str())
                && !region_ids.contains(target.as_str())
            {
                self.push(
                    format!("{abase}/target"),
                    format!("unknown item or region `{target}`"),
                );
            }
            for (si, step) in action.execute.iter().enumerate() {
                let spath = format!("{abase}/execute/{si}/target");
                match (&step.target, step.kind) {
                    (None, kind) if kind.requires_target() => {
                        self.push(spath, format!("step `{kind:?}` requires a target"));
                    }
                    (Some(t), ActionStepType::Navigate) if !self.page_exists(t) => {
                        self.push(spath, format!("unknown page `{t}`"));
                    }
                    (Some(t), kind)
                        if kind != ActionStepType::Navigate
                            && !item_names.contains(t.as_str())
                            && !region_ids.contains(t.as_str()) =>
                    {
                        self.push(spath, format!("unknown item or region `{t}`"));
                    }
                    _ => {}
                }
            }
        }
    }

    fn region(&mut self, page: &Page, region: &Region, base: &str) {
        let rbase = format!("{base}/regions[{}]", region.id);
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
        if !region.regions.is_empty() && region.kind != crate::model::RegionType::Container {
            self.push(
                format!("{rbase}/regions"),
                "only container regions may have child regions",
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
            if let Some(Lov::Table { datasource, .. }) = &item.lov
                && !self.def.datasources.contains_key(datasource)
            {
                self.push(
                    format!("{rbase}/items[{}]/lov/datasource", item.name),
                    format!("unknown datasource `{datasource}`"),
                );
            }
        }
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
        if !matches!(
            region.kind,
            RegionType::Report | RegionType::InteractiveReport
        ) {
            self.push(
                format!("{path}/query"),
                format!(
                    "a `{:?}` region cannot use a query source; only report regions can (forms need a table)",
                    region.kind
                ),
            );
        }
        let qpath = format!("{path}/query");
        // Output columns, when the metadata knows them (query builder).
        let mut known_columns: Option<&[String]> = None;
        match &source.query {
            Query::Sql(sql) => {
                if let Some(ds) = self.def.datasources.get(&source.datasource)
                    && !sql.dialect.runs_on(ds.kind)
                {
                    self.push(
                        format!("{qpath}/dialect"),
                        format!(
                            "dialect `{:?}` does not match datasource `{}`",
                            sql.dialect, source.datasource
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
                known_columns = Some(&builder.select);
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

    fn bind(&mut self, page: &Page, bind: &str, path: &str) {
        if page.item_for_bind(bind).is_none() {
            self.push(
                path,
                format!(
                    "unknown bind variable `:{}`: it must name an item on this page (P{}_<ITEM>)",
                    bind.to_ascii_uppercase(),
                    page.page_number
                ),
            );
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
