//! Codex is not written for now, and its folder or its link was moved since Continuo made it. What
//! arrives for Claude Code is asked about when Codex would read it as well, and only then.
use super::*;
use continuo_core::{format_v1::Set, v2::contract::ConfirmationRequest};

const AT: &str = ".agents/skills";
const OURS: &str = ".agents/skills/fold";
const CLAUDE: &str = "paper/cc/skills/fold";

/// Claude Code and Codex have the same skill, both with Continuo's link to it.
fn both() -> (House, Value) {
    let house = House::new();
    house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
    for agent in ["paper/cc", "paper/cx"] {
        house.put(&format!("{agent}/skills/fold/SKILL.md"), FOLD);
    }
    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    house.put("paper/hm/SOUL.md", "Soul.\n");
    house.import_all();
    let batch = house.take_over();
    assert_eq!(house.leads(OURS), house.home.join("library/skills/fold"));
    (house, batch)
}

/// The program of Codex goes, and its folder of skills stays where it is.
fn stopped() -> House {
    let (house, _) = both();
    fs::remove_dir_all(house.home.join(".local/lib/node_modules/@openai")).unwrap();
    house.round();
    house
}

/// Codex keeps its skills elsewhere. The takeover was given back as a whole, and Claude Code alone
/// was applied again.
fn given_back() -> House {
    let (house, batch) = both();
    house.moves_away();
    let ask = |with: &Value| house.ok("local.takeover_revert_preview", with.clone());
    let keep = ask(&json!({"batch": batch}))["external_conflicts"].clone();
    let mut with = json!({"batch": batch, "keep": keep});
    with["plan"] = ask(&with)["plan"].clone();
    house.ok("local.takeover_revert", with);
    fs::remove_dir_all(house.home.join(CLAUDE)).unwrap();
    house.ok("local.apply", json!({"target": "claude-code"}));
    house.round();
    house
}

impl House {
    fn leads(&self, path: &str) -> PathBuf {
        fs::read_link(self.home.join(path)).unwrap()
    }

    fn moves_away(&self) {
        fs::create_dir_all(self.home.join("far")).unwrap();
        fs::rename(self.home.join(AT), self.home.join("far/skills")).unwrap();
        symlink(self.home.join("far/skills"), self.home.join(AT)).unwrap();
    }

    fn arrives(&self, text: &str) {
        let skill = FOLD.replace("Once.", text);
        self.pushed_by_another("skills/fold/SKILL.md", &skill);
        self.round();
    }

    fn reads(&self, skill: &str, text: &str) -> bool {
        self.read(&format!("{skill}/SKILL.md")).contains(text)
    }

    /// The links that keep the library's folder where it is.
    fn holding(&self) -> Vec<String> {
        let back = self.ok("local.status", json!({}))["held_back"].clone();
        let links = back["links"].as_array().cloned().unwrap_or_default();
        let shown = |l: Value| {
            let path = Path::new(l["path"].as_str().unwrap());
            path.strip_prefix(&self.home).unwrap().display().to_string()
        };
        links.into_iter().map(shown).collect()
    }

    /// Claude Code and Codex have the skill from now on.
    pub(super) fn shared_by_both(&self) {
        let mut set: Set = toml::from_str(&self.at_main("sets/common.toml").unwrap()).unwrap();
        let both = ["claude-code", "codex"].map(str::to_owned).to_vec();
        set.only.skills.insert("fold".into(), both);
        let set = toml_edit::ser::to_string(&set).unwrap();
        self.pushed_by_another("sets/common.toml", &set);
        self.round();
    }

    /// What there is to do before that folder goes on, and nothing else: see to the links, or to
    /// the agent. An entry that waits has its own copy and keeps no folder.
    fn goes_on_after(&self, needs: &str) {
        let status = self.ok("local.status", json!({}));
        let next = status["held_back"]["next"].as_str().unwrap();
        let mut said = vec![
            ("a decision", "等你决定"),
            ("the links", "处理好"),
            ("the agent", "不用先决定"),
        ];
        said.retain(|(_, words)| next.contains(words));
        let said: Vec<&str> = said.into_iter().map(|(what, _)| what).collect();
        assert_eq!(said, [needs], "{next}");
    }

    fn row(&self, item: &str) -> Option<Value> {
        self.waiting().into_iter().find(|row| row["item"] == item)
    }

    /// Accept what waits; the box the person saw.
    fn confirms(&self, item: &str) -> ConfirmationRequest {
        let with = json!({"item": item, "decision": "accept"});
        let (done, mut asked) = self.asked("sync.decide", with);
        done.unwrap();
        assert_eq!(asked.len(), 1, "{asked:?}");
        asked.remove(0)
    }

