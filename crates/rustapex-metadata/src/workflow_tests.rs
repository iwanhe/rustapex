//! Workflow metadata (schema 1.2, E09-001): positive and negative cases.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{Value, json};

use super::*;
use crate::model::{WorkflowAssignee, WorkflowNext, WorkflowOutcome};
use crate::workflow::Decision;

/// An application with one sequential approval: manager, then finance above 1000.
fn doc() -> Value {
    json!({
        "schema_version": "1.2",
        "application": {
            "id": "app_wf", "name": "Wf", "slug": "wf", "version": "0.1.0",
            "security": { "roles": ["REQUESTER", "MANAGER", "FINANCE"] }
        },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [ { "id": "home", "page_number": 1, "name": "Home", "path": "/" } ],
        "workflows": [ {
            "id": "approval",
            "name": "Approval",
            "subject": { "datasource": "primary", "table": "requests", "primary_key": "id", "status_column": "status" },
            "start": { "step": "manager", "roles": ["REQUESTER"] },
            "steps": [
                {
                    "id": "manager", "type": "approval", "status": "PENDING",
                    "assignee": { "column": "manager_username" },
                    "on_approve": [
                        { "when": { "column": "amount", "operator": "greater_than", "value": 1000 }, "next": "finance" },
                        { "next": "approved" }
                    ],
                    "on_reject": "rejected"
                },
                {
                    "id": "finance", "type": "approval",
                    "assignee": { "role": "FINANCE" },
                    "on_approve": "approved",
                    "on_reject": "rejected"
                },
                { "id": "approved", "type": "terminal", "status": "APPROVED", "outcome": "approved" },
                { "id": "rejected", "type": "terminal", "status": "REJECTED", "outcome": "rejected" }
            ]
        } ]
    })
}

/// `doc()` with `edit` applied to its workflow.
fn with(edit: impl FnOnce(&mut Value)) -> Value {
    let mut d = doc();
    edit(&mut d["workflows"][0]);
    d
}

fn step<'a>(wf: &'a mut Value, id: &str) -> &'a mut Value {
    wf["steps"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["id"] == id)
        .unwrap()
}

fn semantic(doc: &Value) -> Vec<Issue> {
    let issues = validate(doc)
        .expect_err("expected validation to fail")
        .issues;
    assert!(
        issues.iter().all(|i| i.kind == IssueKind::Semantic),
        "expected only semantic issues: {issues:?}"
    );
    issues
}

fn assert_issue(doc: &Value, path: &str, needle: &str) {
    let issues = semantic(doc);
    assert!(
        issues
            .iter()
            .any(|i| i.path == path && i.message.contains(needle)),
        "no issue at `{path}` containing `{needle}`; got {issues:#?}"
    );
}

#[test]
fn a_valid_workflow_round_trips() {
    let v = validate(&doc()).unwrap();
    let wf = v.definition.workflow("approval").unwrap();
    assert_eq!(wf.steps.len(), 4);
    assert_eq!(
        wf.step("manager").unwrap().assignee,
        Some(WorkflowAssignee::Column {
            column: "manager_username".into()
        })
    );
    assert_eq!(
        wf.step("finance").unwrap().assignee,
        Some(WorkflowAssignee::Role {
            role: "FINANCE".into()
        })
    );
    assert_eq!(
        wf.step("approved").unwrap().outcome,
        Some(WorkflowOutcome::Approved)
    );
    // Serialising gives back the same document (and so the same checksum).
    let again = validate(&v.document).unwrap();
    assert_eq!(again.checksum, v.checksum);
    let yaml = to_string(&v.definition, Format::Yaml).unwrap();
    assert_eq!(load(&yaml, Format::Yaml).unwrap().checksum, v.checksum);
}

#[test]
fn named_users_are_an_assignee() {
    let d =
        with(|wf| step(wf, "finance")["assignee"] = json!({ "users": ["budi", "rina.s@corp"] }));
    let v = validate(&d).unwrap();
    assert!(matches!(
        v.definition.workflows[0].step("finance").unwrap().assignee,
        Some(WorkflowAssignee::Users { ref users }) if users.len() == 2
    ));
}

