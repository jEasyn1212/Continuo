//! Every way content gets into an agent's files × every kind of content that has to be asked
//! about (§12.16). The same entries come in through each door, and each has to say the same of
//! them: which entry, which command, import, setting or file, and once.
//!
//! A new operation that writes, or a new kind of effect, fails here until it has its place.
use super::{
    install::{folded, install},
    *,
};
use crate::writings::{Asks, Writing, BODIES, HEADS, ORDINARY, REFERENCES};
use continuo_core::v2::contract::{catalog, display::display_safe, Effect, EffectKind};
use std::collections::BTreeSet;

const TARGET: &str = "claude-desk";
const DIR: &str = ".claude-desk";
const SKILL: &str = "---\nname: fold\ndescription: Folds.\nallowed-tools: Bash(*)\n---\n\nSay !`paper-fold`, see @~/paper-fold.md\n";
const HOUSE_RUNS: &str = "Write the test first.\n!`paper-date`\n@~/paper-extra.md\n";
const EVERYTHING: &str = "always = [\"house\", \"lines\"]\nskills = [\"fold\", \"many\"]\nmcp = [\"crane\"]\n\n[[on_demand]]\nnote = \"steps\"\nwhen = \"folding\"\n";

struct Kind {
    name: &'static str,
    kind: EffectKind,
    entry: &'static str,
    /// What the person reads of it.
    says: &'static str,
}

const fn kind(
    name: &'static str,
    kind: EffectKind,
    entry: &'static str,
    says: &'static str,
) -> Kind {
    Kind {
        name,
        kind,
        entry,
        says,
    }
}

const KINDS: [Kind; 10] = [
    kind(
        "a command in a note",
        EffectKind::DynamicCommand,
        "house",
        "文字「house」里新增或改动的这一行可能会运行命令：!`paper-date`",
    ),
    kind(
        "an import in a note",
        EffectKind::ExternalReference,
        "house",
        "文字「house」里新增或改动的这一行可能会读入别的文件：@~/paper-extra.md",
    ),
    kind(
        "a command in a note read on demand",
        EffectKind::DynamicCommand,
        "steps",
        "文字「steps」里新增或改动的这一行可能会运行命令：First !`paper-steps`.",
    ),
    kind(
        "a command in a skill",
        EffectKind::DynamicCommand,
        "fold",
        "技能「fold」的 SKILL.md 里新增或改动的这一行可能会运行命令：Say !`paper-fold`, see @~/paper-fold.md",
    ),
    kind(
        "an import in a skill",
        EffectKind::ExternalReference,
        "fold",
        "技能「fold」的 SKILL.md 里新增或改动的这一行可能会读入别的文件：Say !`paper-fold`, see @~/paper-fold.md",
    ),
    kind(
        "a setting of a skill",
        EffectKind::ToolPermission,
        "fold",
        "技能「fold」的 SKILL.md 开头的设置新增或改成：allowed-tools: Bash(*)",
    ),
    kind(
        "an executable of a skill",
        EffectKind::ExecutableBit,
        "fold",
        "技能「fold」的 scripts/run.sh 变成可执行",
    ),
    kind(
        "a script of a skill",
        EffectKind::ExecutableContent,
        "fold",
        "技能「fold」新增或改动了脚本、程序或其他非文字文件 scripts/run.sh",
    ),
    kind(
        "another file of a skill",
        EffectKind::ExecutableContent,
        "fold",
        "技能「fold」新增或改动了脚本、程序或其他非文字文件 data.txt",
    ),
    kind(
        "a connection",
        EffectKind::McpConnection,
        "crane",
        "新增一个 MCP 连接",
    ),
];

/// The skill `many`: every way of writing in [`crate::writings`] in a file of its own. The
/// references are together in one, as in the note `lines`.
fn many() -> Vec<(String, &'static Writing, String)> {
    let named = |dir: &'static str, end: &'static str, what: &'static str| {
        move |w: &'static Writing| (format!("{dir}/{}{end}", w.name), w, w.with(what))
    };
    let mode = "disable-model-invocation: true";
    let body = BODIES.iter().map(named("body", ".md", "paper.md"));
    let head = HEADS.iter().map(named("head", "/SKILL.md", mode));
    let ordinary = ORDINARY.iter().map(named("ordinary", "/SKILL.md", mode));
    body.chain(head).chain(ordinary).collect()
}

