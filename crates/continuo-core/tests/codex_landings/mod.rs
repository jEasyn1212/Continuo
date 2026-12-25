//! Seven landings of one library (§12.19): two Claude Code directories, one Codex home with its
//! shared root and two profiles, two Hermes profiles. Each is applied by itself, as the This
//! Machine page does, then the library is edited: what `library.preview` says is what the
//! round does.
use super::*;

mod at_once;
mod away;
mod copies;
mod decide;
mod doors;
mod files;
mod first;
mod halfway;
mod heads;
mod hints;
mod install;
mod leaves;
mod listing;
mod loads;
mod one_code;
mod permissions;
mod returns;
mod rollback;
mod standing;
mod whole;

const HOUSE: &str = "Write the test first.\nLabel every folder.\n";
const DESK: &str = "Use the blue swatches.\nTrim before noon.\n";
const TRIP: &str = "Sort by travel date.\n";
const LANDINGS: [&str; 7] = [
    "claude-desk",
    "claude-trip",
    "codex",
    "codex/work",
    "codex/personal",
    "hermes-desk",
    "hermes-trip",
];
/// Where the shared text ends up: three Codex landings read one file.
const SHARED: [&str; 5] = [
    ".claude-desk/CLAUDE.md",
    ".claude-trip/CLAUDE.md",
    ".codex/AGENTS.md",
    ".hermes/SOUL.md",
    ".hermes/profiles/postcards/SOUL.md",
];
const LAYOUT: &str = r#"title = "Paper house"

[[targets]]
id = "claude-desk"
agent = "claude-code"
home = "~/.claude-desk"
set = "work"

[[targets]]
id = "claude-trip"
agent = "claude-code"
home = "~/.claude-trip"
set = "personal"

[[targets]]
id = "codex"
agent = "codex"
home = "~/.codex"
native_profiles = { work = "work", personal = "personal" }

[[targets]]
id = "hermes-desk"
agent = "hermes"
home = "~/.hermes"
set = "work"

[[targets]]
id = "hermes-trip"
agent = "hermes"
home = "~/.hermes"
native_profile = "postcards"
set = "personal"
"#;

fn note(title: &str, body: &str) -> String {
    format!("---\ntitle: {title}\n---\n{body}")
}

/// The library holds the shared text and two personas; nothing is applied yet.
fn house() -> Lab {
    let lab = Lab::new();
    for (path, text) in [
        (
            ".local/lib/node_modules/@openai/codex/package.json",
            r#"{"name": "@openai/codex", "version": "0.177.4"}"#,
        ),
        (".hermes/hermes-agent/VERSION", "0.22.5\n"),
        (".claude-desk/CLAUDE.md", "# Desk\n"),
        (".claude-trip/CLAUDE.md", "# Trip\n"),
        (".codex/config.toml", "model = \"paper\"\n"),
        (".codex/work.config.toml", "model = \"card\"\n"),
        (".codex/personal.config.toml", "model = \"tissue\"\n"),
        (".hermes/profiles/postcards/config.yaml", "model: paper\n"),
    ] {
        let path = lab.home.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    lab.ok(
        "repo.init",
        json!({"repo": "~/library", "device": "paper-desk"}),
    );
    lab.reviewed(&[
        (
            "notes/house.md",
            note("House rules", HOUSE).as_bytes(),
            false,
        ),
        ("notes/desk.md", note("Desk", DESK).as_bytes(), false),
        ("notes/trip.md", note("Trip", TRIP).as_bytes(), false),
        (
            "sets/common.toml",
            b"title = \"Shared\"\nalways = [\"house\"]\n",
            false,
        ),
        (
            "sets/work.toml",
            b"title = \"Work\"\nalways = [\"desk\"]\n",
            false,
        ),
        (
            "sets/personal.toml",
            b"title = \"Personal\"\nalways = [\"trip\"]\n",
            false,
        ),
        ("layouts/default.toml", LAYOUT.as_bytes(), false),
    ]);
    let preview = lab.ok("layout.preview_switch", json!({"layout": "default"}));
    done(lab.confirmed(
        "layout.select",
        json!({"layout": "default", "plan": preview["digest"]}),
    ));
    lab
}

fn apply(lab: &Lab, target: &str) -> Value {
    let plan = lab.ok("local.plan", json!({"target": target}));
    done(lab.confirmed(
        "local.apply",
        json!({"target": target, "plan": plan["binding"]}),
    ))
}

/// What the preview says of every landing is what the round then did. `waiting` was held before
/// the edit; a round lists it again.
fn agrees(preview: &Value, written: &Value, waiting: &[String]) {
    let keys = |list: &Value| -> Vec<String> {
        let mut keys: Vec<String> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k.get("key").unwrap_or(k))
            .map(|k| {
                let part = |name: &str| k[name].as_str().unwrap().to_owned();
                [part("target"), part("slot"), part("id")].join(":")
            })
            .collect();
        keys.sort();
        keys
    };
    let said = |auto: bool| -> Vec<String> {
        let mut keys: Vec<String> = Vec::new();
        for t in preview["targets"].as_array().unwrap() {
            // A round passes these over: nothing of them is written, and nothing waits.
            if t["reasons"] == json!([{"reason": "not_started"}]) {
                continue;
            }
            if (t["class"] == "auto") == auto {
                keys.extend(
                    t["items"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|k| k.as_str().unwrap().to_owned()),
                );
            }
            for a in t["also"].as_array().into_iter().flatten() {
                if (a["class"] == "auto") == auto {
                    keys.push(a["item"].as_str().unwrap().to_owned());
                }
            }
        }
        keys.sort();
        keys
    };
    let apply = &written["apply"];
    let mut held = keys(&apply["held"]);
    held.retain(|k| !waiting.contains(k) || said(false).contains(k));
    let done = (keys(&apply["applied"]), held);
    assert_eq!((said(true), said(false)), done, "{preview:#}\n{written:#}");
}

