use super::*;

fn fold(command: &str, arg: &str) -> Desk {
    Desk::with(Some(&format!(
        "[mcp_servers.fold]\ncommand = {command:?}\nargs = [{arg:?}]\nenv = {{ PAPER_TOKEN = {PRIVATE:?} }}\n"
    )))
}

#[test]
fn bare_name_without_manual_mapping() {
    let desk = fold("paper-runner", "plain");
    desk.d.put(".local/bin/paper-runner", "fictional", 0o700);
    desk.release("codex/work", "fold");
}

#[test]
fn absolute_command_without_mapping() {
    let desk = fold("fold-mcp", "plain");
    let path = "mcp/fold.toml";
    let text = fs::read_to_string(desk.d.root().join(path)).unwrap();
    desk.d
        .reviewed(path, &text.replace("fold-mcp", "${home}/bin/fold"));
    desk.d.timed().unwrap();
    desk.accept_all();
    desk.release("codex/work", "fold");
}

#[test]
fn symlink_to_executable() {
    let desk = fold("fold-mcp", "plain");
    let path = desk.d.home.join("bin/fold");
    fs::rename(&path, path.with_extension("real")).unwrap();
    std::os::unix::fs::symlink("fold.real", &path).unwrap();
    desk.release("codex/work", "fold");
    let before = desk.text(CONFIG);
    assert!(before.contains(PRIVATE) && before.contains(path.to_str().unwrap()));
    assert!(!before.contains("fold.real"));
    desk.d.put("bin/fold.next", "fictional upgrade", 0o700);
    let replacement = path.with_extension("replacement");
    std::os::unix::fs::symlink("fold.next", &replacement).unwrap();
    fs::rename(replacement, path).unwrap();
    desk.d.timed().unwrap();
    assert_eq!(desk.text(CONFIG), before);
    let (state, steps) = taken_back::row(&desk, "codex/work", "fold");
    assert_eq!(state, "lapsed");
    taken_back::says(&steps, &["重新放行", "收回"]);
    let list = desk.ok("secret.list", json!({}));
    assert!(list["alone"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["entry"] == "fold" && r["reason"] == "program"));
    desk.asked();
    desk.release("codex/work", "fold");
    assert_eq!(desk.asked().len(), 1);
    assert_eq!(desk.text(CONFIG), before);
    desk.settled(&CODEX);
}

#[test]
fn scoped_package_argument() {
    let desk = fold("fold-mcp", "@scope/server-x");
    desk.release("codex/work", "fold");
}

const TARGETS: [(&str, &str); 3] = [
    ("codex/work", CONFIG),
    ("claude-code-work", ACCOUNT),
    ("hermes-work", ".hermes/config.yaml"),
];

fn cycle(name: &str, args: &[&str]) {
    let fixed = name == "node";
    let desk = Desk::configured(
        |d| {
            let path = d.put(&format!(".local/bin/{name}"), "not a real program", 0o700);
            let command = if fixed { path.to_str().unwrap() } else { name };
            let args = if fixed {
                json!([d.put("scripts/index.js", "not a real script", 0o600)])
            } else {
                json!(args)
            };
            Some(format!("[mcp_servers.fold]\ncommand = {command:?}\nargs = {args}\nenv = {{ PAPER_TOKEN = {PRIVATE:?} }}\n"))
        },
        if name == "npx" {
            "第 2 个参数"
        } else {
            "第 1 个参数"
        },
    );
    fs::remove_file(desk.d.programs()).unwrap();
    let exe = desk.d.home.join(".local/bin").join(name);
    let list = desk.ok("secret.list", json!({}));
    let items: Vec<_> = TARGETS
        .iter()
        .map(|(target, path)| {
            let row = list["uses"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["target"] == *target)
                .unwrap();
            let info = &row["program"];
            let first = list["first"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| {
                    r["target"] == *target
                        || r["with"].as_array().unwrap().iter().any(|t| t == *target)
                })
                .unwrap();
            assert_eq!(first["program"], *info);
            assert_eq!(first["writes"].as_array().unwrap().len(), 1);
            assert!(first["writes"][0]
                .as_str()
                .unwrap()
                .starts_with("放在环境变量 PAPER_TOKEN"));
            assert!(!info["warnings"].as_array().unwrap().is_empty());
            assert_eq!(info["fixed"], fixed);
            let mut item = json!({"target":target,"entry":"fold"});
            if fixed {
                assert_eq!(info["selected"], json!(exe));
            } else {
                assert!(info["candidates"].as_array().unwrap().contains(&json!(exe)));
                assert_eq!(info["args"], json!(args));
                item["program_path"] = json!(exe);
            }
            assert!(!desk.text(path).contains(PRIVATE));
            item
        })
        .collect();
    let params = json!({"items":items});
    desk.d.deny("secret.grant_again", params.clone());
    assert!(!desk.d.programs().exists());
    let result = desk.ok("secret.grant_again", params);
    let rows = result["results"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "{result}");
    for row in rows {
        assert_eq!(row["status"], "已放行", "{row}");
    }
    let asked = desk.asked();
    assert_eq!(asked.len(), 1);
    let shown = asked[0].summary.join("\n");
    taken_back::says(
        &shown,
        &[
            &format!("~/.local/bin/{name}"),
            "这段代码不归 Continuo 管，它以后变了不会再问你",
        ],
    );
    assert_eq!(
        shown.contains("会下载并运行"),
        matches!(name, "npx" | "uvx")
    );
    if fixed {
        assert!(!desk.d.programs().exists());
    } else {
        let path = desk.d.programs();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let map: Value = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        for id in CODEX.into_iter().chain(["claude-code-work", "hermes-work"]) {
            assert_eq!(map["programs"][id][name], json!(exe));
        }
    }
    let targets = TARGETS.map(|(t, _)| t);
    desk.settled(&targets);
    for (target, file) in TARGETS {
        let native = desk.text(file);
        assert!(native.contains(PRIVATE) && native.contains(exe.to_str().unwrap()));
        desk.ok(
            "secret.revoke",
            json!({"id":desk.fold,"target":target,"entry":"fold"}),
        );
        assert!(!desk.text(file).contains(PRIVATE));
    }
    desk.settled(&targets);
    let batch = json!({"batch":desk.batch});
    assert_eq!(
        desk.ok("local.takeover_revert_preview", batch.clone())["external_conflicts"],
        json!([])
    );
    desk.ok("local.takeover_revert", batch);
    assert!(desk.found() == desk.original);
}

