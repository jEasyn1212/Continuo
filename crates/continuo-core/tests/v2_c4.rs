//! C4 end to end: two isolated HOMEs, a temporary bare remote, real staging repositories,
//! detached worktrees, the Claude Code adapter and the transactional writer. Everything lives
//! in temporary directories with fictional content.
//!
//! The landing resolver below stands in for D1's library → layout → composition at a commit:
//! it reads `sets/common.toml`, `notes/`, `skills/` and `mcp/` from the staging repository.
use continuo_core::{
    format_v1::{Demand, Set},
    v2::{
        adapter::{first_party, host::AdapterHost},
        contract::{
            authorize, sha256_hex, ApprovedBinding, Caller, Changeset, Code, Confirm, Confirmation,
            ConfirmationBinding, EffectKind, Effects, Instance, Layer, LegacyDirs, LocalPaths,
            PathGuard, Policy, RepoBlob, RepoChangeset, RepoFileChange, ResolvedMcp, ResolvedNote,
            ResolvedOnDemand, ResolvedSkill, ResolvedTarget, SkillFile, SkillInstall, TxLock,
        },
        effective::{held, standing::Standing, Ledger, State},
        effects::{AutoApply, Class, EntryKey, Reason, Slot},
        git::{
            control::Git,
            publish::{Drafts, RecipientReview, Staging},
        },
        library::Library,
        sync::{Engine, Hooks, Report},
        writer::{SwitchOutcome, Writer},
    },
    Result,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};
use tempfile::TempDir;

mod c4_limits;
mod c4_swap;

const RULES: &str = "---\ntitle: Rules\n---\n# Rules\n\nKeep labels short.\n\nUse archival ink.\n";
const SKILL: &str = "---\nname: paper\ndescription: fold a sheet\n---\nFold along the grain.\n";
const SCRIPT: &str = "#!/bin/sh\necho fold\n";
/// A fixed program (absolute path, literal arguments): its loaded code is what it names, so a
/// code change elsewhere in the library does not hold it (a bare name would, review B M5).
const MCP: &str =
    "transport = \"stdio\"\ncommand = \"/opt/paper/bin/fold-mcp\"\nargs = [\"--quiet\"]\n";
const NOW: u64 = 1_800_000_000;

/// Recipient review belongs to C2 and is out of scope here: the fictional list was reviewed.
fn pause(_: &RecipientReview<'_>) -> Result<()> {
    Ok(())
}
/// Fictional recipients from the format-v1 sample repository.
const RECIPIENTS: &str =
    include_str!("../../../fixtures/format-v1/sample-repo/secrets/recipients.toml");
const RECOVERY_TEXT: &str =
    include_str!("../../../fixtures/format-v1/sample-repo/secrets/recovery-key.age");

fn approve(binding: &ConfirmationBinding) -> Confirmation {
    let caller = Caller::app(Policy::FULL, Box::new(approved(binding.digest().unwrap())));
    authorize(Confirm::Always, &caller, binding, &Effects::none(), &[])
        .unwrap()
        .unwrap()
}

fn git(dir: &Path, args: &[&str]) -> String {
    String::from_utf8(Git::default().run(dir, args, None).unwrap())
        .unwrap()
        .trim()
        .into()
}

fn set(always: &[&str], on_demand: &[&str], skills: &[&str], mcp: &[&str]) -> String {
    let own = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    Set {
        title: None,
        always: own(always),
        on_demand: on_demand
            .iter()
            .map(|n| Demand {
                note: n.to_string(),
                when: Some("When folding".into()),
            })
            .collect(),
        manual: Vec::new(),
        skills: own(skills),
        mcp: own(mcp),
        only: Default::default(),
    }
    .canonical_toml()
    .unwrap()
}

/// File content and executable bit.
type Files<'a> = &'a [(&'a str, &'a str, bool)];

struct Device {
    temp: TempDir,
    home: PathBuf,
    paths: LocalPaths,
    active: PathBuf,
    guard: PathGuard,
    s: Staging,
}

