//! Application jobs and the `enqueue` endpoint process (schema 1.11, E02-008, ADR-0049):
//! positive and negative cases.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{Value, json};

use super::*;
use crate::model::{JobProcess, JobWriteOperation, RestProcess};

fn doc() -> Value {
    json!({
        "schema_version": "1.11",
        "application": {
            "id": "app_jobs", "name": "Jobs", "slug": "jobs", "version": "0.1.0",
            "security": { "roles": ["USER", "BATCH"] }
        },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [ { "id": "home", "page_number": 1, "name": "Home", "path": "/" } ],
        "workflows": [ {
            "id": "approval",
            "name": "Approval",
            "subject": { "datasource": "primary", "table": "orders", "primary_key": "id", "status_column": "status" },
            "start": { "step": "review" },
            "steps": [
                { "id": "review", "type": "approval", "status": "SUBMITTED", "assignee": { "role": "USER" },
                  "on_approve": "done", "on_reject": "done" },
                { "id": "done", "type": "terminal", "outcome": "approved", "status": "DONE" }
            ]
        } ],
        "jobs": [
            {
                "id": "daily_snapshot",
                "description": "Writes one snapshot row a day.",
                "schedule": { "every": 86400, "offset": 68400 },
                "roles": ["BATCH"],
                "process": {
                    "type": "write", "operation": "create",
                    "datasource": "primary", "table": "snapshots", "primary_key": "id",
                    "values": { "taken_by": { "username": true }, "kind": { "value": "daily" } }
                }
            },
            {
                "id": "close_order",
                "roles": ["USER"],
                "parameters": [ { "name": "id", "type": "integer", "required": true },
                                { "name": "reason", "type": "string" } ],
                "validations": [ { "id": "reason_short", "type": "max_length", "item": "reason", "value": 200 } ],
                "max_attempts": 5,
                "process": {
                    "type": "write", "operation": "update",
                    "datasource": "primary", "table": "orders", "primary_key": "id",
                    "key": "id", "values": { "status": { "value": "CLOSED" }, "note": { "parameter": "reason" } }
                }
            },
            {
                "id": "submit_order",
                "roles": ["USER"],
                "parameters": [ { "name": "id", "type": "integer", "required": true } ],
                "process": { "type": "workflow", "workflow": "approval", "action": "submit", "key": "id" }
            },
            {
                "id": "sync_erp",
                "schedule": { "every": 3600 },
                "roles": ["BATCH"],
                "parameters": [ { "name": "since", "type": "date" } ],
                "process": {
                    "type": "plugin", "plugin": "example.erp", "action": "sync",
                    "inputs": { "since": { "parameter": "since" }, "company": { "value": "NTI" } }
                }
            }
        ],
        "rest_api": { "endpoints": [
            {
                "name": "close_order", "version": 1, "method": "post",
                "parameters": [ { "name": "id", "type": "integer", "required": true },
                                { "name": "reason", "type": "string" } ],
                "process": { "type": "enqueue", "job": "close_order" },
                "authorization": { "roles": ["USER"] }
            }
        ] }
    })
}

fn issue(edit: impl FnOnce(&mut Value)) -> Vec<Issue> {
    let mut d = doc();
    edit(&mut d);
    validate(&d).expect_err("expected an issue").issues
}

fn has(issues: &[Issue], path: &str, needle: &str) -> bool {
    issues
        .iter()
        .any(|i| i.path == path && i.message.contains(needle))
}

fn schema_issue(issues: &[Issue]) -> bool {
    issues.iter().any(|i| i.kind == IssueKind::Schema)
}

