//! G4, G5: everything earlier tools left on the first machine is taken over at once or not at
//! all, and what those tools write back afterwards is reported and stops only what it is about.
use crate::{
    lab::{Machine, Pair},
    mainline::{connect, furnish, import, imported, Library, DESK},
    record::{and_empty, changed, walk, Case, Node, Tree},
};
use serde_json::{json, Value};
use std::{fs, os::unix::fs::symlink, path::PathBuf};

/// Where the agents keep what they remember by themselves.
const MEMORIES: [&str; 4] = [
    ".claude/projects/paper/memory",
    ".codex/memories",
    ".hermes/memories",
    ".hermes/profiles/mambo/memories",
];
const REMEMBERED: &str = "The person likes blue.\n";

/// The memories, closed so that whoever opens them fails, and the repository of another tool
/// with a merge driver of its own.
struct Neighbours<'a> {
    m: &'a Machine,
    tasks: Tree,
}

impl<'a> Neighbours<'a> {
    fn new(m: &'a Machine) -> Self {
        for place in MEMORIES {
            m.put(&format!("{place}/MEMORY.md"), REMEMBERED);
            m.chmod(place, 0);
        }
        m.put(
            "tasks/.git/config",
            "[merge \"task\"]\n\tname = tasks by line\n\tdriver = task-merge %O %A %B\n",
        );
        m.put("tasks/.gitattributes", "*.md merge=task\n");
        m.put("tasks/one.md", "# One\n");
        let tasks = Self::tasks(m);
        Self { m, tasks }
    }

    fn tasks(m: &Machine) -> Tree {
        let mut tree = Tree::new();
        walk(&m.home, &m.home.join("tasks"), &mut tree);
        tree
    }

    /// Nobody opened them. Afterwards they are open.
    fn untouched(&self, case: &mut Case) {
        case.tree(
            "the repository of the other tool",
            &self.tasks,
            &Self::tasks(self.m),
        );
        let remembered: Vec<String> = MEMORIES
            .iter()
            .map(|place| {
                self.m.chmod(place, 0o755);
                fs::read_to_string(self.m.home.join(place).join("MEMORY.md")).unwrap()
            })
            .collect();
        case.fact(
            "what the agents remember",
            json!(vec![REMEMBERED; MEMORIES.len()]),
            json!(remembered),
        );
    }
}

/// `tree` with the closed memories of `m` in it.
fn beside(mut tree: Tree, m: &Machine) -> Tree {
    for place in MEMORIES {
        let mut at = PathBuf::from(place);
        while !tree.contains_key(&format!("~/{}", at.display())) {
            let mut one = Tree::new();
            let path = m.home.join(&at);
            walk(&m.home, &path, &mut one);
            let name = format!("~/{}", at.display());
            tree.insert(name.clone(), one.remove(&name).unwrap());
            at.pop();
        }
    }
    tree
}

