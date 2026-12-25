//! A Git that is killed leaves its lock files with the checkout, and no other one can move the
//! checkout until they are gone.
use super::Staging;
use crate::{
    v2::{contract::Code, git::control::holders},
    Result,
};
use serde_json::json;
use std::{
    fs, io,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

/// Those that `checkout`, `reset` and `checkout-index` take.
const LOCKS: [&str; 3] = ["index.lock", "HEAD.lock", "ORIG_HEAD.lock"];

/// For a Git that is about to end: one that only reads, or one whose service was killed.
const PATIENCE: Duration = Duration::from_secs(3);

const NEXT: &str = "wait until no Git runs in the library, or end the programs in `git`, then run \
                    sync.run: it removes the files in `paths` itself. They may be deleted by hand \
                    only when nothing that uses Git has the library open";

impl Staging {
    /// Remove the locks of `worktree` that nobody holds. The caller has the transaction lock, so
    /// Continuo starts nothing there meanwhile, and a Git that is still running, whoever started
    /// it, is seen at work in the checkout. While there is one, or when that cannot be told, they
    /// stay and the error names them. Nothing outside this repository is touched.
    pub(super) fn unlock(&self, worktree: &Path) -> Result<()> {
        let Some(name) = self.linked(worktree)? else {
            return Ok(());
        };
        let admin = self.dir.join("worktrees").join(name);
        let left = || -> Vec<PathBuf> {
            let files = LOCKS.iter().map(|lock| admin.join(lock));
            files.filter(|f| fs::symlink_metadata(f).is_ok()).collect()
        };
        if left().is_empty() {
            return Ok(());
        }
        let places = [fs::canonicalize(worktree)?, fs::canonicalize(&admin)?];
        let until = Instant::now() + PATIENCE;
        loop {
            // Looked at before the programs are: one of a program that ended in between is gone.
            let locks = left();
            let git = holders::at_work(&places);
            let why = match &git {
                Ok(git) if git.is_empty() => match locks.iter().try_for_each(remove) {
                    Ok(()) => return Ok(()),
                    Err(e) => format!("they cannot be removed: {e}"),
                },
                Ok(_) if Instant::now() < until => {
                    thread::sleep(Duration::from_millis(50));
                    continue;
                }
                Ok(_) => "a program that uses Git is or may be at work there".to_owned(),
                Err(e) => format!("the running programs cannot be listed: {e}"),
            };
            let git: Vec<_> = (git.unwrap_or_default().iter())
                .map(|git| json!({ "pid": git.pid, "name": git.name }))
                .collect();
            return Err(Code::GitFailed
                .err(format!("the library checkout is locked by Git, and {why}"))
                .details(json!({ "paths": locks, "git": git, "next": NEXT })));
        }
    }
}

fn remove(lock: &PathBuf) -> io::Result<()> {
    match fs::remove_file(lock) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}
