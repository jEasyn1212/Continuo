//! Integration tests for splitting the effective ledger and its texts.
//!
//! All tests use isolated temporary HOMEs, temporary bare Git remotes, and fictional
//! configurations. Never touches real agent profiles, keychains, or 0.7 data.
#![cfg(unix)]

use age::secrecy::SecretString;
use continuo_core::{
    format_v1::Set,
    v2::{
        adapter::host::AdapterHost,
        contract::{
            owner::testing::approve, sha256_hex, Assurance, Caller, ConfirmationRequest, Decision,
            Instance, Layer, LegacyDirs, LocalConfirmer, LocalInput, LocalPaths, PathGuard, Policy,
            RepoBlob, RepoChangeset, RepoFileChange, ResolvedNote, ResolvedTarget, Secret,
            SkillInstall, TxLock,
        },
        effective::{self, standing::Standing, texts, Ledger},
        effects::AutoApply,
        git::{control::Git, publish::Staging},
        library::Library,
        service::{Service, ServiceEnv},
        sync::{Engine, Hooks},
        writer::{SwitchOutcome, Writer},
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
};
use tempfile::TempDir;

const NOW: u64 = 1_800_000_000;

thread_local! {
    static PASSPHRASE: RefCell<Option<SecretString>> = const { RefCell::new(None) };
}

/// Snapshot every file under `dir` (relative path -> sha256) so we can assert zero bytes changed.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, String> {
    fn walk(base: &Path, cur: &Path, out: &mut BTreeMap<PathBuf, String>) {
        let Ok(entries) = fs::read_dir(cur) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let ft = entry.file_type().unwrap();
            if ft.is_dir() {
                walk(base, &path, out);
            } else if ft.is_symlink() {
                let target = fs::read_link(&path).unwrap();
                out.insert(
                    path.strip_prefix(base).unwrap().to_path_buf(),
                    format!("link:{}", target.display()),
                );
            } else {
                let bytes = fs::read(&path).unwrap();
                out.insert(
                    path.strip_prefix(base).unwrap().to_path_buf(),
                    sha256_hex(&bytes),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

struct Yes;
impl LocalInput for Yes {
    fn retype(&self, p: &SecretString) -> Result<SecretString> {
        PASSPHRASE.set(Some(p.clone()));
        Ok(p.clone())
    }
    fn passphrase(&self) -> Result<SecretString> {
        Ok(PASSPHRASE.with_borrow(|p| p.clone()).unwrap())
    }
    fn value(&self, _: &str) -> Result<Secret> {
        Ok(Secret::new(b"fictional-secret-value".to_vec()))
    }
}
impl LocalConfirmer for Yes {
    fn confirm(&self, r: &ConfirmationRequest) -> Decision {
        approve(r)
    }
    fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
        Some(Arc::new(Yes))
    }
}

fn cli() -> Caller {
    Caller::cli_interactive(Policy::FULL, Box::new(Yes))
}

fn write_file(home: &Path, rel: &str, text: &str) {
    let path = home.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

struct Lab {
    _tmp: TempDir,
    home: PathBuf,
    remote: PathBuf,
    svc: Service,
}

impl Lab {
    fn new() -> Self {
        Self::with_extra(0)
    }
    fn with_extra(count: usize) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("home");
        let remote = root.join("remote.git");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&remote).unwrap();
        Git::default()
            .run(
                &remote,
                &["init", "--bare", "--template=", "--initial-branch=main"],
                None,
            )
            .unwrap();
        // Installed package metadata avoids spawning external binaries during version probes.
        write_file(
            &home,
            ".local/lib/node_modules/@anthropic-ai/claude-code/package.json",
            r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#,
        );
        write_file(&home, ".claude/settings.json", "{}\n");
        write_file(&home, ".claude-work/settings.json", "{}\n");
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let svc = Service::new(env);
        let lab = Self {
            _tmp: tmp,
            home,
            remote,
            svc,
        };
        lab.init_repo(count);
        lab
    }

    fn init_repo(&self, count: usize) {
        self.ok(
            "repo.init",
            json!({
                "device": "desk",
                "repo": "~/library",
                "remote": self.remote,
            }),
        );
        self.ok("sync.run", json!({}));
        let layout = r#"
[[targets]]
id = "claude-code"
agent = "claude-code"
home = "~/.claude"
set = "claude-only"

[[targets]]
id = "claude-work"
agent = "claude-code"
home = "~/.claude-work"
set = "work-only"
"#;
        let mut layout = layout.to_owned();
        for n in 0..count {
            write_file(&self.home, &format!(".desk-{n}/settings.json"), "{}\n");
            layout.push_str(&format!(
                r#"
[[targets]]
id = "desk-{n}"
agent = "claude-code"
home = "~/.desk-{n}"
set = "work-only"
"#
            ));
        }
        let lib = self.home.join("library");
        self.ok(
            "library.write",
            json!({"kind": "note", "id": "shared", "content": "---\ntitle: Shared\n---\nShared rules.\n"}),
        );
        self.ok(
            "library.write",
            json!({"kind": "note", "id": "claude-note", "content": "---\ntitle: Claude\n---\nClaude rules v1.\n"}),
        );
        self.ok(
            "library.write",
            json!({"kind": "note", "id": "work-note", "content": "---\ntitle: Work\n---\nWork rules v1.\n"}),
        );
        let env = self.svc.env();
        let lock = env.lock().unwrap();
        let staging = Staging::new(env.paths(), Git::default()).with_guard(env.guard().clone());
        let base = staging.head().unwrap().unwrap();
        let change = |path: &str, text: &str| {
            let before = staging.show(&base, path).unwrap().map(|content| {
                RepoBlob {
                    content,
                    executable: false,
                }
                .entry()
            });
            RepoFileChange {
                path: path.into(),
                before,
                after: Some(RepoBlob::text(text)),
            }
        };
        let changes = RepoChangeset {
            message: "edit: setup two landings".into(),
            parent: Some(base.clone()),
            changes: vec![
                change("sets/common.toml", "always = [\"shared\"]\n"),
                change("sets/claude-only.toml", "always = [\"claude-note\"]\n"),
                change("sets/work-only.toml", "always = [\"work-note\"]\n"),
                change("layouts/default.toml", &layout),
            ],
        };
        let head = staging.commit(&lock, &changes).unwrap();
        staging.checkout(&lock, &lib, &head).unwrap();
        drop(lock);
        let switch = self.ok("layout.preview_switch", json!({"layout": "default"}));
        self.ok(
            "layout.select",
            json!({"layout": "default", "plan": switch["digest"]}),
        );
        self.ok("sync.acknowledge", json!({"kind": "disclosure"}));
    }

    fn paths(&self) -> &LocalPaths {
        self.svc.env().paths()
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        self.svc
            .call(&cli(), method, params)
            .unwrap_or_else(|e| panic!("{method} failed: {e:?}"))
    }

    fn update_note(&self, id: &str, content: &str) {
        let cur = self.ok("library.read", json!({"kind": "note", "id": id}));
        self.ok(
            "library.write",
            json!({"kind": "note", "id": id, "content": content, "expected": cur["version"]}),
        );
    }

    /// Commit a plain note directly to staging and worktree (without triggering an auto-apply
    /// round) so `local.plan` / `local.apply` writes the transition itself.
    fn commit_note_only(&self, id: &str, content: &str) {
        let env = self.svc.env();
        let lock = env.lock().unwrap();
        let staging = Staging::new(env.paths(), Git::default()).with_guard(env.guard().clone());
        let base = staging.head().unwrap().unwrap();
        let path = format!("notes/{id}.md");
        let before = staging.show(&base, &path).unwrap().map(|b| {
            RepoBlob {
                content: b,
                executable: false,
            }
            .entry()
        });
        let changes = RepoChangeset {
            message: format!("edit: {id}"),
            parent: Some(base),
            changes: vec![RepoFileChange {
                path,
                before,
                after: Some(RepoBlob::text(content)),
            }],
        };
        let head = staging.commit(&lock, &changes).unwrap();
        staging
            .checkout(&lock, &self.home.join("library"), &head)
            .unwrap();
    }

    /// Push a new ciphertext commit for an already-encrypted note on the bare remote.
    fn push_encrypted_note(&self, id: &str, plain: &str) {
        use std::io::Write;
        let path = format!("notes/{id}.md.age");
        let git = Git::default();
        let list_raw = git
            .run(
                &self.remote,
                &["show", "main:secrets/recipients.toml"],
                None,
            )
            .unwrap();
        let list: toml::Table = String::from_utf8(list_raw).unwrap().parse().unwrap();
        let mut keys = vec![list["recovery"].as_str().unwrap().to_owned()];
        for device in list["devices"].as_array().unwrap() {
            keys.push(device["public_key"].as_str().unwrap().to_owned());
        }
        let keys: Vec<age::x25519::Recipient> = keys.iter().map(|k| k.parse().unwrap()).collect();
        let mut w = age::Encryptor::with_recipients(keys.iter().map(|k| k as &dyn age::Recipient))
            .unwrap()
            .wrap_output(vec![])
            .unwrap();
        w.write_all(plain.as_bytes()).unwrap();
        let ciphertext = w.finish().unwrap();

        let manifest_raw = git
            .run(&self.remote, &["show", "main:secrets/manifest.toml"], None)
            .unwrap();
        let mut manifest: toml::Table = String::from_utf8(manifest_raw).unwrap().parse().unwrap();
        let rows = manifest["files"].as_array_mut().unwrap();
        let row = rows
            .iter_mut()
            .find(|r| r.get("path").and_then(|v| v.as_str()) == Some(&path))
            .unwrap();
        row.as_table_mut().unwrap().insert(
            "sha256".into(),
            toml::Value::String(sha256_hex(&ciphertext)),
        );
        let manifest_bytes = toml_edit::ser::to_string(&manifest).unwrap().into_bytes();

        let parent = String::from_utf8(
            git.run(&self.remote, &["rev-parse", "refs/heads/main"], None)
                .unwrap(),
        )
        .unwrap()
        .trim()
        .to_owned();
        let mut tree = String::from_utf8(
            git.run(&self.remote, &["ls-tree", "-r", &parent], None)
                .unwrap(),
        )
        .unwrap();
        let mut lines: BTreeMap<String, String> = tree
            .lines()
            .filter_map(|l| {
                let (meta, name) = l.split_once('\t')?;
                Some((name.to_owned(), meta.to_owned()))
            })
            .collect();
        for (p, bytes) in [
            (path.clone(), ciphertext),
            ("secrets/manifest.toml".to_owned(), manifest_bytes),
        ] {
            let oid = String::from_utf8(
                git.run(
                    &self.remote,
                    &["hash-object", "-w", "--stdin"],
                    Some(&bytes),
                )
                .unwrap(),
            )
            .unwrap()
            .trim()
            .to_owned();
            lines.insert(p, format!("100644 blob {oid}"));
        }
        // Build nested tree via temporary index in scratch dir inside TempDir.
        let idx = self._tmp.path().join("push.index");
        let _ = fs::remove_file(&idx);
        let git_idx = Git::default();
        let mut index_input = String::new();
        for (name, meta) in &lines {
            let parts: Vec<&str> = meta.split_whitespace().collect();
            index_input.push_str(&format!("{} {}\t{}\n", parts[0], parts[2], name));
        }
        // Use git update-index --index-info with GIT_INDEX_FILE.
        let out = std::process::Command::new("git")
            .current_dir(&self.remote)
            .env("GIT_INDEX_FILE", &idx)
            .args(["update-index", "--index-info"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut c| {
                c.stdin.take().unwrap().write_all(index_input.as_bytes())?;
                c.wait_with_output()
            })
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let tree_oid = String::from_utf8(
            std::process::Command::new("git")
                .current_dir(&self.remote)
                .env("GIT_INDEX_FILE", &idx)
                .args(["write-tree"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_owned();
        let _ = fs::remove_file(&idx);
        let _ = git_idx;
        tree.clear();
        let commit_oid = String::from_utf8(
            std::process::Command::new("git")
                .current_dir(&self.remote)
                .env("GIT_AUTHOR_NAME", "test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .args([
                    "commit-tree",
                    &tree_oid,
                    "-p",
                    &parent,
                    "-m",
                    "edit sealed note",
                ])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_owned();
        git.run(
            &self.remote,
            &["update-ref", "refs/heads/main", &commit_oid, &parent],
            None,
        )
        .unwrap();
    }

    fn text_files(&self) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        let dir = texts::dir(self.paths());
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = entry.file_name().into_string().unwrap();
            if entry.file_type().unwrap().is_file() {
                out.insert(name, fs::read(entry.path()).unwrap());
            }
        }
        out
    }
}

/// Commit 2: preview never writes a single byte anywhere under `~/.config/continuo/`,
/// confirmation matches preview (even with encrypted `Kept::Apart` entries), re-syncing does
/// zero writes, editing one landing leaves the other landing's file untouched, and rolling back
/// restores the earlier ledger cleanly.
#[test]
fn commit2_preview_is_pure_sync_is_idempotent_and_rollback_works() {
    let lab = Lab::new();

    // 1. Preview of local.plan and local.takeover_preview must not write a single byte.
    let before_plan = snapshot(lab.paths().config_dir());
    let plan = lab.ok("local.plan", json!({"target": "claude-code"}));
    assert_eq!(snapshot(lab.paths().config_dir()), before_plan);

    let before_takeover = snapshot(lab.paths().config_dir());
    let takeover_preview = lab.ok("local.takeover_preview", json!({}));
    assert_eq!(snapshot(lab.paths().config_dir()), before_takeover);
    assert_eq!(takeover_preview["ready"], true, "{takeover_preview}");

    // 2. Apply claude-code using the exact binding from preview, then apply claude-work.
    let apply_claude = lab.ok(
        "local.apply",
        json!({"target": "claude-code", "plan": plan["binding"]}),
    );
    assert!(apply_claude["receipt"].is_string());
    let plan_work = lab.ok("local.plan", json!({"target": "claude-work"}));
    let _apply_work = lab.ok(
        "local.apply",
        json!({"target": "claude-work", "plan": plan_work["binding"]}),
    );

    // Verify effective.json stores landing digests (format 2), not inline bodies.
    let raw_ledger = fs::read_to_string(effective::ledger_path(lab.paths())).unwrap();
    assert!(!raw_ledger.contains("Claude rules v1."));
    assert!(!raw_ledger.contains("Work rules v1."));
    let disk: Value = serde_json::from_str(&raw_ledger).unwrap();
    assert_eq!(disk["format"], effective::FORMAT);

    // 3. Re-sync with no changes produces zero writes.
    lab.ok("sync.run", json!({}));
    let writer = Writer::new(lab.paths());
    let receipts_before = writer.receipts().unwrap().len();
    let ledger_before = fs::read(effective::ledger_path(lab.paths())).unwrap();
    let texts_before = lab.text_files();
    lab.ok("sync.run", json!({}));
    assert_eq!(writer.receipts().unwrap().len(), receipts_before);
    assert_eq!(
        fs::read(effective::ledger_path(lab.paths())).unwrap(),
        ledger_before
    );
    assert_eq!(lab.text_files(), texts_before);

    // 4. Editing a note used ONLY by claude-code leaves claude-work's landing file untouched.
    let loaded_before = Ledger::load(lab.paths(), &writer).unwrap().ledger;
    let ids_before = loaded_before.landing_text_ids();
    let work_file = ids_before["claude-work"].path(lab.paths());
    let work_mtime = fs::metadata(&work_file).unwrap().modified().unwrap();

    lab.update_note("claude-note", "---\ntitle: Claude\n---\nClaude rules v2.\n");
    lab.ok("sync.run", json!({}));
    let loaded_after = Ledger::load(lab.paths(), &writer).unwrap().ledger;
    let ids_after = loaded_after.landing_text_ids();
    assert_ne!(ids_after["claude-code"], ids_before["claude-code"]);
    assert_eq!(ids_after["claude-work"], ids_before["claude-work"]);
    assert_eq!(
        fs::metadata(&work_file).unwrap().modified().unwrap(),
        work_mtime
    );

    // 5. Encrypted entry (`Kept::Apart`): preview writes zero bytes, and confirmation matches!
    lab.ok("device.setup", json!({"backend": "file"}));
    lab.ok("recovery.create", json!({}));
    lab.ok("sync.run", json!({}));
    lab.ok(
        "library.encrypt",
        json!({"kind": "note", "id": "claude-note"}),
    );
    lab.push_encrypted_note(
        "claude-note",
        "---\ntitle: Claude\n---\nSecret Claude rules v3.\n",
    );
    lab.ok("sync.run", json!({}));

    let enc_ids = Ledger::load(lab.paths(), &writer)
        .unwrap()
        .ledger
        .landing_text_ids();
    assert!(enc_ids["claude-code"].is_apart());
    assert!(!enc_ids["claude-work"].is_apart());

    // Preview of local.plan with encrypted note writes zero bytes; apply with that binding works.
    let before_enc_plan = snapshot(lab.paths().config_dir());
    let enc_plan = lab.ok("local.plan", json!({"target": "claude-code"}));
    assert_eq!(snapshot(lab.paths().config_dir()), before_enc_plan);
    lab.ok(
        "local.apply",
        json!({"target": "claude-code", "plan": enc_plan["binding"]}),
    );

    // Edit claude-work (plain) and apply v2, test direct rollback, then apply v3 and advance
    // claude-code (encrypted) so rolling back v3 exercises `rebased_ledger` alongside `Apart`.
    lab.commit_note_only("work-note", "---\ntitle: Work\n---\nWork rules v2.\n");
    let plan_v2 = lab.ok("local.plan", json!({"target": "claude-work"}));
    let applied_v2 = lab.ok(
        "local.apply",
        json!({"target": "claude-work", "plan": plan_v2["binding"]}),
    );
    let receipt_v2 = applied_v2["receipt"].as_str().unwrap().to_owned();
    assert!(fs::read_to_string(lab.home.join(".claude-work/CLAUDE.md"))
        .unwrap()
        .contains("Work rules v2."));

    // Direct (non-rebased) rollback preview writes zero bytes and rollback restores v1.
    let before_direct_rb = snapshot(lab.paths().config_dir());
    let direct_rb_preview = lab.ok("local.rollback_preview", json!({"receipt": receipt_v2}));
    assert_eq!(snapshot(lab.paths().config_dir()), before_direct_rb);
    lab.ok(
        "local.rollback",
        json!({"receipt": receipt_v2, "plan": direct_rb_preview["binding"]}),
    );
    assert!(fs::read_to_string(lab.home.join(".claude-work/CLAUDE.md"))
        .unwrap()
        .contains("Work rules v1."));

    // Re-apply v2, then v3, then sync claude-code (encrypted) so rolling back v3 must rebase.
    let _reapplied_v2 = lab.ok("local.apply", json!({"target": "claude-work"}));
    assert!(fs::read_to_string(lab.home.join(".claude-work/CLAUDE.md"))
        .unwrap()
        .contains("Work rules v2."));

    lab.commit_note_only("work-note", "---\ntitle: Work\n---\nWork rules v3.\n");
    let applied_v3 = lab.ok("local.apply", json!({"target": "claude-work"}));
    let receipt_v3 = applied_v3["receipt"].as_str().unwrap().to_owned();
    assert!(fs::read_to_string(lab.home.join(".claude-work/CLAUDE.md"))
        .unwrap()
        .contains("Work rules v3."));

    // Advance the ledger on claude-code so rolling back receipt_v3 must rebase the ledger!
    lab.push_encrypted_note(
        "claude-note",
        "---\ntitle: Claude\n---\nSecret Claude rules v4.\n",
    );
    lab.ok("sync.run", json!({}));

    // Rollback preview must not change a single byte under config_dir, and rollback with that
    // exact binding must succeed even though claude-code uses `Kept::Apart`!
    let before_rb_preview = snapshot(lab.paths().config_dir());
    let rb_preview = lab.ok("local.rollback_preview", json!({"receipt": receipt_v3}));
    assert_eq!(snapshot(lab.paths().config_dir()), before_rb_preview);
    lab.ok(
        "local.rollback",
        json!({"receipt": receipt_v3, "plan": rb_preview["binding"]}),
    );
    assert!(fs::read_to_string(lab.home.join(".claude-work/CLAUDE.md"))
        .unwrap()
        .contains("Work rules v2."));
}

// --- Direct Engine + Writer fault-injection tests for Commit 2 ---

struct EngineHooks<'a> {
    home: &'a Path,
    staging: &'a Staging,
    fault_step: &'a str,
    tripped: AtomicBool,
}

impl Hooks for EngineHooks<'_> {
    fn landings(&self, commit: &str) -> Result<Vec<(Instance, ResolvedTarget)>> {
        let bytes = self.staging.show(commit, "notes/rules.md")?.unwrap();
        let text = String::from_utf8(bytes).unwrap();
        let body = text.split("---\n").last().unwrap().to_owned();
        let root = self.home.join(".claude");
        let inst = Instance {
            agent: "claude-code".into(),
            home: root.clone(),
            native_profile: None,
            version: Some("2.1.143".into()),
            read_only: false,
            skills_home: None,
            skills_with: Vec::new(),
        };
        let target = ResolvedTarget {
            layout: "default".into(),
            id: "claude-code".into(),
            agent: "claude-code".into(),
            home: root,
            native_profile: None,
            persona: None,
            install: SkillInstall::Symlink,
            always: vec![ResolvedNote {
                id: "rules".into(),
                layer: Layer::Common,
                title: "Rules".into(),
                body,
                sha256: sha256_hex(text.as_bytes()),
            }],
            on_demand: vec![],
            manual: vec![],
            skills: vec![],
            mcp: vec![],
            extension: Default::default(),
        };
        Ok(vec![(inst, target)])
    }

    fn granted(&self, _: &TxLock, _: &str, _: &str, _: &str) -> Result<bool> {
        Ok(true)
    }

    fn standing(&self, _: &Ledger, _: &str, _: &Instance) -> Standing {
        Standing::Open
    }

    fn fault(&self, step: &str) -> bool {
        step == self.fault_step && !self.tripped.swap(true, Ordering::SeqCst)
    }
}

/// Commit 2: interrupting while writing texts (`text`, `sync`), after texts before transaction
/// (`after_texts`), and inside writer/switch transactions (`node/rename`, `checkout`) all leave
/// data intact and recover cleanly.
#[test]
fn commit2_interruption_at_every_step_recovers_cleanly() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap().join("home");
    fs::create_dir_all(home.join(".claude")).unwrap();
    let paths = LocalPaths::for_home(&home);
    let worktree = home.join("library");
    let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
    let staging = Staging::new(&paths, Git::default()).with_guard(guard.clone());
    let lock = TxLock::acquire(&guard, &paths).unwrap();
    staging.init(&lock).unwrap();
    let repo_id = uuid::Uuid::new_v4().to_string();
    let init = Library::init_changeset(&repo_id, "desk").unwrap();
    staging.commit(&lock, &init).unwrap();

    let commit_note = |body: &str| {
        let base = staging.head().unwrap().unwrap();
        let common = Set {
            title: None,
            always: vec!["rules".into()],
            on_demand: vec![],
            manual: vec![],
            skills: vec![],
            mcp: vec![],
            only: Default::default(),
        }
        .canonical_toml()
        .unwrap();
        let change = |path: &str, text: String| {
            let before = staging.show(&base, path).unwrap().map(|content| {
                RepoBlob {
                    content,
                    executable: false,
                }
                .entry()
            });
            RepoFileChange {
                path: path.into(),
                before,
                after: Some(RepoBlob::text(text)),
            }
        };
        let changes = RepoChangeset {
            message: format!("edit: {body}"),
            parent: Some(base.clone()),
            changes: vec![
                change("sets/common.toml", common),
                change(
                    "notes/rules.md",
                    format!("---\ntitle: Rules\n---\n{body}\n"),
                ),
            ],
        };
        staging.commit(&lock, &changes).unwrap()
    };

    let host = AdapterHost::new(home.clone());
    let writer = Writer::new(&paths);

    // Baseline round (v0): first landing is a LayoutChange, so accept it once; subsequent plain
    // edits auto-apply.
    let c0 = commit_note("Version 0.");
    let hooks0 = EngineHooks {
        home: &home,
        staging: &staging,
        fault_step: "",
        tripped: AtomicBool::new(false),
    };
    let engine = Engine {
        lock: &lock,
        staging: &staging,
        writer: &writer,
        host: &host,
        worktree: &worktree,
        mode: AutoApply::Text,
        hooks: &hooks0,
        now: NOW,
    };
    let r0 = engine.round(&c0, Some(NOW)).unwrap();
    if !r0.held.is_empty() {
        let keys: Vec<_> = r0.held.iter().map(|h| h.key.clone()).collect();
        let prep = engine.prepare_decide(&keys).unwrap();
        let proof = engine.authorize(&cli(), &prep).unwrap();
        engine.commit(prep, proof.as_ref()).unwrap();
    }
    assert!(fs::read_to_string(home.join(".claude/CLAUDE.md"))
        .unwrap()
        .contains("Version 0."));

    // 1. Interrupt during text write (`text`, `sync`) and after text write before tx (`after_texts`).
    for (idx, step) in ["text", "sync", "apply_record", "apply_sync", "after_texts"]
        .into_iter()
        .enumerate()
    {
        let ledger_before = fs::read(effective::ledger_path(&paths)).unwrap();
        let native_before = fs::read(home.join(".claude/CLAUDE.md")).unwrap();
        let c = commit_note(&format!("Version before-tx-{idx}."));
        let hooks = EngineHooks {
            home: &home,
            staging: &staging,
            fault_step: step,
            tripped: AtomicBool::new(false),
        };
        let eng = Engine {
            hooks: &hooks,
            now: NOW + (idx as u64 + 1) * 10,
            ..engine
        };
        assert!(eng.round(&c, Some(NOW)).is_err(), "step {step} should fail");
        assert_eq!(
            fs::read(effective::ledger_path(&paths)).unwrap(),
            ledger_before,
            "step {step} must not touch ledger"
        );
        assert_eq!(
            fs::read(home.join(".claude/CLAUDE.md")).unwrap(),
            native_before,
            "step {step} must not touch native"
        );
        assert!(writer.settled().is_ok());

        eng.round(&c, Some(NOW)).unwrap();
        assert!(fs::read_to_string(home.join(".claude/CLAUDE.md"))
            .unwrap()
            .contains(&format!("Version before-tx-{idx}.")));
    }

    // 2. Interrupt inside writer transaction after writing CLAUDE.md, before renaming effective.json
    // (2nd node fsync fails -> half-written tx -> recovery rolls back CLAUDE.md, then round finishes).
    static FSYNCS: AtomicUsize = AtomicUsize::new(0);
    let c_tx = commit_note("Version mid-writer.");
    let before_tx_claude = fs::read_to_string(home.join(".claude/CLAUDE.md")).unwrap();
    FSYNCS.store(0, Ordering::SeqCst);
    let faulty_writer = Writer::new(&paths).with_fault(|phase, step| {
        phase == "node" && step == "fsync" && FSYNCS.fetch_add(1, Ordering::SeqCst) == 1
    });
    let eng_writer_fault = Engine {
        writer: &faulty_writer,
        now: NOW + 100,
        ..engine
    };
    assert!(eng_writer_fault.round(&c_tx, Some(NOW)).is_err());
    // Recovery rolls back the half-written CLAUDE.md before the next round applies cleanly.
    let recovered = engine.recover().unwrap();
    assert_eq!(recovered, Some(SwitchOutcome::RolledBack));
    assert_eq!(
        fs::read_to_string(home.join(".claude/CLAUDE.md")).unwrap(),
        before_tx_claude
    );
    engine.round(&c_tx, Some(NOW)).unwrap();
    assert!(fs::read_to_string(home.join(".claude/CLAUDE.md"))
        .unwrap()
        .contains("Version mid-writer."));

    // 3. Interrupt right before checkout -> recovery completes forward!
    let c_co = commit_note("Version mid-checkout.");
    let hooks_co = EngineHooks {
        home: &home,
        staging: &staging,
        fault_step: "checkout",
        tripped: AtomicBool::new(false),
    };
    let eng_co = Engine {
        hooks: &hooks_co,
        now: NOW + 200,
        ..engine
    };
    assert!(eng_co.round(&c_co, Some(NOW)).is_err());
    let recovered = engine.recover().unwrap();
    assert_eq!(recovered, Some(SwitchOutcome::Completed));
    assert!(fs::read_to_string(home.join(".claude/CLAUDE.md"))
        .unwrap()
        .contains("Version mid-checkout."));
    assert_eq!(
        Ledger::load(&paths, &writer).unwrap().ledger.checkout,
        Some(c_co)
    );
}

mod stored;

#[test]
fn receipt_index_is_rebuilt_and_never_overrules_originals() {
    let lab = Lab::with_extra(5);
    lab.ok("local.apply", json!({"target":"claude-code"}));
    let paths = lab.paths();
    let writer = Writer::new(paths);
    let cache = writer.dir().join("directory.json");
    let status = || lab.ok("local.status", json!({}));
    let expected = status();
    assert_eq!(expected["targets"].as_array().unwrap().len(), 7);
    for count in [1000, 3650] {
        let before = writer.receipts().unwrap().len();
        stored::applies(paths, &lab.home, count - before);
        let start = std::time::Instant::now();
        assert_eq!(status(), expected);
        let incremental = start.elapsed();
        let start = std::time::Instant::now();
        assert_eq!(status(), expected);
        let warm = start.elapsed();
        fs::remove_file(&cache).unwrap();
        let start = std::time::Instant::now();
        assert_eq!(status(), expected);
        eprintln!("{count} receipts, seven landings: warm {warm:?}, incremental {incremental:?}, rebuild {:?}",start.elapsed());
    }
    fs::write(&cache, b"damaged").unwrap();
    assert_eq!(status(), expected);
    let mut files: Vec<_> = fs::read_dir(writer.dir())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("receipt-"))
        .map(|e| e.path())
        .collect();
    files.sort();
    let first = &files[0];
    let bytes = fs::read(first).unwrap();
    fs::write(first, b"damaged").unwrap();
    assert!(lab.svc.call(&cli(), "local.status", json!({})).is_err());
    fs::write(first, bytes).unwrap();
    assert_eq!(status(), expected);
    fs::remove_file(files.last().unwrap()).unwrap();
    assert_eq!(status(), expected);
}

