//! A secret has a new value in the library and is not released again yet. The person is faster
//! and writes the new value into the file by hand: it is what the connection uses now, so it is
//! looked for like one that was released, and it can be released where it stands. The same goes
//! for a new value this device keeps and nobody published yet.
use super::{
    by_hand::lose_copies,
    known::{at, draft, publish, renew},
    taken_back::*,
    *,
};
use tempfile::TempDir;

const NEW: &str = "second-made-up-value";

/// One of the three formats: its file, the landing the connection was released to, and one that
/// comes to read the file without having the connection.
#[derive(Clone, Copy)]
struct Kind {
    file: &'static str,
    old: &'static str,
    new: &'static str,
    all: &'static str,
}
const TOML: Kind = Kind {
    file: CONFIG,
    old: "codex/work",
    new: "codex/spare",
    all: "mcp_servers",
};
const JSON: Kind = Kind {
    file: ACCOUNT,
    old: "claude-code-work",
    new: "claude-code-desk",
    all: "mcpServers",
};
const YAML: Kind = Kind {
    file: FILES[3],
    old: "hermes-work",
    new: "hermes-desk",
    all: "mcp_servers",
};

/// Where the person writes it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    /// Over the old value.
    There,
    /// The same, and the connection gets another name.
    Renamed,
    /// In another setting; the old value stays.
    Beside,
}

/// The whole home, to begin again from. Directories stay the ones they are: this machine
/// approved its repository by that, too.
pub(super) struct Kept(TempDir);
impl Kept {
    pub(super) fn of(desk: &Desk) -> Self {
        let kept = tempfile::tempdir().unwrap();
        same(&desk.d.home, kept.path());
        Self(kept)
    }
    pub(super) fn back(&self, desk: &Desk) {
        same(self.0.path(), &desk.d.home);
    }
}

/// Makes `to` say what `from` says; what is the same already is not touched.
fn same(from: &Path, to: &Path) {
    let names = |dir: &Path| -> BTreeSet<_> {
        let all = fs::read_dir(dir).unwrap();
        all.map(|e| e.unwrap().file_name()).collect()
    };
    let (new, old) = (names(from), names(to));
    for name in old.union(&new) {
        let (from, to) = (from.join(name), to.join(name));
        let kind = |path: &Path| fs::symlink_metadata(path).ok().map(|m| m.file_type());
        let (new, old) = (kind(&from), kind(&to));
        if old.is_some() && old != new {
            match old.unwrap().is_dir() {
                true => fs::remove_dir_all(&to).unwrap(),
                false => fs::remove_file(&to).unwrap(),
            }
        }
        let Some(new) = new else { continue };
        if new.is_dir() {
            fs::create_dir_all(&to).unwrap();
            same(&from, &to);
            let mode = fs::metadata(&from).unwrap().permissions();
            fs::set_permissions(&to, mode).unwrap();
        } else if new.is_symlink() {
            let link = fs::read_link(&from).unwrap();
            if fs::read_link(&to).ok().as_ref() != Some(&link) {
                let _ = fs::remove_file(&to);
                std::os::unix::fs::symlink(link, &to).unwrap();
            }
        } else if new.is_file() {
            let whole = |path: &Path| {
                let mode = fs::metadata(path).ok()?.permissions();
                Some((mode, fs::read(path).ok()?))
            };
            if whole(&from) != whole(&to) {
                let _ = fs::remove_file(&to);
                fs::copy(&from, &to).unwrap();
            }
        }
    }
}

impl Kind {
    fn edit(self, text: &str, place: Place) -> String {
        assert_eq!(text.matches(PRIVATE).count(), 1, "{text}");
        let new = match place {
            Place::There => text.replace(PRIVATE, NEW),
            Place::Renamed => {
                let (old, new) = match self.all == JSON.all {
                    true => ("\"press\": {", "\"mine\": {"),
                    false if self.file == CONFIG => ("mcp_servers.press", "mcp_servers.mine"),
                    false => ("press:", "mine:"),
                };
                assert!(text.contains(old), "{text}");
                text.replace(PRIVATE, NEW).replace(old, new)
            }
            Place::Beside => self.beside(text, NEW),
        };
        assert_eq!(new.matches(NEW).count(), 1, "{new}");
        new
    }

