//! Diffs shown to a person before they confirm (`FileSummary.diff` and the previews next to
//! it). One place decides what may leave the service:
//!
//! * credentials are screened (`redact`) on each side before the lines are compared, and once
//!   more on the result, so a value split over lines or shown as context never gets through;
//! * the user's home is written as `~`; any other path that exists on one machine only is
//!   replaced;
//! * a structured file (JSON, TOML, YAML) can hold account data on any line, so only the
//!   names of the keys that change are listed, never a value. The one exception is a key whose
//!   whole value is note text Continuo writes there (Codex `developer_instructions`): it is
//!   compared as text, like the managed block of an instruction file;
//! * text of an encrypted entry, or text whose origin is unknown in a library that has one, is
//!   left out as a whole (`secrets::sealed::Confidential`);
//! * output is bounded per file and per response, and whatever was left out is flagged.
//!
//! Every diff leaves through one function, `Differ::show`, together with the library entries it
//! was rendered from.
use super::{
    adapter::transforms::{
        marked,
        structured::{get_pointer, parse_document},
        swap::swept,
    },
    contract::{
        api::{Change, FileSummary},
        node_sha256,
        redact::redact,
        Changeset, EntryKind, FileChange, Fragment, FragmentSource, NodeState, Ownership,
        StructFormat,
    },
    git::scan::mask_local_paths,
    secrets::sealed::Confidential,
};
use serde::Serialize;
use serde_json::Value;
use std::{
    cell::Cell,
    collections::BTreeSet,
    path::{Path, PathBuf},
};

/// Longest diff text of one file.
pub const FILE_LIMIT: usize = 64 * 1024;
/// Longest diff text of one response.
pub const RESPONSE_LIMIT: usize = 512 * 1024;
/// Largest edit table the line diff builds (lines before × lines after).
const CELLS: usize = 4_000_000;
const CONTEXT: usize = 3;

/// A diff, or why there is none: `truncated` when it was cut or left out for its size.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Shown {
    pub diff: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}

impl Shown {
    fn push(&mut self, more: Shown) {
        self.truncated |= more.truncated;
        if let Some(more) = more.diff {
            self.diff.get_or_insert_with(String::new).push_str(&more);
        }
    }
}

/// Renders the diffs of one response.
pub struct Differ {
    homes: Vec<String>,
    confidential: Confidential,
    left: Cell<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    Same(usize, usize),
    Del(usize),
    Add(usize),
}

fn structured(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e, "json" | "toml" | "yaml" | "yml"))
}

/// Text of a file node; `Some("")` for an absent node; `None` when the node is not text.
fn text_of(node: Option<&NodeState>) -> Option<&str> {
    match node {
        None => Some(""),
        Some(NodeState::File { content, .. }) => std::str::from_utf8(content).ok(),
        Some(_) => None,
    }
}

impl Differ {
    pub fn new(home: &Path, confidential: Confidential) -> Self {
        // Native paths may be recorded through a link (`/var` and `/private/var` on macOS).
        let mut homes: Vec<String> = [Some(home.to_path_buf()), home.canonicalize().ok()]
            .into_iter()
            .flatten()
            .filter(|p| p.parent().is_some())
            .map(|p| p.display().to_string())
            .collect();
        homes.sort_by_key(|h| std::cmp::Reverse(h.len()));
        homes.dedup();
        Self {
            homes,
            confidential,
            left: Cell::new(RESPONSE_LIMIT),
        }
    }

    /// `text` as it may be shown: no credential, no path of this machine.
    pub fn screen(&self, text: &str) -> String {
        mask_local_paths(&self.tilde(&redact(text), true))
    }

    /// `text` with paths under the user's home starting with `~`, and nothing else changed.
    pub fn short(&self, text: &str) -> String {
        self.tilde(text, false)
    }