    /// `details` say once that Codex reads along, and through what.
    fn names_codex<'a>(&self, details: impl IntoIterator<Item = &'a str>) {
        let of_codex = details.into_iter().filter(|d| d.contains("Codex"));
        let said: Vec<&str> = of_codex.collect();
        assert!(
            matches!(said[..], [only] if only.contains(OURS)),
            "{said:?}"
        );
    }

    fn waits_and_names_codex(&self, item: &str) {
        let row = self.row(item).unwrap();
        let effects = row["effects"].as_array().unwrap().iter();
        self.names_codex(effects.map(|e| e["detail"].as_str().unwrap()));
    }

    fn box_names_codex(&self, item: &str) {
        let shown = self.confirms(item);
        self.names_codex(shown.effects.0.iter().map(|e| e.detail.as_str()));
    }
}

/// The link in the folder that moved is still Continuo's, and no plan can point it at a copy. So
/// the library's folder stays where it is: Codex goes on reading what it had, and there is nothing
/// to ask about.
#[test]
fn what_is_still_ours_in_a_folder_that_moved_neither_asks_nor_changes() {
    let house = given_back();
    let library = house.home.join("library/skills/fold");
    // A script waits for Claude Code. Codex does not get it, so nobody says it does.
    house.pushed_by_another("skills/fold/run.sh", "#!/bin/sh\necho fold\n");
    house.round();
    let row = house.row("claude-code:skill:fold").unwrap();
    assert!(!row["effects"].to_string().contains("Codex"), "{row:#}");
    assert_eq!(house.holding(), [OURS]);
    house.goes_on_after("the links");
    let shown = house.confirms("claude-code:skill:fold");
    assert!(!format!("{shown:?}").contains("Codex"), "{shown:?}");
    house.round();
    assert!(house.home.join(CLAUDE).join("run.sh").exists());
    assert!(!house.home.join(OURS).join("run.sh").exists());
    assert!(house.reads(OURS, "Once."));

    for text in ["Twice.", "Three times."] {
        house.arrives(text);
        assert_eq!(house.waiting(), Vec::<Value>::new());
        assert!(house.reads(CLAUDE, text));
        assert!(house.reads(OURS, "Once."));
        assert_eq!(house.holding(), [OURS]);
        house.goes_on_after("the links");
        // The person makes the same link again.
        house.becomes("far/skills/fold", "library/skills/fold");
        assert_eq!(house.leads(OURS), library);
    }

    // Back in its place, the link gets a copy of its own and holds nothing any more.
    fs::remove_file(house.home.join(AT)).unwrap();
    fs::rename(house.home.join("far/skills"), house.home.join(AT)).unwrap();
    house.round();
    assert_eq!(house.holding(), Vec::<String>::new());
    assert_ne!(house.leads(OURS), library);
    assert!(house.reads(OURS, "Once."));
}

/// The person pointed Continuo's link, at `link` now, at the skill of another agent, `theirs`: it
/// is theirs now, and what arrives there reaches Codex too.
fn asks_for_codex(house: &House, link: &str, (item, theirs): (&str, &str)) {
    house.becomes(link, theirs);
    house.arrives("Twice.");
    for _ in 0..2 {
        house.waits_and_names_codex(item);
        assert!(house.reads(theirs, "Once.") && house.reads(OURS, "Once."));
        house.round();
    }
    house.box_names_codex(item);
    assert!(house.reads(theirs, "Twice.") && house.reads(OURS, "Twice."));

    // Told once: the next text asks nothing.
    house.arrives("Three times.");
    assert_eq!(house.row(item), None);
    assert!(house.reads(theirs, "Three times.") && house.reads(OURS, "Three times."));

    // A script waits anyway. The list and the box say again who gets it.
    house.pushed_by_another("skills/fold/run.sh", "#!/bin/sh\necho fold\n");
    house.round();
    house.waits_and_names_codex(item);
    assert!(!house.home.join(OURS).join("run.sh").exists());
    house.box_names_codex(item);
    assert!(house.home.join(OURS).join("run.sh").exists());
}

const OF_CLAUDE: (&str, &str) = ("claude-code:skill:fold", CLAUDE);
const OF_HERMES: (&str, &str) = ("hermes:skill:fold", "paper/hm/skills/fold");

#[test]
fn a_link_pointed_elsewhere_in_a_folder_that_moved_asks() {
    asks_for_codex(&given_back(), "far/skills/fold", OF_CLAUDE);
}

#[test]
fn a_link_pointed_elsewhere_where_it_was_made_asks() {
    let house = stopped();
    asks_for_codex(&house, OURS, OF_CLAUDE);
    // Its own entry waits as it is stopped, and that alone keeps the library's folder.
    assert_eq!(house.holding(), Vec::<String>::new());
    house.goes_on_after("the agent");
}

