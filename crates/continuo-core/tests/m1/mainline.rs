//! G1: one person, two machines, from the first import to an edit coming back.
use crate::{
    lab::{git, Machine, Pair, SOURCE, TOKEN},
    record::{changed, Case, Node, Tree},
    secrets,
};
use serde_json::{json, Value};
use std::{fs, os::unix::fs::symlink};

const RULES: &str = "Label every folder.\nWrite the test first.\n";
const WORK: &str = "Use the blue swatches.\nTrim before noon.\n";
const PERSONAL: &str = "Sort by travel date.\n";
const FOLD: &str = "---\nname: fold\ndescription: Fold a paper crane\n---\nFold once, then run scripts/crease.sh.\n";
const CREASE: &str = "#!/bin/sh\necho crease\n";
const CRANE: &str =
    "---\nname: crane\ndescription: Hang the finished crane\n---\nUse a cotton thread.\n";

/// The instructions earlier tools had left in the agents of the first machine.
fn texts(pair: &Pair) {
    let a = &pair.a;
    let rules = format!("<!-- my-skills:rules:start -->\n{RULES}<!-- my-skills:rules:end -->\n");
    a.put(".claude/CLAUDE.md", &format!("{rules}{WORK}"));
    a.put(".claude-personal/CLAUDE.md", &format!("{rules}{PERSONAL}"));
    a.put(".codex/AGENTS.md", RULES);
    a.put(".hermes/SOUL.md", &format!("{rules}{WORK}"));
    a.put(
        ".hermes/profiles/mambo/SOUL.md",
        &format!("{rules}{PERSONAL}"),
    );
}

/// The instructions, two skills and a connection.
fn furnish(pair: &Pair) {
    texts(pair);
    let a = &pair.a;
    // A skill of the person's own, with a script.
    a.put(".claude/skills/fold/SKILL.md", FOLD);
    a.put(".claude/skills/fold/scripts/crease.sh", CREASE);
    executable(a, ".claude/skills/fold/scripts/crease.sh");
    // A third-party one, linked from a checkout.
    a.put("hub/.skills-vendor/crane/skills/crane/SKILL.md", CRANE);
    let checkout = a.home.join("hub/.skills-vendor/crane");
    git(&checkout, &["init", "--template=", "--initial-branch=main"]);
    git(&checkout, &["remote", "add", "origin", SOURCE]);
    git(&checkout, &["add", "--", "."]);
    git(&checkout, &["commit", "-m", "first"]);
    let source = pair.source();
    git(
        &checkout,
        &["push", source.to_str().unwrap(), "HEAD:refs/heads/main"],
    );
    a.put(
        "hub/skills.external.json",
        &json!({"skills": {"crane": {"repo": SOURCE, "branch": "main", "license": "MIT",
            "path": {"claude": "skills/crane"}}}})
        .to_string(),
    );
    symlink(
        checkout.join("skills/crane"),
        a.home.join(".claude/skills/crane"),
    )
    .unwrap();
    // A connection with a credential.
    a.put(
        ".claude.json",
        &format!(
            "{{\n  \"oauthAccount\": \"paper\",\n  \"projects\": {{}},\n  \"mcpServers\": {{\n    \"press\": {{\n      \"type\": \"http\",\n      \"url\": \"https://press.paper.invalid/mcp\",\n      \"headers\": {{ \"Authorization\": \"Bearer {TOKEN}\" }}\n    }}\n  }}\n}}\n"
        ),
    );
}

fn executable(m: &Machine, path: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(m.home.join(path), fs::Permissions::from_mode(0o755)).unwrap();
}

/// What the wizard sends for the seven landings of the first machine.
fn sources() -> Value {
    json!([
        {"agent": "claude-code", "root": "~/.claude", "persona": "work"},
        {"agent": "claude-code", "root": "~/.claude-personal", "persona": "personal"},
        {"agent": "codex", "root": "~/.codex"},
        {"agent": "codex", "root": "~/.codex", "native_profile": "work"},
        {"agent": "codex", "root": "~/.codex", "native_profile": "personal"},
        {"agent": "hermes", "root": "~/.hermes", "persona": "work"},
        {"agent": "hermes", "root": "~/.hermes", "native_profile": "mambo", "persona": "personal"}
    ])
}

