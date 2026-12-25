//! A landing with a directory that cannot be read or written waits alone, as a whole
//! (docs/m1-interfaces.md §12.34): it says which place is in the way and what helps, the others
//! go on, and the first sync after it was mended brings it up to date.
use super::*;
use std::os::unix::fs::symlink;

/// The instructions of each landing, and where it reads the skill and the note on demand. The
/// last two are in one place.
const LANDINGS: [(&str, &str, &str); 4] = [
    ("claude-code", ".claude/CLAUDE.md", ".claude/skills"),
    ("hermes", ".hermes/SOUL.md", ".hermes/skills"),
    ("codex", ".codex/AGENTS.md", ".agents/skills"),
    ("codex-two", ".codex-two/AGENTS.md", ".agents/skills"),
];
const LINK: &str = "它是一个链接";
const FILE: &str = "这里应该是一个目录，现在是一个文件";
const AWAY: &str = "这个目录现在不在";
const CLOSED: &str = "没有权限读这个目录";
const READ_ONLY: &str = "这个目录现在不能写";
const TWICE: &str = "这个文件在别处还有一个硬链接";

/// Everything in the library says `text` now. It arrives like from another machine: the library
/// the agents read stays where it is until a round moves it.
fn news(lab: &Lab, text: &str) {
    let mut all: Vec<(String, String)> = AGENTS
        .iter()
        .map(|a| {
            let path = format!("notes/{a}-instructions.md");
            (path, format!("# {a}\n\n{text}\n"))
        })
        .collect();
    all.push(("skills/fold/SKILL.md".into(), format!("{SKILL}{text}\n")));
    all.push(("notes/desk.md".into(), format!("{DESK}{text}\n")));
    let all: Vec<(&str, &[u8], bool)> = all
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_bytes(), false))
        .collect();
    let library = lab.library();
    let now = git(&library, &["rev-parse", "HEAD"]);
    let arrived = lab.reviewed_files(&all);
    let staging = lab.config().join("staging");
    git(
        &staging,
        &["update-ref", "refs/continuo/reviewed", &arrived],
    );
    git(&library, &["checkout", "--quiet", "--detach", &now]);
}

fn says(lab: &Lab, path: &str, text: &str) -> bool {
    fs::read_to_string(lab.home.join(path)).is_ok_and(|t| t.contains(text))
}

/// The landings there are.
fn all(lab: &Lab) -> Vec<&'static str> {
    let landings = &lab.ledger()["landings"];
    let there = |t: &&str| landings[*t].is_object();
    LANDINGS
        .map(|(t, ..)| t)
        .into_iter()
        .filter(there)
        .collect()
}

/// Those that read `text` everywhere. Nobody reads it in one place and not in another.
fn told(lab: &Lab, text: &str) -> Vec<&'static str> {
    let mut out = all(lab);
    out.retain(|target| {
        let (_, file, dir) = LANDINGS.iter().find(|(t, ..)| t == target).unwrap();
        let skills = ["fold", "desk"].map(|s| says(lab, &format!("{dir}/{s}/SKILL.md"), text));
        assert_eq!([says(lab, file, text); 2], skills, "{target} {text}");
        skills[0]
    });
    out
}

/// What `targets` read.
fn of(lab: &Lab, targets: &[&str]) -> Files {
    let its = LANDINGS.iter().filter(|(t, ..)| targets.contains(t));
    let dirs: Vec<PathBuf> = its
        .flat_map(|(_, file, dir)| [Path::new(file), Path::new(dir)])
        .map(|p| lab.home.join(p.parent().unwrap()))
        .collect();
    let mut all = files(&natives(lab));
    all.retain(|path, _| dirs.iter().any(|d| path.starts_with(d)));
    all
}

fn names(o: &Value, words: [&str; 2]) {
    let o = o.to_string();
    assert!(words.iter().all(|w| o.contains(w)), "{words:?} in {o}");
}
/// What `sync.status` says about the last round.
fn last_error(lab: &Lab) -> Value {
    lab.ok("sync.status", json!({}))["last_error"].clone()
}
/// The last round says which of `stopped` could not be written and where. Who only waits with
/// one of them says so where it waits.
fn says_who(lab: &Lab, stopped: &[&str], place: [&str; 2]) {
    let last = last_error(lab);
    names(&last["message"], place);
    let rows = last["landings"].as_array().unwrap();
    assert!(!rows.is_empty());
    for (i, row) in rows.iter().enumerate() {
        let same = |r: &&Value| (&r["target"], &r["path"]) == (&row["target"], &row["path"]);
        assert_eq!(rows[i..].iter().filter(same).count(), 1, "{rows:?}");
        let target = row["target"].as_str().unwrap();
        assert!(stopped.contains(&target), "{row}");
        let agent = target.trim_end_matches("-two");
        assert_eq!(row["agent"], agent, "{row}");
        names(row, place);
    }
}

