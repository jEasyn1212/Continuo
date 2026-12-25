//! What a target no longer renders leaves the machine (docs/m1-interfaces.md §12.21): skills
//! as links and as copies, a note on demand and an MCP connection, for all three agents. The
//! preview lists it, one confirmation removes it, a rollback puts it back as it was, and
//! nothing but a real removal ever deletes anything.
mod alone;
mod away;
mod left;
mod switched;
use super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    os::unix::fs::PermissionsExt,
};

const SKILL: &str = "---\nname: fold\ndescription: Folds paper along a line.\n---\n\nFold once.\n";
const RUN: &str = "#!/bin/sh\necho fold\n";
const DESK: &str = "# Desk\n\nKeep the desk clear.\n";
const CRANE: &str = "transport = \"stdio\"\ncommand = \"paper-crane\"\nargs = [\"--quiet\"]\n";
const AGENTS: [&str; 3] = ["claude-code", "codex", "hermes"];
/// The person's own settings and connection, in the files connections are added to.
const MINE: [(&str, &str); 3] = [
    (
        ".claude.json",
        "{\n  \"theme\": \"paper\",\n  \"mcpServers\": {\n    \"mine\": { \"command\": \"my-own\" }\n  }\n}\n",
    ),
    (
        ".codex/config.toml",
        "# mine\nmodel = \"fictional\"\n\n[mcp_servers.mine] # keep\ncommand = \"my-own\"\n",
    ),
    (
        ".hermes/config.yaml",
        "# mine\nmodel: fictional\nmcp_servers:\n  mine: # keep\n    command: my-own\n",
    ),
];
/// Where each agent reads skills.
const ROOTS: [&str; 3] = [".claude/skills", ".agents/skills", ".hermes/skills"];

type Files = BTreeMap<PathBuf, (u32, Vec<u8>)>;

/// What was read, or `None` when nothing is there. Any other error is a failure of the test,
/// never "it is gone".
fn found<T>(read: std::io::Result<T>) -> Option<T> {
    match read {
        Ok(value) => Some(value),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => panic!("{e}"),
    }
}

/// Files, links and folders the agents own: everything but Continuo's own directories.
fn natives(lab: &Lab) -> Files {
    fn walk(dir: &Path, out: &mut Files) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let bytes = if meta.is_symlink() {
                let to = fs::read_link(&path).unwrap();
                to.into_os_string().into_encoded_bytes()
            } else if meta.is_dir() {
                walk(&path, out);
                Vec::new()
            } else {
                fs::read(&path).unwrap()
            };
            out.insert(path, (meta.permissions().mode(), bytes));
        }
    }
    let mut out = Files::new();
    for dir in [".claude", ".codex", ".agents", ".hermes"] {
        if exists(lab, dir) {
            walk(&lab.home.join(dir), &mut out);
        }
    }
    let json = lab.home.join(".claude.json");
    if let Some(meta) = found(fs::metadata(&json)) {
        let bytes = fs::read(&json).unwrap();
        out.insert(json, (meta.permissions().mode(), bytes));
    }
    out
}

/// `sets/common.toml` with these entries besides the imported instructions.
fn uses(lab: &Lab, more: &str) {
    let path = lab.library().join("sets/common.toml");
    let set = fs::read_to_string(path).unwrap();
    let end = ["skills = ", "mcp = "]
        .iter()
        .filter_map(|k| set.find(k))
        .min();
    let base = set[..end.unwrap_or(set.len())].trim_end();
    lab.reviewed_edit("sets/common.toml", format!("{base}\n{more}").as_bytes());
}
const ALL: &str = "skills = [\"fold\"]\nmcp = [\"crane\"]\n\n[[on_demand]]\nnote = \"desk\"\nwhen = \"tidying up\"\n";

fn does(lab: &Lab, method: &str, params: Value) -> Value {
    let (result, _) = lab.confirmed(method, params);
    result.unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
}
fn apply(lab: &Lab, target: &str) -> Value {
    let plan = lab.ok("local.plan", json!({ "target": target }));
    does(
        lab,
        "local.apply",
        json!({"target": target, "plan": plan["binding"]}),
    )
}

/// Three agents with instructions, a skill (a link for Claude Code and Codex, a copy for
/// Hermes), a note on demand and a connection next to the person's own.
fn furnished() -> Lab {
    let lab = Lab::new();
    three_agents(&lab);
    for (path, text) in MINE {
        fs::write(lab.home.join(path), text).unwrap();
        fs::set_permissions(lab.home.join(path), fs::Permissions::from_mode(0o600)).unwrap();
    }
    lab.reviewed_files(&[
        ("skills/fold/SKILL.md", SKILL.as_bytes(), false),
        ("skills/fold/scripts/run.sh", RUN.as_bytes(), true),
        ("notes/desk.md", DESK.as_bytes(), false),
        ("mcp/crane.toml", CRANE.as_bytes(), false),
    ]);
    // Hermes is the last target of the layout.
    let layout = fs::read_to_string(lab.library().join("layouts/default.toml")).unwrap();
    lab.reviewed_edit(
        "layouts/default.toml",
        format!("{layout}install = \"copy\"\n").as_bytes(),
    );
    uses(&lab, ALL);
    for target in AGENTS {
        apply(&lab, target);
    }
    lab
}

/// `path` (relative to HOME) → status, for one target.
fn status(lab: &Lab, target: &str) -> BTreeMap<String, Value> {
    let home = lab.home.canonicalize().unwrap();
    let status = lab.ok("local.status", json!({}));
    let rows = status["targets"].as_array().unwrap();
    let row = rows.iter().find(|r| r["target"] == target).unwrap();
    row["regions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let path = Path::new(r["region"]["path"].as_str().unwrap());
            let path = path.strip_prefix(&home).unwrap().display().to_string();
            let at = r["region"]["locator"].as_str();
            let at = at.filter(|l| l.starts_with('/')).unwrap_or("");
            (format!("{path}{at}"), r.clone())
        })
        .collect()
}
fn with_status(lab: &Lab, target: &str, wanted: &str) -> BTreeSet<String> {
    status(lab, target)
        .into_iter()
        .filter(|(_, r)| r["status"] == wanted)
        .map(|(path, _)| path)
        .collect()
}
fn set(paths: &[&str]) -> BTreeSet<String> {
    paths.iter().map(|p| (*p).to_owned()).collect()
}
/// Files of a preview or result with this change, relative to HOME.
fn changed(lab: &Lab, out: &Value, change: &str) -> BTreeSet<String> {
    let home = lab.home.canonicalize().unwrap();
    out["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["change"] == change)
        .map(|f| {
            let path = Path::new(f["path"].as_str().unwrap());
            path.strip_prefix(&home).unwrap().display().to_string()
        })
        .collect()
}
fn exists(lab: &Lab, path: &str) -> bool {
    found(fs::symlink_metadata(lab.home.join(path))).is_some()
}

/// The regions each agent has for the skill, the note on demand and the connection.
fn installed(i: usize) -> BTreeSet<String> {
    match i {
        0 => set(&[
            ".claude/skills/fold",
            ".claude/skills/desk/SKILL.md",
            ".claude.json/mcpServers/crane",
        ]),
        1 => set(&[
            ".agents/skills/fold",
            ".agents/skills/desk/SKILL.md",
            ".codex/config.toml/mcp_servers/crane",
        ]),
        _ => set(&[
            ".hermes/skills/fold",
            ".hermes/skills/fold/SKILL.md",
            ".hermes/skills/fold/scripts",
            ".hermes/skills/fold/scripts/run.sh",
            ".hermes/skills/desk/SKILL.md",
            ".hermes/config.yaml/mcp_servers/crane",
        ]),
    }
}

#[test]
fn what_leaves_the_library_leaves_every_agent_after_one_confirmation() {
    let lab = furnished();
    let full = natives(&lab);
    for (i, target) in AGENTS.iter().enumerate() {
        assert_eq!(with_status(&lab, target, "remove"), set(&[]));
        let clean = with_status(&lab, target, "clean");
        assert!(clean.is_superset(&installed(i)), "{target}: {clean:?}");
    }

    uses(&lab, "");
    let mut receipts = Vec::new();
    for (i, target) in AGENTS.iter().enumerate() {
        assert_eq!(
            with_status(&lab, target, "remove"),
            installed(i),
            "{target}"
        );
        let plan = lab.ok("local.plan", json!({ "target": target }));
        assert_eq!(plan["tier"], "confirm", "{plan}");
        let nodes: BTreeSet<_> = installed(i)
            .into_iter()
            .filter(|p| !p.ends_with("/crane"))
            .collect();
        assert!(changed(&lab, &plan, "remove").is_superset(&nodes), "{plan}");
        let shared = changed(&lab, &plan, "modify");
        assert!(shared.contains(MINE[i].0), "{plan}");
        // Nobody but the person at this machine removes anything.
        let params = json!({"target": target, "plan": plan["binding"]});
        lab.fail("local.apply", params.clone(), "needs_local_confirmation");
        let (result, shown) = lab.confirmed("local.apply", params);
        let done = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
        assert!(
            shown[0].summary.iter().any(|l| l.starts_with("删除")),
            "{:?}",
            shown[0].summary
        );
        assert!(shown[0]
            .effects
            .0
            .iter()
            .any(|e| e.kind == EffectKind::Deletion));
        receipts.push(done["receipt"].as_str().unwrap().to_owned());

        assert!(!exists(&lab, &format!("{}/fold", ROOTS[i])), "{target}");
        // The folder made around the note goes with it.
        assert!(!exists(&lab, &format!("{}/desk", ROOTS[i])), "{target}");
        let (path, text) = MINE[i];
        assert_eq!(fs::read_to_string(lab.home.join(path)).unwrap(), text);
        assert_eq!(
            status(&lab, target).len(),
            1,
            "only the instructions are left"
        );
        assert_eq!(with_status(&lab, target, "clean").len(), 1);
        let again = lab.ok("local.apply", json!({ "target": target }));
        assert_eq!(
            (&again["writes"], &again["receipt"]),
            (&json!(0), &Value::Null)
        );
    }
    let round = lab.ok("sync.run", json!({}));
    assert_eq!(round["apply"]["held"], json!([]), "{round}");
    assert!(round["apply"]["error"].is_null(), "{round}");

    // The receipt says what went away, and rolling back puts everything back as it was: bytes,
    // modes and links.
    for (i, (target, id)) in AGENTS.iter().zip(&receipts).enumerate().rev() {
        let listed = lab.ok("local.receipts", json!({ "target": target }));
        let row = &listed["receipts"][0];
        assert_eq!(row["id"], id.as_str());
        assert!(
            changed(&lab, row, "remove").contains(&format!("{}/fold", ROOTS[i])),
            "{row}"
        );
        let preview = lab.ok("local.rollback_preview", json!({ "receipt": id }));
        assert!(
            changed(&lab, &preview, "create").contains(&format!("{}/fold", ROOTS[i])),
            "{preview}"
        );
        does(&lab, "local.rollback", json!({ "receipt": id }));
    }
    assert_eq!(natives(&lab), full);
    lab.sentinel_intact();
}

fn held(lab: &Lab) -> Vec<String> {
    lab.ok("sync.held", json!({}))["held"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["item"].as_str().unwrap().to_owned())
        .collect()
}
fn round(lab: &Lab) -> Value {
    let out = lab.ok("sync.run", json!({}));
    assert!(out["apply"]["error"].is_null(), "{out}");
    out
}
fn accept(lab: &Lab, item: &str) -> String {
    let done = does(
        lab,
        "sync.decide",
        json!({"item": item, "decision": "accept"}),
    );
    done["record"].as_str().unwrap().to_owned()
}
/// What an agent reads: files with their modes, through links too. Where a link leads changes
/// while entries wait (from the library to a local copy), and folders made on the way to a
/// file stay behind.
fn files(all: &Files) -> Files {
    fn read(path: &Path, out: &mut Files) {
        // A link that leads nowhere gives an agent nothing to read.
        let Some(meta) = found(fs::metadata(path)) else {
            return;
        };
        if meta.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                read(&entry.unwrap().path(), out);
            }
        } else {
            let mode = meta.permissions().mode() & 0o100;
            out.insert(path.to_path_buf(), (mode, fs::read(path).unwrap()));
        }
    }
    let mut out = Files::new();
    let there = |p: &&PathBuf| found(fs::symlink_metadata(p)).is_some();
    for path in all.keys().filter(there) {
        read(path, &mut out);
    }
    out
}

