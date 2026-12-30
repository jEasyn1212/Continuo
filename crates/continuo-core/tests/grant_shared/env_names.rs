//! Variable names already in a library can be less conventional than the
//! ones a new import accepts. The host must still compare the complete entry.
use super::*;

const NATIVE: [(&str, &str, &str); 3] = [
    ("claude-code", ACCOUNT, "mcpServers"),
    ("codex", CONFIG, "mcp_servers"),
    ("hermes", ".hermes/config.yaml", "mcp_servers"),
];

fn sources() -> Value {
    json!({"sources":[{"agent":"codex","root":"~/.codex"},{"agent":"claude-code","root":"~/.claude"},{"agent":"hermes","root":"~/.hermes"}]})
}

fn commit(d: &Device, choices: Value) {
    let mut p = sources();
    p["choices"] = choices;
    p["preview"] = d.call("import.batch_preview", p.clone()).unwrap()["digest"].clone();
    d.call("import.batch_commit", p).unwrap();
}

fn accept(d: &Device) {
    d.timed().unwrap();
    let waiting = || d.call("sync.held", json!({})).unwrap()["held"].clone();
    let mut held = waiting();
    assert!(!held.as_array().unwrap().is_empty());
    while let Some(first) = held.get(0) {
        d.call(
            "sync.decide",
            json!({"item":first["item"],"decision":"accept"}),
        )
        .unwrap();
        let next = waiting();
        assert_ne!(next, held);
        held = next;
    }
}

