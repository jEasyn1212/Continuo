//! Fetching a third-party source into an isolated checkout. Nothing here is trusted or stored:
//! `prepare_import` checks origin, commit and every byte again before anything becomes a
//! snapshot. The checkout is a cache kept between a preview and its confirmation, so that
//! confirming needs no network and gets the bytes that were shown.
use super::*;
use std::{ffi::OsStr, time::Duration};

/// Which commit to look at.
pub(crate) enum Want<'a> {
    /// What the source calls its default branch now.
    Latest,
    Branch(&'a str),
    /// A full commit ID; no network when it was fetched before.
    Commit(&'a str),
}

const REF: &str = "refs/continuo/upstream";
/// The user's own SSH keys and credential helper work, a prompt never appears.
const TRANSPORT: [(&str, &str); 3] = [
    ("GIT_ASKPASS", "/usr/bin/true"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_ALLOW_PROTOCOL", "file:https:ssh"),
];
/// Files are written without the user's filters (LFS, say): the snapshot is what Git stores.
const PLAIN: [(&str, &str); 3] = [
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_ALLOW_PROTOCOL", ""),
];

fn place(paths: &LocalPaths, repo: &str) -> PathBuf {
    paths
        .vendor_cache()
        .join(&sha256_hex(repo.as_bytes())[..16])
}

/// Forget the isolated checkout of `repo`.
pub(crate) fn discard(guard: &PathGuard, paths: &LocalPaths, repo: &str) -> Result<()> {
    let dir = place(paths, repo);
    guard.verify(&dir)?;
    match fs::remove_dir_all(&dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Check out the wanted commit of `repo`, reached at `url`; returns the checkout and its commit.
pub(crate) fn fetch(
    guard: &PathGuard,
    paths: &LocalPaths,
    repo: &str,
    url: &str,
    want: &Want<'_>,
) -> Result<(PathBuf, String)> {
    let dir = place(paths, repo);
    let git = Git::new(Duration::from_secs(300), 8 * 1024 * 1024);
    let run = |args: &[&str], env: &[(&str, &str)]| {
        let env: Vec<(&str, &OsStr)> = env.iter().map(|(k, v)| (*k, OsStr::new(*v))).collect();
        git.run_env(&dir, args, None, &env)
    };
    guard.create_dir_all(&dir)?;
    if !dir.join(".git").is_dir() {
        run(&["init", "--quiet", "--template="], &PLAIN)?;
    }
    run(&["config", "--local", "remote.origin.url", repo], &PLAIN)?;
    let resolve = |name: &str| -> Option<String> {
        let name = format!("{name}^{{commit}}");
        let out = run(&["rev-parse", "--verify", "--quiet", &name], &PLAIN).ok()?;
        Some(String::from_utf8_lossy(&out).trim().to_owned())
    };
    let get = |shallow: bool, refspec: &str| {
        let mut args = vec!["-c", "http.followRedirects=false", "fetch", "--quiet"];
        if shallow {
            args.push("--depth=1");
        }
        args.extend([
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            "--refmap=",
            "--",
            url,
            refspec,
        ]);
        run(&args, &TRANSPORT).map_err(|e| {
            let error = Code::GitFailed.err(
                "could not fetch the source of this skill; the stored snapshot is untouched and \
                 keeps working",
            );
            match e.details {
                Some(details) => error.details(details),
                None => error,
            }
        })
    };
    let commit = match want {
        Want::Commit(commit) => {
            if !oid(commit) {
                return Err(Code::InvalidParams.err("commit must be a full commit ID"));
            }
            if resolve(commit).is_none() && get(true, &format!("+{commit}:{REF}")).is_err() {
                // Some servers only hand out what a branch names.
                get(false, "+refs/heads/*:refs/continuo/heads/*")?;
            }
            resolve(commit)
                .ok_or_else(|| Code::NotFound.err("the source no longer has this commit"))?
        }
        Want::Latest | Want::Branch(_) => {
            let from = match want {
                Want::Branch(name) => {
                    if run(&["check-ref-format", "--branch", name], &PLAIN).is_err() {
                        return Err(Code::InvalidParams.err("not a branch name"));
                    }
                    format!("refs/heads/{name}")
                }
                _ => "HEAD".into(),
            };
            get(true, &format!("+{from}:{REF}"))?;
            resolve(REF).ok_or_else(|| Code::NotFound.err("the source has no commit"))?
        }
    };
    run(
        &["checkout", "--quiet", "--force", "--detach", &commit],
        &PLAIN,
    )?;
    run(&["clean", "-ffdxq"], &PLAIN)?;
    Ok((dir, commit))
}
