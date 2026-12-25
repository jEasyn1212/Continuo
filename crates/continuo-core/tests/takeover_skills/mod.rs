//! A machine that already has skills is imported and taken over (docs/m1-interfaces.md §12.18):
//! what was imported is replaced where it is, no second copy stays, whatever differs from the
//! import stops the preview by name, and a revert brings back every byte and permission.
mod shared;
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
        self.take_with(json!({}))
    }

    fn take_with(&self, mut params: Value) -> Value {
        let preview = self.call("local.takeover_preview", params.clone()).unwrap();
        assert_eq!(preview["ready"], true, "{:#}", preview["blockers"]);
        params["plan"] = preview["plan"].clone();
        self.call("local.takeover", params)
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
    // Nobody but the person has what Continuo has not written replaced, and the plan names it.
    let claude = json!({"target":"claude-code"});
    let plan = a.call("local.plan", claude.clone()).unwrap();
    let mut said = plan["effects"].as_array().unwrap().iter();
    assert!(said.any(|e| e["kind"] == "takeover" && e["path"] == json!(place)));
    a.deny("local.apply", claude);
    assert_eq!(a.agents(), before);

    let preview = a.call("local.takeover_preview", json!({})).unwrap();
    assert_eq!(preview["ready"], true, "{:#}", preview["blockers"]);
    let has =
        |kind: &str, path: &Path| {
            preview["effects"].as_array().unwrap().iter().any(|e| {
                e["kind"] == kind && e["path"].as_str().is_some_and(|p| Path::new(p) == path)
            })
        };
    assert!(has("deletion", &place) && has("external_reference", &place));
    // Once by the skill it is in, wherever that goes.
    let script = "技能「guide」新增或改动了脚本、程序或其他非文字文件 scripts/run.sh";
    let said = preview["effects"].as_array().unwrap().iter();
    assert_eq!(said.filter(|e| e["detail"] == script).count(), 1);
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

const KIT: &str = "hub/kit";
/// Where the three agents look for skills.
const SHELVES: [&str; 3] = [".claude/skills", ".agents/skills", ".hermes/skills"];

fn kit_ids() -> Vec<String> {
    (1..=12).map(|n| format!("sheet-{n:02}")).collect()
}

impl Device {
    /// A checkout an earlier tool made, and a link to each of its skills for each agent.
    fn with_kit() -> Self {
        let a = Self::with_agents();
        let kit = a.at(KIT);
        for id in kit_ids() {
            let dir = kit.join("skills").join(&id);
            fs::create_dir_all(dir.join("references")).unwrap();
            let text = format!("---\nname: {id}\ndescription: Fold {id}\n---\nCrease it.\n");
            fs::write(dir.join("SKILL.md"), text).unwrap();
            fs::write(dir.join("references/card.md"), CARD).unwrap();
        }
        let git = |args: &[&str]| Git::default().run(&kit, args, None).unwrap();
        git(&["init", "--template=", "-b", "main"]);
        // Git 2.47 and later goes on tidying in the background after a commit, with lock files
        // that come and go while this folder is compared.
        git(&["config", "maintenance.auto", "false"]);
        let from = "https://source.invalid/art/paper-kit.git";
        git(&["remote", "add", "origin", from]);
        git(&["add", "--", "."]);
        git(&["commit", "-m", "kit"]);
        for shelf in SHELVES {
            fs::create_dir_all(a.at(shelf)).unwrap();
            for id in kit_ids() {
                // Written both ways, as people and tools do.
                let to = match id.ends_with('1') {
                    true => kit.join("skills").join(&id),
                    false => Path::new("../..").join(KIT).join("skills").join(&id),
                };
                symlink(to, a.at(shelf).join(&id)).unwrap();
            }
        }
        a
    }

    /// Import every skill of the kit; the person names the folder each link leads to.
    fn import_kit(&self) {
        let mut params = json!({"sources":[
            {"agent":"claude-code","root":"~/.claude"},
            {"agent":"codex","root":"~/.codex"},
            {"agent":"hermes","root":"~/.hermes"}
        ]});
        let found = self.call("import.batch_preview", params.clone()).unwrap();
        let rows = |found: &Value, id: &str| -> Vec<Value> {
            let items = found["items"].as_array().unwrap();
            items.iter().filter(|r| r["id"] == id).cloned().collect()
        };
        let mut vendors = Vec::new();
        for id in kit_ids() {
            let mut sources = Vec::new();
            for row in rows(&found, &id) {
                for s in row["sources"].as_array().unwrap() {
                    sources.push(json!({"agent":s["agent"],"path":row["external"]["path"]}));
                }
            }
            assert_eq!(sources.len(), 3, "{id}: {found:#}");
            vendors.push(json!({"id":id,"license":"MIT","sources":sources}));
        }
        params["vendors"] = json!(vendors);
        let found = self.call("import.batch_preview", params.clone()).unwrap();
        let mut choices = json!({});
        for id in kit_ids() {
            let row = &rows(&found, &id)[0];
            assert_eq!(row["selectable"], true, "{row:#}");
            choices[row["key"].as_str().unwrap()] = json!({"id":id,"set":"common"});
        }
        for row in found["items"].as_array().unwrap() {
            if row["load"] == "always" {
                choices[row["key"].as_str().unwrap()] =
                    json!({"id":row["sources"][0]["agent"],"set":"common"});
            }
        }
        params["choices"] = choices;
        let preview = self.call("import.batch_preview", params.clone()).unwrap();
        params["preview"] = preview["digest"].clone();
        let done = self.call("import.batch_commit", params).unwrap();
        assert_eq!(done["published"], true, "{done}");
    }

    /// Every link of the kit now leads into the library, or is a copy of it.
    fn assert_kit_taken(&self) {
        for (shelf, id) in SHELVES
            .iter()
            .flat_map(|s| kit_ids().into_iter().map(move |id| (s, id)))
        {
            let place = self.at(shelf).join(&id);
            match fs::read_link(&place) {
                Ok(to) => assert!(to.starts_with(self.root()), "{place:?} -> {to:?}"),
                Err(_) => assert!(*shelf == ".hermes/skills" && place.is_dir(), "{place:?}"),
            }
            assert_eq!(
                fs::read_to_string(place.join("references/card.md")).unwrap(),
                CARD
            );
        }
    }

    /// The local record of the folders named for an import, as an import before it existed, or
    /// one on another machine, leaves it.
    fn forget_import(&self) {
        let dir = continuo_core::v2::contract::LocalPaths::for_home(&self.home);
        let mut gone = 0;
        for entry in fs::read_dir(dir.config_dir()).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            if name.starts_with("import-sources-") {
                let mode = fs::metadata(&path).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o600);
                fs::remove_file(path).unwrap();
                gone += 1;
            }
        }
        assert_eq!(gone, 1);
    }
}

