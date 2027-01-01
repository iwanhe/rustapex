//! Server-side validation of submitted page items (E04-012).
//!
//! The rules come from metadata: every page `validations[]` entry, plus an implied `required`
//! rule for each item with `required: true`. They run on canonical values (format masks
//! already parsed) before any data is touched; the server is authoritative, the runtime UI
//! receives the same rules ([`RuleSet::client_rules`]) for instant feedback.
//!
//! - `required` fails on a missing value, `null`, an empty or blank string, and an unticked
//!   checkbox (`false`), like HTML `required`. Every other rule skips empty values.
//! - `min_length`/`max_length` count Unicode characters.
//! - `greater_than`/`less_than` are strict, `range` is inclusive; values compare as exact
//!   decimals, or as dates when the parameter is a `YYYY-MM-DD` date.
//! - `pattern` must match the whole value; matching is linear-time (see
//!   [`rustapex_metadata::pattern`]), so a hostile pattern cannot stall the server.
//! - `email` is a pragmatic check (one `@`, a dotted domain, no spaces, RFC length limits).
//!
//! Each item reports at most one error: the first rule that fails, in metadata order with the
//! implied `required` rule first. Messages are the rule's `message` when set, otherwise a
//! default message in the application locale (English and Indonesian today, English for any
//! other locale).

use std::collections::BTreeMap;

use regex::Regex;
use rustapex_metadata::model::{Item, Page, Validation, ValidationType};
use rustapex_metadata::{Comparable, length_param};
use serde::Serialize;
use serde_json::Value as Json;

/// One item that failed validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FieldError {
    /// Item name as in metadata (e.g. `amount`).
    pub item: String,
    /// The failing validation's id (`{item}_required` for the implied required rule), or
    /// `invalid_value` when the value could not be read at all.
    pub validation: String,
    pub message: String,
}

#[derive(Debug, Clone)]
enum Check {
    Required,
    MinLength(usize),
    MaxLength(usize),
    GreaterThan(Comparable, String),
    LessThan(Comparable, String),
    Range(Comparable, Comparable, String, String),
    Pattern(Regex),
    Email,
}

#[derive(Debug, Clone)]
struct Rule {
    id: String,
    item: String,
    label: String,
    kind: ValidationType,
    check: Check,
    message: Option<String>,
}

/// The validation rules of one page.
#[derive(Debug, Clone, Default)]
pub struct RuleSet {
    rules: Vec<Rule>,
}

/// A rule as sent to the runtime UI: parameters as text and the message already resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClientRule {
    pub id: String,
    /// Qualified item name, e.g. `P10_AMOUNT`.
    pub item: String,
    #[serde(rename = "type")]
    pub kind: ValidationType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<String>,
    /// For `pattern`: the regular expression (the UI anchors it to the whole value).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    pub message: String,
}

impl RuleSet {
    /// Rules of `page` for the items `include` accepts (e.g. the items the viewer may use).
    /// Rules whose parameters are unusable are skipped; publish rejects them anyway.
    pub fn for_page(page: &Page, include: impl Fn(&Item) -> bool) -> Self {
        let items: BTreeMap<&str, &Item> = page
            .all_items()
            .filter(|i| include(i))
            .map(|i| (i.name.as_str(), i))
            .collect();
        let mut rules = Vec::new();
        for item in page.all_items() {
            if item.required == Some(true) && items.contains_key(item.name.as_str()) {
                rules.push(Rule {
                    id: format!("{}_required", item.name),
                    item: item.name.clone(),
                    label: label_of(item),
                    kind: ValidationType::Required,
                    check: Check::Required,
                    message: None,
                });
            }
        }
        for v in &page.validations {
            let Some(item) = items.get(v.item.as_str()) else {
                continue;
            };
            if let Some(check) = check_of(v) {
                rules.push(Rule {
                    id: v.id.clone(),
                    item: v.item.clone(),
                    label: label_of(item),
                    kind: v.kind,
                    check,
                    message: v.message.clone(),
                });
            }
        }
        Self { rules }
    }

