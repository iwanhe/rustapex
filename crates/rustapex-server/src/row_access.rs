//! Row policies at run time (E07-012, ADR-0029): an application's policies and a viewer's
//! values become the [`RowRule`]s every data access takes.

use std::collections::{BTreeMap, HashSet};

use rustapex_data::{RowCondition, RowRule, RowScope};
use rustapex_metadata::ApplicationDefinition;
use rustapex_metadata::model::RowPolicy;

/// The policies on tables of `datasource`. Datasources that share a connection secret are the
/// same database, so a policy cannot be avoided by naming the table through another one.
fn policies<'a>(
    def: &'a ApplicationDefinition,
    datasource: &'a str,
) -> impl Iterator<Item = &'a RowPolicy> {
    let secret = |name: &str| def.datasources.get(name).map(|d| &d.connection_secret);
    let wanted = secret(datasource);
    def.row_policies
        .iter()
        .filter(move |p| p.datasource == datasource || secret(&p.datasource) == wanted)
}

fn rule(
    policy: &RowPolicy,
    viewer_values: impl Fn(&rustapex_metadata::model::RowCondition) -> Vec<String>,
) -> RowRule {
    RowRule {
        schema: policy.schema.clone(),
        table: policy.table.clone(),
        scope: match (policy.limits_reads(), policy.limits_writes()) {
            (true, false) => RowScope::Read,
            (false, true) => RowScope::Write,
            _ => RowScope::All,
        },
        conditions: policy
            .conditions
            .iter()
            .map(|c| RowCondition {
                column: c.column.clone(),
                operator: c.operator(),
                values: match &c.values {
                    Some(fixed) => fixed.clone(),
                    None if c.operator().takes_values() => viewer_values(c),
                    None => Vec::new(),
                },
            })
            .collect(),
    }
}

/// The rules for a viewer: every policy none of their roles bypasses, with their values. An
/// attribute without values, or a user name when nobody is signed in, admits no rows. Fixed
/// `values` are the same for everyone.
pub fn rules(
    def: &ApplicationDefinition,
    datasource: &str,
    roles: &HashSet<String>,
    attributes: &BTreeMap<String, Vec<String>>,
    username: Option<&str>,
) -> Vec<RowRule> {
    policies(def, datasource)
        .filter(|p| !p.bypass_roles.iter().any(|r| roles.contains(r)))
        .map(|p| {
            rule(p, |c| match (&c.attribute, c.username) {
                (Some(name), None) => attributes.get(name).cloned().unwrap_or_default(),
                (None, Some(true)) => username.map(str::to_owned).into_iter().collect(),
                _ => Vec::new(),
            })
        })
        .collect()
}

/// Every policy on tables of `datasource`, with no viewer values: what publishing checks
/// queries with. The SQL is the one a limited viewer gets.
pub fn rules_for_check(def: &ApplicationDefinition, datasource: &str) -> Vec<RowRule> {
    policies(def, datasource)
        .map(|p| rule(p, |_| Vec::new()))
        .collect()
}
