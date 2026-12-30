//! G7, G12: the program is killed while it writes. Until the next call the agents read what was
//! approved, and that call, a new program, finishes the write or undoes it.
use crate::{
    lab::{git, Machine, Pair, SHARED, TWO},
    record::{and_empty, changed, Case, Node, Tree},
};
use continuo_core::v2::contract::{Caller, LocalPaths, Policy};
use serde_json::{json, Value};
use std::fs;

/// Pages or skills enough that a write takes a while.
const MANY: usize = 40;

/// Not a case: the program that is killed.
#[test]
fn a_program_of_its_own() {
    Machine::as_a_child();
}

/// The journal of a write, and of a switch, that has not ended.
fn unfinished(m: &Machine) -> [bool; 2] {
    let dir = LocalPaths::for_home(&m.home).writer_state();
    ["journal.json", "switch.json"].map(|name| dir.join(name).exists())
}

#[test]
fn a_write_cut_short_is_undone_or_finished_by_the_next_one() {
    cut_short(&mut Case::new("G7"), &many_pages());
}

/// Both machines have a skill with many pages; Claude Code reads it on both.
pub fn many_pages() -> Pair {
    let pages: Vec<_> = (0..MANY)
        .map(|n| (format!("skills/fold/pages/{n}.md"), format!("Page {n}.\n")))
        .collect();
    let mut files = SHARED.to_vec();
    files.extend(
        pages
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str())),
    );
    Pair::sharing(&files, &["claude-code"])
}

pub fn cut_short(case: &mut Case, pair: &Pair) {
    let (a, b) = (&pair.a, &pair.b);
    let hermes = json!({"target": "hermes"});
    a.ok("local.apply", hermes.clone());
    let (before, after) = (b.agents(), a.agents());
    let undone = and_empty(&before, &[".hermes/skills"]);

    let cut = |pages: usize| {
        let folder = b.home.join(".hermes/skills/fold/pages");
        let written = || fs::read_dir(&folder).map_or(0, |all| all.count()) >= pages;
        assert!(b.killed("local.apply", &hermes, written), "{pages}");
        assert!(unfinished(b)[0], "{pages}: the write had ended");
        for whole in [&before, &after] {
            assert_ne!(changed(whole, &b.agents()), [""; 0], "{pages}");
        }
    };
    let first = json!({"target": "claude-code"});
    for (pages, next, params) in [(1, "sync.run", json!({})), (MANY / 2, "local.apply", first)] {
        let step = |what: &str| format!("killed after {pages} pages: {what}");
        cut(pages);
        // Looking changes nothing.
        let torn = b.agents();
        let half = b.call("local.status", json!({})).unwrap_err();
        case.fact(
            &step("looking says so"),
            json!("journal_pending"),
            json!(half.code),
        );
        assert_eq!(changed(&torn, &b.agents()), [""; 0], "{pages}");
        b.ok(next, params);
        case.fact(
            &step("not left open"),
            json!(false),
            json!(unfinished(b)[0]),
        );
        case.tree(&step("as before"), &undone, &b.agents());
    }
    // The same call once more: undone first, then written.
    cut(MANY - 1);
    let done = b.ok("local.apply", hermes.clone());
    case.fact(
        "the one before is undone first",
        json!({"action": "rolled_back"}),
        done["recovery"].clone(),
    );
    case.tree("written", &after, &b.agents());
    let again = b.ok("local.apply", hermes);
    case.fact(
        "nothing is left to write",
        json!(0),
        again["writes"].clone(),
    );
}

fn skill(n: usize, script: &str) -> [(String, String); 2] {
    let text = format!("---\nname: s{n}\ndescription: Fold number {n}\n---\nRun it.\n");
    [
        (format!("skills/s{n}/SKILL.md"), text),
        (
            format!("skills/s{n}/run.sh"),
            format!("#!/bin/sh\necho {script} {n}\n"),
        ),
    ]
}

/// What the agents read, wherever it is kept.
fn read(m: &Machine) -> Tree {
    let tree = m.agents().into_iter();
    tree.filter(|(_, node)| matches!(node, Node::File(..)))
        .map(|(path, node)| match node {
            Node::File(bytes, _) => (path, Node::File(bytes, 0)),
            other => (path, other),
        })
        .collect()
}

