//! An agent whose own file is a link to one a secret goes into: it has the secret too, whether
//! Continuo writes it or not. The person is asked about it, and asked again when it comes later.
use super::{ahead::says, *};
use std::os::unix::fs::symlink;

const CLAUDE: &str = "claude-code-work";
const PERSONAL: &str = "claude-code-personal";
const HERMES_FILE: &str = ".hermes/config.yaml";
const PERSONAL_FILE: &str = ".claude-personal/.claude.json";
/// The file each agent reads its connections from, and what the person calls the agent.
const READERS: [(&str, &str); 3] = [
    (PERSONAL_FILE, "Claude Code"),
    (CONFIG, "Codex"),
    (HERMES_FILE, "Hermes"),
];
/// The ways a file comes to be the one the secret goes into.
const WAYS: [&str; 5] = ["link", "case", "hops", "relative", "folder"];

impl Desk {
    /// Only Claude Code is written, and its file has no connection of its own.
    fn only_claude(self) -> Self {
        fs::write(self.d.home.join(ACCOUNT), "{\"oauthAccount\": \"paper\"}\n").unwrap();
        self.ok("local.apply", json!({ "target": CLAUDE }));
        self.asked();
        self
    }

    /// `path` leads to the file of Claude Code from now on.
    fn leads(&self, path: &str) {
        let at = self.d.home.join(path);
        fs::remove_file(&at).unwrap();
        symlink(self.d.home.join(ACCOUNT), at).unwrap();
    }

    /// `path` leads to the file of Claude Code in one of [`WAYS`]; what is returned puts it back.
    fn led(&self, path: &str, way: &str) -> impl FnOnce() {
        let home = self.d.home.clone();
        let (to, mut at) = (home.join(ACCOUNT), home.join(path));
        let (folder, moved) = (at.parent().unwrap().to_owned(), home.join("moved"));
        if way == "folder" {
            fs::rename(&folder, &moved).unwrap();
            symlink(&moved, &folder).unwrap();
            at = moved.join(at.file_name().unwrap());
        }
        let own = home.join("own");
        fs::rename(&at, &own).unwrap();
        match way {
            "case" => symlink(home.join(".CLAUDE.JSON"), &at).unwrap(),
            "hops" => {
                symlink(&to, home.join("hop")).unwrap();
                symlink(home.join("hop"), &at).unwrap();
            }
            "relative" => symlink("../.claude.json", &at).unwrap(),
            _ => symlink(&to, &at).unwrap(),
        }
        let way = way.to_owned();
        move || {
            fs::rename(&own, &at).unwrap();
            match way.as_str() {
                "hops" => fs::remove_file(home.join("hop")).unwrap(),
                "folder" => {
                    fs::remove_file(&folder).unwrap();
                    fs::rename(&moved, &folder).unwrap();
                }
                _ => {}
            }
        }
    }

    fn row(&self, target: &str, entry: &str) -> Value {
        let list = self.ok("secret.list", json!({}));
        let mut rows = list["uses"].as_array().unwrap().iter();
        let row = rows.find(|r| r["target"] == target && r["entry"] == entry);
        row.unwrap().clone()
    }
}

fn names(list: &Value) -> Vec<&str> {
    let words = list.as_array().unwrap().iter();
    let name = |w: &str| {
        ["Hermes", "Codex", "Claude Code"]
            .into_iter()
            .find(|n| w.starts_with(n))
    };
    let names = words.map(|w| name(w.as_str().unwrap()).unwrap_or("?"));
    names.collect()
}