/// The note `lines` and `read.md` of the skill `many`: every reference in a paragraph of its own.
fn lines() -> String {
    let all: Vec<String> = REFERENCES.iter().map(|w| w.with("paper.md")).collect();
    all.join("\n\n") + "\n"
}

/// What is judged by its content, so that every door has to say it; the rest says what happens
/// to a file, a landing or the library.
fn by_content(kind: EffectKind) -> bool {
    use EffectKind::*;
    match kind {
        DynamicCommand | ExternalReference | ToolPermission | ExecutableBit | ExecutableContent
        | McpConnection => true,
        SecretDestination | Deletion | LayoutChange | VisibilityExpansion | RemoteChange
        | RepositoryRevert | Takeover | Unknown => false,
    }
}

macro_rules! doors {
    ($($method:literal => $door:ident,)*) => {
        const DOORS: &[&str] = &[$($method),*];
        $(#[test]
        fn $door() {
            for way in ["copy", "symlink"] {
                says_all($method, way, &enter::$door(way));
            }
        })*
    };
}

doors! {
    "local.apply" => applied,
    "sync.run" => held,
    "sync.decide" => accepted,
    "sync.undo_apply" => undone,
    "local.rollback" => rolled_back,
    "local.reclaim" => restored,
    "local.takeover" => taken_over,
    "layout.select" => switched,
}

/// Every one of [`KINDS`] is there once, in the same words, and nothing else of that sort but
/// links and what an adapter adds about a connection. Of the files of `many` and the paragraphs
/// of `lines` exactly those are there that have to be asked about.
fn says_all(door: &str, way: &str, effects: &[Effect]) {
    for k in KINDS {
        let said = |e: &&Effect| {
            (e.kind, e.entry.as_deref(), e.detail.as_str()) == (k.kind, Some(k.entry), k.says)
        };
        let times = effects.iter().filter(said).count();
        assert_eq!(times, 1, "{way}, {door}: {} in {effects:#?}", k.name);
    }
    let of = |entry: &str| {
        let ours = |e: &&Effect| e.entry.as_deref() == Some(entry) && by_content(e.kind);
        effects.iter().filter(ours).collect::<Vec<_>>()
    };
    let reads = lines();
    let reads: Vec<&str> = reads.lines().filter(|l| l.contains('@')).collect();
    let reads = |place: &str| -> Vec<String> {
        let what = "新增或改动的这一行可能会读入别的文件";
        let lines = reads.iter().map(|line| display_safe(line));
        lines
            .map(|line| format!("{place}里{what}：{line}"))
            .collect()
    };
    let said: Vec<&str> = of("lines").iter().map(|e| e.detail.as_str()).collect();
    assert_eq!(said, reads("文字「lines」"), "{way}, {door}");

    let (listed, files): (Vec<&Effect>, Vec<&Effect>) = of("many")
        .into_iter()
        .partition(|e| e.detail.starts_with("技能「many」的 read.md "));
    let said: Vec<&str> = listed.iter().map(|e| e.detail.as_str()).collect();
    assert_eq!(said, reads("技能「many」的 read.md "), "{way}, {door}");
    let files: BTreeSet<(EffectKind, &str)> = files
        .iter()
        .map(|e| {
            let file = e.detail.strip_prefix("技能「many」的 ");
            (e.kind, file.unwrap_or(&e.detail).split(' ').next().unwrap())
        })
        .collect();
    let all = many();
    // Putting back copies one by one is only tried with some.
    let some = |file: &str| door != "local.reclaim" || way == "symlink" || EDITED.contains(&file);
    let expected: BTreeSet<(EffectKind, &str)> = all
        .iter()
        .filter(|(file, ..)| some(file))
        .filter_map(|(file, w, _)| match w.asks {
            Asks::Nothing => None,
            Asks::Runs => Some((EffectKind::DynamicCommand, file.as_str())),
            Asks::Reads => Some((EffectKind::ExternalReference, file.as_str())),
            Asks::Settings => Some((EffectKind::ToolPermission, file.as_str())),
        })
        .collect();
    let (less, more) = (expected.difference(&files), files.difference(&expected));
    let differs: Vec<_> = less.chain(more).collect();
    assert!(differs.is_empty(), "{way}, {door}: {differs:#?}");

    let more: Vec<&Effect> = effects
        .iter()
        .filter(|e| {
            by_content(e.kind) && !(e.kind == EffectKind::ExternalReference && e.entry.is_none())
        })
        .filter(|e| !matches!(e.entry.as_deref(), Some("many" | "lines")))
        .filter(|e| !e.detail.starts_with("MCP 连接「crane」"))
        .filter(|e| KINDS.iter().all(|k| k.says != e.detail))
        .collect();
    assert!(more.is_empty(), "{way}, {door}: {more:#?}");
}

