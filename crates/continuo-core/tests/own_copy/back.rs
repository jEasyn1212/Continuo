//! Whatever is asked about can be accepted and undone, and then every byte and every permission
//! is as it was (docs/m1-interfaces.md §12.40): each way to install, each kind of place, with
//! the library's content and with other.
use super::*;
use std::{
    collections::BTreeMap,
    os::unix::fs::{symlink, MetadataExt, PermissionsExt},
};

const FIRST: &str =
    "<!-- continuo:start -->\n<!-- continuo:note first -->\nFirst.\n<!-- continuo:end -->\n";
pub(super) const SOUL: &str = "paper/hm/SOUL.md";
const RUN: &str = "#!/bin/sh\necho mine\n";

/// Everything at `at`, by its names as the disk has them: permissions and bytes, or the target.
pub(super) fn all_of(at: &Path) -> BTreeMap<PathBuf, (u32, Vec<u8>)> {
    let mut out = BTreeMap::new();
    let Ok(meta) = fs::symlink_metadata(at) else {
        return out;
    };
    let content = match meta.file_type() {
        kind if kind.is_symlink() => fs::read_link(at)
            .unwrap()
            .into_os_string()
            .into_encoded_bytes(),
        kind if kind.is_dir() => {
            for entry in fs::read_dir(at).unwrap() {
                out.extend(all_of(&entry.unwrap().path()));
            }
            Vec::new()
        }
        _ => fs::read(at).unwrap(),
    };
    out.insert(at.to_path_buf(), (meta.mode(), content));
    out
}

pub(super) fn mode(at: &Path, mode: u32) {
    fs::set_permissions(at, fs::Permissions::from_mode(mode)).unwrap();
}

impl House {
    /// The library gets the skill crane for `target` alone.
    pub(super) fn gets_crane(&self, target: &str) {
        self.pushed_by_another("skills/crane/SKILL.md", THEIRS);
        self.pushed_by_another("skills/crane/more.md", "Theirs.\n");
        self.pushed_by_another("skills/crane/parts/one.md", "Theirs.\n");
        self.in_the_set(|set| {
            set.skills.push("crane".into());
            set.only.skills.insert("crane".into(), vec![target.into()]);
        });
    }

    pub(super) fn gets_press(&self, target: &str) {
        let press = "transport = \"stdio\"\ncommand = \"theirs\"\nargs = [\"--fast\"]\n";
        self.pushed_by_another("mcp/press.toml", press);
        self.in_the_set(|set| {
            set.mcp.push("press".into());
            set.only.mcp.insert("press".into(), vec![target.into()]);
        });
    }

    pub(super) fn gets_first(&self) {
        self.pushed_by_another("notes/first.md", "First.\n");
        self.in_the_set(|set| {
            set.always.push("first".into());
            set.only.notes.insert("first".into(), vec!["hermes".into()]);
        });
    }

    /// Hermes is open and has no text of its own here so far.
    pub(super) fn without_soul() -> Self {
        let house = furnished();
        house.in_the_set(|set| {
            set.always.retain(|id| id != "hermes-soul");
            set.only.notes.remove("hermes-soul");
        });
        house.follows();
        fs::remove_file(house.home.join(SOUL)).unwrap();
        house.take_over();
        house
    }

    /// `item` waits because of what is in the file or folder `at`; it is accepted and put back,
    /// with the record of the decision and with the last write of the landing.
    pub(super) fn there_and_back(&self, item: &str, at: &str) {
        let at = self.home.join(at);
        let (target, _) = item.split_once(':').unwrap();
        let before = all_of(&at);
        for by_record in [true, false] {
            match by_record {
                true => self.goes_on("Everything else goes on."),
                false => self.follows(),
            }
            let held = self.list("held");
            assert!(
                matches!(&held[..], [row] if row["item"] == item),
                "{held:#?}"
            );
            assert_eq!(all_of(&at), before);
            let (done, asked) = self.chooses(item, "accept");
            assert!(
                format!("{asked:?}").contains("会先备份，可以撤回"),
                "{asked:?}"
            );
            self.quiet();
            assert_eq!(self.own_places(target), Vec::<Value>::new());
            if by_record {
                self.goes_on("After the decision.");
                self.quiet();
                self.ok("sync.undo_apply", json!({"record": done["record"]}));
            } else {
                self.ok("local.rollback", json!({"target": target}));
            }
            assert_eq!(all_of(&at), before, "{item} {by_record}");
            // The agent's again: named as such, left alone, and asked about when wanted.
            self.quiet();
            let places = self.own_places(target);
            assert!(!places.is_empty());
            assert!(
                places.iter().all(|p| p["state"] == "declined"),
                "{places:#?}"
            );
            self.follows();
            assert_eq!(all_of(&at), before);
            self.ok("sync.unpin", json!({"item": item}));
        }
    }
}