    /// `value` in another setting as well, on a line that says `keep`.
    fn beside(self, text: &str, value: &str) -> String {
        if self.all == JSON.all {
            let more = format!("{{\n  \"desk0\": {{\"keep\": \"{value}\"}},");
            return text.replacen('{', &more, 1);
        }
        match self.file == CONFIG {
            true => format!("{text}\n[desk0]\nkeep = \"{value}\"\n"),
            false => format!("{text}\ndesk0:\n  keep: {value}\n"),
        }
    }

    /// `press` is for the one landing alone: who comes to read its file has nothing of its own
    /// to write there, so an edit by hand stops nobody.
    fn desk(self) -> Desk {
        match self.file == CONFIG {
            true => solo(),
            false => alone(|targets| self.landing(targets)["set"] = toml_edit::value("solo")),
        }
    }

    fn landing(self, targets: &mut toml_edit::ArrayOfTables) -> &mut toml_edit::Table {
        let mut all = targets.iter_mut();
        all.find(|t| t["id"].as_str() == Some(self.old)).unwrap()
    }

    /// `new` reads the file from now on, not applied yet.
    fn newcomer(self, desk: &Desk) {
        if self.file == CONFIG {
            return desk.spare();
        }
        desk.layout(|text| {
            let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
            let mine = self.landing(doc["targets"].as_array_of_tables_mut().unwrap());
            mine["id"] = toml_edit::value(self.new);
            mine["set"] = toml_edit::value("spare");
            doc.to_string()
        });
    }

    fn revoke(self, desk: &Desk) -> (Result<Value>, String) {
        desk.asked();
        let params = json!({"target": self.old, "id": desk.press, "entry": "press"});
        let done = desk.call("secret.revoke", params);
        let asked = desk.asked().pop().map(|a| a.summary.join("\n"));
        (done, asked.unwrap_or_default())
    }

    /// The new reader is stopped by the look for the value.
    fn waits(self, desk: &Desk, line: &str, case: &str) {
        let before = desk.text(self.file);
        let e = desk.call("local.apply", json!({ "target": self.new }));
        let e = e.map_err(|e| format!("{e}")).expect_err(case);
        says(&e, &["「press」", self.new, line, "先不让它加进来"]);
        assert_eq!(desk.text(self.file), before, "{case}");
    }

    fn write(self, desk: &Desk, text: &str) {
        fs::write(desk.d.home.join(self.file), text).unwrap();
    }
}

fn line(text: &str) -> String {
    let at = text.lines().position(|l| l.contains(NEW)).unwrap() + 1;
    format!("第 {at} 行")
}

/// The line of the released value in another setting ([`Kind::beside`]).
fn copy(text: &str) -> String {
    let mut lines = text.lines();
    let at = lines.position(|l| l.contains("keep") && l.contains(PRIVATE));
    format!("第 {} 行", at.unwrap() + 1)
}