fn text(lab: &Lab, file: &str) -> String {
    fs::read_to_string(lab.home.join(file)).unwrap()
}

/// Previews and writes, and checks one against the other.
fn edit(lab: &Lab, kind: &str, id: &str, content: &str) -> (Value, Value) {
    let waiting: Vec<String> = lab.ok("sync.held", json!({}))["held"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["item"].as_str().unwrap().to_owned())
        .collect();
    let (preview, write) =
        lab.previewed("write", json!({"kind": kind, "id": id, "content": content}));
    let written = match preview["tier"] == "auto" {
        true => lab.ok("library.write", write),
        false => done(lab.confirmed("library.write", write)),
    };
    agrees(&preview, &written, &waiting);
    (preview, written)
}

fn row<'a>(preview: &'a Value, target: &str) -> &'a Value {
    preview["targets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["target"] == target)
        .unwrap_or_else(|| panic!("no {target} in {preview:#}"))
}

#[test]
fn shared_text_reaches_every_landing_without_another_click() {
    let lab = house();
    for target in LANDINGS {
        apply(&lab, target);
    }
    // Every landing is in place: applying one again asks nothing and writes nothing.
    for target in ["codex", "codex/work", "codex/personal"] {
        let again = lab.ok("local.apply", json!({"target": target}));
        assert_eq!(
            (&again["writes"], &again["receipt"]),
            (&json!(0), &Value::Null),
            "{again}"
        );
    }
    let new = format!("{HOUSE}Fold before you cut.\n");
    let (preview, written) = edit(&lab, "note", "house", &note("House rules", &new));
    assert_eq!(preview["targets"].as_array().unwrap().len(), 7);
    assert_eq!(written["apply"]["held"], json!([]), "{written:#}");
    for file in SHARED {
        assert!(text(&lab, file).contains("Fold before you cut."), "{file}");
    }
}

/// A profile that is not applied yet is accepted whole, so its preview keeps the shared text its
/// sibling landings hold in the same file.
#[test]
fn a_landing_not_applied_yet_is_left_out() {
    let lab = house();
    for target in ["codex", "codex/work"] {
        apply(&lab, target);
    }
    let agents = text(&lab, ".codex/AGENTS.md");
    let (preview, _) = edit(&lab, "note", "trip", &note("Trip", "Sort by country.\n"));
    let personal = row(&preview, "codex/personal");
    assert_eq!(personal["reasons"], json!([{"reason": "not_started"}]));
    assert_eq!(personal["files"], json!([]));
    assert_eq!(text(&lab, ".codex/AGENTS.md"), agents);

    let new = format!("{HOUSE}Fold before you cut.\n");
    let (preview, _) = edit(&lab, "note", "house", &note("House rules", &new));
    let shared = |target| {
        row(&preview, target)["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"].as_str().unwrap().ends_with("AGENTS.md"))
            .unwrap()
            .clone()
    };
    assert!(shared("codex")["diff"]
        .as_str()
        .unwrap()
        .contains("+Fold before you cut."));
    assert_eq!(shared("codex/work"), shared("codex"));
    assert_eq!(row(&preview, "codex/personal")["files"], json!([]));

    // Nothing of it waits for a decision: applying it is what writes it.
    let decision = json!({"item": "codex/personal:always:trip", "decision": "accept"});
    let (refused, _) = lab.confirmed("sync.decide", decision);
    assert_eq!(refused.unwrap_err().code, "not_found");
    apply(&lab, "codex/personal");
    assert!(text(&lab, ".codex/personal.config.toml").contains("Sort by country."));
    assert!(text(&lab, ".codex/AGENTS.md").contains("Fold before you cut."));
    let (_, written) = edit(&lab, "note", "house", &note("House rules", HOUSE));
    assert_eq!(written["apply"]["applied"].as_array().unwrap().len(), 3);
    assert_eq!(text(&lab, ".codex/AGENTS.md"), agents);
}

