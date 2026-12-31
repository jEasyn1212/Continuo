//! A6 · the batch-1 closed loop through the formal `continuo` command and `Service::call`
//! (`docs/plan-m1.md`, "A6 通过脚本的断言顺序"; the beta `continuo-v2` was merged into
//! `continuo` by D1, which also requires the confirming terminal to be the controlling one).
//!
//! Every run uses a temporary HOME with a fictional Claude Code configuration, a temporary
//! bare repository as remote and 0.7 sentinels that must stay untouched. Fake credentials are
//! assembled at run time, so this file never carries one, and every byte the CLI prints is
//! checked for them.
#![cfg(unix)]

use continuo_core::v2::{contract::LocalPaths, effective::Ledger, effects::Slot, writer::Writer};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    os::unix::{
        fs::PermissionsExt,
        io::{AsRawFd, FromRawFd},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};
use tempfile::TempDir;

const ORIGINAL: &[u8] = b"# Paper rules\n\nWrite the test first.\nKeep commits small.\n";

/// A credential-shaped value that exists only at run time.
fn fake_token() -> String {
    ["gh", "p_", "aB3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dE3fG5"].concat()
}

/// Plain Git for test setup and inspection only.
fn git(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_ASKPASS", "/usr/bin/true")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", dir)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.autocrlf=false",
            "-c",
            "user.name=Tester",
            "-c",
            "user.email=tester@example.invalid",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).trim().to_owned(),
    )
}

fn git_ok(dir: &Path, args: &[&str]) -> String {
    let (ok, out) = git(dir, args);
    assert!(ok, "git {args:?} failed");
    out
}

/// A pseudo-terminal pair: (controller, terminal). The CLI sees the terminal on stdin.
/// `openpty`, because `ptsname` answers in one buffer for the whole process: two tests that open
/// a terminal at once could both get the same one, and only one child can have it.
fn pty() -> (fs::File, fs::File) {
    let (mut controller, mut terminal) = (-1, -1);
    // SAFETY: both descriptors are written before they are read, and owned from here on.
    unsafe {
        let opened = libc::openpty(
            &mut controller,
            &mut terminal,
            null_mut(),
            null_mut(),
            null_mut(),
        );
        assert_eq!(opened, 0, "openpty: {}", std::io::Error::last_os_error());
        (
            fs::File::from_raw_fd(controller),
            fs::File::from_raw_fd(terminal),
        )
    }
}

/// Every node under `root`, with bytes and mode (links not followed).
fn snapshot(root: &Path) -> Vec<(PathBuf, Option<Vec<u8>>, u32)> {
    let mut out = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let bytes = if meta.is_dir() {
                dirs.push(path.clone());
                None
            } else {
                Some(fs::read(&path).unwrap())
            };
            out.push((path, bytes, meta.permissions().mode()));
        }
    }
    out.sort();
    out
}

/// Every file under `root` except `.git`, as `/`-separated relative paths.
fn tree(root: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            if entry.file_name() == ".git" {
                continue;
            }
            if entry.file_type().unwrap().is_dir() {
                dirs.push(entry.path());
            } else {
                let rel = entry.path().strip_prefix(root).unwrap().to_owned();
                out.insert(rel.to_str().unwrap().to_owned());
            }
        }
    }
    out
}

struct Lab {
    tmp: TempDir,
    home: PathBuf,
    remote: PathBuf,
    /// Everything the CLI printed, on both streams.
    printed: RefCell<String>,
    /// How the simulated device owner answers the macOS verification (review B M3), through the
    /// test double compiled into this test build only. Empty: like a Mac that cannot verify.
    owner: Cell<&'static str>,
}

impl Lab {
    /// HOME with a fictional Claude Code root, an adjacent credential file the import must not
    /// read, 0.7 sentinels, and an empty bare repository next to it.
    fn new(instructions: &[u8]) -> Self {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        let claude = home.join(".claude");
        fs::create_dir_all(&claude).unwrap();
        // What npm leaves: the version without starting a program.
        let package = home.join(".local/lib/node_modules/@anthropic-ai/claude-code");
        fs::create_dir_all(&package).unwrap();
        fs::write(
            package.join("package.json"),
            r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#,
        )
        .unwrap();
        fs::write(claude.join("CLAUDE.md"), instructions).unwrap();
        fs::set_permissions(claude.join("CLAUDE.md"), fs::Permissions::from_mode(0o644)).unwrap();
        let settings = format!("{{\"env\": {{\"GITHUB_TOKEN\": \"{}\"}}}}\n", fake_token());
        fs::write(claude.join("settings.json"), settings).unwrap();
        fs::create_dir_all(home.join(".continuo")).unwrap();
        fs::write(
            home.join(".continuo/sentinel.txt"),
            b"0.7 data, never touched\n",
        )
        .unwrap();
        let remote = tmp.path().join("remote.git");
        fs::create_dir_all(&remote).unwrap();
        git_ok(&remote, &["init", "--bare", "--quiet"]);
        Self {
            tmp,
            home,
            remote,
            printed: RefCell::default(),
            owner: Cell::new(""),
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_continuo"));
        cmd.env_clear()
            .env("HOME", &self.home)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("GIT_ASKPASS", "/usr/bin/true")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(self.tmp.path())
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if !self.owner.get().is_empty() {
            cmd.env("CONTINUO_TEST_OWNER_AUTH", self.owner.get());
        }
        cmd
    }

    fn finish(&self, out: std::process::Output) -> (i32, Value) {
        let stdout = String::from_utf8(out.stdout).unwrap();
        let stderr = String::from_utf8(out.stderr).unwrap();
        self.printed.borrow_mut().push_str(&stdout);
        self.printed.borrow_mut().push_str(&stderr);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines.len(), 1, "one JSON envelope per call: {stdout}");
        (
            out.status.code().unwrap(),
            serde_json::from_str(lines[0]).unwrap(),
        )
    }

