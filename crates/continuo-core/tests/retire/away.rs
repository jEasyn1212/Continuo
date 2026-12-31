//! A landing goes to another directory while the one it leaves is not there. Nothing it writes
//! from then on says anything about what it left: that stays on record, whoever writes and
//! however often, until it can be seen and is taken away, or the person lets go of it.
use super::*;

const OLD: &str = ".hermes";
const NEW: &str = ".hermes-two";

/// `furnished`, and Hermes has gone to `NEW` while `gone` was put aside.
fn moved(gone: &str) -> Lab {
    let lab = furnished();
    fs::create_dir_all(lab.home.join(NEW)).unwrap();
    // Hermes installs its program where it was; this one is somewhere else.
    let program = lab.home.join(".local/bin/hermes");
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    fs::write(&program, "#!/bin/sh\necho 'Hermes Agent v0.22.5'\n").unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    layouts(
        &lab,
        "after",
        &(target("claude-code", "claude-code", ".claude")
            + &target("codex", "codex", ".codex")
            + &target("hermes", "hermes", NEW)
            + "install = \"copy\"\n"),
    );
    round(&lab);
    fs::rename(lab.home.join(gone), lab.home.join("aside")).unwrap();
    switch(&lab, "after");
    round(&lab);
    accept_all(&lab);
    lab
}

/// What `local.status` lists for the old directory.
fn behind(lab: &Lab) -> Value {
    let status = lab.ok("local.status", json!({}));
    let rows = status["left"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0]["target"], "hermes");
    let home = lab.home.canonicalize().unwrap().join(OLD);
    assert_eq!(rows[0]["home"], json!(home));
    rows[0].clone()
}

/// The regions on record at the old directory.
fn recorded(lab: &Lab) -> BTreeSet<String> {
    let mut all = regions(lab);
    all.retain(|r| r.starts_with(".hermes/"));
    all
}

#[test]
fn a_directory_out_of_sight_stays_on_record_whoever_writes() {
    stays_on_record(OLD);
}
#[test]
fn a_folder_out_of_sight_stays_on_record_whoever_writes() {
    stays_on_record(".hermes/skills");
}
fn stays_on_record(gone: &str) {
    let lab = moved(gone);
    let mut waits = recorded(&lab);
    let mut still = |what: &str, seen_goes: bool| {
        let now = recorded(&lab);
        if seen_goes && gone != OLD {
            // What can be seen there is taken away with a write the person confirms.
            waits.retain(|r| r.starts_with(".hermes/skills"));
        }
        assert_eq!(now, waits, "{gone}: {what}");
        let steps = behind(&lab)["manual_steps"].to_string();
        assert!(steps.contains("现在看不到"), "{what}: {steps}");
        assert!(!lab.home.join(gone).exists(), "{what}");
    };
    still("accepted", false);
    // Written although nothing is new, and once more.
    for _ in 0..2 {
        does(&lab, "local.apply", json!({"target": "hermes"}));
        still("applied", true);
    }
    // By itself, when a text arrives.
    let text = b"# Paper rules\n\nMeanwhile\n";
    lab.reviewed_edit("notes/claude-code-instructions.md", text);
    round(&lab);
    let soul = fs::read_to_string(lab.home.join(NEW).join("SOUL.md")).unwrap();
    assert!(soul.contains("Meanwhile"), "{soul}");
    still("by itself", true);
    // With a decision, and that one taken back.
    let new = lab.reviewed_edit("skills/fold/scripts/run.sh", b"#!/bin/sh\necho twice\n");
    // As a commit of the library page or one that arrived is: the folder goes back behind it.
    git(
        &lab.config().join("staging"),
        &["update-ref", "refs/continuo/reviewed", &new],
    );
    round(&lab);
    let records = accept_all(&lab);
    assert!(!records.is_empty());
    still("decided", true);
    for record in records.iter().rev() {
        does(&lab, "sync.undo_apply", json!({ "record": record }));
    }
    still("taken back", true);
    // What was taken back stays that way, and nothing else is applied, until it is offered again.
    let list = lab.ok("sync.held", json!({}));
    // What runs the same code goes on together.
    for row in list["declined"].as_array().unwrap() {
        does(&lab, "sync.unpin", json!({"items": row["items"]}));
    }
    for pin in lab.ok("sync.held", json!({}))["pins"].as_array().unwrap() {
        does(&lab, "sync.unpin", json!({"item": pin["item"]}));
    }
    round(&lab);
    accept_all(&lab);
    still("decided again", true);

    // There again: it is what it was, and goes when the person says so.
    fs::rename(lab.home.join("aside"), lab.home.join(gone)).unwrap();
    round(&lab);
    assert_eq!(behind(&lab)["removable"], true);
    does(&lab, "local.apply", json!({"target": "hermes"}));
    assert!(!exists(&lab, ".hermes/skills/fold"));
    assert!(!exists(&lab, ".hermes/skills/desk"));
    let old = |file: &str| fs::read_to_string(lab.home.join(OLD).join(file)).unwrap();
    assert!(!old("SOUL.md").contains("continuo:start"));
    assert_eq!(old("config.yaml"), MINE[2].1);
    assert_eq!(recorded(&lab), BTreeSet::new());
    assert_eq!(lab.ok("local.status", json!({}))["left"], json!([]));
    assert!(exists(&lab, ".hermes-two/skills/fold/SKILL.md"));
    lab.sentinel_intact();
}

