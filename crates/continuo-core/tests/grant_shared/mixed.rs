//! A connection with a released secret and a field in the open beside it, in a file that other
//! connections are written to as well. What `local.status` says goes by the last receipt of each
//! file; who released what is in an earlier one.
use super::{taken_back::solo, *};

/// The person changes the field in the open. What is offered for it, and what comes of each
/// offer, is the same whether or not something else was written to the file since the release.
#[test]
fn a_later_write_to_the_file_does_not_hide_the_release() {
    let desk = solo();
    let press = &desk.press;
    let mixed = format!("transport = \"http\"\nurl = \"https://pair.paper.invalid/mcp\"\n[headers]\nX-Team = \"alpha\"\nAuthorization = \"Bearer ${{secret:{press}}}\"\n");
    let open = "transport = \"http\"\nurl = \"https://open.paper.invalid/mcp\"\n";
    desk.d.reviewed("mcp/pair.toml", &mixed);
    desk.d.reviewed("mcp/open.toml", open);
    desk.d.reviewed(
        "sets/solo.toml",
        "title = \"Solo\"\nmcp = [\"press\", \"pair\", \"open\"]\n",
    );
    desk.d.timed().unwrap();
    desk.accept_all();
    desk.ok(
        "secret.grant",
        json!({"target": "codex/work", "id": press, "entry": "pair"}),
    );
    let alone = edited(&desk);

    let moved = open.replace("open.paper", "moved.paper");
    desk.d.reviewed("mcp/open.toml", &moved);
    desk.d.timed().unwrap();
    desk.accept_all();
    assert!(desk.text(CONFIG).contains("moved.paper.invalid"));
    assert_eq!(edited(&desk), alone);
}

/// `alpha` is `beta` for a while: the row of the connection, and what a preview of each answer
/// says. Nothing of it has the secret.
fn edited(desk: &Desk) -> Vec<String> {
    let text = desk.text(CONFIG);
    let at = desk.d.home.join(CONFIG);
    let region = || {
        let status = desk.ok("local.status", json!({}));
        let mut rows = status["targets"].as_array().unwrap().iter();
        let row = rows.find(|t| t["target"] == "codex/work").unwrap();
        let mut regions = row["regions"].as_array().unwrap().iter();
        let found = regions.find(|r| r["region"]["locator"] == "/mcp_servers/pair");
        found.unwrap().clone()
    };
    assert_eq!(region()["status"], "clean");
    assert!(text.contains("alpha") && text.contains(PRIVATE));
    fs::write(&at, text.replace("alpha", "beta")).unwrap();
    let row = region();
    let mut out = vec![format!("{} {}", row["status"], row["actions"])];
    for action in ["reclaim", "restore", "unmanage"] {
        let params = json!({"target": "codex/work", "path": at, "locator": "/mcp_servers/pair", "action": action});
        let said = desk.call("local.reclaim_preview", params);
        let offered = row["actions"].as_array().unwrap().contains(&json!(action));
        assert_eq!(said.is_ok(), offered, "{action} {row} {said:?}");
        let said = said.map(|_| "ok".to_owned());
        out.push(format!(
            "{action} {}",
            said.unwrap_or_else(|e| e.to_string())
        ));
    }
    fs::write(&at, text).unwrap();
    assert_eq!(region()["status"], "clean");
    out
}
