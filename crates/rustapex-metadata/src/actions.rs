//! Dynamic action semantics (E04-006, ADR-0021).
//!
//! The browser runs a page's dynamic actions to show, hide, enable and disable items and
//! regions and to set values while the user edits; the server runs **the same rules** on
//! submit and refuses what the browser could not have sent. Both sides implement this module's
//! semantics; `schema/metadata/v1/dynamic-actions.cases.json` holds cases that the Rust and the
//! TypeScript evaluator must both pass.
//!
//! The model is state, not events: an action's condition is tested on the current value of its
//! target item, and every state step follows it.
//!
//! - `show` shows its target while the condition holds and hides it otherwise; `hide` is the
//!   opposite. `enable` / `disable` do the same for whether an item may be changed.
//! - `set_value` sets its target while the condition holds (and the user cannot change the
//!   target meanwhile); when it does not hold the target keeps its value.
//! - Actions run in page order, so a later condition sees an earlier `set_value`.
//! - `change` and `load` actions decide what the page shows ([`Phase::Display`]); `submit` and
//!   `before_save` actions only set values, on the server, when the page is submitted
//!   ([`Phase::Submit`]). `click` actions and the `alert`, `navigate`, `refresh` and `submit`
//!   steps only run in the browser and change no state.
//!
//! An action without a condition always holds. Publish checks the rest (see `semantic.rs`):
//! which steps an event may run, that a condition has an item to test, and that targets exist.

use std::collections::{BTreeMap, HashSet};

use serde_json::Value as Json;

use crate::model::{
    ActionCondition, ActionEvent, ActionStepType, ConditionOperator, Item, Page, Region,
};

/// When the actions are evaluated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// What the page shows: `change` and `load` actions.
    Display,
    /// A page submit: `change`, `load`, `submit` and `before_save` actions.
    Submit,
}

impl Phase {
    fn runs(self, event: ActionEvent) -> bool {
        match event {
            ActionEvent::Change | ActionEvent::Load => true,
            ActionEvent::Submit | ActionEvent::BeforeSave => self == Self::Submit,
            ActionEvent::Click => false,
        }
    }
}

/// What the actions decided. Absent entries mean "as the metadata says".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Effects {
    /// Items and regions an action shows (`true`) or hides (`false`).
    pub shown: BTreeMap<String, bool>,
    /// Items an action enables (`true`) or disables (`false`).
    pub enabled: BTreeMap<String, bool>,
    /// Items whose value an action holds, and that value.
    pub set: BTreeMap<String, Json>,
}

impl Effects {
    /// Whether `item` is shown: its own state (from the metadata's `hidden` unless an action
    /// decides) and every region around it.
    #[must_use]
    pub fn item_shown(&self, page: &Page, item: &Item) -> bool {
        let own = self
            .shown
            .get(&item.name)
            .copied()
            .unwrap_or(item.hidden != Some(true));
        own && enclosing_regions(page, &item.name)
            .iter()
            .all(|r| self.region_shown(r))
    }

    /// Whether an action hides `item` or a region around it. Validations skip such items: the
    /// user could not see them to correct them.
    #[must_use]
    pub fn hidden_by_action(&self, page: &Page, item: &Item) -> bool {
        self.shown.get(&item.name) == Some(&false)
            || enclosing_regions(page, &item.name)
                .iter()
                .any(|r| self.shown.get(*r) == Some(&false))
    }

    #[must_use]
    pub fn region_shown(&self, region: &str) -> bool {
        self.shown.get(region).copied().unwrap_or(true)
    }

    /// Whether the user may change `item` now: not disabled and not held by a `set_value`.
    #[must_use]
    pub fn item_enabled(&self, item: &str) -> bool {
        self.enabled.get(item).copied().unwrap_or(true) && !self.set.contains_key(item)
    }
}

/// Runs the page's actions for `phase` over `values` (item name → canonical value), applying
/// `set_value` steps to `values`.
pub fn evaluate(page: &Page, values: &mut BTreeMap<String, Json>, phase: Phase) -> Effects {
    let mut effects = Effects::default();
    for action in page.actions.iter().filter(|a| phase.runs(a.event)) {
        let holds = match &action.condition {
            None => true,
            Some(condition) => {
                let value = action.target.as_deref().and_then(|t| values.get(t));
                condition_holds(condition, value)
            }
        };
        for step in &action.execute {
            let Some(target) = step.target.clone() else {
                continue;
            };
            match step.kind {
                ActionStepType::Show => {
                    effects.shown.insert(target, holds);
                }
                ActionStepType::Hide => {
                    effects.shown.insert(target, !holds);
                }
                ActionStepType::Enable => {
                    effects.enabled.insert(target, holds);
                }
                ActionStepType::Disable => {
                    effects.enabled.insert(target, !holds);
                }
                ActionStepType::SetValue if holds => {
                    let value = step.value.clone().unwrap_or(Json::Null);
                    values.insert(target.clone(), value.clone());
                    effects.set.insert(target, value);
                }
                _ => {}
            }
        }
    }
    effects
}

/// Whether `action`'s condition holds for `values` (item name → canonical value); an action
/// without a condition always holds. Plugin steps (schema 1.7) use it after a submit.
#[must_use]
pub fn condition_holds_for(
    action: &crate::model::DynamicAction,
    values: &BTreeMap<String, Json>,
) -> bool {
    action
        .condition
        .as_ref()
        .is_none_or(|c| condition_holds(c, action.target.as_deref().and_then(|t| values.get(t))))
}