#[test]
fn step_graph_helpers() {
    let v = validate(&doc()).unwrap();
    let wf = &v.definition.workflows[0];
    let manager = wf.step("manager").unwrap();
    let routes = manager.next(Decision::Approve).unwrap().routes();
    assert_eq!(routes.len(), 2);
    assert_eq!(routes[0].1, "finance");
    assert!(routes[0].0.is_some() && routes[1].0.is_none());
    assert_eq!(manager.successors(), ["finance", "approved", "rejected"]);
    assert_eq!(wf.reachable().len(), 4);
    assert!(wf.find_cycle().is_none());
    assert!(matches!(
        wf.step("finance").unwrap().on_reject,
        Some(WorkflowNext::Step(ref s)) if s == "rejected"
    ));
}

#[test]
fn workflows_need_schema_1_2_and_signed_in_users() {
    let mut d = doc();
    d["schema_version"] = json!("1.1");
    assert_issue(&d, "/workflows", "schema_version: \"1.2\"");

    let mut d = doc();
    d["application"]["security"]["authentication"] = json!(false);
    assert_issue(&d, "/workflows", "signed-in users");
}

#[test]
fn older_documents_upgrade_unchanged() {
    let mut d = doc();
    d.as_object_mut().unwrap().remove("workflows");
    d["schema_version"] = json!("1.1");
    let up = upgrade(&d).unwrap();
    assert_eq!(up.definition.schema_version, SCHEMA_VERSION);
    assert!(up.definition.workflows.is_empty());
    assert!(
        up.document.get("workflows").is_none(),
        "no empty list added"
    );
}

#[test]
fn references_to_datasources_roles_and_steps_must_resolve() {
    assert_issue(
        &with(|wf| wf["subject"]["datasource"] = json!("other")),
        "/workflows[approval]/subject/datasource",
        "unknown datasource `other`",
    );
    assert_issue(
        &with(|wf| wf["start"]["roles"] = json!(["CLERK"])),
        "/workflows[approval]/start/roles",
        "role `CLERK` is not declared",
    );
    assert_issue(
        &with(|wf| step(wf, "finance")["assignee"] = json!({ "role": "AUDITOR" })),
        "/workflows[approval]/steps[finance]/assignee/role",
        "role `AUDITOR` is not declared",
    );
    assert_issue(
        &with(|wf| wf["start"]["step"] = json!("nowhere")),
        "/workflows[approval]/start/step",
        "unknown step `nowhere`",
    );
    assert_issue(
        &with(|wf| step(wf, "finance")["on_approve"] = json!("done")),
        "/workflows[approval]/steps[finance]/on_approve",
        "unknown step `done`",
    );
    assert_issue(
        &with(|wf| step(wf, "manager")["on_approve"][0]["next"] = json!("hr")),
        "/workflows[approval]/steps[manager]/on_approve/0/next",
        "unknown step `hr`",
    );
}

#[test]
fn ids_are_unique() {
    let mut d = doc();
    let copy = d["workflows"][0].clone();
    d["workflows"].as_array_mut().unwrap().push(copy);
    assert_issue(&d, "/workflows[approval]", "duplicate workflow id");

    let d = with(|wf| step(wf, "rejected")["id"] = json!("approved"));
    let issues = semantic(&d);
    assert!(
        issues
            .iter()
            .any(|i| i.message.contains("duplicate step id `approved`"))
    );
}

