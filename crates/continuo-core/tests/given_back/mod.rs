//! After `local.takeover_revert`: the landings it gave back are the person's. Sync, layout
//! changes and decisions leave them alone until the person applies them or takes them over
//! again, and everything else on this machine follows the library's latest commit.
use super::*;
use continuo_core::v2::{
    adapter::host::AdapterHost,
    takeover::{Hooks, LegacyController, ManualOnlyLegacy, Takeover, TakeoverLanding},
    writer::Writer,
};
use std::{
    os::unix::fs::{symlink, PermissionsExt},
    panic::{catch_unwind, AssertUnwindSafe},
};

pub(super) const FOLD: &str = "---\nname: fold\ndescription: Fold\n---\n\nOnce.\n";
const CRANE: &str = "---\nname: crane\ndescription: Crane\n---\n\nTwice.\n";
const TARGETS: [&str; 3] = ["claude-code", "codex", "hermes"];

/// Shows the confirmation and turns it down.
struct Refuse;

impl LocalConfirmer for Refuse {
    fn confirm(&self, _: &ConfirmationRequest) -> Decision {
        Decision::Decline
    }
}

/// Three agents with a text each and one skill that is a folder of Claude Code's own.
pub(super) fn desk() -> Value {
    json!([
        {"agent": "claude-code", "root": "~/paper/cc"},
        {"agent": "codex", "root": "~/paper/cx"},
        {"agent": "hermes", "root": "~/paper/hm"}
    ])
}

/// Long enough that an earlier version of it is surely the imported one (§12.31).
pub(super) const DESK: &str = "Desk rules.\nKeep the blue paper in the second drawer.\n";

pub(super) fn furnished() -> House {
    let house = House::new();
    house.put("paper/cc/CLAUDE.md", DESK);
    house.put("paper/cc/skills/fold/SKILL.md", FOLD);
    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    house.put("paper/hm/SOUL.md", "Soul.\n");
    house.import_all();
    house
}

impl House {
    pub(super) fn import_all(&self) {
        let mut sources = desk();
        let there = |s: &Value| {
            let root = s["root"].as_str().unwrap().trim_start_matches("~/");
            self.home.join(root).exists()
        };
        sources.as_array_mut().unwrap().retain(there);
        let found = self.ok("import.batch_preview", json!({"sources": sources}));
        self.import(sources, self.suggested(&found));
    }

    pub(super) fn take_over(&self) -> Value {
        let plan = self.ok("local.takeover_preview", json!({}));
        assert_eq!(plan["ready"], true, "{:#}", plan["blockers"]);
        self.ok("local.takeover", json!({"plan": plan["plan"]}))["batch_id"].clone()
    }

    pub(super) fn give_back(&self, batch: &Value) -> (Value, Value) {
        let shown = self.ok("local.takeover_revert_preview", json!({"batch": batch}));
        let done = self.ok(
            "local.takeover_revert",
            json!({"batch": batch, "plan": shown["plan"]}),
        );
        (shown, done)
    }

    /// The landings `local.status` says are left to the person.
    fn left(&self) -> Vec<String> {
        let status = self.ok("local.status", json!({}));
        let of = |v: &Value| v["target"].as_str().unwrap().to_owned();
        let listed: Vec<String> = status["takeover"]["given_back"]
            .as_array()
            .unwrap()
            .iter()
            .map(of)
            .collect();
        for row in status["targets"].as_array().unwrap() {
            let marked = !row["given_back"].is_null();
            assert_eq!(marked, listed.contains(&of(row)), "{row}");
        }
        listed
    }

    /// The active worktree is at the library's latest commit and nothing asks for a repair.
    pub(super) fn follows(&self) {
        let status = self.ok("sync.status", json!({}));
        assert_eq!(status["head"], status["checkout"]);
        let round = self.ok("sync.run", json!({}));
        assert_eq!(round["apply"]["error"], Value::Null, "{round:#}");
        assert_eq!(round["head"], round["apply"]["checkout"]);
    }