/// While `stopped` cannot be written because of what is at `place`, the other landings take what
/// arrives.
fn waits_alone(lab: &Lab, stopped: &[&str], place: [&str; 2]) {
    round(lab);
    let mut waiting = Vec::new();
    for h in lab.ok("sync.held", json!({}))["held"].as_array().unwrap() {
        let item = h["item"].as_str().unwrap();
        if !stopped.contains(&h["key"]["target"].as_str().unwrap()) {
            accept(lab, item);
            continue;
        }
        assert_eq!(h["class"], "pause", "{h}");
        names(&h["effects"], place);
        let why = &h["unreachable"];
        assert!(stopped.contains(&why["target"].as_str().unwrap()), "{h}");
        names(&why["path"], [place[0]; 2]);
        names(&why["reason"], [place[1]; 2]);
        waiting.push(item.to_owned());
    }
    assert_eq!(held(lab), waiting);
    for target in stopped {
        let its = |i: &&String| i.starts_with(&format!("{target}:"));
        let item = waiting.iter().find(its).unwrap();
        let params = json!({"item": item, "decision": "accept"});
        let e = lab.confirmed("sync.decide", params).0.unwrap_err();
        assert_eq!(e.code, "blocked", "{e}");
        names(&e.details.unwrap()["reason"], place);
    }
    // Nothing moves any more until something changes.
    assert_eq!(round(lab)["apply"]["applied"], json!([]));
    assert_eq!(held(lab), waiting);
    says_who(lab, stopped, place);
}

/// Everybody reads `text`, nothing waits, and there is nothing left to write.
fn all_told(lab: &Lab, text: &str) {
    accept_all(lab);
    assert_eq!(told(lab, text), all(lab));
    assert_eq!(round(lab)["apply"]["applied"], json!([]));
    let status = lab.ok("local.status", json!({}));
    assert_eq!(status["unavailable"], json!([]));
    assert_eq!(last_error(lab), json!(null));
}

/// One thing that can be wrong: `bend` does it, `mend` takes it back.
struct Case<'a> {
    /// Everybody who has that place, or shares one with who has it.
    stopped: &'a [&'a str],
    /// Where it is, and what is said about it.
    place: [&'a str; 2],
    /// Those it shows for before anything is to be written there.
    seen: &'a [&'a str],
    bend: &'a dyn Fn(),
    mend: &'a dyn Fn(),
}

impl Case<'_> {
    fn stops_only_them(&self, lab: &Lab) {
        let [at, why] = self.place;
        let text = format!("News while {at}: {why}");
        println!("{text}");
        let before = of(lab, self.stopped);
        (self.bend)();
        news(lab, &text);
        waits_alone(lab, self.stopped, self.place);
        let mut others = all(lab);
        others.retain(|t| !self.stopped.contains(t));
        assert_eq!(told(lab, &text), others);

        let status = lab.ok("local.status", json!({}));
        let rows = status["unavailable"].as_array().unwrap();
        let shown: BTreeSet<_> = rows.iter().map(|r| r["target"].as_str().unwrap()).collect();
        assert_eq!(shown, self.seen.iter().copied().collect(), "{rows:?}");
        for target in others {
            lab.ok("local.plan", json!({ "target": target }));
        }
        for target in self.stopped {
            let plan = lab.batch("local.plan", json!({ "target": target }));
            let details = plan.unwrap_err().details.unwrap();
            if let Some(row) = rows.iter().find(|r| r["target"] == *target) {
                assert_eq!(row["error"]["details"], details);
                names(&details, self.place);
            }
        }
        (self.mend)();
        same(&of(lab, self.stopped), &before);
        round(lab);
        // Only what asks on every machine still asks.
        let asks = |i: &String| i.ends_with(":skill:fold");
        assert!(held(lab).iter().all(asks), "{:?}", held(lab));
        all_told(lab, &text);
    }
}

fn mode(lab: &Lab, at: &str, mode: u32) {
    let at = lab.home.join(at.trim_start_matches("~/"));
    fs::set_permissions(at, fs::Permissions::from_mode(mode)).unwrap();
}

/// `put(away, here)` puts something else where the directory `at` was.
fn replaced(lab: &Lab, stopped: &[&str], at: &str, why: &str, put: &dyn Fn(&Path, &Path)) {
    let here = lab.home.join(at.trim_start_matches("~/"));
    let away = lab.home.join("away");
    Case {
        stopped,
        place: [at, why],
        seen: stopped,
        bend: &|| {
            fs::rename(&here, &away).unwrap();
            put(&away, &here);
        },
        mend: &|| {
            fs::remove_file(&here).unwrap();
            fs::rename(&away, &here).unwrap();
        },
    }
    .stops_only_them(lab);
}

fn with_mode(lab: &Lab, stopped: &[&str], seen: &[&str], at: &str, bits: u32) {
    let was = fs::metadata(lab.home.join(at.trim_start_matches("~/"))).unwrap();
    Case {
        stopped,
        place: [at, if bits == 0 { CLOSED } else { READ_ONLY }],
        seen,
        bend: &|| mode(lab, at, bits),
        mend: &|| mode(lab, at, was.permissions().mode() & 0o777),
    }
    .stops_only_them(lab);
}