/// Same files, same bytes, same execute bits; names what differs.
fn same(now: &Files, then: &Files) {
    let differs: Vec<String> = now
        .keys()
        .chain(then.keys())
        .filter(|p| now.get(*p) != then.get(*p))
        .map(|p| {
            let show = |all: &Files| {
                all.get(p)
                    .map(|(mode, bytes)| (*mode, String::from_utf8_lossy(bytes).into_owned()))
            };
            format!("{}: {:?}, was {:?}", p.display(), show(now), show(then))
        })
        .collect();
    assert!(differs.is_empty(), "{differs:#?}");
}

/// A removal that arrives with a sync is never carried out by itself: every entry waits as it
/// was, accepting it takes its files, links and keys away, and undoing that brings them back.
#[test]
fn an_arriving_removal_waits_and_is_carried_out_and_undone_per_entry() {
    let lab = furnished();
    let full = files(&natives(&lab));
    uses(&lab, "");
    let arrived = round(&lab);
    assert_eq!(arrived["apply"]["applied"], json!([]), "{arrived}");
    let entries = ["mcp:crane", "on_demand:desk", "skill:fold"];
    let wanted: BTreeSet<String> = AGENTS
        .iter()
        .flat_map(|a| entries.iter().map(move |e| format!("{a}:{e}")))
        .collect();
    assert_eq!(held(&lab).into_iter().collect::<BTreeSet<_>>(), wanted);
    same(&files(&natives(&lab)), &full);
    for target in AGENTS {
        lab.fail("local.apply", json!({ "target": target }), "blocked");
        let waiting = with_status(&lab, target, "remove");
        assert!(
            !waiting.is_empty(),
            "{target}: the library no longer has them"
        );
    }

    let mut records = Vec::new();
    for item in &wanted {
        let params = json!({"item": item, "decision": "accept"});
        lab.fail("sync.decide", params, "needs_local_confirmation");
        records.push(accept(&lab, item));
    }
    assert_eq!(held(&lab), Vec::<String>::new());
    for (i, target) in AGENTS.iter().enumerate() {
        assert!(!exists(&lab, &format!("{}/fold", ROOTS[i])), "{target}");
        assert!(
            !exists(&lab, &format!("{}/desk/SKILL.md", ROOTS[i])),
            "{target}"
        );
        let (path, text) = MINE[i];
        assert_eq!(fs::read_to_string(lab.home.join(path)).unwrap(), text);
        assert_eq!(with_status(&lab, target, "clean").len(), 1, "{target}");
        let again = lab.ok("local.apply", json!({ "target": target }));
        assert_eq!(again["writes"], 0, "{again}");
    }
    for record in records.iter().rev() {
        does(&lab, "sync.undo_apply", json!({ "record": record }));
    }
    same(&files(&natives(&lab)), &full);
    lab.sentinel_intact();
}

/// The folder made around a note on demand goes with the note, also when Finder looked into it.
/// What somebody put next to the note is theirs, and stays where it is. Taking the removal back
/// brings back both.
#[test]
fn the_folder_of_a_note_goes_unless_something_else_is_in_it() {
    let lab = furnished();
    let desk = |i: usize| lab.home.join(ROOTS[i]).join("desk");
    fs::write(desk(0).join("mine.md"), "Mine.\n").unwrap();
    fs::write(desk(1).join(".DS_Store"), "finder").unwrap();
    fs::create_dir(desk(2).join(".DS_Store")).unwrap();
    let full = files(&natives(&lab));
    uses(&lab, "");
    let receipts = AGENTS.map(|target| apply(&lab, target)["receipt"].clone());
    let within = |i: usize| -> Option<BTreeSet<String>> {
        let entries = found(fs::read_dir(desk(i)))?;
        let name = |e: std::io::Result<fs::DirEntry>| e.unwrap().file_name();
        Some(entries.map(|e| name(e).into_string().unwrap()).collect())
    };
    assert_eq!(within(0), Some(set(&["mine.md"])));
    assert_eq!(within(1), None);
    assert_eq!(within(2), Some(set(&[".DS_Store"])));
    for (target, receipt) in AGENTS.iter().zip(receipts).rev() {
        does(
            &lab,
            "local.rollback",
            json!({"target": target, "receipt": receipt}),
        );
    }
    same(&files(&natives(&lab)), &full);
    lab.sentinel_intact();
}

/// Two Codex homes read the same shared skills. What one of them stops using stays while the
/// other one uses it, and goes with the last one. What the person changed by hand is not
/// Continuo's to delete: it stays, says so, and leaves when the person decides that.
#[test]
fn what_another_landing_uses_or_the_person_edited_stays() {
    let lab = furnished();
    fs::create_dir_all(lab.home.join(".codex-two")).unwrap();
    let layout = fs::read_to_string(lab.library().join("layouts/default.toml")).unwrap();
    let two = "\n[[targets]]\nid = \"codex-two\"\nagent = \"codex\"\nhome = \"~/.codex-two\"\n";
    lab.reviewed_edit("layouts/default.toml", format!("{layout}{two}").as_bytes());
    apply(&lab, "codex-two");
    let shared = lab.home.join(".agents/skills/fold");
    let link = fs::read_link(&shared).unwrap();

    // Applied to one home only: the other one still has what it was approved with.
    uses(&lab, "mcp = [\"crane\"]\n");
    let plan = lab.ok("local.plan", json!({"target": "codex"}));
    assert!(
        !changed(&lab, &plan, "remove").contains(".agents/skills/fold"),
        "{plan}"
    );
    apply(&lab, "codex");
    assert_eq!(fs::read_link(&shared).unwrap(), link);
    assert!(exists(&lab, ".agents/skills/desk/SKILL.md"));
    // The first home is done with it, the second one is asked about it.
    assert!(!status(&lab, "codex").contains_key(".agents/skills/fold"));
    assert!(with_status(&lab, "codex-two", "remove").contains(".agents/skills/fold"));
    apply(&lab, "codex-two");
    assert!(!exists(&lab, ".agents/skills/fold"));

    // Hermes has a copy with a file and a connection the person changed. A folder other users
    // may look into now is no such change.
    let scripts = lab.home.join(".hermes/skills/fold/scripts");
    fs::set_permissions(&scripts, fs::Permissions::from_mode(0o755)).unwrap();
    let doc = lab.home.join(".hermes/skills/fold/SKILL.md");
    fs::write(&doc, format!("{SKILL}My own line.\n")).unwrap();
    let config = lab.home.join(".hermes/config.yaml");
    let text = fs::read_to_string(&config).unwrap();
    let mine = text.replace("paper-crane", "my-crane");
    fs::write(&config, &mine).unwrap();
    uses(&lab, "");
    let edited = with_status(&lab, "hermes", "edited");
    assert_eq!(
        edited,
        set(&[
            ".hermes/config.yaml/mcp_servers/crane",
            ".hermes/skills/fold/SKILL.md"
        ])
    );
    let plan = lab.ok("local.plan", json!({"target": "hermes"}));
    let gone = changed(&lab, &plan, "remove");
    assert!(!gone.iter().any(|p| p.contains("fold")), "{plan}");
    assert!(gone.contains(".hermes/skills/desk/SKILL.md"), "{plan}");
    let fold = kept_whole(&lab, "fold", "hermes", &[("SKILL.md", "edited")]);
    assert_eq!(plan["kept_packages"], json!([fold]), "{plan}");
    let steps = plan["manual_steps"].to_string();
    assert!(
        steps.contains("被手改过") && steps.contains("local.reclaim"),
        "{steps}"
    );
    apply(&lab, "hermes");
    assert!(fs::read_to_string(&doc)
        .unwrap()
        .ends_with("My own line.\n"));
    assert_eq!(fs::read_to_string(&config).unwrap(), mine);
    assert!(exists(&lab, ".hermes/skills/fold/scripts/run.sh"));
    assert_eq!(with_status(&lab, "hermes", "edited"), edited);
    assert_eq!(
        lab.ok("local.apply", json!({"target": "hermes"}))["writes"],
        0
    );

    // The person decides: their file goes and the rest of the copy after it, the connection
    // stays as their own.
    let reclaim = |path: &str, locator: Option<&str>, action: &str| {
        let mut p = json!({"target": "hermes", "path": path, "action": action});
        if let Some(at) = locator {
            p["locator"] = json!(at);
        }
        lab.ok("local.reclaim_preview", p.clone());
        does(&lab, "local.reclaim", p)
    };
    let refused = lab.fail(
        "local.reclaim_preview",
        json!({"target": "hermes", "path": "~/.hermes/skills/fold/SKILL.md", "action": "reclaim"}),
        "blocked",
    );
    assert_eq!(refused.code, "blocked");
    reclaim("~/.hermes/skills/fold/SKILL.md", None, "restore");
    assert!(!exists(&lab, ".hermes/skills/fold/SKILL.md"));
    reclaim(
        "~/.hermes/config.yaml",
        Some("/mcp_servers/crane"),
        "unmanage",
    );
    assert_eq!(fs::read_to_string(&config).unwrap(), mine);
    assert_eq!(with_status(&lab, "hermes", "edited"), set(&[]));
    assert_eq!(with_status(&lab, "hermes", "kept"), set(&[]));
    apply(&lab, "hermes");
    assert!(!exists(&lab, ".hermes/skills/fold"));
    lab.sentinel_intact();
}

