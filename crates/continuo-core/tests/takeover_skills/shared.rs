//! Two Claude Code roots with one skills directory, `~/.claude-personal/skills` a link to
//! `~/.claude/skills`, as on a machine an earlier tool kept in line (docs/m1-interfaces.md
//! §12.34): both read it, it is written and owned once, at its real path, and the link is never
//! touched.
use super::*;
use continuo_core::v2::{
    contract::{catalog, LocalPaths},
    writer::Writer,
};

mod behind;

const LINK: &str = ".claude-personal/skills";
const DIR: &str = ".claude/skills";
const PRESS: &str = "---\nname: press\ndescription: Presses flowers flat\n---\nFor a day.\n";
const CRANE: &str = "---\nname: crane\ndescription: Folds a crane\n---\nNine folds.\n";

impl Device {
    /// `with_agents`, a second Claude root whose skills are the first one's, a skill in a plain
    /// directory and one that is a link into an earlier tool's folder.
    fn with_shared_skills() -> Self {
        let a = Self::with_agents();
        guide(&a.at(".claude/skills/guide"));
        fs::create_dir_all(a.at("hub/press")).unwrap();
        fs::write(a.at("hub/press/SKILL.md"), PRESS).unwrap();
        symlink("../../hub/press", a.at(".claude/skills/press")).unwrap();
        fs::create_dir(a.at(".claude-personal")).unwrap();
        fs::write(
            a.at(".claude-personal/CLAUDE.md"),
            "# Trips\n\nPack light.\n",
        )
        .unwrap();
        symlink(a.at(DIR), a.at(LINK)).unwrap();
        a
    }

    fn all(&self) -> BTreeMap<PathBuf, Node> {
        let mut out = self.agents();
        out.extend(tree(&self.at(".claude-personal")));
        out.extend(tree(&self.at("hub")));
        out
    }

    fn batch(&self, roots: &[(&str, &str, &str)]) -> Value {
        let sources: Vec<Value> = roots
            .iter()
            .map(|(agent, root, persona)| json!({"agent":agent,"root":root,"persona":persona}))
            .collect();
        json!({ "sources": sources })
    }

    /// Imports every selectable find as suggested, always-loaded texts named after their root.
    fn import_found(&self, mut params: Value) -> Value {
        let found = self.call("import.batch_preview", params.clone()).unwrap();
        let mut choices = json!({});
        for row in found["items"].as_array().unwrap() {
            if row["selectable"] == false {
                continue;
            }
            let from = row["sources"][0]["source"]["path"].as_str().unwrap();
            let id = match row["load"] == "always" {
                true if from.contains(".claude-personal") => "trips",
                true => row["sources"][0]["agent"].as_str().unwrap(),
                false => row["id"].as_str().unwrap(),
            };
            let set = &row["suggestion"]["set"];
            choices[row["key"].as_str().unwrap()] = json!({"id":id,"set":set});
        }
        params["choices"] = choices;
        let preview = self.call("import.batch_preview", params.clone()).unwrap();
        params["preview"] = preview["digest"].clone();
        self.call("import.batch_commit", params)
            .unwrap_or_else(|e| panic!("{e} {:?}", e.details));
        found
    }

    /// Writes one entry the way the Library page does.
    fn write(&self, kind: &str, id: &str, body: Value) -> Value {
        let now = self.call("library.read", json!({"kind":kind,"id":id}));
        let mut params = json!({"kind":kind,"id":id});
        if let Ok(now) = now {
            params["expected"] = now["version"].clone();
        }
        for (k, v) in body.as_object().unwrap() {
            params[k] = v.clone();
        }
        let done = self.call("library.write", params);
        done.unwrap_or_else(|e| panic!("{kind} {id}: {e} {:?}", e.details))
    }

    /// Adds a skill to one of the sets.
    fn add_skill(&self, id: &str, text: &str, set: &str) {
        self.write("skill", id, json!({ "content": text }));
        let now = self.call("library.read", json!({"kind":"set","id":set}));
        let mut fields = now.unwrap()["fields"].clone();
        match fields["skills"].as_array_mut() {
            Some(all) => all.push(json!(id)),
            None => fields["skills"] = json!([id]),
        }
        self.write("set", set, json!({ "fields": fields }));
    }

    pub(crate) fn held(&self) -> Vec<Value> {
        let held = self.call("sync.held", json!({})).unwrap()["held"].clone();
        held.as_array().unwrap().clone()
    }

    pub(crate) fn accept_all(&self) {
        while let Some(first) = self.held().first() {
            let left = self.held().len();
            let params = json!({"item":first["item"],"decision":"accept"});
            let done = self.call("sync.decide", params);
            done.unwrap_or_else(|e| panic!("{first}: {e} {:?}", e.details));
            assert!(self.held().len() < left, "{first}");
        }
    }