/// A folder where a skill goes: `place` fills it.
fn folder(target: &str, place: fn(&Path)) {
    let house = furnished();
    house.take_over();
    let root = if target == "hermes" { "hm" } else { "cc" };
    let at = format!("paper/{root}/skills/crane");
    fs::create_dir_all(house.home.join(&at)).unwrap();
    place(&house.home.join(&at));
    house.gets_crane(target);
    house.there_and_back(&format!("{target}:skill:crane"), &at);
}

fn other(at: &Path) {
    put(at.join("SKILL.md"), MINE);
    put(at.join("scripts/run.sh"), RUN);
    put(at.join("parts/two.md"), "Mine.\n");
    mode(&at.join("scripts/run.sh"), 0o755);
    put(at.join("quiet.txt"), "Mine.\n");
    mode(&at.join("quiet.txt"), 0o600);
    symlink("elsewhere", at.join("away")).unwrap();
    mode(at, 0o750);
}

fn same(at: &Path) {
    put(at.join("SKILL.md"), THEIRS);
    put(at.join("more.md"), "Theirs.\n");
    put(at.join("parts/one.md"), "Theirs.\n");
}

/// One file is the library's, one is not, and one is the agent's alone.
fn mixed(at: &Path) {
    same(at);
    put(at.join("more.md"), "Mine.\n");
    put(at.join("mine.md"), "Mine.\n");
}

#[test]
fn a_folder_where_a_link_goes() {
    folder("claude-code", other);
    folder("claude-code", mixed);
}

#[test]
fn the_same_folder_where_a_link_goes() {
    folder("claude-code", same);
    folder("claude-code", |_| ());
}

#[test]
fn a_folder_where_a_copy_goes() {
    folder("hermes", other);
    folder("hermes", mixed);
}

#[test]
fn the_same_folder_where_a_copy_goes() {
    folder("hermes", same);
    folder("hermes", |_| ());
}

/// The library's version moved on between the decision and its undo: what came last goes first.
#[test]
fn a_folder_whose_copy_was_updated_since() {
    let house = furnished();
    house.take_over();
    let at = "paper/hm/skills/crane";
    mixed(&house.home.join(at));
    let before = all_of(&house.home.join(at));
    house.gets_crane("hermes");
    house.goes_on("Everything else goes on.");
    let (done, _) = house.chooses("hermes:skill:crane", "accept");
    let accepted = all_of(&house.home.join(at));
    house.pushed_by_another("skills/crane/SKILL.md", NEWER);
    house.follows();
    assert_eq!(house.read(&format!("{at}/SKILL.md")), NEWER);
    let undo = json!({"record": done["record"]});
    let e = house.call("sync.undo_apply", undo.clone()).unwrap_err();
    assert!(e.message.contains("undo the later apply first"), "{e}");
    let later = house.list("records").remove(0);
    house.ok("sync.undo_apply", json!({"record": later["id"]}));
    assert_eq!(all_of(&house.home.join(at)), accepted);
    house.ok("sync.undo_apply", undo);
    assert_eq!(all_of(&house.home.join(at)), before);
}

/// A file of the agent's own in a skill it has as a copy.
#[test]
fn a_file_in_a_copy() {
    for text in ["Mine.\n", "Theirs.\n"] {
        let house = furnished();
        house.pushed_by_another("skills/crane/SKILL.md", MINE);
        house.in_the_set(|set| {
            set.skills.push("crane".into());
            let only = vec!["hermes".to_owned()];
            set.only.skills.insert("crane".into(), only);
        });
        house.follows();
        house.take_over();
        let more = "paper/hm/skills/crane/more.md";
        house.put(more, text);
        mode(&house.home.join(more), 0o600);
        house.pushed_by_another("skills/crane/more.md", "Theirs.\n");
        house.there_and_back("hermes:skill:crane", "paper/hm/skills/crane");
    }
}

#[test]
fn a_marked_part_of_a_file() {
    let around = format!("Mine.\n\n{FIRST}Tail.");
    for text in [MARKS, FIRST, &around] {
        let house = House::without_soul();
        house.put(SOUL, text);
        mode(&house.home.join(SOUL), 0o600);
        house.gets_first();
        house.there_and_back("hermes:always:first", SOUL);
    }
}

impl House {
    /// The copies of `file` go that writes kept which left it as it was: they are cleared after
    /// a time.
    fn copies_expire(&self, file: &str) {
        let state = self.home.join(".config/continuo/state/writer");
        let mut gone = 0;
        for name in fs::read_dir(&state).unwrap().map(|e| e.unwrap().path()) {
            let receipt = name.file_name().unwrap().to_str().unwrap();
            if !receipt.starts_with("receipt-") {
                continue;
            }
            let receipt: Value = serde_json::from_slice(&fs::read(&name).unwrap()).unwrap();
            for entry in receipt["data"]["entries"].as_array().unwrap() {
                let here = entry["path"].as_str().unwrap().ends_with(file);
                if let (true, false, Some(copy)) =
                    (here, entry["written"] == true, entry["baseline"].as_str())
                {
                    fs::remove_file(state.join(copy)).unwrap();
                    gone += 1;
                }
            }
        }
        assert!(gone > 0);
    }
}