/// The first machine from what earlier tools left to every agent reading the library, the
/// credential released. `codex`: whether Codex gets the connection too.
fn first_machine(case: &mut Case, pair: &Pair, codex: bool) -> Library {
    let a = &pair.a;
    furnish(pair);
    let original = a.agents();

    connect(pair);
    import(a, &original);
    let preview = a.ok("local.takeover_preview", json!({}));
    case.fact(
        "A: nothing stands in the way",
        json!([]),
        preview["blockers"].clone(),
    );
    a.asked();
    let taken = a.ok("local.takeover", json!({"plan": preview["plan"]}));
    case.fact(
        "A: one confirmation for all of it",
        json!(1),
        json!(a.asked().len()),
    );
    case.receipt("A: takeover", &taken["batch_id"]);
    let mut now = Library {
        rules: RULES,
        work: WORK,
        personal: PERSONAL,
        crease: CREASE,
        credential: "${secret:unknown}".into(),
        codex: true,
    };
    let secret = a.ok("secret.list", json!({}))["uses"][0]["id"].clone();
    now.credential = format!("${{secret:{}}}", secret.as_str().unwrap());
    case.tree("A: after the takeover", &now.agents(DESK), &a.agents());
    if !codex {
        let press = a.ok("library.read", json!({"kind": "mcp", "id": "press"}));
        let text = press["content"].as_str().unwrap();
        let text = format!("{text}\n[targets]\nexclude = [\"codex\"]\n");
        write(a, "mcp", "press", None, &text);
        accept(a);
        // A credential is released from what is published.
        a.ok("sync.run", json!({}));
        now.codex = false;
        case.tree("A: Codex goes without it", &now.agents(DESK), &a.agents());
    }
    grant(a);
    now.credential = TOKEN.into();
    case.tree(
        "A: the credential is released",
        &now.agents(DESK),
        &a.agents(),
    );
    now
}

/// All profiles of Codex read the one `config.toml`, so a connection there has three readers.
#[test]
#[ignore = "P9 in docs/acceptance-m1.md: no landing at all gets the credential then"]
fn a_credential_is_released_to_a_file_several_landings_read() {
    let mut case = Case::new("G1-shared");
    let pair = Pair::new();
    first_machine(&mut case, &pair, true);
    still(&mut case, "A", &pair.a);
}

#[test]
fn a_library_goes_to_a_second_machine_and_an_edit_comes_back() {
    let mut case = Case::new("G1");
    let pair = Pair::new();
    let (a, b) = (&pair.a, &pair.b);
    let mut now = first_machine(&mut case, &pair, false);

    now.rules = "Label every folder twice.\n";
    write(a, "note", "rules", None, now.rules);
    a.ok("sync.run", json!({}));
    case.tree(
        "A: an edit reaches its agents",
        &now.agents(DESK),
        &a.agents(),
    );
    still(&mut case, "A", a);

    // Nothing but the address and the passphrase goes to the second machine.
    b.ok(
        "repo.join",
        json!({"device": "travel", "repo": "~/library", "remote": pair.remote}),
    );
    b.ok("device.setup", json!({"backend": "file"}));
    b.ok("recovery.create", json!({}));
    b.ok("sync.run", json!({}));
    let switch = b.ok("layout.preview_switch", json!({"layout": "default"}));
    b.ok(
        "layout.select",
        json!({"layout": "default", "plan": switch["digest"]}),
    );
    for target in LANDINGS {
        let done = b.ok("local.apply", json!({"target": target}));
        case.receipt(&format!("B: apply {target}"), &done["receipt"]);
    }
    grant(b);
    case.tree("B: restored", &now.agents(TRAVEL), &b.agents());
    still(&mut case, "B", b);

    // The first machine learns who else can read the secrets now.
    let waits = a.call("sync.run", json!({}));
    let error = case.refused("A: a new recipient is confirmed first", "blocked", waits);
    let generation = error.details.unwrap()["generation"].clone();
    a.ok(
        "device.confirm_recipient",
        json!({"generation": generation}),
    );

    now.work = "Use the red swatches.\n";
    write(b, "note", "work-instructions", None, now.work);
    b.ok("sync.run", json!({}));
    case.tree("B: its own edit", &now.agents(TRAVEL), &b.agents());
    a.alone();
    case.tree(
        "A: the edit of B arrives by itself",
        &now.agents(DESK),
        &a.agents(),
    );
    case.fact("both see the same tip", json!(head(b)), json!(head(a)));

    if TOGETHER {
        script(&mut case, &pair, &mut now);
    }
    secrets::sweep(&pair);
}

