//! What a landing left on this machine after it left the layout, or its directory
//! (docs/m1-interfaces.md §12.21): every sync and `local.status` judge it anew. What is no
//! longer there loses its record without a question, what can go is listed until somebody
//! confirms it, and everything else says what is missing. Coming back always works.
use super::*;

/// [`furnished`], with a layout `desk` that has Claude Code alone.
fn desk() -> Lab {
    let lab = furnished();
    let only = target("claude-code", "claude-code", ".claude");
    layouts(&lab, "desk", &only);
    round(&lab);
    lab
}
/// Follow `desk` and accept everything that leaves.
fn leave(lab: &Lab) {
    switch(lab, "desk");
    round(lab);
    accept_all(lab);
}
/// Follow `default` again and write the landings that are back: like new ones they start by hand.
fn come_back(lab: &Lab) {
    switch(lab, "default");
    round(lab);
    write_back(lab);
}
fn write_back(lab: &Lab) {
    assert_eq!(held(lab), Vec::<String>::new());
    for target in ["codex", "hermes"] {
        apply(lab, target);
    }
    assert_eq!(rows(lab), Vec::<Value>::new());
}
/// `left` of `local.status`: nothing in it is also shown for a landing of the layout.
fn rows(lab: &Lab) -> Vec<Value> {
    let status = lab.ok("local.status", json!({}));
    let shown = |rows: &Value| -> BTreeSet<String> {
        let rows = rows.as_array().unwrap();
        let regions = rows.iter().flat_map(|r| r["regions"].as_array().unwrap());
        regions.map(|r| r["region"].to_string()).collect()
    };
    let both = &shown(&status["targets"]) & &shown(&status["left"]);
    assert!(both.is_empty(), "{both:?}");
    let rows = status["left"].as_array().unwrap();
    for r in rows {
        assert_eq!(r["state"] == "left", r["waiting"] == json!([]), "{r}");
    }
    rows.clone()
}
/// The only place something was left at.
fn place(lab: &Lab) -> Value {
    let rows = rows(lab);
    assert_eq!(rows.len(), 1, "{rows:#?}");
    rows[0].clone()
}
/// `path` or `path/locator` → status, of one row.
fn judged(lab: &Lab, row: &Value) -> BTreeMap<String, String> {
    let home = lab.home.canonicalize().unwrap();
    let regions = row["regions"].as_array().unwrap().iter();
    regions
        .map(|r| {
            let path = Path::new(r["region"]["path"].as_str().unwrap());
            let path = path.strip_prefix(&home).unwrap().display().to_string();
            let at = r["region"]["locator"].as_str().unwrap_or("");
            (
                format!("{path}{at}"),
                r["status"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}
fn told(lines: &Value, words: &[&str]) -> bool {
    let lines = lines.as_array().unwrap();
    let says = |l: &Value| words.iter().all(|w| l.as_str().unwrap().contains(w));
    lines.iter().any(says)
}
/// What the last sync listed: `target` → whether something there can go now.
fn listed(out: &Value) -> BTreeMap<String, bool> {
    let rows = out["apply"]["left"].as_array().unwrap().iter();
    rows.map(|r| {
        let target = r["target"].as_str().unwrap().to_owned();
        (target, r["removable"].as_bool().unwrap())
    })
    .collect()
}
fn sees(target: &str, removable: bool) -> BTreeMap<String, bool> {
    [(target.to_owned(), removable)].into()
}
const FOLD: [&str; 4] = [
    ".hermes/skills/fold",
    ".hermes/skills/fold/SKILL.md",
    ".hermes/skills/fold/scripts",
    ".hermes/skills/fold/scripts/run.sh",
];
fn all(status: &str) -> BTreeMap<String, String> {
    FOLD.map(|p| (p.to_owned(), status.to_owned())).into()
}

/// A connection the person takes out as they were told: the next sync gives up its record and
/// asks nothing, and the landing comes back whole.
#[test]
fn a_connection_taken_out_by_hand_after_the_landing_left_is_forgotten() {
    let lab = desk();
    let config = lab.home.join(".hermes/config.yaml");
    let crane = "? crane : {command: paper-crane, args: [--quiet], enabled: true}, ";
    let text = format!("mcp_servers: {{{crane}mine: {{command:   'q'}}}} # mine\n");
    fs::write(&config, &text).unwrap();
    leave(&lab);
    let region = ".hermes/config.yaml#/mcp_servers/crane";
    assert_eq!(
        regions(&lab)
            .iter()
            .filter(|r| r.starts_with(".hermes"))
            .count(),
        1
    );
    let row = place(&lab);
    assert_eq!(
        (&row["target"], &row["state"]),
        (&json!("hermes"), &json!("left"))
    );
    assert_eq!(row["removable"], false, "{row}");
    assert_eq!(
        judged(&lab, &row).into_values().collect::<Vec<_>>(),
        ["kept"]
    );
    assert!(
        told(&row["manual_steps"], &["config.yaml", "手工删掉 crane"]),
        "{row}"
    );
    assert!(
        told(&row["manual_steps"], &["hermes", "local.apply"]),
        "{row}"
    );
    assert_eq!(listed(&round(&lab)), sees("hermes", false));

    fs::write(&config, text.replace(crane, "")).unwrap();
    assert_eq!(rows(&lab), Vec::<Value>::new(), "nothing is there any more");
    let before = natives(&lab);
    assert_eq!(listed(&round(&lab)), BTreeMap::new());
    assert!(!regions(&lab).contains(region));
    assert_eq!(natives(&lab), before);

    come_back(&lab);
    let text = fs::read_to_string(&config).unwrap();
    assert!(
        text.contains("paper-crane") && text.contains("'q'"),
        "{text}"
    );
    assert!(exists(&lab, ".hermes/skills/fold/scripts/run.sh"));
    let soul = fs::read_to_string(lab.home.join(".hermes/SOUL.md")).unwrap();
    assert!(soul.contains("continuo:start"), "{soul}");
    lab.sentinel_intact();
}

/// A skill that stayed because of a file of the person: once that is moved away, every sync
/// lists the rest until somebody confirms on this machine that it goes. A rollback brings it
/// back, with the landing still gone.
#[test]
fn what_stayed_for_a_file_of_the_person_goes_once_it_is_moved_away() {
    let lab = desk();
    let root = lab.home.join(".hermes/skills/fold");
    fs::write(root.join("user.txt"), "mine\n").unwrap();
    leave(&lab);
    let foreign = [("user.txt", "foreign")];
    let fold = json!([kept_whole(&lab, "fold", "hermes", &foreign)]);
    let row = place(&lab);
    assert_eq!(row["kept_packages"], fold, "{row}");
    assert_eq!(judged(&lab, &row), all("kept"));
    assert_eq!(row["removable"], false);
    assert!(
        told(&row["manual_steps"], &["整个留下", "user.txt"]),
        "{row}"
    );
    assert!(
        told(&row["manual_steps"], &["hermes", "local.apply"]),
        "{row}"
    );
    // Asked for anyway, it says the same and writes nothing.
    let full = natives(&lab);
    let plan = lab.ok("local.plan", json!({"target": "hermes"}));
    assert_eq!(
        (&plan["files"], &plan["kept_packages"]),
        (&json!([]), &fold),
        "{plan}"
    );
    assert!(
        told(&plan["manual_steps"], &["整个留下", "user.txt"]),
        "{plan}"
    );
    let done = lab.ok("local.apply", json!({"target": "hermes"}));
    assert_eq!(
        (&done["writes"], &done["receipt"]),
        (&json!(0), &json!(null)),
        "{done}"
    );
    assert_eq!(natives(&lab), full);

    fs::rename(root.join("user.txt"), lab.home.join("user.txt")).unwrap();
    let full = natives(&lab);
    for _ in 0..2 {
        assert_eq!(listed(&round(&lab)), sees("hermes", true));
        assert_eq!(natives(&lab), full, "a sync never takes it away by itself");
    }
    let row = place(&lab);
    assert_eq!(
        (&row["removable"], &row["manual_steps"]),
        (&json!(true), &json!([])),
        "{row}"
    );
    assert_eq!(judged(&lab, &row), all("remove"));
    let plan = lab.ok("local.plan", json!({"target": "hermes"}));
    assert_eq!(changed(&lab, &plan, "remove"), set(&FOLD), "{plan}");
    let params = json!({"target": "hermes", "plan": plan["binding"]});
    let refused = lab.batch("local.apply", params.clone()).unwrap_err();
    assert_eq!(refused.code, "needs_local_confirmation");
    let (result, shown) = lab.confirmed("local.apply", params);
    let done = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert!(
        told(&json!(shown[0].summary), &["移除落点 hermes 离开以后"]),
        "{:?}",
        shown[0].summary
    );
    assert!(!exists(&lab, FOLD[0]));
    assert_eq!(rows(&lab), Vec::<Value>::new());
    assert!(regions(&lab).iter().all(|r| !r.starts_with(".hermes")));
    lab.fail("local.plan", json!({"target": "hermes"}), "not_found");
    assert_eq!(listed(&round(&lab)), BTreeMap::new());

    // Taken back, it is what it was: something a landing left.
    let params = json!({"receipt": done["receipt"]});
    let refused = lab.batch("local.rollback", params.clone()).unwrap_err();
    assert_eq!(refused.code, "needs_local_confirmation");
    let (result, shown) = lab.confirmed("local.rollback", params);
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    let effects = format!("{:?}", shown[0].effects);
    assert!(
        effects.contains("把落点 hermes 离开时留下的内容放回去"),
        "{effects}"
    );
    assert_eq!(natives(&lab), full);
    assert_eq!(judged(&lab, &place(&lab)), all("remove"));
    assert_eq!(listed(&round(&lab)), sees("hermes", true));
    apply(&lab, "hermes");
    assert!(!exists(&lab, FOLD[0]));
    come_back(&lab);
    assert!(exists(&lab, FOLD[3]));
    lab.sentinel_intact();
}

/// The person deletes the whole folder instead: the records go with the next sync, whatever
/// was in it, and the landing comes back whole.
#[test]
fn a_folder_deleted_after_the_landing_left_is_forgotten() {
    let lab = desk();
    let root = lab.home.join(".hermes/skills/fold");
    fs::write(root.join("user.txt"), "mine\n").unwrap();
    leave(&lab);
    assert_eq!(judged(&lab, &place(&lab)), all("kept"));
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(rows(&lab), Vec::<Value>::new());
    let before = natives(&lab);
    assert_eq!(listed(&round(&lab)), BTreeMap::new());
    assert!(regions(&lab).iter().all(|r| !r.starts_with(".hermes")));
    assert_eq!(natives(&lab), before);
    come_back(&lab);
    assert_eq!(fs::read_to_string(root.join("SKILL.md")).unwrap(), SKILL);
    lab.sentinel_intact();
}

/// Straight back, without a sync in between: what is gone is not taken for a hand edit.
#[test]
fn a_landing_comes_back_to_what_it_left_without_a_sync_in_between() {
    let lab = desk();
    let root = lab.home.join(".hermes/skills/fold");
    fs::write(root.join("user.txt"), "mine\n").unwrap();
    leave(&lab);
    // Half of it is gone, the rest is as it was.
    fs::remove_dir_all(root.join("scripts")).unwrap();
    switch(&lab, "default");
    write_back(&lab);
    assert_eq!(
        fs::read_to_string(root.join("scripts/run.sh")).unwrap(),
        RUN
    );
    assert_eq!(fs::read_to_string(root.join("user.txt")).unwrap(), "mine\n");
    assert_eq!(
        with_status(&lab, "hermes", "clean").len(),
        status(&lab, "hermes").len()
    );
    lab.sentinel_intact();
}

/// A file the person changed is theirs to decide on, after the landing left and also once it
/// came back: `local.reclaim` takes it away or lets it go, and says so where it is refused.
#[test]
fn an_edit_of_what_a_landing_left_is_settled_with_a_reclaim() {
    let lab = desk();
    let root = lab.home.join(".hermes/skills/fold");
    let doc = root.join("SKILL.md");
    let at = json!({"target": "hermes", "path": "~/.hermes/skills/fold/SKILL.md"});
    let with = |action: &str| {
        let mut params = at.clone();
        params["action"] = json!(action);
        params
    };
    fs::write(root.join("user.txt"), "mine\n").unwrap();
    leave(&lab);
    fs::write(&doc, format!("{SKILL}My line.\n")).unwrap();
    fs::remove_file(root.join("user.txt")).unwrap();
    let row = place(&lab);
    let now = judged(&lab, &row);
    assert_eq!(
        (now[FOLD[1]].as_str(), now[FOLD[3]].as_str()),
        ("edited", "kept"),
        "{row}"
    );
    assert!(
        told(&row["manual_steps"], &["SKILL.md", "local.reclaim"]),
        "{row}"
    );
    let actions = |row: &Value| {
        let rows = row["regions"].as_array().unwrap();
        let edited = rows.iter().find(|r| r["status"] == "edited").unwrap();
        edited["actions"].clone()
    };
    assert_eq!(actions(&row), json!(["restore", "unmanage"]));

    // Back in the layout, the edit is still in the way, and the answer says how to settle it.
    switch(&lab, "default");
    round(&lab);
    assert_eq!(actions(&place(&lab)), json!(["restore", "unmanage"]));
    let (result, _) = lab.confirmed("local.apply", json!({"target": "hermes"}));
    let refused = result.unwrap_err();
    assert_eq!(refused.code, "external_change", "{refused}");
    let next = refused.details.unwrap()["next"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(next.contains("local.reclaim"), "{next}");
    let shown = lab.ok("local.reclaim_preview", with("restore"));
    assert_eq!(shown["native"][0]["change"], "remove", "{shown}");
    lab.fail("local.reclaim", with("restore"), "needs_local_confirmation");
    does(&lab, "local.reclaim", with("restore"));
    assert!(!doc.exists());
    write_back(&lab);
    assert_eq!(fs::read_to_string(&doc).unwrap(), SKILL);

    // The other choice: the file is the person's own from then on.
    fs::write(root.join("user.txt"), "mine\n").unwrap();
    leave(&lab);
    fs::write(&doc, "mine now\n").unwrap();
    does(&lab, "local.reclaim", with("unmanage"));
    fs::rename(&doc, lab.home.join("mine.md")).unwrap();
    fs::remove_file(root.join("user.txt")).unwrap();
    assert_eq!(listed(&round(&lab)), sees("hermes", true));
    apply(&lab, "hermes");
    assert!(!root.exists());
    assert_eq!(rows(&lab), Vec::<Value>::new());
    lab.sentinel_intact();
}

/// A file changed before the landing left: the decision is refused and names the way, and that
/// way works although the layout no longer has the landing.
#[test]
fn an_edit_of_a_landing_that_is_leaving_can_be_undone() {
    let lab = desk();
    let doc = lab.home.join(".hermes/skills/fold/SKILL.md");
    fs::write(&doc, format!("{SKILL}My line.\n")).unwrap();
    switch(&lab, "desk");
    round(&lab);
    let codex = held(&lab).into_iter().find(|i| i.starts_with("codex:"));
    accept(&lab, &codex.unwrap());
    let params = json!({"item": "hermes:skill:fold", "decision": "accept"});
    let (result, _) = lab.confirmed("sync.decide", params);
    let refused = result.unwrap_err();
    assert_eq!(refused.code, "external_change", "{refused}");
    let next = refused.details.unwrap()["next"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(next.contains("local.reclaim"), "{next}");

    let row = place(&lab);
    assert_eq!(
        (&row["target"], &row["state"]),
        (&json!("hermes"), &json!("waiting"))
    );
    let waits: BTreeSet<String> = serde_json::from_value(row["waiting"].clone()).unwrap();
    assert_eq!(waits, entries("hermes"));
    assert_eq!(judged(&lab, &row)[FOLD[1]], "edited", "{row}");
    assert!(
        told(
            &row["manual_steps"],
            &["SKILL.md", "restore", "sync.decide"]
        ),
        "{row}"
    );
    lab.fail("local.apply", json!({"target": "hermes"}), "blocked");
    let mut params =
        json!({"target": "hermes", "path": "~/.hermes/skills/fold/SKILL.md", "action": "unmanage"});
    let (result, shown) = lab.confirmed("local.reclaim", params.clone());
    assert_eq!(result.unwrap_err().code, "blocked");
    assert!(shown.is_empty(), "nobody is asked");
    params["action"] = json!("restore");
    does(&lab, "local.reclaim", params);
    assert_eq!(fs::read_to_string(&doc).unwrap(), SKILL);
    accept_all(&lab);
    assert!(!exists(&lab, FOLD[0]));
    assert_eq!(rows(&lab), Vec::<Value>::new());
    lab.sentinel_intact();
}

/// Only what can be read says something is gone. A folder nobody may list, an agent nobody can
/// tell the version of or that is not there: every record stays and nothing is taken away.
#[test]
fn what_cannot_be_judged_stays_on_record() {
    let lab = desk();
    let skills = lab.home.join(".hermes/skills");
    let root = skills.join("fold");
    fs::write(root.join("user.txt"), "mine\n").unwrap();
    leave(&lab);
    fs::remove_file(root.join("user.txt")).unwrap();
    let recorded = regions(&lab);
    let open = |mode| fs::set_permissions(&skills, fs::Permissions::from_mode(mode)).unwrap();
    let stays = |why: &str| {
        assert_eq!(listed(&round(&lab)), sees("hermes", false), "{why}");
        let row = place(&lab);
        assert_eq!(judged(&lab, &row), all("blocked"), "{why}: {row}");
        let regions = row["regions"].as_array().unwrap();
        assert!(
            regions.iter().all(|r| r["actions"] == json!([])),
            "{why}: {row}"
        );
        assert_ne!(row["manual_steps"], json!([]), "{why}: {row}");
        assert_eq!(self::regions(&lab), recorded, "{why}");
        row
    };
    // The superuser reads everything.
    open(0o000);
    if fs::read_dir(&skills).is_err() {
        stays("unreadable");
        let done = lab.ok("local.apply", json!({"target": "hermes"}));
        assert_eq!(done["writes"], 0, "{done}");
    }
    open(0o700);

    let version = lab.home.join(".hermes/hermes-agent/VERSION");
    let known = fs::read(&version).unwrap();
    fs::remove_file(&version).unwrap();
    let row = stays("no version");
    assert_eq!(row["error"]["code"], "blocked");
    in_plain_words(&row);
    lab.fail("local.plan", json!({"target": "hermes"}), "blocked");
    lab.fail("local.apply", json!({"target": "hermes"}), "blocked");
    // Also when the folder is not there: with another version it might be somewhere else.
    let away = lab.home.join("away");
    fs::rename(&root, &away).unwrap();
    assert_eq!(listed(&round(&lab)), sees("hermes", false));
    assert_eq!(self::regions(&lab), recorded);
    fs::rename(&away, &root).unwrap();
    fs::write(&version, &known).unwrap();
    assert_eq!(listed(&round(&lab)), sees("hermes", true));

    lab.sentinel_intact();
}

/// Where a region of `row` is `blocked`, all that can be done about it is to let go of it.
fn only_lets_go(row: &Value) {
    let regions = row["regions"].as_array().unwrap();
    assert!(!regions.is_empty(), "{row}");
    for r in regions {
        assert_eq!(
            (&r["status"], &r["actions"]),
            (&json!("blocked"), &json!(["unmanage"])),
            "{row}"
        );
    }
}
/// What `local.status` says about a place is for the person who reads it.
fn in_plain_words(row: &Value) {
    let steps = row["manual_steps"].as_array().unwrap().iter();
    let error = row["error"]["message"].as_str();
    for line in steps.map(|l| l.as_str().unwrap()).chain(error) {
        let chinese = |c: char| ('\u{4e00}'..='\u{9fff}').contains(&c);
        assert!(line.chars().filter(|c| chinese(*c)).count() > 10, "{line}");
    }
}
/// The next text for Claude Code arrives.
fn others_go_on(lab: &Lab, line: &str) {
    let text = format!("# Paper rules\n\n{line}\n");
    lab.reviewed_edit("notes/claude-code-instructions.md", text.as_bytes());
    round(lab);
    for item in held(lab) {
        if item.starts_with("claude-code:") {
            accept(lab, &item);
        }
    }
    let got = fs::read_to_string(lab.home.join(".claude/CLAUDE.md")).unwrap();
    assert!(got.contains(line), "{got}");
}

/// The person puts a link to their own folder where the skill, or all skills, were. Nothing is
/// looked for behind it, every record stays, and everybody else goes on as before.
#[test]
fn a_link_where_a_landing_left_something_stops_nobody() {
    let lab = desk();
    let skills = lab.home.join(".hermes/skills");
    let root = skills.join("fold");
    fs::write(root.join("user.txt"), "mine\n").unwrap();
    leave(&lab);
    let recorded = regions(&lab);
    let own = lab.home.join("own");
    fs::create_dir_all(&own).unwrap();
    fs::write(own.join("SKILL.md"), "mine\n").unwrap();
    let away = lab.home.join("away");
    // Behind the link something is missing, nothing is, and everything is there.
    for (i, (at, to)) in [
        (&root, &own),
        (&skills, &own),
        (&root, &lab.home.join("nowhere")),
        (&root, &away),
    ]
    .into_iter()
    .enumerate()
    {
        fs::rename(at, &away).unwrap();
        std::os::unix::fs::symlink(to, at).unwrap();
        assert_eq!(listed(&round(&lab)), sees("hermes", false), "{i}");
        others_go_on(&lab, &format!("Write test {i} last."));
        assert_eq!(regions(&lab), recorded, "{i}");
        let row = place(&lab);
        assert_eq!(judged(&lab, &row), all("blocked"), "{i}: {row}");
        only_lets_go(&row);
        in_plain_words(&row);
        assert_eq!(row["error"], json!(null), "{row}");
        let link = lab.home.canonicalize().unwrap();
        let link = link.join(at.strip_prefix(&lab.home).unwrap());
        let link = link.to_str().unwrap();
        assert!(
            told(&row["manual_steps"], &[link, "链接", "移走", "unmanage"]),
            "{row}"
        );
        // Asked for anyway, nothing happens to it. Another layout is a layout like any other.
        let before = natives(&lab);
        let done = lab.ok("local.apply", json!({"target": "hermes"}));
        assert_eq!(done["writes"], 0, "{done}");
        switch(&lab, "default");
        switch(&lab, "desk");
        assert_eq!(natives(&lab), before);
        fs::remove_file(at).unwrap();
        fs::rename(&away, at).unwrap();
        assert_eq!(judged(&lab, &place(&lab)), all("kept"), "{i}");
    }
    come_back(&lab);
    assert!(exists(&lab, FOLD[3]));
    lab.sentinel_intact();
}

/// Such a place can also be given up: only the records go, and the landing leaves the link
/// alone when it comes back.
#[test]
fn a_link_where_a_landing_left_something_can_be_given_up() {
    let lab = desk();
    let skills = lab.home.join(".hermes/skills");
    let root = skills.join("fold");
    for at in [&root, &skills] {
        fs::write(root.join("user.txt"), "mine\n").unwrap();
        leave(&lab);
        let own = lab.home.join("own");
        fs::rename(at, &own).unwrap();
        std::os::unix::fs::symlink(&own, at).unwrap();
        round(&lab);
        let before = natives(&lab);
        let named = format!("~/{}", at.strip_prefix(&lab.home).unwrap().display());
        let params = json!({"target": "hermes", "path": named, "action": "unmanage"});
        let shown = lab.ok("local.reclaim_preview", params.clone());
        assert_eq!(shown["native"], json!([]), "{shown}");
        lab.fail("local.reclaim", params.clone(), "needs_local_confirmation");
        let (result, asked) = lab.confirmed("local.reclaim", params);
        let done = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
        assert!(told(
            &json!([done["next"]]),
            &["local.rollback", "不写 target"]
        ));
        assert!(
            told(&json!(asked[0].summary), &["不再管", "hermes"]),
            "{asked:?}"
        );
        assert!(
            told(&json!(asked[0].summary), &["fold/scripts/run.sh"]),
            "{asked:?}"
        );
        assert_eq!(rows(&lab), Vec::<Value>::new());
        assert_eq!(listed(&round(&lab)), BTreeMap::new());
        assert_eq!(natives(&lab), before);

        let undo = || {
            fs::remove_file(at).unwrap();
            fs::rename(&own, at).unwrap();
        };
        // A landing of the layout needs a folder of its own for its skills.
        if at == &skills {
            undo();
        }
        come_back(&lab);
        let fold = |p: &String| p.contains("/fold");
        assert!(!status(&lab, "hermes").keys().any(fold));
        assert_eq!(fs::read_to_string(root.join("user.txt")).unwrap(), "mine\n");

        // The person takes the link away and that decision back.
        if at == &root {
            assert!(fs::symlink_metadata(at).unwrap().is_symlink());
            undo();
        }
        does(&lab, "local.rollback", json!({"receipt": done["receipt"]}));
        fs::remove_file(root.join("user.txt")).unwrap();
        round(&lab);
        accept_all(&lab);
        assert!(status(&lab, "hermes").keys().any(fold));
    }
    lab.sentinel_intact();
}

/// A folder that is away with everything in it, or a file without a word in it, is no removal:
/// the record waits for it to be there again, and the person can say that it never will.
#[test]
fn what_is_out_of_sight_keeps_its_record() {
    let lab = desk();
    let home = lab.home.join(".hermes");
    let config = home.join("config.yaml");
    let crane = "? crane : {command: paper-crane, args: [--quiet], enabled: true}, ";
    let text = format!("mcp_servers: {{{crane}mine: {{command:   'q'}}}} # mine\n");
    fs::write(&config, &text).unwrap();
    fs::write(home.join("skills/fold/user.txt"), "mine\n").unwrap();
    leave(&lab);
    let recorded = regions(&lab);
    let before = judged(&lab, &place(&lab));
    let away = lab.home.join("away");
    let unseen = |what: &str, words: &[&str], hidden: usize| {
        assert_eq!(listed(&round(&lab)), sees("hermes", false), "{what}");
        assert_eq!(regions(&lab), recorded, "{what}");
        let row = place(&lab);
        let blocked = judged(&lab, &row).into_values().filter(|s| s == "blocked");
        assert_eq!(blocked.count(), hidden, "{what}: {row}");
        in_plain_words(&row);
        assert_eq!(row["error"], json!(null), "{row}");
        assert!(told(&row["manual_steps"], words), "{what}: {row}");
    };
    for folder in [&home, &home.join("skills")] {
        fs::rename(folder, &away).unwrap();
        let hidden = if folder == &home { 5 } else { 4 };
        let name = folder.file_name().unwrap().to_str().unwrap();
        unseen(name, &[name, "看不到", "unmanage"], hidden);
        fs::rename(&away, folder).unwrap();
        assert_eq!(judged(&lab, &place(&lab)), before, "{name}");
    }
    for nothing in ["mcp_servers:\n", ""] {
        fs::write(&config, nothing).unwrap();
        unseen(nothing, &["config.yaml", "空的", "unmanage"], 1);
    }
    // Back in the layout, nothing is in its way there.
    come_back(&lab);
    let now = fs::read_to_string(&config).unwrap();
    assert!(now.contains("paper-crane"), "{now}");

    fs::write(&config, &text).unwrap();
    leave(&lab);
    fs::write(&config, "mcp_servers:\n").unwrap();
    let at = json!({"target": "hermes", "path": "~/.hermes/config.yaml", "action": "unmanage"});
    does(&lab, "local.reclaim", at);
    assert!(!regions(&lab).contains(".hermes/config.yaml#/mcp_servers/crane"));
    // The whole agent is gone for good.
    fs::rename(&home, &away).unwrap();
    only_lets_go(&place(&lab));
    let at = json!({"target": "hermes", "path": "~/.hermes", "action": "unmanage"});
    does(&lab, "local.reclaim", at);
    assert_eq!(rows(&lab), Vec::<Value>::new());
    assert_eq!(listed(&round(&lab)), BTreeMap::new());
    lab.sentinel_intact();
}

/// A record given up because the thing was gone is taken back when it is there again, byte for
/// byte. Anything else is the person's to decide on, as before.
#[test]
fn what_is_there_again_as_it_was_is_recognized() {
    let lab = desk();
    let home = lab.home.join(".hermes");
    let (root, config) = (home.join("skills/fold"), home.join("config.yaml"));
    let crane = "? crane : {command: paper-crane, args: [--quiet], enabled: true}, ";
    let text = format!("mcp_servers: {{{crane}mine: {{command:   'q'}}}} # mine\n");
    fs::write(&config, &text).unwrap();
    let away = lab.home.join("away");
    // Taken away, given up, and put back.
    let forget = || {
        fs::write(root.join("user.txt"), "mine\n").unwrap();
        leave(&lab);
        fs::rename(&root, &away).unwrap();
        fs::write(&config, text.replace(crane, "")).unwrap();
        assert_eq!(listed(&round(&lab)), BTreeMap::new());
        assert!(regions(&lab).iter().all(|r| !r.starts_with(".hermes")));
        fs::rename(&away, &root).unwrap();
        fs::write(&config, &text).unwrap();
    };
    forget();
    let before = natives(&lab);
    come_back(&lab);
    // What had been removed is there again; what had stayed is as it was.
    let stayed = |all: Files| -> Files {
        all.into_iter()
            .filter(|(p, _)| p.starts_with(&root) || p == &config)
            .collect()
    };
    assert!(home.join("SOUL.md").exists());
    assert_eq!(
        stayed(natives(&lab)),
        stayed(before),
        "none of it is written"
    );
    assert_eq!(
        with_status(&lab, "hermes", "clean").len(),
        status(&lab, "hermes").len()
    );

    forget();
    let mine = format!("{SKILL}My line.\n");
    fs::write(root.join("SKILL.md"), &mine).unwrap();
    switch(&lab, "default");
    round(&lab);
    let kept = natives(&lab);
    let e = lab.fail(
        "local.apply",
        json!({"target": "hermes"}),
        "needs_local_confirmation",
    );
    let details = e.details.unwrap();
    let effects = details["effects"].as_array().unwrap();
    let at = |kind: &str, end: &str| {
        let mut said = effects.iter();
        said.any(|e| e["kind"] == kind && e["path"].as_str().is_some_and(|p| p.ends_with(end)))
    };
    assert!(at("takeover", "skills/fold"), "{details:#}");
    // Their own file in it goes too, and nobody says that Continuo wrote it.
    assert!(at("deletion", "skills/fold/user.txt"), "{details:#}");
    assert!(!details.to_string().contains("Continuo 写在这里的"));
    assert_eq!(natives(&lab), kept);
    assert_eq!(fs::read_to_string(root.join("SKILL.md")).unwrap(), mine);
    fs::write(root.join("SKILL.md"), SKILL).unwrap();
    write_back(&lab);
    lab.sentinel_intact();
}

/// A file or folder of a landing that leaves cannot be read: the layout changes all the same,
/// and the others go on.
#[test]
fn a_layout_switch_does_not_wait_for_what_cannot_be_read() {
    let lab = desk();
    let config = lab.home.join(".hermes/config.yaml");
    fs::write(&config, "mcp_servers: {crane: {comm").unwrap();
    let (gone, preview) = switch(&lab, "desk");
    assert!(gone.contains(".hermes/skills/fold#"), "{gone:?}");
    let retire = preview["retire"].as_array().unwrap();
    let fate = |r: &&Value| r["path"].as_str().unwrap().ends_with("config.yaml");
    let of_config = retire.iter().find(fate).unwrap();
    assert_eq!(of_config["fate"], "keep", "{preview}");
    others_go_on(&lab, "Write the test last.");
    lab.sentinel_intact();
}

/// The library moves on to a newer commit while nobody may read what a landing left: it does so
/// for everybody else.
#[test]
fn the_library_moves_on_past_a_folder_nobody_may_read() {
    let lab = desk();
    let skills = lab.home.join(".hermes/skills");
    fs::write(skills.join("fold/user.txt"), "mine\n").unwrap();
    leave(&lab);
    let recorded = regions(&lab);
    let library = lab.library();
    let head = || git(&library, &["rev-parse", "HEAD"]);
    let old = head();
    let new = lab.reviewed_edit("notes/desk.md", b"# Desk\n\nWipe the desk.\n");
    // As it is after a fetch: reviewed, and not checked out yet.
    git(&library, &["checkout", "--quiet", "--detach", &old]);
    let staging = lab.config().join("staging");
    git(&staging, &["update-ref", "refs/continuo/reviewed", &new]);
    let open = |mode| fs::set_permissions(&skills, fs::Permissions::from_mode(mode)).unwrap();
    open(0o000);
    // The superuser reads everything.
    if fs::read_dir(&skills).is_err() {
        round(&lab);
        assert_eq!(head(), new);
        accept_all(&lab);
        let desk = lab.home.join(".claude/skills/desk/SKILL.md");
        assert!(fs::read_to_string(desk).unwrap().contains("Wipe the desk."));
        assert_eq!(regions(&lab), recorded);
    }
    open(0o700);
    lab.sentinel_intact();
}

/// What goes out of a file that others are in too is named before anybody confirms it.
#[test]
fn a_connection_that_goes_is_named_in_the_confirmation() {
    let lab = desk();
    let config = lab.home.join(".hermes/config.yaml");
    let crane = "? crane : {command: paper-crane, args: [--quiet], enabled: true}, ";
    fs::write(
        &config,
        format!("mcp_servers: {{{crane}mine: {{command: q}}}}\n"),
    )
    .unwrap();
    leave(&lab);
    let plain = "mcp_servers:\n  crane:\n    command: paper-crane\n    args: [--quiet]\n    enabled: true\n  mine: {command: q}\n";
    fs::write(&config, plain).unwrap();
    let (result, asked) = lab.confirmed("local.apply", json!({"target": "hermes"}));
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    let named = ["config.yaml", "移除连接「crane」"];
    assert!(told(&json!(asked[0].summary), &named), "{asked:?}");
    let now = fs::read_to_string(&config).unwrap();
    assert_eq!(now, "mcp_servers:\n  mine: {command: q}\n");

    // The same for a landing that stays.
    uses(&lab, "skills = [\"fold\"]\n");
    let (result, asked) = lab.confirmed("local.apply", json!({"target": "claude-code"}));
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    let named = [".claude.json", "移除连接「crane」"];
    assert!(told(&json!(asked[0].summary), &named), "{asked:?}");
    lab.sentinel_intact();
}

/// A landing that moved: what stayed at its old directory is listed apart, is no hand edit of
/// the new one, and goes with the next `local.apply` of the landing.
#[test]
fn what_a_moved_landing_left_does_not_stop_it() {
    let lab = furnished();
    fs::create_dir_all(lab.home.join(".hermes-two/hermes-agent")).unwrap();
    let version = [".hermes", ".hermes-two"].map(|d| lab.home.join(d).join("hermes-agent/VERSION"));
    fs::copy(&version[0], &version[1]).unwrap();
    layouts(
        &lab,
        "moved",
        &(target("claude-code", "claude-code", ".claude")
            + &target("codex", "codex", ".codex")
            + &target("hermes", "hermes", ".hermes-two")
            + "install = \"copy\"\n"),
    );
    round(&lab);
    let root = lab.home.join(".hermes/skills/fold");
    fs::write(root.join("user.txt"), "mine\n").unwrap();
    switch(&lab, "moved");
    round(&lab);
    accept_all(&lab);
    assert!(exists(&lab, ".hermes-two/skills/fold/scripts/run.sh"));
    let row = place(&lab);
    let home = lab.home.canonicalize().unwrap().join(".hermes");
    assert_eq!(
        (&row["target"], &row["home"]),
        (&json!("hermes"), &json!(home))
    );
    assert_eq!(judged(&lab, &row), all("kept"));
    assert!(status(&lab, "hermes")
        .keys()
        .all(|p| p.starts_with(".hermes-two/")));

    // The next change of the skill arrives at the new directory as if nothing was left.
    let doc = lab.home.join(".hermes-two/skills/fold/SKILL.md");
    let newer = SKILL.replace("Fold once", "Fold twice");
    lab.reviewed_edit("skills/fold/SKILL.md", newer.as_bytes());
    round(&lab);
    accept_all(&lab);
    assert_eq!(fs::read_to_string(&doc).unwrap(), newer);
    assert_eq!(fs::read_to_string(root.join("SKILL.md")).unwrap(), SKILL);

    fs::remove_file(root.join("user.txt")).unwrap();
    assert_eq!(listed(&round(&lab)), sees("hermes", true));
    let plan = lab.ok("local.plan", json!({"target": "hermes"}));
    assert_eq!(changed(&lab, &plan, "remove"), set(&FOLD), "{plan}");
    apply(&lab, "hermes");
    assert!(!root.exists());
    assert_eq!(rows(&lab), Vec::<Value>::new());
    assert_eq!(fs::read_to_string(&doc).unwrap(), newer);
    lab.sentinel_intact();
}

/// A skill two landings read stays the other one's when the first leaves, and only the last one
/// can leave something of it behind.
#[test]
fn only_the_last_landing_that_had_a_skill_leaves_it_behind() {
    let lab = Lab::new();
    three_agents(&lab);
    fs::create_dir_all(lab.home.join(".codex-two")).unwrap();
    lab.reviewed_files(&[
        ("skills/fold/SKILL.md", SKILL.as_bytes(), false),
        ("skills/fold/scripts/run.sh", RUN.as_bytes(), true),
    ]);
    uses(&lab, "skills = [\"fold\"]\n");
    let claude = target("claude-code", "claude-code", ".claude");
    let copy = "install = \"copy\"\n";
    let one = target("codex", "codex", ".codex") + copy;
    let two = target("two", "codex", ".codex-two") + copy;
    layouts(&lab, "both", &(claude.clone() + &one + &two));
    layouts(&lab, "desk", &claude);
    round(&lab);
    switch(&lab, "both");
    round(&lab);
    for target in ["codex", "two"] {
        apply(&lab, target);
    }
    let root = lab.home.join(".agents/skills/fold");
    let doc = root.join("SKILL.md");
    assert!(doc.exists());
    fs::write(root.join("user.txt"), "mine\n").unwrap();
    switch(&lab, "desk");
    round(&lab);
    let first = held(&lab).into_iter().find(|i| i.starts_with("codex:"));
    accept(&lab, &first.unwrap());
    let ids = |rows: Vec<Value>| -> Vec<(String, String)> {
        let of = |r: &Value, name: &str| r[name].as_str().unwrap().to_owned();
        rows.iter()
            .map(|r| (of(r, "target"), of(r, "state")))
            .collect()
    };
    let is = |target: &str, state: &str| vec![(target.to_owned(), state.to_owned())];
    assert_eq!(ids(rows(&lab)), is("two", "waiting"));
    accept_all(&lab);
    assert_eq!(ids(rows(&lab)), is("two", "left"));

    fs::write(&doc, "mine now\n").unwrap();
    fs::remove_file(root.join("user.txt")).unwrap();
    let path = "~/.agents/skills/fold/SKILL.md";
    does(
        &lab,
        "local.reclaim",
        json!({"target": "two", "path": path, "action": "restore"}),
    );
    assert_eq!(listed(&round(&lab)), sees("two", true));
    apply(&lab, "two");
    assert!(!root.exists());
    assert_eq!(rows(&lab), Vec::<Value>::new());
    lab.sentinel_intact();
}