/// Codex was applied by itself before the takeover, so giving that back leaves Continuo's link
/// there. Hermes, which has copies, is applied again.
fn applied_before() -> House {
    let house = House::new();
    house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    house.put("paper/hm/SOUL.md", "Soul.\n");
    house.import_all();
    house.pushed_by_another("skills/fold/SKILL.md", FOLD);
    let mut set: Set = toml::from_str(&house.at_main("sets/common.toml").unwrap()).unwrap();
    set.skills.push("fold".into());
    let both = ["codex", "hermes"].map(str::to_owned).to_vec();
    set.only.skills.insert("fold".into(), both);
    let set = toml_edit::ser::to_string(&set).unwrap();
    house.pushed_by_another("sets/common.toml", &set);
    house.round();
    house.ok("local.apply", json!({"target": "codex"}));
    let batch = house.take_over();
    house.give_back(&batch);
    house.ok("local.apply", json!({"target": "hermes"}));
    // Continuo's still, to the library or to a copy of what is there.
    assert_ne!(house.leads(OURS), house.home.join(OF_HERMES.1));
    assert!(house.reads(OURS, "Once."));
    house
}

#[test]
fn nor_is_a_link_somebody_replaced_ours_after_a_takeover_was_given_back() {
    let house = applied_before();
    asks_for_codex(&house, OURS, OF_HERMES);
}

#[test]
fn also_when_its_folder_moved_since() {
    let house = applied_before();
    house.moves_away();
    // As Continuo made it: Hermes goes on, and Codex keeps what it had.
    house.arrives("Zero times.");
    assert_eq!(house.waiting(), Vec::<Value>::new());
    assert!(house.reads(OF_HERMES.1, "Zero times.") && house.reads(OURS, "Once."));
    house.arrives("Once.");
    asks_for_codex(&house, "far/skills/fold", OF_HERMES);
}

/// Codex keeps its skills elsewhere while it has a landing: that place stops and is named, and
/// everybody else goes on.
fn stops_alone(house: &House) {
    house.moves_away();
    for text in ["Twice.", "Three times."] {
        house.arrives(text);
        assert!(house.reads(CLAUDE, text));
        assert!(house.reads(OURS, "Once."));
        assert_eq!(house.holding(), [OURS]);
        // A landing with a place nobody can read waits as a whole.
        let rows = house.waiting();
        let items: Vec<_> = rows.iter().map(|r| r["item"].as_str().unwrap()).collect();
        assert!(items.contains(&"codex:skill:fold"), "{rows:#?}");
        assert!(items.iter().all(|i| i.starts_with("codex:")), "{rows:#?}");
    }
    house.pushed_by_another(NOTE, "Desk rules, second.\n");
    house.round();
    assert_eq!(house.times("paper/cc/CLAUDE.md", "Desk rules, second."), 1);
}

#[test]
fn a_folder_of_a_stopped_agent_that_moved_stops_only_itself() {
    stops_alone(&stopped());
}

#[test]
fn nor_does_one_of_an_agent_that_is_written() {
    stops_alone(&both().0);
}

/// Codex had a link of the person's own to Claude Code's skill before Continuo came. The takeover
/// puts Continuo's there and giving it back brings theirs back, which is no link of Continuo's
/// then, whoever wrote it last.
fn theirs_came_back(moved: bool) {
    let house = House::new();
    house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
    house.put("paper/cc/skills/fold/SKILL.md", FOLD);
    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    house.put("paper/hm/SOUL.md", "Soul.\n");
    house.becomes(OURS, CLAUDE);
    house.import_all();
    house.shared_by_both();
    let batch = house.take_over();
    assert_eq!(house.leads(OURS), house.home.join("library/skills/fold"));
    house.give_back(&batch);
    assert_eq!(house.leads(OURS), house.home.join(CLAUDE));
    if moved {
        house.moves_away();
    }

    fs::remove_dir_all(house.home.join(CLAUDE)).unwrap();
    let (done, asked) = house.asked("local.apply", json!({"target": "claude-code"}));
    done.unwrap();
    house.names_codex(asked[0].effects.0.iter().map(|e| e.detail.as_str()));
    // Told once, and again when something waits anyway.
    house.arrives("Twice.");
    assert_eq!(house.waiting(), Vec::<Value>::new());
    assert!(house.reads(CLAUDE, "Twice.") && house.reads(OURS, "Twice."));
    house.pushed_by_another("skills/fold/run.sh", "#!/bin/sh\necho fold\n");
    house.round();
    house.waits_and_names_codex(OF_CLAUDE.0);
    assert!(!house.home.join(OURS).join("run.sh").exists());
    house.box_names_codex(OF_CLAUDE.0);
    assert!(house.home.join(OURS).join("run.sh").exists());
}

#[test]
fn a_link_that_was_given_back_to_the_person_is_theirs() {
    theirs_came_back(false);
}

#[test]
fn nor_is_it_ours_when_its_folder_moved_since() {
    theirs_came_back(true);
}