#[test]
fn step_kinds_have_their_own_fields() {
    assert_issue(
        &with(|wf| wf["start"]["step"] = json!("approved")),
        "/workflows[approval]/start/step",
        "must be an approval step",
    );
    assert_issue(
        &with(|wf| {
            step(wf, "finance")
                .as_object_mut()
                .unwrap()
                .remove("assignee");
        }),
        "/workflows[approval]/steps[finance]/assignee",
        "needs an `assignee`",
    );
    assert_issue(
        &with(|wf| {
            step(wf, "finance")
                .as_object_mut()
                .unwrap()
                .remove("on_reject");
        }),
        "/workflows[approval]/steps[finance]/on_reject",
        "needs `on_reject`",
    );
    assert_issue(
        &with(|wf| step(wf, "finance")["outcome"] = json!("approved")),
        "/workflows[approval]/steps[finance]/outcome",
        "only terminal steps",
    );
    assert_issue(
        &with(|wf| step(wf, "approved")["on_approve"] = json!("rejected")),
        "/workflows[approval]/steps[approved]/on_approve",
        "a terminal step has no `on_approve`",
    );
    assert_issue(
        &with(|wf| {
            step(wf, "rejected")
                .as_object_mut()
                .unwrap()
                .remove("outcome");
        }),
        "/workflows[approval]/steps[rejected]/outcome",
        "needs an `outcome`",
    );
    assert_issue(
        &with(|wf| {
            wf["subject"]
                .as_object_mut()
                .unwrap()
                .remove("status_column");
        }),
        "/workflows[approval]/steps[manager]/status",
        "needs `subject.status_column`",
    );
    let d = with(|wf| {
        wf["subject"]
            .as_object_mut()
            .unwrap()
            .remove("status_column");
        for step in wf["steps"].as_array_mut().unwrap() {
            step.as_object_mut().unwrap().remove("status");
        }
        wf["return_status"] = json!("DRAFT");
    });
    assert_issue(
        &d,
        "/workflows[approval]/return_status",
        "needs `subject.status_column`",
    );
    assert!(
        validate(&with(|wf| {
            wf["return_status"] = json!("DRAFT");
            wf["cancel_status"] = json!("CANCELLED");
        }))
        .is_ok()
    );
}

#[test]
fn routes_need_exactly_one_default_at_the_end() {
    // Last route has a condition: a decision could lead nowhere.
    assert_issue(
        &with(|wf| {
            step(wf, "manager")["on_approve"][1]["when"] =
                json!({ "column": "amount", "operator": "less_than", "value": 1000 });
        }),
        "/workflows[approval]/steps[manager]/on_approve/1/when",
        "the last route is the default",
    );
    // A default before the end hides the routes after it.
    assert_issue(
        &with(|wf| {
            step(wf, "manager")["on_approve"] = json!([
                { "next": "approved" },
                { "when": { "column": "amount", "operator": "greater_than", "value": 1000 }, "next": "finance" }
            ]);
        }),
        "/workflows[approval]/steps[manager]/on_approve/0/when",
        "only the last route may omit `when`",
    );
}

#[test]
fn conditions_take_values_that_fit_their_operator() {
    let cond = |c: Value| with(move |wf| step(wf, "manager")["on_approve"][0]["when"] = c);
    let path = "/workflows[approval]/steps[manager]/on_approve/0/when/value";
    assert_issue(
        &cond(json!({ "column": "amount", "operator": "equals" })),
        path,
        "compares with a `value`",
    );
    assert_issue(
        &cond(json!({ "column": "amount", "operator": "is_null", "value": 1 })),
        path,
        "takes no `value`",
    );
    assert_issue(
        &cond(json!({ "column": "amount", "operator": "greater_than", "value": "lots" })),
        path,
        "a number or a date",
    );
    assert!(
        validate(&cond(
            json!({ "column": "urgent", "operator": "equals", "value": true })
        ))
        .is_ok()
    );
    assert!(
        validate(&cond(
            json!({ "column": "approver", "operator": "is_not_null" })
        ))
        .is_ok()
    );
}

#[test]
fn the_graph_always_ends() {
    // Unreachable step.
    let d = with(|wf| step(wf, "manager")["on_approve"] = json!("approved"));
    assert_issue(
        &d,
        "/workflows[approval]/steps[finance]",
        "can never be reached",
    );
    // A step leading to itself.
    assert_issue(
        &with(|wf| step(wf, "finance")["on_reject"] = json!("finance")),
        "/workflows[approval]/steps[finance]/on_reject",
        "cannot lead to itself",
    );
    // A loop over two steps: finance sends rejections back to the manager.
    let d = with(|wf| step(wf, "finance")["on_reject"] = json!("manager"));
    let issues = semantic(&d);
    assert!(
        issues
            .iter()
            .any(|i| i.path == "/workflows[approval]/steps" && i.message.contains("form a loop")),
        "{issues:#?}"
    );
}

