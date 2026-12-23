//! A machine that already has skills is imported and taken over (docs/m1-interfaces.md §12.18):
//! what was imported is replaced where it is, no second copy stays, whatever differs from the
//! import stops the preview by name, and a revert brings back every byte and permission.
use super::*;
use std::os::unix::fs::{symlink, PermissionsExt};

const GUIDE: &str =
    "---\nname: guide\ndescription: Fold paper evenly\n---\nFold along the grain.\n";
const RUN: &str = "#!/bin/sh\necho fold\n";
const PALETTE: &str =
    "---\nname: palette\ndescription: Pick paper colours\n---\nWarm greys first.\n";
const CARD: &str = "# Card\nUse 300 gsm.\n";

type Node = (u32, Vec<u8>);

/// Every node below `root` with its type, permissions and bytes or link target.
fn tree(root: &Path) -> BTreeMap<PathBuf, Node> {
    fn walk(dir: &Path, out: &mut BTreeMap<PathBuf, Node>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let mut bytes = Vec::new();
            if meta.is_symlink() {
                bytes = fs::read_link(&path)
                    .unwrap()
                    .into_os_string()
                    .into_encoded_bytes();
            } else if meta.is_dir() {
                walk(&path, out);
            } else {
                bytes = fs::read(&path).unwrap();
            }
            let mode = std::os::unix::fs::MetadataExt::mode(&meta);
            out.insert(path, (mode, bytes));
        }
    }
    let mut out = BTreeMap::new();
    if root.is_dir() {
        walk(root, &mut out);
    }
    out
}

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// A skill of three files in two subdirectories, with permissions worth keeping.
fn guide(dir: &Path) {
    fs::create_dir_all(dir.join("scripts")).unwrap();
    fs::create_dir_all(dir.join("references")).unwrap();
    fs::write(dir.join("SKILL.md"), GUIDE).unwrap();
    fs::write(dir.join("scripts/run.sh"), RUN).unwrap();
    fs::write(dir.join("references/card.md"), CARD).unwrap();
    chmod(&dir.join("SKILL.md"), 0o640);
    chmod(&dir.join("scripts/run.sh"), 0o755);
    chmod(&dir.join("references"), 0o750);
    chmod(dir, 0o711);
}

impl Device {
    fn at(&self, path: &str) -> PathBuf {
        self.home.join(path)
    }

    /// Published library, and fictional native configurations of all three agents.
    fn with_agents() -> Self {
        let a = Self::new();
        a.publish();
        a.three_natives([
            "# Paper\n\nTest first.\n",
            "# Codex\n\nSmall diffs.\n",
            "# Soul\n\nCalm.\n",
        ]);
        a
    }

    /// Import everything the three agents hold; a row's ID may be renamed.
    fn import_all(&self, ids: &[(&str, &str)]) {
        let mut params = json!({"sources":[
            {"agent":"claude-code","root":"~/.claude"},
            {"agent":"codex","root":"~/.codex"},
            {"agent":"hermes","root":"~/.hermes"}
        ]});
        let found = self.call("import.batch_preview", params.clone()).unwrap();
        let mut choices = json!({});
        for row in found["items"].as_array().unwrap() {
            if row["selectable"] == false {
                continue;
            }
            let id = match row["kind"].as_str().unwrap() {
                "note" if row["load"] == "always" => row["sources"][0]["agent"].as_str().unwrap(),
                _ => row["id"].as_str().unwrap(),
            };
            let id = ids
                .iter()
                .find(|(from, _)| *from == id)
                .map_or(id, |(_, to)| to);
            choices[row["key"].as_str().unwrap()] =
                json!({"id":id,"set":"common","encrypt":false,"secrets":{}});
        }
        params["choices"] = choices;
        let preview = self.call("import.batch_preview", params.clone()).unwrap();
        params["preview"] = preview["digest"].clone();
        let done = self.call("import.batch_commit", params).unwrap();
        assert_eq!(done["published"], true, "{done}");
    }

    fn take(&self) -> Value {
        let preview = self.call("local.takeover_preview", json!({})).unwrap();
        assert_eq!(preview["ready"], true, "{:#}", preview["blockers"]);
        self.call("local.takeover", json!({"plan": preview["plan"]}))
            .unwrap_or_else(|e| panic!("{e} {:?}", e.details))
    }
}