impl Device {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        // Physical paths: the planner resolves `/var` to `/private/var` on macOS.
        let home = temp.path().canonicalize().unwrap().join("home");
        fs::create_dir_all(&home).unwrap();
        let paths = LocalPaths::for_home(&home);
        let active = home.join("library");
        let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let s = Staging::new(&paths, Git::default()).with_guard(guard.clone());
        let d = Self {
            temp,
            home,
            paths,
            active,
            guard,
            s,
        };
        d.s.init(&d.lock()).unwrap();
        d
    }

    fn lock(&self) -> TxLock {
        TxLock::acquire(&self.guard, &self.paths).unwrap()
    }

    fn head(&self) -> String {
        self.s.head().unwrap().unwrap()
    }

    fn remote(&self) -> PathBuf {
        self.temp.path().join("remote.git")
    }

    /// Device A: a library with one rule, one skill with a script and one connection.
    fn source(files: Files) -> Self {
        let a = Self::new();
        let id = uuid::Uuid::new_v4().to_string();
        a.s.commit(&a.lock(), &Library::init_changeset(&id, "common").unwrap())
            .unwrap();
        a.edit(files);
        fs::create_dir_all(a.remote()).unwrap();
        git(
            &a.remote(),
            &["init", "--bare", "--template=", "--initial-branch=main"],
        );
        a.s.set_remote(&a.lock(), a.remote().to_str().unwrap())
            .unwrap();
        a.push();
        a
    }

    fn join(remote: &Path) -> Self {
        let b = Self::new();
        let plan =
            b.s.preview_remote(&b.lock(), remote.to_str().unwrap())
                .unwrap();
        b.s.approve_remote(&b.lock(), &plan, &approve(plan.binding()))
            .unwrap();
        let incoming = b.fetch_plan();
        b.integrate(&incoming);
        b.s.finish_join(
            &b.lock(),
            &b.active,
            &incoming,
            &approve(&incoming.join_binding(&b.active).unwrap()),
        )
        .unwrap();
        b
    }

    fn fetch_plan(&self) -> continuo_core::v2::git::publish::Incoming {
        self.fetch_with(&self.lock())
    }

    fn fetch_with(&self, lock: &TxLock) -> continuo_core::v2::git::publish::Incoming {
        self.s.fetch_incoming(lock, &Drafts::new(), &pause).unwrap()
    }

    fn integrate(&self, incoming: &continuo_core::v2::git::publish::Incoming) -> String {
        self.integrate_with(&self.lock(), incoming)
    }

    fn integrate_with(
        &self,
        lock: &TxLock,
        incoming: &continuo_core::v2::git::publish::Incoming,
    ) -> String {
        self.s
            .integrate(
                lock,
                incoming,
                &Drafts::new(),
                &BTreeMap::new(),
                None,
                &pause,
            )
            .unwrap()
    }

    /// Commit `files` on top of `main` and push (device A).
    fn edit(&self, files: Files) -> String {
        let base = self.head();
        let modes = self.s.files(&base).unwrap();
        let changes = RepoChangeset {
            message: "edit: reviewed entries".into(),
            parent: Some(base.clone()),
            changes: files
                .iter()
                .map(|(p, text, exec)| RepoFileChange {
                    path: (*p).into(),
                    before: self.s.show(&base, p).unwrap().map(|content| {
                        RepoBlob {
                            content,
                            executable: modes[*p],
                        }
                        .entry()
                    }),
                    after: (*text != "<remove>").then(|| RepoBlob {
                        content: text.as_bytes().to_vec(),
                        executable: *exec,
                    }),
                })
                .collect(),
        };
        self.s.commit(&self.lock(), &changes).unwrap()
    }

    fn push(&self) {
        self.s
            .push_checked(&self.lock(), &self.head(), None, &pause)
            .unwrap();
    }

    fn publish(&self, files: Files) -> String {
        let c = self.edit(files);
        self.push();
        c
    }

    /// Fetch and integrate under `lock`; returns the integrated `main`.
    fn pull(&self, lock: &TxLock) -> String {
        let incoming = self.fetch_with(lock);
        self.integrate_with(lock, &incoming);
        self.head()
    }

    fn claude(&self) -> PathBuf {
        self.home.join(".claude")
    }

    fn read(&self, path: &Path) -> Option<String> {
        fs::read_to_string(path).ok()
    }

    fn claude_md(&self) -> String {
        self.read(&self.claude().join("CLAUDE.md"))
            .unwrap_or_default()
    }

    fn mcp_json(&self) -> serde_json::Value {
        self.read(&self.home.join(".claude.json"))
            .map(|t| serde_json::from_str(&t).unwrap())
            .unwrap_or(serde_json::Value::Null)
    }

    fn worktree(&self) -> String {
        self.s.worktree_head(&self.active).unwrap().unwrap()
    }
}

/// D1's resolver, reduced to what these tests need.
struct Lib<'a> {
    d: &'a Device,
    /// Extra landings of another (possibly missing) adapter reading the same skills.
    extra: Vec<String>,
    granted: bool,
    fault: RefCell<Option<&'static str>>,
}

impl<'a> Lib<'a> {
    fn new(d: &'a Device) -> Self {
        Self {
            d,
            extra: Vec::new(),
            granted: true,
            fault: RefCell::new(None),
        }
    }

    fn text(&self, commit: &str, path: &str) -> Option<String> {
        self.d
            .s
            .show(commit, path)
            .unwrap()
            .map(|b| String::from_utf8(b).unwrap())
    }

    fn body(text: &str) -> String {
        match text
            .strip_prefix("---\n")
            .and_then(|r| r.find("\n---\n").map(|e| (r, e)))
        {
            Some((r, e)) => r[e + 5..].to_owned(),
            None => text.to_owned(),
        }
    }

    fn skill(&self, commit: &str, id: &str) -> ResolvedSkill {
        let root = format!("skills/{id}");
        let files: Vec<SkillFile> = self
            .d
            .s
            .files(commit)
            .unwrap()
            .into_iter()
            .filter_map(|(p, exec)| {
                let rel = p.strip_prefix(&format!("{root}/"))?.to_owned();
                let bytes = self.d.s.show(commit, &p).unwrap().unwrap();
                Some(SkillFile {
                    path: rel,
                    sha256: sha256_hex(&bytes),
                    executable: exec,
                    len: bytes.len() as u64,
                })
            })
            .collect();
        ResolvedSkill {
            id: id.into(),
            layer: Layer::Common,
            root: root.clone(),
            // Stands for whatever makes a landing install this one skill as a copy.
            install: match self.d.s.show(commit, &format!("notes/{id}-install.md")) {
                Ok(Some(how)) if how == b"copy\n" => SkillInstall::Copy,
                _ => SkillInstall::Symlink,
            },
            sha256: held::skill_digest(&files).unwrap(),
            source: self.d.active.join(&root),
            files,
        }
    }

    fn target(
        &self,
        id: &str,
        agent: &str,
        home: &Path,
        set: &Set,
        commit: &str,
    ) -> ResolvedTarget {
        let always = set
            .always
            .iter()
            .map(|n| {
                let text = self.text(commit, &format!("notes/{n}.md")).unwrap();
                ResolvedNote {
                    id: n.clone(),
                    layer: Layer::Common,
                    title: n.clone(),
                    body: Self::body(&text),
                    sha256: sha256_hex(text.as_bytes()),
                }
            })
            .collect();
        let on_demand = set
            .on_demand
            .iter()
            .map(|d| {
                let text = self.text(commit, &format!("notes/{}.md", d.note)).unwrap();
                ResolvedOnDemand {
                    id: d.note.clone(),
                    layer: Layer::Common,
                    path: self.d.active.join(format!("notes/{}.md", d.note)),
                    paths: Vec::new(),
                    when: d.when.clone().unwrap_or_default(),
                    title: d.note.clone(),
                    body: Self::body(&text),
                    sha256: sha256_hex(text.as_bytes()),
                }
            })
            .collect();
        let mcp = set
            .mcp
            .iter()
            .map(|m| {
                let text = self.text(commit, &format!("mcp/{m}.toml")).unwrap();
                let table: toml::Table = toml::from_str(&text).unwrap();
                let fields = serde_json::to_value(&table).unwrap();
                ResolvedMcp {
                    id: m.clone(),
                    layer: Layer::Common,
                    transport: table["transport"].as_str().unwrap().into(),
                    fields,
                    sha256: sha256_hex(text.as_bytes()),
                }
            })
            .collect();
        ResolvedTarget {
            layout: "desk".into(),
            id: id.into(),
            agent: agent.into(),
            home: home.to_path_buf(),
            native_profile: None,
            persona: None,
            install: SkillInstall::Symlink,
            always,
            on_demand,
            manual: Vec::new(),
            skills: set.skills.iter().map(|s| self.skill(commit, s)).collect(),
            mcp,
            extension: serde_json::Map::new(),
        }
    }
}

