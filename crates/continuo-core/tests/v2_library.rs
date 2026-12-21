use continuo_core::{
    format_v1::{self, Set},
    v2::{
        contract::{
            sha256_hex, Code, Layer, RepoChangeset, RepoEntry, RepoFileChange, SkillInstall,
        },
        layout::single::{generate, resolve, TargetSpec},
        library::{materialize, Library},
    },
};
use std::{collections::BTreeMap, fs};
use tempfile::{tempdir, TempDir};

const REPO: &str = "f8128b00-b2b3-4252-8013-d8b996201128";
const TARGET: &str = "[[targets]]\nid='desk'\nagent='demo'\nhome='~/desk'\n";

fn batch(changes: Vec<RepoFileChange>) -> RepoChangeset {
    RepoChangeset {
        message: "test".into(),
        parent: None,
        changes,
    }
}

fn tree() -> (TempDir, Library) {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("repo");
    let init = Library::init_changeset(REPO, "shared").unwrap();
    materialize(&root, &init).unwrap();
    let library = Library::open(&root).unwrap();
    (tmp, library)
}

fn spec(home: &str) -> TargetSpec {
    TargetSpec {
        id: "desk".into(),
        agent: "demo".into(),
        home: home.into(),
    }
}

fn layout(lib: &Library, text: &str) {
    fs::create_dir_all(lib.root().join("layouts")).unwrap();
    fs::write(lib.root().join("layouts/day.toml"), text).unwrap();
}

#[test]
fn init_is_a_valid_three_file_tree_with_custom_common() {
    let init = Library::init_changeset(REPO, "shared").unwrap();
    assert!(init.message.starts_with("init:"));
    assert_eq!(init.changes.len(), 3);
    assert!(init
        .changes
        .iter()
        .all(|c| c.before.is_none() && !c.after.as_ref().unwrap().executable));
    let tmp = tempdir().unwrap();
    materialize(tmp.path(), &init).unwrap();
    let lib = Library::open(tmp.path()).unwrap();
    assert_eq!(lib.repo_id(), REPO);
    assert_eq!(lib.common(), "shared");
    assert_eq!(lib.root(), tmp.path());
    assert!(lib.set("shared").unwrap().unwrap().always.is_empty());
    assert!(lib.set("absent").unwrap().is_none());
    assert!(lib.note("absent").unwrap().is_none());
    assert_eq!(
        fs::read_to_string(lib.root().join(".gitattributes")).unwrap(),
        format_v1::GITATTRIBUTES
    );
    lib.validate().unwrap();
}

#[test]
fn ordered_common_notes_round_trip_into_one_target_without_reformatting() {
    let (tmp, lib) = tree();
    let markdown = "---\r\nname: zed\r\ntitle: 标题\r\n---\r\n\r\ntext  \r\n---\r\nend";
    let set = Set {
        always: vec!["zed".into(), "apple".into(), "zed".into()],
        ..Default::default()
    };
    let changes = batch(vec![
        lib.put_note("zed", markdown).unwrap(),
        lib.put_note("apple", "abc\n").unwrap(),
        lib.put_set("shared", &set).unwrap(),
        generate("day", &spec("~/fake \"root\"")).unwrap(),
    ]);
    assert!(lib.note("zed").unwrap().is_none());
    assert!(!lib.root().join("layouts").exists());
    assert_eq!(changes.changes[2].before, Some(RepoEntry::of(b"", false)));
    materialize(lib.root(), &changes).unwrap();
    let lib = Library::open(lib.root()).unwrap();
    lib.validate().unwrap();
    let text = |p| fs::read_to_string(lib.root().join(p)).unwrap();
    let header: format_v1::Header = toml::from_str(&text("continuo.toml")).unwrap();
    assert_eq!(header.format, 1);
    assert_eq!(
        text("sets/shared.toml"),
        "always = [\n  \"zed\",\n  \"apple\",\n  \"zed\",\n]\n"
    );
    assert_eq!(lib.set("shared").unwrap().unwrap().always, set.always);
    assert_eq!(lib.note("zed").unwrap().unwrap(), markdown);
    let target = resolve(&lib, "day", tmp.path(), &BTreeMap::new()).unwrap();
    assert_eq!(target.layout, "day");
    assert_eq!(target.id, "desk");
    assert_eq!(target.agent, "demo");
    assert_eq!(target.home, tmp.path().join("fake \"root\""));
    assert_eq!(target.install, SkillInstall::Symlink);
    assert!(target.persona.is_none());
    assert_eq!(target.always.len(), 2);
    assert_eq!(target.always[0].id, "zed");
    assert_eq!(target.always[0].title, "标题");
    assert_eq!(target.always[0].body, "\r\ntext  \r\n---\r\nend");
    assert_eq!(target.always[0].layer, Layer::Common);
    assert_eq!(target.always[0].sha256, sha256_hex(markdown.as_bytes()));
    assert_eq!(target.always[1].title, "apple");
    assert_eq!(target.always[1].body, "abc\n");
    assert_eq!(
        lib.put_note("zed", "new")
            .unwrap()
            .before
            .map(|entry| entry.sha256),
        Some(target.always[0].sha256.clone())
    );
}