fn preview(m: &Machine) -> Value {
    let preview = m.ok("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], true, "{}", preview["blockers"]);
    json!({"plan": preview["plan"]})
}

/// Seven places for text, a skill of the person's own, a snapshot of somebody else's and a
/// connection. While the person confirms, the folder of one agent is closed for writing: that
/// is seen before anything is written. The record of what is live is written last, and nobody
/// looks before whether it can be: by then all three agents have been written.
#[test]
fn everything_is_taken_over_at_once_or_not_at_all() {
    let mut case = Case::new("G4");
    let pair = Pair::new();
    let a = &pair.a;
    furnish(&pair);
    let neighbours = Neighbours::new(a);
    let original = a.agents();
    connect(&pair);
    import(a, &original);

    // Would be made first, and stop it there.
    let copies = a.home.join(".config/continuo/out/held");
    fs::create_dir_all(&copies).unwrap();
    for dir in [copies.parent().unwrap(), &copies] {
        crate::lab::chmod(dir, 0o700);
    }

    let texts = [".claude/CLAUDE.md", ".codex/AGENTS.md", ".hermes/SOUL.md"];
    // What is put back keeps the time it was written at.
    let times = || texts.map(|file| fs::metadata(a.home.join(file)).unwrap().modified().unwrap());
    for (what, folder) in [
        ("Claude Code", ".claude"),
        ("Codex", ".codex"),
        ("Hermes", ".hermes"),
        ("the record", ".config/continuo"),
    ] {
        let plan = preview(a);
        a.asked();
        let was = times();
        let dir = a.home.join(folder);
        a.meanwhile(move || crate::lab::chmod(&dir, 0o555));
        let refused = a.call("local.takeover", plan);
        a.chmod(folder, 0o755);
        case.fact(&format!("{what}: asked"), json!(1), json!(a.asked().len()));
        let last = what == "the record";
        let code = if last { "io_error" } else { "blocked" };
        let error = case.refused(&format!("{what}: cannot be written"), code, refused);
        let details = error.details.unwrap();
        match last {
            true => case.fact(
                "said to be put back",
                json!(true),
                details["rolled_back"].clone(),
            ),
            false => case.fact(
                &format!("{what}: the folder is named"),
                json!(a.home.join(folder)),
                details["blockers"][0]["path"].clone(),
            ),
        }
        let now = times();
        case.fact(
            &format!("{what}: which agents had been written"),
            json!(vec![last; 3]),
            json!([0, 1, 2].map(|i| now[i] != was[i])),
        );
        case.tree(
            &format!("{what}: all of them are as they were"),
            &original,
            &a.agents(),
        );
        let status = a.ok("local.status", json!({}));
        let rows = status["targets"].as_array().unwrap().iter();
        let regions = rows.flat_map(|r| r["regions"].as_array().unwrap());
        case.fact(
            &format!("{what}: nothing was taken over"),
            json!([null, 0]),
            json!([status["takeover"]["active"], regions.count()]),
        );
    }

    let taken = a.ok("local.takeover", preview(a));
    let now = beside(imported(a).agents(DESK), a);
    case.tree("all of it is taken over", &now, &a.agents());
    a.alone();
    case.tree("a round later", &now, &a.agents());

    a.ok("local.takeover_revert", json!({"batch": taken["batch_id"]}));
    case.tree("all of it is given back", &original, &a.agents());
    neighbours.untouched(&mut case);
}

/// As soon as `first` is written the person makes the folders `made`, and `folder` closes: nothing
/// shows beforehand that the write will stop there.
fn close_after(first: PathBuf, made: Vec<PathBuf>, folder: PathBuf) {
    let was = fs::read(&first).unwrap();
    std::thread::spawn(move || {
        for _ in 0..600_000 {
            if fs::read(&first).map_or(true, |now| now != was) {
                for dir in &made {
                    fs::create_dir_all(dir).unwrap();
                    crate::lab::chmod(dir, 0o700);
                }
                return crate::lab::chmod(&folder, 0o555);
            }
            std::thread::sleep(std::time::Duration::from_micros(50));
        }
    });
}

/// Claude Code is written, then the folder of Hermes closes: what is in there can neither be
/// written nor put back. The rest goes back at once, and that once the folder is open again and
/// the person gives the batch back. Empty folders of the person stay, also one made meanwhile,
/// which they are asked about; those made for the takeover go.
#[test]
fn a_folder_that_closes_halfway_is_put_back_when_it_opens() {
    let mut case = Case::new("G4-halfway");
    for (what, own, meanwhile) in [
        (
            "empty folders before",
            vec![".agents/skills", ".hermes/mine", ".claude/mine"],
            vec![],
        ),
        (
            "a folder made meanwhile",
            vec![],
            vec![".agents", ".agents/skills", ".agents/skills/mine"],
        ),
    ] {
        let step = |said: &str| format!("{what}: {said}");
        let pair = Pair::new();
        let a = &pair.a;
        furnish(&pair);
        for folder in &own {
            fs::create_dir_all(a.home.join(folder)).unwrap();
        }
        let original = a.agents();
        connect(&pair);
        import(a, &original);
        let plan = preview(a);
        let made = meanwhile.iter().map(|dir| a.home.join(dir)).collect();
        let (first, hermes) = (a.home.join(".claude/CLAUDE.md"), a.home.join(".hermes"));
        a.meanwhile(move || close_after(first, made, hermes));
        let stopped = a.call("local.takeover", plan);
        case.refused(&step("it stops"), "journal_pending", stopped);
        let original = and_empty(&original, &meanwhile);
        let torn = changed(&original, &a.agents());
        assert!(!torn.is_empty(), "{what}");
        // Folders where the takeover makes its own are nobody's it knows: it waits with all of it.
        if meanwhile.is_empty() {
            let elsewhere = torn.iter().find(|path| !path.starts_with("~/.hermes"));
            case.fact(&step("the others are back"), json!(null), json!(elsewhere));
        }
        a.chmod(".hermes", 0o755);
        let status = a.ok("local.status", json!({}));
        let open = &status["takeover"]["revert_incomplete"]["batch_id"];
        // Given back; what somebody made in a folder of the takeover is named and stays.
        let mut with = json!({"batch": open});
        let shown = a.ok("local.takeover_revert_preview", with.clone());
        let theirs = json!(Vec::from_iter(meanwhile.last().map(|dir| a.home.join(dir))));
        case.fact(
            &step("it asks about"),
            theirs,
            shown["external_conflicts"].clone(),
        );
        if !meanwhile.is_empty() {
            with["keep"] = shown["external_conflicts"].clone();
        }
        with["plan"] = a.ok("local.takeover_revert_preview", with.clone())["plan"].clone();
        a.ok("local.takeover_revert", with);
        case.tree(&step("as before"), &original, &a.agents());

        let taken = a.ok("local.takeover", preview(a));
        a.ok("local.takeover_revert", json!({"batch": taken["batch_id"]}));
        case.tree(&step("taken over and given back"), &original, &a.agents());
    }
}

const RULES: &str =
    "<!-- my-skills:rules:start -->\nLabel every folder.\n<!-- my-skills:rules:end -->\n";
const IDENTITY: &str = "<!-- my-hub:identity:start -->\nBe brief.\n<!-- my-hub:identity:end -->\n";

/// What an earlier tool does to `m` when somebody runs it again.
struct WriteBack {
    name: &'static str,
    act: fn(&Machine),
    undo: fn(&Machine),
    /// The file named by the alert, the landing that stops, and its text.
    path: &'static str,
    stops: &'static str,
    text: &'static str,
}

fn append(m: &Machine, path: &str, text: &str) {
    let was = fs::read_to_string(m.home.join(path)).unwrap();
    fs::write(m.home.join(path), was + "\n" + text).unwrap();
}

/// Somebody takes out what [`append`] put there.
fn take_out(m: &Machine, path: &str, text: &str) {
    let found = fs::read_to_string(m.home.join(path)).unwrap();
    let rest = found.strip_suffix(&format!("\n{text}")).unwrap();
    fs::write(m.home.join(path), rest).unwrap();
}

const WRITE_BACKS: [WriteBack; 4] = [
    WriteBack {
        name: "the rules in the text of Claude Code",
        act: |m| append(m, ".claude/CLAUDE.md", RULES),
        undo: |m| take_out(m, ".claude/CLAUDE.md", RULES),
        path: ".claude/CLAUDE.md",
        stops: "claude-code-work",
        text: "~/.claude/CLAUDE.md",
    },
    WriteBack {
        name: "the persona in the text of Hermes",
        act: |m| append(m, ".hermes/profiles/mambo/SOUL.md", IDENTITY),
        undo: |m| take_out(m, ".hermes/profiles/mambo/SOUL.md", IDENTITY),
        path: ".hermes/profiles/mambo/SOUL.md",
        stops: "hermes-personal",
        text: "~/.hermes/profiles/mambo/SOUL.md",
    },
    WriteBack {
        name: "a skill linked to the old checkout",
        act: |m| {
            let link = m.home.join(".claude/skills/crane");
            fs::remove_file(&link).unwrap();
            symlink(m.home.join("hub/.skills-vendor/crane/skills/crane"), link).unwrap();
        },
        undo: |m| {
            let link = m.home.join(".claude/skills/crane");
            fs::remove_file(&link).unwrap();
            symlink(m.home.join("library/vendor/crane/default"), link).unwrap();
        },
        path: ".claude/skills/crane",
        stops: "claude-code-work",
        text: "~/.claude/CLAUDE.md",
    },
    WriteBack {
        name: "the mark of a generated folder",
        act: |m| m.put(".claude/skills/.my-hub-generated", "1\n"),
        undo: |m| fs::remove_file(m.home.join(".claude/skills/.my-hub-generated")).unwrap(),
        path: ".claude/skills/.my-hub-generated",
        stops: "claude-code-work",
        text: "~/.claude/CLAUDE.md",
    },
];

/// The links of a landing that stops lead to copies of what they led to for as long, or it would
/// read what comes into the library: the same content, for this user alone.
fn in_copies(expected: &mut Tree, stopped: &Tree, home: &str) {
    let to = |tree: &Tree, path: &str| match tree.get(path) {
        Some(Node::Link(to)) => to.clone(),
        _ => String::new(),
    };
    let turned: Vec<String> = (expected.keys())
        .filter(|path| path.starts_with(home) && to(expected, path).starts_with("~/library/"))
        .filter(|path| to(stopped, path).starts_with("~/.config/continuo/out/held/"))
        .cloned()
        .collect();
    for link in turned {
        expected.insert(link.clone(), stopped[&link].clone());
        let below = format!("{link}/");
        for (path, node) in expected.iter_mut().filter(|(p, _)| p.starts_with(&below)) {
            match (node, stopped.get(path)) {
                (Node::File(_, mode), Some(Node::File(_, now))) => *mode = *now,
                (Node::Dir(mode), Some(Node::Dir(now))) => *mode = *now,
                _ => {}
            }
        }
    }
}

#[test]
fn what_an_earlier_tool_writes_back_is_reported_and_stops_only_that_landing() {
    let mut case = Case::new("G5");
    let pair = Pair::new();
    let a = &pair.a;
    furnish(&pair);
    connect(&pair);
    import(a, &a.agents());
    a.ok("local.takeover", preview(a));
    let mut now: Library = imported(a);
    let texts = [
        "Label every box.\n",
        "Label every jar.\n",
        "Label every tin.\n",
        "Label every bag.\n",
    ];

    for (back, text) in WRITE_BACKS.iter().zip(texts) {
        let clean = a.agents();
        case.tree(&format!("{}: before", back.name), &now.agents(DESK), &clean);
        (back.act)(a);
        let found = a.agents();
        let status = a.ok("local.status", json!({}))["takeover"].clone();
        let alerts = status["alerts"].as_array().unwrap();
        // One alert for each mark in a file.
        let mut paths: Vec<_> = alerts.iter().map(|x| x["path"].clone()).collect();
        paths.dedup();
        case.fact(
            &format!("{}: reported", back.name),
            json!([[a.home.join(back.path)], [back.stops]]),
            json!([paths, status["paused_targets"]]),
        );

        // Meanwhile the library changes, and everybody else gets that.
        a.write("note", "rules", None, text);
        a.alone();
        now.rules = text;
        let mut expected = now.agents(DESK);
        for path in changed(&clean, &found) {
            expected.insert(path.clone(), found[&path].clone());
        }
        expected.insert(back.text.to_owned(), found[back.text].clone());
        let stopped = a.agents();
        let home = back.text.rsplit_once('/').unwrap().0;
        in_copies(&mut expected, &stopped, home);
        case.tree(
            &format!("{}: the others go on", back.name),
            &expected,
            &stopped,
        );

        (back.undo)(a);
        a.alone();
        let status = a.ok("local.status", json!({}))["takeover"].clone();
        case.fact(
            &format!("{}: gone", back.name),
            json!([[], []]),
            json!([status["alerts"], status["paused_targets"]]),
        );
        case.tree(
            &format!("{}: it goes on", back.name),
            &now.agents(DESK),
            &a.agents(),
        );
    }
}
