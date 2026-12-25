use super::*;
use std::os::unix::fs::symlink;

struct Disk {
    dir: tempfile::TempDir,
}

impl Disk {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for d in ["cc/skills/crane", "cx/skills", "far"] {
            fs::create_dir_all(dir.path().join(d)).unwrap();
        }
        let disk = Self { dir };
        disk.put("cc/RULES.md");
        disk.put("cc/skills/crane/SKILL.md");
        disk
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    fn put(&self, rel: &str) {
        fs::write(self.at(rel), rel).unwrap();
    }

    fn link(&self, to: &str, rel: &str) {
        let _ = fs::remove_dir(self.at(rel));
        symlink(to, self.at(rel)).unwrap();
    }

    /// What `cx`, which reads `RULES.md` and `skills`, sees of a write at `path`.
    fn meets(&self, path: &str) -> Option<(String, How)> {
        self.with(path, &|_, _| false)
    }

    fn with(&self, path: &str, ours: Ours<'_>) -> Option<(String, How)> {
        let scope = PathScope::new(self.at("cx")).file("RULES.md");
        let scopes = [scope.tree("skills").exclude("skills/.own")];
        let reads = Reads::of(&scopes, &[], &|_| true, ours);
        let seen = reads.meets(&self.at(path))?;
        let through = seen.through.strip_prefix(self.dir.path()).unwrap();
        Some((through.to_str().unwrap().to_owned(), seen.how))
    }
}

#[test]
fn who_reads_a_folder_by_itself_is_told_by_file() {
    let disk = Disk::new();
    let look = || {
        let scope = PathScope::new(disk.at("cx"))
            .file("RULES.md")
            .tree("skills");
        let reads = Reads::of(std::slice::from_ref(&scope), &[], &|_| true, &|_, _| false);
        vec![Onlooker::new("cx", &disk.at("cx"), vec![scope], reads)]
    };
    let of = |all: &[Onlooker]| -> Vec<String> {
        let files = ["RULES.md", "skills/crane", "skills/crane/new.sh"];
        let found = straight(all, &disk.at("cc"), files);
        found
            .into_iter()
            .map(|(file, ..)| file.to_owned())
            .collect()
    };
    assert_eq!(of(&look()), Vec::<String>::new());
    disk.link("../../cc/skills/crane", "cx/skills/crane");
    assert_eq!(of(&look()), ["skills/crane", "skills/crane/new.sh"]);
    disk.link("../cc/RULES.md", "cx/RULES.md");
    assert_eq!(of(&look()).len(), 3);
}

fn by(through: &str, how: How) -> Option<(String, How)> {
    Some((through.to_owned(), how))
}

#[test]
fn a_file_is_followed_through_every_link() {
    let disk = Disk::new();
    assert_eq!(disk.meets("cc/RULES.md"), None);
    disk.link("../far/one.md", "cx/RULES.md");
    disk.link("two.md", "far/one.md");
    disk.link("../cc/RULES.md", "far/two.md");
    // The end of it, and each link on the way: replacing one changes what is read as well.
    for path in ["cc/RULES.md", "far/one.md", "far/two.md"] {
        assert_eq!(disk.meets(path), by("cx/RULES.md", How::Link), "{path}");
    }
    assert_eq!(disk.meets("cc/OTHER.md"), None);
    assert_eq!(disk.meets("cc/skills/crane/SKILL.md"), None);
}

#[test]
fn a_link_to_nothing_yet_leads_where_the_file_will_be() {
    let disk = Disk::new();
    disk.link("../cc/deep/later.md", "cx/RULES.md");
    for path in ["cc/deep/later.md", "cc/deep", "CC/Deep/Later.md"] {
        if path.starts_with("CC") && !disk.at("CC").exists() {
            continue;
        }
        assert_eq!(disk.meets(path), by("cx/RULES.md", How::Link), "{path}");
    }
    assert_eq!(disk.meets("cc/deep/other.md"), None);
    assert_eq!(disk.meets("cc/later.md"), None);
}

