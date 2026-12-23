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
//!   top-level YAML sections) stay unchanged. JSON keeps every byte outside the member.
//! - Removing a key changes that member and the separator next to it, nothing else: siblings,
//!   comments on lines of their own, spacing and line endings stay byte for byte. The result is
//!   held against the file; where it is written so that this cannot be done, removing returns
//!   `blocked` and the person does it.
//! - Malformed input files return `blocked` without quoting file contents.
use super::json_splice;
use crate::{
    v2::contract::{error::Code, sha256_hex, StructFormat},
    Result,
};
use serde::{
    de::{IgnoredAny, MapAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use toml_edit::{Item, Table, TableLike};

/// `details.reason` of a file that has one name twice where only one may stand.
pub(super) const TWICE: &str = "duplicate_key";

/// `details.reason` of a file that is spelled in a way that hides where a member stands.
pub(super) const HIDDEN: &str = "unusual_format";

/// The way a file is written does not let go of one member alone.
fn entangled() -> crate::Error {
    Code::Blocked.err(
        "this member cannot be removed without rewriting what is around it; original file retained",
    )
}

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
    Ok(remove_segments(doc, &parse_pointer(pointer)?))
}

fn remove_segments(doc: &mut Value, segments: &[String]) -> bool {
    let Some((leaf, parents)) = segments.split_last() else {
        return false;
    };
    let mut cur = doc;
    for seg in parents {
        let Some(next) = cur.as_object_mut().and_then(|obj| obj.get_mut(seg)) else {
            return false;
        };
        cur = next;
    }
    cur.as_object_mut().and_then(|o| o.remove(leaf)).is_some()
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
    let raw = current.unwrap_or("");
    let taken = |out: String| match value.is_some() || cut_out(raw, &out) {
        true => Ok(Some(out)),
        false => Err(entangled()),
    };
    if format == StructFormat::Toml {
        return taken(apply_toml(raw, &segments, previous, value)?);
    }
    if let Some(v) = value {
        set_segments(&mut doc, &segments, v.clone())?;
    } else {
        remove_pointer(&mut doc, pointer)?;
    }
    if format == StructFormat::Yaml {
        return taken(apply_yaml(current, &segments, &doc, value.is_none())?);
    }
    if !raw.trim().is_empty() {
        return json_splice::preserve(raw, &doc, &segments).map(Some);
    }
    let out = serde_json::to_string_pretty(&doc).map_err(|_| malformed(format))? + "\n";
    Ok(Some(out))
}

/// Whether `out` is `raw` with one member taken out and nothing else changed: either it was cut
/// out in one place, or every line that is left stands in `raw` as it is, in the same order.
fn cut_out(raw: &str, out: &str) -> bool {
    let same = |(a, b): &(u8, u8)| a == b;
    let ahead = raw.bytes().zip(out.bytes()).take_while(same).count();
    let behind = raw.bytes().rev().zip(out.bytes().rev());
    if ahead + behind.take_while(same).count() >= out.len() {
        return true;
    }
    let stands = |was: &str, line: &str| {
        // The comment of a line that goes stays on a line of its own, and a table whose last
        // member goes stays empty.
        let comment = line.trim_start().starts_with('#') && was.trim_end().ends_with(line.trim());
        let emptied = line.replacen(": {}", ":", 1) == was;
        // At the end of a file without a final line break.
        let last = !line.ends_with('\n') && was.trim_end_matches(['\r', '\n']) == line;
        was == line || comment || emptied || last
    };
    let mut lines = raw.split_inclusive('\n');
    out.split_inclusive('\n')
        .all(|line| lines.any(|was| stands(was, line)))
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
    if value.is_none() {
        if let Some(out) = toml_without(raw, segments) {
            return Ok(out);
        }
    }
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
        out = line_breaks(raw, &out);
    }
    if value.is_none() && !toml_is_without(raw, &out, segments) {
        return Err(entangled());
    }
    Ok(out)
}

/// `toml_edit` writes `\n` only. Every line that was there gets its own line break back, a new
/// one gets `\r\n`.
fn line_breaks(raw: &str, out: &str) -> String {
    let bare = |line: &str| line.trim_end_matches(['\r', '\n']).to_owned();
    let was: Vec<&str> = raw.split_inclusive('\n').collect();
    let mut next = 0;
    let line = |line: &str| {
        let text = bare(line);
        let ahead = match text.is_empty() {
            // A blank line may be new; it is not one from further down.
            true => 1,
            false => was.len(),
        };
        let found = was
            .iter()
            .skip(next)
            .take(ahead)
            .position(|w| bare(w) == text);
        let end = found.map_or("\r\n", |at| {
            next += at + 1;
            &was[next - 1][text.len()..]
        });
        match (line.ends_with('\n'), end) {
            (false, _) => text,
            (true, "") => text + "\r\n",
            (true, end) => text + end,
        }
    };
    out.split_inclusive('\n').map(line).collect()
}

