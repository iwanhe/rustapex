use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use rustapex_metadata::model::{Page, ValidationType};
use serde_json::{Value as Json, json};

use super::{RuleSet, is_email};

fn page(items: Json, validations: Json) -> Page {
    serde_json::from_value(json!({
        "id": "edit", "page_number": 10, "name": "Edit", "path": "/edit",
        "regions": [{ "id": "f", "type": "form", "items": items }],
        "validations": validations
    }))
    .expect("test page")
}

/// One rule on item `v` (a text item labelled `Value`), checked against `value`.
fn check(rule: Json, value: Json) -> Option<String> {
    let mut rule = rule;
    rule["id"] = json!("r");
    rule["item"] = json!("v");
    let p = page(
        json!([{ "name": "v", "type": "text", "label": "Value" }]),
        json!([rule]),
    );
    let rules = RuleSet::for_page(&p, |_| true);
    assert_eq!(rules.len(), 1, "rule must be usable: {rule}");
    let values = BTreeMap::from([("v".to_owned(), value)]);
    rules.validate(&values, None).pop().map(|e| e.message)
}

fn passes(rule: Json, value: Json) -> bool {
    check(rule, value).is_none()
}

#[test]
fn required_rejects_empty_values_only() {
    let r = json!({ "type": "required" });
    for empty in [json!(null), json!(""), json!("   "), json!(false)] {
        assert_eq!(
            check(r.clone(), empty).as_deref(),
            Some("Value is required.")
        );
    }
    for filled in [json!("x"), json!(0), json!(true), json!(" a ")] {
        assert!(passes(r.clone(), filled));
    }
    // A missing value counts as empty.
    let p = page(
        json!([{ "name": "v", "type": "text", "required": true }]),
        json!([]),
    );
    let errors = RuleSet::for_page(&p, |_| true).validate(&BTreeMap::new(), None);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].validation, "v_required");
    assert_eq!(errors[0].message, "V is required.");
}

#[test]
fn other_rules_skip_empty_values() {
    for rule in [
        json!({ "type": "min_length", "value": 3 }),
        json!({ "type": "greater_than", "value": 0 }),
        json!({ "type": "pattern", "value": "[0-9]+" }),
        json!({ "type": "email" }),
    ] {
        assert!(passes(rule.clone(), json!(null)), "{rule}");
        assert!(passes(rule, json!("  ")));
    }
}

#[test]
fn lengths_count_characters_at_the_boundary() {
    let min = json!({ "type": "min_length", "value": 3 });
    assert!(!passes(min.clone(), json!("ab")));
    assert!(passes(min.clone(), json!("abc")));
    assert!(
        passes(min.clone(), json!("çéü")),
        "Unicode characters, not bytes"
    );
    assert_eq!(
        check(min, json!("ab")).as_deref(),
        Some("Value must be at least 3 characters.")
    );
    let max = json!({ "type": "max_length", "value": "3" });
    assert!(passes(max.clone(), json!("abc")));
    assert!(passes(max.clone(), json!("日本語")));
    assert!(!passes(max.clone(), json!("abcd")));
    assert_eq!(
        check(max, json!("abcd")).as_deref(),
        Some("Value must be at most 3 characters.")
    );
    // Numbers are measured by their text.
    assert!(!passes(
        json!({ "type": "max_length", "value": 2 }),
        json!(123)
    ));
}

#[test]
fn greater_and_less_than_are_strict() {
    let gt = json!({ "type": "greater_than", "value": 0 });
    assert!(!passes(gt.clone(), json!(0)));
    assert!(!passes(gt.clone(), json!("0.00")));
    assert!(!passes(gt.clone(), json!(-1)));
    assert!(passes(gt.clone(), json!("0.01")));
    assert!(passes(gt.clone(), json!(1)));
    assert_eq!(
        check(gt.clone(), json!(0)).as_deref(),
        Some("Value must be greater than 0.")
    );
    assert_eq!(
        check(gt, json!("abc")).as_deref(),
        Some("Value must be a number.")
    );

    let lt = json!({ "type": "less_than", "value": "100.5" });
    assert!(passes(lt.clone(), json!("100.49")));
    assert!(!passes(lt.clone(), json!("100.5")));
    assert!(!passes(lt, json!(101)));

    // Exact decimals: 0.1 + 0.2 style rounding cannot let a boundary value through.
    let gt_tenth = json!({ "type": "greater_than", "value": 0.3 });
    assert!(!passes(gt_tenth.clone(), json!("0.3")));
    assert!(passes(gt_tenth, json!("0.30000000000000001")));
}

