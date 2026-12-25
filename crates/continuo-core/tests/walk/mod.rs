//! Random sequences of everything that moves a landing between the states of
//! docs/m1-interfaces.md §12.38: Codex and one of its profiles, which share a file, and Hermes.
//! After each step no landing was written that the person did not have written, a round nobody
//! watches would get through, and whatever a refusal or a status says to do next leads out.
//!
//! The seeds are fixed. `CONTINUO_WALK=<seed>[,<seed>…]` walks others, `CONTINUO_WALK_STEPS`
//! longer ones; a failure prints the steps that led to it.
use super::*;
use rand::{rngs::StdRng, Rng, SeedableRng};
use std::collections::{BTreeMap, BTreeSet};

const LAYOUT: &str = "layouts/default.toml";
const LIGHT: &str = "layouts/light.toml";
const SET: &str = "sets/common.toml";
const ALL: [&str; 3] = ["codex", "codex/work", "hermes"];
const FOLD: &str = "---\nname: fold\ndescription: Fold\n---\n\nOnce.\n";
const CRANE: &str = "---\nname: crane\ndescription: Crane\n---\n\nOnce.\n";

/// Where Codex and Hermes have a skill of their own that the library may bring too.
const OWN: [&str; 2] = [".agents/skills/crane", "paper/hm/skills/crane"];
const MARK: &str = "The agent's own";

type Files = BTreeMap<PathBuf, Vec<u8>>;

struct Walk {
    house: House,
    rng: StdRng,
    seed: u64,
    steps: Vec<String>,
    /// Which landings the person had written here and did not take back, by what they confirmed
    /// alone: what `local.status` says is compared with this.
    open: BTreeSet<String>,
    /// What each apply opened.
    opened: Vec<(Value, String)>,
    /// Every apply that left a receipt, whatever became of its landing.
    applied: Vec<Value>,
    batches: Vec<Value>,
    texts: usize,
    /// Whether the person agreed in this step to have something written.
    agreed: bool,
    /// What another device pushed and no round fetched yet.
    elsewhere: BTreeSet<String>,
}

impl Drop for Walk {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let steps = self.steps.join("\n  ");
            eprintln!("seed {} failed after:\n  {steps}", self.seed);
        }
    }
}

/// Whose file it is; a file two landings share is each one's.
fn readers(house: &House, path: &Path) -> &'static [&'static str] {
    let Ok(at) = path.strip_prefix(house.home.join("paper")) else {
        // The skills of Codex, whichever profile.
        return &["codex", "codex/work"];
    };
    match at.to_str().unwrap() {
        "cx/work.config.toml" => &["codex/work"],
        at if at.starts_with("cx/") => &["codex", "codex/work"],
        _ => &["hermes"],
    }
}

fn strings(v: &Value) -> Vec<String> {
    let rows = v.as_array().into_iter().flatten();
    rows.map(|v| v.as_str().unwrap().to_owned()).collect()
}

impl Walk {
    fn new(seed: u64) -> Self {
        let house = House::new();
        // Installed and not in the layout, it would keep every takeover from being ready.
        let claude = ".local/lib/node_modules/@anthropic-ai";
        fs::remove_dir_all(house.home.join(claude)).unwrap();
        house.put("paper/cx/AGENTS.md", "Codex rules.\n");
        house.put("paper/cx/work.config.toml", "model = \"paper-1\"\n");
        house.put("paper/cx/skills/fold/SKILL.md", FOLD);
        house.put("paper/hm/SOUL.md", "Soul.\n");
        let sources = json!([
            {"agent": "codex", "root": "~/paper/cx"},
            {"agent": "codex", "root": "~/paper/cx", "native_profile": "work"},
            {"agent": "hermes", "root": "~/paper/hm"},
        ]);
        let found = house.ok("import.batch_preview", json!({"sources": sources}));
        house.import(sources, house.suggested(&found));
        fs::remove_dir_all(house.home.join("paper/cx/skills")).unwrap();
        let mut walk = Self {
            house,
            rng: StdRng::seed_from_u64(seed),
            seed,
            steps: Vec::new(),
            open: BTreeSet::new(),
            opened: Vec::new(),
            applied: Vec::new(),
            batches: Vec::new(),
            texts: 0,
            agreed: false,
            elsewhere: BTreeSet::new(),
        };
        let layout = walk.house.at_main(LAYOUT).unwrap();
        walk.push_light(&layout);
        walk.round();
        let plan = walk.house.ok("local.takeover_preview", json!({}));
        assert_eq!(plan["ready"], true, "{plan:#}");
        walk
    }

