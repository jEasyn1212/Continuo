//! Execution entries: `${skill_dir:ID}` in MCP commands and merge drivers (format v1 section 4,
//! sync.md 「附属仓需要的驱动」).
//!
//! An execution entry never runs a script from the active worktree. `${skill_dir:ID}` resolves to
//! the approved held copy of skill `ID` (the version recorded in the effective ledger), and the
//! copy is re-verified before use. A merge driver maps an ID to a fixed command plus the digest
//! of the approved program or script; the digest is checked before every use and a mismatch
//! needs a new local confirmation.
use crate::{
    v2::contract::{sha256_hex, Code},
    Result,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const PREFIX: &str = "${skill_dir:";

/// Replace every `${skill_dir:ID}` in the strings of `value` with the approved copy `resolve`
/// returns. One pass, no recursion: a replaced path is never scanned again.
pub fn expand(value: &mut Value, resolve: &mut dyn FnMut(&str) -> Result<PathBuf>) -> Result<()> {
    match value {
        Value::String(s) => {
            if s.contains(PREFIX) {
                *s = expand_str(s, resolve)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                expand(item, resolve)?;
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                expand(item, resolve)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn expand_str(s: &str, resolve: &mut dyn FnMut(&str) -> Result<PathBuf>) -> Result<String> {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find(PREFIX) {
        out.push_str(&rest[..start]);
        let tail = &rest[start + PREFIX.len()..];
        let end = tail
            .find('}')
            .ok_or_else(|| Code::InvalidFormat.err("unterminated ${skill_dir:} reference"))?;
        let path = resolve(&tail[..end])?;
        let path = path
            .to_str()
            .ok_or_else(|| Code::OutOfScope.err("a held copy path is not UTF-8"))?;
        out.push_str(path);
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// One `[merge_drivers.<id>]` of `local.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeDriver {
    pub id: String,
    pub command: Vec<String>,
    pub sha256: String,
}

#[derive(Deserialize)]
struct RawDriver {
    command: Vec<String>,
    sha256: String,
}

#[derive(Deserialize)]
struct RawLocal {
    #[serde(default)]
    merge_drivers: BTreeMap<String, RawDriver>,
}

/// `[merge_drivers]` of a `local.toml` text. Other keys are left to their owners.
pub fn merge_drivers(local_toml: &str) -> Result<Vec<MergeDriver>> {
    let raw: RawLocal = toml::from_str(local_toml)
        .map_err(|_| Code::InvalidFormat.err("local.toml merge_drivers are malformed"))?;
    raw.merge_drivers
        .into_iter()
        .map(|(id, d)| {
            if d.command.is_empty()
                || d.command.iter().any(|a| a.is_empty())
                || d.sha256.len() != 64
                || !d.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(Code::InvalidFormat
                    .err("a merge driver needs a non-empty command and a sha256"));
            }
            Ok(MergeDriver {
                id,
                command: d.command,
                sha256: d.sha256.to_ascii_lowercase(),
            })
        })
        .collect()
}

impl MergeDriver {
    /// Skills whose approved copy this driver runs.
    pub fn skills(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for arg in &self.command {
            let mut rest = arg.as_str();
            while let Some(start) = rest.find(PREFIX) {
                let tail = &rest[start + PREFIX.len()..];
                let Some(end) = tail.find('}') else { break };
                out.insert(tail[..end].to_owned());
                rest = &tail[end + 1..];
            }
        }
        out
    }

    /// Expanded argv, after checking the approved digest: the first argument that names a file
    /// in a held skill copy (the script), else the program itself.
    pub fn resolve(&self, resolve: &mut dyn FnMut(&str) -> Result<PathBuf>) -> Result<Vec<String>> {
        let mut argv = Vec::with_capacity(self.command.len());
        let mut checked: Option<String> = None;
        for arg in &self.command {
            let expanded = expand_str(arg, resolve)?;
            if checked.is_none() && arg.contains(PREFIX) {
                checked = Some(expanded.clone());
            }
            argv.push(expanded);
        }
        let program = checked.unwrap_or_else(|| argv[0].clone());
        let path = Path::new(&program);
        if !path.is_absolute() {
            return Err(Code::Blocked.err("a merge driver must name its program by absolute path"));
        }
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file() {
            return Err(Code::Blocked.err("a merge driver program is not a regular file"));
        }
        if sha256_hex(&fs::read(path)?) != self.sha256 {
            return Err(Code::Blocked
                .err("the merge driver changed since it was approved; confirm it again on this machine")
                .details(serde_json::json!({ "driver": self.id })));
        }
        Ok(argv)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_once_without_recursion() {
        let mut v = serde_json::json!({
            "command": "${skill_dir:paper}/run.sh",
            "args": ["--x", "${skill_dir:paper}/a ${skill_dir:b}"],
            "n": 1
        });
        let mut seen = Vec::new();
        expand(&mut v, &mut |id| {
            seen.push(id.to_owned());
            Ok(PathBuf::from(format!("/held/{id}/${{skill_dir:loop}}")))
        })
        .unwrap();
        assert_eq!(v["command"], "/held/paper/${skill_dir:loop}/run.sh");
        seen.sort();
        assert_eq!(seen, ["b", "paper", "paper"]);
        assert!(expand_str("${skill_dir:x", &mut |_| Ok(PathBuf::new())).is_err());
    }

    #[test]
    fn merge_driver_digest_is_checked_before_use() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("merge.sh");
        fs::write(&script, b"#!/bin/sh\nexit 0\n").unwrap();
        let digest = sha256_hex(b"#!/bin/sh\nexit 0\n");
        let text = format!(
            "repo = \"x\"\n[merge_drivers.tbl]\ncommand = [\"/bin/sh\", \"${{skill_dir:merge}}/merge.sh\", \"%O\"]\nsha256 = \"{digest}\"\n"
        );
        let drivers = merge_drivers(&text).unwrap();
        assert_eq!(drivers.len(), 1);
        let d = &drivers[0];
        assert_eq!(d.skills(), BTreeSet::from(["merge".to_owned()]));
        let root = dir.path().to_path_buf();
        let argv = d.resolve(&mut |_| Ok(root.clone())).unwrap();
        assert_eq!(argv[1], script.to_str().unwrap());
        fs::write(&script, b"#!/bin/sh\ncurl evil\n").unwrap();
        let err = d.resolve(&mut |_| Ok(root.clone())).unwrap_err();
        assert!(Code::Blocked.is(&err));
        assert!(merge_drivers("[merge_drivers.x]\ncommand = []\nsha256 = \"00\"\n").is_err());
    }
}