/// Whether `out` says what `raw` says without the member. A table that existed only through its
/// members is gone with the last one.
fn toml_is_without(raw: &str, out: &str, segments: &[String]) -> bool {
    let parse = |text: &str| parse_document(StructFormat::Toml, Some(text)).ok();
    let (Some(mut wanted), Some(mut found)) = (parse(raw), parse(out)) else {
        return false;
    };
    remove_segments(&mut wanted, segments);
    for doc in [&mut wanted, &mut found] {
        for depth in (1..segments.len()).rev() {
            let parent = &segments[..depth];
            if get_segments(doc, parent) == Some(&json!({})) {
                remove_segments(doc, parent);
            }
        }
    }
    wanted == found
}

/// `raw` without the lines that hold the keys and headers under `segments`. A comment on a line
/// of its own is the person's and stays; `toml_edit` drops the ones above a header with it.
/// `None` when the member has no lines of its own, inside an inline table.
fn toml_without(raw: &str, segments: &[String]) -> Option<String> {
    let doc = toml_edit::Document::parse(raw).ok()?;
    let (leaf, parents) = segments.split_last()?;
    let mut table = doc.as_table();
    for seg in parents {
        table = table.get(seg)?.as_table()?;
    }
    let (key, item) = table.get_key_value(leaf)?;
    let (mut headers, mut members) = (Vec::new(), Vec::new());
    toml_spans(key, item, &mut headers, &mut members)?;

    let mut ends: Vec<usize> = raw.match_indices('\n').map(|(at, _)| at + 1).collect();
    if !raw.ends_with('\n') {
        ends.push(raw.len());
    }
    let line = |at: usize| ends.partition_point(|end| *end <= at);
    let lines: Vec<&str> = raw.split_inclusive('\n').collect();
    let mut gone = std::collections::BTreeSet::new();
    for span in members {
        gone.extend(line(span.start)..=line(span.end - 1));
    }
    for at in headers {
        // With the blank lines that set it off.
        let at = line(at);
        let above = lines[..at].iter().rev().take_while(|l| l.trim().is_empty());
        gone.extend(at - above.count()..=at);
    }
    let kept = lines.iter().enumerate().filter(|(i, _)| !gone.contains(i));
    let mut out: String = kept.map(|(_, line)| *line).collect();
    if !raw.ends_with('\n') && out.ends_with('\n') {
        out.pop();
        if out.ends_with('\r') {
            out.pop();
        }
    }
    toml_is_without(raw, &out, segments).then_some(out)
}

/// Where the headers of an item start, and what its values cover.
fn toml_spans(
    key: &toml_edit::Key,
    item: &Item,
    headers: &mut Vec<usize>,
    members: &mut Vec<std::ops::Range<usize>>,
) -> Option<()> {
    let tables: Vec<&Table> = match item {
        Item::None => return Some(()),
        Item::Value(value) => {
            members.push(key.span()?.start..value.span()?.end);
            return Some(());
        }
        Item::Table(table) => vec![table],
        Item::ArrayOfTables(tables) => tables.iter().collect(),
    };
    for table in tables {
        if !table.is_implicit() && !table.is_dotted() {
            headers.push(table.span()?.start);
        }
        for (name, _) in table.iter() {
            let (key, child) = table.get_key_value(name)?;
            toml_spans(key, child, headers, members)?;
        }
    }
    Some(())
}

