//! B3 · structured partial transforms for JSON, TOML and YAML (`StructKey`).
//!
//! Partial merge logic for TOML (`toml_edit`) and YAML (top-level block splice with
//! round-trip verification) is extracted from `crates/continuo-core/src/adapters/mcp.rs @ fb30d4a`.
//!
//! Rules:
//! - Pointers use RFC 6901 JSON Pointer syntax (`/segment/segment`) across all three formats.
//!   The empty pointer `""` is rejected: `StructKey` always targets a key inside a root object.
//! - `value = Some(Value::Null)` is rejected (`invalid_params`, review item 16): `Option<Value>`
//!   cannot distinguish `Some(null)` from `None` across JSON round-trips, and TOML has no null.
//!   Use `None` to remove a key.
//! - Keys outside the pointer (unknown fields, sibling servers, comments in TOML, unrelated
//!   top-level YAML sections) stay unchanged.
//! - Malformed input files return `blocked` without quoting file contents.
use crate::{
    v2::contract::{error::Code, sha256_hex, StructFormat},
    Result,
};
use serde::Serialize;
use serde_json::{json, Map, Value};
use toml_edit::{Item, Table, TableLike};

fn malformed(format: StructFormat) -> crate::Error {
    let name = match format {
        StructFormat::Json => "JSON",
        StructFormat::Toml => "TOML",
        StructFormat::Yaml => "YAML",
    };
    Code::Blocked.err(format!(
        "native {name} configuration is malformed or has a non-object section; original file retained"
    ))
}

/// Parse an RFC 6901 JSON pointer into unescaped path segments.
/// Must start with `/` and contain at least one segment.
pub fn parse_pointer(pointer: &str) -> Result<Vec<String>> {
    if pointer.is_empty() || !pointer.starts_with('/') {
        return Err(
            Code::InvalidParams.err("structured key pointer must start with '/' and name a key")
        );
    }
    let mut segments = Vec::new();
    for raw in pointer[1..].split('/') {
        let mut decoded = String::with_capacity(raw.len());
        let mut chars = raw.chars();
        while let Some(c) = chars.next() {
            if c == '~' {
                match chars.next() {
                    Some('0') => decoded.push('~'),
                    Some('1') => decoded.push('/'),
                    _ => {
                        return Err(Code::InvalidParams
                            .err("structured key pointer contains an invalid '~' escape"));
                    }
                }
            } else {
                decoded.push(c);
            }
        }
        segments.push(decoded);
    }
    Ok(segments)
}

/// Encode path segments as an RFC 6901 JSON pointer.
pub fn encode_pointer<'a>(segments: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for seg in segments {
        out.push('/');
        for c in seg.chars() {
            match c {
                '~' => out.push_str("~0"),
                '/' => out.push_str("~1"),
                other => out.push(other),
            }
        }
    }
    out
}

/// Canonicalize a JSON value recursively (sorted object keys) for deterministic digests.
pub fn canonical_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted: Vec<(&String, &Value)> = map.iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(b.0));
            let mut out = Map::new();
            for (k, v) in sorted {
                out.insert(k.clone(), canonical_value(v));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical_value).collect()),
        other => other.clone(),
    }
}

/// Deterministic SHA-256 hex digest of a canonical JSON value (rule of `Fragment::sha256` for
/// `StructKey`).
pub fn canonical_digest(value: &Value) -> Result<String> {
    let canonical = canonical_value(value);
    let bytes = serde_json::to_vec(&canonical)
        .map_err(|_| Code::InvalidParams.err("structured value cannot be serialized as JSON"))?;
    Ok(sha256_hex(&bytes))
}

/// Parse a structured native document into a JSON `Value`, verifying the root is an object.
/// `None` or blank input yields `{}`.
pub fn parse_document(format: StructFormat, text: Option<&str>) -> Result<Value> {
    let Some(text) = text.filter(|s| !s.trim().is_empty()) else {
        return Ok(json!({}));
    };
    let value: Value = match format {
        StructFormat::Json => serde_json::from_str(text).map_err(|_| malformed(format))?,
        StructFormat::Toml => {
            let raw: toml::Value = toml::from_str(text).map_err(|_| malformed(format))?;
            serde_json::to_value(raw).map_err(|_| malformed(format))?
        }
        StructFormat::Yaml => serde_yaml::from_str(text).map_err(|_| malformed(format))?,
    };
    if !value.is_object() {
        return Err(malformed(format));
    }
    Ok(value)
}

/// Read the value at `pointer` inside `doc`. Returns `Ok(None)` if any segment is missing.
pub fn get_pointer<'a>(doc: &'a Value, pointer: &str) -> Result<Option<&'a Value>> {
    Ok(get_segments(doc, &parse_pointer(pointer)?))
}