/// `copies`: this machine still has what it kept of the release. `published`: the library has
/// the new value, not just this device.
fn by_hand(kind: Kind, copies: bool, published: bool) {
    let desk = kind.desk();
    desk.release(kind.old, "press");
    draft(&desk, "press", NEW);
    if published {
        publish(&desk);
    }
    let start = Kept::of(&desk);
    let handle = format!("${{secret:{}}}", desk.press);
    for place in [Place::There, Place::Renamed, Place::Beside] {
        let case = format!("{} {place:?} {copies} {published}", kind.file);
        println!("{case}");
        start.back(&desk);
        let edited = kind.edit(&desk.text(kind.file), place);
        kind.write(&desk, &edited);
        if !copies {
            assert!(lose_copies(&desk.d.home) > 0);
        }
        let written = Kept::of(&desk);
        let at = line(&edited);
        // Not so well known: it could have been the person's before.
        let guess = !copies && place != Place::There;

        let (state, said) = row(&desk, kind.old, "press");
        if place == Place::Beside && !published {
            // The release still counts: what is somewhere else is told where it matters.
            assert_eq!((state, said), ("granted".into(), "".into()), "{case}");
        } else {
            assert_ne!(state, "pending", "{case}: {said}");
            says(&said, &["「press」", kind.file, &at, "再允许一次"]);
            for words in ["还没发布的新值", "secret.publish"] {
                assert_eq!(said.contains(words), !published, "{case}: {said}");
            }
            if !guess {
                says(&said, &["secret.revoke"]);
            }
            says(&steps(&desk, kind.old), &["「press」", &at]);
        }

        kind.newcomer(&desk);
        kind.waits(&desk, &at, &case);

        written.back(&desk);
        let (done, asked) = kind.revoke(&desk);
        match (place, guess) {
            (Place::Beside, _) => {
                let e = done.map_err(|e| e.to_string()).expect_err(&case);
                says(&e, &[&at, "删掉"]);
                assert_eq!(desk.text(kind.file), edited, "{case}");
                kind.write(&desk, &edited.replace(NEW, ""));
                let (done, asked) = kind.revoke(&desk);
                done.unwrap();
                says(&asked, &["密钥不再留在这个文件里"]);
            }
            (_, true) => {
                let e = done.map_err(|e| e.to_string()).expect_err(&case);
                says(&e, &[&at, "分不清是不是你原来就有的"]);
                assert_eq!(desk.text(kind.file), edited, "{case}");
                continue;
            }
            _ => {
                done.unwrap_or_else(|e| panic!("{case}: {e}"));
                says(&asked, &[&at, "换回它的名字"]);
                // The person wrote the value and nothing else of it.
                assert!(!asked.contains("不是 Continuo 写的"), "{case}: {asked}");
                assert_eq!(desk.text(kind.file), edited.replace(NEW, &handle));
            }
        }
        let clean = desk.text(kind.file);
        assert!(!clean.contains(NEW) && !clean.contains(PRIVATE), "{case}");
        assert_eq!(row(&desk, kind.old, "press").0, "pending", "{case}");

        // Released again where it stands.
        written.back(&desk);
        if place == Place::Renamed {
            continue;
        }
        if !published {
            // Before it is published a release writes what the library has.
            desk.asked();
            desk.release(kind.old, "press");
            let asked = desk.asked()[0].summary.join("\n");
            let there = place == Place::There;
            assert_eq!(asked.contains("还没发布的新值"), there, "{case}: {asked}");
            let text = desk.text(kind.file);
            assert_eq!(text.matches(PRIVATE).count(), 1, "{case}: {text}");
            assert_eq!(text.contains(NEW), !there, "{case}: {text}");
            written.back(&desk);
            publish(&desk);
        }
        desk.release(kind.old, "press");
        let text = desk.text(kind.file);
        assert!(!text.contains(PRIVATE), "{case}: {text}");
        assert_eq!(row(&desk, kind.old, "press"), ("granted".into(), "".into()));
        match place {
            Place::There => assert_eq!(text, edited, "{case}"),
            // What was put there after the first release is none of the person's own.
            _ => {
                assert_eq!(text.matches(NEW).count(), 2, "{case}: {text}");
                let extra = |l: &str| l.contains("keep") && l.contains(NEW);
                let at = text.lines().position(extra).unwrap() + 1;
                let at = format!("第 {at} 行");
                if copies {
                    kind.newcomer(&desk);
                    kind.waits(&desk, &at, &case);
                }
            }
        }
    }
}

#[test]
fn a_new_value_written_by_hand_is_found_in_toml() {
    by_hand(TOML, true, true);
}

#[test]
fn it_is_found_without_the_copies_in_toml() {
    by_hand(TOML, false, true);
}

#[test]
fn a_new_value_written_by_hand_is_found_in_json() {
    by_hand(JSON, true, true);
}

#[test]
fn it_is_found_without_the_copies_in_json() {
    by_hand(JSON, false, true);
}

#[test]
fn a_new_value_written_by_hand_is_found_in_yaml() {
    by_hand(YAML, true, true);
}

#[test]
fn it_is_found_without_the_copies_in_yaml() {
    by_hand(YAML, false, true);
}

#[test]
fn a_value_that_is_not_published_yet_is_found_in_toml() {
    by_hand(TOML, true, false);
}

#[test]
fn a_value_that_is_not_published_yet_is_found_in_json() {
    by_hand(JSON, true, false);
}

#[test]
fn a_value_that_is_not_published_yet_is_found_in_yaml() {
    by_hand(YAML, true, false);
}

