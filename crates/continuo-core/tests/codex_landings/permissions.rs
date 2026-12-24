//! A file with a setuid, setgid or sticky bit cannot be put back as it was, so nothing changes or
//! removes it, and every preview says so before anybody is asked.
use super::{halfway::tree, *};
use std::os::unix::fs::PermissionsExt;

const TARGET: &str = "claude-desk";
const FILE: &str = ".claude-desk/CLAUDE.md";

#[test]
fn a_file_with_a_special_bit_is_refused_before_anybody_is_asked() {
    let lab = house();
    let file = lab.home.join(FILE);
    let mode = |mode| fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
    let why = |error: &Error| {
        assert_eq!(error.code, "blocked", "{error}");
        let details = error.details.clone().unwrap();
        assert_eq!(details["reason"], "special_permissions", "{details}");
        assert_eq!(details["path"], format!("~/{FILE}"));
    };
    let refused = |method: &str, params: Value| {
        let was = tree(&lab);
        let (result, shown) = lab.confirmed(method, params);
        why(&result.unwrap_err());
        assert!(shown.is_empty(), "{shown:?}");
        assert!(tree(&lab) == was);
    };
    let old = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    mode(0o4000 | old);
    why(&lab.fail("local.plan", json!({ "target": TARGET }), "blocked"));
    refused("local.apply", json!({ "target": TARGET }));
    mode(old);
    apply(&lab, TARGET);
    let old_text = fs::read_to_string(&file).unwrap();
    for bit in [0o4000, 0o2000, 0o1000] {
        // Nothing to write: nothing to refuse.
        mode(bit | old);
        lab.ok("local.plan", json!({ "target": TARGET }));

        // The text of the person's own part is not the point.
        let edited = old_text.replace("Label every folder.", "Label every box.");
        assert_ne!(edited, old_text);
        fs::write(&file, &edited).unwrap();
        mode(bit | old);
        let status = lab.ok("local.status", json!({}));
        let targets = status["targets"].as_array().unwrap();
        let rows = targets.iter().find(|t| t["target"] == TARGET).unwrap();
        let mut rows = rows["regions"].as_array().unwrap().iter();
        let region = &rows.find(|r| r["status"] == "edited").unwrap()["region"];
        let params = json!({
            "target": TARGET, "action": "restore",
            "path": region["path"], "locator": region["locator"],
        });
        why(&lab.fail("local.reclaim_preview", params.clone(), "blocked"));
        refused("local.reclaim", params);
        fs::write(&file, &old_text).unwrap();
        mode(bit | old);

        // A round would write the new text by itself. It says why it did not.
        let text = format!("Write the test {bit} times.\n");
        let body = note("House rules", &text);
        lab.landed(&[("notes/house.md", body.as_bytes(), false)]);
        let was = tree(&lab);
        let run = lab.ok("sync.run", json!({}));
        let error = &run["apply"]["error"];
        assert_eq!(error["details"]["reason"], "special_permissions", "{run:#}");
        assert_eq!(error["details"]["path"], format!("~/{FILE}"));
        assert!(tree(&lab) == was);

        mode(old);
        let run = lab.ok("sync.run", json!({}));
        assert!(run["apply"]["error"].is_null(), "{run:#}");
        assert!(fs::read_to_string(&file).unwrap().contains(&text));
        // For the next bit.
        let body = note("House rules", HOUSE);
        lab.landed(&[("notes/house.md", body.as_bytes(), false)]);
        lab.ok("sync.run", json!({}));
        assert_eq!(fs::read_to_string(&file).unwrap(), old_text);
    }
}
