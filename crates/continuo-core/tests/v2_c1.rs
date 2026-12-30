//! C1 exercises real bare repositories, isolated indexes and detached worktrees.
use continuo_core::{
    v2::{
        contract::{
            authorize, sha256_hex, ApprovedBinding, Caller, Code, Confirm, Confirmation,
            ConfirmationBinding, Effects, LegacyDirs, LocalPaths, PathGuard, Policy, RepoBlob,
            RepoChangeset, RepoFileChange, TxLock,
        },
        git::{
            control::Git,
            publish::{
                pause_on_recipient_change as pause, Drafts, Incoming, Repair, Side, Staging,
                Visibility,
            },
        },
        library::Library,
    },
    Result,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

const SKILL: &str = "---\nname: paper\ndescription: fold a sheet\n---\nfold\n";
const LAYOUT: &str = "[[targets]]\nid='desk'\nagent='codex'\nhome='~/fictional-root'\n";

fn approve(binding: &ConfirmationBinding) -> Confirmation {
    let caller = Caller::app(
        Policy::FULL,
        Box::new(ApprovedBinding::new(binding.digest().unwrap())),
    );
    authorize(Confirm::Always, &caller, binding, &Effects::none(), &[])
        .unwrap()
        .unwrap()
}

fn git(dir: &Path, args: &[&str], input: Option<&[u8]>) -> String {
    String::from_utf8(Git::default().run(dir, args, input).unwrap())
        .unwrap()
        .trim()
        .into()
}

fn bare(path: &Path) {
    fs::create_dir_all(path).unwrap();
    git(
        path,
        &["init", "--bare", "--template=", "--initial-branch=main"],
        None,
    );
}

fn raw(dir: &Path, path: &str, bytes: &[u8], mode: &str) -> String {
    let parent = git(dir, &["rev-parse", "main"], None);
    git(dir, &["read-tree", &parent], None);
    let oid = git(
        dir,
        &["hash-object", "-w", "--stdin", "--no-filters"],
        Some(bytes),
    );
    git(
        dir,
        &["update-index", "--add", "--cacheinfo", mode, &oid, path],
        None,
    );
    let tree = git(dir, &["write-tree"], None);
    let new = git(
        dir,
        &[
            "commit-tree",
            &tree,
            "-p",
            &parent,
            "-m",
            "edit: test fixture",
        ],
        None,
    );
    git(dir, &["update-ref", "refs/heads/main", &new, &parent], None);
    new
}

struct Device {
    _temp: TempDir,
    paths: LocalPaths,
    active: PathBuf,
    guard: PathGuard,
    s: Staging,
}
impl Device {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let paths = LocalPaths::for_home(&home);
        let active = home.join("library");
        let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let s = Staging::new(&paths, Git::default()).with_guard(guard.clone());
        let d = Self {
            _temp: temp,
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
    fn init(&self) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        self.s
            .commit(
                &self.lock(),
                &Library::init_changeset(&id, "common").unwrap(),
            )
            .unwrap();
        id
    }
    fn checkout(&self) {
        self.s
            .checkout(&self.lock(), &self.active, &self.head())
            .unwrap();
    }
    fn remote(&self) -> PathBuf {
        self._temp.path().join("remote.git")
    }
    fn source(files: &[(&str, &str)]) -> Self {
        let a = Self::new();
        a.init();
        if !files.is_empty() {
            a.edit(files);
        }
        bare(&a.remote());
        a.s.set_remote(&a.lock(), a.remote().to_str().unwrap())
            .unwrap();
        a.push();
        a
    }
    fn connect(&self, remote: &Path) {
        let plan = self
            .s
            .preview_remote(&self.lock(), remote.to_str().unwrap())
            .unwrap();
        self.s
            .approve_remote(&self.lock(), &plan, &approve(plan.binding()))
            .unwrap();
    }
    fn fetch(&self) -> Result<Incoming> {
        self.s.fetch_incoming(&self.lock(), &Drafts::new(), &pause)
    }
    fn integrate(&self, incoming: &Incoming) -> Result<String> {
        self.s.integrate(
            &self.lock(),
            incoming,
            &Drafts::new(),
            &BTreeMap::new(),
            None,
            &pause,
        )
    }
    fn join(remote: &Path) -> Self {
        let b = Self::new();
        b.connect(remote);
        let plan = b.fetch().unwrap();
        b.integrate(&plan).unwrap();
        b.s.finish_join(
            &b.lock(),
            &b.active,
            &plan,
            &approve(&plan.join_binding(&b.active).unwrap()),
        )
        .unwrap();
        b
    }
    fn push(&self) {
        self.s.push(&self.lock()).unwrap();
    }
    fn changes(&self, base: &str, files: &[(&str, &str)]) -> RepoChangeset {
        let modes = self.s.files(base).unwrap();
        RepoChangeset {
            message: "edit: reviewed entries".into(),
            parent: Some(base.into()),
            changes: files
                .iter()
                .map(|(p, text)| {
                    let before = self.s.show(base, p).unwrap().map(|content| {
                        RepoBlob {
                            content,
                            executable: modes[*p],
                        }
                        .entry()
                    });
                    RepoFileChange {
                        path: (*p).into(),
                        before,
                        after: (*text != "<remove>").then(|| RepoBlob::text(*text)),
                    }
                })
                .collect(),
        }
    }
    fn edit(&self, files: &[(&str, &str)]) -> String {
        self.s
            .commit(&self.lock(), &self.changes(&self.head(), files))
            .unwrap()
    }
    fn show(&self, path: &str) -> String {
        String::from_utf8(self.s.show(&self.head(), path).unwrap().unwrap()).unwrap()
    }
}

#[test]
fn initial_join_isolated_until_review_and_retryable() {
    let a = Device::source(&[("notes/a.md", "old")]);
    let b = Device::new();
    b.connect(&a.remote());
    assert_eq!(b.s.head().unwrap(), None);
    let plan = b.fetch().unwrap();
    assert_eq!(
        git(b.s.dir(), &["rev-parse", "refs/continuo/incoming"], None),
        a.head()
    );
    assert_eq!(b.s.head().unwrap(), None);
    assert!(!b.active.exists());
    let oid = b.integrate(&plan).unwrap();
    assert_eq!(oid, a.head());
    assert!(!b.active.exists());
    let proof = approve(&plan.join_binding(&b.active).unwrap());
    let other = b.active.with_file_name("other");
    assert_eq!(
        b.s.finish_join(&b.lock(), &other, &plan, &proof)
            .unwrap_err()
            .code,
        "confirmation_stale"
    );
    for _ in 0..2 {
        b.s.finish_join(&b.lock(), &b.active, &plan, &proof)
            .unwrap();
    }
    assert_eq!(
        git(&b.active, &["rev-parse", "--abbrev-ref", "HEAD"], None),
        "HEAD"
    );
    assert_eq!(
        git(b.s.dir(), &["symbolic-ref", "HEAD"], None),
        "refs/heads/main"
    );
    assert_eq!(fs::read(b.active.join("notes/a.md")).unwrap(), b"old");
}

#[test]
fn unaudited_arrivals_and_external_edits_never_become_a_checkout() {
    let a = Device::source(&[("notes/a.md", "old")]);
    let b = Device::join(&a.remote());
    let old = b.head();
    fs::write(b.active.join("notes/a.md"), "mine").unwrap();
    let new = a.edit(&[
        ("notes/a.md", "new"),
        ("skills/paper/SKILL.md", SKILL),
        ("skills/paper/tool.sh", "echo test"),
    ]);
    a.push();
    let plan = b.fetch().unwrap();
    assert_eq!(b.head(), old);
    assert!(b.s.checkout(&b.lock(), &b.active, &new).is_err());
    assert_eq!(b.integrate(&plan).unwrap(), new);
    assert_eq!(b.s.worktree_head(&b.active).unwrap(), Some(old));
    assert_eq!(
        b.s.checkout(&b.lock(), &b.active, &new).unwrap_err().code,
        "external_change"
    );
    assert!(!b.active.join("skills").exists());
    assert_eq!(fs::read(b.active.join("notes/a.md")).unwrap(), b"mine");
}

#[test]
fn independent_appends_merge_lists_and_rebuild_readme_before_fast_forward_push() {
    let a = Device::source(&[
        ("skills/paper/SKILL.md", SKILL),
        ("skills.d/paper.toml", ""),
        ("layouts/mini.toml", LAYOUT),
    ]);
    let b = Device::join(&a.remote());
    let remote = a.edit(&[
        ("notes/z.md", "end"),
        ("sets/common.toml", "always=['z']"),
        ("skills.d/paper.toml", "exclude=['hermes']"),
        ("README.md", "untrusted remote rendering"),
    ]);
    a.push();
    let local = b.edit(&[
        ("notes/a.md", "begin"),
        ("sets/common.toml", "always=['a']"),
        ("skills.d/paper.toml", "exclude=['codex']"),
        ("README.md", "other rendering"),
    ]);
    let incoming = b.fetch().unwrap();
    assert!(incoming.conflicts().is_empty());
    let merged = b.integrate(&incoming).unwrap();
    assert_eq!(b.s.parents(&merged).unwrap(), [local, remote]);
    assert_eq!(
        b.show("sets/common.toml"),
        "always = [\n  \"a\",\n  \"z\",\n]\n"
    );
    assert_eq!(
        b.show("skills.d/paper.toml"),
        "exclude = [\n  \"codex\",\n  \"hermes\",\n]\n"
    );
    let readme = b.show("README.md");
    for s in ["mini", "desk", "common"] {
        assert!(readme.contains(s));
    }
    for s in ["fictional-root", "rendering"] {
        assert!(!readme.contains(s));
    }
    b.push();
    assert_eq!(a.integrate(&a.fetch().unwrap()).unwrap(), merged);
    assert!(!b.active.join("notes").exists());
}

#[test]
fn contradictory_order_and_loading_modes_require_explicit_per_entry_choices() {
    let a = Device::source(&[
        ("notes/a.md", "a"),
        ("notes/b.md", "b"),
        ("sets/modes.toml", ""),
        ("skills/paper/SKILL.md", SKILL),
    ]);
    let b = Device::join(&a.remote());
    a.edit(&[
        ("sets/common.toml", "always=['a','b']"),
        ("sets/modes.toml", "manual=['a']"),
        ("skills.d/paper.toml", "exclude=['codex','hermes']"),
    ]);
    a.push();
    b.edit(&[
        ("sets/common.toml", "always=['b','a']"),
        ("sets/modes.toml", "always=['a']"),
        ("skills.d/paper.toml", "exclude=['hermes','codex']"),
    ]);
    let incoming = b.fetch().unwrap();
    assert_eq!(
        incoming
            .conflicts()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["sets/common", "sets/modes", "skills/paper"]
    );
    assert_eq!(b.integrate(&incoming).unwrap_err().code, "blocked");
    let mut choices: BTreeMap<_, _> = incoming
        .conflicts()
        .iter()
        .map(|key| (key.clone(), Side::Local))
        .collect();
    let proof = approve(&incoming.resolution_binding(&choices).unwrap());
    choices.insert("sets/modes".into(), Side::Remote);
    assert_eq!(
        b.s.integrate(&b.lock(), &incoming, &Drafts::new(), &choices, None, &pause)
            .unwrap_err()
            .code,
        "needs_local_confirmation"
    );
    assert_eq!(
        b.s.integrate(
            &b.lock(),
            &incoming,
            &Drafts::new(),
            &choices,
            Some(&proof),
            &pause
        )
        .unwrap_err()
        .code,
        "confirmation_stale"
    );
    let proof = approve(&incoming.resolution_binding(&choices).unwrap());
    b.s.integrate(
        &b.lock(),
        &incoming,
        &Drafts::new(),
        &choices,
        Some(&proof),
        &pause,
    )
    .unwrap();
    assert_eq!(b.show("sets/modes.toml"), "manual=['a']");
    assert_eq!(b.show("sets/common.toml"), "always=['b','a']");
}

fn digest_record(path: &str, text: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(path);
    hash.update([0, 0]);
    hash.update(Sha256::digest(text));
    format!("{:x}", hash.finalize())
}
fn vendor_lock(content: &str, license: &str) -> String {
    format!(
        r#"[[snapshot]]
id="vendor-kit"
variant="default"
repo="https://paper.invalid/paper.git"
commit="0123456789012345678901234567890123456789"
subdir="kit"
root="vendor/vendor-kit/default"
sha256="{}"
license="{license}"
"#,
        digest_record("SKILL.md", content)
    )
}

#[test]
fn package_and_vendor_lock_are_indivisible_including_drafts() {
    let lock = "vendor/vendor-kit/lock.toml";
    let snapshot = "vendor/vendor-kit/default/SKILL.md";
    let a = Device::source(&[
        ("skills/paper/SKILL.md", SKILL),
        (lock, &vendor_lock(SKILL, "UNKNOWN")),
        (snapshot, SKILL),
    ]);
    let b = Device::join(&a.remote());
    let modified = format!("{SKILL}update\n");
    a.edit(&[
        ("skills/paper/SKILL.md", &modified),
        (lock, &vendor_lock(SKILL, "MIT")),
    ]);
    a.push();
    let drafts = Drafts::from([
        ("skills/paper/bin/run".into(), "version-a".into()),
        (snapshot.into(), "version-b".into()),
    ]);
    let draft_plan = b.s.fetch_incoming(&b.lock(), &drafts, &pause).unwrap();
    assert_eq!(draft_plan.overlapping_drafts().len(), 2);
    assert_eq!(
        b.s.integrate(
            &b.lock(),
            &draft_plan,
            &drafts,
            &BTreeMap::new(),
            None,
            &pause
        )
        .unwrap_err()
        .code,
        "blocked"
    );
    assert_eq!(b.integrate(&draft_plan).unwrap_err().code, "plan_changed");
    let local = b.edit(&[
        ("skills/paper/code.sh", "echo fixture"),
        (snapshot, &modified),
        (lock, &vendor_lock(&modified, "UNKNOWN")),
    ]);
    let plan = b.fetch().unwrap();
    assert_eq!(plan.conflicts().len(), 2);
    assert!(plan.conflicts().contains("skills/paper"));
    assert!(plan.conflicts().contains("skills/vendor-kit"));
    assert_eq!(b.integrate(&plan).unwrap_err().code, "blocked");
    assert_eq!(b.s.push(&b.lock()).unwrap_err().code, "push_rejected");
    assert_eq!(b.head(), local);
}

#[test]
fn deletion_vs_edit_can_select_deletion_without_resurrection() {
    let a = Device::source(&[("notes/a.md", "original")]);
    let b = Device::join(&a.remote());
    let marker = format!(
        "id='a'\nprevious='{}'\n",
        digest_record("notes/a.md", "original")
    );
    a.edit(&[
        ("notes/a.md", "<remove>"),
        ("deleted/notes/a.toml", &marker),
    ]);
    a.push();
    b.edit(&[("notes/a.md", "local edit")]);
    let plan = b.fetch().unwrap();
    assert!(plan.conflicts().contains("notes/a"));
    let choices = BTreeMap::from([("notes/a".into(), Side::Remote)]);
    let proof = approve(&plan.resolution_binding(&choices).unwrap());
    b.s.integrate(
        &b.lock(),
        &plan,
        &Drafts::new(),
        &choices,
        Some(&proof),
        &pause,
    )
    .unwrap();
    assert_eq!(b.show("deleted/notes/a.toml"), marker);
    assert_eq!(b.s.show(&b.head(), "notes/a.md").unwrap(), None);
    assert_eq!(fs::read(b.active.join("notes/a.md")).unwrap(), b"original");
}

/// The sets after `deleted` were deleted on one machine and edited on the other: a change without
/// a commit of its own is in the last one of `deletes`. It is decided once on each machine, and
/// both have to come out with the same library.
fn sets_after(
    start: &[(&str, &str)],
    deleted: &[&str],
    deletes: &[&[(&str, &str)]],
    edits: &[(&str, &str)],
    keep: bool,
) -> BTreeMap<String, String> {
    let text = |path: &str| start.iter().find(|(p, _)| *p == path).unwrap().1;
    let markers: Vec<_> = deleted
        .iter()
        .map(|path| {
            let (kind, rest) = path.split_once('/').unwrap();
            let id = rest.split(['.', '/']).next().unwrap();
            let previous = digest_record(path, text(path));
            let marker = format!("id='{id}'\nprevious='{previous}'\n");
            (format!("deleted/{kind}/{id}.toml"), marker)
        })
        .collect();
    let mut results = [true, false].map(|decided_by_the_editor| {
        let a = Device::source(start);
        let b = Device::join(&a.remote());
        let delete = |push: bool| {
            let (last, earlier) = deletes.split_last().unwrap();
            for commit in earlier {
                a.edit(commit);
            }
            let mut last = last.to_vec();
            last.extend(deleted.iter().map(|path| (*path, "<remove>")));
            last.extend(markers.iter().map(|(p, t)| (p.as_str(), t.as_str())));
            a.edit(&last);
            if push {
                a.push();
            }
        };
        let decides = if decided_by_the_editor {
            delete(true);
            b.edit(edits);
            &b
        } else {
            b.edit(edits);
            b.push();
            delete(false);
            &a
        };
        let plan = decides.fetch().unwrap();
        let choices: BTreeMap<_, _> = plan
            .conflicts()
            .iter()
            .map(|key| {
                // Only entries are kept; a set both changed is taken from the deleting side.
                let editor = keep && !key.starts_with("sets/");
                let local = editor == decided_by_the_editor;
                (key.clone(), if local { Side::Local } else { Side::Remote })
            })
            .collect();
        assert!(choices.len() >= deleted.len(), "{choices:?}");
        let proof = approve(&plan.resolution_binding(&choices).unwrap());
        let head = decides
            .s
            .integrate(
                &decides.lock(),
                &plan,
                &Drafts::new(),
                &choices,
                Some(&proof),
                &pause,
            )
            .unwrap();
        let files = decides.s.files(&head).unwrap().into_keys();
        files
            .filter(|path| path != "continuo.toml")
            .map(|path| (path.clone(), decides.show(&path)))
            .collect::<BTreeMap<_, _>>()
    });
    assert_eq!(results[0], results[1], "it matters where one decides");
    let mut all = std::mem::take(&mut results[0]);
    for path in deleted {
        let live = all.get(*path).map(String::as_str);
        let edited = edits.iter().find(|(p, _)| p == path).map(|(_, text)| *text);
        assert_eq!(live, edited.filter(|_| keep), "{path}");
    }
    all.retain(|path, _| path.starts_with("sets/"));
    all
}

#[test]
fn keeping_an_edited_entry_puts_it_back_where_its_deletion_took_it_out() {
    let start = [
        ("notes/first.md", "first"),
        ("notes/last.md", "last"),
        ("notes/rule.md", "rule"),
        ("skills/paper/SKILL.md", SKILL),
        ("mcp/press.toml", "transport='stdio'\ncommand='press'\n"),
        (
            "sets/common.toml",
            "always=['first','rule','last']\nskills=['paper']\nmcp=['press']\nonly={notes={rule=['codex']},mcp={press=['codex']}}\n",
        ),
        (
            "sets/work.toml",
            "on_demand=[{note='rule',when='On Mondays'}]\n",
        ),
    ];
    let skill = SKILL.replace("fold\n", "fold twice\n");
    let press = "transport='stdio'\ncommand='press-two'\n";
    let sets = sets_after(
        &start,
        &["notes/rule.md", "skills/paper/SKILL.md", "mcp/press.toml"],
        // Something else was added at the same time, right where the note was.
        &[&[
            ("notes/new.md", "new"),
            ("sets/common.toml", "always=['first','new','last']\n"),
            ("sets/work.toml", "title='Work'\n"),
        ]],
        &[
            ("notes/rule.md", "rule two"),
            ("skills/paper/SKILL.md", &skill),
            ("mcp/press.toml", press),
            // Who gets it was changed as well: that is what comes back.
            (
                "sets/common.toml",
                "always=['first','rule','last']\nskills=['paper']\nmcp=['press']\nonly={notes={rule=['codex']},mcp={press=['hermes']}}\n",
            ),
        ],
        true,
    );
    assert_eq!(
        sets["sets/common.toml"],
        "always = [\n  \"first\",\n  \"rule\",\n  \"new\",\n  \"last\",\n]\nskills = [\n  \"paper\",\n]\nmcp = [\n  \"press\",\n]\nonly = { notes = { rule = [\"codex\"] }, mcp = { press = [\"hermes\"] } }\n"
    );
    assert_eq!(
        sets["sets/work.toml"],
        "title = \"Work\"\non_demand = [\n  { note = \"rule\", when = \"On Mondays\" },\n]\n"
    );
}

#[test]
fn only_what_the_deletion_itself_took_out_comes_back() {
    let layout = "[[targets]]\nid='desk'\nagent='codex'\nhome='~/fictional-root'\n";
    let start = [
        ("notes/rule.md", "rule"),
        ("notes/other.md", "other"),
        ("layouts/default.toml", layout),
        ("sets/common.toml", "always=['rule']\n"),
        ("sets/home.toml", "always=['rule']\n"),
        ("sets/work.toml", "always=['rule','other']\n"),
        ("sets/trip.toml", "always=['rule']\n"),
    ];
    let gone = format!(
        "id='home'\nprevious='{}'\n",
        digest_record("sets/home.toml", "always=['rule']\n")
    );
    let sets = sets_after(
        &start,
        &["notes/rule.md"],
        &[
            // Taken out on its own before, and a whole set deleted.
            &[("sets/work.toml", "always=['other']\n")],
            &[
                ("sets/home.toml", "<remove>"),
                ("deleted/sets/home.toml", &gone),
            ],
            // The deletion: `trip` names another note in its place, as after a rename.
            &[
                ("sets/common.toml", "always=[]\n"),
                ("sets/trip.toml", "always=['rule-two']\n"),
                ("notes/rule-two.md", "rule"),
            ],
        ],
        &[("notes/rule.md", "rule, edited")],
        true,
    );
    let named = |set: &str| sets.get(set).map(|text| text.contains("\"rule\""));
    assert_eq!(named("sets/common.toml"), Some(true), "{sets:?}");
    assert_eq!(named("sets/work.toml"), Some(false), "{sets:?}");
    assert_eq!(named("sets/trip.toml"), Some(false), "{sets:?}");
    assert_eq!(named("sets/home.toml"), None, "{sets:?}");
}

#[test]
fn deleting_an_edited_entry_takes_it_out_of_the_sets_the_edit_added() {
    let sets = sets_after(
        &[
            ("notes/rule.md", "rule"),
            ("sets/common.toml", "always=['rule']\n"),
            ("sets/work.toml", "title='Work'\n"),
        ],
        &["notes/rule.md"],
        &[&[("sets/common.toml", "always=[]\n")]],
        &[
            ("notes/rule.md", "rule, edited"),
            ("sets/work.toml", "title='Work'\nalways=['rule']\n"),
        ],
        false,
    );
    assert!(!sets.values().any(|text| text.contains("rule")), "{sets:?}");
}

#[test]
fn separately_valid_changes_may_form_an_invalid_merged_tree() {
    let a = Device::source(&[("notes/a.md", "original")]);
    let b = Device::join(&a.remote());
    let marker = format!(
        "id='a'\nprevious='{}'\n",
        digest_record("notes/a.md", "original")
    );
    a.edit(&[
        ("notes/a.md", "<remove>"),
        ("deleted/notes/a.toml", &marker),
    ]);
    a.push();
    let local = b.edit(&[("sets/common.toml", "always=['a']")]);
    let plan = b.fetch().unwrap();
    assert!(plan.conflicts().is_empty());
    assert_eq!(b.integrate(&plan).unwrap_err().code, "invalid_format_v1");
    assert_eq!(b.head(), local);
    assert_eq!(fs::read(b.active.join("notes/a.md")).unwrap(), b"original");
}

#[test]
fn unintegrated_objects_are_never_checkout_candidates() {
    let a = Device::source(&[]);
    let b = Device::new();
    b.connect(&a.remote());
    let p = b.fetch().unwrap();
    assert_eq!(
        b.s.checkout(&b.lock(), &b.active, p.remote())
            .unwrap_err()
            .code,
        "blocked"
    );
    assert!(!b.active.exists());
}

#[test]
fn unsafe_remote_entries_and_bad_attributes_fail_before_first_checkout() {
    let a = Device::source(&[]);
    let b = Device::new();
    b.connect(&a.remote());
    let secret = ["gh", "p_aB3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dE3fG5"].concat();
    let private = b.guard.home().join("private").display().to_string();
    for (path, bytes, mode) in [
        ("unexpected.txt", "x", "100644"),
        (".gitattributes", "*.md filter=bad\n", "100644"),
        ("skills/paper/.gitattributes", "*.md -text\n", "100644"),
        ("notes/bad.md", "relative-link", "120000"),
        ("notes/bad.md", "not a script", "100755"),
        ("notes/bad.md", secret.as_str(), "100644"),
        ("notes/bad.md", private.as_str(), "100644"),
        ("sets/common.toml", "always=['absent']", "100644"),
    ] {
        raw(&a.remote(), path, bytes.as_bytes(), mode);
        let err = b.fetch().unwrap_err();
        assert_eq!(err.code, "scan_rejected", "{path}");
        assert!(!format!("{err:?}").contains(&secret));
        assert!(!format!("{err:?}").contains(&private));
        assert_eq!(b.s.head().unwrap(), None);
        assert!(!b.active.exists());
        git(
            &a.remote(),
            &["update-ref", "refs/heads/main", &a.head()],
            None,
        );
    }
    raw(&a.remote(), "continuo.toml", b"format=2", "100644");
    assert_eq!(b.fetch().unwrap_err().code, "invalid_format_v1");
}

#[test]
fn trusted_remote_cannot_rewind_disappear_or_graft_another_root() {
    let a = Device::source(&[("notes/a.md", "new")]);
    let tip = a.head();
    let earlier = a.s.parents(&tip).unwrap().remove(0);
    let r = a.remote();
    git(&r, &["update-ref", "refs/heads/main", &earlier], None);
    assert_eq!(a.fetch().unwrap_err().code, "push_rejected");
    assert_eq!(a.s.push(&a.lock()).unwrap_err().code, "push_rejected");
    git(&r, &["update-ref", "-d", "refs/heads/main"], None);
    assert_eq!(a.fetch().unwrap_err().code, "push_rejected");
    assert_eq!(a.s.push(&a.lock()).unwrap_err().code, "push_rejected");
    let tree = git(&r, &["rev-parse", &format!("{tip}^{{tree}}")], None);
    let foreign = git(&r, &["commit-tree", &tree, "-m", "unrelated root"], None);
    git(&r, &["update-ref", "refs/heads/main", &foreign], None);
    assert_eq!(a.fetch().unwrap_err().code, "push_rejected");
    let graft = git(
        &r,
        &[
            "commit-tree",
            &tree,
            "-p",
            &tip,
            "-p",
            &foreign,
            "-m",
            "two roots",
        ],
        None,
    );
    git(&r, &["update-ref", "refs/heads/main", &graft], None);
    assert_eq!(a.fetch().unwrap_err().code, "repo_mismatch");
    assert_eq!(a.head(), tip);
}

#[test]
fn changing_library_id_even_temporarily_is_rejected() {
    let a = Device::source(&[]);
    let original = a.show("continuo.toml");
    let header = format!(
        "format=1\nrepo_id='{}'\ncommon='common'\n",
        uuid::Uuid::new_v4()
    );
    raw(&a.remote(), "continuo.toml", header.as_bytes(), "100644");
    assert_eq!(a.fetch().unwrap_err().code, "repo_mismatch");
    raw(&a.remote(), "continuo.toml", original.as_bytes(), "100644");
    assert_eq!(a.fetch().unwrap_err().code, "repo_mismatch");
}

#[test]
fn ambiguous_merge_bases_are_never_chosen_by_timestamp() {
    let a = Device::source(&[]);
    let base = a.head();
    let tree = git(a.s.dir(), &["rev-parse", "main^{tree}"], None);
    let oid = |args: &[&str]| git(a.s.dir(), args, None);
    let first = oid(&["commit-tree", &tree, "-p", &base, "-m", "first"]);
    let second = oid(&["commit-tree", &tree, "-p", &base, "-m", "second"]);
    let one = oid(&[
        "commit-tree",
        &tree,
        "-p",
        &first,
        "-p",
        &second,
        "-m",
        "merge one",
    ]);
    let two = oid(&[
        "commit-tree",
        &tree,
        "-p",
        &second,
        "-p",
        &first,
        "-m",
        "merge two",
    ]);
    oid(&["update-ref", "refs/heads/main", &one]);
    oid(&[
        "push",
        a.remote().to_str().unwrap(),
        &format!("{two}:refs/heads/main"),
    ]);
    assert_eq!(a.fetch().unwrap_err().code, "blocked");
    assert_eq!(a.head(), one);
}

#[test]
fn both_parents_and_the_actual_remote_are_rechecked_during_merge() {
    fn swap(dir: &Path, step: &str) {
        if step == "merge:prepared" {
            git(dir, &["update-ref", "refs/continuo/incoming", "main"], None);
        }
    }
    fn advance(dir: &Path, step: &str) {
        if step == "merge:validated" {
            raw(dir, "notes/race.md", b"late", "100644");
        }
    }
    let a = Device::source(&[]);
    let b = Device::join(&a.remote());
    let old = b.head();
    a.edit(&[("notes/theirs.md", "theirs")]);
    a.push();
    let local = b.edit(&[("notes/mine.md", "mine")]);
    for hook in [swap as fn(&Path, &str), advance] {
        let preview = b.fetch().unwrap();
        let err =
            b.s.clone()
                .with_hook(hook)
                .integrate(
                    &b.lock(),
                    &preview,
                    &Drafts::new(),
                    &BTreeMap::new(),
                    None,
                    &pause,
                )
                .unwrap_err();
        assert_eq!(err.code, "plan_changed");
        assert_eq!(b.s.worktree_head(&b.active).unwrap(), Some(old.clone()));
    }
    assert_eq!(b.s.parents(&b.head()).unwrap(), [local]);
    let preview = b.fetch().unwrap();
    a.edit(&[("notes/next.md", "later")]);
    a.push();
    assert_eq!(b.integrate(&preview).unwrap_err().code, "plan_changed");
}

#[test]
fn stale_manifest_and_recipient_change_pause_before_ordinary_conflicts() {
    let a = Device::source(&[("notes/a.md", "old")]);
    let b = Device::join(&a.remote());
    let local = b.edit(&[("notes/a.md", "local")]);
    let ciphertext = "age-encryption.org/v1\nfixture";
    let manifest = |generation| {
        format!(
            "[[files]]\npath='secrets/ink.age'\ngeneration={generation}\nsha256='{}'\n",
            sha256_hex(ciphertext.as_bytes())
        )
    };
    let list = "generation=1\nrecovery='fixture'\ndevices=[]";
    let head = a.edit(&[
        ("notes/a.md", "remote"),
        ("secrets/recipients.toml", list),
        ("secrets/manifest.toml", &manifest(1)),
        ("secrets/recovery-key.age", ciphertext),
        ("secrets/ink.age", ciphertext),
    ]);
    assert_eq!(a.s.push(&a.lock()).unwrap_err().code, "blocked");
    a.s.push_checked(&a.lock(), &head, None, &|review| {
        assert!(review.publishing && review.sensitive_outgoing);
        assert_eq!(review.local_list.as_ref().unwrap().generation, 1);
        assert!(review.remote_list.is_none());
        Ok(())
    })
    .unwrap();
    assert_eq!(b.fetch().unwrap_err().code, "blocked");
    let err =
        b.s.fetch_incoming(&b.lock(), &Drafts::new(), &|review| {
            assert!(!review.publishing);
            assert_eq!(review.remote, Some(head.as_str()));
            assert_eq!(
                review.remote_list.as_ref().unwrap().sha256,
                sha256_hex(list.as_bytes())
            );
            Err(Code::Blocked.err("revocation takes precedence"))
        })
        .unwrap_err();
    assert_eq!(err.message, "revocation takes precedence");
    assert_eq!(b.head(), local);
    let conflicts =
        b.s.fetch_incoming(&b.lock(), &Drafts::new(), &|_| Ok(()))
            .unwrap();
    assert!(conflicts.conflicts().contains("notes/a"));
    raw(
        a.s.dir(),
        "secrets/manifest.toml",
        manifest(2).as_bytes(),
        "100644",
    );
    assert_eq!(
        a.s.push_checked(&a.lock(), &a.head(), None, &|_| panic!(
            "must validate the manifest first"
        ))
        .unwrap_err()
        .code,
        "scan_rejected"
    );
    assert_eq!(git(&a.remote(), &["rev-parse", "main"], None), head);
}

#[test]
fn same_generation_different_lists_and_hidden_sensitive_commits_do_not_publish() {
    let a = Device::source(&[]);
    let list = "generation=1\nrecovery='first'\ndevices=[]";
    let head = a.edit(&[
        ("secrets/recipients.toml", list),
        ("secrets/manifest.toml", ""),
        ("secrets/recovery-key.age", "age-encryption.org/v1\nfake"),
    ]);
    a.s.push_checked(&a.lock(), &head, None, &|_| Ok(()))
        .unwrap();
    a.edit(&[(
        "secrets/recipients.toml",
        "generation=1\nrecovery='second'\ndevices=[]",
    )]);
    assert_eq!(a.fetch().unwrap_err().code, "blocked");
    assert_eq!(a.s.push(&a.lock()).unwrap_err().code, "blocked");
    a.edit(&[("secrets/recipients.toml", list)]);
    assert_eq!(a.s.push(&a.lock()).unwrap_err().code, "blocked");
    assert_eq!(git(&a.remote(), &["rev-parse", "main"], None), head);
}

#[test]
fn quarantined_history_is_rebuilt_from_exact_reviewed_bytes_only() {
    let a = Device::source(&[]);
    let old = a.head();
    let fake = ["gh", "p_aB3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dE3fG5"].concat();
    let leak = raw(a.s.dir(), "notes/leak.md", fake.as_bytes(), "100644");
    let polluted = a.edit(&[
        ("notes/leak.md", "<remove>"),
        ("notes/extra.md", "unreviewed"),
    ]);
    let err = a.s.push(&a.lock()).unwrap_err();
    assert_eq!(err.code, "scan_rejected");
    assert!(!format!("{err:?}").contains(&fake));
    let quarantine = format!("refs/continuo/quarantine/{polluted}");
    assert_eq!(git(a.s.dir(), &["rev-parse", &quarantine], None), polluted);
    let approved = a.changes(&old, &[("notes/paper.md", "clean")]);
    let proof = approve(&a.s.rebuild_binding(&a.lock(), &approved).unwrap());
    let other = a.changes(&old, &[("notes/paper.md", "changed")]);
    assert_eq!(
        a.s.rebuild(&a.lock(), &other, &proof).unwrap_err().code,
        "confirmation_stale"
    );
    let unsafe_delta = a.changes(&old, &[("notes/paper.md", &fake)]);
    let unsafe_proof = approve(&a.s.rebuild_binding(&a.lock(), &unsafe_delta).unwrap());
    assert_eq!(
        a.s.rebuild(&a.lock(), &unsafe_delta, &unsafe_proof)
            .unwrap_err()
            .code,
        "scan_rejected"
    );
    assert_eq!(a.head(), polluted);
    let clean = a.s.rebuild(&a.lock(), &approved, &proof).unwrap();
    assert_eq!(a.s.parents(&clean).unwrap(), [old]);
    assert_eq!(a.s.show(&clean, "notes/extra.md").unwrap(), None);
    a.push();
    assert_eq!(git(&a.remote(), &["rev-parse", "main"], None), clean);
    assert!(!git(&a.remote(), &["rev-list", "--all"], None).contains(&leak));
    assert!(git(&a.remote(), &["for-each-ref", "refs/continuo"], None).is_empty());
}

#[test]
fn local_paths_and_credentials_never_reach_objects_or_errors() {
    let d = Device::new();
    d.init();
    let private = d.guard.home().join("paper/notes").display().to_string();
    let fake = ["gh", "p_aB3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dE3fG5"].concat();
    let objects = || git(d.s.dir(), &["count-objects", "-v"], None);
    let previous = objects();
    for value in [private, fake] {
        let changes = d.changes(&d.head(), &[("notes/a.md", &value)]);
        let err = d.s.commit(&d.lock(), &changes).unwrap_err();
        assert_eq!(err.code, "scan_rejected");
        assert!(!format!("{err:?}").contains(&value));
        assert_eq!(objects(), previous);
    }
}

#[test]
fn resume_init_requires_matching_header_approved_remote_and_unedited_worktree() {
    let d = Device::new();
    let id = uuid::Uuid::new_v4().to_string();
    let head = d.s.resume_init(&d.lock(), &d.active, &id, None).unwrap();
    assert_eq!(
        d.s.resume_init(&d.lock(), &d.active, &id, None).unwrap(),
        head
    );
    assert_eq!(
        d.s.resume_init(
            &d.lock(),
            &d.active,
            &uuid::Uuid::new_v4().to_string(),
            None
        )
        .unwrap_err()
        .code,
        "repo_mismatch"
    );
    bare(&d.remote());
    let url = d.remote();
    let url = url.to_str().unwrap();
    d.s.set_remote(&d.lock(), url).unwrap();
    assert_eq!(
        d.s.resume_init(&d.lock(), &d.active, &id, None)
            .unwrap_err()
            .code,
        "blocked"
    );
    assert_eq!(
        d.s.resume_init(&d.lock(), &d.active, &id, Some(url))
            .unwrap(),
        head
    );
    fs::write(d.active.join("continuo.toml"), "manual").unwrap();
    assert_eq!(
        d.s.resume_init(&d.lock(), &d.active, &id, Some(url))
            .unwrap_err()
            .code,
        "external_change"
    );
    assert_eq!(fs::read(d.active.join("continuo.toml")).unwrap(), b"manual");
    fs::write(d.paths.repo_state(), "already claimed").unwrap();
    assert_eq!(
        d.s.resume_init(&d.lock(), &d.active, &id, Some(url))
            .unwrap_err()
            .code,
        "already_exists"
    );
}

#[test]
fn replacing_a_directory_and_switching_addresses_need_new_bound_approvals() {
    let a = Device::source(&[]);
    let first = a.remote();
    let other = first.with_file_name("replacement.git");
    bare(&other);
    let plan =
        a.s.preview_remote(&a.lock(), other.to_str().unwrap())
            .unwrap();
    let proof = approve(plan.binding());
    fs::rename(&other, first.with_file_name("moved.git")).unwrap();
    bare(&other);
    assert_eq!(
        a.s.approve_remote(&a.lock(), &plan, &proof)
            .unwrap_err()
            .code,
        "confirmation_stale"
    );
    assert_eq!(
        a.s.set_remote(&a.lock(), other.to_str().unwrap())
            .unwrap_err()
            .code,
        "needs_local_confirmation"
    );
    a.connect(&other);
    a.push();
    assert_eq!(git(&other, &["rev-parse", "main"], None), a.head());
    a.connect(&first);
    let moved = first.with_file_name("original.git");
    fs::rename(&first, &moved).unwrap();
    bare(&first);
    assert_eq!(a.s.push(&a.lock()).unwrap_err().code, "blocked");
    assert_eq!(a.fetch().unwrap_err().code, "blocked");
    assert!(git(&first, &["for-each-ref"], None).is_empty());
    // Changing addresses and back cannot erase the history anchor.
    a.connect(&first);
    assert_eq!(a.s.push(&a.lock()).unwrap_err().code, "push_rejected");
}

#[test]
fn github_requires_private_visibility_or_manual_attestation_and_rechecks_provider_id() {
    let d = Device::new();
    d.init();
    let url = "https://github.com/fictional-owner/fictional-repo.git";
    let visible =
        d.s.clone()
            .with_visibility_probe(|_| Ok(Visibility::Public));
    assert!(matches!(visible.preview_remote(&d.lock(),url),Err(e) if e.code=="blocked"));
    let unknown =
        d.s.clone()
            .with_visibility_probe(|_| Ok(Visibility::Unknown));
    let plan = unknown.preview_remote(&d.lock(), url).unwrap();
    assert!(plan.needs_privacy_attestation().is_some());
    let proof = approve(plan.binding());
    let private = d.s.clone().with_visibility_probe(|slug| {
        assert_eq!(slug, "fictional-owner/fictional-repo");
        Ok(Visibility::Private {
            repository_id: "fictional-1".into(),
        })
    });
    assert_eq!(
        private
            .approve_remote(&d.lock(), &plan, &proof)
            .unwrap_err()
            .code,
        "confirmation_stale"
    );
    let plan = private.preview_remote(&d.lock(), url).unwrap();
    assert_eq!(plan.needs_privacy_attestation(), None);
    private
        .approve_remote(&d.lock(), &plan, &approve(plan.binding()))
        .unwrap();
    let changed = d.s.clone().with_visibility_probe(|_| {
        Ok(Visibility::Private {
            repository_id: "fictional-2".into(),
        })
    });
    assert_eq!(changed.push(&d.lock()).unwrap_err().code, "blocked");
    assert_eq!(visible.push(&d.lock()).unwrap_err().code, "blocked");
    // Approved by its ID: an answer that did not come is not another repository, and never
    // the approval of an earlier day.
    let probes: [(fn(&str) -> continuo_core::Result<Visibility>, _, _); 5] = [
        (
            |_| Ok(Visibility::Unreachable),
            "git_failed",
            "remote_unreachable",
        ),
        (
            |_| Ok(Visibility::Unknown),
            "git_failed",
            "remote_unverified",
        ),
        (|_| Ok(Visibility::SignedOut), "blocked", "github_login"),
        (
            |_| Ok(Visibility::NoProgram),
            "blocked",
            "github_cli_missing",
        ),
        (
            |_| Ok(Visibility::NotVisible),
            "blocked",
            "repository_not_visible",
        ),
    ];
    for (probe, code, reason) in probes {
        let e =
            d.s.clone()
                .with_visibility_probe(probe)
                .push(&d.lock())
                .unwrap_err();
        assert_eq!(e.code, code, "{e}");
        assert_eq!(e.details.unwrap()["reason"], reason);
    }
    assert!(
        matches!(unknown.preview_remote(&d.lock(),"https://github.com/owner/../foo"),Err(e) if e.code=="blocked")
    );
}

#[test]
fn git_url_rewrites_cannot_redirect_publication() {
    let d = Device::source(&[]);
    let elsewhere = d.remote().with_file_name("elsewhere.git");
    bare(&elsewhere);
    let configured = d.remote();
    for key in ["pushInsteadOf", "insteadOf"] {
        let rule = format!("url.{}.{key}", elsewhere.display());
        git(
            d.s.dir(),
            &["config", &rule, configured.to_str().unwrap()],
            None,
        );
        assert_eq!(d.s.push(&d.lock()).unwrap_err().code, "blocked");
        git(d.s.dir(), &["config", "--unset", &rule], None);
        assert!(git(&elsewhere, &["for-each-ref"], None).is_empty());
    }
}

#[cfg(unix)]
#[test]
fn cleanup_stays_under_the_pinned_directory_when_parent_is_replaced() {
    use std::os::unix::fs::symlink;
    fn swap(dir: &Path, step: &str) {
        if step != "recover:pinned" {
            return;
        }
        let root = dir.parent().unwrap();
        fs::rename(root.join("state"), root.join("old-state")).unwrap();
        symlink(root.join("outside"), root.join("state")).unwrap();
    }
    let d = Device::new();
    let state = d.paths.git_state();
    let outside = d.paths.config_dir().join("outside/git");
    for dir in [&state, &outside] {
        fs::create_dir_all(dir.join("tree-1/notes")).unwrap();
        fs::write(dir.join("tree-1/notes/data"), "keep").unwrap();
        fs::write(dir.join("index-1"), "keep").unwrap();
        fs::write(dir.join("remote.json"), "trusted").unwrap();
    }
    symlink(&outside, state.join("tree-1/link")).unwrap();
    d.s.clone().with_hook(swap).recover(&d.lock()).unwrap();
    let pinned = d.paths.config_dir().join("old-state/git");
    assert!(!pinned.join("tree-1").exists());
    assert!(!pinned.join("index-1").exists());
    assert_eq!(fs::read(pinned.join("remote.json")).unwrap(), b"trusted");
    assert_eq!(
        fs::read(outside.join("tree-1/notes/data")).unwrap(),
        b"keep"
    );
    assert_eq!(fs::read(outside.join("index-1")).unwrap(), b"keep");
}

#[test]
fn damaged_pending_import_must_be_verified_or_explicitly_abandoned() {
    let d = Device::new();
    let id = d.init();
    d.checkout();
    let parent = d.head();
    let reviewed = d.edit(&[("notes/a.md", "reviewed")]);
    let later = d.edit(&[("notes/b.md", "later")]);
    let dir = d.paths.import_state();
    fs::create_dir_all(&dir).unwrap();
    let pending = dir.join("pending.toml");
    let record=format!("repo_id='{id}'\nparent='{parent}'\ncommit='{reviewed}'\npreview='fixture'\nagent='codex'\nroot='~/fixture'\n[[files]]\npath='notes/a.md'\nsha256='{}'\nexecutable=false\n",sha256_hex(b"reviewed"));
    fs::write(&pending, &record).unwrap();
    let preview = |action| d.s.preview_repair(&d.lock(), &d.active, &id, action);
    let plan = preview(Repair::ResumeImport).unwrap();
    let proof = approve(plan.binding());
    assert_eq!(plan.target(), reviewed);
    fs::write(&pending, record.replace("false", "true")).unwrap();
    assert_eq!(
        d.s.repair(&d.lock(), &plan, &proof).unwrap_err().code,
        "blocked"
    );
    assert_eq!(d.head(), later);
    let abandon = preview(Repair::Abandon).unwrap();
    assert!(abandon.abandoned_record().is_some());
    fs::write(&pending, &record).unwrap();
    assert_eq!(
        d.s.repair(&d.lock(), &abandon, &approve(abandon.binding()))
            .unwrap_err()
            .code,
        "confirmation_stale"
    );
    d.s.repair(&d.lock(), &plan, &proof).unwrap();
    assert_eq!(d.head(), reviewed);
    assert_eq!(fs::read_to_string(&pending).unwrap(), record);
    let saved = format!("refs/continuo/quarantine/{later}");
    assert_eq!(git(d.s.dir(), &["rev-parse", &saved], None), later);
    let plan = preview(Repair::Abandon).unwrap();
    fs::write(d.active.join("local.txt"), "preserve").unwrap();
    d.s.repair(&d.lock(), &plan, &approve(plan.binding()))
        .unwrap();
    assert_eq!(d.head(), parent);
    assert_eq!(fs::read(d.active.join("local.txt")).unwrap(), b"preserve");
    assert!(!d.active.join("notes").exists());
}

#[test]
fn no_record_can_review_main_without_applying_it_but_cannot_abandon_published_history() {
    let d = Device::source(&[]);
    let id = toml::from_str::<toml::Table>(&d.show("continuo.toml")).unwrap()["repo_id"]
        .as_str()
        .unwrap()
        .to_owned();
    d.checkout();
    let main = d.edit(&[("notes/a.md", "requires review")]);
    let plan =
        d.s.preview_repair(&d.lock(), &d.active, &id, Repair::ReviewMain)
            .unwrap();
    assert_eq!(
        d.s.repair(&d.lock(), &plan, &approve(plan.binding()))
            .unwrap(),
        main
    );
    assert!(!d.active.join("notes").exists());
    d.push();
    assert_eq!(
        d.s.preview_repair(&d.lock(), &d.active, &id, Repair::Abandon)
            .unwrap_err()
            .code,
        "blocked"
    );
}

#[test]
fn invalid_tombstones_do_not_advance_the_trusted_baseline() {
    let a = Device::source(&[("notes/a.md", "original")]);
    let original = a.head();
    let marker = format!("id='a'\nprevious='{}'\n", sha256_hex(b"wrong"));
    raw(
        &a.remote(),
        "deleted/notes/a.toml",
        marker.as_bytes(),
        "100644",
    );
    assert_eq!(a.fetch().unwrap_err().code, "scan_rejected");
    git(
        &a.remote(),
        &["update-ref", "refs/heads/main", &original],
        None,
    );
    let missing = a.edit(&[("notes/a.md", "<remove>")]);
    git(
        a.s.dir(),
        &[
            "push",
            a.remote().to_str().unwrap(),
            &format!("{missing}:refs/heads/main"),
        ],
        None,
    );
    let e = a.fetch().unwrap_err();
    assert_eq!(e.code, "scan_rejected");
    assert_eq!(e.details.unwrap()["slips"][0]["kind"], "removed");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(
            &fs::read(a.paths.git_state().join("remote.json")).unwrap()
        )
        .unwrap()["commit"],
        original
    );
}