#[test]
fn a_value_that_is_not_published_yet_is_found_without_the_copies() {
    by_hand(TOML, false, false);
}

/// A new value is kept here and nobody touched the file: with or without the copies of the
/// release, and whether this device can open the new value now or not.
fn untouched(kind: Kind) {
    let desk = kind.desk();
    desk.release(kind.old, "press");
    draft(&desk, "press", NEW);
    let start = Kept::of(&desk);
    let whole = desk.text(kind.file);
    let handle = format!("${{secret:{}}}", desk.press);
    for (copies, opens) in [(true, true), (true, false), (false, true), (false, false)] {
        let case = format!("{} {copies} {opens}", kind.file);
        println!("{case}");
        start.back(&desk);
        if !copies {
            assert!(lose_copies(&desk.d.home) > 0);
        }
        if !opens {
            fs::remove_file(desk.d.home.join(".config/continuo/keys/device.key")).unwrap();
        }
        let now = Kept::of(&desk);
        let granted = ("granted".into(), String::new());
        assert_eq!(row(&desk, kind.old, "press"), granted, "{case}");

        kind.newcomer(&desk);
        match opens {
            true => {
                desk.ok("local.apply", json!({ "target": kind.new }));
                assert!(!desk.text(kind.file).contains(PRIVATE), "{case}");
            }
            // Somebody may have written the one nobody can open.
            false => kind.waits(&desk, "说不准", &case),
        }

        now.back(&desk);
        let (done, asked) = kind.revoke(&desk);
        done.unwrap_or_else(|e| panic!("{case}: {e}"));
        let gone = asked.contains("密钥不再留在这个文件里");
        assert_eq!(gone, opens, "{case}: {asked}");
        assert_eq!(asked.contains("请自己打开这个文件"), !opens, "{asked}");
        assert_eq!(desk.text(kind.file), whole.replace(PRIVATE, &handle));
    }
}

#[test]
fn a_new_value_nobody_wrote_stops_nothing_in_toml() {
    untouched(TOML);
}

#[test]
fn a_new_value_nobody_wrote_stops_nothing_in_json() {
    untouched(JSON);
}

#[test]
fn a_new_value_nobody_wrote_stops_nothing_in_yaml() {
    untouched(YAML);
}

/// The new value is a word like any other, and the file has it where it is none: the person is
/// told that it is their new value, not to delete what is no secret, and another one helps.
#[test]
fn a_new_value_like_any_other_word_is_what_is_in_the_way() {
    let desk = solo();
    desk.release("codex/work", "press");
    let whole = desk.text(CONFIG);
    let start = Kept::of(&desk);
    for word in ["paper", "a"] {
        start.back(&desk);
        draft(&desk, "press", word);
        let way = ["「press」", "还没发布的新值", "太短或太常见", "secret.set"];
        let (done, _) = TOML.revoke(&desk);
        let e = done.unwrap_err().message;
        says(&e, &way);
        assert!(!e.contains("另有一份同样的内容"), "{e}");
        let there = Kept::of(&desk);
        desk.spare();
        let e = desk.call("local.apply", json!({"target": "codex/spare"}));
        let e = e.unwrap_err().message;
        says(&e, &way);
        assert!(!e.contains("另有一份同样的内容"), "{e}");
        assert_eq!(desk.text(CONFIG), whole);
        // The same once the connection was edited as well.
        there.back(&desk);
        let edited = whole.replace("press.paper.invalid/mcp", "press.paper.invalid/mine");
        TOML.write(&desk, &edited);
        let (_, said) = row(&desk, "codex/work", "press");
        says(&said, &way);

        // As it says.
        there.back(&desk);
        draft(&desk, "press", NEW);
        let (done, asked) = TOML.revoke(&desk);
        done.unwrap();
        says(&asked, &["密钥不再留在这个文件里"]);
        assert!(!desk.text(CONFIG).contains(PRIVATE));
    }
}

