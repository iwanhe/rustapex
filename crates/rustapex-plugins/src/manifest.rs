//! Plugin manifests (`schema/plugin/v1/plugin.schema.json`).
//!
//! A manifest says what a plugin is (id, name, version), which RustAPEX versions it works
//! with, what it may receive (permissions) and which actions it offers with their inputs.
//! [`Manifest::parse`] reads YAML or JSON; [`Manifest::check`] applies the rules the JSON
//! Schema cannot express. The server refuses a manifest that fails either.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

/// The only manifest format this server reads.
pub const MANIFEST_VERSION: u32 = 1;
/// Most actions one plugin may offer.
pub const MAX_ACTIONS: usize = 50;
/// Most inputs one action may take.
pub const MAX_INPUTS: usize = 20;
/// Most hosts a plugin may declare.
pub const MAX_HOSTS: usize = 10;
/// Longest text an input may take; also the default limit of a text input.
pub const MAX_TEXT_LENGTH: u32 = 10_000;

/// What a plugin may receive or do. The manifest declares them; an administrator grants
/// them when installing, and may grant fewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginPermission {
    /// The server sends requests to the plugin's endpoint, on one of the manifest's `hosts`.
    /// Every action plugin needs it: its actions are called over HTTP.
    OutboundHttp,
    /// Inputs may carry the values of page items (`bind`); without it, only constants.
    ItemValues,
    /// Requests name the signed-in user (user name and email), and inputs may bind
    /// `APP_USER`; without it, requests carry no user.
    UserIdentity,
}

impl PluginPermission {
    pub const ALL: [Self; 3] = [Self::OutboundHttp, Self::ItemValues, Self::UserIdentity];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OutboundHttp => "outbound_http",
            Self::ItemValues => "item_values",
            Self::UserIdentity => "user_identity",
        }
    }

    /// The permission named `s`, if any.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.as_str() == s.trim())
    }
}

/// The kinds of plugin. Only action plugins exist for now; WASM plugins are later work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginType {
    Action,
}

/// The type of an action input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputType {
    String,
    Number,
    Boolean,
}

/// One input of an action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputSpec {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: InputType,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    /// Longest text a `string` input takes (default [`MAX_TEXT_LENGTH`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl InputSpec {
    /// The longest text this input takes.
    #[must_use]
    pub fn text_limit(&self) -> u32 {
        self.max_length.unwrap_or(MAX_TEXT_LENGTH)
    }

    /// `value` as this input's type, or why it is not one. Text is trimmed of nothing and
    /// counted in characters; numbers given as text (as page items hold them) are read.
    pub fn coerce(&self, value: &Json) -> Result<Json, String> {
        match (self.kind, value) {
            (_, Json::Null) => Ok(Json::Null),
            (InputType::String, Json::String(s)) => {
                if s.chars().count() > self.text_limit() as usize {
                    Err(format!(
                        "input `{}` takes at most {} characters",
                        self.name,
                        self.text_limit()
                    ))
                } else {
                    Ok(value.clone())
                }
            }
            (InputType::String, Json::Number(n)) => Ok(Json::String(n.to_string())),
            (InputType::String, Json::Bool(b)) => Ok(Json::String(b.to_string())),
            (InputType::Number, Json::Number(_)) => Ok(value.clone()),
            (InputType::Number, Json::String(s)) => s
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|f| f.is_finite())
                .and_then(serde_json::Number::from_f64)
                .map(Json::Number)
                .ok_or_else(|| format!("input `{}` takes a number", self.name)),
            (InputType::Boolean, Json::Bool(_)) => Ok(value.clone()),
            (InputType::Boolean, Json::String(s)) if s == "true" || s == "false" => {
                Ok(Json::Bool(s == "true"))
            }
            (InputType::Number, _) => Err(format!("input `{}` takes a number", self.name)),
            (InputType::Boolean, _) => Err(format!("input `{}` takes true or false", self.name)),
            (InputType::String, _) => Err(format!("input `{}` takes text", self.name)),
        }
    }
}

/// One action of a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionSpec {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<InputSpec>,
}

