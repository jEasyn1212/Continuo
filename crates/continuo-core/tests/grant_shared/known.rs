//! Where the value to look for comes from: this machine's copies, then the library, and when
//! neither can say it only the person can.
use super::{by_hand::lose_copies, taken_back::*, *};
use continuo_core::v2::contract::Secret;

const SPARE: &str = "codex/spare";
const NEW: &str = "another-made-up-value";

/// `edited.rs` has the same for a file.
pub(super) fn at(text: &str, part: &str) -> String {
    let line = text.lines().position(|l| l.contains(part)).unwrap() + 1;
    format!("第 {line} 行")
}

fn rename(text: &str) -> String {
    let text_ = text.replace("mcp_servers.press", "mcp_servers.mine");
    assert_ne!(text_, text);
    text_
}

fn write(desk: &Desk, text: &str) {
    fs::write(desk.d.home.join(CONFIG), text).unwrap();
}

fn comes(desk: &Desk) -> Result<Value> {
    desk.call("local.apply", json!({ "target": SPARE }))
}

fn revoke(desk: &Desk, entry: Option<&str>) -> (Result<Value>, String) {
    desk.asked();
    let mut params = json!({"target": "codex/work", "id": desk.press});
    if let Some(entry) = entry {
        params["entry"] = json!(entry);
    }
    let done = desk.call("secret.revoke", params);
    let asked = desk.asked().pop().map(|a| a.summary.join("\n"));
    (done, asked.unwrap_or_default())
}

/// No copy, and no key for the library either: nobody new comes in, and the person says that
/// it is gone.
#[test]
fn what_nobody_can_look_for_is_up_to_the_person() {
    let desk = solo();
    desk.release("codex/work", "press");
    desk.spare();
    let edited = rename(&desk.text(CONFIG));
    write(&desk, &edited);
    assert!(lose_copies(&desk.d.home) > 0);
    // The library says what to look for.
    let (state, said) = row(&desk, "codex/work", "press");
    assert_eq!(state, "unknown");
    says(&said, &[&at(&edited, PRIVATE), "分不清是不是你原来就有的"]);
    let e = comes(&desk).unwrap_err();
    says(&e.message, &[SPARE, &at(&edited, PRIVATE)]);
    // It may be theirs: it is not changed for them.
    let (done, _) = revoke(&desk, None);
    assert_eq!(
        done.unwrap_err().details.unwrap()["reason"],
        "native_changed"
    );
    assert_eq!(desk.text(CONFIG), edited);

    let key = desk.d.home.join(".config/continuo/keys/device.key");
    let kept = fs::read(&key).unwrap();
    fs::remove_file(&key).unwrap();
    let clean = edited.replace(PRIVATE, NEW);
    for text in [&edited, &clean] {
        write(&desk, text);
        let (state, said) = row(&desk, "codex/work", "press");
        assert_eq!(state, "unknown");
        says(
            &said,
            &["「press」", CONFIG, "本机查不了", "确认密钥已经删干净"],
        );
        says(
            &said,
            &["secret.revoke，target 填 codex/work，entry 填 press"],
        );
        let e = comes(&desk).unwrap_err();
        assert_eq!(e.code, "blocked", "{e}");
        says(&e.message, &[SPARE, "本机查不了"]);
    }
    let (done, asked) = revoke(&desk, None);
    assert_eq!(done.unwrap()["status"], "待配置");
    says(
        &asked,
        &[
            "本机查不了",
            "请自己打开这个文件，确认已经删干净",
            "不改文件",
        ],
    );
    assert_eq!(desk.text(CONFIG), clean);
    assert_eq!(row(&desk, "codex/work", "press").0, "pending");
    comes(&desk).unwrap();
    assert_eq!(desk.text(CONFIG), clean);

    // With the key it is known that there is none.
    fs::write(&key, kept).unwrap();
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
}

/// Types the new value of a secret.
struct Renews(&'static str);
impl LocalConfirmer for Renews {
    fn confirm(&self, r: &ConfirmationRequest) -> Decision {
        continuo_core::v2::contract::owner::testing::approve(r)
    }
    fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
        Some(Arc::new(Renews(self.0)))
    }
}
impl LocalInput for Renews {
    fn retype(&self, p: &SecretString) -> Result<SecretString> {
        Ok(p.clone())
    }
    fn passphrase(&self) -> Result<SecretString> {
        unreachable!()
    }
    fn value(&self, _: &str) -> Result<Secret> {
        Ok(Secret::new(self.0.as_bytes().to_vec()))
    }
}

/// The library has `value` for the secret of `entry` from now on.
pub(super) fn renew(desk: &Desk, entry: &str, value: &'static str) {
    draft(desk, entry, value);
    publish(desk);
}

/// A new value that stays on this device.
pub(super) fn draft(desk: &Desk, entry: &str, value: &'static str) {
    draft_as(desk, desk.secret(entry), value);
}