/// The value was taken out of the connection by hand, and another setting says what the short new
/// value says: that word is not replaced by the name of the secret.
#[test]
fn a_short_new_value_is_not_taken_out_of_another_setting() {
    let desk = solo();
    desk.release("codex/work", "press");
    draft(&desk, "press", "plum");
    let edited = desk.text(CONFIG).replace(PRIVATE, "nothing");
    let edited = TOML.beside(&edited, "plum");
    TOML.write(&desk, &edited);
    let way = ["「press」", "还没发布的新值", "太短或太常见", "secret.set"];
    says(&row(&desk, "codex/work", "press").1, &way);
    let (done, _) = TOML.revoke(&desk);
    says(&done.unwrap_err().message, &way);
    assert_eq!(desk.text(CONFIG), edited);

    draft(&desk, "press", NEW);
    assert_eq!(row(&desk, "codex/work", "press").0, "pending");
    assert_eq!(desk.text(CONFIG), edited);
}

/// A new record in place of a damaged one takes the new values with it that were not published:
/// one that was written by hand is nobody's then. The person is told before, and what helps does.
#[test]
fn a_new_record_forgets_the_value_that_was_not_published() {
    let desk = solo();
    desk.release("codex/work", "press");
    draft(&desk, "press", NEW);
    let edited = desk.text(CONFIG).replace(PRIVATE, NEW);
    TOML.write(&desk, &edited);
    let mine = |desk: &Desk| row(desk, "codex/work", "press");
    says(&mine(&desk).1, &[&line(&edited), "还没发布的新值"]);

    let record = ".config/continuo/state/secrets/device.json";
    fs::write(desk.d.home.join(record), "{broken").unwrap();
    desk.asked();
    desk.ok("sync.repair", json!({"action": "rebuild_record"}));
    let asked = desk.asked().pop().unwrap().summary.join("\n");
    let way = ["还没发布的密钥要重新填", "手写进", "认不出", "同一个值"];
    says(&asked, &way);
    let details = desk.d.timed().unwrap_err().details.unwrap();
    assert_eq!(details["next"], "device.confirm_recipient", "{details}");
    let generation = json!({"generation": details["generation"]});
    desk.ok("device.confirm_recipient", generation);
    assert!(!mine(&desk).1.contains("新值"), "{:?}", mine(&desk));

    draft(&desk, "press", NEW);
    says(&mine(&desk).1, &[&line(&edited), "还没发布的新值"]);
    let (done, _) = TOML.revoke(&desk);
    done.unwrap();
    assert!(!desk.text(CONFIG).contains(NEW));
}

/// Kept here, and this device cannot open it now.
#[test]
fn a_value_that_is_not_published_yet_and_nobody_can_open_is_not_called_gone() {
    let desk = solo();
    desk.release("codex/work", "press");
    draft(&desk, "press", NEW);
    let edited = desk.text(CONFIG).replace(PRIVATE, NEW);
    TOML.write(&desk, &edited);
    desk.spare();
    fs::remove_file(desk.d.home.join(".config/continuo/keys/device.key")).unwrap();
    let (state, said) = row(&desk, "codex/work", "press");
    assert_eq!(state, "unknown");
    says(&said, &["还没发布", "说不准", "secret.revoke"]);
    let e = desk.call("local.apply", json!({"target": "codex/spare"}));
    says(&e.unwrap_err().to_string(), &["codex/spare", "说不准"]);
    assert_eq!(desk.text(CONFIG), edited);
    let (done, asked) = TOML.revoke(&desk);
    done.unwrap();
    says(&asked, &["还没发布", "请自己打开这个文件"]);
    for gone in ["不再留在", "已经没有"] {
        assert!(!asked.contains(gone), "{asked}");
    }
}

/// The connection goes with the landing somebody else comes in place of. What was copied out of
/// it stays, and the new one would read that.
#[test]
fn a_copy_of_a_connection_that_goes_keeps_the_next_landing_out() {
    let kind = JSON;
    let desk = kind.desk();
    desk.release(kind.old, "press");
    let text = desk.text(kind.file);
    let copy = format!("{{\n  \"desk0\": {{\"keep\": \"{PRIVATE}\"}},");
    let edited = text.replacen('{', &copy, 1);
    kind.write(&desk, &edited);
    kind.newcomer(&desk);
    kind.waits(&desk, "第 2 行", "a copy");
    // It is deleted, as the message says: then the landing comes in, and the connection goes.
    kind.write(&desk, &text);
    desk.ok("local.apply", json!({ "target": kind.new }));
    assert!(!desk.text(kind.file).contains(PRIVATE));
}

