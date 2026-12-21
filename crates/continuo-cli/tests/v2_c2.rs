#[path = "../src/v2/encrypt.rs"]
mod encrypt;
use serde_json::json;
#[test]
fn cli_uses_the_library_method_and_accepts_no_sensitive_or_approval_args() {
    for (path, kind) in [
        ("notes/paper.md", "note"),
        ("skills/paper", "skill"),
        ("skills/paper/", "skill"),
    ] {
        assert_eq!(
            encrypt::parse(&[path.into()]).unwrap(),
            ("library.encrypt", json!({"kind":kind,"id":"paper"}))
        );
    }
    for args in [
        "",
        "secret paper",
        "notes/../paper.md",
        "skills/../paper",
        "/notes/paper.md",
        "notes/paper.md.age",
        "skills/paper/SKILL.md",
        "skills/paper --approve",
        "notes/paper.md --password fake",
        "note",
        "skill /tmp/paper",
    ] {
        let argv = args
            .split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>();
        let err = encrypt::parse(&argv).unwrap_err();
        assert!(!format!("{err:?}").contains("fake"));
    }
}
