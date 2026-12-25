//! Host-only installation discovery. No Python imports, PATH lookup, or commands
//! supplied by a manifest, the data repository or a selected profile.
use super::HostView;
use crate::v2::{
    adapter::manifest::version::Version,
    contract::{cancel, NodeKind, PathGuard, PathScope, ReadOnlyView},
    programs::{Program, Programs},
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// What asking an agent for its version came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Version(String),
    /// Nothing trusted to ask, or it answered with something that is not a version.
    Unknown,
    /// It is there and was asked, but did not answer: too slow, failed, or could not start.
    /// Says nothing about its version, so nobody may take it for `Unknown`.
    Silent(&'static str),
}

/// Where the version of an agent comes from.
pub(super) enum Source {
    /// Known without running anything.
    Said(Answer),
    Ask(Question),
}

impl From<Option<String>> for Source {
    fn from(version: Option<String>) -> Self {
        Source::Said(version.map_or(Answer::Unknown, Answer::Version))
    }
}

/// `<program> --version`, not yet asked.
#[derive(Clone)]
pub(super) struct Question {
    program: PathBuf,
    /// PATH while it runs.
    search: String,
    /// Points the program at a throwaway configuration.
    home_var: &'static str,
    /// What its first line may say before the version.
    names: &'static [&'static str],
    /// A directory whose code the program may run instead of having its own.
    code: Option<PathBuf>,
}

/// What a program was when it answered: the file, and the code it runs where that is somewhere
/// else. While it stays the same, so does the version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Basis {
    /// Where it was found.
    program: PathBuf,
    files: Vec<(PathBuf, Option<[i128; 5]>)>,
    commit: Option<String>,
}

impl Question {
    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn put(&self, patience: Duration) -> Answer {
        let said = |line: &str| {
            let mut names = self.names.iter();
            let bare = names.find_map(|name| line.strip_prefix(name));
            release(bare.unwrap_or(line).split_whitespace().next()?)
        };
        match launcher_line(&self.program, &self.search, self.home_var, patience) {
            Ok(Said::All(line)) => line
                .and_then(|line| said(&line))
                .map_or(Answer::Unknown, Answer::Version),
            // Slow with the rest, but the version is there: Hermes looks for updates after it.
            Ok(Said::Part(line)) => line
                .and_then(|line| said(&line))
                .map_or(Answer::Silent(TIMEOUT), Answer::Version),
            Err(why) => Answer::Silent(why),
        }
    }

    /// `None` when a later version could look the same from here: a script that starts something
    /// else, or code that is no Git checkout.
    pub fn basis(&self) -> Option<Basis> {
        let (basis, whole) = self.look();
        whole.then_some(basis)
    }

    /// The program as it is now, without running it, and whether that is all its version can
    /// depend on. Takes a moment only, so it can be done under the lock.
    pub fn look(&self) -> (Basis, bool) {
        let mut basis = Basis {
            program: self.program.clone(),
            files: Vec::new(),
            commit: None,
        };
        let whole = self.look_into(&mut basis).unwrap_or(false);
        (basis, whole)
    }

    fn look_into(&self, basis: &mut Basis) -> Option<bool> {
        let real = self.program.canonicalize().ok()?;
        let file = stat(&real);
        basis.files.push((real.clone(), file));
        file?;
        let start = first_bytes(&real)?;
        let code = self.code.as_ref().filter(|root| {
            root.canonicalize().is_ok_and(|root| real.starts_with(root))
                || start.starts_with(b"#!")
                    && String::from_utf8_lossy(&start).contains(&format!("{}/", root.display()))
        });
        let Some(root) = code else {
            return Some(executable(&start) && !super::stopped::forwards(&self.program));
        };
        // The version files next to the code, and where Git keeps the tags the version may be
        // counted from.
        let beside = FILES.iter().chain(&[".git/packed-refs", ".git/refs/tags"]);
        basis
            .files
            .extend(beside.map(|file| root.join(file)).map(|path| {
                let now = stat(&path);
                (path, now)
            }));
        basis.commit = commit(root);
        Some(basis.commit.is_some())
    }
}

/// Which file it is and when it last changed.
#[cfg(not(unix))]
fn stat(_: &Path) -> Option<[i128; 5]> {
    None
}

#[cfg(unix)]
fn stat(path: &Path) -> Option<[i128; 5]> {
    use std::os::unix::fs::MetadataExt;
    let meta = path.metadata().ok()?;
    let at = |s: i64, ns: i64| i128::from(s) * 1_000_000_000 + i128::from(ns);
    Some([
        meta.dev().into(),
        meta.ino().into(),
        meta.size().into(),
        at(meta.mtime(), meta.mtime_nsec()),
        at(meta.ctime(), meta.ctime_nsec()),
    ])
}