/// Nobody but the person has it tried again, and everybody is told the same: the answer.
fn refused_before(case: &mut Case, m: &Machine, count: usize) -> Value {
    let error = m.unattended().unwrap()["apply"]["error"].clone();
    let status = m.ok("sync.status", json!({}));
    let step = |who: &str| format!("failed {count} times: {who}");
    case.fact(
        &step("the page"),
        error.clone(),
        status["failure"]["error"].clone(),
    );
    case.fact(
        &step("background"),
        json!(["blocked", "failed_before", count]),
        json!([
            error["code"],
            error["details"]["reason"],
            error["details"]["count"]
        ]),
    );
    let next = error["details"]["next"].as_str().unwrap();
    assert!(next.contains("立即同步"), "{next}");
    for (who, caller) in [
        ("web", Caller::web(Policy::FULL)),
        ("mcp", Caller::mcp(Policy::FULL)),
        ("a script", Caller::cli_batch(Policy::FULL)),
    ] {
        let round = m.by(caller, "sync.run", json!({})).unwrap();
        case.fact(&step(who), error.clone(), round["apply"]["error"].clone());
    }
    let target = json!({"target": "claude-code"});
    for (method, params) in [
        ("local.status", json!({})),
        ("local.plan", target.clone()),
        ("local.apply", target),
    ] {
        let refused = m.call(method, params).unwrap_err();
        case.fact(&step(method), error.clone(), json!(refused));
    }
    error
}

/// A folder of the library here that cannot be written, which holds back every landing: said
/// with the file and the reason after the second time.
#[test]
fn what_failed_twice_is_only_tried_again_for_the_person() {
    let mut case = Case::new("G12-refused");
    let pair = Pair::sharing(&SHARED, &TWO);
    let (a, b) = (&pair.a, &pair.b);
    pair.by_hand(&[("notes/rules.md", "Label every folder twice.\n")]);
    b.chmod("library/notes", 0o500);
    let before = b.agents();
    let error = b.unattended().unwrap_err();
    case.fact("failed once", json!("git_failed"), json!(error.code));
    case.tree("failed once: as before", &before, &b.agents());
    for (count, person) in [(2, true), (3, false)] {
        let error = refused_before(&mut case, b, count);
        case.fact(
            &format!("failed {count} times: where and why"),
            json!(["~/library/notes/rules.md", "git_failed"]),
            json!([error["details"]["path"], error["details"]["cause"]["code"]]),
        );
        case.tree("not tried", &before, &b.agents());
        if person {
            let round = b.ok("sync.run", json!({}));
            case.fact(
                "the person asks and it fails again",
                json!(["failed_before", 3]),
                json!([
                    round["apply"]["error"]["details"]["reason"],
                    round["apply"]["error"]["details"]["count"]
                ]),
            );
            case.tree("failed again: as before", &before, &b.agents());
        }
    }
    b.chmod("library/notes", 0o755);
    b.unattended().unwrap();
    case.tree("nobody asked", &before, &b.agents());
    let round = b.ok("sync.run", json!({}));
    assert!(round["apply"]["error"].is_null(), "{round}");
    a.ok("sync.run", json!({}));
    case.tree("the person asks", &a.agents(), &b.agents());
    case.fact(
        "nothing is left of it",
        json!(null),
        b.ok("sync.status", json!({}))["failure"].clone(),
    );
}

/// Other changes that work meanwhile, asked for by an agent or come from another machine, give
/// what failed twice no further try. New content for the file itself does.
#[test]
fn what_works_meanwhile_does_not_start_the_count_again() {
    let mut case = Case::new("G12-meanwhile");
    let pair = Pair::sharing(&SHARED, &TWO);
    let b = &pair.b;
    let skill = |times: &str| {
        let text =
            format!("---\nname: fold\ndescription: Fold a paper crane\n---\nFold {times}.\n");
        pair.by_hand(&[("skills/fold/SKILL.md", &text)]);
    };
    pair.by_hand(&[("notes/rules.md", "Label every folder twice.\n")]);
    b.alone();
    let held = b.ok("sync.held", json!({}));
    let mut records = held["records"].as_array().unwrap().iter();
    let record = records.find(|r| r["kind"] == "auto").unwrap()["id"].clone();

    skill("twice");
    b.chmod("library/skills/fold", 0o500);
    b.unattended().unwrap_err();
    b.unattended().unwrap();
    let mut stopped = |what: &str| {
        for round in ["one round", "another"] {
            let error = b.unattended().unwrap()["apply"]["error"].clone();
            case.fact(
                &format!("{what}: {round}"),
                json!(["failed_before", 2, "~/library/skills/fold/SKILL.md"]),
                json!([
                    error["details"]["reason"],
                    error["details"]["count"],
                    error["details"]["path"]
                ]),
            );
        }
    };
    stopped("failed twice");
    let mcp = Caller::mcp(Policy::FULL);
    b.by(mcp, "sync.undo_apply", json!({"record": record}))
        .unwrap();
    stopped("an agent undid something else");
    pair.by_hand(&[("notes/drawers.md", "Label every drawer.\n")]);
    stopped("something else arrived");

    skill("three times");
    let error = b.unattended().unwrap_err();
    let failure = b.ok("sync.status", json!({}))["failure"].clone();
    case.fact(
        "new content for the file is tried",
        json!(["git_failed", 1]),
        json!([error.code, failure["count"]]),
    );
    b.chmod("library/skills/fold", 0o755);
    b.alone();
    case.fact(
        "it was written",
        json!([null, "Fold three times."]),
        json!([
            b.ok("sync.status", json!({}))["failure"],
            fs::read_to_string(b.home.join(".claude/skills/fold/SKILL.md"))
                .unwrap()
                .lines()
                .last()
        ]),
    );
}