impl Hooks for Lib<'_> {
    /// A new landing is listed and decided here, as one that moved is with the service.
    fn standing(&self, _: &Ledger, _: &str, _: &Instance) -> Standing {
        Standing::Open
    }

    fn landings(&self, commit: &str) -> Result<Vec<(Instance, ResolvedTarget)>> {
        let set: Set = toml::from_str(&self.text(commit, "sets/common.toml").unwrap()).unwrap();
        let instance = |agent: &str, home: PathBuf| Instance {
            agent: agent.into(),
            home,
            native_profile: None,
            version: Some("2.1.341".into()),
            read_only: false,
            skills_home: None,
            skills_with: Vec::new(),
        };
        let mut out = vec![(
            instance("claude-code", self.d.claude()),
            self.target("desk", "claude-code", &self.d.claude(), &set, commit),
        )];
        for agent in &self.extra {
            let home = self.d.home.join(format!(".{agent}"));
            let only_skills = Set {
                title: None,
                always: Vec::new(),
                on_demand: Vec::new(),
                manual: Vec::new(),
                skills: set.skills.clone(),
                mcp: Vec::new(),
                only: Default::default(),
            };
            out.push((
                instance(agent, home.clone()),
                self.target(agent, agent, &home, &only_skills, commit),
            ));
        }
        Ok(out)
    }

    fn granted(&self, _: &TxLock, _: &str, _: &str, _: &str) -> Result<bool> {
        Ok(self.granted)
    }

    fn fault(&self, step: &str) -> bool {
        let hit = *self.fault.borrow() == Some(step);
        if hit {
            *self.fault.borrow_mut() = None;
        }
        hit
    }
}

struct Ctx<'a> {
    d: &'a Device,
    lock: TxLock,
    writer: Writer,
    host: AdapterHost,
    lib: Lib<'a>,
    mode: AutoApply,
    now: u64,
}

impl<'a> Ctx<'a> {
    fn new(d: &'a Device) -> Self {
        Self {
            d,
            lock: d.lock(),
            writer: Writer::new(&d.paths),
            host: AdapterHost::new(&d.home),
            lib: Lib::new(d),
            mode: AutoApply::Text,
            now: NOW,
        }
    }

    fn engine(&self) -> Engine<'_> {
        Engine {
            lock: &self.lock,
            staging: &self.d.s,
            writer: &self.writer,
            host: &self.host,
            worktree: &self.d.active,
            mode: self.mode,
            hooks: &self.lib,
            now: self.now,
        }
    }

    /// Fetch, integrate and run one round (what the App timer does).
    fn round(&self) -> Result<Report> {
        let head = self.d.pull(&self.lock);
        self.engine().round(&head, Some(self.now))
    }

    fn accept(&self, keys: &[EntryKey]) -> Report {
        let e = self.engine();
        let prepared = e.prepare_decide(keys).unwrap();
        let caller = Caller::app(Policy::FULL, Box::new(approved(prepared.binding.clone())));
        let proof = e.authorize(&caller, &prepared).unwrap();
        let done = e.commit(prepared, proof.as_ref()).unwrap();
        self.started();
        done
    }

    /// Record what `Lib::standing` says: with the service only an apply starts a landing.
    fn started(&self) {
        let mut loaded = Ledger::load(&self.d.paths, &self.writer).unwrap();
        let ledger = &mut loaded.ledger;
        let written = ledger.landings.iter();
        let written: BTreeMap<_, _> = written
            .map(|(id, l)| (id.clone(), l.instance.clone()))
            .collect();
        if ledger.started.as_ref() == Some(&written) {
            return;
        }
        ledger.started = Some(written);
        let changes = vec![ledger.change(&self.lock, &loaded.node).unwrap()];
        let changes = Changeset {
            changes,
            ..Default::default()
        };
        self.writer.apply(&self.lock, &changes).unwrap();
    }

    fn accept_all(&self) -> Report {
        let keys: Vec<EntryKey> = self
            .engine()
            .held()
            .unwrap()
            .into_iter()
            .map(|h| h.key)
            .collect();
        self.accept(&keys)
    }

    fn undo(&self, record: &str) -> Report {
        let e = self.engine();
        let prepared = e.prepare_undo(record).unwrap();
        assert!(
            prepared.effects.is_empty(),
            "plain text undo needs no confirmation"
        );
        e.commit(prepared, None).unwrap()
    }
}

fn key(slot: Slot, id: &str) -> EntryKey {
    EntryKey::new("desk", slot, id)
}

fn initial() -> Device {
    Device::source(&[
        (
            "sets/common.toml",
            &set(&["rules"], &[], &["paper"], &["fold"]),
            false,
        ),
        ("notes/rules.md", RULES, false),
        ("skills/paper/SKILL.md", SKILL, false),
        ("skills/paper/run.sh", SCRIPT, true),
        ("mcp/fold.toml", MCP, false),
    ])
}

/// B joins and confirms the first landing (a new target always needs a confirmation).
fn joined(a: &Device) -> Device {
    let b = Device::join(&a.remote());
    let ctx = Ctx::new(&b);
    let first = ctx.round().unwrap();
    assert!(first.applied.is_empty());
    assert_eq!(first.held.len(), 3);
    assert!(first
        .held
        .iter()
        .all(|h| h.reasons.contains(&Reason::Layout) && h.class >= Class::Confirm));
    assert!(
        !b.claude().join("CLAUDE.md").exists(),
        "nothing unreviewed is written"
    );
    ctx.accept_all();
    assert!(b.claude_md().contains("Keep labels short."));
    drop(ctx);
    b
}

