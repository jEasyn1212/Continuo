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
