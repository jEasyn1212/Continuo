//! Where Continuo looks for the programs it starts by name, and when it may run one. Never at a
//! place the data repository, a manifest or a profile names, and what is started is the absolute
//! path found here, never the bare name.
//!
//! An agent asked for its version is looked for in fixed places only ([`Programs`]). Git and
//! `gh` ([`find`]) are the person's tools: what their PATH has comes first. But an App opened
//! from Finder and a launchd job inherit a PATH of system directories only, so the usual
//! installation directories come after it. No shell is started and nobody's shell configuration
//! is read.
use crate::{
    v2::contract::{paths::login_home, Code},
    Result,
};
use std::{
    env,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

/// Below HOME.
const OWN: &str = ".local/bin";
/// Shared by every account of this machine: Homebrew on Apple silicon, and everything else.
const SHARED: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

/// Where Git and `gh` are looked for after PATH, in this order.
const USUAL: [&str; 3] = [SHARED[0], SHARED[1], "/usr/bin"];

/// What looking for a program came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Program {
    /// None of the places has anything of that name.
    Missing,
    /// It is there, but it may not be run: `why`, in the words a person reads.
    Refused { path: PathBuf, why: &'static str },
    /// It may be run as `path`, the name it was found under.
    Found { path: PathBuf },
}

/// The places of one machine, in the order they are looked at.
#[derive(Debug, Clone)]
pub struct Programs {
    places: Vec<PathBuf>,
}

impl Programs {
    /// `~/.local/bin`, then the shared places. Those belong to the real machine: a HOME that is
    /// not the one of this account (a test, a rehearsal) does not have them.
    pub fn of(home: &Path) -> Self {
        let shared = SHARED.iter().filter(|_| login_home(home));
        Self::with_shared(home, shared.map(PathBuf::from))
    }

    /// With other directories in the place of the shared ones.
    pub fn with_shared(home: &Path, shared: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut places = vec![home.join(OWN)];
        places.extend(shared);
        Self { places }
    }

    /// The first place that has `name` decides, also when it may not be run there: it is the one
    /// a shell would start as well.
    pub fn find(&self, name: &str) -> Program {
        for place in &self.places {
            let path = place.join(name);
            match path.symlink_metadata() {
                Err(e) if absent(&e) => continue,
                Err(_) => return refused(path, "看不到它"),
                Ok(_) => {}
            }
            return match trusted(&path) {
                Ok(()) => Program::Found { path },
                Err(why) => refused(path, why),
            };
        }
        Program::Missing
    }

    /// `PATH` for a program that was found: the system's own directories, and the shared ones
    /// nobody else can write into, where a launcher finds what it was installed with.
    pub fn path(&self) -> String {
        let shared = self.places.iter().skip(1);
        let shared = shared.filter(|dir| dir.canonicalize().is_ok_and(|d| private(&d)));
        let dirs = ["/usr/bin", "/bin"].map(PathBuf::from).into_iter();
        let dirs: Vec<String> = dirs
            .chain(shared.cloned())
            .filter_map(|dir| dir.into_os_string().into_string().ok())
            .collect();
        dirs.join(":")
    }
}

fn tools(path: Option<OsString>, usual: &[&str]) -> Vec<PathBuf> {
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
    let mut all = places.iter().map(|dir| dir.join(name));
    all.find(|p| trusted(p).is_ok())
}

/// Git or `gh`, by its absolute path. One that somebody else could replace is passed over.
pub(crate) fn find(name: &str) -> Option<PathBuf> {
    look(&tools(env::var_os("PATH"), &USUAL), name)
}

/// [`find`] for Git, which nothing works without.
pub(crate) fn git() -> Result<PathBuf> {
    find("git").ok_or_else(|| {
        Code::GitFailed.err("no git was found that only this user or an administrator can change")
    })
}

/// PATH for Git and `gh`, so what they start by name themselves (Git a credential helper written
/// as `!gh …`) is found as well.
pub(crate) fn path() -> OsString {
    // The parts of a split PATH always join again.
    env::join_paths(tools(env::var_os("PATH"), &USUAL)).unwrap_or_default()
}

fn refused(path: PathBuf, why: &'static str) -> Program {
    Program::Refused { path, why }
}

pub(crate) fn absent(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// Every link on the way and the file at its end lie where only this user, root and the
/// administrators can put something else, and the file is this user's or root's, written by
/// nobody else.
#[cfg(unix)]
fn trusted(path: &Path) -> std::result::Result<(), &'static str> {
    use std::os::unix::fs::MetadataExt;
    const LOST: &str = "它是一条断掉的链接";
    let mut at = path.to_path_buf();
    // As many links as the system itself follows.
    for _ in 0..32 {
        let (Some(dir), Some(name)) = (at.parent(), at.file_name()) else {
            return Err(LOST);
        };
        let dir = dir.canonicalize().map_err(|_| LOST)?;
        if !private(&dir) {
            return Err("别人也能改它所在的文件夹");
        }
        let here = dir.join(name);
        let meta = here.symlink_metadata().map_err(|_| LOST)?;
        if meta.is_symlink() {
            at = dir.join(fs::read_link(&here).map_err(|_| LOST)?);
            continue;
        }
        return match () {
            _ if !meta.is_file() => Err("它不是一个文件"),
            _ if !own(meta.uid()) => Err("它不属于你，也不属于系统"),
            _ if meta.mode() & 0o022 != 0 => Err("别人也能改它"),
            _ if meta.mode() & 0o111 == 0 => Err("它没有执行权限"),
            _ => Ok(()),
        };
    }
    Err(LOST)
}

#[cfg(not(unix))]
fn trusted(_: &Path) -> std::result::Result<(), &'static str> {
    Err("这个系统上还不能核对它")
}

