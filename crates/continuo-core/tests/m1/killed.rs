//! G7, G12: the program is killed while it writes. Until the next call the agents read what was
//! approved, and that call, a new program, finishes the write or undoes it.
use crate::{
    lab::{git, Machine, Pair, SHARED, TWO},
    record::{and_empty, changed, Case, Node, Tree},
};
use continuo_core::v2::contract::LocalPaths;
use serde_json::json;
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
        b.ok("local.status", json!({}));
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

    // Twice while the links move: undone each time, then left to the person.
    publish("B");
    for links in [1, MANY / 2] {
        let step = |what: &str| format!("killed after {links} links: {what}");
        assert!(b.killed("sync.run", &json!({}), || moved() >= links));
        case.fact(&step("not ended"), json!(true), json!(unfinished(b)[1]));
        case.tree(&step("read"), &approved, &read(b));
    }
    let third = b.ok("sync.run", json!({}));
    let status = b.ok("sync.status", json!({}));
    case.fact(
        "a third time: not tried",
        json!(["blocked", 2]),
        json!([third["apply"]["error"]["code"], status["failure"]["count"]]),
    );
    // P17 in docs/acceptance-m1.md: this page sends the person back to where they came from, and
    // only another commit helps.
    let machine = b.call("local.status", json!({}));
    case.refused("a third time: this machine", "blocked", machine);
    case.tree("a third time: read", &approved, &read(b));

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