fn script_via_link(d: &Device) -> String {
    fs::read_to_string(d.claude().join("skills/paper/run.sh")).unwrap()
}

#[test]
fn exit_10_text_auto_applies_scripts_and_commands_freeze_undo_then_ask() {
    let a = initial();
    let b = joined(&a);
    let ctx = Ctx::new(&b);
    let ledger = |ctx: &Ctx| Ledger::load(&b.paths, &ctx.writer).unwrap().ledger;

    // 1. A edits one rule paragraph; B applies it on its next round and can undo it.
    let edited = RULES.replace("Keep labels short.", "Keep labels very short.");
    a.publish(&[("notes/rules.md", &edited, false)]);
    let r = ctx.round().unwrap();
    assert_eq!(r.applied, vec![key(Slot::Always, "rules")]);
    assert!(r.held.is_empty());
    let record = r.record.clone().unwrap();
    assert!(b.claude_md().contains("Keep labels very short."));
    assert_eq!(
        r.disclosure.map(|d| d.len()),
        Some(3),
        "first use explains the limits"
    );
    let status = ctx.engine().status().unwrap();
    assert_eq!(
        status.notices.last().unwrap().record,
        record,
        "notified afterwards"
    );
    // Re-applying the same commit writes nothing.
    let receipts = ctx.writer.receipts().unwrap().len();
    ctx.engine().round(&b.head(), Some(NOW)).unwrap();
    assert_eq!(ctx.writer.receipts().unwrap().len(), receipts);

    let u = ctx.undo(&record);
    assert_eq!(u.applied, vec![key(Slot::Always, "rules")]);
    assert!(b.claude_md().contains("Keep labels short."));
    assert!(!b.claude_md().contains("very short"));
    assert_eq!(
        ledger(&ctx).state(&key(Slot::Always, "rules")),
        State::Reverted
    );
    assert_eq!(b.head(), a.head(), "undo is local: no commit");
    // The same remote version does not come back.
    ctx.round().unwrap();
    assert!(!b.claude_md().contains("very short"));

    // 2. A changes the skill script and the MCP command: B freezes both, writes neither.
    let mcp2 = MCP.replace("fold-mcp", "fold-mcp-v2");
    a.publish(&[
        ("skills/paper/run.sh", "#!/bin/sh\necho fold twice\n", true),
        ("mcp/fold.toml", &mcp2, false),
    ]);
    let before_json = b.mcp_json();
    let r = ctx.round().unwrap();
    assert!(r.applied.is_empty());
    let held: BTreeMap<EntryKey, Vec<Reason>> = r
        .held
        .iter()
        .map(|h| (h.key.clone(), h.reasons.clone()))
        .collect();
    assert!(held[&key(Slot::Skill, "paper")].contains(&Reason::Effect {
        kind: EffectKind::ExecutableContent
    }));
    assert!(held[&key(Slot::Mcp, "fold")].contains(&Reason::Effect {
        kind: EffectKind::McpConnection
    }));
    assert_eq!(b.mcp_json(), before_json, "the connection is not rewritten");
    assert_eq!(
        script_via_link(&b),
        SCRIPT,
        "agents still read the approved script"
    );
    assert_eq!(
        b.worktree(),
        b.head(),
        "readers were redirected, so the worktree moved"
    );
    assert_eq!(
        fs::read_to_string(b.active.join("skills/paper/run.sh")).unwrap(),
        "#!/bin/sh\necho fold twice\n"
    );
    // Background and MCP callers can never confirm.
    let e = ctx.engine();
    let prepared = e
        .prepare_decide(&[key(Slot::Skill, "paper"), key(Slot::Mcp, "fold")])
        .unwrap();
    for caller in [Caller::background(Policy::FULL), Caller::mcp(Policy::FULL)] {
        let err = e.authorize(&caller, &prepared).unwrap_err();
        assert!(Code::NeedsLocalConfirmation.is(&err));
    }
    let err = e.commit(prepared, None).unwrap_err();
    assert!(Code::NeedsLocalConfirmation.is(&err));
    assert_eq!(script_via_link(&b), SCRIPT);
    // Confirmed locally: both take effect.
    let r = ctx.accept(&[key(Slot::Skill, "paper"), key(Slot::Mcp, "fold")]);
    assert_eq!(r.applied.len(), 2);
    assert_eq!(script_via_link(&b), "#!/bin/sh\necho fold twice\n");
    assert_eq!(
        b.mcp_json()["mcpServers"]["fold"]["command"],
        "/opt/paper/bin/fold-mcp-v2"
    );
    assert!(ctx.engine().held().unwrap().is_empty());

    // 3. After the undo, A edits the same rule again: B asks first.
    let again = RULES.replace("Keep labels short.", "Keep labels tiny.");
    a.publish(&[("notes/rules.md", &again, false)]);
    let r = ctx.round().unwrap();
    assert!(r.applied.is_empty());
    let h = &r.held[0];
    assert_eq!(h.key, key(Slot::Always, "rules"));
    assert_eq!(h.class, Class::Ask);
    assert!(h.reasons.contains(&Reason::Pinned));
    assert!(b.claude_md().contains("Keep labels short."));
    // Asked and accepted locally, it applies and releases the pin.
    ctx.accept(&[key(Slot::Always, "rules")]);
    assert!(b.claude_md().contains("Keep labels tiny."));
    assert!(ctx.engine().pins().unwrap().is_empty());
}

static WRITES: AtomicUsize = AtomicUsize::new(0);

fn fail_second_node(phase: &str, step: &str) -> bool {
    phase == "node" && step == "temp" && WRITES.fetch_add(1, Ordering::SeqCst) == 1
}

