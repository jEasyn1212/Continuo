//! Places nothing can be written to as they are (docs/m1-interfaces.md §12.40): only that place
//! stops, the message says whose file it is and what to do, and every way out it names works.
use super::{
    back::{all_of, mode, SOUL},
    *,
};
use std::os::unix::fs::symlink;

const FIRST: &str = "hermes:always:first";
const DOTS: &str = "dots/SOUL.md";
const TWICE: &str = r#"{"mcpServers":{"press":{"command":"a"},"press":{"command":"b"}}}"#;

impl House {
    /// `item` waits and cannot be accepted: what is said, for the file or folder `at`. Nobody
    /// else stops, and the doors that write the landing name the same place.
    fn is_stuck(&self, item: &str, at: &str) -> String {
        self.goes_on("Everything else goes on.");
        let held = self.list("held");
        let [row] = &held[..] else {
            panic!("{held:#?}");
        };
        assert_eq!(
            (&row["item"], &own(row)["stuck"]),
            (&json!(item), &json!(true))
        );
        let (target, _) = item.split_once(':').unwrap();
        let places = self.own_places(target);
        assert_eq!(
            (&places[0]["state"], &places[0]["stuck"]),
            (&json!("waiting"), &json!(true))
        );
        let why = places[0]["why"].as_str().unwrap().to_owned();
        let short = format!("~/{at}");
        let at = self.home.join(at);
        assert!(why.contains(at.to_str().unwrap()), "{why}");
        assert!(row["effects"].to_string().contains(&why), "{row:#}");
        let asks = [
            ("sync.decide", json!({"item": item, "decision": "accept"})),
            ("local.apply", json!({"target": target})),
        ];
        let said = |text: &str| text.replace(at.to_str().unwrap(), &short);
        for (method, ask) in asks {
            let e = self.call(method, ask).unwrap_err();
            assert_eq!(e.code, "blocked", "{method}");
            assert_eq!(said(&e.message), said(&why), "{method}");
            let path = e.details.unwrap()["path"].as_str().map(said);
            assert_eq!(path.as_deref(), Some(short.as_str()), "{method}");
        }
        why
    }

    fn soul_is_a_link(there: bool) -> Self {
        let house = Self::without_soul();
        fs::create_dir_all(house.home.join("dots")).unwrap();
        if there {
            house.put(DOTS, "My own soul.\n");
        }
        symlink(house.home.join(DOTS), house.home.join(SOUL)).unwrap();
        house.gets_first();
        let why = house.is_stuck(FIRST, SOUL);
        let to = house.home.join(DOTS);
        for word in ["Hermes 的 ", " 是一个链接，指到 ", to.to_str().unwrap()] {
            assert!(why.contains(word), "{word}: {why}");
        }
        assert_eq!(why.contains("那里没有这个文件"), !there, "{why}");
        house
    }

    fn soul_leads_away(&self) -> bool {
        fs::read_link(self.home.join(SOUL)).is_ok_and(|to| to == self.home.join(DOTS))
    }
}

/// The first way out: a file instead of the link. What was written there is kept.
#[test]
fn a_linked_file_becomes_a_file_and_goes_on() {
    for there in [true, false] {
        let house = House::soul_is_a_link(there);
        fs::remove_file(house.home.join(SOUL)).unwrap();
        if there {
            fs::copy(house.home.join(DOTS), house.home.join(SOUL)).unwrap();
        }
        house.goes_on("After the link went.");
        house.quiet();
        assert_eq!(house.times(SOUL, "First."), 1);
        assert_eq!(house.times(SOUL, "My own soul."), usize::from(there));
        assert_eq!(house.own_places("hermes"), Vec::<Value>::new());
        assert_eq!(house.home.join(DOTS).exists(), there);
    }
}

/// The second: another takeover puts a file there, and giving it back brings the link back.
#[test]
fn a_linked_file_is_taken_over_and_given_back() {
    for there in [true, false] {
        let house = House::soul_is_a_link(there);
        let batch = house.take_over();
        assert!(!house.home.join(SOUL).is_symlink());
        assert_eq!(house.times(SOUL, "First."), 1);
        if there {
            assert_eq!(house.read(DOTS), "My own soul.\n");
        }
        house.goes_on("After the takeover.");
        house.quiet();
        house.give_back(&batch);
        assert!(house.soul_leads_away());
        house.goes_on("After it was given back.");
        assert!(house.soul_leads_away());
    }
}

