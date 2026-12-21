//! A6 · batch-1 review regressions through `Service::call` (review items 01–05, 08, 09,
//! 11–16 and 18; the Git- and writer-level halves are in `v2_git.rs` and `v2_writer.rs`, the
//! CLI halves in `continuo-cli/tests/v2_smoke.rs`).
//!
//! Every test owns a temporary HOME with a fictional Claude Code configuration, a temporary
//! bare repository and a 0.7 sentinel. Fake credentials are assembled at run time.
#![cfg(unix)]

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
    os::unix::fs::symlink,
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
    fn confirm(&self, _: &ConfirmationRequest) -> Decision {
        Decision::Approve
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
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(Approve));
        self.service.call(&caller, method, params)
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        self.call(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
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

    assert_eq!(lab.ok("local.apply", json!({}))["writes"], 1);
    lab.sentinel_intact();
}

#[test]
fn reviewed_changes_still_need_an_approved_root_and_a_screened_note() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    lab.import();
    let landings = fs::read_to_string(lab.config().join("state/targets.toml")).unwrap();
    assert!(landings.contains("id = \"claude-code\""), "{landings}");
    // A reviewed layout that points somewhere this machine never approved.
    let layout = fs::read_to_string(lab.library().join("layouts/default.toml")).unwrap();
    let other = lab.home.join("other/.claude");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("CLAUDE.md"), b"# Other\n").unwrap();
    lab.reviewed_edit(
        "layouts/default.toml",
        layout.replace("~/.claude", "~/other/.claude").as_bytes(),
    );
    let e = lab.fail("local.apply", json!({}), "blocked");
    assert!(e.message.contains("approved"), "{e}");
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
            .any(|s| s.as_str().unwrap().contains("原文仍在，接管前会出现重复")),
        "{steps:?}"
    );
    assert_eq!(lab.ok("local.apply", json!({}))["writes"], 1);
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
    assert_eq!(lab.ok("local.apply", json!({}))["writes"], 1);
    let written = fs::read(lab.claude_md()).unwrap();
    // The file carries a managed block, but this machine holds no receipt for it.
    fs::remove_dir_all(lab.config().join("state/writer")).unwrap();
    lab.fail("local.plan", json!({}), "blocked");
    lab.fail("local.apply", json!({}), "blocked");
    assert_eq!(fs::read(lab.claude_md()).unwrap(), written);
}

// ---------------------------------------------------------------------------------------------
// 03 · removing what a block rendered is a deletion

#[test]
fn removing_the_last_reference_is_a_deletion_that_waits_for_confirmation() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    lab.import();
    assert_eq!(lab.ok("local.apply", json!({}))["writes"], 1);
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
    let e = lab.fail("local.apply", json!({}), "blocked");
    assert_eq!(e.details.unwrap()["effects"][0]["kind"], "deletion");
    let e = lab
        .confirmed("local.apply", json!({}))
        .expect_err("batch 1 never applies a deletion");
    assert_eq!(e.code, "blocked");
    assert_eq!(fs::read(lab.claude_md()).unwrap(), before);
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
    assert!(e.message.contains("unknown field"), "{e}");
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
    assert_eq!(lab.ok("local.apply", json!({}))["writes"], 1);
    // Original kept outside plus the block around the same text: twice the note, plus markers.
    let overhead = fs::metadata(lab.claude_md()).unwrap().len() as usize - 2 * small;
    assert_eq!(lab.ok("local.apply", json!({}))["writes"], 0);
    assert_eq!(lab.ok("local.rollback", json!({}))["writes"], 1);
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
    assert!(!lab.config().join("state/writer").exists());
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
    assert_eq!(
        lab.ok("local.plan", json!({}))["targets"],
        json!(["claude-code"])
    );
    let tracked = git(&lab.staging(), &["ls-tree", "-r", "--name-only", "main"]);
    assert!(!tracked.contains("spare"), "{tracked}");
}

