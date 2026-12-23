//! Host-only installation discovery. No Python imports, PATH lookup, or commands
//! supplied by a manifest, the data repository or a selected profile.
use super::HostView;
use crate::v2::{
    adapter::manifest::version::Version,
    contract::{NodeKind, PathGuard, PathScope, ReadOnlyView},
};
use std::{path::Path, time::Duration};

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

pub(super) fn hermes(guard: &PathGuard, patience: Duration) -> Answer {
    let home = guard.home();
    let installed = guard
        .verify(&home.join(".hermes/hermes-agent"))
        .ok()
        .and_then(|_| metadata(home));
    match installed {
        Some(version) => Answer::Version(version),
        None if guard.verify(&home.join(".local/bin/hermes")).is_err() => Answer::Unknown,
        None => probe_cli(home, patience),
    }
}

/// Where a per-user npm install of the Codex CLI keeps its package (prefix under HOME only).
const CODEX_PACKAGES: [&str; 2] = [
    ".local/lib/node_modules/@openai/codex",
    ".npm-global/lib/node_modules/@openai/codex",
];

/// Where an agent's program may be on this machine, below HOME: every place it is asked for its
/// version, and for one that is not asked the same kind of places. None of them there means it
/// is not installed, as far as Continuo looks; a program anywhere else is not seen.
pub(super) fn places(agent: &str) -> &'static [&'static str] {
    match agent {
        "claude-code" => &[
            ".local/bin/claude",
            ".local/lib/node_modules/@anthropic-ai/claude-code",
            ".npm-global/lib/node_modules/@anthropic-ai/claude-code",
        ],
        "codex" => &[".local/bin/codex", CODEX_PACKAGES[0], CODEX_PACKAGES[1]],
        "hermes" => &[".local/bin/hermes", ".hermes/hermes-agent"],
        _ => &[],
    }
}

/// Codex CLI, the same way as Hermes: the installed package's own metadata first, then the
/// fixed local launcher `~/.local/bin/codex --version`, given `patience` to answer. Nothing on
/// PATH and nothing a manifest, the data repository or a profile names is ever run; an
/// unknown version keeps every Codex landing read-only.
pub(super) fn codex(guard: &PathGuard, patience: Duration) -> Answer {
    let home = guard.home();
    let installed = CODEX_PACKAGES.iter().find_map(|root| {
        guard.verify(&home.join(root)).ok()?;
        codex_package(home, root)
    });
    match installed {
        Some(version) => Answer::Version(version),
        None if guard.verify(&home.join(".local/bin/codex")).is_err() => Answer::Unknown,
        None => probe_codex_cli(home, patience),
    }
}