/// What a preview says about the folder of `skill` that stays in Hermes as a whole.
fn kept_whole(lab: &Lab, skill: &str, target: &str, files: &[(&str, &str)]) -> Value {
    let root = lab.home.canonicalize().unwrap().join(ROOTS[2]).join(skill);
    let files: Vec<Value> = files
        .iter()
        .map(|(file, reason)| json!({"path": root.join(file), "reason": reason}))
        .collect();
    json!({"path": root, "entry": skill, "targets": [target], "files": files})
}

/// The folder of a skill goes as a whole or not at all. With a file, a folder or a link of the
/// person's in it, or a file they changed, every node stays as it is, whichever way the skill
/// leaves, and everything that describes the removal names what keeps it. Once the person moved
/// those files away the whole folder goes.
#[test]
fn a_skill_folder_with_something_of_the_person_in_it_stays_whole() {
    let lab = furnished();
    layouts(
        &lab,
        "desk",
        &target("claude-code", "claude-code", ".claude"),
    );
    round(&lab);
    let root = lab.home.join(".hermes/skills/fold");
    fs::write(root.join("user.txt"), "mine\n").unwrap();
    fs::create_dir_all(root.join("scripts/drafts/old")).unwrap();
    fs::write(root.join("scripts/drafts/old/a.md"), "mine\n").unwrap();
    std::os::unix::fs::symlink("user.txt", root.join("latest")).unwrap();
    let foreign = [
        ("latest", "foreign"),
        ("scripts/drafts", "foreign"),
        ("user.txt", "foreign"),
    ];
    let fold = json!([kept_whole(&lab, "fold", "hermes", &foreign)]);
    let packed = || -> Files {
        let all = natives(&lab);
        all.into_iter()
            .filter(|(p, _)| p.starts_with(&root))
            .collect()
    };
    let before = packed();
    let nodes = set(&[
        ".hermes/skills/fold",
        ".hermes/skills/fold/SKILL.md",
        ".hermes/skills/fold/scripts",
        ".hermes/skills/fold/scripts/run.sh",
    ]);
    let kept = |target: &str| {
        let status = lab.ok("local.status", json!({}));
        let rows = status["targets"].as_array().unwrap();
        let row = rows.iter().find(|r| r["target"] == target).unwrap();
        row["kept_packages"].clone()
    };
    let told = |lines: &Value| {
        let lines = lines.as_array().unwrap();
        lines.iter().any(|l| {
            let l = l.as_str().unwrap();
            ["整个留下", "latest", "scripts/drafts", "user.txt"]
                .iter()
                .all(|w| l.contains(w))
        })
    };
    assert_eq!(kept("hermes"), json!([]), "in use, nothing is kept back");

    // With the landing: every region of the folder stays in the preview, also what is as
    // Continuo wrote it.
    let preview = lab.ok("layout.preview_switch", json!({"layout": "desk"}));
    assert_eq!(preview["kept_packages"], fold, "{preview}");
    let rows = preview["retire"].as_array().unwrap();
    let inside: Vec<&Value> = rows
        .iter()
        .filter(|r| r["path"].as_str().unwrap().contains("/.hermes/skills/fold"))
        .collect();
    assert_eq!(inside.len(), nodes.len(), "{preview}");
    assert!(inside.iter().all(|r| r["fate"] == "keep"), "{preview}");

    // With the entry, through a plan.
    uses(&lab, "mcp = [\"crane\"]\n");
    assert_eq!(kept("hermes"), fold);
    assert_eq!(kept("codex"), json!([]));
    assert_eq!(with_status(&lab, "hermes", "kept"), nodes);
    let plan = lab.ok("local.plan", json!({"target": "hermes"}));
    assert_eq!(plan["kept_packages"], fold, "{plan}");
    assert!(told(&plan["manual_steps"]), "{plan}");
    let gone = changed(&lab, &plan, "remove");
    let desk = set(&[".hermes/skills/desk", ".hermes/skills/desk/SKILL.md"]);
    assert_eq!(gone, desk, "{plan}");

    // Through a sync: the entry says so while it waits, and so does the confirmation.
    let arrived = round(&lab);
    let of = |rows: &Value, id: &str| {
        let rows = rows.as_array().unwrap();
        let row = rows.iter().find(|h| h["item"] == *id);
        row.unwrap()["kept_packages"].clone()
    };
    let listed = lab.ok("sync.held", json!({}));
    assert_eq!(of(&listed["held"], "hermes:skill:fold"), fold);
    assert_eq!(of(&listed["held"], "codex:skill:fold"), json!([]));
    assert_eq!(of(&listed["held"], "hermes:on_demand:desk"), json!([]));
    let answered: Vec<&Value> = arrived["apply"]["held"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|h| h["kept_packages"] == fold)
        .collect();
    assert_eq!(answered.len(), 1, "{arrived}");
    let params = json!({"item": "hermes:skill:fold", "decision": "accept"});
    let (result, shown) = lab.confirmed("sync.decide", params);
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert!(told(&json!(shown[0].summary)), "{:?}", shown[0].summary);
    assert_eq!(packed(), before, "nothing in it moved");
    assert_eq!(kept("hermes"), fold);

    // Without them the whole folder goes.
    accept_all(&lab);
    uses(&lab, "");
    for path in ["user.txt", "latest"] {
        fs::remove_file(root.join(path)).unwrap();
    }
    let drafts = [("scripts/drafts", "foreign")];
    let plan = lab.ok("local.plan", json!({"target": "hermes"}));
    let left = json!([kept_whole(&lab, "fold", "hermes", &drafts)]);
    assert_eq!(plan["kept_packages"], left, "{plan}");
    fs::rename(root.join("scripts/drafts"), lab.home.join("drafts")).unwrap();
    assert_eq!(with_status(&lab, "hermes", "kept"), set(&[]));
    apply(&lab, "hermes");
    assert!(!exists(&lab, ".hermes/skills/fold"));
    assert!(exists(&lab, "drafts/old/a.md"));
    lab.sentinel_intact();
}

/// What Finder leaves in a folder of `root` somebody opened.
const FINDER: &str = ".DS_Store";
fn opened_in_finder(root: &Path) {
    for dir in [root.to_path_buf(), root.join("scripts")] {
        fs::write(dir.join(FINDER), b"\0\0\0\x01Bud1").unwrap();
    }
}

