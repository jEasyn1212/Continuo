//! Exercise the same rows through discovery, commit, takeover and owner confirmation.
use super::*;

const OPAQUE: &str = "paper9081canary7214sail";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Expected {
    Ready,
    NoSecret,
    Blocked,
    Warn(&'static str),
}

#[test]
fn intake_and_confirmation_agree_for_common_commands_and_urls() {
    use Expected::*;
    let d = Device::new();
    d.put(".claude/CLAUDE.md", "A blue desk.\n", 0o644);
    d.put(ACCOUNT, "{}", 0o600);
    d.publish();
    setup_device(&d);
    d.put(
        ".local/lib/node_modules/@openai/codex/package.json",
        r#"{"name":"@openai/codex","version":"0.177.4"}"#,
        0o644,
    );
    let python = d.put("env/bin/python", "fictional", 0o700);
    let script = d.put("work/server.py", "fictional", 0o600);
    let work = d.home.join("work");
    let login = format!("paper:{PASTED}");
    let pg = format!("postgresql://{login}@db.paper.invalid/x");
    #[rustfmt::skip]
    let cases: &[(&str,&str,&[&str], Expected)] = &[
        ("count","npx",&["-y","paper-x","--max-tokens=4096"],Ready),
        ("countsplit","npx",&["-y","paper-x","--max-tokens","4096"],Ready),
        ("plain","npx",&["--max-tokens=4096"],NoSecret),
        ("timeout","npx",&["-y","mcp-remote","https://mcp.paper.invalid/mcp","--auth-timeout","60"],Ready),
        ("switch","npx",&["@playwright/mcp","--save-session"],Ready),
        ("file","npx",&["--key","/etc/paper/server.key"],Ready),
        ("toggle","docker",&["run","-e","MCP_AUTH_ENABLED=false","-e","PAPER_TOKEN","paper-image"],Ready),
        ("token","npx",&["mcp-remote","https://mcp.paper.invalid/mcp","--header","Authorization: token ${PAPER_TOKEN}"],Ready),
        ("reference","npx",&["-y","mcp-remote","https://mcp.paper.invalid/mcp","--header","Authorization:${AUTH_HEADER}"],Ready),
        ("bearer","npx",&["-y","mcp-remote","https://mcp.paper.invalid/mcp","--header","Authorization: Bearer ${PAPER_TOKEN}"],Ready),
        ("basic","npx",&["-H","Authorization: bASic ${PAPER_TOKEN}"],Ready),
        ("github","npx",&["-y","@modelcontextprotocol/server-github"],Ready),
        ("package","npx",&["--package","@paper/tool@1.2.3","tool-bin"],Ready),
        ("packageeq","npx",&["-y","--package=@paper/tool","--","tool-bin"],Ready),
        ("owner","npx",&["-y","owner/repo"],Ready),
        ("uvfrom","uvx",&["--from","paper-tool==1.0","paper-tool"],Ready),
        ("uvgit","uvx",&["--from","git+https://code.paper.invalid/x/y@main","y"],Ready),
        ("zone","uvx",&["paper-time","--local-timezone=America/New_York"],Ready),
        ("directory","uv",&["--directory",work.to_str().unwrap(),"run","server.py"],Ready),
        ("python",python.to_str().unwrap(),&[script.to_str().unwrap()],Ready),
        ("ghcr","docker",&["run","-i","--rm","-e","GITHUB_PERSONAL_ACCESS_TOKEN","ghcr.io/github/github-mcp-server"],Ready),
        ("hub","docker",&["run","-e","PAPER_TOKEN","mcp/brave-search"],Ready),
        ("flat","docker",&["run","-e","PAPER_TOKEN","paper-image:latest"],Ready),
        ("volume","docker",&["run","-v","/opt/work:/data","paper-image"],Ready),
        ("opaque","node",&["server.js","--label",OPAQUE],Ready),
        ("jsonplain","npx",&["--config",r#"{"apiKey":"${NAME}","saveSession":true}"#],Ready),
        ("shellplain","sh",&["-c","FOO=1 MCP_AUTH_ENABLED=false npx paper --max-tokens 4096"],Ready),
        ("figma","npx",&["figma-developer-mcp","--figma-api-key",PASTED],Blocked),
        ("figmaeq","npx",&["figma-developer-mcp","--figma-api-key=tulip-anchor-771"],Blocked),
        ("authtoken","npx",&["--auth-token",PASTED],Blocked),
        ("client","npx",&["--client-secret",PASTED],Blocked),
        ("apikey","npx",&["--api-key",PASTED],Blocked),
        ("dotenv","docker",&["run","-e","OTHER_API_KEY=tulip-anchor-771","paper-image"],Blocked),
        ("header","npx",&["mcp-remote","https://mcp.paper.invalid/mcp","--header","Authorization: Bearer tulip-anchor-771"],Blocked),
        ("creds","npx",&["paper-pg",&pg],Blocked),
        ("query","npx",&["mcp-remote","https://mcp.paper.invalid/mcp?token=tulip-anchor-771"],Blocked),
        ("smithery","npx",&["-y","@smithery/cli","run","@paper/x","--config",r#"{"apiKey":"tulip-anchor-771"}"#],Blocked),
        ("nested","node",&[r#"{"items":[{"clientSecret":"tulip-anchor-771"}]}"#],Blocked),
        ("shellenv","sh",&["-c","FOO=1 API_KEY=tulip-anchor-771 npx paper"],Blocked),
        ("shellflag","sh",&["-c","npx paper --client-secret 'tulip-anchor-771'"],Blocked),
        ("shellheader","sh",&["-c",r#"curl -H "Authorization: Bearer tulip-anchor-771" https://paper.invalid"#],Blocked),
        ("missing","node",&["./absent.js"],Warn("不存在")),
        ("escape","node",&["../absent.js"],Warn("..")),
        ("host","npx",&["-y","mcp-remote","https://${PAPER_HOST}/mcp"],Warn("变量")),
        ("external","npx",&["-y","mcp-remote","http://mcp.paper.invalid/mcp"],Warn("https")),
        ("version","npx",&["mcp-remote@1.2.3","http://192.168.1.5:8123/mcp"],Warn("https")),
        ("direct","mcp-remote",&["http://localhost/mcp"],Warn("https")),
        ("loop","mcp-remote",&["http://127.0.0.1:8811/mcp"],Ready),
        ("loopipv","npx",&["mcp-remote@latest","http://[::1]:8811/mcp"],Ready),
        ("otherurl","node",&["paper.js","http://mcp.paper.invalid/mcp"],Ready),
        ("othervar","node",&["paper.js","https://${PAPER_HOST}/mcp"],Ready),
        ("httplan","http://192.168.1.5:8123/mcp",&[],Warn("https")),
        ("httpvar","https://${PAPER_HOST}/mcp",&[],Warn("变量")),
        ("httpbasic","https://mcp.paper.invalid/mcp",&[],Blocked),
        ("httpok","https://mcp.paper.invalid/mcp",&[],Ready),
        ("httploop","http://127.0.0.1/mcp",&[],Ready),
        ("httpipv","http://[::1]/mcp",&[],Ready),
    ];
    assert!(cases.len() >= 40);
    let mut config = String::new();
    for &(name, command, args, expected) in cases {
        config.push_str(&format!("[mcp_servers.{name}]\n"));
        if command.starts_with("http") {
            let scheme = if name == "httpbasic" {
                "Basic"
            } else {
                "Bearer"
            };
            config.push_str(&format!(
                "url={command:?}\nhttp_headers={{Authorization=\"{scheme} {PRIVATE}\"}}\n"
            ));
        } else {
            if !command.contains('/') {
                d.put(&format!(".local/bin/{command}"), "fictional", 0o700);
            }
            config.push_str(&format!("command={command:?}\nargs={}\n", json!(args)));
            if name == "reference" {
                config.push_str(&format!("env={{AUTH_HEADER=\"Bearer {PRIVATE}\"}}\n"));
            } else if expected != NoSecret {
                config.push_str(&format!("env={{PAPER_TOKEN={PRIVATE:?}}}\n"));
            }
        }
    }
    d.put(CONFIG, &config, 0o600);
    let desk = Desk {
        d,
        person: Person::default(),
        press: String::new(),
        fold: String::new(),
        batch: Value::Null,
        original: vec![],
    };
    let check = |out: &str| {
        for value in [PASTED, PRIVATE, OPAQUE] {
            assert!(!out.contains(value), "sensitive text in output");
        }
    };
    let mut params = json!({"sources":[{"agent":"claude-code","root":"~/.claude"},{"agent":"codex","root":"~/.codex"}]});
    let preview = desk.ok("import.batch_preview", params.clone());
    check(&preview.to_string());
    let mut choices = json!({});
    for row in preview["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] != "mcp")
    {
        choices[row["key"].as_str().unwrap()] = json!({"id":"desk","set":"common","encrypt":false});
    }
    for &(name, _, _, expected) in cases {
        let row = preview["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == name)
            .unwrap_or_else(|| panic!("missing {name}"));
        assert_eq!(
            row["selectable"],
            expected != Blocked,
            "{name}: {}",
            row["warnings"]
        );
        if name == "httpbasic" {
            assert!(row["warnings"].to_string().contains("请求头"));
        } else if let Warn(reason) = expected {
            assert!(
                row["grant_warning"]
                    .as_str()
                    .is_some_and(|s| s.contains(reason)),
                "{name}: {}",
                row["grant_warning"]
            );
            assert!(row["warnings"]
                .as_array()
                .unwrap()
                .contains(&row["grant_warning"]));
        } else {
            assert!(
                row["grant_warning"].is_null(),
                "{name}: {}",
                row["grant_warning"]
            );
        }
        if expected == Blocked {
            assert!(!row["warnings"].as_array().unwrap().is_empty(), "{name}");
            continue;
        }
        let mut answers = json!({});
        for field in row["secrets"].as_array().unwrap() {
            answers[field["key"].as_str().unwrap()] = if field["uncertain"] == true {
                json!("plain")
            } else {
                json!("encrypted")
            };
        }
        choices[row["key"].as_str().unwrap()] = json!({"id":name,"set":"common","secrets":answers});
    }
    params["choices"] = choices;
    let preview = desk.ok("import.batch_preview", params.clone());
    check(&preview.to_string());
    params["preview"] = preview["digest"].clone();
    check(&desk.ok("import.batch_commit", params).to_string());
    desk.d.timed().unwrap();
    let plan = desk.ok("local.takeover_preview", json!({}));
    check(&plan.to_string());
    assert_eq!(plan["ready"], true, "{}", plan["blockers"]);
    check(
        &desk
            .ok("local.takeover", json!({"plan":plan["plan"]}))
            .to_string(),
    );
    check(&format!("{:?}", desk.asked()));
    let list = desk.ok("secret.list", json!({}));
    check(&list.to_string());
    let mut ready = vec![];
    for &(name, command, _, expected) in cases {
        assert_eq!(
            desk.d.root().join(format!("mcp/{name}.toml")).exists(),
            expected != Blocked,
            "{name}"
        );
        let row = list["uses"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["entry"] == name && r["target"] == "codex");
        if matches!(expected, Blocked | NoSecret) {
            assert!(row.is_none(), "{name}");
            continue;
        }
        let row = row.unwrap_or_else(|| panic!("no use for {name}"));
        if let Warn(reason) = expected {
            assert!(
                row["why"].as_str().is_some_and(|s| s.contains(reason)),
                "{name}: {}",
                row["why"]
            );
            if !command.starts_with("http") {
                assert_eq!(row["program"]["error_in"], "arguments", "{name}");
            }
            let error = desk
                .call(
                    "secret.grant",
                    json!({"target":"codex","entry":name,"id":row["id"]}),
                )
                .unwrap_err();
            check(&format!("{error:?}"));
            assert!(error.message.contains(reason), "{name}: {}", error.message);
            assert!(desk.asked().is_empty());
        } else {
            assert!(row["why"].is_null(), "{name}: {}", row["why"]);
            let mut item = json!({"target":"codex","entry":name});
            if !command.starts_with("http") && !command.contains('/') {
                item["program_path"] = json!(desk.d.home.join(".local/bin").join(command));
            }
            ready.push(item);
        }
    }
    check(
        &desk
            .ok("secret.grant_again", json!({"items":ready}))
            .to_string(),
    );
    let prompts = desk.asked();
    assert_eq!(prompts.len(), 1);
    check(&format!("{prompts:?}"));
    let summary = prompts[0].summary.join("\n");
    for &(name, _, _, expected) in cases {
        assert_eq!(
            summary.contains(&format!("连接「{name}」")),
            expected == Ready,
            "{name}"
        );
    }
    assert!(summary.contains("（不显示）"));
    assert!(desk.text(CONFIG).contains(OPAQUE));
    check(&desk.ok("local.status", json!({})).to_string());
}
