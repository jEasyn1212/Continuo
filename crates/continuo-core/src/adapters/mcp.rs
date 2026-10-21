//! Native MCP formats live exclusively in the adapter layer. No code copied from CC Switch.
use super::NativeLayout;
use crate::{
    mcp::{Mapping, Profile},
    Error, Result,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Copy)]
pub(super) enum Format {
    Claude,
    Codex,
    Hermes,
}
fn invalid() -> Error {
    Error::new(
        "mcp_native_invalid",
        "Native configuration is malformed or has a non-object MCP section; original file retained",
    )
}
impl Format {
    fn root(self) -> &'static str {
        match self {
            Self::Claude => "mcpServers",
            _ => "mcp_servers",
        }
    }
    pub(super) fn path(self, layout: &NativeLayout) -> PathBuf {
        match self {
            Self::Claude
                if std::env::var_os("HOME").is_some_and(|home| {
                    PathBuf::from(home).join(".claude") == layout.profile_home
                }) =>
            {
                layout.profile_home.parent().unwrap().join(".claude.json")
            }
            Self::Claude => layout.profile_home.join(".claude.json"),
            Self::Codex => layout.profile_home.join("config.toml"),
            Self::Hermes => layout.profile_home.join("config.yaml"),
        }
    }
    fn document(self, text: Option<&str>) -> Result<Value> {
        let Some(text) = text.filter(|s| !s.trim().is_empty()) else {
            return Ok(json!({}));
        };
        let value: Value = match self {
            Self::Claude => serde_json::from_str(text).map_err(|_| invalid())?,
            Self::Codex => {
                serde_json::to_value(toml::from_str::<toml::Value>(text).map_err(|_| invalid())?)
                    .map_err(|_| invalid())?
            }
            Self::Hermes => serde_yaml::from_str(text).map_err(|_| invalid())?,
        };
        if !value.is_object() || value.get(self.root()).is_some_and(|v| !v.is_object()) {
            return Err(invalid());
        }
        Ok(value)
    }
    pub(super) fn entries(self, text: Option<&str>) -> Result<BTreeMap<String, Value>> {
        let value = self.document(text)?;
        let map: BTreeMap<String, Value> =
            serde_json::from_value(value.get(self.root()).cloned().unwrap_or(json!({})))?;
        if map.len() > 512 || map.values().any(|v| !v.is_object()) {
            return Err(invalid());
        }
        Ok(map)
    }
    pub(super) fn merge(
        self,
        text: Option<&str>,
        key: &str,
        entry: Option<&Value>,
    ) -> Result<String> {
        let mut value = self.document(text)?;
        let root = self.root();
        if value.get(root).is_none() {
            value[root] = json!({});
        }
        let servers = value[root].as_object_mut().ok_or_else(invalid)?;
        let owned_entry = entry.map(|entry| {
            let mut merged = servers
                .get(key)
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for field in [
                "type",
                "command",
                "args",
                "env",
                "env_vars",
                "cwd",
                "url",
                "headers",
                "http_headers",
                "env_http_headers",
                "bearer_token_env_var",
                "enabled",
            ] {
                merged.remove(field);
            }
            if entry.get("command").is_some() {
                for field in ["auth", "http_headers_helper", "headersHelper", "oauth"] {
                    merged.remove(field);
                }
            } else {
                merged.remove("experimental_environment");
            }
            if let Some(fields) = entry.as_object() {
                merged.extend(fields.clone());
            }
            Value::Object(merged)
        });
        if let Some(entry) = &owned_entry {
            servers.insert(key.into(), entry.clone());
        } else {
            servers.remove(key);
        }
        let entry = owned_entry.as_ref();
        match self {
            Self::Claude => Ok(serde_json::to_string_pretty(&value)? + "\n"),
            Self::Codex => {
                let mut doc: toml_edit::DocumentMut =
                    text.unwrap_or("").parse().map_err(|_| invalid())?;
                if doc.get(root).is_none() {
                    doc[root] = toml_edit::table();
                }
                let servers = doc
                    .get_mut(root)
                    .and_then(toml_edit::Item::as_table_like_mut)
                    .ok_or_else(invalid)?;
                if let Some(entry) = entry {
                    // Serialize the typed entry then splice only that table; retain all unrelated formatting.
                    let part = toml_edit::ser::to_string_pretty(&json!({"entry":entry}))
                        .map_err(|_| invalid())?;
                    let mut part: toml_edit::DocumentMut = part.parse().map_err(|_| invalid())?;
                    servers.insert(key, part.remove("entry").ok_or_else(invalid)?);
                } else {
                    servers.remove(key);
                }
                Ok(doc.to_string())
            }
            Self::Hermes => {
                // Keep unrelated YAML byte-for-byte; rewrite only a conventional top-level block.
                let fragment =
                    serde_yaml::to_string(&json!({root:value[root]})).map_err(|_| invalid())?;
                let original = text.unwrap_or("");
                if original.trim().is_empty() || original.trim() == "{}" {
                    return Ok(fragment);
                }
                let lines: Vec<&str> = original.split_inclusive('\n').collect();
                let start = lines.iter().position(|l| {
                    l.starts_with("mcp_servers:")
                        || l.starts_with("\"mcp_servers\":")
                        || l.starts_with("'mcp_servers':")
                });
                if let Some(start) = start {
                    let end = ((start + 1)..lines.len())
                        .find(|i| {
                            let l = lines[*i];
                            !l.starts_with([' ', '\t', '#', '\n', '\r']) && !l.trim().is_empty()
                        })
                        .unwrap_or(lines.len());
                    let result = lines[..start].concat() + &fragment + &lines[end..].concat();
                    if self.document(Some(&result))? != value {
                        return Err(invalid());
                    }
                    Ok(result)
                } else {
                    let result = original.trim_end().to_string() + "\n" + &fragment;
                    if self.document(Some(&result))? != value {
                        return Err(invalid());
                    }
                    Ok(result)
                }
            }
        }
    }
    pub(super) fn registration(self, p: &Profile, m: Option<&Mapping>) -> Result<Value> {
        let entry = self.entry(p, m)?;
        let native_text = self.merge(None, &p.server_key, Some(&entry))?;
        let format = match self {
            Self::Claude => "json",
            Self::Codex => "toml",
            Self::Hermes => "yaml",
        };
        Ok(
            json!({"format":format,"document":{self.root():{&p.server_key:entry}},"native_text":native_text,"runtime_verified":false}),
        )
    }
    pub(super) fn entry(self, p: &Profile, m: Option<&Mapping>) -> Result<Value> {
        let empty = Mapping::default();
        let m = m.unwrap_or(&empty);
        let mut entry = if p.transport == "http" {
            let url = p
                .endpoint
                .as_ref()
                .ok_or_else(|| Error::new("mcp_not_ready", "HTTP endpoint required"))?;
            match self {
                Self::Claude => json!({"type":"http","url":url}),
                Self::Codex => json!({"url":url}),
                Self::Hermes => json!({"url":url,"enabled":true}),
            }
        } else {
            if m.executable.is_empty() {
                return Err(Error::new("mcp_not_ready", "Local executable required"));
            }
            let mut entry = match self {
                Self::Claude => json!({"type":"stdio","command":m.executable,"args":m.args}),
                Self::Codex => json!({"command":m.executable,"args":m.args}),
                Self::Hermes => json!({"command":m.executable,"args":m.args,"enabled":true}),
            };
            if let Some(cwd) = &m.cwd {
                if matches!(self, Self::Codex) {
                    entry["cwd"] = json!(cwd);
                } else {
                    return Err(Error::new("mcp_adapter_unsupported", "This agent has no supported MCP cwd field; remove cwd or use a reviewed launcher"));
                }
            }
            if !m.env_refs.is_empty() {
                if matches!(self, Self::Codex) {
                    if m.env_refs
                        .iter()
                        .any(|(k, v)| v.strip_prefix("env:") != Some(k.as_str()))
                    {
                        return Err(Error::new("mcp_adapter_unsupported", "Codex forwards variable names; destination and source names must match"));
                    }
                    entry["env_vars"] = json!(m.env_refs.keys().collect::<Vec<_>>());
                } else {
                    entry["env"] = json!(m
                        .env_refs
                        .iter()
                        .map(|(k, v)| (k, format!("${{{}}}", v.trim_start_matches("env:"))))
                        .collect::<BTreeMap<_, _>>());
                }
            }
            entry
        };
        if p.transport == "http" {
            if matches!(self, Self::Codex) {
                if !m.header_refs.is_empty() {
                    entry["env_http_headers"] = json!(m
                        .header_refs
                        .iter()
                        .map(|(k, v)| (k, v.trim_start_matches("env:")))
                        .collect::<BTreeMap<_, _>>());
                }
                if let Some(v) = &m.bearer_env {
                    entry["bearer_token_env_var"] = json!(v.trim_start_matches("env:"));
                }
            } else {
                let mut headers: BTreeMap<String, String> = m
                    .header_refs
                    .iter()
                    .map(|(k, v)| (k.clone(), format!("${{{}}}", v.trim_start_matches("env:"))))
                    .collect();
                if let Some(v) = &m.bearer_env {
                    headers.insert(
                        "Authorization".into(),
                        format!("Bearer ${{{}}}", v.trim_start_matches("env:")),
                    );
                }
                if !headers.is_empty() {
                    entry["headers"] = json!(headers);
                }
            }
        }
        Ok(entry)
    }
}