/// Three agents with a dozen links each into one checkout. Where the person named its folders for
/// the import nothing is left to decide; elsewhere the links go when the person chooses them.
/// Either way only the links move, and every one comes back.
#[test]
fn a_dozen_links_of_each_agent_go_checked_or_chosen_and_come_back() {
    let a = Device::with_kit();
    // Somebody else's: only the folder it leads to is called like one of the skills.
    let (tool, other) = (a.at("tools/sheet-01"), a.at(".hermes/skills/binding"));
    fs::create_dir_all(&tool).unwrap();
    fs::write(
        tool.join("SKILL.md"),
        "---\nname: binding\ndescription: Sew\n---\nSew.\n",
    )
    .unwrap();
    symlink(&tool, &other).unwrap();
    let (before, hub) = (a.agents(), tree(&a.at("hub")));
    a.import_kit();
    let preview = a.call("local.takeover_preview", json!({})).unwrap();
    assert_eq!(preview["ready"], true, "{:#}", preview["blockers"]);
    assert_eq!(preview["replaced_links"], json!([]));
    let kept = &preview["kept_links"];
    assert_eq!(kept.as_array().unwrap().len(), 1, "{kept:#}");
    assert_eq!(kept[0]["path"], json!(other));
    assert_eq!(kept[0]["original_target"], json!(tool));
    let done = a.take();
    a.assert_kit_taken();
    assert_eq!(fs::read_link(&other).unwrap(), tool);
    a.give_back(&done["batch_id"]);
    assert_eq!(a.agents(), before);
    assert_eq!(tree(&a.at("hub")), hub);

    // The same on a machine where nobody named those folders. The preview only reads where each
    // link points; the person chooses all of them at once.
    a.forget_import();
    let preview = a.call("local.takeover_preview", json!({})).unwrap();
    assert_eq!(preview["ready"], false);
    let blockers = preview["blockers"].as_array().unwrap();
    let mut links = Vec::new();
    for b in blockers {
        assert_eq!(b["kind"], "unverified_link", "{b:#}");
        let path = Path::new(b["path"].as_str().unwrap());
        assert_eq!(json!(fs::read_link(path).unwrap()), b["link"]);
        assert_eq!(b["behind"], "unread");
        links.push(b["path"].clone());
    }
    assert_eq!(links.len(), 36);
    assert_eq!(a.agents(), before);

    // One by one, or all; an agent may not choose for the person.
    let some = json!({"replace_links": links[1..]});
    let left = a.call("local.takeover_preview", some).unwrap();
    assert_eq!(left["ready"], false);
    assert_eq!(left["blockers"].as_array().unwrap().len(), 1);
    assert_eq!(left["blockers"][0]["path"], links[0]);
    let all = json!({"replace_links": links});
    for m in ["local.takeover_preview", "local.takeover"] {
        let mut params = all.clone();
        if m == "local.takeover" {
            params["plan"] = json!("0".repeat(64));
        }
        let refused = a.svc.call(&Caller::mcp(Policy::FULL), m, params);
        assert_eq!(refused.unwrap_err().code, "needs_local_confirmation", "{m}");
    }
    let ready = a.call("local.takeover_preview", all.clone()).unwrap();
    assert_eq!(ready["ready"], true, "{:#}", ready["blockers"]);
    let going = ready["replaced_links"].as_array().unwrap();
    assert_eq!(going.len(), 36);
    let summary = ready["summary"].to_string();
    assert!(summary.contains("36 个"), "{summary}");
    for path in &links {
        assert!(summary.contains(path.as_str().unwrap()), "{path}");
    }
    let params = json!({"plan": ready["plan"], "replace_links": links});
    a.deny("local.takeover", params.clone());
    // The confirmation is for these links as they are.
    let one = a.at(".hermes/skills/sheet-05");
    let to = fs::read_link(&one).unwrap();
    fs::remove_file(&one).unwrap();
    symlink("../../hub/kit/skills/sheet-06", &one).unwrap();
    let moved = a.call("local.takeover", params.clone()).unwrap_err();
    assert_eq!(moved.code, "plan_changed");
    fs::remove_file(&one).unwrap();
    symlink(&to, &one).unwrap();
    // So is the plan: without the choice it is another one.
    let unchosen = a.call("local.takeover", json!({"plan": ready["plan"]}));
    assert_eq!(unchosen.unwrap_err().code, "blocked");

    let done = a.take_with(all);
    a.assert_kit_taken();
    a.give_back(&done["batch_id"]);
    assert_eq!(a.agents(), before);
    assert_eq!(tree(&a.at("hub")), hub);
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
        assert_eq!(details["path"], link);
        assert!(details["reason"].as_str().unwrap().contains("链接"));
        let shown = format!("{} {details}", e.message);
        assert!(!shown.contains(a.home.to_str().unwrap()), "{shown}");
        shown
    };
    let skills = a.at(".claude/skills");
    let _ = fs::remove_dir_all(&skills);
    std::os::unix::fs::symlink(&real, &skills).unwrap();
    let before = tree(&a.at(".claude"));
    let shown = refused(batch("claude-code", "~/.claude"), "~/.claude/skills");
    assert!(!shown.contains("elsewhere"), "{shown}");
    let shown = refused(
        a.call(
            "import.preview",
            json!({"agent": "claude-code", "root": "~/.claude"}),
        ),
        "~/.claude/skills",
    );
    assert!(!shown.contains("elsewhere"), "{shown}");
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
    let shown = refused(batch("codex", "~/.codex"), "~/.codex");
    assert!(shown.contains("指到 ~/elsewhere/codex。"), "{shown}");
}