#[test]
fn listing_needs_no_apply_files_and_an_undo_opens_only_its_own() {
    let lab = Lab::new();
    lab.ok("local.apply", json!({"target":"claude-code"}));
    for n in 2..=3 {
        lab.update_note(
            "claude-note",
            &format!("---\ntitle: Claude\n---\nNew version {n}.\n"),
        );
        lab.ok("sync.run", json!({}));
    }
    let paths = lab.paths();
    let list = || lab.ok("sync.held", json!({}))["records"].clone();
    let rows = list();
    let file = |n: usize| {
        paths
            .state()
            .join("applies")
            .join(format!("{}.json", rows[n]["id"].as_str().unwrap()))
    };
    let latest = fs::read(file(0)).unwrap();
    assert!(!String::from_utf8_lossy(&latest).contains("New version"));
    assert!(!fs::read_to_string(effective::ledger_path(paths))
        .unwrap()
        .contains("New version"));
    fs::remove_file(file(1)).unwrap();
    fs::write(file(0), b"damaged").unwrap();
    assert_eq!(list(), rows);
    let history = lab.ok("local.receipts", json!({}));
    assert!(
        history["receipts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["record"] == rows[0]["id"]
                && r["unavailable"]
                    .as_str()
                    .is_some_and(|reason| reason.contains("损坏"))),
        "{history}"
    );
    let undo = |n: usize| {
        lab.svc
            .call(&cli(), "sync.undo_apply", json!({"record":rows[n]["id"]}))
    };
    assert!(undo(0).unwrap_err().message.contains("损坏"));
    assert!(undo(1).unwrap_err().message.contains("丢失"));
    fs::write(file(0), &latest).unwrap();
    undo(0).unwrap();
    assert_eq!(fs::read(file(0)).unwrap(), latest);
    assert_eq!(list()[1]["undo"], list()[0]["id"]);
    assert!(undo(0).is_err());
}

