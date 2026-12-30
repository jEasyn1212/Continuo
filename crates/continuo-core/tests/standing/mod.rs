//! Only the person has a landing written that nobody started here or that they gave back. Every
//! operation that writes is tried against one of each; a new one has to be added to `tries`.
use super::*;
use continuo_core::v2::{
    contract::{catalog::catalog, plan::Fragment, Changeset, FileChange, NodeState, TxLock},
    effective::Ledger,
    writer::Writer,
};

/// What the person confirms for the landing itself.
const BY_HAND: [&str; 3] = ["local.apply", "local.takeover", "local.takeover_revert"];
const STATE: &str = ".config/continuo/state/takeover/state.json";

type Files = std::collections::BTreeMap<PathBuf, Vec<u8>>;

fn alone() -> [Caller; 3] {
    [
        Caller::mcp(Policy::FULL),
        Caller::background(Policy::FULL),
        Caller::cli_batch(Policy::FULL),
    ]
}

impl House {
    fn texts() -> Self {
        let house = Self::new();
        house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
        house.put("paper/cx/AGENTS.md", "Codex rules.\n");
        house.put("paper/hm/SOUL.md", "Soul.\n");
        house.import_all();
        house
    }

    fn reverted(&self) {
        let batch = self.take_over();
        let shown = self.ok("local.takeover_revert_preview", json!({"batch": batch}));
        self.ok(
            "local.takeover_revert",
            json!({"batch": batch, "plan": shown["plan"]}),
        );
    }

    /// `hermes` is applied, one text leaves it and comes back, and the apply is rolled back. The
    /// record of the removal fits what the ledger says again.
    fn rolled_back(&self) -> Value {
        self.ok("local.apply", json!({"target": "hermes"}));
        let receipts = self.ok("local.receipts", json!({"target": "hermes"}));
        let first = receipts["receipts"][0]["id"].clone();
        let set = self.at_main("sets/common.toml").unwrap();
        let without = set.replace("hermes-soul = [\"hermes\"]", "hermes-soul = [\"codex\"]");
        assert_ne!(set, without);
        self.pushed_by_another("sets/common.toml", &without);
        self.accept_all();
        assert_eq!(self.times("paper/hm/SOUL.md", "Soul."), 1);
        self.pushed_by_another("sets/common.toml", &set);
        self.accept_all();
        self.ok("local.rollback", json!({"receipt": first}));
        assert_eq!(self.read("paper/hm/SOUL.md"), "Soul.\n");
        self.ok("sync.held", json!({}))["records"].clone()
    }

    fn accept_all(&self) {
        self.ok("sync.run", json!({}));
        let held = self.ok("sync.held", json!({}));
        for h in held["held"].as_array().unwrap() {
            let accept = json!({"item": h["item"], "decision": "accept"});
            self.ok("sync.decide", accept);
        }
    }

    /// (landing, why it is left alone) as `local.status` says it.
    pub(super) fn standings(&self) -> Vec<(String, &'static str)> {
        let status = self.ok("local.status", json!({}));
        let rows = status["targets"].as_array().unwrap().iter();
        let mut out: Vec<_> = rows
            .map(|row| {
                let why = match (!row["given_back"].is_null(), row["not_started"] == true) {
                    (true, _) => "given back",
                    (_, true) => "not started",
                    _ => "open",
                };
                (row["target"].as_str().unwrap().to_owned(), why)
            })
            .collect();
        out.sort();
        out
    }

    fn version(&self, id: &str) -> Value {
        self.ok("library.read", json!({"kind": "note", "id": id}))["version"].clone()
    }

