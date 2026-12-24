//! What a takeover takes out of a file because the library has it: every copy that stands on
//! lines of its own, said in the confirmation; never a line somebody may have written.
use super::*;

const OLD: &str = "Desk rules for every sheet.\nKeep the pencils sharp.\n";
const SHORT: &str = "Be brief.\n";
const NEW: &str = "Desk rules, rewritten since.\n";
const FILE: &str = "paper/cc/CLAUDE.md";

fn desk(text: &str) -> House {
    let house = House::new();
    house.put(FILE, text);
    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    house.put("paper/hm/SOUL.md", "Soul.\n");
    house.import_all();
    house
}

#[test]
fn every_copy_goes_and_a_short_one_is_only_named() {
    let house = desk(OLD);
    for text in [SHORT, NEW] {
        house.write_note("claude-code-instructions", text);
    }
    // The first one stands behind other words: that is no copy, and hides no copy after it.
    let mine = format!("As they say: {OLD}\nMine.\n{SHORT}");
    house.put(FILE, &format!("{mine}\n{OLD}\n# Mine too\n\n{OLD}"));

    // An apply says what will become of each.
    let steps = house.ok("local.plan", json!({"target": "claude-code"}))["manual_steps"].clone();
    assert!(
        steps.to_string().contains("接管以后就只剩一份"),
        "{steps:#}"
    );

    let plan = house.ok("local.takeover_preview", json!({}));
    assert_eq!(plan["ready"], true, "{:#}", plan["blockers"]);
    let files = plan["resources"].as_array().unwrap();
    let file = house.home.join(FILE);
    let file = files.iter().find(|r| r["path"] == json!(file)).unwrap();
    assert_eq!(file["imported_duplicates_removed"], 2);
    assert_eq!(
        file["imported_duplicates"],
        json!([{"note": "claude-code-instructions", "text": OLD.trim(), "places": 2}])
    );
    let steps = plan["manual_steps"].to_string();
    assert!(
        steps.contains("「Be brief.」") && steps.contains("没有删"),
        "{steps}"
    );

    let (done, asked) = house.asked("local.takeover", json!({"plan": plan["plan"]}));
    done.unwrap();
    let (summary, details) = (asked[0].summary.join("\n"), asked[0].details.join("\n"));
    let line = format!("在 ~/{FILE} 里删掉 2 处");
    assert!(summary.contains(&line), "{summary}");
    assert!(details.contains("Keep the pencils sharp."), "{details}");

    let now = house.read(FILE);
    assert!(now.contains(&mine) && now.contains("# Mine too"), "{now}");
    assert_eq!(now.matches(OLD).count(), 1, "{now}");
    assert_eq!(now.matches(NEW.trim()).count(), 1, "{now}");
}

/// Said by an apply as well, which removes nothing: what a takeover will not remove either.
#[test]
fn an_apply_says_what_stays_twice_for_good() {
    let house = desk("Desk rules.\n");
    house.write_note("claude-code-instructions", NEW);
    // One line: too short to be told from the person's own.
    let steps = || {
        let plan = house.ok("local.plan", json!({"target": "claude-code"}));
        plan["manual_steps"].to_string()
    };
    assert!(steps().contains("接管也不会删"), "{}", steps());
    house.put(FILE, &format!("See {NEW}"));
    assert!(steps().contains("和别的字写在同一行"), "{}", steps());
}
