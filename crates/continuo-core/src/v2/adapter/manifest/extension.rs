//! B3 · manifest extension schema (`[x.target.*]` and `[x.mcp.*]`) and validation for
//! `targets.x.<agent>` and `mcp.x.<agent>` (format v1 §4 and §6).
//!
//! Extension namespaces may never introduce commands, hooks, permissions, trust overrides,
//! secrets, or absolute local paths. Unknown options stop the target (`blocked`).
use crate::{
    v2::contract::{error::Code, redact},
    Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Keys a manifest may never declare in an extension namespace (format v1 §4: extensions have no
/// authority to add commands, grant permissions or alter local trust).
const FORBIDDEN_EXTENSION_KEYS: &[&str] = &[
    "command",
    "commands",
    "args",
    "exec",
    "shell",
    "script",
    "scripts",
    "hook",
    "hooks",
    "permission",
    "permissions",
    "trust",
    "trusted",
    "trusted_adapters",
    "approve",
    "approved",
    "confirm",
    "confirmed",
    "merge_driver",
    "merge_drivers",
    "key",
    "keys",
    "secret",
    "secrets",
    "password",
    "token",
    "auth",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionType {
    String,
    Integer,
    Boolean,
    StringArray,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtensionField {
    pub kind: ExtensionType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
}

/// Validated extension schema declared by one manifest (`[x.target]` or `[x.mcp]`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ExtensionSchema {
    pub fields: BTreeMap<String, ExtensionField>,
}

impl ExtensionSchema {
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    pub fn field_names(&self) -> Vec<String> {
        self.fields.keys().cloned().collect()
    }

    /// Validate a field declaration from a manifest.
    pub(super) fn insert_raw(
        &mut self,
        namespace: &str,
        name: String,
        spec: ExtensionField,
    ) -> Result<()> {
        if !valid_field_name(&name) {
            return Err(Code::InvalidParams.err(format!(
                "manifest x.{namespace} field name must be non-empty ASCII identifier"
            )));
        }
        let lower = name.to_ascii_lowercase();
        if FORBIDDEN_EXTENSION_KEYS.contains(&lower.as_str())
            || lower.contains("confirm")
            || lower.contains("approv")
            || lower.contains("secret")
            || lower.contains("password")
            || lower.contains("token")
        {
            return Err(Code::InvalidParams.err(format!(
                "manifest x.{namespace}.{name} uses a forbidden security-sensitive field name"
            )));
        }
        if !spec.allowed.is_empty() && spec.kind != ExtensionType::String {
            return Err(Code::InvalidParams.err(format!(
                "manifest x.{namespace}.{name}: `enum` is only valid for string fields"
            )));
        }
        if (spec.min.is_some() || spec.max.is_some()) && spec.kind != ExtensionType::Integer {
            return Err(Code::InvalidParams.err(format!(
                "manifest x.{namespace}.{name}: `min`/`max` are only valid for integer fields"
            )));
        }
        if let (Some(min), Some(max)) = (spec.min, spec.max) {
            if min > max {
                return Err(Code::InvalidParams.err(format!(
                    "manifest x.{namespace}.{name}: `min` exceeds `max`"
                )));
            }
        }
        if let Some(default) = &spec.default {
            check_value(&spec, default, false).map_err(|_| {
                Code::InvalidParams.err(format!(
                    "manifest x.{namespace}.{name}: default value does not match schema"
                ))
            })?;
        }
        self.fields.insert(name, spec);
        Ok(())
    }

    /// Validate a `targets.x.<agent>` map against this manifest schema, applying defaults.
    /// Rejects unknown keys, type/range/enum mismatches, credentials, `${secret:...}` references
    /// and absolute local paths with `Code::Blocked`.
    pub fn validate_target(&self, raw: &Map<String, Value>) -> Result<Map<String, Value>> {
        self.validate_map(raw, true)
    }

    /// Validate an `mcp.x.<agent>` map against this manifest schema, applying defaults.
    /// Rejects unknown keys, type/range/enum mismatches and suspected credentials with
    /// `Code::Blocked`.
    pub fn validate_mcp(&self, raw: &Map<String, Value>) -> Result<Map<String, Value>> {
        self.validate_map(raw, false)
    }

    fn validate_map(
        &self,
        raw: &Map<String, Value>,
        layout_rules: bool,
    ) -> Result<Map<String, Value>> {
        let mut out = Map::new();
        for (key, value) in raw {
            let Some(spec) = self.fields.get(key) else {
                return Err(Code::Blocked.err(
                    "extension table contains an option not declared by the trusted adapter manifest",
                ));
            };
            check_value(spec, value, layout_rules)?;
            out.insert(key.clone(), value.clone());
        }
        for (key, spec) in &self.fields {
            if !out.contains_key(key) {
                if let Some(default) = &spec.default {
                    out.insert(key.clone(), default.clone());
                }
            }
        }
        Ok(out)
    }
}

fn valid_field_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.bytes().enumerate().all(|(i, b)| {
            if i == 0 {
                b.is_ascii_alphabetic() || b == b'_'
            } else {
                b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
            }
        })
}

fn check_string_safety(s: &str, layout_rules: bool) -> Result<()> {
    if redact::suspect(s.as_bytes()).is_some() {
        return Err(Code::Blocked.err("extension value looks like a credential and is refused"));
    }
    if layout_rules {
        if s.contains("${secret:") {
            return Err(
                Code::Blocked.err("layout target extension must not carry secret references")
            );
        }
        if looks_like_absolute_local_path(s) {
            return Err(Code::Blocked.err(
                "layout target extension must not carry absolute local paths; use ~/ or ${var:...}",
            ));
        }
    }
    Ok(())
}

fn looks_like_absolute_local_path(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.starts_with('/') {
        return true;
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return true;
    }
    trimmed.contains("/Users/") || trimmed.contains("/home/") || trimmed.contains("file:///")
}

fn check_value(spec: &ExtensionField, value: &Value, layout_rules: bool) -> Result<()> {
    match spec.kind {
        ExtensionType::String => {
            let Some(s) = value.as_str() else {
                return Err(Code::Blocked.err("extension option must be a string"));
            };
            check_string_safety(s, layout_rules)?;
            if !spec.allowed.is_empty() && !spec.allowed.iter().any(|a| a == s) {
                return Err(Code::Blocked.err("extension option is not one of the allowed values"));
            }
        }
        ExtensionType::Integer => {
            let Some(n) = value.as_i64() else {
                return Err(Code::Blocked.err("extension option must be an integer"));
            };
            if spec.min.is_some_and(|m| n < m) || spec.max.is_some_and(|m| n > m) {
                return Err(
                    Code::Blocked.err("extension integer option is outside its declared range")
                );
            }
        }
        ExtensionType::Boolean => {
            if !value.is_boolean() {
                return Err(Code::Blocked.err("extension option must be a boolean"));
            }
        }
        ExtensionType::StringArray => {
            let Some(items) = value.as_array() else {
                return Err(Code::Blocked.err("extension option must be an array of strings"));
            };
            for item in items {
                let Some(s) = item.as_str() else {
                    return Err(Code::Blocked.err("extension option must be an array of strings"));
                };
                check_string_safety(s, layout_rules)?;
            }
        }
    }
    Ok(())
}