    /// Requests that would reach the closed landings if `method` wrote them. `None`: nobody said
    /// yet how a new operation is tried here.
    fn tries(&self, method: &str, records: &Value) -> Option<Vec<Value>> {
        let note = |id: &str| json!({"kind": "note", "id": id});
        let with = |mut v: Value, k: &str, to: Value| {
            v[k] = to;
            v
        };
        let (cc, hm) = ("claude-code-instructions", "hermes-soul");
        Some(match method {
            "sync.run" => vec![json!({})],
            // Nothing was interrupted; `v2_service` has one that was.
            "local.recover" => vec![json!({})],
            "sync.undo_apply" | "sync.decide" | "sync.unpin" => {
                let mut out: Vec<Value> = Vec::new();
                for r in records.as_array().unwrap() {
                    match method {
                        "sync.undo_apply" => {
                            out.push(json!({"record": r["id"]}));
                            out.push(json!({"record": r["id"], "revert_repository": true}));
                        }
                        "sync.unpin" => out.push(json!({"item": "hermes:always:hermes-soul"})),
                        _ => out.push(
                            json!({"item": "hermes:always:hermes-soul", "decision": "accept"}),
                        ),
                    }
                }
                out
            }
            "library.write" => [cc, hm]
                .into_iter()
                .map(|id| {
                    let to = with(note(id), "content", json!(format!("Written for {id}.\n")));
                    with(to, "expected", self.version(id))
                })
                .collect(),
            "library.rename_id" => vec![with(note(cc), "new_id", json!("desk-rules"))],
            "library.delete" => vec![with(note("spare"), "expected", self.version("spare"))],
            "library.encrypt" => vec![note(hm)],
            "local.rollback" => {
                let mut out = vec![
                    json!({}),
                    json!({"target": "hermes"}),
                    json!({"target": "claude-code"}),
                ];
                let env = ServiceEnv::new(self.home.clone(), LegacyDirs::new(&self.home, None));
                let receipts = Writer::new(env.unwrap().paths()).receipts().unwrap();
                out.extend(receipts.iter().map(|r| json!({"receipt": r.id})));
                out
            }
            "local.reclaim" => ["reclaim", "restore", "unmanage"]
                .into_iter()
                .flat_map(|action| {
                    [("claude-code", "paper/cc/CLAUDE.md"), ("hermes", "paper/hm/SOUL.md")].map(
                        |(target, path)| {
                            json!({"target": target, "path": self.home.join(path), "action": action})
                        },
                    )
                })
                .collect(),
            "layout.select" => {
                let plan = self.ok("layout.preview_switch", json!({"layout": "default"}));
                vec![json!({"layout": "default", "plan": plan["digest"]})]
            }
            "layout.set_vars" | "layout.save_from_local" => vec![json!({})],
            "import.commit" | "import.batch_commit" => {
                let one = json!([{"agent": "hermes", "root": "~/paper/hm"}]);
                let found = self.ok("import.batch_preview", json!({"sources": one}));
                let mut choices = self.suggested(&found);
                let skill = |_: &String, choice: &mut Value| choice["id"] == "fold";
                choices.as_object_mut().unwrap().retain(skill);
                let mut ask = json!({"sources": one, "choices": choices});
                let shown = self.ok("import.batch_preview", ask.clone());
                ask["preview"] = shown["digest"].clone();
                vec![ask]
            }
            // `v2_sealed` releases to a landing nobody started, with a device and a secret.
            // What was released is taken back where this machine wrote it, never here.
            "secret.grant" | "secret.revoke" => {
                vec![json!({"id": "paper-key", "target": "hermes"})]
            }
            // `grant_shared::again` has releases that ended.
            "secret.grant_again" => {
                let items = json!([{"target": "hermes", "entry": "paper"}]);
                vec![json!({}), json!({ "items": items })]
            }
            // These never have an agent's file in their plan; the writer would refuse it.
            "repo.init" | "repo.join" | "repo.remote" | "vendor.add" | "vendor.update" | "sync.repair"
            | "sync.rebuild" | "sync.remove_path_backup" | "sync.acknowledge" | "sync.resolve"
            | "secret.set" | "secret.forget" | "secret.publish" | "device.setup"
            | "device.request" | "device.approve" | "device.confirm_recipient"
            | "device.revoke" | "recovery.create" | "merge_driver.register" | "adapter.install"
            | "adapter.trust" | "migrate07.commit" => vec![json!({})],
            _ => return None,
        })
    }