fn status(d: &Device, expected: &str) {
    let s = d.call("local.status", json!({})).unwrap();
    for (agent, _, table) in NATIVE {
        let target = s["targets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["target"] == agent)
            .unwrap();
        for id in ["proxy", "digit", "usual", "header"] {
            let at = format!("/{table}/{id}");
            let r = target["regions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["region"]["locator"] == at)
                .unwrap_or_else(|| panic!("missing {agent} {id}"));
            assert_eq!(
                r["status"],
                if id == "usual" { "clean" } else { expected },
                "{agent} {id}"
            );
            if r["status"] == "edited" {
                let actions = r["actions"].as_array().unwrap();
                assert!(
                    actions.contains(&json!("restore")) && actions.contains(&json!("unmanage"))
                );
            }
        }
    }
}

fn settled(d: &Device) {
    status(d, "clean");
    for agent in AGENTS {
        assert_eq!(
            d.call("local.apply", json!({"target":agent})).unwrap()["writes"],
            0
        );
    }
}

#[test]
fn zp_env_names_in_the_library() {
    let d = Device::new();
    d.publish();
    d.three_natives(["Claude", "Codex", "Hermes"]);
    let found = d.call("import.batch_preview", sources()).unwrap();
    let mut choices = json!({});
    for row in found["items"].as_array().unwrap() {
        choices[row["key"].as_str().unwrap()] =
            json!({"id":row["sources"][0]["agent"],"set":"common"});
    }
    commit(&d, choices);
    let base = fs::read_to_string(d.root().join("sets/common.toml")).unwrap();
    let mut set: toml_edit::DocumentMut = base.parse().unwrap();
    set["mcp"] = toml_edit::value(
        ["proxy", "digit", "usual", "header"]
            .into_iter()
            .collect::<toml_edit::Array>(),
    );
    let change = |program: &str, host: &str| {
        for (id, name) in [
            ("proxy", "http_proxy"),
            ("digit", "PROXY2"),
            ("usual", "PAPER_HOME"),
        ] {
            let body = format!(
                "transport = 'stdio'\ncommand = '{program}'\n[env]\n{name} = '${{env:{name}}}'\n"
            );
            d.reviewed(&format!("mcp/{id}.toml"), &body);
        }
        let header = format!(
            r#"transport = 'http'
url = 'https://{host}.paper.invalid/mcp'
[headers]
X-Team = '${{env:paper_team}}'
Authorization = 'Bearer ${{env:paper_token}}'
"#
        );
        d.reviewed("mcp/header.toml", &header);
    };
    change("fold-mcp", "head");
    d.reviewed("sets/common.toml", &set.to_string());
    for agent in AGENTS {
        d.call("local.apply", json!({"target":agent})).unwrap();
    }
    settled(&d);
    for (agent, path, _) in NATIVE {
        let file = d.home.join(path);
        let original = fs::read_to_string(&file).unwrap();
        for name in [
            "http_proxy",
            "PROXY2",
            "PAPER_HOME",
            "paper_team",
            "paper_token",
        ] {
            assert!(original.contains(name), "{agent} {name}");
        }
        let edited = original
            .replace("http_proxy", "other_proxy")
            .replace("PROXY2", "PROXY3")
            .replace("paper_team", "other_team");
        fs::write(&file, &edited).unwrap();
    }
    status(&d, "edited");
    for (agent, path, _) in NATIVE {
        let file = d.home.join(path);
        let edited = fs::read_to_string(&file).unwrap();
        let _ = d.call("local.apply", json!({"target":agent}));
        assert_eq!(fs::read_to_string(&file).unwrap(), edited);
        fs::write(
            &file,
            edited
                .replace("other_proxy", "http_proxy")
                .replace("PROXY3", "PROXY2")
                .replace("other_team", "paper_team"),
        )
        .unwrap();
    }
    settled(&d);
    change("fold-mcp-new", "moved");
    accept(&d);
    settled(&d);
    for (_, path, _) in NATIVE {
        let native = fs::read_to_string(d.home.join(path)).unwrap();
        assert_eq!(native.matches("fold-mcp-new").count(), 3);
        assert!(native.contains("moved.paper.invalid"));
    }
    d.reviewed("sets/common.toml", &base);
    accept(&d);
    for (_, path, _) in NATIVE {
        let native = fs::read_to_string(d.home.join(path)).unwrap_or_default();
        assert!(!native.contains("fold-mcp-new") && !native.contains("moved.paper.invalid"));
    }
    d.quiet();
}

#[test]
fn zp_env_forwarding_and_pasted_names_on_import_and_reclaim() {
    let d = Device::new();
    d.publish();
    d.three_natives(["Claude", "Codex", "Hermes"]);
    const PASTED: &str = "lin_api_fictionalQx7TbN2vKd81Zp";
    fs::write(
        d.home.join(CONFIG),
        format!(
            r#"
[mcp_servers.forward]
command = "fold"
env_vars = ["http_proxy"]
[mcp_servers.head]
url = "https://head.paper.invalid/mcp"
env_http_headers = {{ X-Team = "PAPER_TEAM" }}
bearer_token_env_var = "PAPER_AUTH"
[mcp_servers.badlist]
command = "other"
env_vars = ["{PASTED}"]
[mcp_servers.badheader]
url = "https://other.paper.invalid/mcp"
env_http_headers = {{ X-Team = "{PASTED}" }}
[mcp_servers.badbearer]
url = "https://auth.paper.invalid/mcp"
bearer_token_env_var = "{PASTED}"
"#
        ),
    )
    .unwrap();
    let token = ["ghp_", "abcdefghijklmnopqrstuvwxyz0123456789"].concat();
    let account = json!({"mcpServers":{
        "same":{"command":"print","env":{"http_proxy":"${http_proxy}"}},
        "pasted":{"command":"other","env":{"GITHUB_TOKEN":format!("${{{token}}}")}}
    }});
    fs::write(d.home.join(ACCOUNT), account.to_string()).unwrap();
    let found = d.call("import.batch_preview", sources()).unwrap();
    assert!(!found.to_string().contains(PASTED));
    assert!(!found.to_string().contains(&token));
    let mut choices = json!({});
    for id in [
        "forward",
        "same",
        "head",
        "badlist",
        "badheader",
        "badbearer",
        "pasted",
    ] {
        let row = found["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap_or_else(|| panic!("missing {id}"));
        let good = matches!(id, "forward" | "same" | "head");
        assert_eq!(row["selectable"], good, "{id}");
        if good {
            assert_eq!(row["secrets"], json!([]));
            choices[row["key"].as_str().unwrap()] = json!({"id":id,"set":"common"});
        }
    }
    commit(&d, choices);
    for id in ["forward", "same"] {
        let text = fs::read_to_string(d.root().join(format!("mcp/{id}.toml"))).unwrap();
        assert!(text.contains("${env:http_proxy}"));
    }
    fs::remove_file(d.home.join(CONFIG)).unwrap();
    fs::remove_file(d.home.join(ACCOUNT)).unwrap();
    for agent in ["codex", "claude-code"] {
        d.call("local.apply", json!({"target":agent})).unwrap();
    }
    let head = d.head();
    let person = Person::default();
    let caller = Caller::cli_interactive(Policy::FULL, Box::new(person.clone()));
    for (agent, path, table) in &NATIVE[..2] {
        let file = d.home.join(path);
        let original = fs::read_to_string(&file).unwrap();
        for (id, name) in [
            ("forward", "http_proxy"),
            ("head", "PAPER_TEAM"),
            ("head", "PAPER_AUTH"),
        ] {
            let pasted = if *agent == "codex" && name != "PAPER_AUTH" {
                PASTED
            } else {
                token.as_str()
            };
            let edited = if *agent == "codex" {
                original.replace(name, pasted)
            } else {
                original.replace(&format!("${{{name}}}"), &format!("${{{pasted}}}"))
            };
            assert_ne!(original, edited);
            fs::write(&file, &edited).unwrap();
            let mut p = json!({"target":agent,"path":file,"locator":format!("/{table}/{id}")});
            let status = d.call("local.status", json!({})).unwrap();
            assert!(!status.to_string().contains(pasted));
            let r = status["targets"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|t| t["regions"].as_array().unwrap())
                .find(|r| r["region"]["locator"] == p["locator"])
                .unwrap();
            assert_eq!(r["status"], "edited", "{name}");
            assert_eq!(r["actions"], json!(["restore", "unmanage"]));
            for action in ["restore", "unmanage"] {
                p["action"] = json!(action);
                let shown = d.call("local.reclaim_preview", p.clone()).unwrap();
                assert!(!shown.to_string().contains(pasted));
            }
            p["action"] = json!("reclaim");
            for method in ["local.reclaim_preview", "local.reclaim"] {
                let err = d.svc.call(&caller, method, p.clone()).unwrap_err();
                assert!(!format!("{err:?}").contains(pasted));
            }
            assert_eq!(d.head(), head);
            assert_eq!(fs::read_to_string(&file).unwrap(), edited);
            fs::write(&file, &original).unwrap();
        }
    }
    assert!(person.asked.lock().unwrap().is_empty());
    for repo in [d.svc.env().paths().staging(), d.remote()] {
        let objects = continuo_core::v2::git::control::Git::default()
            .run(&repo, &["cat-file", "--batch-all-objects", "--batch"], None)
            .unwrap();
        for needle in [PASTED, token.as_str()] {
            assert!(!objects
                .windows(needle.len())
                .any(|w| w == needle.as_bytes()));
        }
    }
}

// From the reference-form review. Select ordinary text for the parts the
// importer cannot classify, as a person who checked the native values would.
fn select(found: &Value, ids: &[&str]) -> Value {
    let mut choices = json!({});
    for id in ids {
        let row = found["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == *id)
            .unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(row["selectable"], true, "{id}: {}", row["warnings"]);
        let mut fields = json!({});
        for f in row["secrets"].as_array().unwrap() {
            assert!(
                f["options"].as_array().unwrap().contains(&json!("plain")),
                "{id}"
            );
            fields[f["key"].as_str().unwrap()] = json!("plain");
        }
        choices[row["key"].as_str().unwrap()] = json!({"id":id,"set":"common","secrets":fields});
    }
    choices
}

#[test]
fn yc_forms_and_alias_in_place() {
    for (agent, path, table) in [NATIVE[0], NATIVE[2]] {
        let d = Device::new();
        d.publish();
        d.three_natives(["A", "B", "C"]);
        let env = json!({
            "DIR":"${HOME}", "HOME":"${HOME}", "PATH":"/opt/bin:${PATH}",
            "ROOT_DIR":"${HOME}/notes", "LOG_LEVEL":"${LOG_LEVEL:-info}",
            "http_proxy":"${http_proxy}", "S3":"${S3}", "_NAME":"${_NAME}",
            "GITHUB_PERSONAL_ACCESS_TOKEN":"${GITHUB_TOKEN}", "API_KEY":"${paper_token}",
            "GITHUB_TOKEN":"${OTHER_TOKEN}"
        });
        let headers = json!({"X-Team":"team-${TEAM}","X-Trace":"${trace_id}","Authorization":"Bearer ${paper_auth}"});
        let mut native = json!({(table):{
            "forms":{"command":"fold","args":[],"env":env},
            "team":{"url":"https://team.paper.invalid/mcp","headers":headers}
        }});
        if agent == "claude-code" {
            native[table]["forms"]["type"] = json!("stdio");
            native[table]["team"]["type"] = json!("http");
        }
        let original = native.to_string();
        fs::write(d.home.join(path), &original).unwrap();
        let found = d.call("import.batch_preview", sources()).unwrap();
        commit(&d, select(&found, &["forms", "team"]));
        let stored: Value =
            toml::from_str(&fs::read_to_string(d.root().join("mcp/forms.toml")).unwrap()).unwrap();
        assert_eq!(stored["env"]["DIR"], "${env:HOME}");
        assert_eq!(stored["env"]["API_KEY"], "${env:paper_token}");
        if agent == "hermes" {
            fs::remove_file(d.home.join(path)).unwrap();
        }
        for target in AGENTS {
            let applied = d.call("local.apply", json!({"target":target})).unwrap();
            if agent == "claude-code" && agent == target {
                assert_eq!(applied["writes"], 0);
                assert_eq!(fs::read_to_string(d.home.join(path)).unwrap(), original);
            }
            assert_eq!(
                d.call("local.apply", json!({"target":target})).unwrap()["writes"],
                0,
                "{agent} -> {target}"
            );
        }
        let read = |path: &str| fs::read_to_string(d.home.join(path)).unwrap();
        let account: Value = serde_json::from_str(&read(ACCOUNT)).unwrap();
        let hermes: Value = serde_yaml::from_str(&read(NATIVE[2].1)).unwrap();
        for out in [&account["mcpServers"], &hermes["mcp_servers"]] {
            assert_eq!(out["forms"]["env"], env);
            assert_eq!(out["team"]["headers"], headers);
        }
        let codex: Value = toml::from_str(&read(CONFIG)).unwrap();
        let vars = codex["mcp_servers"]["forms"]["env_vars"]
            .as_array()
            .unwrap();
        for name in ["HOME", "http_proxy", "S3", "_NAME"] {
            assert!(vars.contains(&json!(name)));
        }
        assert_eq!(
            codex["mcp_servers"]["team"]["env_http_headers"]["X-Trace"],
            "trace_id"
        );
    }
}

#[test]
fn yd_reclaim_refuses_a_pasted_reference_and_keeps_the_stored_one() {
    let d = Device::new();
    d.publish();
    d.three_natives(["A", "B", "C"]);
    let servers = json!({"mcpServers":{
        "stdio":{"command":"fold","env":{"GITHUB_TOKEN":"${GITHUB_TOKEN}"}},
        "web":{"url":"https://paper.invalid/mcp","headers":{"Authorization":"Bearer ${PAPER_AUTH}","X-API-Key":"${API_KEY}"}}
    }});
    fs::write(d.home.join(ACCOUNT), servers.to_string()).unwrap();
    let found = d.call("import.batch_preview", sources()).unwrap();
    commit(&d, select(&found, &["stdio", "web"]));
    fs::remove_file(d.home.join(ACCOUNT)).unwrap();
    let existing = "existingexample123";
    let stored = "mcp/stdio.toml";
    let text = fs::read_to_string(d.root().join(stored)).unwrap();
    d.reviewed(
        stored,
        &text.replace("${env:GITHUB_TOKEN}", &format!("${{env:{existing}}}")),
    );
    let target = json!({"target":"claude-code"});
    d.call("local.apply", target.clone()).unwrap();
    assert_eq!(d.call("local.apply", target).unwrap()["writes"], 0);
    let file = d.home.join(ACCOUNT);
    let original = fs::read_to_string(&file).unwrap();
    assert!(original.contains(&format!("${{{existing}}}")));
    let head = d.head();
    let pasted = "Hunter2fictional9081";
    let person = Person::default();
    let caller = Caller::cli_interactive(Policy::FULL, Box::new(person.clone()));
    for (id, name) in [
        ("stdio", existing),
        ("web", "PAPER_AUTH"),
        ("web", "API_KEY"),
    ] {
        let edited = original.replace(&format!("${{{name}}}"), &format!("${{{pasted}}}"));
        assert_ne!(edited, original);
        fs::write(&file, &edited).unwrap();
        let p = json!({"target":"claude-code","path":file,"locator":format!("/mcpServers/{id}"),"action":"reclaim"});
        let status = d.call("local.status", json!({})).unwrap();
        assert!(!status.to_string().contains(pasted));
        let r = status["targets"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|t| t["regions"].as_array().unwrap())
            .find(|r| r["region"]["locator"] == p["locator"])
            .unwrap();
        assert_eq!(r["status"], "edited");
        assert_eq!(r["actions"], json!(["restore", "unmanage"]));
        for method in ["local.reclaim_preview", "local.reclaim"] {
            let e = d.svc.call(&caller, method, p.clone()).unwrap_err();
            assert!(!format!("{e:?}").contains(pasted));
            assert!(
                e.message.contains(id) && e.message.contains("这里应填变量名，看着像填了值"),
                "{method} {id}"
            );
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), edited);
        assert_eq!(d.head(), head);
    }
    assert!(person.asked.lock().unwrap().is_empty());
}