/// Format-preserving YAML partial update: keeps unrelated top-level blocks byte-for-byte,
/// rewriting only the affected top-level key block and verifying round-trip equality.
/// Extracted from `crates/continuo-core/src/adapters/mcp.rs @ fb30d4a`.
///
/// A member of an inline table is edited where it stands. What cannot be located is re-encoded
/// with its table for an update, and refused for a removal (`removes`).
fn apply_yaml(
    current: Option<&str>,
    segments: &[String],
    expected: &Value,
    removes: bool,
) -> Result<String> {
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

    // Which one counts would be up to the program that reads it, and the other one would stay.
    if let Some(e) = yaml_twice(original, segments) {
        return Err(e);
    }
    let exact = |text: &String| {
        parse_document(StructFormat::Yaml, Some(text)).is_ok_and(|doc| &doc == expected)
            && yaml_twice(text, segments).is_none()
    };

    let lines: Vec<&str> = original.split_inclusive('\n').collect();
    let start = lines
        .iter()
        .position(|l| yaml_name(l).as_deref() == Some(top_key));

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
        let place = |new: String| lines[..start].concat() + &new + &lines[end..].concat();
        let edited = match segments {
            [_, key] => {
                let value = top_value.and_then(|table| table.get(key));
                // An inline table may end on a line that looks like the next section.
                let inline = yaml_flow(&lines[start..].concat(), key, value)?;
                let ways = [
                    inline.map(|rest| lines[..start].concat() + &rest),
                    yaml_child(block, key, top_value)?.map(&place),
                    yaml_emptied(block, top_value).map(&place),
                ];
                let edited = ways.into_iter().flatten().find(exact);
                if edited.is_none() && removes {
                    return Err(entangled());
                }
                edited
            }
            _ => None,
        };
        edited.unwrap_or_else(|| place(yaml_keep_comments(block, &fragment)))
    } else if fragment.is_empty() {
        original.to_string()
    } else {
        let mut base = original.to_string();
        if !base.ends_with('\n') {
            base.push('\n');
        }
        base + &fragment
    };

    // Read again it has to say what was asked for, and once.
    if !exact(&result) {
        return Err(Code::Blocked
            .err(format!(
                "「{top_key}」的写法认不出来，所以没有改这个文件。打开它，把这一段改成「{top_key}:」开头的普通写法，再试一次"
            ))
            .details(json!({"reason": HIDDEN, "table": [], "key": top_key})));
    }
    Ok(result)
}

/// A YAML mapping with every name that stands in it, also one that stands there twice.
#[derive(Deserialize)]
#[serde(untagged)]
enum Written {
    Table(Names),
    Other(IgnoredAny),
}
struct Names(Vec<(String, Written)>);

impl<'de> Deserialize<'de> for Names {
    fn deserialize<D: Deserializer<'de>>(from: D) -> std::result::Result<Self, D::Error> {
        struct All;
        impl<'de> Visitor<'de> for All {
            type Value = Names;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a mapping")
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Names, A::Error> {
                let mut all = Vec::new();
                while let Some(member) = map.next_entry()? {
                    all.push(member);
                }
                Ok(Names(all))
            }
        }
        from.deserialize_map(All)
    }
}

/// Two members of one name on the way to `segments`, or anywhere in the table that holds it.
pub(super) fn yaml_twice(text: &str, segments: &[String]) -> Option<crate::Error> {
    let mut table = match serde_yaml::from_str(text).ok()? {
        Written::Table(names) => names,
        Written::Other(_) => return None,
    };
    for (n, name) in segments.iter().enumerate() {
        let mut seen = BTreeSet::new();
        for (key, _) in &table.0 {
            if !seen.insert(key) && (key == name || n + 1 == segments.len()) {
                let place = match segments[..n].last() {
                    Some(table) => format!("「{table}」里有两条「{key}」"),
                    None => format!("最外层有两个「{key}」"),
                };
                return Some(
                    Code::Blocked
                        .err(format!(
                            "{place}，不知道哪一条算数，所以没有改这个文件。打开它只留下一条，再试一次"
                        ))
                        .details(json!({"reason": TWICE, "table": segments[..n], "key": key})),
                );
            }
        }
        let below = table.0.into_iter().find(|(key, _)| key == name);
        table = match below {
            Some((_, Written::Table(names))) => names,
            _ => return None,
        };
    }
    None
}