/// Whether `condition` holds for an item's canonical `value` (missing = null).
///
/// Blank values (null or only spaces) are null: they equal nothing and are neither greater nor
/// less than anything. Two numbers (JSON numbers or plain decimal text such as `"1500.50"`)
/// compare as numbers; anything else compares as text, in code point order (ISO dates sort).
#[must_use]
pub fn condition_holds(condition: &ActionCondition, value: Option<&Json>) -> bool {
    let value = value.unwrap_or(&Json::Null);
    let operand = condition.value.as_ref().unwrap_or(&Json::Null);
    match condition.operator {
        ConditionOperator::IsNull => is_blank(value),
        ConditionOperator::IsNotNull => !is_blank(value),
        ConditionOperator::Equals => {
            compare(value, operand).is_some_and(|o| o == std::cmp::Ordering::Equal)
        }
        ConditionOperator::NotEquals => {
            compare(value, operand).is_none_or(|o| o != std::cmp::Ordering::Equal)
        }
        ConditionOperator::GreaterThan => {
            compare(value, operand).is_some_and(|o| o == std::cmp::Ordering::Greater)
        }
        ConditionOperator::LessThan => {
            compare(value, operand).is_some_and(|o| o == std::cmp::Ordering::Less)
        }
    }
}

fn is_blank(value: &Json) -> bool {
    match value {
        Json::Null => true,
        Json::String(s) => s.trim().is_empty(),
        _ => false,
    }
}

fn compare(value: &Json, operand: &Json) -> Option<std::cmp::Ordering> {
    if is_blank(value) || is_blank(operand) {
        return None;
    }
    if let (Some(a), Some(b)) = (number(value), number(operand)) {
        return a.partial_cmp(&b);
    }
    Some(text(value).cmp(&text(operand)))
}

/// A number, or text that is a plain decimal (`-12`, `1500.50`, `.5`).
fn number(value: &Json) -> Option<f64> {
    match value {
        Json::Number(n) => n.as_f64(),
        Json::String(s) => {
            let t = s.trim();
            let digits = t.strip_prefix(['-', '+']).unwrap_or(t);
            let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
            let plain = !(int.is_empty() && frac.is_empty())
                && int.bytes().all(|b| b.is_ascii_digit())
                && frac.bytes().all(|b| b.is_ascii_digit());
            if plain { t.parse().ok() } else { None }
        }
        _ => None,
    }
}

fn text(value: &Json) -> String {
    match value {
        Json::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Ids of the regions around the item named `item`, outermost first.
fn enclosing_regions<'a>(page: &'a Page, item: &str) -> Vec<&'a str> {
    fn walk<'a>(regions: &'a [Region], item: &str, path: &mut Vec<&'a str>) -> bool {
        for region in regions {
            path.push(&region.id);
            if region.items.iter().any(|i| i.name == item) || walk(&region.regions, item, path) {
                return true;
            }
            path.pop();
        }
        false
    }
    let mut path = Vec::new();
    walk(&page.regions, item, &mut path);
    path
}

/// Items that a `show` step of a `change` or `load` action may reveal, although the metadata
/// hides them. They may be changed while shown.
#[must_use]
pub fn revealable_items(page: &Page) -> HashSet<&str> {
    page.actions
        .iter()
        .filter(|a| Phase::Display.runs(a.event))
        .flat_map(|a| &a.execute)
        .filter(|s| matches!(s.kind, ActionStepType::Show | ActionStepType::Hide))
        .filter_map(|s| s.target.as_deref())
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::model::ActionCondition;

    const CASES: &str = include_str!("../../../schema/metadata/v1/dynamic-actions.cases.json");

    fn cases() -> Json {
        serde_json::from_str(CASES).unwrap()
    }

    #[test]
    fn shared_condition_cases() {
        let doc = cases();
        for case in doc["conditions"].as_array().unwrap() {
            let condition: ActionCondition = serde_json::from_value(serde_json::json!({
                "operator": case["operator"],
                "value": case.get("value").cloned().unwrap_or(Json::Null),
            }))
            .unwrap();
            let input = case["input"].clone();
            assert_eq!(
                condition_holds(&condition, Some(&input)),
                case["holds"].as_bool().unwrap(),
                "{case}"
            );
        }
    }

    #[test]
    fn shared_page_cases() {
        let doc = cases();
        for case in doc["pages"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let page: Page = serde_json::from_value(
                doc["page_definitions"][case["page"].as_str().unwrap()].clone(),
            )
            .unwrap();
            let mut values: BTreeMap<String, Json> =
                serde_json::from_value(case["values"].clone()).unwrap();
            let phase = match case["phase"].as_str().unwrap() {
                "display" => Phase::Display,
                _ => Phase::Submit,
            };
            let effects = evaluate(&page, &mut values, phase);
            let expect = &case["expect"];
            let want: BTreeMap<String, Json> =
                serde_json::from_value(expect["values"].clone()).unwrap();
            assert_eq!(values, want, "{name}: values");
            for (target, shown) in expect["shown"].as_object().into_iter().flatten() {
                let actual = match page.all_items().find(|i| &i.name == target) {
                    Some(item) => effects.item_shown(&page, item),
                    None => effects.region_shown(target),
                };
                assert_eq!(Json::Bool(actual), *shown, "{name}: shown {target}");
            }
            for (target, enabled) in expect["enabled"].as_object().into_iter().flatten() {
                assert_eq!(
                    Json::Bool(effects.item_enabled(target)),
                    *enabled,
                    "{name}: enabled {target}"
                );
            }
        }
    }

    #[test]
    fn revealable_items_are_the_show_and_hide_targets_of_state_actions() {
        let doc = cases();
        let page: Page =
            serde_json::from_value(doc["page_definitions"]["purchase"].clone()).unwrap();
        assert_eq!(
            revealable_items(&page).into_iter().collect::<Vec<_>>(),
            ["finance_approval"]
        );
    }
}
