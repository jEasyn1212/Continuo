//! A skills directory Continuo recorded that is a link when everything is given back: nothing
//! behind it can be seen, so nothing there counts as given back, and what stays on record holds
//! up nobody (docs/m1-interfaces.md §12.34).
use super::*;
use std::collections::BTreeSet;

const OWN: &str = "own-skills";

/// Two roots taken over, the skills directory of the second made by Continuo for `guide` and
/// `crane`, linked or copied there.
struct Made {
    a: Device,
    batch: Value,
    first: String,
    second: String,
}

impl std::ops::Deref for Made {
    type Target = Device;

    fn deref(&self) -> &Device {
        &self.a
    }
}

fn made(copied: bool) -> Made {
    let a = Device::with_shared_skills();
    fs::remove_file(a.at(".claude/skills/press")).unwrap();
    fs::remove_file(a.at(LINK)).unwrap();
    a.import_found(a.batch(&FOUR));
    a.add_skill("crane", CRANE, "personal");
    if copied {
        let layout = a.layout().replace(
            "agent = \"claude-code\"\n",
            "agent = \"claude-code\"\ninstall = \"copy\"\n",
        );
        a.write("layout", "default", json!({ "content": layout }));
    }
    let batch = a.take()["batch_id"].clone();
    a.accept_all();
    let [first, second] = a.claude_roots();
    let made = Made {
        a,
        batch,
        first,
        second,
    };
    for id in ["guide", "crane"] {
        assert_eq!(made.at(LINK).join(id).is_symlink(), !copied, "{id}");
        assert_eq!(made.of(id), [made.second.clone()], "{id}");
    }
    made
}

impl Made {
    fn of(&self, id: &str) -> Vec<String> {
        self.readers(&format!("{LINK}/{id}"))
    }

    /// The second directory is put aside and a link takes its place.
    fn swap(&self, to: &str) {
        fs::rename(self.at(LINK), self.at(OWN)).unwrap();
        symlink(self.at(to), self.at(LINK)).unwrap();
    }

    fn put_back(&self) {
        fs::remove_file(self.at(LINK)).unwrap();
        fs::rename(self.at(OWN), self.at(LINK)).unwrap();
    }

    fn preview(&self) -> Value {
        let batch = json!({ "batch": self.batch });
        let found = self.call("local.takeover_revert_preview", batch);
        found.unwrap_or_else(|e| panic!("{e} {:?}", e.details))
    }

    /// Gives everything back but what the preview says cannot be, which is `conflicts`.
    #[track_caller]
    fn all_back_but(&self, conflicts: &[String]) {
        let found = self.preview();
        let paths: Vec<_> = conflicts.iter().map(|p| self.at(p)).collect();
        assert_eq!(found["external_conflicts"], json!(paths), "{found:#}");
        for path in &paths {
            let restored = found["already_restored"].to_string();
            assert!(!restored.contains(path.to_str().unwrap()), "{found:#}");
        }
        let (code, _) = self.refusal("local.takeover_revert", json!({ "batch": self.batch }));
        assert_eq!(code, "external_change");
        let kept = json!({ "batch": self.batch, "keep": paths });
        let done = self.call("local.takeover_revert", kept);
        done.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    }

    fn left(&self) -> Value {
        self.call("local.status", json!({})).unwrap()["left"].clone()
    }

    /// What `local.status` says is still on record at the second root, and what to do.
    #[track_caller]
    fn left_there(&self, ids: &[&str]) -> String {
        let left = self.left();
        if ids.is_empty() {
            assert_eq!(left, json!([]));
            return String::new();
        }
        let row = left[0].clone();
        assert_eq!(left.as_array().unwrap().len(), 1, "{left:#}");
        assert_eq!(row["target"], json!(self.second), "{left:#}");
        assert_eq!(row["removable"], false, "{left:#}");
        let skills = self.at(LINK);
        let regions = row["regions"].as_array().unwrap().iter();
        let there: BTreeSet<_> = regions
            .map(|r| {
                let path = Path::new(r["region"]["path"].as_str().unwrap());
                let below = path.strip_prefix(&skills).unwrap().components().next();
                below.unwrap().as_os_str().to_str().unwrap().to_owned()
            })
            .collect();
        assert!(
            there.iter().map(String::as_str).eq(ids.iter().copied()),
            "{left:#}"
        );
        row.to_string()
    }