#[test]
fn jobs_parse_and_round_trip() {
    let v = validate(&doc()).unwrap();
    let jobs = &v.definition.jobs;
    assert_eq!(jobs.len(), 4);
    assert_eq!(jobs[0].schedule.unwrap().every, 86_400);
    assert_eq!(jobs[0].attempts(true), 1);
    assert_eq!(jobs[1].attempts(false), 5);
    assert_eq!(jobs[2].attempts(false), 3);
    assert!(matches!(
        jobs[1].process,
        JobProcess::Write {
            operation: JobWriteOperation::Update,
            ..
        }
    ));
    assert!(matches!(&jobs[3].process, JobProcess::Plugin { inputs, .. } if inputs.len() == 2));
    assert!(v.definition.job("sync_erp").is_some());
    let e = &v.definition.rest_api.as_ref().unwrap().endpoints[0];
    assert_eq!(
        e.process,
        Some(RestProcess::Enqueue {
            job: "close_order".to_owned()
        })
    );
    assert_eq!(serde_json::to_value(&v.definition).unwrap(), doc());
}

#[test]
fn jobs_need_schema_1_11() {
    let i = issue(|d| d["schema_version"] = json!("1.10"));
    assert!(has(&i, "/jobs", "1.11"), "{i:?}");
    assert!(
        has(&i, "/rest_api/endpoints[close_order/v1]/process", "1.11"),
        "{i:?}"
    );
}

#[test]
fn job_ids_are_unique_and_roles_declared() {
    let i = issue(|d| d["jobs"][1]["id"] = json!("daily_snapshot"));
    assert!(has(&i, "/jobs[daily_snapshot]", "duplicate job"), "{i:?}");
    let i = issue(|d| d["jobs"][0]["roles"] = json!(["NOBODY"]));
    assert!(
        has(&i, "/jobs[daily_snapshot]/roles", "not declared"),
        "{i:?}"
    );
    // The schema refuses a job with no roles.
    let i = issue(|d| d["jobs"][0]["roles"] = json!([]));
    assert!(schema_issue(&i), "{i:?}");
}

#[test]
fn schedules_fit_a_slot() {
    let i = issue(|d| d["jobs"][0]["schedule"] = json!({ "every": 30 }));
    assert!(schema_issue(&i), "{i:?}");
    let i = issue(|d| d["jobs"][0]["schedule"] = json!({ "every": 3600, "offset": 3600 }));
    assert!(
        has(&i, "/jobs[daily_snapshot]/schedule/offset", "shorter"),
        "{i:?}"
    );
    let i = issue(|d| {
        d["jobs"][3]["parameters"][0]["required"] = json!(true);
    });
    assert!(
        has(&i, "/jobs[sync_erp]/parameters/0/required", "requires none"),
        "{i:?}"
    );
    let i = issue(|d| d["jobs"][0]["max_attempts"] = json!(11));
    assert!(schema_issue(&i), "{i:?}");
}

#[test]
fn write_processes_fit_their_operation() {
    let i = issue(|d| d["jobs"][0]["process"]["key"] = json!("id"));
    assert!(
        has(&i, "/jobs[daily_snapshot]/process/key", "no key"),
        "{i:?}"
    );
    let i = issue(|d| {
        d["jobs"][1]["process"]
            .as_object_mut()
            .unwrap()
            .remove("key");
    });
    assert!(
        has(&i, "/jobs[close_order]/process/key", "`update` needs"),
        "{i:?}"
    );
    let i = issue(|d| d["jobs"][1]["process"]["key"] = json!("missing"));
    assert!(
        has(&i, "/jobs[close_order]/process/key", "not a parameter"),
        "{i:?}"
    );
    let i = issue(|d| d["jobs"][1]["process"]["operation"] = json!("delete"));
    assert!(
        has(&i, "/jobs[close_order]/process/values", "writes no values"),
        "{i:?}"
    );
    let i = issue(|d| d["jobs"][0]["process"]["values"] = json!({}));
    assert!(
        has(&i, "/jobs[daily_snapshot]/process/values", "which columns"),
        "{i:?}"
    );
    let i = issue(|d| d["jobs"][1]["process"]["values"]["id"] = json!({ "parameter": "id" }));
    assert!(
        has(&i, "/jobs[close_order]/process/values/id", "never written"),
        "{i:?}"
    );
    let i = issue(|d| {
        d["jobs"][1]["process"]["values"]["note"] = json!({ "parameter": "reason", "value": "x" });
    });
    assert!(
        has(&i, "/jobs[close_order]/process/values/note", "exactly one"),
        "{i:?}"
    );
    let i = issue(|d| d["jobs"][0]["process"]["datasource"] = json!("other"));
    assert!(
        has(
            &i,
            "/jobs[daily_snapshot]/process/datasource",
            "unknown datasource"
        ),
        "{i:?}"
    );
}