    /// Rules of an editable grid's columns (E06-010) for the columns `include` accepts: a
    /// `required` column needs a value in every row.
    pub fn for_grid(
        grid: &rustapex_metadata::model::Region,
        include: impl Fn(&Item) -> bool,
    ) -> Self {
        let rules = grid
            .items
            .iter()
            .filter(|i| i.required == Some(true) && include(i))
            .map(|item| Rule {
                id: format!("{}_required", item.name),
                item: item.name.clone(),
                label: label_of(item),
                kind: ValidationType::Required,
                check: Check::Required,
                message: None,
            })
            .collect();
        Self { rules }
    }

    /// Rules of a writing REST endpoint (E11-007): its `validations`, whose `item` names a
    /// parameter, and an implied `required` rule for each required parameter, first.
    #[must_use]
    pub fn for_parameters(validations: &[Validation], required: &[&str]) -> Self {
        let mut rules: Vec<Rule> = required
            .iter()
            .map(|name| Rule {
                id: format!("{name}_required"),
                item: (*name).to_owned(),
                label: humanize(name),
                kind: ValidationType::Required,
                check: Check::Required,
                message: None,
            })
            .collect();
        for v in validations {
            if let Some(check) = check_of(v) {
                rules.push(Rule {
                    id: v.id.clone(),
                    item: v.item.clone(),
                    label: humanize(&v.item),
                    kind: v.kind,
                    check,
                    message: v.message.clone(),
                });
            }
        }
        Self { rules }
    }

    /// Validates canonical values (item name → JSON). Returns one error per failing item, in
    /// rule order.
    #[must_use]
    pub fn validate(
        &self,
        values: &BTreeMap<String, Json>,
        locale: Option<&str>,
    ) -> Vec<FieldError> {
        let mut errors: Vec<FieldError> = Vec::new();
        for rule in &self.rules {
            if errors.iter().any(|e| e.item == rule.item) {
                continue;
            }
            let value = values.get(&rule.item).unwrap_or(&Json::Null);
            if let Some(failure) = run(&rule.check, value) {
                errors.push(FieldError {
                    item: rule.item.clone(),
                    validation: rule.id.clone(),
                    message: rule
                        .message
                        .clone()
                        .unwrap_or_else(|| message(locale, failure, rule)),
                });
            }
        }
        errors
    }

    /// The rules for the runtime UI, with qualified item names and resolved messages.
    #[must_use]
    pub fn client_rules(&self, page: &Page, locale: Option<&str>) -> Vec<ClientRule> {
        self.client_rules_named(locale, |item| page.qualified_item_name(item))
    }

    /// [`client_rules`](Self::client_rules) with item names as `name` spells them (a grid's
    /// columns are named as in metadata).
    #[must_use]
    pub fn client_rules_named(
        &self,
        locale: Option<&str>,
        name: impl Fn(&str) -> String,
    ) -> Vec<ClientRule> {
        self.rules
            .iter()
            .map(|r| {
                let (mut value, mut min, mut max, mut pattern) = (None, None, None, None);
                match &r.check {
                    Check::MinLength(n) | Check::MaxLength(n) => value = Some(n.to_string()),
                    Check::GreaterThan(_, t) | Check::LessThan(_, t) => value = Some(t.clone()),
                    Check::Range(_, _, lo, hi) => {
                        min = Some(lo.clone());
                        max = Some(hi.clone());
                    }
                    Check::Pattern(re) => {
                        // Strip the anchors added by `pattern::compile`.
                        let s = re.as_str();
                        pattern = s
                            .strip_prefix("^(?:")
                            .and_then(|s| s.strip_suffix(")$"))
                            .map(str::to_owned);
                    }
                    Check::Required | Check::Email => {}
                }
                ClientRule {
                    id: r.id.clone(),
                    item: name(&r.item),
                    kind: r.kind,
                    value,
                    min,
                    max,
                    pattern,
                    message: r
                        .message
                        .clone()
                        .unwrap_or_else(|| message(locale, Failure::Rule, r)),
                }
            })
            .collect()
    }