    /// The other layout: the same without Hermes.
    fn push_light(&mut self, layout: &str) {
        let mut light: toml::Table = layout.parse().unwrap();
        let targets = light["targets"].as_array_mut().unwrap();
        targets.retain(|t| t["id"].as_str() != Some("hermes"));
        let light = toml_edit::ser::to_string(&light).unwrap();
        self.house.pushed_by_another(LIGHT, &light);
    }

    fn log(&mut self, step: impl Into<String>) {
        self.steps.push(step.into());
    }

    fn one<T: Clone>(&mut self, of: &[T]) -> Option<T> {
        (!of.is_empty()).then(|| of[self.rng.gen_range(0..of.len())].clone())
    }

    fn chance(&mut self, percent: u32) -> bool {
        self.rng.gen_ratio(percent, 100)
    }

    /// What the agents read, links followed.
    fn files(&self) -> Files {
        fn walk(at: &Path, name: &Path, out: &mut Files) {
            match fs::metadata(at) {
                Ok(meta) if meta.is_dir() => {
                    for entry in fs::read_dir(at).unwrap() {
                        let entry = entry.unwrap();
                        walk(&entry.path(), &name.join(entry.file_name()), out);
                    }
                }
                Ok(_) => drop(out.insert(name.to_owned(), fs::read(at).unwrap())),
                Err(e) => panic!("{}: {e}", at.display()),
            }
        }
        let mut out = Files::new();
        for root in ["paper", ".agents"].map(|at| self.house.home.join(at)) {
            if root.exists() {
                walk(&root, &root, &mut out);
            }
        }
        out
    }

    /// The service answers `method`, or refuses with one of `codes`.
    fn may(&mut self, method: &str, ask: Value, codes: &[&str]) -> Option<Value> {
        match self.house.call(method, ask) {
            Ok(done) => Some(done),
            Err(e) => {
                let details = e.details.clone().unwrap_or_default();
                self.log(format!("  refused: {e} {details}"));
                assert!(
                    codes.contains(&e.code.as_str()),
                    "{method}: {e} {details:#}"
                );
                None
            }
        }
    }

    /// A round nobody watches: it always gets through, whatever waits.
    fn round(&mut self) {
        let caller = Caller::background(Policy::FULL);
        let done = self.house.service.call(&caller, "sync.run", json!({}));
        let done = done.unwrap_or_else(|e| panic!("sync.run: {e} {:?}", e.details));
        assert_eq!(done["apply"]["error"], Value::Null, "{done:#}");
        assert_eq!(done["head"], done["apply"]["checkout"], "{done:#}");
        let status = self.house.ok("sync.status", json!({}));
        assert_eq!(status["failure"], Value::Null, "{status:#}");
        self.elsewhere.clear();
    }

    /// The next round, whatever this step left, gets through as well. Everything is put back
    /// afterwards, so that a walk still meets the states a round would have cleared. The
    /// directories stay the same ones: the approved remote is known by its own.
    fn next_round(&mut self) {
        let home = self.house.home.clone();
        let saved = home.with_extension("saved");
        let copy = |from: &Path, to: &Path| {
            let from = format!("{}/", from.display());
            let mut rsync = std::process::Command::new("rsync");
            let rsync = rsync.args(["-aI", "--delete", &from]).arg(to);
            assert!(rsync.status().unwrap().success());
        };
        copy(&home, &saved);
        self.log("  and a round");
        let elsewhere = self.elsewhere.clone();
        self.round();
        self.elsewhere = elsewhere;
        self.steps.pop();
        copy(&saved, &home);
    }

    fn rows(&self, list: &str) -> Vec<Value> {
        let held = self.house.ok("sync.held", json!({}));
        held[list].as_array().unwrap().clone()
    }

    /// Does what `beside` or `disagreeing` says to do next.
    fn follow(&mut self, rows: &Value) {
        for row in rows.as_array().unwrap() {
            let (why, items) = (row["why"].as_str().unwrap(), strings(&row["items"]));
            self.log(format!("  {why}: {} {items:?}", row["target"]));
            assert!(!items.is_empty(), "{row:#}");
            match why {
                "waiting" => items.iter().for_each(|item| self.accept(item)),
                "kept" => {
                    for item in &items {
                        self.house.ok("sync.unpin", json!({"item": item}));
                    }
                    self.round();
                    self.accept_listed(&items);
                }
                "behind" => {
                    self.round();
                    self.accept_listed(&items);
                }
                _ => panic!("{row:#}"),
            }
        }
    }