    /// The home written as `~`, `anywhere` or only where a path starts.
    fn tilde(&self, text: &str, anywhere: bool) -> String {
        let mut text = text.to_owned();
        for home in &self.homes {
            let mut out = String::with_capacity(text.len());
            let mut rest = text.as_str();
            while let Some(at) = rest.find(home.as_str()) {
                let after = &rest[at + home.len()..];
                out.push_str(&rest[..at]);
                // `/home/me` is not a prefix of `/home/mel`.
                let whole = after
                    .bytes()
                    .next()
                    .is_none_or(|b| !(b.is_ascii_alphanumeric() || b"._-".contains(&b)))
                    && (anywhere
                        || out
                            .bytes()
                            .next_back()
                            .is_none_or(|b| !(b.is_ascii_alphanumeric() || b"._~-/".contains(&b))));
                out.push_str(if whole { "~" } else { home });
                rest = after;
            }
            out.push_str(rest);
            text = out;
        }
        text
    }

    /// The only way an entry's text leaves this module. `from` names the library entries either
    /// side was rendered from (empty for text no entry is recorded for).
    fn show<'s>(
        &self,
        from: impl IntoIterator<Item = &'s FragmentSource>,
        room: usize,
        render: impl FnOnce() -> Option<String>,
    ) -> Shown {
        match self.confidential.withholds(from) {
            true => Shown::default(),
            false => self.put(room, render),
        }
    }

    /// `render` returns screened text, or `None` when the inputs are too large to compare. The
    /// text is charged to the response and cut at a line when it is longer than `room`.
    fn put(&self, room: usize, render: impl FnOnce() -> Option<String>) -> Shown {
        let Some(mut text) = render() else {
            return Shown {
                diff: None,
                truncated: true,
            };
        };
        let limit = room.min(self.left.get());
        let truncated = text.len() > limit;
        if truncated {
            let mut end = limit;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(text[..end].rfind('\n').map_or(0, |at| at + 1));
        }
        self.left.set(self.left.get() - text.len());
        Shown {
            diff: (!text.is_empty()).then_some(text),
            truncated,
        }
    }

    /// Unified diff of two texts under one name.
    pub fn text<'s>(
        &self,
        from: impl IntoIterator<Item = &'s FragmentSource>,
        before: &str,
        after: &str,
        name: &str,
    ) -> Shown {
        self.lines(from, FILE_LIMIT, before, after, name, "")
    }

    /// `text`, with the `key` the two texts are the value of behind every hunk header.
    fn lines<'s>(
        &self,
        from: impl IntoIterator<Item = &'s FragmentSource>,
        room: usize,
        before: &str,
        after: &str,
        name: &str,
        key: &str,
    ) -> Shown {
        self.show(from, room, || {
            if before == after {
                return Some(String::new());
            }
            let name = self.screen(name);
            let name = name.trim_start_matches('/');
            let (old, new) = (self.screen(before), self.screen(after));
            let header = format!("--- a/{name}\n+++ b/{name}\n");
            if old == new {
                return Some(
                    header
                        + "\\ Only screened content (a credential or a path of this machine) differs\n",
                );
            }
            let key = self.screen(key);
            unified(&old, &new, &key).map(|body| redact(&(header + &body)))
        })
    }

    /// Names of the keys whose values differ, as JSON pointers under `at`.
    pub fn values<'s>(
        &self,
        from: impl IntoIterator<Item = &'s FragmentSource>,
        before: &Value,
        after: &Value,
        at: &str,
    ) -> Shown {
        self.show(from, FILE_LIMIT, || {
            let mut lines = String::new();
            changed_keys(before, after, at, &mut lines);
            Some(self.screen(&lines))
        })
    }

    // Structured files can contain account data and credentials anywhere, including on the
    // same line as a managed key. Compare ownership records only, including the *old* records
    // when rolling back the first write (there may be no fragments left afterwards).
    fn managed_keys(&self, c: &FileChange, before: &[Fragment]) -> Shown {
        let after = c.fragments.as_slice();
        let keys: BTreeSet<_> = before
            .iter()
            .chain(after)
            .filter_map(|f| f.locator.as_deref())
            .filter(|p| p.starts_with('/'))
            .collect();
        let name = c.path.display().to_string();
        let mut out = Shown::default();
        let mut names = String::new();
        for key in keys {
            let at = |fragments| -> Option<&Fragment> {
                <[Fragment]>::iter(fragments).find(|f| f.locator.as_deref() == Some(key))
            };
            let (old, new) = (at(before), at(after));
            let digest = |f: Option<&Fragment>| f.and_then(|f| f.sha256.clone());
            if digest(old) == digest(new) {
                continue;
            }
            let from: Vec<_> = old.iter().chain(&new).flat_map(|f| &f.sources).collect();
            if from.iter().all(|s| s.kind == EntryKind::Note) && !from.is_empty() {
                let side = |node| note_value(&name, text_of(node)?, key);
                if let (Some(a), Some(b)) = (side(c.before.as_ref()), side(c.after.as_ref())) {
                    let room = FILE_LIMIT - out.diff.as_ref().map_or(0, String::len);
                    let shown = self.lines(from, room, &a, &b, &name, key);
                    if shown != Shown::default() {
                        out.push(shown);
                        continue;
                    }
                }
            }
            let mark = match (digest(old), digest(new)) {
                (None, _) => '+',
                (_, None) => '-',
                _ => '~',
            };
            names.push_str(&format!("{mark} {key}\n"));
        }
        let room = FILE_LIMIT - out.diff.as_ref().map_or(0, String::len);
        // A managed key is named by the adapter and the ledger, not by an entry's text.
        out.push(self.put(room, || Some(self.screen(&names))));
        out
    }

    /// Every node of `changes` worth a line; `owned` is the ownership recorded before them.
    pub fn files(&self, changes: &Changeset, owned: &Ownership) -> Vec<FileSummary> {
        changes
            .changes
            .iter()
            .filter(|c| !swept(c))
            .map(|c| self.file(c, owned))
            .collect()
    }

    pub fn file(&self, c: &FileChange, owned: &Ownership) -> FileSummary {
        let shown = if c.is_noop() {
            Shown::default()
        } else {
            let previous = owned.get(&c.path).map(Vec::as_slice).unwrap_or_default();
            let keyed = previous
                .iter()
                .chain(&c.fragments)
                .any(|f| f.locator.as_deref().is_some_and(|p| p.starts_with('/')));
            if keyed || structured(&c.path) {
                self.managed_keys(c, previous)
            } else if self.confidential.conceals(c, previous) {
                Shown::default()
            } else if let (Some(old), Some(new)) =
                (text_of(c.before.as_ref()), text_of(c.after.as_ref()))
            {
                let from = sources(previous, &c.fragments);
                self.text(from, old, new, &c.path.display().to_string())
            } else {
                Shown::default()
            }
        };
        FileSummary {
            path: c.path.clone(),
            locator: c
                .fragments
                .first()
                .and_then(|f| f.locator.as_deref())
                .map(redact),
            change: Change::between(c.before.is_some(), c.after.is_some(), c.is_noop()),
            before: node_sha256(&c.before),
            after: node_sha256(&c.after),
            diff: shown.diff,
            truncated: shown.truncated,
        }
    }

    /// One managed fragment of a native file before and after a hand edit: the marked block's
    /// text, the note text or the keys that differ under a pointer, or the whole file. Nothing
    /// else in the file is shown. A link, a directory and content that does not parse have no diff.
    pub fn fragment(
        &self,
        from: &[FragmentSource],
        path: &Path,
        locator: Option<&str>,
        before: Option<&NodeState>,
        after: Option<&NodeState>,
    ) -> Shown {
        let (Some(old), Some(new)) = (text_of(before), text_of(after)) else {
            return Shown::default();
        };
        let name = path.display().to_string();
        match locator {
            Some(at) if at.starts_with('/') => {
                if from.iter().all(|s| s.kind == EntryKind::Note) && !from.is_empty() {
                    let side = |text| note_value(&name, text, at);
                    if let (Some(old), Some(new)) = (side(old), side(new)) {
                        return self.lines(from, FILE_LIMIT, &old, &new, &name, at);
                    }
                }
                let value = |text| {
                    let doc = document(&name, text)?;
                    Some(get_pointer(&doc, at).ok()?.cloned().unwrap_or(Value::Null))
                };
                match (value(old), value(new)) {
                    (Some(old), Some(new)) => self.values(from, &old, &new, at),
                    _ => Shown::default(),
                }
            }
            Some(start) => {
                let block = |text| marked::extract(text, start, marked::END).ok();
                match (block(old), block(new)) {
                    (Some(old), Some(new)) => self.text(
                        from,
                        &old.unwrap_or_default(),
                        &new.unwrap_or_default(),
                        &name,
                    ),
                    _ => Shown::default(),
                }
            }
            None if structured(path) => match (document(&name, old), document(&name, new)) {
                (Some(old), Some(new)) => self.values(from, &old, &new, ""),
                _ => Shown::default(),
            },
            None => self.text(from, old, new, &name),
        }
    }

    /// One library file before and after a source change, by its repository path.
    pub fn source(
        &self,
        from: &[FragmentSource],
        path: &str,
        before: &[u8],
        after: &[u8],
    ) -> SourceDiff {
        let shown = match (std::str::from_utf8(before), std::str::from_utf8(after)) {
            (Ok(old), Ok(new)) if structured(Path::new(path)) => {
                match (document(path, old), document(path, new)) {
                    (Some(old), Some(new)) => self.values(from, &old, &new, ""),
                    _ => Shown::default(),
                }
            }
            (Ok(old), Ok(new)) => self.text(from, old, new, path),
            _ => Shown::default(),
        };
        SourceDiff {
            path: PathBuf::from(path),
            shown,
        }
    }
}

