//! Where the programs Continuo starts by name (`git`, `gh`) are looked for.
//!
//! An App opened from Finder and a launchd job inherit a PATH of system directories only, so
//! the usual installation directories come after it. No shell is started and nobody's shell
//! configuration is read. What is started is the absolute path found here, never the bare name.
use crate::{v2::contract::Code, Result};
use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
};

/// Looked in after PATH, in this order.
const USUAL: [&str; 3] = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"];

fn places(path: Option<OsString>, usual: &[&str]) -> Vec<PathBuf> {
    let path = path.unwrap_or_else(|| "/usr/bin:/bin".into());
    let mut places: Vec<PathBuf> = env::split_paths(&path)
        .filter(|p| p.is_absolute())
        .collect();
    for dir in usual {
        if !places.iter().any(|p| p == Path::new(dir)) {
            places.push(dir.into());
        }
    }
    places
}

fn look(places: &[PathBuf], name: &str) -> Option<PathBuf> {
    places.iter().map(|dir| dir.join(name)).find(|p| usable(p))
}

/// The program called `name`, by its absolute path. One that somebody else could replace is
/// passed over.
pub(crate) fn find(name: &str) -> Option<PathBuf> {
    look(&places(env::var_os("PATH"), &USUAL), name)
}

/// `find` for Git, which nothing works without.
pub(crate) fn git() -> Result<PathBuf> {
    find("git").ok_or_else(|| {
        Code::GitFailed.err("no git was found that only this user or an administrator can change")
    })
}

/// PATH for a child process, so what it starts by name itself (Git a credential helper written
/// as `!gh …`) is found as well.
pub(crate) fn path() -> OsString {
    // The parts of a split PATH always join again.
    env::join_paths(places(env::var_os("PATH"), &USUAL)).unwrap_or_default()
}

/// An executable file. It, the directory it was found in and the one a link to it leads to
/// belong to this user or root, and nobody else may write to them.
#[cfg(unix)]
fn usable(program: &Path) -> bool {
    use std::{fs, os::unix::fs::MetadataExt};
    // Those who may write to what belongs to this group are administrators anyway; Homebrew
    // gives its directories to it.
    const ADMIN: Option<u32> = if cfg!(target_os = "macos") {
        Some(80)
    } else {
        None
    };
    let user = unsafe { libc::geteuid() };
    let ours = |path: &Path| {
        fs::metadata(path).is_ok_and(|m| {
            let group = m.gid() == 0 || Some(m.gid()) == ADMIN;
            (m.uid() == 0 || m.uid() == user)
                && m.mode() & 0o002 == 0
                && (m.mode() & 0o020 == 0 || group)
        })
    };
    let Ok(real) = fs::canonicalize(program) else {
        return false;
    };
    fs::metadata(&real).is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
        && ours(&real)
        && real.parent().is_some_and(ours)
        && program.parent().is_some_and(ours)
}

#[cfg(not(unix))]
fn usable(program: &Path) -> bool {
    program.is_file()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::v2::git::control::Git;
    use std::{
        ffi::OsStr,
        fs,
        os::unix::fs::{symlink, PermissionsExt},
    };

    fn mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// A directory with one program, both only this user's.
    fn dir(root: &Path, name: &str) -> PathBuf {
        let dir = root.join(name);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("paper"), "#!/bin/sh\n").unwrap();
        mode(&dir.join("paper"), 0o755);
        mode(&dir, 0o755);
        dir
    }

    #[test]
    fn a_program_outside_path_is_found_in_the_usual_places_and_path_comes_first() {
        let tmp = tempfile::tempdir().unwrap();
        let (first, usual) = (dir(tmp.path(), "first"), dir(tmp.path(), "usual"));
        let usual = [usual.to_str().unwrap()];
        // What Finder gives an App.
        let finder = "/usr/bin:/bin:/usr/sbin:/sbin";
        let found = look(&places(Some(finder.into()), &usual), "paper");
        assert_eq!(found, Some(Path::new(usual[0]).join("paper")));
        let with = env::join_paths([first.as_os_str(), OsStr::new("bin"), OsStr::new("")]);
        let all = places(Some(with.unwrap()), &usual);
        // Relative ones would mean the directory a command happens to run in.
        assert_eq!(all, [first.as_path(), Path::new(usual[0])]);
        assert_eq!(look(&all, "paper"), Some(first.join("paper")));
        assert_eq!(look(&all, "scissors"), None);
    }

    #[test]
    fn what_git_starts_by_name_is_looked_for_in_the_same_places() {
        let tmp = tempfile::tempdir().unwrap();
        // As Git runs a credential helper written as `!gh …`.
        let helper = ["-c", "alias.where=!printf %s \"$PATH\"", "where"];
        let seen = Git::default().run(tmp.path(), &helper, None).unwrap();
        let seen = String::from_utf8(seen).unwrap();
        let seen: Vec<_> = env::split_paths(&seen).collect();
        for dir in USUAL {
            assert!(seen.contains(&dir.into()), "{dir} in {seen:?}");
        }
    }

    #[test]
    fn a_program_somebody_else_could_replace_is_passed_over() {
        let tmp = tempfile::tempdir().unwrap();
        let (bad, good) = (dir(tmp.path(), "bad"), dir(tmp.path(), "good"));
        let places = [bad.clone(), good.clone()];
        let found = || look(&places, "paper").unwrap();
        assert_eq!(found(), bad.join("paper"));
        mode(&bad, 0o777);
        assert_eq!(
            found(),
            good.join("paper"),
            "a directory anyone may write to"
        );
        mode(&bad, 0o755);
        mode(&bad.join("paper"), 0o757);
        assert_eq!(found(), good.join("paper"), "a file anyone may write to");
        mode(&bad.join("paper"), 0o644);
        assert_eq!(found(), good.join("paper"), "not a program");
        // Neither does a link help, wherever it is.
        fs::remove_file(bad.join("paper")).unwrap();
        let open = dir(tmp.path(), "open");
        symlink(open.join("paper"), bad.join("paper")).unwrap();
        assert_eq!(found(), bad.join("paper"));
        mode(&open, 0o777);
        assert_eq!(found(), good.join("paper"), "a link into such a directory");
    }
}