fn landing_file(lab: &Lab, id: &str) -> PathBuf {
    let ledger: Value =
        serde_json::from_slice(&fs::read(effective::ledger_path(lab.paths())).unwrap()).unwrap();
    texts::dir(lab.paths()).join(ledger["landings"][id].as_str().unwrap())
}
fn note_file(lab: &Lab, id: &str) -> PathBuf {
    let landing: Value = serde_json::from_slice(&fs::read(landing_file(lab, id)).unwrap()).unwrap();
    let note = landing["target"]["always"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == "claude-note")
        .unwrap();
    texts::dir(lab.paths()).join(note["body"].as_str().unwrap())
}

#[test]
fn missing_and_changed_notes_return_from_the_approved_commit_but_an_untrusted_ledger_stops() {
    let lab = Lab::new();
    for id in ["claude-code", "claude-work"] {
        lab.ok("local.apply", json!({"target":id}));
    }
    let body = note_file(&lab, "claude-code");
    let approved = fs::read(&body).unwrap();
    let before = fs::read(lab.home.join(".claude/CLAUDE.md")).unwrap();
    fs::remove_file(&body).unwrap();
    lab.ok("sync.run", json!({}));
    assert_eq!(fs::read(&body).unwrap(), approved);
    fs::write(&body, b"tampered").unwrap();
    lab.ok("sync.run", json!({}));
    assert_eq!(fs::read(&body).unwrap(), approved);
    assert_eq!(
        fs::read(lab.home.join(".claude/CLAUDE.md")).unwrap(),
        before
    );
    assert!(lab.ok("local.status", json!({}))["unavailable"]
        .as_array()
        .unwrap()
        .is_empty());
    fs::remove_file(lab.paths().writer_state().join("directory.json")).unwrap();
    fs::write(effective::ledger_path(lab.paths()), b"broken").unwrap();
    let original = snapshot(lab.paths().config_dir());
    assert!(lab.svc.call(&cli(), "local.status", json!({})).is_err());
    assert_eq!(snapshot(lab.paths().config_dir()), original);
    assert!(lab
        .svc
        .call(&cli(), "local.apply", json!({"target":"claude-work"}))
        .is_err());
    assert_eq!(snapshot(lab.paths().config_dir()), original);
}

#[test]
fn encrypted_undo_expires_and_only_the_current_version_survives() {
    encrypted_expiry(false);
}