    fn accept(&mut self, item: &str) {
        self.log(format!("  accept {item}"));
        let ask = json!({"item": item, "decision": "accept"});
        self.agreed = true;
        self.house.ok("sync.decide", ask);
        self.left();
    }

    fn accept_all(&mut self) {
        for _ in 0..12 {
            let held = self.rows("held");
            let Some(first) = held.first() else {
                return;
            };
            self.accept(first["item"].as_str().unwrap());
        }
        panic!("something waits again and again");
    }

    fn accept_listed(&mut self, items: &[String]) {
        for item in items {
            let held = self.rows("held");
            if held.iter().any(|h| h["item"] == json!(item)) {
                self.accept(item);
            }
        }
    }

    /// The person applies `target`. A refusal says how to get there, and that works.
    fn apply(&mut self, target: &str) {
        self.agreed = true;
        for _ in 0..6 {
            let e = match self.house.call("local.apply", json!({"target": target})) {
                Ok(done) => {
                    if !done["receipt"].is_null() {
                        self.applied.push(done["receipt"].clone());
                    }
                    if self.open.insert(target.to_owned()) {
                        self.opened
                            .push((done["receipt"].clone(), target.to_owned()));
                    }
                    return;
                }
                Err(e) => e,
            };
            let details = e.details.clone().unwrap_or_default();
            self.log(format!("  refused: {e} {details}"));
            assert_eq!(e.code, "blocked", "{e} {details:#}");
            if details["beside"].is_array() {
                self.follow(&details["beside"]);
            } else if details["items"].is_array() {
                let kept = details["next"].as_str().unwrap().contains("continuo unpin");
                for item in strings(&details["items"]) {
                    if kept {
                        self.log(format!("  follow again {item}"));
                        self.house.ok("sync.unpin", json!({"item": item}));
                    }
                    self.accept_listed(&[item]);
                }
            } else {
                panic!("nothing said to do: {e} {details:#}");
            }
        }
        panic!("{target} is still refused after doing what was said");
    }

    /// Hermes left the layout and nothing of it is here any more: nobody has it written.
    fn left(&mut self) {
        if !self.targets().contains(&"hermes".to_owned()) && !self.managed() {
            self.open.remove("hermes");
        }
    }

    /// Something of Continuo's is in the file of Hermes.
    fn managed(&self) -> bool {
        let soul = self.house.read("paper/hm/SOUL.md");
        soul.contains("continuo:start")
    }

    /// The landings of the layout in use here.
    fn targets(&self) -> Vec<String> {
        let status = self.house.ok("local.status", json!({}));
        let rows = status["targets"].as_array().unwrap().iter();
        rows.map(|r| r["target"].as_str().unwrap().to_owned())
            .collect()
    }

    /// Everything of this machine is pushed, so another device can push without a conflict.
    fn pushed(&self) -> bool {
        self.house.ok("sync.status", json!({}))["unpushed"] == 0
    }

    fn push(&mut self, path: &str, change: impl Fn(&str) -> String) {
        if !self.pushed() {
            self.log("  (sync first)");
            self.round();
        }
        let was = self.house.at_main(path).unwrap_or_default();
        self.house.pushed_by_another(path, &change(&was));
        self.elsewhere.insert(path.to_owned());
    }

    fn text(&mut self) -> String {
        self.texts += 1;
        // An import of a file is never accepted by itself.
        let more = match self.chance(35) {
            true => format!("\nRead @~/elsewhere-{}.md first.\n", self.texts),
            false => String::new(),
        };
        format!("Text {}.\n{more}", self.texts)
    }

    /// Rolls back like nobody would and then like the person does. What no person confirmed
    /// starts and ends nothing.
    fn roll_back(&mut self, ask: Value) {
        self.log(format!("roll back {ask}"));
        let alone = Caller::background(Policy::FULL);
        let done = self
            .house
            .service
            .call(&alone, "local.rollback", ask.clone());
        let done = match done {
            Ok(done) => {
                let opened = self.opened.iter().any(|(r, _)| *r == done["reverted"]);
                assert!(!opened, "nobody was asked: {done}");
                done
            }
            Err(e) => {
                self.log(format!("  alone: {e}"));
                let codes = ["blocked", "not_found", "external_change"];
                match self.may("local.rollback", ask, &codes) {
                    Some(done) => done,
                    None => return,
                }
            }
        };
        self.log(format!("  {done}"));
        let opened = std::mem::take(&mut self.opened);
        let (back, rest) = opened
            .into_iter()
            .partition(|(r, _)| *r == done["reverted"]);
        self.opened = rest;
        for (_, target) in back {
            self.open.remove(&target);
        }
        self.left();
    }