/// Files of `many` somebody edits before they are put back.
const EDITED: [&str; 4] = [
    "read.md",
    "body/fence.md",
    "head/dashes-inside/SKILL.md",
    "ordinary/block/SKILL.md",
];

/// Operations that write without being a door of their own.
const ELSEWHERE: [(&str, &[&str]); 5] = [
    (
        "ends in a round, which holds what has to be asked about",
        &[
            "library.write",
            "library.delete",
            "library.rename_id",
            "library.encrypt",
            "vendor.add",
            "vendor.update",
            "import.commit",
            "import.batch_commit",
            "layout.set_vars",
            "layout.save_from_local",
            "sync.resolve",
            "sync.unpin",
            "sync.rebuild",
            "repo.join",
        ],
    ),
    (
        "puts the files of the person back (`what_the_person_had_comes_back_judged`)",
        &["local.takeover_revert"],
    ),
    (
        "takes back what a write that stopped halfway did (`v2_service`, `grades`)",
        &["local.recover"],
    ),
    (
        "writes credentials, never entries (`v2_c3`, `grant_shared`)",
        &[
            "secret.grant",
            "secret.grant_again",
            "secret.revoke",
            "secret.forget",
        ],
    ),
    (
        "writes no agent's files",
        &[
            "repo.init",
            "repo.remote",
            "sync.remove_path_backup",
            "sync.repair",
            "sync.acknowledge",
            "secret.set",
            "secret.publish",
            "device.setup",
            "device.request",
            "device.approve",
            "device.confirm_recipient",
            "device.revoke",
            "recovery.create",
            "merge_driver.register",
            "adapter.install",
            "adapter.trust",
            "migrate07.commit",
        ],
    ),
];

#[test]
fn every_operation_and_every_kind_has_its_place() {
    let mut known: BTreeSet<&str> = DOORS.iter().copied().collect();
    for (_, methods) in ELSEWHERE {
        for method in methods {
            assert!(known.insert(method), "{method} is listed twice");
        }
    }
    let writes: BTreeSet<&str> = catalog::catalog()
        .iter()
        .filter(|op| op.access.write)
        .map(|op| op.method)
        .collect();
    assert_eq!(known, writes);
    let listed: BTreeSet<EffectKind> = KINDS.iter().map(|k| k.kind).collect();
    for name in [
        "dynamic_command",
        "external_reference",
        "tool_permission",
        "executable_bit",
        "executable_content",
        "mcp_connection",
        "secret_destination",
        "deletion",
        "layout_change",
        "visibility_expansion",
        "remote_change",
        "repository_revert",
        "takeover",
        "unknown",
    ] {
        let kind: EffectKind = serde_json::from_value(json!(name)).unwrap();
        assert_eq!(listed.contains(&kind), by_content(kind), "{name}");
    }
}

/// The library gives the shared set all of [`KINDS`], or none.
fn library(lab: &Lab, all: bool) {
    let common = format!("title = \"Shared\"\n{}", if all { EVERYTHING } else { "" });
    lab.reviewed(&[("sets/common.toml", common.as_bytes(), false)]);
}

/// The library holds every entry, nothing uses them yet and no landing is applied.
fn stocked(way: &str) -> Lab {
    let (lab, _) = folded();
    let many = many();
    let plain = "---\nname: many\ndescription: Many.\n---\n\nMany.\n";
    let lines = lines();
    let mut files = vec![
        ("skills/many/SKILL.md".to_owned(), plain),
        ("skills/many/read.md".to_owned(), lines.as_str()),
    ];
    files.extend(
        many.iter()
            .map(|(file, _, text)| (format!("skills/many/{file}"), text.as_str())),
    );
    let files: Vec<_> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_bytes(), false))
        .collect();
    lab.reviewed(&files);
    lab.reviewed(&[
        ("notes/lines.md", note("Lines", &lines).as_bytes(), false),
        (
            "notes/house.md",
            note("House rules", HOUSE_RUNS).as_bytes(),
            false,
        ),
        (
            "notes/steps.md",
            note("Steps", "First !`paper-steps`.\n").as_bytes(),
            false,
        ),
        ("skills/fold/SKILL.md", SKILL.as_bytes(), false),
        (
            "skills/fold/scripts/run.sh",
            b"#!/bin/sh\necho fold\n",
            true,
        ),
        ("skills/fold/data.txt", b"fold\n", false),
        (
            "mcp/crane.toml",
            b"transport = \"stdio\"\ncommand = \"paper-crane\"\n",
            false,
        ),
    ]);
    library(&lab, false);
    install(&lab, &[(TARGET, way)]);
    lab
}