    /// Every operation that writes but `by_hand`, by everybody who may call it: `closed` stays as
    /// `before`. Returns those that got through.
    fn by_everybody(
        &self,
        by_hand: &[&str],
        records: &Value,
        closed: &dyn Fn() -> Files,
        before: &Files,
    ) -> Vec<&'static str> {
        let mut done = Vec::new();
        let mut ops: Vec<_> = (catalog().iter())
            .filter(|op| op.access.write && !by_hand.contains(&op.method))
            .collect();
        // What meets the pushed texts first; an encryption that cannot publish stops sync.
        let first = ["sync.run", "import.batch_commit", "layout.select"];
        ops.sort_by_key(|op| {
            let at = first.iter().position(|m| *m == op.method);
            (at.unwrap_or(first.len()), op.method == "library.encrypt")
        });
        for op in ops {
            let tries = self.tries(op.method, records).unwrap_or_else(|| {
                panic!("{} writes: say in `tries` how it is tried here", op.method)
            });
            for params in tries {
                let person = Caller::cli_interactive(Policy::FULL, Box::<Approve>::default());
                for caller in alone().iter().chain([&person]) {
                    match self.service.call(caller, op.method, params.clone()) {
                        Ok(_) => done.push(op.method),
                        Err(e) => println!("{} {params}: {e}", op.method),
                    }
                    assert_eq!(&closed(), before, "{} {params}", op.method);
                }
            }
        }
        done
    }
}

/// A removal the person accepted, undone after they rolled the landing back: it used to be
/// written again without anybody being asked, and to follow the library from then on.
#[test]
fn undoing_a_removal_does_not_start_a_landing() {
    let house = House::texts();
    let records = house.rolled_back();
    let before = everything(&house);
    for record in records.as_array().unwrap() {
        let undo = json!({"record": record["id"]});
        for caller in alone() {
            let e = house.service.call(&caller, "sync.undo_apply", undo.clone());
            assert_eq!(e.unwrap_err().code, "blocked");
        }
        let e = house.call("sync.undo_apply", undo).unwrap_err();
        assert_eq!(e.details.unwrap()["target"], "hermes");
    }
    house.pushed_by_another("notes/hermes-soul.md", "Pushed soul.\n");
    house.follows();
    assert_eq!(everything(&house), before);
    let not = |t: &str| (t.to_owned(), "not started");
    let all = ["claude-code", "codex", "hermes"].map(not);
    assert_eq!(house.standings(), all);
}

/// Every operation that writes, by everybody who may call it.
#[test]
fn no_operation_but_an_apply_or_a_takeover_writes_a_closed_landing() {
    let house = House::texts();
    house.put("paper/cc/CLAUDE.md", "Desk rules.\n\nSpare.\n");
    house.put(
        "paper/hm/skills/fold/SKILL.md",
        "---\nname: fold\ndescription: Fold\n---\n\nOnce.\n",
    );
    house.reverted();
    house.ok("local.apply", json!({"target": "codex"}));
    let records = house.rolled_back();
    // One of each: this one was given back too, and nobody applied it before.
    assert_eq!(house.hermes(), "given back");
    house.forged(|ledger| {
        let batch = ledger["resumed"]["codex"].clone();
        ledger["resumed"]["hermes"] = batch;
    });
    house.ok(
        "library.write",
        json!({"kind": "note", "id": "spare", "content": "Spare.\n"}),
    );
    let standings = [
        ("claude-code".to_owned(), "given back"),
        ("codex".to_owned(), "open"),
        ("hermes".to_owned(), "not started"),
    ];
    assert_eq!(house.standings(), standings);
    let closed = || {
        let mut files = everything(&house);
        files.retain(|p, _| !p.starts_with(house.home.join("paper/cx")));
        files
    };
    let before = closed();
    for (path, text) in [
        ("notes/claude-code-instructions.md", "Pushed desk rules.\n"),
        ("notes/codex-instructions.md", "Pushed codex rules.\n"),
        ("notes/hermes-soul.md", "Pushed soul.\n"),
    ] {
        house.pushed_by_another(path, text);
    }

    let done = house.by_everybody(&BY_HAND, &records, &closed, &before);
    for method in [
        "sync.run",
        "library.write",
        "library.rename_id",
        "library.delete",
        "layout.select",
        "import.batch_commit",
        "local.rollback",
    ] {
        assert!(
            done.contains(&method),
            "{method} never got through: {done:?}"
        );
    }
    for target in ["claude-code", "hermes"] {
        for caller in alone() {
            // By now a change may wait for a decision first; either way nothing is written.
            let e = house
                .service
                .call(&caller, "local.apply", json!({"target": target}))
                .unwrap_err();
            let refused = ["needs_local_confirmation", "blocked"].contains(&e.code.as_str());
            assert!(refused, "{e}");
        }
    }
    // A write that ends in the library leaves the checkout to the next round.
    house.ok("sync.run", json!({}));
    assert_eq!(closed(), before);
    let now = house.standings();
    assert_eq!((&now[0], &now[2]), (&standings[0], &standings[2]));
}

