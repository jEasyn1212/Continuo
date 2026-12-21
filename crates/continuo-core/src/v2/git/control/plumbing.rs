//! Read-side plumbing shared by `scan` and `publish`: list a tree, read blobs exactly, and
//! export a commit as plain files. Nothing here goes through attributes, filters or line-ending
//! conversion, so the bytes are the stored bytes.
use super::Git;
use crate::{v2::contract::Code, Result};
use std::{collections::BTreeMap, fs, path::Path};

/// One `git ls-tree` or `git diff-tree` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    /// `100644`, `100755`, `120000` (symlink), `160000` (submodule).
    pub mode: String,
    pub oid: String,
    pub path: String,
}

impl Entry {
    pub fn regular(&self) -> bool {
        matches!(self.mode.as_str(), "100644" | "100755")
    }
}

/// Every non-tree entry of `treeish`, recursively, with exact paths (`-z`).
pub(crate) fn ls_tree(git: &Git, repo: &Path, treeish: &str) -> Result<Vec<Entry>> {
    let out = git.run(repo, &["ls-tree", "-r", "-z", "--full-tree", treeish], None)?;
    let mut entries = Vec::new();
    for record in out.split(|&b| b == 0).filter(|r| !r.is_empty()) {
        let record = std::str::from_utf8(record)
            .map_err(|_| Code::GitFailed.err("repository tree has a non-UTF-8 path"))?;
        let (meta, path) = record
            .split_once('\t')
            .ok_or_else(|| Code::GitFailed.err("unexpected ls-tree output"))?;
        let mut fields = meta.split(' ');
        let (Some(mode), Some(_kind), Some(oid)) = (fields.next(), fields.next(), fields.next())
        else {
            return Err(Code::GitFailed.err("unexpected ls-tree output"));
        };
        entries.push(Entry {
            mode: mode.to_owned(),
            oid: oid.to_owned(),
            path: path.to_owned(),
        });
    }
    Ok(entries)
}

/// Sizes of the given objects (`cat-file --batch-check`).
fn sizes(git: &Git, repo: &Path, oids: &[&str]) -> Result<Vec<u64>> {
    let input = oids.iter().map(|o| format!("{o}\n")).collect::<String>();
    let out = git.run(repo, &["cat-file", "--batch-check"], Some(input.as_bytes()))?;
    let text = String::from_utf8_lossy(&out);
    let sizes: Vec<u64> = text
        .lines()
        .map(|line| {
            let mut f = line.split(' ');
            match (f.next(), f.next(), f.next()) {
                (Some(_), Some("blob"), Some(size)) => size
                    .parse()
                    .map_err(|_| Code::GitFailed.err("unexpected cat-file output")),
                _ => Err(Code::GitFailed.err("object is missing or is not a blob")),
            }
        })
        .collect::<Result<_>>()?;
    if sizes.len() != oids.len() {
        return Err(Code::GitFailed.err("unexpected cat-file output"));
    }
    Ok(sizes)
}

/// Read blobs exactly. Blobs larger than `max` bytes are not read and are absent from the map.
/// Requests are batched so one response stays within the stdout cap.
pub(crate) fn read_blobs(
    git: &Git,
    repo: &Path,
    oids: &[&str],
    max: u64,
) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut unique: Vec<&str> = oids.to_vec();
    unique.sort_unstable();
    unique.dedup();
    let mut blobs = BTreeMap::new();
    if unique.is_empty() {
        return Ok(blobs);
    }
    let sizes = sizes(git, repo, &unique)?;
    let budget = (git.output_limit() / 2).max(1) as u64;
    let mut batch: Vec<&str> = Vec::new();
    let mut total = 0u64;
    let mut flush = |batch: &mut Vec<&str>, total: &mut u64| -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        // Header lines are short; leave room for them on top of the content.
        let need = (*total as usize).saturating_add(batch.len() * 128);
        let reader = if need > git.output_limit() {
            git.with_output_limit(need)
        } else {
            git.clone()
        };
        let input = batch.iter().map(|o| format!("{o}\n")).collect::<String>();
        let out = reader.run(repo, &["cat-file", "--batch"], Some(input.as_bytes()))?;
        parse_batch(&out, batch, &mut blobs)?;
        batch.clear();
        *total = 0;
        Ok(())
    };
    for (oid, size) in unique.iter().zip(sizes) {
        if size > max {
            continue;
        }
        if total + size > budget {
            flush(&mut batch, &mut total)?;
        }
        batch.push(oid);
        total += size;
    }
    flush(&mut batch, &mut total)?;
    Ok(blobs)
}

fn parse_batch(out: &[u8], oids: &[&str], blobs: &mut BTreeMap<String, Vec<u8>>) -> Result<()> {
    let bad = || Code::GitFailed.err("unexpected cat-file --batch output");
    let mut rest = out;
    for oid in oids {
        let nl = rest.iter().position(|&b| b == b'\n').ok_or_else(bad)?;
        let header = std::str::from_utf8(&rest[..nl]).map_err(|_| bad())?;
        let mut f = header.split(' ');
        let (Some(got), Some("blob"), Some(size)) = (f.next(), f.next(), f.next()) else {
            return Err(bad());
        };
        let size: usize = size.parse().map_err(|_| bad())?;
        if got != *oid || rest.len() < nl + 1 + size + 1 {
            return Err(bad());
        }
        blobs.insert(got.to_owned(), rest[nl + 1..nl + 1 + size].to_vec());
        rest = &rest[nl + 1 + size + 1..];
    }
    Ok(())
}

/// Relative, `/`-separated, no empty, `.` or `..` segment, no backslash or control character,
/// no `.git` segment. Anything else is never written to disk by `export_tree`.
pub(crate) fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != ".." && !s.eq_ignore_ascii_case(".git"))
}

/// Write every regular file of `commit` under the empty directory `dir` with its stored bytes
/// and executable bit. Returns the entries it did not write: symlinks, submodules and paths that
/// are unsafe to materialize. Blobs over `max` bytes are an error.
pub(crate) fn export_tree(
    git: &Git,
    repo: &Path,
    commit: &str,
    dir: &Path,
    max: u64,
) -> Result<Vec<Entry>> {
    let entries = ls_tree(git, repo, commit)?;
    let (regular, skipped): (Vec<Entry>, Vec<Entry>) = entries
        .into_iter()
        .partition(|e| e.regular() && safe_relative(&e.path));
    let oids: Vec<&str> = regular.iter().map(|e| e.oid.as_str()).collect();
    let blobs = read_blobs(git, repo, &oids, max)?;
    for entry in &regular {
        let bytes = blobs
            .get(&entry.oid)
            .ok_or_else(|| Code::TooLarge.err(format!("{} exceeds the size limit", entry.path)))?;
        let target = dir.join(&entry.path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&target, bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = if entry.mode == "100755" { 0o755 } else { 0o644 };
            fs::set_permissions(&target, fs::Permissions::from_mode(mode))?;
        }
    }
    Ok(skipped)
}