/// Forty scripts change on the other machine. Here every link moves to a copy of what was
/// approved, the library goes on, and then it is written down that it did.
#[test]
fn a_switch_cut_short_never_shows_an_agent_what_waits() {
    let mut case = Case::new("G12");
    let library = |script: &str| -> Vec<(String, String)> {
        (0..MANY).flat_map(|n| skill(n, script)).collect()
    };
    let ids: Vec<_> = (0..MANY).map(|n| format!("\"s{n}\"")).collect();
    let ids = ids.join(", ");
    let set = format!("title = \"Common\"\nalways = [\"rules\"]\nskills = [{ids}]\n");
    let first = library("A");
    let mut files = SHARED.to_vec();
    files[4].1 = &set;
    files.extend(first.iter().map(|(p, text)| (p.as_str(), text.as_str())));
    let pair = Pair::sharing(&files, &TWO);
    let b = &pair.b;
    let approved = read(b);
    let publish = |script: &str| {
        let next = library(script);
        let next = next.iter().map(|(p, text)| (p.as_str(), text.as_str()));
        pair.by_hand(&next.collect::<Vec<_>>());
    };
    let moved = || {
        let place = b.home.join(".claude/skills");
        let library = b.home.join("library");
        let links = (0..MANY).map(|n| fs::read_link(place.join(format!("s{n}"))));
        links
            .filter(|to| to.as_ref().is_ok_and(|to| !to.starts_with(&library)))
            .count()
    };
    let head = git(
        &b.home.join("library"),
        &["rev-parse", "--git-path", "HEAD"],
    );
    let head = || fs::read_to_string(&head).unwrap();

    // Twice while the links move: undone each time, then only tried when the person asks.
    publish("B");
    for links in [1, MANY / 2] {
        let step = |what: &str| format!("killed after {links} links: {what}");
        assert!(b.killed("sync.run", &json!({}), || moved() >= links));
        case.fact(&step("not ended"), json!(true), json!(unfinished(b)[1]));
        // A link that was about to take its place leads to what was approved, too.
        let (staged, now): (Tree, Tree) = (read(b).into_iter())
            .partition(|(path, _)| path.contains("/.continuo-") && path.contains(".tmp/"));
        for (path, node) in staged {
            assert!(approved.values().any(|a| *a == node), "{path}");
        }
        case.tree(&step("read"), &approved, &now);
    }
    // Settled by the person instead of the next round: it counts all the same, and once.
    b.ok("local.recover", json!({}));
    let ended = unfinished(b);
    case.fact("the person settles it", json!([false, false]), json!(ended));
    let error = refused_before(&mut case, b, 2);
    let path = error["details"]["path"].as_str().unwrap();
    assert!(path.starts_with("~/.claude/skills/s"), "{error}");
    let said = error["message"].as_str().unwrap();
    assert!(said.contains("程序被关掉了"), "{said}");
    case.tree("not tried: read", &approved, &read(b));
    let asked = b.ok("sync.run", json!({}));
    let status = b.ok("sync.status", json!({}));
    case.fact(
        "the person asks: written",
        json!([null, null]),
        json!([asked["apply"]["error"], status["failure"]]),
    );
    b.ok("local.status", json!({}));
    case.tree("the person asks: read", &approved, &read(b));

    // After the library went on, before that is on record.
    let (mut hit, mut last) = (false, String::new());
    for n in 0..20 {
        last = format!("C{n}");
        publish(&last);
        let was = head();
        b.killed("sync.run", &json!({}), || head() != was);
        hit = head() != was && unfinished(b)[1];
        case.tree("the library went on: read", &approved, &read(b));
        if hit {
            break;
        }
    }
    assert!(hit, "never killed between the checkout and its receipt");
    b.alone();
    case.fact("ended", json!([false, false]), json!(unfinished(b)));
    case.tree("it waits: read", &approved, &read(b));
    let one = json!({"item": "claude-code:skill:s0", "decision": "accept"});
    b.ok("sync.decide", one);
    let mut accepted = approved.clone();
    let script = Node::File(format!("#!/bin/sh\necho {last} 0\n").into_bytes(), 0);
    accepted.insert("~/.claude/skills/s0/run.sh".into(), script);
    case.tree("one is accepted: read", &accepted, &read(b));
}