/// Continuo gave everything back, and the person makes the very link it once had there.
#[test]
fn nor_is_one_the_person_makes_after_everything_was_given_back() {
    let house = House::new();
    house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
    house.put("paper/cc/skills/fold/SKILL.md", FOLD);
    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    house.put("paper/hm/SOUL.md", "Soul.\n");
    house.becomes(OURS, CLAUDE);
    house.import_all();
    house.shared_by_both();
    let batch = house.take_over();
    let library = house.home.join("library/skills/fold");
    assert_eq!(house.leads(OURS), library);
    house.give_back(&batch);
    house.becomes(OURS, "library/skills/fold");
    fs::remove_dir_all(house.home.join(CLAUDE)).unwrap();
    house.ok("local.apply", json!({"target": "claude-code"}));
    for text in ["Twice.", "Three times."] {
        house.arrives(text);
        assert_eq!(house.leads(OURS), library);
        assert_eq!(house.holding(), [OURS]);
        assert_eq!(house.waiting(), Vec::<Value>::new());
        assert!(house.reads(CLAUDE, text) && house.reads(OURS, "Once."));
    }
    // A script says it, too.
    house.pushed_by_another("skills/fold/run.sh", "#!/bin/sh\necho fold\n");
    house.round();
    house.waits_and_names_codex(OF_CLAUDE.0);
    assert!(!house.home.join(OURS).join("run.sh").exists());
}

/// Continuo pointed its link at a copy, and the person points it at the library again, where
/// Continuo's own had led before: that one is theirs, so it is left as it is and named.
#[test]
fn a_link_put_back_to_where_ours_once_led_is_theirs() {
    let house = applied_before();
    let library = house.home.join("library/skills/fold");
    house.arrives("Twice.");
    assert_ne!(house.leads(OURS), library);
    assert_eq!(house.holding(), Vec::<String>::new());
    house.becomes(OURS, "library/skills/fold");
    for text in ["Three times.", "Four times."] {
        house.arrives(text);
        assert!(house.reads(OF_HERMES.1, text));
        assert!(house.reads(OURS, "Twice."));
        assert_eq!(house.leads(OURS), library);
        assert_eq!(house.holding(), [OURS]);
    }
}

/// Every way to write a link to `to`, a place in the home directory, from `far/skills`. The last
/// one goes by way of another link.
fn ways(house: &House, to: &str) -> Vec<PathBuf> {
    let home = &house.home;
    let (dir, name) = to.rsplit_once('/').unwrap();
    house.becomes("way", dir);
    let mut all = vec![
        Path::new("../..").join(to),
        home.join(format!("./{to}/")),
        home.join("way").join(name),
    ];
    // Where the system has another name for the place, and case does not matter.
    let short = home
        .strip_prefix("/private")
        .map(|p| Path::new("/").join(p));
    all.extend(short.ok().map(|home| home.join(to)));
    let other = home.join(to.to_uppercase());
    all.extend(other.exists().then_some(other));
    all
}

impl House {
    /// The link of Codex, where it is now, is written `to` from now on.
    fn spelled(&self, to: &Path) {
        let link = self.home.join("far/skills/fold");
        fs::remove_file(&link).unwrap();
        symlink(to, &link).unwrap();
        assert!(link.join("SKILL.md").exists(), "{to:?}");
    }
}

#[test]
fn a_link_into_the_library_counts_however_it_is_written() {
    let house = given_back();
    for (n, to) in ways(&house, "library/skills/fold").iter().enumerate() {
        house.spelled(to);
        let text = format!("Time {n}.");
        house.arrives(&text);
        assert_eq!(house.waiting(), Vec::<Value>::new(), "{to:?}");
        assert!(house.reads(CLAUDE, &text));
        assert!(house.reads(OURS, "Once."), "{to:?}");
        assert_eq!(house.holding(), [OURS], "{to:?}");
    }
}

/// One to the skill of Claude Code follows that, and keeps nothing. Written in capitals it is
/// taken for a new one and asked about once more.
#[test]
fn nor_does_it_matter_how_one_to_another_agent_is_written() {
    let house = given_back();
    for (n, to) in ways(&house, CLAUDE).iter().enumerate() {
        house.spelled(to);
        let text = format!("Time {n}.");
        house.arrives(&text);
        if n == 0 || to.to_str().unwrap().ends_with("FOLD") {
            house.waits_and_names_codex(OF_CLAUDE.0);
            assert!(!house.reads(OURS, &text));
            house.confirms(OF_CLAUDE.0);
        }
        assert_eq!(house.waiting(), Vec::<Value>::new(), "{to:?}");
        assert!(
            house.reads(CLAUDE, &text) && house.reads(OURS, &text),
            "{to:?}"
        );
        assert_eq!(house.holding(), Vec::<String>::new(), "{to:?}");
    }
}