/// The same for the secret `id`, new or not.
pub(super) fn draft_as(desk: &Desk, id: &str, value: &'static str) {
    let caller = Caller::cli_interactive(Policy::FULL, Box::new(Renews(value)));
    let params = json!({ "id": id });
    desk.d.svc.call(&caller, "secret.set", params).unwrap();
}

pub(super) fn publish(desk: &Desk) {
    desk.ok("secret.publish", json!({}));
    desk.d.timed().unwrap();
    desk.accept_all();
}

/// The secret has a new value since: the old one is looked for all the same.
#[test]
fn a_value_that_was_replaced_since_is_still_looked_for() {
    let desk = solo();
    desk.release("codex/work", "press");
    let edited = rename(&desk.text(CONFIG));
    renew(&desk, "press", NEW);
    desk.spare();
    lose_copies(&desk.d.home);
    write(&desk, &edited);
    let (state, said) = row(&desk, "codex/work", "press");
    assert_eq!(state, "unknown");
    says(&said, &[&at(&edited, PRIVATE)]);
    says(&comes(&desk).unwrap_err().message, &[&at(&edited, PRIVATE)]);
    // Without any of them it is known to be gone.
    let clean = edited.replace(PRIVATE, "mine");
    write(&desk, &clean);
    assert_eq!(row(&desk, "codex/work", "press").0, "pending");
    comes(&desk).unwrap();
    assert_eq!(desk.text(CONFIG), clean);
}

/// Put there by the person after the release, it is no setting of theirs from before, however
/// often the connection is released since.
#[test]
fn a_copy_made_after_a_release_is_never_the_persons_own() {
    let desk = solo();
    desk.release("codex/work", "press");
    let copy = format!(
        "{}\n[mcp_servers.own]\nurl = \"https://own.paper.invalid\"\n\n[mcp_servers.own.http_headers]\nX-Token = \"{PRIVATE}\"\n",
        desk.text(CONFIG)
    );
    write(&desk, &copy);
    // Nothing counts any more, and it is released again as it stands.
    fs::remove_file(desk.d.svc.env().paths().config_dir().join("grants.json")).unwrap();
    desk.release("codex/work", "press");
    assert_eq!(row(&desk, "codex/work", "press").0, "granted");
    desk.spare();
    let line = at(&desk.text(CONFIG), "X-Token");
    says(&comes(&desk).unwrap_err().message, &[SPARE, &line]);
    let (done, _) = revoke(&desk, None);
    let e = done.unwrap_err();
    assert_eq!(e.details.as_ref().unwrap()["reason"], "value_remains");
    says(&e.message, &[&line]);
    // Taken back and put there again, it was there before the next release.
    let text = desk.text(CONFIG);
    let handle = format!("${{secret:{}}}", desk.press);
    write(
        &desk,
        &text.replace(&format!("X-Token = \"{PRIVATE}\""), "X-Token = \"\""),
    );
    let (done, asked) = revoke(&desk, None);
    done.unwrap();
    says(&asked, &["密钥不再留在这个文件里"]);
    let clean = desk.text(CONFIG);
    assert!(clean.contains(&handle) && !clean.contains(PRIVATE));
    write(
        &desk,
        &clean.replace("X-Token = \"\"", &format!("X-Token = \"{PRIVATE}\"")),
    );
    desk.release("codex/work", "press");
    desk.asked();
    let done = comes(&desk).unwrap();
    let asked = desk.asked().into_iter().flat_map(|a| a.summary);
    let asked = asked.collect::<Vec<_>>().join("\n");
    let line = at(&desk.text(CONFIG), "X-Token");
    says(&asked, &[&line, "是你自己的", SPARE]);
    assert_eq!(done["writes"], 1, "{done}");
    assert_eq!(desk.text(CONFIG).matches(PRIVATE).count(), 1);
}

/// The landing has no such connection any more, and a copy of the value is still there.
#[test]
fn a_connection_that_went_leaves_its_copies_on_record() {
    let desk = solo();
    desk.release("codex/work", "press");
    let copy = format!("{}\n# it was {PRIVATE}\n", desk.text(CONFIG));
    write(&desk, &copy);
    let set = "title = \"Solo\"\n";
    desk.d.reviewed("sets/solo.toml", set);
    desk.d.timed().unwrap();
    desk.accept_all();
    let text = desk.text(CONFIG);
    assert!(!text.contains("mcp_servers.press"), "{text}");
    let line = at(&text, PRIVATE);
    says(&steps(&desk, "codex/work"), &["「press」", &line]);
    desk.spare();
    says(&comes(&desk).unwrap_err().message, &[SPARE, &line]);
    let (done, _) = revoke(&desk, Some("press"));
    says(&done.unwrap_err().message, &[&line, "已经没有配置用它"]);
    write(&desk, &text.replace(PRIVATE, ""));
    assert!(!steps(&desk, "codex/work").contains("允许使用的密钥"));
    let (done, asked) = revoke(&desk, Some("press"));
    done.unwrap();
    says(&asked, &["里已经没有这个密钥，只取消许可记录"]);
    comes(&desk).unwrap();
}
