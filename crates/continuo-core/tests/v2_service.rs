//! A6 · batch-1 review regressions through `Service::call` (review items 01–05, 08, 09,
//! 11–16 and 18; the Git- and writer-level halves are in `v2_git.rs` and `v2_writer.rs`, the
//! CLI halves in `continuo-cli/tests/v2_smoke.rs`).
//!
//! Every test owns a temporary HOME with a fictional Claude Code configuration, a temporary
//! bare repository and a 0.7 sentinel. Fake credentials are assembled at run time.
#![cfg(unix)]

mod grades;

use continuo_core::{
    v2::{
        contract::{
            authorize, catalog::Confirm, Caller, Changeset, ConfirmationBinding,
            ConfirmationRequest, Decision, Effect, EffectKind, Effects, FileChange, LegacyDirs,
            LocalConfirmer, LocalPaths, NodeState, PathGuard, Policy, TxLock,
        },
        service::{envelope, Service, ServiceEnv},
        writer::Writer,
    },
    Error,
};
use serde_json::{json, Value};
use std::{
    ffi::OsStr,
    fs,
    io::Write,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::TempDir;

const ORIGINAL: &[u8] = b"# Paper rules\n\nWrite the test first.\nKeep commits small.\n";
const NOTE: &str = "notes/claude-code-instructions.md";

/// A credential-shaped value that exists only at run time.
fn fake_token() -> String {
    ["gh", "p_", "aB3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dE3fG5"].concat()
}

const TOKEN_PART: &str = "aB3dE5gH7jK9";

/// Plain Git for test setup and inspection only.
fn git_with(dir: &Path, args: &[&str], stdin: Option<&[u8]>, env: &[(&str, &OsStr)]) -> String {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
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
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in ["GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE"] {
        cmd.env_remove(key);
    }
    for (key, value) in env {
        cmd.env(key, value);
    }
    let mut child = cmd.spawn().unwrap();
    if let Some(bytes) = stdin {
        child.stdin.take().unwrap().write_all(bytes).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn git(dir: &Path, args: &[&str]) -> String {
    git_with(dir, args, None, &[])
}

fn bare(dir: &Path) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "--bare", "--quiet"]);
    dir.to_path_buf()
}

fn remote_main(remote: &Path) -> Option<String> {
    let out = git(
        remote,
        &["for-each-ref", "--format=%(objectname)", "refs/heads/main"],
    );
    (!out.is_empty()).then_some(out)
}

/// Commit `path` = `bytes` on top of `main` of a bare repository without touching any worktree,
/// the way an interrupted or bypassing writer would.
fn raw_commit(repo: &Path, path: &str, bytes: &[u8]) -> String {
    let scratch = TempDir::new().unwrap();
    let index = scratch.path().join("index");
    let env: [(&str, &OsStr); 1] = [("GIT_INDEX_FILE", index.as_os_str())];
    let parent = git(repo, &["rev-parse", "main"]);
    git_with(repo, &["read-tree", "main"], None, &env);
    let oid = git_with(repo, &["hash-object", "-w", "--stdin"], Some(bytes), &[]);
    let info = format!("100644,{oid},{path}");
    git_with(
        repo,
        &["update-index", "--add", "--cacheinfo", &info],
        None,
        &env,
    );
    let tree = git_with(repo, &["write-tree"], None, &env);
    let commit = git_with(
        repo,
        &["commit-tree", &tree, "-p", &parent],
        Some(b"edit: raw"),
        &[],
    );
    git(repo, &["update-ref", "refs/heads/main", &commit, &parent]);
    commit
}

struct Approve;

impl LocalConfirmer for Approve {
    fn confirm(&self, r: &ConfirmationRequest) -> Decision {
        continuo_core::v2::contract::owner::testing::approve(r)
    }
}

struct Lab {
    tmp: TempDir,
    home: PathBuf,
    remote: PathBuf,
    service: Service,
}

impl Lab {
    fn new(instructions: &[u8]) -> Self {
        // SAFETY: umask only sets the process file-creation mask.
        unsafe { libc::umask(0o022) };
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
        fs::create_dir_all(home.join(".continuo")).unwrap();
        fs::write(home.join(".continuo/sentinel.txt"), b"0.7 data\n").unwrap();
        let remote = bare(&tmp.path().join("remote.git"));
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        Self {
            tmp,
            home,
            remote,
            service: Service::new(env),
        }
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, Error> {
        self.service
            .call(&Caller::cli_batch(Policy::FULL), method, params)
    }

    fn confirmed(&self, method: &str, params: Value) -> Result<Value, Error> {
        grades::nobody_else(|caller| self.service.call(caller, method, params.clone()));
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(Approve));
        self.service.call(&caller, method, params)
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        self.call(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
    }

    /// The first apply of a landing is confirmed also for plain text: it starts the automatic
    /// writes there.
    fn first_apply(&self) -> Value {
        self.fail("local.apply", json!({}), "needs_local_confirmation");
        self.confirmed("local.apply", json!({}))
            .unwrap_or_else(|e| panic!("local.apply: {e} {:?}", e.details))
    }

    fn fail(&self, method: &str, params: Value, code: &str) -> Error {
        let e = self
            .call(method, params)
            .expect_err(&format!("{method} must fail with {code}"));
        assert_eq!(e.code, code, "{method}: {e} {:?}", e.details);
        e
    }

    fn init(&self) {
        self.ok(
            "repo.init",
            json!({"repo": "~/library", "device": "paper-desk"}),
        );
    }

    fn init_with_remote(&self) {
        self.confirmed(
            "repo.init",
            json!({"repo": "~/library", "device": "paper-desk", "remote": self.remote}),
        )
        .unwrap();
    }

    fn import(&self) -> Value {
        let preview = self.ok(
            "import.preview",
            json!({"agent": "claude-code", "root": "~/.claude"}),
        );
        self.ok(
            "import.commit",
            json!({"agent": "claude-code", "root": "~/.claude", "preview": preview["digest"]}),
        )
    }

    fn claude_md(&self) -> PathBuf {
        self.home.join(".claude/CLAUDE.md")
    }

    fn library(&self) -> PathBuf {
        self.home.join("library")
    }

    fn config(&self) -> PathBuf {
        self.home.join(".config/continuo")
    }

    fn staging(&self) -> PathBuf {
        self.config().join("staging")
    }

    fn head(&self) -> String {
        git(&self.staging(), &["rev-parse", "main"])
    }

    fn worktree_head(&self) -> String {
        git(&self.library(), &["rev-parse", "HEAD"])
    }

    /// A library change that arrived reviewed (as a later sync would land it): committed in
    /// the worktree, then `main` moved to it, so worktree and `main` agree.
    fn reviewed_edit(&self, path: &str, bytes: &[u8]) {
        let library = self.library();
        fs::create_dir_all(library.join(path).parent().unwrap()).unwrap();
        fs::write(library.join(path), bytes).unwrap();
        git(&library, &["add", "--", path]);
        git(&library, &["commit", "--quiet", "-m", "edit: reviewed"]);
        let head = git(&library, &["rev-parse", "HEAD"]);
        git(&self.staging(), &["update-ref", "refs/heads/main", &head]);
    }

    fn sentinel_intact(&self) {
        assert_eq!(
            fs::read(self.home.join(".continuo/sentinel.txt")).unwrap(),
            b"0.7 data\n"
        );
    }
}

fn shown(e: &Error) -> String {
    format!("{} {}", e.message, e.details.clone().unwrap_or_default())
}

/// `always = [...]` emptied, whatever the canonical layout of the array.
fn without_references(set: &str) -> String {
    let start = set.find("always = [").expect("an always list");
    let end = start + set[start..].find(']').unwrap() + 1;
    format!("{}always = []{}", &set[..start], &set[end..])
}

// ---------------------------------------------------------------------------------------------
// 01 · only reviewed bytes, approved roots and screened notes are rendered

#[test]
fn unreviewed_worktree_changes_never_reach_a_native_file() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    lab.import();
    // A note edited only in the active worktree, carrying a credential-shaped value.
    let note = lab.library().join(NOTE);
    fs::write(
        &note,
        format!("# Paper rules\n\ntoken = {}\n", fake_token()),
    )
    .unwrap();
    let e = lab.fail("local.plan", json!({}), "blocked");
    assert_eq!(e.details.as_ref().unwrap()["paths"], json!([NOTE]));
    let e = lab.fail("local.apply", json!({}), "blocked");
    assert!(!shown(&e).contains(TOKEN_PART));
    assert_eq!(fs::read(lab.claude_md()).unwrap(), ORIGINAL);
    fs::write(&note, ORIGINAL).unwrap();