#[test]
fn compact_set_preserves_all_references_and_hashes_original_bytes() {
    let (_tmp, lib) = tree();
    let compact = "title='desk'\nalways=['b','a']\non_demand=[{note='c',when='read'}]\nmanual=['d']\nskills=['f','e']\nmcp=['g']";
    fs::write(lib.root().join("sets/work.toml"), compact).unwrap();
    let set = lib.set("work").unwrap().unwrap();
    let change = lib.put_set("work", &set).unwrap();
    assert_eq!(
        change.before,
        Some(RepoEntry::of(compact.as_bytes(), false))
    );
    materialize(lib.root(), &batch(vec![change])).unwrap();
    let read = lib.set("work").unwrap().unwrap();
    assert_eq!(read.title.as_deref(), Some("desk"));
    assert_eq!(read.always, ["b", "a"]);
    assert_eq!(read.on_demand[0].note, "c");
    assert_eq!(read.on_demand[0].when.as_deref(), Some("read"));
    assert_eq!(read.manual, ["d"]);
    assert_eq!(read.skills, ["f", "e"]);
    assert_eq!(read.mcp, ["g"]);
}

#[test]
fn refuses_bad_header_and_a_different_valid_repo_after_open() {
    let (tmp, lib) = tree();
    let header = lib.root().join("continuo.toml");
    let original = fs::read_to_string(&header).unwrap();
    for invalid in [
        original.replace("format = 1", "format = 2"),
        original.replace(REPO, &REPO.to_uppercase()),
        original.replace("4252", "5252"),
        original.replace("b2b3-4252-8", "b2b3-4252-0"),
        original.replace("shared", "../escape"),
    ] {
        fs::write(&header, invalid).unwrap();
        assert!(Code::InvalidFormat.is(&Library::open(lib.root()).unwrap_err()));
    }
    assert!(Library::init_changeset("wrong", "shared").is_err());
    assert!(Library::init_changeset(REPO, "../bad").is_err());
    layout(&lib, TARGET);
    fs::write(header, original.replace("f812", "f813")).unwrap();
    assert!(Code::InvalidFormat.is(&lib.validate().unwrap_err()));
    assert!(
        Code::InvalidFormat.is(&resolve(&lib, "day", tmp.path(), &BTreeMap::new()).unwrap_err())
    );
}