/// The same while an earlier tool writes in one of them again.
#[test]
fn nor_one_an_earlier_tool_writes_in() {
    let house = House::texts();
    house.put(
        "paper/hm/skills/fold/SKILL.md",
        "---\nname: fold\ndescription: Fold\n---\n\nOnce.\n",
    );
    house.take_over();
    house.pushed_by_another("notes/hermes-soul.md", "Earlier soul.\n");
    house.follows();
    let records = house.ok("sync.held", json!({}))["records"].clone();
    assert!(records.to_string().contains("hermes"), "{records:#}");
    house.ok(
        "library.write",
        json!({"kind": "note", "id": "spare", "content": "Spare.\n"}),
    );
    let block = "\n<!-- my-hub:identity:start -->\nBe brief.\n<!-- my-hub:identity:end -->\n";
    house.put(SOUL, &(house.read(SOUL) + block));
    let closed = || {
        let mut files = everything(&house);
        files.retain(|p, _| p.starts_with(house.home.join("paper/hm")));
        files
    };
    let before = closed();
    house.pushed_by_another("notes/hermes-soul.md", "Pushed soul.\n");
    house.pushed_by_another("notes/codex-instructions.md", "Pushed codex rules.\n");
    house.ok("sync.run", json!({}));
    assert_eq!(house.times("paper/cx/AGENTS.md", "Pushed codex rules."), 1);
    assert_eq!(closed(), before);
    // Putting right what the tool wrote is the person's too: `written_back` has it.
    let by_hand = [&BY_HAND[..], &["local.reclaim"]].concat();
    let done = house.by_everybody(&by_hand, &records, &closed, &before);
    for method in [
        "sync.run",
        "library.write",
        "library.delete",
        "layout.select",
    ] {
        assert!(
            done.contains(&method),
            "{method} never got through: {done:?}"
        );
    }
    // A write that ends in the library leaves the checkout to the next round.
    house.ok("sync.run", json!({}));
    assert_eq!(closed(), before);
    assert_eq!(house.paused(), json!(["hermes"]));
}

/// What an operation that never asked would run into.
#[test]
fn the_writer_itself_refuses_a_closed_landing() {
    let house = House::texts();
    house.ok("local.apply", json!({"target": "codex"}));
    let env = ServiceEnv::new(house.home.clone(), LegacyDirs::new(&house.home, None)).unwrap();
    let writer = Writer::new(env.paths());
    for (target, path, open) in [
        ("hermes", "paper/hm/SOUL.md", false),
        ("codex", "paper/cx/AGENTS.md", true),
    ] {
        let path = house.home.join(path);
        let bytes = fs::read(&path).unwrap();
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            fs::metadata(&path).unwrap().permissions().mode() & 0o7777
        };
        let set = Changeset {
            changes: vec![FileChange {
                path: path.clone(),
                before: Some(NodeState::file_mode(bytes.clone(), mode)),
                after: Some(NodeState::file_mode(
                    b"By a new operation.\n".to_vec(),
                    mode,
                )),
                fragments: vec![Fragment {
                    locator: Some("new".into()),
                    sha256: Some("0".repeat(64)),
                    readers: vec![target.into()],
                    sources: Vec::new(),
                    mode: None,
                }],
            }],
            reverts: None,
            links: Vec::new(),
        };
        let done = writer.apply(&env.lock().unwrap(), &set);
        assert_eq!(done.is_ok(), open, "{target}: {done:?}");
        assert_eq!(fs::read(&path).unwrap() != bytes, open);
    }
}