#[test]
fn comparisons_work_on_dates() {
    let after = json!({ "type": "greater_than", "value": "2026-01-01" });
    assert!(!passes(after.clone(), json!("2026-01-01")));
    assert!(passes(after.clone(), json!("2026-01-02")));
    assert_eq!(
        check(after.clone(), json!("5")).as_deref(),
        Some("Value must be a date.")
    );
    assert_eq!(
        check(after, json!("2026-02-30")).as_deref(),
        Some("Value must be a date.")
    );
    let before = json!({ "type": "less_than", "value": "2026-12-31" });
    assert!(passes(before.clone(), json!("2026-12-30")));
    assert!(!passes(before, json!("2026-12-31")));
}

#[test]
fn range_is_inclusive() {
    let range = json!({ "type": "range", "min": 1, "max": 10 });
    assert!(!passes(range.clone(), json!("0.99")));
    assert!(passes(range.clone(), json!(1)));
    assert!(passes(range.clone(), json!("10")));
    assert!(!passes(range.clone(), json!("10.0001")));
    assert_eq!(
        check(range, json!(11)).as_deref(),
        Some("Value must be between 1 and 10.")
    );
    let fractional = json!({ "type": "range", "min": -0.5, "max": 0.5 });
    assert!(passes(fractional.clone(), json!("-0.5")));
    assert!(!passes(fractional, json!("-0.51")));
}

#[test]
fn pattern_matches_the_whole_value() {
    let p = json!({ "type": "pattern", "value": "[A-Z]{2}-[0-9]+" });
    assert!(passes(p.clone(), json!("PR-1")));
    assert!(passes(p.clone(), json!("PR-123456")));
    assert!(!passes(p.clone(), json!("PR-")));
    assert!(!passes(p.clone(), json!("xPR-1")), "anchored at the start");
    assert!(!passes(p.clone(), json!("PR-1x")), "anchored at the end");
    assert_eq!(
        check(p, json!("nope")).as_deref(),
        Some("Value is not in the expected format.")
    );
    // Alternation is grouped before anchoring.
    let alt = json!({ "type": "pattern", "value": "a|b" });
    assert!(passes(alt.clone(), json!("b")));
    assert!(!passes(alt, json!("ab")));
}

#[test]
fn catastrophic_patterns_stay_fast() {
    let hostile = "a".repeat(50_000) + "!";
    let start = Instant::now();
    for pattern in ["(a+)+", "(a|a)*", "(a|aa)+$", "(.*a){12}"] {
        assert!(!passes(
            json!({ "type": "pattern", "value": pattern }),
            json!(hostile)
        ));
    }
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "took {:?}",
        start.elapsed()
    );
}

#[test]
fn unusable_patterns_produce_no_rule() {
    // Publish rejects these; the engine must not panic or apply them if they slip through.
    for pattern in [json!("(?=x)x"), json!("(a"), json!(5)] {
        let p = page(
            json!([{ "name": "v", "type": "text" }]),
            json!([{ "id": "r", "type": "pattern", "item": "v", "value": pattern }]),
        );
        assert!(RuleSet::for_page(&p, |_| true).is_empty());
    }
}

#[test]
fn email_accepts_plain_addresses_only() {
    for ok in [
        "a@example.com",
        "first.last+tag@sub.example.co.id",
        "x_y@ex-ample.org",
    ] {
        assert!(is_email(ok), "{ok}");
    }
    for bad in [
        "",
        "plain",
        "@example.com",
        "a@",
        "a@example",
        "a@@example.com",
        "a b@example.com",
        "a@exa mple.com",
        ".a@example.com",
        "a..b@example.com",
        "a@-example.com",
        "a@example.c",
        "a@example.123",
    ] {
        assert!(!is_email(bad), "{bad}");
    }
    assert!(!is_email(&format!("{}@example.com", "a".repeat(65))));
    assert!(!is_email(&format!("a@{}.com", "b".repeat(250))));
    assert_eq!(
        check(json!({ "type": "email" }), json!("nope")).as_deref(),
        Some("Value must be a valid email address.")
    );
}

