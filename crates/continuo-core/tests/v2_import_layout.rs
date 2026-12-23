//! Batch import into groups and the layout that carries them (format v1 section 1): what was
//! chosen reaches the right agents without editing a file. Everything goes through the service
//! against a temporary HOME with fictional configurations.
#![cfg(unix)]

mod grades;
use continuo_core::{
    v2::{
        contract::{Caller, ConfirmationRequest, Decision, LegacyDirs, LocalConfirmer, Policy},
        git::{control::Git, publish::Staging},
        service::{Service, ServiceEnv},
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tempfile::TempDir;

#[derive(Clone, Default)]
struct Approve(Arc<Mutex<Vec<ConfirmationRequest>>>);

impl LocalConfirmer for Approve {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        self.0.lock().unwrap().push(request.clone());
        continuo_core::v2::contract::owner::testing::approve(request)
    }
}

/// The paper house of format v1 section 1 as separate native configurations: two Claude roots,
/// one Codex root with two profiles, one Hermes root with one extra profile.
struct House {
    _tmp: TempDir,
    home: PathBuf,
    service: Service,
    staging: Staging,
}

const LABELS: &str = "Write labels on both sides.\n";
const CATALOG: &str = "Catalog every sheet by number.\n";
const SCRAPBOOK: &str = "Keep the scrapbook informal.\n";
/// The seven landings and what each one reads.
const INSTRUCTIONS: [(&str, &str); 7] = [
    ("claude-code-work", "paper/cc-desk/CLAUDE.md"),
    ("claude-code-personal", "paper/cc-trip/CLAUDE.md"),
    ("codex", "paper/cx/AGENTS.md"),
    ("codex/work", "paper/cx/work.config.toml"),
    ("codex/personal", "paper/cx/personal.config.toml"),
    ("hermes-work", "paper/hm/SOUL.md"),
    ("hermes-personal", "paper/hm/profiles/postcards/SOUL.md"),
];

fn put(path: impl AsRef<Path>, text: &str) {
    fs::create_dir_all(path.as_ref().parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

impl House {
    fn empty() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap().join("home");
        fs::create_dir(&home).unwrap();
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let staging = Staging::new(env.paths(), Git::default()).with_guard(env.guard().clone());
        let house = Self {
            _tmp: tmp,
            home,
            service: Service::new(env),
            staging,
        };
        // Read from the install metadata: no launcher to start on a busy machine.
        house.put(
            ".local/lib/node_modules/@openai/codex/package.json",
            r#"{"name":"@openai/codex","version":"0.177.4"}"#,
        );
        house.put(".hermes/hermes-agent/VERSION", "0.22.5\n");
        house
    }

    fn new() -> Self {
        let house = Self::empty();
        let origin = house.bare("origin.git");
        house.ok(
            "repo.init",
            json!({"device": "paper-desk", "repo": "~/library", "remote": origin}),
        );
        house.ok("sync.run", json!({}));
        house
    }

    /// A library whose approved private repository is still empty.
    fn unpublished() -> Self {
        let house = Self::empty();
        let origin = house.bare("origin.git");
        house.ok(
            "repo.init",
            json!({"device": "paper-desk", "repo": "~/library"}),
        );
        // The first round leaves records of its own; a later one only pushes.
        house.ok("sync.run", json!({}));
        house.ok("repo.remote", json!({"remote": origin}));
        house
    }

    fn bare(&self, name: &str) -> PathBuf {
        let path = self.home.join(name);
        fs::create_dir(&path).unwrap();
        let args = ["init", "--bare", "--template=", "--initial-branch=main"];
        Git::default().run(&path, &args, None).unwrap();
        path
    }

    fn put(&self, path: &str, text: &str) {
        put(self.home.join(path), text);
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.home.join(path)).unwrap()
    }

    fn call(&self, method: &str, params: Value) -> Result<Value> {
        self.asked(method, params).0
    }

    fn asked(&self, method: &str, params: Value) -> (Result<Value>, Vec<ConfirmationRequest>) {
        let approve = Approve::default();
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(approve.clone()));
        let result = self.service.call(&caller, method, params);
        let shown = approve.0.lock().unwrap().clone();
        (result, shown)
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        self.call(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
    }

    fn at_main(&self, path: &str) -> Option<String> {
        let head = self.staging.head().unwrap().unwrap();
        self.staging
            .show(&head, path)
            .unwrap()
            .map(|bytes| String::from_utf8(bytes).unwrap())
    }

    /// Every agent holds the shared rules; the desk ones add the catalog, the trip ones the
    /// scrapbook, the way an earlier tool pasted them.
    fn furnish(&self, own_text: bool) {
        let rules =
            format!("<!-- my-skills:rules:start -->\n{LABELS}<!-- my-skills:rules:end -->\n");
        for (path, own) in [
            ("paper/cc-desk/CLAUDE.md", CATALOG),
            ("paper/cc-trip/CLAUDE.md", SCRAPBOOK),
            ("paper/hm/SOUL.md", CATALOG),
            ("paper/hm/profiles/postcards/SOUL.md", SCRAPBOOK),
        ] {
            self.put(path, &format!("{rules}{own}"));
        }
        self.put("paper/cx/AGENTS.md", LABELS);
        for (profile, own) in [("work", CATALOG), ("personal", SCRAPBOOK)] {
            let own = if own_text {
                format!("developer_instructions = \"\"\"\n{own}\"\"\"\n")
            } else {
                String::new()
            };
            self.put(
                &format!("paper/cx/{profile}.config.toml"),
                &format!("model = \"paper-1\"\n{own}"),
            );
        }
    }

    fn sources(&self) -> Value {
        json!([
            {"agent": "claude-code", "root": "~/paper/cc-desk", "persona": "work"},
            {"agent": "claude-code", "root": "~/paper/cc-trip", "persona": "personal"},
            {"agent": "codex", "root": "~/paper/cx"},
            {"agent": "codex", "root": "~/paper/cx", "native_profile": "work"},
            {"agent": "codex", "root": "~/paper/cx", "native_profile": "personal"},
            {"agent": "hermes", "root": "~/paper/hm", "persona": "work"},
            {"agent": "hermes", "root": "~/paper/hm", "native_profile": "postcards", "persona": "personal"}
        ])
    }

    /// Every selectable find, exactly as suggested.
    fn suggested(&self, found: &Value) -> Value {
        let mut choices = json!({});
        for row in found["items"].as_array().unwrap() {
            if row["selectable"] == true {
                let suggestion = &row["suggestion"];
                choices[row["key"].as_str().unwrap()] = json!({
                    "id": row["id"], "set": suggestion["set"], "only": suggestion["only"],
                });
            }
        }
        choices
    }

    fn import(&self, sources: Value, choices: Value) -> (Value, Vec<ConfirmationRequest>) {
        let mut params = json!({"sources": sources, "choices": choices});
        let preview = self.ok("import.batch_preview", params.clone());
        params["preview"] = preview["digest"].clone();
        let (done, asked) = self.asked("import.batch_commit", params);
        done.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
        (preview, asked)
    }

    fn apply(&self) -> u64 {
        INSTRUCTIONS
            .iter()
            .map(|(target, _)| {
                self.ok("local.apply", json!({"target": target}))["writes"]
                    .as_u64()
                    .unwrap()
            })
            .sum()
    }
}

fn row<'a>(found: &'a Value, id: &str) -> &'a Value {
    found["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap_or_else(|| panic!("no {id} in {found:#}"))
}

/// The three texts of `furnish` as managed blocks, in the order of `INSTRUCTIONS`.
fn seven(labels: &str, catalog: &str, scrapbook: &str) -> [Vec<String>; 7] {
    let own = |v: &[&str]| v.iter().map(|s| s.trim().to_owned()).collect::<Vec<_>>();
    [
        own(&[labels, catalog]),
        own(&[labels, scrapbook]),
        own(&[labels]),
        own(&[catalog]),
        own(&[scrapbook]),
        own(&[labels, catalog]),
        own(&[labels, scrapbook]),
    ]
}

impl House {
    /// The notes each landing reads from Continuo, without markers.
    fn notes(&self) -> Vec<Vec<String>> {
        INSTRUCTIONS
            .iter()
            .map(|(target, path)| {
                let text = self.read(path);
                let managed = if target.contains('/') {
                    text.parse::<toml::Table>().unwrap()["developer_instructions"]
                        .as_str()
                        .unwrap()
                        .to_owned()
                } else {
                    text.split_once("<!-- continuo:start -->")
                        .and_then(|(_, rest)| rest.split_once("<!-- continuo:end -->"))
                        .unwrap_or_else(|| panic!("{path}: {text}"))
                        .0
                        .to_owned()
                };
                managed
                    .lines()
                    .filter(|line| !line.trim().is_empty() && !line.starts_with("<!-- continuo:"))
                    .map(str::to_owned)
                    .collect()
            })
            .collect()
    }

    /// Edit a note the way the Library page does; what then waits for this machine.
    fn write_note(&self, id: &str, text: &str) -> Value {
        let entry = self.ok("library.read", json!({"kind": "note", "id": id}));
        let done = self.ok(
            "library.write",
            json!({"kind": "note", "id": id, "content": text, "expected": entry["version"]}),
        );
        done["apply"]["held"].clone()
    }
}

/// Format v1 section 1, from native files to native files: nothing is edited by hand.
#[test]
fn a_batch_import_reaches_the_seven_landings_of_the_format_document() {
    let house = House::new();
    house.furnish(false);
    let found = house.ok("import.batch_preview", json!({"sources": house.sources()}));
    assert_eq!(found["items"].as_array().unwrap().len(), 3, "{found:#}");
    for (id, set, basis) in [
        ("rules", "common", "shared"),
        ("work-instructions", "work", "persona"),
        ("personal-instructions", "personal", "persona"),
    ] {
        let suggestion = &row(&found, id)["suggestion"];
        assert_eq!(suggestion["set"], set, "{found:#}");
        assert_eq!(suggestion["only"], json!([]));
        assert_eq!(suggestion["basis"], basis);
        assert!(!suggestion["reason"].as_str().unwrap().is_empty());
    }
    // The profiles of Codex were not said to belong to anyone: named after themselves.
    assert_eq!(found["sources"][2]["from"], "none");
    assert_eq!(found["sources"][2]["shared"], true);
    assert_eq!(found["sources"][3]["from"], "profile");
    assert_eq!(found["sources"][3]["persona"], "work");

    let choices = house.suggested(&found);
    let (preview, asked) = house.import(house.sources(), choices);
    let reach = |id: &str| {
        preview["reach"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap()["targets"]
            .clone()
    };
    assert_eq!(
        reach("rules"),
        json!([
            "claude-code-work",
            "claude-code-personal",
            "codex",
            "hermes-work",
            "hermes-personal"
        ])
    );
    assert_eq!(
        reach("work-instructions"),
        json!(["claude-code-work", "codex/work", "hermes-work"])
    );
    assert_eq!(
        reach("personal-instructions"),
        json!(["claude-code-personal", "codex/personal", "hermes-personal"])
    );
    assert!(asked[0].summary.iter().any(
        |line| line == "「work-instructions」会装到 claude-code-work、codex/work、hermes-work"
    ));
    let layout = house.at_main("layouts/default.toml").unwrap();
    assert!(layout.contains("native_profiles = { work = \"work\", personal = \"personal\" }"));
    assert!(!layout.contains(house.home.to_str().unwrap()));

    assert_eq!(house.apply(), 7);
    assert_eq!(house.notes(), seven(LABELS, CATALOG, SCRAPBOOK));
    assert_eq!(house.apply(), 0);

    five_and_three(&house);
}

/// One shared sentence changes five files, one of the desk's three, both without asking.
fn five_and_three(house: &House) {
    let before = house.natives();
    assert_eq!(house.write_note("rules", "Label the front.\n"), json!([]));
    let shared = house.natives();
    assert_eq!(changed(&before, &shared), [0, 1, 2, 5, 6]);
    let held = house.write_note("work-instructions", "Catalog by shelf.\n");
    assert_eq!(held, json!([]));
    assert_eq!(changed(&shared, &house.natives()), [0, 3, 5]);
    assert_eq!(
        house.notes(),
        seven("Label the front.", "Catalog by shelf.", SCRAPBOOK)
    );
    assert_eq!(house.apply(), 0);
}

fn changed(before: &[String], after: &[String]) -> Vec<usize> {
    (0..before.len())
        .filter(|i| before[*i] != after[*i])
        .collect()
}

impl House {
    fn natives(&self) -> Vec<String> {
        INSTRUCTIONS.iter().map(|(_, p)| self.read(p)).collect()
    }
}

/// The same house when the Codex profiles hold their own text already: a plain apply never
/// replaces it, the takeover does, and every text is then there once.
#[test]
fn taking_over_after_the_import_leaves_each_text_once() {
    let house = House::new();
    house.furnish(true);
    let found = house.ok("import.batch_preview", json!({"sources": house.sources()}));
    assert_eq!(found["items"].as_array().unwrap().len(), 3, "{found:#}");
    house.import(house.sources(), house.suggested(&found));
    let preview = house.ok("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], true, "{:#}", preview["blockers"]);
    house.ok("local.takeover", json!({"plan": preview["plan"]}));
    assert_eq!(house.notes(), seven(LABELS, CATALOG, SCRAPBOOK));
    for (text, times) in house.natives().iter().zip([1, 0, 0, 1, 0, 1, 0]) {
        assert_eq!(text.matches(CATALOG.trim()).count(), times, "{text}");
    }
    assert!(house
        .read("paper/cx/work.config.toml")
        .contains("model = \"paper-1\""));
    assert_eq!(house.apply(), 0);
    five_and_three(&house);
}

const SKILL: &str =
    "---\nname: press\ndescription: Presses flowers flat.\n---\n\nPress for a day.\n";

/// What one agent has stays with it unless the person says otherwise.
#[test]
fn what_one_agent_has_is_suggested_for_that_agent_only() {
    let house = House::new();
    house.put("paper/cc-desk/CLAUDE.md", "Claude habits.\n");
    house.put("paper/cx/AGENTS.md", "Codex habits.\n");
    house.put("paper/hm/SOUL.md", "Hermes habits.\n");
    house.put("paper/hm/skills/press/SKILL.md", SKILL);
    house.put(
        "paper/cc-desk/.claude.json",
        r#"{"mcpServers":{"archive":{"type":"http","url":"https://catalog.paper.invalid/mcp"}}}"#,
    );
    let sources = json!([
        {"agent": "claude-code", "root": "~/paper/cc-desk"},
        {"agent": "codex", "root": "~/paper/cx"},
        {"agent": "hermes", "root": "~/paper/hm"}
    ]);
    let found = house.ok("import.batch_preview", json!({"sources": sources}));
    for (id, agent) in [
        ("claude-code-instructions", "claude-code"),
        ("codex-instructions", "codex"),
        ("hermes-soul", "hermes"),
        ("press", "hermes"),
        ("archive", "claude-code"),
    ] {
        let suggestion = &row(&found, id)["suggestion"];
        assert_eq!(suggestion["set"], "common", "{id}");
        assert_eq!(suggestion["only"], json!([agent]), "{id}");
        assert_eq!(suggestion["basis"], "one_agent", "{id}");
    }
    let mut choices = house.suggested(&found);
    let widened = |choices: &Value| {
        house.ok(
            "import.batch_preview",
            json!({"sources": sources, "choices": choices}),
        )["effects"]
            .to_string()
            .contains("visibility_expansion")
    };
    let key = |id: &str| row(&found, id)["key"].as_str().unwrap().to_owned();
    // Following the suggestion widens nothing; giving it to more agents is said out loud.
    let mut plain = choices.clone();
    plain.as_object_mut().unwrap().remove(&key("archive"));
    assert!(!widened(&plain));
    plain[key("press")]["only"] = json!([]);
    assert!(widened(&plain));
    // An agent this machine has no landing for: stored, and marked as going nowhere.
    choices[key("hermes-soul")]["only"] = json!(["someone-new"]);
    let (preview, asked) = house.import(sources, choices);
    let reach = |id: &str| {
        preview["reach"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(reach("codex-instructions")["targets"], json!(["codex"]));
    assert_eq!(reach("press")["targets"], json!(["hermes"]));
    assert_eq!(reach("hermes-soul")["targets"], json!([]));
    for line in [
        "，只给 claude-code；来自 ",
        "「hermes-soul」在这台电脑上没有会装它的落点，只存进知识库",
    ] {
        assert!(
            asked[0].summary.iter().any(|l| l.contains(line)),
            "{:?}",
            asked[0]
        );
    }
    let set: toml::Table = house.at_main("sets/common.toml").unwrap().parse().unwrap();
    assert_eq!(
        set["only"]["mcp"]["archive"][0].as_str(),
        Some("claude-code")
    );
    assert_eq!(set["only"]["skills"]["press"][0].as_str(), Some("hermes"));

    let plan = |target: &str| {
        house
            .ok("local.plan", json!({"target": target}))
            .to_string()
    };
    let codex = plan("codex");
    assert!(codex.contains("Codex habits."));
    for foreign in ["Claude habits.", "Hermes habits.", "\"press", "archive"] {
        assert!(!codex.contains(foreign), "{foreign}: {codex}");
    }
}

/// A layout someone wrote keeps every word; only a missing persona is added, and a different
/// one stops the batch.
#[test]
fn an_existing_layout_is_completed_and_never_overwritten() {
    let house = House::new();
    house.furnish(false);
    let sources = json!([
        {"agent": "claude-code", "root": "~/paper/cc-desk", "persona": "common"},
        {"agent": "claude-code", "root": "~/paper/cc-trip", "persona": "personal"}
    ]);
    let found = house.ok("import.batch_preview", json!({"sources": sources}));
    let mut first = house.suggested(&found);
    let first = first.as_object_mut().unwrap();
    first.retain(|key, _| key == row(&found, "rules")["key"].as_str().unwrap());
    house.import(sources, json!(first));
    let layout = house.at_main("layouts/default.toml").unwrap();
    assert!(house.at_main("sets/personal.toml").is_some(), "{layout}");

    // The trip root is bound to `personal`: found again without saying so.
    let found = house.ok(
        "import.batch_preview",
        json!({"sources": [{"agent": "claude-code", "root": "~/paper/cc-trip"}]}),
    );
    assert_eq!(found["sources"][0]["persona"], "personal");
    assert_eq!(found["sources"][0]["from"], "layout");

    let clash = json!([{"agent": "claude-code", "root": "~/paper/cc-trip", "persona": "work"}]);
    let found = house.ok("import.batch_preview", json!({"sources": clash}));
    let choices = house.suggested(&found);
    let mut params = json!({"sources": clash, "choices": choices});
    let preview = house.ok("import.batch_preview", params.clone());
    let conflict = &preview["layout"]["conflicts"][0];
    assert_eq!(conflict["kind"], "other_set", "{preview:#}");
    assert_eq!(conflict["target"], "claude-code-personal");
    assert_eq!(conflict["bound"], "personal");
    assert_eq!(conflict["wanted"], "work");
    params["preview"] = preview["digest"].clone();
    let (refused, asked) = house.asked("import.batch_commit", params);
    let refused = refused.unwrap_err();
    assert_eq!(refused.code, "blocked");
    assert_eq!(
        refused.details.unwrap()["conflicts"][0]["bound"],
        "personal"
    );
    assert!(asked.is_empty(), "nothing to confirm while it is unsettled");
    assert_eq!(house.at_main("layouts/default.toml").unwrap(), layout);

    // The desk root had no persona: the missing one is filled in, the rest stays.
    let desk = json!([{"agent": "claude-code", "root": "~/paper/cc-desk", "persona": "work"}]);
    let found = house.ok("import.batch_preview", json!({"sources": desk}));
    let (preview, _) = house.import(desk, house.suggested(&found));
    assert_eq!(preview["layout"]["filled"], json!(["claude-code"]));
    assert_eq!(preview["layout"]["targets"], json!([]));
    let now = house.at_main("layouts/default.toml").unwrap();
    assert_eq!(now.replacen("set = \"work\"\n", "", 1), layout);
}

/// Something else happens on this machine while the person reads the first confirmation.
struct Meanwhile {
    act: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    shown: Approve,
}

impl LocalConfirmer for Meanwhile {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        if let Some(act) = self.act.lock().unwrap().take() {
            act();
        }
        self.shown.confirm(request)
    }
}

impl House {
    /// `main` in one of the bare repositories.
    fn pushed(&self, bare: &str) -> Option<String> {
        let args = ["for-each-ref", "--format=%(objectname)", "refs/heads/main"];
        let out = Git::default()
            .run(&self.home.join(bare), &args, None)
            .unwrap();
        let tip = String::from_utf8(out).unwrap().trim().to_owned();
        (!tip.is_empty()).then_some(tip)
    }

    /// One Claude root with every suggestion taken, previewed and ready to commit.
    fn batch(&self) -> Value {
        let mut params = json!({"sources": [{"agent": "claude-code", "root": "~/paper/cc-desk"}]});
        let found = self.ok("import.batch_preview", params.clone());
        params["choices"] = self.suggested(&found);
        params["preview"] = self.ok("import.batch_preview", params.clone())["digest"].clone();
        params
    }

    /// Confirm `params` while a second process of this machine does `act`. Nothing of the batch
    /// may be stored; gives back the first line that was confirmed.
    fn refused_after(&self, params: &Value, act: impl FnOnce(&Self) + Send + 'static) -> String {
        let env = ServiceEnv::new(self.home.clone(), LegacyDirs::new(&self.home, None)).unwrap();
        let other = Self {
            _tmp: tempfile::tempdir().unwrap(),
            home: self.home.clone(),
            staging: Staging::new(env.paths(), Git::default()).with_guard(env.guard().clone()),
            service: Service::new(env),
        };
        let shown = Approve::default();
        let confirmer = Meanwhile {
            act: Mutex::new(Some(Box::new(move || act(&other)))),
            shown: shown.clone(),
        };
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(confirmer));
        let head = self.staging.head().unwrap();
        let result = self
            .service
            .call(&caller, "import.batch_commit", params.clone());
        let error = result.expect_err("the batch went where nobody confirmed it");
        assert_eq!(error.code, "plan_changed", "{error} {:?}", error.details);
        assert_eq!(self.staging.head().unwrap(), head);
        let shown = shown.0.lock().unwrap();
        assert_eq!(shown.len(), 1);
        shown[0].summary[0].clone()
    }

    /// Preview again and confirm: where the batch is said to go, and what came back.
    fn again(&self, stale: &Value) -> (String, Value) {
        let params = self.batch();
        assert_eq!(params["choices"], stale["choices"]);
        assert_ne!(params["preview"], stale["preview"]);
        let (done, asked) = self.asked("import.batch_commit", params);
        let done = done.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
        (asked[0].summary[0].clone(), done)
    }
}

#[test]
fn a_batch_confirmed_for_this_computer_is_not_pushed_after_a_first_push_meanwhile() {
    let house = House::unpublished();
    house.furnish(false);
    let params = house.batch();
    let head = house.staging.head().unwrap();
    let said = house.refused_after(&params, |other| {
        assert_eq!(other.ok("sync.run", json!({}))["pushed"], true);
    });
    assert!(said.contains("先不推送"), "{said}");
    // The first push took what was there before, and nothing of the batch.
    assert_eq!(house.pushed("origin.git"), head);

    let (said, done) = house.again(&params);
    assert!(said.contains("并推送到私有仓"), "{said}");
    assert_eq!(done["published"], true);
    assert_eq!(house.pushed("origin.git"), house.staging.head().unwrap());
}

#[test]
fn a_batch_confirmed_for_the_private_repository_is_not_kept_here_after_it_changed_meanwhile() {
    let house = House::new();
    house.furnish(false);
    let second = house.bare("second.git");
    let params = house.batch();
    let head = house.staging.head().unwrap();
    let said = house.refused_after(&params, move |other| {
        other.ok("repo.remote", json!({"remote": second}));
    });
    assert!(said.contains("并推送到私有仓"), "{said}");
    assert_eq!(house.pushed("origin.git"), head);

    let (said, done) = house.again(&params);
    assert!(said.contains("先不推送"), "{said}");
    assert_eq!(done["published"], false);
    assert_ne!(house.staging.head().unwrap(), head);
    assert_eq!(house.pushed("origin.git"), head);
    assert_eq!(house.pushed("second.git"), None);
}

#[test]
fn a_batch_is_confirmed_for_one_repository_and_its_verified_commit() {
    // The same address, approved again as another repository.
    let house = House::unpublished();
    house.furnish(false);
    let params = house.batch();
    let said = house.refused_after(&params, |other| {
        fs::rename(other.home.join("origin.git"), other.home.join("old.git")).unwrap();
        let origin = other.bare("origin.git");
        other.ok("repo.remote", json!({"remote": origin}));
    });
    assert!(said.contains("先不推送"), "{said}");
    assert_eq!(house.again(&params).1["published"], false);

    // Earlier commits of this machine were pushed meanwhile.
    let house = House::new();
    house.furnish(false);
    house.ok(
        "library.write",
        json!({"kind": "note", "id": "ribbon", "content": "Tie it twice.\n"}),
    );
    let params = house.batch();
    let head = house.staging.head().unwrap();
    let said = house.refused_after(&params, |other| {
        assert_eq!(other.ok("sync.run", json!({}))["pushed"], true);
    });
    assert!(said.contains("并推送到私有仓"), "{said}");
    assert_eq!(house.pushed("origin.git"), head);
    assert_eq!(house.again(&params).1["published"], true);
    assert_eq!(house.pushed("origin.git"), house.staging.head().unwrap());
}
