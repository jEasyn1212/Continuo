//! B3 · MCP native partial codec and effect reporting.
//!
//! Field-preserving MCP entry merge and transport encoding are extracted from
//! `crates/continuo-core/src/adapters/mcp.rs @ fb30d4a`, generalized so manifest declarations
//! (never agent-specific branches in core) drive every field name and format.
use super::structured;
use crate::{
    v2::contract::{
        error::Code, Effect, EffectKind, Effects, ResolvedMcp, SecretHandle, StructFormat,
    },
    Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Native MCP transport/field mapping declared by a manifest `[mcp]` section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpCodec {
    pub format: StructFormat,
    /// Top-level table/object key holding servers (e.g. `mcpServers` or `mcp_servers`).
    pub table: String,
    /// Optional explicit transport discriminator field written on each entry (e.g. `"type"` for
    /// Claude Code).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_field: Option<String>,
    /// When true, writes `"enabled": true` unless overridden by `x.<agent>`.
    #[serde(default)]
    pub default_enabled: bool,
    pub stdio: StdioFields,
    pub http: HttpFields,
    pub secret_style: SecretStyle,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StdioFields {
    pub command: String,
    pub args: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// Codex-style forwarded environment variable list (`env_vars`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_vars: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpFields {
    pub url: String,
    /// Plain header map (`headers` or `http_headers`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<String>,
    /// Env-var header map (`env_http_headers`, Codex).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers_env: Option<String>,
    /// Env-var bearer token key (`bearer_token_env_var`, Codex).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bearer_env: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretStyle {
    /// Native `${VAR}` interpolation inside headers / env (Claude Code, Hermes).
    DollarBrace,
    /// Separate env-var-name fields (`bearer_token_env_var`, `env_http_headers`, `env_vars`, Codex).
    EnvKey,
    /// Keep `${secret:<id>}` handle verbatim (for adapters that do not rewrite env syntax).
    Handle,
}

/// Result of encoding one `ResolvedMcp` for a native config file.
#[derive(Debug, Clone, PartialEq)]
pub struct EncodedMcp {
    pub pointer: String,
    pub entry: Value,
    pub effects: Effects,
    /// Optional non-fatal or blocking reason when a field (e.g. `cwd`) is unsupported.
    pub unsupported: Vec<String>,
}

/// Result of decoding one native MCP server entry back to canonical portable fields.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedMcp {
    pub id: String,
    pub transport: String,
    pub fields: Value,
    pub secrets: Vec<SecretHandle>,
    pub untranslatable: Vec<String>,
    pub effects: Effects,
}

/// Known MCP fields cleared before re-applying a managed entry so stale transport fields do not
/// linger while unknown native fields stay untouched.
/// Extracted from `crates/continuo-core/src/adapters/mcp.rs @ fb30d4a`.
const MANAGED_MCP_FIELDS: &[&str] = &[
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
];

const HTTP_ONLY_AUTH_FIELDS: &[&str] = &["auth", "http_headers_helper", "headersHelper", "oauth"];
const STDIO_ONLY_FIELDS: &[&str] = &["experimental_environment"];

/// Merge a desired MCP entry into an existing native server object, replacing managed MCP fields
/// (plus `extra_managed` portable `x.<agent>` keys) while preserving unknown native fields.
/// Extracted from `crates/continuo-core/src/adapters/mcp.rs @ fb30d4a`.
pub fn merge_entry_preserving_unknown(
    existing: Option<&Value>,
    desired: &Value,
    extra_managed: &[String],
) -> Value {
    let mut merged = existing
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for field in MANAGED_MCP_FIELDS {
        merged.remove(*field);
    }
    for field in extra_managed {
        merged.remove(field);
    }
    if desired.get("command").is_some() {
        for field in HTTP_ONLY_AUTH_FIELDS {
            merged.remove(*field);
        }
    } else {
        for field in STDIO_ONLY_FIELDS {
            merged.remove(*field);
        }
    }
    if let Some(fields) = desired.as_object() {
        merged.extend(fields.clone());
    }
    Value::Object(merged)
}

/// Extract `${env:NAME}` -> `NAME`.
fn parse_env_ref(value: &str) -> Option<&str> {
    let inner = value.strip_prefix("${env:")?.strip_suffix('}')?;
    (!inner.is_empty()
        && inner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_'))
    .then_some(inner)
}

/// Convert `${env:NAME}` into `${NAME}` for DollarBrace style.
fn format_env_ref(value: &str, style: SecretStyle) -> String {
    match style {
        SecretStyle::DollarBrace => {
            if let Some(name) = parse_env_ref(value) {
                return format!("${{{name}}}");
            }
            if let Some(rest) = value.strip_prefix("Bearer ") {
                if let Some(name) = parse_env_ref(rest) {
                    return format!("Bearer ${{{name}}}");
                }
            }
            value.to_string()
        }
        SecretStyle::EnvKey | SecretStyle::Handle => value.to_string(),
    }
}

/// Find every `${secret:<id>}` handle occurring inside a JSON value.
pub fn find_secret_handles(value: &Value) -> Vec<SecretHandle> {
    let mut out = Vec::new();
    collect_handles(value, &mut out);
    let distinct: BTreeSet<String> = out.into_iter().collect();
    distinct.into_iter().map(SecretHandle).collect()
}

/// In how many places a JSON value has a handle; the same secret counts each time.
pub fn count_secret_handles(value: &Value) -> usize {
    let mut out = Vec::new();
    collect_handles(value, &mut out);
    out.len()
}

fn collect_handles(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(s) => {
            let mut rest = s.as_str();
            while let Some(idx) = rest.find("${secret:") {
                let after = &rest[idx + "${secret:".len()..];
                if let Some(end) = after.find('}') {
                    let id = &after[..end];
                    if !id.is_empty() {
                        out.push(id.to_string());
                    }
                    rest = &after[end + 1..];
                } else {
                    break;
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_handles(item, out);
            }
        }
        Value::Object(map) => {
            for v in map.values() {
                collect_handles(v, out);
            }
        }
        _ => {}
    }
}

/// Compute the effects of configuring an MCP server at `path`.
/// Never embeds secret values or raw URLs in effect details.
pub fn mcp_effects(id: &str, transport: &str, path: Option<String>, fields: &Value) -> Effects {
    let mut effects = Effects::none();
    effects.0.push(Effect {
        kind: EffectKind::McpConnection,
        path: path.clone(),
        entry: Some(id.to_string()),
        detail: match transport {
            "stdio" => format!("MCP 连接「{id}」，在本机启动程序"),
            _ => format!("MCP 连接「{id}」，连到网上的服务"),
        },
    });
    let handles = find_secret_handles(fields);
    if !handles.is_empty() {
        let names: Vec<&str> = handles.iter().map(|h| h.0.as_str()).collect();
        effects.0.push(Effect {
            kind: EffectKind::SecretDestination,
            path,
            entry: Some(id.to_string()),
            detail: format!(
                "MCP 连接「{id}」要用密钥 [{}]，你允许后才会写进去",
                names.join(", ")
            ),
        });
    }
    effects
}

impl McpCodec {
    /// All native field names this codec owns inside a server object.
    pub fn managed_keys(&self) -> Vec<String> {
        let mut keys = Vec::new();
        if let Some(t) = &self.type_field {
            keys.push(t.clone());
        }
        keys.push(self.stdio.command.clone());
        keys.push(self.stdio.args.clone());
        if let Some(k) = &self.stdio.env {
            keys.push(k.clone());
        }
        if let Some(k) = &self.stdio.env_vars {
            keys.push(k.clone());
        }
        if let Some(k) = &self.stdio.cwd {
            keys.push(k.clone());
        }
        keys.push(self.http.url.clone());
        if let Some(k) = &self.http.headers {
            keys.push(k.clone());
        }
        if let Some(k) = &self.http.headers_env {
            keys.push(k.clone());
        }
        if let Some(k) = &self.http.bearer_env {
            keys.push(k.clone());
        }
        if self.default_enabled {
            keys.push("enabled".into());
        }
        keys.sort();
        keys.dedup();
        keys
    }

    /// JSON pointer for server `id` inside the native MCP file.
    pub fn server_pointer(&self, id: &str) -> String {
        structured::encode_pointer([self.table.as_str(), id])
    }

    /// Encode one `ResolvedMcp` into a native server JSON object plus its effects.
    /// `extra_x` carries already-validated portable `x.<agent>` fields for this MCP server.
    pub fn encode(
        &self,
        mcp: &ResolvedMcp,
        path: Option<String>,
        extra_x: Option<&Map<String, Value>>,
    ) -> Result<EncodedMcp> {
        let Some(fields) = mcp.fields.as_object() else {
            return Err(Code::InvalidParams.err("MCP fields must be a JSON object"));
        };
        let mut entry = Map::new();
        let mut unsupported = Vec::new();

        if let Some(tf) = &self.type_field {
            entry.insert(tf.clone(), Value::String(mcp.transport.clone()));
        }
        if self.default_enabled {
            entry.insert("enabled".into(), Value::Bool(true));
        }

        match mcp.transport.as_str() {
            "http" => {
                let url = fields
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| Code::InvalidParams.err("HTTP MCP server requires `url`"))?;
                entry.insert(self.http.url.clone(), Value::String(url.to_string()));

                if let Some(headers) = fields.get("headers").and_then(Value::as_object) {
                    let mut plain = Map::new();
                    let mut env_headers = Map::new();
                    let mut bearer_env: Option<String> = None;

                    for (k, v) in headers {
                        let Some(val) = v.as_str() else {
                            return Err(
                                Code::InvalidParams.err("MCP header values must be strings")
                            );
                        };
                        if self.secret_style == SecretStyle::EnvKey {
                            if k.eq_ignore_ascii_case("authorization") {
                                if let Some(rest) = val.strip_prefix("Bearer ") {
                                    if let Some(env_name) = parse_env_ref(rest) {
                                        if self.http.bearer_env.is_some() {
                                            bearer_env = Some(env_name.to_string());
                                            continue;
                                        }
                                    }
                                }
                            }
                            if let Some(env_name) = parse_env_ref(val) {
                                if self.http.headers_env.is_some() {
                                    env_headers
                                        .insert(k.clone(), Value::String(env_name.to_string()));
                                    continue;
                                }
                            }
                        }
                        plain.insert(
                            k.clone(),
                            Value::String(format_env_ref(val, self.secret_style)),
                        );
                    }

                    if let (Some(key), Some(var)) = (&self.http.bearer_env, bearer_env) {
                        entry.insert(key.clone(), Value::String(var));
                    }
                    if let Some(key) = &self.http.headers_env {
                        if !env_headers.is_empty() {
                            entry.insert(key.clone(), Value::Object(env_headers));
                        }
                    }
                    if !plain.is_empty() {
                        if let Some(key) = &self.http.headers {
                            entry.insert(key.clone(), Value::Object(plain));
                        } else {
                            unsupported.push(
                                "plain HTTP headers are not declared by this adapter manifest"
                                    .into(),
                            );
                        }
                    }
                }
            }
            "stdio" => {
                let command = fields
                    .get("command")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        Code::InvalidParams.err("stdio MCP server requires `command`")
                    })?;
                entry.insert(
                    self.stdio.command.clone(),
                    Value::String(command.to_string()),
                );
                let args = fields
                    .get("args")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if !args.is_empty() || self.type_field.is_some() {
                    entry.insert(self.stdio.args.clone(), Value::Array(args));
                }
                if let Some(cwd) = fields.get("cwd").and_then(Value::as_str) {
                    if let Some(key) = &self.stdio.cwd {
                        entry.insert(key.clone(), Value::String(cwd.to_string()));
                    } else {
                        unsupported.push(
                            "this agent has no supported MCP `cwd` field; remove cwd or use a reviewed launcher"
                                .into(),
                        );
                    }
                }
                if let Some(env_map) = fields.get("env").and_then(Value::as_object) {
                    let mut plain_env = Map::new();
                    let mut forwarded_vars: Vec<Value> = Vec::new();
                    for (k, v) in env_map {
                        let Some(val) = v.as_str() else {
                            return Err(Code::InvalidParams.err("MCP env values must be strings"));
                        };
                        if self.secret_style == SecretStyle::EnvKey {
                            if let Some(env_name) = parse_env_ref(val) {
                                if env_name == k && self.stdio.env_vars.is_some() {
                                    forwarded_vars.push(Value::String(k.clone()));
                                    continue;
                                }
                            }
                        }
                        plain_env.insert(
                            k.clone(),
                            Value::String(format_env_ref(val, self.secret_style)),
                        );
                    }
                    if let Some(key) = &self.stdio.env_vars {
                        if !forwarded_vars.is_empty() {
                            entry.insert(key.clone(), Value::Array(forwarded_vars));
                        }
                    }
                    if !plain_env.is_empty() {
                        if let Some(key) = &self.stdio.env {
                            entry.insert(key.clone(), Value::Object(plain_env));
                        } else {
                            unsupported.push(
                                "inline stdio `env` map is not declared by this adapter manifest"
                                    .into(),
                            );
                        }
                    }
                }
            }
            other => {
                return Err(Code::InvalidParams.err(format!("unsupported MCP transport `{other}`")));
            }
        }

        if let Some(extra) = extra_x {
            for (k, v) in extra {
                entry.insert(k.clone(), v.clone());
            }
        }

        let entry_val = Value::Object(entry);
        let effects = mcp_effects(&mcp.id, &mcp.transport, path, &mcp.fields);
        Ok(EncodedMcp {
            pointer: self.server_pointer(&mcp.id),
            entry: entry_val,
            effects,
            unsupported,
        })
    }

    /// Decode every server under `self.table` from a host-filtered structured document.
    /// `portable_x_keys` lists the declared portable `x.<agent>` keys for MCP entries; any other
    /// key on a server object is reported in `untranslatable` and NOT imported.
    pub fn decode_document(
        &self,
        text: &str,
        path: Option<String>,
        portable_x_keys: &[String],
    ) -> Result<Vec<DecodedMcp>> {
        let doc = structured::parse_document(self.format, Some(text))?;
        let Some(table) = doc.get(&self.table) else {
            return Ok(Vec::new());
        };
        let Some(servers) = table.as_object() else {
            return Err(Code::Blocked.err("native MCP section is not an object"));
        };
        if servers.len() > 512 {
            return Err(Code::TooLarge.err("native MCP section has too many entries"));
        }
        let managed: BTreeSet<String> = self.managed_keys().into_iter().collect();
        let portable_x: BTreeSet<&str> = portable_x_keys.iter().map(String::as_str).collect();
        let mut out = Vec::with_capacity(servers.len());

        for (id, raw_val) in servers {
            let Some(obj) = raw_val.as_object() else {
                return Err(Code::Blocked.err("native MCP server entry is not an object"));
            };
            let transport = if obj.contains_key(&self.http.url) {
                "http"
            } else if obj.contains_key(&self.stdio.command) {
                "stdio"
            } else if let Some(tf) = &self.type_field {
                match obj.get(tf).and_then(Value::as_str) {
                    Some("http" | "sse" | "streamable-http") => "http",
                    Some("stdio") => "stdio",
                    _ => continue,
                }
            } else {
                continue;
            };

            let mut fields = Map::new();
            fields.insert("transport".into(), Value::String(transport.into()));
            let mut untranslatable = Vec::new();
            let bearer = self
                .http
                .bearer_env
                .as_ref()
                .filter(|k| obj.contains_key(*k));

            if transport == "http" {
                if let Some(url) = obj.get(&self.http.url).and_then(Value::as_str) {
                    fields.insert("url".into(), Value::String(url.to_string()));
                }
                let mut headers: BTreeMap<String, String> = BTreeMap::new();
                if let Some(key) = &self.http.headers {
                    if let Some(map) = obj.get(key).and_then(Value::as_object) {
                        for (hk, hv) in map {
                            if let Some(s) = hv.as_str() {
                                headers.insert(hk.clone(), normalize_native_env(s));
                            }
                        }
                    }
                }
                if let Some(key) = &self.http.headers_env {
                    if let Some(map) = obj.get(key).and_then(Value::as_object) {
                        for (hk, hv) in map {
                            if let Some(var) = hv.as_str() {
                                headers.insert(hk.clone(), format!("${{env:{var}}}"));
                            }
                        }
                    }
                }
                if let Some(key) = bearer {
                    // One portable Authorization header cannot carry two native sources.
                    let value = obj[key]
                        .as_str()
                        .map(|var| format!("Bearer ${{env:{var}}}"));
                    if let Some(value) = value.filter(|s| {
                        crate::format_v1::bearer_env(s)
                            && !headers
                                .keys()
                                .any(|k| k.eq_ignore_ascii_case("Authorization"))
                    }) {
                        headers.insert("Authorization".into(), value);
                    } else {
                        untranslatable.push(key.clone());
                    }
                }
                if !headers.is_empty() {
                    fields.insert(
                        "headers".into(),
                        Value::Object(
                            headers
                                .into_iter()
                                .map(|(k, v)| (k, Value::String(v)))
                                .collect(),
                        ),
                    );
                }
            } else {
                if let Some(key) = bearer {
                    untranslatable.push(key.clone());
                }
                if let Some(cmd) = obj.get(&self.stdio.command).and_then(Value::as_str) {
                    fields.insert("command".into(), Value::String(cmd.to_string()));
                }
                if let Some(args) = obj.get(&self.stdio.args).and_then(Value::as_array) {
                    fields.insert("args".into(), Value::Array(args.clone()));
                }
                if let Some(key) = &self.stdio.cwd {
                    if let Some(cwd) = obj.get(key).and_then(Value::as_str) {
                        fields.insert("cwd".into(), Value::String(cwd.to_string()));
                    }
                }
                let mut env: BTreeMap<String, String> = BTreeMap::new();
                if let Some(key) = &self.stdio.env {
                    if let Some(map) = obj.get(key).and_then(Value::as_object) {
                        for (ek, ev) in map {
                            if let Some(s) = ev.as_str() {
                                env.insert(ek.clone(), normalize_native_env(s));
                            }
                        }
                    }
                }
                if let Some(key) = &self.stdio.env_vars {
                    if let Some(vars) = obj.get(key).and_then(Value::as_array) {
                        for v in vars {
                            if let Some(name) = v.as_str() {
                                env.insert(name.to_string(), format!("${{env:{name}}}"));
                            }
                        }
                    }
                }
                if !env.is_empty() {
                    fields.insert(
                        "env".into(),
                        Value::Object(
                            env.into_iter()
                                .map(|(k, v)| (k, Value::String(v)))
                                .collect(),
                        ),
                    );
                }
            }

            let mut x_map = Map::new();
            for (k, v) in obj {
                if managed.contains(k) {
                    continue;
                }
                if portable_x.contains(k.as_str()) {
                    x_map.insert(k.clone(), v.clone());
                } else {
                    untranslatable.push(k.clone());
                }
            }
            if !x_map.is_empty() {
                fields.insert("x".into(), Value::Object(x_map));
            }

            let fields_val = Value::Object(fields);
            let secrets = find_secret_handles(&fields_val);
            let effects = mcp_effects(id, transport, path.clone(), &fields_val);
            out.push(DecodedMcp {
                id: id.clone(),
                transport: transport.to_string(),
                fields: fields_val,
                secrets,
                untranslatable,
                effects,
            });
        }

        Ok(out)
    }

    /// Convenience helper mirroring legacy `Format::merge`: partially merge one MCP server entry
    /// into a native JSON/TOML/YAML document while preserving unknown keys on both the document
    /// and the server object.
    pub fn merge_document(
        &self,
        current: Option<&str>,
        server_id: &str,
        entry: Option<&Value>,
        extra_managed: &[String],
    ) -> Result<Option<String>> {
        let pointer = self.server_pointer(server_id);
        let merged = match entry {
            Some(desired) => {
                let existing = match current {
                    Some(text) => structured::extract(self.format, text, &pointer)?,
                    None => None,
                };
                Some(merge_entry_preserving_unknown(
                    existing.as_ref(),
                    desired,
                    extra_managed,
                ))
            }
            None => None,
        };
        structured::apply(self.format, current, &pointer, merged.as_ref())
    }
}

/// Normalize native `${VAR}` env interpolation to canonical `${env:VAR}` without touching
/// `${secret:...}`, `${env:...}`, or `${var:...}` references.
fn normalize_native_env(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(idx) = rest.find("${") {
        out.push_str(&rest[..idx]);
        let after = &rest[idx + 2..];
        if let Some(end) = after.find('}') {
            let inner = &after[..end];
            if !inner.contains(':')
                && !inner.is_empty()
                && inner
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                out.push_str("${env:");
                out.push_str(inner);
                out.push('}');
            } else {
                out.push_str("${");
                out.push_str(inner);
                out.push('}');
            }
            rest = &after[end + 1..];
        } else {
            out.push_str(&rest[idx..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}