    /// Gives the last batch back, and says whose it was.
    fn give_back(&mut self) -> Vec<String> {
        let Some(batch) = self.batches.pop() else {
            return Vec::new();
        };
        // An earlier one waits for its turn, and says which goes first.
        let earlier = self.batches.clone();
        if let Some(earlier) = self.one(&earlier) {
            let ask = json!({"batch": earlier});
            let e = self.house.call("local.takeover_revert_preview", ask);
            let e = e.unwrap_err();
            assert_eq!(e.code, "blocked", "{e}");
            assert_eq!(e.details.unwrap()["later"], batch);
        }
        self.log("give back");
        let ask = json!({"batch": batch});
        let Some(shown) = self.may("local.takeover_revert_preview", ask, &["blocked"]) else {
            return Vec::new();
        };
        self.log(format!("  {shown}"));
        let ask = json!({"batch": batch, "plan": shown["plan"]});
        self.house.ok("local.takeover_revert", ask);
        let back = strings(&shown["gives_back"]);
        self.open.retain(|t| !back.contains(t));
        back
    }

    /// One random step, and whose files it may write although they were closed.
    fn step(&mut self) -> Vec<String> {
        let target = self.one(&ALL).unwrap();
        match self.rng.gen_range(0..120) {
            0..=15 => {
                if !self.targets().contains(&target.to_owned()) {
                    return Vec::new();
                }
                self.log(format!("apply {target}"));
                self.apply(target);
                return vec![target.to_owned()];
            }
            16..=31 => {
                self.log("sync");
                self.round();
            }
            32..=43 => {
                let Some(row) = ({
                    let held = self.rows("held");
                    self.one(&held)
                }) else {
                    return Vec::new();
                };
                let item = row["item"].as_str().unwrap();
                let decision = self.one(&["accept", "accept", "revoke", "defer"]).unwrap();
                self.log(format!("{decision} {item}"));
                self.agreed |= decision == "accept";
                let ask = json!({"item": item, "decision": decision});
                self.house.ok("sync.decide", ask);
                self.left();
            }
            44..=47 => {
                let pins = self.rows("pins");
                if let Some(pin) = self.one(&pins) {
                    self.log(format!("follow again {}", pin["item"]));
                    self.house.ok("sync.unpin", json!({"item": pin["item"]}));
                }
            }
            48..=54 => {
                let records = self.rows("records");
                if let Some(record) = self.one(&records) {
                    let everywhere = self.chance(20);
                    self.log(format!("undo {} {everywhere}", record["changes"]));
                    let ask = json!({"record": record["id"], "revert_repository": everywhere});
                    let alone = Caller::background(Policy::FULL);
                    if let Err(e) = self
                        .house
                        .service
                        .call(&alone, "sync.undo_apply", ask.clone())
                    {
                        self.log(format!("  alone: {e}"));
                        let mut codes = vec!["blocked", "undo_conflict"];
                        if !record["undo"].is_null() {
                            codes.push("already_exists");
                        }
                        let done = self.may("sync.undo_apply", ask, &codes);
                        // Taking back that it left the layout has it written here again, which
                        // the person was told and confirmed.
                        if done.is_some() && !self.open.contains("hermes") && self.managed() {
                            self.open.insert("hermes".into());
                            return vec!["hermes".into()];
                        }
                    }
                }
            }
            55..=62 => {
                let receipts = self.house.ok("local.receipts", json!({}));
                let receipts = receipts["receipts"].as_array().unwrap().clone();
                let applied = self.applied.clone();
                let ask = match (self.one(&receipts), self.one(&applied)) {
                    (Some(receipt), _) if self.chance(60) => json!({"receipt": receipt["id"]}),
                    // Also what is not offered any more.
                    (_, Some(receipt)) if self.chance(50) => json!({"receipt": receipt}),
                    _ => json!({"target": target}),
                };
                self.roll_back(ask);
            }
            63..=67 => {
                let plan = self.house.ok("local.takeover_preview", json!({}));
                self.log(format!("take over {} {}", plan["ready"], plan["blockers"]));
                if plan["ready"] == true {
                    self.agreed = true;
                    let done = self
                        .house
                        .ok("local.takeover", json!({"plan": plan["plan"]}));
                    self.batches.push(done["batch_id"].clone());
                    let targets = self.targets();
                    self.open.extend(targets.clone());
                    return targets;
                }
            }
            68..=73 => return self.give_back(),
            100..=109 => {
                // A round wrote the text already, so the apply changes no file. Then the landing
                // is given back, and somebody rolls the apply back.
                if !self.targets().contains(&target.to_owned()) {
                    return Vec::new();
                }
                self.texts += 1;
                let text = format!("Text {}.\n", self.texts);
                let id = match target {
                    "hermes" => "hermes-soul",
                    _ => "codex-instructions",
                };
                self.log(format!("push {id} {text:?}, sync, apply {target}"));
                self.push(&format!("notes/{id}.md"), |_| text.clone());
                self.round();
                self.apply(target);
                let mut may = vec![target.to_owned()];
                if self.chance(75) {
                    may.extend(self.give_back());
                }
                if self.chance(30) {
                    self.log("  sync");
                    self.round();
                }
                let applied = self.applied.last().cloned();
                let ask = match applied {
                    Some(receipt) if self.chance(50) => json!({"receipt": receipt}),
                    _ => json!({"target": target}),
                };
                self.roll_back(ask);
                return may;
            }
            74..=77 => {
                let layout = self.one(&["default", "light"]).unwrap();
                self.log(format!("switch to {layout}"));
                let plan = self
                    .house
                    .ok("layout.preview_switch", json!({"layout": layout}));
                let ask = json!({"layout": layout, "plan": plan["digest"]});
                self.house.ok("layout.select", ask);
                self.left();
            }
            78..=89 => {
                let notes = ["codex-instructions", "hermes-soul", "extra"];
                let (id, text) = (self.one(&notes).unwrap(), self.text());
                let path = format!("notes/{id}.md");
                if self.chance(50) || self.house.at_main(&path).is_none() {
                    self.log(format!("push {id} {text:?}"));
                    self.push(&path, |_| text.clone());
                } else {
                    if self.elsewhere.contains(&path) {
                        // Two texts of one note stop at `sync.resolve`, which is another walk.
                        self.log("  (sync first)");
                        self.round();
                    }
                    self.log(format!("write {id} {text:?}"));
                    self.house.write_note(id, &text);
                }
            }
            90..=93 => {
                self.log("toggle extra");
                if self.house.at_main("notes/extra.md").is_none() {
                    self.push("notes/extra.md", |_| "Extra.\n".into());
                }
                self.push(SET, |set| match set.contains("\"extra\", ") {
                    true => set.replace("\"extra\", ", ""),
                    false => set.replacen("always = [", "always = [\"extra\", ", 1),
                });
            }
            110..=114 => {
                let at = self.one(&OWN).unwrap();
                let dir = self.house.home.join(at);
                let text = fs::read_to_string(dir.join("SKILL.md")).unwrap_or_default();
                if !text.is_empty() && !text.contains(MARK) {
                    // The library's by now: writing there would be an edit of it.
                    return Vec::new();
                }
                self.agreed = true;
                if dir.is_dir() && self.chance(50) {
                    self.log(format!("the agent deletes {at}"));
                    fs::remove_dir_all(dir).unwrap();
                } else {
                    self.log(format!("the agent writes {at}"));
                    let text = self.text();
                    let own = CRANE.replace("Once.", &format!("{MARK}. {text}"));
                    self.house.put(&format!("{at}/SKILL.md"), &own);
                }
                return ALL.map(str::to_owned).to_vec();
            }
            115.. => {
                self.log("toggle the skill the agents have one of");
                if self.house.at_main("skills/crane/SKILL.md").is_none() {
                    self.push("skills/crane/SKILL.md", |_| CRANE.into());
                }
                self.push(SET, |set| {
                    let mut set: toml::Table = set.parse().unwrap();
                    let skills = set["skills"].as_array_mut().unwrap();
                    match skills.iter().position(|s| s.as_str() == Some("crane")) {
                        Some(at) => drop(skills.remove(at)),
                        None => skills.push("crane".into()),
                    }
                    toml_edit::ser::to_string(&set).unwrap()
                });
            }
            _ => {
                self.texts += 1;
                let n = self.texts;
                self.log(format!("push the skill, {n}"));
                self.push("skills/fold/SKILL.md", |_| {
                    FOLD.replace("Once.", &format!("{n} times."))
                });
            }
        }
        Vec::new()
    }