#[cfg(unix)]
fn own(uid: u32) -> bool {
    uid == 0 || uid == unsafe { libc::geteuid() }
}

/// Nobody else can swap what is in `dir`, a physical path, nor a directory above it. Homebrew
/// lets the administrators write into its directories; they can become root anyway. With the
/// sticky bit only the owner of an entry can swap it.
#[cfg(unix)]
fn private(dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let administrators = |gid| gid == 0 || (cfg!(target_os = "macos") && gid == 80);
    dir.ancestors().all(|dir| {
        dir.symlink_metadata().is_ok_and(|meta| {
            let others = match meta.mode() {
                mode if mode & 0o1000 != 0 => false,
                mode if mode & 0o002 != 0 => true,
                mode => mode & 0o020 != 0 && !administrators(meta.gid()),
            };
            own(meta.uid()) && !others
        })
    })
}

#[cfg(not(unix))]
fn private(_: &Path) -> bool {
    false
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::v2::git::control::Git;
    use std::{
        ffi::OsStr,
        os::unix::fs::{symlink, PermissionsExt},
    };

    fn mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn program(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "#!/bin/sh\n").unwrap();
        mode(path, 0o755);
    }

    #[test]
    fn the_first_place_that_has_it_decides_and_the_file_behind_a_link_counts() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (home, brew) = (root.join("home"), root.join("brew/bin"));
        fs::create_dir_all(&brew).unwrap();
        fs::create_dir_all(&home).unwrap();
        let programs = Programs::with_shared(&home, [brew.clone()]);
        let find = || programs.find("tool");
        let found = |path: &Path| Program::Found { path: path.into() };
        let why = || match find() {
            Program::Refused { why, .. } => why,
            other => panic!("{other:?}"),
        };
        assert_eq!(find(), Program::Missing);

        // As Homebrew has it: a relative link into another directory.
        let shared = brew.join("tool");
        let cellar = root.join("brew/Cellar/tool/1.0/bin/tool");
        program(&cellar);
        symlink("../Cellar/tool/1.0/bin/tool", &shared).unwrap();
        assert_eq!(find(), found(&shared));
        assert!(programs.path().ends_with(brew.to_str().unwrap()));

        // The file itself.
        for (bits, says) in [(0o775, "别人也能改它"), (0o644, "它没有执行权限")] {
            mode(&cellar, bits);
            assert_eq!(why(), says);
        }
        mode(&cellar, 0o755);

        // What could be swapped for something else: the link, or the file at its end.
        for dir in [&brew, &root.join("brew/Cellar/tool")] {
            mode(dir, 0o777);
            assert_eq!(why(), "别人也能改它所在的文件夹");
            mode(dir, 0o755);
        }
        mode(&brew, 0o777);
        assert_eq!(programs.path(), "/usr/bin:/bin");
        mode(&brew, 0o755);

        // The person's own comes first, whatever it is.
        let own = home.join(".local/bin/tool");
        fs::create_dir_all(own.parent().unwrap()).unwrap();
        symlink("nowhere", &own).unwrap();
        assert_eq!(why(), "它是一条断掉的链接");
        fs::remove_file(&own).unwrap();
        symlink("tool", &own).unwrap();
        assert_eq!(why(), "它是一条断掉的链接", "a circle");
        fs::remove_file(&own).unwrap();
        fs::create_dir(&own).unwrap();
        assert_eq!(why(), "它不是一个文件");
        fs::remove_dir(&own).unwrap();
        program(&own);
        assert_eq!(find(), found(&own));
    }

    #[test]
    fn a_home_of_a_test_never_reaches_the_programs_of_this_machine() {
        let tmp = tempfile::tempdir().unwrap();
        let programs = Programs::of(tmp.path());
        assert_eq!(programs.places, [tmp.path().join(".local/bin")]);
        assert_eq!(programs.path(), "/usr/bin:/bin");
    }

    /// A directory with one program, both only this user's.
    fn dir(root: &Path, name: &str) -> PathBuf {
        let dir = root.join(name);
        program(&dir.join("paper"));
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
        let found = look(&tools(Some(finder.into()), &usual), "paper");
        assert_eq!(found, Some(Path::new(usual[0]).join("paper")));
        let with = env::join_paths([first.as_os_str(), OsStr::new("bin"), OsStr::new("")]);
        let all = tools(Some(with.unwrap()), &usual);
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