/// [`furnished`], with a second root of Codex: both read `~/.agents/skills`.
fn two_of_codex() -> Lab {
    let lab = furnished();
    fs::create_dir_all(lab.home.join(".codex-two")).unwrap();
    let layout = fs::read_to_string(lab.library().join("layouts/default.toml")).unwrap();
    let two = target("codex-two", "codex", ".codex-two");
    lab.reviewed_edit("layouts/default.toml", format!("{layout}{two}").as_bytes());
    round(&lab);
    apply(&lab, "codex-two");
    lab
}

#[test]
fn a_directory_that_became_a_link_stops_only_its_own_landing() {
    let lab = furnished();
    for (stopped, at) in [
        ("hermes", "~/.hermes/skills"),
        ("codex", "~/.agents/skills"),
        ("codex", "~/.agents"),
        ("hermes", "~/.hermes"),
    ] {
        replaced(&lab, &[stopped], at, LINK, &|away, here| {
            symlink(away, here).unwrap()
        });
    }
}

#[test]
fn a_directory_that_became_a_file_stops_only_its_own_landing() {
    let lab = furnished();
    for (stopped, at) in [
        ("hermes", "~/.hermes"),
        ("hermes", "~/.hermes/skills"),
        ("codex", "~/.agents/skills"),
        ("codex", "~/.codex"),
    ] {
        replaced(&lab, &[stopped], at, FILE, &|_, here| {
            fs::write(here, "mine\n").unwrap()
        });
    }
}

#[test]
fn a_directory_nobody_may_read_stops_only_its_own_landing() {
    let lab = furnished();
    for (stopped, at) in [
        ("hermes", "~/.hermes"),
        ("hermes", "~/.hermes/skills"),
        ("hermes", "~/.hermes/skills/fold"),
        ("codex", "~/.agents/skills"),
        ("codex", "~/.codex"),
    ] {
        with_mode(&lab, &[stopped], &[stopped], at, 0);
    }
}

/// A disk that is away, or a directory somebody moved: nothing of it was taken out by hand.
#[test]
fn a_directory_that_is_not_there_stops_only_its_own_landing() {
    let lab = furnished();
    for (stopped, at) in [
        ("hermes", "~/.hermes"),
        ("hermes", "~/.hermes/skills"),
        ("codex", "~/.agents/skills"),
        ("codex", "~/.agents"),
        ("codex", "~/.codex"),
    ] {
        let here = lab.home.join(at.trim_start_matches("~/"));
        let away = lab.home.join("away");
        Case {
            stopped: &[stopped],
            place: [at, AWAY],
            seen: &[stopped],
            bend: &|| fs::rename(&here, &away).unwrap(),
            mend: &|| {
                assert!(!here.exists(), "nobody made another one there");
                fs::rename(&away, &here).unwrap();
            },
        }
        .stops_only_them(&lab);
    }
}

/// Links into the library that are away with their directory keep the library where it is.
/// Wherever somebody looks, it says so and names the directory, asks for nothing that cannot be
/// decided meanwhile, and goes on with the first sync once the directory is back.
#[test]
fn the_library_says_which_directory_it_waits_for() {
    let lab = furnished();
    for (target, at) in [
        ("claude-code", "~/.claude/skills"),
        ("codex", "~/.agents/skills"),
    ] {
        println!("{at}");
        let here = lab.home.join(at.trim_start_matches("~/"));
        let away = lab.home.join("away");
        fs::rename(&here, &away).unwrap();
        let text = format!("News without {at}");
        news(&lab, &text);
        waits_alone(&lab, &[target], [at, AWAY]);
        let library = || git(&lab.library(), &["rev-parse", "HEAD"]);
        let stays = library();
        round(&lab);
        assert_eq!(library(), stays, "the library waits");

        let whole =
            "指向知识库的技能链接，所以知识库也先停在这台电脑确认过的版本，放回来就一起继续";
        names(&last_error(&lab)["message"], [at, whole]);
        for (method, meanwhile) in [
            ("local.status", "别的内容按现在生效的显示"),
            ("layout.list", "布局按这台电脑确认过的版本列出"),
        ] {
            let back = lab.ok(method, json!({}))["held_back"].clone();
            let next = back["next"].to_string();
            names(&back["next"], [at, whole]);
            names(&back["next"], [meanwhile, "再同步一次就继续"]);
            assert!(!next.contains("sync.decide"), "{method}: {next}");
            let places = back["unreachable"].as_array().unwrap();
            assert_eq!(places.len(), 1, "{method}: {back:#}");
            assert_eq!(places[0]["target"], target);
            assert_eq!(places[0]["path"], at);
        }
        let plan = lab.ok("local.plan", json!({"target": "hermes"}));
        let steps = &plan["manual_steps"];
        names(steps, [at, "再同步一次就继续，不用你决定什么"]);
        assert!(!steps.to_string().contains("等你决定"), "{steps:#}");
        let switch = json!({"layout": "default"});
        let e = lab.batch("layout.preview_switch", switch).unwrap_err();
        assert_eq!(e.code, "blocked", "{e}");
        names(&json!(e.message), [at, "要先处理好这些位置"]);
        let next = &e.details.as_ref().unwrap()["next"];
        assert!(!next.to_string().contains("sync.decide"), "{next}");

        fs::rename(&away, &here).unwrap();
        round(&lab);
        assert_ne!(library(), stays, "it goes on");
        for method in ["local.status", "layout.list"] {
            let answer = lab.ok(method, json!({}));
            assert!(answer["held_back"].is_null(), "{method}: {answer:#}");
        }
        all_told(&lab, &text);
    }
}

