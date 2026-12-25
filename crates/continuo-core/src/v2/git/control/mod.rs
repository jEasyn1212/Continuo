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
pub(crate) mod holders;
#[cfg(all(test, unix))]
mod outlived;
mod plumbing;
mod reader;

pub(crate) use plumbing::{
    export_entries, export_tree, ls_tree, project_paths, read_blobs, safe_relative, Entry,
};
pub(crate) use reader::{read, reading};

use crate::{
    v2::{
        contract::{cancel, Code, RoundLock},
        programs,
    },
    Error, Result,
};
use serde_json::json;
use std::{
    ffi::OsStr,
    path::Path,
    process::{Command, ExitStatus},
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
    largest_file: Option<u64>,
}

impl Default for Git {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(60),
            output_limit: 8 * 1024 * 1024,
            largest_file: None,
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
            largest_file: None,
        }
    }

    /// No file that Git writes becomes larger than this: a download ends there, not where the
    /// disk is full.
    pub(crate) fn with_largest_file(self, bytes: u64) -> Self {
        Self {
            largest_file: Some(bytes),
            ..self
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
            ..self.clone()
        }
    }

    /// Same timeout, different stdout cap (reading one large approved blob).
    pub(crate) fn with_output_limit(&self, output_limit: usize) -> Self {
        Self {
            output_limit,
            ..self.clone()
        }
    }

    /// Spawn, feed stdin, collect bounded stdout and stderr, and reap. Fails only when Git cannot
    /// start, exceeds the timeout or the stdout cap; a non-zero exit is returned as `Output`.
    pub(crate) fn output(
        &self,
        repo: &Path,
        args: &[&str],
        stdin: Option<&[u8]>,
        env: &[(&str, &OsStr)],
    ) -> Result<Output> {
        self.spawn(repo, args, stdin, env, None)
    }

    /// `output` of a command that talks to the remote. It keeps the round open while it runs,
    /// even without this process.
    pub(crate) fn transfer(
        &self,
        repo: &Path,
        args: &[&str],
        env: &[(&str, &OsStr)],
        round: Option<&RoundLock>,
    ) -> Result<Output> {
        self.spawn(repo, args, None, env, round)
    }

    #[cfg(not(unix))]
    fn spawn(
        &self,
        repo: &Path,
        args: &[&str],
        stdin: Option<&[u8]>,
        env: &[(&str, &OsStr)],
        round: Option<&RoundLock>,
    ) -> Result<Output> {
        let _ = (repo, args, stdin, env, round);
        Err(Code::GitFailed.err("bounded Git currently supports macOS and Linux only"))
    }

    #[cfg(unix)]
    fn spawn(
        &self,
        repo: &Path,
        args: &[&str],
        stdin: Option<&[u8]>,
        env: &[(&str, &OsStr)],
        round: Option<&RoundLock>,
    ) -> Result<Output> {
        reader::before(subcommand(args));
        let timeout = cancel::time_left(self.timeout);
        let git = programs::git()?;
        let mut cmd = match round {
            Some(round) => watched(&git, round.file(), timeout),
            None => Command::new(git),
        };
        prepare(&mut cmd, repo, args);
        for (key, value) in env {
            cmd.env(key, value);
        }
        if let Some(bytes) = self.largest_file {
            capped(&mut cmd, bytes);
        }
        let bounds = Bounds {
            timeout,
            stdout: self.output_limit,
            truncate: false,
            stderr: STDERR_KEEP,
        };
        bounded(&mut cmd, stdin, &bounds)
            .map_err(|stopped| stopped.error(args, timeout, self.output_limit))
    }
}

/// A write that would make a file larger than `bytes` fails, and Git says so.
#[cfg(unix)]
fn capped(cmd: &mut Command, bytes: u64) {
    use std::os::unix::process::CommandExt;
    // Between fork and exec: async-signal-safe calls only.
    unsafe {
        cmd.pre_exec(move || {
            let mut limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            if libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            limit.rlim_cur = limit.rlim_max.min(bytes as libc::rlim_t);
            if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            Ok(())
        });
    }
}