/// The directory never comes back: the person lets go of it, and is told what may still be in
/// it. The landing has what it had at its new directory.
#[test]
fn what_never_comes_back_can_be_let_go_of() {
    let lab = moved(OLD);
    does(&lab, "local.apply", json!({"target": "hermes"}));
    let row = behind(&lab);
    let at = lab.home.canonicalize().unwrap().join(OLD);
    let steps = row["manual_steps"].to_string();
    let way = [at.to_str().unwrap(), "local.reclaim", "unmanage"];
    assert!(way.iter().all(|w| steps.contains(w)), "{steps}");
    let new: BTreeMap<_, _> = files(&natives(&lab)).into_iter().collect();
    let params = json!({"target": "hermes", "path": "~/.hermes", "action": "unmanage"});
    lab.fail("local.reclaim", params.clone(), "needs_local_confirmation");
    let (done, asked) = lab.confirmed("local.reclaim", params);
    done.unwrap();
    let said = asked[0].summary.join("\n");
    for words in [
        "可能还留着",
        "SOUL.md 里 Continuo 写的指令",
        "config.yaml 里的连接「crane」",
        "skills/fold/SKILL.md（技能「fold」）",
        "skills/desk/SKILL.md（用到再读的文字「desk」）",
        "这个目录不在",
    ] {
        assert!(said.contains(words), "{words}: {said}");
    }
    assert!(!said.contains("密钥"), "{said}");
    assert_eq!(lab.ok("local.status", json!({}))["left"], json!([]));
    assert_eq!(recorded(&lab), BTreeSet::new());
    round(&lab);
    does(&lab, "local.apply", json!({"target": "hermes"}));
    assert_eq!(lab.ok("local.status", json!({}))["left"], json!([]));
    same(&files(&natives(&lab)), &new);
    assert!(exists(&lab, ".hermes-two/skills/fold/SKILL.md"));
    lab.sentinel_intact();
}

/// The person let go of it and wants it back after all: undoing that is the way, once the
/// directory and the landing are there again. A takeover is not, and is not offered: it stops at
/// instructions of Continuo that are on nobody's record.
#[test]
fn what_was_let_go_of_comes_back_by_undoing_that() {
    let lab = moved(OLD);
    let before = recorded(&lab);
    assert!(!before.is_empty());
    let params = json!({"target": "hermes", "path": "~/.hermes", "action": "unmanage"});
    let done = does(&lab, "local.reclaim", params);
    let next = done["next"].as_str().unwrap();
    for words in ["退回这一次", "local.rollback", "只写 receipt"] {
        assert!(next.contains(words), "{words}: {next}");
    }
    assert!(!next.contains("交接"), "{next}");
    assert_eq!(recorded(&lab), BTreeSet::new());

    fs::rename(lab.home.join("aside"), lab.home.join(OLD)).unwrap();
    switch(&lab, "default");
    round(&lab);
    accept_all(&lab);
    assert_eq!(recorded(&lab), BTreeSet::new());
    // A takeover would not leave it to the person either: it says that it replaces it.
    let preview = lab.ok("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], true, "{:#}", preview["blockers"]);
    let says = preview["summary"].to_string();
    let words = [
        ".hermes/SOUL.md 里已有一段带 Continuo 标记的内容",
        "原来的会备份",
    ];
    assert!(words.iter().all(|w| says.contains(w)), "{says}");

    let native = files(&natives(&lab));
    does(&lab, "local.rollback", json!({"receipt": done["receipt"]}));
    assert_eq!(recorded(&lab), before);
    round(&lab);
    accept_all(&lab);
    does(&lab, "local.apply", json!({"target": "hermes"}));
    same(&files(&natives(&lab)), &native);
    lab.sentinel_intact();
}