    /// Who Continuo recorded as reading `path`.
    fn readers(&self, path: &str) -> Vec<String> {
        let owned = Writer::new(&LocalPaths::for_home(&self.home)).ownership();
        let owned = owned.unwrap();
        let all = owned.get(&self.at(path)).into_iter().flatten();
        let live = all.filter(|f| f.sha256.is_some());
        let mut readers: Vec<_> = live.flat_map(|f| f.readers.clone()).collect();
        readers.sort();
        readers
    }

    /// The landings `local.status` cannot show. No read that asks for nothing in particular fails
    /// as a whole because of one of them. (Without a receipt, a rollback is about the last write.)
    #[track_caller]
    fn paused(&self) -> Vec<Value> {
        let reads = catalog().iter().filter(|op| {
            !op.access.write && !op.access.network && op.method != "local.rollback_preview"
        });
        for op in reads {
            if let Err(e) = self.call(op.method, json!({})) {
                let asks = ["invalid_params", "not_implemented"].contains(&&*e.code);
                assert!(asks, "{}: {e} {:?}", op.method, e.details);
            }
        }
        let status = self.call("local.status", json!({})).unwrap();
        let rows = status["unavailable"].as_array().unwrap().iter();
        rows.map(|r| r["target"].clone()).collect()
    }

    /// A sync round nothing stops; the landings it waits for.
    fn round(&self) -> Value {
        let done = self.call("sync.run", json!({})).unwrap();
        assert!(done["apply"]["error"].is_null(), "{done:#}");
        done["apply"]["not_started"].clone()
    }

    fn layout(&self) -> String {
        let now = self.call("library.read", json!({"kind":"layout","id":"default"}));
        now.unwrap()["content"].as_str().unwrap().to_owned()
    }

    fn layout_without(&self, id: &str) -> String {
        let layout = self.layout();
        let its = format!("id = \"{id}\"");
        let parts: Vec<_> = layout.split("[[targets]]").collect();
        let left: Vec<_> = (parts.iter().copied())
            .filter(|p| !p.contains(&its))
            .collect();
        assert_eq!(left.len() + 1, parts.len(), "{layout}");
        left.join("[[targets]]")
    }

    /// The landing leaves the layout, everything that follows from it is accepted, and the
    /// layout has it again as it was. `while_gone` is what is so in between.
    fn out_and_in(&self, id: &str, while_gone: impl FnOnce()) {
        let (layout, without) = (self.layout(), self.layout_without(id));
        self.write("layout", "default", json!({ "content": without }));
        self.accept_all();
        self.round();
        assert_eq!(self.held(), [Value::Null; 0]);
        while_gone();
        self.write("layout", "default", json!({ "content": layout }));
        self.round();
    }

    /// The person applies it: it is there, and stays as it is.
    fn applied(&self, id: &str) {
        let target = json!({ "target": id });
        let done = self.call("local.apply", target.clone());
        done.unwrap_or_else(|e| panic!("{id}: {e} {:?}", e.details));
        assert_eq!(self.call("local.apply", target).unwrap()["writes"], 0);
        assert_eq!(self.paused(), [Value::Null; 0]);
        self.round();
        assert_eq!(self.held(), [Value::Null; 0]);
    }

    fn refusal(&self, method: &str, params: Value) -> (String, String) {
        let e = self.call(method, params).unwrap_err();
        let details = e.details.unwrap_or_default();
        (e.code, details.to_string())
    }
}

const FOUR: [(&str, &str, &str); 4] = [
    ("claude-code", "~/.claude", "common"),
    ("claude-code", "~/.claude-personal", "personal"),
    ("codex", "~/.codex", "common"),
    ("hermes", "~/.hermes", "common"),
];