/// The fixed configuration, directory and environment of every command.
#[cfg(unix)]
fn prepare(cmd: &mut Command, repo: &Path, args: &[&str]) {
    for config in CONFIG {
        cmd.arg("-c").arg(config);
    }
    cmd.args(args).current_dir(repo);
    for key in DROPPED {
        cmd.env_remove(key);
    }
    cmd.envs(FIXED_ENV).env("PATH", programs::path());
    if let Some(parent) = repo.parent().filter(|p| p.is_absolute()) {
        cmd.env("GIT_CEILING_DIRECTORIES", parent);
    }
}

/// What runs instead of Git (`$0`) for a transfer: it starts Git and waits for it, holding the lock
/// as its standard input, which Git does not get. Whatever Git starts and leaves behind (a
/// credential daemon) therefore cannot keep the lock. When Git runs too long, or is killed and
/// may have left a helper talking to the remote, everything in the process group is ended.
///
/// Git has the same limit of its own, for when this process is killed as well: an alarm, which
/// survives exec but not fork, so it is set between the two by the one program every supported
/// system has for that. Without it Git still runs, watched only. The programs Git starts have
/// no alarm. The one for HTTP gives up by itself after as long without any data; `ssh`, or a
/// server that keeps sending a little, may stay until the other side ends it.
#[cfg(unix)]
const WATCH: &str = r#"trap 'kill -KILL 0' ALRM
limit=$1
shift
set -- "$0" "$@"
[ -x /usr/bin/perl ] && set -- /usr/bin/perl -e 'alarm shift; exec { $ARGV[0] } @ARGV; exit 127' "$limit" "$@"
"$@" </dev/null &
wait $!
code=$?
[ $code -gt 128 ] && kill -KILL 0
exit $code"#;