/// Accepted, edited by hand, and the edit thrown away: an undo brings back what was there before
/// the decision, not the edit. `at` is the file or folder, `file` what is edited in it.
fn edited_since(make: fn() -> House, item: &str, at: &str, file: &str, (from, to): (&str, &str)) {
    for expired in [false, true] {
        let house = make();
        let before = all_of(&house.home.join(at));
        house.goes_on("Everything else goes on.");
        let (done, _) = house.chooses(item, "accept");
        let written = house.read(file);
        assert!(written.contains(from), "{written}");
        house.put(file, &written.replace(from, to));
        let (target, _) = item.split_once(':').unwrap();
        let status = house.ok("local.status", json!({}));
        let mut targets = status["targets"].as_array().unwrap().iter();
        let regions = targets.find(|t| t["target"] == target).unwrap()["regions"].clone();
        let mut edits = regions.as_array().unwrap().iter();
        let edit = edits.find(|r| r["actions"].to_string().contains("restore"));
        let edit = &edit.unwrap_or_else(|| panic!("{regions:#}"))["region"];
        let mut ask = json!({"target": target, "path": edit["path"], "action": "restore"});
        if edit["locator"].is_string() {
            ask["locator"] = edit["locator"].clone();
        }
        house.ok("local.reclaim", ask);
        assert_eq!(house.read(file), written);
        if expired {
            house.copies_expire(file);
        }
        house.ok("sync.undo_apply", json!({"record": done["record"]}));
        assert_eq!(all_of(&house.home.join(at)), before, "{item} {expired}");
    }
}

#[test]
fn an_edit_that_was_thrown_away_in_a_file_does_not_come_back() {
    const AT: &str = "paper/hm/skills/crane";
    let make = || {
        let house = furnished();
        house.take_over();
        mixed(&house.home.join(AT));
        house.gets_crane("hermes");
        house
    };
    let file = format!("{AT}/SKILL.md");
    let edit = (THEIRS, "Edited.\n");
    edited_since(make, "hermes:skill:crane", AT, &file, edit);
}

#[test]
fn an_edit_that_was_thrown_away_in_a_part_does_not_come_back() {
    let make = || {
        let house = House::without_soul();
        house.put(SOUL, &format!("Mine.\n\n{FIRST}Tail.\n"));
        house.gets_first();
        house
    };
    let edit = ("First.", "Edited.");
    edited_since(make, "hermes:always:first", SOUL, SOUL, edit);
}

#[test]
fn an_edit_that_was_thrown_away_in_a_connection_does_not_come_back() {
    const FILE: &str = "paper/cx/config.toml";
    let make = || {
        let house = furnished();
        house.take_over();
        let _ = fs::remove_file(house.home.join(FILE));
        let press = "[mcp_servers.press]\ncommand = \"theirs\"\nargs = [\"--fast\"]\n";
        house.put(FILE, &format!("# mine\n{press}"));
        house.gets_press("codex");
        house
    };
    let edit = ("theirs", "thrown-away");
    edited_since(make, "codex:mcp:press", FILE, FILE, edit);
}

/// An apply over a folder of the agent's where the library has a file goes back as well.
#[test]
fn an_apply_over_a_folder_where_a_file_is_goes_back() {
    for place in ["more.md/inner.md", "SKILL.md/x.md"] {
        let house = furnished();
        house.take_over();
        let at = house.home.join("paper/cc/skills/crane");
        put(at.join(place), "Mine.\n");
        let before = all_of(&at);
        house.gets_crane("claude-code");
        house.goes_on("Everything else goes on.");
        let done = house.ok("local.apply", json!({"target": "claude-code"}));
        assert!(at.is_symlink());
        house.ok("local.rollback", json!({"receipt": done["receipt"]}));
        assert_eq!(all_of(&at), before, "{place}");
    }
}

fn connection(target: &str, file: &str, text: &str) {
    for text in [text.to_owned(), text.replace("theirs", "mine")] {
        let house = furnished();
        house.take_over();
        let _ = fs::remove_file(house.home.join(file));
        house.put(file, &text);
        house.gets_press(target);
        house.there_and_back(&format!("{target}:mcp:press"), file);
    }
}

#[test]
fn a_connection_of_claude_code() {
    let text = r#"{"mcpServers":{"press":{"type":"stdio","command":"theirs","args":["--fast"]}}}"#;
    connection("claude-code", "paper/cc/.claude.json", text);
}

#[test]
fn a_connection_of_codex() {
    let text = "# mine\n[mcp_servers.press]\ncommand = \"theirs\"\nargs = [\"--fast\"]\n";
    connection("codex", "paper/cx/config.toml", text);
}

#[test]
fn a_connection_of_hermes() {
    let text = "# mine\nmcp_servers:\n  press:   # why\n    command: theirs\n    args: [--fast]\n";
    connection("hermes", "paper/hm/config.yaml", text);
}