#[test]
fn the_schema_refuses_malformed_workflows() {
    let schema_error = |d: &Value| {
        let issues = validate(d).expect_err("expected a schema error").issues;
        assert!(
            issues.iter().any(|i| i.kind == IssueKind::Schema),
            "{issues:?}"
        );
    };
    // Two ways to resolve the approver at once.
    schema_error(&with(|wf| {
        step(wf, "finance")["assignee"] = json!({ "role": "FINANCE", "users": ["budi"] });
    }));
    schema_error(&with(|wf| step(wf, "finance")["assignee"] = json!({})));
    schema_error(&with(|wf| step(wf, "finance")["type"] = json!("notify")));
    schema_error(&with(|wf| step(wf, "finance")["on_approve"] = json!([])));
    schema_error(&with(|wf| step(wf, "finance")["on_approve"] = json!(7)));
    schema_error(&with(|wf| {
        step(wf, "finance")["assignee"] = json!({ "users": ["Budi Santoso"] });
    }));
    schema_error(&with(|wf| {
        step(wf, "finance")["script"] = json!("approve_all()");
    }));
    schema_error(&with(|wf| {
        wf["steps"] = json!([{ "id": "only", "type": "terminal", "outcome": "approved" }])
    }));
}

#[test]
fn the_inbox_path_is_reserved_when_there_are_workflows() {
    let mut d = doc();
    d["pages"][0]["path"] = json!("/inbox");
    assert_issue(&d, "/pages/0/path", "workflow inbox");
    // Without workflows the path is an ordinary page path.
    d.as_object_mut().unwrap().remove("workflows");
    assert!(validate(&d).is_ok());
}

/// `doc()` with a form page on the workflow's subject and a history region next to it.
fn with_history(edit: impl FnOnce(&mut Value)) -> Value {
    let mut d = doc();
    d["pages"].as_array_mut().unwrap().push(json!({
        "id": "request", "page_number": 2, "name": "Request", "path": "/request",
        "regions": [
            {
                "id": "header", "type": "form",
                "source": { "datasource": "primary", "table": "requests", "primary_key": "id" },
                "items": [ { "name": "amount", "type": "number", "source": "amount" } ]
            },
            { "id": "history", "type": "workflow_history", "title": "Approval history", "workflow": "approval" }
        ]
    }));
    edit(&mut d["pages"][1]["regions"][1]);
    d
}

#[test]
fn a_history_region_shows_a_workflow_of_the_pages_record() {
    let v = validate(&with_history(|_| {})).unwrap();
    let page = v.definition.page("request").unwrap();
    let region = page.all_regions().find(|r| r.id == "history").unwrap();
    assert_eq!(region.kind, crate::model::RegionType::WorkflowHistory);
    assert_eq!(region.workflow.as_deref(), Some("approval"));
    let again = validate(&v.document).unwrap();
    assert_eq!(again.checksum, v.checksum);
}

#[test]
fn history_regions_are_checked() {
    let path = "/pages/1/regions[history]";
    let wf = format!("{path}/workflow");
    assert_issue(
        &with_history(|r| r["workflow"] = json!("payment")),
        &wf,
        "unknown workflow `payment`",
    );
    assert_issue(
        &with_history(|r| {
            r.as_object_mut().unwrap().remove("workflow");
        }),
        &wf,
        "needs `workflow`",
    );
    assert_issue(
        &with_history(|r| {
            r["source"] = json!({ "datasource": "primary", "table": "requests" });
        }),
        &format!("{path}/source"),
        "takes no source",
    );
    assert_issue(
        &with_history(|r| r["buttons"] = json!([{ "name": "SAVE", "action": "save" }])),
        path,
        "no items or buttons",
    );
    // The page's form must be on the workflow's subject: that is where the record comes from.
    let mut d = with_history(|_| {});
    d["pages"][1]["regions"][0]["source"]["table"] = json!("orders");
    assert_issue(&d, &wf, "no form region on `requests`");
    let mut d = with_history(|_| {});
    d["pages"][1]["regions"].as_array_mut().unwrap().remove(0);
    assert_issue(&d, "/pages/1/regions[history]/workflow", "no form region");
    // Only history regions name a workflow.
    let mut d = with_history(|_| {});
    d["pages"][1]["regions"][0]["workflow"] = json!("approval");
    assert_issue(
        &d,
        "/pages/1/regions[header]/workflow",
        "only workflow history regions",
    );
    // Schema 1.1 has no history regions (nor workflows).
    let mut d = with_history(|_| {});
    d["schema_version"] = json!("1.1");
    assert_issue(&d, &format!("{path}/type"), "schema_version: \"1.2\"");
    // The type is allowlisted by the schema, and `workflow` must be an identifier.
    let issues = validate(&with_history(|r| r["workflow"] = json!("Not An Id")))
        .expect_err("expected a schema error")
        .issues;
    assert!(
        issues.iter().any(|i| i.kind == IssueKind::Schema),
        "{issues:?}"
    );
}