/// The record of what was given back is gone, or its whole directory: nobody knows any more
/// which files are the person's. Nothing is written until it is back or they take over again.
#[test]
fn a_lost_takeover_record_stops_every_write() {
    let house = House::texts();
    house.ok("local.apply", json!({"target": "hermes"}));
    house.reverted();
    let record = house.read(STATE);
    let dir = house.home.join(STATE).parent().unwrap().to_owned();
    let before = everything(&house);
    house.pushed_by_another("notes/hermes-soul.md", "Pushed soul.\n");
    for whole in [false, true] {
        match whole {
            false => fs::remove_file(house.home.join(STATE)).unwrap(),
            true => fs::remove_dir_all(&dir).unwrap(),
        }
        for caller in alone() {
            let round = house.service.call(&caller, "sync.run", json!({})).unwrap();
            assert_eq!(round["apply"]["takeover_lost"], true, "{round:#}");
            assert_eq!(round["head"], round["apply"]["checkout"]);
        }
        assert_eq!(everything(&house), before);
        let status = house.ok("local.status", json!({}));
        assert_eq!(status["takeover"]["lost"], true, "{status:#}");
        let e = house.call("local.apply", json!({"target": "hermes"}));
        assert_eq!(e.unwrap_err().code, "blocked");
        if !whole {
            house.put(STATE, &record);
            {
                use std::os::unix::fs::PermissionsExt;
                let private = fs::Permissions::from_mode(0o600);
                fs::set_permissions(house.home.join(STATE), private).unwrap();
            }
            house.follows();
            assert_eq!(everything(&house), before);
        }
    }
    house.take_over();
    house.follows();
    assert_eq!(house.times("paper/hm/SOUL.md", "Pushed soul."), 1);
    let status = house.ok("local.status", json!({}));
    assert_eq!(status["takeover"]["lost"], Value::Null, "{status:#}");
}

const SOUL: &str = "paper/hm/SOUL.md";

impl House {
    fn put_hermes(&self) -> Value {
        self.ok("local.apply", json!({"target": "hermes"}))["receipt"].clone()
    }

    fn hermes(&self) -> &'static str {
        let all = self.standings();
        all.iter().find(|(t, _)| t == "hermes").unwrap().1
    }

    /// Nothing waits, nothing is kept, and applying it again needs nothing else first.
    fn hermes_starts_afresh(&self) {
        assert_eq!(self.hermes(), "not started");
        let held = self.ok("sync.held", json!({}));
        assert_eq!((&held["held"], &held["pins"]), (&json!([]), &json!([])));
        self.put_hermes();
        self.write_note("hermes-soul", "Last soul.\n");
        assert_eq!(self.times(SOUL, "Last soul."), 1);
    }
}

/// Applying a landing that was given back ends that; rolling the apply back brings it back, in
/// one write with the files, also when a round came in between. Nobody does it alone.
#[test]
fn rolling_back_the_apply_that_ended_a_give_back_gives_it_back_again() {
    let house = House::texts();
    house.put_hermes();
    house.reverted();
    let was = house.read(SOUL);
    for between in [false, true] {
        assert_eq!(house.hermes(), "given back", "{between}");
        let receipt = house.put_hermes();
        assert_eq!(house.hermes(), "open", "{between}");
        if between {
            house.write_note("hermes-soul", "Third soul.\n");
            assert_eq!(house.times(SOUL, "Third soul."), 1);
            house.ok("local.rollback", json!({"target": "hermes"}));
        } else {
            house.pushed_by_another("notes/hermes-soul.md", "Second soul.\n");
        }
        let ask = json!({"receipt": receipt});
        for caller in alone() {
            let e = house.service.call(&caller, "local.rollback", ask.clone());
            assert_eq!(e.unwrap_err().code, "needs_local_confirmation");
        }
        assert_eq!(house.hermes(), "open", "{between}");
        house.ok("local.rollback", ask);
        assert_eq!(house.hermes(), "given back", "{between}");
        assert_eq!(house.read(SOUL), was, "{between}");
        house.follows();
        house.follows();
        assert_eq!(house.read(SOUL), was, "{between}");
    }
    house.put_hermes();
    house.write_note("hermes-soul", "Last soul.\n");
    assert_eq!(house.times(SOUL, "Last soul."), 1);
}

/// What a landing waited for, and what the person kept of it, is gone with its first apply.
#[test]
fn nothing_waits_for_a_landing_nobody_applied() {
    // One text kept at its old version.
    let house = House::texts();
    let first = house.put_hermes();
    house.write_note("hermes-soul", "Second soul.\n");
    house.ok("local.rollback", json!({"target": "hermes"}));
    assert_eq!(
        house.ok("sync.held", json!({}))["pins"][0]["item"],
        "hermes:always:hermes-soul"
    );
    house.ok("local.rollback", json!({"receipt": first}));
    assert_eq!(house.read(SOUL), "Soul.\n");
    house.hermes_starts_afresh();

    // And one that waits to go.
    let house = House::texts();
    let first = house.put_hermes();
    let sets = "sets/common.toml";
    let set = house.at_main(sets).unwrap();
    let without = set.replace("hermes-soul = [\"hermes\"]", "hermes-soul = [\"codex\"]");
    house.pushed_by_another(sets, &without);
    house.ok("sync.run", json!({}));
    assert_eq!(
        house.ok("sync.held", json!({}))["held"][0]["item"],
        "hermes:always:hermes-soul"
    );
    house.ok("local.rollback", json!({"receipt": first}));
    house.pushed_by_another(sets, &set);
    house.ok("sync.run", json!({}));
    house.hermes_starts_afresh();
}