    /// Number of rules (implied `required` rules included).
    #[must_use]
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }
}

fn check_of(v: &Validation) -> Option<Check> {
    let value = v.value.as_ref();
    let text = |c: &Json| match c {
        Json::String(s) => s.trim().to_owned(),
        other => other.to_string(),
    };
    Some(match v.kind {
        ValidationType::Required => Check::Required,
        ValidationType::Email => Check::Email,
        ValidationType::MinLength => Check::MinLength(length_param(value?)?),
        ValidationType::MaxLength => Check::MaxLength(length_param(value?)?),
        ValidationType::GreaterThan => {
            Check::GreaterThan(Comparable::from_json(value?)?, text(value?))
        }
        ValidationType::LessThan => Check::LessThan(Comparable::from_json(value?)?, text(value?)),
        ValidationType::Range => {
            let min = v.min?;
            let max = v.max?;
            let (lo, hi) = (number_text(min), number_text(max));
            Check::Range(Comparable::parse(&lo)?, Comparable::parse(&hi)?, lo, hi)
        }
        ValidationType::Pattern => match value? {
            Json::String(p) => Check::Pattern(rustapex_metadata::pattern::compile(p).ok()?),
            _ => return None,
        },
    })
}

/// Shortest text of a metadata number (`10`, `0.1`), so `10.0` is not shown as `10.0`.
fn number_text(n: f64) -> String {
    serde_json::Number::from_f64(n).map_or_else(
        || n.to_string(),
        |n| {
            let s = n.to_string();
            s.strip_suffix(".0").map_or(s.clone(), str::to_owned)
        },
    )
}

/// Why a rule failed, for picking the default message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failure {
    /// The rule itself failed (too short, too large …).
    Rule,
    /// A comparison needed a number but got something else.
    NotNumber,
    /// A comparison needed a date but got something else.
    NotDate,
}

fn run(check: &Check, value: &Json) -> Option<Failure> {
    let empty = is_empty(value);
    if let Check::Required = check {
        return (empty || *value == Json::Bool(false)).then_some(Failure::Rule);
    }
    if empty {
        return None;
    }
    let text = as_text(value);
    let compare = |param: &Comparable| -> Result<Comparable, Failure> {
        let v = Comparable::parse(&text).filter(|v| v.same_kind(param));
        v.ok_or(match param {
            Comparable::Number(_) => Failure::NotNumber,
            Comparable::Date(_) => Failure::NotDate,
        })
    };
    let fail = |ok: bool| (!ok).then_some(Failure::Rule);
    match check {
        Check::Required => None,
        Check::MinLength(n) => fail(text.chars().count() >= *n),
        Check::MaxLength(n) => fail(text.chars().count() <= *n),
        Check::GreaterThan(p, _) => compare(p).map_or_else(Some, |v| fail(v > *p)),
        Check::LessThan(p, _) => compare(p).map_or_else(Some, |v| fail(v < *p)),
        Check::Range(lo, hi, _, _) => compare(lo).map_or_else(Some, |v| fail(*lo <= v && v <= *hi)),
        Check::Pattern(re) => fail(re.is_match(&text)),
        Check::Email => fail(is_email(&text)),
    }
}

/// `null`, a missing value, or a blank string.
#[must_use]
pub fn is_empty(value: &Json) -> bool {
    match value {
        Json::Null => true,
        Json::String(s) => s.trim().is_empty(),
        _ => false,
    }
}

fn as_text(value: &Json) -> String {
    match value {
        Json::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Pragmatic email check: `local@domain.tld`, no whitespace, RFC 5321 length limits.
#[must_use]
pub fn is_email(s: &str) -> bool {
    if s.len() > 254 || s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Some((local, domain)) = s.rsplit_once('@') else {
        return false;
    };
    if local.is_empty() || local.len() > 64 || local.contains('@') {
        return false;
    }
    if local.starts_with('.') || local.ends_with('.') || local.contains("..") {
        return false;
    }
    let labels: Vec<&str> = domain.split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.chars().all(|c| c.is_alphanumeric() || c == '-')
        })
        && labels
            .last()
            .is_some_and(|tld| tld.chars().all(char::is_alphabetic) && tld.len() >= 2)
}