impl ActionSpec {
    #[must_use]
    pub fn input(&self, name: &str) -> Option<&InputSpec> {
        self.inputs.iter().find(|i| i.name == name)
    }
}

/// A plugin manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub manifest_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "type")]
    pub kind: PluginType,
    /// The RustAPEX versions the plugin works with, as a semver requirement
    /// (`>=0.5.0, <0.6.0`).
    pub rustapex: String,
    pub permissions: Vec<PluginPermission>,
    /// Where the plugin's endpoint may be: host names, `*.` suffix patterns or IP addresses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    pub actions: Vec<ActionSpec>,
}

/// Whether `s` is a lowercase identifier: a letter, then letters, digits and underscores.
#[must_use]
pub fn is_identifier(s: &str, max: usize) -> bool {
    let mut chars = s.chars();
    s.len() <= max
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Whether `s` is a plugin id: identifiers joined by dots, at most 100 characters.
#[must_use]
pub fn is_plugin_id(s: &str) -> bool {
    s.len() <= 100 && s.split('.').all(|part| is_identifier(part, 63))
}

fn text(issues: &mut Vec<String>, what: &str, value: &str, max: usize) {
    let n = value.trim().chars().count();
    if n == 0 {
        issues.push(format!("{what} must not be empty"));
    } else if n > max {
        issues.push(format!("{what} must be at most {max} characters"));
    }
}

impl Manifest {
    /// Reads a manifest from YAML or JSON (JSON is YAML). Unknown properties are refused.
    pub fn parse(text: &str) -> Result<Self, String> {
        serde_yaml_ng::from_str(text).map_err(|e| format!("invalid plugin manifest: {e}"))
    }

    /// Reads a manifest from a JSON value.
    pub fn from_json(value: &Json) -> Result<Self, String> {
        serde_json::from_value(value.clone()).map_err(|e| format!("invalid plugin manifest: {e}"))
    }

    /// The rules beyond the shape: identifiers, lengths, unique names, a host for every HTTP
    /// plugin, and that `server_version` is one the plugin works with. Every problem found.
    pub fn check(&self, server_version: &semver::Version) -> Result<(), Vec<String>> {
        let mut issues = Vec::new();
        if self.manifest_version != MANIFEST_VERSION {
            issues.push(format!(
                "manifest_version {} is not supported; this server reads {MANIFEST_VERSION}",
                self.manifest_version
            ));
        }
        if !is_plugin_id(&self.id) {
            issues.push(format!(
                "id `{}` must be lowercase identifiers joined by dots, e.g. `example.notify`",
                self.id
            ));
        }
        text(&mut issues, "name", &self.name, 100);
        if let Some(d) = &self.description {
            text(&mut issues, "description", d, 500);
        }
        if semver::Version::parse(&self.version).is_err() {
            issues.push(format!(
                "version `{}` is not a semantic version",
                self.version
            ));
        }
        match semver::VersionReq::parse(&self.rustapex) {
            Err(e) => issues.push(format!(
                "rustapex `{}` is not a version requirement: {e}",
                self.rustapex
            )),
            Ok(req) if !req.matches(server_version) => issues.push(format!(
                "the plugin works with RustAPEX {}; this server is {server_version}",
                self.rustapex
            )),
            Ok(_) => {}
        }
        let declared: HashSet<PluginPermission> = self.permissions.iter().copied().collect();
        if declared.len() != self.permissions.len() {
            issues.push("permissions list a permission twice".to_owned());
        }
        if !declared.contains(&PluginPermission::OutboundHttp) {
            issues.push(
                "an action plugin is called over HTTP: declare the `outbound_http` permission"
                    .to_owned(),
            );
        }
        if self.hosts.is_empty() && declared.contains(&PluginPermission::OutboundHttp) {
            issues.push(
                "`outbound_http` needs the `hosts` the plugin's endpoint may be on".to_owned(),
            );
        }
        if self.hosts.len() > MAX_HOSTS {
            issues.push(format!("a plugin declares at most {MAX_HOSTS} hosts"));
        }
        if let Err(e) = rustapex_outbound::host_patterns(&self.hosts) {
            issues.push(format!("hosts: {e}"));
        }
        if self.actions.is_empty() {
            issues.push("an action plugin offers at least one action".to_owned());
        }
        if self.actions.len() > MAX_ACTIONS {
            issues.push(format!("a plugin offers at most {MAX_ACTIONS} actions"));
        }
        let mut ids = HashSet::new();
        for action in &self.actions {
            let at = format!("action `{}`", action.id);
            if !is_identifier(&action.id, 63) {
                issues.push(format!("{at}: the id must be a lowercase identifier"));
            }
            if !ids.insert(action.id.as_str()) {
                issues.push(format!("{at} is declared twice"));
            }
            text(&mut issues, &format!("{at}: name"), &action.name, 100);
            if let Some(d) = &action.description {
                text(&mut issues, &format!("{at}: description"), d, 500);
            }
            if action.inputs.len() > MAX_INPUTS {
                issues.push(format!("{at} takes at most {MAX_INPUTS} inputs"));
            }
            let mut names = HashSet::new();
            for input in &action.inputs {
                let it = format!("{at}, input `{}`", input.name);
                if !is_identifier(&input.name, 63) {
                    issues.push(format!("{it}: the name must be a lowercase identifier"));
                }
                if !names.insert(input.name.as_str()) {
                    issues.push(format!("{it} is declared twice"));
                }
                match (input.kind, input.max_length) {
                    (InputType::String, Some(n)) if n == 0 || n > MAX_TEXT_LENGTH => issues.push(
                        format!("{it}: max_length must be between 1 and {MAX_TEXT_LENGTH}"),
                    ),
                    (InputType::Number | InputType::Boolean, Some(_)) => {
                        issues.push(format!("{it}: only text inputs have a max_length"));
                    }
                    _ => {}
                }
                if let Some(d) = &input.description {
                    text(&mut issues, &format!("{it}: description"), d, 500);
                }
            }
        }
        if issues.is_empty() {
            Ok(())
        } else {
            Err(issues)
        }
    }

    /// The host patterns, normalised (lower case).
    #[must_use]
    pub fn host_patterns(&self) -> Vec<String> {
        rustapex_outbound::host_patterns(&self.hosts).unwrap_or_default()
    }

    #[must_use]
    pub fn declares(&self, permission: PluginPermission) -> bool {
        self.permissions.contains(&permission)
    }

    #[must_use]
    pub fn action(&self, id: &str) -> Option<&ActionSpec> {
        self.actions.iter().find(|a| a.id == id)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use serde_json::json;

    fn server() -> semver::Version {
        semver::Version::new(0, 5, 0)
    }

    fn manifest() -> Json {
        json!({
            "manifest_version": 1,
            "id": "example.notify",
            "name": "Notifications",
            "version": "1.0.0",
            "type": "action",
            "rustapex": ">=0.4.0, <1.0.0",
            "permissions": ["outbound_http", "item_values"],
            "hosts": ["notify.example.com"],
            "actions": [ {
                "id": "send_whatsapp", "name": "Send a WhatsApp message",
                "inputs": [
                    { "name": "to", "type": "string", "required": true, "max_length": 32 },
                    { "name": "text", "type": "string", "required": true }
                ]
            } ]
        })
    }

    fn problems(edit: impl FnOnce(&mut Json)) -> Vec<String> {
        let mut m = manifest();
        edit(&mut m);
        Manifest::from_json(&m)
            .unwrap()
            .check(&server())
            .expect_err("expected problems")
    }

    #[test]
    fn reads_and_checks_a_manifest() {
        let m = Manifest::from_json(&manifest()).unwrap();
        m.check(&server()).unwrap();
        assert!(m.declares(PluginPermission::ItemValues));
        assert!(!m.declares(PluginPermission::UserIdentity));
        let yaml = serde_yaml_ng::to_string(&m).unwrap();
        assert_eq!(Manifest::parse(&yaml).unwrap(), m);
    }

    #[test]
    fn refuses_unknown_properties_and_permissions() {
        let mut m = manifest();
        m["script"] = json!("rm -rf /");
        assert!(Manifest::from_json(&m).is_err());
        let mut m = manifest();
        m["permissions"] = json!(["outbound_http", "database_write"]);
        assert!(Manifest::from_json(&m).is_err());
        let mut m = manifest();
        m["type"] = json!("wasm");
        assert!(Manifest::from_json(&m).is_err());
    }

    #[test]
    fn checks_compatibility_with_this_server() {
        let found = problems(|m| m["rustapex"] = json!(">=0.6.0"));
        assert!(
            found.iter().any(|p| p.contains("this server is 0.5.0")),
            "{found:?}"
        );
        let found = problems(|m| m["rustapex"] = json!("next please"));
        assert!(
            found
                .iter()
                .any(|p| p.contains("not a version requirement")),
            "{found:?}"
        );
        let found = problems(|m| m["version"] = json!("1"));
        assert!(
            found.iter().any(|p| p.contains("not a semantic version")),
            "{found:?}"
        );
        let found = problems(|m| m["manifest_version"] = json!(2));
        assert!(
            found.iter().any(|p| p.contains("manifest_version 2")),
            "{found:?}"
        );
    }

    #[test]
    fn an_action_plugin_declares_outbound_http_and_its_hosts() {
        let found = problems(|m| m["permissions"] = json!(["item_values"]));
        assert!(
            found
                .iter()
                .any(|p| p.contains("declare the `outbound_http`")),
            "{found:?}"
        );
        let found = problems(|m| m["hosts"] = json!([]));
        assert!(
            found.iter().any(|p| p.contains("needs the `hosts`")),
            "{found:?}"
        );
        let found = problems(|m| m["hosts"] = json!(["https://notify.example.com/x"]));
        assert!(found.iter().any(|p| p.starts_with("hosts:")), "{found:?}");
        let found = problems(|m| m["permissions"] = json!(["outbound_http", "outbound_http"]));
        assert!(found.iter().any(|p| p.contains("twice")), "{found:?}");
    }

    #[test]
    fn checks_ids_names_and_inputs() {
        let found = problems(|m| m["id"] = json!("Example/Notify"));
        assert!(
            found.iter().any(|p| p.contains("joined by dots")),
            "{found:?}"
        );
        let found = problems(|m| {
            m["actions"][0]["inputs"][1]["name"] = json!("to");
            m["actions"][0]["inputs"][0]["max_length"] = json!(0);
        });
        assert!(
            found.iter().any(|p| p.contains("declared twice")),
            "{found:?}"
        );
        assert!(
            found.iter().any(|p| p.contains("max_length must be")),
            "{found:?}"
        );
        let found = problems(|m| m["actions"] = json!([]));
        assert!(
            found.iter().any(|p| p.contains("at least one action")),
            "{found:?}"
        );
        let found = problems(|m| {
            m["actions"][0]["inputs"][0] =
                json!({ "name": "count", "type": "number", "max_length": 3 });
        });
        assert!(
            found.iter().any(|p| p.contains("only text inputs")),
            "{found:?}"
        );
    }

    #[test]
    fn coerces_input_values() {
        let text = InputSpec {
            name: "to".to_owned(),
            kind: InputType::String,
            required: true,
            max_length: Some(3),
            description: None,
        };
        assert_eq!(text.coerce(&json!("abc")).unwrap(), json!("abc"));
        assert!(text.coerce(&json!("abcd")).is_err());
        assert_eq!(text.coerce(&json!(12)).unwrap(), json!("12"));
        let number = InputSpec {
            kind: InputType::Number,
            max_length: None,
            ..text.clone()
        };
        assert_eq!(number.coerce(&json!("12.5")).unwrap(), json!(12.5));
        assert!(number.coerce(&json!("twelve")).is_err());
        assert!(number.coerce(&json!(true)).is_err());
        let flag = InputSpec {
            kind: InputType::Boolean,
            max_length: None,
            ..text
        };
        assert_eq!(flag.coerce(&json!("true")).unwrap(), json!(true));
        assert!(flag.coerce(&json!(1)).is_err());
        assert_eq!(flag.coerce(&Json::Null).unwrap(), Json::Null);
    }
}