/// Two directories are away, and the library waits for the one with links into it alone: only
/// that one is asked for, and the library goes on once it is back.
#[test]
fn the_library_waits_for_no_other_directory() {
    let lab = furnished();
    let [links, copies] = ["~/.claude/skills", "~/.hermes/skills"];
    let here = |at: &str| lab.home.join(at.trim_start_matches("~/"));
    let away = |at: &str| lab.home.join(at.replace(['~', '/'], "-"));
    for at in [links, copies] {
        fs::rename(here(at), away(at)).unwrap();
    }
    news(&lab, "News without two");
    let library = || git(&lab.library(), &["rev-parse", "HEAD"]);
    let stays = library();
    let take = |but: &[&str]| {
        round(&lab);
        for item in held(&lab) {
            if !but.iter().any(|target| item.starts_with(target)) {
                accept(&lab, &item);
            }
        }
    };
    take(&["claude-code:", "hermes:"]);
    round(&lab);
    assert_eq!(library(), stays, "the library waits");
    // The round says both.
    for at in [links, copies] {
        names(&last_error(&lab)["message"], [at, AWAY]);
    }
    let only = |said: &Value| {
        names(said, [links, AWAY]);
        assert!(!said.to_string().contains(".hermes"), "{said}");
    };
    for method in ["local.status", "layout.list"] {
        let back = lab.ok(method, json!({}))["held_back"].clone();
        only(&back["next"]);
        let places = back["unreachable"].as_array().unwrap();
        assert_eq!(places.len(), 1, "{method}: {back:#}");
        assert_eq!(places[0]["path"], links);
        assert_eq!(places[0]["library"], true);
    }
    let switch = json!({"layout": "default"});
    let e = lab.batch("layout.preview_switch", switch).unwrap_err();
    only(&json!(e.message));
    let places = &e.details.unwrap()["unreachable"];
    assert_eq!(places.as_array().unwrap().len(), 1, "{places}");

    fs::rename(away(links), here(links)).unwrap();
    take(&["hermes:"]);
    assert_ne!(library(), stays, "it goes on without the other one");
    assert!(lab.ok("local.status", json!({}))["held_back"].is_null());
    fs::rename(away(copies), here(copies)).unwrap();
    round(&lab);
    all_told(&lab, "News without two");
}

/// What comes back is judged like anything else then: another text was written by hand, and what
/// is missing was taken out by hand.
#[test]
fn what_comes_back_different_was_changed_by_hand() {
    let lab = furnished();
    let here = lab.home.join(".hermes/skills");
    let away = lab.home.join("away");
    fs::rename(&here, &away).unwrap();
    let text = "News while it is away";
    news(&lab, text);
    waits_alone(&lab, &["hermes"], ["~/.hermes/skills", AWAY]);

    let skill = away.join("fold/SKILL.md");
    let mine = fs::read_to_string(&skill).unwrap() + "Mine.\n";
    fs::write(&skill, &mine).unwrap();
    fs::remove_dir_all(away.join("desk")).unwrap();
    fs::rename(&away, &here).unwrap();
    round(&lab);
    let held = lab.ok("sync.held", json!({}))["held"].clone();
    for item in ["hermes:skill:fold", "hermes:on_demand:desk"] {
        let mut all = held.as_array().unwrap().iter();
        let row = all.find(|h| h["item"] == item).expect(item);
        assert!(row["unreachable"].is_null(), "{row}");
        assert!(row["reasons"].to_string().contains("hand_edit"), "{row}");
    }
    assert!(says(&lab, ".hermes/SOUL.md", text));
    assert_eq!(
        fs::read_to_string(here.join("fold/SKILL.md")).unwrap(),
        mine
    );
    assert!(!here.join("desk").exists());
    assert_eq!(last_error(&lab), json!(null));
}

/// It is still read, so it only shows when something is to be written there.
#[test]
fn a_directory_nobody_may_write_stops_only_its_own_landing() {
    let lab = furnished();
    for at in ["~/.hermes", "~/.hermes/skills/fold"] {
        with_mode(&lab, &["hermes"], &[], at, 0o555);
    }
    // Nothing is written in this one while the skills in it change.
    let text = "News below a directory that cannot be written";
    mode(&lab, ".hermes/skills", 0o555);
    news(&lab, text);
    round(&lab);
    all_told(&lab, text);
    mode(&lab, ".hermes/skills", 0o755);
}

/// Two landings that read one place never read different things there: when one cannot go on,
/// both wait, and the other one says for whom.
#[test]
fn landings_that_share_a_place_stop_together() {
    let lab = two_of_codex();
    let both = ["codex", "codex-two"];
    with_mode(&lab, &both, &both, "~/.agents/skills", 0);
    with_mode(&lab, &both, &["codex-two"], "~/.codex-two", 0);
    with_mode(&lab, &both, &[], "~/.codex-two", 0o555);
}