#[test]
fn who_reads_the_file_through_a_link_is_asked_about() {
    let desk = Desk::new().given_back().only_claude();
    desk.leads(HERMES_FILE);
    let row = desk.row(CLAUDE, "press");
    assert_eq!(row["status"], "pending", "{row:#}");
    assert_eq!(names(&row["beside"]), ["Hermes"], "{row:#}");
    assert_eq!(names(&row["newcomers"]), [""; 0], "{row:#}");
    desk.release(CLAUDE, "press");
    let said = desk.said();
    says(
        &said,
        &[
            "同样读得到密钥：Hermes（Continuo 现在不写它",
            HERMES_FILE,
            "经链接指到这里",
        ],
    );
    assert!(!said.contains("Codex"), "{said}");
    assert_eq!(desk.has("press"), all(&[CLAUDE]));

    // One more, later: the file stays, and the release does not count for it.
    desk.leads(CONFIG);
    let before = desk.found();
    for _ in 0..2 {
        let row = desk.row(CLAUDE, "press");
        assert_eq!(row["status"], "lapsed", "{row:#}");
        assert_eq!(names(&row["newcomers"]), ["Codex"], "{row:#}");
        assert_eq!(names(&row["beside"]).len(), 2, "{row:#}");
        let list = desk.ok("secret.list", json!({}));
        assert_eq!(list["again"], json!([]), "{list:#}");
        assert_eq!(list["alone"][0]["reason"], "reader", "{list:#}");
        says(
            &list["alone"].to_string(),
            &["允许以后，读这个文件的又多了", "Codex", CONFIG],
        );
        let e = desk.call("secret.grant_again", json!({})).unwrap_err();
        assert_eq!(e.details.unwrap()["reason"], "none_together");
        desk.d.timed().unwrap();
        assert_eq!(desk.found(), before);
        assert_eq!(desk.asked().len(), 0);
    }
    desk.release(CLAUDE, "press");
    says(&desk.said(), &["密钥：Hermes", "密钥：Codex", CONFIG]);
    let row = desk.row(CLAUDE, "press");
    assert_eq!(row["status"], "granted", "{row:#}");
    assert_eq!(names(&row["newcomers"]), [""; 0], "{row:#}");
    assert_eq!(desk.found(), before);

    // Gone again: nobody has to be asked.
    fs::remove_file(desk.d.home.join(CONFIG)).unwrap();
    desk.d.timed().unwrap();
    assert_eq!(desk.has("press"), all(&[CLAUDE]));
}

/// While the person looks at the release: nothing is written.
#[test]
fn a_link_that_comes_while_the_person_looks_stops_the_release() {
    let desk = Desk::new().given_back().only_claude();
    let (from, to) = (desk.d.home.join(HERMES_FILE), desk.d.home.join(ACCOUNT));
    let before = desk.text(ACCOUNT);
    let person = Person {
        meanwhile: Some(Arc::new(move || {
            fs::remove_file(&from).unwrap();
            symlink(&to, &from).unwrap();
        })),
        ..Person::default()
    };
    let params = json!({"target": CLAUDE, "id": desk.press});
    let e = desk.by(&person, "secret.grant", params).unwrap_err();
    assert_eq!(e.code, "confirmation_stale", "{e} {:?}", e.details);
    assert_eq!(desk.text(ACCOUNT), before);
    assert_eq!(desk.row(CLAUDE, "press")["status"], "pending");
}

/// The same between a recorded release and the apply that writes it.
#[test]
fn a_link_that_comes_after_a_recorded_release_keeps_the_secret_out() {
    let desk = Desk::new().given_back();
    fs::write(desk.d.home.join(ACCOUNT), "{\"oauthAccount\": \"paper\"}\n").unwrap();
    desk.record(CLAUDE, "press");
    desk.leads(HERMES_FILE);
    let row = desk.row(CLAUDE, "press");
    assert_eq!(row["status"], "pending", "{row:#}");
    assert_eq!(names(&row["newcomers"]), ["Hermes"], "{row:#}");
    let target = json!({ "target": CLAUDE });
    let plan = desk.ok("local.plan", target.clone());
    says(
        &plan["manual_steps"].to_string(),
        &["允许以后，读这个文件的又多了：Hermes", HERMES_FILE],
    );
    // Recorded once more it goes in, and the apply says who has it then.
    desk.record(CLAUDE, "press");
    desk.ok("local.apply", target);
    says(
        &desk.said(),
        &["这次一起写进已允许使用的密钥", "同样读得到密钥：Hermes"],
    );
    assert_eq!(desk.values(ACCOUNT), 1);
    assert_eq!(desk.has("press"), all(&[CLAUDE]));
}