    // A layout whose home was moved in the worktree only.
    let layout = lab.library().join("layouts/default.toml");
    let text = fs::read_to_string(&layout).unwrap();
    let elsewhere = lab.home.join("elsewhere/.claude");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(&layout, text.replace("~/.claude", "~/elsewhere/.claude")).unwrap();
    let e = lab.fail("local.apply", json!({}), "blocked");
    assert_eq!(e.details.unwrap()["paths"], json!(["layouts/default.toml"]));
    assert!(!elsewhere.join("CLAUDE.md").exists());
    fs::write(&layout, text).unwrap();

    // An untracked copy of a referenced note counts as unreviewed too.
    fs::write(
        lab.library().join("notes/claude-code-instructions.md.age"),
        b"x",
    )
    .unwrap();
    lab.fail("local.plan", json!({}), "blocked");
    fs::remove_file(lab.library().join("notes/claude-code-instructions.md.age")).unwrap();

    assert_eq!(lab.first_apply()["writes"], 1);
    lab.sentinel_intact();
}

#[test]
fn reviewed_changes_still_need_an_approved_root_and_a_screened_note() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    lab.import();
    // The approved root is the landing identity in the effective ledger.
    let paths = lab.service.env().paths();
    let ledger = continuo_core::v2::effective::Ledger::load(paths, &Writer::new(paths))
        .unwrap()
        .ledger;
    assert!(ledger.landings.contains_key("claude-code"), "{ledger:?}");
    // A reviewed layout that points somewhere this machine never approved.
    let layout = fs::read_to_string(lab.library().join("layouts/default.toml")).unwrap();
    let other = lab.home.join("other/.claude");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("CLAUDE.md"), b"# Other\n").unwrap();
    lab.reviewed_edit(
        "layouts/default.toml",
        layout.replace("~/.claude", "~/other/.claude").as_bytes(),
    );
    // C4: a root this machine never approved is a layout change of the landing; it waits for
    // a local confirmation instead of being refused outright.
    let e = lab.fail("local.apply", json!({}), "needs_local_confirmation");
    assert_eq!(e.details.unwrap()["effects"][0]["kind"], "layout_change");
    assert_eq!(fs::read(other.join("CLAUDE.md")).unwrap(), b"# Other\n");
    lab.reviewed_edit("layouts/default.toml", layout.as_bytes());
    // A reviewed note that carries a credential-shaped value is never handed to the adapter.
    let leak = format!("# Paper rules\n\ntoken = {}\n", fake_token());
    lab.reviewed_edit(NOTE, leak.as_bytes());
    let e = lab.fail("local.plan", json!({}), "blocked");
    assert!(!shown(&e).contains(TOKEN_PART));
    lab.fail("local.apply", json!({}), "blocked");
    assert_eq!(fs::read(lab.claude_md()).unwrap(), ORIGINAL);
    lab.sentinel_intact();
}

// ---------------------------------------------------------------------------------------------
// 02 · a managed block is compared with what this machine last wrote

#[test]
fn hand_edits_inside_a_managed_block_are_never_overwritten() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    lab.import();
    let plan = lab.ok("local.plan", json!({}));
    // The original stays outside the block until takeover (C5); the plan says so.
    let steps = plan["manual_steps"].as_array().unwrap();
    assert!(
        steps
            .iter()
            .any(|s| s.as_str().unwrap().contains("原文仍在，交接前会出现重复")),
        "{steps:?}"
    );
    assert_eq!(lab.first_apply()["writes"], 1);
    let written = fs::read_to_string(lab.claude_md()).unwrap();

    // Edits outside the block (a CRLF preface, a suffix without a newline) are kept.
    let outside = format!("Local preface\r\n{written}trailing words");
    fs::write(lab.claude_md(), &outside).unwrap();
    assert_eq!(lab.ok("local.apply", json!({}))["writes"], 0);
    assert_eq!(fs::read_to_string(lab.claude_md()).unwrap(), outside);

    // An edit inside the block stops both plan and apply; the hand edit stays.
    let marker = "<!-- continuo:note claude-code-instructions -->\n";
    let inside = outside.replacen(marker, &format!("{marker}My own line.\n"), 1);
    assert_ne!(inside, outside);
    fs::write(lab.claude_md(), &inside).unwrap();
    lab.fail("local.plan", json!({}), "external_change");
    lab.fail("local.apply", json!({}), "external_change");
    assert_eq!(fs::read_to_string(lab.claude_md()).unwrap(), inside);

    // So does removing the block by hand.
    let removed = format!(
        "Local preface\r\n{}",
        std::str::from_utf8(ORIGINAL).unwrap()
    );
    fs::write(lab.claude_md(), &removed).unwrap();
    lab.fail("local.apply", json!({}), "external_change");
    assert_eq!(fs::read_to_string(lab.claude_md()).unwrap(), removed);

    fs::write(lab.claude_md(), &outside).unwrap();
    assert_eq!(lab.ok("local.apply", json!({}))["writes"], 0);
    lab.sentinel_intact();
}