/// Only the connection is taken from the landing, and nobody comes in its place. What was copied
/// out of it stays: that is said where the removal is accepted, and as long as it is there.
fn goes_without_its_copy(kind: Kind) {
    let desk = kind.desk();
    desk.release(kind.old, "press");
    let edited = kind.beside(&desk.text(kind.file), PRIVATE);
    kind.write(&desk, &edited);
    desk.d.reviewed("sets/solo.toml", "title = \"Solo\"\n");
    desk.d.timed().unwrap();
    desk.asked();
    desk.accept_all();
    let asked = desk.asked().into_iter().flat_map(|a| a.summary);
    let asked = asked.collect::<Vec<_>>().join("\n");
    let line = copy(&edited);
    says(&asked, &["「press」", kind.file, &line, "把那一份删掉"]);

    let text = desk.text(kind.file);
    assert!(!text.contains("press.paper.invalid"), "{text}");
    assert_eq!(text.matches(PRIVATE).count(), 1, "{text}");
    let line = copy(&text);
    let words = [
        "「press」",
        kind.file,
        &line,
        "这一条也拿掉了",
        "还有允许使用的密钥",
        "secret.revoke",
    ];
    let (state, said) = row(&desk, kind.old, "press");
    assert_eq!(state, "unknown");
    for said in [said, steps(&desk, kind.old)] {
        says(&said, &words);
        assert!(!said.contains("还留在文件里"), "{said}");
    }
    let there = Kept::of(&desk);
    kind.newcomer(&desk);
    kind.waits(&desk, &line, kind.file);
    // What is said can be done.
    there.back(&desk);
    let (done, asked) = kind.revoke(&desk);
    done.unwrap();
    says(&asked, &[&line, "换回它的名字"]);
    assert!(!desk.text(kind.file).contains(PRIVATE));
    kind.newcomer(&desk);
    desk.ok("local.apply", json!({ "target": kind.new }));
}

#[test]
fn a_connection_goes_without_its_copy_in_toml() {
    goes_without_its_copy(TOML);
}

#[test]
fn a_connection_goes_without_its_copy_in_json() {
    goes_without_its_copy(JSON);
}

#[test]
fn a_connection_goes_without_its_copy_in_yaml() {
    goes_without_its_copy(YAML);
}

/// What is said about a value fits what became of it, and leads somewhere.
#[test]
fn what_is_said_about_a_value_is_so() {
    let desk = solo();
    desk.release("codex/work", "press");
    let whole = desk.text(CONFIG);
    let start = Kept::of(&desk);

    // The connection has the name again, and the value is in another setting: a release writes
    // the one and leaves the other.
    let handle = format!("${{secret:{}}}", desk.press);
    let edited = TOML.beside(&whole.replace(PRIVATE, &handle), PRIVATE);
    TOML.write(&desk, &edited);
    desk.asked();
    desk.release("codex/work", "press");
    let asked = desk.asked()[0].summary.join("\n");
    says(&asked, &[&copy(&edited), "允许用密钥时不动它"]);
    assert!(!asked.contains("现在是手写的密钥"), "{asked}");
    assert_eq!(desk.text(CONFIG), TOML.beside(&whole, PRIVATE));

    // Encrypted again it is the value it was: nobody replaced it.
    start.back(&desk);
    renew(&desk, "press", PRIVATE);
    let (state, said) = row(&desk, "codex/work", "press");
    assert_eq!(state, "lapsed");
    says(&said, &["加了或撤了电脑"]);
    assert!(lose_copies(&desk.d.home) > 0);
    let edited = whole.replace("press.paper.invalid/mcp", "press.paper.invalid/mine");
    assert_ne!(edited, whole);
    TOML.write(&desk, &edited);
    let (state, said) = row(&desk, "codex/work", "press");
    assert_eq!(state, "unknown");
    says(&said, &[&at(&edited, PRIVATE), "还有允许使用的密钥"]);
    assert!(!said.contains("换过的值"), "{said}");

    // With the new value in a comment as well: once that is deleted the release can be taken
    // back, too.
    start.back(&desk);
    renew(&desk, "press", NEW);
    let new = whole.replace(PRIVATE, NEW);
    let edited = format!("{new}\n# it is {NEW}\n");
    TOML.write(&desk, &edited);
    let (_, said) = row(&desk, "codex/work", "press");
    let way = [
        "别处的都删掉",
        "再允许一次",
        "取消密钥使用许可（secret.revoke）",
    ];
    says(&said, &way);
    let (done, _) = TOML.revoke(&desk);
    says(&done.unwrap_err().to_string(), &way);
    TOML.write(&desk, &new);
    let (done, _) = TOML.revoke(&desk);
    done.unwrap();
    assert_eq!(desk.text(CONFIG), new.replace(NEW, &handle));
}

