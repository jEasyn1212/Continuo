//! B3 · host-side field filtering and secret handle substitution for structured native files
//! and `ResolvedTarget` inputs.
//!
//! Guarantees:
//! - Only fields declared in `FieldRule::portable` are exposed to an adapter; unknown fields
//!   (e.g. `oauthAccount`, `projects`, `hooks`, unportable per-server flags) stay in the native
//!   file and are never handed to the adapter.
//! - Secret values in `FieldRule::secret` pointers (headers, env vars, URL embedded creds and
//!   sensitive query params) AND any remaining value matching `redact::suspect` are replaced with
//!   opaque `${secret:<handle>}` placeholders before the adapter sees a single byte.
//! - Raw secret bytes are never included in `Debug`, `Serialize`, errors, or logs.
pub(crate) mod arguments;
mod intake;

use crate::v2::compose::home;
pub(crate) use intake::{
    field_label, literal_ref, literal_warning, pasted_reference, review_edit, PASTED_NAME,
};

use crate::{
    v2::{
        adapter::transforms::structured,
        contract::{
            error::Code, redact, sha256_hex, EntryKind, FieldRule, SecretHandle, SourceRef,
        },
    },
    Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::{Path, PathBuf},
};

/// Non-printable wrapper for captured raw secret bytes (held only in memory on the host for
/// C2/C3 interactive encryption or grant checks; never formatted or serialized).
#[derive(Clone, PartialEq, Eq)]
pub struct SecretBytes(Vec<u8>);

impl SecretBytes {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretBytes([redacted])")
    }
}

/// Safe metadata about one substituted secret handle (never carries the secret value).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretRecord {
    pub handle: SecretHandle,
    pub path: PathBuf,
    pub pointer: String,
    pub key_hint: String,
    pub value_sha256: String,
    /// True when the field name and value did not match known secret rules, so an interactive
    /// import must ask the person whether to encrypt it or store it in plain text.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uncertain: bool,
}

/// Host-side table mapping issued `SecretHandle`s to safe metadata and (host-internal) raw bytes.
#[derive(Debug, Default, Clone)]
pub struct SecretLedger {
    records: Vec<SecretRecord>,
    /// Keyed by handle string; never serialized.
    raw: BTreeMap<String, SecretBytes>,
    /// Import-only literals inside a protected argument. They never get
    /// their own handles, destinations or visible records.
    fragments: BTreeMap<String, Vec<SecretBytes>>,
    /// Import only. Still hide the operand, but do not match a profile name.
    argument_words: BTreeSet<String>,
    next_id: u64,
    /// Batch intake only. Keep the location, never the rejected payload.
    pub(crate) withheld: Vec<Withheld>,
}

#[derive(Debug, Clone)]
pub(crate) struct Withheld {
    pub kind: EntryKind,
    pub id: String,
    pub source: SourceRef,
    pub owner: Option<String>,
}

