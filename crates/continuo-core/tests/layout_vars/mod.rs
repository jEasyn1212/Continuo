//! `layout.vars / preview_vars / set_vars` (docs/m1-interfaces.md §12.26): the variables of the
//! layout as this machine sees them, what a new value would do here, and the one file it
//! changes. What then moves in the agents' files waits for the ordinary decisions.
use super::*;

const LAYOUT: &str = "title = \"Desk\"\n\n[vars]\ncode = \"~/Code\"\npress_dir = \"${var:code}/press\"\n\n[[targets]]\nid = \"claude-code\"\nagent = \"claude-code\"\nhome = \"~/.claude\"\n\n[[targets]]\nid = \"trip\"\nagent = \"claude-code\"\nhome = \"${var:trip}/.claude\"\n";
const TRAVEL: &str = "[vars]\nfar = \"~/far\"\n\n[[targets]]\nid = \"far\"\nagent = \"claude-code\"\nhome = \"${var:far}/.claude\"\n";
const STDIO: &str =
    "transport = \"stdio\"\ncommand = \"paper-press\"\nargs = [\"--out\", \"${var:press_dir}/tray\"]\n";

/// Two landings, one of them at a root only a variable names, and a connection that writes to
/// a folder two variables away.
fn desk() -> Lab {
    let lab = Lab::live();
    let common = fs::read_to_string(lab.library().join("sets/common.toml")).unwrap();
    for dir in ["away", "far"] {
        fs::create_dir_all(lab.home.join(dir).join(".claude")).unwrap();
    }
    lab.reviewed(&[
        ("layouts/default.toml", LAYOUT.as_bytes(), false),
        ("layouts/travel.toml", TRAVEL.as_bytes(), false),
        ("mcp/press.toml", STDIO.as_bytes(), false),
        (
            "sets/common.toml",
            format!("{common}mcp = [\"press\"]\n").as_bytes(),
            false,
        ),
    ]);
    let local = lab.home.join(".config/continuo/local.toml");
    let text = fs::read_to_string(&local).unwrap();
    fs::write(&local, format!("# This desk\n{text}")).unwrap();
    accept(&lab, "claude-code");
    lab
}

/// Writes one landing from its own preview.
fn accept(lab: &Lab, target: &str) {
    let plan = lab.ok("local.plan", json!({"target": target}));
    let params = json!({"target": target, "plan": plan["binding"]});
    done(lab.confirmed("local.apply", params));
}

fn local(lab: &Lab) -> String {
    fs::read_to_string(lab.home.join(".config/continuo/local.toml")).unwrap()
}

fn row<'a>(list: &'a Value, key: &str, name: &str) -> &'a Value {
    let rows = list.as_array().unwrap();
    let found = rows.iter().find(|r| r[key] == name);
    found.unwrap_or_else(|| panic!("no {name} in {list:#}"))
}

/// Previews these values and sets them as the person at this machine.
fn set(lab: &Lab, vars: Value) -> (Value, Value, Vec<String>) {
    let preview = lab.ok("layout.preview_vars", json!({"vars": vars}));
    let params = json!({"vars": vars, "plan": preview["plan"]});
    let (result, shown) = grades::check("layout.set_vars", || {
        lab.confirmed("layout.set_vars", params)
    });
    let result = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    (preview, result, shown[0].summary.clone())
}

#[test]
fn a_missing_variable_is_named_and_setting_it_makes_its_landing_ready() {
    let lab = desk();
    let home = lab.home.canonicalize().unwrap();
    let path = |rest: &str| format!("{}/{rest}", home.display());
    let list = lab.ok("layout.vars", json!({}));
    assert_eq!(
        (&list["layout"], &list["selected"]),
        (&json!("default"), &json!(true))
    );
    assert_eq!(
        *row(&list["vars"], "name", "trip"),
        json!({"name": "trip", "default": null, "local": null, "value": null,
               "targets": ["trip"], "mcp": []})
    );
    // Needed through another variable, by every landing that has the connection.
    assert_eq!(
        *row(&list["vars"], "name", "code"),
        json!({"name": "code", "default": "~/Code", "local": null, "value": path("Code"),
               "targets": ["claude-code", "trip"], "mcp": ["press"]})
    );
    let other = lab.ok("layout.vars", json!({"layout": "travel"}));
    assert_eq!(other["selected"], false);
    assert_eq!(row(&other["vars"], "name", "far")["value"], path("far"));

    let before = snapshot(&lab.home, &[]);
    let vars = json!({"trip": "~/away"});
    let preview = lab.ok("layout.preview_vars", json!({"vars": vars}));
    assert_eq!(snapshot(&lab.home, &[]), before, "a preview writes nothing");
    assert_eq!(
        preview["vars"][0]["after"],
        json!({"local": "~/away", "value": path("away")})
    );
    assert_eq!(preview["targets"].as_array().unwrap().len(), 1);
    let trip = row(&preview["targets"], "target", "trip");
    // Nobody wrote it yet: the value only says where the first apply goes.
    assert_eq!(trip["reasons"], json!([{"reason": "not_started"}]));
    assert_eq!(preview["unresolved"], json!([]));

    // Only the person at this machine sets it, and only what was previewed.
    let params = json!({"vars": vars, "plan": preview["plan"]});
    lab.fail(
        "layout.set_vars",
        params.clone(),
        "needs_local_confirmation",
    );
    lab.fail(
        "layout.set_vars",
        json!({"vars": {"trip": "~/far"}, "plan": preview["plan"]}),
        "plan_changed",
    );
    let (_, result, summary) = set(&lab, vars);
    assert!(
        summary[0].contains("「trip」设成 ~/away，原来没有值"),
        "{summary:?}"
    );
    assert!(local(&lab).starts_with("# This desk\n"));
    assert!(local(&lab).ends_with("[vars]\ntrip = \"~/away\"\n"));
    assert!(!lab.home.join("away/.claude/CLAUDE.md").exists());
    assert_eq!(result["apply"]["not_started"], json!(["trip"]));
    accept(&lab, "trip");
    let text = fs::read_to_string(lab.home.join("away/.claude/CLAUDE.md")).unwrap();
    assert!(text.contains("Write the test first."));
    lab.sentinel_intact();
}