/// A link to a directory with a part Codex keeps to itself (`skills/.system`): that part is not
/// read, not even to find out that it is what the library has.
#[test]
fn what_an_agent_keeps_to_itself_is_not_read_through_a_link() {
    let a = Device::with_agents();
    let (place, shelf) = (a.at(".claude/skills/guide"), a.at(".codex/skills"));
    fs::create_dir_all(&place).unwrap();
    fs::write(place.join("SKILL.md"), GUIDE).unwrap();
    a.import_all(&[]);
    fs::remove_dir_all(&place).unwrap();
    fs::create_dir_all(&shelf).unwrap();
    fs::write(shelf.join("SKILL.md"), GUIDE).unwrap();
    symlink(&shelf, &place).unwrap();
    let preview = |a: &Device| a.call("local.takeover_preview", json!({})).unwrap();
    let same = preview(&a);
    assert_eq!(same["ready"], true, "{:#}", same["blockers"]);

    a.reviewed("skills/guide/.system/card.md", CARD);
    fs::create_dir(shelf.join(".system")).unwrap();
    fs::write(shelf.join(".system/card.md"), CARD).unwrap();
    let before = a.agents();
    let kept = preview(&a);
    assert_eq!(kept["ready"], false, "{kept:#}");
    let blockers = kept["blockers"].as_array().unwrap();
    assert_eq!(blockers.len(), 1, "{blockers:#?}");
    assert_eq!(blockers[0]["kind"], "unverified_link");
    assert_eq!(blockers[0]["path"], json!(place));
    assert_eq!(blockers[0]["behind"], "different");
    assert_eq!(a.agents(), before);
}
