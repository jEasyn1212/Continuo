//! A5 · restricted Git subprocess (`docs/m1-interfaces.md` § A5).
//!
//! Every invocation: `GIT_TERMINAL_PROMPT=0`, `GIT_ASKPASS` set, `-c core.autocrlf=false`,
//! hooks disabled (`core.hooksPath` pointed at a location that can hold no hook), stdin closed
//! unless given, output capped, timeout and process-group cleanup. Repository discovery never
//! climbs above the directory a command runs in (`GIT_CEILING_DIRECTORIES`), inherited
//! `GIT_DIR`-style variables are dropped, and the author identity is fixed, so a temporary HOME
//! without `user.name` works. Diagnostics never echo remote credentials.
//!
//! The bounded read loop and the process-group cleanup are extracted from
//! `K/sync/control.rs @ fb30d4a` (`SyncRun::output`, `Process`); that module is neither called
//! nor edited. Unix only, like the original.
mod plumbing;

pub(crate) use plumbing::{
    export_entries, export_tree, ls_tree, project_paths, read_blobs, safe_relative, Entry,
};

use crate::{v2::contract::Code, Error, Result};
use serde_json::json;
use std::{
    ffi::OsStr,
    path::Path,
    process::ExitStatus,
    time::{Duration, Instant},
};

/// Configuration forced on every command line; command-line `-c` beats system, global and
/// repository configuration.
const CONFIG: [&str; 6] = [
    "core.autocrlf=false",
    "core.hooksPath=/dev/null",
    "core.fsmonitor=false",
    // A global attributes file could add `text`, `eol` or `filter` to every path.
    "core.attributesFile=/dev/null",
    "commit.gpgsign=false",
    "tag.gpgsign=false",
];

/// Inherited variables that would point Git at another repository, index or configuration.
const DROPPED: [&str; 11] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_ATTR_SOURCE",
];

pub(crate) const AUTHOR_NAME: &str = "Continuo";
pub(crate) const AUTHOR_EMAIL: &str = "continuo@continuo.invalid";

const FIXED_ENV: [(&str, &str); 12] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_ASKPASS", "/usr/bin/false"),
    ("SSH_ASKPASS", "/usr/bin/false"),
    ("SSH_ASKPASS_REQUIRE", "force"),
    // Replacement refs could make a scan read other bytes than the ones a push sends.
    ("GIT_NO_REPLACE_OBJECTS", "1"),
    ("GIT_AUTHOR_NAME", AUTHOR_NAME),
    ("GIT_AUTHOR_EMAIL", AUTHOR_EMAIL),
    ("GIT_COMMITTER_NAME", AUTHOR_NAME),
    ("GIT_COMMITTER_EMAIL", AUTHOR_EMAIL),
    ("GIT_EDITOR", "/usr/bin/false"),
    ("GIT_PAGER", "cat"),
    ("LC_ALL", "C"),
];

/// Stderr kept for diagnostics; the rest is read and discarded so Git never blocks on it.
const STDERR_KEEP: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct Git {
    timeout: Duration,
    output_limit: usize,
}

impl Default for Git {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(60),
            output_limit: 8 * 1024 * 1024,
        }
    }
}