#[test]
fn reviewed_join_tip_may_not_be_substituted_before_first_validation() {
    let a = Device::source(&[]);
    let b = Device::new();
    b.connect(&a.remote());
    let tree = git(&a.remote(), &["rev-parse", "main^{tree}"], None);
    let other = git(
        &a.remote(),
        &[
            "commit-tree",
            &tree,
            "-m",
            "identical tree in another history",
        ],
        None,
    );
    git(
        &a.remote(),
        &["update-ref", "refs/heads/main", &other],
        None,
    );
    assert_eq!(b.fetch().unwrap_err().code, "push_rejected");
    assert!(b.s.head().unwrap().is_none());
    assert!(!b.active.exists());
}

#[test]
fn init_resumes_after_record_fsync_before_remote_config_without_adopting_another_url() {
    let d = Device::new();
    let id = d.init();
    let initial = d.head();
    let remote = d.remote();
    bare(&remote);
    let url = remote.to_str().unwrap();
    d.s.set_remote(&d.lock(), url).unwrap();
    git(d.s.dir(), &["config", "--unset", "remote.origin.url"], None);
    assert_eq!(d.s.staged_repo_id().unwrap().as_ref(), Some(&id));
    assert_eq!(
        d.s.resume_init(&d.lock(), &d.active, &id, None)
            .unwrap_err()
            .code,
        "blocked"
    );
    assert!(!d.active.exists());
    assert_eq!(
        d.s.resume_init(&d.lock(), &d.active, &id, Some(url))
            .unwrap(),
        initial
    );
    assert_eq!(d.s.remote().unwrap().as_deref(), Some(url));
}