const ROOTS: [&str; 4] = [".claude", ".codex", ".agents", ".hermes"];

impl Device {
    /// What the agents have on this machine.
    fn agents(&self) -> BTreeMap<PathBuf, Node> {
        ROOTS.iter().flat_map(|r| tree(&self.at(r))).collect()
    }

    /// Every target is applied again: no plan has a change, and no byte or permission moves.
    fn settled(&self) {
        let before = self.agents();
        for target in AGENTS {
            let plan = self.call("local.plan", json!({"target":target})).unwrap();
            for file in plan["files"].as_array().unwrap() {
                assert_eq!(file["change"], "unchanged", "{target}: {plan}");
            }
            let applied = self.call("local.apply", json!({"target":target})).unwrap();
            assert_eq!(applied["writes"], 0, "{target}: {applied}");
        }
        self.quiet();
        assert_eq!(self.agents(), before);
    }

    fn give_back(&self, batch: &Value) {
        let revert = json!({"batch": batch});
        let preview = self
            .call("local.takeover_revert_preview", revert.clone())
            .unwrap();
        assert_eq!(preview["ready"], true, "{preview:#}");
        self.deny("local.takeover_revert", revert);
        self.call(
            "local.takeover_revert",
            json!({"batch": batch, "plan": preview["plan"]}),
        )
        .unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    }
}

/// One package in a plain directory with subdirectories and a script, linked by a second agent
/// and copied into a category by the third: imported and taken over through the service only.
#[test]
fn imported_skill_directories_are_taken_over_settled_and_given_back() {
    let a = Device::with_agents();
    let (place, linked) = (a.at(".claude/skills/guide"), a.at(".agents/skills/guide"));
    let (copy, category) = (
        a.at(".hermes/skills/guide"),
        a.at(".hermes/skills/paper/guide"),
    );
    guide(&place);
    guide(&category);
    fs::create_dir_all(linked.parent().unwrap()).unwrap();
    symlink(&place, &linked).unwrap();
    let before = a.agents();
    a.import_all(&[]);
    // Only a takeover replaces what Continuo has not written.
    let plan = a.call("local.plan", json!({"target":"claude-code"}));
    assert_eq!(plan.unwrap_err().code, "blocked");

    let preview = a.call("local.takeover_preview", json!({})).unwrap();
    assert_eq!(preview["ready"], true, "{:#}", preview["blockers"]);
    let has =
        |kind: &str, path: &Path| {
            preview["effects"].as_array().unwrap().iter().any(|e| {
                e["kind"] == kind && e["path"].as_str().is_some_and(|p| Path::new(p) == path)
            })
        };
    assert!(has("deletion", &place) && has("external_reference", &place));
    assert!(has("executable_content", &place.join("scripts/run.sh")));
    assert!(has("executable_content", &copy.join("scripts/run.sh")));
    assert!(has("deletion", &category));
    assert_eq!(a.agents(), before);
    a.deny("local.takeover", json!({"plan": preview["plan"]}));
    let done = a.take();

    for link in [&place, &linked] {
        assert!(fs::read_link(link).unwrap().starts_with(a.root()));
        assert_eq!(fs::read_to_string(link.join("SKILL.md")).unwrap(), GUIDE);
    }
    assert_eq!(
        fs::read_to_string(copy.join("scripts/run.sh")).unwrap(),
        RUN
    );
    assert!(fs::symlink_metadata(&copy).unwrap().is_dir());
    assert!(!category.exists());
    a.settled();

    // Later the layout wants a copy: the directory is private now, and the revert still brings
    // back the permissions of the one that was there.
    let layout = fs::read_to_string(a.root().join("layouts/default.toml")).unwrap();
    let agent = "agent = \"claude-code\"\n";
    assert!(layout.contains(agent), "{layout}");
    a.reviewed(
        "layouts/default.toml",
        &layout.replace(agent, &format!("{agent}install = \"copy\"\n")),
    );
    a.call("local.apply", json!({"target":"claude-code"}))
        .unwrap();
    let mode = fs::symlink_metadata(&place).unwrap().permissions().mode();
    assert_eq!(mode & 0o170777, 0o040700);
    a.give_back(&done["batch_id"]);
    assert_eq!(a.agents(), before);
}