#[test]
fn npx_across_three_agents() {
    cycle("npx", &["-y", "@scope/x"]);
}
#[test]
fn uvx_across_three_agents() {
    cycle("uvx", &["x"]);
}
#[test]
fn node_across_three_agents() {
    cycle("node", &[]);
}
#[test]
fn remote_across_three_agents() {
    cycle("mcp-remote", &["https://example.invalid/mcp"]);
}

#[test]
fn multiple_candidates_and_custom_paths_are_local_owner_choices() {
    let desk = fold("paper-runner", "plain");
    let map = desk.d.programs();
    let old = fs::read(&map).unwrap();
    let info = || {
        let list = desk.ok("secret.list", json!({}));
        list["first"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["target"] == "codex")
            .unwrap()["program"]
            .clone()
    };
    assert_eq!(info()["candidates"], json!([]));
    assert_eq!(info()["needs_choice"], true);
    let params = json!({"target":"codex","entry":"fold","id":desk.fold});
    let err = desk.call("secret.grant", params.clone()).unwrap_err();
    assert!(err.message.contains("绝对路径"));
    let custom = desk.d.put("bin/custom", "fictional", 0o700);
    let mut choose = params.clone();
    choose["program_path"] = json!(custom);
    desk.d.deny("secret.grant", choose.clone());
    let while_asking = custom.clone();
    let person = Person {
        meanwhile: Some(Arc::new(move || {
            fs::write(&while_asking, "changed").unwrap()
        })),
        ..Person::default()
    };
    let err = desk
        .by(&person, "secret.grant", choose.clone())
        .unwrap_err();
    assert_eq!(err.code, "confirmation_stale");
    assert_eq!(fs::read(&map).unwrap(), old);
    assert!(!desk.text(CONFIG).contains(PRIVATE));
    let done = desk.ok("secret.grant", choose);
    let writer = continuo_core::v2::writer::Writer::new(desk.d.svc.env().paths());
    let receipt = writer
        .receipt(done["receipt"].as_str().unwrap())
        .unwrap()
        .unwrap();
    for path in [&map, &desk.d.home.join(CONFIG)] {
        assert!(receipt.entries.iter().any(|e| e.written && &e.path == path));
    }
    assert_eq!(info_for(&desk, "codex")["selected"], json!(custom));
    let one = desk.d.put(".local/bin/paper-runner", "one", 0o700);
    let two = desk.d.put(".cargo/bin/paper-runner", "two", 0o700);
    let info = info_for(&desk, "hermes-work");
    assert_eq!(info["candidates"], json!([one, two]));
    assert_eq!(info["needs_choice"], true);
    let err = desk.grant("hermes-work", "fold").unwrap_err();
    assert!(err.message.contains("多个"));
    desk.ok(
        "secret.grant",
        json!({"target":"hermes-work","entry":"fold","id":desk.fold,"program_path":two}),
    );
    assert!(desk
        .text(".hermes/config.yaml")
        .contains(two.to_str().unwrap()));
    assert_eq!(info_for(&desk, "codex")["selected"], json!(custom));
    assert_eq!(
        desk.has("fold"),
        all(&["codex", "codex/work", "codex/personal", "hermes-work"])
    );
    desk.ok("recovery.create", json!({}));
    desk.d.timed().unwrap();
    let list = desk.ok("secret.list", json!({}));
    assert_eq!(list["again"].as_array().unwrap().len(), 2);
    let items:Vec<_> = list["again"].as_array().unwrap().iter().map(|r| json!({"target":r["target"],"entry":"fold","program_path":r["program"]["selected"]})).collect();
    let done = desk.ok("secret.grant_again", json!({"items":items}));
    assert_eq!(done["results"].as_array().unwrap().len(), 2);
    assert!(done["results"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["status"] == "已放行"));
}