/// A script does not arrive by itself: the agents of A keep reading the old one.
fn script(case: &mut Case, pair: &Pair, now: &mut Library) {
    let (a, b) = (&pair.a, &pair.b);
    let old = now.agents(DESK);
    now.crease = "#!/bin/sh\necho crease twice\n";
    write(b, "skill", "fold", Some("scripts/crease.sh"), now.crease);
    b.ok("sync.run", json!({}));
    accept(b);
    case.tree(
        "B: a script it changed itself",
        &now.agents(TRAVEL),
        &b.agents(),
    );
    a.alone();
    case.tree("A: the script waits", &old, &a.agents());
    accept(a);
    case.tree("A: the script is accepted", &now.agents(DESK), &a.agents());
    still(case, "A", a);
    still(case, "B", b);
    case.fact(
        "the repository has it all",
        json!(head(a)),
        json!(pair.published()),
    );
}

const LANDINGS: [&str; 7] = [
    "claude-code-work",
    "claude-code-personal",
    "codex",
    "codex/work",
    "codex/personal",
    "hermes-work",
    "hermes-personal",
];

/// A new library on the first machine, in the private repository, with a device key and a
/// recovery passphrase.
fn connect(pair: &Pair) {
    let a = &pair.a;
    a.ok(
        "repo.init",
        json!({"device": "desk", "repo": "~/library", "remote": pair.remote}),
    );
    a.ok("sync.run", json!({}));
    a.ok("device.setup", json!({"backend": "file"}));
    a.ok("recovery.create", json!({}));
}

fn head(m: &Machine) -> String {
    m.ok("sync.status", json!({}))["head"]
        .as_str()
        .unwrap()
        .into()
}

/// Everything found is imported: the shared things for all, one text for each use, the text of
/// the private use encrypted, and so is the credential. The agents are only read.
fn import(a: &Machine, original: &Tree) {
    let mut params = json!({"sources": sources()});
    let found = a.ok("import.batch_preview", params.clone());
    if let Some(crane) = item(&found, "crane") {
        params["vendors"] = json!([{
            "id": "crane",
            "manifest": crane["external"]["manifest"],
            "sources": [{"agent": "claude-code", "path": crane["external"]["path"]}],
        }]);
    }
    let found = a.ok("import.batch_preview", params.clone());
    let mut choices = json!({});
    for (id, set) in [
        ("rules", "common"),
        ("work-instructions", "work"),
        ("personal-instructions", "personal"),
        ("fold", "common"),
        ("crane", "common"),
        ("press", "common"),
    ] {
        let Some(row) = item(&found, id) else {
            continue;
        };
        let mut choice = json!({"id": id, "set": set, "encrypt": id == "personal-instructions"});
        for secret in row["secrets"].as_array().unwrap() {
            choice["secrets"][secret["key"].as_str().unwrap()] = json!("encrypted");
        }
        choices[row["key"].as_str().unwrap()] = choice;
    }
    params["choices"] = choices;
    let preview = a.ok("import.batch_preview", params.clone());
    params["preview"] = preview["digest"].clone();
    let done = a.ok("import.batch_commit", params);
    assert_eq!(done["published"], true, "{done}");
    assert_eq!(changed(original, &a.agents()), [""; 0]);
}

/// Release the credential to every landing that asks for it.
fn grant(m: &Machine) {
    let uses = m.ok("secret.list", json!({}))["uses"].clone();
    assert!(
        uses.as_array()
            .unwrap()
            .iter()
            .all(|u| u["status"] == "pending"),
        "{uses:#}"
    );
    for a_use in uses.as_array().unwrap() {
        m.ok(
            "secret.grant",
            json!({"id": a_use["id"], "target": a_use["target"]}),
        );
    }
}

/// Edit an entry the way the Library page does.
fn write(m: &Machine, kind: &str, id: &str, path: Option<&str>, content: &str) {
    let version = m.ok("library.read", json!({"kind": kind, "id": id}))["version"].clone();
    let mut params = json!({"kind": kind, "id": id, "content": content, "expected": version});
    if let Some(path) = path {
        params["path"] = json!(path);
        params["executable"] = json!(true);
    }
    m.ok("library.write", params);
}

/// Accept everything that waits. One answer may settle several landings that read one place.
fn accept(m: &Machine) {
    let waiting = || m.ok("sync.held", json!({}))["held"].clone();
    let mut held = waiting();
    assert_ne!(held, json!([]), "nothing waits");
    while held != json!([]) {
        let item = held[0]["item"].clone();
        m.ok("sync.decide", json!({"item": item, "decision": "accept"}));
        let left = waiting();
        assert_ne!(left, held, "{item} was accepted and still waits");
        held = left;
    }
}