/// Written by the defect that wrote without asking, taken back by the person, and then updated
/// to a version that keeps the record of what was started.
#[test]
fn what_an_earlier_version_kept_of_an_empty_landing_is_dropped() {
    let house = House::texts();
    house.forged(|ledger| {
        ledger.as_object_mut().unwrap().remove("started");
        ledger["pins"] = json!([{
            "key": {"target": "hermes", "slot": "always", "id": "hermes-soul"},
            "undone": "0", "record": "gone", "at": 0,
        }]);
    });
    house.hermes_starts_afresh();
}

/// A takeover also moved what its apply record does not know about: undoing that record left the
/// agents without their old text and Continuo's.
#[test]
fn what_a_takeover_wrote_is_only_given_back_as_a_whole() {
    let house = House::texts();
    let batch = house.take_over();
    let before = everything(&house);
    let record = house.ok("sync.held", json!({}))["records"][0].clone();
    assert_eq!(record["batch"], batch, "{record:#}");
    for everywhere in [false, true] {
        let ask = json!({"record": record["id"], "revert_repository": everywhere});
        let e = house.call("sync.undo_apply", ask).unwrap_err();
        assert_eq!(e.code, "blocked");
        assert_eq!(e.details.unwrap()["batch"], batch);
    }
    assert_eq!(everything(&house), before);
    house.give_back(&batch);
    assert_eq!(house.read(SOUL), "Soul.\n");
}

/// Undoing all there is in a landing takes the texts back, not that the person has it written.
#[test]
fn undoing_everything_in_a_landing_leaves_it_open() {
    let house = House::texts();
    let sets = "sets/common.toml";
    let set = house.at_main(sets).unwrap();
    let without = set.replace("hermes-soul = [\"hermes\"]", "hermes-soul = [\"codex\"]");
    house.pushed_by_another(sets, &without);
    house.ok("sync.run", json!({}));
    house.put_hermes();
    house.pushed_by_another(sets, &set);
    house.accept_all();
    let written = house.read(SOUL).matches("Soul.").count();
    let record = house.ok("sync.held", json!({}))["records"][0].clone();
    house.ok("sync.undo_apply", json!({"record": record["id"]}));
    assert_eq!(house.times(SOUL, "Soul."), written - 1);
    house.follows();
    assert_eq!(house.hermes(), "open");
    assert_eq!(house.times(SOUL, "Soul."), written - 1);
    house.ok("sync.unpin", json!({"item": "hermes:always:hermes-soul"}));
    house.accept_all();
    assert_eq!(house.times(SOUL, "Soul."), written);
}

const DESK: &str = "paper/cc/CLAUDE.md";

/// Everything taken over, and one apply of Claude Code after a round had written its new text
/// already: only the commits on record change with it. Returns the batch and that receipt.
fn applied_in_place() -> (House, Value, String) {
    let house = super::given_back::furnished();
    let batch = house.take_over();
    house.pushed_by_another("notes/claude-code-instructions.md", "Second rules.\n");
    house.ok("sync.run", json!({}));
    assert_eq!(house.times(DESK, "Second rules."), 1);
    let done = house.ok("local.apply", json!({"target": "claude-code"}));
    assert_eq!(done["writes"], 0, "{done:#}");
    let receipt = done["receipt"].as_str();
    let receipt = receipt.unwrap_or_else(|| panic!("{done:#}")).to_owned();
    (house, batch, receipt)
}

impl House {
    fn writer(&self) -> (Writer, ServiceEnv) {
        let env = ServiceEnv::new(self.home.clone(), LegacyDirs::new(&self.home, None)).unwrap();
        (Writer::new(env.paths()), env)
    }

    fn listed(&self, receipt: &str) -> bool {
        let all = self.ok("local.receipts", json!({}));
        let mut all = all["receipts"].as_array().unwrap().iter();
        all.any(|r| r["id"] == receipt)
    }
}