/// From the first import to giving everything back, with an edit, a skill for one persona only
/// and a layout without the second root in between.
#[test]
fn two_roots_with_one_skills_directory_go_all_the_way_and_come_back() {
    let a = Device::with_shared_skills();
    let (before, link) = (a.all(), fs::read_link(a.at(LINK)).unwrap());
    let same_link = || assert_eq!(fs::read_link(a.at(LINK)).unwrap(), link);

    // Known before anything is ticked.
    let scan = a.call("local.scan", json!({})).unwrap();
    let root = |name: &str| {
        let found = scan["instances"].as_array().unwrap().iter();
        let mut found = found.filter(|i| i["home"] == json!(a.at(name)));
        found.next().unwrap().clone()
    };
    assert_eq!(
        root(".claude")["skills_with"],
        json!([a.at(".claude-personal")])
    );
    assert_eq!(
        root(".claude-personal")["skills_home"],
        json!(a.at(".claude"))
    );
    assert_eq!(root(".claude-personal")["refused"], Value::Null);

    a.add_skill("press", PRESS, "common");
    a.call("sync.run", json!({})).unwrap();
    let found = a.import_found(a.batch(&FOUR));
    assert_eq!(found["refused"], json!([]));
    assert_eq!(found["sources"][1]["skills_of"], "~/.claude");
    let rows = found["items"].as_array().unwrap().iter();
    let guides: Vec<_> = rows.filter(|r| r["id"] == "guide").collect();
    assert_eq!(guides.len(), 1, "{found:#}");
    assert_eq!(guides[0]["sources"].as_array().unwrap().len(), 2);
    assert_eq!(guides[0]["suggestion"]["set"], "common");
    assert_eq!(a.all(), before);

    // `press` was in the library already: its link is one the person chooses.
    let press = json!([a.at(".claude/skills/press")]);
    let chosen = json!({ "replace_links": press });
    let preview = a.call("local.takeover_preview", chosen.clone()).unwrap();
    assert_eq!(preview["ready"], true, "{:#}", preview["blockers"]);
    let said = "~/.claude-personal/skills 是指向 ~/.claude/skills 的链接";
    assert!(preview["summary"].to_string().contains(said), "{preview:#}");
    assert!(
        !preview.to_string().contains(&format!("{LINK}/")),
        "{preview:#}"
    );
    let batch = a.take_with(chosen)["batch_id"].clone();
    let ids: Vec<String> = {
        let status = a.call("local.status", json!({})).unwrap();
        assert_eq!(status["unavailable"], json!([]));
        let targets = status["targets"].as_array().unwrap().iter();
        targets
            .map(|t| t["target"].as_str().unwrap().to_owned())
            .collect()
    };
    let claude: Vec<String> = ids
        .iter()
        .filter(|t| t.starts_with("claude-code"))
        .cloned()
        .collect();
    assert_eq!(claude.len(), 2, "{ids:?}");
    let settled = || {
        let before = a.all();
        for target in &ids {
            let done = a.call("local.apply", json!({ "target": target })).unwrap();
            assert_eq!(done["writes"], 0, "{target}: {done}");
        }
        assert_eq!(a.all(), before);
    };
    for id in ["guide", "press"] {
        let place = a.at(DIR).join(id);
        assert!(fs::read_link(&place).unwrap().starts_with(a.root()), "{id}");
        assert_eq!(a.readers(&format!("{DIR}/{id}")), claude);
        assert_eq!(a.readers(&format!("{LINK}/{id}")), [""; 0]);
    }
    same_link();
    settled();

    // One edit is there for both.
    a.write(
        "skill",
        "guide",
        json!({"content": GUIDE.replace("grain", "crease")}),
    );
    a.accept_all();
    for root in [DIR, LINK] {
        let text = fs::read_to_string(a.at(root).join("guide/SKILL.md")).unwrap();
        assert!(text.contains("crease"), "{root}: {text}");
    }

    // A skill of one persona is read by the other root as well, and the question says so.
    a.add_skill("crane", CRANE, "personal");
    let held = a.held();
    let [crane] = held.as_slice() else {
        panic!("{held:#?}")
    };
    assert_eq!(crane["key"]["id"], "crane");
    assert!(
        crane.to_string().contains("visibility_expansion"),
        "{crane:#}"
    );
    a.accept_all();
    assert!(a.at(DIR).join("crane/SKILL.md").exists());
    let of = |persona: bool| {
        let one = claude.iter().find(|t| t.contains("personal") == persona);
        one.unwrap().clone()
    };
    assert_eq!(a.readers(&format!("{DIR}/crane")), [of(true)]);
    settled();

    // The second root leaves the layout: what the first one uses stays, also in the directory
    // they share, and only what was there for the second goes.
    let without = a.layout_without(&of(true));
    a.write("layout", "default", json!({ "content": without }));
    a.accept_all();
    assert!(!a.at(DIR).join("crane").exists());
    for id in ["guide", "press"] {
        assert!(a.at(DIR).join(id).join("SKILL.md").exists(), "{id}");
        assert_eq!(a.readers(&format!("{DIR}/{id}")), [of(false)]);
    }
    same_link();

    a.give_back(&batch);
    assert_eq!(a.all(), before);
}

impl Device {
    /// Everything imported and taken over; what the two Claude roots are called in the layout.
    fn taken(&self) -> (Value, [String; 2]) {
        self.import_found(self.batch(&FOUR));
        let batch = self.take()["batch_id"].clone();
        (batch, self.claude_roots())
    }

    fn claude_roots(&self) -> [String; 2] {
        let landings = self.call("local.status", json!({})).unwrap()["targets"].clone();
        let mut ids: Vec<String> = landings
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t["agent"] == "claude-code")
            .map(|t| t["target"].as_str().unwrap().to_owned())
            .collect();
        ids.sort_by_key(|id| id.contains("personal"));
        ids.try_into().unwrap()
    }
}

/// The two roots with one skills directory, taken over.
fn both_taken() -> (Device, Value, [String; 2]) {
    let a = Device::with_shared_skills();
    fs::remove_file(a.at(".claude/skills/press")).unwrap();
    let (batch, ids) = a.taken();
    (a, batch, ids)
}

