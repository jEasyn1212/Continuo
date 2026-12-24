//! An agent nothing is written for whose own file is a link to one a secret goes into: it has
//! the secret too, so the person is asked about it, and asked again when it comes later.
use super::{ahead::says, *};
use std::os::unix::fs::symlink;

const CLAUDE: &str = "claude-code-work";
const HERMES_FILE: &str = ".hermes/config.yaml";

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

    fn row(&self, target: &str, entry: &str) -> Value {
        let list = self.ok("secret.list", json!({}));
        let mut rows = list["uses"].as_array().unwrap().iter();
        let row = rows.find(|r| r["target"] == target && r["entry"] == entry);
        row.unwrap().clone()
    }
}

fn names(list: &Value) -> Vec<&str> {
    let words = list.as_array().unwrap().iter();
    let name = |w: &str| ["Hermes", "Codex"].into_iter().find(|n| w.starts_with(n));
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
            "Continuo 现在不写它，但它也读",
            "同样读得到密钥：Hermes",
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
        &["放行以后多了也读这个文件的：Hermes", HERMES_FILE],
    );
    // Recorded once more it goes in, and the apply says who has it then.
    desk.record(CLAUDE, "press");
    desk.ok("local.apply", target);
    says(
        &desk.said(),
        &["这次一起写进放行过的密钥", "同样读得到密钥：Hermes"],
    );
    assert_eq!(desk.values(ACCOUNT), 1);
    assert_eq!(desk.has("press"), all(&[CLAUDE]));
}
