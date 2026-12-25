//! Batch import into groups and the layout that carries them (format v1 section 1): what was
//! chosen reaches the right agents without editing a file. Everything goes through the service
//! against a temporary HOME with fictional configurations.
#![cfg(unix)]

mod bad_head;
mod beside;
mod given_back;
mod grades;
mod looking_on;
mod not_installed;
mod not_started;
mod own_copy;
mod repeats;
mod standing;
mod walk;
mod written_back;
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
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None))
            .unwrap()
            .with_programs_in([home.join("brew/bin")]);
        let staging = Staging::new(env.paths(), Git::default()).with_guard(env.guard().clone());
        let house = Self {
            _tmp: tmp,
            home,
            service: Service::new(env),
            staging,
        };
        // Read from the install metadata: no launcher to start on a busy machine.
        house.put(
            ".local/lib/node_modules/@anthropic-ai/claude-code/package.json",
            r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#,
        );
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

const CRANE: &str = "---\nname: crane\ndescription: Fold a crane\n---\nFold twice.\n";

/// The library files that changed since `from`, in order.
fn moved(house: &House, from: &str) -> Vec<String> {
    let head = house.staging.head().unwrap().unwrap();
    let paths = house.staging.changed(from, &head).unwrap();
    paths.into_iter().collect()
}

/// Every file below the native roots, with links as their target.
fn everything(house: &House) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    everything_in(&house.home.join("paper"))
}

fn everything_in(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    fn walk(dir: &Path, out: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                walk(&path, out);
            } else if meta.is_symlink() {
                let to = fs::read_link(&path).unwrap();
                out.insert(path, to.into_os_string().into_encoded_bytes());
            } else {
                out.insert(path.clone(), fs::read(&path).unwrap());
            }
        }
    }
    let mut out = Default::default();
    walk(root, &mut out);
    out
}