fn info_for(desk: &Desk, target: &str) -> Value {
    let list = desk.ok("secret.list", json!({}));
    list["uses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["target"] == target && r["entry"] == "fold")
        .unwrap()["program"]
        .clone()
}

#[test]
fn grant_problems_are_visible_before_takeover() {
    let d = Device::new();
    d.publish();
    let invalid = d.put(".config/continuo/not-a-program", "fictional", 0o700);
    let mut config = String::new();
    for (name, command, arg) in [
        ("missing", "paper-runner", "scripts/absent.js"),
        ("escape", "paper-runner", "../outside.py"),
        ("unsafe", invalid.to_str().unwrap(), "plain"),
        ("ok", "paper-runner", "@scope/server-x"),
    ] {
        config.push_str(&format!("[mcp_servers.{name}]\ncommand={command:?}\nargs=[{arg:?}]\nenv={{API_KEY={PRIVATE:?}}}\n"));
    }
    d.put(".codex/config.toml", &config, 0o600);
    let preview = d
        .call(
            "import.batch_preview",
            json!({"sources":[{"agent":"codex","root":"~/.codex"}]}),
        )
        .unwrap();
    let mut seen = 0;
    for row in preview["items"].as_array().unwrap() {
        let warning = &row["grant_warning"];
        match row["id"].as_str().unwrap() {
            "missing" => taken_back::says(warning.as_str().unwrap(), &["第 1 个参数", "不存在"]),
            "escape" => taken_back::says(warning.as_str().unwrap(), &["第 1 个参数", ".."]),
            "unsafe" => taken_back::says(warning.as_str().unwrap(), &["配置目录"]),
            "ok" => assert!(warning.is_null()),
            _ => continue,
        }
        if !warning.is_null() {
            assert!(row["warnings"].as_array().unwrap().contains(warning));
        }
        seen += 1;
    }
    assert_eq!(seen, 4);
}

#[test]
fn one_missing_profile_can_choose_with_the_other_connections() {
    let desk = Desk::new();
    desk.map(&[("codex/work", "")]);
    let missing = desk.stopped("codex", "fold");
    assert_eq!(missing["target"], "codex/work");
    let file = desk.d.home.join("bin/fold");
    let items = json!({"items":[
        {"target":"codex/work","entry":"fold","program_path":file},
        {"target":"codex","entry":"press"}
    ]});
    let done = desk.ok("secret.grant_again", items);
    let rows = done["results"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(row["status"], "已放行", "{row}");
    }
    assert_eq!(desk.has("fold"), all(&CODEX));
    assert_eq!(desk.has("press"), all(&CODEX));
    desk.settled(&CODEX);
}

#[test]
fn refuse_non_executables_and_config_links_without_touching_any_mapping() {
    use std::os::unix::fs::symlink;
    let desk = fold("paper-runner", "plain");
    let plain = desk.d.put("bin/plain", "fixture", 0o600);
    let internal = desk.d.put(".config/continuo/hidden", "fixture", 0o700);
    let inside = internal.with_extension("link");
    symlink(desk.d.home.join("bin/fold"), &inside).unwrap();
    let outside = desk.d.home.join("bin/alias");
    symlink(&internal, &outside).unwrap();
    let indirect = desk.d.home.join("bin/shortcut");
    symlink(&inside, &indirect).unwrap();
    let before = desk.found();
    let map = fs::read(desk.d.programs()).unwrap();
    for bad in [
        plain,
        internal,
        inside,
        outside,
        indirect,
        PathBuf::from("relative"),
    ] {
        let error = desk
            .call(
                "secret.grant",
                json!({
                    "target":"codex","entry":"fold","id":desk.fold,"program_path":bad
                }),
            )
            .unwrap_err();
        assert_eq!(error.code, "blocked");
        assert_ne!(error.message, "待配置");
        assert_eq!(desk.found(), before);
        assert_eq!(fs::read(desk.d.programs()).unwrap(), map);
    }
    assert!(desk.asked().is_empty());
}

#[test]
fn a_missing_relative_script_names_the_argument_in_list_and_grant() {
    let desk = fold("fold-mcp", "--script=absent/index.js");
    let info = info_for(&desk, "codex");
    taken_back::says(info["error"].as_str().unwrap(), &["第 1 个参数", "不存在"]);
    let error = desk.grant("codex", "fold").unwrap_err();
    taken_back::says(&error.message, &["第 1 个参数", "不存在", "fold"]);
    assert!(desk.asked().is_empty());
    assert!(!desk.text(CONFIG).contains(PRIVATE));
}