#[test]
fn ignored_untracked_and_assume_unchanged_edits_cannot_be_overwritten() {
    let a = Device::source(&[("notes/a.md", "old")]);
    a.checkout();
    let old = a.head();
    let new = a.edit(&[("notes/a.md", "new"), ("notes/b.md", "new")]);
    let exclude = a.s.dir().join("info/exclude");
    fs::create_dir_all(exclude.parent().unwrap()).unwrap();
    fs::write(&exclude, "notes/b.md\n").unwrap();
    let hidden = a.active.join("notes/b.md");
    fs::write(&hidden, "invisible").unwrap();
    assert_eq!(
        a.s.checkout(&a.lock(), &a.active, &new).unwrap_err().code,
        "external_change"
    );
    assert_eq!(fs::read(&hidden).unwrap(), b"invisible");
    fs::remove_file(&hidden).unwrap();
    git(
        &a.active,
        &["update-index", "--assume-unchanged", "notes/a.md"],
        None,
    );
    fs::write(a.active.join("notes/a.md"), "manual").unwrap();
    assert_eq!(
        a.s.checkout(&a.lock(), &a.active, &new).unwrap_err().code,
        "external_change"
    );
    assert_eq!(a.s.worktree_head(&a.active).unwrap(), Some(old));
    assert_eq!(fs::read(a.active.join("notes/a.md")).unwrap(), b"manual");
}

#[test]
fn nonoverlapping_drafts_keep_their_own_base_and_are_never_published() {
    let a = Device::source(&[]);
    let b = Device::join(&a.remote());
    let drafts = Drafts::from([("notes/draft.md".into(), "unpublished-version".into())]);
    let remote = a.edit(&[("notes/new.md", "arrived")]);
    a.push();
    let plan = b.s.fetch_incoming(&b.lock(), &drafts, &pause).unwrap();
    assert!(plan.overlapping_drafts().is_empty());
    let mut next = drafts.clone();
    next.insert("notes/draft.md".into(), "newer-version".into());
    assert_eq!(
        b.s.integrate(&b.lock(), &plan, &next, &BTreeMap::new(), None, &pause)
            .unwrap_err()
            .code,
        "plan_changed"
    );
    assert_eq!(
        b.s.integrate(&b.lock(), &plan, &drafts, &BTreeMap::new(), None, &pause)
            .unwrap(),
        remote
    );
    assert!(b.s.show(&b.head(), "notes/draft.md").unwrap().is_none());
    assert!(!b.s.push(&b.lock()).unwrap().updated);
    assert_eq!(drafts["notes/draft.md"], "unpublished-version");
}