/// What the person had before the first release is theirs, whatever the library says later; and
/// an edit that changes more than the value is not released as if it were the library's.
#[test]
fn only_the_value_itself_may_be_ahead_of_a_release() {
    let desk = solo();
    let own = format!(
        "{}\n[mcp_servers.own]\nurl = \"https://own.paper.invalid\"\n\n[mcp_servers.own.http_headers]\nX-Token = \"{NEW}\"\n",
        desk.text(CONFIG)
    );
    TOML.write(&desk, &own);
    desk.release("codex/work", "press");
    renew(&desk, "press", NEW);
    let whole = desk.text(CONFIG);
    let start = Kept::of(&desk);
    let line = |text: &str, part: &str| {
        let at = text.lines().position(|l| l.contains(part)).unwrap() + 1;
        format!("第 {at} 行")
    };
    desk.spare();
    desk.asked();
    desk.ok("local.apply", json!({"target": "codex/spare"}));
    let asked = desk.asked().pop().unwrap().summary.join("\n");
    let text = desk.text(CONFIG);
    says(&asked, &[&line(&text, "X-Token"), "是你自己的"]);
    assert!(!text.contains(PRIVATE), "{text}");
    assert_eq!(text.matches(NEW).count(), 1, "{text}");

    start.back(&desk);
    let edited = whole.replace(PRIVATE, NEW);
    TOML.write(&desk, &edited);
    let (_, said) = row(&desk, "codex/work", "press");
    says(&said, &[&line(&edited, "Authorization")]);
    assert!(!said.contains(&line(&edited, "X-Token")), "{said}");

    let more = edited.replace("press.paper.invalid", "x.paper.invalid");
    TOML.write(&desk, &more);
    let (_, said) = row(&desk, "codex/work", "press");
    says(&said, &[&line(&more, "Authorization"), "改回去"]);
    let e = desk.grant("codex/work", "press").unwrap_err();
    assert_eq!(e.details.unwrap()["reason"], "native_changed");
    assert_eq!(desk.text(CONFIG), more);
}

/// The library has another value and this device cannot open it now: nobody says that nothing is
/// left. A secret that never changed needs nothing opened.
#[test]
fn a_new_value_nobody_can_open_is_not_called_gone() {
    let desk = solo();
    desk.release("codex/work", "press");
    let start = Kept::of(&desk);
    let key = desk.d.home.join(".config/continuo/keys/device.key");
    fs::remove_file(&key).unwrap();
    let (done, asked) = TOML.revoke(&desk);
    done.unwrap();
    says(&asked, &["密钥不再留在这个文件里"]);

    start.back(&desk);
    renew(&desk, "press", NEW);
    desk.spare();
    fs::remove_file(&key).unwrap();
    let start = Kept::of(&desk);
    let whole = desk.text(CONFIG);
    let edited = whole.replace(PRIVATE, NEW);
    for text in [&whole, &edited] {
        TOML.write(&desk, text);
        let e = desk.call("local.apply", json!({"target": "codex/spare"}));
        let e = e.unwrap_err().to_string();
        says(&e, &["codex/spare", "可能换了值", "说不准"]);
        assert_eq!(&desk.text(CONFIG), text);
        let (done, asked) = TOML.revoke(&desk);
        done.unwrap();
        says(&asked, &["可能换了值", "请自己打开这个文件"]);
        for gone in ["不再留在", "已经没有"] {
            assert!(!asked.contains(gone), "{asked}");
        }
        assert!(!desk.text(CONFIG).contains(PRIVATE));
        start.back(&desk);
    }
    TOML.write(&desk, &edited);
    let (state, said) = row(&desk, "codex/work", "press");
    assert_eq!(state, "unknown");
    says(&said, &["可能换了值", "secret.revoke"]);
}