#[test]
fn a_new_value_moves_a_landing_and_changes_a_connection_only_when_decided() {
    let lab = desk();
    set(&lab, json!({"trip": "~/away"}));
    accept(&lab, "trip");
    let native = || {
        let text = fs::read_to_string(lab.home.join(".claude.json")).unwrap();
        serde_json::from_str::<Value>(&text).unwrap()["mcpServers"]["press"].to_string()
    };
    assert!(native().contains("/Code/press/tray"), "{}", native());

    // The connection of both landings writes to that folder: high risk, so each waits.
    let (preview, result, summary) = set(&lab, json!({"code": "~/Work"}));
    let desk = row(&preview["targets"], "target", "claude-code");
    assert_eq!(desk["items"], json!(["claude-code:mcp:press"]));
    assert_eq!(desk["class"], "confirm");
    assert!(desk["effects"].to_string().contains("mcp_connection"));
    assert!(summary
        .iter()
        .any(|l| l == "落点「Claude Code (claude-code)」里会变的 MCP 连接：press"));
    assert!(result["apply"]["held"]
        .to_string()
        .contains("mcp_connection"));
    assert!(
        native().contains("/Code/press/tray"),
        "nothing moved by itself"
    );
    let decide = json!({"item": "claude-code:mcp:press", "decision": "accept"});
    done(lab.confirmed("sync.decide", decide));
    assert!(native().contains("/Work/press/tray"), "{}", native());
    done(lab.confirmed(
        "sync.decide",
        json!({"item": "trip:mcp:press", "decision": "accept"}),
    ));

    // Another root: the new one is written and the old one is left without what Continuo wrote.
    let (preview, result, summary) = set(&lab, json!({"trip": "~/far"}));
    let files = row(&preview["targets"], "target", "trip")["files"].to_string();
    assert!(
        files.contains("away/.claude") && files.contains("far/.claude"),
        "{files}"
    );
    assert!(
        summary
            .iter()
            .any(|l| l.starts_with("落点「Claude Code (trip)」改到 ")),
        "{summary:?}"
    );
    let old = lab.home.join("away/.claude/CLAUDE.md");
    assert!(fs::read_to_string(&old).unwrap().contains("Write the test"));
    // It has been written before, so one of its items decides for the whole landing (§12.21).
    let held = result["apply"]["held"].as_array().unwrap().iter();
    let item = held.clone().find(|h| h["key"]["target"] == "trip").unwrap()["item"].clone();
    done(lab.confirmed("sync.decide", json!({"item": item, "decision": "accept"})));
    assert!(lab.home.join("far/.claude/CLAUDE.md").exists());
    assert!(!fs::read_to_string(&old)
        .unwrap_or_default()
        .contains("Write the test"));

    // Without a value the landing stops; its files stay.
    let (preview, _, summary) = set(&lab, json!({"trip": null}));
    let stopped = row(&preview["unresolved"], "target", "trip");
    assert_eq!(stopped["stops"], true);
    assert!(
        summary
            .iter()
            .any(|l| l.starts_with("落点「Claude Code (trip)」会停下") && l.contains("「trip」")),
        "{summary:?}"
    );
    assert!(!local(&lab).contains("trip"));
    assert!(lab.home.join("far/.claude/CLAUDE.md").exists());
    lab.sentinel_intact();
}

#[test]
fn values_that_cannot_be_used_are_refused_and_never_repeated() {
    let lab = desk();
    let before = local(&lab);
    let token = format!("ghp_{}", "a1B2c3D4e5F6".repeat(3));
    for method in ["layout.preview_vars", "layout.set_vars"] {
        for (vars, code) in [
            (json!({}), "invalid_params"),
            (json!({"trip": ""}), "invalid_params"),
            (json!({"trip": "~/a\nb"}), "invalid_params"),
            (json!({"not a name": "x"}), "invalid_params"),
            (json!({"trip": 7}), "invalid_params"),
            (json!({"trip": token}), "blocked"),
        ] {
            let mut params = json!({"vars": vars});
            if method == "layout.set_vars" {
                params["plan"] = json!("0".repeat(64));
            }
            let (result, shown) = lab.confirmed(method, params);
            let e = result.unwrap_err();
            assert_eq!(e.code, code, "{method}: {e} {:?}", e.details);
            assert!(!format!("{e} {:?}", e.details).contains(&token));
            assert!(shown.is_empty());
        }
    }
    // A value nobody uses, and one that is already there.
    let (preview, _, summary) = set(&lab, json!({"spare": "drawer"}));
    assert_eq!(preview["targets"], json!([]));
    assert!(summary.contains(&"这台电脑上没有落点受影响".to_owned()));
    let same = lab.ok("layout.preview_vars", json!({"vars": {"spare": "drawer"}}));
    assert_eq!(same["unchanged"], true);
    let params = json!({"vars": {"spare": "drawer"}, "plan": same["plan"]});
    assert_eq!(lab.ok("layout.set_vars", params)["written"], false);
    set(&lab, json!({"spare": null}));
    assert_eq!(local(&lab), format!("{before}\n[vars]\n"));
}