fn first_bytes(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut start = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(4096).read_to_end(&mut start).ok()?;
    Some(start)
}

/// Mach-O, alone or for several processors, or ELF.
fn executable(start: &[u8]) -> bool {
    const KINDS: [&[u8]; 3] = [
        &[0xcf, 0xfa, 0xed, 0xfe],
        &[0xca, 0xfe, 0xba, 0xbe],
        b"\x7fELF",
    ];
    KINDS.iter().any(|kind| start.starts_with(kind))
}

/// The commit checked out in `root`, read without running Git. `None` when it is no plain
/// checkout.
fn commit(root: &Path) -> Option<String> {
    let hash = |text: &str| {
        let text = text.trim();
        let hex = text.bytes().all(|b| b.is_ascii_hexdigit());
        (hex && matches!(text.len(), 40 | 64)).then(|| text.to_owned())
    };
    let git = root.join(".git");
    let read = |name: &str| std::fs::read_to_string(git.join(name)).ok();
    let head = read("HEAD")?;
    let Some(name) = head.trim().strip_prefix("ref: ") else {
        return hash(&head);
    };
    let plain = name.starts_with("refs/heads/") && !name.split('/').any(|part| part == "..");
    if !plain {
        return None;
    }
    if let Some(loose) = read(name) {
        return hash(&loose);
    }
    read("packed-refs")?.lines().find_map(|line| {
        let (id, of) = line.split_once(' ')?;
        (of == name).then(|| hash(id))?
    })
}

/// Hermes: the program says its version. It is mostly installed from its source, where the files
/// beside the code that name a version are often one behind or ahead, so they count only when
/// there is no program at all.
pub(super) fn hermes(guard: &PathGuard, programs: &Programs) -> Source {
    let home = guard.home();
    let root = home.join(HERMES);
    match program(guard, programs, "hermes") {
        Ok(Some(program)) => {
            let code = guard.verify(&root).is_ok().then_some(root);
            Source::Ask(ask_hermes(program, programs.path(), code))
        }
        Ok(None) => {
            let there = guard.verify(&root).ok();
            there.and_then(|_| metadata(home)).into()
        }
        Err(Unusable) => Source::Said(Answer::Unknown),
    }
}

/// Where Hermes installs itself below HOME.
const HERMES: &str = ".hermes/hermes-agent";
/// What the npm packages are called.
const CLAUDE: &str = "@anthropic-ai/claude-code";
const CODEX: &str = "@openai/codex";
const CLAUDE_PACKAGES: [&str; 2] = [
    ".local/lib/node_modules/@anthropic-ai/claude-code",
    ".npm-global/lib/node_modules/@anthropic-ai/claude-code",
];

/// Where a per-user npm install of the Codex CLI keeps its package (prefix under HOME only).
const CODEX_PACKAGES: [&str; 2] = [
    ".local/lib/node_modules/@openai/codex",
    ".npm-global/lib/node_modules/@openai/codex",
];

/// The name an agent's program is started by, and where below HOME an installation keeps its
/// package: what of an agent can be on this machine besides its configuration.
pub(super) fn installs(agent: &str) -> Option<(&'static str, &'static [&'static str])> {
    Some(match agent {
        "claude-code" => ("claude", &CLAUDE_PACKAGES),
        "codex" => ("codex", &CODEX_PACKAGES),
        "hermes" => ("hermes", &[HERMES]),
        _ => return None,
    })
}

/// What an agent leaves in its configuration directory by running, besides the files an adapter
/// reads: sign-in, settings, conversations. Only whether they are there is ever looked at.
pub(super) fn traces(agent: &str) -> &'static [&'static str] {
    match agent {
        "claude-code" => &[
            "settings.json",
            "projects",
            "local/claude",
            ".credentials.json",
            "history.jsonl",
        ],
        "codex" => &["auth.json", "sessions", "history.jsonl"],
        "hermes" => &[".env", "state.db", "auth.json", "sessions"],
        _ => &[],
    }
}

/// The first place that has the program has one that may not be run. It is the one a shell
/// would start, so its version is not known, whatever else of the agent lies around.
struct Unusable;

/// The program to ask; `None` when no place has one.
fn program(
    guard: &PathGuard,
    programs: &Programs,
    name: &str,
) -> Result<Option<PathBuf>, Unusable> {
    let path = match programs.find(name) {
        Program::Found { path } => path,
        Program::Missing => return Ok(None),
        Program::Refused { .. } => return Err(Unusable),
    };
    // Nothing out of a 0.7 directory, whatever leads there.
    let real = path.canonicalize().map_err(|_| Unusable)?;
    guard.refuse(&real).map_err(|_| Unusable)?;
    Ok(Some(path))
}