fn ready(way: &str) -> Lab {
    let lab = stocked(way);
    apply(&lab, TARGET);
    lab
}

pub(super) fn effects(value: &Value) -> Vec<Effect> {
    serde_json::from_value(value["effects"].clone()).unwrap()
}

/// Accepts everything that waits for the landing.
fn accept(lab: &Lab) -> (Vec<Value>, Vec<Effect>) {
    lab.ok("sync.run", json!({}));
    let (mut records, mut said) = (Vec::new(), Vec::new());
    loop {
        let held = lab.ok("sync.held", json!({}));
        let mut held = held["held"].as_array().unwrap().iter();
        let ours = |row: &&Value| row["item"].as_str().unwrap().starts_with(TARGET);
        let Some(row) = held.find(ours) else {
            return (records, said);
        };
        let accept = json!({"item": row["item"], "decision": "accept"});
        let (result, shown) = lab.confirmed("sync.decide", accept);
        said.extend(shown.iter().flat_map(|r| r.effects.0.clone()));
        records.push(done((result, shown))["record"].clone());
    }
}

/// `local.plan` shows it, and nobody who cannot confirm gets past it.
fn asked(lab: &Lab) -> Vec<Effect> {
    let plan = lab.ok("local.plan", json!({"target": TARGET}));
    for caller in [Caller::mcp(Policy::FULL), Caller::cli_batch(Policy::FULL)] {
        let refused = lab
            .service
            .call(&caller, "local.apply", json!({"target": TARGET}))
            .unwrap_err();
        assert_eq!(refused.code, "needs_local_confirmation");
        let words = |effects: Vec<Effect>| effects.into_iter().map(|e| (e.kind, e.detail));
        let shown = effects(&refused.details.unwrap());
        assert!(words(shown).eq(words(effects(&plan))));
    }
    effects(&plan)
}

mod enter {
    use super::*;

    pub fn applied(way: &str) -> Vec<Effect> {
        let lab = ready(way);
        library(&lab, true);
        let said = asked(&lab);
        // Once it is there, nothing of it is asked again, also next to something new.
        apply(&lab, TARGET);
        let desk = note("Desk", "Use the green swatches.\n");
        lab.reviewed(&[("notes/desk.md", desk.as_bytes(), false)]);
        let again = lab.ok("local.plan", json!({"target": TARGET}));
        assert_eq!(again["effects"], json!([]), "{way}");
        said
    }

    pub fn held(way: &str) -> Vec<Effect> {
        let lab = ready(way);
        library(&lab, true);
        lab.ok("sync.run", json!({}));
        let held = lab.ok("sync.held", json!({}));
        let held = held["held"].as_array().unwrap().iter();
        held.filter(|h| h["item"].as_str().unwrap().starts_with(TARGET))
            .flat_map(effects)
            .collect()
    }

    pub fn accepted(way: &str) -> Vec<Effect> {
        let lab = ready(way);
        library(&lab, true);
        accept(&lab).1
    }

    pub fn undone(way: &str) -> Vec<Effect> {
        let lab = ready(way);
        library(&lab, true);
        apply(&lab, TARGET);
        library(&lab, false);
        let (records, _) = accept(&lab);
        let mut said = Vec::new();
        for record in records.iter().rev() {
            let (result, shown) = lab.confirmed("sync.undo_apply", json!({ "record": record }));
            said.extend(shown[0].effects.0.clone());
            done((result, shown));
        }
        said
    }

    pub fn rolled_back(way: &str) -> Vec<Effect> {
        let lab = ready(way);
        library(&lab, true);
        apply(&lab, TARGET);
        library(&lab, false);
        let gone = apply(&lab, TARGET);
        let params = json!({ "receipt": gone["receipt"] });
        effects(&lab.ok("local.rollback_preview", params))
    }