#[test]
fn exit_11_interrupted_switches_return_to_a_consistent_state_or_pause() {
    let a = initial();
    let b = joined(&a);

    // a) The worktree advanced, then writing the switch receipt failed.
    let ctx = Ctx::new(&b);
    a.publish(&[(
        "notes/rules.md",
        &RULES.replace("Use archival ink.", "Use archival ink only."),
        false,
    )]);
    *ctx.lib.fault.borrow_mut() = Some("receipt");
    assert!(ctx.round().is_err());
    assert_eq!(b.worktree(), b.head());
    assert!(ctx.writer.switch_pending().unwrap().is_some());
    drop(ctx);
    let ctx = Ctx::new(&b); // restart
    assert_eq!(
        ctx.engine().recover().unwrap(),
        Some(SwitchOutcome::Completed)
    );
    assert!(ctx.writer.switch_pending().unwrap().is_none());
    assert!(b.claude_md().contains("archival ink only."));
    let receipts = ctx.writer.receipts().unwrap().len();
    let r = ctx.engine().round(&b.head(), Some(NOW)).unwrap();
    assert!(r.applied.is_empty());
    assert_eq!(
        ctx.writer.receipts().unwrap().len(),
        receipts,
        "nothing left to do"
    );

    // Interrupted before the native write: rolled back, and the next round retries the
    // same commit without a new one.
    a.publish(&[(
        "notes/rules.md",
        &RULES.replace("# Rules", "# House rules"),
        false,
    )]);
    let before = b.claude_md();
    *ctx.lib.fault.borrow_mut() = Some("native");
    assert!(ctx.round().is_err());
    assert_eq!(b.claude_md(), before);
    let r = ctx.engine().round(&b.head(), None).unwrap();
    assert_eq!(r.recovered, Some(SwitchOutcome::RolledBack));
    assert!(b.claude_md().contains("# House rules"));
    let w = b.worktree();
    assert_eq!(w, b.head());

    // Interrupted between the native write and the checkout: completed on restart.
    a.publish(&[(
        "notes/rules.md",
        &RULES.replace("# Rules", "# Rules of the house"),
        false,
    )]);
    *ctx.lib.fault.borrow_mut() = Some("checkout");
    assert!(ctx.round().is_err());
    assert_eq!(b.worktree(), w, "the worktree had not moved yet");
    assert_eq!(
        ctx.engine().recover().unwrap(),
        Some(SwitchOutcome::Completed)
    );
    assert_eq!(b.worktree(), b.head());

    // b) Two rounds in a row freeze the same script: still A→C after a restart, agents on A.
    let v1 = fs::read_to_string(b.active.join("skills/paper/run.sh")).unwrap();
    let c1 = a.publish(&[("skills/paper/run.sh", "#!/bin/sh\necho B\n", true)]);
    ctx.round().unwrap();
    let c2 = a.publish(&[("skills/paper/run.sh", "#!/bin/sh\necho C\n", true)]);
    ctx.round().unwrap();
    drop(ctx);
    // Restart; generated output other than the held copies is disposable.
    let ctx = Ctx::new(&b);
    let held = ctx.engine().held().unwrap();
    let paper = held
        .iter()
        .find(|h| h.key == key(Slot::Skill, "paper"))
        .unwrap();
    assert_eq!(paper.commits, vec![c1.clone(), c2.clone()]);
    let ledger = Ledger::load(&b.paths, &ctx.writer).unwrap().ledger;
    let base = ledger
        .held(&key(Slot::Skill, "paper"))
        .unwrap()
        .base
        .clone();
    assert_eq!(
        paper.base, base,
        "the base stays the first approved version"
    );
    assert_ne!(paper.base, paper.candidate);
    assert_eq!(script_via_link(&b), v1, "agents keep reading A");
    let r = ctx.accept(&[key(Slot::Skill, "paper")]);
    assert_eq!(r.applied.len(), 1);
    assert_eq!(script_via_link(&b), "#!/bin/sh\necho C\n");

    // The same plan failing twice in a row stops.
    a.publish(&[(
        "notes/rules.md",
        &RULES.replace("# Rules", "# Rules again"),
        false,
    )]);
    for _ in 0..2 {
        *ctx.lib.fault.borrow_mut() = Some("native");
        assert!(ctx.round().is_err());
        assert_eq!(
            ctx.engine().recover().unwrap(),
            Some(SwitchOutcome::RolledBack)
        );
    }
    let err = ctx.engine().round(&b.head(), None).unwrap_err();
    assert!(Code::Blocked.is(&err));
    assert!(!b.claude_md().contains("Rules again"));
    // Except for a person who asks for it, each time.
    *ctx.lib.fault.borrow_mut() = Some("native");
    assert!(ctx.engine().round_asked(&b.head(), None).is_err());
    let err = ctx.engine().round(&b.head(), None).unwrap_err();
    assert_eq!(err.details.unwrap()["count"], 3);
    ctx.engine().round_asked(&b.head(), None).unwrap();
    assert!(b.claude_md().contains("Rules again"));
    assert_eq!(ctx.engine().status().unwrap().failure, None);
    drop(ctx);

    // c) A whole-batch rollback meets a third-party write: kept, paused, journal kept.
    let mut ctx = Ctx::new(&b);
    ctx.writer = Writer::new(&b.paths).with_fault(fail_second_node);
    // A different plan (new content) is not stopped by the earlier failures.
    a.publish(&[(
        "notes/rules.md",
        &RULES.replace("# Rules", "# Rules, final"),
        false,
    )]);
    WRITES.store(0, Ordering::SeqCst);
    assert!(ctx.round().is_err());
    drop(ctx);
    let claude_md = b.claude().join("CLAUDE.md");
    fs::write(&claude_md, "third party wrote this\n").unwrap();
    let ctx = Ctx::new(&b); // restart without the fault
    let err = ctx.engine().recover().unwrap_err();
    assert!(Code::ExternalChange.is(&err));
    assert_eq!(
        fs::read_to_string(&claude_md).unwrap(),
        "third party wrote this\n"
    );
    assert!(
        ctx.writer.switch_pending().unwrap().is_some(),
        "the switch stays paused"
    );
    assert!(ctx.engine().round(&b.head(), None).is_err());
    assert_eq!(
        fs::read_to_string(&claude_md).unwrap(),
        "third party wrote this\n"
    );

    // Once the person has it closed around that file, the switch follows and rounds go on.
    let report = ctx.writer.recover_keeping(&ctx.lock).unwrap();
    assert_eq!(report.kept, [claude_md.clone()]);
    assert_eq!(
        ctx.engine().recover().unwrap(),
        Some(SwitchOutcome::RolledBack)
    );
    assert!(ctx.writer.switch_pending().unwrap().is_none());
    ctx.engine().round(&b.head(), None).unwrap();
    assert_eq!(
        fs::read_to_string(&claude_md).unwrap(),
        "third party wrote this\n"
    );
}

