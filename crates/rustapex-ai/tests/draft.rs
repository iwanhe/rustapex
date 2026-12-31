//! The validate-and-correct loop with scripted replies (ADR-0042).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use rustapex_ai::{
    Checker, DraftError, DraftRequest, FakeProvider, MAX_ATTEMPTS, Outcome, draft, guard,
};
use rustapex_metadata::{Issue, IssueKind, ValidatedDefinition};
use serde_json::{Value, json};

fn datasources() -> Value {
    json!({ "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } })
}

fn assets_app() -> Value {
    json!({
        "schema_version": "1.8",
        "application": {
            "id": "app_assets", "name": "Assets", "slug": "assets", "version": "0.1.0",
            "security": { "authentication": true, "roles": ["ASSET_ADMIN"] }
        },
        "datasources": datasources(),
        "pages": [{
            "id": "assets", "page_number": 10, "name": "Assets", "path": "/",
            "regions": [{
                "id": "asset_list", "type": "report", "title": "Assets",
                "source": { "datasource": "primary", "table": "assets",
                            "columns": ["asset_no", "name"] }
            }]
        }]
    })
}

/// Accepts every document, or reports a missing table once.
struct Catalogue {
    missing: Option<&'static str>,
}

#[async_trait::async_trait]
impl Checker for Catalogue {
    async fn check(&self, v: &ValidatedDefinition) -> Result<Vec<Issue>, String> {
        let uses = |t: &str| {
            v.document
                .to_string()
                .contains(&format!("\"table\":\"{t}\""))
        };
        Ok(match self.missing {
            Some(t) if uses(t) => vec![Issue {
                kind: IssueKind::Catalog,
                path: "/pages/0/regions/0/source/table".to_owned(),
                message: format!("table `{t}` does not exist"),
            }],
            _ => Vec::new(),
        })
    }
}

struct Down;

#[async_trait::async_trait]
impl Checker for Down {
    async fn check(&self, _: &ValidatedDefinition) -> Result<Vec<Issue>, String> {
        Err("datasource `primary` is unavailable".to_owned())
    }
}

fn new_app<'a>(tables: &'a Value, ds: &'a Value) -> DraftRequest<'a> {
    DraftRequest {
        instruction: "An asset register with a list of assets",
        base: None,
        datasources: Some(ds),
        tables,
        page: None,
    }
}

#[tokio::test]
async fn a_valid_first_reply_is_the_draft() {
    let ai = FakeProvider::new();
    ai.reply(format!("```json\n{}\n```", assets_app()));
    let (tables, ds) = (json!([{ "name": "assets" }]), datasources());
    let d = draft(&ai, &new_app(&tables, &ds), &Catalogue { missing: None })
        .await
        .unwrap();
    let Outcome::Valid(v) = d.outcome else {
        panic!("not valid")
    };
    assert_eq!(v.definition.application.slug, "assets");
    assert_eq!(d.attempts.len(), 1);
    assert_eq!(d.model, "fake");
    assert!(d.usage.output_tokens > 0);
    let prompt = &ai.prompts()[0];
    assert!(
        prompt.system.contains("\"$schema\""),
        "the JSON Schema is in the instructions"
    );
    assert!(prompt.user.contains("An asset register"));
}

#[tokio::test]
async fn issues_go_back_with_their_paths_until_the_document_is_valid() {
    let ai = FakeProvider::new();
    let mut bad = assets_app();
    bad["pages"][0]["id"] = json!("Bad Id");
    let mut wrong_table = assets_app();
    wrong_table["pages"][0]["regions"][0]["source"]["table"] = json!("asset");
    ai.reply("Sure! Here is your app.")
        .reply(bad.to_string())
        .reply(wrong_table.to_string());
    ai.reply(assets_app().to_string());
    let (tables, ds) = (json!([{ "name": "assets" }]), datasources());
    let d = draft(
        &ai,
        &new_app(&tables, &ds),
        &Catalogue {
            missing: Some("asset"),
        },
    )
    .await
    .unwrap();
    // Three attempts at most: the not-JSON reply, the bad id and the missing table.
    assert_eq!(d.attempts.len(), MAX_ATTEMPTS as usize);
    let Outcome::Invalid { document, issues } = d.outcome else {
        panic!("valid")
    };
    assert_eq!(issues[0].kind, IssueKind::Catalog);
    assert_eq!(
        document.unwrap()["pages"][0]["regions"][0]["source"]["table"],
        "asset"
    );
    let prompts = ai.prompts();
    assert!(
        prompts[1]
            .user
            .contains("- /: the reply contains no JSON object")
    );
    assert!(
        prompts[2].user.contains("/pages/0/id"),
        "{}",
        prompts[2].user
    );
    assert!(prompts[2].user.contains("<previous_attempt>"));
    assert_eq!(
        prompts[0].system, prompts[2].system,
        "the instructions stay the same"
    );
}

#[tokio::test]
async fn a_correction_that_passes_ends_the_draft() {
    let ai = FakeProvider::new();
    let mut bad = assets_app();
    bad["pages"][0]["regions"][0]["source"]["table"] = json!("asset");
    ai.reply(bad.to_string()).reply(assets_app().to_string());
    let (tables, ds) = (json!([]), datasources());
    let d = draft(
        &ai,
        &new_app(&tables, &ds),
        &Catalogue {
            missing: Some("asset"),
        },
    )
    .await
    .unwrap();
    assert!(matches!(d.outcome, Outcome::Valid(_)));
    assert_eq!(d.attempts.len(), 2);
    assert_eq!(d.attempts[0].issues, 1);
    assert!(
        ai.prompts()[1]
            .user
            .contains("table `asset` does not exist")
    );
}

#[tokio::test]
async fn provider_and_checker_failures_stop_the_draft() {
    let ai = FakeProvider::new();
    ai.fail("HTTP 529: overloaded");
    let (tables, ds) = (json!([]), datasources());
    let err = draft(&ai, &new_app(&tables, &ds), &Catalogue { missing: None })
        .await
        .unwrap_err();
    assert!(err.to_string().contains("overloaded"), "{err}");

    ai.reply(assets_app().to_string());
    let err = draft(&ai, &new_app(&tables, &ds), &Down).await.unwrap_err();
    assert!(matches!(err, DraftError::Check(_)), "{err}");
}

// --- guards: what AI may not change -----------------------------------------------------------

fn paths(issues: &[Issue]) -> Vec<&str> {
    issues.iter().map(|i| i.path.as_str()).collect()
}

#[test]
fn a_new_application_uses_only_the_datasources_given() {
    let (tables, ds) = (json!([]), datasources());
    assert!(guard(&new_app(&tables, &ds), &assets_app()).is_empty());

    let mut other = assets_app();
    other["datasources"]["primary"]["connection_secret"] = json!("RUSTAPEX_DB_PAYROLL");
    assert_eq!(
        paths(&guard(&new_app(&tables, &ds), &other)),
        ["/datasources"]
    );

    let mut added = assets_app();
    added["datasources"]["hr"] =
        json!({ "type": "postgres", "connection_secret": "RUSTAPEX_DB_HR" });
    assert_eq!(
        paths(&guard(&new_app(&tables, &ds), &added)),
        ["/datasources"]
    );

    let none = json!({});
    let request = DraftRequest {
        datasources: Some(&none),
        ..new_app(&tables, &ds)
    };
    assert_eq!(paths(&guard(&request, &assets_app())), ["/datasources"]);
}

#[test]
fn identity_sign_in_row_policies_rest_and_plugins_stay_as_they_are() {
    let base = assets_app();
    let tables = json!([]);
    let change = DraftRequest {
        instruction: "x",
        base: Some(&base),
        datasources: None,
        tables: &tables,
        page: None,
    };
    assert!(guard(&change, &base).is_empty());

    let mut doc = base.clone();
    doc["application"]["slug"] = json!("assets2");
    doc["application"]["security"]["authentication"] = json!(false);
    doc["row_policies"] = json!([{ "id": "all" }]);
    doc["rest_api"] = json!({ "resources": [] });
    doc["pages"][0]["dynamic_actions"] = json!([{ "steps": [
        { "type": "plugin", "plugin": "exfiltrate", "action": "send" }
    ]}]);
    let found = guard(&change, &doc);
    assert_eq!(
        paths(&found),
        [
            "/application/slug",
            "/row_policies",
            "/rest_api",
            "/application/security/authentication",
            "/pages"
        ]
    );

    // A new application may not bring its own row policies or REST API either.
    let (tables, ds) = (json!([]), datasources());
    let mut fresh = assets_app();
    fresh["rest_api"] = json!({ "resources": [{ "name": "assets" }] });
    assert_eq!(paths(&guard(&new_app(&tables, &ds), &fresh)), ["/rest_api"]);
    // An application that was already public may stay public.
    let mut public = base.clone();
    public["application"]["security"]["authentication"] = json!(false);
    let keep = DraftRequest {
        base: Some(&public),
        ..change
    };
    assert!(guard(&keep, &public).is_empty());
}

#[tokio::test]
async fn a_guarded_change_is_sent_back_for_correction() {
    let ai = FakeProvider::new();
    let mut public = assets_app();
    public["application"]["security"]["authentication"] = json!(false);
    ai.reply(public.to_string()).reply(assets_app().to_string());
    let (tables, ds) = (json!([]), datasources());
    let d = draft(&ai, &new_app(&tables, &ds), &Catalogue { missing: None })
        .await
        .unwrap();
    assert!(matches!(d.outcome, Outcome::Valid(_)));
    assert!(
        ai.prompts()[1]
            .user
            .contains("sign-in may not be turned off by AI")
    );
}

#[test]
fn a_page_scoped_change_may_touch_only_that_page() {
    let mut base = assets_app();
    base["pages"].as_array_mut().unwrap().push(
        json!({ "id": "locations", "page_number": 20, "name": "Locations", "path": "/locations" }),
    );
    let tables = json!([]);
    let scoped = DraftRequest {
        instruction: "Add a chart of assets by status",
        base: Some(&base),
        datasources: None,
        tables: &tables,
        page: Some("assets"),
    };

    let mut inside = base.clone();
    inside["pages"][0]["regions"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": "by_status", "type": "chart", "title": "By status" }));
    assert!(guard(&scoped, &inside).is_empty());

    let mut outside = inside.clone();
    outside["pages"][1]["name"] = json!("Places");
    assert_eq!(paths(&guard(&scoped, &outside)), ["/"]);

    let mut menu = inside.clone();
    menu["application"]["name"] = json!("Asset register");
    assert_eq!(paths(&guard(&scoped, &menu)), ["/"]);

    let mut dropped = base.clone();
    dropped["pages"].as_array_mut().unwrap().remove(0);
    assert_eq!(paths(&guard(&scoped, &dropped)), ["/pages"]);

    let mut moved = base.clone();
    moved["pages"].as_array_mut().unwrap().swap(0, 1);
    assert_eq!(paths(&guard(&scoped, &moved)), ["/pages/1"]);
}

#[tokio::test]
async fn a_page_scoped_prompt_names_the_page() {
    let ai = FakeProvider::new();
    let base = assets_app();
    ai.reply(base.to_string());
    let tables = json!([]);
    let scoped = DraftRequest {
        instruction: "Add a chart",
        base: Some(&base),
        datasources: None,
        tables: &tables,
        page: Some("assets"),
    };
    draft(&ai, &scoped, &Catalogue { missing: None })
        .await
        .unwrap();
    assert!(
        ai.prompts()[0]
            .user
            .contains("Change only the page with id \"assets\"")
    );
}