#[test]
fn refuses_missing_items_encryption_and_invalid_frontmatter() {
    let (tmp, lib) = tree();
    let error = || resolve(&lib, "day", tmp.path(), &BTreeMap::new()).unwrap_err();
    assert!(Code::InvalidFormat.is(&error()));
    layout(&lib, TARGET);
    let set = lib.root().join("sets/shared.toml");
    fs::remove_file(&set).unwrap();
    assert!(Code::InvalidFormat.is(&error()));
    fs::write(set, "always=['lost']").unwrap();
    assert!(Code::InvalidFormat.is(&error()));
    assert!(Code::InvalidFormat.is(&lib.validate().unwrap_err()));
    fs::create_dir(lib.root().join("notes")).unwrap();
    let note = lib.root().join("notes/lost.md");
    fs::write(&note, "---\ntitle: private-example\n").unwrap();
    let err = error();
    assert!(Code::InvalidFormat.is(&err));
    assert!(!err.message.contains("private-example"));
    fs::rename(note, lib.root().join("notes/lost.md.age")).unwrap();
    assert!(Code::Blocked.is(&error()));
    assert!(Code::Blocked.is(&lib.put_note("lost", "new").unwrap_err()));
}

#[test]
fn refuses_every_unsupported_composition_before_render() {
    let (tmp, lib) = tree();
    let blocked = || {
        assert!(Code::Blocked.is(&resolve(&lib, "day", tmp.path(), &BTreeMap::new()).unwrap_err()))
    };
    for extra in [
        "set='work'",
        "native_profiles={work='work'}",
        "[targets.x.demo]\nother=true",
        "[[targets]]\nid='other'\nagent='demo'\nhome='~/other'",
    ] {
        layout(&lib, &format!("{TARGET}{extra}"));
        blocked();
    }
    layout(&lib, TARGET);
    for extra in [
        "on_demand=[{note='x'}]",
        "manual=['x']",
        "skills=['x']",
        "mcp=['x']",
    ] {
        fs::write(lib.root().join("sets/shared.toml"), extra).unwrap();
        blocked();
    }
}

#[test]
fn merges_variables_and_selects_most_specific_install_mode() {
    let (tmp, lib) = tree();
    let target = TARGET.replace("~/desk", "${var:base}/desk");
    let vars = "[vars]\nbase='${var:parent}/data'\nparent='${home}/paper'\n";
    let overrides = BTreeMap::from([("parent".into(), "~/local".into())]);
    for (skills, binding, expected) in [
        ("install='copy'", "", SkillInstall::Copy),
        (
            "install='copy'\nper_agent={demo='symlink'}",
            "",
            SkillInstall::Symlink,
        ),
        (
            "install='copy'\nper_agent={demo='symlink'}",
            "install='copy'",
            SkillInstall::Copy,
        ),
    ] {
        layout(
            &lib,
            &format!("{vars}[skills]\n{skills}\n{target}native_profile='one'\n{binding}"),
        );
        lib.validate().unwrap();
        let result = resolve(&lib, "day", tmp.path(), &BTreeMap::new()).unwrap();
        assert_eq!(result.install, expected);
        assert_eq!(result.native_profile.as_deref(), Some("one"));
        assert_eq!(result.home, tmp.path().join("paper/data/desk"));
        let local = resolve(&lib, "day", tmp.path(), &overrides).unwrap();
        assert_eq!(local.home, tmp.path().join("local/data/desk"));
    }
    layout(&lib, &TARGET.replace("~/desk", "${home}/desk"));
    lib.validate().unwrap();
    assert_eq!(
        resolve(&lib, "day", tmp.path(), &overrides).unwrap().home,
        tmp.path().join("desk")
    );
}

#[test]
fn repeated_variable_is_not_a_cycle_and_local_root_can_be_absolute() {
    let (tmp, lib) = tree();
    let target = TARGET.replace("~/desk", "${var:root}/${var:part}/${var:nested}");
    layout(
        &lib,
        &format!("[vars]\npart='paper'\nnested='${{var:part}}/desk'\n{target}"),
    );
    let mut vars = BTreeMap::from([("root".into(), tmp.path().to_str().unwrap().to_owned())]);
    let result = resolve(&lib, "day", tmp.path(), &vars).unwrap();
    assert_eq!(result.home, tmp.path().join("paper/paper/desk"));
    vars.insert("part".into(), "${var:nested}".into());
    assert!(Code::Blocked.is(&resolve(&lib, "day", tmp.path(), &vars).unwrap_err()));
}