impl SecretLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn records(&self) -> &[SecretRecord] {
        &self.records
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Look up the captured raw secret bytes for a handle (host-internal; never pass to adapters
    /// or responses).
    pub fn raw_value(&self, handle: &SecretHandle) -> Option<&SecretBytes> {
        self.raw.get(&handle.0)
    }

    /// True if `haystack` contains any raw value of a recognized secret captured in this ledger.
    /// Uncertain fields (which may hold short or common plain values like `"a"` or `"http"`) are
    /// screened separately per chosen destination via [`Self::leaks_handles_into`].
    pub fn leaks_into(&self, haystack: &[u8]) -> bool {
        self.leaked_record(haystack).is_some()
    }

    pub(crate) fn leaked_record(&self, haystack: &[u8]) -> Option<&SecretRecord> {
        self.fragment_overlap(haystack).or_else(|| {
            self.recognized()
                .find_map(|(r, raw)| haystack.windows(raw.len()).any(|w| w == raw).then_some(r))
        })
    }

    pub(crate) fn fragment_overlap(&self, bytes: &[u8]) -> Option<&SecretRecord> {
        if self.fragments.is_empty() {
            return None;
        }
        self.records.iter().find(|r| {
            self.fragments.get(&r.handle.0).is_some_and(|values| {
                values.iter().any(|v| {
                    let raw = v.as_bytes();
                    bytes.windows(raw.len()).any(|w| w == raw)
                })
            })
        })
    }

    fn recognized(&self) -> impl Iterator<Item = (&SecretRecord, &[u8])> {
        self.records
            .iter()
            .filter(|r| !r.uncertain && !self.argument_words.contains(&r.handle.0))
            .filter_map(|r| {
                let raw = self.raw_value(&r.handle)?.as_bytes();
                (!raw.is_empty()).then_some((r, raw))
            })
    }

    /// A short captured value may occur by accident inside unrelated
    /// generated strings. Still detect the complete value in a native field.
    pub(crate) fn leaked_text(&self, text: &[u8]) -> Option<&SecretRecord> {
        if let Some(r) = self.fragment_overlap(text) {
            return Some(r);
        }
        self.recognized().find_map(|(r, raw)| {
            (text == raw || raw.len() >= 8 && text.windows(raw.len()).any(|w| w == raw))
                .then_some(r)
        })
    }

    // Short rejected options such as "--auth fold" can coincide with
    // mcp_servers.fold or a word fragment in an unrelated note ("folder").
    // They can never be released. Keep screening native values and every
    // byte proposed for storage, including these short operands.
    fn short_argument(r: &SecretRecord, raw: &[u8]) -> bool {
        raw.len() < 8
            && r.pointer
                .rsplit_once("/args/")
                .is_some_and(|(_, i)| i.parse::<usize>().is_ok())
    }

    /// Only a credential format or a protected native field can withhold
    /// a note during discovery. The final byte scan still uses leaked_record.
    pub(crate) fn note_overlap(&self, note: &[u8]) -> Option<&SecretRecord> {
        if let Some(r) = self.fragment_overlap(note) {
            return Some(r);
        }
        self.recognized().find_map(|(r, raw)| {
            if !note.windows(raw.len()).any(|w| w == raw) {
                return None;
            }
            if r.pointer
                .rsplit_once("/args/")
                .is_some_and(|(_, i)| i.parse::<usize>().is_ok())
                && !std::str::from_utf8(raw).is_ok_and(arguments::matches_format)
            {
                return None;
            }
            Some(r)
        })
    }

    pub(super) fn withhold(
        &mut self,
        kind: EntryKind,
        id: &str,
        source: SourceRef,
        owner: Option<String>,
    ) {
        self.withheld.push(Withheld {
            kind,
            id: id.to_owned(),
            source,
            owner,
        });
    }

    // Reject individual MCP entries before the adapter sees the document.
    // A secret may be repeated as a key or in another server's public field.
    fn screen_servers(&mut self, projected: &mut Value, path: &Path) {
        let Some(tables) = projected.as_object_mut() else {
            return;
        };
        for (table, value) in tables {
            let Some(servers) = value.as_object_mut() else {
                continue;
            };
            servers.retain(|id, server| {
                if !server.is_object() {
                    return true;
                }
                let bytes = server.to_string();
                // Keep short name-only collisions available for ownership
                // checks. The preview still screens each unowned row by ID.
                let hidden =
                    self.key_overlap(id, server) || redact::suspect(id.as_bytes()).is_some();
                if !hidden && !self.in_values(server) && redact::suspect(bytes.as_bytes()).is_none()
                {
                    return true;
                }
                let digest = sha256_hex(format!("{table}/{id}/{bytes}").as_bytes());
                let label = format!("hidden-{}", &digest[..8]);
                self.withhold(
                    EntryKind::Mcp,
                    if hidden { &label } else { id },
                    SourceRef {
                        path: path.to_owned(),
                        locator: Some(format!("withheld-{}", &digest[..16])),
                        link: None,
                        sha256: digest,
                    },
                    None,
                );
                false
            });
        }
    }

    fn key_overlap(&self, key: &str, value: &Value) -> bool {
        let server =
            key.len() < 8 && (value.get("command").is_some() || value.get("url").is_some());
        if server {
            self.recognized()
                .any(|(r, raw)| raw == key.as_bytes() && !Self::short_argument(r, raw))
        } else {
            self.leaked_text(key.as_bytes()).is_some()
        }
    }

    pub(super) fn in_values(&self, value: &Value) -> bool {
        match value {
            Value::String(s) => self.leaked_text(s.as_bytes()).is_some(),
            Value::Object(map) => map
                .iter()
                .any(|(k, v)| self.key_overlap(k, v) || self.in_values(v)),
            Value::Array(list) => list.iter().any(|v| self.in_values(v)),
            _ => false,
        }
    }

    /// True if `haystack` contains any raw value captured for the specified `handles`.
    pub fn leaks_handles_into(&self, haystack: &[u8], handles: &BTreeSet<String>) -> bool {
        handles.iter().any(|h| {
            self.raw.get(h).is_some_and(|s| {
                !s.0.is_empty() && haystack.windows(s.0.len()).any(|w| w == s.0.as_slice())
            })
        })
    }

    /// Issue a new opaque handle for `raw_value` and record its provenance.
    pub(crate) fn issue(
        &mut self,
        path: &Path,
        pointer: &str,
        key_hint: &str,
        raw_value: &str,
    ) -> SecretHandle {
        self.issue_with(path, pointer, key_hint, raw_value, false)
    }

    /// Issue a new opaque handle for an unrecognized field value whose destination (encrypt vs
    /// plain) must be chosen interactively by the person during import.
    pub(crate) fn issue_uncertain(
        &mut self,
        path: &Path,
        pointer: &str,
        key_hint: &str,
        raw_value: &str,
    ) -> SecretHandle {
        self.issue_with(path, pointer, key_hint, raw_value, true)
    }

    fn issue_with(
        &mut self,
        path: &Path,
        pointer: &str,
        key_hint: &str,
        raw_value: &str,
        uncertain: bool,
    ) -> SecretHandle {
        self.next_id += 1;
        let id = format!("host-secret-{}", self.next_id);
        let handle = SecretHandle(id.clone());
        let sha = sha256_hex(raw_value.as_bytes());
        self.records.push(SecretRecord {
            handle: handle.clone(),
            path: path.to_path_buf(),
            pointer: pointer.to_string(),
            key_hint: key_hint.to_string(),
            value_sha256: sha,
            uncertain,
        });
        self.raw
            .insert(id, SecretBytes(raw_value.as_bytes().to_vec()));
        handle
    }

    /// Merge another ledger's records into this one.
    pub fn extend(&mut self, other: SecretLedger) {
        self.records.extend(other.records);
        self.raw.extend(other.raw);
        self.fragments.extend(other.fragments);
        self.argument_words.extend(other.argument_words);
    }
}

/// Output of filtering one structured native file against its `FieldRule`.
#[derive(Debug, Clone)]
pub struct FilteredFile {
    pub bytes: Vec<u8>,
    /// Unknown/unportable keys stripped inside matched container objects, keyed by parent pointer
    /// (e.g. `"/mcpServers/archive"` -> `["custom_flag"]`).
    pub stripped_keys: BTreeMap<String, Vec<String>>,
}

/// Parse `raw_bytes` according to `rule.format`, project ONLY `rule.portable` pointers,
/// substitute secret values at `rule.secret` pointers (plus any remaining suspected credentials)
/// with `${secret:<handle>}`, and serialize back to `rule.format`.
pub fn filter_structured_file(
    rule: &FieldRule,
    raw_bytes: &[u8],
    ledger: &mut SecretLedger,
) -> Result<FilteredFile> {
    filter_structured_file_inner(rule, raw_bytes, ledger, Capture::Read)
}

const BARE_NAMES: [&str; 3] = ["env_vars", "env_http_headers", "bearer_token_env_var"];
const REFERENCES: [&str; 3] = ["env", "headers", "http_headers"];

pub(super) fn variable_field(key: &str) -> bool {
    BARE_NAMES.contains(&key) || REFERENCES.contains(&key)
}

/// Compare only projected fields. A pasted token in a variable slot may
/// have been masked by the final sweep. It counts as an edit, but only
/// its digest may leave this function. Keep actual credentials masked.
pub(crate) fn for_comparison(
    rule: &FieldRule,
    raw: &[u8],
    pointer: &str,
) -> Result<(String, Option<String>)> {
    let mut ledger = SecretLedger::new();
    let file = filter_structured_file_inner(rule, raw, &mut ledger, Capture::Known)?;
    let extract = |bytes: &[u8]| {
        let missing = || Code::PlanChanged.err("connection changed while comparing");
        let text = std::str::from_utf8(bytes).map_err(|_| missing())?;
        structured::extract(rule.format, text, pointer)?.ok_or_else(missing)
    };
    let mut current = extract(&file.bytes)?;
    let mut private = false;
    if !ledger.records().is_empty() {
        let original = extract(raw)?;
        for record in ledger.records() {
            let Some(at) = record
                .pointer
                .strip_prefix(pointer)
                .filter(|s| s.starts_with('/'))
            else {
                continue;
            };
            let Some(input) = original.pointer(at) else {
                continue;
            };
            let field = at[1..].split('/').next().unwrap_or_default();
            if BARE_NAMES.contains(&field)
                || (REFERENCES.contains(&field) && input.as_str().is_some_and(is_symbolic_ref))
            {
                if let Some(slot) = current.pointer_mut(at) {
                    slot.clone_from(input);
                    private = true;
                }
            }
        }
    }
    Ok((
        structured::canonical_digest(&current)?,
        (!private).then(|| current.to_string()),
    ))
}

/// Like [`filter_structured_file`], additionally capturing unrecognized headers, environment
/// variables, URL query parameters, and command-line arguments as `uncertain` handles so import
/// asks the person before storing any value in plain text.
pub fn filter_structured_file_with_uncertain(
    rule: &FieldRule,
    raw_bytes: &[u8],
    ledger: &mut SecretLedger,
    home: &Path,
) -> Result<FilteredFile> {
    filter_structured_file_inner(rule, raw_bytes, ledger, Capture::Import(home))
}

#[derive(Clone, Copy, PartialEq)]
enum Capture<'a> {
    Known,
    Read,
    Import(&'a Path),
}

fn filter_structured_file_inner(
    rule: &FieldRule,
    raw_bytes: &[u8],
    ledger: &mut SecretLedger,
    capture: Capture<'_>,
) -> Result<FilteredFile> {
    let text = std::str::from_utf8(raw_bytes)
        .map_err(|_| Code::Blocked.err("structured native file is not UTF-8 text"))?;
    let doc = structured::parse_document(rule.format, Some(text))?;

    let portable_patterns: Vec<Vec<String>> = rule
        .portable
        .iter()
        .map(|p| structured::parse_pointer(p))
        .collect::<Result<Vec<_>>>()?;
    let secret_patterns: Vec<Vec<String>> = rule
        .secret
        .iter()
        .map(|p| structured::parse_pointer(p))
        .collect::<Result<Vec<_>>>()?;

    let mut stripped_keys: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut projected = Value::Object(Map::new());
    project_value(
        &doc,
        &[],
        &portable_patterns,
        &mut projected,
        &mut stripped_keys,
    );

    if capture != Capture::Known {
        intake::screen_variables(
            &mut projected,
            &mut stripped_keys,
            matches!(capture, Capture::Import(_)),
        );
    }
    let first = ledger.records.len();
    substitute_by_patterns(
        &mut projected,
        &[],
        &secret_patterns,
        &rule.path,
        ledger,
        capture,
    );

    // Defense-in-depth sweep: no suspected credential may survive anywhere in the filtered output.
    sweep_suspected(&mut projected, &[], &rule.path, ledger);

    if matches!(capture, Capture::Import(_)) {
        // A native URL or DATABASE_URL may also have been captured whole.
        for r in &ledger.records[first..] {
            if r.uncertain || r.pointer.contains("/args/") {
                continue;
            }
            let Some(raw) = ledger
                .raw
                .get(&r.handle.0)
                .and_then(|s| std::str::from_utf8(s.as_bytes()).ok())
            else {
                continue;
            };
            arguments::url_values(raw, &mut |s| {
                ledger
                    .fragments
                    .entry(r.handle.0.clone())
                    .or_default()
                    .push(SecretBytes(s.as_bytes().to_vec()));
            });
        }
        ledger.screen_servers(&mut projected, &rule.path);
    }
    let bytes = structured::serialize_document(rule.format, &projected)?;
    let leak = match capture {
        Capture::Import(_) => ledger.in_values(&projected),
        _ => ledger.leaks_into(&bytes),
    };
    if redact::suspect(&bytes).is_some() || leak {
        return Err(
            Code::Blocked.err("配置文件中仍有无法定位的疑似密钥，请先移除明文密钥或跳过这个来源。")
        );
    }

    Ok(FilteredFile {
        bytes,
        stripped_keys,
    })
}

/// Pattern matching for JSON pointer segments with `*` wildcard.
fn matches_exact(pattern: &[String], path: &[String]) -> bool {
    pattern.len() == path.len()
        && pattern
            .iter()
            .zip(path)
            .all(|(p, seg)| p == "*" || p == seg)
}

/// True when `path` is a strict prefix of `pattern` (we need to descend into `path`).
fn is_prefix_of(path: &[String], pattern: &[String]) -> bool {
    path.len() < pattern.len()
        && pattern
            .iter()
            .zip(path)
            .all(|(p, seg)| p == "*" || p == seg)
}

/// True when `pattern` is a prefix of `path` (the whole subtree at `pattern` is portable).
fn pattern_covers(pattern: &[String], path: &[String]) -> bool {
    pattern.len() <= path.len()
        && pattern
            .iter()
            .zip(path)
            .all(|(p, seg)| p == "*" || p == seg)
}

fn project_value(
    node: &Value,
    path: &[String],
    patterns: &[Vec<String>],
    out_root: &mut Value,
    stripped: &mut BTreeMap<String, Vec<String>>,
) {
    if !path.is_empty() && patterns.iter().any(|pat| matches_exact(pat, path)) {
        insert_path(out_root, path, node.clone());
        return;
    }
    let Some(obj) = node.as_object() else {
        return;
    };
    let mut kept_any = false;
    let mut skipped_here = Vec::new();
    for (k, v) in obj {
        let mut child = path.to_vec();
        child.push(k.clone());
        let allowed = patterns
            .iter()
            .any(|pat| matches_exact(pat, &child) || is_prefix_of(&child, pat));
        if allowed {
            kept_any = true;
            project_value(v, &child, patterns, out_root, stripped);
        } else {
            skipped_here.push(k.clone());
        }
    }
    // Only record stripped keys for matched sub-objects (depth >= 2, e.g. `/mcpServers/archive`),
    // never top-level unrelated app keys like `oauthAccount` or `projects`.
    if kept_any && path.len() >= 2 && !skipped_here.is_empty() {
        let ptr = structured::encode_pointer(path.iter().map(String::as_str));
        stripped.insert(ptr, skipped_here);
    }
}

fn insert_path(root: &mut Value, segments: &[String], value: Value) {
    let mut cur = root;
    for seg in &segments[..segments.len() - 1] {
        let obj = cur.as_object_mut().expect("root is object");
        cur = obj
            .entry(seg.clone())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    let leaf = segments.last().expect("non-empty path");
    if let Some(obj) = cur.as_object_mut() {
        obj.insert(leaf.clone(), value);
    }
}

/// True when `s` is already an opaque symbolic reference (`${secret:...}`, `${env:...}`,
/// `${var:...}`, `${VAR}`), not a raw secret literal.
pub fn is_symbolic_ref(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return true;
    }
    // Strip common auth scheme prefixes before checking symbolic ref.
    let body = &trimmed[crate::format_v1::credential_prefix(trimmed).len()..];
    is_single_ref(body)
}

fn is_single_ref(s: &str) -> bool {
    let Some(inner) = s.strip_prefix("${").and_then(|r| r.strip_suffix('}')) else {
        return false;
    };
    if inner.is_empty() || inner.contains('}') {
        return false;
    }
    if let Some(rest) = inner
        .strip_prefix("secret:")
        .or_else(|| inner.strip_prefix("env:"))
        .or_else(|| inner.strip_prefix("var:"))
    {
        return !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    }
    inner
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn sensitive_value(key: &str, value: &str) -> bool {
    is_sensitive_key_name(key) && !crate::format_v1::setting_literal(value)
}

fn is_sensitive_key_name(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "authorization",
        "token",
        "key",
        "secret",
        "password",
        "passwd",
        "pass",
        "auth",
        "credential",
        "cookie",
        "private",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

/// Short, fixed allowlist of HTTP header names that carry non-secret transport metadata.
const HARMLESS_HEADERS: &[&str] = &[
    "accept",
    "accept-encoding",
    "accept-language",
    "content-type",
    "user-agent",
];

/// Short, fixed allowlist of environment variable names that carry non-secret runtime settings.
const HARMLESS_ENV: &[&str] = &[
    "lang",
    "lc_all",
    "log_level",
    "no_color",
    "node_env",
    "rust_log",
    "tz",
];

/// Short, fixed allowlist of URL query parameter names that carry non-secret presentation options.
const HARMLESS_QUERY_PARAMS: &[&str] = &["format", "lang", "version"];

fn is_harmless_header(key: &str) -> bool {
    HARMLESS_HEADERS.iter().any(|h| key.eq_ignore_ascii_case(h))
}

fn is_harmless_env(key: &str) -> bool {
    HARMLESS_ENV.iter().any(|e| key.eq_ignore_ascii_case(e))
}

fn is_harmless_query_param(key: &str, value: &str) -> bool {
    // Only exempt conventional locale tags (zh, zh_CN, en-US, zh-Hant-TW).
    // The same key can also be a credential destination.
    if key.eq_ignore_ascii_case("locale") {
        let mut parts = value.split(['-', '_']);
        let language = parts.next().unwrap_or_default();
        return matches!(language.len(), 2 | 3)
            && language.bytes().all(|b| b.is_ascii_alphabetic())
            && parts
                .all(|p| matches!(p.len(), 2 | 4) && p.bytes().all(|b| b.is_ascii_alphabetic()));
    }
    HARMLESS_QUERY_PARAMS
        .iter()
        .any(|q| key.eq_ignore_ascii_case(q))
}

fn substitute_by_patterns(
    node: &mut Value,
    path: &[String],
    patterns: &[Vec<String>],
    file_path: &Path,
    ledger: &mut SecretLedger,
    capture: Capture<'_>,
) {
    // Only batch discovery asks about command lines and non-query URL components.
    if let Capture::Import(home) = capture {
        if path.len() == 3 {
            let ptr = structured::encode_pointer(path.iter().map(String::as_str));
            if intake::capture(&path[2], node, &ptr, file_path, ledger, home) {
                return;
            }
        }
        // Native interpolation and library references can have the same
        // spelling. Preserve the original before an adapter normalizes it.
        if let Value::String(s) = node {
            if literal_ref(s) {
                let ptr = structured::encode_pointer(path.iter().map(String::as_str));
                let handle = if intake::suspect(s) {
                    ledger.issue(file_path, &ptr, "", s)
                } else {
                    ledger.issue_uncertain(file_path, &ptr, "", s)
                };
                *s = format!("${{secret:{}}}", handle.0);
                return;
            }
        }
    }
    let matched = !path.is_empty()
        && patterns
            .iter()
            .any(|pat| matches_exact(pat, path) || pattern_covers(pat, path));

    if matched {
        let key_name = path.last().map(String::as_str).unwrap_or("");
        let ptr = structured::encode_pointer(path.iter().map(String::as_str));
        if let Value::String(s) = node {
            let parent_name = if path.len() >= 2 {
                path[path.len() - 2].as_str()
            } else {
                ""
            };
            if key_name == "url" && (!matches!(capture, Capture::Import(_)) || path.len() == 3) {
                *s = sanitize_url_string_inner(
                    s,
                    file_path,
                    &ptr,
                    ledger,
                    capture != Capture::Known,
                );
                return;
            }
            let is_header = parent_name.eq_ignore_ascii_case("headers")
                || parent_name.eq_ignore_ascii_case("http_headers");
            let is_env = parent_name.eq_ignore_ascii_case("env");
            let sensitive_container = is_header || is_env;
            let harmless_env = match capture {
                Capture::Import(home) if s.contains(home.to_string_lossy().as_ref()) => {
                    home::single_path(s, home)
                }
                _ => is_harmless_env(key_name),
            };
            if is_symbolic_ref(s) {
                return;
            }
            if !sensitive_container
                || sensitive_value(key_name, s)
                || redact::suspect(s.as_bytes()).is_some()
                || (matches!(capture, Capture::Import(_)) && intake::suspect(s))
            {
                *s = substitute_string_value(s, file_path, &ptr, key_name, ledger);
            } else if capture != Capture::Known
                && !((is_header && is_harmless_header(key_name)) || (is_env && harmless_env))
            {
                let handle = ledger.issue_uncertain(file_path, &ptr, key_name, s);
                *s = format!("${{secret:{}}}", handle.0);
            }
            return;
        }
    }

    match node {
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                let mut child = path.to_vec();
                child.push(k.clone());
                substitute_by_patterns(v, &child, patterns, file_path, ledger, capture);
            }
        }
        Value::Array(items) => {
            for (idx, item) in items.iter_mut().enumerate() {
                let mut child = path.to_vec();
                child.push(idx.to_string());
                substitute_by_patterns(item, &child, patterns, file_path, ledger, capture);
            }
        }
        _ => {}
    }
}

/// Replace a raw credential string with `${secret:<handle>}`, keeping auth scheme prefixes such
/// as `Bearer ` intact so transport formatting stays recognizable.
pub fn substitute_string_value(
    value: &str,
    file_path: &Path,
    pointer: &str,
    key_hint: &str,
    ledger: &mut SecretLedger,
) -> String {
    let scheme = crate::format_v1::credential_prefix(value);
    if !scheme.is_empty() {
        let secret_part = &value[scheme.len()..];
        if !secret_part.is_empty() && !is_single_ref(secret_part) {
            let handle = ledger.issue(file_path, pointer, key_hint, secret_part);
            return format!("{scheme}${{secret:{}}}", handle.0);
        }
        return value.to_string();
    }
    let handle = ledger.issue(file_path, pointer, key_hint, value);
    format!("${{secret:{}}}", handle.0)
}

/// Sanitize a URL string: strip embedded userinfo credentials and replace values of sensitive
/// query parameters (`token`, `key`, `secret`, `password`, `auth`) with `${secret:<handle>}`.
/// Preserves non-sensitive query parameters (e.g. `locale=zh`).
pub fn sanitize_url_string(
    raw: &str,
    file_path: &Path,
    pointer: &str,
    ledger: &mut SecretLedger,
) -> String {
    sanitize_url_string_inner(raw, file_path, pointer, ledger, false)
}

fn sanitize_url_string_inner(
    raw: &str,
    file_path: &Path,
    pointer: &str,
    ledger: &mut SecretLedger,
    capture_uncertain: bool,
) -> String {
    let Ok(parsed) = url::Url::parse(raw) else {
        if redact::suspect(raw.as_bytes()).is_some() && !is_symbolic_ref(raw) {
            return substitute_string_value(raw, file_path, pointer, "url", ledger);
        }
        return raw.to_string();
    };

    let mut changed = false;
    let mut rebuilt = parsed.clone();

    if let Some(pass) = parsed.password() {
        let _ = ledger.issue(file_path, pointer, "url_password", pass);
        let _ = rebuilt.set_password(None);
        changed = true;
    }
    if !parsed.username().is_empty() {
        let _ = ledger.issue(file_path, pointer, "url_username", parsed.username());
        let _ = rebuilt.set_username("");
        changed = true;
    }

    let pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let mut new_pairs: Vec<(String, String)> = Vec::with_capacity(pairs.len());
    for (k, v) in pairs {
        if is_symbolic_ref(&v) {
            new_pairs.push((k, v));
        } else if sensitive_value(&k, &v) || redact::suspect(v.as_bytes()).is_some() {
            let q_ptr = format!("{pointer}?{k}");
            let handle = ledger.issue(file_path, &q_ptr, &k, &v);
            new_pairs.push((k, format!("${{secret:{}}}", handle.0)));
            changed = true;
        } else if capture_uncertain && !is_harmless_query_param(&k, &v) {
            let q_ptr = format!("{pointer}?{k}");
            let handle = ledger.issue_uncertain(file_path, &q_ptr, &k, &v);
            new_pairs.push((k, format!("${{secret:{}}}", handle.0)));
            changed = true;
        } else {
            new_pairs.push((k, v));
        }
    }

    if !changed {
        return raw.to_string();
    }

    rebuilt.set_query(None);
    let mut base = rebuilt.to_string();
    if !new_pairs.is_empty() {
        let query_str: Vec<String> = new_pairs
            .into_iter()
            .map(|(k, v)| {
                if v.starts_with("${secret:") && v.ends_with('}') {
                    format!("{k}={v}")
                } else {
                    let encoded: String = url::form_urlencoded::Serializer::new(String::new())
                        .append_pair(&k, &v)
                        .finish();
                    encoded
                }
            })
            .collect();
        base.push('?');
        base.push_str(&query_str.join("&"));
    }
    base
}

/// Defense-in-depth recursive sweep replacing any remaining `redact::suspect` matches with
/// `${secret:<handle>}`.
pub fn sweep_suspected(
    node: &mut Value,
    path: &[String],
    file_path: &Path,
    ledger: &mut SecretLedger,
) {
    match node {
        Value::String(s) => {
            let matches = redact::suspects(s.as_bytes());
            if matches.is_empty() {
                return;
            }
            let ptr = structured::encode_pointer(path.iter().map(String::as_str));
            let key_hint = path.last().map(String::as_str).unwrap_or("value");
            let mut out = String::with_capacity(s.len());
            let mut last = 0;
            for m in matches {
                out.push_str(&s[last..m.start]);
                let raw_secret = &s[m.start..m.end];
                let handle = ledger.issue(file_path, &ptr, key_hint, raw_secret);
                out.push_str(&format!("${{secret:{}}}", handle.0));
                last = m.end;
            }
            out.push_str(&s[last..]);
            *s = out;
        }
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                let mut child = path.to_vec();
                child.push(k.clone());
                sweep_suspected(v, &child, file_path, ledger);
            }
        }
        Value::Array(items) => {
            for (idx, item) in items.iter_mut().enumerate() {
                let mut child = path.to_vec();
                child.push(idx.to_string());
                sweep_suspected(item, &child, file_path, ledger);
            }
        }
        _ => {}
    }
}