/// Nothing tells before that these cannot be written: locked in the Finder, which can be asked,
/// and a rule of the file system, which only shows when the write fails. What was written until
/// then goes back, and is written again without the landing that has the file.
#[cfg(target_os = "macos")]
#[test]
fn a_file_that_cannot_be_written_stops_only_who_reads_it() {
    let lab = two_of_codex();
    let run = |program: &str, args: &[&str], at: &str| {
        let at = lab.home.join(at.trim_start_matches("~/"));
        let mut command = std::process::Command::new(program);
        assert!(command.args(args).arg(at).status().unwrap().success());
    };
    let locked = "它被锁定了，改不了";
    let failed = "写到这里时失败了";
    let deny = ["+a", "everyone deny delete"];
    let both = ["codex", "codex-two"];
    for (stopped, at, why) in [
        (&["hermes"][..], "~/.hermes/skills/fold/SKILL.md", locked),
        (&["hermes"][..], "~/.hermes/skills/fold/SKILL.md", failed),
        (&both[..], "~/.agents/skills/desk/SKILL.md", failed),
    ] {
        Case {
            stopped,
            place: [at, why],
            seen: &[],
            bend: &|| match why == locked {
                true => run("/usr/bin/chflags", &["uchg"], at),
                false => run("/bin/chmod", &deny, at),
            },
            mend: &|| match why == locked {
                true => run("/usr/bin/chflags", &["nouchg"], at),
                false => run("/bin/chmod", &["-N"], at),
            },
        }
        .stops_only_them(&lab);
    }
}

/// Another name of the same file elsewhere: writing one of them leaves the other as it was.
#[test]
fn a_file_with_another_name_stops_only_who_reads_it() {
    let lab = two_of_codex();
    let both = ["codex", "codex-two"];
    let other = lab.home.join("another-name.md");
    for (stopped, at) in [
        (&["hermes"][..], "~/.hermes/SOUL.md"),
        (&["hermes"][..], "~/.hermes/skills/fold/SKILL.md"),
        (&both[..], "~/.agents/skills/desk/SKILL.md"),
    ] {
        let here = lab.home.join(at.trim_start_matches("~/"));
        Case {
            stopped,
            place: [at, TWICE],
            seen: &[],
            bend: &|| fs::hard_link(&here, &other).unwrap(),
            mend: &|| fs::remove_file(&other).unwrap(),
        }
        .stops_only_them(&lab);
    }
    // Nothing is new for the landing, so nothing waits.
    fs::hard_link(lab.home.join(".hermes/SOUL.md"), &other).unwrap();
    round(&lab);
    assert_eq!(held(&lab), Vec::<String>::new());
    assert_eq!(last_error(&lab), json!(null));
}

/// Entries leave the library while the directory they are in is a link: nobody follows it, the
/// others lose them, and they are taken away there once the directory is back.
#[test]
fn what_leaves_the_library_meanwhile_is_taken_away_later() {
    for (stopped, at) in [
        ("hermes", "~/.hermes/skills"),
        ("claude-code", "~/.claude/skills"),
    ] {
        println!("{at}");
        let lab = furnished();
        let here = lab.home.join(at.trim_start_matches("~/"));
        let away = lab.home.join("away");
        fs::rename(&here, &away).unwrap();
        symlink(&away, &here).unwrap();
        uses(&lab, "");
        waits_alone(&lab, &[stopped], [at, LINK]);
        for (i, target) in AGENTS.iter().enumerate() {
            let there = exists(&lab, &format!("{}/fold", ROOTS[i]));
            assert_eq!(there, *target == stopped, "{target}");
        }
        // What comes after it arrives, too.
        let text = "# codex\n\nLater.\n";
        lab.reviewed_files(&[("notes/codex-instructions.md", text.as_bytes(), false)]);
        round(&lab);
        assert!(says(&lab, ".codex/AGENTS.md", "Later."));

        fs::remove_file(&here).unwrap();
        fs::rename(&away, &here).unwrap();
        round(&lab);
        accept_all(&lab);
        assert!(!here.join("fold").exists());
        assert_eq!(last_error(&lab), json!(null));
        lab.sentinel_intact();
    }
}