#[test]
fn refuses_unsafe_or_unresolved_paths() {
    let (tmp, lib) = tree();
    for path in [
        "/absolute",
        "relative",
        "~/../other",
        "~//other",
        "${var:bad-name}/app",
        "${secret:key}/app",
    ] {
        assert!(generate("day", &spec(path)).is_err());
    }
    assert!(generate("../bad", &spec("~/desk")).is_err());
    assert!(lib.put_note("../bad", "text").is_err());
    assert!(lib.set("../bad").is_err());
    let change = generate("day", &spec("${var:base}/desk")).unwrap();
    materialize(lib.root(), &batch(vec![change])).unwrap();
    for value in [
        "",
        "relative",
        "~/../other",
        "${var:base}/cycle",
        "${env:HOME}",
    ] {
        let vars = BTreeMap::from([("base".into(), value.into())]);
        assert!(resolve(&lib, "day", tmp.path(), &vars).is_err());
    }
    assert!(Code::Blocked.is(&resolve(&lib, "day", tmp.path(), &BTreeMap::new()).unwrap_err()));
}

#[test]
fn materialize_preflights_all_digests_paths_and_supports_deletion() {
    let (tmp, lib) = tree();
    let first = lib.put_note("one", "one").unwrap();
    let stale = lib.put_set("shared", &Set::default()).unwrap();
    fs::write(lib.root().join("sets/shared.toml"), "title='new'").unwrap();
    assert!(Code::PlanChanged
        .is(&materialize(lib.root(), &batch(vec![first.clone(), stale])).unwrap_err()));
    assert!(lib.note("one").unwrap().is_none());
    let outside = tmp.path().join("escaped");
    for path in [
        "../escaped",
        "notes/../../escaped",
        "a\\b",
        "C:/other",
        outside.to_str().unwrap(),
    ] {
        let mut bad = first.clone();
        bad.path = path.into();
        assert!(Code::OutOfScope.is(&materialize(lib.root(), &batch(vec![bad])).unwrap_err()));
    }
    assert!(!outside.exists());
    materialize(lib.root(), &batch(vec![first])).unwrap();
    let mut remove = lib.put_note("one", "ignored").unwrap();
    remove.after = None;
    materialize(lib.root(), &batch(vec![remove])).unwrap();
    assert!(lib.note("one").unwrap().is_none());
}

#[cfg(unix)]
#[test]
fn refuses_symlinks_in_parent_and_leaf_positions() {
    use std::os::unix::fs::symlink;
    let (tmp, lib) = tree();
    let path = lib.root().join("notes");
    let outside = tmp.path().join("one.md");
    let create = batch(vec![lib.put_note("one", "one").unwrap()]);
    symlink(tmp.path(), &path).unwrap();
    assert!(Code::OutOfScope.is(&materialize(lib.root(), &create).unwrap_err()));
    assert!(!outside.exists());
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    symlink(&outside, path.join("one.md")).unwrap();
    assert!(Code::OutOfScope.is(&lib.note("one").unwrap_err()));
    assert!(Code::OutOfScope.is(&materialize(lib.root(), &create).unwrap_err()));
    assert!(!outside.exists());
}

#[cfg(unix)]
#[test]
fn before_covers_the_executable_bit() {
    use std::os::unix::fs::PermissionsExt;
    let (_tmp, lib) = tree();
    materialize(lib.root(), &batch(vec![lib.put_note("run", "x").unwrap()])).unwrap();
    let stale = lib.put_note("run", "y").unwrap();
    assert_eq!(stale.before, Some(RepoEntry::of(b"x", false)));
    let note = lib.root().join("notes/run.md");
    fs::set_permissions(&note, fs::Permissions::from_mode(0o755)).unwrap();
    // Same bytes, different mode: the preview no longer matches.
    let e = materialize(lib.root(), &batch(vec![stale])).unwrap_err();
    assert_eq!(e.code, Code::PlanChanged.as_str());
    assert_eq!(
        lib.put_note("run", "y").unwrap().before,
        Some(RepoEntry::of(b"x", true))
    );
}