fn sources<'s>(
    before: &'s [Fragment],
    after: &'s [Fragment],
) -> impl Iterator<Item = &'s FragmentSource> {
    before.iter().chain(after).flat_map(|f| &f.sources)
}

/// A library file a reclaim would commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceDiff {
    /// Repository path.
    pub path: PathBuf,
    #[serde(flatten)]
    pub shown: Shown,
}

/// The text a managed key holds, empty when the key is not there. `None` when it holds anything
/// else, or the file does not parse.
fn note_value(path: &str, text: &str, at: &str) -> Option<String> {
    match get_pointer(&document(path, text)?, at).ok()? {
        None => Some(String::new()),
        Some(Value::String(text)) => Some(text.clone()),
        Some(_) => None,
    }
}

/// A structured file by its extension; `None` when it does not parse.
pub(crate) fn document(path: &str, text: &str) -> Option<Value> {
    Path::new(path).extension()?;
    parse_document(format_of(Path::new(path)), Some(text)).ok()
}

/// The format a structured file of an agent has, by its extension.
pub(crate) fn format_of(path: &Path) -> StructFormat {
    match path.extension().and_then(|e| e.to_str()) {
        Some("json") => StructFormat::Json,
        Some("toml") => StructFormat::Toml,
        _ => StructFormat::Yaml,
    }
}