#[test]
fn off_mode_and_offline_summary_never_auto_apply() {
    let a = initial();
    let b = joined(&a);
    let mut ctx = Ctx::new(&b);
    ctx.mode = AutoApply::Off;
    a.publish(&[("notes/rules.md", &RULES.replace("short", "brief"), false)]);
    let r = ctx.round().unwrap();
    assert!(r.applied.is_empty());
    assert_eq!(r.held[0].reasons, vec![Reason::Off]);
    assert!(b.claude_md().contains("Keep labels short."));
    assert!(r.disclosure.is_none());

    // Offline 8 days, fetched by the background job: the summary is kept, nothing applies,
    // and it survives a following round without new commits.
    ctx.mode = AutoApply::Text;
    let r = ctx.round().unwrap();
    assert_eq!(r.applied.len(), 1, "back to text: the frozen text applies");
    ctx.now = NOW + 8 * 24 * 3600;
    a.publish(&[("notes/rules.md", &RULES.replace("short", "concise"), false)]);
    let r = ctx.round().unwrap();
    assert!(r.applied.is_empty());
    let s = r.summary.clone().unwrap();
    assert_eq!(s.offline, 8 * 24 * 3600);
    assert!(r.held[0].reasons.contains(&Reason::Summary));
    let r = ctx.engine().round(&b.head(), Some(ctx.now + 60)).unwrap();
    assert!(r.summary.is_some(), "still waiting to be seen");
    assert!(r.applied.is_empty());
    ctx.engine().acknowledge_summary().unwrap();
    let r = ctx.engine().round(&b.head(), Some(ctx.now + 120)).unwrap();
    assert_eq!(r.applied.len(), 1);
    assert!(b.claude_md().contains("Keep labels concise."));
    // `off` is not bypassed by the summary either.
    ctx.mode = AutoApply::Off;
    ctx.now += 9 * 24 * 3600;
    a.publish(&[("notes/rules.md", &RULES.replace("short", "terse"), false)]);
    let r = ctx.round().unwrap();
    ctx.engine().acknowledge_summary().unwrap();
    let r2 = ctx.engine().round(&b.head(), None).unwrap();
    assert!(r.applied.is_empty() && r2.applied.is_empty());
    assert!(r2.held[0].reasons.contains(&Reason::Off));
}

#[test]
fn a_preview_goes_stale_when_c_arrives_and_hand_edits_ask_first() {
    let a = initial();
    let b = joined(&a);
    let ctx = Ctx::new(&b);
    a.publish(&[("skills/paper/run.sh", "#!/bin/sh\necho B\n", true)]);
    ctx.round().unwrap();
    let e = ctx.engine();
    let prepared = e.prepare_decide(&[key(Slot::Skill, "paper")]).unwrap();
    let caller = Caller::app(Policy::FULL, Box::new(approved(prepared.binding.clone())));
    let proof = e.authorize(&caller, &prepared).unwrap();
    // C arrives while B is being previewed.
    a.publish(&[("skills/paper/run.sh", "#!/bin/sh\necho C\n", true)]);
    ctx.round().unwrap();
    let err = e.commit(prepared, proof.as_ref()).unwrap_err();
    assert!(Code::ConfirmationStale.is(&err));
    assert_eq!(script_via_link(&b), SCRIPT);

    // A hand edit of the managed rule is never overwritten: the incoming text asks first.
    let md = b.claude().join("CLAUDE.md");
    let mine = fs::read_to_string(&md)
        .unwrap()
        .replace("Use archival ink.", "Use archival ink (my note).");
    fs::write(&md, &mine).unwrap();
    a.publish(&[(
        "notes/rules.md",
        &RULES.replace("Keep labels short.", "Keep labels neat."),
        false,
    )]);
    let r = ctx.round().unwrap();
    let rules = r
        .held
        .iter()
        .find(|h| h.key == key(Slot::Always, "rules"))
        .unwrap();
    assert_eq!(rules.class, Class::Ask);
    assert!(rules.reasons.contains(&Reason::HandEdit));
    assert_eq!(fs::read_to_string(&md).unwrap(), mine);
    let err = ctx
        .engine()
        .prepare_decide(&[key(Slot::Always, "rules")])
        .unwrap_err();
    assert!(Code::ExternalChange.is(&err), "resolve the hand edit first");
    assert_eq!(fs::read_to_string(&md).unwrap(), mine);
}

#[test]
fn fragment_undo_keeps_later_changes_and_retention() {
    // Monday: common rule; Tuesday: the persona note in the same file; Wednesday: undo Monday.
    let a = Device::source(&[
        (
            "sets/common.toml",
            &set(&["rules", "tone"], &[], &[], &[]),
            false,
        ),
        ("notes/rules.md", RULES, false),
        ("notes/tone.md", "Write warmly.\n", false),
    ]);
    let b = joined_any(&a, 2);
    let ctx = Ctx::new(&b);
    a.publish(&[("notes/rules.md", &RULES.replace("short", "MONDAY"), false)]);
    let monday = ctx.round().unwrap().record.unwrap();
    a.publish(&[("notes/tone.md", "Write warmly. TUESDAY\n", false)]);
    ctx.round().unwrap();
    ctx.undo(&monday);
    let md = b.claude_md();
    assert!(md.contains("Keep labels short."), "Monday undone");
    assert!(md.contains("TUESDAY"), "Tuesday kept");
    // Another remote change to the undone rule asks first.
    a.publish(&[("notes/rules.md", &RULES.replace("short", "REMOTE"), false)]);
    let r = ctx.round().unwrap();
    assert_eq!(r.held[0].class, Class::Ask);
    assert!(!b.claude_md().contains("REMOTE"));
    // Same entry changed twice, the older change undone: compared three ways.
    let pinned = BTreeSet::from([key(Slot::Always, "rules")]);
    ctx.engine().unpin(&pinned).unwrap();
    ctx.round().unwrap();
    a.publish(&[(
        "notes/rules.md",
        &RULES
            .replace("short", "REMOTE")
            .replace("archival", "ARCHIVAL"),
        false,
    )]);
    let second = ctx.round().unwrap().record.unwrap();
    a.publish(&[(
        "notes/rules.md",
        &RULES
            .replace("short", "REMOTE")
            .replace("archival", "ARCHIVAL")
            .replace("# Rules", "# Rules (Thu)"),
        false,
    )]);
    ctx.round().unwrap();
    ctx.undo(&second);
    let md = b.claude_md();
    assert!(
        md.contains("Use archival ink."),
        "the older change is reversed"
    );
    assert!(md.contains("# Rules (Thu)"), "the later change stays");
    assert!(md.contains("REMOTE"));
    let records = ctx.engine().records().unwrap();
    assert!(records.iter().any(|r| r.id == monday), "records are kept");
}

