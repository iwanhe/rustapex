//! Semantic (cross-reference) validation that JSON Schema cannot express:
//! uniqueness of identifiers and integrity of references between objects.

use std::collections::{HashMap, HashSet};

use crate::model::{ActionStepType, ApplicationDefinition, ButtonAction, Lov, Page, Region};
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
            self.region(region, base);
        }

        for (i, validation) in page.validations.iter().enumerate() {
            if !item_names.contains(validation.item.as_str()) {
                self.push(
                    format!("{base}/validations/{i}/item"),
                    format!("unknown item `{}`", validation.item),
                );
            }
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

    fn region(&mut self, region: &Region, base: &str) {
        let rbase = format!("{base}/regions[{}]", region.id);
        match &region.source {
            None if region.kind.requires_source() => {
                self.push(
                    format!("{rbase}/source"),
                    format!("region type `{:?}` requires a source", region.kind),
                );
            }
            Some(source) => {
                if !self.def.datasources.contains_key(&source.datasource) {
                    self.push(
                        format!("{rbase}/source/datasource"),
                        format!("unknown datasource `{}`", source.datasource),
                    );
                }
                if !source.columns.is_empty() {
                    for item in &region.items {
                        if let Some(col) = &item.source
                            && !source.columns.contains(col)
                        {
                            self.push(
                                format!("{rbase}/items[{}]/source", item.name),
                                format!(
                                    "column `{col}` is not listed in the region source columns"
                                ),
                            );
                        }
                    }
                }
            }
            None => {}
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