    /// `crane` says something new. Everybody else gets it, whatever is behind the link.
    #[track_caller]
    fn edit(&self, from: &str, to: &str) {
        let now = self.call("library.read", json!({"kind":"skill","id":"crane"}));
        let text = now.unwrap()["content"].as_str().unwrap().replace(from, to);
        self.write("skill", "crane", json!({ "content": text }));
        self.round();
        let status = self.call("local.status", json!({})).unwrap();
        assert!(status.get("held_back").is_none(), "{status:#}");
        for id in [&*self.first, "codex", "hermes"] {
            self.applied_alone(id);
        }
    }

    /// The person applies `id`; nothing is asked about any other landing.
    #[track_caller]
    fn applied_alone(&self, id: &str) {
        let done = self.call("local.apply", json!({ "target": id }));
        done.unwrap_or_else(|e| panic!("{id}: {e} {:?}", e.details));
    }
}

/// The directory Continuo made at the second root, and its two skills.
fn made_there() -> [String; 3] {
    ["", "/crane", "/guide"].map(|below| format!("{LINK}{below}"))
}

fn nothing_behind_a_link_counts_as_given_back(copied: bool, to: &str) {
    let made = made(copied);
    let a = &made;
    a.swap(to);
    let own = tree(&a.at(OWN));
    let mut all = made_there().to_vec();
    if copied {
        // Every file of a copy has a record of its own.
        all.extend(own.keys().filter_map(|path| {
            let below = path.strip_prefix(a.at(OWN)).unwrap();
            let file = below.components().count() > 1;
            file.then(|| format!("{LINK}/{}", below.display()))
        }));
        all.sort();
    }
    a.all_back_but(&all);
    for id in ["guide", "crane"] {
        assert_eq!(a.of(id), [a.second.clone()], "{id}");
    }
    assert_eq!(tree(&a.at(OWN)), own);
    assert_eq!(fs::read_link(a.at(LINK)).unwrap(), a.at(to));
    assert!(!a.at(DIR).join("guide").is_symlink());
    let said = a.left_there(&["crane", "guide"]);
    assert!(said.contains("现在是一个链接"), "{said}");
    // The person's own `guide` is back where it was, and makes room for that of the library.
    fs::remove_dir_all(a.at(DIR).join("guide")).unwrap();
    a.edit("Nine", "Ten");

    // The directory is back. What is in it reads what it read, and holds up nobody.
    a.put_back();
    a.round();
    let said = a.left_there(&["crane", "guide"]);
    // One step for each skill, and one for going on.
    assert_eq!(said.matches("记录还留着").count(), 2, "{said}");
    assert!(said.contains("重新交给 Continuo"), "{said}");
    let read = || fs::read_to_string(a.at(LINK).join("crane/SKILL.md")).unwrap();
    let was = read();
    a.edit("Ten", "Eleven");
    assert_eq!(read(), was);
    assert_eq!(a.paused(), [Value::Null; 0]);

    // As it says: what the person deletes is off the record after the next round, and the
    // landing can start again.
    let gone = a.at(LINK).join("crane");
    match copied {
        true => fs::remove_dir_all(&gone).unwrap(),
        false => fs::remove_file(&gone).unwrap(),
    }
    a.round();
    a.left_there(&["guide"]);
    assert_eq!(a.of("crane"), [""; 0]);
    a.applied(&a.second);
    a.left_there(&[]);
    assert!(read().contains("Eleven"));
    for id in ["guide", "crane"] {
        assert_eq!(a.of(id), [a.second.clone()], "{id}");
    }
}

#[test]
fn a_directory_we_made_that_became_the_shared_one_stays_on_record() {
    nothing_behind_a_link_counts_as_given_back(false, DIR);
}

#[test]
fn a_directory_we_made_copies_in_that_became_the_shared_one_stays_on_record() {
    nothing_behind_a_link_counts_as_given_back(true, DIR);
}