    /// Another device pushes `text` as `path`.
    pub(super) fn pushed_by_another(&self, path: &str, text: &str) {
        let other = self.home.join("other-device");
        let git = Git::default();
        if !other.exists() {
            let (from, to) = (self.home.join("origin.git"), other.to_str().unwrap());
            let args = ["clone", "--quiet", from.to_str().unwrap(), to];
            git.run(&self.home, &args, None).unwrap();
        }
        git.run(&other, &["pull", "--quiet", "--ff-only"], None)
            .unwrap();
        if fs::read_to_string(other.join(path)).is_ok_and(|was| was == text) {
            return;
        }
        put(other.join(path), text);
        git.run(&other, &["add", "--", path], None).unwrap();
        let commit = [
            "-c",
            "user.name=other",
            "-c",
            "user.email=other@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "other device",
        ];
        git.run(&other, &commit, None).unwrap();
        git.run(&other, &["push", "--quiet", "origin", "HEAD:main"], None)
            .unwrap();
    }

    pub(super) fn times(&self, path: &str, text: &str) -> usize {
        self.read(path).matches(text).count()
    }
}

/// The library went on after the takeover, and goes on after the revert: this machine follows
/// without a folder moved away by hand, and what was there before the takeover stays as it is.
#[test]
fn sync_goes_on_after_a_revert_and_leaves_the_files_alone() {
    let house = furnished();
    let original = everything(&house);
    let batch = house.take_over();
    house.put("paper/cc/skills/crane/SKILL.md", CRANE);
    house.import_all();
    let mut before = original.clone();
    let crane = house.home.join("paper/cc/skills/crane/SKILL.md");
    before.insert(crane, CRANE.into());

    let (shown, done) = house.give_back(&batch);
    assert_eq!(shown["gives_back"], json!(TARGETS));
    assert_eq!(done["apply"]["given_back"], json!(TARGETS), "{done:#}");
    assert_eq!(done["apply"]["applied"], json!([]));
    assert_eq!(everything(&house), before);
    assert_eq!(house.left(), TARGETS);
    house.follows();
    assert_eq!(house.ok("local.takeover_preview", json!({}))["ready"], true);

    // Text edited here, a script from another device, and a new entry: all of it is fetched,
    // merged and pushed, nothing waits, and nothing is written.
    let id = "codex-instructions";
    let entry = house.ok("library.read", json!({"kind": "note", "id": id}));
    let edit = json!({
        "kind": "note", "id": id, "content": "New codex rules.\n", "expected": entry["version"],
    });
    let mut look = edit.clone();
    look["action"] = json!("write");
    let impact = house.ok("library.preview", look);
    for row in impact["targets"].as_array().unwrap() {
        assert_eq!(row["reasons"], json!([{"reason": "given_back"}]), "{row:#}");
        assert_eq!(
            (&row["class"], &row["files"]),
            (&json!("pause"), &json!([]))
        );
    }
    assert!(!impact["targets"].as_array().unwrap().is_empty());
    let written = house.ok("library.write", edit);
    assert_eq!(written["apply"]["held"], json!([]));
    house.follows();
    house.pushed_by_another("skills/fold/scripts/run.sh", "#!/bin/sh\necho fold\n");
    house.pushed_by_another("notes/codex-instructions.md", "Newer codex rules.\n");
    house.follows();
    assert!(house.at_main("skills/fold/scripts/run.sh").is_some());
    assert_eq!(house.ok("sync.held", json!({}))["held"], json!([]));
    assert_eq!(everything(&house), before);
    assert_eq!(house.left(), TARGETS);
}

/// Only a confirmed apply of the landing that succeeds, or another takeover, ends it.
#[test]
fn a_landing_given_back_is_written_again_once_the_person_applies_it() {
    let house = furnished();
    let original = everything(&house);
    let batch = house.take_over();
    house.give_back(&batch);

    let soul = json!({"target": "hermes"});
    let plan = house.ok("local.plan", soul.clone());
    assert_ne!(plan["tier"], "auto");
    // The text that is there would be there twice: the plan says so.
    let steps = plan["manual_steps"].to_string();
    assert!(steps.contains("SOUL.md"), "{steps}");
    let refuse = Caller::cli_interactive(Policy::FULL, Box::new(Refuse));
    assert!(house
        .service
        .call(&refuse, "local.apply", soul.clone())
        .is_err());
    let mcp = Caller::mcp(Policy::FULL);
    let e = house
        .service
        .call(&mcp, "local.apply", soul.clone())
        .unwrap_err();
    assert_eq!(e.code, "needs_local_confirmation");
    // Its own folder is where the skill goes: the plan says that it would be replaced.
    let plan = house.ok("local.plan", json!({"target": "claude-code"}));
    let mut effects = plan["effects"].as_array().unwrap().iter();
    assert!(effects.any(|e| {
        let detail = e["detail"].as_str().unwrap();
        e["kind"] == "takeover" && detail.contains("skills/fold")
    }));
    assert_eq!(everything(&house), original);
    assert_eq!(house.left(), TARGETS);

    house.ok("local.apply", soul);
    assert_eq!(house.left(), ["claude-code", "codex"]);
    house.write_note("hermes-soul", "A calmer soul.\n");
    assert_eq!(house.times("paper/hm/SOUL.md", "A calmer soul."), 1);
    assert_eq!(house.read("paper/cx/AGENTS.md"), "Codex rules.\n");

    house.take_over();
    assert_eq!(house.left(), Vec::<String>::new());
    house.write_note("codex-instructions", "New codex rules.\n");
    assert_eq!(house.times("paper/cx/AGENTS.md", "New codex rules."), 1);
    assert_eq!(house.times("paper/cx/AGENTS.md", "Codex rules."), 0);
}