#[test]
fn a_managed_block_this_machine_has_no_record_of_is_not_taken_over() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    lab.import();
    assert_eq!(lab.first_apply()["writes"], 1);
    let written = fs::read(lab.claude_md()).unwrap();
    // The file carries a managed block, but this machine holds no receipt for it. The
    // effective ledger is no longer the one the newest receipt wrote, so C4 refuses first.
    fs::remove_dir_all(lab.config().join("state/writer")).unwrap();
    lab.fail("local.plan", json!({}), "external_change");
    lab.fail("local.apply", json!({}), "external_change");
    assert_eq!(fs::read(lab.claude_md()).unwrap(), written);
}

// ---------------------------------------------------------------------------------------------
// 03 · removing what a block rendered is a deletion

#[test]
fn removing_the_last_reference_is_a_deletion_that_waits_for_confirmation() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    lab.import();
    assert_eq!(lab.first_apply()["writes"], 1);
    // An ordinary reviewed edit of the note: plain text, applied without confirmation.
    lab.reviewed_edit(
        NOTE,
        b"# Paper rules\n\nWrite the test first.\nKeep commits small.\nReview before merging.\n",
    );
    let plan = lab.ok("local.plan", json!({}));
    assert_eq!(plan["effects"], json!([]));
    assert_eq!(plan["tier"], "auto");
    assert_eq!(lab.ok("local.apply", json!({}))["writes"], 1);
    // Nothing changed: no effect, no write.
    let plan = lab.ok("local.plan", json!({}));
    assert_eq!(plan["effects"], json!([]));
    assert_eq!(lab.ok("local.apply", json!({}))["writes"], 0);
    // The common set stops referencing the note: the block goes away, which is a deletion.
    let set = fs::read_to_string(lab.library().join("sets/common.toml")).unwrap();
    lab.reviewed_edit("sets/common.toml", without_references(&set).as_bytes());
    let plan = lab.ok("local.plan", json!({}));
    assert_eq!(plan["tier"], "confirm", "{plan}");
    let kinds: Vec<&str> = plan["effects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"deletion"), "{kinds:?}");
    let before = fs::read(lab.claude_md()).unwrap();
    // C4: the deletion is no longer refused outright; it waits for a local confirmation.
    let e = lab.fail("local.apply", json!({}), "needs_local_confirmation");
    assert_eq!(e.details.unwrap()["effects"][0]["kind"], "deletion");
    assert_eq!(fs::read(lab.claude_md()).unwrap(), before);
    let applied = lab
        .confirmed("local.apply", json!({}))
        .unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(applied["writes"], 1, "{applied}");
    let after = fs::read_to_string(lab.claude_md()).unwrap();
    assert!(
        !after.contains("continuo:note claude-code-instructions"),
        "{after}"
    );
}

// ---------------------------------------------------------------------------------------------
// 04 · nothing credential-shaped is echoed

#[test]
fn credential_shaped_values_never_reach_an_envelope_or_a_prompt() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    lab.import();
    let local = lab.config().join("local.toml");
    let text = fs::read_to_string(&local).unwrap();
    fs::write(&local, format!("{text}{} = 1\n", fake_token())).unwrap();
    let e = lab.fail("local.plan", json!({}), "invalid_format_v1");
    assert!(e.message.contains("不认识的字段"), "{e}");
    assert!(!shown(&e).contains(TOKEN_PART));
    assert!(!envelope(Err(e)).to_string().contains(TOKEN_PART));
    fs::write(&local, &text).unwrap();

    // Whatever a parser, Git or a handler puts into a message, a detail or a key is screened
    // on the way out.
    let leaked = Error::new("git_failed", format!("remote said {}", fake_token()))
        .details(json!({"stderr": fake_token(), fake_token(): [fake_token()]}));
    let out = envelope(Err(leaked)).to_string();
    assert!(!out.contains(TOKEN_PART), "{out}");
    assert!(out.contains("[redacted]"));

    // A confirmation request redacts effect paths and entries, not only details.
    let effects = Effects(vec![Effect {
        kind: EffectKind::RemoteChange,
        path: Some(format!("/remote/{}", fake_token())),
        entry: Some(fake_token()),
        detail: fake_token(),
    }]);
    let binding = ConfirmationBinding::new("repo.init", Vec::new(), "", "", "0".repeat(64));
    let e = authorize(
        Confirm::IfHighRisk,
        &Caller::cli_batch(Policy::FULL),
        &binding,
        &effects,
        &[fake_token()],
    )
    .unwrap_err();
    assert_eq!(e.code, "needs_local_confirmation");
    assert!(!shown(&e).contains(TOKEN_PART), "{}", shown(&e));
}

// ---------------------------------------------------------------------------------------------
// 05 · this machine's own paths never leave it

#[test]
fn this_machines_home_never_enters_a_commit_or_the_remote() {
    let lab = Lab::new(ORIGINAL);
    lab.init_with_remote();
    let text = format!(
        "# Meeting\n\nNotes are in {}/Documents/meeting.md\n",
        lab.home.display()
    );
    fs::write(lab.claude_md(), &text).unwrap();
    let head = lab.head();
    let preview = lab.ok(
        "import.preview",
        json!({"agent": "claude-code", "root": "~/.claude"}),
    );
    let e = lab.fail(
        "import.commit",
        json!({"agent": "claude-code", "root": "~/.claude", "preview": preview["digest"]}),
        "scan_rejected",
    );
    assert_eq!(
        e.details.as_ref().unwrap()["findings"][0]["rule"],
        "absolute_path"
    );
    assert!(!shown(&e).contains(lab.home.to_str().unwrap()));
    assert_eq!(lab.head(), head);

    // The physical form of the configuration root, committed around Continuo, is refused at
    // push time and nothing is sent.
    let config = fs::canonicalize(lab.config()).unwrap();
    lab.reviewed_edit(
        "notes/where.md",
        format!("# Where\n\nState is in {}/state\n", config.display()).as_bytes(),
    );
    let e = lab.fail("sync.run", json!({}), "scan_rejected");
    assert_eq!(e.details.unwrap()["findings"][0]["rule"], "absolute_path");
    assert_eq!(remote_main(&lab.remote), None);
}

// ---------------------------------------------------------------------------------------------
// 08 · the remote is the one approved at init