/// Codex CLI, installed and asked like Claude Code ([`by_npm_or_alone`]). An unknown version
/// keeps every Codex landing read-only.
pub(super) fn codex(guard: &PathGuard, programs: &Programs) -> Source {
    let npm = (CODEX, &CODEX_PACKAGES[..]);
    by_npm_or_alone(guard, programs, "codex", npm, ask_codex)
}

/// Claude Code ([`by_npm_or_alone`]).
pub(super) fn claude(guard: &PathGuard, programs: &Programs) -> Source {
    let npm = (CLAUDE, &CLAUDE_PACKAGES[..]);
    by_npm_or_alone(guard, programs, "claude", npm, ask_claude)
}

/// The version of the program `name` in use. It is installed in one of two ways: by npm, whose
/// link leads into the package, or as one executable of its own. The package the program lies
/// in says its version; otherwise the program does. A package below HOME counts only when there
/// is no program at all, because it stays behind when somebody changes from npm to the
/// executable. Nothing on PATH and nothing a manifest, the data repository or a profile names
/// is ever run.
fn by_npm_or_alone(
    guard: &PathGuard,
    programs: &Programs,
    name: &str,
    (npm, below_home): (&str, &[&str]),
    ask: fn(PathBuf, String) -> Question,
) -> Source {
    let program = match program(guard, programs, name) {
        Ok(Some(program)) => program,
        Ok(None) => return packaged(guard, below_home, npm).into(),
        Err(Unusable) => return Source::Said(Answer::Unknown),
    };
    let around = program.canonicalize().ok().and_then(|real| {
        let root = real.ancestors().find(|dir| dir.ends_with(npm))?;
        package(root, npm)
    });
    match around {
        Some(version) => Source::Said(Answer::Version(version)),
        None => Source::Ask(ask(program, programs.path())),
    }
}

/// What the first of the npm packages below HOME says that is the one called `name`.
fn packaged(guard: &PathGuard, roots: &[&str], name: &str) -> Option<String> {
    roots.iter().find_map(|root| {
        let root = guard.home().join(root);
        guard.verify(&root).ok()?;
        package(&root, name)
    })
}

/// The version the npm package in `root` says, when it is the one called `name`.
fn package(root: &Path, name: &str) -> Option<String> {
    let view = HostView::open(&[PathScope::new(root).file("package.json")], &[]).ok()?;
    let path = root.join("package.json");
    let stat = view.stat(&path).ok()??;
    if stat.kind != NodeKind::File || stat.len > 256 * 1024 {
        return None;
    }
    let doc: serde_json::Value = serde_json::from_slice(&view.read(&path).ok()??).ok()?;
    if doc.get("name")?.as_str()? != name {
        return None;
    }
    release(doc.get("version")?.as_str()?)
}

/// `x.y.z`, with or without a `v`. What comes after a `+` says which build it is, not another
/// version (semver 10): a Hermes from its source is `v0.22.5+19732.ga428f53`.
fn release(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let raw = raw.strip_prefix('v').unwrap_or(raw);
    let raw = match raw.split_once('+') {
        Some((raw, build)) => {
            let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
            let named = |part: &str| !part.is_empty() && part.bytes().all(plain);
            build.split('.').all(named).then_some(raw)?
        }
        None => raw,
    };
    if raw.split('.').count() != 3 || !raw.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let version = Version::parse(raw)?;
    Some(format!(
        "{}.{}.{}",
        version.major, version.minor, version.patch
    ))
}

/// The files of a Hermes installation that say its version.
const FILES: [&str; 4] = [
    "install-stamp.json",
    "VERSION",
    "hermes_cli/__init__.py",
    "pyproject.toml",
];

fn metadata(home: &Path) -> Option<String> {
    // Use the device installation, never the root supplied to local.scan.
    let root = HERMES;
    let scope = FILES.iter().fold(PathScope::new(home), |scope, file| {
        scope.file(format!("{root}/{file}"))
    });
    let view = HostView::open(&[scope], &[]).ok()?;
    FILES.iter().find_map(|file| {
        let path = home.join(root).join(file);
        let stat = view.stat(&path).ok()??;
        if stat.kind != NodeKind::File || stat.len > 256 * 1024 {
            return None;
        }
        let text = String::from_utf8(view.read(&path).ok()??).ok()?;
        match *file {
            "install-stamp.json" => {
                let doc: serde_json::Value = serde_json::from_str(&text).ok()?;
                release(doc.get("baseVersion")?.as_str()?)
            }
            "VERSION" => release(&text),
            "hermes_cli/__init__.py" => text.lines().find_map(|line| {
                let (name, value) = line.split_once('=')?;
                if name.trim_end() != "__version__" {
                    return None;
                }
                release(value.trim().trim_matches(['\'', '"']))
            }),
            "pyproject.toml" => {
                let doc: toml::Value = toml::from_str(&text).ok()?;
                let project = doc.get("project")?;
                if project.get("name")?.as_str()? != "hermes-agent" {
                    return None;
                }
                release(project.get("version")?.as_str()?)
            }
            _ => None,
        }
    })
}