/// A landing that was in use before the takeover: neither a decision, an undo, a layout that
/// drops it nor one that renames it writes there. Its links left the active worktree with the
/// revert, so what they lead to does not change with the library either.
#[test]
fn decisions_and_layout_changes_leave_what_was_given_back_alone() {
    let house = House::new();
    house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
    house.put("paper/cc/skills/fold/SKILL.md", FOLD);
    house.import_all();
    fs::remove_dir_all(house.home.join("paper")).unwrap();
    fs::create_dir_all(house.home.join("paper/cc")).unwrap();
    house.ok("local.apply", json!({"target": "claude-code"}));
    house.write_note("claude-code-instructions", "Second rules.\n");
    let undo = json!({"record": house.ok("sync.held", json!({}))["records"][0]["id"]});
    assert!(undo["record"].is_string(), "{undo}");
    let texts = |house: &House| {
        (
            house.read("paper/cc/CLAUDE.md"),
            house.read("paper/cc/skills/fold/SKILL.md"),
        )
    };
    let before = texts(&house);

    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    house.put("paper/hm/SOUL.md", "Soul.\n");
    house.follows();
    house.import_all();
    let batch = house.take_over();
    house.give_back(&batch);
    assert_eq!(texts(&house), before);
    let link = fs::read_link(house.home.join("paper/cc/skills/fold")).unwrap();
    assert!(!link.starts_with(house.home.join("library")), "{link:?}");

    house.pushed_by_another("skills/fold/SKILL.md", &FOLD.replace("Once.", "Thrice."));
    house.follows();
    assert_eq!(texts(&house), before);
    let files = everything(&house);
    let e = house.call("sync.undo_apply", undo).unwrap_err();
    assert_eq!(
        (e.code.as_str(), &e.details.unwrap()["target"]),
        ("blocked", &json!("claude-code"))
    );

    // Following another layout that has them starts none of them.
    let layout = house.at_main("layouts/default.toml").unwrap();
    house.pushed_by_another("layouts/travel.toml", &layout);
    house.follows();
    for name in ["travel", "default"] {
        let switch = house.ok("layout.preview_switch", json!({ "layout": name }));
        let chosen = json!({"layout": name, "plan": switch["digest"]});
        house.ok("layout.select", chosen);
        let text = format!("Rules for {name}.\n");
        house.write_note("claude-code-instructions", &text);
        house.follows();
        assert_eq!(house.left(), TARGETS, "{name}");
        assert_eq!(everything(&house), files, "{name}");
    }

    house.pushed_by_another(
        "layouts/default.toml",
        &layout.replace("\"claude-code\"", "\"desk\""),
    );
    house.follows();
    assert_eq!(house.ok("sync.held", json!({}))["held"], json!([]));
    assert_eq!(everything(&house), files);
    let mut parsed: toml::Table = layout.parse().unwrap();
    let targets = parsed["targets"].as_array_mut().unwrap();
    targets.retain(|t| t["id"].as_str() != Some("claude-code"));
    house.pushed_by_another(
        "layouts/default.toml",
        &toml_edit::ser::to_string(&parsed).unwrap(),
    );
    house.follows();
    assert_eq!(everything(&house), files);
}