#[test]
fn a_changed_remote_is_not_pushed_to() {
    let lab = Lab::new(ORIGINAL);
    lab.init_with_remote();
    lab.import();
    let approved = fs::read_to_string(lab.config().join("state/remote.toml")).unwrap();
    assert!(approved.contains("url = "), "{approved}");
    // Another bare repository, configured the ordinary Git way.
    let other = bare(&lab.tmp.path().join("other.git"));
    git(
        &lab.staging(),
        &["config", "remote.origin.url", other.to_str().unwrap()],
    );
    lab.fail("sync.run", json!({}), "blocked");
    assert_eq!(remote_main(&lab.remote), None);
    assert_eq!(remote_main(&other), None);
    // The approved URL, but it now names a different directory.
    git(
        &lab.staging(),
        &["config", "remote.origin.url", lab.remote.to_str().unwrap()],
    );
    let moved = lab.tmp.path().join("moved.git");
    fs::rename(&lab.remote, &moved).unwrap();
    symlink(&other, &lab.remote).unwrap();
    // Refused either as an unapproved link on the way or as a different directory.
    let e = lab.call("sync.run", json!({})).unwrap_err();
    assert!(matches!(e.code.as_str(), "blocked" | "out_of_scope"), "{e}");
    assert_eq!(remote_main(&other), None);
    assert_eq!(remote_main(&moved), None);
    fs::remove_file(&lab.remote).unwrap();
    fs::rename(&moved, &lab.remote).unwrap();
    // Back to the approved remote, sync publishes.
    let synced = lab.ok("sync.run", json!({}));
    assert_eq!(synced["pushed"], true);
    assert_eq!(remote_main(&lab.remote), Some(lab.head()));
}

// ---------------------------------------------------------------------------------------------
// 09 · staging must hold the trusted library

#[test]
fn staging_that_holds_another_library_is_refused_everywhere() {
    let lab = Lab::new(ORIGINAL);
    lab.init_with_remote();
    lab.import();
    let worktree = lab.worktree_head();
    let header = git(&lab.staging(), &["show", "main:continuo.toml"]);
    let id = header
        .lines()
        .find_map(|l| l.strip_prefix("repo_id = \""))
        .unwrap()
        .trim_end_matches('"')
        .to_owned();
    let swapped = header.replace(&id, &uuid::Uuid::new_v4().to_string()) + "\n";
    let other = raw_commit(&lab.staging(), "continuo.toml", swapped.as_bytes());
    let e = lab.fail("sync.run", json!({}), "repo_mismatch");
    assert_eq!(e.details.unwrap()["commit"], other.as_str());
    assert_eq!(remote_main(&lab.remote), None);
    lab.fail(
        "import.preview",
        json!({"agent": "claude-code", "root": "~/.claude"}),
        "repo_mismatch",
    );
    lab.fail("local.plan", json!({}), "repo_mismatch");
    assert_eq!(lab.worktree_head(), worktree, "nothing was checked out");
}

// ---------------------------------------------------------------------------------------------
// 11 · a written file must be readable by the next plan

fn sized(size: usize) -> Vec<u8> {
    let mut text = b"# Big\n\n".to_vec();
    while text.len() < size {
        text.extend_from_slice(b"A line of plain text for the size boundary.\n");
    }
    text.truncate(size);
    *text.last_mut().unwrap() = b'\n';
    text
}