/// Nobody took these over: each root starts with an apply of its own, also when the directory
/// is the other one's, and what one of them stops using stays for the other.
#[test]
fn each_of_the_two_roots_starts_by_hand() {
    let a = Device::with_shared_skills();
    a.import_found(a.batch(&FOUR));
    let status = a.call("local.status", json!({})).unwrap();
    let rows = status["targets"].as_array().unwrap().iter();
    let mut ids: Vec<String> = rows
        .filter(|t| t["agent"] == "claude-code")
        .map(|t| t["target"].as_str().unwrap().to_owned())
        .collect();
    ids.sort_by_key(|id| id.contains("personal"));
    let [first, second]: [String; 2] = ids.try_into().unwrap();
    // The originals are out of the way, so an apply is enough.
    for id in ["guide", "press"] {
        fs::rename(a.at(DIR).join(id), a.at("hub").join(format!("old-{id}"))).unwrap();
    }
    let round = || {
        let done = a.call("sync.run", json!({})).unwrap();
        assert!(done["apply"]["error"].is_null(), "{done:#}");
        assert_eq!(a.held(), [Value::Null; 0], "{done:#}");
        done["apply"]["not_started"].clone()
    };
    let before = a.all();
    let waiting = round();
    assert!([&first, &second]
        .iter()
        .all(|t| waiting.as_array().unwrap().contains(&json!(t))));
    assert_eq!(a.all(), before);

    let guide = format!("{DIR}/guide");
    a.call("local.apply", json!({ "target": second })).unwrap();
    assert_eq!(a.readers(&guide), [second.clone()]);
    a.write(
        "skill",
        "guide",
        json!({"content": GUIDE.replace("grain", "crease")}),
    );
    a.accept_all();
    let waiting = round();
    assert!(waiting.as_array().unwrap().contains(&json!(first)));
    let read = || fs::read_to_string(a.at(DIR).join("guide/SKILL.md")).unwrap();
    assert!(read().contains("crease"));
    let own = |all: &BTreeMap<PathBuf, Node>| all[&a.at(".claude/CLAUDE.md")].clone();
    assert_eq!(own(&a.all()), own(&before));

    let done = a.call("local.apply", json!({ "target": first })).unwrap();
    assert_eq!(a.readers(&guide), [first.clone(), second.clone()]);
    a.call("local.rollback", json!({ "receipt": done["receipt"] }))
        .unwrap();
    assert_eq!(a.readers(&guide), [second.clone()]);
    assert_eq!(own(&a.all()), own(&before));
    assert!(read().contains("crease"));
    assert_eq!(fs::read_link(a.at(LINK)).unwrap(), a.at(DIR));
}