/// The library has the notes of a landing in another order by the time it is given back. The round
/// that belongs to the revert leads its links to approved copies, and writes the file no other way
/// than it was: the new order comes with the person's own apply.
#[test]
fn the_order_of_what_was_given_back_stays() {
    let house = House::new();
    house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
    house.put("paper/cc/skills/fold/SKILL.md", FOLD);
    house.import_all();
    let (one, other) = ("\"claude-code-instructions\",", "\"extra\",");
    let set = house.at_main("sets/common.toml").unwrap();
    house.pushed_by_another("notes/extra.md", "---\ntitle: Extra\n---\n\nMore rules.\n");
    house.pushed_by_another(
        "sets/common.toml",
        &set.replacen(one, &format!("{one} {other}"), 1),
    );
    house.follows();
    // In use before the takeover, so the notes are still Continuo's after the revert.
    fs::remove_dir_all(house.home.join("paper")).unwrap();
    fs::create_dir_all(house.home.join("paper/cc")).unwrap();
    house.ok("local.apply", json!({"target": "claude-code"}));
    let text = house.read("paper/cc/CLAUDE.md");
    let at = |text: &str, line| text.find(line).unwrap();
    assert!(at(&text, "Desk rules.") < at(&text, "More rules."));
    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    house.put("paper/hm/SOUL.md", "Soul.\n");
    house.follows();
    house.import_all();
    let batch = house.take_over();
    house.follows();

    let set = house.at_main("sets/common.toml").unwrap();
    let turned = (set.replacen(one, "one", 1).replacen(other, one, 1)).replacen("one", other, 1);
    house.pushed_by_another("sets/common.toml", &turned);
    house.follows();
    let now = house.read("paper/cc/CLAUDE.md");
    assert!(at(&now, "More rules.") < at(&now, "Desk rules."));
    house.give_back(&batch);
    assert_eq!(house.read("paper/cc/CLAUDE.md"), text);
    let link = fs::read_link(house.home.join("paper/cc/skills/fold")).unwrap();
    assert!(!link.starts_with(house.home.join("library")), "{link:?}");
    house.follows();
    assert_eq!(house.read("paper/cc/CLAUDE.md"), text);
    assert_eq!(house.left(), TARGETS);
    house.ok("local.apply", json!({"target": "claude-code"}));
    assert_eq!(house.read("paper/cc/CLAUDE.md"), now);
}

/// A link of the person's own that led into the library's checkout: the checkout moves on, what
/// the link shows does not, and a second takeover and revert keep it so.
#[test]
fn a_link_into_the_checkout_keeps_its_content_after_a_revert() {
    let house = furnished();
    let link = house.home.join("paper/cc/skills/fold");
    fs::remove_dir_all(&link).unwrap();
    symlink(house.home.join("library/skills/fold"), &link).unwrap();
    for text in ["Thrice.", "Four times."] {
        let batch = house.take_over();
        let (shown, _) = house.give_back(&batch);
        let to = fs::read_link(&link).unwrap();
        assert!(!to.starts_with(house.home.join("library")), "{to:?}");
        if text == "Thrice." {
            assert_eq!(shown["fixed_links"], json!([link]));
            assert!(shown["summary"].to_string().contains("固定副本"));
        }
        house.pushed_by_another("skills/fold/SKILL.md", &FOLD.replace("Once.", text));
        house.follows();
        house.follows();
        let library = fs::read_to_string(house.home.join("library/skills/fold/SKILL.md")).unwrap();
        assert!(library.contains(text));
        assert_eq!(house.read("paper/cc/skills/fold/SKILL.md"), FOLD);
    }
}

/// Codex waits for a new text while `dir` cannot be written, and hermes is given back: that works,
/// and the round that belongs to it answers what `stopped` looks at, the second time after one
/// alone. The next one writes what is left.
fn given_back_while_nothing_can_be_written_in(dir: &str, stopped: impl Fn(u32, &Value)) {
    let house = House::new();
    house.uninstall("hermes");
    house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    house.import_all();
    house.take_over();
    house.put(".hermes/hermes-agent/VERSION", "0.22.5\n");
    house.put("paper/hm/SOUL.md", "Soul.\n");
    house.import_all();
    let batch = house.take_over();

    let dir = house.home.join(dir);
    let mode = |mode| fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap();
    house.pushed_by_another("notes/codex-instructions.md", "New codex rules.\n");
    mode(0o500);
    // A sync says itself that the local Git repository failed it.
    let alone = house.call("sync.run", json!({}));
    stopped(1, &alone.unwrap_or_else(|e| json!({"apply": {"error": e}})));
    let (_, done) = house.give_back(&batch);
    stopped(2, &done);
    mode(0o755);
    assert_eq!(house.times("paper/cx/AGENTS.md", "New codex rules."), 0);
    let round = house.ok("sync.run", json!({}));
    assert_eq!(round["apply"]["error"], Value::Null, "{round:#}");
    house.follows();
    assert_eq!(house.left(), ["hermes"]);
    assert_eq!(house.times("paper/cx/AGENTS.md", "New codex rules."), 1);
    assert_eq!(house.read("paper/hm/SOUL.md"), "Soul.\n");
}