#[test]
fn a_rendered_file_this_machine_cannot_read_back_is_never_written() {
    const LIMIT: usize = 8 * 1024 * 1024;
    // Under the limit: apply, apply again (nothing to do), roll back to the exact bytes.
    let small = 200_000;
    let lab = Lab::new(&sized(small));
    lab.init();
    lab.import();
    assert_eq!(lab.first_apply()["writes"], 1);
    // Original kept outside plus the block around the same text: twice the note, plus markers.
    let overhead = fs::metadata(lab.claude_md()).unwrap().len() as usize - 2 * small;
    assert_eq!(lab.ok("local.apply", json!({}))["writes"], 0);
    let rolled = lab.confirmed("local.rollback", json!({})).unwrap();
    assert_eq!(rolled["writes"], 1);
    assert_eq!(fs::read(lab.claude_md()).unwrap(), sized(small));

    // The smallest note whose first apply would produce a file over the read limit (the
    // review's 4,224,000-byte case is above it): the plan refuses, nothing is written. The
    // largest allowed result, exactly `LIMIT` bytes, is readable by the same view
    // (`v2_contract::the_read_limit_is_inclusive`).
    let over = (LIMIT - overhead) / 2 + 1;
    let lab = Lab::new(&sized(over));
    lab.init();
    lab.import();
    let e = lab.fail("local.plan", json!({}), "too_large");
    let size = e.details.unwrap()["size"].as_u64().unwrap();
    assert!(size > LIMIT as u64 && size <= LIMIT as u64 + 2, "{size}");
    lab.fail("local.apply", json!({}), "too_large");
    assert_eq!(fs::read(lab.claude_md()).unwrap(), sized(over));
    // The import recorded the landing's identity; no apply recorded any entry.
    let paths = lab.service.env().paths();
    let ledger = continuo_core::v2::effective::Ledger::load(paths, &Writer::new(paths))
        .unwrap()
        .ledger;
    assert!(
        ledger.landings["claude-code"].commits.is_empty(),
        "{ledger:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// 12, 13 · imports are judged by reviewed trees and finish before anything is published

#[test]
fn untracked_layout_files_do_not_suppress_the_first_layout() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    let layouts = lab.library().join("layouts");
    fs::create_dir_all(&layouts).unwrap();
    fs::write(
        layouts.join("spare.toml"),
        b"[[targets]]\nid = \"spare\"\nagent = \"claude-code\"\nhome = \"~/spare\"\n",
    )
    .unwrap();
    let preview = lab.ok(
        "import.preview",
        json!({"agent": "claude-code", "root": "~/.claude"}),
    );
    let paths: Vec<&str> = preview["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["path"].as_str().unwrap())
        .collect();
    assert!(paths.contains(&"layouts/default.toml"), "{paths:?}");
    lab.import();
    assert!(lab.config().join("local.toml").is_file());
    let tracked = git(&lab.staging(), &["ls-tree", "-r", "--name-only", "main"]);
    assert!(!tracked.contains("spare"), "{tracked}");
    // D1: rendering reads B1's reviewed view, which refuses any library file the reviewed
    // commit does not have; the untracked layout is named instead of silently skipped.
    let e = lab.fail("local.plan", json!({}), "blocked");
    assert_eq!(e.details.unwrap()["paths"], json!(["layouts/spare.toml"]));
    fs::remove_file(layouts.join("spare.toml")).unwrap();
    assert_eq!(
        lab.ok("local.plan", json!({}))["targets"],
        json!(["claude-code"])
    );
}

#[test]
fn an_untracked_neighbour_does_not_break_an_import_or_get_published() {
    let lab = Lab::new(ORIGINAL);
    lab.init_with_remote();
    fs::write(lab.library().join(".DS_Store"), b"\0\0\0\x01Bud1").unwrap();
    lab.import();
    assert!(lab.config().join("local.toml").is_file());
    assert!(!lab.config().join("state/import/pending.toml").exists());
    assert_eq!(lab.ok("sync.run", json!({}))["pushed"], true);
    let pushed = git(&lab.remote, &["ls-tree", "-r", "--name-only", "main"]);
    assert!(!pushed.contains(".DS_Store"), "{pushed}");
}

const PENDING: &str = "state/import/pending.toml";

/// A real interruption after the commit: a directory stands where the effective ledger goes, so
/// nobody can say what approved connections would load from the new version, and the import stops
/// before the worktree moves. `main` is at the new commit, the worktree is not, and there is no
/// `local.toml`. Returns the preview digest and the commit; the obstacle is gone afterwards.
fn interrupted_import(lab: &Lab) -> (String, String) {
    lab.init_with_remote();
    let worktree = lab.worktree_head();
    let obstacle = lab.config().join("effective.json");
    fs::create_dir_all(&obstacle).unwrap();
    let preview = lab.ok(
        "import.preview",
        json!({"agent": "claude-code", "root": "~/.claude"}),
    );
    let digest = preview["digest"].as_str().unwrap().to_owned();
    // The ledger guard refuses a node it cannot read back as the one it last wrote.
    let e = lab.fail(
        "import.commit",
        json!({"agent": "claude-code", "root": "~/.claude", "preview": digest}),
        "external_change",
    );
    let details = e.details.unwrap();
    assert_eq!(details["stage"], "checkout");
    let commit = details["commit"].as_str().unwrap().to_owned();
    assert_eq!(lab.head(), commit);
    assert_eq!(lab.worktree_head(), worktree);
    assert!(!lab.config().join("local.toml").exists());
    assert!(lab.config().join(PENDING).is_file());
    fs::remove_dir(&obstacle).unwrap();
    (digest, commit)
}

/// Recheck R1, run A: the request that started the import finishes it; until then sync and
/// new previews are paused.
#[test]
fn an_interrupted_import_is_finished_by_the_request_that_started_it() {
    let lab = Lab::new(ORIGINAL);
    let (digest, commit) = interrupted_import(&lab);
    lab.fail("sync.run", json!({}), "blocked");
    assert_eq!(remote_main(&lab.remote), None);
    let e = lab.fail(
        "import.preview",
        json!({"agent": "claude-code", "root": "~/.claude"}),
        "blocked",
    );
    let details = e.details.unwrap();
    assert_eq!(details["root"], "~/.claude");
    assert_eq!(details["digest"], digest.as_str());
    let finished = lab.ok(
        "import.commit",
        json!({"agent": "claude-code", "root": "~/.claude", "preview": digest}),
    );
    assert_eq!(finished["commit"], commit.as_str());
    assert_eq!(lab.worktree_head(), commit);
    assert!(lab.config().join("local.toml").is_file());
    assert!(lab.config().join("effective.json").is_file());
    assert!(!lab.config().join(PENDING).exists());
    lab.ok("local.plan", json!({}));
    assert_eq!(lab.ok("sync.run", json!({}))["pushed"], true);
    assert_eq!(remote_main(&lab.remote), Some(commit));
}

/// Recheck R1, run B: another root, a wrong digest or another selection never finishes an
/// interrupted import. Nothing is checked out, approved, recorded or pushed, sync stays
/// paused, and the original request still finishes it afterwards.
#[test]
fn another_root_or_digest_never_finishes_an_interrupted_import() {
    let lab = Lab::new(ORIGINAL);
    let (digest, commit) = interrupted_import(&lab);
    let worktree = lab.worktree_head();
    let second = lab.home.join(".second");
    fs::create_dir_all(&second).unwrap();
    fs::write(second.join("CLAUDE.md"), b"# Second\n\nDifferent rules.\n").unwrap();
    let record = fs::read(lab.config().join(PENDING)).unwrap();
    let zeros = "0".repeat(64);
    for params in [
        json!({"agent": "claude-code", "root": "~/.second", "preview": zeros}),
        json!({"agent": "claude-code", "root": "~/.second", "preview": digest}),
        json!({"agent": "claude-code", "root": "~/.claude", "preview": zeros}),
        json!({"agent": "claude-code", "root": "~/.claude", "preview": digest, "select": ["other"]}),
    ] {
        let e = lab.fail("import.commit", params.clone(), "blocked");
        let details = e.details.unwrap();
        assert_eq!(details["root"], "~/.claude", "{params}");
        assert_eq!(details["digest"], digest.as_str(), "{params}");
        assert_eq!(lab.head(), commit, "{params}");
        assert_eq!(lab.worktree_head(), worktree, "{params}");
        assert!(!lab.config().join("local.toml").exists(), "{params}");
        assert!(!lab.config().join("effective.json").exists(), "{params}");
        assert_eq!(fs::read(lab.config().join(PENDING)).unwrap(), record);
        assert_eq!(fs::read(lab.claude_md()).unwrap(), ORIGINAL);
        assert_eq!(
            fs::read(second.join("CLAUDE.md")).unwrap(),
            b"# Second\n\nDifferent rules.\n"
        );
        lab.fail("sync.run", json!({}), "blocked");
        assert_eq!(remote_main(&lab.remote), None, "{params}");
    }
    lab.fail("local.plan", json!({}), "blocked");
    // The original request still finishes it.
    lab.ok(
        "import.commit",
        json!({"agent": "claude-code", "root": "~/.claude", "preview": digest}),
    );
    assert_eq!(lab.ok("sync.run", json!({}))["pushed"], true);
}

/// Recheck R1, run C: a later commit that no import on this machine made (the worktree is
/// behind `main`, nothing is pending) is never finished, applied or pushed, even by the
/// original import request.
#[test]
fn a_commit_no_import_made_is_never_finished_or_published() {
    let lab = Lab::new(ORIGINAL);
    lab.init_with_remote();
    let preview = lab.ok(
        "import.preview",
        json!({"agent": "claude-code", "root": "~/.claude"}),
    );
    let request =
        json!({"agent": "claude-code", "root": "~/.claude", "preview": preview["digest"]});
    lab.ok("import.commit", request.clone());
    assert_eq!(lab.first_apply()["writes"], 1);
    let worktree = lab.worktree_head();
    let native = fs::read(lab.claude_md()).unwrap();
    let local = fs::read(lab.config().join("local.toml")).unwrap();
    let unrelated = raw_commit(
        &lab.staging(),
        NOTE,
        b"# Paper rules\n\nWrite the test first.\nUnreviewed words.\n",
    );
    lab.fail("sync.run", json!({}), "blocked");
    lab.fail("local.plan", json!({}), "blocked");
    lab.fail("local.apply", json!({}), "blocked");
    lab.fail(
        "import.preview",
        json!({"agent": "claude-code", "root": "~/.claude"}),
        "blocked",
    );
    let e = lab.fail("import.commit", request, "blocked");
    assert_eq!(e.details.unwrap()["commit"], unrelated.as_str());
    assert_eq!(lab.worktree_head(), worktree);
    assert_eq!(lab.head(), unrelated);
    assert_eq!(fs::read(lab.claude_md()).unwrap(), native);
    assert_eq!(fs::read(lab.config().join("local.toml")).unwrap(), local);
    assert_eq!(remote_main(&lab.remote), None);
}

/// A record proves only the commit it describes: once `main` moved past it nothing is
/// finished; a record that lost its commit line (an interruption right after `main` moved) is
/// still matched by content.
#[test]
fn a_recorded_import_is_matched_by_its_commit_content() {
    let lab = Lab::new(ORIGINAL);
    let (digest, commit) = interrupted_import(&lab);
    let request = json!({"agent": "claude-code", "root": "~/.claude", "preview": digest});
    let path = lab.config().join(PENDING);
    let record = fs::read_to_string(&path).unwrap();
    assert!(
        record.contains(&format!("commit = \"{commit}\"")),
        "{record}"
    );
    fs::write(
        &path,
        record
            .lines()
            .filter(|l| !l.starts_with("commit = "))
            .map(|l| format!("{l}\n"))
            .collect::<String>(),
    )
    .unwrap();
    // A later commit on top: not the import's commit, so nothing is finished.
    let later = raw_commit(&lab.staging(), "notes/later.md", b"# Later\n");
    let e = lab.fail("import.commit", request.clone(), "blocked");
    assert_eq!(e.details.unwrap()["commit"], later.as_str());
    assert!(!lab.config().join("local.toml").exists());
    lab.fail("sync.run", json!({}), "blocked");
    assert_eq!(remote_main(&lab.remote), None);
    // Back at the import's commit, its content matches the record and the same request
    // finishes it.
    git(&lab.staging(), &["update-ref", "refs/heads/main", &commit]);
    assert_eq!(lab.ok("import.commit", request)["commit"], commit.as_str());
    assert!(lab.config().join("local.toml").is_file());
    assert!(!path.exists());
}

#[test]
fn local_edits_in_files_an_import_writes_stop_it_before_the_commit() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    let set = lab.library().join("sets/common.toml");
    let text = fs::read_to_string(&set).unwrap();
    fs::write(&set, format!("{text}# edited by hand\n")).unwrap();
    let head = lab.head();
    let preview = lab.ok(
        "import.preview",
        json!({"agent": "claude-code", "root": "~/.claude"}),
    );
    let e = lab.fail(
        "import.commit",
        json!({"agent": "claude-code", "root": "~/.claude", "preview": preview["digest"]}),
        "external_change",
    );
    assert_eq!(e.details.unwrap()["paths"], json!(["sets/common.toml"]));
    assert_eq!(lab.head(), head);
    assert!(!lab.config().join("local.toml").exists());
}

// ---------------------------------------------------------------------------------------------
// 14 · init refuses before the confirmation what it would refuse after

#[test]
fn init_refuses_a_remote_it_could_not_set_before_anything_exists() {
    let lab = Lab::new(ORIGINAL);
    let spaced = bare(&lab.tmp.path().join("my remote.git"));
    let e = lab
        .confirmed(
            "repo.init",
            json!({"repo": "~/library", "device": "paper-desk", "remote": spaced}),
        )
        .unwrap_err();
    assert_eq!(e.code, "invalid_params", "{e}");
    assert!(!lab.home.join(".config").exists());
    assert!(!lab.library().exists());
    lab.init_with_remote();
    assert!(lab.config().join("state/repo.toml").is_file());
}

// ---------------------------------------------------------------------------------------------
// 15 · local choices are honoured or refused, never ignored

#[test]
fn paused_unknown_and_unsupported_local_choices_stop_the_plan() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    lab.import();
    let local = lab.config().join("local.toml");
    let text = fs::read_to_string(&local).unwrap();
    fs::write(&local, format!("{text}disabled = [\"claude-code\"]\n")).unwrap();
    let e = lab.fail("local.apply", json!({}), "blocked");
    assert!(e.message.contains("停用了"), "{e}");
    // D1 follows B2: a choice for a target the layout no longer has is a stale-local notice,
    // never a reason to stop the targets that do exist.
    fs::write(&local, format!("{text}disabled = [\"nowhere\"]\n")).unwrap();
    assert_eq!(
        lab.ok("local.plan", json!({}))["targets"],
        json!(["claude-code"])
    );
    // C4 implements `auto_apply = "text"` (sync rounds only; local.apply is explicit).
    fs::write(&local, format!("{text}auto_apply = \"text\"\n")).unwrap();
    lab.ok("local.plan", json!({}));
    fs::write(
        &local,
        format!("{text}\n[set_override]\nclaude-code = \"common\"\n"),
    )
    .unwrap();
    // B2 honours persona overrides now; one naming no persona set is refused, not ignored.
    lab.fail("local.plan", json!({}), "invalid_format_v1");
    assert_eq!(fs::read(lab.claude_md()).unwrap(), ORIGINAL);
    fs::write(&local, &text).unwrap();
    assert_eq!(lab.first_apply()["writes"], 1);
}

