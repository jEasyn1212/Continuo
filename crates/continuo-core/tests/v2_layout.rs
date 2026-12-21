//! B2 · layouts and this machine's choices: expansion, priorities, missing variables, a deleted
//! layout, switching with a preview, and cleanup only when the last reader leaves.
//! Every test copies the fictional sample repository into a temporary directory.
// D1 registers `compose`; until then the exact module is compiled here, as `v2_b1.rs` does.
use continuo_core::{format_v1, v2, Result};
#[path = "../src/v2/compose/mod.rs"]
#[allow(dead_code)]
mod compose;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use tempfile::TempDir;
use v2::{
    contract::{
        EffectKind, EntryKind, Fragment, FragmentSource, Layer, Ownership, RepoEntry,
        ResolvedTarget, SkillInstall,
    },
    layout::single::{
        self, expand, expand_layout, increment, list, preview_switch, retire, select,
        select_in_local, Expansion, LayoutState, Role, Rules, Selection, Status,
    },
    library::Library,
};

fn visit(root: &Path, dir: &Path, f: &mut impl FnMut(&str, &Path)) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            visit(root, &path, f);
        } else {
            f(path.strip_prefix(root).unwrap().to_str().unwrap(), &path);
        }
    }
}

struct Repo {
    dir: TempDir,
    home: PathBuf,
    lib: Library,
    entries: BTreeMap<String, RepoEntry>,
}

impl Repo {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/format-v1/sample-repo");
        visit(&fixture, &fixture, &mut |path, file| {
            let dest = dir.path().join("repo").join(path);
            fs::create_dir_all(dest.parent().unwrap()).unwrap();
            fs::copy(file, dest).unwrap();
        });
        let home = dir.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let root = dir.path().join("repo");
        let lib = Library::open(&root).unwrap();
        let mut repo = Self {
            dir,
            home,
            lib,
            entries: BTreeMap::new(),
        };
        repo.approve();
        repo
    }

    fn root(&self) -> PathBuf {
        self.dir.path().join("repo")
    }

    /// Whatever is in the tree now becomes the approved inventory.
    fn approve(&mut self) {
        let root = self.root();
        let mut entries = BTreeMap::new();
        visit(&root, &root, &mut |path, file| {
            entries.insert(
                path.to_owned(),
                RepoEntry::of(&fs::read(file).unwrap(), false),
            );
        });
        self.entries = entries;
    }

    /// Write a file and approve it, as a reviewed commit would.
    fn commit(&mut self, path: &str, text: &str) {
        self.write(path, text);
        self.approve();
    }

    /// Write a file without approving it: a hand edit or an untracked file.
    fn write(&self, path: &str, text: &str) {
        let dest = self.root().join(path);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(dest, text).unwrap();
    }

    fn remove(&mut self, path: &str) {
        fs::remove_file(self.root().join(path)).unwrap();
        self.approve();
    }

    fn view(&self) -> Result<v2::library::Reviewed<'_>> {
        self.lib.reviewed(&self.entries)
    }

    fn expand(&self, selection: &Selection) -> Result<Expansion> {
        expand(&self.view()?, &self.home, selection, &Rules::default())
    }

    fn expand_layout(&self, layout: &str, selection: &Selection) -> Result<Expansion> {
        expand_layout(
            &self.view()?,
            layout,
            &self.home,
            selection,
            &Rules::default(),
        )
    }
}

fn fixture_local() -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/format-v1/local.toml"),
    )
    .unwrap()
}

fn ids(expansion: &Expansion) -> Vec<&str> {
    expansion.landings.iter().map(|l| l.id.as_str()).collect()
}

fn target<'a>(expansion: &'a Expansion, id: &str) -> &'a ResolvedTarget {
    expansion
        .get(id)
        .unwrap_or_else(|| panic!("no landing {id}"))
        .target
        .as_ref()
        .unwrap()
}

fn source(id: &str, layer: Layer) -> FragmentSource {
    FragmentSource {
        kind: EntryKind::Note,
        id: id.into(),
        layer,
        sha256: "0".repeat(64),
    }
}

fn region(locator: Option<&str>, entry: &str, readers: &[&str], digest: &str) -> Fragment {
    Fragment {
        locator: locator.map(str::to_owned),
        sources: vec![source(entry, Layer::Common)],
        readers: readers.iter().map(|r| (*r).into()).collect(),
        sha256: Some(digest.into()),
    }
}

/// What the writer records after `mini-daily` was applied: seven landings, one shared skill
/// resource read by all of Codex, and one only the work profile reads.
fn applied_mini_daily(home: &Path) -> Ownership {
    let block = Some("<!-- continuo:start -->");
    let mut own = Ownership::new();
    let mut put = |path: PathBuf, fragment: Fragment| {
        own.entry(path).or_default().push(fragment);
    };
    let studio = home.join("paper-lab");
    put(
        studio.join("cc-desk/CLAUDE.md"),
        region(block, "labels", &["claude-work"], "a1"),
    );
    put(
        studio.join("cc-trip/CLAUDE.md"),
        region(block, "labels", &["claude-personal"], "a2"),
    );
    put(
        studio.join("cx/AGENTS.md"),
        region(block, "labels", &["codex"], "a3"),
    );
    put(
        studio.join("cx/work.config.toml"),
        region(
            Some("/developer_instructions"),
            "catalog",
            &["codex/work"],
            "a4",
        ),
    );
    put(
        studio.join("cx/personal.config.toml"),
        region(
            Some("/developer_instructions"),
            "scrapbook",
            &["codex/personal"],
            "a5",
        ),
    );
    put(
        studio.join("hm/SOUL.md"),
        region(block, "catalog", &["hermes-work"], "a6"),
    );
    put(
        studio.join("hm/profiles/postcards/SOUL.md"),
        region(block, "scrapbook", &["hermes-personal"], "a7"),
    );
    let shared = home.join(".agents/skills");
    put(
        shared.join("palette"),
        region(
            None,
            "palette",
            &["codex", "codex/work", "codex/personal"],
            "b1",
        ),
    );
    put(
        shared.join("captions"),
        region(None, "captions", &["codex/work"], "b2"),
    );
    own
}