fn get_segments<'a>(doc: &'a Value, segments: &[String]) -> Option<&'a Value> {
    segments
        .iter()
        .try_fold(doc, |item, key| item.as_object()?.get(key))
}

/// Read the value at `pointer` directly from a structured text document.
pub fn extract(format: StructFormat, text: &str, pointer: &str) -> Result<Option<Value>> {
    let doc = parse_document(format, Some(text))?;
    Ok(get_pointer(&doc, pointer)?.cloned())
}

/// Set `pointer` to `value` inside an object JSON document, creating intermediate objects.
/// Fails with `blocked` if an intermediate segment exists and is not an object.
pub fn set_pointer(doc: &mut Value, pointer: &str, value: Value) -> Result<()> {
    if value.is_null() {
        return Err(Code::InvalidParams
            .err("structured key value cannot be null; use None to remove a key"));
    }
    let segments = parse_pointer(pointer)?;
    set_segments(doc, &segments, value)
}

fn set_segments(doc: &mut Value, segments: &[String], value: Value) -> Result<()> {
    let mut cur = doc;
    for seg in &segments[..segments.len() - 1] {
        let obj = cur
            .as_object_mut()
            .ok_or_else(|| Code::Blocked.err("structured key parent is not an object"))?;
        let entry = obj.entry(seg.clone()).or_insert_with(|| json!({}));
        if !entry.is_object() {
            return Err(Code::Blocked.err("structured key parent is not an object"));
        }
        cur = entry;
    }
    let leaf = segments.last().expect("parse_pointer is non-empty");
    let obj = cur
        .as_object_mut()
        .ok_or_else(|| Code::Blocked.err("structured key parent is not an object"))?;
    obj.insert(leaf.clone(), value);
    Ok(())
}

/// Remove `pointer` from an object JSON document. Returns `true` if a key was removed.
pub fn remove_pointer(doc: &mut Value, pointer: &str) -> Result<bool> {
    let segments = parse_pointer(pointer)?;
    let mut cur = doc;
    for seg in &segments[..segments.len() - 1] {
        let Some(obj) = cur.as_object_mut() else {
            return Ok(false);
        };
        let Some(next) = obj.get_mut(seg) else {
            return Ok(false);
        };
        cur = next;
    }
    let leaf = segments.last().expect("parse_pointer is non-empty");
    Ok(cur.as_object_mut().and_then(|o| o.remove(leaf)).is_some())
}