/// A landing leaves the layout, or its directory, while nobody may read what it had there. That
/// holds nobody up, and it is taken away once it can be read.
#[test]
fn a_landing_leaves_a_closed_directory() {
    for moves in [false, true] {
        for shut in ["~/.hermes/skills", "~/.hermes"] {
            println!("moves: {moves}, {shut}");
            let lab = furnished();
            let mut after = target("claude-code", "claude-code", ".claude");
            after += &target("codex", "codex", ".codex");
            if moves {
                fs::create_dir_all(lab.home.join(".hermes-two")).unwrap();
                fs::write(lab.home.join(".hermes-two/config.yaml"), "model: other\n").unwrap();
                after += &(target("hermes", "hermes", ".hermes-two") + "install = \"copy\"\n");
            }
            layouts(&lab, "after", &after);
            round(&lab);
            let was = fs::metadata(lab.home.join(shut.trim_start_matches("~/"))).unwrap();
            mode(&lab, shut, 0);
            let preview = lab.ok("layout.preview_switch", json!({ "layout": "after" }));
            let params = json!({"layout": "after", "plan": preview["digest"]});
            let done = does(&lab, "layout.select", params);
            assert!(done["apply"]["error"].is_null(), "{done}");

            let text = "Meanwhile";
            news(&lab, text);
            round(&lab);
            // The first change after a switch is accepted once for each landing.
            let others = |i: &String| !i.starts_with("hermes:");
            while let Some(item) = held(&lab).into_iter().find(others) {
                accept(&lab, &item);
            }
            for (target, file, dir) in &LANDINGS[..1] {
                assert!(says(&lab, file, text), "{target}");
                assert!(says(&lab, &format!("{dir}/fold/SKILL.md"), text));
            }
            let status = lab.ok("local.status", json!({}));
            says_who(&lab, &["hermes"], [shut, CLOSED]);
            let kept = |status: &Value| status["left"].as_array().unwrap().len();
            assert_eq!(kept(&status), usize::from(!moves));
            // What can be read goes when the person accepts it; what cannot stays on record.
            let item = held(&lab)[0].clone();
            let params = json!({"item": item, "decision": "accept"});
            let (left, _) = lab.confirmed("sync.decide", params);
            match (shut, moves) {
                ("~/.hermes/skills", _) => {
                    left.unwrap();
                    assert!(!says(&lab, ".hermes/SOUL.md", "continuo:start"));
                    assert_eq!(kept(&lab.ok("local.status", json!({}))), 1);
                }
                (_, false) => names(&json!(left.unwrap_err().details), [shut, CLOSED]),
                // Its version is read there as well.
                (_, true) => assert_eq!(left.unwrap_err().code, "blocked"),
            }
            for target in ["claude-code", "codex"] {
                lab.ok("local.plan", json!({ "target": target }));
                does(&lab, "local.apply", json!({ "target": target }));
            }
            let bits = was.permissions().mode() & 0o777;
            mode(&lab, shut, bits);
            round(&lab);
            accept_all(&lab);
            if exists(&lab, ".hermes/skills/fold") {
                does(&lab, "local.apply", json!({ "target": "hermes" }));
            }
            assert!(!exists(&lab, ".hermes/skills/fold"));
            assert_eq!(exists(&lab, ".hermes-two/skills/fold"), moves);
            assert_eq!(lab.ok("local.status", json!({}))["left"], json!([]));
            lab.sentinel_intact();
        }
    }
}

/// A landing leaves the layout while what it wrote in is not there: that is the way out for who
/// does not have it any more. What was in it stays on record, and goes when it is there again and
/// the person says so.
#[test]
fn a_landing_leaves_a_directory_that_is_not_there() {
    leaves_what_is_away(false);
}

/// The same for one that goes to another configuration root.
#[test]
fn a_landing_moves_from_a_directory_that_is_not_there() {
    leaves_what_is_away(true);
}

fn leaves_what_is_away(moves: bool) {
    for gone in [".hermes/skills", ".hermes"] {
        println!("{gone}");
        let lab = furnished();
        let mut after = target("claude-code", "claude-code", ".claude");
        after += &target("codex", "codex", ".codex");
        if moves {
            fs::create_dir_all(lab.home.join(".hermes-two")).unwrap();
            fs::write(lab.home.join(".hermes-two/config.yaml"), "model: other\n").unwrap();
            after += &(target("hermes", "hermes", ".hermes-two") + "install = \"copy\"\n");
        }
        layouts(&lab, "after", &after);
        round(&lab);
        let (here, away) = (lab.home.join(gone), lab.home.join("away"));
        let kept = of(&lab, &["hermes"]);
        fs::rename(&here, &away).unwrap();
        // Hermes installs its program in there as well; this one is somewhere else.
        let program = lab.home.join(".local/bin/hermes");
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::write(&program, "#!/bin/sh\necho 'Hermes Agent v0.22.5'\n").unwrap();
        mode(&lab, ".local/bin/hermes", 0o755);

        let preview = lab.ok("layout.preview_switch", json!({ "layout": "after" }));
        let params = json!({"layout": "after", "plan": preview["digest"]});
        let done = does(&lab, "layout.select", params);
        assert!(done["apply"]["error"].is_null(), "{done}");
        let text = "Meanwhile";
        news(&lab, text);
        round(&lab);
        accept_all(&lab);
        round(&lab);
        for (target, file, dir) in &LANDINGS[..1] {
            assert!(says(&lab, file, text), "{target}");
            assert!(says(&lab, &format!("{dir}/fold/SKILL.md"), text));
        }
        assert_eq!(says(&lab, ".hermes-two/SOUL.md", text), moves);
        assert!(!here.exists());
        let status = lab.ok("local.status", json!({}));
        let left = status["left"].as_array().unwrap();
        assert_eq!(left.len(), 1, "{left:?}");
        names(&left[0], [here.to_str().unwrap(), "这个目录不在"]);
        assert_eq!(last_error(&lab), json!(null));

        fs::rename(&away, &here).unwrap();
        if gone == ".hermes" {
            same(&of(&lab, &["hermes"]), &kept);
        }
        round(&lab);
        assert_eq!(held(&lab), Vec::<String>::new());
        does(&lab, "local.apply", json!({ "target": "hermes" }));
        assert!(!exists(&lab, ".hermes/skills/fold"));
        assert!(!says(&lab, ".hermes/SOUL.md", "continuo:start"));
        assert_eq!(exists(&lab, ".hermes-two/skills/fold"), moves);
        assert_eq!(lab.ok("local.status", json!({}))["left"], json!([]));
        lab.sentinel_intact();
    }
}