fn label_of(item: &Item) -> String {
    item.label.clone().unwrap_or_else(|| humanize(&item.name))
}

/// `request_date` → `Request date`.
#[must_use]
pub fn humanize(name: &str) -> String {
    let text = name.replace('_', " ").to_lowercase();
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Whether the locale's language is Indonesian (`id`, `id-ID`, `in`).
fn indonesian(locale: Option<&str>) -> bool {
    locale
        .and_then(|l| l.split(['-', '_']).next())
        .is_some_and(|l| l.eq_ignore_ascii_case("id") || l.eq_ignore_ascii_case("in"))
}

fn message(locale: Option<&str>, failure: Failure, rule: &Rule) -> String {
    let label = rule.label.as_str();
    let (value, min, max) = match &rule.check {
        Check::MinLength(n) | Check::MaxLength(n) => (n.to_string(), String::new(), String::new()),
        Check::GreaterThan(_, t) | Check::LessThan(_, t) => {
            (t.clone(), String::new(), String::new())
        }
        Check::Range(_, _, lo, hi) => (String::new(), lo.clone(), hi.clone()),
        _ => (String::new(), String::new(), String::new()),
    };
    let id = indonesian(locale);
    match (failure, rule.kind) {
        (Failure::NotNumber, _) if id => format!("{label} harus berupa angka."),
        (Failure::NotNumber, _) => format!("{label} must be a number."),
        (Failure::NotDate, _) if id => format!("{label} harus berupa tanggal."),
        (Failure::NotDate, _) => format!("{label} must be a date."),
        (_, ValidationType::Required) if id => format!("{label} wajib diisi."),
        (_, ValidationType::Required) => format!("{label} is required."),
        (_, ValidationType::MinLength) if id => format!("{label} minimal {value} karakter."),
        (_, ValidationType::MinLength) => format!("{label} must be at least {value} characters."),
        (_, ValidationType::MaxLength) if id => format!("{label} maksimal {value} karakter."),
        (_, ValidationType::MaxLength) => format!("{label} must be at most {value} characters."),
        (_, ValidationType::GreaterThan) if id => {
            format!("{label} harus lebih besar dari {value}.")
        }
        (_, ValidationType::GreaterThan) => format!("{label} must be greater than {value}."),
        (_, ValidationType::LessThan) if id => format!("{label} harus lebih kecil dari {value}."),
        (_, ValidationType::LessThan) => format!("{label} must be less than {value}."),
        (_, ValidationType::Range) if id => format!("{label} harus antara {min} dan {max}."),
        (_, ValidationType::Range) => format!("{label} must be between {min} and {max}."),
        (_, ValidationType::Pattern) if id => format!("Format {label} tidak sesuai."),
        (_, ValidationType::Pattern) => format!("{label} is not in the expected format."),
        (_, ValidationType::Email) if id => {
            format!("{label} harus berupa alamat email yang valid.")
        }
        (_, ValidationType::Email) => format!("{label} must be a valid email address."),
    }
}

/// Message for a value that could not be read (wrong type, does not follow the format mask).
#[must_use]
pub fn invalid_value_message(locale: Option<&str>, label: &str, reason: &str) -> String {
    if indonesian(locale) {
        format!("{label} tidak valid: {reason}.")
    } else {
        format!("{label} is invalid: {reason}.")
    }
}

/// Message for a value that is not one of the item's list of values (E06-012).
#[must_use]
pub fn not_in_list_message(locale: Option<&str>, label: &str) -> String {
    if indonesian(locale) {
        format!("{label} harus dipilih dari daftar.")
    } else {
        format!("{label} must be a value from the list.")
    }
}

/// The display label of an item (its `label`, or its humanized name).
#[must_use]
pub fn item_label(item: &Item) -> String {
    label_of(item)
}

#[cfg(test)]
mod tests;