#[test]
fn an_import_finishes_before_anything_is_published() {
    let lab = Lab::new(ORIGINAL);
    lab.init_with_remote();
    // An untracked neighbour at the worktree root does not break the import.
    fs::write(lab.library().join(".DS_Store"), b"\0\0\0\x01Bud1").unwrap();
    lab.import();
    assert!(lab.config().join("local.toml").is_file());
    assert_eq!(lab.ok("sync.run", json!({}))["pushed"], true);
    let pushed = git(&lab.remote, &["ls-tree", "-r", "--name-only", "main"]);
    assert!(!pushed.contains(".DS_Store"), "{pushed}");

    // A commit that reached `main` while the worktree did not follow (an import interrupted
    // between commit and checkout): sync and preview pause, the same import finishes it.
    let before = remote_main(&lab.remote);
    let late = raw_commit(&lab.staging(), "notes/late.md", b"# Late\n");
    let e = lab.fail("sync.run", json!({}), "blocked");
    assert_eq!(e.details.unwrap()["commit"], late.as_str());
    assert_eq!(remote_main(&lab.remote), before);
    lab.fail(
        "import.preview",
        json!({"agent": "claude-code", "root": "~/.claude"}),
        "blocked",
    );
    let finished = lab.ok(
        "import.commit",
        json!({"agent": "claude-code", "root": "~/.claude", "preview": "0".repeat(64)}),
    );
    assert_eq!(finished["commit"], late.as_str());
    assert_eq!(lab.worktree_head(), late);
    assert_eq!(lab.ok("sync.run", json!({}))["pushed"], true);
    assert_eq!(remote_main(&lab.remote), Some(late));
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
    assert!(e.message.contains("paused"), "{e}");
    fs::write(&local, format!("{text}disabled = [\"nowhere\"]\n")).unwrap();
    lab.fail("local.plan", json!({}), "invalid_format_v1");
    fs::write(&local, format!("{text}auto_apply = \"text\"\n")).unwrap();
    lab.fail("local.plan", json!({}), "blocked");
    fs::write(
        &local,
        format!("{text}\n[set_override]\nclaude-code = \"common\"\n"),
    )
    .unwrap();
    lab.fail("local.plan", json!({}), "blocked");
    assert_eq!(fs::read(lab.claude_md()).unwrap(), ORIGINAL);
    fs::write(&local, &text).unwrap();
    assert_eq!(lab.ok("local.apply", json!({}))["writes"], 1);
}

// ---------------------------------------------------------------------------------------------
// 16 · a named receipt and a named target must agree

#[test]
fn a_named_receipt_must_belong_to_the_named_target() {
    let lab = Lab::new(ORIGINAL);
    lab.init();
    lab.import();
    let receipt = lab.ok("local.apply", json!({}))["receipt"].clone();
    let written = fs::read(lab.claude_md()).unwrap();
    lab.fail(
        "local.rollback",
        json!({"target": "codex", "receipt": receipt}),
        "not_found",
    );
    assert_eq!(fs::read(lab.claude_md()).unwrap(), written);
    let rolled = lab.ok(
        "local.rollback",
        json!({"target": "claude-code", "receipt": receipt}),
    );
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
        let paths = LocalPaths::for_home(&lab.home);
        let guard = PathGuard::new(lab.home.clone(), LegacyDirs::new(&lab.home, None)).unwrap();
        let lock = TxLock::acquire(&guard, &paths).unwrap();
        let change = FileChange {
            path: lab.claude_md(),
            fragments: Vec::new(),
            before: Some(NodeState::file(std::str::from_utf8(ORIGINAL).unwrap())),
            after: Some(NodeState::file("rewritten\n")),
        };
        Writer::new(&paths)
            .with_fault(|phase, step| (phase, step) == ("node", "fsync"))
            .apply(
                &lock,
                &Changeset {
                    changes: vec![change],
                    reverts: None,
                },
            )
            .unwrap_err();
    }
    // The file now holds neither the state before nor the state after.
    fs::write(lab.claude_md(), b"edited by hand\n").unwrap();
    for method in ["local.apply", "local.rollback"] {
        let e = lab.fail(method, json!({}), "journal_pending");
        let details = e.details.unwrap();
        assert_eq!(details["paths"], json!(["~/.claude/CLAUDE.md"]));
        assert!(details["journal"].is_string());
        assert!(details["next"]
            .as_str()
            .unwrap()
            .contains("run the command again"));
    }
    assert_eq!(fs::read(lab.claude_md()).unwrap(), b"edited by hand\n");
    assert!(lab.config().join("state/writer/journal.json").exists());
}
