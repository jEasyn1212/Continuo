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
    Tag(&'a str),
    /// A full commit ID; no network when it was fetched before.
    Commit(&'a str),
}

const REF: &str = "refs/continuo/upstream";
/// The user's own SSH keys and credential helper work, a prompt never appears: not Git's, and
/// not the window of a helper that would like to sign somebody in.
const TRANSPORT: [(&str, &str); 5] = [
    ("GIT_ASKPASS", "/usr/bin/true"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GCM_INTERACTIVE", "never"),
    ("GH_PROMPT_DISABLED", "1"),
    ("GIT_ALLOW_PROTOCOL", "file:https:ssh"),
];
/// Files are written without the user's filters (LFS, say): the snapshot is what Git stores.
const PLAIN: [(&str, &str); 3] = [
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_ALLOW_PROTOCOL", ""),
];
/// A source is somebody else's server: no other address, and none of the headers the person has
/// set for every server. One set for this address alone still goes there.
const FOREIGN: [&str; 4] = [
    "-c",
    "http.followRedirects=false",
    "-c",
    "http.extraHeader=",
];
/// Beats every `.gitattributes` in the source: files are checked out as they are stored, with
/// other line ends, encodings, keywords and filters switched off.
const ATTRIBUTES: &str = "* -text !eol !ident !filter !working-tree-encoding\n";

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

/// Forget the checkouts nobody fetched into for a day, all but the one of `repo`: what was only
/// looked at is not kept.
pub(crate) fn sweep(guard: &PathGuard, paths: &LocalPaths, repo: &str) {
    let keep = place(paths, repo);
    if guard.verify(&keep).is_err() {
        return;
    }
    let old = |dir: &Path| {
        let used = fs::metadata(dir.join(".git/info/attributes")).and_then(|m| m.modified());
        used.is_ok_and(|at| {
            at.elapsed()
                .is_ok_and(|age| age > Duration::from_secs(24 * 60 * 60))
        })
    };
    for entry in fs::read_dir(paths.vendor_cache()).into_iter().flatten() {
        let Ok(entry) = entry else { continue };
        if entry.path() != keep && entry.file_type().is_ok_and(|t| t.is_dir()) && old(&entry.path())
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// What a source calls something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Named {
    Branch(String),
    Tag(String),
}

/// The branches and tags of the source at `url`. Nothing is fetched.
pub(crate) fn branches(guard: &PathGuard, paths: &LocalPaths, url: &str) -> Result<Vec<Named>> {
    let dir = paths.vendor_cache();
    guard.create_dir_all(&dir)?;
    let mut args = FOREIGN.to_vec();
    args.extend([
        "ls-remote",
        "--quiet",
        "--heads",
        "--tags",
        "--refs",
        "--",
        url,
    ]);
    let env = TRANSPORT.map(|(k, v)| (k, OsStr::new(v)));
    let out =
        Git::new(Duration::from_secs(60), 8 * 1024 * 1024).run_env(&dir, &args, None, &env)?;
    Ok(String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|line| {
            let name = line.split_once('\t')?.1;
            match name.strip_prefix("refs/heads/") {
                Some(name) => Some(Named::Branch(name.to_owned())),
                None => Some(Named::Tag(name.strip_prefix("refs/tags/")?.to_owned())),
            }
        })
        .collect())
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
    fs::create_dir_all(dir.join(".git/info"))?;
    fs::write(dir.join(".git/info/attributes"), ATTRIBUTES)?;
    let resolve = |name: &str| -> Option<String> {
        let name = format!("{name}^{{commit}}");
        let out = run(&["rev-parse", "--verify", "--quiet", &name], &PLAIN).ok()?;
        Some(String::from_utf8_lossy(&out).trim().to_owned())
    };
    let get = |shallow: bool, refspec: &str| {
        let mut args = FOREIGN.to_vec();
        args.extend(["fetch", "--quiet"]);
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
            // Stopped by the person: that is no failure of the source.
            if !Code::GitFailed.is(&e) {
                return e;
            }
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
        Want::Latest | Want::Branch(_) | Want::Tag(_) => {
            let from = match want {
                Want::Tag(name) => {
                    if !format_v1::git_branch(name) {
                        return Err(Code::InvalidParams.err("not a tag name"));
                    }
                    format!("refs/tags/{name}")
                }
                Want::Branch(name) => {
                    if !format_v1::git_branch(name) {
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
