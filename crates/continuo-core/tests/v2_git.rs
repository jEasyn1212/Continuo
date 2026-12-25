//! A5 · single-device Git and publish checks (`docs/m1-interfaces.md` § A5).
//!
//! Everything runs in temporary directories with temporary bare repositories. Fake secrets are
//! assembled at run time so this file itself never carries one.
use continuo_core::{
    format_v1::GITATTRIBUTES,
    v2::{
        contract::{
            sha256_hex, LegacyDirs, LocalPaths, PathGuard, RepoBlob, RepoChangeset, RepoEntry,
            RepoFileChange, TxLock,
        },
        git::{
            control::Git,
            publish::{Pushed, Staging},
            scan::{self, Finding},
        },
    },
    Error,
};
use std::{
    ffi::OsStr,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use tempfile::TempDir;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/format-v1");

// ---------------------------------------------------------------------------------------------
// Helpers

/// Plain Git for test setup only (bypasses Continuo on purpose).
fn raw_with(dir: &Path, args: &[&str], stdin: Option<&[u8]>, env: &[(&str, &OsStr)]) -> Vec<u8> {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .env("GIT_ASKPASS", "/usr/bin/true")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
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
    out.stdout
}

fn raw(dir: &Path, args: &[&str]) -> Vec<u8> {
    raw_with(dir, args, None, &[])
}

fn raw_text(dir: &Path, args: &[&str]) -> String {
    String::from_utf8(raw(dir, args)).unwrap().trim().to_owned()
}

fn raw_ok(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success()
}

/// Commit `files` on top of `main` of a bare repository without Continuo, the way a person
/// bypassing it would. `files` are (path, mode, bytes).
fn raw_commit(repo: &Path, files: &[(&str, &str, &[u8])], message: &str) -> String {
    let scratch = TempDir::new().unwrap();
    let index = scratch.path().join("index");
    let env: [(&str, &OsStr); 1] = [("GIT_INDEX_FILE", index.as_os_str())];
    let parent = raw_text(repo, &["rev-parse", "main"]);
    raw_with(repo, &["read-tree", "main"], None, &env);
    for (path, mode, bytes) in files {
        let oid = String::from_utf8(raw_with(
            repo,
            &["hash-object", "-w", "--stdin"],
            Some(bytes),
            &[],
        ))
        .unwrap();
        let info = format!("{mode},{},{path}", oid.trim());
        raw_with(
            repo,
            &["update-index", "--add", "--cacheinfo", &info],
            None,
            &env,
        );
    }
    let tree = String::from_utf8(raw_with(repo, &["write-tree"], None, &env)).unwrap();
    let commit = String::from_utf8(raw_with(
        repo,
        &["commit-tree", tree.trim(), "-p", &parent],
        Some(message.as_bytes()),
        &[],
    ))
    .unwrap()
    .trim()
    .to_owned();
    raw(repo, &["update-ref", "refs/heads/main", &commit, &parent]);
    commit
}

fn fake(parts: &[&str]) -> String {
    parts.concat()
}

fn findings(err: &Error) -> Vec<Finding> {
    assert_eq!(err.code, "scan_rejected", "{err}");
    serde_json::from_value(err.details.as_ref().unwrap()["findings"].clone()).unwrap()
}

/// Serialized error, to check nothing sensitive leaks into messages or details.
fn shown(err: &Error) -> String {
    format!(
        "{} {}",
        err.message,
        err.details.clone().unwrap_or_default()
    )
}

fn new_file(path: &str, bytes: &[u8]) -> RepoFileChange {
    RepoFileChange {
        path: path.into(),
        before: None,
        after: Some(RepoBlob {
            content: bytes.to_vec(),
            executable: false,
        }),
    }
}

fn exec_file(path: &str, bytes: &[u8]) -> RepoFileChange {
    RepoFileChange {
        path: path.into(),
        before: None,
        after: Some(RepoBlob {
            content: bytes.to_vec(),
            executable: true,
        }),
    }
}

fn edit(path: &str, before: &[u8], after: &[u8]) -> RepoFileChange {
    RepoFileChange {
        path: path.into(),
        before: Some(RepoEntry::of(before, false)),
        after: Some(RepoBlob {
            content: after.to_vec(),
            executable: false,
        }),
    }
}

fn delete(path: &str, before: &[u8]) -> RepoFileChange {
    RepoFileChange {
        path: path.into(),
        before: Some(RepoEntry::of(before, false)),
        after: None,
    }
}

fn changeset(message: &str, changes: Vec<RepoFileChange>) -> RepoChangeset {
    RepoChangeset {
        message: message.into(),
        parent: None,
        changes,
    }
}

/// What A1's `Library::init_changeset` hands over: header, empty common set, fixed attributes.
fn init_changes() -> RepoChangeset {
    let header = format!(
        "format = 1\nrepo_id = \"{}\"\ncommon = \"common\"\n",
        uuid::Uuid::new_v4()
    );
    changeset(
        "init: library",
        vec![
            new_file("continuo.toml", header.as_bytes()),
            new_file("sets/common.toml", b""),
            new_file(".gitattributes", GITATTRIBUTES.as_bytes()),
        ],
    )
}

fn copy_tree(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let target = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn sample() -> TempDir {
    let dir = TempDir::new().unwrap();
    copy_tree(&Path::new(FIXTURES).join("sample-repo"), dir.path());
    dir
}

/// Every file under `root` as a new-file change set (relative `/` paths).
fn tree_changes(root: &Path) -> Vec<RepoFileChange> {
    let mut out = Vec::new();
    let mut dirs = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            let path = format!("{prefix}{name}");
            if entry.file_type().unwrap().is_dir() {
                dirs.push((entry.path(), format!("{path}/")));
            } else {
                out.push(new_file(&path, &fs::read(entry.path()).unwrap()));
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// A temporary HOME with Continuo's local directories and a staging repository handle.
struct Device {
    tmp: TempDir,
    guard: PathGuard,
    paths: LocalPaths,
    staging: Staging,
}

impl Device {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let paths = LocalPaths::for_home(&home);
        let staging = Staging::new(&paths, Git::default());
        Self {
            tmp,
            guard,
            paths,
            staging,
        }
    }

    fn lock(&self) -> TxLock {
        TxLock::acquire(&self.guard, &self.paths).unwrap()
    }

    fn worktree(&self) -> PathBuf {
        self.tmp.path().join("home/continuo-home")
    }

    fn init(&self) -> String {
        let lock = self.lock();
        self.staging.init(&lock).unwrap();
        self.staging.commit(&lock, &init_changes()).unwrap()
    }

    /// Commit `changes` as previewed against the current `main` (the usual flow).
    fn commit(&self, changes: &RepoChangeset) -> Result<String, Error> {
        let changes = RepoChangeset {
            parent: self.staging.head().unwrap(),
            ..changes.clone()
        };
        self.staging.commit(&self.lock(), &changes)
    }

    fn checkout(&self, commit: &str) -> Result<(), Error> {
        self.staging
            .checkout(&self.lock(), &self.worktree(), commit)
    }

    fn push(&self) -> Result<Pushed, Error> {
        self.staging.push(&self.lock())
    }

    fn head(&self) -> String {
        self.staging.head().unwrap().unwrap()
    }

    fn dir(&self) -> &Path {
        self.staging.dir()
    }
}

fn bare(tmp: &Path, name: &str) -> PathBuf {
    let path = tmp.join(name);
    fs::create_dir_all(&path).unwrap();
    raw(&path, &["init", "--bare", "--quiet"]);
    path
}

fn remote_main(remote: &Path) -> Option<String> {
    let out = String::from_utf8(raw(
        remote,
        &["for-each-ref", "--format=%(objectname)", "refs/heads/main"],
    ))
    .unwrap();
    let out = out.trim();
    (!out.is_empty()).then(|| out.to_owned())
}

// ---------------------------------------------------------------------------------------------
// control

#[test]
fn git_run_forces_its_environment_and_never_climbs_out_of_the_repository() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    fs::create_dir_all(repo.join("inside")).unwrap();
    raw(&repo, &["init", "--quiet"]);
    // Hostile repository configuration is overridden on every command line.
    raw(&repo, &["config", "core.autocrlf", "true"]);
    raw(&repo, &["config", "core.hooksPath", ".githooks"]);
    let git = Git::default();
    let get = |key: &str| {
        String::from_utf8(git.run(&repo, &["config", "--get", key], None).unwrap()).unwrap()
    };
    assert_eq!(get("core.autocrlf"), "false\n");
    assert_eq!(get("core.hooksPath"), "/dev/null\n");
    assert_eq!(get("core.attributesFile"), "/dev/null\n");
    let ident =
        String::from_utf8(git.run(&repo, &["var", "GIT_AUTHOR_IDENT"], None).unwrap()).unwrap();
    assert!(
        ident.starts_with("Continuo <continuo@continuo.invalid>"),
        "{ident}"
    );
    // stdin is passed through byte for byte.
    let bytes = b"one\r\ntwo\n";
    let oid = git
        .run(&repo, &["hash-object", "--stdin"], Some(bytes))
        .unwrap();
    assert_eq!(
        oid,
        raw_with(
            &repo,
            &["hash-object", "--no-filters", "--stdin"],
            Some(bytes),
            &[]
        )
    );
    // A directory that is not a repository never resolves to the repository around it.
    let err = git
        .run(&repo.join("inside"), &["rev-parse", "--git-dir"], None)
        .unwrap_err();
    assert_eq!(err.code, "git_failed");
    let err = git.run(&repo, &["no-such-command"], None).unwrap_err();
    assert_eq!(err.code, "git_failed");
    assert_eq!(err.details.unwrap()["command"], "no-such-command");
}

#[cfg(unix)]
#[test]
fn git_run_times_out_and_cleans_up_its_process_group() {
    let tmp = TempDir::new().unwrap();
    let pidfile = tmp.path().join("pid");
    let alias = format!(
        "alias.hang=!sleep 30 & echo $! > '{}'; wait",
        pidfile.display()
    );
    let git = Git::new(Duration::from_millis(800), 1024 * 1024);
    let started = Instant::now();
    let err = git
        .run(tmp.path(), &["-c", &alias, "hang"], None)
        .unwrap_err();
    assert_eq!(err.code, "git_failed");
    assert!(err.message.contains("timed out"), "{}", err.message);
    assert!(started.elapsed() < Duration::from_secs(10));
    let pid = fs::read_to_string(&pidfile).unwrap().trim().to_owned();
    let alive = || {
        Command::new("kill")
            .args(["-0", &pid])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!alive(), "the grandchild sleep {pid} survived the timeout");
}

#[test]
fn git_run_caps_output_and_never_echoes_credentials() {
    let tmp = TempDir::new().unwrap();
    let err = Git::new(Duration::from_secs(30), 4)
        .run(tmp.path(), &["--version"], None)
        .unwrap_err();
    assert_eq!(err.code, "git_failed");
    assert!(err.message.contains("output limit"), "{}", err.message);
    let password = fake(&["hunter22", "-very-secret"]);
    let url = format!("https://alice:{password}@127.0.0.1:9/x.git");
    let err = Git::new(Duration::from_secs(30), 1024)
        .run(tmp.path(), &["ls-remote", &url], None)
        .unwrap_err();
    assert_eq!(err.code, "git_failed");
    assert!(!shown(&err).contains(&password), "{}", shown(&err));
}

// ---------------------------------------------------------------------------------------------
// scan::precommit

#[test]
fn precommit_accepts_the_sample_repository_and_a_plain_new_note() {
    let base = sample();
    let note = changeset(
        "edit: notes/fresh",
        vec![new_file(
            "notes/fresh.md",
            b"# Fresh\n\nPlain words, ${secret:archive-pass} reference.\n",
        )],
    );
    scan::precommit(&note, Some(base.path())).unwrap();
    // The whole sample as a first commit: no false positive on ciphertext, digests, keys.
    let all = changeset("init: sample", tree_changes(base.path()));
    scan::precommit(&all, None).unwrap();
    scan::precommit(&init_changes(), None).unwrap();
}

#[test]
fn precommit_refuses_fake_secrets_without_repeating_them() {
    let base = sample();
    let secrets = [
        fake(&[
            "-----BEGIN OPENSSH ",
            "PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjE=\n-----END OPENSSH PRIVATE KEY-----\n",
        ]),
        fake(&[
            "identity: AGE-SECRET",
            "-KEY-1QQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQ\n",
        ]),
        fake(&[
            "Use gh",
            "p_aB3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dE3fG5 for the API.\n",
        ]),
        fake(&["AWS key AK", "IAIOSFODNN7EXAMPLE\n"]),
        fake(&["Authorization: Bear", "er abc123def456ghi789jkl012mno\n"]),
        fake(&[
            "clone https://me:hunter22",
            "@git.example.invalid/repo.git\n",
        ]),
        fake(&[
            "https://api.example.invalid/v1?access_to",
            "ken=abcd1234efgh5678\n",
        ]),
        fake(&[
            "blob Zm9vYmFyQmF6UXV4MTIz",
            "NDU2Nzg5MEFiQ2RFZkdoSWpLbE1u\n",
        ]),
    ];
    for secret in &secrets {
        let changes = changeset(
            "edit: notes/leak",
            vec![new_file("notes/leak.md", secret.as_bytes())],
        );
        let err = scan::precommit(&changes, Some(base.path())).unwrap_err();
        assert_eq!(
            findings(&err),
            vec![Finding {
                path: "notes/leak.md".into(),
                rule: "secret_value".into(),
                commit: None
            }],
            "{secret}"
        );
        let shown = shown(&err);
        for line in secret.lines() {
            assert!(!shown.contains(line.trim()), "{shown}");
        }
    }
    // Skill scripts get the same treatment; so does the commit message.
    let script = changeset(
        "edit: skills/folio",
        vec![exec_file(
            "skills/folio/run.sh",
            fake(&[
                "#!/bin/sh\nexport TOKEN=gh",
                "p_aB3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dE3fG5\n",
            ])
            .as_bytes(),
        )],
    );
    let err = scan::precommit(&script, Some(base.path())).unwrap_err();
    assert_eq!(findings(&err)[0].rule, "secret_value");
    let message = changeset(
        &fake(&["edit: token gh", "p_aB3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dE3fG5"]),
        vec![new_file("notes/fine.md", b"fine\n")],
    );
    let err = scan::precommit(&message, Some(base.path())).unwrap_err();
    assert_eq!(findings(&err)[0].path, "(commit message)");
}

#[test]
fn precommit_refuses_local_paths_unknown_paths_metadata_and_stray_attributes() {
    let base = sample();
    let cases: Vec<(RepoFileChange, &str, &str)> = vec![
        (
            new_file("notes/where.md", b"Config lives in /Users/alice/.config\n"),
            "notes/where.md",
            "absolute_path",
        ),
        (
            new_file("notes/win.md", b"See C:\\Users\\bob\\notes\n"),
            "notes/win.md",
            "absolute_path",
        ),
        (
            new_file("random.txt", b"hello\n"),
            "random.txt",
            "unknown_path",
        ),
        (
            new_file("notes/x.txt", b"hello\n"),
            "notes/x.txt",
            "unknown_path",
        ),
        (
            new_file("sessions/today.md", b"hello\n"),
            "sessions/today.md",
            "unknown_path",
        ),
        (
            new_file("notes/../escape.md", b"hello\n"),
            "notes/../escape.md",
            "unknown_path",
        ),
        (
            new_file(".git/config", b"[core]\n"),
            ".git/config",
            "git_metadata",
        ),
        (
            new_file("skills/folio/.gitignore", b"*\n"),
            "skills/folio/.gitignore",
            "git_metadata",
        ),
        (
            exec_file("notes/run.md", b"echo hi\n"),
            "notes/run.md",
            "unexpected_executable",
        ),
        (
            new_file(
                ".gitattributes",
                GITATTRIBUTES.replace('\n', "\r\n").as_bytes(),
            ),
            ".gitattributes",
            "gitattributes",
        ),
        (
            new_file(
                ".gitattributes",
                format!("{GITATTRIBUTES}*.md filter=lfs\n").as_bytes(),
            ),
            ".gitattributes",
            "gitattributes",
        ),
        (
            new_file("secrets/fake.age", b"not ciphertext at all\n"),
            "secrets/fake.age",
            "invalid_ciphertext",
        ),
    ];
    for (change, path, rule) in cases {
        let err =
            scan::precommit(&changeset("edit: x", vec![change]), Some(base.path())).unwrap_err();
        assert!(
            findings(&err).contains(&Finding {
                path: path.into(),
                rule: rule.into(),
                commit: None
            }),
            "{path} {rule}: {err}"
        );
    }
}

#[cfg(unix)]
#[test]
fn precommit_refuses_symlinks_in_the_tree() {
    let base = sample();
    std::os::unix::fs::symlink("/etc/hosts", base.path().join("notes/hosts.md")).unwrap();
    let changes = changeset(
        "edit: notes/fresh",
        vec![new_file("notes/fresh.md", b"fresh\n")],
    );
    let err = scan::precommit(&changes, Some(base.path())).unwrap_err();
    assert_eq!(
        findings(&err),
        vec![Finding {
            path: "notes/hosts.md".into(),
            rule: "symlink".into(),
            commit: None
        }]
    );
}

#[test]
fn precommit_admits_binaries_only_with_a_review_record() {
    let base = sample();
    let tool = b"\x7fELF\x02\x01\x01\0\0\0binary";
    let unreviewed = changeset(
        "edit: skills/folio",
        vec![exec_file("skills/folio/bin/tool", tool)],
    );
    let err = scan::precommit(&unreviewed, Some(base.path())).unwrap_err();
    assert_eq!(
        findings(&err),
        vec![Finding {
            path: "skills/folio/bin/tool".into(),
            rule: "unreviewed_binary".into(),
            commit: None
        }]
    );
    let meta_path = "skills.d/folio.toml";
    let before = fs::read(base.path().join(meta_path)).unwrap();
    let mut after = String::from_utf8(before.clone()).unwrap();
    after.push_str(&format!(
        "\n[binary_sha256]\n\"bin/tool\" = \"{}\"\n",
        sha256_hex(tool)
    ));
    let reviewed = changeset(
        "edit: skills/folio",
        vec![
            exec_file("skills/folio/bin/tool", tool),
            edit(meta_path, &before, after.as_bytes()),
        ],
    );
    scan::precommit(&reviewed, Some(base.path())).unwrap();
}

#[test]
fn precommit_runs_the_whole_tree_format_checks() {
    let base = sample();
    let set = "sets/common.toml";
    let before = fs::read(base.path().join(set)).unwrap();
    let after = format!("{}\nalways = [\"missing-note\"]\n", "title = \"Common\"");
    let err = scan::precommit(
        &changeset(
            "edit: sets/common",
            vec![edit(set, &before, after.as_bytes())],
        ),
        Some(base.path()),
    )
    .unwrap_err();
    assert_eq!(err.code, "invalid_format_v1", "{err}");
}

// ---------------------------------------------------------------------------------------------
// publish::Staging

#[test]
fn staging_is_a_bare_main_repository_without_hooks_and_init_is_idempotent() {
    let device = Device::new();
    assert_eq!(device.staging.head().unwrap_err().code, "not_found");
    let lock = device.lock();
    device.staging.init(&lock).unwrap();
    assert!(device.dir().join("HEAD").is_file());
    assert!(
        !device.dir().join("hooks").exists(),
        "no hook templates are copied"
    );
    assert_eq!(
        raw_text(device.dir(), &["rev-parse", "--is-bare-repository"]),
        "true"
    );
    assert_eq!(
        raw_text(device.dir(), &["symbolic-ref", "HEAD"]),
        "refs/heads/main"
    );
    assert_eq!(
        raw_text(
            device.dir(),
            &["config", "--file", "config", "core.autocrlf"]
        ),
        "false"
    );
    assert_eq!(
        raw_text(
            device.dir(),
            &["config", "--file", "config", "core.hooksPath"]
        ),
        "/dev/null"
    );
    assert_eq!(device.staging.head().unwrap(), None);
    device.staging.init(&lock).unwrap();
    drop(lock);

    let other = Device::new();
    fs::create_dir_all(other.dir()).unwrap();
    fs::write(other.dir().join("keep.txt"), b"mine").unwrap();
    assert_eq!(
        other.staging.init(&other.lock()).unwrap_err().code,
        "already_exists"
    );
    assert_eq!(fs::read(other.dir().join("keep.txt")).unwrap(), b"mine");
}

#[test]
fn commit_stages_exactly_the_confirmed_bytes_through_an_isolated_index() {
    let device = Device::new();
    let first = device.init();
    assert_eq!(device.head(), first);
    assert_eq!(
        raw_text(device.dir(), &["ls-tree", "-r", "--name-only", "main"]),
        ".gitattributes\ncontinuo.toml\nsets/common.toml"
    );
    assert_eq!(
        raw(device.dir(), &["cat-file", "blob", "main:.gitattributes"]),
        GITATTRIBUTES.as_bytes()
    );
    assert_eq!(
        raw_text(device.dir(), &["log", "-1", "--format=%an <%ae>|%s"]),
        "Continuo <continuo@continuo.invalid>|init: library"
    );
    // The isolated index is gone and the repository never got an index of its own.
    assert!(!device.dir().join("index").exists());
    let leftovers: Vec<_> = fs::read_dir(device.paths.git_state())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    // Files lying around the worktree are never picked up.
    device.checkout(&first).unwrap();
    fs::write(device.worktree().join("notes-stray.md"), b"unreviewed\n").unwrap();
    fs::create_dir_all(device.worktree().join("notes")).unwrap();
    fs::write(device.worktree().join("notes/stray.md"), b"unreviewed\n").unwrap();
    let second = device
        .commit(&changeset(
            "edit: notes/kept",
            vec![new_file("notes/kept.md", b"# Kept\n")],
        ))
        .unwrap();
    assert_eq!(
        raw_text(
            device.dir(),
            &[
                "diff-tree",
                "-r",
                "--name-status",
                "--no-commit-id",
                &first,
                &second
            ]
        ),
        "A\tnotes/kept.md"
    );
    assert_eq!(raw_text(device.dir(), &["rev-parse", "main^"]), first);
}

#[test]
fn commit_checks_before_values_and_writes_nothing_for_a_noop() {
    let device = Device::new();
    device.init();
    let note = b"# Rules\n";
    let one = device
        .commit(&changeset(
            "edit: notes/rules",
            vec![new_file("notes/rules.md", note)],
        ))
        .unwrap();
    // Stale `before`: the file changed since the preview.
    let stale = changeset(
        "edit: notes/rules",
        vec![edit("notes/rules.md", b"# Old\n", b"# New\n")],
    );
    let err = device.commit(&stale).unwrap_err();
    assert_eq!(err.code, "plan_changed");
    assert_eq!(err.details.unwrap()["path"], "notes/rules.md");
    // Claiming a new file where one exists is stale too.
    let err = device
        .commit(&changeset(
            "edit: notes/rules",
            vec![new_file("notes/rules.md", b"# Other\n")],
        ))
        .unwrap_err();
    assert_eq!(err.code, "plan_changed");
    // Same bytes again: no new commit, no object, no scratch file.
    let objects = raw_text(device.dir(), &["count-objects", "-v"]);
    let same = changeset(
        "edit: notes/rules",
        vec![edit("notes/rules.md", note, note)],
    );
    assert_eq!(device.commit(&same).unwrap(), one);
    assert_eq!(raw_text(device.dir(), &["count-objects", "-v"]), objects);
    assert_eq!(fs::read_dir(device.paths.git_state()).unwrap().count(), 0);
    assert_eq!(
        device.commit(&changeset("edit: nothing", vec![])).unwrap(),
        one
    );
    assert_eq!(device.head(), one);
    // Deletion with the right `before`.
    let two = device
        .commit(&changeset(
            "delete: notes/rules",
            vec![delete("notes/rules.md", note)],
        ))
        .unwrap();
    assert_ne!(two, one);
    assert!(!raw_ok(
        device.dir(),
        &["cat-file", "-e", "main:notes/rules.md"]
    ));
}

#[test]
fn commit_refuses_findings_before_any_object_is_written() {
    let device = Device::new();
    let head = device.init();
    let leak = fake(&["token = gh", "p_aB3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dE3fG5\n"]);
    let err = device
        .commit(&changeset(
            "edit: notes/leak",
            vec![new_file("notes/leak.md", leak.as_bytes())],
        ))
        .unwrap_err();
    assert_eq!(findings(&err)[0].rule, "secret_value");
    assert!(!shown(&err).contains("aB3dE5gH7jK9"));
    assert_eq!(device.head(), head);
    let oid = String::from_utf8(raw_with(
        device.dir(),
        &["hash-object", "--stdin"],
        Some(leak.as_bytes()),
        &[],
    ))
    .unwrap();
    assert!(
        !raw_ok(device.dir(), &["cat-file", "-e", oid.trim()]),
        "the secret blob must not reach the object store"
    );
    // Unknown paths and invalid trees are refused the same way.
    let err = device
        .commit(&changeset("edit: x", vec![new_file("random.txt", b"x\n")]))
        .unwrap_err();
    assert_eq!(findings(&err)[0].rule, "unknown_path");
    assert_eq!(device.head(), head);
}

/// Line-ending settings a person may have, applied where Git would pick them up.
fn hostile_eol(device: &Device, variant: usize) {
    let dir = device.dir();
    match variant {
        0 => {
            raw(dir, &["config", "core.autocrlf", "true"]);
            raw(dir, &["config", "core.eol", "crlf"]);
            raw(dir, &["config", "core.safecrlf", "true"]);
        }
        1 => {
            raw(dir, &["config", "core.autocrlf", "input"]);
        }
        _ => {
            let attrs = device.tmp.path().join("global-attributes");
            fs::write(&attrs, "* text=auto eol=crlf\n").unwrap();
            raw(
                dir,
                &["config", "core.attributesFile", attrs.to_str().unwrap()],
            );
            raw(dir, &["config", "core.eol", "crlf"]);
        }
    }
}

#[test]
fn generated_attributes_and_bytes_survive_every_line_ending_configuration() {
    let note: &[u8] = b"# Mixed\r\nwindows line\r\nunix line\n";
    let skill: &[u8] = b"---\r\nname: demo\r\ndescription: demo skill\r\n---\r\nbody\r\n";
    let script: &[u8] = b"#!/bin/sh\necho ok\n";
    for variant in 0..3 {
        let device = Device::new();
        let lock = device.lock();
        device.staging.init(&lock).unwrap();
        drop(lock);
        hostile_eol(&device, variant);
        let first = device.commit(&init_changes()).unwrap();
        let second = device
            .commit(&changeset(
                "edit: mixed",
                vec![
                    new_file("notes/mixed.md", note),
                    new_file("skills/demo/SKILL.md", skill),
                    exec_file("skills/demo/run.sh", script),
                ],
            ))
            .unwrap();
        assert_ne!(first, second);
        // The index Continuo built stored exactly the confirmed bytes.
        for (path, bytes) in [
            (".gitattributes", GITATTRIBUTES.as_bytes()),
            ("notes/mixed.md", note),
            ("skills/demo/SKILL.md", skill),
            ("skills/demo/run.sh", script),
        ] {
            assert_eq!(
                raw(device.dir(), &["cat-file", "blob", &format!("main:{path}")]),
                bytes,
                "variant {variant} {path}"
            );
        }
        assert!(
            raw_text(device.dir(), &["ls-tree", "main", "skills/demo/run.sh"])
                .starts_with("100755 ")
        );
        // The checkout carries the same bytes and the executable bit.
        device.checkout(&second).unwrap();
        let tree = device.worktree();
        assert_eq!(
            fs::read(tree.join("notes/mixed.md")).unwrap(),
            note,
            "variant {variant}"
        );
        assert_eq!(fs::read(tree.join("skills/demo/SKILL.md")).unwrap(), skill);
        assert_eq!(
            fs::read(tree.join(".gitattributes")).unwrap(),
            GITATTRIBUTES.as_bytes()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(tree.join("skills/demo/run.sh"))
                .unwrap()
                .permissions()
                .mode();
            assert_ne!(mode & 0o111, 0);
        }
        // The generated attributes protect skill bytes and switch off per-file vendor merges.
        let attrs = raw_text(
            &tree,
            &[
                "check-attr",
                "text",
                "merge",
                "--",
                "skills/demo/SKILL.md",
                "vendor/x/lock.toml",
                "secrets/a.age",
            ],
        );
        assert!(
            attrs.contains("skills/demo/SKILL.md: text: unset"),
            "{attrs}"
        );
        assert!(
            attrs.contains("vendor/x/lock.toml: merge: unset"),
            "{attrs}"
        );
        assert!(attrs.contains("secrets/a.age: text: unset"), "{attrs}");
        // Git itself sees a clean worktree under the same configuration.
        assert_eq!(raw_text(&tree, &["status", "--porcelain"]), "");
    }
}

#[test]
fn checkout_detects_bytes_converted_by_repository_attributes() {
    let device = Device::new();
    let first = device.init();
    device
        .commit(&changeset(
            "edit: unix",
            vec![new_file("notes/unix.md", b"one\ntwo\n")],
        ))
        .unwrap();
    fs::create_dir_all(device.dir().join("info")).unwrap();
    fs::write(device.dir().join("info/attributes"), "*.md text eol=crlf\n").unwrap();
    let head = device.head();
    let err = device.checkout(&head).unwrap_err();
    assert_eq!(err.code, "git_failed", "{err}");
    assert!(err.message.contains("line-ending"), "{}", err.message);
    assert_ne!(head, first);
}

/// Every file is judged as one `git hash-object --no-filters` for it would, whatever its name.
#[cfg(unix)]
#[test]
fn files_compared_together_are_judged_as_one_by_one() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let device = Device::new();
    device.init();
    let work = device.worktree();
    let names = [
        "-w",
        "\"quoted\".md",
        "\"",
        " lead",
        "trail ",
        "a b.md",
        "#x",
        ":(glob)*",
        "纸/折.md",
        "$HOME",
    ];
    let states = ["same", "edited", "mode", "gone", "link", "dir", "crlf"];
    let mut paths = Vec::new();
    let mut files: Vec<(&str, String, &[u8])> = Vec::new();
    for state in states {
        for name in names {
            let path = format!("{state}/{name}");
            files.push(("100644", path.clone(), b"one\ntwo\n"));
            paths.push(path);
        }
    }
    files.push(("100755", "run".into(), b"run\n"));
    paths.push("run".into());
    let given: Vec<(&str, &str, &[u8])> = files.iter().map(|(m, p, b)| (&**p, *m, *b)).collect();
    let commit = raw_commit(device.dir(), &given, "names");
    raw(device.dir(), &["update-ref", "refs/heads/main", &commit]);
    device.checkout(&commit).unwrap();
    for path in &paths {
        let file = work.join(path);
        match path.split('/').next().unwrap() {
            "edited" => fs::write(&file, "one\nTWO\n").unwrap(),
            "crlf" => fs::write(&file, "one\r\ntwo\r\n").unwrap(),
            "mode" => fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap(),
            "gone" => fs::remove_file(&file).unwrap(),
            "link" => {
                fs::remove_file(&file).unwrap();
                // The same bytes behind it make it no regular file.
                symlink(work.join("same/a b.md"), &file).unwrap();
            }
            "dir" => {
                fs::remove_file(&file).unwrap();
                fs::create_dir(&file).unwrap();
            }
            _ => {}
        }
    }
    fs::write(work.join("untracked \"x\""), "new").unwrap();
    paths.extend(["untracked \"x\"", "nowhere", "../outside", "a\nb"].map(String::from));
    paths.reverse();

    let alone: Vec<String> = paths
        .iter()
        .filter(|path| {
            let file = work.join(path);
            let meta = fs::symlink_metadata(&file);
            let entry = given.iter().find(|(p, ..)| p == path);
            match (meta, entry) {
                (Err(_), None) => path.contains("..") || path.contains('\n'),
                (Ok(meta), Some((_, mode, _))) if meta.is_file() => {
                    let id = raw_text(&work, &["hash-object", "--no-filters", "--", path]);
                    let stored =
                        raw_text(device.dir(), &["rev-parse", &format!("{commit}:{path}")]);
                    id != stored || (meta.permissions().mode() & 0o111 != 0) != (*mode == "100755")
                }
                _ => true,
            }
        })
        .cloned()
        .collect();
    let staging = &device.staging;
    let together = staging.unreviewed(&work, &commit, &paths).unwrap();
    assert_eq!(together, alone);
    assert_eq!(alone.len(), 6 * names.len() + 3);
}

#[test]
fn checkout_creates_advances_and_protects_the_worktree() {
    let device = Device::new();
    let first = device.init();
    let tree = device.worktree();
    let relative = device
        .staging
        .checkout(&device.lock(), Path::new("relative/tree"), &first)
        .unwrap_err();
    assert_eq!(relative.code, "out_of_scope");
    device.checkout(&first).unwrap();
    assert!(
        tree.join(".git").is_file(),
        "the worktree root holds a .git file"
    );
    assert_eq!(raw_text(&tree, &["rev-parse", "HEAD"]), first);
    assert!(
        !raw_ok(&tree, &["symbolic-ref", "-q", "HEAD"]),
        "HEAD is detached"
    );
    assert_eq!(
        raw_text(device.dir(), &["rev-parse", "main"]),
        first,
        "main is not moved by checkout"
    );
    // Same commit again: nothing to do.
    device.checkout(&first).unwrap();

    let rules = b"# Rules\n";
    let two = device
        .commit(&changeset(
            "edit: notes/rules",
            vec![new_file("notes/rules.md", rules)],
        ))
        .unwrap();
    device.checkout(&two).unwrap();
    assert_eq!(fs::read(tree.join("notes/rules.md")).unwrap(), rules);

    // An unreviewed edit on a file the next checkout changes stops it; nothing moves.
    let three = device
        .commit(&changeset(
            "edit: notes/rules",
            vec![edit("notes/rules.md", rules, b"# Rules v3\n")],
        ))
        .unwrap();
    fs::write(tree.join("notes/rules.md"), b"# my local edit\n").unwrap();
    let err = device.checkout(&three).unwrap_err();
    assert_eq!(err.code, "external_change");
    assert_eq!(err.details.unwrap()["paths"][0], "notes/rules.md");
    assert_eq!(raw_text(&tree, &["rev-parse", "HEAD"]), two);
    assert_eq!(
        fs::read(tree.join("notes/rules.md")).unwrap(),
        b"# my local edit\n"
    );
    fs::write(tree.join("notes/rules.md"), rules).unwrap();

    // An untracked file where the next commit adds one stops it too.
    let four = device
        .commit(&changeset(
            "edit: notes/new",
            vec![new_file("notes/new.md", b"# New\n")],
        ))
        .unwrap();
    fs::write(tree.join("notes/new.md"), b"mine\n").unwrap();
    assert_eq!(device.checkout(&four).unwrap_err().code, "external_change");
    fs::remove_file(tree.join("notes/new.md")).unwrap();

    // Unrelated local files stay put while the checkout advances.
    fs::write(tree.join("README.md"), b"local draft\n").unwrap();
    device.checkout(&four).unwrap();
    assert_eq!(raw_text(&tree, &["rev-parse", "HEAD"]), four);
    assert_eq!(
        fs::read(tree.join("notes/rules.md")).unwrap(),
        b"# Rules v3\n"
    );
    assert_eq!(fs::read(tree.join("README.md")).unwrap(), b"local draft\n");
    fs::remove_file(tree.join("README.md")).unwrap();

    // Nested Git metadata anywhere below the root is refused.
    fs::create_dir_all(tree.join("notes/clone/.git")).unwrap();
    assert_eq!(
        device.checkout(&three).unwrap_err().code,
        "invalid_format_v1"
    );
    fs::remove_dir_all(tree.join("notes/clone")).unwrap();

    // A non-empty directory that is not Continuo's worktree is never taken over.
    let foreign = device.tmp.path().join("foreign");
    fs::create_dir_all(&foreign).unwrap();
    fs::write(foreign.join("keep.md"), b"keep\n").unwrap();
    let err = device
        .staging
        .checkout(&device.lock(), &foreign, &first)
        .unwrap_err();
    assert_eq!(err.code, "already_exists");
    assert_eq!(fs::read(foreign.join("keep.md")).unwrap(), b"keep\n");
    // Unknown commits are not found.
    assert_eq!(
        device
            .checkout("0123456789abcdef0123456789abcdef01234567")
            .unwrap_err()
            .code,
        "not_found"
    );
}

/// Two commits that change, add and remove files in two directories, checked out at the first.
#[cfg(unix)]
fn two_commits(device: &Device) -> (String, String) {
    let skill = |text: &str| format!("---\nname: fold\ndescription: Folds.\n---\n{text}\n");
    device.init();
    let first = device
        .commit(&changeset(
            "add: notes",
            vec![
                new_file("notes/old.md", b"Old.\n"),
                new_file("notes/rules.md", b"One.\n"),
                new_file("skills/fold/SKILL.md", skill("One").as_bytes()),
            ],
        ))
        .unwrap();
    device.checkout(&first).unwrap();
    let second = device
        .commit(&changeset(
            "edit: notes",
            vec![
                new_file("notes/new.md", b"New.\n"),
                delete("notes/old.md", b"Old.\n"),
                edit("notes/rules.md", b"One.\n", b"Two.\n"),
                edit(
                    "skills/fold/SKILL.md",
                    skill("One").as_bytes(),
                    skill("Two").as_bytes(),
                ),
            ],
        ))
        .unwrap();
    (first, second)
}

/// Git takes a file it cannot replace for a warning and moves `HEAD` all the same.
#[cfg(unix)]
#[test]
fn a_checkout_that_cannot_write_everything_leaves_the_worktree_as_it_was() {
    use std::os::unix::fs::PermissionsExt;
    let device = Device::new();
    let tree = device.worktree();
    let (first, second) = two_commits(&device);
    fs::write(tree.join("draft.md"), b"mine\n").unwrap();
    let locked = tree.join("skills/fold");
    let mode = |mode| fs::set_permissions(&locked, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o500);
    let err = device.checkout(&second).unwrap_err();
    mode(0o755);
    assert_eq!(err.code, "git_failed", "{err}");
    assert_eq!(raw_text(&tree, &["rev-parse", "HEAD"]), first);
    assert_eq!(raw_text(&tree, &["status", "--porcelain"]), "?? draft.md");
    assert_eq!(fs::read(tree.join("notes/rules.md")).unwrap(), b"One.\n");
    assert_eq!(fs::read(tree.join("notes/old.md")).unwrap(), b"Old.\n");
    assert!(!tree.join("notes/new.md").exists());
    device.checkout(&second).unwrap();
    assert_eq!(raw_text(&tree, &["status", "--porcelain"]), "?? draft.md");
    assert_eq!(fs::read(tree.join("notes/rules.md")).unwrap(), b"Two.\n");
}

/// Runs `act` in the worktree while Git writes `notes/rules.md`, after `notes/new.md`.
#[cfg(unix)]
fn while_checking_out(device: &Device, act: &str) {
    fs::create_dir_all(device.dir().join("info")).unwrap();
    fs::write(
        device.dir().join("info/attributes"),
        "notes/rules.md filter=other\n",
    )
    .unwrap();
    let smudge = format!("sh -c '{act}; cat'");
    raw(&device.dir(), &["config", "filter.other.smudge", &smudge]);
}

/// A checkout that cannot be finished goes back, except for what somebody else wrote meanwhile:
/// that file is named, and the next checkout does not take the library for up to date.
#[cfg(unix)]
#[test]
fn a_checkout_goes_back_around_a_file_somebody_else_wrote() {
    use std::os::unix::fs::PermissionsExt;
    let device = Device::new();
    let tree = device.worktree();
    let (first, second) = two_commits(&device);
    while_checking_out(&device, "echo Mine. > notes/new.md");
    let locked = tree.join("skills/fold");
    let mode = |mode| fs::set_permissions(&locked, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o500);
    let err = device.checkout(&second).unwrap_err();
    mode(0o755);
    assert_eq!(err.code, "git_failed", "{err}");
    let theirs = tree.join("notes/new.md");
    assert_eq!(err.details.unwrap()["kept"], serde_json::json!([theirs]));
    assert_eq!(fs::read(&theirs).unwrap(), b"Mine.\n");
    assert_eq!(raw_text(&tree, &["rev-parse", "HEAD"]), first);
    assert_eq!(
        raw_text(&tree, &["status", "--porcelain"]),
        "?? notes/new.md"
    );
    assert_eq!(fs::read(tree.join("notes/rules.md")).unwrap(), b"One.\n");
    assert_eq!(fs::read(tree.join("notes/old.md")).unwrap(), b"Old.\n");
    let err = device.checkout(&second).unwrap_err();
    assert_eq!(err.code, "external_change", "{err}");
    let named = err.details.unwrap()["paths"].clone();
    assert_eq!(named, serde_json::json!(["notes/new.md"]));
    fs::remove_file(&theirs).unwrap();
    while_checking_out(&device, ":");
    device.checkout(&second).unwrap();
    assert_eq!(raw_text(&tree, &["status", "--porcelain"]), "");
    assert_eq!(fs::read(&theirs).unwrap(), b"New.\n");
}

/// Neither forwards nor back: the error names what is in the way. `HEAD` says that the first
/// commit is there again, which is not so: whoever ends the round looks at the files.
#[cfg(unix)]
#[test]
fn a_checkout_that_cannot_go_back_either_is_not_taken_for_done() {
    use std::os::unix::fs::PermissionsExt;
    let device = Device::new();
    let tree = device.worktree();
    let (first, second) = two_commits(&device);
    let notes = tree.join("notes");
    while_checking_out(&device, "chmod 500 notes");
    let err = device.checkout(&second).unwrap_err();
    fs::set_permissions(&notes, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(err.code, "git_failed", "{err}");
    assert_eq!(
        err.details.unwrap()["paths"],
        serde_json::json!(["notes/new.md", "notes/old.md", "notes/rules.md"])
    );
    assert_eq!(raw_text(&tree, &["rev-parse", "HEAD"]), first);
    // Git had removed this one before it could write it. Ending the round knows that; to any
    // other checkout a missing file is somebody's edit.
    let rules = notes.join("rules.md");
    assert!(!rules.exists());
    while_checking_out(&device, ":");
    let err = device.checkout(&second).unwrap_err();
    assert_eq!(err.code, "external_change", "{err}");
    let end = |at: &str, other: &str| {
        let lock = device.lock();
        device.staging.resume(&lock, &tree, at, Some(other))
    };
    // Only the beginning is there, or already the size without the bytes.
    for begun in ["", "Tw", "\0\0\0\0\0", "Tw\0\0\0", "On\0\0"] {
        for (at, other, whole) in [(&second, &first, "Two.\n"), (&first, &second, "One.\n")] {
            fs::write(&rules, begun).unwrap();
            end(at, other).unwrap();
            assert_eq!(fs::read_to_string(&rules).unwrap(), whole, "{begun:?}");
        }
    }
    for theirs in ["\0\0\0\0\0\0", "\0\0o.\n", "Tw\0\0\n"] {
        fs::write(&rules, theirs).unwrap();
        let err = end(&second, &first).unwrap_err();
        assert_eq!(err.code, "external_change", "{theirs:?}: {err}");
        assert_eq!(fs::read_to_string(&rules).unwrap(), theirs);
    }
    // Somebody's own text is not from either commit. It is in the way of the second one, and
    // stays when the first one is there anyway.
    fs::write(&rules, "Mine.\n").unwrap();
    let err = end(&second, &first).unwrap_err();
    assert_eq!(err.code, "external_change", "{err}");
    end(&first, &second).unwrap();
    assert_eq!(fs::read(&rules).unwrap(), b"Mine.\n");
    fs::write(&rules, "One.\n").unwrap();
    assert_eq!(raw_text(&tree, &["rev-parse", "HEAD"]), first);
    assert_eq!(raw_text(&tree, &["status", "--porcelain"]), "");
    assert!(!notes.join("new.md").exists());
    device.checkout(&second).unwrap();
    assert_eq!(raw_text(&tree, &["status", "--porcelain"]), "");
}

/// The process ended while Git was writing: `HEAD` is still at the first commit, and some files
/// are at the second one already.
#[cfg(unix)]
#[test]
fn a_checkout_that_was_cut_short_goes_on() {
    let device = Device::new();
    let tree = device.worktree();
    let (first, second) = two_commits(&device);
    fs::write(tree.join("notes/new.md"), b"New.\n").unwrap();
    fs::remove_file(tree.join("notes/old.md")).unwrap();
    // Somebody's own text is not from either commit.
    fs::write(tree.join("notes/rules.md"), b"Mine.\n").unwrap();
    let err = device.checkout(&second).unwrap_err();
    assert_eq!(err.code, "external_change");
    assert_eq!(
        err.details.unwrap()["paths"],
        serde_json::json!(["notes/rules.md"])
    );
    assert_eq!(raw_text(&tree, &["rev-parse", "HEAD"]), first);
    assert!(!tree.join("notes/old.md").exists());
    fs::write(tree.join("notes/rules.md"), b"Two.\n").unwrap();
    device.checkout(&second).unwrap();
    assert_eq!(raw_text(&tree, &["rev-parse", "HEAD"]), second);
    assert_eq!(raw_text(&tree, &["status", "--porcelain"]), "");
    let skill = fs::read_to_string(tree.join("skills/fold/SKILL.md")).unwrap();
    assert!(skill.ends_with("Two\n"));
}

#[cfg(unix)]
fn locks(device: &Device) -> Vec<PathBuf> {
    let admin = fs::read_dir(device.dir().join("worktrees/continuo-home")).unwrap();
    let mut locks: Vec<PathBuf> = admin.map(|e| e.unwrap().path()).collect();
    locks.retain(|path| path.extension().is_some_and(|e| e == "lock"));
    locks
}

/// A Git of somebody else's, or of a service that is gone, in a group of its own.
#[cfg(unix)]
fn another_checkout(tree: &Path, commit: &str) -> std::process::Child {
    use std::os::unix::process::CommandExt;
    Command::new("git")
        .current_dir(tree)
        .args(["checkout", "--quiet", "--detach", commit])
        .process_group(0)
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

/// `kill -9` leaves the lock of the index behind. Nobody has to know about that file.
#[cfg(unix)]
#[test]
fn a_git_that_is_killed_locks_nobody_out() {
    let device = Device::new();
    let tree = device.worktree();
    let (first, second) = two_commits(&device);
    // Git and what it started, but not the service.
    let once = "test -e ../killed || { touch ../killed; kill -9 0; }";
    while_checking_out(&device, once);
    let err = device.checkout(&second).unwrap_err();
    assert_eq!(err.code, "git_failed", "{err}");
    assert_eq!(raw_text(&tree, &["rev-parse", "HEAD"]), first);
    assert_eq!(raw_text(&tree, &["status", "--porcelain"]), "");
    assert_eq!(locks(&device), Vec::<PathBuf>::new());
    for (at, other) in [(&first, &second), (&second, &first)] {
        // With the service: nothing goes back by itself.
        while_checking_out(&device, "kill -9 0");
        let killed = another_checkout(&tree, &second).wait().unwrap();
        assert!(killed.code().is_none());
        assert_eq!(locks(&device).len(), 1);
        assert!(!tree.join("notes/rules.md").exists());
        while_checking_out(&device, ":");
        let lock = device.lock();
        (device.staging)
            .resume(&lock, &tree, at, Some(other))
            .unwrap();
        assert_eq!(&raw_text(&tree, &["rev-parse", "HEAD"]), at);
        assert_eq!(raw_text(&tree, &["status", "--porcelain"]), "");
        assert_eq!(locks(&device), Vec::<PathBuf>::new());
    }
}

/// The lock of a Git that is still at work stays, whoever started it: the error names the file
/// and the program. A lock of any other repository is nobody's business here.
#[cfg(unix)]
#[test]
fn a_lock_that_is_held_stays() {
    let device = Device::new();
    let tree = device.worktree();
    let (first, second) = two_commits(&device);
    let other = device.tmp.path().join("home/other");
    fs::create_dir_all(&other).unwrap();
    raw(&other, &["init", "--quiet"]);
    let theirs = other.join(".git/index.lock");
    fs::write(&theirs, "").unwrap();
    while_checking_out(
        &device,
        "touch ../there; while [ ! -e ../go ]; do sleep 0.05; done",
    );
    let mut git = another_checkout(&tree, &second);
    while !tree.join("../there").exists() {
        std::thread::sleep(Duration::from_millis(10));
    }
    let resume = || {
        let lock = device.lock();
        (device.staging).resume(&lock, &tree, &first, Some(&second))
    };
    let err = resume().unwrap_err();
    assert_eq!(err.code, "git_failed", "{err}");
    let details = err.details.unwrap();
    let held = locks(&device);
    assert_eq!(held.len(), 1, "{details:#}");
    assert_eq!(details["paths"], serde_json::json!(held));
    let pids: Vec<_> = (details["git"].as_array().unwrap().iter())
        .map(|git| git["pid"].as_u64().unwrap())
        .collect();
    assert_eq!(pids, [u64::from(git.id())], "{details:#}");
    assert!(details["next"].is_string());
    fs::write(tree.join("../go"), "").unwrap();
    assert!(git.wait().unwrap().success());
    resume().unwrap();
    assert_eq!(raw_text(&tree, &["rev-parse", "HEAD"]), first);
    assert_eq!(raw_text(&tree, &["status", "--porcelain"]), "");
    assert!(theirs.exists());
}

/// The same for the checkout that makes the directory.
#[cfg(unix)]
#[test]
fn a_first_checkout_that_is_killed_is_made_again() {
    let device = Device::new();
    let tree = device.worktree();
    device.init();
    let files = [("notes/new.md", "New.\n"), ("notes/rules.md", "One.\n")];
    let first = device
        .commit(&changeset(
            "add: notes",
            files
                .map(|(path, text)| new_file(path, text.as_bytes()))
                .into(),
        ))
        .unwrap();
    while_checking_out(&device, "kill -9 0");
    let err = device.checkout(&first).unwrap_err();
    assert_eq!(err.code, "git_failed", "{err}");
    assert_eq!(device.staging.worktree_head(&tree).unwrap(), None);
    while_checking_out(&device, ":");
    // What somebody wrote there meanwhile is no leftover.
    fs::write(tree.join("notes/rules.md"), "Mine.\n").unwrap();
    let err = device.checkout(&first).unwrap_err();
    assert_eq!(err.code, "external_change", "{err}");
    fs::remove_file(tree.join("notes/rules.md")).unwrap();
    device.checkout(&first).unwrap();
    for (path, text) in files {
        assert_eq!(fs::read_to_string(tree.join(path)).unwrap(), text);
    }
    assert_eq!(raw_text(&tree, &["status", "--porcelain"]), "");
    assert_eq!(locks(&device), Vec::<PathBuf>::new());
}

#[test]
fn remotes_with_credentials_are_refused_without_echo() {
    let device = Device::new();
    device.init();
    let password = fake(&["pa55", "word-xyz"]);
    for url in [
        format!("https://alice:{password}@github.com/org/repo.git"),
        format!("https://{password}@github.com/org/repo.git"),
        format!("https://github.com/org/repo.git?token={password}"),
        "ext::sh -c touch% /tmp/x".to_owned(),
    ] {
        let err = device.staging.set_remote(&device.lock(), &url).unwrap_err();
        assert_eq!(err.code, "invalid_params", "{url}");
        assert!(!shown(&err).contains(&password));
    }
    assert!(!raw_ok(
        device.dir(),
        &["config", "--get", "remote.origin.url"]
    ));
    assert_eq!(device.push().unwrap_err().code, "not_found");
}

#[test]
fn push_fast_forwards_main_to_a_temporary_bare_repository() {
    let device = Device::new();
    let first = device.init();
    let remote = bare(device.tmp.path(), "remote.git");
    device
        .staging
        .set_remote(&device.lock(), remote.to_str().unwrap())
        .unwrap();
    assert_eq!(remote_main(&remote), None);
    assert_eq!(
        device.push().unwrap(),
        Pushed {
            remote: first.clone(),
            updated: true
        }
    );
    assert_eq!(remote_main(&remote).as_deref(), Some(first.as_str()));
    assert_eq!(
        device.push().unwrap(),
        Pushed {
            remote: first.clone(),
            updated: false
        }
    );

    let second = device
        .commit(&changeset(
            "edit: notes/rules",
            vec![new_file("notes/rules.md", b"# Rules\n")],
        ))
        .unwrap();
    assert_eq!(
        device.push().unwrap(),
        Pushed {
            remote: second.clone(),
            updated: true
        }
    );
    assert_eq!(remote_main(&remote).as_deref(), Some(second.as_str()));
    let recorded: serde_json::Value =
        serde_json::from_slice(&fs::read(device.paths.git_state().join("remote.json")).unwrap())
            .unwrap();
    assert_eq!(recorded["commit"], second.as_str());

    // Another directory clones what was published: same head, content and history.
    let clone = device.tmp.path().join("clone");
    raw(
        device.tmp.path(),
        &[
            "clone",
            "--quiet",
            remote.to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );
    assert_eq!(raw_text(&clone, &["rev-parse", "HEAD"]), second);
    assert_eq!(
        fs::read(clone.join("notes/rules.md")).unwrap(),
        b"# Rules\n"
    );
    assert_eq!(
        raw_text(&clone, &["log", "--format=%s"]),
        "edit: notes/rules\ninit: library"
    );
    assert_eq!(
        raw_text(&clone, &["ls-files"]),
        ".gitattributes\ncontinuo.toml\nnotes/rules.md\nsets/common.toml"
    );
}

#[test]
fn push_refuses_a_secret_that_unpushed_history_added_and_deleted() {
    let device = Device::new();
    let first = device.init();
    let remote = bare(device.tmp.path(), "remote.git");
    device
        .staging
        .set_remote(&device.lock(), remote.to_str().unwrap())
        .unwrap();
    device.push().unwrap();

    // Someone bypasses Continuo and commits a token, then Continuo deletes the file again.
    let leak = fake(&["token = gh", "p_aB3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dE3fG5\n"]);
    let polluted = raw_commit(
        device.dir(),
        &[("notes/leak.md", "100644", leak.as_bytes())],
        "edit: notes/leak",
    );
    let cleaned = device
        .commit(&changeset(
            "delete: notes/leak",
            vec![delete("notes/leak.md", leak.as_bytes())],
        ))
        .unwrap();
    assert!(!raw_ok(
        device.dir(),
        &["cat-file", "-e", &format!("{cleaned}:notes/leak.md")]
    ));
    let err = device.push().unwrap_err();
    assert_eq!(
        findings(&err),
        vec![Finding {
            path: "notes/leak.md".into(),
            rule: "secret_value".into(),
            commit: Some(polluted.clone())
        }]
    );
    assert!(!shown(&err).contains("aB3dE5gH7jK9"));
    assert_eq!(
        remote_main(&remote).as_deref(),
        Some(first.as_str()),
        "nothing was sent"
    );
    assert_eq!(
        device.head(),
        cleaned,
        "local history is kept for C1's quarantine"
    );

    // The first push scans the whole history the same way.
    let fresh = Device::new();
    fresh.init();
    raw_commit(
        fresh.dir(),
        &[("notes/leak.md", "100644", leak.as_bytes())],
        "edit: notes/leak",
    );
    fresh
        .commit(&changeset(
            "delete: notes/leak",
            vec![delete("notes/leak.md", leak.as_bytes())],
        ))
        .unwrap();
    let empty = bare(fresh.tmp.path(), "remote.git");
    fresh
        .staging
        .set_remote(&fresh.lock(), empty.to_str().unwrap())
        .unwrap();
    assert_eq!(findings(&fresh.push().unwrap_err())[0].rule, "secret_value");
    assert_eq!(remote_main(&empty), None);
}

#[test]
fn symlinks_and_messages_in_unpushed_history_are_refused() {
    let device = Device::new();
    device.init();
    let remote = bare(device.tmp.path(), "remote.git");
    device
        .staging
        .set_remote(&device.lock(), remote.to_str().unwrap())
        .unwrap();
    device.push().unwrap();
    let link = raw_commit(
        device.dir(),
        &[("notes/hosts.md", "120000", b"/etc/hosts")],
        "edit: link",
    );
    // A symlink on main blocks further commits until a change set removes it.
    let err = device
        .commit(&changeset(
            "edit: notes/a",
            vec![new_file("notes/a.md", b"a\n")],
        ))
        .unwrap_err();
    assert_eq!(findings(&err)[0].rule, "symlink");
    let err = device.push().unwrap_err();
    assert_eq!(
        findings(&err),
        vec![Finding {
            path: "notes/hosts.md".into(),
            rule: "symlink".into(),
            commit: Some(link)
        }]
    );
    device
        .commit(&changeset(
            "delete: notes/hosts",
            vec![delete("notes/hosts.md", b"/etc/hosts")],
        ))
        .unwrap();
    assert_eq!(
        findings(&device.push().unwrap_err())[0].rule,
        "symlink",
        "history still has it"
    );

    let other = Device::new();
    other.init();
    let message = fake(&["edit: use gh", "p_aB3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dE3fG5"]);
    let bad = raw_commit(other.dir(), &[("notes/a.md", "100644", b"a\n")], &message);
    let empty = bare(other.tmp.path(), "remote.git");
    other
        .staging
        .set_remote(&other.lock(), empty.to_str().unwrap())
        .unwrap();
    assert_eq!(
        findings(&other.push().unwrap_err()),
        vec![Finding {
            path: "(commit message)".into(),
            rule: "secret_value".into(),
            commit: Some(bad)
        }]
    );
}

#[test]
fn push_stops_when_the_remote_moved_and_never_forces() {
    let device = Device::new();
    let first = device.init();
    let remote = bare(device.tmp.path(), "remote.git");
    device
        .staging
        .set_remote(&device.lock(), remote.to_str().unwrap())
        .unwrap();
    device.push().unwrap();
    // Another device pushes first (plain Git clone standing in for it).
    let other = device.tmp.path().join("other");
    raw(
        device.tmp.path(),
        &[
            "clone",
            "--quiet",
            remote.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    fs::create_dir_all(other.join("notes")).unwrap();
    fs::write(other.join("notes/theirs.md"), b"# Theirs\n").unwrap();
    raw(&other, &["add", "notes/theirs.md"]);
    raw(&other, &["commit", "--quiet", "-m", "edit: notes/theirs"]);
    raw(&other, &["push", "--quiet", "origin", "main"]);
    let theirs = raw_text(&other, &["rev-parse", "HEAD"]);

    let mine = device
        .commit(&changeset(
            "edit: notes/mine",
            vec![new_file("notes/mine.md", b"# Mine\n")],
        ))
        .unwrap();
    let err = device.push().unwrap_err();
    assert_eq!(err.code, "push_rejected", "{err}");
    assert_eq!(
        remote_main(&remote).as_deref(),
        Some(theirs.as_str()),
        "their commit is kept"
    );
    assert_eq!(device.head(), mine, "local main is untouched");
    assert!(raw_ok(
        device.dir(),
        &["merge-base", "--is-ancestor", &first, &mine]
    ));
    let recorded: serde_json::Value =
        serde_json::from_slice(&fs::read(device.paths.git_state().join("remote.json")).unwrap())
            .unwrap();
    assert_eq!(
        recorded["commit"],
        first.as_str(),
        "the trusted remote commit only moves on success"
    );
}

#[test]
fn concurrent_pushes_from_two_devices_let_exactly_one_win() {
    let a = Device::new();
    let base = a.init();
    let remote = bare(a.tmp.path(), "remote.git");
    let url = remote.to_str().unwrap().to_owned();
    a.staging.set_remote(&a.lock(), &url).unwrap();
    a.push().unwrap();
    // Device B starts from the same published commit.
    let b = Device::new();
    b.staging.init(&b.lock()).unwrap();
    raw(
        b.dir(),
        &["fetch", "--quiet", &url, "refs/heads/main:refs/heads/main"],
    );
    assert_eq!(b.head(), base);
    b.staging.set_remote(&b.lock(), &url).unwrap();
    let mine_a = a
        .commit(&changeset(
            "edit: notes/a",
            vec![new_file("notes/a.md", b"a\n")],
        ))
        .unwrap();
    let mine_b = b
        .commit(&changeset(
            "edit: notes/b",
            vec![new_file("notes/b.md", b"b\n")],
        ))
        .unwrap();

    let (ra, rb) = std::thread::scope(|scope| {
        let ta = scope.spawn(|| a.push());
        let tb = scope.spawn(|| b.push());
        (ta.join().unwrap(), tb.join().unwrap())
    });
    let winner = match (&ra, &rb) {
        (Ok(_), Err(e)) => {
            assert_eq!(e.code, "push_rejected", "{e}");
            mine_a.clone()
        }
        (Err(e), Ok(_)) => {
            assert_eq!(e.code, "push_rejected", "{e}");
            mine_b.clone()
        }
        other => panic!("exactly one push must win: {other:?}"),
    };
    assert_eq!(remote_main(&remote), Some(winner));
    assert_eq!(a.head(), mine_a);
    assert_eq!(b.head(), mine_b);
}

#[test]
fn commit_is_bound_to_the_previewed_parent_and_executable_bit() {
    let device = Device::new();
    let lock = device.lock();
    device.staging.init(&lock).unwrap();
    // The first commit claims no parent; claiming one is stale.
    let claimed = RepoChangeset {
        parent: Some("0".repeat(40)),
        ..init_changes()
    };
    assert_eq!(
        device.staging.commit(&lock, &claimed).unwrap_err().code,
        "plan_changed"
    );
    let first = device.staging.commit(&lock, &init_changes()).unwrap();
    // Previewed against `first`, but `main` moved before the commit.
    let previewed = RepoChangeset {
        parent: Some(first.clone()),
        ..changeset("edit: notes/a", vec![new_file("notes/a.md", b"# A\n")])
    };
    let second = device
        .staging
        .commit(
            &lock,
            &RepoChangeset {
                parent: Some(first.clone()),
                ..changeset("edit: notes/b", vec![new_file("notes/b.md", b"# B\n")])
            },
        )
        .unwrap();
    let err = device.staging.commit(&lock, &previewed).unwrap_err();
    assert_eq!(err.code, "plan_changed");
    assert_eq!(device.head(), second);
    // Same bytes but a different executable bit is a stale `before` too.
    let wrong_mode = RepoChangeset {
        parent: Some(second.clone()),
        ..changeset(
            "edit: notes/b",
            vec![RepoFileChange {
                path: "notes/b.md".into(),
                before: Some(RepoEntry::of(b"# B\n", true)),
                after: Some(RepoBlob::text("# B2\n")),
            }],
        )
    };
    let err = device.staging.commit(&lock, &wrong_mode).unwrap_err();
    assert_eq!(err.code, "plan_changed");
    assert_eq!(err.details.unwrap()["path"], "notes/b.md");
    assert_eq!(device.head(), second);
}

#[test]
fn staging_refuses_a_lock_taken_for_other_local_paths() {
    let device = Device::new();
    device.init();
    let other = Device::new();
    let foreign = other.lock();
    let changes = RepoChangeset {
        parent: Some(device.head()),
        ..changeset("edit: notes/a", vec![new_file("notes/a.md", b"# A\n")])
    };
    for err in [
        device.staging.init(&foreign).unwrap_err(),
        device.staging.commit(&foreign, &changes).unwrap_err(),
        device
            .staging
            .checkout(&foreign, &device.worktree(), &device.head())
            .unwrap_err(),
        device.staging.set_remote(&foreign, "/nowhere").unwrap_err(),
        device.staging.push(&foreign).unwrap_err(),
        device.staging.recover(&foreign).unwrap_err(),
    ] {
        assert_eq!(err.code, "internal_error", "{}", err.message);
    }
}

#[test]
fn batch_one_only_publishes_to_an_existing_local_bare_repository() {
    let device = Device::new();
    device.init();
    assert_eq!(device.staging.remote().unwrap(), None);
    assert_eq!(device.push().unwrap_err().code, "not_found");
    for url in [
        "https://github.com/org/repo.git",
        "ssh://git@example.invalid/org/repo.git",
        "git@example.invalid:org/repo.git",
    ] {
        let err = device.staging.set_remote(&device.lock(), url).unwrap_err();
        assert_eq!(err.code, "blocked", "{url}");
    }
    let missing = device.tmp.path().join("missing.git");
    assert_eq!(
        device
            .staging
            .set_remote(&device.lock(), missing.to_str().unwrap())
            .unwrap_err()
            .code,
        "not_found"
    );
    let plain = device.tmp.path().join("plain");
    fs::create_dir_all(&plain).unwrap();
    assert_eq!(
        device
            .staging
            .set_remote(&device.lock(), plain.to_str().unwrap())
            .unwrap_err()
            .code,
        "not_found"
    );
    assert_eq!(device.staging.remote().unwrap(), None);

    let remote = bare(device.tmp.path(), "remote.git");
    let url = format!("file://{}", remote.display());
    device.staging.set_remote(&device.lock(), &url).unwrap();
    assert_eq!(
        device.staging.remote().unwrap().as_deref(),
        Some(url.as_str())
    );
    device.push().unwrap();
    assert_eq!(remote_main(&remote), Some(device.head()));

    // A remote set behind Continuo's back is still held to the same rule at push time.
    raw(
        device.dir(),
        &[
            "config",
            "remote.origin.url",
            "https://github.com/org/repo.git",
        ],
    );
    assert_eq!(device.push().unwrap_err().code, "blocked");
}

#[test]
fn recover_clears_scratch_files_and_keeps_the_trusted_remote_record() {
    let device = Device::new();
    device.init();
    let remote = bare(device.tmp.path(), "remote.git");
    device
        .staging
        .set_remote(&device.lock(), remote.to_str().unwrap())
        .unwrap();
    device.push().unwrap();
    let state = device.paths.git_state();
    let record = fs::read(state.join("remote.json")).unwrap();
    // What an interrupted commit or push leaves behind.
    fs::create_dir_all(state.join("tree-abc/notes")).unwrap();
    fs::write(state.join("tree-abc/notes/x.md"), b"x").unwrap();
    fs::write(state.join("index-abc"), b"x").unwrap();
    fs::write(state.join(".remote-abc"), b"x").unwrap();
    device.staging.recover(&device.lock()).unwrap();
    let mut left: Vec<_> = fs::read_dir(&state)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["remote.json"]);
    assert_eq!(fs::read(state.join("remote.json")).unwrap(), record);
    // Recovering twice, or before anything exists, is harmless.
    device.staging.recover(&device.lock()).unwrap();
    let fresh = Device::new();
    fresh.staging.recover(&fresh.lock()).unwrap();
}

// ---------------------------------------------------------------------------------------------
// Batch-1 review regressions (items 05, 06, 07, 09, 10)

fn repo_id(device: &Device) -> String {
    let text = String::from_utf8(
        device
            .staging
            .show(&device.head(), "continuo.toml")
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    text.lines()
        .find_map(|l| l.strip_prefix("repo_id = \""))
        .unwrap()
        .trim_end_matches('"')
        .to_owned()
}

/// Review item 05: the host hands this machine's own roots (and their physical forms) to the
/// commit and push checks; a note that names the real HOME never becomes a commit or leaves.
#[test]
fn this_machines_roots_never_enter_a_commit_or_a_push() {
    let device = Device::new();
    let first = device.init();
    let home = device.tmp.path().join("home");
    let hosted = Staging::new(&device.paths, Git::default())
        .with_host(scan::Host::with_roots(&[&home], None));
    let text = format!("# Meeting\n\nSee {}/Documents/meeting.md\n", home.display());
    let changes = RepoChangeset {
        parent: Some(first.clone()),
        ..changeset(
            "add: notes/meeting",
            vec![new_file("notes/meeting.md", text.as_bytes())],
        )
    };
    let err = hosted.commit(&device.lock(), &changes).unwrap_err();
    assert_eq!(findings(&err)[0].rule, "absolute_path");
    assert!(!shown(&err).contains(home.to_str().unwrap()));
    assert_eq!(device.head(), first);

    // The physical form (macOS /private/var/…) is caught in history as well.
    let physical = fs::canonicalize(&home).unwrap();
    let text = format!(
        "# Meeting\n\nSee {}/Documents/meeting.md\n",
        physical.display()
    );
    let polluted = raw_commit(
        device.dir(),
        &[("notes/meeting.md", "100644", text.as_bytes())],
        "edit: notes/meeting",
    );
    let remote = bare(device.tmp.path(), "remote.git");
    hosted
        .set_remote(&device.lock(), remote.to_str().unwrap())
        .unwrap();
    let err = hosted.push(&device.lock()).unwrap_err();
    let found = findings(&err);
    assert_eq!(found[0].rule, "absolute_path");
    assert_eq!(found[0].commit.as_deref(), Some(polluted.as_str()));
    assert_eq!(remote_main(&remote), None, "nothing was sent");
}

/// Review item 06: an ancestor that holds a path format v1 does not allow (a plain file under
/// `vendor/` without a lock) is refused even when the head is clean again.
#[test]
fn every_outgoing_commit_passes_the_format_check_not_only_the_head() {
    let device = Device::new();
    let first = device.init();
    let remote = bare(device.tmp.path(), "remote.git");
    device
        .staging
        .set_remote(&device.lock(), remote.to_str().unwrap())
        .unwrap();
    device.push().unwrap();
    let stray = raw_commit(
        device.dir(),
        &[("vendor/unrelated.txt", "100644", b"plain text\n")],
        "add: vendor/unrelated",
    );
    device
        .commit(&changeset(
            "delete: vendor/unrelated",
            vec![delete("vendor/unrelated.txt", b"plain text\n")],
        ))
        .unwrap();
    let err = device.push().unwrap_err();
    let found = findings(&err);
    assert!(
        found
            .iter()
            .any(|f| f.rule == "invalid_format_v1" && f.commit.as_deref() == Some(stray.as_str())),
        "{found:?}"
    );
    assert_eq!(remote_main(&remote).as_deref(), Some(first.as_str()));
}

/// Review item 07: the scan and the push use one object ID; `main` moving in between is
/// `plan_changed` and nothing is sent.
#[test]
fn publishing_sends_exactly_the_commit_that_was_scanned() {
    fn advance(dir: &Path, step: &str) {
        if step == "push:scanned" {
            raw_commit(
                dir,
                &[("notes/late.md", "100644", b"# Late\n")],
                "edit: notes/late",
            );
        }
    }
    let device = Device::new();
    let head = device.init();
    let remote = bare(device.tmp.path(), "remote.git");
    device
        .staging
        .set_remote(&device.lock(), remote.to_str().unwrap())
        .unwrap();
    let racing = Staging::new(&device.paths, Git::default()).with_hook(advance);
    let err = racing.push_exact(&device.lock(), &head, None).unwrap_err();
    assert_eq!(err.code, "plan_changed", "{err}");
    assert_eq!(remote_main(&remote), None, "nothing was sent");
    assert_ne!(device.head(), head);
    // The commit that was decided on is stale now; the new head goes out only when asked.
    assert_eq!(
        device
            .staging
            .push_exact(&device.lock(), &head, None)
            .unwrap_err()
            .code,
        "plan_changed"
    );
    let other = bare(device.tmp.path(), "other.git");
    let err = device
        .staging
        .push_exact(
            &device.lock(),
            &device.head(),
            Some(other.to_str().unwrap()),
        )
        .unwrap_err();
    assert_eq!(
        err.code, "plan_changed",
        "a changed remote is not pushed to"
    );
    let pushed = device.push().unwrap();
    assert_eq!(remote_main(&remote), Some(pushed.remote));
}

/// Review item 09: every outgoing commit must carry the trusted `repo_id`, an intermediate one
/// included; the head of another library is refused at commit time too.
#[test]
fn a_commit_of_another_library_is_never_published() {
    let device = Device::new();
    let first = device.init();
    let id = repo_id(&device);
    let remote = bare(device.tmp.path(), "remote.git");
    device
        .staging
        .set_remote(&device.lock(), remote.to_str().unwrap())
        .unwrap();
    let header = String::from_utf8(
        device
            .staging
            .show(&first, "continuo.toml")
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    let swapped = header.replace(&id, &uuid::Uuid::new_v4().to_string());
    let other = raw_commit(
        device.dir(),
        &[("continuo.toml", "100644", swapped.as_bytes())],
        "edit: continuo",
    );
    raw_commit(
        device.dir(),
        &[("continuo.toml", "100644", header.as_bytes())],
        "edit: continuo",
    );
    let trusted = Staging::new(&device.paths, Git::default())
        .with_host(scan::Host::with_roots(&[], Some(&id)));
    let err = trusted.push(&device.lock()).unwrap_err();
    assert_eq!(err.code, "repo_mismatch", "{err}");
    assert_eq!(err.details.unwrap()["commit"], other.as_str());
    assert_eq!(remote_main(&remote), None, "nothing was sent");
    // A change set that swaps the identity is refused before anything is committed.
    let head = device.head();
    let changes = RepoChangeset {
        parent: Some(head.clone()),
        ..changeset(
            "edit: continuo",
            vec![edit("continuo.toml", header.as_bytes(), swapped.as_bytes())],
        )
    };
    assert_eq!(
        trusted.commit(&device.lock(), &changes).unwrap_err().code,
        "repo_mismatch"
    );
    assert_eq!(device.head(), head);
}

/// Review item 10: the Git state directory is verified physically before recovery cleans it
/// and before anything writes there. A link to elsewhere or to the 0.7 directory is refused
/// and neither the files nor the modes behind it change.
#[cfg(unix)]
#[test]
fn git_state_reached_through_a_link_is_refused_and_left_alone() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let device = Device::new();
    let head = device.init();
    let home = device.tmp.path().join("home");
    let state = device.paths.git_state();
    let elsewhere = home.join("elsewhere");
    fs::create_dir_all(elsewhere.join("tree-abc")).unwrap();
    fs::write(elsewhere.join("tree-abc/x.md"), b"x").unwrap();
    fs::write(elsewhere.join("index-abc"), b"keep").unwrap();
    fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_dir_all(&state).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &state).unwrap();
    let lock = device.lock();
    assert!(device.staging.recover(&lock).is_err());
    let changes = RepoChangeset {
        parent: Some(head.clone()),
        ..changeset("add: notes/a", vec![new_file("notes/a.md", b"# A\n")])
    };
    assert!(device.staging.commit(&lock, &changes).is_err());
    drop(lock);
    assert_eq!(device.head(), head);
    assert_eq!(fs::read(elsewhere.join("index-abc")).unwrap(), b"keep");
    assert_eq!(fs::read(elsewhere.join("tree-abc/x.md")).unwrap(), b"x");
    assert_eq!(
        fs::metadata(&elsewhere).unwrap().permissions().mode() & 0o777,
        0o755
    );

    // The same through a link to the 0.7 data directory.
    let legacy = home.join(".continuo");
    fs::create_dir_all(&legacy).unwrap();
    fs::write(legacy.join("sentinel"), b"0.7 data\n").unwrap();
    fs::write(legacy.join("index-0"), b"0.7 index\n").unwrap();
    fs::set_permissions(&legacy, fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_file(&state).unwrap();
    symlink(&legacy, &state).unwrap();
    let err = device.staging.recover(&device.lock()).unwrap_err();
    assert!(
        matches!(err.code.as_str(), "legacy_path_refused" | "out_of_scope"),
        "{err}"
    );
    assert_eq!(fs::read(legacy.join("sentinel")).unwrap(), b"0.7 data\n");
    assert_eq!(fs::read(legacy.join("index-0")).unwrap(), b"0.7 index\n");
    assert_eq!(
        fs::metadata(&legacy).unwrap().permissions().mode() & 0o777,
        0o755
    );
    // Reads without the lock check the directories through the service's guard.
    let guarded = Staging::new(&device.paths, Git::default()).with_guard(device.guard.clone());
    assert!(guarded.head().is_err());
}

/// Recheck R2: the remote is checked again after the scan; a remote changed while publishing
/// is `plan_changed` and neither the approved nor the new remote receives anything.
#[test]
fn a_remote_changed_while_publishing_receives_nothing() {
    fn swap(dir: &Path, step: &str) {
        if step == "push:scanned" {
            // staging = <tmp>/home/.config/continuo/staging
            let tmp = dir.ancestors().nth(4).unwrap();
            let other = tmp.join("other.git");
            raw(
                dir,
                &["config", "remote.origin.url", other.to_str().unwrap()],
            );
        }
    }
    let device = Device::new();
    let head = device.init();
    let remote = bare(device.tmp.path(), "remote.git");
    let other = bare(device.tmp.path(), "other.git");
    device
        .staging
        .set_remote(&device.lock(), remote.to_str().unwrap())
        .unwrap();
    let racing = Staging::new(&device.paths, Git::default()).with_hook(swap);
    let err = racing
        .push_exact(&device.lock(), &head, Some(remote.to_str().unwrap()))
        .unwrap_err();
    assert_eq!(err.code, "plan_changed", "{err}");
    assert_eq!(remote_main(&remote), None);
    assert_eq!(remote_main(&other), None);
    // Without a caller-approved URL the same rule holds: the URL read before the scan.
    device
        .staging
        .set_remote(&device.lock(), remote.to_str().unwrap())
        .unwrap();
    assert_eq!(
        racing.push(&device.lock()).unwrap_err().code,
        "plan_changed"
    );
    assert_eq!(remote_main(&remote), None);
    assert_eq!(remote_main(&other), None);
}