/// Taking back an apply that changed no file changes what the next round writes by: nobody does
/// it alone, and once the landing was given back nobody does it at all.
#[test]
fn an_apply_that_changed_no_file_is_not_taken_back_without_asking() {
    let (house, batch, receipt) = applied_in_place();
    let named = json!({"receipt": receipt});
    let any = json!({"target": "claude-code"});
    let ledger = || fs::read(Ledger::path(house.writer().1.paths())).unwrap();
    let before = (everything(&house), ledger());
    assert!(house.listed(&receipt));
    for caller in alone() {
        for ask in [&named, &any] {
            let e = house.service.call(&caller, "local.rollback", ask.clone());
            assert_eq!(e.unwrap_err().code, "needs_local_confirmation");
        }
    }
    assert_eq!((everything(&house), ledger()), before);

    house.give_back(&batch);
    let before = (everything(&house), ledger());
    assert!(!house.listed(&receipt));
    let person = Caller::background(Policy::FULL);
    for ask in [&named, &any] {
        for caller in alone().iter().chain([&person]) {
            let e = house.service.call(caller, "local.rollback", ask.clone());
            let e = e.unwrap_err();
            assert_eq!(e.code, "blocked", "{e}");
            assert_eq!(e.details.unwrap()["reason"], "given_back");
        }
        let e = house.call("local.rollback", ask.clone()).unwrap_err();
        assert_eq!(e.details.unwrap()["reason"], "given_back", "{ask}");
        let e = house.call("local.rollback_preview", ask.clone());
        assert_eq!(e.unwrap_err().details.unwrap()["reason"], "given_back");
    }
    assert_eq!((everything(&house), ledger()), before);
    house.pushed_by_another("notes/claude-code-instructions.md", "Third rules.\n");
    house.follows();
    assert_eq!(everything(&house), before.0);
}

/// An earlier version did: the ledger has the landing again although it was given back. A round
/// passes over it, and it is written again once the person takes it over.
#[test]
fn a_record_that_came_back_after_a_give_back_stops_no_round() {
    let (house, batch, receipt) = applied_in_place();
    house.ok("local.apply", json!({"target": "hermes"}));
    house.give_back(&batch);
    let given_back = everything(&house);
    let (writer, env) = house.writer();
    let path = Ledger::path(env.paths());
    let loaded = Ledger::load(env.paths(), &writer).unwrap();
    let was = Ledger::parse(env.paths(), &writer.backed_up(&receipt, &path).unwrap()).unwrap();
    let mut next = loaded.ledger.clone();
    let record = was.landings["claude-code"].clone();
    let empty = next.landings.insert("claude-code".into(), record.clone());
    assert_ne!(empty, Some(record));
    let mut set = writer
        .rollback_plan_except(&receipt, &|p| p == path)
        .unwrap();
    let staged = next
        .stage(env.paths(), &loaded.node, &Default::default())
        .unwrap();
    let (change, texts) = (staged.change, staged.texts);
    set.changes.push(change);
    // The service refuses to write this now, whoever asks.
    {
        let lock = env.lock().unwrap();
        texts.write(&lock).unwrap();
        let e = writer.apply(&lock, &set).unwrap_err();
        assert_eq!(e.details.unwrap()["reason"], "given_back");
    }
    {
        let lock = TxLock::acquire(env.guard(), env.paths()).unwrap();
        writer.apply(&lock, &set).unwrap();
    }
    assert_eq!(
        house.standings()[0],
        ("claude-code".to_owned(), "given back")
    );

    // Two rounds, with and without something new, by nobody.
    for text in [None, Some("Third rules.\n"), None] {
        if let Some(text) = text {
            house.pushed_by_another("notes/claude-code-instructions.md", text);
        }
        for caller in alone() {
            let round = house.service.call(&caller, "sync.run", json!({})).unwrap();
            assert_eq!(round["apply"]["error"], Value::Null, "{round:#}");
            assert_eq!(round["head"], round["apply"]["checkout"]);
        }
        assert_eq!(everything(&house), given_back);
    }
    assert_eq!(house.ok("sync.status", json!({}))["failure"], Value::Null);
    house.take_over();
    assert_eq!(house.times(DESK, "Third rules."), 1);
    house.write_note("claude-code-instructions", "Last rules.\n");
    assert_eq!(house.times(DESK, "Last rules."), 1);
}