/// The round that belongs to a revert cannot follow the library: it is tried once, its files are
/// back as they were, and the next one follows. After the round before it that is the second time,
/// so nobody but the person tries it again; more than one try would have counted three.
#[test]
fn a_round_after_a_revert_that_fails_is_tried_once() {
    given_back_while_nothing_can_be_written_in("library/notes", |time, round| {
        let error = &round["apply"]["error"];
        if time == 1 {
            assert_eq!(error["details"]["rolled_back"], true, "{error:#}");
        } else {
            assert_eq!(error["details"]["reason"], "failed_before", "{error:#}");
            assert_eq!(error["details"]["count"], 2, "{error:#}");
        }
    });
}

/// Nothing can be written for another agent: that is seen before anything is written, so only
/// that agent waits, and there is no error.
#[test]
fn a_round_after_a_revert_leaves_out_an_agent_it_cannot_write() {
    given_back_while_nothing_can_be_written_in("paper/cx", |_, round| {
        assert_eq!(round["apply"]["error"], Value::Null, "{round:#}");
        let text = round["apply"].to_string();
        assert!(text.contains("这个目录现在不能写"), "{round:#}");
    });
}

/// The copy is the person's to edit: that is said, it stops nothing but that one link, and both
/// ways out of it work.
#[test]
fn an_edited_copy_is_the_persons_to_decide() {
    let house = furnished();
    let link = house.home.join("paper/cc/skills/fold");
    let shown = "paper/cc/skills/fold/SKILL.md";
    fs::remove_dir_all(&link).unwrap();
    let to_the_library = || {
        let _ = fs::remove_file(&link);
        symlink(house.home.join("library/skills/fold"), &link).unwrap();
    };
    let edited = || {
        let status = house.ok("local.status", json!({}));
        status["takeover"]["edited_copies"].clone()
    };
    to_the_library();
    let batch = house.take_over();
    house.give_back(&batch);
    let copy = fs::read_link(&link).unwrap();
    assert_eq!(edited(), Value::Null);
    // Finder looks into it: nobody edited anything.
    fs::write(copy.join(".DS_Store"), "x").unwrap();
    assert_eq!(edited(), Value::Null);
    let mine = FOLD.replace("Once.", "As I like it.");
    house.put(shown, &mine);
    fs::write(copy.join("own.txt"), "Mine.").unwrap();
    let files = json!([copy.join("SKILL.md"), copy.join("own.txt")]);
    let told = json!([{"link": link, "copy": copy, "files": files}]);
    assert_eq!(edited(), told);
    // Neither a round nor an apply minds.
    house.follows();

    for (choice, content) in [("original", FOLD), ("edited", &mine)] {
        to_the_library();
        let batch = house.take_over();
        let ask = |choice: Option<&str>| {
            let mut params = json!({"batch": batch});
            if let Some(choice) = choice {
                params["copies"] = json!({link.to_str().unwrap(): choice});
            }
            params
        };
        let plan = house.ok("local.takeover_revert_preview", ask(None));
        assert_eq!(plan["ready"], false, "{plan:#}");
        assert_eq!(plan["external_conflicts"], json!([]));
        assert_eq!(plan["edited_copies"], told, "{plan:#}");
        let before = everything(&house);
        let e = house.call("local.takeover_revert", ask(None)).unwrap_err();
        assert_eq!(e.details.unwrap()["edited_copies"], told);
        assert_eq!(everything(&house), before);

        let plan = house.ok("local.takeover_revert_preview", ask(Some(choice)));
        assert_eq!(plan["ready"], true, "{plan:#}");
        let mut params = ask(Some(choice));
        params["plan"] = plan["plan"].clone();
        let (done, asked) = house.asked("local.takeover_revert", params);
        done.unwrap();
        let summary = asked[0].summary.join("\n");
        assert!(summary.contains("固定副本被改过"), "{summary}");
        assert_eq!(house.read(shown), content);
        assert_eq!(house.read("paper/hm/SOUL.md"), "Soul.\n");
        // What the person wrote is nowhere overwritten.
        assert_eq!(fs::read_to_string(copy.join("SKILL.md")).unwrap(), mine);
        let again = if choice == "edited" {
            told.clone()
        } else {
            Value::Null
        };
        assert_eq!(edited(), again);
        house.follows();
        assert_eq!(house.read(shown), content);
    }
    // A choice for something that needs none is no request.
    to_the_library();
    let batch = house.take_over();
    let e = house.call(
        "local.takeover_revert_preview",
        json!({"batch": batch, "copies": {"~/paper/hm/SOUL.md": "edited"}}),
    );
    assert_eq!(e.unwrap_err().code, "invalid_params");
}