/// The third: the link stays, and nobody asks again. The person can still change their mind.
#[test]
fn a_linked_file_stays_a_link() {
    let house = House::soul_is_a_link(true);
    house.chooses(FIRST, "revoke");
    house.goes_on("After the no.");
    house.quiet();
    assert!(house.soul_leads_away());
    assert_eq!(house.read(DOTS), "My own soul.\n");
    let place = house.own_places("hermes").remove(0);
    assert_eq!(place["state"], "declined");
    let next = place["next"].as_str().unwrap();
    let at = |word: &str| next.find(word).unwrap_or_else(|| panic!("{next}"));
    assert!(at("sync.unpin") < at("sync.run") && at("sync.run") < at("sync.decide"));

    fs::remove_file(house.home.join(SOUL)).unwrap();
    house.put(SOUL, "My own soul.\n");
    house.ok("sync.unpin", json!({"item": FIRST}));
    house.goes_on("Wanted after all.");
    house.quiet();
    assert_eq!(house.times(SOUL, "First."), 1);
}

/// A landing nobody applied yet names the file as well.
#[test]
fn an_apply_names_a_linked_file() {
    let house = furnished();
    house.put(DOTS, "My own soul.\n");
    fs::remove_file(house.home.join(SOUL)).unwrap();
    symlink(house.home.join(DOTS), house.home.join(SOUL)).unwrap();
    let e = house.call("local.apply", json!({"target": "hermes"}));
    let e = e.unwrap_err();
    assert_eq!(e.code, "blocked");
    assert!(e.message.contains("是一个链接"), "{e}");
    let soul = house.home.join(SOUL);
    assert_eq!(e.details.unwrap()["path"], json!(soul));
    assert!(house.soul_leads_away());
}

/// The person does what `why` says, and it goes on.
fn mended(make: fn(&Path), says: &str, mend: fn(&Path)) {
    let house = House::without_soul();
    let soul = house.home.join(SOUL);
    make(&soul);
    house.gets_first();
    let why = house.is_stuck(FIRST, SOUL);
    assert!(why.contains(says), "{says}: {why}");
    mend(&soul);
    house.goes_on("After it was mended.");
    house.quiet();
    assert_eq!(house.times(SOUL, "First."), 1);
}

#[test]
fn a_file_that_cannot_be_changed_in_part_says_what_is_wrong() {
    mended(
        |at| fs::create_dir_all(at).unwrap(),
        "是一个目录",
        |at| fs::remove_dir(at).unwrap(),
    );
    mended(
        |at| fs::write(at, b"\xff\xfeMine.\n").unwrap(),
        "不是 UTF-8 文本",
        |at| fs::write(at, "Mine.\n").unwrap(),
    );
    mended(
        |at| {
            fs::write(at, "Mine.\n").unwrap();
            mode(at, 0o000);
        },
        "读不了",
        |at| mode(at, 0o600),
    );
    mended(
        |at| fs::write(at, "Mine.\n<!-- continuo:start -->\n").unwrap(),
        "标记不成对或者重复",
        |at| fs::write(at, "Mine.\n").unwrap(),
    );
}

