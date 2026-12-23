//! One secret for several connections of one agent: the same token for a service on trial and the
//! one in use.
use super::*;

#[test]
fn one_secret_for_two_connections_is_released_for_each_of_them() {
    let desk = Desk::new();
    let read = |path: &str| fs::read_to_string(desk.d.root().join(path)).unwrap();
    let press = read("mcp/press.toml");
    let trial = press.replace("press.paper.invalid", "trial.paper.invalid");
    assert_ne!(press, trial);
    desk.d.reviewed("mcp/trial.toml", &trial);
    let mut set: toml_edit::DocumentMut = read("sets/common.toml").parse().unwrap();
    set["mcp"].as_array_mut().unwrap().push("trial");
    desk.d.reviewed("sets/common.toml", &set.to_string());
    desk.d.timed().unwrap();
    desk.accept_all();
    desk.asked();
    assert_eq!(desk.has("press"), all(&[]));

    // Nobody guesses which one is meant, and both are named.
    let which = json!(["press", "trial"]);
    let why = desk.stopped("codex", "press");
    assert_eq!(why["reason"], "ambiguous_route");
    assert_eq!(why["entries"], which);
    assert!(desk.asked().is_empty());

    let one = |method: &str, entry: &str| {
        let params = json!({"target": "codex", "id": desk.press, "entry": entry});
        desk.ok(method, params)
    };
    let done = one("secret.grant", "press");
    assert_eq!(done["status"], "已放行");
    assert_eq!(done["entry"], "press");
    assert_eq!(done["targets"], json!(CODEX));
    let asked = desk.asked();
    assert_eq!(asked.len(), 1);
    let shown = asked[0].summary.join("\n");
    assert!(shown.contains("press.paper.invalid"), "{shown}");
    assert!(!shown.contains("trial"), "{shown}");
    assert_eq!(desk.has("press"), all(&CODEX));
    assert_eq!(desk.has("trial"), all(&[]));
    assert_eq!(desk.text(CONFIG).matches(PRIVATE).count(), 1);
    desk.settled(&CODEX);
    assert_eq!(desk.has("press"), all(&CODEX));

    one("secret.grant", "trial");
    assert_eq!(desk.asked().len(), 1);
    for entry in ["press", "trial"] {
        assert_eq!(desk.has(entry), all(&CODEX), "{entry}");
    }
    assert_eq!(desk.text(CONFIG).matches(PRIVATE).count(), 2);
    desk.settled(&CODEX);

    let params = json!({"target": "codex", "id": desk.press});
    let e = desk.call("secret.revoke", params.clone()).unwrap_err();
    assert_eq!(e.details.unwrap()["entries"], which);
    one("secret.revoke", "press");
    assert_eq!(desk.has("press"), all(&[]));
    assert_eq!(desk.has("trial"), all(&CODEX));
    // One is left: that one is meant.
    desk.ok("secret.revoke", params);
    assert_eq!(desk.has("trial"), all(&[]));
    assert!(!desk.text(CONFIG).contains(PRIVATE));
    desk.settled(&CODEX);
}