fn ask_hermes(program: PathBuf, search: String, code: Option<PathBuf>) -> Question {
    Question {
        program,
        search,
        home_var: "HERMES_HOME",
        names: &["Hermes Agent ", "Hermes ", "hermes "],
        code,
    }
}

/// `2.1.143 (Claude Code)`.
fn ask_claude(program: PathBuf, search: String) -> Question {
    Question {
        program,
        search,
        home_var: "CLAUDE_CONFIG_DIR",
        names: &[],
        code: None,
    }
}

fn ask_codex(program: PathBuf, search: String) -> Question {
    Question {
        program,
        search,
        home_var: "CODEX_HOME",
        names: &["codex-cli ", "codex "],
        code: None,
    }
}

/// It ran out of time.
pub(super) const TIMEOUT: &str = "timeout";
/// Nobody waits for the answer any more: the call it was for was cancelled.
pub(super) const CANCELLED: &str = "cancelled";

/// The first line a program printed, if it printed one.
enum Said {
    All(Option<String>),
    /// It was still running when its time was over; only a line it had finished counts.
    Part(Option<String>),
}

/// First line `<program> --version` prints, run with `search` as PATH, nothing else of the
/// environment and a throwaway HOME (and `<home_var>`), killed as a process group after
/// `patience`. It is left to finish until then: a program that looks for updates may be in the
/// middle of something. `Err` when it failed, or the call was cancelled.
#[cfg(unix)]
fn launcher_line(
    program: &Path,
    search: &str,
    home_var: &str,
    patience: Duration,
) -> std::result::Result<Said, &'static str> {
    use std::{
        io::{ErrorKind, Read},
        os::{fd::AsRawFd, unix::process::CommandExt},
        process::{Child, Command, Stdio},
        time::Instant,
    };
    const PAUSE: Duration = Duration::from_millis(10);
    const FAILED: &str = "failed";
    let end = |child: &mut Child| {
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        let _ = child.kill();
        let _ = child.wait();
    };
    let temp = tempfile::tempdir().map_err(|_| FAILED)?;
    let start = Instant::now();
    let mut child = loop {
        let started = Command::new(program)
            .arg("--version")
            .env_clear()
            .env("HOME", temp.path())
            .env(home_var, temp.path())
            .env("PATH", search)
            .current_dir(temp.path())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn();
        match started {
            Ok(child) => break child,
            // Still being written, by an update for example: it runs once that is done.
            Err(e) if e.kind() == ErrorKind::ExecutableFileBusy && start.elapsed() < patience => {
                std::thread::sleep(PAUSE)
            }
            Err(_) => return Err(FAILED),
        }
    };
    let finished = loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break true,
            Ok(Some(_)) => return Err(FAILED),
            Ok(None) if cancel::cancelled() => {
                end(&mut child);
                return Err(CANCELLED);
            }
            Ok(None) if start.elapsed() < patience => std::thread::sleep(PAUSE),
            _ => {
                end(&mut child);
                break false;
            }
        }
    };
    // Everything the launcher printed is in the pipe by now. Another process may still hold the
    // other end, so the end of what there is to read is the end, whether or not it is closed.
    let mut stdout = child.stdout.take().ok_or(FAILED)?;
    if unsafe { libc::fcntl(stdout.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
        return Err(FAILED);
    }
    let mut text = Vec::new();
    match stdout.by_ref().take(4097).read_to_end(&mut text) {
        Err(e) if e.kind() != ErrorKind::WouldBlock => return Err(FAILED),
        _ => {}
    }
    let first = |text: &str| Some(text.lines().next()?.trim().to_owned());
    if finished {
        let text = (text.len() <= 4096).then_some(text);
        let text = text.and_then(|text| String::from_utf8(text).ok());
        return Ok(Said::All(text.and_then(|text| first(&text))));
    }
    let line = text
        .iter()
        .position(|b| *b == b'\n')
        .map(|end| &text[..end]);
    let line = line.and_then(|line| std::str::from_utf8(line).ok());
    Ok(Said::Part(line.and_then(first)))
}