/// Three agents are imported and taken over; later one of them has a new skill, one text of the
/// library changed there, and a fourth configuration appears. The second batch adds what is
/// new and nothing else, and a second takeover puts it in place.
#[test]
fn a_second_batch_adds_only_what_is_new() {
    let house = House::new();
    house.put("paper/cc-desk/CLAUDE.md", "Desk rules.\n");
    house.put(
        "paper/cc-desk/skills/fold/SKILL.md",
        "---\nname: fold\ndescription: Fold\n---\nOnce.\n",
    );
    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    house.put("paper/hm/SOUL.md", "Soul.\n");
    let sources = json!([
        {"agent": "claude-code", "root": "~/paper/cc-desk"},
        {"agent": "codex", "root": "~/paper/cx"},
        {"agent": "hermes", "root": "~/paper/hm"}
    ]);
    let found = house.ok("import.batch_preview", json!({"sources": sources}));
    assert_eq!(found["existing"], json!([]));
    assert_eq!(found["differences"], json!({}));
    assert_eq!(found["sources"][0]["bound"], false);
    let mut choices = house.suggested(&found);
    // Under another name than it was found with.
    choices[row(&found, "claude-code-instructions")["key"]
        .as_str()
        .unwrap()]["id"] = json!("desk-rules");
    house.import(sources.clone(), choices);
    let original = everything(&house);
    let take = || {
        let plan = house.ok("local.takeover_preview", json!({}));
        assert_eq!(plan["ready"], true, "{:#}", plan["blockers"]);
        house.ok("local.takeover", json!({"plan": plan["plan"]}))["batch_id"].clone()
    };
    let first = take();
    let (sets, layout) = (
        house.at_main("sets/common.toml").unwrap(),
        house.at_main("layouts/default.toml").unwrap(),
    );
    let before = house.staging.head().unwrap().unwrap();
    let taken = everything(&house);

    house.put("paper/cc-desk/skills/crane/SKILL.md", CRANE);
    house.put("paper/cc-trip/CLAUDE.md", "Desk rules.\n");
    house.put(
        "paper/cc-trip/skills/fold/SKILL.md",
        "---\nname: fold\ndescription: Fold\n---\nTwice.\n",
    );
    let found_natives = everything(&house);
    let mut more = sources.clone();
    more.as_array_mut()
        .unwrap()
        .push(json!({"agent": "claude-code", "root": "~/paper/cc-trip"}));
    let found = house.ok("import.batch_preview", json!({"sources": more}));
    // The same text is recognised under the name the library has for it.
    let held = &found["existing"];
    assert_eq!(held.as_array().unwrap().len(), 1, "{found:#}");
    assert_eq!(held[0]["id"], "desk-rules");
    assert_eq!(held[0]["found_as"], "claude-code-instructions");
    assert_eq!(held[0]["compared"], "same");
    assert_eq!(
        held[0]["sets"],
        json!([{"set": "common", "only": ["claude-code"]}])
    );
    let bound: Vec<_> = found["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| &s["bound"])
        .collect();
    assert_eq!(bound, [true, true, true, false]);
    // Another content under a name the library has: both are shown, nothing is ticked.
    let fold = row(&found, "fold");
    assert_eq!(fold["column"]["column"], "attention");
    let both = &found["differences"][fold["key"].as_str().unwrap()];
    assert_eq!(both[0]["path"], "SKILL.md");
    assert!(both[0]["library"].as_str().unwrap().contains("Once."));
    assert!(both[0]["found"].as_str().unwrap().contains("Twice."));
    // An agent that asks gets the names, not the text.
    let mcp = Caller::mcp(Policy::FULL);
    let seen = house
        .service
        .call(&mcp, "import.batch_preview", json!({"sources": more}))
        .unwrap();
    assert_eq!(seen["differences"], json!({}));
    assert_eq!(seen["digest"], found["digest"]);

    let mut choices = house.suggested(&found);
    choices
        .as_object_mut()
        .unwrap()
        .retain(|key, _| key != fold["key"].as_str().unwrap());
    let (preview, _) = house.import(more.clone(), choices);
    assert_eq!(preview["layout"]["targets"], json!(["claude-code-2"]));
    assert_eq!(preview["layout"]["filled"], json!([]));
    assert_eq!(
        moved(&house, &before),
        [
            "layouts/default.toml",
            "sets/common.toml",
            "skills/crane/SKILL.md"
        ]
    );
    assert!(house
        .at_main("layouts/default.toml")
        .unwrap()
        .starts_with(&layout));
    let now: toml::Table = house.at_main("sets/common.toml").unwrap().parse().unwrap();
    let old: toml::Table = sets.parse().unwrap();
    assert_eq!(now["always"], old["always"]);
    for (id, only) in old["only"]["skills"].as_table().unwrap() {
        assert_eq!(&now["only"]["skills"][id], only, "{id}");
    }
    assert_eq!(now["skills"], toml::Value::from(vec!["fold", "crane"]));
    assert_eq!(
        everything(&house),
        found_natives,
        "an import never writes to an agent"
    );

    // The found skill is still a folder of its own, so an apply would ask before it goes…
    let plan = house.ok("local.plan", json!({"target": "claude-code"}));
    assert_eq!(plan["tier"], "confirm");
    let own = house.home.join("paper/cc-desk/skills/crane");
    let mut said = plan["effects"].as_array().unwrap().iter();
    assert!(said.any(|e| e["kind"] == "takeover" && e["path"] == json!(own)));
    let e = house
        .service
        .call(
            &Caller::background(Policy::FULL),
            "local.apply",
            json!({"target": "claude-code"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "needs_local_confirmation");
    assert_eq!(everything(&house), found_natives);
    // …and the other `fold` stops the takeover by name, until the person puts it aside.
    let plan = house.ok("local.takeover_preview", json!({}));
    assert_eq!(plan["ready"], false);
    assert!(plan["blockers"][0]["path"]
        .as_str()
        .unwrap()
        .ends_with("cc-trip/skills/fold/SKILL.md"));
    fs::remove_dir_all(house.home.join("paper/cc-trip/skills/fold")).unwrap();
    let ready = everything(&house);
    let second = take();
    assert_eq!(
        house.ok("local.plan", json!({"target": "claude-code"}))["tier"],
        "auto"
    );
    let again = house.ok("import.batch_preview", json!({"sources": more}));
    assert_eq!(again["items"], json!([]), "{again:#}");

    // Given back one after the other, down to what was there before Continuo.
    let active = || house.ok("local.status", json!({}))["takeover"]["active"]["batch_id"].clone();
    let give_back = |batch: &Value| {
        let plan = house.ok("local.takeover_revert_preview", json!({"batch": batch}));
        house.ok(
            "local.takeover_revert",
            json!({"batch": batch, "plan": plan["plan"]}),
        );
    };
    assert_eq!(active(), second);
    give_back(&second);
    assert_eq!(everything(&house), ready);
    // The library is ahead of what was in force before that takeover; one round catches up.
    house.ok("sync.run", json!({}));
    assert_eq!(active(), first, "the takeover before is in force again");
    fs::remove_dir_all(house.home.join("paper/cc-desk/skills/crane")).unwrap();
    fs::remove_dir_all(house.home.join("paper/cc-trip")).unwrap();
    assert_eq!(everything(&house), taken);
    give_back(&first);
    assert_eq!(everything(&house), original);
}

/// A new agent that holds only what the library has already is connected without importing, and
/// a landing that was left without a persona is not given one by the name of its profile.
#[test]
fn a_new_agent_is_connected_without_importing_anything() {
    let house = House::new();
    house.put("paper/cc-desk/CLAUDE.md", LABELS);
    house.put("paper/hm/profiles/work/SOUL.md", CATALOG);
    let sources = json!([
        {"agent": "claude-code", "root": "~/paper/cc-desk"},
        {"agent": "hermes", "root": "~/paper/hm", "native_profile": "work", "persona": "common"}
    ]);
    let found = house.ok("import.batch_preview", json!({"sources": sources}));
    let mut choices = house.suggested(&found);
    for choice in choices.as_object_mut().unwrap().values_mut() {
        choice["only"] = json!([]);
    }
    house.import(sources, choices);
    let before = house.staging.head().unwrap().unwrap();

    house.put("paper/cx/AGENTS.md", LABELS);
    let more = json!([
        {"agent": "claude-code", "root": "~/paper/cc-desk"},
        {"agent": "hermes", "root": "~/paper/hm", "native_profile": "work"},
        {"agent": "codex", "root": "~/paper/cx"}
    ]);
    let mut params = json!({"sources": more, "choices": {}});
    let plain = house.ok("import.batch_preview", params.clone());
    assert_eq!(plain["items"], json!([]), "{plain:#}");
    assert_eq!(plain["changes"], json!([]));
    assert_eq!(plain["sources"][1]["from"], "layout");
    assert_eq!(plain["sources"][1]["persona"], Value::Null);
    params["preview"] = plain["digest"].clone();
    let refused = house
        .call("import.batch_commit", params.clone())
        .unwrap_err();
    assert_eq!(refused.code, "invalid_params");

    params.as_object_mut().unwrap().remove("preview");
    params["connect"] = json!(true);
    let preview = house.ok("import.batch_preview", params.clone());
    assert_eq!(preview["layout"]["targets"], json!(["codex"]));
    assert_eq!(preview["layout"]["filled"], json!([]));
    params["preview"] = preview["digest"].clone();
    let (done, asked) = house.asked("import.batch_commit", params);
    assert_eq!(done.unwrap()["layout"]["targets"], json!(["codex"]));
    assert!(
        asked[0].summary[0].starts_with("不导入内容"),
        "{:?}",
        asked[0].summary
    );
    assert_eq!(moved(&house, &before), ["layouts/default.toml"]);
    let plan = house.ok("local.plan", json!({"target": "codex"}));
    // The import read this root, so the place itself is nothing new: only the first write asks.
    let effects = plan["effects"].as_array().unwrap();
    assert_eq!(effects.len(), 1, "{plan}");
    let detail = effects[0]["detail"].as_str().unwrap();
    assert!(detail.starts_with("第一次写进落点 codex"), "{plan}");
}

/// A connection that came with a secret is recognised without looking at the value.
#[test]
fn a_connection_is_recognised_without_its_secret() {
    let house = House::new();
    let gallery = |value: &str, url: &str| {
        house.put(
            "paper/cc-desk/.claude.json",
            &json!({"mcpServers": {"gallery": {"type": "http", "url": url,
                "headers": {"Authorization": format!("Bearer {value}")}}}})
            .to_string(),
        )
    };
    gallery("fictional-value-one", "https://gallery.invalid");
    let sources = json!([{"agent": "claude-code", "root": "~/paper/cc-desk"}]);
    let found = house.ok("import.batch_preview", json!({"sources": sources}));
    let item = row(&found, "gallery");
    let mut choices = house.suggested(&found);
    let key = item["key"].as_str().unwrap();
    choices[key]["secrets"] = json!({(item["secrets"][0]["key"].as_str().unwrap()): "discard"});
    house.import(sources.clone(), choices);

    let again = house.ok("import.batch_preview", json!({"sources": sources}));
    assert_eq!(again["items"], json!([]), "{again:#}");
    assert_eq!(again["existing"][0]["compared"], "except_secrets");
    gallery("fictional-value-two", "https://other.invalid");
    let changed = house.ok("import.batch_preview", json!({"sources": sources}));
    let both = &changed["differences"][row(&changed, "gallery")["key"].as_str().unwrap()][0];
    // Which setting, never its value: a native connection is not quoted.
    let setting = json!({"path": "url", "library": null, "found": null, "omitted": "setting"});
    assert_eq!(*both, setting, "{changed:#}");
    assert!(!changed.to_string().contains("other.invalid"));
    assert!(!changed.to_string().contains("fictional-value"));
}

/// The directories of a machine that kept its agents in line with links: a second Claude root
/// whose skills are the first one's, skills that lie in a checkout, and copies put away.
fn linked_house() -> House {
    use std::os::unix::fs::symlink;
    let house = House::new();
    let rules = format!("<!-- my-skills:rules:start -->\n{LABELS}<!-- my-skills:rules:end -->\n");
    house.put(".claude/CLAUDE.md", &format!("{rules}{CATALOG}"));
    house.put(".claude-personal/CLAUDE.md", &format!("{rules}{SCRAPBOOK}"));
    house.put("my-skills/press/SKILL.md", SKILL);
    fs::create_dir(house.home.join(".claude/skills")).unwrap();
    for (from, to) in [
        ("my-skills/press", ".claude/skills/press"),
        (".claude/skills", ".claude-personal/skills"),
        (".claude", ".claude-link"),
    ] {
        symlink(house.home.join(from), house.home.join(to)).unwrap();
    }
    house.put(".claude-old/settings.json", "{}");
    house.put(".claude-personal.bak/CLAUDE.md", "Old.\n");
    house.put(".claude-20260102/CLAUDE.md", "Older.\n");
    house.put(".claude-2026-01-02/skills/press/SKILL.md", SKILL);
    // None of these is a configuration: an empty one, somebody's files, a file, another name.
    fs::create_dir(house.home.join(".claude-cache")).unwrap();
    house.put(".claude-notes/readme.md", "x");
    house.put(".claude-file", "x");
    house.put(".claudette/CLAUDE.md", "x");
    house.put(".claude-gold/.claude.json", "{}");
    house
}

/// What a scan says against each configuration of an agent, by the last part of its place.
fn doubts(house: &House, agent: &str) -> Vec<(String, Value)> {
    let found = house.ok("local.scan", json!({}));
    let mine = found["instances"].as_array().unwrap().iter();
    mine.filter(|i| i["agent"] == agent)
        .map(|i| {
            let home = Path::new(i["home"].as_str().unwrap());
            let home = home.file_name().unwrap().to_str().unwrap();
            let name = i["native_profile"].as_str().unwrap_or(home);
            (name.to_owned(), i["aside"].clone())
        })
        .collect()
}

/// Everything a scan may come across, by name: what is not listed (`None`), and what is ticked
/// from the start (`""`) or left to the person with the reason.
#[test]
fn only_what_is_surely_in_use_is_ticked_from_the_start() {
    use std::os::unix::fs::symlink;
    let house = House::empty();
    // As a root in use looks, so only the name can speak against it.
    let full = &["CLAUDE.md", "settings.json", ".claude.json"][..];
    let table: &[(&str, &[&str], Option<&str>)] = &[
        (".claude", &["settings.json"], Some("")),
        (".claude-work", full, Some("")),
        (".claude-gold", &[".claude.json"], Some("")),
        // Two accounts, not two copies.
        (".claude-2", full, Some("")),
        // Directories of other programs.
        (".claude-mem", &["settings.json"], Some("other_tool")),
        (
            ".claude-flow",
            &["settings.json", "CLAUDE.md"],
            Some("other_tool"),
        ),
        (".claude-server", full, Some("other_tool")),
        (
            ".claude-code-router",
            &["settings.json"],
            Some("other_tool"),
        ),
        // Copies.
        (".claude-work copy", full, Some("backup")),
        (".claude-work copy 2", full, Some("backup")),
        (".claude-work的副本", full, Some("backup")),
        (".claude-work 2", full, Some("backup")),
        (".claude-work (1)", full, Some("backup")),
        (".claude-work.orig", full, Some("backup")),
        (".claude-work.save", full, Some("backup")),
        (".claude-work-archive", full, Some("backup")),
        (".claude-work-tmp", full, Some("backup")),
        (".claude-work.bak", full, Some("backup")),
        (".claude-work~", full, Some("backup")),
        (".claude-backup", full, Some("backup")),
        (".claude-old", full, Some("backup")),
        (".claude-mem-backup", full, Some("backup")),
        (".claude-20261223", full, Some("dated")),
        (".claude-2026-12-23", full, Some("dated")),
        // Nothing in them says that Claude Code ran with them.
        (".claude-quiet", &["settings.json"], Some("unclear")),
        (".claude-notes", &["CLAUDE.md"], Some("unclear")),
        (
            ".claude-crafts",
            &["skills/press/SKILL.md"],
            Some("unclear"),
        ),
        // Not configurations of Claude Code at all.
        (".claude-empty", &[], None),
        (".claude-papers", &["readme.md"], None),
        (".claude copy", full, None),
        (".claude.bak", full, None),
        (".claudette", full, None),
    ];
    for (dir, files, _) in table {
        fs::create_dir_all(house.home.join(dir)).unwrap();
        for file in *files {
            house.put(&format!("{dir}/{file}"), "{}");
        }
    }
    let before = everything_in(&house.home);
    let mut found = doubts(&house, "claude-code");
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let mut expected: Vec<(String, Value)> = (table.iter())
        .filter_map(|(dir, _, why)| Some((dir.to_string(), why.as_ref()?)))
        .map(|(dir, why)| {
            (
                dir,
                if why.is_empty() {
                    Value::Null
                } else {
                    json!(why)
                },
            )
        })
        .collect();
    expected.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(found, expected);
    assert_eq!(everything_in(&house.home), before);

    // The machine of the owner: both in use, and the skills of one are those of the other. The
    // second one counts by its own file, and also by its instructions and the shared skills.
    let house = House::empty();
    house.put(".claude/CLAUDE.md", "Rules.\n");
    house.put(".claude/skills/press/SKILL.md", SKILL);
    house.put(".claude.json", "{}");
    house.put(".claude-personal/CLAUDE.md", "Mine.\n");
    symlink(
        house.home.join(".claude/skills"),
        house.home.join(".claude-personal/skills"),
    )
    .unwrap();
    let both = [".claude", ".claude-personal"].map(|n| (n.to_owned(), Value::Null));
    assert_eq!(doubts(&house, "claude-code"), both);
    house.put(".claude-personal/.claude.json", "{}");
    assert_eq!(doubts(&house, "claude-code"), both);
    fs::remove_file(house.home.join(".claude-personal/CLAUDE.md")).unwrap();
    assert_eq!(doubts(&house, "claude-code"), both);
}

/// Once a person put a configuration into the layout, its name is no reason to leave it out of
/// a later import.
#[test]
fn what_the_layout_here_already_has_is_not_doubted() {
    let house = House::new();
    house.put(".claude-quiet/CLAUDE.md", CATALOG);
    house.put(".claude-old/CLAUDE.md", SCRAPBOOK);
    let doubt = |quiet: Value| {
        let expected = [(".claude-old", json!("backup")), (".claude-quiet", quiet)];
        let expected = expected.map(|(name, why)| (name.to_owned(), why));
        assert_eq!(doubts(&house, "claude-code"), expected);
    };
    doubt(json!("unclear"));
    let sources = json!([{"agent": "claude-code", "root": "~/.claude-quiet"}]);
    let found = house.ok("import.batch_preview", json!({"sources": sources}));
    house.import(sources, house.suggested(&found));
    doubt(Value::Null);
}

/// Codex and Hermes have one root, and named profiles in it that can be copies as well.
#[test]
fn a_profile_that_is_a_copy_is_not_ticked_from_the_start() {
    let house = House::empty();
    house.put(".codex/AGENTS.md", LABELS);
    for name in [
        "work",
        "work-old",
        "work-copy",
        "work-20261223",
        "work copy",
    ] {
        house.put(&format!(".codex/{name}.config.toml"), "");
    }
    house.put(".codex/work.config.toml.bak", "");
    house.put(".codex-backup/AGENTS.md", LABELS);
    let said = |names: &[(&str, Value)]| -> Vec<(String, Value)> {
        let all = names.iter();
        all.map(|(n, why)| (n.to_string(), why.clone())).collect()
    };
    let sorted = |agent: &str| {
        let mut all = doubts(&house, agent);
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    };
    let expected = [
        (".codex", Value::Null),
        ("work", Value::Null),
        ("work-20261223", json!("dated")),
        ("work-copy", json!("backup")),
        ("work-old", json!("backup")),
    ];
    assert_eq!(sorted("codex"), said(&expected));

    for name in ["mambo", "mambo-bak", "mambo copy"] {
        house.put(&format!(".hermes/profiles/{name}/SOUL.md"), CATALOG);
    }
    house.put(".hermes/profiles/quiet/logs/today.txt", "");
    house.put(".hermes/profiles/set/config.yaml", "");
    let expected = [
        (".hermes", Value::Null),
        ("mambo", Value::Null),
        ("mambo-bak", json!("backup")),
        ("quiet", json!("unclear")),
        ("set", Value::Null),
    ];
    assert_eq!(sorted("hermes"), said(&expected));
}

/// Nobody has to type where the second Claude root is, and a copy put away says that it is one.
#[test]
fn a_scan_finds_every_configuration_root_right_below_home() {
    let house = linked_house();
    let before = everything_in(&house.home);
    let found = house.ok("local.scan", json!({}));
    let claude: Vec<(String, &Value)> = found["instances"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["agent"] == "claude-code")
        .map(|i| {
            let home = Path::new(i["home"].as_str().unwrap());
            let name = home.strip_prefix(&house.home).unwrap();
            (name.to_str().unwrap().to_owned(), &i["aside"])
        })
        .collect();
    let (backup, dated) = (json!("backup"), json!("dated"));
    let expected = [
        (".claude", &Value::Null),
        (".claude-2026-01-02", &dated),
        (".claude-20260102", &dated),
        (".claude-gold", &Value::Null),
        (".claude-old", &backup),
        (".claude-personal", &Value::Null),
        (".claude-personal.bak", &backup),
    ];
    assert_eq!(claude, expected.map(|(name, why)| (name.to_owned(), why)));
    // The other two keep to their own rules, and so does a search that names its places.
    let others = found["instances"].as_array().unwrap().iter();
    let others: Vec<_> = others.filter(|i| i["agent"] != "claude-code").collect();
    assert_eq!(others.len(), 1, "{others:?}");
    assert_eq!(others[0]["agent"], "hermes");
    let named = house.ok("local.scan", json!({"roots": ["~/.claude"]}));
    let named = named["instances"].as_array().unwrap();
    assert_eq!(
        named.iter().filter(|i| i["agent"] == "claude-code").count(),
        1
    );
    assert_eq!(everything_in(&house.home), before);
}