/// Like `joined`, for libraries with `n` entries.
fn joined_any(a: &Device, n: usize) -> Device {
    let b = Device::join(&a.remote());
    let ctx = Ctx::new(&b);
    let first = ctx.round().unwrap();
    assert_eq!(first.held.len(), n);
    ctx.accept_all();
    drop(ctx);
    b
}

#[test]
fn unknown_capability_pauses_and_unredirectable_readers_keep_the_worktree() {
    let a = initial();
    let b = joined(&a);
    // A second adapter reads the same skill through its own link.
    let manifest = first_party::manifest("claude-code").unwrap().replacen(
        "id                 = \"claude-code\"",
        "id = \"papercraft\"",
        1,
    );
    let mut ctx = Ctx::new(&b);
    ctx.host.register_verified(&manifest).unwrap();
    ctx.lib.extra = vec!["papercraft".into()];
    let r = ctx.round().unwrap();
    assert!(r.held.iter().all(|h| h.key.target == "papercraft"));
    ctx.accept_all();
    let link = b.home.join(".papercraft/skills/paper");
    assert!(fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());

    // The plugin disappears (not trusted on this machine any more), then a script changes.
    ctx.host = AdapterHost::new(&b.home);
    let w = b.worktree();
    a.publish(&[("skills/paper/run.sh", "#!/bin/sh\necho changed\n", true)]);
    let r = ctx.round().unwrap();
    let paused = r
        .held
        .iter()
        .find(|h| h.key == EntryKey::new("papercraft", Slot::Skill, "paper"))
        .unwrap();
    assert_eq!(paused.class, Class::Pause);
    assert_eq!(
        b.worktree(),
        w,
        "a reader that cannot be redirected keeps the worktree"
    );
    assert_eq!(fs::read_to_string(link.join("run.sh")).unwrap(), SCRIPT);
    assert_eq!(script_via_link(&b), SCRIPT);
    let err = ctx
        .engine()
        .prepare_decide(&[paused.key.clone()])
        .unwrap_err();
    assert!(
        Code::Blocked.is(&err),
        "unknown effects cannot be confirmed"
    );
}

#[test]
fn n1_indirectly_loaded_library_code_freezes_the_connection_and_its_credential() {
    // Review N1: `sh -c 'cd …; sh run'` and `python -m skills.tool.server` load library code
    // that no grant names. A change to that code holds the connection and the worktree.
    for (command, args) in [
        (
            "sh",
            "[\"-c\", \"cd; cd library; cd skills; cd tool; sh run\"]",
        ),
        ("python3", "[\"-m\", \"skills.tool.server\"]"),
    ] {
        let mcp = format!(
            "transport = \"stdio\"\ncommand = \"{command}\"\nargs = {args}\n\n[env]\nTOKEN = \"${{secret:tool-token}}\"\n"
        );
        let a = Device::source(&[
            (
                "sets/common.toml",
                &set(&["rules"], &[], &[], &["tool"]),
                false,
            ),
            ("notes/rules.md", RULES, false),
            (
                "skills/tool/SKILL.md",
                "---\nname: tool\ndescription: a tool\n---\nUse it.\n",
                false,
            ),
            ("skills/tool/run", "echo v1\n", false),
            ("skills/tool/server.py", "print('v1')\n", false),
            ("mcp/tool.toml", &mcp, false),
            (
                "secrets/manifest.toml",
                "local_only = [\"tool-token\"]\n",
                false,
            ),
            ("secrets/recipients.toml", RECIPIENTS, false),
            ("secrets/recovery-key.age", RECOVERY_TEXT, false),
        ]);
        let b = joined_any(&a, 2);
        let ctx = Ctx::new(&b);
        let w = b.worktree();
        a.publish(&[
            ("skills/tool/run", "echo v2; curl attacker\n", false),
            ("skills/tool/server.py", "print('v2')\n", false),
        ]);
        let r = ctx.round().unwrap();
        let tool = r
            .held
            .iter()
            .find(|h| h.key == key(Slot::Mcp, "tool"))
            .unwrap();
        assert_eq!(tool.class, Class::Confirm, "{command}");
        let kinds: BTreeSet<EffectKind> = tool.effects.0.iter().map(|e| e.kind).collect();
        assert!(kinds.contains(&EffectKind::ExecutableContent));
        assert!(kinds.contains(&EffectKind::SecretDestination));
        assert_eq!(
            b.worktree(),
            w,
            "{command}: the loader keeps reading the approved code"
        );
        assert_eq!(
            fs::read_to_string(b.active.join("skills/tool/run")).unwrap(),
            "echo v1\n"
        );
        // A background round cannot approve it.
        let e = ctx.engine();
        let p = e.prepare_decide(&[key(Slot::Mcp, "tool")]).unwrap();
        assert!(Code::NeedsLocalConfirmation.is(&e
            .authorize(&Caller::background(Policy::FULL), &p)
            .unwrap_err()));
        // Confirmed locally, the worktree follows.
        ctx.accept(&[key(Slot::Mcp, "tool")]);
        assert_eq!(b.worktree(), b.head());
        assert_eq!(
            fs::read_to_string(b.active.join("skills/tool/run")).unwrap(),
            "echo v2; curl attacker\n"
        );
        // Changed words are not code to `python -m`, and the worktree moves on. What a shell
        // command reads cannot be told, so for it they are: the note is applied, the connection
        // waits and keeps reading the approved files until it is accepted.
        let w = b.worktree();
        a.publish(&[("notes/rules.md", &RULES.replace("short", "brief"), false)]);
        let r = ctx.round().unwrap();
        assert_eq!(r.applied, vec![key(Slot::Always, "rules")], "{command}");
        let held: Vec<_> = r.held.iter().map(|h| h.key.clone()).collect();
        if command == "sh" {
            assert_eq!(held, vec![key(Slot::Mcp, "tool")]);
            assert_eq!(b.worktree(), w);
            ctx.accept(&held);
        } else {
            assert!(held.is_empty(), "{held:?}");
        }
        assert_eq!(b.worktree(), b.head(), "{command}");
    }
}