/// One shared directory serves every Codex profile: a skill another profile starts to use
/// reaches more readers, and that still asks. The preview says so for the same landings.
#[test]
fn a_skill_that_reaches_another_profile_asks() {
    let lab = house();
    lab.reviewed(&[
        ("skills/fold/SKILL.md", FOLD.as_bytes(), false),
        (
            "sets/work.toml",
            b"title = \"Work\"\nalways = [\"desk\"]\nskills = [\"fold\"]\n",
            false,
        ),
    ]);
    for target in LANDINGS {
        apply(&lab, target);
    }
    let set = "title = \"Personal\"\nalways = [\"trip\"]\nskills = [\"fold\"]\n";
    let (preview, written) = edit(&lab, "set", "personal", set);
    let personal = row(&preview, "codex/personal");
    let expansion = json!([{"reason": "effect", "kind": "visibility_expansion"}]);
    assert_eq!(
        (&personal["class"], &personal["reasons"]),
        (&json!("confirm"), &expansion)
    );
    assert_eq!(personal["effects"][0]["kind"], "visibility_expansion");
    // New links ask as well; Hermes installs a copy of plain text.
    assert_eq!(row(&preview, "claude-trip")["class"], "confirm");
    assert_eq!(row(&preview, "hermes-trip")["class"], "auto");
    let held = written["apply"]["held"].as_array().unwrap();
    let of = |target| held.iter().find(|h| h["key"]["target"] == target);
    assert_eq!(of("codex/personal").unwrap()["reasons"], expansion);
    assert!(of("claude-trip").is_some() && of("hermes-trip").is_none());

    let decision = json!({"item": "codex/personal:skill:fold", "decision": "accept"});
    let (_, shown) = lab.confirmed("sync.decide", decision);
    assert!(
        shown[0]
            .effects
            .0
            .iter()
            .any(|e| e.detail == "会有更多落点读到这一处：codex/personal"),
        "{shown:?}"
    );
}

/// Persona text of a Codex profile sits in a string key of its config file. Its diff shows the
/// text, never the rest of the file, a credential or a path of this machine.
#[test]
fn persona_text_in_a_config_key_is_shown_as_text() {
    let lab = house();
    for target in ["codex", "codex/work"] {
        apply(&lab, target);
    }
    let token = ["sk-", "proj-Ab12Cd34Ef56Gh78Ij90Kl12"].concat();
    let profile = lab.home.join(".codex/work.config.toml");
    let canary = format!(
        "{}\n[shell]\ntoken = \"{token}\"\n",
        text(&lab, ".codex/work.config.toml")
    );
    fs::write(&profile, canary).unwrap();
    let hidden = |shown: &Value| {
        let shown = shown.to_string();
        assert!(
            !shown.contains(&token) && !shown.contains("shell"),
            "{shown}"
        );
    };

    let new = format!("{DESK}Fold twice.\n");
    let (preview, _) = edit(&lab, "note", "desk", &note("Desk", &new));
    let file = &row(&preview, "codex/work")["files"][0];
    assert_eq!(file["locator"], "/developer_instructions");
    let diff = file["diff"].as_str().unwrap();
    assert!(diff.contains("@@ /developer_instructions\n"), "{diff}");
    assert!(diff.contains("\n Trim before noon.\n"), "{diff}");
    assert!(diff.contains("\n+Fold twice."), "{diff}");
    hidden(file);

    // A hand edit of the same key, and what restoring it would do.
    let home = lab.home.canonicalize().unwrap().display().to_string();
    let edited = text(&lab, ".codex/work.config.toml")
        .replace("Trim before noon.", &format!("Trim in {home}/shed."));
    fs::write(&profile, edited).unwrap();
    let shown = lab.ok(
        "local.reclaim_preview",
        json!({
            "target": "codex/work",
            "path": profile.canonicalize().unwrap(),
            "locator": "/developer_instructions",
            "action": "restore",
        }),
    );
    let of = |v: &Value| v["diff"].as_str().unwrap().to_owned();
    assert!(
        of(&shown["edit"]).contains("\n+Trim in ~/shed.\n-Trim before noon.\n"),
        "{shown}"
    );
    assert!(
        of(&shown["native"][0]).contains("\n+Trim before noon.\n-Trim in ~/shed.\n"),
        "{shown}"
    );
    hidden(&shown);
}