/// Finished process; only `Git::output` returns it, so callers can read exit codes and porcelain
/// output of commands that fail by design (`rev-parse --verify`, rejected pushes).
#[derive(Debug)]
pub(crate) struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Git {
    pub fn new(timeout: Duration, output_limit: usize) -> Self {
        Self {
            timeout,
            output_limit,
        }
    }

    /// Run `git <args>` in `repo` with the fixed environment; returns stdout.
    /// Errors: `git_failed` (non-zero exit, timeout, output cap), `io_error`.
    pub fn run(&self, repo: &Path, args: &[&str], stdin: Option<&[u8]>) -> Result<Vec<u8>> {
        self.run_env(repo, args, stdin, &[])
    }

    /// `run` with extra variables (for example an isolated `GIT_INDEX_FILE`).
    pub(crate) fn run_env(
        &self,
        repo: &Path,
        args: &[&str],
        stdin: Option<&[u8]>,
        env: &[(&str, &OsStr)],
    ) -> Result<Vec<u8>> {
        let out = self.output(repo, args, stdin, env)?;
        if out.status.success() {
            Ok(out.stdout)
        } else {
            Err(failure(args, &out))
        }
    }

    pub(crate) fn output_limit(&self) -> usize {
        self.output_limit
    }

    /// For a small exchange, a third of the time (20 seconds): a remote that takes longer to
    /// name one ref is not answering.
    pub(crate) fn brief(&self) -> Self {
        Self {
            timeout: self.timeout / 3,
            output_limit: self.output_limit,
        }
    }

    /// Same timeout, different stdout cap (reading one large approved blob).
    pub(crate) fn with_output_limit(&self, output_limit: usize) -> Self {
        Self {
            timeout: self.timeout,
            output_limit,
        }
    }

    #[cfg(not(unix))]
    pub(crate) fn output(
        &self,
        repo: &Path,
        args: &[&str],
        stdin: Option<&[u8]>,
        env: &[(&str, &OsStr)],
    ) -> Result<Output> {
        let _ = (repo, args, stdin, env);
        Err(Code::GitFailed.err("bounded Git currently supports macOS and Linux only"))
    }

    /// Spawn, feed stdin, collect bounded stdout and stderr, and reap. Fails only when Git cannot
    /// start, exceeds the timeout or the stdout cap; a non-zero exit is returned as `Output`.
    #[cfg(unix)]
    pub(crate) fn output(
        &self,
        repo: &Path,
        args: &[&str],
        stdin: Option<&[u8]>,
        env: &[(&str, &OsStr)],
    ) -> Result<Output> {
        use std::{
            io::Write,
            os::unix::process::CommandExt,
            process::{Command, Stdio},
            thread,
        };
        let timeout = crate::v2::contract::cancel::time_left(self.timeout);
        let mut cmd = Command::new("git");
        for config in CONFIG {
            cmd.arg("-c").arg(config);
        }
        cmd.args(args)
            .current_dir(repo)
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        for key in DROPPED {
            cmd.env_remove(key);
        }
        cmd.envs(FIXED_ENV);
        if let Some(parent) = repo.parent().filter(|p| p.is_absolute()) {
            cmd.env("GIT_CEILING_DIRECTORIES", parent);
        }
        for (key, value) in env {
            cmd.env(key, value);
        }
        let child = cmd.spawn().map_err(|e| {
            Code::GitFailed
                .err(format!("could not start git: {}", e.kind()))
                .details(json!({"command": subcommand(args)}))
        })?;
        let mut process = Process {
            child,
            reaped: false,
            writer: None,
        };
        if let (Some(bytes), Some(mut pipe)) = (stdin, process.child.stdin.take()) {
            let bytes = bytes.to_vec();
            // A child that exits early closes the pipe; the write then fails and the thread ends.
            process.writer = Some(thread::spawn(move || {
                let _ = pipe.write_all(&bytes);
            }));
        }
        let mut stdout = Pipe::new(process.child.stdout.take().map(Into::into), true)?;
        let mut stderr = Pipe::new(process.child.stderr.take().map(Into::into), false)?;
        let deadline = Instant::now() + timeout;
        loop {
            // A cancelled call (D1, review 17) stops here; dropping `process` ends the whole
            // process group, like a timeout. `commit` runs uncancellable, so this never cuts a
            // transaction in half.
            if crate::v2::contract::cancel::cancelled() {
                return Err(Code::Cancelled
                    .err(format!("git {} was cancelled", subcommand(args)))
                    .details(json!({"command": subcommand(args)})));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(Code::GitFailed
                    .err(format!("git {} timed out", subcommand(args)))
                    .details(json!({"command": subcommand(args), "timeout_ms": timeout.as_millis() as u64})));
            }
            if stdout.open() || stderr.open() {
                let wait = (deadline - now).min(Duration::from_millis(50));
                poll(&[&stdout, &stderr], wait);
                if !stdout.drain(self.output_limit)? {
                    return Err(Code::GitFailed
                        .err(format!(
                            "git {} exceeded the output limit",
                            subcommand(args)
                        ))
                        .details(
                            json!({"command": subcommand(args), "limit": self.output_limit}),
                        ));
                }
                stderr.drain(STDERR_KEEP)?;
                continue;
            }
            match process.child.try_wait()? {
                Some(status) => {
                    process.reaped = true;
                    if let Some(writer) = process.writer.take() {
                        let _ = writer.join();
                    }
                    return Ok(Output {
                        status,
                        stdout: stdout.bytes,
                        stderr: stderr.bytes,
                    });
                }
                None => thread::sleep(Duration::from_millis(2)),
            }
        }
    }
}

/// `git_failed` for a non-zero exit. Names the subcommand and exit code; the stderr tail is
/// kept for diagnosis with URL credentials and anything credential-shaped removed.
pub(crate) fn failure(args: &[&str], out: &Output) -> Error {
    let command = subcommand(args);
    let code = out.status.code();
    let stderr = String::from_utf8_lossy(&out.stderr);
    let tail: String = {
        let chars: Vec<char> = stderr.trim().chars().collect();
        chars[chars.len().saturating_sub(2000)..].iter().collect()
    };
    Code::GitFailed
        .err(format!(
            "git {command} failed{}",
            code.map(|c| format!(" (exit {c})")).unwrap_or_default()
        ))
        .details(json!({
            "command": command,
            "exit": code,
            "stderr": crate::v2::contract::redact::redact(&redact(&tail)),
        }))
}

/// First argument that is not an option, e.g. `push`.
fn subcommand<'a>(args: &[&'a str]) -> &'a str {
    let mut skip = false;
    for arg in args {
        if skip {
            skip = false;
        } else if *arg == "-c" || *arg == "-C" {
            skip = true;
        } else if !arg.starts_with('-') {
            return arg;
        }
    }
    "git"
}