/// Later somebody points the link elsewhere, or puts a directory in its place. That landing
/// stops with the reason, nothing follows it, and what the other root has stays.
#[test]
fn a_link_that_changes_later_pauses_its_landing_and_removes_nothing() {
    let (a, batch, [first, second]) = both_taken();
    let link = fs::read_link(a.at(LINK)).unwrap();
    let guides = |text: &str| {
        let now = fs::read_to_string(a.at(".claude/skills/guide/SKILL.md")).unwrap();
        assert!(now.contains(text), "{now}");
    };
    let paused = |why: &str| {
        let e = a
            .call("local.plan", json!({ "target": second }))
            .unwrap_err();
        let details = e.details.clone().unwrap();
        assert!(
            details["reason"].as_str().unwrap().contains(why),
            "{details}"
        );
        assert!(details["path"]
            .as_str()
            .unwrap()
            .starts_with("~/.claude-personal"));
        let status = a.call("local.status", json!({})).unwrap();
        assert_eq!(
            status["unavailable"][0]["target"],
            json!(second),
            "{status:#}"
        );
        assert_eq!(status["unavailable"][0]["error"]["details"], details);
        a.call("local.plan", json!({ "target": first })).unwrap();
        e.code
    };
    let there = tree(&a.at(DIR));
    fs::create_dir_all(a.at("elsewhere/skills")).unwrap();
    // What waits for a paused landing says why, and never asks to take something away.
    let waits = |paused: &[(&String, &str)]| {
        let held = a.held();
        assert!(!held.is_empty());
        for h in &held {
            let its = |(t, _): &&(&String, &str)| h["key"]["target"] == json!(t);
            let (_, why) = paused.iter().find(its).unwrap_or_else(|| panic!("{h}"));
            assert_eq!(h["class"], "pause", "{h}");
            assert!(!h.to_string().contains("deletion"), "{h}");
            assert!(h["effects"].to_string().contains(why), "{h}");
        }
        let e = a
            .call(
                "sync.decide",
                json!({"item": held[0]["item"], "decision": "accept"}),
            )
            .unwrap_err();
        assert_eq!(e.code, "blocked");
    };

    fs::remove_file(a.at(LINK)).unwrap();
    symlink(a.at("elsewhere/skills"), a.at(LINK)).unwrap();
    assert_eq!(
        paused("指向的不是同一个 agent 另一个配置目录"),
        "out_of_scope"
    );
    // A round goes on for the other one, and an edit is still there for it.
    a.write(
        "skill",
        "guide",
        json!({"content": GUIDE.replace("grain", "crease")}),
    );
    guides("crease");
    a.call("sync.run", json!({})).unwrap();
    waits(&[(&second, "指向的不是同一个 agent 另一个配置目录")]);
    assert_eq!(
        tree(&a.at(DIR)).keys().collect::<Vec<_>>(),
        there.keys().collect::<Vec<_>>()
    );
    assert_eq!(tree(&a.at("elsewhere/skills")), BTreeMap::new());

    // A directory of its own is another place too.
    fs::remove_file(a.at(LINK)).unwrap();
    fs::create_dir(a.at(LINK)).unwrap();
    assert_eq!(paused("从这套配置中移除它，再加回来"), "blocked");
    a.call("sync.run", json!({})).unwrap();
    assert_eq!(tree(&a.at(LINK)), BTreeMap::new());
    guides("crease");
    let guide = format!("{DIR}/guide");
    assert_eq!(a.readers(&guide), [first.clone()]);

    // Nor does anybody follow a link that took the place of the directory itself. The other
    // agents go on.
    fs::rename(a.at(DIR), a.at("moved-skills")).unwrap();
    symlink(a.at("moved-skills"), a.at(DIR)).unwrap();
    let moved = tree(&a.at("moved-skills"));
    for target in [&first, &second] {
        let e = a.call("local.plan", json!({ "target": target }));
        assert!(e.is_err(), "{target}");
    }
    let text = "# Codex\n\nSmaller diffs.\n";
    let done = a.write("note", "codex", json!({ "content": text }));
    let now = fs::read_to_string(a.at(".codex/AGENTS.md")).unwrap();
    assert!(now.contains("Smaller diffs."), "{done:#}");
    waits(&[
        (&first, "指向的不是同一个 agent 另一个配置目录"),
        (&second, "从这套配置中移除它，再加回来"),
    ]);
    // Nobody re-points the links in there now, so they go on reading what was approved.
    let text = GUIDE.replace("grain", "ridge");
    a.write("skill", "guide", json!({ "content": text }));
    let read = |dir: &str| fs::read_to_string(a.at(dir).join("guide/SKILL.md")).unwrap();
    assert!(read(".agents/skills").contains("ridge"));
    assert!(read("moved-skills").contains("crease"));
    assert_eq!(tree(&a.at("moved-skills")), moved);
    fs::remove_file(a.at(DIR)).unwrap();
    fs::rename(a.at("moved-skills"), a.at(DIR)).unwrap();

    // Back as it was, it goes on; and what was there before the takeover comes back also while
    // the link is away.
    fs::remove_dir(a.at(LINK)).unwrap();
    symlink(&link, a.at(LINK)).unwrap();
    // Meanwhile the skill changed for the other one: what both read from now on is asked about.
    let round = a.call("sync.run", json!({})).unwrap();
    let held = a.held();
    for target in [&first, &second] {
        let its = |h: &&Value| h["key"]["target"] == json!(target) && h["key"]["id"] == "guide";
        assert_eq!(held.iter().filter(its).count(), 1, "{round:#}");
    }
    assert!(held.iter().all(|h| h["class"] == "confirm"), "{round:#}");
    assert!(round.to_string().contains("visibility_expansion"));
    a.accept_all();
    guides("ridge");
    let done = a.call("local.apply", json!({ "target": second })).unwrap();
    assert_eq!(done["writes"], 0, "{done}");
    assert_eq!(a.readers(&guide), [first, second]);
    fs::remove_file(a.at(LINK)).unwrap();
    a.give_back(&batch);
    let guide = fs::symlink_metadata(a.at(".claude/skills/guide")).unwrap();
    assert!(guide.is_dir());
    guides("grain");
}

/// The link, and which directory it leads to, are part of what is confirmed.
#[test]
fn a_plan_is_for_the_directory_the_link_led_to() {
    let (a, _, [_, second]) = both_taken();
    a.add_skill("crane", CRANE, "personal");
    a.accept_all();
    let plan = a.call("local.plan", json!({ "target": second })).unwrap();
    // Nothing is written behind it by this plan, so nothing is said about it.
    assert!(
        !plan["manual_steps"].to_string().contains("链接"),
        "{plan:#}"
    );
    // Another directory of the same name: every file is where it was, the plan is another one.
    let (dir, old) = (a.at(DIR), a.at("old-skills"));
    fs::rename(&dir, &old).unwrap();
    fs::create_dir(&dir).unwrap();
    for entry in fs::read_dir(&old).unwrap() {
        let entry = entry.unwrap();
        fs::rename(entry.path(), dir.join(entry.file_name())).unwrap();
    }
    let stale = json!({ "target": second, "plan": plan["binding"] });
    let e = a.call("local.apply", stale).unwrap_err();
    assert_eq!(e.code, "plan_changed");
}

