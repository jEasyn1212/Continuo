//! Host-only installation discovery. No Python imports, PATH lookup, or commands
//! supplied by a manifest, the data repository or a selected profile.
use super::HostView;
use crate::v2::{
    adapter::manifest::version::Version,
    contract::{NodeKind, PathGuard, PathScope, ReadOnlyView},
};
use std::{path::Path, time::Duration};

pub(super) fn hermes(guard: &PathGuard) -> Option<String> {
    let home = guard.home();
    guard
        .verify(&home.join(".hermes/hermes-agent"))
        .ok()
        .and_then(|_| metadata(home))
        .or_else(|| {
            guard.verify(&home.join(".local/bin/hermes")).ok()?;
            probe_cli(home, Duration::from_secs(2))
        })
}

/// Where a per-user npm install of the Codex CLI keeps its package (prefix under HOME only).
const CODEX_PACKAGES: [&str; 2] = [
    ".local/lib/node_modules/@openai/codex",
    ".npm-global/lib/node_modules/@openai/codex",
];

/// Codex CLI, the same way as Hermes: the installed package's own metadata first, then the
/// fixed local launcher `~/.local/bin/codex --version`, limited to two seconds. Nothing on
/// PATH and nothing a manifest, the data repository or a profile names is ever run; an
/// unknown version keeps every Codex landing read-only.
pub(super) fn codex(guard: &PathGuard) -> Option<String> {
    let home = guard.home();
    CODEX_PACKAGES
        .iter()
        .find_map(|root| {
            guard.verify(&home.join(root)).ok()?;
            codex_package(home, root)
        })
        .or_else(|| {
            guard.verify(&home.join(".local/bin/codex")).ok()?;
            probe_codex_cli(home, Duration::from_secs(2))
        })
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

#[cfg(unix)]
fn probe_cli(home: &Path, timeout: Duration) -> Option<String> {
    let line = launcher_line(home, "hermes", "HERMES_HOME", timeout)?;
    let line = line
        .strip_prefix("Hermes Agent ")
        .or_else(|| line.strip_prefix("Hermes "))
        .or_else(|| line.strip_prefix("hermes "))
        .unwrap_or(&line);
    release(line.split_whitespace().next()?)
}

#[cfg(unix)]
fn probe_codex_cli(home: &Path, timeout: Duration) -> Option<String> {
    let line = launcher_line(home, "codex", "CODEX_HOME", timeout)?;
    let line = line
        .strip_prefix("codex-cli ")
        .or_else(|| line.strip_prefix("codex "))
        .unwrap_or(&line);
    release(line.split_whitespace().next()?)
}

/// First line `~/.local/bin/<name> --version` prints, run with an empty environment and a
/// throwaway HOME (and `<home_var>`), killed as a process group after `timeout`.
#[cfg(unix)]
fn launcher_line(home: &Path, name: &str, home_var: &str, timeout: Duration) -> Option<String> {
    use std::{
        fs,
        io::Read,
        os::{
            fd::AsRawFd,
            unix::{fs::MetadataExt, process::CommandExt},
        },
        process::{Command, Stdio},
        time::Instant,
    };
    // Accept only the fixed local launcher. Neither the executable nor the
    // directories below HOME may be links or writable by other users.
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
    let temp = tempfile::tempdir().ok()?;
    let mut child = Command::new(program)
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
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    // A descendant could still hold the pipe open after the launcher exits.
    let stdout = child.stdout.take()?;
    if unsafe { libc::fcntl(stdout.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
        return None;
    }
    let mut text = String::new();
    stdout.take(4097).read_to_string(&mut text).ok()?;
    if text.len() > 4096 {
        return None;
    }
    Some(text.lines().next()?.trim().to_owned())
}

#[cfg(not(unix))]
fn probe_cli(_: &Path, _: Duration) -> Option<String> {
    None
}

#[cfg(not(unix))]
fn probe_codex_cli(_: &Path, _: Duration) -> Option<String> {
    None
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{symlink, PermissionsExt},
        time::Instant,
    };

    /// A launcher written a moment ago can be busy on Linux: another test's child process still
    /// holds the descriptor it was written through until it execs. Ask again, for a while.
    fn settled(probe: impl Fn() -> Option<String>) -> Option<String> {
        let start = Instant::now();
        loop {
            let found = probe();
            if found.is_some() || start.elapsed() > Duration::from_secs(10) {
                return found;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn launcher_must_be_local_and_private_and_finish_before_timeout() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let bin = home.join(".local/bin");
        fs::create_dir_all(&bin).unwrap();
        let program = bin.join("hermes");
        let probe = || probe_cli(home, Duration::from_secs(2));
        fs::write(
            &program,
            "#!/bin/sh\n[ \"$1\" = --version ] && echo 'Hermes Agent v0.22.5'\n",
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(probe().is_none());
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(settled(probe).as_deref(), Some("0.22.5"));
        fs::write(&program, "#!/bin/sh\necho 'v0.22.5'\nexit 2\n").unwrap();
        assert!(probe().is_none());
        fs::write(&program, "#!/bin/sh\nsleep 15\n").unwrap();
        let start = Instant::now();
        assert!(probe_cli(home, Duration::from_millis(150)).is_none());
        assert!(start.elapsed() < Duration::from_secs(3));
        fs::rename(&program, home.join("elsewhere")).unwrap();
        symlink(home.join("elsewhere"), &program).unwrap();
        assert!(probe().is_none());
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
        assert_eq!(codex(&guard), None);
        // The fixed launcher, private and local; `codex-cli X.Y.Z` as Codex prints it.
        let bin = home.join(".local/bin");
        fs::create_dir_all(&bin).unwrap();
        let program = bin.join("codex");
        fs::write(
            &program,
            "#!/bin/sh\n[ \"$1\" = --version ] && echo 'codex-cli 0.177.4'\n",
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(settled(|| codex(&guard)).as_deref(), Some("0.177.4"));
        fs::set_permissions(&program, fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(codex(&guard), None);
        fs::write(&program, "#!/bin/sh\nsleep 15\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        let start = Instant::now();
        assert!(probe_codex_cli(&home, Duration::from_millis(150)).is_none());
        assert!(start.elapsed() < Duration::from_secs(3));
        // The package's own metadata wins, and only a package that says it is Codex counts.
        let package = home.join(".local/lib/node_modules/@openai/codex");
        fs::create_dir_all(&package).unwrap();
        fs::write(
            package.join("package.json"),
            br#"{"name": "@openai/other", "version": "0.177.4"}"#,
        )
        .unwrap();
        assert_eq!(
            codex(&guard),
            None,
            "the slow launcher is not trusted either"
        );
        fs::write(
            package.join("package.json"),
            br#"{"name": "@openai/codex", "version": "0.177.4"}"#,
        )
        .unwrap();
        assert_eq!(codex(&guard).as_deref(), Some("0.177.4"));
        fs::write(
            package.join("package.json"),
            br#"{"name": "@openai/codex", "version": "0.177.4-rc.1"}"#,
        )
        .unwrap();
        assert_eq!(codex(&guard), None);
    }
}
