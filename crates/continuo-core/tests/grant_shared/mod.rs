//! Several landings read one member of one file: every Codex profile reads the one
//! `config.toml` (docs/m1-interfaces.md §12.32). The seven landings of a machine with three
//! agents are imported and taken over through the service, with a connection over HTTP and one
//! that runs a program, and both have a secret.
mod again;
mod ahead;
mod alike;
mod beside;
mod by_hand;
mod edited;
mod env_names;
mod expired;
mod first;
mod import_ask;
mod in_the_way;
mod known;
mod left;
mod mixed;
mod new_value;
mod programs;
mod remains;
mod renamed;
mod same_secret;
mod sets;
mod taken_back;
mod with_refs;
use super::*;
use std::{collections::BTreeSet, os::unix::fs::PermissionsExt};

const SEVEN: [&str; 7] = [
    "claude-code-personal",
    "claude-code-work",
    "codex",
    "codex/personal",
    "codex/work",
    "hermes-personal",
    "hermes-work",
];
const CODEX: [&str; 3] = ["codex", "codex/personal", "codex/work"];
const CONFIG: &str = ".codex/config.toml";
const ACCOUNT: &str = ".claude.json";
/// By hand, with a connection that is not Continuo's.
const HERMES: &str = "model: paper   # the desk one\nmcp_servers:\n    # mine\n    own: {url: 'https://own.paper.invalid',  headers: {X-Desk: \"a\"}}  # keep\n\ndisplay:   {compact: true}\n";
/// Where each landing reads its connections.
const FILES: [&str; 5] = [
    ACCOUNT,
    ".claude-personal/.claude.json",
    CONFIG,
    ".hermes/config.yaml",
    ".hermes/profiles/mambo/config.yaml",
];

/// The person: approves, and remembers what was on screen. `meanwhile` happens while they look.
#[derive(Clone, Default)]
struct Person {
    asked: Arc<Mutex<Vec<ConfirmationRequest>>>,
    #[allow(clippy::type_complexity)]
    meanwhile: Option<Arc<dyn Fn() + Send + Sync>>,
}
impl LocalConfirmer for Person {
    fn confirm(&self, r: &ConfirmationRequest) -> Decision {
        assert!(!format!("{r:?}").contains(PRIVATE));
        self.asked.lock().unwrap().push(r.clone());
        if let Some(happens) = &self.meanwhile {
            happens();
        }
        continuo_core::v2::contract::owner::testing::approve(r)
    }
    fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
        Some(Arc::new(Yes))
    }
}

struct Desk {
    d: Device,
    person: Person,
    press: String,
    fold: String,
    /// The files as they were before the takeover, and the batch it was.
    original: Vec<Option<String>>,
    batch: Value,
}

impl Desk {
    /// Imported, taken over, nothing released.
    fn new() -> Self {
        Self::with(None)
    }

    /// [`Self::new`], where `config` is all the person has in Codex's file, and Claude Code has
    /// no connection.
    fn with(config: Option<&str>) -> Self {
        Self::configured(|_| config.map(str::to_owned), &["第 1 个参数"])
    }