#[test]
fn five_bindings_expand_to_seven_landings_with_this_machines_choices() {
    let repo = Repo::new();
    let selection = Selection::from_local_toml(&fixture_local()).unwrap();
    let expansion = repo.expand(&selection).unwrap();
    assert_eq!(expansion.state, LayoutState::Active);
    assert_eq!(
        ids(&expansion),
        [
            "claude-work",
            "claude-personal",
            "codex",
            "codex/personal",
            "codex/work",
            "hermes-work",
            "hermes-personal",
        ]
    );
    assert!(expansion
        .landings
        .iter()
        .all(|l| l.status == Status::Ready && l.target.is_some()));
    // The sample `local.toml` moves `studio` to `~/paper-demo`.
    let demo = repo.home.join("paper-demo");
    for (id, rel) in [
        ("claude-work", "cc-desk"),
        ("claude-personal", "cc-trip"),
        ("codex", "cx"),
        ("codex/work", "cx"),
        ("codex/personal", "cx"),
        ("hermes-work", "hm"),
        ("hermes-personal", "hm"),
    ] {
        assert_eq!(target(&expansion, id).home, demo.join(rel), "{id}");
        assert_eq!(target(&expansion, id).layout, "mini-daily");
    }
    // Personas and native profiles follow the bindings.
    let persona = |id| target(&expansion, id).persona.clone();
    assert_eq!(persona("claude-work").as_deref(), Some("work"));
    assert_eq!(persona("claude-personal").as_deref(), Some("personal"));
    assert_eq!(persona("codex"), None);
    assert_eq!(persona("codex/work").as_deref(), Some("work"));
    assert_eq!(persona("codex/personal").as_deref(), Some("personal"));
    assert_eq!(persona("hermes-work").as_deref(), Some("work"));
    assert_eq!(persona("hermes-personal").as_deref(), Some("personal"));
    assert_eq!(
        target(&expansion, "codex/work").native_profile.as_deref(),
        Some("work")
    );
    assert_eq!(
        target(&expansion, "hermes-personal")
            .native_profile
            .as_deref(),
        Some("postcards")
    );
    assert_eq!(target(&expansion, "codex").native_profile, None);
    // Roles.
    assert_eq!(expansion.get("codex").unwrap().role, Role::ProfileRoot);
    assert_eq!(
        expansion.get("codex/work").unwrap().role,
        Role::ProfileIncrement {
            profile: "work".into(),
            root: "codex".into()
        }
    );
    assert_eq!(expansion.get("claude-work").unwrap().role, Role::Whole);
    // The five resource lists are left to `compose`.
    assert!(expansion.landings.iter().all(|l| {
        let t = l.target.as_ref().unwrap();
        t.always.is_empty() && t.on_demand.is_empty() && t.skills.is_empty() && t.mcp.is_empty()
    }));
    // Same inputs, same digest; another choice, another digest.
    assert_eq!(
        expansion.digest().unwrap(),
        repo.expand(&selection).unwrap().digest().unwrap()
    );
    let mut other = selection.clone();
    other.disabled.insert("claude-work".into());
    assert_ne!(
        expansion.digest().unwrap(),
        repo.expand(&other).unwrap().digest().unwrap()
    );
}

#[test]
fn priorities_variables_install_modes_and_personas() {
    let mut repo = Repo::new();
    repo.commit(
        "layouts/order.toml",
        r#"
[vars]
studio = "~/lab"
locale = "zh"
deep = "${var:studio}/deep"

[skills]
install = "symlink"
per_agent = { codex = "copy", hermes = "copy" }

[[targets]]
id = "a"
agent = "codex"
home = "${var:studio}/a"

[[targets]]
id = "b"
agent = "codex"
home = "${var:studio}/b"
install = "symlink"

[[targets]]
id = "c"
agent = "claude-code"
home = "${var:deep}/c"
set = "work"

[[targets]]
id = "d"
agent = "codex"
home = "~/d"
install = "symlink"

[[targets]]
id = "e"
agent = "hermes"
home = "~/e"
install = "symlink"
set = "work"
"#,
    );
    let mut selection = Selection::new("order").unwrap();
    let base = repo.expand(&selection).unwrap();
    let install = |e: &Expansion, id: &str| target(e, id).install;
    // Layout only: per_agent beats the layout default, the binding beats per_agent.
    assert_eq!(install(&base, "a"), SkillInstall::Copy);
    assert_eq!(install(&base, "b"), SkillInstall::Symlink);
    assert_eq!(install(&base, "c"), SkillInstall::Symlink);
    assert_eq!(install(&base, "d"), SkillInstall::Symlink);
    assert_eq!(install(&base, "e"), SkillInstall::Symlink);
    // Nested variables are read through.
    assert_eq!(target(&base, "c").home, repo.home.join("lab/deep/c"));
    assert_eq!(base.vars["locale"], "zh");
    assert_eq!(
        base.vars["deep"],
        repo.home.join("lab/deep").to_str().unwrap()
    );

    // Local choices win over everything else.
    selection.vars.insert("studio".into(), "~/mine".into());
    selection.vars.insert("locale".into(), "en".into());
    selection.install.insert("d".into(), SkillInstall::Copy);
    selection.install.insert("a".into(), SkillInstall::Symlink);
    selection.set_override.insert("c".into(), "personal".into());
    selection.set_override.insert("e".into(), "personal".into());
    let local = repo.expand(&selection).unwrap();
    assert_eq!(target(&local, "a").home, repo.home.join("mine/a"));
    assert_eq!(target(&local, "c").home, repo.home.join("mine/deep/c"));
    assert_eq!(local.vars["locale"], "en");
    assert_eq!(install(&local, "d"), SkillInstall::Copy); // local over the binding
    assert_eq!(install(&local, "a"), SkillInstall::Symlink); // local over per_agent
    assert_eq!(install(&local, "b"), SkillInstall::Symlink);
    assert_eq!(target(&local, "c").persona.as_deref(), Some("personal"));
    assert_eq!(target(&local, "e").persona.as_deref(), Some("personal"));
    // An absolute local override of a variable is allowed, a relative one is not.
    selection.vars.insert("studio".into(), "/srv/lab".into());
    assert_eq!(
        target(&repo.expand(&selection).unwrap(), "a").home,
        Path::new("/srv/lab/a")
    );
    selection
        .vars
        .insert("studio".into(), "relative/lab".into());
    let relative = repo.expand(&selection).unwrap();
    assert!(matches!(
        relative.get("a").unwrap().status,
        Status::Blocked { .. }
    ));

    // No `[skills]` table at all: symlink.
    repo.commit(
        "layouts/plain.toml",
        "[[targets]]\nid = \"x\"\nagent = \"codex\"\nhome = \"~/x\"\n",
    );
    let plain = repo.expand_layout("plain", &Selection::none()).unwrap();
    assert_eq!(install(&plain, "x"), SkillInstall::Symlink);

    // The layout `air-light` sets `install = "copy"` on its binding, which Codex expands to a
    // root and one increment; a local choice for one landing leaves the other alone.
    let mut air = Selection::new("air-light").unwrap();
    air.install
        .insert("codex/personal".into(), SkillInstall::Symlink);
    let air = repo.expand(&air).unwrap();
    assert_eq!(install(&air, "codex"), SkillInstall::Copy);
    assert_eq!(install(&air, "codex/personal"), SkillInstall::Symlink);
}