/// Opening a skill folder in Finder leaves a file there. It is nobody's work: the folder goes
/// all the same, whichever way the skill leaves, that file goes with it, no preview, question or
/// answer says a word about it, and a rollback brings it back. A link or a folder of that name
/// is somebody's.
#[test]
fn what_finder_left_in_a_skill_folder_goes_with_it() {
    let lab = furnished();
    layouts(
        &lab,
        "desk",
        &target("claude-code", "claude-code", ".claude"),
    );
    round(&lab);
    let root = lab.home.join(".hermes/skills/fold");
    let quiet = |what: &dyn std::fmt::Debug| {
        let text = format!("{what:?}");
        assert!(!text.contains(FINDER), "{text}");
    };
    let inside = |plan: &Value| -> BTreeSet<String> {
        let gone = changed(&lab, plan, "remove").into_iter();
        gone.filter(|p| p.contains("/skills/fold")).collect()
    };
    let nodes = set(&[
        ".hermes/skills/fold",
        ".hermes/skills/fold/SKILL.md",
        ".hermes/skills/fold/scripts",
        ".hermes/skills/fold/scripts/run.sh",
    ]);
    let clean = files(&natives(&lab));
    opened_in_finder(&root);

    // With the landing.
    let preview = lab.ok("layout.preview_switch", json!({"layout": "desk"}));
    assert_eq!(preview["kept_packages"], json!([]), "{preview}");
    quiet(&preview);
    let rows = preview["retire"].as_array().unwrap().iter();
    let fates: Vec<&Value> = rows
        .filter(|r| r["path"].as_str().unwrap().contains("/.hermes/skills/fold"))
        .map(|r| &r["fate"])
        .collect();
    assert_eq!(fates, vec!["release"; nodes.len()], "{preview}");

    // With the entry, through a plan, and back.
    let full = natives(&lab);
    uses(&lab, "mcp = [\"crane\"]\n");
    assert_eq!(with_status(&lab, "hermes", "kept"), set(&[]));
    quiet(&lab.ok("local.status", json!({})));
    let plan = lab.ok("local.plan", json!({"target": "hermes"}));
    assert_eq!(plan["kept_packages"], json!([]), "{plan}");
    assert_eq!(inside(&plan), nodes, "{plan}");
    quiet(&plan);
    let params = json!({"target": "hermes", "plan": plan["binding"]});
    let (done, shown) = lab.confirmed("local.apply", params);
    let done = done.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    quiet(&(&done, &shown[0].summary, &shown[0].effects));
    assert!(!exists(&lab, ".hermes/skills/fold"));
    let receipt = json!({"receipt": done["receipt"]});
    quiet(&lab.ok("local.rollback_preview", receipt.clone()));
    let (done, shown) = lab.confirmed("local.rollback", receipt);
    quiet(&(done.unwrap(), &shown[0].summary, &shown[0].effects));
    assert_eq!(natives(&lab), full);

    // Through a sync, and back.
    quiet(&round(&lab));
    quiet(&lab.ok("sync.held", json!({})));
    let params = json!({"item": "hermes:skill:fold", "decision": "accept"});
    let (done, shown) = lab.confirmed("sync.decide", params);
    let done = done.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    quiet(&(&done, &shown[0].summary, &shown[0].effects));
    assert!(!exists(&lab, ".hermes/skills/fold"));
    let undo = json!({"record": done["record"]});
    does(&lab, "sync.undo_apply", undo);
    same(&files(&natives(&lab)), &clean);

    // Next to something of the person's it stays with everything else, and only that is named.
    opened_in_finder(&root);
    fs::write(root.join("user.txt"), "mine\n").unwrap();
    let before = natives(&lab);
    let kept = |file: &str| {
        let plan = lab.ok("layout.preview_switch", json!({"layout": "desk"}));
        let whole = kept_whole(&lab, "fold", "hermes", &[(file, "foreign")]);
        assert_eq!(plan["kept_packages"], json!([whole]), "{plan}");
    };
    kept("user.txt");
    fs::remove_file(root.join("user.txt")).unwrap();
    // The name alone excuses nothing.
    let named = root.join("scripts").join(FINDER);
    fs::remove_file(&named).unwrap();
    std::os::unix::fs::symlink("run.sh", &named).unwrap();
    kept("scripts/.DS_Store");
    fs::remove_file(&named).unwrap();
    fs::create_dir(&named).unwrap();
    kept("scripts/.DS_Store");
    fs::remove_dir(&named).unwrap();
    let plan = lab.ok("layout.preview_switch", json!({"layout": "desk"}));
    assert_eq!(plan["kept_packages"], json!([]), "{plan}");

    // The landing leaves, with a file of the person's in the folder, and without.
    fs::write(root.join("user.txt"), "mine\n").unwrap();
    opened_in_finder(&root);
    switch(&lab, "desk");
    round(&lab);
    accept_all(&lab);
    let now = natives(&lab);
    for (path, node) in before.iter().filter(|(p, _)| p.starts_with(&root)) {
        assert_eq!(now.get(path), Some(node), "{path:?}");
    }
    lab.sentinel_intact();
}

/// Going back to before the skill was installed takes the file along too; a file of the
/// person's still stops it.
#[test]
fn what_finder_left_does_not_stop_the_rollback_of_an_install() {
    let lab = furnished();
    let root = lab.home.join(".hermes/skills/fold");
    opened_in_finder(&root);
    fs::write(root.join("user.txt"), "mine\n").unwrap();
    let listed = lab.ok("local.receipts", json!({"target": "hermes"}));
    let receipt = json!({"receipt": listed["receipts"][0]["id"]});
    let before = natives(&lab);
    let (stopped, _) = lab.confirmed("local.rollback", receipt.clone());
    let error = stopped.unwrap_err();
    assert!(
        continuo_core::v2::contract::Code::ExternalChange.is(&error),
        "{error}"
    );
    assert_eq!(natives(&lab), before);
    fs::remove_file(root.join("user.txt")).unwrap();
    let preview = lab.ok("local.rollback_preview", receipt.clone());
    assert!(!preview.to_string().contains(FINDER), "{preview}");
    does(&lab, "local.rollback", receipt);
    assert!(!exists(&lab, ".hermes/skills/fold"));
    lab.sentinel_intact();
}

/// Files the way a person arranges them: what is before the connection Continuo wrote, the
/// connection, and what is after it.
const ARRANGED: [(&str, &str, &str, &str); 3] = [
    (
        ".claude.json",
        "{ \"theme\":\"pap\\u0065r\",\r\n\t\"mcpServers\" : {\"mine\":{ \"command\" :\"my-own\"} ,",
        " \"crane\":{\"type\":\"stdio\",\"command\":\"paper-crane\", \"args\":[ \"--quiet\" ]},",
        "\r\n\t \"z\":{\"command\":\"z\"} }  ,\"last\": [1,  2] }",
    ),
    (
        ".codex/config.toml",
        "# mine\nmodel   = \"fictional\" # as it is\n\n[mcp_servers.mine] # keep\ncommand = 'my-own'\n",
        "\n[mcp_servers.crane]\ncommand   = 'paper-crane'\nargs = [ '--quiet' ]\n",
        "\n# about paper\n[projects.paper] # x\ntrust_level = 'trusted'",
    ),
    (
        ".hermes/config.yaml",
        "# mine\nmodel:   fictional\nmcp_servers: { mine: { command: 'my-own' }",
        ", crane: {command: paper-crane, args: [\"--quiet\"], enabled: true}",
        " } # belongs to me\ndisplay: {compact:   true}\n",
    ),
];

/// Only the connection goes from a file the person arranged their own way: every other byte
/// stays, for each of the three formats.
#[test]
fn a_connection_leaves_a_hand_arranged_file_as_it_was() {
    let lab = furnished();
    for (target, (path, before, crane, after)) in AGENTS.iter().zip(ARRANGED) {
        fs::write(lab.home.join(path), format!("{before}{crane}{after}")).unwrap();
        assert_eq!(with_status(&lab, target, "edited"), set(&[]), "{target}");
    }
    uses(&lab, "");
    for (target, (path, before, _, after)) in AGENTS.iter().zip(ARRANGED) {
        let plan = lab.ok("local.plan", json!({ "target": target }));
        assert!(changed(&lab, &plan, "modify").contains(path), "{plan}");
        apply(&lab, target);
        let left = fs::read_to_string(lab.home.join(path)).unwrap();
        assert_eq!(left, format!("{before}{after}"), "{target}");
    }
    lab.sentinel_intact();
}

/// A file written so that its connection cannot be taken out alone stays as it is, also when
/// the removal is confirmed. The preview, the confirmation, the answer and the status say what
/// the person takes out, and once they did nothing is left on record.
#[test]
fn a_connection_that_cannot_be_taken_out_alone_is_left_to_the_person() {
    let lab = furnished();
    let config = lab.home.join(".hermes/config.yaml");
    let crane = "? crane : {command: paper-crane, args: [--quiet], enabled: true}, ";
    let text = format!("mcp_servers: {{{crane}mine: {{command:   'q'}}}} # mine\n");
    fs::write(&config, &text).unwrap();
    let region = ".hermes/config.yaml/mcp_servers/crane";
    assert_eq!(status(&lab, "hermes")[region]["status"], "clean");
    layouts(
        &lab,
        "desk",
        &target("claude-code", "claude-code", ".claude"),
    );
    let told = |lines: &Value| {
        let lines = lines.as_array().unwrap();
        lines.iter().any(|l| {
            let l = l.as_str().unwrap();
            l.contains(".hermes/config.yaml") && l.contains("手工删掉 crane")
        })
    };
    let kept = || {
        assert_eq!(fs::read_to_string(&config).unwrap(), text);
        assert_eq!(status(&lab, "hermes")[region]["status"], "kept");
        assert_eq!(status(&lab, "hermes")[region]["actions"], json!([]));
    };

    // With the entry, through the decision of a sync.
    uses(
        &lab,
        "skills = [\"fold\"]\n\n[[on_demand]]\nnote = \"desk\"\nwhen = \"tidying up\"\n",
    );
    round(&lab);
    let params = json!({"item": "hermes:mcp:crane", "decision": "accept"});
    let (result, shown) = lab.confirmed("sync.decide", params);
    let done = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert!(told(&json!(shown[0].summary)), "{:?}", shown[0].summary);
    assert!(told(&done["manual_steps"]), "{done}");
    kept();
    accept_all(&lab);

    // With the rest of the target, through a plan.
    uses(&lab, "");
    let plan = lab.ok("local.plan", json!({"target": "hermes"}));
    assert!(told(&plan["manual_steps"]), "{plan}");
    let modified = changed(&lab, &plan, "modify");
    assert!(!modified.contains(".hermes/config.yaml"), "{plan}");
    let params = json!({"target": "hermes", "plan": plan["binding"]});
    let (result, shown) = lab.confirmed("local.apply", params);
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert!(told(&json!(shown[0].summary)), "{:?}", shown[0].summary);
    assert!(!exists(&lab, ".hermes/skills/fold"));
    kept();
    let again = lab.ok("local.apply", json!({"target": "hermes"}));
    assert_eq!(again["writes"], 0);

    // And with the whole landing.
    let preview = lab.ok("layout.preview_switch", json!({"layout": "desk"}));
    let rows = preview["retire"].as_array().unwrap();
    let row = rows.iter().find(|r| r["locator"] == "/mcp_servers/crane");
    assert_eq!(row.unwrap()["fate"], "keep", "{preview}");

    // The person takes it out. Nothing is left to say, and the record of it goes.
    fs::write(&config, text.replace(crane, "")).unwrap();
    assert_eq!(status(&lab, "hermes")[region]["status"], "remove");
    apply(&lab, "hermes");
    assert!(!status(&lab, "hermes").contains_key(region));
    assert_eq!(
        fs::read_to_string(&config).unwrap(),
        "mcp_servers: {mine: {command:   'q'}} # mine\n"
    );
    lab.sentinel_intact();
}