    fn configured(config: impl FnOnce(&Device) -> Option<String>, public_args: &[&str]) -> Self {
        let d = Device::new();
        d.publish();
        setup_device(&d);
        d.put(
            ".local/lib/node_modules/@openai/codex/package.json",
            r#"{"name":"@openai/codex","version":"0.177.4"}"#,
            0o644,
        );
        for (path, text) in [
            (".hermes/hermes-agent/VERSION", "0.22.5\n"),
            (".claude/CLAUDE.md", "Use the blue swatches.\n"),
            (".claude-personal/CLAUDE.md", "Sort by travel date.\n"),
            (".codex/AGENTS.md", "Label every folder.\n"),
            (".codex/work.config.toml", "model = \"card\"\n"),
            (".codex/personal.config.toml", "model = \"tissue\"\n"),
            (".hermes/SOUL.md", "Calm.\n"),
            (".hermes/config.yaml", HERMES),
            (".hermes/profiles/mambo/SOUL.md", "Brief.\n"),
            (".hermes/profiles/mambo/config.yaml", "model: tissue\n"),
        ] {
            d.put(path, text, 0o644);
        }
        // Spelled the way another program would: not sorted, four spaces, an escape.
        d.put(ACCOUNT, &account(&format!("{{ \"type\": \"http\", \"url\": \"https://press.paper.invalid/mcp\", \"headers\": {{ \"Authorization\": \"Bearer {PRIVATE}\" }} }}")), 0o644);
        d.put(
            CONFIG,
            &format!("# mine\nmodel = \"paper\"\n\n[mcp_servers.fold]\ncommand = \"fold-mcp\"\nargs = [\"--even\"]\n\n[mcp_servers.fold.env]\nPAPER_TOKEN = \"{PRIVATE}\"\n\n[history]\npersistence = \"none\"  # keep\n"),
            0o644,
        );
        let config = config(&d);
        if let Some(config) = config.as_deref() {
            d.put(ACCOUNT, "{\"oauthAccount\": \"paper\"}\n", 0o644);
            d.put(CONFIG, config, 0o600);
        }
        d.put("bin/fold", "#!/bin/sh\n", 0o700);
        let mut desk = Self {
            d,
            person: Person::default(),
            press: String::new(),
            fold: String::new(),
            original: Vec::new(),
            batch: Value::Null,
        };
        desk.original = desk.found();
        desk.map(&[]);
        desk.import(public_args);
        // For `spare`: a changed set would ask for every release again.
        let set = "title = \"Spare\"\n";
        desk.d.reviewed("sets/spare.toml", set);
        desk.d.timed().unwrap();
        let preview = desk.ok("local.takeover_preview", json!({}));
        assert_eq!(preview["ready"], true, "{:#}", preview["blockers"]);
        let done = desk.ok("local.takeover", json!({"plan": preview["plan"]}));
        desk.batch = done["batch_id"].clone();
        desk.asked();
        let list = desk.ok("secret.list", json!({}));
        for row in list["uses"].as_array().unwrap() {
            let id = row["id"].as_str().unwrap().to_owned();
            let target = row["target"].as_str().unwrap();
            let mut with = Vec::from(CODEX);
            match CODEX.contains(&target) {
                true => with.retain(|id| *id != target),
                false => with.clear(),
            }
            assert_eq!(row["with"], json!(with), "{row}");
            match row["entry"].as_str() {
                Some("press") => desk.press = id,
                Some("fold") => desk.fold = id,
                other => panic!("{other:?}"),
            }
        }
        let uses = desk.uses();
        let connections = if config.is_some() { 1 } else { 2 };
        assert_eq!(uses.len(), 7 * connections, "{uses:?}");
        assert!(uses.values().all(|s| s == "pending"), "{uses:?}");
        desk
    }

    fn import(&self, public_args: &[&str]) {
        let mut params = json!({"sources": [
            {"agent": "claude-code", "root": "~/.claude", "persona": "work"},
            {"agent": "claude-code", "root": "~/.claude-personal", "persona": "personal"},
            {"agent": "codex", "root": "~/.codex"},
            {"agent": "codex", "root": "~/.codex", "native_profile": "work"},
            {"agent": "codex", "root": "~/.codex", "native_profile": "personal"},
            {"agent": "hermes", "root": "~/.hermes", "persona": "work"},
            {"agent": "hermes", "root": "~/.hermes", "native_profile": "mambo", "persona": "personal"}
        ]});
        let found = self.ok("import.batch_preview", params.clone());
        let mut choices = json!({});
        for (n, row) in found["items"].as_array().unwrap().iter().enumerate() {
            let mcp = row["kind"] == "mcp";
            if mcp && row["id"] == "own" {
                continue;
            }
            let id = match mcp {
                true => row["id"].as_str().unwrap().to_owned(),
                false => format!("note-{n}"),
            };
            let mut secrets = json!({});
            for field in row["secrets"].as_array().unwrap() {
                // The fixture's --even argument is intentionally public.
                secrets[field["key"].as_str().unwrap()] = if field["uncertain"] == true {
                    assert!(public_args.contains(&field["field"].as_str().unwrap()));
                    json!("plain")
                } else {
                    json!("encrypted")
                };
            }
            choices[row["key"].as_str().unwrap()] = json!({
                "id": id, "set": "common", "encrypt": false, "secrets": secrets});
        }
        params["choices"] = choices;
        let preview = self.ok("import.batch_preview", params.clone());
        params["preview"] = preview["digest"].clone();
        let done = self.ok("import.batch_commit", params);
        assert_eq!(done["published"], true, "{done}");
    }

    /// `programs.toml`: every landing has `fold-mcp`, but for those in `other`, who have what
    /// it says there.
    fn map(&self, other: &[(&str, &str)]) {
        let fold = format!("fold-mcp = {:?}\n", self.d.home.join("bin/fold"));
        let mut text = String::new();
        for id in SEVEN {
            let own = other.iter().find(|(t, _)| *t == id).map(|(_, own)| *own);
            let own = own.unwrap_or(&fold);
            text.push_str(&format!("[programs.{id:?}]\n{own}"));
        }
        fs::write(self.d.programs(), text).unwrap();
    }