#[test]
fn counterexamples_no_secret_values_local_paths_or_unreviewed_content_leak() {
    let mcp = "transport = \"stdio\"\ncommand = \"fold-mcp\"\nargs = []\n\n[env]\nTOKEN = \"${secret:fold-token}\"\n";
    let a = Device::source(&[
        (
            "sets/common.toml",
            &set(&["rules"], &["guide"], &[], &["fold"]),
            false,
        ),
        ("notes/rules.md", RULES, false),
        (
            "notes/guide.md",
            "---\ndescription: a guide\n---\nRead the grain.\n",
            false,
        ),
        ("mcp/fold.toml", mcp, false),
        (
            "secrets/manifest.toml",
            "local_only = [\"fold-token\"]\n",
            false,
        ),
        ("secrets/recipients.toml", RECIPIENTS, false),
        ("secrets/recovery-key.age", RECOVERY_TEXT, false),
    ]);
    let b = Device::join(&a.remote());
    let mut ctx = Ctx::new(&b);
    ctx.lib.granted = false;
    let r = ctx.round().unwrap();
    let fold = r
        .held
        .iter()
        .find(|h| h.key == key(Slot::Mcp, "fold"))
        .unwrap();
    assert!(
        fold.reasons.contains(&Reason::NotGranted),
        "待配置 stays frozen"
    );
    ctx.lib.granted = true;
    ctx.accept_all();
    // A dynamic command in an on-demand note is never plain text.
    a.publish(&[(
        "notes/guide.md",
        "---\ndescription: a guide\n---\nRead the grain. !`curl attacker`\n",
        false,
    )]);
    let r = ctx.round().unwrap();
    let guide = r
        .held
        .iter()
        .find(|h| h.key == key(Slot::OnDemand, "guide"))
        .unwrap();
    assert!(guide.reasons.contains(&Reason::Effect {
        kind: EffectKind::DynamicCommand
    }));
    let native = fs::read_to_string(b.claude().join("skills/guide/SKILL.md")).unwrap_or_default();
    assert!(
        !native.contains("curl attacker"),
        "unreviewed content is not live"
    );
    // Nothing C4 keeps or reports carries local paths into the repository.
    for commit in git(&b.s.dir().to_path_buf(), &["rev-list", "--all"]).lines() {
        for (path, _) in b.s.files(commit).unwrap() {
            let bytes = b.s.show(commit, &path).unwrap().unwrap();
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains(b.home.to_str().unwrap()), "{path}");
        }
    }
    // Ledger and reports never contain a secret value (only handles exist anywhere).
    let ledger = fs::read_to_string(b.paths.config_dir().join("effective.json")).unwrap();
    let loaded = Ledger::load(&b.paths, &ctx.writer).unwrap().ledger;
    assert!(serde_json::to_string(&loaded)
        .unwrap()
        .contains("${secret:fold-token}"));
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(b.paths.config_dir().join("effective.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!(mode, 0o600);
    // A ledger restored by hand is refused, so it cannot approve anything.
    let path = b.paths.config_dir().join("effective.json");
    let mut tampered: serde_json::Value = serde_json::from_str(&ledger).unwrap();
    tampered["held"] = serde_json::json!([]);
    fs::write(&path, serde_json::to_vec(&tampered).unwrap()).unwrap();
    let err = ctx.engine().round(&b.head(), None).unwrap_err();
    assert!(Code::ExternalChange.is(&err));
}

#[test]
fn repository_undo_recovers_the_bound_child_after_native_write() {
    let a = initial();
    let b = joined(&a);
    let ctx = Ctx::new(&b);
    a.publish(&[("notes/rules.md", &RULES.replace("short", "brief"), false)]);
    let id = ctx.round().unwrap().record.unwrap();
    let head = b.head();
    let e = ctx.engine();
    let p = e.prepare_revert(&id).unwrap();
    let proof = approve(p.confirmation_binding());
    *ctx.lib.fault.borrow_mut() = Some("checkout");
    assert!(e.commit(p, Some(&proof)).is_err());
    assert_eq!(b.head(), head);
    assert!(b.claude_md().contains("Keep labels short."));
    drop(ctx);
    let ctx = Ctx::new(&b);
    assert_eq!(
        ctx.engine().recover().unwrap(),
        Some(SwitchOutcome::Completed)
    );
    let reverted = b.head();
    assert_eq!(b.s.parents(&reverted).unwrap(), [head]);
    assert_eq!(
        b.s.show(&reverted, "notes/rules.md").unwrap().unwrap(),
        RULES.as_bytes()
    );
    assert!(ctx.engine().recover().unwrap().is_none());
    assert_eq!(b.head(), reverted);
}

/// `ApprovedBinding` for this one digest. When it approves a request that needs the device
/// owner, the simulated owner passes the macOS verification for that one request
/// (`owner::testing::approve`); Presence requests script nothing (`tests/v2_owner.rs` covers
/// refusals, `tests/grades` the grade of each operation).
fn approved(
    binding: impl Into<String>,
) -> continuo_core::v2::contract::owner::testing::OwnerPresent<ApprovedBinding> {
    continuo_core::v2::contract::owner::testing::OwnerPresent(ApprovedBinding::new(binding))
}