/// Validate that a value contains no JSON `null` anywhere when writing TOML (TOML has no null).
fn check_no_null(value: &Value) -> Result<()> {
    match value {
        Value::Null => Err(Code::InvalidParams.err("TOML structured values cannot contain null")),
        Value::Array(items) => {
            for item in items {
                check_no_null(item)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for v in map.values() {
                check_no_null(v)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Apply one `StructKey` mutation to `current` text, returning the updated text.
/// Returns `Ok(None)` when `current` is `None` and `value` is `None` (no file should be created).
pub fn apply(
    format: StructFormat,
    current: Option<&str>,
    pointer: &str,
    value: Option<&Value>,
) -> Result<Option<String>> {
    let segments = parse_pointer(pointer)?;
    if let Some(v) = value {
        if v.is_null() {
            return Err(Code::InvalidParams
                .err("structured key value cannot be null; use None to remove a key"));
        }
        if format == StructFormat::Toml {
            check_no_null(v)?;
        }
    }
    let mut doc = parse_document(format, current)?;
    let previous = get_segments(&doc, &segments);
    // A semantic no-op must not normalize whitespace, comments or line endings.
    // This includes deleting a missing key (even in a missing file).
    if previous == value {
        return Ok(current.map(str::to_owned));
    }
    if format == StructFormat::Toml {
        return apply_toml(current.unwrap_or(""), &segments, previous, value).map(Some);
    }
    if let Some(v) = value {
        set_segments(&mut doc, &segments, v.clone())?;
    } else {
        remove_pointer(&mut doc, pointer)?;
    }
    if format == StructFormat::Yaml {
        return apply_yaml(current, &segments, &doc).map(Some);
    }
    let out = serde_json::to_string_pretty(&doc).map_err(|_| malformed(format))? + "\n";
    Ok(Some(out))
}

fn toml_value(value: &Value) -> Result<toml_edit::Value> {
    value
        .serialize(toml_edit::ser::ValueSerializer::new())
        .map_err(|_| Code::InvalidParams.err("value cannot be represented in TOML"))
}

/// Update existing nodes in place. Reinserting a key resets its formatting, and
/// importing a parsed table from a second document imports its positions too.
fn set_toml_key(
    parent: &mut dyn TableLike,
    key: &str,
    previous: Option<&Value>,
    desired: &Value,
) -> Result<()> {
    if previous == Some(desired) {
        return Ok(());
    }
    if let Some(item) = parent.get_mut(key) {
        if let (Some(table), Some(Value::Object(old)), Value::Object(new)) =
            (item.as_table_like_mut(), previous, desired)
        {
            for name in old.keys().filter(|name| !new.contains_key(*name)) {
                table.remove(name);
            }
            for (name, child) in new {
                set_toml_key(table, name, old.get(name), child)?;
            }
            // Without a header an empty, formerly implicit parent would disappear.
            if new.is_empty() {
                if let Some(table) = item.as_table_mut() {
                    table.set_implicit(false);
                    table.set_dotted(false);
                }
            }
            return Ok(());
        }
        if let (Some(array), Some(Value::Array(old)), Value::Array(new)) =
            (item.as_array_mut(), previous, desired)
        {
            for index in (new.len()..array.len()).rev() {
                array.remove(index);
            }
            for (index, child) in new.iter().enumerate() {
                if index >= array.len() {
                    array.push(toml_value(child)?);
                } else if old.get(index) != Some(child) {
                    array.replace(index, toml_value(child)?);
                }
            }
            return Ok(());
        }
        if let Some(current) = item.as_value_mut() {
            let mut next = toml_value(desired)?;
            *next.decor_mut() = current.decor().clone();
            *current = next;
            return Ok(());
        }
    }

    let replacement = if let Value::Object(fields) = desired {
        let mut table = Table::new();
        // Append new sections together, after all existing, possibly interleaved tables.
        table.set_position(Some(isize::MAX));
        for (name, child) in fields {
            set_toml_key(&mut table, name, None, child)?;
        }
        Item::Table(table)
    } else {
        Item::Value(toml_value(desired)?)
    };
    parent.insert(key, replacement);
    Ok(())
}

/// Format-preserving TOML partial update using `toml_edit`.
/// Extracted from `crates/continuo-core/src/adapters/mcp.rs @ fb30d4a`.
fn apply_toml(
    raw: &str,
    segments: &[String],
    previous: Option<&Value>,
    value: Option<&Value>,
) -> Result<String> {
    let mut doc: toml_edit::DocumentMut = raw.parse().map_err(|_| malformed(StructFormat::Toml))?;
    let (leaf, parents) = segments.split_last().expect("non-empty segments");
    let mut table: &mut dyn TableLike = doc.as_table_mut();
    for seg in parents {
        if !table.contains_key(seg) {
            let mut t = Table::new();
            t.set_implicit(true);
            table.insert(seg, Item::Table(t));
        }
        table = table
            .get_mut(seg)
            .and_then(Item::as_table_like_mut)
            .ok_or_else(|| malformed(StructFormat::Toml))?;
    }
    if let Some(v) = value {
        set_toml_key(table, leaf, previous, v)?;
    } else {
        table.remove(leaf);
    }
    let mut out = doc.to_string();
    if !raw.is_empty() && !raw.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    if raw.contains("\r\n") {
        out = out.replace('\n', "\r\n");
    }
    Ok(out)
}

/// Format-preserving YAML partial update: keeps unrelated top-level blocks byte-for-byte,
/// rewriting only the affected top-level key block and verifying round-trip equality.
/// Extracted from `crates/continuo-core/src/adapters/mcp.rs @ fb30d4a`.
fn apply_yaml(current: Option<&str>, segments: &[String], expected: &Value) -> Result<String> {
    let top_key = segments[0].as_str();
    let original = current.unwrap_or("");
    let top_value = expected.get(top_key);

    if original.trim().is_empty() || original.trim() == "{}" {
        return match top_value {
            Some(v) => serde_yaml::to_string(&json!({ top_key: v }))
                .map_err(|_| malformed(StructFormat::Yaml)),
            None => Ok("{}\n".to_string()),
        };
    }

    let fragment = match top_value {
        Some(v) => serde_yaml::to_string(&json!({ top_key: v }))
            .map_err(|_| malformed(StructFormat::Yaml))?,
        None => String::new(),
    };

    let lines: Vec<&str> = original.split_inclusive('\n').collect();
    let plain_prefix = format!("{top_key}:");
    let dq_prefix = format!("\"{top_key}\":");
    let sq_prefix = format!("'{top_key}':");
    let start = lines.iter().position(|l| {
        l.starts_with(&plain_prefix) || l.starts_with(&dq_prefix) || l.starts_with(&sq_prefix)
    });

    let result = if let Some(start) = start {
        let end = ((start + 1)..lines.len())
            .find(|i| {
                let l = lines[*i];
                !l.starts_with([' ', '\t', '#', '\n', '\r']) && !l.trim().is_empty()
            })
            .unwrap_or(lines.len());
        // Trailing comments and whitespace introduce the following section. In a
        // block mapping edit just the selected child, keeping hand-written siblings.
        let end = yaml_content_end(&lines, start, end);
        let block = &lines[start..end];
        let replacement = if segments.len() == 2 {
            yaml_child(block, &segments[1], top_value)?
                .unwrap_or_else(|| yaml_keep_comments(block, &fragment))
        } else {
            yaml_keep_comments(block, &fragment)
        };
        lines[..start].concat() + &replacement + &lines[end..].concat()
    } else if fragment.is_empty() {
        original.to_string()
    } else {
        let mut base = original.to_string();
        if !base.ends_with('\n') {
            base.push('\n');
        }
        base + &fragment
    };

    if &parse_document(StructFormat::Yaml, Some(&result))? != expected {
        return Err(malformed(StructFormat::Yaml));
    }
    Ok(result)
}

fn yaml_content_end(lines: &[&str], start: usize, mut end: usize) -> usize {
    while end > start + 1 && yaml_trivia(lines[end - 1]) {
        end -= 1;
    }
    end
}

fn yaml_trivia(line: &str) -> bool {
    line.trim().is_empty() || line.trim_start().starts_with('#')
}

// Keep comments from the managed member as separate lines. A # inside a
// quoted scalar does not end a complete YAML value, so leave it in the scalar.
fn yaml_keep_comments(old: &[&str], replacement: &str) -> String {
    let mut out = String::new();
    for line in old {
        if line.trim_start().starts_with('#') {
            out.push_str(line);
        } else if let Some((pos, _)) = line.match_indices('#').find(|(pos, _)| {
            let prefix = &line[..*pos];
            prefix.ends_with(char::is_whitespace)
                && serde_yaml::from_str::<Value>(prefix.trim()).is_ok()
        }) {
            out.push_str(&line[..line.len() - line.trim_start().len()]);
            out.push_str(&line[pos..]);
        }
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out + replacement
}

// Return None for inline/flow mappings, where the whole table must be re-encoded.
// apply_yaml checks the semantic result against the fully parsed expected document.
fn yaml_child(block: &[&str], key: &str, table: Option<&Value>) -> Result<Option<String>> {
    let Some(table) = table.and_then(Value::as_object).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    let Some(first) = block.iter().skip(1).find(|line| !yaml_trivia(line)) else {
        return Ok(None);
    };
    let pad = &first[..first.len() - first.trim_start().len()];
    let mut members = block.iter().enumerate().skip(1).filter_map(|(i, line)| {
        let text = line.strip_prefix(pad)?;
        (!yaml_trivia(text) && !text.starts_with(' ')).then_some((i, text))
    });
    let key_forms = [
        format!("{key}:"),
        format!("'{key}':"),
        format!("\"{key}\":"),
    ];
    let (start, end) = if let Some((start, _)) =
        members.find(|(_, text)| key_forms.iter().any(|prefix| text.starts_with(prefix)))
    {
        let end = members.next().map_or(block.len(), |(index, _)| index);
        (start, yaml_content_end(block, start, end))
    } else {
        (block.len(), block.len())
    };
    let mut entry = String::new();
    if let Some(value) = table.get(key) {
        let yaml = serde_yaml::to_string(&json!({key:value}))
            .map_err(|_| malformed(StructFormat::Yaml))?;
        for line in yaml.split_inclusive('\n') {
            entry.push_str(pad);
            entry.push_str(line);
        }
    }
    let mut out = block[..start].concat();
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&yaml_keep_comments(&block[start..end], &entry));
    out.push_str(&block[end..].concat());
    Ok(Some(out))
}

/// Serialize a filtered JSON object back into the requested structured format.
pub fn serialize_document(format: StructFormat, doc: &Value) -> Result<Vec<u8>> {
    if !doc.is_object() {
        return Err(malformed(format));
    }
    let text = match format {
        StructFormat::Json => {
            serde_json::to_string_pretty(doc).map_err(|_| malformed(format))? + "\n"
        }
        StructFormat::Toml => {
            check_no_null(doc)?;
            toml_edit::ser::to_string_pretty(doc).map_err(|_| malformed(format))?
        }
        StructFormat::Yaml => serde_yaml::to_string(doc).map_err(|_| malformed(format))?,
    };
    Ok(text.into_bytes())
}