/// Imported under another name and changed in the library since: the directory is still the
/// import. So is one whose `SKILL.md` is a link, whichever text it leads to.
#[test]
fn renamed_edited_and_linked_imports_leave_no_second_copy() {
    let a = Device::with_agents();
    let old = a.at(".claude/skills/guide");
    guide(&old);
    let (palette, outside) = (a.at(".claude/skills/palette"), a.at("texts/ink.md"));
    fs::create_dir_all(palette.join("texts")).unwrap();
    fs::write(palette.join("texts/palette.md"), PALETTE).unwrap();
    symlink("texts/palette.md", palette.join("SKILL.md")).unwrap();
    // Not imported: the text is outside what the agent's import may read.
    fs::create_dir_all(outside.parent().unwrap()).unwrap();
    fs::write(&outside, PALETTE.replace("palette", "ink")).unwrap();
    fs::create_dir_all(a.at(".claude/skills/ink")).unwrap();
    symlink(&outside, a.at(".claude/skills/ink/SKILL.md")).unwrap();
    let before = a.agents();
    a.import_all(&[("guide", "fold")]);
    a.reviewed("skills/fold/SKILL.md", &GUIDE.replace("grain", "crease"));
    let done = a.take();
    assert!(!old.exists());
    let fold = a.at(".claude/skills/fold");
    assert!(fs::read_to_string(fold.join("SKILL.md"))
        .unwrap()
        .contains("crease"));
    // The text was imported as a note: its skill is a file now, and nothing else moved.
    assert!(fs::symlink_metadata(palette.join("SKILL.md"))
        .unwrap()
        .is_file());
    for (path, node) in &before {
        if path.starts_with(palette.join("texts")) || path.starts_with(a.at(".claude/skills/ink")) {
            assert_eq!(a.agents().get(path), Some(node), "{path:?}");
        }
    }
    a.settled();
    a.give_back(&done["batch_id"]);
    assert_eq!(a.agents(), before);
}

/// A skills directory, or a whole configuration directory, that is itself a link is not read
/// through. The refusal names it and says what to do, whichever way the import was asked for.
#[test]
fn an_import_names_the_linked_directory_it_will_not_read_through() {
    let a = Device::with_agents();
    let real = a.at("elsewhere/skills");
    fs::create_dir_all(real.join("fold")).unwrap();
    fs::write(real.join("fold/SKILL.md"), "---\nname: fold\n---\n").unwrap();
    let batch = |agent: &str, root: &str| {
        a.call(
            "import.batch_preview",
            json!({"sources": [{"agent": agent, "root": root}]}),
        )
    };
    let refused = |result: Result<Value>, link: &str| {
        let e = result.unwrap_err();
        let details = e.details.clone().unwrap();
        assert_eq!(e.code, "out_of_scope", "{e}");
        assert!(e.message.starts_with(&format!("{link} is a symbolic link")));
        assert_eq!(details["link"], link);
        assert!(details["next"].as_str().unwrap().contains("real directory"));
        let shown = format!("{} {details}", e.message);
        assert!(!shown.contains(a.home.to_str().unwrap()), "{shown}");
        assert!(!shown.contains("elsewhere"), "{shown}");
    };
    let skills = a.at(".claude/skills");
    let _ = fs::remove_dir_all(&skills);
    std::os::unix::fs::symlink(&real, &skills).unwrap();
    let before = tree(&a.at(".claude"));
    refused(batch("claude-code", "~/.claude"), "~/.claude/skills");
    refused(
        a.call(
            "import.preview",
            json!({"agent": "claude-code", "root": "~/.claude"}),
        ),
        "~/.claude/skills",
    );
    assert_eq!(tree(&a.at(".claude")), before);
    // The other agents are not held up by it.
    batch("codex", "~/.codex").unwrap();
    // As it says: a real directory with the same content.
    fs::remove_file(&skills).unwrap();
    fs::rename(&real, &skills).unwrap();
    let found = batch("claude-code", "~/.claude").unwrap();
    let items = found["items"].as_array().unwrap();
    assert!(items.iter().any(|i| i["id"] == "fold"), "{found}");

    fs::rename(a.at(".codex"), a.at("elsewhere/codex")).unwrap();
    std::os::unix::fs::symlink(a.at("elsewhere/codex"), a.at(".codex")).unwrap();
    refused(batch("codex", "~/.codex"), "~/.codex");
}