// ---------------------------------------------------------------------------------------------
// 16 · a named receipt and a named target must agree

#[test]
fn a_named_receipt_must_belong_to_the_named_target() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    lab.import();
    let receipt = lab.first_apply()["receipt"].clone();
    let written = fs::read(lab.claude_md()).unwrap();
    lab.fail(
        "local.rollback",
        json!({"target": "codex", "receipt": receipt}),
        "not_found",
    );
    assert_eq!(fs::read(lab.claude_md()).unwrap(), written);
    let ask = json!({"target": "claude-code", "receipt": receipt});
    let rolled = lab.confirmed("local.rollback", ask).unwrap();
    assert_eq!(rolled["reverted"], receipt);
    assert_eq!(fs::read(lab.claude_md()).unwrap(), ORIGINAL);
}

// ---------------------------------------------------------------------------------------------
// 18 · an unresolvable interrupted write says where and what to do

#[test]
fn an_unresolvable_interrupted_write_says_where_and_what_next() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    lab.import();
    {
        // As the service writes it: under HOME in its physical form.
        let home = lab.home.canonicalize().unwrap();
        let paths = LocalPaths::for_home(&home);
        let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let lock = TxLock::acquire(&guard, &paths).unwrap();
        let change = FileChange {
            path: home.join(".claude/CLAUDE.md"),
            fragments: Vec::new(),
            before: Some(NodeState::file(std::str::from_utf8(ORIGINAL).unwrap())),
            after: Some(NodeState::file("rewritten\n")),
        };
        Writer::new(&paths)
            .with_fault(|phase, step| (phase, step) == ("node", "rename"))
            .apply(
                &lock,
                &Changeset {
                    changes: vec![change],
                    reverts: None,
                    links: Vec::new(),
                },
            )
            .unwrap_err();
    }
    // Left behind: a list of the writes says so at once. While somebody has the lock it could be
    // a write that goes on, so the list waits for its end.
    lab.fail("local.receipts", json!({}), "journal_pending");
    {
        let home = lab.home.canonicalize().unwrap();
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let _lock = env.lock().unwrap();
        let service = Service::new(
            env.clone()
                .with_lock_wait(std::time::Duration::from_millis(200)),
        );
        let e = service.call(
            &Caller::cli_batch(Policy::FULL),
            "local.receipts",
            json!({}),
        );
        assert_eq!(e.unwrap_err().code, "busy");
    }
    // The file now holds neither the state before nor the state after.
    fs::write(lab.claude_md(), b"edited by hand\n").unwrap();
    for method in ["local.apply", "local.rollback"] {
        let e = lab.fail(method, json!({}), "journal_pending");
        let details = e.details.unwrap();
        assert_eq!(details["paths"], json!(["~/.claude/CLAUDE.md"]));
        assert_eq!(details["moved"], json!([]));
        assert!(details["journal"].is_string());
        assert!(details["next"]
            .as_str()
            .unwrap()
            .contains("改回那次写入以前的样子"));
    }
    assert_eq!(fs::read(lab.claude_md()).unwrap(), b"edited by hand\n");
    assert!(lab.config().join("state/writer/journal.json").exists());

    // The directory was replaced by one that looks as it did before the write.
    let (dir, away) = (lab.home.join(".claude"), lab.home.join("away"));
    fs::rename(&dir, &away).unwrap();
    fs::create_dir(&dir).unwrap();
    fs::write(lab.claude_md(), ORIGINAL).unwrap();
    let e = lab.fail("local.apply", json!({}), "journal_pending");
    let details = e.details.unwrap();
    assert_eq!(details["paths"], json!(["~/.claude"]));
    assert_eq!(details["moved"], json!(["~/.claude"]));
    let next = details["next"].as_str().unwrap();
    assert!(next.contains("先把原来的目录放回原处"), "{next}");
    let aside = "~/.config/continuo/state/writer/places.json";
    assert_eq!(details["aside"], aside);
    assert!(next.contains("再也找不回来的"), "{next}");
    fs::remove_dir_all(&dir).unwrap();
    fs::rename(&away, &dir).unwrap();
    fs::write(lab.claude_md(), ORIGINAL).unwrap();
    assert_eq!(lab.first_apply()["writes"], 1);
}