/// What `furnished` gives a landing, as the entries that wait name it.
fn entries(target: &str) -> BTreeSet<String> {
    let parts = [
        "always:claude-code-instructions",
        "always:codex-instructions",
        "always:hermes-soul",
        "mcp:crane",
        "on_demand:desk",
        "skill:fold",
    ];
    parts.map(|p| format!("{target}:{p}")).into()
}

/// "Not in the plan" is not "removed": while an agent's version is unknown, or the library
/// cannot be read, nothing goes, not even what a removal already asked for.
#[test]
fn nothing_goes_while_it_cannot_be_judged() {
    let lab = furnished();
    let full = natives(&lab);
    uses(&lab, "");
    // Codex and Hermes are there, but nobody can tell which version.
    let versions = [
        ".local/lib/node_modules/@openai/codex/package.json",
        ".hermes/hermes-agent/VERSION",
    ];
    let kept = versions.map(|p| fs::read(lab.home.join(p)).unwrap());
    for path in versions {
        fs::remove_file(lab.home.join(path)).unwrap();
    }
    let gone = |all: &Files| -> Files {
        files(all)
            .into_iter()
            .filter(|(p, _)| !p.ends_with(".hermes/hermes-agent/VERSION"))
            .collect()
    };
    let full = gone(&full);
    for target in ["codex", "hermes"] {
        lab.fail("local.plan", json!({ "target": target }), "blocked");
        lab.fail("local.apply", json!({ "target": target }), "blocked");
        assert_eq!(with_status(&lab, target, "remove"), set(&[]), "{target}");
    }
    round(&lab);
    let stopped: BTreeSet<String> = held(&lab)
        .into_iter()
        .filter(|i| !i.starts_with("claude-code:"))
        .collect();
    // The notes that always apply did not change, so nothing about them waits.
    let expected: BTreeSet<String> = (&entries("codex") | &entries("hermes"))
        .into_iter()
        .filter(|i| !i.contains(":always:"))
        .collect();
    assert_eq!(stopped, expected);
    for item in &stopped {
        let params = json!({"item": item, "decision": "accept"});
        let (result, _) = lab.confirmed("sync.decide", params);
        assert_eq!(result.unwrap_err().code, "blocked", "{item}");
    }
    same(&gone(&natives(&lab)), &full);
    for (path, bytes) in versions.iter().zip(&kept) {
        fs::write(lab.home.join(path), bytes).unwrap();
    }

    // The approved commit cannot be read: its note is damaged in the object store.
    let staging = lab.config().join("staging");
    let id = git(&staging, &["rev-parse", "main:sets/common.toml"]);
    let common = git(&staging, &["rev-parse", "--git-common-dir"]);
    let object = staging
        .join(common)
        .join("objects")
        .join(&id[..2])
        .join(&id[2..]);
    let good = fs::read(&object).unwrap();
    fs::set_permissions(&object, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&object, b"damaged").unwrap();
    for target in AGENTS {
        assert!(lab
            .batch("local.plan", json!({ "target": target }))
            .is_err());
        let (result, _) = lab.confirmed("local.apply", json!({ "target": target }));
        result.unwrap_err();
    }
    let _ = lab.batch("sync.run", json!({}));
    for item in ["claude-code:skill:fold", "hermes:mcp:crane"] {
        let params = json!({"item": item, "decision": "accept"});
        let (result, _) = lab.confirmed("sync.decide", params);
        result.unwrap_err();
    }
    same(&gone(&natives(&lab)), &full);
    // Readable again, the same removal is carried out.
    fs::write(&object, good).unwrap();
    // The first round sees the versions again, the next one judges with them.
    round(&lab);
    round(&lab);
    accept(&lab, "hermes:skill:fold");
    assert!(!exists(&lab, ".hermes/skills/fold"));
    lab.sentinel_intact();
}

/// Another layout next to `default`, without what `default` calls Codex and Hermes.
fn layouts(lab: &Lab, id: &str, targets: &str) {
    let layout = format!("title = \"{id}\"\n{targets}");
    lab.reviewed_files(&[(&format!("layouts/{id}.toml"), layout.as_bytes(), false)]);
}
fn target(id: &str, agent: &str, home: &str) -> String {
    format!("\n[[targets]]\nid = \"{id}\"\nagent = \"{agent}\"\nhome = \"~/{home}\"\n")
}
/// What the person sees before switching: every region that will go, `path#locator`.
fn switch(lab: &Lab, to: &str) -> (BTreeSet<String>, Value) {
    let preview = lab.ok("layout.preview_switch", json!({ "layout": to }));
    let home = lab.home.canonicalize().unwrap();
    let gone = preview["retire"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["fate"] == "release")
        .map(|r| {
            let path = Path::new(r["path"].as_str().unwrap());
            let at = r["locator"].as_str().unwrap_or("");
            format!("{}#{at}", path.strip_prefix(&home).unwrap().display())
        })
        .collect();
    let plan = preview["digest"].clone();
    let before = files(&natives(lab));
    let done = does(lab, "layout.select", json!({"layout": to, "plan": plan}));
    // The answer lists what waits, as the next sync does, and no agent file moved.
    assert_eq!(done["layout"], to);
    assert!(done["apply"]["error"].is_null(), "{done}");
    assert_eq!(done["apply"]["applied"], json!([]), "{done}");
    assert_eq!(waiting(&done), held(lab), "{done}");
    same(&files(&natives(lab)), &before);
    (gone, preview)
}
/// `apply.held` of an answer, as `sync.held` names the entries.
fn waiting(answer: &Value) -> Vec<String> {
    let rows = answer["apply"]["held"].as_array().unwrap();
    rows.iter()
        .map(|h| {
            let part = |name: &str| h["key"][name].as_str().unwrap().to_owned();
            [part("target"), part("slot"), part("id")].join(":")
        })
        .collect()
}
/// Every region Continuo has on this machine now, `path#locator`, from its own records.
fn regions(lab: &Lab) -> BTreeSet<String> {
    let home = lab.home.canonicalize().unwrap();
    let writer = continuo_core::v2::writer::Writer::new(
        &continuo_core::v2::contract::LocalPaths::for_home(&home),
    );
    let mut out = BTreeSet::new();
    for (path, fragments) in writer.ownership().unwrap() {
        let Ok(path) = path.strip_prefix(&home) else {
            continue;
        };
        for f in fragments.iter().filter(|f| f.sha256.is_some()) {
            let at = f.locator.as_deref().unwrap_or("");
            out.insert(format!("{}#{at}", path.display()));
        }
    }
    out.retain(|r| !r.starts_with(".config/"));
    out
}
/// Accept everything that waits, as the sync page offers it: one decision per landing, and one
/// for everything that waits for the same change of library code.
fn accept_all(lab: &Lab) -> Vec<String> {
    let mut records = Vec::new();
    while let Some(item) = held(lab).first() {
        let changes = lab.ok("sync.held", json!({}))["code_changes"].clone();
        records.push(match changes.get(0) {
            Some(change) => {
                let all = json!({"items": change["items"], "decision": "accept"});
                let done = does(lab, "sync.decide", all);
                done["record"].as_str().unwrap().to_owned()
            }
            None => accept(lab, item),
        });
    }
    records
}

/// Following a layout without Codex and Hermes: the preview lists what goes, nothing goes
/// before the person accepts that these landings leave, and then exactly that goes. Going back
/// brings the same content back.
#[test]
fn leaving_a_layout_removes_exactly_what_the_preview_listed() {
    let lab = furnished();
    layouts(
        &lab,
        "desk",
        &target("claude-code", "claude-code", ".claude"),
    );
    round(&lab);
    let full = files(&natives(&lab));
    let before = regions(&lab);

    let (listed, preview) = switch(&lab, "desk");
    assert_eq!(preview["removed"], json!(["codex", "hermes"]), "{preview}");
    assert!(
        listed.contains(".codex/AGENTS.md#<!-- continuo:start -->"),
        "{listed:?}"
    );
    assert!(
        listed.contains(".hermes/skills/fold/scripts/run.sh#"),
        "{listed:?}"
    );
    assert!(
        !listed.iter().any(|r| r.starts_with(".claude")),
        "{listed:?}"
    );
    same(&files(&natives(&lab)), &full);
    let arrived = round(&lab);
    assert_eq!(arrived["apply"]["applied"], json!([]), "{arrived}");
    same(&files(&natives(&lab)), &full);
    let waiting = held(&lab);
    assert!(
        waiting.iter().all(|i| !i.starts_with("claude-code:")),
        "{waiting:?}"
    );

    let item = waiting.iter().find(|i| i.starts_with("codex:")).unwrap();
    let (result, shown) = lab.confirmed("sync.decide", json!({"item": item, "decision": "accept"}));
    let first = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert!(
        shown[0].summary.iter().any(|l| l.starts_with("移除")),
        "{:?}",
        shown[0].summary
    );
    // Codex left as a whole; Hermes still waits.
    assert!(
        held(&lab).iter().all(|i| i.starts_with("hermes:")),
        "{:?}",
        held(&lab)
    );
    let second = accept_all(&lab);
    assert_eq!(second.len(), 1);
    let gone: BTreeSet<String> = before.difference(&regions(&lab)).cloned().collect();
    assert_eq!(gone, listed);
    for i in [1, 2] {
        assert!(!exists(&lab, &format!("{}/fold", ROOTS[i])));
        let (path, text) = MINE[i];
        assert_eq!(fs::read_to_string(lab.home.join(path)).unwrap(), text);
    }
    // The text these files had was imported, so nothing but the managed block was in them.
    for path in [".codex/AGENTS.md", ".hermes/SOUL.md"] {
        let left = found(fs::read_to_string(lab.home.join(path))).unwrap_or_default();
        assert!(!left.contains("continuo"), "{path}: {left}");
    }
    assert_eq!(round(&lab)["apply"]["held"], json!([]));

    // Both undone: every file is back. Accepted again, and the other layout again: the same.
    for record in [&second[0], first["record"].as_str().unwrap()] {
        does(&lab, "sync.undo_apply", json!({ "record": record }));
    }
    same(&files(&natives(&lab)), &full);
    let (listed, _) = switch(&lab, "default");
    assert_eq!(listed, set(&[]));
    round(&lab);
    accept_all(&lab);
    for target in AGENTS {
        if lab.ok("sync.held", json!({}))["pins"] == json!([]) {
            apply(&lab, target);
        }
    }
    same(&files(&natives(&lab)), &full);
    lab.sentinel_intact();
}