    fn call(&self, method: &str, params: Value) -> Result<Value> {
        self.by(&self.person, method, params)
    }

    fn by(&self, person: &Person, method: &str, params: Value) -> Result<Value> {
        grades::nobody_else(|caller| self.d.svc.call(caller, method, params.clone()));
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(person.clone()));
        let result = self.d.svc.call(&caller, method, params);
        assert!(!format!("{result:?}").contains(PRIVATE), "{method}");
        result
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        self.call(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
    }

    fn asked(&self) -> Vec<ConfirmationRequest> {
        std::mem::take(&mut self.person.asked.lock().unwrap())
    }

    fn text(&self, path: &str) -> String {
        fs::read_to_string(self.d.home.join(path)).unwrap()
    }

    fn found(&self) -> Vec<Option<String>> {
        let read = |p: &&str| fs::read_to_string(self.d.home.join(p)).ok();
        FILES.iter().map(read).collect()
    }

    fn files(&self) -> Vec<String> {
        FILES.iter().map(|p| self.text(p)).collect()
    }

    /// (landing, connection) → status.
    fn uses(&self) -> BTreeMap<(String, String), String> {
        let list = self.ok("secret.list", json!({}));
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        let rows = list["uses"].as_array().unwrap().iter();
        rows.map(|u| ((text(&u["target"]), text(&u["entry"])), text(&u["status"])))
            .collect()
    }

    /// Landings a connection is released to.
    fn has(&self, entry: &str) -> BTreeSet<String> {
        let uses = self.uses().into_iter();
        uses.filter(|((_, e), status)| e == entry && status == "granted")
            .map(|((target, _), _)| target)
            .collect()
    }

    fn secret(&self, entry: &str) -> &str {
        match entry {
            "press" => &self.press,
            _ => &self.fold,
        }
    }

    fn grant(&self, target: &str, entry: &str) -> Result<Value> {
        let params = json!({"target": target, "id": self.secret(entry)});
        self.call("secret.grant", params)
    }

    fn release(&self, target: &str, entry: &str) -> Value {
        let done = self.grant(target, entry);
        let done = done.unwrap_or_else(|e| panic!("{target} {entry}: {e} {:?}", e.details));
        assert_eq!(done["status"], "已放行", "{done}");
        done
    }

    /// One release for each place.
    fn release_all(&self) {
        for entry in ["press", "fold"] {
            for target in SEVEN {
                if !["codex", "codex/personal"].contains(&target) {
                    self.release(target, entry);
                }
            }
            assert_eq!(self.has(entry), all(&SEVEN), "{entry}");
        }
    }

    /// Refused for what one place says; nothing is written.
    fn stopped(&self, target: &str, entry: &str) -> Value {
        let before = self.found();
        let e = self.grant(target, entry).unwrap_err();
        assert_eq!(e.code, "blocked", "{e} {:?}", e.details);
        assert_eq!(self.found(), before);
        e.details.unwrap()
    }

    /// Applying and syncing again writes nothing and asks nothing.
    fn settled(&self, targets: &[&str]) {
        let before = self.found();
        self.asked();
        for target in targets {
            let done = self.ok("local.apply", json!({ "target": target }));
            assert_eq!(done["writes"], 0, "{target}: {done}");
        }
        self.d.timed().unwrap();
        assert_eq!(self.asked().len(), 0);
        assert_eq!(self.found(), before);
        let status = self.ok("local.status", json!({}));
        let rows = status["targets"].as_array().unwrap().iter();
        for region in rows.flat_map(|r| r["regions"].as_array().unwrap()) {
            assert_eq!(region["status"], "clean", "{region:#}");
        }
    }

    /// Edit the layout, as another machine would have, and take it in.
    fn layout(&self, edit: impl Fn(&str) -> String) {
        let path = "layouts/default.toml";
        let text = fs::read_to_string(self.d.root().join(path)).unwrap();
        let after = edit(&text);
        assert_ne!(after, text);
        self.d.reviewed(path, &after);
        self.d.timed().unwrap();
    }

    /// One more Codex profile in the layout, not applied yet.
    fn spare(&self) {
        let config = ".codex/spare.config.toml";
        self.d.put(config, "model = \"foil\"\n", 0o644);
        self.layout(|text| profile(text, "spare", true));
    }