#[test]
fn damaged_retention_an_encrypted_landing_keeps_only_its_live_private_copy() {
    encrypted_expiry(true);
}

fn encrypted_expiry(damaged: bool) {
    let lab = Lab::new();
    lab.ok("local.apply", json!({"target":"claude-code"}));
    lab.ok("sync.run", json!({}));
    lab.ok("device.setup", json!({"backend": "file"}));
    lab.ok("recovery.create", json!({}));
    lab.ok("sync.run", json!({}));
    lab.ok(
        "library.encrypt",
        json!({"kind":"note", "id":"claude-note"}),
    );
    let paths = lab.paths();
    let marker = "hidden-before-search-bytes";
    for body in [marker, "current-version-search-bytes"] {
        lab.push_encrypted_note(
            "claude-note",
            &format!("---\ntitle: Claude\n---\n{body}.\n"),
        );
        lab.ok("sync.run", json!({}));
        assert!(fs::read_to_string(lab.home.join(".claude/CLAUDE.md"))
            .unwrap()
            .contains(body));
    }
    let writer = Writer::new(paths);
    let mut current = Ledger::load(paths, &writer).unwrap();
    let row = current.ledger.records.last().unwrap();
    assert!(row.confidential);
    let id = row.id.clone();
    let file = paths.state().join("applies").join(format!("{id}.json"));
    stored::age(paths, 29);
    lab.ok("sync.run", json!({}));
    let files = stored::containing(paths, marker);
    assert!(!files.is_empty());
    for f in files {
        assert_eq!(f.parent(), Some(texts::dir(paths).as_path()));
        assert!(
            f.file_name().unwrap().to_str().unwrap().contains('.'),
            "{f:?}"
        );
    }
    assert!(file.exists());
    // Advance both clocks, including the apply dates inside the authenticated ledger.
    {
        let guard = PathGuard::new(lab.home.clone(), LegacyDirs::new(&lab.home, None)).unwrap();
        let lock = TxLock::acquire(&guard, paths).unwrap();
        for row in &mut current.ledger.records {
            row.at = 1;
        }
        let change = current.ledger.change(&lock, &current.node).unwrap();
        writer
            .apply(
                &lock,
                &continuo_core::v2::contract::Changeset {
                    changes: vec![change],
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let kept = note_file(&lab, "claude-code");
    if damaged {
        fs::remove_file(landing_file(&lab, "claude-code")).unwrap();
    }
    stored::age(paths, 30);
    lab.ok("sync.run", json!({}));
    let e = lab
        .svc
        .call(&cli(), "sync.undo_apply", json!({"record":id}))
        .unwrap_err();
    assert!(e.message.contains("已到期"), "{e}");
    assert!(!file.exists());
    assert_eq!(stored::containing(paths, marker), Default::default());
    assert!(!stored::containing(paths, "current-version-search-bytes").is_empty());
    assert!(kept.is_file());
    if damaged {
        let warning = lab.ok("sync.status", json!({}))["cleanup"].to_string();
        for word in ["claude-code", "敏感内容", "重新写入"] {
            assert!(warning.contains(word), "{warning}");
        }
        lab.ok("local.apply", json!({"target":"claude-code"}));
        stored::age(paths, 31);
        lab.ok("sync.run", json!({}));
        assert!(!kept.exists());
        assert!(!lab.ok("sync.status", json!({}))["cleanup"]
            .to_string()
            .contains("敏感内容"));
        assert!(fs::read_to_string(note_file(&lab, "claude-code"))
            .unwrap()
            .contains("current-version-search-bytes"));
    }
}

#[test]
fn a_stranded_text_is_discarded_only_after_receipts_are_readable() {
    let lab = Lab::new();
    lab.ok("local.apply", json!({"target":"claude-code"}));
    let paths = lab.paths();
    let guard = PathGuard::new(lab.home.clone(), LegacyDirs::new(&lab.home, None)).unwrap();
    let file = {
        let lock = TxLock::acquire(&guard, paths).unwrap();
        texts::put(&lock, &[(b"never published", texts::Kept::Apart)]).unwrap()[0].path(paths)
    };
    fs::File::open(&file)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();
    let mut receipts = fs::read_dir(paths.writer_state())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("receipt-"))
        .map(|e| e.path())
        .collect::<Vec<_>>();
    receipts.sort();
    let receipt = &receipts[0];
    let original = fs::read(receipt).unwrap();
    fs::write(receipt, b"incomplete").unwrap();
    let _ = lab.svc.call(&cli(), "sync.run", json!({}));
    assert!(file.exists());
    fs::write(receipt, original).unwrap();
    lab.ok("sync.run", json!({}));
    assert!(!file.exists());
}

impl Lab {
    /// Saved the way a person does.
    fn save(&self, kind: &str, id: &str, path: Option<&str>, text: &str) {
        let old = self
            .svc
            .call(&cli(), "library.read", json!({"kind": kind, "id": id}));
        let mut edit = json!({"kind": kind, "id": id, "content": text});
        if let Ok(old) = old {
            edit["expected"] = old["version"].clone();
        }
        if let Some(path) = path {
            edit["path"] = json!(path);
            edit["executable"] = json!(path.ends_with(".sh"));
        }
        self.ok("library.write", edit);
    }
    fn command(&self) -> PathBuf {
        let native = fs::read_to_string(self.home.join(".claude.json")).unwrap();
        let native: Value = serde_json::from_str(&native).unwrap();
        PathBuf::from(native["mcpServers"]["fold"]["command"].as_str().unwrap())
    }
}

const SKILL: &str = "---\nname: fold\ndescription: Folds paper along a line.\n---\n\nFold once.\n";
const RUN: &str = "#!/bin/sh\necho fold\n";
const FOLD: &str = "transport = \"stdio\"\ncommand = \"${skill_dir:fold}/run.sh\"\n";

#[test]
fn damage_keeps_the_files_a_paused_agent_starts() {
    for damage in ["none", "gone", "changed"] {
        let lab = Lab::new();
        lab.save("skill", "fold", None, SKILL);
        lab.save("skill", "fold", Some("run.sh"), RUN);
        lab.save("mcp", "fold", None, FOLD);
        lab.save(
            "set",
            "claude-only",
            None,
            "always = [\"claude-note\"]\nskills = [\"fold\"]\nmcp = [\"fold\"]\n",
        );
        lab.ok("sync.run", json!({}));
        for id in ["claude-code", "claude-work"] {
            lab.ok("local.apply", json!({"target": id}));
        }
        let script = lab.command();
        assert!(script.exists());
        let landing = landing_file(&lab, "claude-code");
        match damage {
            "gone" => fs::remove_file(&landing).unwrap(),
            "changed" => fs::write(&landing, "x").unwrap(),
            _ => {}
        }
        lab.update_note("work-note", "---\ntitle: Work\n---\nOther words.\n");
        lab.ok("sync.run", json!({}));
        assert_eq!(lab.command(), script);
        assert_eq!(fs::read_to_string(&script).unwrap(), RUN);
        assert!(fs::read_to_string(lab.home.join(".claude-work/CLAUDE.md"))
            .unwrap()
            .contains("Other words."));
        if damage != "none" {
            assert!(lab.ok("local.status", json!({}))["unavailable"]
                .to_string()
                .contains("claude-code"));
        }
    }
}

fn applied_pair() -> Lab {
    let lab = Lab::new();
    for id in ["claude-code", "claude-work"] {
        lab.ok("local.apply", json!({"target": id}));
    }
    lab.ok("sync.run", json!({}));
    lab
}

#[test]
fn damage_an_old_note_or_file_can_be_written_again() {
    let lab = applied_pair();
    let native = lab.home.join(".claude/CLAUDE.md");
    let old = fs::read(&native).unwrap();
    let body = note_file(&lab, "claude-code");
    let copy = texts::dir(lab.paths()).join(sha256_hex(&old));
    assert!(copy.exists() && body.exists());
    lab.update_note("claude-note", "---\ntitle: Claude\n---\nClaude rules v2.\n");
    lab.ok("sync.run", json!({}));
    fs::write(&body, "x").unwrap();
    fs::write(&copy, "y").unwrap();
    lab.update_note("claude-note", "---\ntitle: Claude\n---\nClaude rules v1.\n");
    lab.update_note("work-note", "---\ntitle: Work\n---\nWork rules v2.\n");
    lab.ok("sync.run", json!({}));
    assert_eq!(fs::read(&native).unwrap(), old);
    assert_eq!(fs::read(&copy).unwrap(), old);
    assert!(fs::read_to_string(&body)
        .unwrap()
        .contains("Claude rules v1."));
    assert!(fs::read_to_string(lab.home.join(".claude-work/CLAUDE.md"))
        .unwrap()
        .contains("Work rules v2."));
    assert!(!lab.paths().writer_state().join("journal.json").exists());
    lab.ok("sync.run", json!({}));
    lab.ok("local.status", json!({}));
}

#[test]
fn damage_current_copies_are_repaired_from_the_verified_files() {
    let lab = applied_pair();
    let native = lab.home.join(".claude/CLAUDE.md");
    let copies = [native.clone(), effective::ledger_path(lab.paths())].map(|file| {
        let bytes = fs::read(file).unwrap();
        let copy = texts::dir(lab.paths()).join(sha256_hex(&bytes));
        assert!(copy.exists());
        fs::write(&copy, "x").unwrap();
        (copy, bytes)
    });
    lab.update_note("claude-note", "---\ntitle: Claude\n---\nClaude rules v2.\n");
    lab.update_note("work-note", "---\ntitle: Work\n---\nWork rules v2.\n");
    lab.ok("sync.run", json!({}));
    for (copy, bytes) in copies {
        assert_eq!(fs::read(copy).unwrap(), bytes);
    }
    assert!(fs::read_to_string(native)
        .unwrap()
        .contains("Claude rules v2."));
    assert!(fs::read_to_string(lab.home.join(".claude-work/CLAUDE.md"))
        .unwrap()
        .contains("Work rules v2."));
    assert!(lab.ok("local.status", json!({}))["unavailable"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn damage_without_verified_bytes_pauses_only_the_affected_landing() {
    let lab = applied_pair();
    let path = lab.home.join(".claude/CLAUDE.md");
    let words = fs::read_to_string(&path).unwrap();
    let copy = texts::dir(lab.paths()).join(sha256_hex(words.as_bytes()));
    fs::write(&copy, "damaged").unwrap();
    let mine = words.replace("Claude rules v1.", "My edit.");
    assert_ne!(mine, words);
    fs::write(&path, &mine).unwrap();
    lab.update_note("work-note", "---\ntitle: Work\n---\nWork rules v2.\n");
    lab.ok("sync.run", json!({}));
    let status = lab.ok("local.status", json!({}));
    assert_eq!(status["unavailable"].as_array().unwrap().len(), 1);
    assert_eq!(status["unavailable"][0]["target"], "claude-code");
    assert_eq!(
        status["unavailable"][0]["error"]["details"]["reapply"],
        true
    );
    assert!(status["unavailable"][0]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("CLAUDE.md"));
    assert!(fs::read_to_string(lab.home.join(".claude-work/CLAUDE.md"))
        .unwrap()
        .contains("Work rules v2."));
    assert_eq!(fs::read_to_string(&path).unwrap(), mine);
    assert_eq!(fs::read_to_string(&copy).unwrap(), "damaged");
    confirmed_repair(&lab, &path, "Claude rules v1.");
}

struct DeclineRepair(Arc<AtomicBool>);
impl LocalConfirmer for DeclineRepair {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        assert_eq!(request.method, "local.apply");
        assert_eq!(request.assurance, Assurance::Owner);
        let summary = request.summary.join(" ");
        assert!(
            summary.contains("备份") && summary.contains("CLAUDE.md"),
            "{summary}"
        );
        self.0.store(true, Ordering::SeqCst);
        Decision::Decline
    }
}

fn confirmed_repair(lab: &Lab, native: &Path, expected: &str) {
    let before = fs::read(native).unwrap();
    let plan = lab.ok("local.plan", json!({"target": "claude-code"}));
    assert!(plan["effects"].to_string().contains("takeover"));
    let params = json!({"target":"claude-code", "plan":plan["binding"]});
    for caller in [Caller::cli_batch(Policy::FULL), Caller::mcp(Policy::FULL)] {
        let err = lab
            .svc
            .call(&caller, "local.apply", params.clone())
            .unwrap_err();
        assert_eq!(err.code, "needs_local_confirmation");
    }
    let asked = Arc::new(AtomicBool::new(false));
    let caller = Caller::cli_interactive(Policy::FULL, Box::new(DeclineRepair(asked.clone())));
    assert!(lab
        .svc
        .call(&caller, "local.apply", params.clone())
        .is_err());
    assert!(asked.load(Ordering::SeqCst));
    assert_eq!(fs::read(native).unwrap(), before);
    assert_eq!(
        lab.ok("local.status", json!({}))["unavailable"][0]["target"],
        "claude-code"
    );
    let applied = lab.ok("local.apply", params);
    let receipt = applied["receipt"].as_str().unwrap();
    let backup = Writer::new(lab.paths()).backed_up(receipt, native).unwrap();
    assert!(
        matches!(backup, Some(continuo_core::v2::contract::NodeState::File { content, .. }) if content == before)
    );
    assert!(fs::read_to_string(native).unwrap().contains(expected));
    lab.ok("sync.run", json!({}));
    assert!(lab.ok("local.status", json!({}))["unavailable"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        lab.ok("local.apply", json!({"target":"claude-code"}))["writes"],
        0
    );
}

#[test]
fn damage_a_paused_landing_allows_other_rollbacks_then_recovers_with_confirmation() {
    for missing in [true, false] {
        let lab = if missing {
            applied_pair()
        } else {
            // A later write for the damaged target requires rebasing the healthy inverse.
            let lab = Lab::new();
            for id in ["claude-work", "claude-code"] {
                lab.ok("local.apply", json!({"target":id}));
            }
            lab.ok("sync.run", json!({}));
            lab
        };
        let native = lab.home.join(".claude/CLAUDE.md");
        let landing = landing_file(&lab, "claude-code");
        if missing {
            fs::remove_file(&landing).unwrap();
        } else {
            fs::write(&landing, "x").unwrap();
        }
        lab.ok("sync.run", json!({}));
        let preview = lab.ok("local.rollback_preview", json!({"target":"claude-work"}));
        lab.ok(
            "local.rollback",
            json!({"target":"claude-work", "plan":preview["binding"]}),
        );
        assert!(!lab.home.join(".claude-work/CLAUDE.md").exists());
        assert!(fs::read_to_string(&native)
            .unwrap()
            .contains("Claude rules v1."));
        assert_eq!(
            lab.ok("local.status", json!({}))["unavailable"][0]["target"],
            "claude-code"
        );
        lab.update_note("claude-note", "---\ntitle: Claude\n---\nClaude rules v2.\n");
        lab.ok("sync.run", json!({}));
        assert!(fs::read_to_string(&native)
            .unwrap()
            .contains("Claude rules v1."));
        confirmed_repair(&lab, &native, "Claude rules v2.");
        lab.update_note("claude-note", "---\ntitle: Claude\n---\nClaude rules v3.\n");
        lab.ok("sync.run", json!({}));
        assert!(fs::read_to_string(native)
            .unwrap()
            .contains("Claude rules v3."));
    }
}

#[test]
fn damage_rebuilding_only_the_record_still_requires_the_owner() {
    let lab = applied_pair();
    let path = landing_file(&lab, "claude-code");
    let original = fs::read(&path).unwrap();
    fs::write(&path, b"broken").unwrap();
    let before = snapshot(lab.paths().config_dir());
    let plan = lab.ok("local.plan", json!({"target":"claude-code"}));
    let params = json!({"target":"claude-code","plan":plan["binding"]});
    let batch = Caller::cli_batch(Policy::FULL);
    let e = lab
        .svc
        .call(&batch, "local.apply", params.clone())
        .unwrap_err();
    assert_eq!(e.code, "needs_local_confirmation");
    assert_eq!(snapshot(lab.paths().config_dir()), before);
    assert_eq!(lab.ok("local.apply", params)["writes"], 0);
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(lab.ok("local.status", json!({}))["unavailable"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn damaged_retention_reclaim_opens_the_entire_original_file() {
    let lab = Lab::new();
    lab.ok("local.apply", json!({"target": "claude-code"}));
    let file = lab.home.join(".claude/CLAUDE.md");
    let text = fs::read_to_string(&file).unwrap();
    let mine = text.replace("Claude rules v1.", "Words only I have.");
    assert_ne!(mine, text);
    fs::write(&file, &mine).unwrap();
    let done = lab.ok(
        "local.reclaim",
        json!({"target": "claude-code", "path": "~/.claude/CLAUDE.md", "action": "restore"}),
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
    let shown = done["backup"].as_str().unwrap();
    let path = lab.home.join(shown.strip_prefix("~/").unwrap_or(shown));
    assert!(path.starts_with(texts::dir(lab.paths())));
    assert_eq!(fs::read_to_string(path).unwrap(), mine);
}

mod damaged_history {
    use super::*;

    struct Tell(Arc<std::sync::Mutex<Vec<String>>>);
    impl LocalConfirmer for Tell {
        fn confirm(&self, r: &ConfirmationRequest) -> Decision {
            let mut all = self.0.lock().unwrap();
            all.push(format!(
                "{:?} {} {:?} {:?} {}",
                r.assurance,
                r.method,
                r.summary,
                r.details,
                json!(r.effects)
            ));
            approve(r)
        }
    }

    fn asked(lab: &Lab, method: &str, params: Value) -> (Result<Value>, Vec<String>) {
        let all = Arc::new(std::sync::Mutex::new(Vec::new()));
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(Tell(all.clone())));
        let done = lab.svc.call(&caller, method, params);
        let all = all.lock().unwrap().clone();
        (done, all)
    }

    fn healthy(lab: &Lab) -> bool {
        lab.ok("local.status", json!({}))["unavailable"]
            .as_array()
            .unwrap()
            .is_empty()
    }

    #[test]
    fn an_unneeded_damaged_manifest_expires_on_its_own_schedule() {
        let lab = applied_pair();
        let path = lab.home.join(".claude/CLAUDE.md");
        let write = |n| {
            lab.commit_note_only(
                "claude-note",
                &format!("---\ntitle: Claude\n---\nClaude rules v{n}.\n"),
            );
            lab.ok("local.apply", json!({"target":"claude-code"}))
        };
        let second = write(2);
        let writer = Writer::new(lab.paths());
        let receipt = writer
            .receipt(second["receipt"].as_str().unwrap())
            .unwrap()
            .unwrap();
        let entry = receipt.entries.iter().find(|e| e.path == path).unwrap();
        let manifest = entry.backup.as_ref().unwrap();
        let file = writer.dir().join(manifest);
        fs::write(&file, b"{").unwrap();
        let rows = lab.ok("local.receipts", json!({}));
        assert!(
            rows["receipts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["id"] == receipt.id
                    && r["unavailable"]
                        .as_str()
                        .is_some_and(|reason| reason.contains("CLAUDE.md"))),
            "{rows}"
        );
        write(3);
        stored::age(lab.paths(), 31);
        lab.ok("sync.run", json!({}));
        assert!(file.is_file());
        assert!(lab.ok("sync.status", json!({}))["cleanup"]
            .as_str()
            .unwrap()
            .contains(manifest));
        stored::applies(lab.paths(), &lab.home, 60);
        stored::age(lab.paths(), 400);
        lab.ok("sync.run", json!({}));
        assert!(!file.exists());
        assert!(lab.ok("sync.status", json!({}))["cleanup"].is_null());
    }

    #[test]
    fn cleanup_errors_reach_status_and_recover() {
        let lab = applied_pair();
        let applies = lab.paths().state().join("applies");
        let saved = lab.paths().state().join("parked");
        if applies.exists() {
            fs::rename(&applies, &saved).unwrap();
        }
        fs::write(&applies, "not a directory").unwrap();
        stored::age(lab.paths(), 31);
        lab.ok("local.apply", json!({"target":"claude-work"}));
        let warning = lab.ok("sync.status", json!({}))["cleanup"].to_string();
        assert!(
            warning.contains("清理未完成") && warning.contains("敏感"),
            "{warning}"
        );
        fs::remove_file(&applies).unwrap();
        if saved.exists() {
            fs::rename(&saved, &applies).unwrap();
        }
        lab.ok("sync.run", json!({}));
        assert!(lab.ok("sync.status", json!({}))["cleanup"].is_null());
    }

    /// The title of a note from before it was encrypted, with and without another file lost.
    fn title(damaged: bool) {
        let lab = Lab::new();
        let before = "Lantern-title-before";
        lab.update_note(
            "claude-note",
            &format!(
                "---\ntitle: {before}\ndescription: {before} in words\n---\nClaude rules v1.\n"
            ),
        );
        lab.ok("local.apply", json!({"target":"claude-code"}));
        lab.ok("local.apply", json!({"target":"claude-work"}));
        lab.ok("sync.run", json!({}));
        lab.ok("device.setup", json!({"backend": "file"}));
        lab.ok("recovery.create", json!({}));
        lab.ok("sync.run", json!({}));
        lab.ok(
            "library.encrypt",
            json!({"kind":"note", "id":"claude-note"}),
        );
        lab.push_encrypted_note("claude-note", "---\ntitle: Other\n---\nOther words.\n");
        lab.ok("sync.run", json!({}));
        let paths = lab.paths();
        assert!(!stored::containing(paths, before).is_empty());
        if damaged {
            fs::remove_file(landing_file(&lab, "claude-work")).unwrap();
        }
        a_month_later(&lab);
        assert!(stored::containing(paths, before).is_empty());
    }
    #[test]
    fn title_nothing_damaged() {
        title(false);
    }
    #[test]
    fn title_another_landing_damaged() {
        title(true);
    }

    /// While one landing is paused, what the others read, what a person can do, and the way out.
    #[test]
    fn paused_others_and_the_way_out() {
        let lab = Lab::new();
        lab.save("skill", "fold", None, SKILL);
        lab.save(
            "set",
            "claude-only",
            None,
            "always = [\"claude-note\"]\nskills = [\"fold\"]\n",
        );
        lab.save(
            "set",
            "work-only",
            None,
            "always = [\"work-note\"]\nskills = [\"fold\"]\n",
        );
        lab.ok("sync.run", json!({}));
        for id in ["claude-code", "claude-work"] {
            lab.ok("local.apply", json!({"target": id}));
        }
        lab.ok("sync.run", json!({}));
        let skill = |home: &str| {
            let dir = lab.home.join(home).join("skills/fold");
            (
                fs::read_link(&dir).ok(),
                fs::read_to_string(dir.join("SKILL.md")).unwrap(),
            )
        };
        fs::write(landing_file(&lab, "claude-code"), "x").unwrap();
        lab.save(
            "skill",
            "fold",
            None,
            &SKILL.replace("Fold once.", "Fold twice."),
        );
        lab.ok("sync.run", json!({}));
        lab.update_note("work-note", "---\ntitle: Work\n---\nWork rules v2.\n");
        lab.ok("sync.run", json!({}));
        assert!(!healthy(&lab));
        assert!(!skill(".claude").1.contains("Fold twice."));
        let (_, text) = skill(".claude-work");
        assert!(fs::read_to_string(lab.home.join(".claude-work/CLAUDE.md"))
            .unwrap()
            .contains("Work rules v2."));
        assert!(
            text.contains("Fold twice."),
            "the other landing has the new skill"
        );
        // Things a person does meanwhile.
        for (what, params) in [
            ("local.plan", json!({"target": "claude-work"})),
            ("local.apply", json!({"target": "claude-work"})),
            ("library.list", json!({})),
            ("sync.held", json!({})),
            ("local.receipts", json!({})),
        ] {
            lab.ok(what, params);
        }
        lab.save(
            "note",
            "fresh",
            None,
            "---\ntitle: Fresh\n---\nFresh words.\n",
        );
        let (done, said) = asked(&lab, "local.apply", json!({"target": "claude-code"}));
        assert!(said.join(" ").contains("Owner"));
        done.unwrap();
        lab.ok("sync.run", json!({}));
        assert!(healthy(&lab));
        let sync = lab.ok("sync.status", json!({}));
        assert_eq!(sync["head"], sync["checkout"]);
        assert!(skill(".claude").1.contains("Fold twice."));
    }

    fn layout(lab: &Lab, edit: impl Fn(&str) -> String) {
        let now = lab.ok("library.read", json!({"kind": "layout", "id": "default"}));
        let text = now["content"].as_str().map(str::to_owned);
        let text = text.unwrap_or_else(|| {
            fs::read_to_string(lab.home.join("library/layouts/default.toml")).unwrap()
        });
        let next = edit(&text);
        assert_ne!(next, text);
        lab.ok(
            "library.write",
            json!({"kind": "layout", "id": "default", "content": next, "expected": now["version"]}),
        );
    }

    /// The layout gives the landing up while the reference cannot be read.
    /// Exercise both reviewers' examples, with and without the agent directory.
    fn abandoned(missing: bool, gone: bool) {
        let lab = applied_pair();
        let bad = landing_file(&lab, "claude-code");
        let home = lab.home.join(".claude");
        let original = snapshot(&home);
        if missing {
            fs::remove_file(bad).unwrap();
        } else {
            fs::write(bad, b"bad").unwrap();
        }
        if gone {
            fs::remove_dir_all(&home).unwrap();
        }
        lab.ok("sync.run", json!({}));
        let args = json!({"target":"claude-code","action":"abandon"});
        assert!(lab.svc.call(&cli(), "local.apply", args.clone()).is_err());
        assert_eq!(
            lab.ok("local.status", json!({}))["unavailable"][0]["error"]["details"]["reapply"],
            true
        );
        if gone {
            lab.save("skill", "fold", None, SKILL);
            lab.save(
                "set",
                "work-only",
                None,
                "always = [\"work-note\"]\nskills = [\"fold\"]\n",
            );
            lab.ok("sync.run", json!({}));
            for h in lab.ok("sync.held", json!({}))["held"].as_array().unwrap() {
                if h["item"].as_str().unwrap().contains("claude-work") {
                    lab.ok("sync.decide", json!({"item":h["item"],"decision":"accept"}));
                }
            }
            assert!(lab.home.join(".claude-work/skills/fold/SKILL.md").is_file());
        }
        layout(&lab, |text| {
            let at = text.find("[[targets]]").unwrap();
            let next = at + 1 + text[at + 1..].find("[[targets]]").unwrap();
            format!("{}{}", &text[..at], &text[next..])
        });
        lab.ok("sync.run", json!({}));
        lab.update_note("work-note", "---\ntitle: Work\n---\nWork rules v2.\n");
        lab.ok("sync.run", json!({}));
        assert!(fs::read_to_string(lab.home.join(".claude-work/CLAUDE.md"))
            .unwrap()
            .contains("v2"));
        let status = lab.ok("local.status", json!({}));
        let error = &status["unavailable"][0]["error"];
        assert_eq!(error["details"]["abandon"], true, "{error}");
        assert!(error["details"]["reapply"].is_null());
        assert!(error["message"].as_str().unwrap().contains("放弃"));
        let preview = lab.ok("local.plan", args.clone());
        let params = json!({"target":"claude-code","action":"abandon","plan":preview["binding"]});
        let before = snapshot(lab.paths().config_dir());
        for caller in [Caller::mcp(Policy::FULL), Caller::cli_batch(Policy::FULL)] {
            let err = lab
                .svc
                .call(&caller, "local.apply", params.clone())
                .unwrap_err();
            assert_eq!(err.code, "needs_local_confirmation");
        }
        assert_eq!(snapshot(lab.paths().config_dir()), before);
        let (done, said) = asked(&lab, "local.apply", params);
        let said = said.join(" ");
        for word in ["Owner", "不再", "允许使用的密钥", "原样保留", "claude-code"] {
            assert!(said.contains(word), "{said}");
        }
        assert_eq!(done.unwrap()["writes"], 0);
        let owned = Writer::new(lab.paths()).ownership().unwrap();
        assert!(!owned
            .values()
            .flatten()
            .flat_map(|f| &f.readers)
            .any(|r| r == "claude-code"));
        lab.ok("sync.run", json!({}));
        assert!(healthy(&lab));
        let status = lab.ok("sync.status", json!({}));
        assert_eq!(status["head"], status["checkout"]);
        if gone {
            assert!(!home.exists());
        } else {
            assert_eq!(snapshot(&home), original);
        }
    }

    #[test]
    fn abandoned_after_damage() {
        abandoned(false, false);
    }
    #[test]
    fn abandoned_after_loss() {
        abandoned(true, false);
    }
    #[test]
    fn abandoned_after_uninstall() {
        abandoned(true, true);
    }
    #[test]
    fn abandoned_after_damage_and_uninstall() {
        abandoned(false, true);
    }

    /// What the person did not want, and what waits, when the landing is rebuilt.
    fn rebuilt_with(decision: Option<&str>) {
        let lab = applied_pair();
        let risky = "---\ntitle: Claude\n---\nClaude rules v2.\n\n@~/private/notes.md\n";
        lab.update_note("claude-note", risky);
        lab.ok("sync.run", json!({}));
        let held = lab.ok("sync.held", json!({}));
        let item = held["held"][0]["item"].clone();
        assert!(!item.is_null());
        if let Some(decision) = decision {
            lab.ok("sync.decide", json!({"item": item, "decision": decision}));
        }
        let file = lab.home.join(".claude/CLAUDE.md");
        assert!(!fs::read_to_string(&file).unwrap().contains("@~/private"));
        fs::write(landing_file(&lab, "claude-code"), "x").unwrap();
        lab.ok("sync.run", json!({}));
        assert!(!fs::read_to_string(&file).unwrap().contains("@~/private"));
        assert!(!healthy(&lab));
        let plan = lab.ok("local.plan", json!({"target": "claude-code"}));
        let (done, said) = asked(&lab, "local.apply", json!({"target": "claude-code"}));
        assert_eq!(plan["tier"], "confirm");
        done.unwrap();
        assert!(fs::read_to_string(&file).unwrap().contains("@~/private"));
        assert!(healthy(&lab));
        let said = said.join("\n");
        assert!(said.contains("private/notes.md"), "named in the question");
        assert!(
            decision.is_none() || said.contains("不要"),
            "what was declined is named"
        );
    }
    #[test]
    fn rebuilt_with_something_waiting() {
        rebuilt_with(None);
    }
    #[test]
    fn rebuilt_with_something_declined() {
        rebuilt_with(Some("revoke"));
    }

    /// The list of what can be rolled back, with one stored landing lost: the one in use now,
    /// or an older one while everything in use is whole.
    fn listed(old: bool) {
        let lab = applied_pair();
        let before = landing_file(&lab, "claude-code");
        lab.commit_note_only("claude-note", "---\ntitle: Claude\n---\nClaude rules v2.\n");
        lab.ok("local.apply", json!({"target": "claude-code"}));
        lab.ok("sync.run", json!({}));
        let now = landing_file(&lab, "claude-code");
        assert_ne!(before, now);
        let rows = |bad: bool| {
            for target in [None, Some("claude-code"), Some("claude-work")] {
                let params = target.map_or(json!({}), |t| json!({"target": t}));
                let result = lab.ok("local.receipts", params);
                let entries = result["receipts"].as_array().unwrap();
                if target != Some("claude-code") {
                    assert!(
                        entries
                            .iter()
                            .any(|r| r["targets"] == json!(["claude-work"])
                                && r["unavailable"].is_null()),
                        "{result}"
                    );
                }
                if target == Some("claude-work") || !bad {
                    assert!(
                        entries.iter().all(|r| r["unavailable"].is_null()),
                        "{result}"
                    );
                } else {
                    assert!(
                        entries.iter().any(|r| r["unavailable"]
                            .as_str()
                            .is_some_and(|why| why.contains("claude-code"))),
                        "{result}"
                    );
                }
            }
        };
        rows(false);
        fs::remove_file(if old { &before } else { &now }).unwrap();
        lab.ok("sync.run", json!({}));
        assert_eq!(healthy(&lab), old);
        rows(true);
        let preview = lab.ok("local.rollback_preview", json!({"target":"claude-work"}));
        lab.ok(
            "local.rollback",
            json!({"target":"claude-work","plan":preview["binding"]}),
        );
        assert!(!lab.home.join(".claude-work/CLAUDE.md").exists());
        lab.update_note("claude-note", "---\ntitle: Claude\n---\nClaude rules v3.\n");
        lab.ok("local.apply", json!({"target":"claude-code"}));
        assert!(healthy(&lab));
        lab.ok("local.receipts", json!({}));
    }
    #[test]
    fn listed_with_the_present_landing_lost() {
        listed(false);
    }
    #[test]
    fn listed_with_an_old_landing_lost() {
        listed(true);
    }

    /// What a person had written goes with the rebuild: where they are told to find it.
    fn rebuilt_over(news: bool, lost: bool) {
        let lab = applied_pair();
        let file = lab.home.join(".claude/CLAUDE.md");
        let words = if lost {
            "Claude rules v1.\nMy own words."
        } else {
            "Words only I have."
        };
        let mine = fs::read_to_string(&file)
            .unwrap()
            .replace("Claude rules v1.", words);
        fs::write(&file, &mine).unwrap();
        let record = landing_file(&lab, "claude-code");
        if lost {
            fs::remove_file(&record).unwrap();
        } else {
            fs::write(&record, b"bad").unwrap();
        }
        lab.ok("sync.run", json!({}));
        if news {
            lab.update_note("claude-note", "---\ntitle: Claude\n---\nClaude rules v2.\n");
            lab.ok("sync.run", json!({}));
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), mine);
        let (done, said) = asked(&lab, "local.apply", json!({"target":"claude-code"}));
        let done = done.unwrap();
        let backup = done["backups"]["~/.claude/CLAUDE.md"].as_str().unwrap();
        let said = said.join(" ");
        assert!(
            said.contains("文件里有不是 Continuo 写的内容，会被换掉") && said.contains(backup),
            "{said}"
        );
        let path = lab.home.join(backup.strip_prefix("~/").unwrap());
        assert!(path.starts_with(texts::dir(lab.paths())));
        assert_eq!(fs::read_to_string(path).unwrap(), mine);
        if lost {
            lab.ok("sync.run", json!({}));
        }
        assert!(!fs::read_to_string(&file).unwrap().contains(words));
        let receipt = &done["receipt"];
        let rows = lab.ok("local.receipts", json!({}));
        assert!(
            rows["receipts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["id"] == *receipt && r["unavailable"].is_null()),
            "{rows}"
        );
        let preview = lab.ok("local.rollback_preview", json!({"receipt":receipt}));
        lab.ok(
            "local.rollback",
            json!({"receipt":receipt,"plan":preview["binding"]}),
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), mine);
        assert!(healthy(&lab));
        lab.ok("local.receipts", json!({}));
        lab.ok("sync.run", json!({}));
        assert_eq!(fs::read_to_string(&file).unwrap(), mine);
    }
    #[test]
    fn rebuilt_over_a_hand_edit() {
        rebuilt_over(false, false);
    }
    #[test]
    fn rebuilt_over_a_hand_edit_with_news() {
        rebuilt_over(true, false);
    }
    #[test]
    fn rebuilt_over_a_hand_edit_with_lost_record() {
        rebuilt_over(false, true);
    }
    #[test]
    fn rebuilt_over_a_hand_edit_with_lost_record_and_news() {
        rebuilt_over(true, true);
    }

    #[test]
    fn rebuilt_confidential_backup_is_the_one_shown_and_expires() {
        let lab = applied_pair();
        keys(&lab);
        lab.ok("library.encrypt", json!({"kind":"note","id":"claude-note"}));
        lab.push_encrypted_note(
            "claude-note",
            "---\ntitle: Claude\n---\nPrivate original.\n",
        );
        lab.ok("sync.run", json!({}));
        let file = lab.home.join(".claude/CLAUDE.md");
        let mine = fs::read_to_string(&file)
            .unwrap()
            .replace("Private original.", "Private edit.");
        assert!(mine.contains("Private edit."));
        fs::write(&file, &mine).unwrap();
        fs::remove_file(landing_file(&lab, "claude-code")).unwrap();
        let (done, said) = asked(&lab, "local.apply", json!({"target":"claude-code"}));
        let done = done.unwrap();
        let backup = done["backups"]["~/.claude/CLAUDE.md"].as_str().unwrap();
        assert!(said.join(" ").contains(backup));
        assert!(!said.join(" ").contains("Private edit."));
        assert!(!done.to_string().contains("Private edit."));
        let path = lab.home.join(backup.strip_prefix("~/").unwrap());
        assert!(path.file_name().unwrap().len() > 64);
        assert_eq!(fs::read_to_string(&path).unwrap(), mine);
        a_month_later(&lab);
        assert!(!path.exists());
    }

    /// Both clocks go on by a month, and rounds clear what is due.
    fn a_month_later(lab: &Lab) {
        let paths = lab.paths();
        let writer = Writer::new(paths);
        let mut current = Ledger::load(paths, &writer).unwrap();
        {
            let guard = PathGuard::new(lab.home.clone(), LegacyDirs::new(&lab.home, None)).unwrap();
            let lock = TxLock::acquire(&guard, paths).unwrap();
            for row in &mut current.ledger.records {
                row.at = 1;
            }
            let change = current.ledger.change(&lock, &current.node).unwrap();
            let changes = continuo_core::v2::contract::Changeset {
                changes: vec![change],
                ..Default::default()
            };
            writer.apply(&lock, &changes).unwrap();
        }
        stored::age(paths, 31);
        lab.ok("sync.run", json!({}));
        lab.ok("sync.run", json!({}));
    }

    fn keys(lab: &Lab) {
        lab.ok("device.setup", json!({"backend": "file"}));
        lab.ok("recovery.create", json!({}));
        lab.ok("sync.run", json!({}));
    }

    fn left(lab: &Lab, words: &str, damaged: bool) {
        let left = stored::containing(lab.paths(), words);
        assert_eq!(left, Default::default(), "damaged {damaged}");
    }

    fn accept_all(lab: &Lab) {
        for _ in 0..9 {
            let held = lab.ok("sync.held", json!({}))["held"].clone();
            let Some(first) = held.as_array().unwrap().first() else {
                return;
            };
            lab.ok(
                "sync.decide",
                json!({"item": first["item"], "decision": "accept"}),
            );
        }
        panic!("still something waits");
    }

    /// A skill from before it was encrypted, given up since.
    fn skill_from_before(damaged: bool) {
        let words = "Lantern-skill-before";
        let lab = Lab::new();
        lab.save("skill", "fold", None, &SKILL.replace("Fold once.", words));
        lab.save(
            "set",
            "claude-only",
            None,
            "always = [\"claude-note\"]\nskills = [\"fold\"]\n",
        );
        lab.ok("sync.run", json!({}));
        for id in ["claude-code", "claude-work"] {
            lab.ok("local.apply", json!({"target": id}));
        }
        lab.ok("sync.run", json!({}));
        keys(&lab);
        lab.ok("library.encrypt", json!({"kind": "skill", "id": "fold"}));
        lab.ok("sync.run", json!({}));
        accept_all(&lab);
        lab.save("set", "claude-only", None, "always = [\"claude-note\"]\n");
        lab.ok("sync.run", json!({}));
        accept_all(&lab);
        lab.ok("sync.run", json!({}));
        assert!(!lab.home.join(".claude/skills/fold").exists());
        if damaged {
            fs::remove_file(landing_file(&lab, "claude-work")).unwrap();
        }
        a_month_later(&lab);
        left(&lab, words, damaged);
    }
    #[test]
    fn skill_from_before_nothing_damaged() {
        skill_from_before(false);
    }
    #[test]
    fn skill_from_before_another_landing_damaged() {
        skill_from_before(true);
    }

    /// What an encrypted note asked for while it waited.
    fn asked_for(damaged: bool) {
        let words = "lantern-asked-for";
        let lab = applied_pair();
        keys(&lab);
        lab.ok(
            "library.encrypt",
            json!({"kind": "note", "id": "claude-note"}),
        );
        lab.push_encrypted_note(
            "claude-note",
            &format!("---\ntitle: Claude\n---\nRules.\n\n@~/{words}/notes.md\n"),
        );
        lab.ok("sync.run", json!({}));
        assert!(!lab.ok("sync.held", json!({}))["held"]
            .as_array()
            .unwrap()
            .is_empty());
        lab.push_encrypted_note("claude-note", "---\ntitle: Claude\n---\nPlain rules.\n");
        lab.ok("sync.run", json!({}));
        accept_all(&lab);
        lab.ok("sync.run", json!({}));
        if damaged {
            fs::remove_file(landing_file(&lab, "claude-work")).unwrap();
        }
        a_month_later(&lab);
        left(&lab, words, damaged);
    }
    #[test]
    fn asked_for_nothing_damaged() {
        asked_for(false);
    }
    #[test]
    fn asked_for_another_landing_damaged() {
        asked_for(true);
    }

    #[test]
    fn widened_permissions_are_repaired_without_multiplying_copies() {
        use std::os::unix::fs::PermissionsExt;
        let lab = applied_pair();
        lab.update_note("claude-note", "---\ntitle: Claude\n---\nClaude rules v2.\n");
        lab.ok("sync.run", json!({}));
        let dir = texts::dir(lab.paths());
        for f in fs::read_dir(&dir).unwrap() {
            let path = f.unwrap().path();
            if path.is_file() {
                fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
            }
        }
        let damaged = || {
            fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .filter(|f| f.file_name().to_string_lossy().starts_with(".damaged-"))
                .count()
        };
        lab.ok("sync.run", json!({}));
        for id in ["claude-code", "claude-work"] {
            lab.ok("local.apply", json!({"target":id}));
        }
        lab.ok("sync.run", json!({}));
        assert!(healthy(&lab));
        assert!(damaged() > 0);
        let mut count = 0;
        for v in 3..6 {
            lab.update_note(
                "claude-note",
                &format!("---\ntitle: Claude\n---\nClaude rules v{v}.\n"),
            );
            lab.ok("sync.run", json!({}));
            assert!(fs::read_to_string(lab.home.join(".claude/CLAUDE.md"))
                .unwrap()
                .contains(&format!("v{v}")));
            if v == 3 {
                count = damaged();
            }
            assert_eq!(count, damaged());
        }
    }

    #[test]
    fn rebuilding_an_undone_entry_says_it_will_follow_the_library() {
        let lab = applied_pair();
        lab.update_note("claude-note", "---\ntitle: Claude\n---\nClaude rules v2.\n");
        lab.ok("sync.run", json!({}));
        let rows = lab.ok("sync.held", json!({}));
        lab.ok(
            "sync.undo_apply",
            json!({"record":rows["records"][0]["id"]}),
        );
        fs::remove_file(landing_file(&lab, "claude-code")).unwrap();
        lab.ok("sync.run", json!({}));
        let text = || fs::read_to_string(lab.home.join(".claude/CLAUDE.md")).unwrap();
        assert!(text().contains("v1."));
        let (done, said) = asked(&lab, "local.apply", json!({"target":"claude-code"}));
        done.unwrap();
        assert!(said.join(" ").contains("撤回"));
        assert!(text().contains("v2."));
        assert_eq!(lab.ok("sync.held", json!({}))["pins"], json!([]));
    }

    #[test]
    fn an_edited_skill_copy_keeps_the_persons_extra_file() {
        let lab = Lab::new();
        let full = lab.ok("library.read", json!({"kind": "layout", "id": "default"}))["content"]
            .as_str()
            .unwrap()
            .to_owned();
        lab.save(
            "layout",
            "default",
            None,
            &full.replace(
                "set = \"claude-only\"\n",
                "set = \"claude-only\"\ninstall = \"copy\"\n",
            ),
        );
        lab.save("skill", "fold", None, SKILL);
        lab.save("skill", "fold", Some("run.sh"), RUN);
        lab.save(
            "set",
            "claude-only",
            None,
            "always = [\"claude-note\"]\nskills = [\"fold\"]\n",
        );
        lab.ok("sync.run", json!({}));
        for id in ["claude-code", "claude-work"] {
            lab.ok("local.apply", json!({"target": id}));
        }
        let file = lab.home.join(".claude/skills/fold/SKILL.md");
        assert!(!lab.home.join(".claude/skills/fold").is_symlink());
        fs::write(&file, format!("{SKILL}Mine too.\n")).unwrap();
        fs::write(lab.home.join(".claude/skills/fold/mine.txt"), "mine").unwrap();
        fs::remove_file(landing_file(&lab, "claude-code")).unwrap();
        lab.ok("sync.run", json!({}));
        lab.ok("local.apply", json!({"target":"claude-code"}));
        assert_eq!(fs::read_to_string(file).unwrap(), SKILL);
        assert_eq!(
            fs::read_to_string(lab.home.join(".claude/skills/fold/mine.txt")).unwrap(),
            "mine"
        );
        assert!(healthy(&lab));
    }
    #[test]
    fn an_edited_connection_and_one_waiting() {
        let lab = Lab::new();
        lab.save(
            "mcp",
            "paper",
            None,
            "transport = \"stdio\"\ncommand = \"/opt/bin/paper\"\nargs = [\"one\"]\n",
        );
        lab.save(
            "set",
            "claude-only",
            None,
            "always = [\"claude-note\"]\nmcp = [\"paper\"]\n",
        );
        lab.ok("sync.run", json!({}));
        for id in ["claude-code", "claude-work"] {
            lab.ok("local.apply", json!({"target": id}));
        }
        lab.save(
            "mcp",
            "paper",
            None,
            "transport = \"stdio\"\ncommand = \"/opt/bin/other\"\nargs = [\"two\"]\n",
        );
        lab.ok("sync.run", json!({}));
        let p = lab.home.join(".claude.json");
        let mine = fs::read_to_string(&p)
            .unwrap()
            .replace("\"one\"", "\"my-arg\"");
        assert!(mine.contains("my-arg"));
        fs::write(&p, &mine).unwrap();
        fs::remove_file(landing_file(&lab, "claude-code")).unwrap();
        lab.ok("sync.run", json!({}));
        let (done, said) = asked(&lab, "local.apply", json!({"target":"claude-code"}));
        let result = done.unwrap();
        let said = said.join(" ");
        for word in ["/opt/bin/other", "two", "会被换掉"] {
            assert!(said.contains(word), "{said}");
        }
        let backup = result["backups"]["~/.claude.json"].as_str().unwrap();
        assert_eq!(
            fs::read_to_string(lab.home.join(backup.strip_prefix("~/").unwrap())).unwrap(),
            mine
        );
        assert!(fs::read_to_string(&p).unwrap().contains("/opt/bin/other"));
        assert!(healthy(&lab));
    }

    fn two_codex() -> Lab {
        let lab = Lab::new();
        write_file(
            &lab.home,
            ".local/lib/node_modules/@openai/codex/package.json",
            r#"{"name":"@openai/codex","version":"0.177.4"}"#,
        );
        for d in [".codex", ".codex-b"] {
            write_file(&lab.home, &format!("{d}/config.toml"), "");
        }
        let full = lab.ok("library.read", json!({"kind": "layout", "id": "default"}))["content"]
            .as_str()
            .unwrap()
            .to_owned();
        lab.save("skill", "fold", None, SKILL);
        lab.save(
            "set",
            "common",
            None,
            "always = [\"shared\"]\nskills = [\"fold\"]\n",
        );
        lab.save("layout", "default", None, &format!("{full}\n[[targets]]\nid = \"codex\"\nagent = \"codex\"\nhome = \"~/.codex\"\n\n[[targets]]\nid = \"codex-b\"\nagent = \"codex\"\nhome = \"~/.codex-b\"\n"));
        lab.ok("sync.run", json!({}));
        for id in ["codex", "codex-b"] {
            lab.ok("local.apply", json!({"target": id}));
        }
        lab
    }

    #[test]
    fn shared_skill_repairs_require_the_link_or_explicit_unmanagement() {
        for (both, gone, own) in [
            (true, false, false),
            (true, true, false),
            (true, true, true),
            (false, true, false),
        ] {
            let lab = two_codex();
            let link = lab.home.join(".agents/skills/fold");
            let to = fs::read_link(&link).unwrap();
            fs::write(landing_file(&lab, "codex"), "x").unwrap();
            if both {
                fs::write(landing_file(&lab, "codex-b"), "x").unwrap();
            }
            if gone {
                fs::remove_file(&link).unwrap();
                if own {
                    write_file(&lab.home, ".agents/skills/fold/SKILL.md", "mine");
                }
                assert!(lab
                    .svc
                    .call(&cli(), "local.apply", json!({"target":"codex"}))
                    .is_err());
                if both && !own {
                    std::os::unix::fs::symlink(&to, &link).unwrap();
                } else {
                    lab.ok("local.reclaim",json!({"target":"codex","path":"~/.agents/skills/fold","action":"unmanage"}));
                }
            }
            for id in ["codex", "codex-b"] {
                lab.ok("local.apply", json!({"target":id}));
            }
            lab.ok("sync.run", json!({}));
            assert!(healthy(&lab));
            if own {
                assert_eq!(fs::read_to_string(link.join("SKILL.md")).unwrap(), "mine");
            } else if !gone || both {
                assert!(link.is_symlink());
            } else {
                assert!(!link.exists());
            }
        }
    }

    const OWN: &str = "# Mine\n\nMy words above.\n\n\nMy words below.\n";
    const OWN_JSON: &str = "{\n   \"theme\" : \"dark\",\n   \"mcpServers\": { \"own\": {\"command\":\"/bin/own\"} }\n}\n";

    fn ready() -> Lab {
        let lab = Lab::new();
        write_file(&lab.home, ".claude/CLAUDE.md", OWN);
        write_file(&lab.home, ".claude.json", OWN_JSON);
        lab.save("skill", "fold", None, SKILL);
        lab.save("skill", "fold", Some("run.sh"), RUN);
        lab.save("mcp", "fold", None, FOLD);
        lab.save(
            "note",
            "guide",
            None,
            "---\ntitle: Guide\ndescription: when folding\n---\nGuide words.\n",
        );
        lab.save("set", "claude-only", None, "always = [\"claude-note\"]\non_demand = [{note = \"guide\", when = \"when folding\"}]\nskills = [\"fold\"]\nmcp = [\"fold\"]\n");
        lab.ok("sync.run", json!({}));
        lab
    }
    fn native(lab: &Lab) -> BTreeMap<PathBuf, (u32, Vec<u8>)> {
        use std::os::unix::{ffi::OsStrExt, fs::PermissionsExt};
        let mut result = BTreeMap::new();
        for name in snapshot(&lab.home).into_keys().filter(|p| {
            p.components()
                .next()
                .is_some_and(|part| part.as_os_str().to_string_lossy().starts_with(".claude"))
        }) {
            let path = lab.home.join(&name);
            let meta = fs::symlink_metadata(&path).unwrap();
            let bytes = if meta.is_symlink() {
                fs::read_link(&path)
                    .unwrap()
                    .as_os_str()
                    .as_bytes()
                    .to_vec()
            } else {
                fs::read(path).unwrap()
            };
            result.insert(name, (meta.permissions().mode(), bytes));
        }
        result
    }
    fn decide_all(lab: &Lab) {
        for h in lab.ok("sync.held", json!({}))["held"].as_array().unwrap() {
            lab.ok("sync.decide", json!({"item":h["item"],"decision":"accept"}));
        }
    }
    #[test]
    fn abandoned_landing_needs_takeover_before_writing_again() {
        let lab = ready();
        let id = "claude-code";
        for target in [id, "claude-work"] {
            lab.ok("local.apply", json!({"target":target}));
        }
        lab.ok("sync.run", json!({}));
        let file = lab.home.join(".claude/CLAUDE.md");
        let before = fs::read(&file).unwrap();
        fs::remove_file(landing_file(&lab, id)).unwrap();
        lab.ok("sync.run", json!({}));
        let original = fs::read_to_string(lab.home.join("library/layouts/default.toml")).unwrap();
        layout(&lab, |text| {
            let start = text.find("[[targets]]").unwrap();
            let end = start + 1 + text[start + 1..].find("[[targets]]").unwrap();
            format!("{}{}", &text[..start], &text[end..])
        });
        lab.ok("sync.run", json!({}));
        lab.ok("local.apply", json!({"target":id,"action":"abandon"}));
        lab.ok("sync.run", json!({}));
        layout(&lab, |_| original.clone());
        lab.ok("sync.run", json!({}));

        let status = || {
            lab.ok("local.status", json!({}))["targets"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["target"] == id)
                .unwrap()
                .clone()
        };
        assert!(status()["abandoned"]
            .as_str()
            .unwrap()
            .contains("重新交给 Continuo"));
        for method in ["local.plan", "local.apply"] {
            let (done, asked) = asked(&lab, method, json!({"target":id}));
            let e = done.unwrap_err();
            assert_eq!(e.code, "blocked");
            assert_eq!(e.details.unwrap()["reason"], "abandoned");
            assert!(e
                .message
                .contains("已放弃这份配置的记录，重新交给 Continuo"));
            assert!(asked.is_empty());
        }
        let cur = lab.ok("library.read", json!({"kind":"note","id":"claude-note"}));
        let edit = json!({
            "kind": "note", "id": "claude-note", "expected": cur["version"],
            "content": "---\ntitle: Claude\n---\nClaude rules v7.\n",
        });
        let mut look = edit.clone();
        look["action"] = json!("write");
        let impact = lab.ok("library.preview", look);
        let row = impact["targets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["target"] == id)
            .unwrap();
        assert_eq!(row["reasons"], json!([{"reason":"abandoned"}]));
        assert_eq!(row["class"], "pause");
        assert_eq!(row["files"], json!([]));
        let changed = lab.ok("library.write", edit);
        for round in [changed, lab.ok("sync.run", json!({}))] {
            let report = &round["apply"];
            assert!(report["applied"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c["target"] != id));
            assert!(report["unreachable"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["target"] == id
                    && r["reason"].as_str().unwrap().contains("重新交给 Continuo")));
        }
        assert!(lab.ok("sync.status", json!({}))["last_error"]
            .to_string()
            .contains("重新交给 Continuo"));
        assert_eq!(fs::read(&file).unwrap(), before);
        lab.update_note("work-note", "---\ntitle: Work\n---\nWork rules v2.\n");
        assert!(fs::read_to_string(lab.home.join(".claude-work/CLAUDE.md"))
            .unwrap()
            .contains("Work rules v2."));
        let preview = lab.ok("local.takeover_preview", json!({}));
        assert_eq!(preview["ready"], true, "{preview}");
        assert!(!status()["abandoned"].is_null());
        lab.ok("local.takeover", json!({"plan":preview["plan"]}));
        assert!(status()["abandoned"].is_null());
        lab.update_note("claude-note", "---\ntitle: Claude\n---\nClaude rules v8.\n");
        lab.ok("sync.run", json!({}));
        let text = fs::read_to_string(file).unwrap();
        assert!(
            text.contains("Claude rules v8.")
                && text.contains("My words above.")
                && text.contains("My words below.")
        );
        assert_eq!(text.matches("continuo:start").count(), 1);
        assert!(lab.ok("sync.status", json!({}))["last_error"].is_null());
    }

    #[test]
    fn ordinary_rollback_and_undo_restore_original_native_bytes() {
        let lab = ready();
        let first = native(&lab);
        let apply = |id| lab.ok("local.apply", json!({"target":id}))["receipt"].clone();
        let undo = || {
            let rows = lab.ok("sync.held", json!({}));
            lab.ok(
                "sync.undo_apply",
                json!({"record":rows["records"][0]["id"]}),
            );
        };
        let a = apply("claude-code");
        let one = native(&lab);
        lab.ok("local.rollback", json!({"receipt":a}));
        assert_eq!(native(&lab), first);
        let a = apply("claude-code");
        assert_eq!(native(&lab), one);
        let b = apply("claude-work");
        let both = native(&lab);
        lab.save(
            "note",
            "claude-note",
            None,
            "---\ntitle: Claude\n---\nClaude rules v2.\n",
        );
        lab.ok("sync.run", json!({}));
        assert_ne!(native(&lab), both);
        undo();
        assert_eq!(native(&lab), both);
        lab.save("skill", "fold", Some("run.sh"), "#!/bin/sh\necho twice\n");
        lab.ok("sync.run", json!({}));
        decide_all(&lab);
        undo();
        lab.ok("local.rollback", json!({"receipt":b}));
        lab.ok("local.rollback", json!({"receipt":a}));
        assert_eq!(native(&lab), first);
    }
    #[test]
    fn ordinary_takeover_restores_original_native_bytes() {
        let lab = ready();
        let first = native(&lab);
        let plan = lab.ok("local.takeover_preview", json!({}));
        assert_eq!(plan["ready"], true);
        let taken = lab.ok("local.takeover", json!({"plan":plan["plan"]}));
        lab.save(
            "note",
            "work-note",
            None,
            "---\ntitle: Work\n---\nWork rules v2.\n",
        );
        lab.save("skill", "fold", Some("run.sh"), "#!/bin/sh\necho twice\n");
        lab.ok("sync.run", json!({}));
        decide_all(&lab);
        lab.ok("local.takeover_revert", json!({"batch":taken["batch_id"]}));
        assert_eq!(native(&lab), first);
        lab.ok("sync.run", json!({}));
        assert_eq!(native(&lab), first);
    }
}