/// Only what a revert asks of the host.
struct Dies;

impl Hooks for Dies {
    fn commit(&self) -> Result<String> {
        unreachable!()
    }
    fn layout(&self) -> Result<String> {
        unreachable!()
    }
    fn landings(&self, _: &str) -> Result<Vec<TakeoverLanding>> {
        unreachable!()
    }
    fn legacy(&self) -> &dyn LegacyController {
        &ManualOnlyLegacy
    }
    fn fault(&self, step: &str) -> bool {
        assert_ne!(step, "after_revert_checkout", "the process dies here");
        false
    }
}

/// The process dies once the files and the checkout went back: the next change on this
/// machine finishes the revert and the round that belongs to it.
#[test]
fn a_revert_that_dies_is_finished_with_its_round() {
    let house = furnished();
    let original = everything(&house);
    let batch = house.take_over();
    house.write_note("hermes-soul", "A calmer soul.\n");
    house.follows();
    let worktree = house.home.join("library");
    let live = house.staging.worktree_head(&worktree).unwrap();
    let died = catch_unwind(AssertUnwindSafe(|| {
        let env = ServiceEnv::new(house.home.clone(), LegacyDirs::new(&house.home, None)).unwrap();
        let writer = Writer::new(env.paths());
        let host = AdapterHost::new(&house.home);
        let revert = Takeover {
            paths: env.paths(),
            guard: env.guard(),
            staging: &house.staging,
            writer: &writer,
            host: &host,
            worktree: &worktree,
            hooks: &Dies,
            now: 1_800_000_000,
        };
        let lock = env.lock().unwrap();
        let id = batch.as_str().unwrap();
        let preview = revert.preview_revert(id, &[]).unwrap();
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(Approve::default()));
        let proof = revert.authorize_revert(&caller, &preview).unwrap();
        revert.revert(&lock, id, &[], &proof)
    }));
    assert!(died.is_err());
    assert_ne!(house.staging.worktree_head(&worktree).unwrap(), live);
    house.ok("sync.run", json!({}));
    assert_eq!(house.left(), TARGETS);
    assert_eq!(house.staging.worktree_head(&worktree).unwrap(), live);
    assert_eq!(everything(&house), original);
    house.follows();
    assert_eq!(everything(&house), original);
}

/// A takeover wrote more into a file that an apply had made. Giving the takeover back makes the
/// landing the person's, so that apply does not go back after it either, and nothing says so.
#[test]
fn a_takeover_is_not_named_before_an_earlier_apply_of_its_landing() {
    let house = House::new();
    house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    house.put("paper/hm/SOUL.md", "Soul.\n");
    house.import_all();
    fs::remove_dir_all(house.home.join("paper/cc")).unwrap();
    fs::create_dir_all(house.home.join("paper/cc")).unwrap();
    let first = house.ok("local.apply", json!({"target": "claude-code"}));
    let text = "Run `date` first: !`date`\n";
    house.pushed_by_another("notes/claude-code-instructions.md", text);
    // It runs a command, so it waits; taking the landings over brings it.
    house.ok("sync.run", json!({}));
    assert_eq!(house.times("paper/cc/CLAUDE.md", "!`date`"), 0);
    let batch = house.take_over();
    assert_eq!(house.times("paper/cc/CLAUDE.md", "!`date`"), 1);
    let e = house
        .call("local.rollback", json!({"receipt": first["receipt"]}))
        .unwrap_err();
    let details = e.details.clone().unwrap_or_default();
    assert_eq!(details["first"], Value::Null, "{details:#}");
    // It would not help: the landing is the person's from then on.
    house.give_back(&batch);
    let e = house
        .call("local.rollback", json!({"receipt": first["receipt"]}))
        .unwrap_err();
    assert_eq!(e.details.unwrap()["reason"], "given_back");
}