#[test]
fn custom_messages_and_localized_defaults() {
    let p = page(
        json!([
            { "name": "amount", "type": "number", "label": "Jumlah", "required": true },
            { "name": "code", "type": "text" }
        ]),
        json!([
            { "id": "amount_positive", "type": "greater_than", "item": "amount", "value": 0,
              "message": "Amount must be greater than zero." },
            { "id": "code_len", "type": "min_length", "item": "code", "value": 2 }
        ]),
    );
    let rules = RuleSet::for_page(&p, |_| true);
    let values = BTreeMap::from([
        ("amount".to_owned(), json!(-5)),
        ("code".to_owned(), json!("x")),
    ]);
    let errors = rules.validate(&values, Some("id-ID"));
    assert_eq!(errors.len(), 2);
    assert_eq!(errors[0].item, "amount");
    assert_eq!(errors[0].validation, "amount_positive");
    assert_eq!(errors[0].message, "Amount must be greater than zero.");
    assert_eq!(errors[1].message, "Code minimal 2 karakter.");

    let empty = BTreeMap::from([("amount".to_owned(), json!(null))]);
    let errors = rules.validate(&empty, Some("id"));
    assert_eq!(
        errors[0].message, "Jumlah wajib diisi.",
        "implied required runs first"
    );
    assert_eq!(errors.len(), 1, "empty code skips min_length");
    // Unknown locales fall back to English.
    assert_eq!(
        rules.validate(&empty, Some("fr-FR"))[0].message,
        "Jumlah is required."
    );
}

#[test]
fn one_error_per_item_in_rule_order() {
    let p = page(
        json!([{ "name": "code", "type": "text" }]),
        json!([
            { "id": "first", "type": "min_length", "item": "code", "value": 5 },
            { "id": "second", "type": "pattern", "item": "code", "value": "[0-9]+" }
        ]),
    );
    let values = BTreeMap::from([("code".to_owned(), json!("ab"))]);
    let errors = RuleSet::for_page(&p, |_| true).validate(&values, None);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].validation, "first");
}

#[test]
fn excluded_items_have_no_rules() {
    let p = page(
        json!([
            { "name": "a", "type": "text", "required": true },
            { "name": "b", "type": "text", "required": true }
        ]),
        json!([{ "id": "b_len", "type": "max_length", "item": "b", "value": 1 }]),
    );
    let rules = RuleSet::for_page(&p, |i| i.name == "a");
    assert_eq!(rules.len(), 1);
    assert!(
        rules
            .validate(&BTreeMap::new(), None)
            .iter()
            .all(|e| e.item == "a")
    );
}

#[test]
fn client_rules_use_qualified_names_and_resolved_messages() {
    let p = page(
        json!([
            { "name": "amount", "type": "number", "required": true },
            { "name": "code", "type": "text" }
        ]),
        json!([
            { "id": "amount_range", "type": "range", "item": "amount", "min": 1, "max": 1000.5 },
            { "id": "code_fmt", "type": "pattern", "item": "code", "value": "[A-Z]+",
              "message": "Use capitals." }
        ]),
    );
    let rules = RuleSet::for_page(&p, |_| true).client_rules(&p, Some("id-ID"));
    let json = serde_json::to_value(&rules).unwrap();
    assert_eq!(
        json,
        json!([
            { "id": "amount_required", "item": "P10_AMOUNT", "type": "required",
              "message": "Amount wajib diisi." },
            { "id": "amount_range", "item": "P10_AMOUNT", "type": "range",
              "min": "1", "max": "1000.5", "message": "Amount harus antara 1 dan 1000.5." },
            { "id": "code_fmt", "item": "P10_CODE", "type": "pattern", "pattern": "[A-Z]+",
              "message": "Use capitals." }
        ])
    );
    assert!(rules.iter().all(|r| r.kind != ValidationType::Email));
}