#[cfg(not(unix))]
fn launcher_line(
    _: &Path,
    _: &str,
    _: &str,
    _: Duration,
) -> std::result::Result<Said, &'static str> {
    Ok(Said::All(None))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{symlink, PermissionsExt},
        time::Instant,
    };

    /// Longer than any launcher here needs, however busy the machine is.
    const LONG: Duration = Duration::from_secs(60);

    fn said(version: &str) -> Answer {
        Answer::Version(version.to_owned())
    }

    fn launcher(home: &Path, name: &str, script: &str) -> PathBuf {
        let bin = home.join(".local/bin");
        fs::create_dir_all(&bin).unwrap();
        let program = bin.join(name);
        fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
        mode(&program, 0o700);
        program
    }

    impl Source {
        fn within(self, patience: Duration) -> Answer {
            match self {
                Source::Said(answer) => answer,
                Source::Ask(question) => question.put(patience),
            }
        }
    }

    fn guard(home: &Path) -> PathGuard {
        let legacy = crate::v2::contract::LegacyDirs::new(home, None);
        PathGuard::new(home.to_path_buf(), legacy).unwrap()
    }

    type Find = fn(&PathGuard, &Programs) -> Source;

    /// What the launcher in this HOME says.
    fn asked(home: &Path, find: Find, patience: Duration) -> Answer {
        find(&guard(home), &Programs::of(home)).within(patience)
    }

    fn mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Whatever has the name counts, also what nobody would run.
    #[test]
    fn only_a_place_with_nothing_in_it_says_that_an_agent_is_not_there() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, brew) = (tmp.path().join("home"), tmp.path().join("brew"));
        fs::create_dir(&home).unwrap();
        let probes = super::super::Probes::default().looking_in([brew.clone()]);
        let host = super::super::AdapterHost::new(&home).with_probes(probes);
        for agent in ["claude-code", "codex", "hermes"] {
            let (name, packages) = installs(agent).unwrap();
            let programs = [home.join(".local/bin").join(name), brew.join(name)];
            for path in packages.iter().map(|p| home.join(p)).chain(programs) {
                assert!(host.not_here(agent), "{path:?}");
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                symlink("nowhere", &path).unwrap();
                assert!(!host.not_here(agent), "{path:?}");
                fs::remove_file(&path).unwrap();
            }
        }
        assert!(!host.not_here("someone-else"), "nobody knows where to look");
    }

    /// Homebrew: found through its link, and the interpreter it needs is next to it.
    #[test]
    fn a_program_in_a_shared_place_is_asked_like_the_own_one() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (home, brew) = (root.join("home"), root.join("brew/bin"));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&brew).unwrap();
        let legacy = crate::v2::contract::LegacyDirs::new(&home, None);
        let guard = PathGuard::new(home.clone(), legacy).unwrap();
        let programs = Programs::with_shared(&home, [brew.clone()]);
        let probe = || codex(&guard, &programs).within(LONG);
        let run = |path: &Path, text: &str| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
            mode(path, 0o755);
        };
        assert_eq!(probe(), Answer::Unknown);
        let package = root.join("brew/lib/node_modules/@openai/codex/bin/codex.js");
        run(&package, "#!/usr/bin/env paper-node\n");
        run(
            &brew.join("paper-node"),
            "#!/bin/sh\necho 'codex-cli 0.177.4'\n",
        );
        let link = "../lib/node_modules/@openai/codex/bin/codex.js";
        symlink(link, brew.join("codex")).unwrap();
        assert_eq!(probe(), said("0.177.4"));
        mode(&package, 0o777);
        assert_eq!(probe(), Answer::Unknown);

        // Nothing out of a 0.7 directory runs, also not through a link.
        run(
            &home.join(".continuo/codex"),
            "#!/bin/sh\necho 'codex-cli 0.177.4'\n",
        );
        fs::create_dir_all(home.join(".local/bin")).unwrap();
        symlink("../../.continuo/codex", home.join(".local/bin/codex")).unwrap();
        assert_eq!(probe(), Answer::Unknown);
    }

    #[test]
    fn launcher_must_be_local_and_private_and_finish_before_timeout() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let probe = || asked(home, hermes, LONG);
        assert_eq!(probe(), Answer::Unknown, "not installed");
        let program = launcher(
            home,
            "hermes",
            "[ \"$1\" = --version ] && echo 'Hermes Agent v0.22.5'",
        );
        mode(&program, 0o777);
        assert_eq!(probe(), Answer::Unknown);
        mode(&program, 0o700);
        assert_eq!(probe(), said("0.22.5"));
        launcher(home, "hermes", "echo 'one day'");
        assert_eq!(probe(), Answer::Unknown, "an answer, but no version");
        launcher(home, "hermes", "echo 'v0.22.5'\nexit 2");
        assert_eq!(probe(), Answer::Silent("failed"));
        launcher(home, "hermes", "sleep 600");
        let start = Instant::now();
        assert_eq!(
            asked(home, hermes, Duration::from_millis(150)),
            Answer::Silent("timeout")
        );
        assert!(start.elapsed() < LONG);
        // A link counts for the file it leads to.
        launcher(home, "hermes", "echo 'v0.22.5'");
        fs::rename(&program, home.join("elsewhere")).unwrap();
        symlink(home.join("elsewhere"), &program).unwrap();
        assert_eq!(probe(), said("0.22.5"));
        mode(&home.join("elsewhere"), 0o777);
        assert_eq!(probe(), Answer::Unknown);
    }

    /// What a Hermes installed from its source prints.
    const FROM_SOURCE: &str =
        "Hermes Agent v0.22.5+19732.ga428f53 (2026.9.24) · stable · local a428f5344f77