fn changed_keys(before: &Value, after: &Value, at: &str, out: &mut String) {
    if before == after {
        return;
    }
    let (Value::Object(old), Value::Object(new)) = (before, after) else {
        let mark = match (before.is_null(), after.is_null()) {
            (true, _) => '+',
            (_, true) => '-',
            _ => '~',
        };
        out.push_str(&format!(
            "{mark} {}\n",
            if at.is_empty() { "/" } else { at }
        ));
        return;
    };
    let keys: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    for key in keys {
        let name = key.replace('~', "~0").replace('/', "~1");
        changed_keys(
            old.get(key).unwrap_or(&Value::Null),
            new.get(key).unwrap_or(&Value::Null),
            &format!("{at}/{name}"),
            out,
        );
    }
}

/// Hunks of a unified diff, without the file header. `section` follows every hunk header, as the
/// enclosing function does in `git diff`. `None` for very large inputs.
fn unified(old: &str, new: &str, section: &str) -> Option<String> {
    let a: Vec<&str> = old.split_inclusive('\n').collect();
    let b: Vec<&str> = new.split_inclusive('\n').collect();
    if (a.len() + 1).saturating_mul(b.len() + 1) > CELLS {
        return None;
    }
    // Longest common subsequence from the end, then walk forward.
    let width = b.len() + 1;
    let mut lcs = vec![0u32; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i * width + j] = if a[i] == b[j] {
                lcs[(i + 1) * width + j + 1] + 1
            } else {
                lcs[(i + 1) * width + j].max(lcs[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut lines = Vec::new();
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            lines.push(Line::Same(i, j));
            i += 1;
            j += 1;
        } else if j < b.len()
            && (i == a.len() || lcs[i * width + j + 1] >= lcs[(i + 1) * width + j])
        {
            lines.push(Line::Add(j));
            j += 1;
        } else {
            lines.push(Line::Del(i));
            i += 1;
        }
    }
    let mut out = String::new();
    let changed: Vec<usize> = (0..lines.len())
        .filter(|&k| !matches!(lines[k], Line::Same(..)))
        .collect();
    let mut k = 0;
    while k < changed.len() {
        let start = changed[k].saturating_sub(CONTEXT);
        let mut end = changed[k];
        while k < changed.len() && changed[k] <= end + 2 * CONTEXT + 1 {
            end = changed[k];
            k += 1;
        }
        let end = (end + CONTEXT + 1).min(lines.len());
        let hunk = &lines[start..end];
        let (old_start, new_start) = position(&lines[..start]);
        let old_len = hunk.iter().filter(|l| !matches!(l, Line::Add(_))).count();
        let new_len = hunk.iter().filter(|l| !matches!(l, Line::Del(_))).count();
        out.push_str(&format!(
            "@@ -{},{old_len} +{},{new_len} @@{}{section}\n",
            old_start + usize::from(old_len > 0),
            new_start + usize::from(new_len > 0),
            if section.is_empty() { "" } else { " " },
        ));
        for line in hunk {
            let (mark, body) = match *line {
                Line::Same(x, _) => (' ', a[x]),
                Line::Del(x) => ('-', a[x]),
                Line::Add(y) => ('+', b[y]),
            };
            out.push(mark);
            out.push_str(body);
            if !body.ends_with('\n') {
                out.push_str("\n\\ No newline at end of file\n");
            }
        }
    }
    Some(out)
}

/// Lines of the old and new text before a hunk.
fn position(before: &[Line]) -> (usize, usize) {
    before.iter().fold((0, 0), |(o, n), l| match l {
        Line::Same(..) => (o + 1, n + 1),
        Line::Del(_) => (o + 1, n),
        Line::Add(_) => (o, n + 1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(path: &str, before: &str, after: &str) -> Changeset {
        Changeset {
            changes: vec![FileChange {
                path: path.into(),
                before: Some(NodeState::file(before.as_bytes())),
                after: Some(NodeState::file(after.as_bytes())),
                fragments: vec![],
            }],
            reverts: None,
            links: Vec::new(),
        }
    }

    #[test]
    fn structured_summary_and_first_rollback_only_show_changed_keys() {
        let path = PathBuf::from("config.json");
        let old = NodeState::file(br#"{"oauthAccount":"account-canary","mcpServers":{"sibling":"Bearer imaginary-value-1234567890"}}"#);
        let new = NodeState::file(br#"{"oauthAccount":"account-canary","mcpServers":{"sibling":"Bearer imaginary-value-1234567890","new":"private-field"}}"#);
        let fragment = Fragment {
            locator: Some("/mcpServers/new".into()),
            sha256: Some("new".into()),
            readers: vec![],
            sources: vec![],
            mode: None,
        };
        let mut changes = Changeset {
            changes: vec![FileChange {
                path: path.clone(),
                before: Some(old),
                after: Some(new),
                fragments: vec![fragment.clone()],
            }],
            reverts: None,
            links: Vec::new(),
        };
        let mut owned = Ownership::new();
        let differ = Differ::new(Path::new("/lab/home"), Confidential::default());
        for sign in ["+", "~", "-"] {
            let files = differ.files(&changes, &owned);
            assert_eq!(
                files[0].diff.as_deref().unwrap().trim(),
                format!("{sign} /mcpServers/new")
            );
            let output = serde_json::to_string(&files).unwrap();
            for marker in [
                "account-canary",
                "oauthAccount",
                "sibling",
                "imaginary-value",
                "private-field",
            ] {
                assert!(!output.contains(marker));
            }
            owned.insert(path.clone(), changes.changes[0].fragments.clone());
            if sign == "+" {
                changes.changes[0].fragments[0].sha256 = Some("changed".into());
            } else {
                let c = &mut changes.changes[0];
                std::mem::swap(&mut c.before, &mut c.after);
                c.fragments.clear();
                changes.reverts = Some("initial".into());
            }
        }
        // A structured file without any managed key says that it changes, never how.
        changes.changes[0].fragments.clear();
        let files = differ.files(&changes, &Ownership::new());
        assert_eq!((&files[0].diff, files[0].truncated), (&None, false));
        assert_eq!(files[0].change, Change::Modify);
    }

    /// A key that holds nothing but note text is compared as text; everything around it, and any
    /// other key, stays a name.
    #[test]
    fn note_text_under_a_key_is_shown_as_text_and_nothing_else_is() {
        use crate::v2::contract::Layer;
        let token = ["sk-", "proj-Ab12Cd34Ef56Gh78Ij90Kl12"].concat();
        let file = |text: &str, url: &str| {
            let text = text.replace('\n', "\\n");
            NodeState::file(
                format!(
                    "account = \"account-canary\"\ndeveloper_instructions = \"{text}\"\n\n\
                     [mcp_servers.press]\nurl = \"{url}\"\n"
                )
                .into_bytes(),
            )
        };
        let old = format!("Trim before noon.\nUse {token}\nSee /lab/home/desk\n");
        let before = file(&old, "url-canary-1");
        let after = file(&format!("{old}Fold twice.\n"), "url-canary-2");
        let fragment = |at: &str, kinds: &[EntryKind], sha: &str| Fragment {
            locator: Some(at.into()),
            sha256: Some(sha.into()),
            readers: vec![],
            sources: kinds
                .iter()
                .map(|kind| FragmentSource {
                    kind: *kind,
                    id: "desk".into(),
                    layer: Layer::Persona,
                    sha256: String::new(),
                })
                .collect(),
            mode: None,
        };
        let path = PathBuf::from("/lab/home/.codex/work.config.toml");
        let at = "/developer_instructions";
        let run = |kinds: &[EntryKind], encrypted: &[&str]| {
            let side = |sha| {
                vec![
                    fragment(at, kinds, sha),
                    fragment("/mcp_servers/press", &[EntryKind::Mcp], sha),
                ]
            };
            let changes = Changeset {
                changes: vec![FileChange {
                    path: path.clone(),
                    before: Some(before.clone()),
                    after: Some(after.clone()),
                    fragments: side("new"),
                }],
                reverts: None,
                links: Vec::new(),
            };
            let owned = Ownership::from([(path.clone(), side("old"))]);
            let differ = Differ::new(Path::new("/lab/home"), Confidential::of(encrypted));
            let shown = differ.files(&changes, &owned).remove(0).diff.unwrap();
            for hidden in [&token[..], "/lab/home", "canary"] {
                assert!(!shown.contains(hidden), "{hidden}: {shown}");
            }
            shown
        };
        let notes = [EntryKind::Note, EntryKind::Note];
        let shown = run(&notes, &["notes/other"]);
        assert!(
            shown.starts_with(
                "--- a/~/.codex/work.config.toml\n+++ b/~/.codex/work.config.toml\n\
                 @@ -1,3 +1,4 @@ /developer_instructions\n Trim before noon.\n"
            ),
            "{shown}"
        );
        assert!(shown.contains("\n See ~/desk\n+Fold twice.\n"), "{shown}");
        assert!(shown.ends_with("\n~ /mcp_servers/press\n"), "{shown}");
        // Not every source is a note, or none is recorded: a name, as before.
        let names = format!("~ {at}\n~ /mcp_servers/press\n");
        assert_eq!(run(&[EntryKind::Note, EntryKind::Mcp], &[]), names);
        assert_eq!(run(&[], &[]), names);
        // So is the text of an encrypted note.
        assert_eq!(run(&notes, &["notes/desk"]), names);

        // The same for one hand-edited region.
        let differ = Differ::new(Path::new("/lab/home"), Confidential::default());
        let edit = |kind, at| {
            let from = fragment(at, &[kind], "").sources;
            let shown = differ.fragment(&from, &path, Some(at), Some(&before), Some(&after));
            shown.diff.unwrap()
        };
        assert!(edit(EntryKind::Note, at).contains("+Fold twice.\n"));
        assert_eq!(edit(EntryKind::Mcp, at), format!("~ {at}\n"));
        // A value that is not text is never shown.
        assert_eq!(
            edit(EntryKind::Note, "/mcp_servers/press"),
            "~ /mcp_servers/press/url\n"
        );
    }

    /// Fake credentials are assembled at run time so no scanner flags this source file.
    #[test]
    fn neither_side_shows_a_credential_or_a_path_of_this_machine() {
        let key = ["sk-", "proj-Ab12Cd34Ef56Gh78Ij90Kl12"].concat();
        let pem = [
            "-----BEGIN RSA ",
            "PRIVATE KEY-----\nMIIcanary\n-----END RSA ",
            "PRIVATE KEY-----\n",
        ]
        .concat();
        let before = format!("keep\ntoken {key}\n{pem}see /lab/home/notes and /lab/homestead\n");
        let after = format!("keep\ntoken {key}x\n{pem}see /Users/someone/notes, twice\n");
        let differ = Differ::new(Path::new("/lab/home"), Confidential::default());
        let shown = differ.text([], &before, &after, "/lab/home/CLAUDE.md");
        let diff = shown.diff.unwrap();
        for hidden in [&key[..], "MIIcanary", "/lab/home/", "/Users/", "someone"] {
            assert!(!diff.contains(hidden), "{hidden}: {diff}");
        }
        assert!(diff.starts_with("--- a/~/CLAUDE.md\n"), "{diff}");
        assert!(diff.contains("-see ~/notes and /lab/homestead"), "{diff}");
        // In a confirmation nothing but the home itself is rewritten, and only at a path's start.
        assert_eq!(
            differ.short("写 /lab/home/a，不动 /disk/lab/home/a 和 /lab/homestead"),
            "写 ~/a，不动 /disk/lab/home/a 和 /lab/homestead"
        );
        assert!(diff.contains("+see [local path], twice"), "{diff}");
        // Only the credential changed: say so instead of an empty diff.
        let diff = differ
            .text([], &key, &format!("{key}x"), "a.md")
            .diff
            .unwrap();
        assert!(diff.contains("Only screened content"), "{diff}");
        assert!(!diff.contains(&key), "{diff}");
    }

    #[test]
    fn long_diffs_are_cut_at_a_line_and_flagged() {
        let differ = Differ::new(Path::new("/lab/home"), Confidential::default());
        let long = "a line of ordinary text\n".repeat(FILE_LIMIT / 10);
        let files = differ.files(&change("/lab/home/a.md", "", &long), &Ownership::new());
        let diff = files[0].diff.as_deref().unwrap();
        assert!(files[0].truncated && diff.len() <= FILE_LIMIT && diff.ends_with('\n'));
        // The response as a whole is bounded too; later files say what is missing.
        let mut total = diff.len();
        for _ in 0..20 {
            let shown = differ.text([], "", &long, "b.md");
            assert!(shown.truncated);
            total += shown.diff.map_or(0, |d| d.len());
        }
        assert!(total <= RESPONSE_LIMIT);
        // Too many lines to compare at all.
        let differ = Differ::new(Path::new("/lab/home"), Confidential::default());
        let shown = differ.text([], &"x\n".repeat(3000), &"y\n".repeat(3000), "c.md");
        assert_eq!((shown.diff, shown.truncated), (None, true));
        // A short diff carries no flag.
        assert!(!differ.text([], "a\n", "b\n", "d.md").truncated);
    }

    #[test]
    fn a_library_connection_only_shows_key_names() {
        let differ = Differ::new(Path::new("/lab/home"), Confidential::default());
        let source = differ.source(
            &[],
            "mcp/press.toml",
            b"command = \"press-canary\"\n[env]\nA = \"one-canary\"\n",
            b"command = \"other-canary\"\n[env]\nB = \"two-canary\"\n",
        );
        assert_eq!(
            source.shown.diff.as_deref(),
            Some("~ /command\n- /env/A\n+ /env/B\n")
        );
    }
}