#[test]
fn a_configuration_that_cannot_be_read_is_named() {
    let file = "paper/cc/.claude.json";
    let good = r#"{"other":1}"#;
    for (text, says) in [
        (r#"{"mcpServers":{"press":"#, "格式坏了、同一个名字写了两遍"),
        (TWICE, "格式坏了、同一个名字写了两遍"),
        ("", "是一个链接"),
    ] {
        let house = furnished();
        house.take_over();
        let _ = fs::remove_file(house.home.join(file));
        if text.is_empty() {
            house.put("dots/claude.json", good);
            symlink(house.home.join("dots/claude.json"), house.home.join(file)).unwrap();
        } else {
            house.put(file, text);
        }
        house.gets_press("claude-code");
        let why = house.is_stuck("claude-code:mcp:press", file);
        assert!(why.contains(says), "{says}: {why}");
        fs::remove_file(house.home.join(file)).unwrap();
        house.put(file, good);
        house.goes_on("After it was mended.");
        house.chooses("claude-code:mcp:press", "accept");
        house.quiet();
        assert_eq!(house.times(file, "theirs"), 1);
        assert_eq!(house.times(file, "other"), 1);
    }
}

/// An agent newer than what was tried is written for, and its files are read as before: one that
/// cannot be read stops, and is written once it can.
#[test]
fn a_newer_agent_still_needs_a_configuration_that_can_be_read() {
    const MODULES: &str = ".local/lib/node_modules";
    for (target, says, version, file, broken, good) in [
        (
            "claude-code",
            format!("{MODULES}/@anthropic-ai/claude-code/package.json"),
            r#"{"name":"@anthropic-ai/claude-code","version":"2.99.0"}"#,
            "paper/cc/.claude.json",
            r#"{"mcpServers":{"press":"#,
            r#"{"other":1}"#,
        ),
        (
            "codex",
            format!("{MODULES}/@openai/codex/package.json"),
            r#"{"name":"@openai/codex","version":"0.178.0"}"#,
            "paper/cx/config.toml",
            "[mcp_servers.press\n",
            "other = 1\n",
        ),
        (
            "hermes",
            ".hermes/hermes-agent/VERSION".to_owned(),
            "0.23.0\n",
            "paper/hm/config.yaml",
            "mcp_servers: [press\n",
            "other: 1\n",
        ),
    ] {
        let house = furnished();
        house.take_over();
        house.put(&says, version);
        let _ = fs::remove_file(house.home.join(file));
        house.put(file, broken);
        house.gets_press(target);
        let item = format!("{target}:mcp:press");
        let why = house.is_stuck(&item, file);
        assert!(why.contains("格式坏了"), "{target}: {why}");
        assert_eq!(house.read(file), broken, "{target}");
        house.put(file, good);
        house.goes_on("After it was mended.");
        house.chooses(&item, "accept");
        house.quiet();
        assert_eq!(house.times(file, "theirs"), 1, "{target}");
        assert_eq!(house.times(file, "other"), 1, "{target}");
    }
}

/// What could not be put back exactly is refused before it is replaced. Afterwards it can be
/// accepted and undone like any other.
fn skill(target: &str, make: fn(&Path), at: &str, says: &str, mend: fn(&Path)) {
    let house = furnished();
    house.take_over();
    let root = if target == "hermes" { "hm" } else { "cc" };
    let skills = house.home.join(format!("paper/{root}/skills"));
    fs::create_dir_all(&skills).unwrap();
    make(&skills);
    let before = all_of(&skills);
    house.gets_crane(target);
    let item = format!("{target}:skill:crane");
    let why = house.is_stuck(&item, &format!("paper/{root}/skills/{at}"));
    assert!(why.contains(says), "{says}: {why}");
    assert_eq!(all_of(&skills), before);
    mend(&skills);
    match skills.join("crane").exists() {
        true => house.there_and_back(&item, &format!("paper/{root}/skills/crane")),
        false => {
            house.goes_on("The place is free.");
            house.quiet();
            assert!(skills.join("crane/SKILL.md").exists());
        }
    }
}

fn mine(at: &Path) {
    put(at.join("SKILL.md"), MINE);
}

#[test]
fn a_skill_that_could_not_come_back_is_not_replaced() {
    for target in ["claude-code", "hermes"] {
        let set_id = |skills: &Path| {
            mine(&skills.join("crane"));
            put(skills.join("crane/run"), "Mine.\n");
            mode(&skills.join("crane/run"), 0o4755);
        };
        let plain = |skills: &Path| mode(&skills.join("crane/run"), 0o755);
        skill(target, set_id, "crane/run", "特殊权限位", plain);
    }
}

#[test]
fn a_folder_in_a_skill_that_cannot_be_read_is_named() {
    for (target, root) in [("claude-code", "paper/cc"), ("hermes", "paper/hm")] {
        let house = furnished();
        house.take_over();
        let at = format!("{root}/skills/crane");
        mine(&house.home.join(&at));
        put(house.home.join(&at).join("shut/note.md"), "Mine.\n");
        let shut = house.home.join(&at).join("shut");
        mode(&shut, 0o000);
        house.gets_crane(target);
        let item = format!("{target}:skill:crane");
        let why = house.is_stuck(&item, &format!("{at}/shut"));
        mode(&shut, 0o755);
        assert!(why.contains("先"), "{why}");
        house.there_and_back(&item, &at);
    }
}

#[test]
fn a_pipe_where_a_skill_goes_stops_nothing_else() {
    for target in ["claude-code", "hermes"] {
        let pipe = |skills: &Path| {
            let made = std::process::Command::new("mkfifo")
                .arg(skills.join("crane"))
                .status();
            assert!(made.unwrap().success());
        };
        let house = furnished();
        house.take_over();
        let root = if target == "hermes" { "hm" } else { "cc" };
        let skills = house.home.join(format!("paper/{root}/skills"));
        fs::create_dir_all(&skills).unwrap();
        pipe(&skills);
        house.gets_crane(target);
        let item = format!("{target}:skill:crane");
        let why = house.is_stuck(&item, &format!("paper/{root}/skills/crane"));
        assert!(why.contains("不是普通的文件或目录"), "{why}");
        fs::remove_file(skills.join("crane")).unwrap();
        house.goes_on("After the pipe went.");
        // A new link is asked about wherever it goes.
        if target == "claude-code" {
            assert!(house.list("held")[0]["reasons"][0]["reason"] == "effect");
            house.chooses(&item, "accept");
        }
        house.quiet();
        assert!(skills.join("crane/SKILL.md").exists());
    }
}

/// Only where the file system takes both names for one.
#[test]
fn a_name_that_differs_in_case_is_changed_first() {
    let probe = tempfile::tempdir().unwrap();
    fs::write(probe.path().join("a"), "").unwrap();
    if !probe.path().join("A").exists() {
        return;
    }
    for target in ["claude-code", "hermes"] {
        let make = |skills: &Path| mine(&skills.join("Crane"));
        let mend = |skills: &Path| fs::rename(skills.join("Crane"), skills.join("crane")).unwrap();
        skill(target, make, "Crane", "只差大小写", mend);
    }
    let make = |skills: &Path| put(skills.join("crane/skill.md"), MINE);
    let mend = |skills: &Path| {
        fs::rename(skills.join("crane/skill.md"), skills.join("crane/SKILL.md")).unwrap();
    };
    skill("hermes", make, "crane/skill.md", "只差大小写", mend);
}

#[test]
fn a_folder_where_a_file_goes_and_the_reverse() {
    let make = |skills: &Path| mine(&skills.join("crane/more.md"));
    let mend = |skills: &Path| {
        fs::rename(skills.join("crane/more.md"), skills.join("crane/old")).unwrap();
    };
    skill("hermes", make, "crane/more.md", "是一个目录", mend);
    let make = |skills: &Path| {
        mine(&skills.join("crane"));
        put(skills.join("crane/parts"), "Mine.\n");
    };
    let mend = |skills: &Path| fs::remove_file(skills.join("crane/parts")).unwrap();
    skill("hermes", make, "crane/parts", "是一个文件", mend);
    let make = |skills: &Path| fs::write(skills.join("crane"), "Mine.\n").unwrap();
    let mend = |skills: &Path| fs::remove_file(skills.join("crane")).unwrap();
    skill("hermes", make, "crane", "是一个文件", mend);
}

/// A copy is not written through a link of the agent's, in a skill that is new and in one that
/// is there already.
#[test]
fn a_link_where_a_folder_of_a_copy_goes() {
    let away = |skills: &Path| {
        put(skills.join("../away/one.md"), "Mine.\n");
        mine(&skills.join("crane"));
        symlink("../../away", skills.join("crane/parts")).unwrap();
    };
    let broken = |skills: &Path| {
        mine(&skills.join("crane"));
        symlink("nowhere", skills.join("crane/parts")).unwrap();
    };
    let mend = |skills: &Path| fs::remove_file(skills.join("crane/parts")).unwrap();
    skill("hermes", away, "crane/parts", "是一个链接", mend);
    skill("hermes", broken, "crane/parts", "是一个链接", mend);

    let house = furnished();
    house.pushed_by_another("skills/crane/SKILL.md", MINE);
    house.in_the_set(|set| {
        set.skills.push("crane".into());
        set.only
            .skills
            .insert("crane".into(), vec!["hermes".into()]);
    });
    house.follows();
    house.take_over();
    let parts = house.home.join("paper/hm/skills/crane/parts");
    symlink("../../away", &parts).unwrap();
    house.pushed_by_another("skills/crane/parts/one.md", "Theirs.\n");
    let why = house.is_stuck("hermes:skill:crane", "paper/hm/skills/crane/parts");
    assert!(why.contains("是一个链接"), "{why}");
    fs::remove_file(&parts).unwrap();
    house.goes_on("After the link went.");
    assert_eq!(
        fs::read_to_string(parts.join("one.md")).unwrap(),
        "Theirs.\n"
    );
}

#[test]
fn a_file_with_another_name_or_too_large_in_a_skill() {
    for target in ["claude-code", "hermes"] {
        let named = |skills: &Path| {
            mine(&skills.join("crane"));
            fs::hard_link(skills.join("crane/SKILL.md"), skills.join("other")).unwrap();
        };
        let alone = |skills: &Path| fs::remove_file(skills.join("other")).unwrap();
        skill(target, named, "crane/SKILL.md", "硬链接", alone);
        let large = |skills: &Path| {
            mine(&skills.join("crane"));
            fs::write(skills.join("crane/big.bin"), vec![b'x'; 9 << 20]).unwrap();
        };
        let gone = |skills: &Path| fs::remove_file(skills.join("crane/big.bin")).unwrap();
        skill(target, large, "crane/big.bin", "超过 8 MB", gone);
    }
}