/// Only the root with the link is in the layout: it stays unwritten and says what is missing.
#[test]
fn a_linked_root_alone_waits_for_the_one_it_shares_with() {
    let a = Device::with_shared_skills();
    let before = a.all();
    a.import_found(a.batch(&FOUR[1..]));
    let why = "它和 ~/.claude 共用技能目录，把那个也加进这套配置";
    let layout = a.call("local.status", json!({})).unwrap();
    let id = layout["unavailable"][0]["target"].clone();
    let (code, details) = a.refusal("local.plan", json!({ "target": id }));
    assert_eq!(code, "blocked");
    assert!(details.contains(why), "{details}");
    let preview = a.call("local.takeover_preview", json!({})).unwrap();
    assert_eq!(preview["ready"], false);
    assert!(preview["blockers"].to_string().contains(why), "{preview:#}");
    assert_eq!(a.all(), before);

    a.import_found(a.batch(&FOUR));
    a.take();
    // It came in for the second root only, so only that one has it from the library.
    let readers = a.readers(".claude/skills/guide");
    assert!(matches!(&readers[..], [one] if one.contains("personal")));
    // So does taking the other one out of the layout again.
    let status = a.call("local.status", json!({})).unwrap();
    let rows = status["targets"].as_array().unwrap().iter();
    let mut roots = rows.filter(|t| t["agent"] == "claude-code" && t["target"] != id);
    let other = roots.next().unwrap()["target"].as_str().unwrap();
    let now = a.call("library.read", json!({"kind":"layout","id":"default"}));
    let params = json!({"kind":"layout","id":"default","expected":now.unwrap()["version"],
        "content":a.layout_without(other)});
    let (code, details) = a.refusal("library.write", params);
    assert_eq!(code, "blocked");
    assert!(
        details.contains(why) && details.contains("先移除这个"),
        "{details}"
    );
}

/// What one source may not have read keeps only that source out, by name and with the reason.
#[test]
fn a_source_that_is_refused_does_not_stop_the_others() {
    let a = Device::with_shared_skills();
    fs::remove_file(a.at(LINK)).unwrap();
    symlink(a.at("hub"), a.at(LINK)).unwrap();
    // The settings of a third root lie elsewhere: no skills, and no less refused.
    fs::create_dir(a.at(".claude-trial")).unwrap();
    fs::write(a.at("hub/claude.json"), "{}").unwrap();
    fs::write(a.at(".claude-trial/CLAUDE.md"), "Trial.\\n").unwrap();
    symlink(a.at("hub/claude.json"), a.at(".claude-trial/.claude.json")).unwrap();
    let before = a.all();
    let scan = a.call("local.scan", json!({})).unwrap();
    let refused: Vec<_> = (scan["instances"].as_array().unwrap().iter())
        .filter(|i| !i["refused"].is_null())
        .map(|i| (i["home"].clone(), i["refused"]["path"].clone()))
        .collect();
    let path = json!("~/.claude-personal/skills");
    assert_eq!(refused, [(json!(a.at(".claude-personal")), path.clone())]);

    let mut all = FOUR.to_vec();
    all.push(("claude-code", "~/.claude-trial", "common"));
    let found = a.import_found(a.batch(&all));
    let out = found["refused"].as_array().unwrap();
    assert_eq!(out.len(), 2, "{found:#}");
    assert_eq!(
        (&out[0]["root"], &out[0]["path"]),
        (&json!("~/.claude-personal"), &path)
    );
    assert_eq!(out[1]["path"], "~/.claude-trial/.claude.json");
    assert!(out
        .iter()
        .all(|r| !r["reason"].as_str().unwrap().is_empty()));
    assert_eq!(found["sources"].as_array().unwrap().len(), 3);
    a.take();
    assert!(a.at(".claude/skills/guide/SKILL.md").exists());
    assert_eq!(tree(&a.at(".claude-trial")).len(), 2);
    for (path, node) in before.iter().filter(|(p, _)| p.starts_with(a.at("hub"))) {
        assert_eq!(a.all().get(path), Some(node));
    }

    // With nothing left there is nothing to preview, and the reason is the answer.
    let (code, details) = a.refusal("import.batch_preview", a.batch(&FOUR[1..2]));
    assert_eq!(code, "out_of_scope");
    assert!(details.contains("~/.claude-personal/skills"), "{details}");
}