    fn accept_all(&self) {
        let waiting = || self.ok("sync.held", json!({}))["held"].clone();
        let mut held = waiting();
        while held != json!([]) {
            let item = held[0]["item"].clone();
            self.ok("sync.decide", json!({"item": item, "decision": "accept"}));
            let left = waiting();
            assert_ne!(left, held, "{item} still waits");
            held = left;
        }
    }
}

fn all(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

/// `~/.claude.json` with `press` as its only connection.
fn account(press: &str) -> String {
    format!("{{\n    \"projects\": {{ \"\\u002ftmp\": {{ \"b\": 1, \"a\": [1,2] }} }},\n    \"mcpServers\": {{\n        \"press\": {press}\n    }},\n\t\"oauthAccount\": \"paper\"\n}}\n")
}

/// A file without the lines of the connections and the blank lines that set them off.
fn others(config: &str) -> String {
    let mut out = String::new();
    let mut ours = false;
    for line in config.lines() {
        if line.starts_with('[') {
            ours = line.starts_with("[mcp_servers");
        }
        if !ours {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.trim_end().to_owned()
}

/// The reported case: with three Codex landings no landing at all could be released.
#[test]
fn one_release_serves_every_landing_that_reads_the_file() {
    let desk = Desk::new();
    let untouched = others(&desk.text(CONFIG));
    let done = desk.release("codex/work", "press");
    assert_eq!(done["targets"], json!(CODEX), "{done}");
    let asked = desk.asked();
    assert_eq!(asked.len(), 1);
    let shown = asked[0].summary.join("\n");
    for id in CODEX {
        assert!(shown.contains(id), "{shown}");
    }
    assert!(shown.contains("这几份配置"), "{shown}");
    assert_eq!(desk.has("press"), all(&CODEX));
    assert_eq!(desk.has("fold"), all(&[]));
    let config = desk.text(CONFIG);
    assert_eq!(config.matches(PRIVATE).count(), 1, "{config}");
    // Asking for another one of them finds it released: nothing is written.
    let again = desk.release("codex", "press");
    assert_eq!(again["receipt"], Value::Null, "{again}");
    assert_eq!(desk.text(CONFIG), config);

    // A file with one reader does not name others.
    desk.asked();
    desk.release("claude-code-work", "press");
    let shown = desk.asked()[0].summary.join("\n");
    assert!(!shown.contains("这几份配置"), "{shown}");
    for target in ["claude-code-personal", "hermes-personal", "hermes-work"] {
        desk.release(target, "press");
    }
    for target in SEVEN {
        desk.release(target, "fold");
    }
    assert_eq!(desk.has("press"), all(&SEVEN));
    assert_eq!(desk.has("fold"), all(&SEVEN));
    for (path, text) in FILES.iter().zip(desk.files()) {
        assert_eq!(text.matches(PRIVATE).count(), 2, "{path}: {text}");
        let mode = fs::metadata(desk.d.home.join(path)).unwrap().permissions();
        assert_eq!(mode.mode() & 0o777, 0o600, "{path}");
    }
    assert_eq!(others(&desk.text(CONFIG)), untouched);
    desk.settled(&SEVEN);
    assert_eq!(desk.has("press"), all(&SEVEN));
}

/// `layouts/default.toml` with or without a Codex profile.
fn profile(text: &str, name: &str, there: bool) -> String {
    let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
    let targets = doc["targets"].as_array_of_tables_mut().unwrap();
    let codex = targets
        .iter()
        .position(|t| t["id"].as_str() == Some("codex"));
    let codex = targets.get_mut(codex.unwrap()).unwrap();
    let profiles = codex["native_profiles"].as_table_like_mut().unwrap();
    match there {
        true => profiles.insert(name, toml_edit::value(name)),
        false => profiles.remove(name),
    };
    doc.to_string()
}

/// A landing that leaves asks nothing again. Coming back, it was not released to: the value is
/// taken out of the file until somebody says so, and that is said before.
#[test]
fn a_landing_that_leaves_needs_no_new_release_and_one_that_returns_does() {
    let desk = Desk::new();
    desk.release_all();
    let config = desk.text(CONFIG);
    let six: Vec<&str> = SEVEN
        .into_iter()
        .filter(|id| *id != "codex/personal")
        .collect();
    let others: Vec<&str> = SEVEN.into_iter().filter(|id| !CODEX.contains(id)).collect();

    desk.layout(|text| profile(text, "personal", false));
    desk.accept_all();
    for entry in ["press", "fold"] {
        assert_eq!(desk.has(entry), all(&six), "{entry}");
    }
    assert_eq!(desk.text(CONFIG), config);
    desk.settled(&six);

    // Back in the layout it takes nothing before it is applied.
    desk.layout(|text| profile(text, "personal", true));
    assert_eq!(desk.text(CONFIG), config);
    assert_eq!(desk.has("press"), all(&six));
    let back = json!({"target": "codex/personal"});
    let plan = desk.ok("local.plan", back.clone());
    desk.asked();
    desk.ok("local.apply", back);
    let words = [
        "连接「press」",
        "codex/personal 也要读它",
        "密钥先收回",
        "再允许一次",
    ];
    let says = |text: String| words.iter().all(|w| text.contains(w));
    assert!(says(plan["manual_steps"].to_string()), "{plan:#}");
    let asked = desk.asked();
    assert!(says(asked[0].summary.join("\n")), "{:?}", asked[0].summary);
    // The landing arrives as a whole, so `fold` is taken back with it.
    assert_eq!(desk.text(CONFIG).matches(PRIVATE).count(), 0);
    for entry in ["press", "fold"] {
        assert_eq!(desk.has(entry), all(&others), "{entry}");
    }
    desk.settled(&SEVEN);

    // Once for all three again.
    for entry in ["press", "fold"] {
        desk.release("codex", entry);
        assert_eq!(desk.has(entry), all(&SEVEN), "{entry}");
    }
    assert_eq!(desk.text(CONFIG).matches(PRIVATE).count(), 2);
    desk.settled(&SEVEN);
}

/// The same for a landing this machine never had, which `local.apply` writes at once.
#[test]
fn a_new_landing_that_reads_a_released_place_waits_for_a_release() {
    let desk = Desk::new();
    desk.release("codex", "press");
    desk.spare();
    let spare = json!({"target": "codex/spare"});
    let plan = desk.ok("local.plan", spare.clone());
    let steps = plan["manual_steps"].to_string();
    for word in ["连接「press」", "codex/spare 也要读它", "再允许一次"] {
        assert!(steps.contains(word), "{word}: {plan:#}");
    }
    assert!(!steps.contains("「fold」"), "{steps}");
    assert_eq!(desk.has("press"), all(&CODEX));
    desk.ok("local.apply", spare.clone());
    assert!(!desk.text(CONFIG).contains(PRIVATE));
    assert_eq!(desk.has("press"), all(&[]));
    let four: BTreeSet<String> = all(&CODEX)
        .into_iter()
        .chain(all(&["codex/spare"]))
        .collect();
    let done = desk.release("codex/spare", "press");
    assert_eq!(done["targets"], json!(four));
    assert_eq!(desk.has("press"), four);
    desk.settled(&[&CODEX[..], &["codex/spare"]].concat());

    // Switched off, it still reads the file: nothing has to be released again, now or later.
    let config = desk.text(CONFIG);
    let local = desk.d.svc.env().paths().local_toml();
    let text = fs::read_to_string(&local).unwrap();
    fs::write(&local, format!("disabled = [\"codex/spare\"]\n{text}")).unwrap();
    desk.d.timed().unwrap();
    assert_eq!(desk.has("press"), all(&CODEX));
    fs::write(&local, text).unwrap();
    desk.d.timed().unwrap();
    assert_eq!(desk.has("press"), four);
    assert_eq!(desk.text(CONFIG), config);
}

/// What cannot be decided stops one place. Everything else is released as before.
#[test]
fn one_place_that_cannot_be_decided_stops_alone() {
    let desk = Desk::new();
    let config = desk.text(CONFIG);
    let edited = config.replace("press.paper.invalid", "elsewhere.paper.invalid");
    assert_ne!(edited, config);
    fs::write(desk.d.home.join(CONFIG), &edited).unwrap();
    for target in CODEX {
        let why = desk.stopped(target, "press");
        assert_eq!(why["reason"], "native_changed", "{why}");
        assert_eq!(why["targets"], json!(CODEX), "{why}");
        // Which landing, which connection, where, and what to do.
        let e = desk.grant(target, "press").unwrap_err().message;
        for word in [target, "「press」", "/.codex/config.toml", "先选好留哪一份"] {
            assert!(e.contains(word), "{word}: {e}");
        }
        assert_eq!(
            why["next"],
            "local.reclaim_preview for this target and path"
        );
    }
    // One that takes no such secret, and one that is not here.
    let id = desk.secret("press").to_owned();
    let none = json!({"target": "hermes-work", "id": id, "entry": "fold"});
    let e = desk.call("secret.grant", none).unwrap_err();
    assert!(e.message.contains("配置 hermes-work 没有用到密钥"), "{e}");
    assert_eq!(e.details.unwrap()["reason"], "no_route");
    let gone = json!({"target": "hermes-old", "id": id});
    let e = desk.call("secret.grant", gone).unwrap_err();
    assert!(e.message.contains("这台电脑没选配置 hermes-old"), "{e}");
    // The other connection of the same file, and every other file.
    desk.release("codex/personal", "fold");
    desk.release("claude-code-work", "press");
    desk.release("hermes-personal", "press");
    let now = desk.text(CONFIG);
    assert_eq!(now.matches(PRIVATE).count(), 1);
    assert!(now.contains("elsewhere.paper.invalid"));
    assert_eq!(desk.has("fold"), all(&CODEX));
    assert_eq!(
        desk.has("press"),
        all(&["claude-code-work", "hermes-personal"])
    );
    // Put back by hand it can be released, and nothing else was lost.
    fs::write(
        desk.d.home.join(CONFIG),
        now.replace("elsewhere.paper.invalid", "press.paper.invalid"),
    )
    .unwrap();
    desk.release("codex", "press");
    assert_eq!(desk.text(CONFIG).matches(PRIVATE).count(), 2);
    assert_eq!(desk.has("fold"), all(&CODEX));

    // An edit of a released place takes the release back there and nowhere else.
    let text = desk.text(ACCOUNT);
    fs::write(
        desk.d.home.join(ACCOUNT),
        text.replace("press.paper.invalid", "elsewhere.paper.invalid"),
    )
    .unwrap();
    assert_eq!(
        desk.has("press"),
        all(&["codex", "codex/personal", "codex/work", "hermes-personal"])
    );
}

/// One file holds one program, address and variable for all of them.
#[test]
fn landings_that_want_something_else_at_one_place_are_told_what() {
    let desk = Desk::new();
    let other = desk.d.put("bin/other", "#!/bin/sh\n", 0o700);
    let other = format!("fold-mcp = {other:?}\n");
    let variable = |id: &str, secret: &str| {
        let programs = desk.d.programs();
        let text = fs::read_to_string(&programs).unwrap();
        fs::write(
            programs,
            format!("{text}[variables.{id:?}]\n{secret:?} = \"DESK_TOKEN\"\n"),
        )
        .unwrap();
    };

    desk.map(&[("codex/work", other.as_str())]);
    for target in CODEX {
        let why = desk.stopped(target, "fold");
        assert_eq!(why["reason"], "readers_differ", "{why}");
        assert_eq!(why["targets"], json!(CODEX), "{why}");
        let differs = why["differs"].to_string();
        for word in [
            "命令",
            "codex/work 是",
            "bin/other",
            "codex/personal 是",
            "bin/fold",
        ] {
            assert!(differs.contains(word), "{word}: {differs}");
        }
    }
    // Nobody said what the name stands for to one of them.
    desk.map(&[("codex/work", "")]);
    let why = desk.stopped("codex", "fold");
    assert_eq!(why["reason"], "program_not_mapped", "{why}");
    assert_eq!(why["target"], "codex/work", "{why}");
    assert_eq!(why["command"], "fold-mcp", "{why}");
    // One that takes the value from a variable, and two that would have it in the file.
    desk.map(&[]);
    variable("codex/personal", &desk.press);
    let why = desk.stopped("codex", "press");
    assert_eq!(why["reason"], "readers_differ", "{why}");
    assert!(why["differs"].to_string().contains("DESK_TOKEN"), "{why}");
    desk.release("codex", "fold");
    for target in ["claude-code-work", "claude-code-personal", "hermes-work"] {
        desk.release(target, "press");
        desk.release(target, "fold");
    }
    // Agreed, only the name is written, for all three.
    for id in ["codex", "codex/work"] {
        variable(id, &desk.press);
    }
    desk.release("codex/work", "press");
    let config = desk.text(CONFIG);
    assert!(config.contains("DESK_TOKEN"), "{config}");
    assert_eq!(config.matches(PRIVATE).count(), 1, "{config}");
    assert!(desk.has("press").is_superset(&all(&CODEX)));
}

/// Who reads the place, and what each of them would start or take from a variable, is part of
/// what is confirmed for all of them.
#[test]
fn readers_programs_and_variables_that_change_while_confirming_stop_the_release() {
    let desk = Desk::new();
    let stale = |entry: &str, happens: Arc<dyn Fn() + Send + Sync>| {
        let person = Person {
            meanwhile: Some(happens),
            ..Default::default()
        };
        let params = json!({"target": "codex", "id": desk.secret(entry)});
        let e = desk.by(&person, "secret.grant", params).unwrap_err();
        assert_eq!(e.code, "confirmation_stale", "{e} {:?}", e.details);
        assert!(!format!("{e:?}").contains("DESK_TOKEN"), "{e:?}");
        assert!(!desk.text(CONFIG).contains(PRIVATE));
        assert_eq!(desk.has(entry), all(&[]));
    };
    let programs = desk.d.programs();
    let text = fs::read_to_string(&programs).unwrap();
    let put = |text: String| -> Arc<dyn Fn() + Send + Sync> {
        let programs = programs.clone();
        Arc::new(move || fs::write(&programs, &text).unwrap())
    };
    // Of another reader than the landing that was named, and of all of them.
    let other = desk.d.put("bin/other", "#!/bin/sh\n", 0o700);
    let fold = desk.d.home.join("bin/fold");
    let table = |path: &Path| format!("[programs.\"codex/work\"]\nfold-mcp = {path:?}");
    assert!(text.contains(&table(&fold)));
    let variable = |id: &str| format!("[variables.{id:?}]\n{:?} = \"DESK_TOKEN\"\n", desk.press);
    stale("fold", put(text.replace(&table(&fold), &table(&other))));
    put(text.clone())();
    stale("press", put(text.clone() + &variable("codex/work")));
    put(text.clone())();
    stale("press", put(text.clone() + &CODEX.map(variable).concat()));
    put(text)();

    // Another terminal applies a new landing that reads the file.
    desk.spare();
    let home = desk.d.home.clone();
    let apply = move || {
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(Yes));
        let apply = json!({"target": "codex/spare"});
        let done = Service::new(env).call(&caller, "local.apply", apply);
        done.unwrap();
    };
    stale("press", Arc::new(apply));
    let done = desk.release("codex", "press");
    let four = [&CODEX[..2], &["codex/spare"], &CODEX[2..]].concat();
    assert_eq!(done["targets"], json!(four));
}

/// Releasing, applying again and rolling back leave the rest of every file as it is spelled:
/// byte for byte, whatever wrote it.
#[test]
fn a_release_and_its_rollback_change_nothing_but_the_connection() {
    let desk = Desk::new();
    let taken = desk.files();
    // What is not Continuo's survived the takeover as it was.
    let account = account("");
    let (head, tail) = account.split_once("\"mcpServers\"").unwrap();
    let tail = tail.split_once('}').unwrap().1;
    let now = &taken[0];
    assert!(now.starts_with(head) && now.ends_with(tail), "{now}");
    for part in HERMES.split_inclusive('\n') {
        assert!(taken[3].contains(part), "{part}: {}", taken[3]);
    }
    // The files as they are, with the secret in place of its name.
    let handle = format!("${{secret:{}}}", desk.press);
    let filled = |texts: &[String]| -> Vec<String> {
        texts.iter().map(|t| t.replace(&handle, PRIVATE)).collect()
    };
    for target in SEVEN {
        desk.release(target, "press");
    }
    let mut now = desk.files();
    // Continuo made this one, and spelled the connection out then.
    let parse = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    let made = now.remove(1);
    let mut wanted = filled(&taken);
    assert_eq!(parse(&made), parse(&wanted.remove(1)));
    assert_eq!(now, wanted);
    desk.settled(&SEVEN);

    // The agent spells its own file anew: nothing in it changed, so nothing is written.
    let doc: Value = serde_json::from_str(&desk.text(ACCOUNT)).unwrap();
    let pretty = serde_json::to_string_pretty(&doc).unwrap();
    fs::write(desk.d.home.join(ACCOUNT), &pretty).unwrap();
    desk.settled(&SEVEN);
    assert_eq!(desk.text(ACCOUNT), pretty);
    fs::write(desk.d.home.join(ACCOUNT), &filled(&taken)[0]).unwrap();

    // The connection beside it is released, and that release is taken back.
    let bare = |texts: Vec<String>| -> Vec<String> {
        texts.iter().map(|t| t.replace(PRIVATE, &handle)).collect()
    };
    for target in ["claude-code-work", "codex/work", "hermes-work"] {
        let before = desk.files();
        let done = desk.release(target, "fold");
        assert!(desk.has("fold").contains(target));
        assert_ne!(desk.files(), before);
        desk.ok("local.rollback", json!({"receipt": done["receipt"]}));
        assert_eq!(bare(desk.files()), bare(before), "{target}");
        assert_eq!(desk.has("fold"), all(&[]), "{target}");
    }
}

/// Going back to before the takeover gives every agent what it had, whatever was released since.
#[test]
fn a_takeover_reverts_with_its_releases() {
    let desk = Desk::new();
    desk.release_all();
    let batch = json!({ "batch": desk.batch });
    let shown = desk.ok("local.takeover_revert_preview", batch.clone());
    assert_eq!(shown["external_conflicts"], json!([]), "{shown:#}");
    desk.ok("local.takeover_revert", batch);
    assert!(desk.found() == desk.original);
    assert_eq!(desk.has("press"), all(&[]));
}

/// Taking over again keeps what was released; going back gives every agent what it had.
#[test]
fn a_second_takeover_keeps_what_was_released() {
    let desk = Desk::new();
    desk.release_all();
    let released = desk.files();
    let again = desk.ok("local.takeover_preview", json!({}));
    let done = desk.ok("local.takeover", json!({"plan": again["plan"]}));
    assert_eq!(desk.files(), released);
    for entry in ["press", "fold"] {
        assert_eq!(desk.has(entry), all(&SEVEN), "{entry}");
    }
    desk.settled(&SEVEN);
    // Back to what was there before anything was taken over, one batch at a time.
    for batch in [&done["batch_id"], &desk.batch] {
        let shown = desk.ok("local.takeover_revert_preview", json!({ "batch": batch }));
        assert_eq!(shown["external_conflicts"], json!([]), "{shown:#}");
        desk.ok("local.takeover_revert", json!({ "batch": batch }));
        let had = match batch == &desk.batch {
            true => desk.original.clone(),
            false => released.iter().cloned().map(Some).collect(),
        };
        assert!(desk.found() == had, "{batch}");
    }
    assert_eq!(desk.has("press"), all(&[]));
}

/// A layout without Codex takes both connections out of its file once, for all three landings,
/// and nothing else. Coming back they are written by name.
#[test]
fn a_released_place_leaves_with_the_last_landing_that_reads_it() {
    let desk = Desk::new();
    let around = others(&desk.text(CONFIG));
    desk.release_all();
    let text = fs::read_to_string(desk.d.root().join("layouts/default.toml")).unwrap();
    let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
    let targets = doc["targets"].as_array_of_tables_mut().unwrap();
    targets.retain(|t| t["id"].as_str() != Some("codex"));
    desk.d.reviewed("layouts/desk.toml", &doc.to_string());
    desk.d.timed().unwrap();
    assert_eq!(desk.has("press"), all(&SEVEN));
    let switch = |to: &str| {
        let preview = desk.ok("layout.preview_switch", json!({ "layout": to }));
        let plan = preview["digest"].clone();
        desk.ok("layout.select", json!({"layout": to, "plan": plan}));
        desk.accept_all();
    };
    let files = desk.files();
    switch("desk");
    let config = desk.text(CONFIG);
    assert!(!config.contains("mcp_servers"), "{config}");
    assert_eq!(others(&config), around);
    for (n, path) in FILES.iter().enumerate().filter(|(_, p)| **p != CONFIG) {
        assert_eq!(desk.text(path), files[n], "{path}");
    }
    switch("default");
    for target in CODEX {
        desk.ok("local.apply", json!({ "target": target }));
    }
    let config = desk.text(CONFIG);
    assert!(config.contains("[mcp_servers.press]"), "{config}");
    assert!(!config.contains(PRIVATE), "{config}");
    // Another layout asks for every release again, as it always did.
    desk.release_all();
    desk.settled(&SEVEN);
}

/// The old release result says 已放行. The on-disk record only contains bound inputs, no prose.
/// Reopen the service and verify both the exact reader set and invalidation on a real change.
#[test]
fn old_words_do_not_invalidate_or_extend_a_recorded_grant() {
    let mut desk = Desk::new();
    let done = desk.release("codex/work", "fold");
    assert_eq!(done["status"], "已放行");
    let path = desk.d.svc.env().paths().config_dir().join("grants.json");
    let record = fs::read(&path).unwrap();
    let home = &desk.d.home;
    let env = ServiceEnv::new(home.clone(), LegacyDirs::new(home, None)).unwrap();
    desk.d.svc = Service::new(env);
    assert_eq!(desk.has("fold"), all(&CODEX));
    assert!(desk.has("press").is_empty());
    desk.settled(&CODEX);
    assert_eq!(fs::read(&path).unwrap(), record);
    desk.d.put("bin/fold", "fictional upgrade", 0o700);
    assert!(desk.has("fold").is_empty());
}