/// Straight after the switch, without a sync: a landing this machine never wrote is previewed
/// and written at once, the one that left waits for its decision, and text a sync applies by
/// itself still waits for a sync.
#[test]
fn after_a_switch_a_new_landing_is_written_and_a_leaving_one_is_decided() {
    let lab = furnished();
    fs::create_dir_all(lab.home.join(".claude-two")).unwrap();
    layouts(
        &lab,
        "travel",
        &(target("claude-code", "claude-code", ".claude")
            + &target("spare", "claude-code", ".claude-two")
            + &target("hermes", "hermes", ".hermes")
            + "install = \"copy\"\n"),
    );
    round(&lab);
    let (listed, _) = switch(&lab, "travel");
    let items = held(&lab);
    assert!(items.iter().any(|i| i.starts_with("codex:")), "{items:?}");
    // The new one is not decided entry by entry: writing it is the person's to start.
    assert!(items.iter().all(|i| i.starts_with("codex:")), "{items:?}");
    assert!(status(&lab, "spare").is_empty(), "nothing was written yet");
    let plan = lab.ok("local.plan", json!({"target": "spare"}));
    assert_eq!(changed(&lab, &plan, "remove"), set(&[]), "{plan}");
    assert_ne!(apply(&lab, "spare")["writes"], 0);
    assert!(exists(&lab, ".claude-two/skills/fold"));
    let before = regions(&lab);
    let items = held(&lab);
    assert!(items.iter().all(|i| i.starts_with("codex:")), "{items:?}");
    assert_eq!(accept_all(&lab).len(), 1);
    let gone: BTreeSet<String> = before.difference(&regions(&lab)).cloned().collect();
    assert_eq!(gone, listed);

    // Text that arrived without a sync yet is applied by the next one; the switch itself does
    // not do it.
    lab.reviewed_files(&[("notes/desk.md", b"# Desk\n\nTwo lamps.\n", false)]);
    let desk = |lab: &Lab| fs::read_to_string(lab.home.join(".claude/skills/desk/SKILL.md"));
    switch(&lab, "default");
    assert!(!desk(&lab).unwrap().contains("Two lamps."));
    round(&lab);
    assert!(desk(&lab).unwrap().contains("Two lamps."));
    lab.sentinel_intact();
}

/// Imported and not written yet: this machine approved where the landings are, and nothing in
/// them. After a switch their first write is still one confirmed apply.
#[test]
fn an_imported_landing_is_still_written_for_the_first_time_after_a_switch() {
    let lab = Lab::new();
    three_agents(&lab);
    fs::write(lab.home.join(MINE[0].0), MINE[0].1).unwrap();
    lab.reviewed_files(&[
        ("skills/fold/SKILL.md", SKILL.as_bytes(), false),
        ("skills/fold/scripts/run.sh", RUN.as_bytes(), true),
    ]);
    uses(&lab, "skills = [\"fold\"]\n");
    layouts(
        &lab,
        "travel",
        &(target("claude-code", "claude-code", ".claude")
            + &target("codex", "codex", ".codex")
            + &target("hermes", "hermes", ".hermes")),
    );
    switch(&lab, "travel");
    assert_eq!(held(&lab), Vec::<String>::new());
    for (target, root) in AGENTS.iter().zip(ROOTS) {
        let plan = lab.ok("local.plan", json!({ "target": target }));
        assert_eq!(plan["tier"], "confirm", "{plan}");
        assert_ne!(apply(&lab, target)["writes"], 0);
        assert!(exists(&lab, &format!("{root}/fold")));
    }
    assert_eq!(held(&lab), Vec::<String>::new());

    // Once written it is no longer the first time: another switch is decided.
    layouts(
        &lab,
        "desk",
        &target("claude-code", "claude-code", ".claude"),
    );
    lab.reviewed_files(&[("skills/fold/scripts/run.sh", b"#!/bin/sh\necho two\n", true)]);
    round(&lab);
    lab.fail("local.plan", json!({"target": "claude-code"}), "blocked");
    lab.sentinel_intact();
}

/// Working out what the new layout changes here can fail after the switch is done. The answer
/// says so, and the next sync lists it.
#[test]
fn a_switch_stays_done_when_what_it_changes_cannot_be_worked_out() {
    let lab = furnished();
    layouts(
        &lab,
        "desk",
        &target("claude-code", "claude-code", ".claude"),
    );
    round(&lab);
    let preview = lab.ok("layout.preview_switch", json!({"layout": "desk"}));
    let before = files(&natives(&lab));
    // This machine's list of programs has a typo.
    let programs = lab.home.join(".config/continuo/programs.toml");
    fs::write(&programs, "[programs.desk\n").unwrap();
    fs::set_permissions(&programs, fs::Permissions::from_mode(0o600)).unwrap();
    let params = json!({"layout": "desk", "plan": preview["digest"]});
    let done = does(&lab, "layout.select", params);
    fs::remove_file(&programs).unwrap();
    assert_eq!(done["layout"], "desk");
    assert!(done["apply"]["error"]["code"].is_string(), "{done}");
    assert!(
        done["next"].as_str().unwrap().contains("sync.run"),
        "{done}"
    );
    let listed = lab.ok("layout.list", json!({}));
    let rows = listed["layouts"].as_array().unwrap();
    let selected = rows.iter().find(|l| l["selected"] == true).unwrap();
    assert_eq!(selected["id"], "desk");
    same(&files(&natives(&lab)), &before);
    assert_eq!(held(&lab), Vec::<String>::new());

    round(&lab);
    let items = held(&lab);
    for left in ["codex:", "hermes:"] {
        assert!(items.iter().any(|i| i.starts_with(left)), "{items:?}");
    }
    lab.sentinel_intact();
}

/// A landing leaves the layout while its agent was just uninstalled, or nobody can tell its
/// version any more: that it left is known, what is in its files now is not. The preview does
/// not promise a removal, no decision makes one, and the same decision works once the agent
/// can be judged again.
#[test]
fn a_landing_that_leaves_while_its_agent_is_gone_waits() {
    let lab = furnished();
    layouts(
        &lab,
        "desk",
        &target("claude-code", "claude-code", ".claude"),
    );
    round(&lab);
    // Codex is uninstalled, Hermes lost the file that says its version.
    let codex = lab.home.join(".local/lib/node_modules/@openai");
    let away = lab.home.join("uninstalled");
    fs::rename(&codex, &away).unwrap();
    let version = lab.home.join(".hermes/hermes-agent/VERSION");
    let known = fs::read(&version).unwrap();
    fs::remove_file(&version).unwrap();
    let full = files(&natives(&lab));
    let before = regions(&lab);

    let (listed, preview) = switch(&lab, "desk");
    assert_eq!(preview["removed"], json!(["codex", "hermes"]), "{preview}");
    assert_eq!(listed, set(&[]), "{preview}");
    let rows = preview["retire"].as_array().unwrap();
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|r| r["fate"] == "keep"), "{preview}");
    round(&lab);
    let waiting = held(&lab);
    let all: BTreeSet<String> = waiting.iter().cloned().collect();
    assert_eq!(all, &entries("codex") | &entries("hermes"));
    for left in ["codex", "hermes"] {
        let mut items = waiting.iter().filter(|i| i.starts_with(left));
        let params = json!({"item": items.next().unwrap(), "decision": "accept"});
        let (result, shown) = lab.confirmed("sync.decide", params);
        let refused = result.unwrap_err();
        assert_eq!(refused.code, "blocked", "{refused}");
        assert_eq!(refused.details.unwrap()["waits_for"], left);
        assert!(shown.is_empty(), "nobody is asked");
    }
    same(&files(&natives(&lab)), &full);
    assert_eq!(regions(&lab), before);
    assert_eq!(held(&lab), waiting);

    fs::rename(&away, &codex).unwrap();
    fs::write(&version, known).unwrap();
    round(&lab);
    assert_eq!(held(&lab), waiting, "still the same decisions");
    assert_eq!(accept_all(&lab).len(), 2);
    for i in [1, 2] {
        assert!(!exists(&lab, &format!("{}/fold", ROOTS[i])));
        let (path, text) = MINE[i];
        assert_eq!(fs::read_to_string(lab.home.join(path)).unwrap(), text);
    }
    lab.sentinel_intact();
}