    /// Somebody changed all of it by hand, and each place is put back.
    pub fn restored(way: &str) -> Vec<Effect> {
        use std::os::unix::fs::PermissionsExt;
        let lab = ready(way);
        library(&lab, true);
        apply(&lab, TARGET);
        let dir = lab.home.join(DIR);
        let edit = |path: PathBuf, text: &str| {
            fs::write(&path, text).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        };
        let block = fs::read_to_string(dir.join("CLAUDE.md")).unwrap();
        let mine = block.replace(HOUSE_RUNS, "Mine.\n");
        let mine = mine.replace(&lines(), "Mine.\n");
        assert_ne!(block, mine);
        edit(dir.join("CLAUDE.md"), &mine);
        edit(dir.join("skills/steps/SKILL.md"), "Mine.\n");
        let own = [
            ("fold", "SKILL.md"),
            ("fold", "scripts/run.sh"),
            ("fold", "data.txt"),
        ];
        for (skill, file) in own.into_iter().chain(EDITED.map(|file| ("many", file))) {
            let skill = dir.join("skills").join(skill);
            match way {
                "copy" => edit(skill.join(file), "Mine.\n"),
                _ => drop(fs::remove_file(&skill)),
            }
        }
        let config = dir.join(".claude.json");
        let mut value: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
        value["mcpServers"].as_object_mut().unwrap().remove("crane");
        edit(config, &value.to_string());

        let status = lab.ok("local.status", json!({}));
        let targets = status["targets"].as_array().unwrap();
        let rows = targets.iter().find(|t| t["target"] == TARGET).unwrap();
        let mut said = Vec::new();
        for row in rows["regions"].as_array().unwrap() {
            if row["status"] == "clean" {
                continue;
            }
            let mut params = row["region"].clone();
            params["action"] = json!("restore");
            params.as_object_mut().unwrap().retain(|_, v| !v.is_null());
            let (result, shown) = lab.confirmed("local.reclaim", params);
            let asked = shown.iter().flat_map(|r| r.effects.0.clone());
            said.extend(asked);
            result.unwrap_or_else(|e| panic!("{row}: {e} {:?}", e.details));
        }
        said
    }

    pub fn taken_over(way: &str) -> Vec<Effect> {
        let lab = stocked(way);
        library(&lab, true);
        let preview = lab.ok("local.takeover_preview", json!({}));
        assert_eq!(preview["ready"], true, "{}", preview["blockers"]);
        effects(&preview)
    }

    pub fn switched(way: &str) -> Vec<Effect> {
        let lab = ready(way);
        let set = format!("title = \"All\"\n{EVERYTHING}");
        let layout = LAYOUT.replacen("set = \"work\"", "set = \"all\"", 1);
        lab.reviewed(&[
            ("sets/all.toml", set.as_bytes(), false),
            ("layouts/other.toml", layout.as_bytes(), false),
        ]);
        let preview = lab.ok("layout.preview_switch", json!({"layout": "other"}));
        done(lab.confirmed(
            "layout.select",
            json!({"layout": "other", "plan": preview["digest"]}),
        ));
        accept(&lab).1
    }
}

/// Whatever only goes says nothing is new: entries that leave with `local.apply`, a landing that
/// leaves with `sync.decide`, and what that left behind (§12.21), edited since or not.
#[test]
fn what_goes_brings_nothing_in() {
    let goes = |said: &[Effect], what: &str| {
        let deleted = said.iter().any(|e| e.kind == EffectKind::Deletion);
        let new: Vec<_> = said.iter().filter(|e| by_content(e.kind)).collect();
        assert!(deleted && new.is_empty(), "{what}: {new:#?} {deleted}");
    };
    for way in ["copy", "symlink"] {
        let lab = ready(way);
        library(&lab, true);
        apply(&lab, TARGET);
        library(&lab, false);
        goes(&asked(&lab), &format!("{way}, entries"));
        library(&lab, true);
        lab.ok("sync.run", json!({}));

        // A folder with something of the person in it stays when the landing goes.
        let fold = lab.home.join(DIR).join("skills/fold");
        let own = (way == "copy").then(|| fold.join("user.txt"));
        if let Some(own) = &own {
            fs::write(own, "mine\n").unwrap();
        }
        let next = "[[targets]]\nid = \"claude-trip\"";
        let (_, rest) = LAYOUT.split_once(next).unwrap();
        let without = format!("title = \"Paper house\"\n\n{next}{rest}");
        lab.reviewed(&[("layouts/default.toml", without.as_bytes(), false)]);
        goes(&accept(&lab).1, &format!("{way}, landing"));
        assert_eq!(text(&lab, ".claude-desk/CLAUDE.md"), "# Desk\n", "{way}");

        let Some(own) = own else {
            assert_eq!(lab.ok("local.status", json!({}))["left"], json!([]));
            continue;
        };
        fs::write(fold.join("SKILL.md"), format!("{SKILL}Mine.\n")).unwrap();
        fs::remove_file(own).unwrap();
        let (result, shown) = lab.confirmed(
            "local.reclaim",
            json!({"target": TARGET, "path": "~/.claude-desk/skills/fold/SKILL.md", "action": "restore"}),
        );
        result.unwrap();
        goes(&shown[0].effects.0, "an edit of what was left");
        goes(&asked(&lab), "what was left");
        apply(&lab, TARGET);
        assert!(!fold.exists());
    }
}