#[test]
fn approval_steps_take_a_service_level() {
    let d = with(|wf| {
        step(wf, "manager")["sla"] =
            json!({ "due_in": "2d", "escalate_to": { "role": "FINANCE" } });
        step(wf, "finance")["sla"] = json!({ "due_in": "36h" });
    });
    let v = validate(&d).unwrap();
    let wf = &v.definition.workflows[0];
    let manager = wf.step("manager").unwrap().sla.as_ref().unwrap();
    assert_eq!(manager.due_in_seconds(), Some(2 * 86_400));
    assert_eq!(
        manager.escalate_to,
        Some(WorkflowAssignee::Role {
            role: "FINANCE".into()
        })
    );
    let finance = wf.step("finance").unwrap().sla.as_ref().unwrap();
    assert_eq!(finance.due_in_seconds(), Some(36 * 3_600));
    assert!(finance.escalate_to.is_none());
    assert_eq!(validate(&v.document).unwrap().checksum, v.checksum);
}

#[test]
fn service_levels_are_checked() {
    let path = "/workflows[approval]/steps[manager]/sla";
    assert_issue(
        &with(|wf| step(wf, "manager")["sla"] = json!({ "due_in": "366d" })),
        &format!("{path}/due_in"),
        "at most 365 days",
    );
    assert_issue(
        &with(|wf| {
            step(wf, "manager")["sla"] =
                json!({ "due_in": "1d", "escalate_to": { "role": "BOSS" } });
        }),
        &format!("{path}/escalate_to/role"),
        "role `BOSS` is not declared",
    );
    assert_issue(
        &with(|wf| {
            step(wf, "finance")["sla"] =
                json!({ "due_in": "1d", "escalate_to": { "role": "FINANCE" } });
        }),
        "/workflows[approval]/steps[finance]/sla/escalate_to",
        "own assignee",
    );
    assert_issue(
        &with(|wf| step(wf, "approved")["sla"] = json!({ "due_in": "1d" })),
        "/workflows[approval]/steps[approved]/sla",
        "a terminal step has no `sla`",
    );
    // The schema refuses other units, zero, a column and two escalation targets.
    let schema_error = |d: &Value| {
        let issues = validate(d).expect_err("expected a schema error").issues;
        assert!(
            issues.iter().any(|i| i.kind == IssueKind::Schema),
            "{issues:?}"
        );
    };
    for bad in [
        json!({ "due_in": "2w" }),
        json!({ "due_in": "0d" }),
        json!({ "due_in": "P2D" }),
        json!({}),
        json!({ "due_in": "1d", "escalate_to": { "column": "boss" } }),
        json!({ "due_in": "1d", "escalate_to": { "role": "FINANCE", "users": ["budi"] } }),
        json!({ "due_in": "1d", "remind": true }),
    ] {
        schema_error(&with(|wf| step(wf, "manager")["sla"] = bad));
    }
}

#[test]
fn due_in_parses_hours_and_days_only() {
    let sla = |d: &str| crate::model::WorkflowSla {
        due_in: d.into(),
        escalate_to: None,
    };
    assert_eq!(sla("1h").due_in_seconds(), Some(3_600));
    assert_eq!(sla("365d").due_in_seconds(), Some(31_536_000));
    for bad in ["", "h", "0h", "-1d", "1w", "1.5d", "d1"] {
        assert_eq!(sla(bad).due_in_seconds(), None, "{bad}");
    }
}