/// The two roots stop sharing one directory. The second landing leaves, comes back and is
/// applied where its skills are now, also after everything was given back.
fn no_longer_shared(change: impl FnOnce(&Device)) {
    let (a, batch, [first, second]) = both_taken();
    a.add_skill("crane", CRANE, "personal");
    a.accept_all();
    let away = a.at("elsewhere");
    guide(&away.join("guide"));
    let elsewhere = tree(&away);
    fs::remove_file(a.at(LINK)).unwrap();
    change(&a);
    let of = |dir: &str, id: &str| a.readers(&format!("{dir}/{id}"));
    assert_eq!(a.paused(), [json!(second)]);
    a.round();

    // What was there for the second one only goes, also in the directory it does not lead to
    // any more. What the first one uses stays its own.
    a.out_and_in(&second, || {
        assert!(!a.at(DIR).join("crane").exists());
        assert_eq!(of(DIR, "crane"), [""; 0]);
        assert_eq!(of(DIR, "guide"), [first.clone()]);
        assert_eq!(a.readers(".claude-personal/CLAUDE.md"), [""; 0]);
        let status = a.call("local.status", json!({})).unwrap();
        assert_eq!(status["left"], json!([]), "{status:#}");
        assert_eq!(a.paused(), [Value::Null; 0]);
    });
    if a.at(LINK).is_symlink() {
        // It is in the layout again, and says why it cannot be written.
        assert_eq!(a.paused(), [json!(second)]);
        let (code, details) = a.refusal("local.apply", json!({ "target": second }));
        assert_eq!(code, "out_of_scope");
        assert!(details.contains("它是一个链接"), "{details}");
        fs::remove_file(a.at(LINK)).unwrap();
    }
    a.applied(&second);
    for id in ["guide", "crane"] {
        assert!(a.at(LINK).join(id).join("SKILL.md").exists(), "{id}");
        assert_eq!(of(LINK, id), [second.clone()]);
    }
    assert_eq!(of(DIR, "guide"), [first.clone()]);
    assert!(!a.at(DIR).join("crane").exists());

    a.give_back(&batch);
    for (dir, id) in [(DIR, "guide"), (LINK, "guide"), (LINK, "crane")] {
        assert_eq!(of(dir, id), [""; 0], "{dir}/{id}");
    }
    assert!(!a.at(LINK).join("guide").exists());
    assert_eq!(a.paused(), [Value::Null; 0]);
    a.out_and_in(&second, || ());
    a.applied(&second);
    assert_eq!(of(LINK, "guide"), [second.clone()]);
    assert_eq!(tree(&away), elsewhere);
}

#[test]
fn a_link_that_became_a_directory_lets_its_landing_leave_and_come_back() {
    no_longer_shared(|a| fs::create_dir(a.at(LINK)).unwrap());
}

#[test]
fn a_link_that_leads_elsewhere_lets_its_landing_leave_and_come_back() {
    no_longer_shared(|a| symlink(a.at("elsewhere"), a.at(LINK)).unwrap());
}

#[test]
fn a_link_that_is_gone_lets_its_landing_leave_and_come_back() {
    no_longer_shared(|_| ());
}

/// Two roots with a directory each, everything imported and taken over. Then the directory of
/// the second is put aside as `own-skills` and a link to that of the first takes its place.
fn becomes_shared() -> (Device, Value, [String; 2]) {
    let a = Device::with_shared_skills();
    fs::remove_file(a.at(".claude/skills/press")).unwrap();
    fs::remove_file(a.at(LINK)).unwrap();
    guide(&a.at(LINK).join("guide"));
    let (batch, ids) = a.taken();
    fs::rename(a.at(LINK), a.at("own-skills")).unwrap();
    symlink(a.at(DIR), a.at(LINK)).unwrap();
    (a, batch, ids)
}

/// Two roots start to share one directory. The second landing leaves, comes back and is applied
/// as a reader of it; what it had stays on record until it can be seen again.
#[test]
fn a_directory_that_became_a_link_lets_its_landing_leave_and_come_back() {
    let (a, batch, [first, second]) = becomes_shared();
    let own = tree(&a.at("own-skills"));
    let of = |dir: &str| a.readers(&format!("{dir}/guide"));
    let read = |dir: &str| fs::read_to_string(a.at(dir).join("guide/SKILL.md")).unwrap();
    assert_eq!(a.paused(), [json!(second)]);
    a.round();
    let left = || a.call("local.status", json!({})).unwrap()["left"].clone();

    a.out_and_in(&second, || {
        assert_eq!(of(LINK), [second.clone()]);
        assert_eq!(of(DIR), [first.clone()]);
        let row = left()[0].clone();
        assert_eq!(row["target"], json!(second), "{row:#}");
        assert_eq!(row["removable"], false);
        assert_eq!(row["regions"][0]["status"], "blocked");
        assert_eq!(row["regions"][0]["actions"], json!(["unmanage"]));
        assert_eq!(a.paused(), [Value::Null; 0]);
    });
    a.applied(&second);
    assert_eq!(of(DIR), [first.clone(), second.clone()]);
    a.write(
        "skill",
        "guide",
        json!({"content": GUIDE.replace("grain", "crease")}),
    );
    a.accept_all();
    assert!(read(LINK).contains("crease"));
    assert_eq!(tree(&a.at("own-skills")), own);

    // Its directory is back: what it left there is seen again, can go, and is its own again
    // when it comes back instead.
    fs::remove_file(a.at(LINK)).unwrap();
    fs::rename(a.at("own-skills"), a.at(LINK)).unwrap();
    assert_eq!(a.paused(), [json!(second)]);
    a.out_and_in(&second, || {
        assert_eq!(left()[0]["removable"], true, "{:#}", left());
        let plan = a.call("local.plan", json!({ "target": second })).unwrap();
        assert!(plan["files"]
            .to_string()
            .contains(".claude-personal/skills/guide"));
        assert_eq!(of(DIR), [first.clone()]);
    });
    a.applied(&second);
    assert_eq!((of(LINK), of(DIR)), (vec![second], vec![first]));
    assert_eq!(left(), json!([]));
    assert!(read(LINK).contains("crease") && read(DIR).contains("crease"));

    a.give_back(&batch);
    for dir in [DIR, LINK] {
        assert!(!a.at(dir).join("guide").is_symlink());
        assert!(read(dir).contains("grain"));
    }
}