#[test]
fn a_missing_variable_pauses_only_its_landings_and_nothing_is_written_for_it() {
    let mut repo = Repo::new();
    repo.commit(
        "layouts/needs.toml",
        r#"
[vars]
studio = "~/lab"

[[targets]]
id = "ready"
agent = "claude-code"
home = "${var:studio}/cc"

[[targets]]
id = "later"
agent = "claude-code"
home = "${var:desk}/cc"

[[targets]]
id = "profiles"
agent = "codex"
home = "${var:desk}/cx"
native_profiles = { work = "work" }
"#,
    );
    let selection = Selection::new("needs").unwrap();
    let expansion = repo.expand(&selection).unwrap();
    let pending = Status::Pending {
        missing: vec!["desk".into()],
    };
    assert_eq!(expansion.get("ready").unwrap().status, Status::Ready);
    assert_eq!(expansion.get("later").unwrap().status, pending);
    assert_eq!(expansion.get("profiles").unwrap().status, pending);
    assert_eq!(expansion.get("profiles/work").unwrap().status, pending);
    // Nothing to render for them: no binding is handed out.
    assert!(expansion.get("later").unwrap().ready().is_none());
    assert!(expansion.get("later").unwrap().target.is_none());
    assert_eq!(
        expansion.ready().map(|l| l.id.as_str()).collect::<Vec<_>>(),
        ["ready"]
    );
    // The list says what to set up.
    let listed = list(
        &repo.view().unwrap(),
        &repo.home,
        &selection,
        &Rules::default(),
    )
    .unwrap();
    let needs = listed.iter().find(|l| l.id == "needs").unwrap();
    assert_eq!(needs.needs, ["desk"]);
    assert_eq!(needs.problem, None);
    // Setting it on this machine makes the landings ready, with the local path.
    let mut set = selection.clone();
    set.vars.insert("desk".into(), "~/desk".into());
    let ready = repo.expand(&set).unwrap();
    assert_eq!(ready.ready().count(), 4);
    assert_eq!(target(&ready, "later").home, repo.home.join("desk/cc"));
    // An empty value is no value.
    let mut empty = selection.clone();
    empty.vars.insert("desk".into(), String::new());
    assert_eq!(
        repo.expand(&empty).unwrap().get("later").unwrap().status,
        pending
    );
    // Variables that cannot be read are reported and not handed to composition.
    repo.commit(
        "layouts/broken.toml",
        r#"
[vars]
a = "${var:nope}/x"
b = "${var:c}/x"
c = "${var:b}/x"
ok = "fine"

[[targets]]
id = "t"
agent = "codex"
home = "~/t"
"#,
    );
    let broken = repo.expand_layout("broken", &Selection::none()).unwrap();
    assert_eq!(broken.vars.get("ok").map(String::as_str), Some("fine"));
    assert_eq!(
        broken.unresolved.iter().cloned().collect::<Vec<_>>(),
        ["a", "b", "c"]
    );
    // A cyclic home is blocked, not "to set up".
    repo.commit(
        "layouts/cycle.toml",
        "[vars]\nx = \"${var:x}/y\"\n[[targets]]\nid = \"t\"\nagent = \"codex\"\nhome = \"${var:x}/z\"\n",
    );
    let cycle = repo.expand_layout("cycle", &Selection::none()).unwrap();
    assert!(matches!(
        cycle.get("t").unwrap().status,
        Status::Blocked { .. }
    ));
}

#[test]
fn a_deleted_layout_pauses_everything_and_no_other_layout_is_chosen() {
    let mut repo = Repo::new();
    repo.remove("layouts/mini-daily.toml");
    let selection = Selection::new("mini-daily").unwrap();
    let expansion = repo.expand(&selection).unwrap();
    assert_eq!(
        expansion.state,
        LayoutState::Missing {
            available: vec!["air-light".into()]
        }
    );
    assert!(expansion.landings.is_empty());
    let err = expansion.require_active().unwrap_err();
    assert_eq!(err.code, "blocked");
    assert_eq!(
        err.details.unwrap()["available"],
        serde_json::json!(["air-light"])
    );
    // A renamed layout is the same: the old ID is gone.
    let mut repo = Repo::new();
    let text = fs::read_to_string(repo.root().join("layouts/air-light.toml")).unwrap();
    repo.remove("layouts/air-light.toml");
    repo.commit("layouts/air-travel.toml", &text);
    let gone = repo.expand(&Selection::new("air-light").unwrap()).unwrap();
    assert_eq!(
        gone.state,
        LayoutState::Missing {
            available: vec!["air-travel".into(), "mini-daily".into()]
        }
    );
    // Nothing selected yet is `not_found`, not a guess.
    assert_eq!(
        repo.expand(&Selection::none()).unwrap_err().code,
        "not_found"
    );
    // An unreviewed file is not a layout to choose from.
    repo.write(
        "layouts/shadow.toml",
        "[[targets]]\nid = \"t\"\nagent = \"codex\"\nhome = \"~/t\"\n",
    );
    assert!(repo.expand(&Selection::new("air-light").unwrap()).is_err());
}

