//! Host-only installation discovery. No Python imports, PATH lookup, or commands
//! supplied by a manifest, the data repository or a selected profile.
use super::HostView;
use crate::v2::{
    adapter::manifest::version::Version,
    contract::{NodeKind, PathGuard, PathScope, ReadOnlyView},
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

impl Answer {
    fn known(version: Option<String>) -> Self {
        version.map_or(Answer::Unknown, Answer::Version)
    }
}

/// Hermes, installed by its own script: the program it puts in place is a link or a small script
/// that leads into its directory, and what is there says the version. Any other program is
/// asked itself; the directory alone counts only when there is no program at all.
pub(super) fn hermes(guard: &PathGuard, programs: &Programs, patience: Duration) -> Answer {
    let home = guard.home();
    let root = home.join(HERMES);
    let installed = || guard.verify(&root).ok().and_then(|_| metadata(home));
    let program = match program(guard, programs, "hermes") {
        Ok(Some(program)) => program,
        Ok(None) => return Answer::known(installed()),
        Err(Unusable) => return Answer::Unknown,
    };
    match leads_into(&program, &root).then(installed).flatten() {
        Some(version) => Answer::Version(version),
        None => probe_cli(&program, &programs.path(), patience),
    }
}

/// Whether `program` is a file in the directory `root`, or a script that names one there.
fn leads_into(program: &Path, root: &Path) -> bool {
    use std::io::Read;
    let Ok(real) = program.canonicalize() else {
        return false;
    };
    if root.canonicalize().is_ok_and(|root| real.starts_with(root)) {
        return true;
    }
    let mut text = Vec::new();
    let read = std::fs::File::open(&real).map(|file| file.take(4096).read_to_end(&mut text));
    let named = format!("{}/", root.display());
    matches!(read, Ok(Ok(_))) && text.starts_with(b"#!") && {
        String::from_utf8_lossy(&text).contains(&named)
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
pub(super) fn codex(guard: &PathGuard, programs: &Programs, patience: Duration) -> Answer {
    let npm = (CODEX, &CODEX_PACKAGES[..]);
    by_npm_or_alone(guard, programs, "codex", npm, |program| {
        probe_codex_cli(program, &programs.path(), patience)
    })
}

/// Claude Code ([`by_npm_or_alone`]).
pub(super) fn claude(guard: &PathGuard, programs: &Programs, patience: Duration) -> Answer {
    let npm = (CLAUDE, &CLAUDE_PACKAGES[..]);
    by_npm_or_alone(guard, programs, "claude", npm, |program| {
        probe_claude_cli(program, &programs.path(), patience)
    })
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
    ask: impl FnOnce(&Path) -> Answer,
) -> Answer {
    let program = match program(guard, programs, name) {
        Ok(Some(program)) => program,
        Ok(None) => return Answer::known(packaged(guard, below_home, npm)),
        Err(Unusable) => return Answer::Unknown,
    };
    let around = program.canonicalize().ok().and_then(|real| {
        let root = real.ancestors().find(|dir| dir.ends_with(npm))?;
        package(root, npm)
    });
    match around {
        Some(version) => Answer::Version(version),
        None => ask(&program),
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

fn release(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let raw = raw.strip_prefix('v').unwrap_or(raw);
    if raw.split('.').count() != 3 || !raw.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let version = Version::parse(raw)?;
    Some(format!(
        "{}.{}.{}",
        version.major, version.minor, version.patch
    ))
}

fn metadata(home: &Path) -> Option<String> {
    const FILES: [&str; 4] = [
        "install-stamp.json",
        "VERSION",
        "hermes_cli/__init__.py",
        "pyproject.toml",
    ];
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

fn probe_cli(program: &Path, search: &str, patience: Duration) -> Answer {
    launcher_version(program, search, "HERMES_HOME", patience, |line| {
        line.strip_prefix("Hermes Agent ")
            .or_else(|| line.strip_prefix("Hermes "))
            .or_else(|| line.strip_prefix("hermes "))
            .unwrap_or(line)
    })
}

/// `2.1.143 (Claude Code)`.
fn probe_claude_cli(program: &Path, search: &str, patience: Duration) -> Answer {
    launcher_version(program, search, "CLAUDE_CONFIG_DIR", patience, |line| line)
}

fn probe_codex_cli(program: &Path, search: &str, patience: Duration) -> Answer {
    launcher_version(program, search, "CODEX_HOME", patience, |line| {
        line.strip_prefix("codex-cli ")
            .or_else(|| line.strip_prefix("codex "))
            .unwrap_or(line)
    })
}

fn launcher_version(
    program: &Path,
    search: &str,
    home_var: &str,
    patience: Duration,
    bare: fn(&str) -> &str,
) -> Answer {
    match launcher_line(program, search, home_var, patience) {
        Ok(line) => {
            Answer::known(line.and_then(|line| release(bare(&line).split_whitespace().next()?)))
        }
        Err(why) => Answer::Silent(why),
    }
}

/// First line `<program> --version` prints, run with `search` as PATH, nothing else of the
/// environment and a throwaway HOME (and `<home_var>`), killed as a process group after
/// `patience`. `None` when it printed no line; `Err` when it did not answer.
#[cfg(unix)]
fn launcher_line(
    program: &Path,
    search: &str,
    home_var: &str,
    patience: Duration,
) -> std::result::Result<Option<String>, &'static str> {
    use std::{
        io::{ErrorKind, Read},
        os::{fd::AsRawFd, unix::process::CommandExt},
        process::{Command, Stdio},
        time::Instant,
    };
    const PAUSE: Duration = Duration::from_millis(10);
    const FAILED: &str = "failed";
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
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return Err(FAILED),
            Ok(None) if start.elapsed() < patience => std::thread::sleep(PAUSE),
            _ => {
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.kill();
                let _ = child.wait();
                return Err("timeout");
            }
        }
    }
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
    if text.len() > 4096 {
        return Ok(None);
    }
    Ok(String::from_utf8(text)
        .ok()
        .and_then(|text| Some(text.lines().next()?.trim().to_owned())))
}

#[cfg(not(unix))]
fn launcher_line(
    _: &Path,
    _: &str,
    _: &str,
    _: Duration,
) -> std::result::Result<Option<String>, &'static str> {
    Ok(None)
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

    /// What the launcher `name` in this HOME says.
    fn asked(
        home: &Path,
        name: &str,
        probe: fn(&Path, &str, Duration) -> Answer,
        patience: Duration,
    ) -> Answer {
        let programs = Programs::of(home);
        match programs.find(name) {
            Program::Found { path } => probe(&path, &programs.path(), patience),
            _ => Answer::Unknown,
        }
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
        let probe = || codex(&guard, &programs, LONG);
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
        let probe = || asked(home, "hermes", probe_cli, LONG);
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
            asked(home, "hermes", probe_cli, Duration::from_millis(150)),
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

    /// A process that outlives the launcher keeps the pipe open. What the launcher printed
    /// counts all the same.
    #[test]
    fn a_pipe_somebody_else_still_holds_does_not_lose_the_answer() {
        let tmp = tempfile::tempdir().unwrap();
        launcher(tmp.path(), "codex", "sleep 30 &\necho 'codex-cli 0.177.4'");
        let start = Instant::now();
        assert_eq!(
            asked(tmp.path(), "codex", probe_codex_cli, LONG),
            said("0.177.4")
        );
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
        assert_eq!(
            asked(tmp.path(), "codex", probe_codex_cli, LONG),
            said("0.177.4")
        );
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
        let probe = || claude(&guard, &programs, LONG);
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
        assert_eq!(claude(&guard, &programs, short), Answer::Silent("timeout"));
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
        let probe = || codex(&guard, &programs, LONG);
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
        let probe = || hermes(&guard, &programs, LONG);
        let root = home.join(HERMES);
        let own = root.join("venv/bin/hermes");
        fs::create_dir_all(own.parent().unwrap()).unwrap();
        fs::write(root.join("VERSION"), "0.1.0\n").unwrap();
        assert_eq!(probe(), said("0.1.0"), "no program anywhere");
        // Its own link, and its own script: the directory says the version, nothing is run.
        fs::write(&own, "#!/bin/sh\nexit 1\n").unwrap();
        mode(&own, 0o755);
        let link = home.join(".local/bin/hermes");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(&own, &link).unwrap();
        assert_eq!(probe(), said("0.1.0"));
        fs::remove_file(&link).unwrap();
        launcher(
            &home,
            "hermes",
            &format!("exec \"{}\" \"$@\"", own.display()),
        );
        assert_eq!(probe(), said("0.1.0"));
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
        let probe = || hermes(&guard, &programs, LONG);
        fs::create_dir_all(home.join(".hermes/hermes-agent")).unwrap();
        fs::write(home.join(".hermes/hermes-agent/VERSION"), "0.22.5\n").unwrap();
        assert_eq!(probe(), said("0.22.5"));
        let program = launcher(&home, "hermes", "echo 0.22.6");
        assert_eq!(probe(), said("0.22.6"));
        mode(&program, 0o777);
        assert_eq!(probe(), Answer::Unknown);
    }
}
