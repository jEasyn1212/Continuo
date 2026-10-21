use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use uuid::Uuid;

/// Active product kinds. Legacy device records remain valid history, not a creation interface.
pub const ACTIVE_KINDS: [&str; 9] = [
    "identity",
    "task",
    "capability",
    "mcp",
    "session",
    "prompt",
    "reference",
    "preset",
    "workspace",
];
/// Persisted schema compatibility, including the retired device metadata kind.
pub const KINDS: [&str; 10] = [
    "identity",
    "task",
    "capability",
    "mcp",
    "session",
    "device",
    "prompt",
    "reference",
    "preset",
    "workspace",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub schema_version: u32,
    pub revision: String,
    pub entity_id: String,
    pub kind: String,
    pub name: String,
    pub data: Value,
    pub deleted: bool,
    pub parents: Vec<String>,
    pub device_id: String,
    pub timestamp_ms: u64,
}

impl Event {
    pub fn validate(&self) -> Result<()> {
        for id in [&self.revision, &self.entity_id, &self.device_id] {
            if Uuid::parse_str(id).ok().map(|u| u.to_string()).as_ref() != Some(id) {
                return Err(Error::new(
                    "invalid_event",
                    "Identifiers must be canonical lowercase UUIDs",
                ));
            }
        }
        if self.schema_version != 1 || !KINDS.contains(&self.kind.as_str()) {
            return Err(Error::new(
                "unsupported_schema",
                "Unsupported entity schema or kind",
            ));
        }
        if self.name.trim().is_empty() || self.name.len() > 1024 || !self.data.is_object() {
            return Err(Error::new(
                "invalid_entity",
                "Name is required (max 1024 bytes); data must be an object",
            ));
        }
        let mut unique = BTreeSet::new();
        for parent in &self.parents {
            if Uuid::parse_str(parent).ok().map(|u| u.to_string()).as_ref() != Some(parent) {
                return Err(Error::new(
                    "invalid_event",
                    "Parent must be a canonical lowercase UUID",
                ));
            }
            if parent == &self.revision || !unique.insert(parent) {
                return Err(Error::new("invalid_event", "Invalid or duplicate parent"));
            }
        }
        reject_credentials(&self.data)?;
        crate::composition::validate(&self.kind, &self.data)?;
        if self.kind == "task" {
            crate::task::Profile::parse(&self.data)?;
        }
        if self.kind == "mcp" {
            crate::mcp::Profile::parse(&self.data)?;
        }
        if self.kind == "capability" {
            crate::capability::Profile::parse(&self.data)?;
        }
        if self.kind == "identity" {
            crate::identity::Profile::parse(&self.data)?;
        }
        if serde_json::to_vec(self)?.len() > 1024 * 1024 {
            return Err(Error::new("input_too_large", "Event exceeds 1 MiB"));
        }
        if self.kind == "session" {
            crate::session::Profile::parse(&self.data)?;
        }
        if self.kind == "workspace" {
            crate::workspace::Profile::parse(&self.data)?;
        }
        reject_nonportable(&self.data)?;
        Ok(())
    }
}

// Reserve known device/runtime fields at every depth, including extensions.
// This is a structural guard, not free-text secret/path detection or a migration.
fn reject_nonportable(value: &Value) -> Result<()> {
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                let normalized: String = key
                    .to_ascii_lowercase()
                    .chars()
                    .filter(|c| !matches!(c, '_' | '-'))
                    .collect();
                if [
                    "cwd",
                    "workingdirectory",
                    "localpath",
                    "localpaths",
                    "executable",
                    "env",
                    "envrefs",
                    "account",
                    "accountid",
                    "accountref",
                    "mapping",
                    "runtimestate",
                    "runtimeversion",
                    "statepresentconfirmed",
                    "messages",
                    "conversation",
                    "transcript",
                    "stdout",
                    "stderr",
                    "pid",
                    "workerpid",
                    "supervisorpid",
                    "home",
                    "homedir",
                    "configpath",
                    "databasepath",
                    "sqlite",
                    "sqlitepath",
                    "credentialfile",
                    "credentialfiles",
                    "authjson",
                    "environmentroots",
                    "proberesult",
                    "connection",
                ]
                .contains(&normalized.as_str())
                {
                    return Err(Error::new("nonportable_data", "Keep known local paths, accounts, configuration and runtime state outside portable records"));
                }
                reject_nonportable(value)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                reject_nonportable(item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn reject_credentials(value: &Value) -> Result<()> {
    match value {
        Value::Object(obj) => {
            for (key, value) in obj {
                let normalized: String = key
                    .to_ascii_lowercase()
                    .chars()
                    .filter(|c| !matches!(c, '_' | '-'))
                    .collect();
                if [
                    "password",
                    "apikey",
                    "accesstoken",
                    "refreshtoken",
                    "privatekey",
                    "secret",
                    "token",
                    "authorization",
                ]
                .contains(&normalized.as_str())
                {
                    return Err(Error::new(
                        "credential_not_allowed",
                        "Store credential references, not secret values, in synchronized objects",
                    ));
                }
                reject_credentials(value)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                reject_credentials(item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityView {
    pub id: String,
    pub kind: String,
    pub conflicted: bool,
    pub heads: Vec<Event>,
}