#[test]
fn a_directory_we_made_that_leads_out_of_every_root_stays_on_record() {
    nothing_behind_a_link_counts_as_given_back(false, "elsewhere");
}

/// What was let go of while it could not be seen reads what it read, too, once it is back; and a
/// takeover starts again from what is there.
#[test]
fn what_is_let_go_of_behind_a_link_holds_up_nobody_when_it_is_back() {
    let a = made(false);
    a.swap(DIR);
    a.all_back_but(&made_there());
    let unmanage = json!({"target":a.second,"path":a.at(LINK),"action":"unmanage"});
    let done = a.call("local.reclaim", unmanage);
    done.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    a.left_there(&[]);
    fs::remove_dir_all(a.at(DIR).join("guide")).unwrap();
    a.put_back();
    a.edit("Nine", "Ten");
    let crane = a.at(LINK).join("crane");
    let read = || fs::read_to_string(crane.join("SKILL.md")).unwrap();
    assert!(crane.is_symlink() && read().contains("Nine"));
    assert_eq!(a.of("crane"), [""; 0]);

    let batch = a.take()["batch_id"].clone();
    assert!(read().contains("Ten"));
    for id in ["guide", "crane"] {
        assert_eq!(a.of(id), [a.second.clone()], "{id}");
    }
    a.give_back(&batch);
    assert_eq!(a.of("crane"), [""; 0]);
    assert!(read().contains("Nine"));
}

/// A skill added after the takeover, in a directory that is the person's own and was put aside.
/// When the landing leaves the layout as well, it is listed once.
#[test]
fn a_skill_added_later_behind_a_link_stays_on_record() {
    let a = Device::with_shared_skills();
    fs::remove_file(a.at(".claude/skills/press")).unwrap();
    fs::remove_file(a.at(LINK)).unwrap();
    guide(&a.at(LINK).join("guide"));
    let (batch, [first, second]) = a.taken();
    a.add_skill("crane", CRANE, "personal");
    a.accept_all();
    let a = Made {
        a,
        batch,
        first,
        second,
    };
    a.swap(DIR);
    a.all_back_but(&made_there()[1..]);
    a.left_there(&["crane", "guide"]);
    fs::remove_dir_all(a.at(DIR).join("guide")).unwrap();
    a.edit("Nine", "Ten");

    let without = a.layout_without(&a.second);
    a.write("layout", "default", json!({ "content": without }));
    a.accept_all();
    a.round();
    a.left_there(&["crane", "guide"]);
    let status = a.call("local.status", json!({})).unwrap();
    let rows = status["targets"].as_array().unwrap().iter();
    let mut rows = rows.chain(status["unavailable"].as_array().unwrap());
    assert!(rows.all(|t| t["target"] != json!(a.second)), "{status:#}");
}