/// Remove `user:password@` (or a bare token) from every `scheme://` authority.
pub(crate) fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("://") {
        out.push_str(&rest[..i + 3]);
        rest = &rest[i + 3..];
        let end = rest
            .find(|c: char| c == '/' || c.is_whitespace() || "'\"<>`".contains(c))
            .unwrap_or(rest.len());
        if let Some(at) = rest[..end].rfind('@') {
            out.push_str("***");
            rest = &rest[at..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(unix)]
struct Process {
    child: std::process::Child,
    reaped: bool,
    writer: Option<std::thread::JoinHandle<()>>,
}

#[cfg(unix)]
impl Drop for Process {
    fn drop(&mut self) {
        if !self.reaped {
            // The child leads its own process group, so this also stops helpers it started.
            let group = -(self.child.id() as i32);
            unsafe {
                libc::kill(group, libc::SIGTERM);
            }
            std::thread::sleep(Duration::from_millis(15));
            unsafe {
                libc::kill(group, libc::SIGKILL);
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

/// Non-blocking read end of a child pipe.
#[cfg(unix)]
struct Pipe {
    file: Option<std::fs::File>,
    bytes: Vec<u8>,
    /// Exceeding the limit is an error (stdout) instead of truncation (stderr).
    strict: bool,
}

#[cfg(unix)]
impl Pipe {
    fn new(fd: Option<std::os::fd::OwnedFd>, strict: bool) -> Result<Self> {
        use std::os::fd::AsRawFd;
        let file = fd.map(std::fs::File::from);
        if let Some(file) = &file {
            let fd = file.as_raw_fd();
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
            {
                return Err(Code::GitFailed.err("could not bound Git output"));
            }
        }
        Ok(Self {
            file,
            bytes: Vec::new(),
            strict,
        })
    }

    fn open(&self) -> bool {
        self.file.is_some()
    }

    /// Read what is available. Returns false when a strict pipe went over `limit`.
    fn drain(&mut self, limit: usize) -> Result<bool> {
        use std::io::{ErrorKind, Read};
        let Some(file) = self.file.as_mut() else {
            return Ok(true);
        };
        let mut buffer = [0u8; 64 * 1024];
        loop {
            match file.read(&mut buffer) {
                Ok(0) => {
                    self.file = None;
                    return Ok(true);
                }
                Ok(n) => {
                    if self.bytes.len() + n > limit {
                        if self.strict {
                            return Ok(false);
                        }
                        let room = limit.saturating_sub(self.bytes.len());
                        self.bytes.extend_from_slice(&buffer[..room]);
                    } else {
                        self.bytes.extend_from_slice(&buffer[..n]);
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(true),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => return Err(Code::GitFailed.err("could not read Git output")),
            }
        }
    }
}

/// Wait until one of the open pipes is readable, at most `wait`.
#[cfg(unix)]
fn poll(pipes: &[&Pipe], wait: Duration) {
    use std::os::fd::AsRawFd;
    let mut fds: Vec<libc::pollfd> = pipes
        .iter()
        .filter_map(|p| p.file.as_ref())
        .map(|f| libc::pollfd {
            fd: f.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        })
        .collect();
    if fds.is_empty() {
        return;
    }
    // Readiness is rechecked by the non-blocking reads; EINTR or an error only ends the wait.
    unsafe {
        libc::poll(
            fds.as_mut_ptr(),
            fds.len() as libc::nfds_t,
            wait.as_millis().max(1) as libc::c_int,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::contract::cancel::{time_left, uncancellable, with_deadline};

    /// The budget of a sync round ends a process that is already running and starts none that
    /// could go on, whether or not the call can be cancelled.
    #[test]
    fn a_deadline_ends_git() {
        let dir = tempfile::tempdir().unwrap();
        let sleep = ["-c", "alias.wait=!sleep 60", "wait"];
        let git = Git::default();
        for left in [Duration::from_millis(200), Duration::ZERO] {
            let error = with_deadline(Instant::now() + left, || {
                uncancellable(|| git.run(dir.path(), &sleep, None))
            })
            .unwrap_err();
            assert!(Code::GitFailed.is(&error), "{error}");
            let limit = error.details.unwrap()["timeout_ms"].as_u64().unwrap();
            assert!(limit <= left.as_millis() as u64, "{limit}");
        }
        let limit = Duration::from_secs(60);
        assert_eq!(time_left(limit), limit, "it ends with the step");
    }

    #[test]
    fn redact_strips_userinfo_and_keeps_the_rest() {
        assert_eq!(
            redact("fatal: unable to access 'https://me:hunter2@example.invalid/x.git/': boom"),
            "fatal: unable to access 'https://***@example.invalid/x.git/': boom"
        );
        assert_eq!(
            redact("ssh://git@host/repo and https://tok@h/r"),
            "ssh://***@host/repo and https://***@h/r"
        );
        assert_eq!(redact("no urls here"), "no urls here");
    }

    #[test]
    fn subcommand_skips_global_options() {
        assert_eq!(subcommand(&["-c", "a=b", "push", "x"]), "push");
        assert_eq!(subcommand(&["--no-pager", "log"]), "log");
        assert_eq!(subcommand(&[]), "git");
    }
}