#[test]
fn switching_from_a_deleted_layout_works_from_what_this_machine_owns() {
    let mut repo = Repo::new();
    let own = applied_mini_daily(&repo.home);
    repo.remove("layouts/mini-daily.toml");
    let selection = Selection::new("mini-daily").unwrap();
    let preview = preview_switch(
        &repo.view().unwrap(),
        &repo.home,
        &selection,
        "air-light",
        &own,
        &Rules::default(),
    )
    .unwrap();
    assert_eq!(preview.from.as_deref(), Some("mini-daily"));
    assert_eq!(preview.removed.len(), 5);
    assert!(preview.removed.contains(&"claude-work".to_owned()));
    // The old layout cannot be expanded, so nothing is claimed about changes to kept targets.
    assert!(preview.kept.iter().all(|k| k.changes.is_empty()));
    assert_eq!(
        preview
            .kept
            .iter()
            .map(|k| k.target.id.as_str())
            .collect::<Vec<_>>(),
        ["codex", "codex/personal"]
    );
    // Switching to a layout that does not exist is refused and lists the real ones.
    let err = preview_switch(
        &repo.view().unwrap(),
        &repo.home,
        &selection,
        "mini-daily",
        &own,
        &Rules::default(),
    )
    .unwrap_err();
    assert_eq!(err.code, "not_found");
    assert_eq!(
        err.details.unwrap()["available"],
        serde_json::json!(["air-light"])
    );
}

#[test]
fn a_new_machine_lists_every_layout_and_picks_either() {
    let repo = Repo::new();
    let view = repo.view().unwrap();
    let none = Selection::none();
    let listed = list(&view, &repo.home, &none, &Rules::default()).unwrap();
    assert_eq!(
        listed.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
        ["air-light", "mini-daily"]
    );
    assert!(listed.iter().all(|l| !l.selected && l.problem.is_none()));
    assert_eq!(listed[0].title.as_deref(), Some("旅途轻装"));
    assert_eq!(listed[0].targets.len(), 2);
    assert_eq!(listed[1].targets.len(), 7);
    assert!(listed[1].needs.is_empty());
    let followed = list(
        &view,
        &repo.home,
        &Selection::new("air-light").unwrap(),
        &Rules::default(),
    )
    .unwrap();
    assert!(followed[0].selected && !followed[1].selected);

    let empty = Ownership::new();
    for (to, expected) in [("mini-daily", 7), ("air-light", 2)] {
        let preview =
            preview_switch(&view, &repo.home, &none, to, &empty, &Rules::default()).unwrap();
        assert_eq!(preview.from, None);
        assert_eq!(preview.added.len(), expected, "{to}");
        assert!(preview.kept.is_empty() && preview.removed.is_empty());
        assert!(preview.retire.is_empty() && preview.paused.is_empty());
        // Choosing a layout is always confirmed, even when nothing is removed.
        assert!(preview
            .effects
            .0
            .iter()
            .any(|e| e.kind == EffectKind::LayoutChange));
        let chosen = select(
            &view,
            &repo.home,
            &none,
            to,
            &empty,
            &Rules::default(),
            &preview.digest,
        )
        .unwrap();
        assert_eq!(chosen.layout.as_deref(), Some(to));
        // With the layout chosen, the same machine expands it.
        assert_eq!(repo.expand(&chosen).unwrap().ready().count(), expected);
    }
    assert_eq!(
        preview_switch(&view, &repo.home, &none, "nope", &empty, &Rules::default())
            .unwrap_err()
            .code,
        "not_found"
    );
}