/// Applying and syncing again writes nothing.
fn still(case: &mut Case, name: &str, m: &Machine) {
    let before = m.agents();
    let writes: Vec<_> = LANDINGS
        .iter()
        .map(|target| m.ok("local.apply", json!({"target": target}))["writes"].clone())
        .collect();
    case.fact(
        &format!("{name}: applied again"),
        json!(vec![0; 7]),
        json!(writes),
    );
    m.alone();
    case.tree(&format!("{name}: synced again"), &before, &m.agents());
}

/// Permissions of `~/.claude/skills`: the first machine had it, the second got it.
const DESK: u32 = 0o755;
const TRAVEL: u32 = 0o700;

/// P11 in docs/acceptance-m1.md: releasing a credential spells the whole JSON file anew and
/// sorts its keys. `false` is how it has to be; remove this with the fix.
const P11: bool = true;

/// Whether one answer settles a skill three landings of Codex read. It comes with
/// `m1-files-fixes` (677e095); remove this with that merge.
const TOGETHER: bool = false;

/// What the library says, and from that every file of the three agents.
struct Library {
    rules: &'static str,
    work: &'static str,
    personal: &'static str,
    crease: &'static str,
    /// In the header of the connection: the secret, or its name until it is released.
    credential: String,
    /// Codex has the connection too.
    codex: bool,
}

impl Library {
    fn agents(&self, skills: u32) -> Tree {
        let mut tree = Tree::new();
        let mut file = |path: &str, text: String, mode: u32| {
            tree.insert(format!("~/{path}"), Node::File(text.into_bytes(), mode));
        };
        let note = |id: &str, text: &str| format!("<!-- continuo:note {id} -->\n{text}");
        let block = |own: Option<String>| {
            let own = own.map(|own| format!("\n{own}")).unwrap_or_default();
            let rules = note("rules", self.rules);
            format!("<!-- continuo:start -->\n{rules}{own}<!-- continuo:end -->\n")
        };
        let work = note("work-instructions", self.work);
        let personal = note("personal-instructions", self.personal);
        file(".claude/CLAUDE.md", block(Some(work.clone())), 0o644);
        file(
            ".claude-personal/CLAUDE.md",
            block(Some(personal.clone())),
            0o600,
        );
        file(".codex/AGENTS.md", block(None), 0o644);
        file(".hermes/SOUL.md", block(Some(work.clone())), 0o644);
        file(
            ".hermes/profiles/mambo/SOUL.md",
            block(Some(personal.clone())),
            0o600,
        );
        let own = |model: &str, text: &str| {
            format!("model = \"{model}\"\ndeveloper_instructions = \"\"\"\n{text}\"\"\"\n")
        };
        file(".codex/work.config.toml", own("card", &work), 0o644);
        file(
            ".codex/personal.config.toml",
            own("tissue", &personal),
            0o600,
        );

        // The connection, beside what is not Continuo's.
        let released = !self.credential.starts_with('$');
        let mode = if released { 0o600 } else { 0o644 };
        let bearer = format!("Bearer {}", self.credential);
        let url = "https://press.paper.invalid/mcp";
        let compact =
            format!(r#"{{"headers":{{"Authorization":"{bearer}"}},"type":"http","url":"{url}"}}"#);
        let spelled = format!(
            r#"{{
      "headers": {{
        "Authorization": "{bearer}"
      }},
      "type": "http",
      "url": "{url}"
    }}"#
        );
        // Replaced where it stood on the first machine, put in front on the second.
        let beside = "\n  \"oauthAccount\": \"paper\",\n  \"projects\": {}";
        let account = if released && P11 {
            format!("{{\n  \"mcpServers\": {{\n    \"press\": {spelled}\n  }},{beside}\n}}\n")
        } else if skills == DESK {
            format!("{{{beside},\n  \"mcpServers\": {{\n    \"press\": {compact}\n  }}\n}}\n")
        } else {
            format!("{{\"mcpServers\":{{\"press\":{compact}}},{beside}\n}}\n")
        };
        file(".claude.json", account, mode);
        // A file Continuo made: spelled out, until a credential replaces the connection.
        let press = if released && !P11 { compact } else { spelled };
        file(
            ".claude-personal/.claude.json",
            format!("{{\n  \"mcpServers\": {{\n    \"press\": {press}\n  }}\n}}\n"),
            mode,
        );
        let press = match self.codex {
            true => format!("\n[mcp_servers.press]\nurl = \"{url}\"\n\n[mcp_servers.press.http_headers]\nAuthorization = \"{bearer}\"\n"),
            false => String::new(),
        };
        let mode_codex = if self.codex { mode } else { 0o644 };
        file(
            ".codex/config.toml",
            format!("model = \"paper\"\n{press}"),
            mode_codex,
        );
        for (home, model) in [(".hermes", "paper"), (".hermes/profiles/mambo", "tissue")] {
            file(
                &format!("{home}/config.yaml"),
                format!("model: {model}\nmcp_servers:\n  press:\n    enabled: true\n    headers:\n      Authorization: {bearer}\n    url: {url}\n"),
                mode,
            );
        }