/// The same change, and everything is given back at once: what is behind the link cannot be, so
/// the person keeps it as it is, and all the rest returns.
#[test]
fn giving_everything_back_leaves_what_is_behind_a_new_link() {
    let (a, batch, [first, second]) = becomes_shared();
    let own = tree(&a.at("own-skills"));
    let preview = a
        .call("local.takeover_revert_preview", json!({ "batch": batch }))
        .unwrap();
    let kept = json!([a.at(LINK).join("guide")]);
    assert_eq!(preview["external_conflicts"], kept, "{preview:#}");
    let done = a.call(
        "local.takeover_revert",
        json!({ "batch": batch, "keep": kept }),
    );
    done.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    let back = a.at(DIR).join("guide");
    assert!(!back.is_symlink() && back.join("scripts/run.sh").exists());
    assert_eq!(a.readers(&format!("{DIR}/guide")), [""; 0]);
    assert_eq!(fs::read_link(a.at(LINK)).unwrap(), a.at(DIR));
    assert_eq!(tree(&a.at("own-skills")), own);
    assert_eq!(a.paused(), [Value::Null; 0]);
    a.round();

    // What is still on record behind the link stops nobody from starting again, and can be let go
    // of.
    fs::remove_dir_all(&back).unwrap();
    for id in [&first, &second] {
        a.applied(id);
    }
    assert_eq!(a.readers(&format!("{DIR}/guide")), [first, second.clone()]);
    let left = || a.call("local.status", json!({})).unwrap()["left"].clone();
    assert_eq!(left()[0]["regions"][0]["actions"], json!(["unmanage"]));
    let behind = json!({"target":second,"path":a.at(LINK).join("guide"),"action":"unmanage"});
    let preview = a.call("local.reclaim_preview", behind.clone());
    preview.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    let done = a.call("local.reclaim", behind);
    done.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(left(), json!([]));
    assert_eq!(tree(&a.at("own-skills")), own);
}

/// Everything was given back and both roots were applied again since: that is how this machine
/// approved them, so a skills directory that changes then pauses its landing all the same, and
/// nothing is written before anybody is asked.
fn applied_again(shared: bool, change: impl FnOnce(&Device)) {
    let a = Device::with_shared_skills();
    fs::remove_file(a.at(".claude/skills/press")).unwrap();
    if !shared {
        fs::remove_file(a.at(LINK)).unwrap();
        guide(&a.at(LINK).join("guide"));
    }
    let (batch, [first, second]) = a.taken();
    a.give_back(&batch);
    for dir in [DIR, LINK] {
        let guide = a.at(dir).join("guide");
        if guide.exists() {
            fs::remove_dir_all(guide).unwrap();
        }
    }
    a.applied(&first);
    a.applied(&second);
    let readers = || [DIR, LINK].map(|dir| a.readers(&format!("{dir}/guide")));
    let mut read = readers();

    change(&a);
    let there = tree(&a.at(".claude-personal"));
    if shared {
        // The second one does not get there any more.
        assert_eq!(read, [vec![first.clone(), second.clone()], vec![]]);
        read[0].pop();
    }
    for text in ["grain", "crease"] {
        let content = GUIDE.replace("grain", text);
        a.write("skill", "guide", json!({ "content": content }));
        let alone = Caller::background(Policy::FULL);
        let round = a.svc.call(&alone, "sync.run", json!({})).unwrap();
        assert!(round["apply"]["error"].is_null(), "{round:#}");
        assert_eq!(tree(&a.at(".claude-personal")), there);
        assert_eq!(readers(), read);
        assert_eq!(a.paused(), [json!(second)]);
    }
}

#[test]
fn applied_again_it_does_not_follow_a_link_that_became_a_directory() {
    applied_again(true, |a| {
        fs::remove_file(a.at(LINK)).unwrap();
        fs::create_dir(a.at(LINK)).unwrap();
    });
}

#[test]
fn applied_again_it_does_not_follow_a_directory_that_became_a_link() {
    applied_again(false, |a| {
        fs::rename(a.at(LINK), a.at("own-skills")).unwrap();
        symlink(a.at(DIR), a.at(LINK)).unwrap();
    });
}