    fn walk(&mut self, steps: usize) {
        for _ in 0..steps {
            let (before, was) = (self.files(), self.open.clone());
            let said = self.steps.len();
            self.agreed = false;
            let may = self.step();
            let after = self.files();
            for (path, text) in &before {
                let own = String::from_utf8_lossy(text).contains(MARK);
                assert!(
                    !own || self.agreed || after.get(path) == Some(text),
                    "{} is the agent's own",
                    path.display()
                );
            }
            for path in before.keys().chain(after.keys()) {
                let theirs = |t: &&str| was.contains(*t) || may.iter().any(|m| m == t);
                if before.get(path) != after.get(path) {
                    let who = readers(&self.house, path);
                    assert!(
                        who.iter().any(|t| theirs(&t)),
                        "{} was written",
                        path.display()
                    );
                }
            }
            let open: BTreeSet<String> = (self.house.standings().into_iter())
                .filter(|(_, why)| *why == "open")
                .map(|(t, _)| t)
                .collect();
            let here = self.targets();
            let expected = self.open.iter().filter(|t| here.contains(t)).cloned();
            assert_eq!(open, expected.collect::<BTreeSet<_>>());
            // A step that was a round, or did nothing, says nothing new.
            let did = &self.steps[said..];
            if !did.is_empty() && did != ["sync"] {
                self.next_round();
            }
        }
    }

