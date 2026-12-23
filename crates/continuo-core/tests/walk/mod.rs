//! Random sequences of everything that moves a landing between the states of
//! docs/m1-interfaces.md §12.34: Codex and one of its profiles, which share a file, and Hermes.
//! After each step no landing was written that the person did not have written, a round always
//! gets through, and whatever a refusal or a status says to do next leads out.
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
    batches: Vec<Value>,
    texts: usize,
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
    let at = path.strip_prefix(house.home.join("paper")).unwrap();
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
            batches: Vec::new(),
            texts: 0,
        };
        let layout = walk.house.at_main(LAYOUT).unwrap();
        walk.push_light(&layout);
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
        let root = self.house.home.join("paper");
        walk(&root, &root, &mut out);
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
        for _ in 0..6 {
            let e = match self.house.call("local.apply", json!({"target": target})) {
                Ok(done) => {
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
                for item in strings(&details["items"]) {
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
        if !self.targets().contains(&"hermes".to_owned())
            && !self
                .house
                .read("paper/hm/SOUL.md")
                .contains("continuo:start")
        {
            self.open.remove("hermes");
        }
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

    /// One random step, and whose files it may write although they were closed.
    fn step(&mut self) -> Vec<String> {
        let target = self.one(&ALL).unwrap();
        match self.rng.gen_range(0..100) {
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
                        self.may("sync.undo_apply", ask, &["blocked", "undo_conflict"]);
                    }
                }
            }
            55..=62 => {
                let receipts = self.house.ok("local.receipts", json!({}));
                let receipts = receipts["receipts"].as_array().unwrap().clone();
                let ask = match self.one(&receipts) {
                    Some(receipt) if self.chance(70) => json!({"receipt": receipt["id"]}),
                    _ => json!({"target": target}),
                };
                self.log(format!("roll back {ask}"));
                let codes = ["blocked", "not_found"];
                if let Some(done) = self.may("local.rollback", ask, &codes) {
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
            }
            63..=67 => {
                let plan = self.house.ok("local.takeover_preview", json!({}));
                self.log(format!("take over {} {}", plan["ready"], plan["blockers"]));
                if plan["ready"] == true {
                    let done = self
                        .house
                        .ok("local.takeover", json!({"plan": plan["plan"]}));
                    self.batches.push(done["batch_id"].clone());
                    let targets = self.targets();
                    self.open.extend(targets.clone());
                    return targets;
                }
            }
            68..=73 => {
                if let Some(batch) = self.batches.pop() {
                    self.log("give back");
                    let ask = json!({"batch": batch});
                    let Some(shown) =
                        self.may("local.takeover_revert_preview", ask, &["not_found"])
                    else {
                        return Vec::new();
                    };
                    self.log(format!("  {shown}"));
                    let ask = json!({"batch": batch, "plan": shown["plan"]});
                    self.house.ok("local.takeover_revert", ask);
                    let back = strings(&shown["gives_back"]);
                    self.open.retain(|t| !back.contains(t));
                    return back;
                }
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
            let may = self.step();
            let after = self.files();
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

#[test]
fn whatever_the_person_does_nothing_is_written_unasked_and_a_way_out_is_said() {
    let list = |name| std::env::var(name).ok();
    let seeds: Vec<u64> = match list("CONTINUO_WALK") {
        Some(seeds) => seeds.split(',').map(|s| s.parse().unwrap()).collect(),
        None => (1..=4).collect(),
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