thread_local!(static LEFT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

impl Lab {
    fn env(&self) -> ServiceEnv {
        ServiceEnv::new(self.home.clone(), LegacyDirs::new(&self.home, None)).unwrap()
    }

    /// Rewrites `files` of `.claude`; the process ends once `writes` of them are written.
    fn dies_after(&self, writes: usize, files: &[(&str, &str)]) {
        let env = self.env();
        let changes = files.iter().map(|(name, after)| {
            let path = env.home().join(".claude").join(name);
            let node = |content: Vec<u8>| NodeState::File {
                content,
                mode: fs::metadata(&path).unwrap().permissions().mode() & 0o7777,
            };
            FileChange {
                before: Some(node(fs::read(&path).unwrap())),
                after: Some(node(after.as_bytes().to_vec())),
                fragments: Vec::new(),
                path: path.clone(),
            }
        });
        let changes = Changeset {
            changes: changes.collect(),
            reverts: None,
            links: Vec::new(),
        };
        LEFT.set(writes);
        let writer = Writer::new(env.paths()).with_fault(|phase, step| {
            if (phase, step) == ("node", "dirsync") && LEFT.get() > 0 {
                LEFT.set(LEFT.get() - 1);
                assert_ne!(LEFT.get(), 0, "the process dies here");
            }
            false
        });
        let lock = env.lock().unwrap();
        let run = std::panic::AssertUnwindSafe(|| writer.apply(&lock, &changes));
        assert!(std::panic::catch_unwind(run).is_err());
    }

    fn native(&self, name: &str) -> String {
        fs::read_to_string(self.home.join(".claude").join(name)).unwrap()
    }
}

/// A write that ended halfway, with one of its files changed before Continuo ran again: every
/// change waits, the page lists what is there, and the person takes back the rest without
/// touching `state/`. Nobody else can.
#[test]
fn an_interrupted_write_is_taken_back_around_what_somebody_changed() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    lab.import();
    let at = |name: &str| lab.env().home().join(".claude").join(name);
    let original = std::str::from_utf8(ORIGINAL).unwrap();
    let put = |name: &str, content: &str| {
        fs::write(lab.home.join(".claude").join(name), content).unwrap();
    };
    put("fold.sh", "#!/bin/sh\n");
    put("last.md", "Last.\n");
    let fold = lab.home.join(".claude/fold.sh");
    fs::set_permissions(&fold, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        lab.ok("local.recover_preview", json!({})),
        json!({"files": []})
    );
    let nothing = lab.confirmed("local.recover", json!({})).unwrap_err();
    assert_eq!(nothing.code, "not_found");

    for (written, was, case) in [
        ("CLAUDE.md", original, "text"),
        ("fold.sh", "#!/bin/sh\n", "script"),
    ] {
        put("other.md", "Other.\n");
        lab.dies_after(
            2,
            &[
                (written, "new\n"),
                ("other.md", "new\n"),
                ("last.md", "new\n"),
            ],
        );
        assert_eq!(lab.native(written), "new\n");
        put("other.md", "by hand\n");

        let e = lab.fail("local.apply", json!({}), "journal_pending");
        assert!(e.details.unwrap()["next"]
            .as_str()
            .unwrap()
            .contains("local.recover"));
        // How the landings are cannot be told while some files are new and some are not.
        let e = lab.fail("local.status", json!({}), "journal_pending");
        assert_eq!(
            e.details.unwrap()["interrupted"],
            json!({"method": "local.apply", "changed": 1})
        );
        // The overview says the same, and nothing while somebody is at work.
        let overview = || lab.ok("sync.status", json!({}))["interrupted"].clone();
        assert_eq!(overview(), json!({"method": "local.apply", "changed": 1}));
        let busy = lab.env().lock().unwrap();
        assert!(overview().is_null());
        drop(busy);
        let seen = lab.ok("local.recover_preview", json!({}));
        assert_eq!(
            seen["files"],
            json!([
                {"path": at(written), "state": "written"},
                {"path": at("other.md"), "state": "changed"},
                {"path": at("last.md"), "state": "not_written"},
            ])
        );
        assert_eq!(
            (&seen["complete"], &seen["moved"]),
            (&json!(false), &json!([]))
        );

        let plan = json!({"plan": seen["plan"]});
        for caller in [
            Caller::mcp(Policy::FULL),
            Caller::background(Policy::FULL),
            Caller::cli_batch(Policy::FULL),
        ] {
            let e = lab.service.call(&caller, "local.recover", plan.clone());
            assert_eq!(e.unwrap_err().code, "needs_local_confirmation");
        }
        assert_eq!(lab.native(written), "new\n");
        // Changed once more since the person looked.
        put("other.md", "by hand, again\n");
        let stale = lab.confirmed("local.recover", plan).unwrap_err();
        assert_eq!(stale.code, "plan_changed");

        let seen = lab.ok("local.recover_preview", json!({}));
        let plan = json!({"plan": seen["plan"]});
        let recover = || lab.confirmed("local.recover", plan).unwrap();
        let done = match case {
            "text" => grades::check("local.recover text", recover),
            _ => grades::check("local.recover script", recover),
        };
        assert_eq!(
            done,
            json!({
                "method": "local.apply",
                "finished": false,
                "restored": [at(written)],
                "kept": [at("other.md")],
            })
        );
        assert_eq!(lab.native(written), was);
        assert_eq!(lab.native("other.md"), "by hand, again\n");
        assert_eq!(lab.native("last.md"), "Last.\n");
        assert!(!lab.config().join("state/writer/journal.json").exists());
        assert!(lab.ok("local.status", json!({}))["interrupted"].is_null());
        assert!(overview().is_null());
    }
    assert_eq!(
        fs::metadata(&fold).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert_eq!(lab.first_apply()["writes"], 1);
}

/// A record of the write that cannot be read is named, with what to do about it. The rest of the
/// overview is there as ever, and once the file is back the write is closed like any other.
#[test]
fn a_record_that_cannot_be_read_does_not_close_the_overview() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    lab.import();
    lab.first_apply();
    fs::write(lab.home.join(".claude/last.md"), "Last.\n").unwrap();
    let overview = || {
        let mut all = lab.ok("sync.status", json!({}));
        let all = all.as_object_mut().unwrap();
        // The only one that goes by the clock.
        all.remove("backlog_seconds");
        let (stopped, damaged) = (all.remove("interrupted"), all.remove("damaged"));
        (stopped, damaged, all.clone())
    };
    let state = lab.env().paths().config_dir().join("state");
    for (name, way) in [
        ("writer/journal.json", "不要删"),
        ("writer/switch.json", "不要删"),
        ("writer/places.json", "不要删"),
        ("takeover/state.json", "重新交给 Continuo"),
    ] {
        let text = lab.native("CLAUDE.md");
        lab.dies_after(1, &[("CLAUDE.md", "new\n"), ("last.md", "new\n")]);
        let (stopped, damaged, rest) = overview();
        let halfway = json!({"method": "local.apply", "changed": 0});
        assert_eq!((stopped, damaged), (Some(halfway), None), "{name}");

        let path = state.join(name);
        let was = fs::read(&path).ok();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let (stopped, damaged, all) = overview();
        assert_eq!((stopped, all), (None, rest), "{name}");
        let damaged = damaged.unwrap();
        let file = format!("~/.config/continuo/state/{name}");
        assert_eq!(damaged["file"], file, "{damaged}");
        let said = |key: &str| damaged[key].as_str().unwrap();
        assert!(said("message").contains(&file), "{damaged}");
        assert!(said("next").contains("从备份放回"), "{damaged}");
        assert!(said("next").contains(way), "{damaged}");
        lab.confirmed("local.apply", json!({})).unwrap_err();
        assert_eq!(fs::read(&path).unwrap(), b"{", "{name}");

        match was {
            Some(was) => fs::write(&path, was).unwrap(),
            None => fs::remove_file(&path).unwrap(),
        }
        lab.confirmed("local.apply", json!({})).unwrap();
        assert_eq!(lab.native("CLAUDE.md"), text, "{name}");
        assert_eq!(lab.native("last.md"), "Last.\n", "{name}");
        let (stopped, damaged, _) = overview();
        assert_eq!((stopped, damaged), (None, None), "{name}");
    }
}