/// The same directories under other IDs: nothing is removed and installed again. Accepting one
/// side accepts the other, what both have is rewritten in place, and only what the new landing
/// does not have goes.
#[test]
fn a_new_id_for_the_same_root_takes_its_files_over() {
    for by_apply in [false, true] {
        let lab = furnished();
        let two = target("one", "claude-code", ".claude")
            + &target("two", "codex", ".codex")
            + &target("three", "hermes", ".hermes")
            + "install = \"copy\"\n";
        layouts(&lab, "renamed", &two);
        // The new layout brings one entry less.
        round(&lab);
        let full = files(&natives(&lab));
        let before = regions(&lab);
        let inode = |path: &str| {
            use std::os::unix::fs::MetadataExt;
            fs::symlink_metadata(lab.home.join(path)).unwrap().ino()
        };
        let link = inode(".claude/skills/fold");
        let script = inode(".hermes/skills/fold/scripts/run.sh");

        let (listed, preview) = switch(&lab, "renamed");
        assert_eq!(
            preview["removed"],
            json!(["claude-code", "codex", "hermes"])
        );
        assert_eq!(
            listed,
            set(&[]),
            "the new landings use all of it: {preview}"
        );
        if by_apply {
            // Straight to the landings of the new layout, as the page suggests.
            for id in ["one", "two", "three"] {
                let plan = lab.ok("local.plan", json!({ "target": id }));
                assert_eq!(changed(&lab, &plan, "remove"), set(&[]), "{plan}");
                assert!(plan["manual_steps"].to_string().contains("接手"), "{plan}");
                apply(&lab, id);
            }
            round(&lab);
        } else {
            round(&lab);
            let records = accept_all(&lab);
            assert_eq!(records.len(), 3, "one decision for both IDs of a root");
        }
        assert_eq!(held(&lab), Vec::<String>::new());
        same(&files(&natives(&lab)), &full);
        assert_eq!(regions(&lab), before);
        assert_eq!(inode(".claude/skills/fold"), link, "never removed");
        assert_eq!(
            inode(".hermes/skills/fold/scripts/run.sh"),
            script,
            "never removed"
        );
        let ledger = lab.ledger();
        let landings: Vec<&String> = ledger["landings"].as_object().unwrap().keys().collect();
        assert_eq!(landings, ["one", "three", "two"], "{ledger}");
        for id in ["one", "two", "three"] {
            assert_eq!(lab.ok("local.apply", json!({ "target": id }))["writes"], 0);
        }
        // An entry less for the new landings goes from the new landings.
        uses(&lab, "mcp = [\"crane\"]\n");
        apply(&lab, "one");
        assert!(!exists(&lab, ".claude/skills/fold"));
        lab.sentinel_intact();
    }
}

/// Links below the agents' folders that lead nowhere.
fn broken(lab: &Lab) -> Vec<PathBuf> {
    natives(lab)
        .into_keys()
        .filter(|p| {
            fs::symlink_metadata(p).unwrap().is_symlink() && found(fs::metadata(p)).is_none()
        })
        .collect()
}
/// Keys of the connections each agent would start.
fn connections(lab: &Lab) -> [bool; 3] {
    MINE.map(|(path, _)| {
        fs::read_to_string(lab.home.join(path))
            .unwrap()
            .contains("crane")
    })
}

/// From the Library page: an entry taken out of a set, deleted or renamed. The preview lists
/// what goes from every agent, the answer says it waits and not that it happened, and only
/// accepting it on this machine takes the key and the link away.
fn edited_in_the_library(way: &str) {
    let lab = furnished();
    for (kind, id) in [("mcp", "crane"), ("skill", "fold")] {
        let full = files(&natives(&lab));
        let linked = connections(&lab);
        let (action, method, mut params) = match way {
            "set" => {
                let set = lab.ok("library.read", json!({"kind": "set", "id": "common"}));
                let mut fields = set["fields"].clone();
                let list = ["mcp", "skills"][(kind == "skill") as usize];
                assert_eq!(fields[list], json!([id]));
                fields[list] = json!([]);
                let fields: toml::Table = serde_json::from_value(fields).unwrap();
                let content = toml_edit::ser::to_string(&fields).unwrap();
                let params = json!({"kind": "set", "id": "common", "content": content, "expected": set["version"]});
                ("write", "library.write", params)
            }
            _ => {
                let entry = lab.ok("library.read", json!({"kind": kind, "id": id}));
                let mut params = json!({"kind": kind, "id": id, "expected": entry["version"]});
                if way == "rename_id" {
                    params["new_id"] = json!(format!("{id}-two"));
                }
                (
                    way,
                    if way == "delete" {
                        "library.delete"
                    } else {
                        "library.rename_id"
                    },
                    params,
                )
            }
        };
        let mut asked = params.clone();
        asked["action"] = json!(action);
        let preview = lab.ok("library.preview", asked);
        let rows = preview["targets"].as_array().unwrap();
        assert_eq!(rows.len(), 3, "{way} {id}: {preview}");
        for (i, target) in AGENTS.iter().enumerate() {
            let row = rows.iter().find(|r| r["target"] == *target).unwrap();
            assert!(row.get("error").is_none(), "{way} {id}: {row}");
            assert_eq!(row["class"], "confirm", "{way} {id}: {row}");
            let listed = match (kind, way) {
                ("mcp", _) => changed(&lab, row, "modify").contains(MINE[i].0),
                // The same folder, now of the renamed entry.
                (_, "rename_id") => true,
                _ => changed(&lab, row, "remove").contains(&format!("{}/fold", ROOTS[i])),
            };
            assert!(listed, "{way} {id}: {row}");
        }
        params["plan"] = preview["plan"].clone();
        let done = does(&lab, method, params);
        assert_eq!(done["apply"]["applied"], json!([]), "{way} {id}: {done}");
        let waits = done["apply"]["held"].to_string();
        assert!(waits.contains(id), "{way} {id}: {done}");
        same(&files(&natives(&lab)), &full);
        assert_eq!(connections(&lab), linked, "{way} {id}");

        // What goes is accepted before what takes its name.
        let mut items = held(&lab);
        items.sort_by_key(|i| i.ends_with("-two"));
        for item in items {
            // The connections that load the skill's script from the library go together.
            let list = lab.ok("sync.held", json!({}));
            let all = list["code_changes"][0]["together"][0].as_array().cloned();
            match all.filter(|all| all.contains(&json!(item))) {
                Some(all) => {
                    let all: Vec<_> = all.iter().map(|i| json!({ "item": i })).collect();
                    let whole = json!({"items": all, "decision": "accept"});
                    does(&lab, "sync.decide", whole);
                }
                None if held(&lab).contains(&item) => {
                    accept(&lab, &item);
                }
                None => {}
            }
        }
        assert_eq!(broken(&lab), Vec::<PathBuf>::new(), "{way} {id}");
        assert_eq!(connections(&lab), [way == "rename_id"; 3], "{way} {id}");
        if way == "rename_id" {
            for (path, _) in MINE {
                let text = fs::read_to_string(lab.home.join(path)).unwrap();
                assert_eq!(text.matches("paper-crane").count(), 1, "{way}: {text}");
                assert!(text.contains("crane-two"), "{way}: {text}");
            }
            for root in ROOTS {
                let there = ["fold", "fold-two"].map(|n| exists(&lab, &format!("{root}/{n}")));
                assert_eq!(
                    there,
                    [kind == "mcp", kind == "skill"],
                    "{way} {id}: {root}"
                );
            }
        } else {
            for root in ROOTS {
                let there = exists(&lab, &format!("{root}/fold"));
                assert_eq!(there, kind == "mcp", "{way} {id}: {root}");
            }
        }
        // Nothing is left to do for the entry, and applying again writes nothing.
        assert_eq!(held(&lab), Vec::<String>::new(), "{way} {id}");
        let now = natives(&lab);
        for target in AGENTS {
            for left in ["remove", "kept", "edited", "update"] {
                assert_eq!(with_status(&lab, target, left), set(&[]), "{way} {id}");
            }
            let again = lab.ok("local.apply", json!({ "target": target }));
            assert_eq!(again["writes"], 0, "{way} {id}: {again}");
        }
        assert_eq!(natives(&lab), now, "{way} {id}");
        if way == "rename_id" {
            continue;
        }
        // Nothing else moved.
        for (path, text) in MINE {
            assert_eq!(fs::read_to_string(lab.home.join(path)).unwrap(), text);
        }
    }
    lab.sentinel_intact();
}

#[test]
fn an_entry_taken_out_of_a_set_leaves_every_agent() {
    edited_in_the_library("set");
}

#[test]
fn an_entry_deleted_in_the_library_leaves_every_agent() {
    edited_in_the_library("delete");
}

#[test]
fn an_entry_renamed_in_the_library_changes_its_name_in_every_agent() {
    edited_in_the_library("rename_id");
}

/// Accepting a removal is one transaction: when one of its files cannot be written, everything
/// is as it was and still waits, and the same decision works once the cause is gone.
#[test]
fn a_removal_that_fails_halfway_leaves_everything_as_it_was() {
    let lab = furnished();
    layouts(
        &lab,
        "desk",
        &target("claude-code", "claude-code", ".claude"),
    );
    round(&lab);
    let full = natives(&lab);
    switch(&lab, "desk");
    round(&lab);
    let waiting = held(&lab);
    let item = waiting.iter().find(|i| i.starts_with("hermes:")).unwrap();
    let before = files(&natives(&lab));
    // The folder of one file of the copied skill: others are removed before and after it.
    let locked = lab.home.join(".hermes/skills/fold/scripts");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
    let params = json!({"item": item, "decision": "accept"});
    let (result, _) = lab.confirmed("sync.decide", params);
    result.unwrap_err();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    same(&files(&natives(&lab)), &before);
    assert_eq!(natives(&lab).len(), full.len());
    assert_eq!(held(&lab), waiting, "it still waits");
    assert!(lab.ledger()["landings"]["hermes"].is_object());

    accept(&lab, item);
    assert!(!exists(&lab, ".hermes/skills/fold"));
    let (path, text) = MINE[2];
    assert_eq!(fs::read_to_string(lab.home.join(path)).unwrap(), text);
    lab.sentinel_intact();
}