/// `git`, watched by a process that keeps `lock` (and the lock on it) open while Git runs, also
/// when nobody is left to end it after `limit`. No other child of this process gets the lock.
/// The process has to lead a group of its own, as `bounded` makes it.
#[cfg(unix)]
fn watched(git: &Path, lock: &std::fs::File, limit: Duration) -> Command {
    use std::os::{fd::AsRawFd, unix::process::CommandExt};
    let mut cmd = Command::new("/bin/sh");
    let fd = lock.as_raw_fd();
    let seconds = limit.as_secs().saturating_add(5).min(i32::MAX as u64) as libc::c_uint;
    cmd.args(["-c", WATCH]).arg(git).arg(seconds.to_string());
    cmd.args(["-c", "http.lowSpeedLimit=1", "-c"]);
    cmd.arg(format!("http.lowSpeedTime={seconds}"));
    // Between fork and exec: async-signal-safe calls only, on the child's own descriptors. An
    // alarm survives exec. `lock` is borrowed by the caller until the child was spawned.
    unsafe {
        cmd.pre_exec(move || {
            if libc::dup2(fd, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            libc::signal(libc::SIGALRM, libc::SIG_DFL);
            libc::alarm(seconds);
            Ok(())
        });
    }
    cmd
}

/// Limits of one process.
pub(crate) struct Bounds {
    /// For everything: running, and reading its output to the end.
    pub timeout: Duration,
    pub stdout: usize,
    /// Keep the beginning of a longer stdout instead of failing. Stderr always is cut.
    pub truncate: bool,
    pub stderr: usize,
}

/// Why a process has no result. It and everything it started in its group is gone by then.
#[derive(Debug)]
pub(crate) enum Stopped {
    Start(std::io::ErrorKind),
    Cancelled,
    TimedOut,
    TooLong,
    Unreadable,
}

#[cfg(unix)]
impl Stopped {
    fn error(self, args: &[&str], timeout: Duration, limit: usize) -> Error {
        let command = subcommand(args);
        match self {
            Stopped::Start(kind) => Code::GitFailed
                .err(format!("could not start git: {kind}"))
                .details(json!({"command": command})),
            Stopped::Cancelled => Code::Cancelled
                .err(format!("git {command} was cancelled"))
                .details(json!({"command": command})),
            Stopped::TimedOut => Code::GitFailed
                .err(format!("git {command} timed out"))
                .details(json!({"command": command, "timeout_ms": timeout.as_millis() as u64})),
            Stopped::TooLong => Code::GitFailed
                .err(format!("git {command} exceeded the output limit"))
                .details(json!({"command": command, "limit": limit})),
            Stopped::Unreadable => Code::GitFailed.err("could not read Git output"),
        }
    }
}

/// Run one process in a group of its own: spawn, feed stdin, collect bounded stdout and stderr,
/// and reap. It ends with the current call when that is cancelled, and is not even started when
/// it is cancelled already or no time is left. The end of the output is awaited as well, so a
/// process that something else left behind counts against the same limit.
#[cfg(unix)]
pub(crate) fn bounded(
    cmd: &mut Command,
    stdin: Option<&[u8]>,
    bounds: &Bounds,
) -> std::result::Result<Output, Stopped> {
    use std::{io::Write, os::unix::process::CommandExt, process::Stdio, thread};
    // A cancelled call (D1, review 17) stops here; dropping `process` ends the whole process
    // group, like a timeout. `commit` runs uncancellable, so this never cuts a transaction in
    // half.
    if cancel::cancelled() {
        return Err(Stopped::Cancelled);
    }
    if bounds.timeout.is_zero() {
        return Err(Stopped::TimedOut);
    }
    let deadline = Instant::now() + bounds.timeout;
    let child = cmd
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|e| Stopped::Start(e.kind()))?;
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
    let unreadable = |_| Stopped::Unreadable;
    let mut stdout = Pipe::new(
        process.child.stdout.take().map(Into::into),
        !bounds.truncate,
    )
    .map_err(unreadable)?;
    let mut stderr =
        Pipe::new(process.child.stderr.take().map(Into::into), false).map_err(unreadable)?;
    loop {
        if cancel::cancelled() {
            return Err(Stopped::Cancelled);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(Stopped::TimedOut);
        }
        if stdout.open() || stderr.open() {
            let wait = (deadline - now).min(Duration::from_millis(50));
            poll(&[&stdout, &stderr], wait);
            if !stdout.drain(bounds.stdout).map_err(unreadable)? {
                return Err(Stopped::TooLong);
            }
            stderr.drain(bounds.stderr).map_err(unreadable)?;
            continue;
        }
        match process.child.try_wait().map_err(unreadable)? {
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

#[cfg(not(unix))]
pub(crate) fn bounded(
    _: &mut Command,
    _: Option<&[u8]>,
    _: &Bounds,
) -> std::result::Result<Output, Stopped> {
    Err(Stopped::Start(std::io::ErrorKind::Unsupported))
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

/// A Git process that answers one question after another. It only ever reads, so it is killed
/// when it is no longer needed; it also ends by itself when this process does.
#[cfg(unix)]
struct Batch {
    args: Vec<String>,
    process: Process,
    stdin: std::process::ChildStdin,
    stdout: Pipe,
    stderr: Pipe,
}

#[cfg(unix)]
impl Batch {
    fn start(repo: &Path, args: &[&str]) -> Result<Self> {
        use std::{os::unix::process::CommandExt, process::Stdio};
        let stopped = |s: Stopped| s.error(args, Duration::ZERO, 0);
        if cancel::cancelled() {
            return Err(stopped(Stopped::Cancelled));
        }
        let mut cmd = Command::new(programs::git()?);
        prepare(&mut cmd, repo, args);
        let child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|e| stopped(Stopped::Start(e.kind())))?;
        let mut process = Process {
            child,
            reaped: false,
            writer: None,
        };
        let unreadable = |_| Code::GitFailed.err("could not read Git output");
        let child = &mut process.child;
        let stdout = Pipe::new(child.stdout.take().map(Into::into), true).map_err(unreadable)?;
        let stderr = Pipe::new(child.stderr.take().map(Into::into), false).map_err(unreadable)?;
        let stdin =
            (child.stdin.take()).ok_or_else(|| Code::GitFailed.err("could not write to Git"))?;
        Ok(Self {
            args: args.iter().map(|a| (*a).to_owned()).collect(),
            process,
            stdin,
            stdout,
            stderr,
        })
    }

    /// Send `input`, which has to fit an empty pipe, and collect at most `limit` bytes until
    /// `parse` finds its answer in them. Nothing may follow the answer. After an error the
    /// process must not be asked again.
    fn exchange<T>(
        &mut self,
        git: &Git,
        input: &[u8],
        limit: usize,
        parse: impl Fn(&[u8]) -> Result<Option<(T, usize)>>,
    ) -> Result<T> {
        use std::io::Write;
        let args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        let timeout = cancel::time_left(git.timeout);
        let stopped = |s: Stopped| s.error(&args, timeout, limit);
        let deadline = Instant::now() + timeout;
        // A process that is gone closes the pipe; what it left on stderr says why.
        let _ = self.stdin.write_all(input);
        loop {
            if cancel::cancelled() {
                return Err(stopped(Stopped::Cancelled));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(stopped(Stopped::TimedOut));
            }
            let wait = (deadline - now).min(Duration::from_millis(50));
            poll(&[&self.stdout, &self.stderr], wait);
            let before = self.stdout.bytes.len();
            let read = self.stdout.drain(limit);
            if !read.map_err(|_| stopped(Stopped::Unreadable))? {
                return Err(stopped(Stopped::TooLong));
            }
            let read = self.stderr.drain(STDERR_KEEP);
            read.map_err(|_| stopped(Stopped::Unreadable))?;
            if self.stdout.bytes.len() > before {
                if let Some((answer, used)) = parse(&self.stdout.bytes)? {
                    if used != self.stdout.bytes.len() {
                        return Err(Code::GitFailed.err("unexpected cat-file output"));
                    }
                    self.stdout.bytes.clear();
                    return Ok(answer);
                }
            }
            if !self.stdout.open() && !self.stderr.open() {
                let status = self.process.child.wait();
                self.process.reaped = true;
                let out = Output {
                    status: status.map_err(|_| stopped(Stopped::Unreadable))?,
                    stdout: Vec::new(),
                    stderr: std::mem::take(&mut self.stderr.bytes),
                };
                return Err(failure(&args, &out));
            }
        }
    }
}

#[cfg(unix)]
impl Drop for Batch {
    fn drop(&mut self) {
        if !self.process.reaped {
            unsafe {
                libc::kill(-(self.process.child.id() as i32), libc::SIGKILL);
            }
            self.process.reaped = self.process.child.wait().is_ok();
        }
    }
}

#[cfg(not(unix))]
struct Batch;

#[cfg(not(unix))]
impl Batch {
    fn start(_: &Path, _: &[&str]) -> Result<Self> {
        Err(Code::GitFailed.err("bounded Git currently supports macOS and Linux only"))
    }

    fn exchange<T>(
        &mut self,
        _: &Git,
        _: &[u8],
        _: usize,
        _: impl Fn(&[u8]) -> Result<Option<(T, usize)>>,
    ) -> Result<T> {
        Err(Code::GitFailed.err("bounded Git currently supports macOS and Linux only"))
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
    fn new(fd: Option<std::os::fd::OwnedFd>, strict: bool) -> std::io::Result<Self> {
        use std::os::fd::AsRawFd;
        let file = fd.map(std::fs::File::from);
        if let Some(file) = &file {
            let fd = file.as_raw_fd();
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
            {
                return Err(std::io::Error::last_os_error());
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
    fn drain(&mut self, limit: usize) -> std::io::Result<bool> {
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
                Err(e) => return Err(e),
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
    use crate::v2::contract::cancel::{scope, time_left, uncancellable, with_deadline, Cancel};

    /// The budget of a sync round ends a process that is already running and starts none that
    /// could go on, whether or not the call can be cancelled.
    #[test]
    fn a_deadline_ends_git() {
        let dir = tempfile::tempdir().unwrap();
        let ran = dir.path().join("ran");
        let alias = format!("alias.wait=!touch {} && sleep 60", ran.display());
        let sleep = ["-c", &alias, "wait"];
        let git = Git::default();
        for left in [Duration::from_secs(5), Duration::ZERO] {
            let start = Instant::now();
            let error = with_deadline(start + left, || {
                uncancellable(|| git.run(dir.path(), &sleep, None))
            })
            .unwrap_err();
            assert!(Code::GitFailed.is(&error), "{error}");
            let limit = error.details.unwrap()["timeout_ms"].as_u64().unwrap();
            assert!(limit <= left.as_millis() as u64, "{limit}");
            assert!(start.elapsed() < Duration::from_secs(50));
            assert_eq!(std::fs::remove_file(&ran).is_ok(), !left.is_zero());
        }
        let cancel = Cancel::new();
        cancel.cancel();
        let error = scope(&cancel, || git.run(dir.path(), &sleep, None)).unwrap_err();
        assert!(Code::Cancelled.is(&error), "{error}");
        assert!(!ran.exists(), "never started");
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