#[test]
fn oracle_datasources_are_not_written_by_jobs() {
    let i = issue(|d| {
        d["datasources"]["erp"] =
            json!({ "type": "oracle", "connection_secret": "RUSTAPEX_DB_ERP" });
        d["jobs"][0]["process"]["datasource"] = json!("erp");
    });
    assert!(
        has(&i, "/jobs[daily_snapshot]/process/datasource", "read-only"),
        "{i:?}"
    );
}

#[test]
fn workflow_and_plugin_processes_resolve() {
    let i = issue(|d| d["jobs"][2]["process"]["workflow"] = json!("nope"));
    assert!(
        has(
            &i,
            "/jobs[submit_order]/process/workflow",
            "unknown workflow"
        ),
        "{i:?}"
    );
    let i = issue(|d| d["jobs"][2]["process"]["comment"] = json!("nope"));
    assert!(
        has(&i, "/jobs[submit_order]/process/comment", "not a parameter"),
        "{i:?}"
    );
    let i = issue(|d| d["jobs"][3]["process"]["inputs"]["since"] = json!({ "parameter": "nope" }));
    assert!(
        has(
            &i,
            "/jobs[sync_erp]/process/inputs/since/parameter",
            "not a parameter"
        ),
        "{i:?}"
    );
    let i = issue(|d| {
        d["jobs"][3]["process"]["inputs"]["since"] = json!({ "parameter": "since", "value": 1 });
    });
    assert!(schema_issue(&i), "{i:?}");
}

#[test]
fn validations_name_job_parameters() {
    let i = issue(|d| d["jobs"][1]["validations"][0]["item"] = json!("nope"));
    assert!(
        has(
            &i,
            "/jobs[close_order]/validations/0/item",
            "not a parameter"
        ),
        "{i:?}"
    );
}

#[test]
fn enqueue_endpoints_pass_the_job_parameters() {
    const E: &str = "/rest_api/endpoints[close_order/v1]";
    let i = issue(|d| d["rest_api"]["endpoints"][0]["process"]["job"] = json!("nope"));
    assert!(has(&i, &format!("{E}/process/job"), "unknown job"), "{i:?}");
    let i = issue(|d| d["rest_api"]["endpoints"][0]["method"] = json!("put"));
    assert!(has(&i, &format!("{E}/method"), "`post`"), "{i:?}");
    let i = issue(|d| {
        d["rest_api"]["endpoints"][0]["parameters"][1] =
            json!({ "name": "extra", "type": "string" });
    });
    assert!(
        has(
            &i,
            &format!("{E}/parameters/1/name"),
            "no parameter `extra`"
        ),
        "{i:?}"
    );
    let i = issue(|d| d["rest_api"]["endpoints"][0]["parameters"][0]["type"] = json!("string"));
    assert!(
        has(&i, &format!("{E}/parameters/0/type"), "another type"),
        "{i:?}"
    );
    let i = issue(|d| d["rest_api"]["endpoints"][0]["parameters"][0]["required"] = json!(false));
    assert!(
        has(&i, &format!("{E}/parameters/0/required"), "requires"),
        "{i:?}"
    );
    let i = issue(|d| {
        d["rest_api"]["endpoints"][0]["parameters"]
            .as_array_mut()
            .unwrap()
            .remove(0);
    });
    assert!(
        has(&i, &format!("{E}/parameters"), "requires parameter `id`"),
        "{i:?}"
    );
}

#[test]
fn an_older_document_upgrades_to_1_11() {
    let mut d = doc();
    d["schema_version"] = json!("1.10");
    d.as_object_mut().unwrap().remove("jobs");
    d.as_object_mut().unwrap().remove("rest_api");
    let up = upgrade(&d).unwrap();
    assert_eq!(up.definition.schema_version, "1.11");
}