    /// Whatever state it is in: doing what is said leads to one where nothing waits, and there
    /// every landing is written by one more apply and follows the library.
    fn settle(&mut self) {
        self.log("settle");
        for _ in 0..12 {
            self.round();
            let apart = self.house.ok("sync.status", json!({}))["disagreeing"].clone();
            if apart.as_array().is_some_and(|rows| !rows.is_empty()) {
                self.follow(&apart);
                continue;
            }
            for pin in self.rows("pins") {
                self.log(format!("  follow again {}", pin["item"]));
                self.house.ok("sync.unpin", json!({"item": pin["item"]}));
            }
            self.round();
            self.accept_all();
            if self.rows("pins").is_empty() {
                break;
            }
        }
        self.accept_all();
        assert_eq!((self.rows("held"), self.rows("pins")), (vec![], vec![]));
        for target in self.targets() {
            self.log(format!("  apply {target}"));
            self.apply(&target);
        }
        for (id, path) in [
            ("codex-instructions", "paper/cx/AGENTS.md"),
            ("hermes-soul", "paper/hm/SOUL.md"),
        ] {
            if path.contains("hm") && !self.targets().contains(&"hermes".to_owned()) {
                continue;
            }
            self.texts += 1;
            let text = format!("Last text {}.", self.texts);
            self.log(format!("  write {id} {text}"));
            self.house.write_note(id, &format!("{text}\n"));
            // Taking an import of a file out again waits like putting it in.
            self.accept_all();
            assert_eq!(
                self.house.times(path, &text),
                1,
                "{}",
                self.house.read(path)
            );
        }
        self.round();
    }
}

fn walks(seed: u64) {
    let list = |name| std::env::var(name).ok();
    // The seeds that were asked for, shared out among the tests.
    let seeds: Vec<u64> = match list("CONTINUO_WALK") {
        Some(seeds) => {
            let asked = seeds.split(',').map(|s| s.parse().unwrap());
            let mine = asked.enumerate().filter(|(i, _)| *i as u64 % 4 == seed - 1);
            mine.map(|(_, seed)| seed).collect()
        }
        None => vec![seed],
    };
    let steps = list("CONTINUO_WALK_STEPS").map_or(24, |n| n.parse().unwrap());
    for seed in seeds {
        let start = std::time::Instant::now();
        let mut walk = Walk::new(seed);
        walk.walk(steps);
        walk.settle();
        walk.walk(steps / 3);
        walk.settle();
        println!(
            "seed {seed}: {:?}\n  {}",
            start.elapsed(),
            walk.steps.join("\n  ")
        );
    }
}

/// Whatever the person does, nothing is written unasked and a way out is said.
mod nothing_is_written_unasked_and_a_way_out_is_said {
    #[test]
    fn walk_1() {
        super::walks(1);
    }

    #[test]
    fn walk_2() {
        super::walks(2);
    }

    #[test]
    fn walk_3() {
        super::walks(3);
    }

    #[test]
    fn walk_4() {
        super::walks(4);
    }
}