        // The skills: links into the library, copies for Hermes.
        for place in [
            ".claude/skills",
            ".claude-personal/skills",
            ".agents/skills",
            ".hermes/skills",
            ".hermes/profiles/mambo/skills",
        ] {
            file(&format!("{place}/fold/SKILL.md"), FOLD.into(), 0o644);
            file(
                &format!("{place}/fold/scripts/crease.sh"),
                self.crease.into(),
                0o755,
            );
            file(&format!("{place}/crane/SKILL.md"), CRANE.into(), 0o644);
        }

        // Nothing here is Continuo's.
        file(".claude/settings.json", "{}\n".into(), 0o644);
        file(".claude-personal/settings.json", "{}\n".into(), 0o644);
        file(".hermes/hermes-agent/VERSION", "0.22.5\n".into(), 0o644);
        file(".continuo/sentinel.txt", "0.7 data\n".into(), 0o644);
        for (path, mode) in [
            (".agents", 0o700),
            (".agents/skills", 0o700),
            (".claude", 0o755),
            (".claude/skills", skills),
            (".claude-personal", 0o755),
            (".claude-personal/skills", 0o700),
            (".codex", 0o755),
            (".continuo", 0o755),
            (".hermes", 0o755),
            (".hermes/hermes-agent", 0o755),
            (".hermes/profiles", 0o755),
            (".hermes/profiles/mambo", 0o755),
            (".hermes/skills", 0o700),
            (".hermes/skills/fold", 0o700),
            (".hermes/skills/fold/scripts", 0o700),
            (".hermes/skills/crane", 0o700),
            (".hermes/profiles/mambo/skills", 0o700),
            (".hermes/profiles/mambo/skills/fold", 0o700),
            (".hermes/profiles/mambo/skills/fold/scripts", 0o700),
            (".hermes/profiles/mambo/skills/crane", 0o700),
        ] {
            tree.insert(format!("~/{path}"), Node::Dir(mode));
        }
        for place in [
            ".claude/skills",
            ".claude-personal/skills",
            ".agents/skills",
        ] {
            for (id, to) in [("fold", "skills/fold"), ("crane", "vendor/crane/default")] {
                let to = Node::Link(format!("~/library/{to}"));
                tree.insert(format!("~/{place}/{id}"), to);
            }
            tree.insert(format!("~/{place}/fold/scripts"), Node::Dir(0o755));
        }
        tree
    }
}

fn item<'a>(found: &'a Value, id: &str) -> Option<&'a Value> {
    let items = found["items"].as_array().unwrap();
    let mut rows = items.iter().filter(|i| i["id"] == id);
    let row = rows.next();
    assert!(rows.next().is_none(), "{id} twice in {found:#}");
    row
}

/// Whoever does not take over yet keeps the agents as they are, and the library works meanwhile.
fn waits_for_the_takeover(id: &'static str, furnish: fn(&Pair)) {
    let mut case = Case::new(id);
    let pair = Pair::new();
    let a = &pair.a;
    furnish(&pair);
    let original = a.agents();
    connect(&pair);
    import(a, &original);
    for (step, text) in [
        ("imported", None),
        ("edited", Some("Label every folder twice.\n")),
    ] {
        if let Some(text) = text {
            write(a, "note", "rules", None, text);
        }
        a.alone();
        case.tree(
            &format!("{step}: the agents are as they were"),
            &original,
            &a.agents(),
        );
        let preview = a.ok("local.takeover_preview", json!({}));
        case.fact(
            &format!("{step}: it can still be taken over"),
            json!([true, []]),
            json!([preview["ready"], preview["blockers"]]),
        );
    }
}

#[test]
#[ignore = "P10 in docs/acceptance-m1.md: the scheduled round writes into the files, so everything is read twice"]
fn texts_wait_for_the_takeover() {
    waits_for_the_takeover("G1-waiting-texts", texts);
}

#[test]
#[ignore = "P10 in docs/acceptance-m1.md: every round fails, and after an edit the takeover does too"]
fn skills_wait_for_the_takeover() {
    waits_for_the_takeover("G1-waiting-skills", furnish);
}