/// A landing that was taken over leaves with the layout. Its files go like any other, and the
/// batch still gives everything back as it was before the takeover, whether or not the person
/// undid the decision first.
#[test]
fn a_landing_that_was_taken_over_can_leave_and_the_batch_still_reverts() {
    for undo in [true, false] {
        let lab = Lab::new();
        three_agents(&lab);
        layouts(
            &lab,
            "desk",
            &target("claude-code", "claude-code", ".claude"),
        );
        let before = native(&lab);
        let preview = lab.ok("local.takeover_preview", json!({}));
        assert_eq!(preview["ready"], true, "{}", preview["blockers"]);
        let taken = does(&lab, "local.takeover", json!({"plan": preview["plan"]}));
        let batch = taken["batch_id"].as_str().unwrap();
        let after = native(&lab);

        let (listed, _) = switch(&lab, "desk");
        assert_eq!(
            listed,
            set(&[
                ".codex/AGENTS.md#<!-- continuo:start -->",
                ".hermes/SOUL.md#<!-- continuo:start -->"
            ])
        );
        round(&lab);
        let records = accept_all(&lab);
        assert_eq!(records.len(), 2);
        for path in [".codex/AGENTS.md", ".hermes/SOUL.md"] {
            let text = found(fs::read_to_string(lab.home.join(path))).unwrap_or_default();
            assert!(!text.contains("continuo"), "{path}: {text}");
        }
        assert_eq!(lab.claude_md(), after[0]);

        if undo {
            for record in records.iter().rev() {
                does(&lab, "sync.undo_apply", json!({ "record": record }));
            }
            assert_eq!(native(&lab), after);
        }
        let shown = lab.ok("local.takeover_revert_preview", json!({ "batch": batch }));
        assert_eq!(shown["external_conflicts"], json!([]), "{undo}: {shown}");
        does(&lab, "local.takeover_revert", json!({ "batch": batch }));
        assert_eq!(native(&lab), before, "{undo}");
        lab.sentinel_intact();
    }
}

/// A landing of the new layout that is switched off on this machine keeps its files, and so
/// does another ID at the same directory while that one is off: neither is a removal.
#[test]
fn a_landing_that_is_switched_off_is_not_a_removal() {
    let lab = furnished();
    layouts(
        &lab,
        "renamed",
        &(target("claude-code", "claude-code", ".claude") + &target("two", "codex", ".codex")),
    );
    round(&lab);
    let full = files(&natives(&lab));
    let local = lab.config().join("local.toml");
    let text = fs::read_to_string(&local).unwrap();
    let off = |ids: &str| {
        let text = fs::read_to_string(&local).unwrap();
        let rest = text.lines().filter(|l| !l.starts_with("disabled"));
        let rest = rest.collect::<Vec<_>>().join("\n");
        fs::write(&local, format!("disabled = [{ids}]\n{rest}\n")).unwrap();
    };
    // Switched off in the layout this machine follows: nothing moves, and nobody can make it.
    off("\"codex\"");
    round(&lab);
    let waiting: BTreeSet<String> = held(&lab).into_iter().collect();
    assert_eq!(waiting, entries("codex"));
    for item in waiting {
        let params = json!({"item": item, "decision": "accept"});
        let (result, _) = lab.confirmed("sync.decide", params);
        let refused = result.unwrap_err();
        assert_eq!(refused.code, "blocked", "{refused}");
        assert_eq!(refused.details.unwrap()["waits_for"], "codex");
    }
    same(&files(&natives(&lab)), &full);
    fs::write(&local, &text).unwrap();
    round(&lab);
    assert_eq!(held(&lab), Vec::<String>::new());

    // The new layout has another ID for the same Codex home, and that one is off.
    off("\"two\"");
    let (listed, preview) = switch(&lab, "renamed");
    assert!(
        listed.iter().all(|r| r.starts_with(".hermes")),
        "{listed:?}"
    );
    let kept: Vec<&Value> = preview["retire"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["fate"] == "keep")
        .collect();
    assert!(!kept.is_empty(), "{preview}");
    round(&lab);
    let waiting: BTreeSet<String> = held(&lab).into_iter().collect();
    assert_eq!(waiting, &entries("codex") | &entries("hermes"));
    let item = waiting.iter().find(|i| i.starts_with("codex:")).unwrap();
    let params = json!({"item": item, "decision": "accept"});
    let (result, _) = lab.confirmed("sync.decide", params);
    let refused = result.unwrap_err();
    assert_eq!(refused.code, "blocked", "{refused}");
    assert_eq!(refused.details.unwrap()["waits_for"], "two");
    same(&files(&natives(&lab)), &full);

    // On again, it takes the files over: they are never removed.
    off("");
    round(&lab);
    accept(
        &lab,
        held(&lab).iter().find(|i| i.starts_with("two:")).unwrap(),
    );
    assert!(held(&lab).iter().all(|i| i.starts_with("hermes:")));
    same(&files(&natives(&lab)), &full);
    lab.sentinel_intact();
}

/// The same ID at another directory: the new place gets everything, the old one is cleaned,
/// also when the new layout keeps the shared skills of Codex in use.
#[test]
fn a_landing_that_moves_takes_everything_from_its_old_directory() {
    let lab = furnished();
    for dir in [".claude-two", ".codex-two"] {
        fs::create_dir_all(lab.home.join(dir)).unwrap();
    }
    layouts(
        &lab,
        "moved",
        &(target("claude-code", "claude-code", ".claude-two")
            + &target("codex", "codex", ".codex-two")
            + &target("hermes", "hermes", ".hermes")
            + "install = \"copy\"\n"),
    );
    round(&lab);
    let full = files(&natives(&lab));
    let before = regions(&lab);
    let (listed, _) = switch(&lab, "moved");
    assert!(listed.contains(".claude/skills/fold#"), "{listed:?}");
    assert!(
        listed.iter().any(|r| r.starts_with(".codex/config.toml#")),
        "{listed:?}"
    );
    assert!(
        !listed
            .iter()
            .any(|r| r.starts_with(".agents/") || r.starts_with(".hermes")),
        "still used: {listed:?}"
    );
    round(&lab);
    same(&files(&natives(&lab)), &full);
    let records = accept_all(&lab);
    let gone: BTreeSet<String> = before.difference(&regions(&lab)).cloned().collect();
    assert_eq!(gone, listed);
    assert!(exists(&lab, ".claude-two/skills/fold/scripts/run.sh"));
    assert!(exists(&lab, ".agents/skills/fold/scripts/run.sh"));
    assert!(!exists(&lab, ".claude/skills/fold"));
    let (path, text) = MINE[1];
    assert_eq!(fs::read_to_string(lab.home.join(path)).unwrap(), text);
    for record in records.iter().rev() {
        does(&lab, "sync.undo_apply", json!({ "record": record }));
    }
    let back = files(&natives(&lab));
    same(&back, &full);
    assert!(!exists(&lab, ".claude-two/skills/fold"));
    lab.sentinel_intact();
}

/// A connection that was taken away starts a program again when it comes back: that is a new
/// connection, whatever receipt it comes from. So does one that goes back to the program it
/// had before (§12.16).
#[test]
fn a_connection_that_comes_back_with_a_rollback_is_a_new_one() {
    let lab = Lab::new();
    three_agents(&lab);
    for (path, text) in MINE {
        fs::write(lab.home.join(path), text).unwrap();
        fs::set_permissions(lab.home.join(path), fs::Permissions::from_mode(0o600)).unwrap();
    }
    for (target, (path, mine)) in AGENTS.into_iter().zip(MINE) {
        let read = || fs::read_to_string(lab.home.join(path)).unwrap();
        let connection =
            |text: &str| lab.reviewed_files(&[("mcp/crane.toml", text.as_bytes(), false)]);
        connection(CRANE);
        uses(&lab, "mcp = [\"crane\"]\n");
        apply(&lab, target);
        let with = read();
        assert!(with.contains("paper-crane"), "{target}");
        connection(&CRANE.replace("paper-crane", "other-crane"));
        let changed = apply(&lab, target);
        let other = read();
        assert!(!other.contains("paper-crane"), "{target}");
        returns(&lab, &changed, &read, &other, &with);

        uses(&lab, "");
        let gone = apply(&lab, target);
        assert_eq!(read(), mine, "{target}");
        returns(&lab, &gone, &read, mine, &with);
    }
}

/// Taking `write` back turns `now` into `then`, and only the device owner can.
fn returns(lab: &Lab, write: &Value, read: &dyn Fn() -> String, now: &str, then: &str) {
    let receipt = json!({ "receipt": write["receipt"] });
    let preview = lab.ok("local.rollback_preview", receipt);
    let effects = preview["effects"].as_array().unwrap();
    let connects = |e: &&Value| e["kind"] == "mcp_connection" && e["entry"] == "crane";
    assert_eq!(effects.iter().filter(connects).count(), 1, "{preview}");
    let params = json!({"receipt": write["receipt"], "plan": preview["binding"]});
    for caller in [Caller::mcp(Policy::FULL), Caller::cli_batch(Policy::FULL)] {
        let e = lab
            .service
            .call(&caller, "local.rollback", params.clone())
            .unwrap_err();
        assert_eq!(e.code, "needs_local_confirmation");
        assert_eq!(read(), now);
    }
    let (result, shown) = grades::check("local.rollback mcp", || {
        lab.confirmed("local.rollback", params.clone())
    });
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(shown[0].binding, preview["binding"].as_str().unwrap());
    assert_eq!(read(), then);
}