/// `local.takeover_revert` puts back what the person had, which the agent reads anew: it is
/// judged by its content too, though no entry of the library is behind it.
#[test]
fn what_the_person_had_comes_back_judged() {
    use std::os::unix::fs::PermissionsExt;
    let lab = stocked("symlink");
    library(&lab, true);
    let dir = lab.home.join(DIR);
    fs::create_dir_all(dir.join("skills/fold/scripts")).unwrap();
    for (file, text) in [
        ("CLAUDE.md", HOUSE_RUNS),
        (
            ".claude.json",
            "{\"mcpServers\": {\"crane\": {\"command\": \"my-crane\"}}}\n",
        ),
        ("skills/fold/SKILL.md", SKILL),
        ("skills/fold/scripts/run.sh", "#!/bin/sh\necho fold\n"),
        ("skills/fold/data.txt", "fold\n"),
    ] {
        fs::write(dir.join(file), text).unwrap();
    }
    let script = dir.join("skills/fold/scripts/run.sh");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let preview = lab.ok("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], true, "{}", preview["blockers"]);
    let taken = done(lab.confirmed("local.takeover", json!({"plan": preview["plan"]})));
    let batch = json!({"batch": taken["batch_id"]});
    let back = || {
        let preview = lab.ok("local.takeover_revert_preview", batch.clone());
        let mut said = effects(&preview);
        said.retain(|e| by_content(e.kind));
        said
    };
    let details =
        |said: &[Effect]| -> BTreeSet<String> { said.iter().map(|e| e.detail.clone()).collect() };
    // The texts and the skill are as they were, now in a folder of the person again, and the
    // connection was another.
    let same = [
        "改了 MCP 连接的命令、参数、环境变量、地址或认证",
        "让文件变成可执行",
        "写入可执行的内容",
    ];
    assert_eq!(details(&back()), BTreeSet::from(same.map(str::to_owned)));

    // Once they left the machine, all of it is new again.
    library(&lab, false);
    accept(&lab);
    let said = back();
    assert_eq!(details(&said).len(), said.len(), "{said:#?}");
    // Nothing says which note a line of the person belongs to.
    let had = KINDS.iter().filter(|k| k.entry != "steps");
    let had = had.map(|k| k.says.replace("文字「house」", "文字「CLAUDE.md」"));
    assert_eq!(details(&said), had.collect());
}

/// The other side of it: the ways people write a `SKILL.md` go in by themselves, one after the
/// other, and whoever cannot confirm may write them.
#[test]
fn ordinary_words_need_nobody() {
    let (lab, _) = folded();
    install(&lab, &[(TARGET, "copy")]);
    apply(&lab, TARGET);
    let file = format!("{DIR}/skills/fold/SKILL.md");
    for (n, w) in ORDINARY.iter().enumerate() {
        let new = w.text.replace("name: w", "name: fold");
        lab.reviewed(&[("skills/fold/SKILL.md", new.as_bytes(), false)]);
        match n % 2 {
            0 => drop(lab.ok("sync.run", json!({}))),
            _ => {
                let plan = lab.ok("local.plan", json!({"target": TARGET}));
                assert_eq!(plan["effects"], json!([]), "{}", w.name);
                let params = json!({"target": TARGET});
                let mcp = Caller::mcp(Policy::FULL);
                lab.service.call(&mcp, "local.apply", params).unwrap();
            }
        }
        assert_eq!(text(&lab, &file), new, "{}", w.name);
    }
}
