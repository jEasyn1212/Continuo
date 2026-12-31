//! Take over a connection that mixes an encrypted credential with a
//! reference which must be left for the agent to interpret.
use super::*;

fn header() -> Desk {
    Desk::with(Some(&format!(
        r#"
[mcp_servers.press]
url = "https://press.paper.invalid/mcp"
env_http_headers = {{ X-Team = "PAPER_TEAM" }}
http_headers = {{ Authorization = "Bearer {PRIVATE}" }}
"#
    )))
}

fn stdio(extra: &str) -> Desk {
    Desk::with(Some(&format!(
        r#"
[mcp_servers.fold]
command = "fold-mcp"
{extra}
env = {{ PAPER_TOKEN = "{PRIVATE}" }}
"#
    )))
}

const LANDINGS: [(&str, &str); 3] = [
    ("codex/work", CONFIG),
    ("claude-code-work", ACCOUNT),
    ("hermes-work", ".hermes/config.yaml"),
];

fn check_native(desk: &Desk, path: &str, entry: &str, name: &str, released: bool) {
    let file = desk.text(path);
    assert_eq!(file.matches(PRIVATE).count(), usize::from(released));
    let doc: Value = match path {
        CONFIG => toml::from_str(&file).unwrap(),
        ACCOUNT => serde_json::from_str(&file).unwrap(),
        _ => serde_yaml::from_str(&file).unwrap(),
    };
    let table = if path == ACCOUNT {
        "mcpServers"
    } else {
        "mcp_servers"
    };
    let server = &doc[table][entry];
    if released {
        if entry == "press" {
            let headers = if path == CONFIG {
                "http_headers"
            } else {
                "headers"
            };
            assert_eq!(
                server[headers]["Authorization"],
                format!("Bearer {PRIVATE}")
            );
        } else {
            assert_eq!(server["env"]["PAPER_TOKEN"], PRIVATE);
        }
    }
    match (entry, name, path) {
        ("press", _, CONFIG) => assert_eq!(server["env_http_headers"]["X-Team"], name),
        ("press", _, _) => assert_eq!(server["headers"]["X-Team"], format!("${{{name}}}")),
        (_, "HOME", CONFIG) => assert_eq!(server["env_vars"], json!(["HOME"])),
        (_, "HOME", _) => assert_eq!(server["env"]["HOME"], "${HOME}"),
        _ => assert_eq!(server["args"], json!(["${PAPER_ARG}"])),
    }
}

fn round_trip(desk: Desk, entry: &str, name: &str, place: &str) {
    let (to, secret) = match entry {
        "press" => ("https://press.paper.invalid/mcp", "请求头 Authorization"),
        _ => ("bin/fold", "环境变量 PAPER_TOKEN"),
    };
    for (target, path) in LANDINGS {
        desk.release(target, entry);
        let asked = desk.asked();
        assert_eq!(asked.len(), 1);
        let summary = asked[0].summary.join("\n");
        taken_back::says(
            &summary,
            &[
                target,
                entry,
                path,
                to,
                desk.secret(entry),
                secret,
                "只写名字",
                "不读取变量值",
                &format!("{place} 引用 {name}"),
            ],
        );
        check_native(&desk, path, entry, name, true);
        assert!(desk.has(entry).contains(target));
    }
    let targets = LANDINGS.map(|(target, _)| target);
    desk.settled(&targets);
    for (target, path) in LANDINGS {
        desk.ok(
            "secret.revoke",
            json!({"target":target, "entry":entry, "id":desk.secret(entry)}),
        );
        check_native(&desk, path, entry, name, false);
    }
    assert!(desk.has(entry).is_empty());
    desk.settled(&targets);
}

#[test]
fn header_reference() {
    round_trip(header(), "press", "PAPER_TEAM", "请求头 X-Team");
}

#[test]
fn env_reference() {
    round_trip(
        stdio("env_vars = ['HOME']"),
        "fold",
        "HOME",
        "环境变量 HOME",
    );
}

#[test]
fn argument_reference() {
    round_trip(
        stdio("args = ['${PAPER_ARG}']"),
        "fold",
        "PAPER_ARG",
        "第 1 个参数",
    );
}

fn change(desk: &Desk, old: &str, new: &str) {
    let path = "mcp/press.toml";
    let text = fs::read_to_string(desk.d.root().join(path)).unwrap();
    assert!(text.contains(old));
    desk.d.reviewed(path, &text.replace(old, new));
    desk.d.timed().unwrap();
    assert_ne!(desk.ok("sync.held", json!({}))["held"], json!([]));
}

#[test]
fn changing_a_reference_in_the_library_requires_a_fresh_release() {
    let desk = header();
    desk.release("codex/work", "press");
    desk.asked();
    change(&desk, "PAPER_TEAM", "OTHER_TEAM");
    check_native(&desk, CONFIG, "press", "PAPER_TEAM", true);
    desk.accept_all();
    check_native(&desk, CONFIG, "press", "OTHER_TEAM", false);
    assert!(desk.has("press").is_empty());
    desk.asked();
    desk.release("codex/work", "press");
    let asked = desk.asked();
    assert_eq!(asked.len(), 1);
    taken_back::says(&asked[0].summary.join("\n"), &["X-Team 引用 OTHER_TEAM"]);
    check_native(&desk, CONFIG, "press", "OTHER_TEAM", true);
}

#[test]
fn an_edited_reference_beside_a_released_secret_is_preserved() {
    let desk = header();
    for (target, path) in LANDINGS {
        desk.release(target, "press");
        let original = desk.text(path);
        let edited = original.replace("PAPER_TEAM", "OTHER_TEAM");
        assert_ne!(original, edited);
        let file = desk.d.home.join(path);
        fs::write(&file, &edited).unwrap();
        // As for any edit beside a live secret, the grant record cannot
        // attest to this file. The secret may still be there.
        let (state, steps) = taken_back::row(&desk, target, "press");
        assert_eq!(state, "unknown");
        taken_back::says(&steps, &["press", "还有允许使用的密钥", "secret.revoke"]);
        let e = desk
            .call("local.apply", json!({"target":target}))
            .unwrap_err();
        assert_eq!(e.code, "external_change", "{e}");
        assert_eq!(desk.text(path), edited);
        fs::write(file, original).unwrap();
    }
}

#[test]
fn a_variable_address_is_not_a_known_recipient() {
    let desk = header();
    change(&desk, "press.paper.invalid", "${HOST}");
    desk.accept_all();
    desk.asked();
    let before = desk.found();
    for (target, _) in LANDINGS {
        let err = desk.grant(target, "press").unwrap_err();
        assert_eq!(err.code, "blocked");
        let words = ["网址含变量引用", "无法确定密钥", "固定地址"];
        taken_back::says(&err.message, &words);
        let list = desk.ok("secret.list", json!({}));
        let usage = list["uses"]
            .as_array()
            .unwrap()
            .iter()
            .find(|u| u["target"] == target && u["entry"] == "press")
            .unwrap();
        assert_eq!(usage["status"], "pending");
        taken_back::says(usage["why"].as_str().unwrap(), &words);
    }
    assert!(desk.asked().is_empty());
    assert_eq!(desk.found(), before);
}