/// Sanitize a `ResolvedMcp`'s `fields` JSON object before handing it to `Adapter::render`:
/// - Drops any top-level key not in the portable MCP field set (`transport`, `url`, `headers`,
///   `command`, `args`, `env`, `cwd`, `x`)
/// - Validates and filters `x` against `allowed_x_keys`
/// - Replaces any raw credential values in `url`, `headers`, `env`, or anywhere else with
///   `${secret:<handle>}`.
pub fn sanitize_mcp_fields(
    mcp_id: &str,
    fields: &Value,
    allowed_x_keys: &BTreeSet<String>,
    ledger: &mut SecretLedger,
) -> Result<Value> {
    let Some(obj) = fields.as_object() else {
        return Err(Code::InvalidParams.err("MCP fields must be a JSON object"));
    };
    const PORTABLE_MCP_TOP: &[&str] = &[
        "transport",
        "url",
        "headers",
        "command",
        "args",
        "env",
        "cwd",
        "x",
    ];
    let virtual_path = PathBuf::from(format!("mcp/{mcp_id}.toml"));
    let mut out = Map::new();
    for (k, v) in obj {
        if !PORTABLE_MCP_TOP.contains(&k.as_str()) {
            continue;
        }
        if k == "x" {
            if let Some(x_obj) = v.as_object() {
                let mut kept_x = Map::new();
                for (xk, xv) in x_obj {
                    if allowed_x_keys.contains(xk) {
                        kept_x.insert(xk.clone(), xv.clone());
                    }
                }
                if !kept_x.is_empty() {
                    out.insert("x".into(), Value::Object(kept_x));
                }
            }
            continue;
        }
        out.insert(k.clone(), v.clone());
    }

    let mut sanitized = Value::Object(out);
    // Apply secret substitution to url, headers/*, env/* and a full defense-in-depth sweep.
    // Connections already stored in the library may carry user-approved plaintext headers/env/args,
    // so only recognized secrets are substituted on render (`Capture::Known`).
    let patterns = vec![
        vec!["url".to_string()],
        vec!["headers".to_string(), "*".to_string()],
        vec!["env".to_string(), "*".to_string()],
    ];
    substitute_by_patterns(
        &mut sanitized,
        &[],
        &patterns,
        &virtual_path,
        ledger,
        Capture::Known,
    );
    sweep_suspected(&mut sanitized, &[], &virtual_path, ledger);
    Ok(sanitized)
}