Install directory: /paper/hermes-agent
Install method: git
Python: 3.14.9
OpenAI SDK: 2.54.0
Update available — run 'hermes update'";

    #[test]
    fn a_build_is_not_another_version() {
        for (raw, version) in [
            ("v0.22.5+19732.ga428f53", Some("0.22.5")),
            ("0.22.5+dirty-1", Some("0.22.5")),
            ("0.22.5", Some("0.22.5")),
            ("0.22.5+", None),
            ("0.22.5+a..b", None),
            ("0.22.5+a+b", None),
            ("0.22.5-rc.1", None),
            ("0.22.5-rc.1+19732", None),
            ("0.22+19732", None),
        ] {
            assert_eq!(release(raw).as_deref(), version, "{raw}");
        }
        let tmp = tempfile::tempdir().unwrap();
        launcher(
            tmp.path(),
            "hermes",
            &format!("cat <<'END'\n{FROM_SOURCE}\nEND"),
        );
        assert_eq!(asked(tmp.path(), hermes, LONG), said("0.22.5"));
    }

    /// With the time everyone gets. The slow ones wait for the test and not for a `sleep`, so a
    /// busy machine only has to wake them.
    #[test]
    fn slow_is_not_broken_and_half_an_answer_is_none() {
        let patience = super::super::probes::PATIENCE;
        let after = |seconds: u64| {
            let tmp = tempfile::tempdir().unwrap();
            let gate = tmp.path().join("gate");
            let made = std::process::Command::new("mkfifo").arg(&gate).status();
            assert!(made.unwrap().success());
            let script = format!(
                "read go < '{}'\necho 'Hermes Agent v0.22.5+19732.ga428f53'",
                gate.display()
            );
            launcher(tmp.path(), "hermes", &script);
            let opener = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(seconds));
                fs::write(gate, "go\n").unwrap();
            });
            let answer = asked(tmp.path(), hermes, patience);
            opener.join().unwrap();
            answer
        };
        let printing = |script: &str| {
            let tmp = tempfile::tempdir().unwrap();
            launcher(tmp.path(), "hermes", &format!("{script}\nexec sleep 600"));
            asked(tmp.path(), hermes, patience)
        };
        let never = Answer::Silent("timeout");
        std::thread::scope(|scope| {
            let three = scope.spawn(|| after(3));
            let nine = scope.spawn(|| after(9));
            let silent = scope.spawn(|| printing(""));
            let half = scope.spawn(|| printing("printf 'Hermes Agent v0.22'"));
            let other = scope.spawn(|| printing("echo 'Looking for updates'"));
            // The version is out, and it hangs on something else.
            let then = scope.spawn(|| printing("echo 'Hermes Agent v0.22.5'"));
            assert_eq!(three.join().unwrap(), said("0.22.5"));
            assert_eq!(nine.join().unwrap(), said("0.22.5"));
            assert_eq!(silent.join().unwrap(), never);
            assert_eq!(half.join().unwrap(), never);
            assert_eq!(other.join().unwrap(), never);
            assert_eq!(then.join().unwrap(), said("0.22.5"));
        });
    }

    /// Only what holds its whole code says by itself whether it is still the same.
    #[test]
    fn a_script_and_a_forwarding_program_are_not_remembered() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join(".local/bin");
        let basis = || match codex(&guard(tmp.path()), &Programs::of(tmp.path())) {
            Source::Ask(question) => question.basis(),
            Source::Said(answer) => panic!("{answer:?}"),
        };
        let program = launcher(tmp.path(), "codex", "echo 'codex-cli 0.177.4'");
        assert_eq!(basis(), None);
        fs::write(&program, b"\xcf\xfa\xed\xfe one").unwrap();
        let one = basis();
        assert!(one.is_some());
        assert_eq!(basis(), one);
        fs::write(&program, b"\xcf\xfa\xed\xfe another").unwrap();
        assert!(basis().is_some_and(|now| Some(now) != one));
        fs::rename(&program, bin.join("volta-shim")).unwrap();
        symlink("volta-shim", &program).unwrap();
        assert_eq!(basis(), None);
    }

    /// A process that outlives the launcher keeps the pipe open. What the launcher printed
    /// counts all the same.
    #[test]
    fn a_pipe_somebody_else_still_holds_does_not_lose_the_answer() {
        let tmp = tempfile::tempdir().unwrap();
        launcher(tmp.path(), "codex", "sleep 30 &\necho 'codex-cli 0.177.4'");
        let start = Instant::now();
        assert_eq!(asked(tmp.path(), codex, LONG), said("0.177.4"));
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "nobody waits for it"
        );
    }

    /// A program cannot start while somebody has it open for writing (Linux: ETXTBSY), which an
    /// update does, or another thread that forked at the wrong moment.
    #[test]
    fn a_launcher_that_is_being_written_is_asked_when_that_is_done() {
        let tmp = tempfile::tempdir().unwrap();
        let program = launcher(tmp.path(), "codex", "echo 'codex-cli 0.177.4'");
        let open = fs::OpenOptions::new().append(true).open(&program).unwrap();
        #[cfg(target_os = "linux")]
        assert_eq!(
            std::process::Command::new(&program)
                .spawn()
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::ExecutableFileBusy
        );
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(open);
        });
        assert_eq!(asked(tmp.path(), codex, LONG), said("0.177.4"));
        writer.join().unwrap();
    }

    /// npm (a link into the package, below HOME or shared) and the native installer (a link to
    /// one executable) are told apart by where the program really is.
    #[test]
    fn claude_code_is_known_however_it_was_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (home, brew) = (root.join("home"), root.join("brew"));
        fs::create_dir_all(home.join(".local/bin")).unwrap();
        fs::create_dir_all(brew.join("bin")).unwrap();
        let legacy = crate::v2::contract::LegacyDirs::new(&home, None);
        let guard = PathGuard::new(home.clone(), legacy).unwrap();
        let programs = Programs::with_shared(&home, [brew.join("bin")]);
        let probe = || claude(&guard, &programs).within(LONG);
        let run = |path: &Path, script: &str| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap();
            mode(path, 0o755);
        };
        let install = |prefix: &Path, version: &str| {
            let package = prefix.join("lib/node_modules/@anthropic-ai/claude-code");
            // Never started: the package says it.
            run(&package.join("bin/claude.exe"), "exit 1");
            let about = format!(r#"{{"name": "{CLAUDE}", "version": "{version}"}}"#);
            fs::write(package.join("package.json"), about).unwrap();
            package
        };
        let link = "../lib/node_modules/@anthropic-ai/claude-code/bin/claude.exe";
        assert_eq!(probe(), Answer::Unknown, "not installed");

        let package = install(&brew, "1.0.128");
        symlink(link, brew.join("bin/claude")).unwrap();
        assert_eq!(probe(), said("1.0.128"));
        // A package that is something else, or says no version, is asked like any program.
        fs::write(package.join("package.json"), "{}").unwrap();
        assert_eq!(probe(), Answer::Silent("failed"));
        run(
            &package.join("bin/claude.exe"),
            "echo '2.0.14 (Claude Code)'",
        );
        assert_eq!(probe(), said("2.0.14"));

        // Below HOME, by its link and, without one, by where npm puts it.
        install(&home.join(".local"), "2.0.1");
        let own = home.join(".local/bin/claude");
        symlink(link, &own).unwrap();
        assert_eq!(probe(), said("2.0.1"));
        fs::remove_file(&own).unwrap();
        fs::remove_file(brew.join("bin/claude")).unwrap();
        assert_eq!(probe(), said("2.0.1"));

        // The native one is what starts now, whatever npm left behind.
        let native = home.join(".local/share/claude/versions/2.1.143");
        run(
            &native,
            "[ \"$1\" = --version ] && echo '2.1.143 (Claude Code)'",
        );
        symlink(&native, &own).unwrap();
        assert_eq!(probe(), said("2.1.143"));
        run(&native, "echo 'welcome'");
        assert_eq!(probe(), Answer::Unknown, "an answer, but no version");
        run(&native, "exit 2");
        assert_eq!(probe(), Answer::Silent("failed"));
        run(&native, "sleep 600");
        let short = Duration::from_millis(150);
        assert_eq!(
            claude(&guard, &programs).within(short),
            Answer::Silent("timeout")
        );
        // It sees nothing of this computer's configuration.
        run(
            &native,
            &format!("[ \"$HOME\" != '{}' ] && [ \"$CLAUDE_CONFIG_DIR\" = \"$HOME\" ] && [ -z \"$USER\" ] && echo 2.1.143", home.display()),
        );
        assert_eq!(probe(), said("2.1.143"));

        // It may not be run any more: what npm left behind is not what starts now.
        mode(&native, 0o777);
        assert_eq!(probe(), Answer::Unknown);
        fs::remove_file(&native).unwrap();
        assert_eq!(probe(), Answer::Unknown, "a broken link");
        fs::remove_file(&own).unwrap();
        assert_eq!(probe(), said("2.0.1"));
    }

    #[test]
    fn codex_is_the_program_in_use_not_a_package_left_behind() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let guard = PathGuard::new(
            home.clone(),
            crate::v2::contract::LegacyDirs::new(&home, None),
        )
        .unwrap();
        let programs = Programs::of(&home);
        let probe = || codex(&guard, &programs).within(LONG);
        assert_eq!(probe(), Answer::Unknown);
        // Without a program the package says it, and only one that says it is Codex counts.
        let package = home.join(".local/lib/node_modules/@openai/codex");
        fs::create_dir_all(package.join("bin")).unwrap();
        let says = |name: &str, version: &str| {
            let text = format!("{{\"name\": \"{name}\", \"version\": \"{version}\"}}");
            fs::write(package.join("package.json"), text).unwrap();
        };
        says("@openai/other", "0.40.0");
        assert_eq!(probe(), Answer::Unknown);
        says("@openai/codex", "0.40.0");
        assert_eq!(probe(), said("0.40.0"));
        // npm: the link leads into the package, and nothing is run.
        fs::write(package.join("bin/codex.js"), "#!/bin/sh\nexit 1\n").unwrap();
        mode(&package.join("bin/codex.js"), 0o755);
        let link = home.join(".local/bin/codex");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink("../lib/node_modules/@openai/codex/bin/codex.js", &link).unwrap();
        assert_eq!(probe(), said("0.40.0"));
        // An executable of its own took the link's place, and the package stayed behind.
        fs::remove_file(&link).unwrap();
        for version in ["0.177.4", "9.9.9"] {
            let program = launcher(
                &home,
                "codex",
                &format!("[ \"$1\" = --version ] && echo 'codex-cli {version}'"),
            );
            assert_eq!(probe(), said(version));
            mode(&program, 0o777);
            assert_eq!(probe(), Answer::Unknown, "not one that may be run");
        }
        launcher(&home, "codex", "exit 1");
        assert_eq!(
            probe(),
            Answer::Silent("failed"),
            "the package is no answer"
        );
    }

    #[test]
    fn hermes_is_the_program_in_use_not_a_directory_left_behind() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let legacy = crate::v2::contract::LegacyDirs::new(&home, None);
        let guard = PathGuard::new(home.clone(), legacy).unwrap();
        let programs = Programs::of(&home);
        let probe = || hermes(&guard, &programs).within(LONG);
        let root = home.join(HERMES);
        let own = root.join("venv/bin/hermes");
        fs::create_dir_all(own.parent().unwrap()).unwrap();
        fs::write(root.join("VERSION"), "0.1.0\n").unwrap();
        assert_eq!(probe(), said("0.1.0"), "no program anywhere");
        // Its own link, and its own script: what runs says the version, not the files beside it.
        fs::write(&own, "#!/bin/sh\necho 'Hermes Agent v0.2.0'\n").unwrap();
        mode(&own, 0o755);
        let link = home.join(".local/bin/hermes");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(&own, &link).unwrap();
        assert_eq!(probe(), said("0.2.0"));
        fs::remove_file(&link).unwrap();
        launcher(
            &home,
            "hermes",
            &format!("exec \"{}\" \"$@\"", own.display()),
        );
        assert_eq!(probe(), said("0.2.0"));
        // Without an answer they do not stand in for it.
        fs::write(&own, "#!/bin/sh\nexit 1\n").unwrap();
        assert_eq!(probe(), Answer::Silent("failed"));
        // Another program is in use now.
        launcher(&home, "hermes", "echo 'Hermes Agent v0.9.0'");
        assert_eq!(probe(), said("0.9.0"));
        launcher(&home, "hermes", "exit 1");
        assert_eq!(probe(), Answer::Silent("failed"));
    }

    #[test]
    fn hermes_is_unknown_while_its_program_may_not_be_run() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let legacy = crate::v2::contract::LegacyDirs::new(&home, None);
        let guard = PathGuard::new(home.clone(), legacy).unwrap();
        let programs = Programs::of(&home);
        let probe = || hermes(&guard, &programs).within(LONG);
        fs::create_dir_all(home.join(".hermes/hermes-agent")).unwrap();
        fs::write(home.join(".hermes/hermes-agent/VERSION"), "0.22.5\n").unwrap();
        assert_eq!(probe(), said("0.22.5"));
        let program = launcher(&home, "hermes", "echo 0.22.6");
        assert_eq!(probe(), said("0.22.6"));
        mode(&program, 0o777);
        assert_eq!(probe(), Answer::Unknown);
    }
}