/// The name a line of a block mapping starts with, however it is spelled. `None` for the
/// `? name` form and for what is no name.
fn yaml_name(line: &str) -> Option<String> {
    let text = format!("{}\n", line.trim_end_matches(['\r', '\n']));
    let end = flow_node(&text, 0, true)?;
    if !text[flow_trivia(&text, end)..].starts_with(':') {
        return None;
    }
    let member: Map<String, Value> = serde_yaml::from_str(&format!("{}: 0", &text[..end])).ok()?;
    member.into_iter().next().map(|(name, _)| name)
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

/// The last member of a block mapping left: its table is written empty on the line of its name,
/// and every comment stays where it is.
fn yaml_emptied(block: &[&str], table: Option<&Value>) -> Option<String> {
    if table != Some(&json!({})) {
        return None;
    }
    let (name, rest) = block.first()?.split_once(':')?;
    if !yaml_trivia(rest) {
        return None;
    }
    let kept = block[1..].iter().filter(|line| yaml_trivia(line));
    Some(format!("{name}: {{}}{rest}") + &kept.copied().collect::<String>())
}

/// Position behind white space, line breaks and comments.
fn flow_trivia(text: &str, mut at: usize) -> usize {
    let bytes = text.as_bytes();
    while let Some(b) = bytes.get(at) {
        if b.is_ascii_whitespace() {
            at += 1;
        } else if *b == b'#' && at > 0 && bytes[at - 1].is_ascii_whitespace() {
            at = text[at..].find('\n').map_or(text.len(), |n| at + n);
        } else {
            break;
        }
    }
    at
}

/// End of the quoted scalar that starts at `at`.
fn flow_quoted(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let quote = bytes[at];
    let mut i = at + 1;
    loop {
        match *bytes.get(i)? {
            b'\\' if quote == b'"' => i += 2,
            b if b == quote && quote == b'\'' && bytes.get(i + 1) == Some(&quote) => i += 2,
            b if b == quote => return Some(i + 1),
            _ => i += 1,
        }
    }
}

/// End of the node that starts at `at`: the first `,`, `}` or `]` of the table around it, or
/// (for a name) the `:` behind it. Without the white space and comments in front of that.
fn flow_node(text: &str, at: usize, name: bool) -> Option<usize> {
    let bytes = text.as_bytes();
    let (mut i, mut end, mut depth) = (at, at, 0usize);
    let mut starts = true;
    loop {
        i = flow_trivia(text, i);
        let b = *bytes.get(i)?;
        match b {
            b'"' | b'\'' if starts => {
                i = flow_quoted(text, i)?;
                end = i;
                starts = false;
                continue;
            }
            b'{' | b'[' => depth += 1,
            b',' | b'}' | b']' if depth == 0 => return Some(end),
            b'}' | b']' => depth -= 1,
            // Behind a quoted name nothing has to follow; elsewhere `a:b` is one word.
            b':' if depth == 0 && name => {
                let next = bytes.get(i + 1)?;
                if next.is_ascii_whitespace()
                    || b"{[,}]".contains(next)
                    || text[at..end].ends_with(['"', '\''])
                {
                    return Some(end);
                }
            }
            _ => {}
        }
        starts = b"{[,:".contains(&b);
        i += 1;
        end = i;
    }
}

/// Edit one member of an inline table (`servers: { a: …, b: … }`) where it stands. `None` when
/// `block` is not one, or is written in a way this does not follow. The caller compares the
/// result with the document it wants.
fn yaml_flow(block: &str, key: &str, value: Option<&Value>) -> Result<Option<String>> {
    let encode =
        |value: &Value| serde_json::to_string(value).map_err(|_| malformed(StructFormat::Yaml));
    let bytes = block.as_bytes();
    let open = match block.find(':') {
        Some(colon) => flow_trivia(block, colon + 1),
        None => return Ok(None),
    };
    if bytes.get(open) != Some(&b'{') {
        return Ok(None);
    }
    let mut found = None;
    // Behind the last member, and whether a comma follows it.
    let mut last = (open + 1, true);
    let mut comma = None;
    let mut at = flow_trivia(block, open + 1);
    while bytes.get(at) != Some(&b'}') {
        let Some(name) = flow_node(block, at, true) else {
            return Ok(None);
        };
        let colon = flow_trivia(block, name);
        if bytes.get(colon) != Some(&b':') {
            return Ok(None);
        }
        let start = flow_trivia(block, colon + 1);
        let Some(end) = flow_node(block, start, false) else {
            return Ok(None);
        };
        let next = flow_trivia(block, end);
        let followed = bytes.get(next) == Some(&b',');
        if serde_yaml::from_str::<Value>(&block[at..name]).ok() == Some(json!(key)) {
            let cut = match comma {
                _ if followed => {
                    let rest = &block[next + 1..];
                    at..next + 1 + (rest.len() - rest.trim_start_matches([' ', '\t']).len())
                }
                // The comma in front of the last member goes too, unless a comment is between.
                Some(before) if block[before + 1..at].trim().is_empty() => before..end,
                _ => at..end,
            };
            found = Some((start..end, cut));
        }
        last = (end, followed);
        at = next;
        if followed {
            comma = Some(next);
            last.0 = next + 1;
            at = flow_trivia(block, next + 1);
        }
    }
    let mut out = block.to_owned();
    match (found, value) {
        (Some((range, _)), Some(value)) => out.replace_range(range, &encode(value)?),
        (Some((_, cut)), None) => out.replace_range(cut, ""),
        (None, Some(value)) => {
            let (at, free) = last;
            let comma = if free { "" } else { "," };
            out.insert_str(
                at,
                &format!("{comma} {}: {}", encode(&json!(key))?, encode(value)?),
            );
        }
        (None, None) => {}
    }
    Ok(Some(out))
}

// Return None for inline/flow mappings, which `yaml_flow` edits.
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
    let (start, end) = if let Some((start, _)) =
        members.find(|(_, text)| yaml_name(text).as_deref() == Some(key))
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
