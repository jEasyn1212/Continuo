//! An agent that is newer than every version Continuo was tried with, up to the next major one:
//! it is written for like any other, and only the page of its landing says so.
use super::{
    stopped::{Installed, CLAUDE, CODEX, HERMES},
    *,
};

/// Now it says that it is `version`.
fn updated(lab: &Lab, it: &Installed, version: &str) {
    let says = fs::read_to_string(lab.home.join(it.says)).unwrap();
    let text = match says.parse::<Value>() {
        Ok(mut about) if about.is_object() => {
            about["version"] = json!(version);
            about.to_string()
        }
        _ => format!("{version}\n"),
    };
    fs::write(lab.home.join(it.says), text).unwrap();
}

/// What the page of its landing is told, and that the other two say nothing of the kind.
fn status(lab: &Lab, it: &Installed) -> Value {
    let status = lab.ok("local.status", json!({}));
    for other in [CLAUDE, CODEX, HERMES]
        .iter()
        .filter(|o| o.agent != it.agent)
    {
        assert_eq!(
            stopped::row(&status["targets"], other.agent)["newer"],
            Value::Null
        );
    }
    stopped::row(&status["targets"], it.agent)
}

fn is_written_for(it: &Installed, tried: &str, newer: &[&str], stops: &[&str]) {
    let lab = Lab::new();
    three_agents(&lab);
    lab.take_over();
    updated(&lab, it, tried);
    assert_eq!(status(&lab, it)["newer"], Value::Null, "{tried} was tried");
    for version in newer {
        // An update alone changes nothing and asks for nothing.
        lab.ok("sync.run", json!({}));
        let (before, records) = (
            native(&lab),
            lab.ok("sync.held", json!({}))["records"].clone(),
        );
        updated(&lab, it, version);
        let apply = lab.ok("sync.run", json!({}))["apply"].clone();
        assert_eq!(apply["held"], json!([]), "{version}: {apply}");
        assert_eq!(apply.get("stopped"), None, "{version}: {apply}");
        assert_eq!(native(&lab), before);
        let listed = lab.ok("sync.held", json!({}));
        assert_eq!(
            (&listed["held"], &listed["records"]),
            (&json!([]), &records)
        );

        let row = status(&lab, it);
        let said = &row["newer"];
        assert_eq!(row["stopped"], Value::Null, "{row}");
        assert_eq!(
            (&said["agent"], &said["version"]),
            (&json!(it.agent), &json!(version))
        );
        let what = said["what"].as_str().unwrap();
        for part in [
            it.name,
            version,
            "比我们试过的新，写入照常",
            "请先更新 Continuo",
            "可以在这里退回",
        ] {
            assert!(what.contains(part), "{part}: {what}");
        }

        // A text goes there by itself, is read back, and can be taken back.
        let words = format!("Words for {version}.");
        lab.note(&format!("{words}\n"));
        let apply = lab.ok("sync.run", json!({}))["apply"].clone();
        assert_eq!(apply["held"], json!([]), "{version}: {apply}");
        assert!(native(&lab).iter().all(|t| t.matches(&words).count() == 1));
        assert_eq!(recorded(&lab, it.agent)["version"], json!(version));
        let regions = status(&lab, it)["regions"].clone();
        for region in regions.as_array().unwrap() {
            assert_eq!(region["status"], "clean", "{version}: {region}");
        }
        let undo = json!({"record": apply["record"]});
        lab.confirmed("sync.undo_apply", undo).0.unwrap();
        assert!(!native(&lab)[it.native].contains(&words), "{version}");
        // What was taken back stays away until the next text.
        lab.ok("sync.run", json!({}));
        assert!(!native(&lab)[it.native].contains(&words), "{version}");
        let pins = lab.ok("sync.held", json!({}))["pins"].clone();
        for pin in pins.as_array().unwrap() {
            let item = json!({"item": pin["item"]});
            lab.confirmed("sync.unpin", item).0.unwrap();
        }
    }
    for version in stops {
        let before = native(&lab);
        updated(&lab, it, version);
        let words = format!("Not for {version}.");
        lab.note(&format!("{words}\n"));
        let apply = lab.ok("sync.run", json!({}))["apply"].clone();
        let said = stopped::row(&apply["stopped"], it.agent);
        assert_eq!(apply["stopped"].as_array().unwrap().len(), 1, "{version}");
        // A prerelease is not told apart from what is no version.
        let unknown = !version.starts_with(|c: char| c.is_ascii_digit()) || version.contains('-');
        let reason = if unknown {
            "version_unknown"
        } else {
            "version_unsupported"
        };
        assert_eq!(said["reason"], reason, "{version}: {said}");
        assert_eq!(native(&lab)[it.native], before[it.native], "{version}");
        let row = status(&lab, it);
        assert_eq!(
            (&row["newer"], &row["stopped"]["reason"]),
            (&Value::Null, &json!(reason))
        );
    }
}

#[test]
fn a_newer_claude_code_is_written_for() {
    let stops = ["0.9.0", "3.0.0", "2.9.0-beta.1", "latest"];
    is_written_for(&CLAUDE, "2.1.354", &["2.1.355", "2.99.0"], &stops);
}

#[test]
fn a_newer_codex_is_written_for() {
    let stops = ["0.177.3", "1.0.0", "0.179.0-alpha.2", "latest"];
    is_written_for(
        &CODEX,
        "0.177.4",
        &["0.177.5", "0.178.0", "0.999.0"],
        &stops,
    );
}

#[test]
fn a_newer_hermes_is_written_for() {
    let stops = ["0.22.4", "1.0.0", "0.24.0-rc.1", "latest"];
    is_written_for(&HERMES, "0.22.5", &["0.22.6", "0.23.0", "0.99.0"], &stops);
}