/// Looking for agents finds the others, and says which place cannot be looked at.
#[test]
fn a_scan_names_what_it_cannot_look_at() {
    let lab = furnished();
    let agents = |scan: &Value| -> Vec<String> {
        let all = scan["instances"].as_array().unwrap().iter();
        all.map(|i| i["agent"].as_str().unwrap().to_owned())
            .collect()
    };
    let scan = lab.ok("local.scan", json!({}));
    assert_eq!(agents(&scan), AGENTS);
    assert!(scan["unreachable"].is_null());
    let here = lab.home.join(".hermes");
    let away = lab.home.join("away");
    let looks = |why: &str| {
        let scan = lab.ok("local.scan", json!({}));
        assert_eq!(agents(&scan), &AGENTS[..2]);
        let rows = scan["unreachable"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(
            (&rows[0]["agent"], &rows[0]["path"]),
            (&json!("hermes"), &json!("~/.hermes"))
        );
        names(&rows[0], ["~/.hermes", why]);
        let listed = lab.ok("adapter.list", json!({}));
        assert!(listed.to_string().contains("claude-code"));
    };
    fs::rename(&here, &away).unwrap();
    symlink(&away, &here).unwrap();
    looks(LINK);
    fs::remove_file(&here).unwrap();
    fs::write(&here, "mine\n").unwrap();
    looks(FILE);
    fs::remove_file(&here).unwrap();
    fs::rename(&away, &here).unwrap();
    mode(&lab, ".hermes", 0);
    looks(CLOSED);
    mode(&lab, ".hermes", 0o755);
    assert_eq!(agents(&lab.ok("local.scan", json!({}))), AGENTS);
}

/// The person asks for a write in such a place: it is refused for the same reason, and nobody's
/// files move, not even those that could be written.
#[test]
fn a_write_that_is_asked_for_is_refused_whole() {
    let lab = furnished();
    let refused = |method: &str, params: &Value, code: &str, [at, why]: [&str; 2]| {
        let before = files(&natives(&lab));
        mode(&lab, ".hermes", 0o555);
        let e = lab.confirmed(method, params.clone()).0.unwrap_err();
        assert_eq!(e.code, code, "{method}: {e}");
        let details = e.details.unwrap();
        assert_eq!(details["target"], "hermes", "{method}: {details}");
        assert_eq!(details["rolled_back"] == true, code == "io_error");
        names(&details, [at, why]);
        mode(&lab, ".hermes", 0o755);
        same(&files(&natives(&lab)), &before);
        assert_eq!(held(&lab), Vec::<String>::new());
        does(&lab, method, params.clone())
    };
    // Hermes was written last. A rollback only finds out while it writes, and gives back at once
    // what it had written.
    let hermes = |lab: &Lab| fs::read_to_string(lab.home.join(".hermes/SOUL.md")).unwrap();
    let written = hermes(&lab);
    refused(
        "local.rollback",
        &json!({}),
        "io_error",
        ["~/.hermes/", "写到这里时失败了"],
    );
    assert_ne!(hermes(&lab), written);
    refused(
        "local.apply",
        &json!({ "target": "hermes" }),
        "blocked",
        ["~/.hermes", READ_ONLY],
    );
    assert_eq!(hermes(&lab), written);

    let text = "News to be undone";
    news(&lab, text);
    let record = round(&lab)["apply"]["record"].clone();
    all_told(&lab, text);
    let undo = json!({ "record": record });
    refused(
        "sync.undo_apply",
        &undo,
        "blocked",
        ["~/.hermes", READ_ONLY],
    );
    for (target, file, _) in &LANDINGS[..3] {
        assert!(!says(&lab, file, text), "{target}");
    }
}

/// A skill directory that became a link has a link into the library behind it, and Continuo does
/// not follow it to change that one: the library waits for it like for one that is away. Every
/// place it waits for is named, once, and no other; the library goes on when those are mended.
#[test]
fn the_library_waits_for_a_directory_that_became_a_link() {
    let [claude, codex, hermes] = ["~/.claude/skills", "~/.agents/skills", "~/.hermes/skills"];
    let lab = furnished();
    let here = |at: &str| lab.home.join(at.trim_start_matches("~/"));
    let away = |at: &str| lab.home.join(at.replace(['~', '/'], "-"));
    let library = || git(&lab.library(), &["rev-parse", "HEAD"]);
    // What became of each, and whether the library waits for it.
    for bent in [
        [(codex, "link", true), (hermes, "gone", false)],
        [(codex, "link", true), (claude, "gone", true)],
        [(codex, "link", true), (claude, "link", true)],
        [(codex, "gone", true), (claude, "link", true)],
    ] {
        println!("{bent:?}");
        for (at, how, _) in bent {
            fs::rename(here(at), away(at)).unwrap();
            if how == "link" {
                symlink(away(at), here(at)).unwrap();
            }
        }
        let text = format!("News with {bent:?}").replace('"', "");
        news(&lab, &text);
        let stays = library();
        round(&lab);
        accept_the_rest(&lab);
        round(&lab);
        assert_eq!(library(), stays, "the library waits");
        for (at, ..) in bent {
            names(&last_error(&lab)["message"], [at, at]);
        }

        let only = |said: &str| {
            for (at, _, waits) in bent {
                assert_eq!(said.contains(at), waits, "{at}: {said}");
            }
            assert!(!said.contains("等你决定"), "{said}");
        };
        for method in ["local.status", "layout.list"] {
            let back = lab.ok(method, json!({}))["held_back"].clone();
            let rows = |of: &str| back[of].as_array().cloned().unwrap_or_default();
            let mut all = Vec::new();
            for place in rows("unreachable") {
                assert_eq!(place["library"], true, "{method}: {place:#}");
                all.push(place["path"].as_str().unwrap().to_owned());
            }
            all.extend(rows("links").iter().map(|l| {
                let dir = Path::new(l["path"].as_str().unwrap()).parent().unwrap();
                let home = lab.home.canonicalize().unwrap();
                format!("~/{}", dir.strip_prefix(home).unwrap().display())
            }));
            all.sort();
            let mut want: Vec<_> = bent.iter().filter(|b| b.2).map(|b| b.0).collect();
            want.sort();
            assert_eq!(all, want, "{method}: {back:#}");
        }
        let switch = json!({"layout": "default"});
        let e = lab.batch("layout.preview_switch", switch).unwrap_err();
        only(&e.message);
        for (at, how, _) in bent.into_iter().filter(|b| b.2) {
            let ways = match how {
                "link" => ["换回原来的目录", "原来的目录放回来"],
                _ => ["把它放回来", "放回来就一起继续"],
            };
            let said = ways.iter().any(|way| e.message.contains(way));
            assert!(said, "{at}: {e}");
        }

        // Only what is named is mended.
        let back = |at: &str| {
            let _ = fs::remove_file(here(at));
            fs::rename(away(at), here(at)).unwrap();
        };
        for (at, ..) in bent.into_iter().filter(|b| b.2) {
            back(at);
        }
        round(&lab);
        accept_the_rest(&lab);
        round(&lab);
        assert_ne!(library(), stays, "it goes on");
        let held_back = lab.ok("local.status", json!({}))["held_back"].clone();
        assert!(held_back.is_null(), "{held_back:#}");
        for (at, ..) in bent.into_iter().filter(|b| !b.2) {
            back(at);
        }
        round(&lab);
        all_told(&lab, &text);
    }
}

/// Decides everything a person can decide on now.
fn accept_the_rest(lab: &Lab) {
    loop {
        let all = lab.ok("sync.held", json!({}));
        let all = all["held"].as_array().unwrap();
        let next = all.iter().find(|h| h["unreachable"].is_null());
        let Some(item) = next else { break };
        accept(lab, item["item"].as_str().unwrap());
    }
}

/// A link nobody can look at because of what is in the place of its directory: the message is
/// about the directory, and does not ask to delete something that is not there.
#[test]
fn what_is_to_mend_is_where_the_directory_was() {
    let lab = furnished();
    let at = "~/.claude/skills";
    let here = lab.home.join(".claude/skills");
    let away = lab.home.join("away");
    for why in [FILE, CLOSED] {
        let was = fs::metadata(&here).unwrap().permissions().mode() & 0o777;
        if why == FILE {
            fs::rename(&here, &away).unwrap();
            fs::write(&here, "mine\n").unwrap();
        } else {
            mode(&lab, ".claude/skills", 0);
        }
        let text = format!("News, {}", if why == FILE { "a file" } else { "closed" });
        news(&lab, &text);
        round(&lab);
        accept_the_rest(&lab);
        round(&lab);
        let back = lab.ok("local.status", json!({}))["held_back"].clone();
        // Once, by its link or as a place nobody can look into.
        let rows = |of: &str| back[of].as_array().cloned().unwrap_or_default();
        let (row, next) = match (&rows("links")[..], &rows("unreachable")[..]) {
            ([one], []) => (one.clone(), one["next"].clone()),
            ([], [one]) => (one.clone(), one["reason"].clone()),
            _ => panic!("{why}: {back:#}"),
        };
        names(&row, [at, why]);
        let next = next.as_str().unwrap();
        assert!(!next.contains("fold") && !next.contains("删掉"), "{next}");
        let switch = json!({"layout": "default"});
        let e = lab.batch("layout.preview_switch", switch).unwrap_err();
        names(&json!(e.message), [at, why]);

        if why == FILE {
            fs::remove_file(&here).unwrap();
            fs::rename(&away, &here).unwrap();
        } else {
            mode(&lab, ".claude/skills", was);
        }
        round(&lab);
        all_told(&lab, &text);
    }
}