/// One that Continuo writes reads along the same way, and is told apart from those it does not.
#[test]
fn one_that_is_written_and_reads_through_a_link_is_asked_about() {
    let desk = Desk::new();
    let nobody: [&str; 0] = [];
    for (path, name) in READERS {
        for way in WAYS {
            // Only a disk that does not tell case apart takes it for the same file.
            if way == "case" && !desk.d.home.join(".CLAUDE.JSON").exists() {
                continue;
            }
            let back = desk.led(path, way);
            let row = desk.row(CLAUDE, "press");
            assert_eq!(names(&row["beside"]), [name], "{path} {way}: {row:#}");
            // The version of Hermes stands in its folder: behind a link nobody can tell it, and
            // nothing is written for it.
            let state = match (path, way) {
                (HERMES_FILE, "folder") => "Continuo 现在不写它",
                _ => "Continuo 也在写它",
            };
            says(&row["beside"].to_string(), &[state, path]);
            back();
        }
    }
    let row = desk.row(CLAUDE, "press");
    assert_eq!(names(&row["beside"]), nobody, "{row:#}");

    // Released while nobody else reads it, and then one after the other does.
    desk.release(CLAUDE, "press");
    assert!(!desk.said().contains("同样读得到密钥"));
    for (path, name) in READERS {
        let back = desk.led(path, "link");
        let row = desk.row(CLAUDE, "press");
        assert_eq!(row["status"], "lapsed", "{path}: {row:#}");
        assert_eq!(names(&row["newcomers"]), [name], "{path}: {row:#}");
        back();
        assert_eq!(desk.row(CLAUDE, "press")["status"], "granted", "{path}");
    }

    // The next one says so, and the person agrees to it.
    let back = desk.led(PERSONAL_FILE, "link");
    desk.release(CLAUDE, "fold");
    says(
        &desk.said(),
        &[
            "同样读得到密钥：Claude Code（Continuo 也在写它",
            PERSONAL_FILE,
            "经链接指到这里",
        ],
    );
    assert_eq!(desk.row(CLAUDE, "fold")["status"], "granted");
    // Its own row does not leave it at "not released".
    let row = desk.row(PERSONAL, "press");
    says(row["why"].as_str().unwrap(), &[PERSONAL_FILE, "是一个链接"]);
    back();
    assert_eq!(desk.row(CLAUDE, "fold")["status"], "granted");
}

/// The way of a release that is recorded first: the others are written, and one of them leads to
/// the file the apply then puts the secret into.
#[test]
fn an_apply_says_who_is_written_and_reads_along() {
    let desk = Desk::new().given_back();
    let own = others(&desk.text(CONFIG)) + "\n";
    fs::write(desk.d.home.join(CONFIG), own).unwrap();
    fs::write(desk.d.home.join(ACCOUNT), "{\"oauthAccount\": \"paper\"}\n").unwrap();
    for target in [PERSONAL, "codex", "hermes-work"] {
        desk.ok("local.apply", json!({ "target": target }));
    }
    let target = json!({ "target": CLAUDE });
    for (path, name) in READERS {
        desk.record(CLAUDE, "press");
        let back = desk.led(path, "link");
        let row = desk.row(CLAUDE, "press");
        assert_eq!(row["status"], "pending", "{path}: {row:#}");
        assert_eq!(names(&row["newcomers"]), [name], "{path}: {row:#}");
        let plan = desk.ok("local.plan", target.clone());
        says(
            &plan["manual_steps"].to_string(),
            &["允许以后，读这个文件的又多了：", name, path],
        );
        back();
        assert_eq!(desk.row(CLAUDE, "press")["status"], "recorded", "{path}");
    }
    let _back = desk.led(CONFIG, "relative");
    let asked = desk.record(CLAUDE, "press");
    says(&asked.summary.join("\n"), &["同样读得到密钥：Codex"]);
    desk.ok("local.apply", target);
    says(
        &desk.said(),
        &[
            "这次一起写进已允许使用的密钥",
            "同样读得到密钥：Codex（Continuo 也在写它",
        ],
    );
    assert_eq!(desk.values(ACCOUNT), 1);
    assert_eq!(desk.row(CLAUDE, "press")["status"], "granted");
}