/// The person's own link in between: nothing is written through it, so what it leads to would
/// change with the library. That stops the library, says which links do, and goes on once they
/// did as it says.
#[test]
fn a_link_the_person_put_on_the_way_is_named_until_it_is_dealt_with() {
    let a = made(false);
    a.swap(OWN);
    a.all_back_but(&made_there());
    fs::remove_dir_all(a.at(DIR).join("guide")).unwrap();
    a.applied_alone("codex");
    let ten = CRANE.replace("Nine", "Ten");
    a.write("skill", "crane", json!({ "content": ten }));
    a.round();
    assert_eq!(a.held(), [Value::Null; 0]);
    let read = || fs::read_to_string(a.at(OWN).join("crane/SKILL.md")).unwrap();
    assert!(read().contains("Nine"));

    let status = a.call("local.status", json!({})).unwrap();
    let links = &status["held_back"]["links"];
    assert_eq!(links.as_array().unwrap().len(), 1, "{status:#}");
    assert_eq!(links[0]["path"], json!(a.at(LINK).join("crane")));
    // Nothing waits for a decision, so nobody is sent to look for one.
    let layouts = a.call("layout.list", json!({})).unwrap();
    for back in [&status["held_back"], &layouts["held_back"]] {
        assert_eq!((&back["items"], &back["links"]), (&json!([]), links));
        assert!(back["next"].as_str().unwrap().contains("`links`"), "{back}");
    }
    // A landing that is written meanwhile says the same. There is nothing to decide.
    let plan = a.call("local.plan", json!({ "target": "codex" })).unwrap();
    let steps = plan["manual_steps"].to_string();
    assert!(
        steps.contains(links[0]["next"].as_str().unwrap()),
        "{plan:#}"
    );
    assert!(!steps.contains("等你决定"), "{plan:#}");
    assert!(!steps.contains("sync."), "{plan:#}");
    let e = a.call("local.apply", json!({ "target": a.first }));
    let e = e.unwrap_err();
    assert_eq!(e.code, "blocked");
    // The link and what to do about it; not the directory above, which is in nobody's way.
    let way = links[0]["next"].as_str().unwrap();
    assert!(e.message.contains(way), "{e}");
    assert!(!e.message.contains("要先处理好这些位置"), "{e}");
    assert_eq!(&e.details.unwrap()["links"], links);

    // Either way it names: the skill goes, or the directory is back.
    let next = links[0]["next"].as_str().unwrap();
    assert!(next.contains("放回来") && next.contains("删掉"), "{next}");
    fs::remove_file(a.at(LINK).join("crane")).unwrap();
    a.round();
    a.edit("Ten", "Eleven");
    a.put_back();
    a.edit("Eleven", "Twelve");
}

/// A skill directory with somebody else's skill in it stays as it is, whole: nothing of the one
/// before the takeover is added to it.
#[test]
fn a_skill_kept_as_it_is_gets_nothing_of_the_earlier_one() {
    let a = Device::with_shared_skills();
    fs::remove_file(a.at(".claude/skills/press")).unwrap();
    let (batch, [first, second]) = a.taken();
    let a = Made {
        a,
        batch,
        first,
        second,
    };
    let skill = a.at(DIR).join("guide");
    fs::remove_file(&skill).unwrap();
    fs::create_dir(&skill).unwrap();
    fs::write(skill.join("SKILL.md"), PRESS.replace("press", "guide")).unwrap();
    fs::write(skill.join("other.txt"), "x\n").unwrap();
    let there = tree(&skill);
    a.all_back_but(&[format!("{DIR}/guide")]);
    assert_eq!(tree(&skill), there);
    a.left_there(&[]);
    let text = fs::read_to_string(a.at(".claude/CLAUDE.md")).unwrap();
    assert_eq!(text, "# Paper\n\nTest first.\n");
}

/// A write is not taken back through a link that was not there; the reason says which one, in
/// words for the person.
#[test]
fn a_rollback_names_the_directory_that_became_a_link() {
    let a = Device::with_shared_skills();
    fs::remove_file(a.at(".claude/skills/press")).unwrap();
    fs::remove_file(a.at(LINK)).unwrap();
    a.import_found(a.batch(&FOUR));
    a.add_skill("crane", CRANE, "personal");
    let [_, second] = a.claude_roots();
    let done = a.call("local.apply", json!({ "target": second }));
    let done = done.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    let own = a.at(OWN);
    fs::rename(a.at(LINK), &own).unwrap();
    symlink(a.at(DIR), a.at(LINK)).unwrap();
    let before = a.all();
    for op in ["local.rollback_preview", "local.rollback"] {
        let e = a.call(op, json!({ "receipt": done["receipt"] }));
        let e = e.unwrap_err();
        assert_eq!(e.code, "out_of_scope", "{e}");
        let place = "不能恢复：~/.claude-personal/skills ";
        assert!(e.message.contains(place), "{e}");
        assert_eq!(e.details.unwrap()["path"], "~/.claude-personal/skills");
    }
    assert_eq!(a.all(), before);
    fs::remove_file(a.at(LINK)).unwrap();
    fs::rename(&own, a.at(LINK)).unwrap();
    let done = a.call("local.rollback", json!({ "receipt": done["receipt"] }));
    done.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert!(!a.at(LINK).join("crane").exists());
}