/// The folder it wrote in was moved away for good: the write is closed without it.
#[test]
fn an_interrupted_write_in_a_folder_that_is_gone_can_be_closed() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    lab.import();
    lab.dies_after(1, &[("CLAUDE.md", "new\n")]);
    let (dir, away) = (lab.home.join(".claude"), lab.home.join("away"));
    fs::rename(&dir, &away).unwrap();
    fs::create_dir(&dir).unwrap();
    fs::write(lab.claude_md(), ORIGINAL).unwrap();
    let e = lab.fail("local.apply", json!({}), "journal_pending");
    assert_eq!(e.details.unwrap()["moved"], json!(["~/.claude"]));
    let seen = lab.ok("local.recover_preview", json!({}));
    assert_eq!(seen["moved"], json!([lab.env().home().join(".claude")]));
    let done = lab.confirmed("local.recover", json!({"plan": seen["plan"]}));
    assert_eq!(done.unwrap()["restored"], json!([]));
    assert_eq!(fs::read(lab.claude_md()).unwrap(), ORIGINAL);
    assert_eq!(fs::read(away.join("CLAUDE.md")).unwrap(), b"new\n");
    assert_eq!(lab.first_apply()["writes"], 1);
}

// ---------------------------------------------------------------------------------------------
// Recheck R3 · the duplicate hint counts only text outside the managed block

#[test]
fn the_duplicate_hint_only_counts_text_outside_the_managed_block() {
    use continuo_core::v2::adapter::transforms::marked::START;
    let lab = Lab::new(b"note\n");
    lab.init();
    lab.import();
    let hint = |plan: &Value| {
        plan["manual_steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s.as_str().unwrap().contains("原文仍在"))
    };
    assert!(hint(&lab.ok("local.plan", json!({}))));
    assert_eq!(lab.first_apply()["writes"], 1);
    // Only the managed block is left; its marker line also contains the word `note`.
    let written = fs::read_to_string(lab.claude_md()).unwrap();
    let block = &written[written.find(START).unwrap()..];
    fs::write(lab.claude_md(), block).unwrap();
    assert!(!hint(&lab.ok("local.plan", json!({}))));
    assert_eq!(lab.ok("local.apply", json!({}))["writes"], 0);
    assert_eq!(fs::read_to_string(lab.claude_md()).unwrap(), block);
}