#[test]
fn switching_previews_added_kept_and_removed_and_releases_only_last_readers() {
    let repo = Repo::new();
    let view = repo.view().unwrap();
    let own = applied_mini_daily(&repo.home);
    // The ownership above uses the layout's own studio, so the machine had no overrides.
    let applied = Selection::new("mini-daily").unwrap();
    let preview = preview_switch(
        &view,
        &repo.home,
        &applied,
        "air-light",
        &own,
        &Rules::default(),
    )
    .unwrap();

    assert_eq!(preview.from.as_deref(), Some("mini-daily"));
    assert_eq!(preview.to, "air-light");
    assert!(preview.added.is_empty());
    assert_eq!(
        preview
            .kept
            .iter()
            .map(|k| k.target.id.as_str())
            .collect::<Vec<_>>(),
        ["codex", "codex/personal"]
    );
    assert_eq!(
        preview.removed,
        [
            "claude-personal",
            "claude-work",
            "codex/work",
            "hermes-personal",
            "hermes-work"
        ]
    );
    // The kept Codex targets move to the travel root and now copy their skills.
    for kept in &preview.kept {
        assert_eq!(kept.changes, ["home", "install"], "{}", kept.target.id);
    }

    // Cleanup: the shared skill is still read by the kept targets, so it stays and only loses
    // its work reader; everything only a leaving target read is released.
    let released: Vec<_> = preview
        .retire
        .iter()
        .filter(|r| r.fate == single::switch::Fate::Release)
        .map(|r| {
            r.path
                .strip_prefix(&repo.home)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(
        released,
        [
            ".agents/skills/captions",
            "paper-lab/cc-desk/CLAUDE.md",
            "paper-lab/cc-trip/CLAUDE.md",
            "paper-lab/cx/work.config.toml",
            "paper-lab/hm/SOUL.md",
            "paper-lab/hm/profiles/postcards/SOUL.md",
        ]
    );
    let shared = repo.home.join(".agents/skills/palette");
    let dropped = preview.retire.iter().find(|r| r.path == shared).unwrap();
    assert_eq!(dropped.fate, single::switch::Fate::DropReader);
    assert_eq!(dropped.leaving, ["codex/work"]);
    assert_eq!(dropped.remaining, ["codex", "codex/personal"]);
    assert_eq!(dropped.entries, ["palette"]);
    assert_eq!(dropped.recorded.as_deref(), Some("b1"));
    assert!(!preview.permits_deletion(&shared, None));
    assert!(preview.permits_deletion(&repo.home.join(".agents/skills/captions"), None));
    // A region of a path the preview never released may not be deleted either.
    assert!(!preview.permits_deletion(
        &repo.home.join("paper-lab/cx/AGENTS.md"),
        Some("<!-- continuo:start -->")
    ));
    assert!(!preview.permits_deletion(&repo.home.join("elsewhere"), None));
    // The same file with a different locator is not the released region.
    assert!(!preview.permits_deletion(&repo.home.join("paper-lab/hm/SOUL.md"), None));
    assert!(preview.permits_deletion(
        &repo.home.join("paper-lab/hm/SOUL.md"),
        Some("<!-- continuo:start -->")
    ));

    // Effects: one layout change and one deletion per released region, each with its entry.
    let kinds: Vec<_> = preview.effects.0.iter().map(|e| e.kind).collect();
    assert_eq!(
        kinds
            .iter()
            .filter(|k| **k == EffectKind::LayoutChange)
            .count(),
        1
    );
    assert_eq!(
        kinds.iter().filter(|k| **k == EffectKind::Deletion).count(),
        6
    );
    assert!(preview
        .effects
        .0
        .iter()
        .filter(|e| e.kind == EffectKind::Deletion)
        .all(|e| e.entry.is_some() && e.path.is_some()));
    assert_eq!(preview.binding.method, "layout.select");
    assert_eq!(preview.digest, preview.binding.digest().unwrap());

    // Leaving, then coming back: nothing is removed and the other five are added.
    let back = {
        let mut own = Ownership::new();
        own.insert(
            repo.home.join("paper-travel/cx/AGENTS.md"),
            vec![region(None, "labels", &["codex"], "c1")],
        );
        own.insert(
            repo.home.join("paper-travel/cx/personal.config.toml"),
            vec![region(None, "scrapbook", &["codex/personal"], "c2")],
        );
        own
    };
    let to_mini = preview_switch(
        &view,
        &repo.home,
        &Selection::new("air-light").unwrap(),
        "mini-daily",
        &back,
        &Rules::default(),
    )
    .unwrap();
    assert_eq!(to_mini.added.len(), 5);
    assert_eq!(to_mini.kept.len(), 2);
    assert!(to_mini.removed.is_empty() && to_mini.retire.is_empty());
    assert!(to_mini
        .effects
        .0
        .iter()
        .all(|e| e.kind == EffectKind::LayoutChange));
    // Switching to the layout already followed is not a layout change.
    let same = preview_switch(
        &view,
        &repo.home,
        &applied,
        "mini-daily",
        &own,
        &Rules::default(),
    )
    .unwrap();
    assert!(same.effects.is_empty() && same.added.is_empty() && same.removed.is_empty());
    assert_eq!(same.kept.len(), 7);
    assert!(same.kept.iter().all(|k| k.changes.is_empty()));
}

#[test]
fn a_target_is_released_only_when_its_last_reader_leaves() {
    let own = {
        let mut own = Ownership::new();
        own.insert(
            PathBuf::from("/h/shared"),
            vec![region(None, "palette", &["a", "b", "c"], "1")],
        );
        own.insert(
            PathBuf::from("/h/solo"),
            vec![region(None, "x", &["a"], "2")],
        );
        own.insert(
            PathBuf::from("/h/none"),
            vec![region(None, "y", &["z"], "3")],
        );
        own
    };
    let leaving = |ids: &[&str]| -> BTreeSet<String> { ids.iter().map(|i| (*i).into()).collect() };
    let fates = |ids: &[&str]| -> Vec<(String, single::switch::Fate)> {
        retire(&own, &leaving(ids))
            .into_iter()
            .map(|r| (r.path.to_str().unwrap().to_owned(), r.fate))
            .collect()
    };
    use single::switch::Fate::{DropReader, Release};
    assert_eq!(
        fates(&["a"]),
        [
            ("/h/shared".into(), DropReader),
            ("/h/solo".into(), Release)
        ]
    );
    assert_eq!(
        fates(&["a", "b"]),
        fates(&["b", "a"]).into_iter().collect::<Vec<_>>()
    );
    assert_eq!(
        fates(&["a", "b"]),
        [
            ("/h/shared".into(), DropReader),
            ("/h/solo".into(), Release)
        ]
    );
    assert_eq!(
        fates(&["a", "b", "c"]),
        [("/h/shared".into(), Release), ("/h/solo".into(), Release)]
    );
    assert!(fates(&["q"]).is_empty());
    // A fragment nobody reads is never "released" by an unrelated switch.
    let mut orphan = Ownership::new();
    orphan.insert(
        PathBuf::from("/h/orphan"),
        vec![region(None, "y", &[], "4")],
    );
    assert!(retire(&orphan, &leaving(&["a"])).is_empty());
    assert!(!single::can_release(&[], &leaving(&["a"])));
}

#[test]
fn paused_targets_stay_readers_and_are_never_cleaned_up() {
    let mut repo = Repo::new();
    repo.commit(
        "layouts/needs-desk.toml",
        r#"
[[targets]]
id = "claude-work"
agent = "claude-code"
home = "${var:desk}/cc"
set = "work"

[[targets]]
id = "codex"
agent = "codex"
home = "~/cx"
native_profiles = { work = "work", personal = "personal" }
"#,
    );
    let own = applied_mini_daily(&repo.home);
    let mut selection = Selection::new("mini-daily").unwrap();
    selection.disabled.insert("codex/personal".into());
    selection.disabled.insert("hermes-personal".into());
    let preview = preview_switch(
        &repo.view().unwrap(),
        &repo.home,
        &selection,
        "needs-desk",
        &own,
        &Rules::default(),
    )
    .unwrap();
    // `claude-work` needs `desk` and `codex/personal` is disabled: both only pause.
    let paused: BTreeMap<_, _> = preview
        .paused
        .iter()
        .map(|p| (p.id.as_str(), (&p.status, p.owned)))
        .collect();
    assert_eq!(paused.len(), 2);
    assert!(matches!(
        paused["claude-work"],
        (Status::Pending { .. }, true)
    ));
    assert_eq!(paused["codex/personal"], (&Status::Disabled, true));
    assert_eq!(
        preview
            .kept
            .iter()
            .map(|k| k.target.id.as_str())
            .collect::<Vec<_>>(),
        ["codex", "codex/work"]
    );
    assert_eq!(
        preview.removed,
        ["claude-personal", "hermes-personal", "hermes-work"]
    );
    // The paused targets' own files are untouched, and the shared skill keeps all readers
    // that stay (paused ones included).
    let touched: BTreeSet<_> = preview
        .retire
        .iter()
        .map(|r| {
            r.path
                .strip_prefix(&repo.home)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(
        touched,
        BTreeSet::from([
            "paper-lab/cc-trip/CLAUDE.md".to_owned(),
            "paper-lab/hm/SOUL.md".to_owned(),
            "paper-lab/hm/profiles/postcards/SOUL.md".to_owned(),
        ])
    );
    // A local choice naming a target this layout does not have is reported, not dropped.
    assert_eq!(
        preview.stale,
        [single::Notice::StaleLocal {
            setting: "disabled".into(),
            id: "hermes-personal".into()
        }]
    );
}

#[test]
fn a_stale_preview_cannot_select_the_layout() {
    let repo = Repo::new();
    let view = repo.view().unwrap();
    let own = applied_mini_daily(&repo.home);
    let applied = Selection::new("mini-daily").unwrap();
    let rules = Rules::default();
    let preview = preview_switch(&view, &repo.home, &applied, "air-light", &own, &rules).unwrap();
    let chosen = select(
        &view,
        &repo.home,
        &applied,
        "air-light",
        &own,
        &rules,
        &preview.digest,
    )
    .unwrap();
    assert_eq!(chosen.layout.as_deref(), Some("air-light"));
    // The machine's other choices travel with the selection.
    assert_eq!(chosen.vars, applied.vars);

    let stale = |selection: &Selection, own: &Ownership, to: &str| {
        select(
            &view,
            &repo.home,
            selection,
            to,
            own,
            &rules,
            &preview.digest,
        )
        .unwrap_err()
        .code
    };
    // Ownership changed since the preview: another target now owns a resource.
    let mut changed = own.clone();
    changed
        .get_mut(&repo.home.join(".agents/skills/captions"))
        .unwrap()[0]
        .readers
        .push("hermes-work".into());
    assert_eq!(stale(&applied, &changed, "air-light"), "plan_changed");
    // A resource appeared that a leaving target reads.
    let mut more = own.clone();
    more.insert(
        repo.home.join("paper-lab/cc-desk/extra.md"),
        vec![region(None, "labels", &["claude-work"], "d1")],
    );
    assert_eq!(stale(&applied, &more, "air-light"), "plan_changed");
    // A local choice changed.
    let mut disabled = applied.clone();
    disabled.disabled.insert("codex".into());
    assert_eq!(stale(&disabled, &own, "air-light"), "plan_changed");
    // Another layout.
    assert_eq!(stale(&applied, &own, "mini-daily"), "plan_changed");
}

#[test]
fn an_approved_change_of_the_layout_makes_the_preview_stale() {
    let mut repo = Repo::new();
    let own = applied_mini_daily(&repo.home);
    let applied = Selection::new("mini-daily").unwrap();
    let rules = Rules::default();
    let digest = preview_switch(
        &repo.view().unwrap(),
        &repo.home,
        &applied,
        "air-light",
        &own,
        &rules,
    )
    .unwrap()
    .digest;
    let travel = fs::read_to_string(repo.root().join("layouts/air-light.toml")).unwrap();
    repo.commit(
        "layouts/air-light.toml",
        &travel.replace("~/paper-travel/cx", "~/paper-travel/other"),
    );
    let err = select(
        &repo.view().unwrap(),
        &repo.home,
        &applied,
        "air-light",
        &own,
        &rules,
        &digest,
    )
    .unwrap_err();
    assert_eq!(err.code, "plan_changed");
}

#[test]
fn persona_never_reaches_codex_shared_root() {
    let repo = Repo::new();
    let selection = Selection::new("mini-daily").unwrap();
    let expansion = repo.expand(&selection).unwrap();
    let view = repo.view().unwrap();
    let vars = &expansion.vars;
    let compose = |id: &str| {
        compose::resolve(&view, target(&expansion, id).clone(), None, vars)
            .unwrap()
            .target
    };
    // The root is composed with no persona: the notes of work and personal are not in it.
    let root = compose("codex");
    assert_eq!(root.persona, None);
    let resident: Vec<_> = root.always.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(resident, ["labels"]);
    assert!(root.always.iter().all(|n| n.layer == Layer::Common));
    assert!(root.on_demand.iter().all(|n| n.layer == Layer::Common));
    assert!(root.skills.iter().all(|s| s.layer == Layer::Common));
    assert!(root.mcp.is_empty() && root.manual.is_empty());
    // Each profile carries only its own persona on top of it.
    let work = increment(compose("codex/work"), &root);
    assert_eq!(work.persona.as_deref(), Some("work"));
    assert_eq!(work.native_profile.as_deref(), Some("work"));
    assert_eq!(
        work.always
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>(),
        ["catalog"]
    );
    assert_eq!(
        work.on_demand
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>(),
        ["captions"]
    );
    assert_eq!(
        work.mcp.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["archive"]
    );
    assert!(work.skills.is_empty());
    assert!(work.always.iter().all(|n| n.layer == Layer::Persona));
    let personal = increment(compose("codex/personal"), &root);
    assert_eq!(
        personal
            .always
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>(),
        ["scrapbook"]
    );
    assert_eq!(personal.manual, ["captions"]);
    assert!(personal.mcp.is_empty() && personal.on_demand.is_empty());
    // The two personas never meet.
    assert!(work.always.iter().all(|n| n.id != "scrapbook"));
    assert!(personal.always.iter().all(|n| n.id != "catalog"));
    // Claude and Hermes carry common + persona in their own roots.
    let claude = compose("claude-work");
    assert_eq!(
        claude
            .always
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>(),
        ["labels", "catalog"]
    );
}

#[test]
fn a_persona_cannot_be_given_to_codex_shared_root_by_anyone() {
    let mut repo = Repo::new();
    // 1. `set_override` on the shared root of native profiles.
    let mut selection = Selection::new("mini-daily").unwrap();
    selection.set_override.insert("codex".into(), "work".into());
    let err = repo.expand(&selection).unwrap_err();
    assert_eq!(err.code, "blocked");
    assert!(err.message.contains("shared root"));
    // The same through the text of `local.toml`.
    let text = fixture_local().replace("# \"claude-personal\" = \"work\"", "\"codex\" = \"work\"");
    let from_text = Selection::from_local_toml(&text).unwrap();
    assert_eq!(repo.expand(&from_text).unwrap_err().code, "blocked");
    // …and when previewing a switch.
    let preview = preview_switch(
        &repo.view().unwrap(),
        &repo.home,
        &selection,
        "air-light",
        &Ownership::new(),
        &Rules::default(),
    );
    assert_eq!(preview.unwrap_err().code, "blocked");

    // 2. A plain Codex binding with a persona writes into the file every profile reads.
    repo.commit(
        "layouts/codex-plain.toml",
        r#"
[[targets]]
id = "codex"
agent = "codex"
home = "~/.codex"
set = "work"

[[targets]]
id = "claude"
agent = "claude-code"
home = "~/.claude"
set = "work"

[[targets]]
id = "profile"
agent = "codex"
home = "~/.codex-p"
native_profile = "work"
set = "work"
"#,
    );
    let plain = repo
        .expand_layout("codex-plain", &Selection::none())
        .unwrap();
    assert!(matches!(
        plain.get("codex").unwrap().status,
        Status::Blocked { .. }
    ));
    assert!(plain.get("codex").unwrap().ready().is_none());
    // Another agent may carry a persona in its own root; a named Codex profile has its own file.
    assert_eq!(plain.get("claude").unwrap().status, Status::Ready);
    assert_eq!(plain.get("profile").unwrap().status, Status::Ready);
    // A local choice cannot slip a persona onto a persona-free Codex root either.
    repo.commit(
        "layouts/codex-bare.toml",
        "[[targets]]\nid = \"codex\"\nagent = \"codex\"\nhome = \"~/.codex\"\n",
    );
    let mut give = Selection::new("codex-bare").unwrap();
    give.set_override.insert("codex".into(), "personal".into());
    let bare = repo.expand(&give).unwrap();
    assert!(matches!(
        bare.get("codex").unwrap().status,
        Status::Blocked { .. }
    ));
    // The rule is data: where an agent does not share its instruction file, it is not applied.
    let open = expand_layout(
        &repo.view().unwrap(),
        "codex-plain",
        &repo.home,
        &Selection::none(),
        &Rules {
            shared_instructions: BTreeSet::new(),
            options: None,
        },
    )
    .unwrap();
    assert_eq!(open.get("codex").unwrap().status, Status::Ready);

    // 3. Profile increments may be re-assigned; a persona must be a real persona set.
    let mut ok = Selection::new("mini-daily").unwrap();
    ok.set_override
        .insert("codex/work".into(), "personal".into());
    let swapped = repo.expand(&ok).unwrap();
    assert_eq!(
        target(&swapped, "codex/work").persona.as_deref(),
        Some("personal")
    );
    assert_eq!(target(&swapped, "codex").persona, None);
    for bad in ["common", "nope", "BAD id"] {
        let mut wrong = Selection::new("mini-daily").unwrap();
        wrong.set_override.insert("claude-work".into(), bad.into());
        assert!(repo.expand(&wrong).is_err(), "{bad}");
    }
}

#[test]
fn target_options_need_a_trusted_manifest() {
    let mut repo = Repo::new();
    repo.commit(
        "layouts/options.toml",
        r#"
[[targets]]
id = "codex"
agent = "codex"
home = "~/.codex"

[targets.x.codex]
profile_hint = "fast"

[[targets]]
id = "plain"
agent = "claude-code"
home = "~/.claude"
"#,
    );
    let selection = Selection::new("options").unwrap();
    let without = repo.expand(&selection).unwrap();
    assert!(matches!(
        without.get("codex").unwrap().status,
        Status::Blocked { .. }
    ));
    assert_eq!(without.get("plain").unwrap().status, Status::Ready);
    // With a manifest check the validated table travels in `extension`.
    fn accept(
        agent: &str,
        options: &toml::Table,
    ) -> Result<serde_json::Map<String, serde_json::Value>> {
        assert_eq!(agent, "codex");
        Ok(options
            .iter()
            .map(|(k, v)| (k.clone(), serde_json::json!(v.as_str().unwrap())))
            .collect())
    }
    fn refuse(_: &str, _: &toml::Table) -> Result<serde_json::Map<String, serde_json::Value>> {
        Err(v2::contract::Code::Blocked.err("unknown option"))
    }
    let view = repo.view().unwrap();
    let with = expand(
        &view,
        &repo.home,
        &selection,
        &Rules {
            options: Some(accept),
            ..Rules::default()
        },
    )
    .unwrap();
    assert_eq!(with.get("codex").unwrap().status, Status::Ready);
    assert_eq!(target(&with, "codex").extension["profile_hint"], "fast");
    assert!(target(&with, "plain").extension.is_empty());
    let refused = expand(
        &view,
        &repo.home,
        &selection,
        &Rules {
            options: Some(refuse),
            ..Rules::default()
        },
    )
    .unwrap();
    assert!(matches!(
        refused.get("codex").unwrap().status,
        Status::Blocked { .. }
    ));
}

#[test]
fn unreviewed_layout_bytes_never_take_effect() {
    let repo = Repo::new();
    let selection = Selection::new("air-light").unwrap();
    assert_eq!(repo.expand(&selection).unwrap().landings.len(), 2);
    // A hand edit of the approved layout after the review was taken.
    let view = repo.view().unwrap();
    let edited = fs::read_to_string(repo.root().join("layouts/air-light.toml")).unwrap();
    repo.write(
        "layouts/air-light.toml",
        &edited.replace("~/paper-travel/cx", "~/elsewhere"),
    );
    assert_eq!(
        expand(&view, &repo.home, &selection, &Rules::default())
            .unwrap_err()
            .code,
        "external_change"
    );
    let own = applied_mini_daily(&repo.home);
    assert_eq!(
        preview_switch(
            &view,
            &repo.home,
            &selection,
            "mini-daily",
            &own,
            &Rules::default()
        )
        .unwrap_err()
        .code,
        "external_change"
    );
    assert!(list(&view, &repo.home, &selection, &Rules::default())
        .unwrap()
        .iter()
        .all(|l| l.problem.is_some()));
    // A review taken now refuses the changed tree altogether.
    assert!(repo.view().is_err());
    // An untracked layout file is not listed and stops the listing's expansions.
    let mut repo = Repo::new();
    repo.write(
        "layouts/extra.toml",
        "[[targets]]\nid = \"t\"\nagent = \"codex\"\nhome = \"~/t\"\n",
    );
    let view = repo.view();
    assert!(
        view.is_err(),
        "the review itself refuses an unapproved inventory"
    );
    // An approved layout with a credential-shaped value is shown with its problem only.
    repo.approve();
    let token = format!("ghp_{}", "a".repeat(36));
    repo.commit(
        "layouts/leaky.toml",
        &format!(
            "title = \"{token}\"\n[[targets]]\nid = \"t\"\nagent = \"codex\"\nhome = \"~/t\"\n"
        ),
    );
    let listed = list(
        &repo.view().unwrap(),
        &repo.home,
        &Selection::none(),
        &Rules::default(),
    )
    .unwrap();
    let leaky = listed.iter().find(|l| l.id == "leaky").unwrap();
    assert!(leaky.problem.is_some() && leaky.title.is_none());
    assert!(!serde_json::to_string(&listed).unwrap().contains(&token));
    // A layout cannot carry an absolute path of this machine: it is not even reviewable.
    let mut repo = Repo::new();
    repo.write(
        "layouts/absolute.toml",
        "[[targets]]\nid = \"t\"\nagent = \"codex\"\nhome = \"/Users/someone/.codex\"\n",
    );
    repo.approve();
    assert_eq!(repo.view().err().unwrap().code, "invalid_format_v1");
}

#[test]
fn secrets_and_paths_do_not_leak_through_selection_or_output() {
    let repo = Repo::new();
    let token = format!("ghp_{}", "b".repeat(36));
    // A credential in a local variable stops the expansion without echoing it.
    let mut selection = Selection::new("mini-daily").unwrap();
    selection.vars.insert("studio".into(), token.clone());
    let err = repo.expand(&selection).unwrap_err();
    assert_eq!(err.code, "blocked");
    let shown = serde_json::to_string(&err).unwrap();
    assert!(!shown.contains(&token) && !shown.contains("ghp_"));
    let text = fixture_local().replace("~/paper-demo", &token);
    let parsed = Selection::from_local_toml(&text).unwrap_err();
    assert!(!serde_json::to_string(&parsed).unwrap().contains("ghp_"));
    let handle =
        Selection::from_local_toml(&fixture_local().replace("~/paper-demo", "${secret:key}"));
    assert_eq!(handle.unwrap_err().code, "blocked");
    // A garbled `local.toml` never quotes its input.
    let broken =
        Selection::from_local_toml("layout = \"mini-daily\"\nrepo = ghp_secret\n").unwrap_err();
    assert!(!broken.message.contains("ghp_"));
    // Names are checked as format-1 IDs and variable names.
    let mut odd = Selection::new("mini-daily").unwrap();
    odd.disabled.insert("Not An Id".into());
    assert_eq!(odd.validate().unwrap_err().code, "invalid_format_v1");
    // Output of a normal expansion holds no secret handle or credential shape.
    let expansion = repo.expand(&Selection::new("mini-daily").unwrap()).unwrap();
    let json = serde_json::to_string(&expansion).unwrap();
    assert!(!json.contains("${secret") && !json.contains("ghp_"));
    // The home directory must be absolute: a relative one never reaches an expansion.
    let view = repo.view().unwrap();
    assert_eq!(
        expand(
            &view,
            Path::new("relative"),
            &Selection::new("mini-daily").unwrap(),
            &Rules::default()
        )
        .unwrap_err()
        .code,
        "out_of_scope"
    );
}

#[test]
fn selecting_a_layout_edits_only_that_line_of_local_toml() {
    let text = fixture_local();
    let selected = select_in_local(&text, "air-light").unwrap();
    assert_eq!(
        selected,
        text.replace("layout = \"mini-daily\"", "layout = \"air-light\"")
    );
    assert_eq!(
        Selection::from_local_toml(&selected).unwrap(),
        Selection::from_local_toml(&text)
            .unwrap()
            .with_layout("air-light")
            .unwrap()
    );
    // Spacing and a trailing comment of the key stay.
    let tidy = "repo = \"~/r\"\ndevice = \"d\"\nlayout   =   \"mini-daily\"   # active\nkey = \"keychain:k\"\n";
    assert_eq!(
        select_in_local(tidy, "air-light").unwrap(),
        tidy.replace("\"mini-daily\"", "\"air-light\"")
    );
    // Not a layout ID, or nothing to edit.
    for bad in ["Air Light", "../x", "", "a/b"] {
        assert!(select_in_local(&text, bad).is_err(), "{bad}");
    }
    assert!(select_in_local("device = \"d\"\n", "air-light").is_err());
    let err = select_in_local("repo = ghp_secret\n", "air-light").unwrap_err();
    assert!(!err.message.contains("ghp_"));
}

#[test]
fn the_single_target_api_of_batch_one_still_behaves_the_same() {
    // `service/` still calls these; B2 must not have changed them. A minimal library: the
    // sample's common set has more than batch one resolves.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let put = |path: &str, text: &str| {
        let dest = root.join(path);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(dest, text).unwrap();
    };
    put(
        "continuo.toml",
        "format = 1\nrepo_id = \"6f9619ff-8b86-4d11-b42d-00c04fc964ff\"\ncommon = \"common\"\n",
    );
    put("sets/common.toml", "");
    put(
        "layouts/one.toml",
        "[vars]\nstudio = \"~/lab\"\n[[targets]]\nid = \"claude\"\nagent = \"claude-code\"\nhome = \"${var:studio}/cc\"\n",
    );
    put(
        "layouts/later.toml",
        "[[targets]]\nid = \"claude\"\nagent = \"claude-code\"\nhome = \"${var:desk}/cc\"\n",
    );
    let lib = Library::open(&root).unwrap();
    let home = dir.path().join("home");
    let target = single::resolve(&lib, "one", &home, &BTreeMap::new()).unwrap();
    assert_eq!(target.home, home.join("lab/cc"));
    assert_eq!(target.id, "claude");
    // A missing variable is still a plain refusal there; the landing API reports it instead.
    assert_eq!(
        single::resolve(&lib, "later", &home, &BTreeMap::new())
            .unwrap_err()
            .message,
        "missing layout variable"
    );
    // The fixture layouts and the format check agree on what they expand to.
    let repo = Repo::new();
    let by_format = format_v1::validate(&repo.root(), None).unwrap();
    let expansion = repo
        .expand_layout("mini-daily", &Selection::none())
        .unwrap();
    assert_eq!(
        by_format["mini-daily"]
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        expansion
            .landings
            .iter()
            .map(|l| l.id.as_str())
            .collect::<BTreeSet<_>>()
    );
}