fn codex_package(home: &Path, root: &str) -> Option<String> {
    let file = format!("{root}/package.json");
    let view = HostView::open(&[PathScope::new(home).file(file.clone())], &[]).ok()?;
    let path = home.join(&file);
    let stat = view.stat(&path).ok()??;
    if stat.kind != NodeKind::File || stat.len > 256 * 1024 {
        return None;
    }
    let doc: serde_json::Value = serde_json::from_slice(&view.read(&path).ok()??).ok()?;
    if doc.get("name")?.as_str()? != "@openai/codex" {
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
    let root = ".hermes/hermes-agent";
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

fn probe_cli(home: &Path, patience: Duration) -> Answer {
    launcher_version(home, "hermes", "HERMES_HOME", patience, |line| {
        line.strip_prefix("Hermes Agent ")
            .or_else(|| line.strip_prefix("Hermes "))
            .or_else(|| line.strip_prefix("hermes "))
            .unwrap_or(line)
    })
}

fn probe_codex_cli(home: &Path, patience: Duration) -> Answer {
    launcher_version(home, "codex", "CODEX_HOME", patience, |line| {
        line.strip_prefix("codex-cli ")
            .or_else(|| line.strip_prefix("codex "))
            .unwrap_or(line)
    })
}

fn launcher_version(
    home: &Path,
    name: &str,
    home_var: &str,
    patience: Duration,
    bare: fn(&str) -> &str,
) -> Answer {
    match launcher_line(home, name, home_var, patience) {
        Ok(line) => {
            Answer::known(line.and_then(|line| release(bare(&line).split_whitespace().next()?)))
        }
        Err(why) => Answer::Silent(why),
    }
}

/// First line `~/.local/bin/<name> --version` prints, run with an empty environment and a
/// throwaway HOME (and `<home_var>`), killed as a process group after `patience`. `None` when
/// there is no launcher that may be run or it printed no line; `Err` when it did not answer.
#[cfg(unix)]
fn launcher_line(
    home: &Path,
    name: &str,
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
    let Some(program) = launcher(home, name) else {
        return Ok(None);
    };
    let temp = tempfile::tempdir().map_err(|_| FAILED)?;
    let start = Instant::now();
    let mut child = loop {
        let started = Command::new(&program)
            .arg("--version")
            .env_clear()
            .env("HOME", temp.path())
            .env(home_var, temp.path())
            .env("PATH", "/usr/bin:/bin")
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

/// The fixed local launcher, when it may be run: neither it nor the directories below HOME may
/// be links or writable by other users.
#[cfg(unix)]
fn launcher(home: &Path, name: &str) -> Option<std::path::PathBuf> {
    use std::{fs, os::unix::fs::MetadataExt};
    let uid = unsafe { libc::geteuid() };
    let home_meta = fs::symlink_metadata(home).ok()?;
    if !home_meta.is_dir() || home_meta.uid() != uid || home_meta.mode() & 0o022 != 0 {
        return None;
    }
    let mut program = home.to_path_buf();
    for component in [".local", "bin", name] {
        program.push(component);
        let meta = fs::symlink_metadata(&program).ok()?;
        if meta.uid() != uid || meta.mode() & 0o022 != 0 {
            return None;
        }
        if component == name {
            if !meta.is_file() || meta.mode() & 0o100 == 0 {
                return None;
            }
        } else if !meta.is_dir() {
            return None;
        }
    }
    Some(program)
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
        path::PathBuf,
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

    fn mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Whatever is at one of the places counts, also what nobody would run.
    #[test]
    fn only_a_place_with_nothing_in_it_says_that_an_agent_is_not_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let host = super::super::AdapterHost::new(tmp.path());
        for agent in ["claude-code", "codex", "hermes"] {
            for place in places(agent) {
                assert!(host.no_program(agent), "{place}");
                let path = tmp.path().join(place);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                symlink("nowhere", &path).unwrap();
                assert!(!host.no_program(agent), "{place}");
                fs::remove_file(&path).unwrap();
            }
        }
        assert!(
            !host.no_program("someone-else"),
            "nobody knows where to look"
        );
    }

    #[test]
    fn launcher_must_be_local_and_private_and_finish_before_timeout() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let probe = || probe_cli(home, LONG);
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
            probe_cli(home, Duration::from_millis(150)),
            Answer::Silent("timeout")
        );
        assert!(start.elapsed() < LONG);
        fs::rename(&program, home.join("elsewhere")).unwrap();
        symlink(home.join("elsewhere"), &program).unwrap();
        assert_eq!(probe(), Answer::Unknown);
    }

    /// A process that outlives the launcher keeps the pipe open. What the launcher printed
    /// counts all the same.
    #[test]
    fn a_pipe_somebody_else_still_holds_does_not_lose_the_answer() {
        let tmp = tempfile::tempdir().unwrap();
        launcher(tmp.path(), "codex", "sleep 30 &\necho 'codex-cli 0.177.4'");
        let start = Instant::now();
        assert_eq!(probe_codex_cli(tmp.path(), LONG), said("0.177.4"));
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
        assert_eq!(probe_codex_cli(tmp.path(), LONG), said("0.177.4"));
        writer.join().unwrap();
    }

    #[test]
    fn codex_reads_its_package_first_then_the_fixed_launcher() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let guard = PathGuard::new(
            home.clone(),
            crate::v2::contract::LegacyDirs::new(&home, None),
        )
        .unwrap();
        let probe = || codex(&guard, LONG);
        assert_eq!(probe(), Answer::Unknown);
        // The fixed launcher, private and local; `codex-cli X.Y.Z` as Codex prints it.
        let program = launcher(
            &home,
            "codex",
            "[ \"$1\" = --version ] && echo 'codex-cli 0.177.4'",
        );
        assert_eq!(probe(), said("0.177.4"));
        mode(&program, 0o777);
        assert_eq!(probe(), Answer::Unknown);
        launcher(&home, "codex", "exit 1");
        // The package's own metadata wins, and only a package that says it is Codex counts.
        let package = home.join(".local/lib/node_modules/@openai/codex");
        fs::create_dir_all(&package).unwrap();
        let says = |name: &str, version: &str| {
            let text = format!("{{\"name\": \"{name}\", \"version\": \"{version}\"}}");
            fs::write(package.join("package.json"), text).unwrap();
        };
        says("@openai/other", "0.177.4");
        assert_eq!(
            probe(),
            Answer::Silent("failed"),
            "the failing launcher is asked instead"
        );
        says("@openai/codex", "0.177.4");
        assert_eq!(probe(), said("0.177.4"));
        says("@openai/codex", "0.177.4-rc.1");
        assert_eq!(probe(), Answer::Silent("failed"));
    }
}