#[test]
fn a_whole_folder_and_one_in_it() {
    let disk = Disk::new();
    disk.link("../cc/skills", "cx/skills");
    let whole = by("cx/skills", How::Link);
    for path in ["cc/skills/crane/SKILL.md", "cc/skills/new", "cc/skills"] {
        assert_eq!(disk.meets(path), whole, "{path}");
    }
    assert_eq!(disk.meets("cc/RULES.md"), None);

    fs::remove_file(disk.at("cx/skills")).unwrap();
    fs::create_dir_all(disk.at("cx/skills/pack")).unwrap();
    disk.link("../../../cc/skills/crane", "cx/skills/pack/crane");
    let one = by("cx/skills/pack/crane", How::Link);
    for path in ["cc/skills/crane/SKILL.md", "cc/skills/crane"] {
        assert_eq!(disk.meets(path), one, "{path}");
    }
    assert_eq!(disk.meets("cc/skills/new"), None);

    // One of ours in between: where it is matters, what it leads to is ours to mind.
    disk.link("../far", "cc/lent");
    disk.link("../../cc/lent", "cx/skills/lent");
    let ours = |path: &Path, _: &Path| path.ends_with("cc/lent");
    let lent = by("cx/skills/lent", How::Link);
    assert_eq!(disk.with("far/note.md", &ours), None);
    assert_eq!(disk.with("cc/lent", &ours), lent);
    assert_eq!(disk.meets("far/note.md"), lent);
}

#[test]
fn one_file_with_two_names() {
    let disk = Disk::new();
    fs::hard_link(disk.at("cc/RULES.md"), disk.at("cx/RULES.md")).unwrap();
    assert_eq!(disk.meets("cc/RULES.md"), by("cx/RULES.md", How::SameFile));
    fs::create_dir_all(disk.at("cx/skills/crane")).unwrap();
    let theirs = disk.at("cx/skills/crane/SKILL.md");
    fs::hard_link(disk.at("cc/skills/crane/SKILL.md"), theirs).unwrap();
    assert_eq!(
        disk.meets("cc/skills/crane/SKILL.md"),
        by("cx/skills/crane/SKILL.md", How::SameFile)
    );
}

#[test]
fn loops_and_what_it_never_reads() {
    let disk = Disk::new();
    disk.link("round.md", "far/round.md");
    disk.link("../far/round.md", "cx/RULES.md");
    fs::create_dir_all(disk.at("cx/skills/.own")).unwrap();
    disk.link("../../../cc/skills", "cx/skills/.own/skills");
    disk.link("..", "cx/skills/up");
    assert_eq!(disk.meets("cc/skills/crane"), None);
    assert_eq!(disk.meets("cc/RULES.md"), None);
}

#[test]
fn an_agent_shares_with_itself_only_what_both_places_declare() {
    let disk = Disk::new();
    disk.link("../cc/RULES.md", "cx/RULES.md");
    let scopes = vec![PathScope::new(disk.at("cx"))
        .file("RULES.md")
        .tree("skills")];
    let reads = Reads::of(&scopes, &[], &|_| true, &|_, _| false);
    let onlooker = Onlooker::new("codex", &disk.at("cx"), scopes, reads);
    let own = BTreeSet::from(["codex"]);
    let other = BTreeSet::from(["claude-code"]);
    let folder = disk.at("cx/skills/new");
    assert_eq!(onlooker.meets(&folder, &own), None);
    let direct = onlooker.meets(&folder, &other).unwrap();
    assert_eq!(direct.how, How::Direct);
    let rules = disk.at("cc/RULES.md");
    assert!(onlooker.meets(&rules, &own).is_some());
    assert!(onlooker.meets(&rules, &other).is_some());
}

/// It is counted as a reader, and nothing is said of a link nobody has seen.
#[test]
fn one_with_too_much_to_look_at_may_read_the_library() {
    let disk = Disk::new();
    let reads = Reads {
        unsure: Some(disk.at("cx/skills")),
        ..Reads::default()
    };
    let known = [Onlooker::new("codex", &disk.at("cx"), Vec::new(), reads)];
    let found = straight(&known, &disk.at("library"), ["skills/crane/run.sh"]);
    let [(_, _, seen)] = &found[..] else {
        panic!("{found:?}");
    };
    assert_eq!(seen.how, How::Unsure);
    let said = effect_straight("Codex", seen, Ahead::Then).detail;
    assert!(
        said.contains("说不准") && said.contains("cx/skills"),
        "{said}"
    );
    assert!(!said.contains("经链接指到"), "{said}");
}