    /// Without a terminal: a batch caller that can never confirm.
    fn run(&self, args: &[&str]) -> (i32, Value) {
        let out = self.command(args).stdin(Stdio::null()).output().unwrap();
        self.finish(out)
    }

    /// On a pseudo-terminal that is the child's controlling terminal (new session, in the
    /// foreground), answering the confirmation prompt with `answer`. What the CLI wrote to the
    /// terminal counts as printed.
    fn run_tty(&self, args: &[&str], answer: &str) -> (i32, Value) {
        let (code, envelope, terminal) = self.on_tty(args, answer, true);
        self.printed.borrow_mut().push_str(&terminal);
        (code, envelope)
    }

    /// The first apply of a landing: a person at the terminal says `y`.
    fn first_apply(&self, args: &[&str]) -> Value {
        let (code, envelope) = self.run_tty(args, "y\n");
        assert_eq!((code, &envelope["ok"]), (0, &true.into()), "{envelope}");
        envelope["data"].clone()
    }

    /// A terminal on stdin that is not the controlling terminal of the CLI: a batch caller.
    fn run_foreign_tty(&self, args: &[&str], answer: &str) -> (i32, Value, String) {
        self.on_tty(args, answer, false)
    }

    fn on_tty(&self, args: &[&str], answer: &str, controlling: bool) -> (i32, Value, String) {
        let (mut controller, terminal) = pty();
        let mut command = self.command(args);
        command.stdin(Stdio::from(terminal));
        if controlling {
            // SAFETY: only async-signal-safe calls between fork and exec.
            unsafe {
                command.pre_exec(|| {
                    if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        // SAFETY: fcntl only changes the descriptor's flags.
        unsafe {
            let fd = controller.as_raw_fd();
            libc::fcntl(
                fd,
                libc::F_SETFL,
                libc::fcntl(fd, libc::F_GETFL) | libc::O_NONBLOCK,
            );
        }
        let child = command.spawn().unwrap();
        drop(command);
        controller.write_all(answer.as_bytes()).unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let mut reader = controller.try_clone().unwrap();
        let finished = done.clone();
        let echo = thread::spawn(move || {
            let mut seen = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => seen.extend_from_slice(&chunk[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if finished.load(Ordering::SeqCst) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
            String::from_utf8_lossy(&seen).into_owned()
        });
        let out = child.wait_with_output().unwrap();
        done.store(true, Ordering::SeqCst);
        let terminal = echo.join().unwrap();
        drop(controller);
        let (code, envelope) = self.finish(out);
        (code, envelope, terminal)
    }

    fn ok(&self, args: &[&str]) -> Value {
        let (code, envelope) = self.run(args);
        assert_eq!(envelope["ok"], true, "{args:?}: {envelope}");
        assert_eq!(code, 0, "{args:?}");
        envelope["data"].clone()
    }

    fn fail(&self, args: &[&str], expected: &str) -> Value {
        let (code, envelope) = self.run(args);
        assert_eq!(envelope["ok"], false, "{args:?}: {envelope}");
        assert_eq!(envelope["error"]["code"], expected, "{args:?}: {envelope}");
        assert_ne!(code, 0, "{args:?} must exit non-zero");
        envelope["error"].clone()
    }

    fn claude_md(&self) -> PathBuf {
        self.home.join(".claude/CLAUDE.md")
    }

    fn library(&self) -> PathBuf {
        self.home.join("library")
    }

    /// How Continuo reports a path under HOME: in its physical form (the temporary directory
    /// may be reached through a link, e.g. `/var` → `/private/var` on macOS).
    fn shown(&self, path: &Path) -> String {
        let rest = path.strip_prefix(&self.home).unwrap();
        let real = self.home.canonicalize().unwrap();
        let real = if rest.as_os_str().is_empty() {
            real
        } else {
            real.join(rest)
        };
        real.to_str().unwrap().to_owned()
    }

    fn config(&self) -> PathBuf {
        self.home.join(".config/continuo")
    }

    /// Nothing below `.config` but the count of system dialogs that did not pass.
    fn only_counted(&self, any: bool) {
        let config = self.home.join(".config");
        let kept = match config.exists() {
            true => tree(&config),
            false => BTreeSet::new(),
        };
        let count = ["json", "lock"].map(|e| format!("continuo/state/owner-checks.{e}"));
        assert_eq!(kept, count.into_iter().filter(|_| any).collect());
    }

    fn staging_head(&self) -> String {
        git_ok(&self.config().join("staging"), &["rev-parse", "main"])
    }

    fn remote_main(&self) -> Option<String> {
        let (ok, out) = git(&self.remote, &["rev-parse", "--verify", "-q", "main"]);
        ok.then_some(out)
    }

    fn mode(&self, path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    /// A library change that arrived reviewed (as a later sync would land it): committed in the
    /// worktree, then staging `main` moved to it.
    fn reviewed_edit(&self, path: &str, bytes: &[u8]) {
        let library = self.library();
        fs::write(library.join(path), bytes).unwrap();
        git_ok(&library, &["add", "--", path]);
        git_ok(&library, &["commit", "--quiet", "-m", "edit: reviewed"]);
        let head = git_ok(&library, &["rev-parse", "HEAD"]);
        git_ok(
            &self.config().join("staging"),
            &["update-ref", "refs/heads/main", &head],
        );
    }

    /// Nothing the CLI printed carries the fake credential, and the 0.7 data is untouched.
    fn assert_clean(&self, legacy: &[(PathBuf, Option<Vec<u8>>, u32)]) {
        assert!(!self.printed.borrow().contains(&fake_token()));
        assert!(!self.printed.borrow().contains("aB3dE5gH7jK9"));
        assert_eq!(snapshot(&self.home.join(".continuo")), legacy);
    }
}

#[test]
fn batch_one_closed_loop_through_the_cli() {
    let lab = Lab::new(ORIGINAL);
    let legacy = snapshot(&lab.home.join(".continuo"));
    let original_mode = lab.mode(&lab.claude_md());
    let remote = lab.remote.to_str().unwrap();

    // Step 1. A remote is a high-risk effect: a batch caller cannot confirm it and nothing is
    // created; a refused macOS verification changes nothing either; a verified one creates the
    // library. There is no `y` for it (review B M3).
    let init = [
        "init",
        "--repo",
        "~/library",
        "--device",
        "paper-desk",
        "--remote",
        remote,
    ];
    let error = lab.fail(&init, "needs_local_confirmation");
    let binding = error["details"]["binding"].as_str().unwrap();
    assert_eq!(binding.len(), 64);
    assert_eq!(error["details"]["effects"][0]["kind"], "remote_change");
    assert_eq!(error["details"]["assurance"], "owner");
    let short = error["details"]["code"].as_str().unwrap().to_owned();
    let expected = format!("{}-{}", &binding[..4], &binding[4..8]).to_uppercase();
    assert_eq!(
        short, expected,
        "the short code is the binding's first eight hex digits"
    );
    assert!(!lab.home.join(".config").exists());
    // D1: a terminal on stdin that is not this process's controlling terminal cannot answer;
    // the call stays a batch call and nothing is prompted on that terminal.
    let (code, foreign, shown) = lab.run_foreign_tty(&init, "y\n");
    assert_eq!(foreign["error"]["code"], "needs_local_confirmation");
    assert_ne!(code, 0);
    assert!(!shown.contains("Confirm?"), "{shown}");
    assert!(!lab.home.join(".config").exists());
    lab.owner.set("cancel");
    let (code, declined) = lab.run_tty(&init, "y\n");
    assert_eq!(declined["error"]["code"], "confirmation_declined");
    assert_eq!(declined["error"]["details"]["reason"], "cancelled");
    assert_ne!(code, 0);
    lab.only_counted(true);
    lab.owner.set("pass");
    let (code, created) = lab.run_tty(&init, "");
    assert_eq!(created["ok"], true, "{created}");
    assert_eq!(code, 0);
    lab.owner.set("");
    assert!(!lab.printed.borrow().contains("[y/N]"));
    assert!(lab.printed.borrow().contains(&format!("确认码 {short}")));
    let created = &created["data"];
    let repo_id = created["repo_id"].as_str().unwrap();
    assert!(uuid::Uuid::parse_str(repo_id).is_ok());
    assert_eq!(created["repo"], lab.shown(&lab.library()));
    assert!(lab.library().join("continuo.toml").is_file());
    assert!(!lab.config().join("local.toml").exists(), "no layout yet");
    let repo_state = fs::read_to_string(lab.config().join("state/repo.toml")).unwrap();
    assert!(repo_state.contains(repo_id));
    assert_eq!(lab.mode(&lab.config().join("state/repo.toml")), 0o600);
    lab.fail(&init, "already_exists");

    let scan = lab.ok(&["scan"]);
    assert_eq!(scan["instances"][0]["agent"], "claude-code");
    assert_eq!(
        scan["instances"][0]["home"],
        lab.shown(&lab.home.join(".claude"))
    );

    // Out-of-scope roots are refused before anything is read.
    let elsewhere = lab.tmp.path().join("elsewhere/.claude");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("CLAUDE.md"), b"# Elsewhere\n").unwrap();
    let preview = ["import", "--agent", "claude-code", "--root"];
    lab.fail(
        &[&preview[..], &["~/.continuo", "--preview"]].concat(),
        "legacy_path_refused",
    );
    lab.fail(
        &[&preview[..], &[".claude", "--preview"]].concat(),
        "invalid_params",
    );
    lab.fail(
        &[&preview[..], &[elsewhere.to_str().unwrap(), "--preview"]].concat(),
        "blocked",
    );
    lab.fail(
        &[
            "import",
            "--agent",
            "cursor",
            "--root",
            "~/.claude",
            "--preview",
        ],
        "not_found",
    );
    let review = lab.ok(&[&preview[..], &["~/.claude", "--preview"]].concat());
    let digest = review["digest"].as_str().unwrap().to_owned();
    assert_eq!(review["items"].as_array().unwrap().len(), 1);
    assert_eq!(review["items"][0]["id"], "claude-code-instructions");
    assert_eq!(review["items"][0]["column"]["column"], "common");
    assert_eq!(review["effects"], serde_json::json!([]));
    let planned: Vec<&str> = review["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        planned,
        [
            "notes/claude-code-instructions.md",
            "sets/common.toml",
            "layouts/default.toml"
        ]
    );
    // A preview goes stale when the source changes after it.
    let commit = [
        "import",
        "--agent",
        "claude-code",
        "--root",
        "~/.claude",
        "--digest",
        &digest,
    ];
    fs::write(
        lab.claude_md(),
        [ORIGINAL, b"Edited after the preview.\n"].concat(),
    )
    .unwrap();
    lab.fail(&commit, "plan_changed");
    fs::write(lab.claude_md(), ORIGINAL).unwrap();
    assert_eq!(
        lab.ok(&[&preview[..], &["~/.claude", "--preview"]].concat())["digest"],
        digest.as_str()
    );

    // Step 2. The confirmed import becomes readable library files and one reviewed commit;
    // native bytes stay the same and nothing has left the machine. An untracked neighbour in
    // the worktree root does not break it (review item 13).
    fs::write(lab.library().join(".DS_Store"), b"\0\0\0\x01Bud1").unwrap();
    let init_commit = lab.staging_head();
    let imported = lab.ok(&commit);
    let import_commit = imported["commit"].as_str().unwrap().to_owned();
    assert_ne!(import_commit, init_commit);
    assert_eq!(lab.staging_head(), import_commit);
    assert_eq!(
        fs::read(lab.library().join("notes/claude-code-instructions.md")).unwrap(),
        ORIGINAL
    );
    let common = fs::read_to_string(lab.library().join("sets/common.toml")).unwrap();
    assert!(common.contains("claude-code-instructions"), "{common}");
    let layout = fs::read_to_string(lab.library().join("layouts/default.toml")).unwrap();
    assert!(layout.contains("home = \"~/.claude\""), "{layout}");
    let local = fs::read_to_string(lab.config().join("local.toml")).unwrap();
    assert!(local.contains("layout = \"default\""), "{local}");
    assert_eq!(lab.mode(&lab.config().join("local.toml")), 0o600);
    assert_eq!(fs::read(lab.claude_md()).unwrap(), ORIGINAL);
    assert_eq!(
        git_ok(&lab.config().join("staging"), &["log", "-1", "--format=%s"]),
        "import: claude-code (1 note)"
    );
    assert_eq!(lab.remote_main(), None, "nothing is published before sync");
    // Importing the same bytes again commits nothing.
    let again = lab.ok(&[&preview[..], &["~/.claude", "--preview"]].concat());
    assert_eq!(again["changes"], serde_json::json!([]));

    // Step 3. The plan shows the new managed block; apply writes it once, a second apply
    // writes nothing, and rollback restores the exact bytes. None of it commits anything.
    let plan = lab.ok(&["plan"]);
    // Plain text, but the first of this landing: a person confirms it.
    assert_eq!(plan["tier"], "confirm");
    assert_eq!(plan["effects"].as_array().unwrap().len(), 1, "{plan}");
    assert_eq!(plan["effects"][0]["kind"], "layout_change");
    assert_eq!(plan["targets"], serde_json::json!(["claude-code"]));
    let files = plan["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["change"], "modify");
    assert_eq!(files[0]["path"], lab.shown(&lab.claude_md()));
    let diff = files[0]["diff"].as_str().unwrap();
    assert!(diff.contains("+<!-- continuo:start -->"), "{diff}");
    assert!(diff.contains("+<!-- continuo:note claude-code-instructions -->"));
    let binding = plan["binding"].as_str().unwrap().to_owned();
    lab.fail(&["apply", "--plan", &"0".repeat(64)], "plan_changed");
    lab.fail(&["apply", "--target", "codex"], "not_found");
    lab.fail(&["apply", "--plan", &binding], "needs_local_confirmation");
    let applied = lab.first_apply(&["apply", "--plan", &binding]);
    assert_eq!(applied["writes"], 1);
    let receipt = applied["receipt"].as_str().unwrap().to_owned();
    let written = fs::read_to_string(lab.claude_md()).unwrap();
    assert!(written.starts_with(std::str::from_utf8(ORIGINAL).unwrap()));
    assert!(written.contains("<!-- continuo:note claude-code-instructions -->\n# Paper rules"));
    assert!(written.ends_with("<!-- continuo:end -->\n"), "{written}");
    assert_eq!(lab.mode(&lab.claude_md()), original_mode);
    let second = lab.ok(&["apply"]);
    assert_eq!(second["writes"], 0);
    assert_eq!(second["receipt"], Value::Null);
    assert_eq!(second["files"][0]["change"], "unchanged");
    assert_eq!(fs::read_to_string(lab.claude_md()).unwrap(), written);
    assert_eq!(lab.staging_head(), import_commit);
    // As if never applied: a person confirms that too.
    lab.fail(&["rollback"], "needs_local_confirmation");
    let rolled = lab.run_tty(&["rollback"], "y\n").1["data"].clone();
    assert_eq!(rolled["reverted"], receipt.as_str());
    assert_eq!(rolled["writes"], 1);
    assert_eq!(fs::read(lab.claude_md()).unwrap(), ORIGINAL);
    assert_eq!(lab.mode(&lab.claude_md()), original_mode);
    lab.fail(&["rollback"], "not_found");
    assert_eq!(lab.staging_head(), import_commit);

    // Step 4. An injected push failure (the remote moved) leaves the local import alone and
    // pushes nothing; once the remote is back to empty, sync fast-forwards it. A stray file in
    // the worktree and the adjacent credential file never leave the machine.
    let foreign = lab.tmp.path().join("foreign");
    git_ok(lab.tmp.path(), &["clone", "--quiet", remote, "foreign"]);
    fs::write(foreign.join("other.txt"), b"someone else\n").unwrap();
    git_ok(&foreign, &["add", "other.txt"]);
    git_ok(&foreign, &["commit", "--quiet", "-m", "foreign"]);
    git_ok(&foreign, &["push", "--quiet", "origin", "main"]);
    let foreign_head = lab.remote_main().unwrap();
    lab.fail(&["sync"], "push_rejected");
    assert_eq!(lab.staging_head(), import_commit);
    assert_eq!(lab.remote_main().as_deref(), Some(foreign_head.as_str()));
    git_ok(&lab.remote, &["update-ref", "-d", "refs/heads/main"]);
    fs::write(lab.library().join("notes/stray.md"), b"# Unreviewed\n").unwrap();
    let synced = lab.ok(&["sync"]);
    assert_eq!(synced["pushed"], true);
    assert_eq!(synced["head"], import_commit.as_str());
    assert_eq!(synced["remote"], import_commit.as_str());
    assert_eq!(lab.remote_main().as_deref(), Some(import_commit.as_str()));
    assert_eq!(lab.ok(&["sync"])["pushed"], false);

    let clone = lab.tmp.path().join("clone");
    git_ok(lab.tmp.path(), &["clone", "--quiet", remote, "clone"]);
    assert_eq!(git_ok(&clone, &["rev-parse", "HEAD"]), import_commit);
    assert_eq!(
        tree(&clone),
        [
            ".gitattributes",
            "continuo.toml",
            "layouts/default.toml",
            "notes/claude-code-instructions.md",
            "sets/common.toml",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    );
    assert_eq!(
        fs::read(clone.join("notes/claude-code-instructions.md")).unwrap(),
        ORIGINAL
    );
    assert_eq!(
        git_ok(&clone, &["log", "--format=%s"]),
        "import: claude-code (1 note)\ninit: create format-1 library"
    );
    for file in tree(&clone) {
        let bytes = fs::read(clone.join(&file)).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains(&fake_token()));
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains(lab.home.to_str().unwrap()));
        assert!(!text.contains(&lab.shown(&lab.home)));
    }
    lab.assert_clean(&legacy);
}

#[test]
fn credentials_are_never_read_and_an_empty_import_builds_no_layout() {
    let instructions = format!("# Rules\n\ntoken = {}\n", fake_token());
    let lab = Lab::new(instructions.as_bytes());
    let legacy = snapshot(&lab.home.join(".continuo"));
    lab.ok(&["init", "--repo", "~/library", "--device", "paper-desk"]);
    let preview = lab.ok(&[
        "import",
        "--agent",
        "claude-code",
        "--root",
        "~/.claude",
        "--preview",
    ]);
    assert_eq!(preview["items"], serde_json::json!([]));
    assert_eq!(preview["changes"], serde_json::json!([]));
    assert_eq!(preview["skipped"][0]["reason"], "not_read");
    let head = lab.staging_head();
    let digest = preview["digest"].as_str().unwrap();
    let committed = lab.ok(&[
        "import",
        "--agent",
        "claude-code",
        "--root",
        "~/.claude",
        "--digest",
        digest,
    ]);
    assert_eq!(committed["commit"], head.as_str());
    assert_eq!(lab.staging_head(), head);
    assert!(!lab.library().join("layouts").exists());
    assert!(!lab.config().join("local.toml").exists());
    lab.fail(&["plan"], "not_found");
    lab.fail(&["apply"], "not_found");
    assert_eq!(fs::read(lab.claude_md()).unwrap(), instructions.as_bytes());
    lab.assert_clean(&legacy);
}

#[test]
fn identity_effects_and_remotes_are_checked_on_every_call() {
    let lab = Lab::new(b"# Rules\n\nSee @docs/extra.md for more.\n");
    let legacy = snapshot(&lab.home.join(".continuo"));
    lab.fail(&["plan"], "not_found");
    lab.fail(&["sync"], "not_found");
    // Only an existing local bare repository can be a remote in batch 1.
    let init = ["init", "--repo", "~/library", "--device", "paper-desk"];
    lab.fail(
        &[
            &init[..],
            &["--remote", "https://example.invalid/library.git"],
        ]
        .concat(),
        "blocked",
    );
    let missing = lab.tmp.path().join("missing.git");
    lab.fail(
        &[&init[..], &["--remote", missing.to_str().unwrap()]].concat(),
        "not_found",
    );
    assert!(!lab.home.join(".config").exists());
    lab.ok(&init);
    // Without a remote, sync commits nothing and pushes nothing.
    let synced = lab.ok(&["sync"]);
    assert_eq!(synced["remote"], Value::Null);
    assert_eq!(synced["pushed"], false);
    assert_eq!(lab.remote_main(), None);
    // An external reference is an effect: the review shows it, the commit refuses it.
    let args = ["import", "--agent", "claude-code", "--root", "~/.claude"];
    let preview = lab.ok(&[&args[..], &["--preview"]].concat());
    assert_eq!(preview["effects"][0]["kind"], "external_reference");
    let digest = preview["digest"].as_str().unwrap();
    lab.fail(&[&args[..], &["--digest", digest]].concat(), "blocked");
    assert!(!lab.library().join("notes").exists());
    // The trusted identity is compared on every open.
    let state = lab.config().join("state/repo.toml");
    let text = fs::read_to_string(&state).unwrap();
    let recorded = text
        .lines()
        .find_map(|l| l.strip_prefix("repo_id = \""))
        .unwrap()
        .trim_end_matches('"')
        .to_owned();
    let other = uuid::Uuid::new_v4().to_string();
    fs::write(&state, text.replace(&recorded, &other)).unwrap();
    lab.fail(&[&args[..], &["--preview"]].concat(), "repo_mismatch");
    lab.fail(&["sync"], "repo_mismatch");
    lab.fail(&["rollback"], "repo_mismatch");
    lab.assert_clean(&legacy);
}

/// C4: an effect of the plan is no longer blocked outright (the batch-one gate is gone); it asks
/// for local confirmation, which a batch caller cannot give and a controlling terminal can.
#[test]
fn effects_need_local_confirmation_and_apply_once_confirmed() {
    let lab = Lab::new(ORIGINAL);
    let legacy = snapshot(&lab.home.join(".continuo"));
    lab.ok(&["init", "--repo", "~/library", "--device", "paper-desk"]);
    let args = ["import", "--agent", "claude-code", "--root", "~/.claude"];
    let digest = lab.ok(&[&args[..], &["--preview"]].concat())["digest"]
        .as_str()
        .unwrap()
        .to_owned();
    lab.ok(&[&args[..], &["--digest", &digest]].concat());
    // A hand edit in the active worktree is never rendered (review item 01) ...
    let note = lab.library().join("notes/claude-code-instructions.md");
    fs::write(&note, [ORIGINAL, b"Run !`make check` first.\n"].concat()).unwrap();
    let error = lab.fail(&["plan"], "blocked");
    assert_eq!(
        error["details"]["paths"],
        serde_json::json!(["notes/claude-code-instructions.md"])
    );
    // ... but a reviewed change that adds a dynamic command is an effect of the plan.
    lab.reviewed_edit(
        "notes/claude-code-instructions.md",
        &[ORIGINAL, b"Run !`make check` first.\n"].concat(),
    );
    let plan = lab.ok(&["plan"]);
    assert_eq!(plan["tier"], "confirm");
    assert_eq!(plan["effects"][0]["kind"], "dynamic_command");
    let binding = plan["binding"].as_str().unwrap();
    let error = lab.fail(&["apply", "--plan", binding], "needs_local_confirmation");
    assert_eq!(error["details"]["effects"][0]["kind"], "dynamic_command");
    assert_eq!(fs::read(lab.claude_md()).unwrap(), ORIGINAL);
    lab.fail(&["rollback"], "not_found");
    // A dynamic command runs code: the terminal's `y` is not asked for, and macOS must verify
    // the device owner (review B M3).
    lab.owner.set("fail");
    let (code, declined) = lab.run_tty(&["apply", "--plan", binding], "y\n");
    assert_eq!(
        declined["error"]["code"], "confirmation_declined",
        "{declined}"
    );
    assert_eq!(declined["error"]["details"]["reason"], "failed");
    assert_ne!(code, 0);
    assert_eq!(fs::read(lab.claude_md()).unwrap(), ORIGINAL);
    lab.owner.set("pass");
    let (code, confirmed, terminal) = lab.on_tty(&["apply", "--plan", binding], "", true);
    assert!(!terminal.contains("[y/N]"), "{terminal}");
    assert_eq!(confirmed["ok"], true, "{confirmed}");
    assert_eq!(code, 0);
    assert!(terminal.contains("会运行的命令"), "{terminal}");
    assert_eq!(confirmed["data"]["writes"], 1);
    let written = fs::read_to_string(lab.claude_md()).unwrap();
    assert!(written.contains("Run !`make check` first."), "{written}");
    // The landing is recorded in the effective ledger in the same transaction.
    let paths = LocalPaths::new(lab.config().canonicalize().unwrap());
    let ledger = Ledger::load(&paths, &Writer::new(&paths)).unwrap().ledger;
    let reviewed = git_ok(&lab.library(), &["rev-parse", "HEAD"]);
    assert_eq!(
        ledger.landings["claude-code"].commit_of(Slot::Always, "claude-code-instructions"),
        Some(reviewed.as_str()),
    );
    lab.fail(&["rollback"], "needs_local_confirmation");
    let rolled = lab.run_tty(&["rollback"], "y\n").1["data"].clone();
    assert_eq!(rolled["writes"], 1, "{rolled}");
    assert_eq!(fs::read(lab.claude_md()).unwrap(), ORIGINAL);
    lab.assert_clean(&legacy);
}

/// N1 is closed by C4, so `secret.grant` is registered. Through the real binary a batch caller
/// only learns it needs local confirmation, a controlling terminal reaches C3 (there is no such
/// secret here), and this machine's `programs.toml` is checked before anything is asked. The
/// C4 commands answer from the same service.
#[test]
fn secret_grant_and_held_through_the_binary() {
    let lab = Lab::new(ORIGINAL);
    let legacy = snapshot(&lab.home.join(".continuo"));
    lab.ok(&["init", "--repo", "~/library", "--device", "paper-desk"]);
    let args = ["import", "--agent", "claude-code", "--root", "~/.claude"];
    let digest = lab.ok(&[&args[..], &["--preview"]].concat())["digest"]
        .as_str()
        .unwrap()
        .to_owned();
    lab.ok(&[&args[..], &["--digest", &digest]].concat());
    let held = lab.ok(&["held"]);
    assert_eq!(held["held"], serde_json::json!([]), "{held}");
    assert_eq!(held["records"], serde_json::json!([]), "{held}");
    lab.fail(&["undo", "--record", "nowhere"], "not_found");

    let input = lab.tmp.path().join("grant.json");
    fs::write(&input, br#"{"id": "paper", "target": "claude-code"}"#).unwrap();
    let call = ["call", "secret.grant", "--input", input.to_str().unwrap()];
    lab.fail(&call, "needs_local_confirmation");
    let (code, reached) = lab.run_tty(&call, "y\n");
    assert_ne!(code, 0);
    let reached_code = reached["error"]["code"].as_str().unwrap();
    assert!(
        ![
            "not_implemented",
            "needs_local_confirmation",
            "invalid_format_v1"
        ]
        .contains(&reached_code),
        "{reached}"
    );
    // A program path that is not absolute is refused before anything is shown.
    fs::write(
        lab.config().join("programs.toml"),
        "[programs.claude-code]\nnode = \"bin/node\"\n",
    )
    .unwrap();
    lab.fail(&call, "invalid_format_v1");
    let (code, refused) = lab.run_tty(&call, "y\n");
    assert_ne!(code, 0);
    assert_eq!(refused["error"]["code"], "invalid_format_v1", "{refused}");
    assert!(!lab.printed.borrow().contains("需要你确认"));
    fs::write(
        lab.config().join("programs.toml"),
        "[programs.claude-code]\nnode = \"/usr/bin/env\"\n\n[variables.claude-code]\npaper = \"PAPER_TOKEN\"\n",
    )
    .unwrap();
    let (_, reached) = lab.run_tty(&call, "y\n");
    assert_eq!(reached["error"]["code"], reached_code, "{reached}");
    lab.assert_clean(&legacy);
}

#[test]
fn managed_blocks_errors_and_usage_through_the_cli() {
    let lab = Lab::new(ORIGINAL);
    let legacy = snapshot(&lab.home.join(".continuo"));
    // Review item 20: no arguments is a usage error like any other; --help is text.
    let (code, usage) = lab.run(&[]);
    assert_eq!(code, 2);
    assert_eq!(usage["error"]["code"], "usage");
    let help = lab
        .command(&["--help"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8(help.stdout)
        .unwrap()
        .starts_with("continuo init"));

    lab.ok(&["init", "--repo", "~/library", "--device", "paper-desk"]);
    let args = ["import", "--agent", "claude-code", "--root", "~/.claude"];
    let digest = lab.ok(&[&args[..], &["--preview"]].concat())["digest"]
        .as_str()
        .unwrap()
        .to_owned();
    lab.ok(&[&args[..], &["--digest", &digest]].concat());
    let plan = lab.ok(&["plan"]);
    assert!(plan["manual_steps"][0]
        .as_str()
        .unwrap()
        .contains("原文仍在，交接前会出现重复"));
    assert!(lab.printed.borrow().contains("原文仍在"));
    assert_eq!(lab.first_apply(&["apply"])["writes"], 1);
    let written = fs::read_to_string(lab.claude_md()).unwrap();

    // Review item 02: edits outside the block are kept, an edit inside stops the apply.
    let outside = format!("Local preface\r\n{written}trailing words");
    fs::write(lab.claude_md(), &outside).unwrap();
    assert_eq!(lab.ok(&["apply"])["writes"], 0);
    assert_eq!(fs::read_to_string(lab.claude_md()).unwrap(), outside);
    let marker = "<!-- continuo:note claude-code-instructions -->\n";
    let inside = outside.replacen(marker, &format!("{marker}My own line.\n"), 1);
    fs::write(lab.claude_md(), &inside).unwrap();
    lab.fail(&["apply"], "external_change");
    assert_eq!(fs::read_to_string(lab.claude_md()).unwrap(), inside);
    fs::write(lab.claude_md(), &outside).unwrap();

    // Review item 04: an unknown local.toml key shaped like a credential is echoed on
    // neither stream.
    let local = lab.config().join("local.toml");
    let text = fs::read_to_string(&local).unwrap();
    fs::write(&local, format!("{text}{} = 1\n", fake_token())).unwrap();
    let error = lab.fail(&["plan"], "invalid_format_v1");
    assert!(error["message"].as_str().unwrap().contains("不认识的字段"));
    fs::write(&local, &text).unwrap();
    assert_eq!(lab.ok(&["apply"])["writes"], 0);
    lab.assert_clean(&legacy);
}

/// Review B recheck M3 F7: every process counts together, whatever terminal it opened.
#[test]
fn a_new_process_does_not_bring_the_dialog_back() {
    let lab = Lab::new(ORIGINAL);
    let remote = lab.remote.to_str().unwrap();
    let init = ["init", "--repo", "~/library", "--device", "paper-desk"];
    let init = [&init[..], &["--remote", remote]].concat();
    for owner in ["cancel", "fail", "cancel"] {
        lab.owner.set(owner);
        let (_, refused, _) = lab.on_tty(&init, "y\n", true);
        assert_eq!(refused["error"]["code"], "confirmation_declined");
    }
    // Even an owner who would pass is not asked now, and neither is the terminal.
    lab.owner.set("pass");
    let (code, refused, terminal) = lab.on_tty(&init, "y\n", true);
    assert_ne!(code, 0);
    let error = &refused["error"];
    assert_eq!(error["code"], "needs_local_confirmation", "{refused}");
    assert_eq!(error["details"]["reason"], "owner_paused", "{refused}");
    assert!(error["message"].as_str().unwrap().contains("再等"));
    assert!(!terminal.contains("Touch ID"), "{terminal}");
    assert!(!lab.library().exists());
}

/// Review B M3, the original counterexample: a script that opens its own pseudo-terminal, leads
/// the session and makes it the controlling terminal (`pty.fork`; here `setsid` + `TIOCSCTTY`)
/// passes every terminal check and can type `y`. That `y` still confirms plain text (restoring
/// a hand-edited block), but a high-risk plan never asks for it: without macOS verifying the
/// device owner nothing is confirmed, and failing that verification declines as well.
#[test]
fn a_script_owned_terminal_confirms_text_but_never_high_risk() {
    let lab = Lab::new(ORIGINAL);
    let legacy = snapshot(&lab.home.join(".continuo"));
    let remote = lab.remote.to_str().unwrap();
    let init = [
        "init",
        "--repo",
        "~/library",
        "--device",
        "paper-desk",
        "--remote",
        remote,
    ];
    for (owner, reason) in [
        ("", "unavailable"),
        ("fail", "failed"),
        ("cancel", "cancelled"),
    ] {
        lab.owner.set(owner);
        let printed = lab.printed.borrow().len();
        let (code, refused, terminal) = lab.on_tty(&init, "y\ny\nyes\n", true);
        // Recheck F6: this test build says on stderr that its verification is a double.
        let warned = lab.printed.borrow()[printed..]
            .matches("warning: test build")
            .count();
        assert_eq!(warned, 1, "{terminal}");
        assert_ne!(code, 0);
        assert_eq!(
            refused["error"]["code"], "confirmation_declined",
            "{refused}"
        );
        assert_eq!(refused["error"]["details"]["assurance"], "owner");
        assert_eq!(refused["error"]["details"]["reason"], reason);
        assert!(!terminal.contains("[y/N]"), "{terminal}");
        assert!(terminal.contains("Touch ID 或登录密码"), "{terminal}");
        lab.only_counted(!owner.is_empty());
        assert!(lab.remote_main().is_none());
    }
    lab.owner.set("");
    let version = lab.ok(&["call", "system.version"]);
    assert_eq!(version["owner_auth"], "test-double", "{version}");

    // Plain text: the same script-owned terminal confirms with `y`.
    lab.ok(&["init", "--repo", "~/library", "--device", "paper-desk"]);
    let args = ["import", "--agent", "claude-code", "--root", "~/.claude"];
    let digest = lab.ok(&[&args[..], &["--preview"]].concat())["digest"]
        .as_str()
        .unwrap()
        .to_owned();
    lab.ok(&[&args[..], &["--digest", &digest]].concat());
    assert_eq!(lab.first_apply(&["apply"])["writes"], 1);
    let written = fs::read_to_string(lab.claude_md()).unwrap();
    let marker = "<!-- continuo:note claude-code-instructions -->\n";
    let edited = written.replacen(marker, &format!("{marker}Edited by hand.\n"), 1);
    assert_ne!(edited, written);
    fs::write(lab.claude_md(), &edited).unwrap();
    let reclaim = [
        "reclaim",
        "--target",
        "claude-code",
        "--path",
        "~/.claude/CLAUDE.md",
        "--action",
        "restore",
    ];
    lab.fail(&reclaim, "needs_local_confirmation");
    let (code, restored, terminal) = lab.on_tty(&reclaim, "y\n", true);
    assert_eq!(restored["ok"], true, "{restored}");
    assert_eq!(code, 0);
    assert!(terminal.contains("[y/N]"), "{terminal}");
    assert!(!terminal.contains("Touch ID"), "{terminal}");
    let now = fs::read_to_string(lab.claude_md()).unwrap();
    assert!(!now.contains("Edited by hand."), "{now}");
    lab.assert_clean(&legacy);
}
