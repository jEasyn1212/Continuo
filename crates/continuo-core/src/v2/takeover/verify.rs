//! Post-write, post-rollback, and post-revert verification helpers.
//!
//! Every managed node's bytes, mode, and raw symlink target, plus ownership, worktree HEAD,
//! effective ledger, and merge drivers are verified BEFORE switching the active writer to
//! Continuo OR BEFORE restoring controllable legacy entries on rollback/revert.
use super::store::{BackedNode, DriverSnapshot, TakeoverBackup};
use crate::{
    v2::{
        contract::{node_sha256, sha256_hex, Code, LocalPaths, NodeState, Ownership, PathGuard},
        effective::{exec::MergeDriver, Ledger},
        git::publish::Staging,
        writer::Writer,
    },
    Result,
};
use std::{
    collections::BTreeSet,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

/// Read a single native node without following a final symlink (same semantics as A3 `Writer`).
pub fn read_node(guard: &PathGuard, path: &Path) -> Result<Option<NodeState>> {
    guard.verify_node(path)?;
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let ft = meta.file_type();
    if ft.is_symlink() {
        return Ok(Some(NodeState::Symlink {
            target: fs::read_link(path)?,
        }));
    }
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o7777
    };
    #[cfg(not(unix))]
    let mode = 0o644;
    if ft.is_dir() {
        return Ok(Some(NodeState::DirMode { mode }));
    }
    if !ft.is_file() {
        return Err(Code::OutOfScope.err("special file encountered while verifying native node"));
    }
    Ok(Some(NodeState::file_mode(fs::read(path)?, mode)))
}

pub fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// Paths of a batch, for [`read_among`].
pub fn managed(nodes: &[BackedNode]) -> BTreeSet<&Path> {
    nodes.iter().map(|n| n.path.as_path()).collect()
}

/// [`read_node`] for one of the nodes `managed`: absent while another of them above it is no
/// directory. A skill directory that is a link now still has its former files in the batch, and
/// they are never looked up through the link.
pub fn read_among(
    guard: &PathGuard,
    managed: &BTreeSet<&Path>,
    path: &Path,
) -> Result<Option<NodeState>> {
    let stands = |above: &&Path| {
        managed.contains(above) && fs::symlink_metadata(above).is_ok_and(|meta| !meta.is_dir())
    };
    match path.ancestors().skip(1).filter(stands).last() {
        // It may be seen through a link nobody follows; then nothing is known here.
        Some(above) => guard.verify_node(above).map(|()| None),
        None => read_node(guard, path),
    }
}

/// Optional read-only check on a companion repo / external driver file (e.g. fake task repo's
/// `.git/config` or merge driver script inside a temporary HOME).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverCheck {
    pub id: String,
    pub path: PathBuf,
}

/// Snapshot and verify configured `MergeDriver` scripts plus any monitored `DriverCheck` files.
/// Never touches real external repositories; all paths pass `PathGuard::verify_node`.
pub fn snapshot_drivers(
    guard: &PathGuard,
    drivers: &[MergeDriver],
    checks: &[DriverCheck],
    mut resolve_skill: impl FnMut(&str) -> Result<PathBuf>,
) -> Result<Vec<DriverSnapshot>> {
    let mut out = Vec::new();
    for driver in drivers {
        // Resolve verifies program absolute path, regular file, and exact approved sha256.
        let argv = driver.resolve(&mut resolve_skill)?;
        let program = driver
            .command
            .iter()
            .zip(argv.iter())
            .find(|(raw, _)| raw.contains("${skill_dir:"))
            .map(|(_, exp)| exp.clone())
            .unwrap_or_else(|| argv[0].clone());
        let path = PathBuf::from(&program);
        guard.verify_node(&path)?;
        out.push(DriverSnapshot {
            id: driver.id.clone(),
            path,
            sha256: driver.sha256.clone(),
        });
    }
    for check in checks {
        guard.verify_node(&check.path)?;
        let meta = fs::symlink_metadata(&check.path).map_err(|e| {
            if e.kind() == ErrorKind::NotFound {
                Code::NotFound.err("monitored merge driver file not found")
            } else {
                e.into()
            }
        })?;
        if !meta.is_file() {
            return Err(Code::Blocked.err("monitored merge driver path is not a regular file"));
        }
        let digest = sha256_hex(&fs::read(&check.path)?);
        out.push(DriverSnapshot {
            id: check.id.clone(),
            path: check.path.clone(),
            sha256: digest,
        });
    }
    out.sort_by(|a, b| (&a.id, &a.path).cmp(&(&b.id, &b.path)));
    Ok(out)
}

/// Verify every driver snapshot still has its exact pre-takeover bytes & SHA-256.
pub fn verify_drivers(guard: &PathGuard, expected: &[DriverSnapshot]) -> Result<Vec<PathBuf>> {
    let mut mismatches = Vec::new();
    for snap in expected {
        if guard.verify_node(&snap.path).is_err() {
            mismatches.push(snap.path.clone());
            continue;
        }
        match fs::symlink_metadata(&snap.path) {
            Ok(meta) if meta.is_file() => match fs::read(&snap.path) {
                Ok(bytes) if sha256_hex(&bytes) == snap.sha256 => {}
                _ => mismatches.push(snap.path.clone()),
            },
            _ => mismatches.push(snap.path.clone()),
        }
    }
    Ok(mismatches)
}

/// Verify every backed node is back at its exact pre-takeover bytes, mode, and symlink target.
pub fn verify_nodes_restored(guard: &PathGuard, nodes: &[BackedNode]) -> Result<Vec<PathBuf>> {
    let mut mismatches = Vec::new();
    let managed = managed(nodes);
    for node in nodes {
        match read_among(guard, &managed, &node.path) {
            Ok(actual) if actual == node.before => {}
            _ => mismatches.push(node.path.clone()),
        }
    }
    Ok(mismatches)
}

/// Verify every backed node matches its expected post-takeover digest (`after_sha256`), and a
/// directory its permissions.
pub fn verify_nodes_applied(guard: &PathGuard, nodes: &[BackedNode]) -> Result<Vec<PathBuf>> {
    let mut mismatches = Vec::new();
    let managed = managed(nodes);
    for node in nodes {
        match read_among(guard, &managed, &node.path) {
            Ok(actual) if node.left(&actual) => {}
            _ => mismatches.push(node.path.clone()),
        }
    }
    Ok(mismatches)
}

/// Check whether any backed node has drifted from the post-takeover state before explicit revert.
pub fn external_edits_since_takeover(
    guard: &PathGuard,
    backup: &TakeoverBackup,
) -> Result<Vec<PathBuf>> {
    verify_nodes_applied(guard, &backup.nodes)
}

/// Full verification required AFTER rollback or explicit revert, BEFORE restoring controllable
/// legacy entries: bytes, modes, symlink targets, ownership, worktree HEAD, ledger, and drivers.
pub struct RestoreCheck {
    pub mismatches: Vec<PathBuf>,
    pub reasons: Vec<String>,
}

impl RestoreCheck {
    pub fn ok(&self) -> bool {
        self.mismatches.is_empty() && self.reasons.is_empty()
    }
}

/// What [`verify_full_restore`] does not expect to be back.
pub struct Except<'a> {
    /// Files, directories and drivers the person left as they are.
    pub left: &'a BTreeSet<PathBuf>,
    /// `false` checks the batch's files and drivers only.
    pub whole: bool,
}

impl Except<'static> {
    pub fn nothing() -> Self {
        static NONE: BTreeSet<PathBuf> = BTreeSet::new();
        Self {
            left: &NONE,
            whole: true,
        }
    }
}

pub fn verify_full_restore(
    guard: &PathGuard,
    paths: &LocalPaths,
    writer: &Writer,
    staging: &Staging,
    worktree: &Path,
    backup: &TakeoverBackup,
    except: &Except,
) -> Result<RestoreCheck> {
    let expected = |path: &PathBuf| !except.left.contains(path);
    let mut mismatches = verify_nodes_restored(guard, &backup.nodes)?;
    mismatches.retain(expected);
    let mut reasons = Vec::new();
    if !mismatches.is_empty() {
        reasons
            .push("native bytes, modes, or link targets did not match pre-takeover backup".into());
    }
    let active = |o: &Ownership| -> Ownership {
        o.iter()
            .filter(|(path, frags)| !frags.is_empty() && expected(path))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    };
    if except.whole {
        let current_owned = writer.ownership()?;
        if active(&current_owned) != active(&backup.ownership_before) {
            reasons.push("recorded ownership did not return to pre-takeover state".into());
        }
        let current_head = staging.worktree_head(worktree)?;
        if current_head != backup.worktree_commit_before {
            reasons.push("active worktree HEAD did not return to pre-takeover commit".into());
        }
        match Ledger::load(paths, writer) {
            Ok(loaded) => {
                let same = node_sha256(&loaded.node) == backup.ledger_before;
                if !same && !as_before(writer, paths, backup, &loaded.ledger)? {
                    reasons.push("effective ledger did not return to pre-takeover state".into());
                    mismatches.push(Ledger::path(paths));
                }
            }
            Err(_) => {
                reasons.push("effective ledger failed trust verification after rollback".into());
                mismatches.push(Ledger::path(paths));
            }
        }
    }
    let mut driver_bad = verify_drivers(guard, &backup.drivers)?;
    driver_bad.retain(expected);
    if !driver_bad.is_empty() {
        reasons.push("merge driver digests changed unexpectedly".into());
        mismatches.extend(driver_bad);
    }
    mismatches.sort();
    mismatches.dedup();
    Ok(RestoreCheck {
        mismatches,
        reasons,
    })
}

/// Whether `now` is the ledger from before the takeover but for what is on record of released
/// secrets: that stays for every file that was not put back.
fn as_before(
    writer: &Writer,
    paths: &LocalPaths,
    backup: &TakeoverBackup,
    now: &Ledger,
) -> Result<bool> {
    let path = Ledger::path(paths);
    let mut then = match &backup.ledger_before {
        None => Ledger::parse(paths, &None)?,
        before => {
            let receipts = writer.receipts()?;
            let wrote = receipts.iter().rev().find(|r| {
                let mut all = r.entries.iter();
                all.any(|e| e.written && e.path == path && &e.before == before)
            });
            match wrote {
                Some(receipt) => Ledger::parse(paths, &writer.backed_up(&receipt.id, &path)?)?,
                None => return Ok(false),
            }
        }
    };
    then.released_secrets.clone_from(&now.released_secrets);
    Ok(&then == now)
}
