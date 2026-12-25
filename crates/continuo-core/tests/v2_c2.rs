//! Local-only host, local bare origin, throwaway identities, no OS keychain.
#![cfg(unix)]
mod grades;
use age::{
    secrecy::{ExposeSecret, SecretString},
    x25519::Identity,
};
use continuo_core::{
    v2::{
        contract::{
            authorize, sha256_hex, ApprovedBinding, Caller, Confirm, Confirmation,
            ConfirmationBinding, ConfirmationRequest, Decision, Effects, LegacyDirs,
            LocalConfirmer, Policy, RepoBlob, RepoChangeset, RepoFileChange, TxLock,
        },
        git::{
            control::Git,
            publish::{Drafts, Staging},
        },
        library::Library,
        secrets::{
            encrypt::{self, Skill},
            envelope::{LocalInput, Secret},
            publish::{handler, review_join, with_local_input, Vault},
        },
        service::{Service, ServiceEnv},
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    io::Read,
    os::unix::fs::{symlink, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};
use tempfile::TempDir;

#[path = "../../continuo-cli/src/v2/encrypt.rs"]
mod cli;
const NOTE: &str = "---\ndescription: test head\n---\nPrivate paper note\n";
const SKILL: &str = "---\nname: paper\ndescription: fold a sheet\n---\nfold\n";
const VALUE: &str = "mock-paper-secret-for-c2";
const LIST: &str = "secrets/recipients.toml";
const WRAP: &str = "secrets/recovery-key.age";
const MANIFEST: &str = "secrets/manifest.toml";

#[derive(Default)]
struct Input {
    phrase: RefCell<Option<SecretString>>,
    wrong: bool,
    at_create: RefCell<Option<Box<dyn FnOnce()>>>,
    /// Run while the person is asked, whatever for.
    at_ask: RefCell<Option<Box<dyn FnOnce()>>>,
    /// Refuse with this code.
    fails: Cell<Option<&'static str>>,
}
impl Input {
    fn asked(&self) -> Result<()> {
        if let Some(hook) = self.at_ask.take() {
            hook();
        }
        match self.fails.get() {
            Some(code) => Err(continuo_core::Error::new(code, "host words")),
            None => Ok(()),
        }
    }
}
impl LocalInput for Input {
    fn retype(&self, shown: &SecretString) -> Result<SecretString> {
        self.asked()?;
        assert_eq!(shown.expose_secret().split('-').count(), 6);
        if let Some(hook) = self.at_create.take() {
            hook();
        }
        self.phrase.replace(Some(shown.clone()));
        if self.wrong {
            return Ok("mismatch".to_owned().into());
        }
        Ok(shown.clone())
    }
    fn passphrase(&self) -> Result<SecretString> {
        self.asked()?;
        Ok(self.phrase.borrow().clone().unwrap())
    }
    fn value(&self, _: &str) -> Result<Secret> {
        self.asked()?;
        Ok(Secret::new(VALUE.as_bytes().to_vec()))
    }
}
struct Yes;
impl LocalConfirmer for Yes {
    fn confirm(&self, r: &ConfirmationRequest) -> Decision {
        assert!(!format!("{r:?}").contains(VALUE));
        continuo_core::v2::contract::owner::testing::approve(r)
    }
}
fn approve(binding: &ConfirmationBinding) -> Confirmation {
    let caller = Caller::app(Policy::FULL, Box::new(approved(binding.digest().unwrap())));
    authorize(Confirm::Always, &caller, binding, &Effects::none(), &[])
        .unwrap()
        .unwrap()
}
fn private(p: &Path, bytes: impl AsRef<[u8]>) {
    fs::write(p, bytes).unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(0o600)).unwrap();
}
fn git(path: &Path, args: &[&str]) -> String {
    String::from_utf8(Git::default().run(path, args, None).unwrap())
        .unwrap()
        .trim()
        .to_owned()
}
struct Device {
    _tmp: TempDir,
    service: Service,
    s: Staging,
    active: PathBuf,
    remote: PathBuf,
    input: Rc<Input>,
}
impl Device {
    fn env(&self) -> &ServiceEnv {
        self.service.env()
    }
    fn lock(&self) -> TxLock {
        self.env().lock().unwrap()
    }
    fn head(&self) -> String {
        self.s.head().unwrap().unwrap()
    }
    fn key(&self) -> PathBuf {
        self.env().paths().config_dir().join("keys/device.key")
    }
    fn bytes(&self, path: &str) -> Vec<u8> {
        self.s.show(&self.head(), path).unwrap().unwrap()
    }
    fn text(&self, path: &str) -> String {
        String::from_utf8(self.bytes(path)).unwrap()
    }
    fn vault(&self) -> Vault<'_> {
        Vault::open(self.env()).unwrap()
    }
    fn run(&self, method: &str, params: Value) -> Result<Value> {
        grades::nobody_else(|caller| self.as_caller(caller, method, params.clone()));
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(Yes));
        self.as_caller(&caller, method, params)
    }
    fn as_caller(&self, caller: &Caller, method: &str, params: Value) -> Result<Value> {
        let answer = with_local_input(self.input.clone(), || {
            self.service
                .call_with(caller, method, params, handler(method).unwrap())
        });
        let shown = format!("{answer:?}");
        assert!(!shown.contains(VALUE));
        if let Some(phrase) = self.input.phrase.borrow().as_ref() {
            assert!(!shown.contains(phrase.expose_secret()));
        }
        answer
    }
    fn create(&self) {
        self.run("recovery.create", json!({})).unwrap();
    }
    fn new(device: &str, join: Option<&Path>, input: Rc<Input>) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap().join("home");
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let lock = env.lock().unwrap();
        let s = Staging::new(env.paths(), Git::default()).with_guard(env.guard().clone());
        let active = home.join("library");
        s.init(&lock).unwrap();
        let remote = join
            .map(Path::to_path_buf)
            .unwrap_or_else(|| home.join("bare.git"));
        let id = if let Some(path) = join {
            let plan = s.preview_remote(&lock, path.to_str().unwrap()).unwrap();
            s.approve_remote(&lock, &plan, &approve(plan.binding()))
                .unwrap();
            let incoming = s
                .fetch_incoming(&lock, &Drafts::new(), &|r| review_join(&s, r))
                .unwrap();
            s.integrate(
                &lock,
                &incoming,
                &Drafts::new(),
                &BTreeMap::new(),
                None,
                &|r| review_join(&s, r),
            )
            .unwrap();
            s.finish_join(
                &lock,
                &active,
                &incoming,
                &approve(&incoming.join_binding(&active).unwrap()),
            )
            .unwrap();
            plan.repo_id().to_owned()
        } else {
            let id = uuid::Uuid::new_v4().to_string();
            let mut changes = Library::init_changeset(&id, "common").unwrap();
            changes.changes.push(RepoFileChange {
                path: "notes/paper.md".into(),
                before: None,
                after: Some(RepoBlob::text(NOTE)),
            });
            let oid = s.commit(&lock, &changes).unwrap();
            fs::create_dir(&remote).unwrap();
            git(
                &remote,
                &["init", "--bare", "--template=", "--initial-branch=main"],
            );
            s.set_remote(&lock, remote.to_str().unwrap()).unwrap();
            s.push(&lock).unwrap();
            s.checkout(&lock, &active, &oid).unwrap();
            id
        };
        private(
            &env.paths().repo_state(),
            format!(
                "repo = {:?}\nrepo_id = '{id}'\ndevice = '{device}'\n",
                active.to_str().unwrap()
            ),
        );
        private(
            &env.paths().local_toml(),
            "key = '~/.config/continuo/keys/device.key'\n",
        );
        drop(lock);
        Self {
            _tmp: tmp,
            service: Service::new(env),
            s,
            active,
            remote,
            input,
        }
    }
    fn source() -> Self {
        Self::new("first", None, Rc::new(Input::default()))
    }
    fn pull(&self) -> Result<String> {
        let lock = self.lock();
        let vault = self.vault();
        let incoming = self
            .s
            .fetch_incoming(&lock, &Drafts::new(), &|r| vault.check(&lock, r))?;
        self.s.integrate(
            &lock,
            &incoming,
            &Drafts::new(),
            &BTreeMap::new(),
            None,
            &|r| vault.check(&lock, r),
        )
    }
    fn plaintext(&self, path: &str) -> Vec<u8> {
        let key: Identity = fs::read_to_string(self.key()).unwrap().parse().unwrap();
        let bytes = self.bytes(path);
        let decrypt = age::Decryptor::new(&bytes[..]).unwrap();
        assert!(!decrypt.is_scrypt());
        let mut reader = decrypt
            .decrypt(std::iter::once(&key as &dyn age::Identity))
            .unwrap();
        let mut data = vec![];
        reader.read_to_end(&mut data).unwrap();
        data
    }
}

#[test]
fn service_encrypts_every_byte_and_fresh_home_recovers_all_three_kinds() {
    let a = Device::source();
    a.create();
    let wrapped = a.bytes(WRAP);
    assert!(age::Decryptor::new(&wrapped[..]).unwrap().is_scrypt());
    assert!(!a.text(MANIFEST).contains("recovery-key"));
    let original = a.head();
    let (method, params) = cli::parse(&["notes/paper.md".into()]).unwrap();
    let result = a.run(method, params).unwrap();
    assert_eq!(result["notice"], encrypt::HISTORY_WARNING);
    assert_eq!(a.s.parents(&a.head()).unwrap(), [original.clone()]);
    let delta = a.s.changed(&original, &a.head()).unwrap();
    for path in ["notes/paper.md", "notes/paper.md.age", MANIFEST] {
        assert!(delta.contains(path));
    }
    assert_eq!(a.plaintext("notes/paper.md.age"), NOTE.as_bytes());
    assert!(a.s.show(&a.head(), "notes/paper.md").unwrap().is_none());
    assert_eq!(
        fs::read_to_string(a.active.join("notes/paper.md")).unwrap(),
        NOTE
    );
    let folder = a.active.join("skills/paper");
    fs::create_dir_all(folder.join("bin")).unwrap();
    fs::write(folder.join("SKILL.md"), SKILL).unwrap();
    let script = folder.join("bin/run");
    fs::write(&script, b"sample script").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let first = grades::check("library.encrypt", || {
        a.run("library.encrypt", json!({"kind":"skill","id":"paper"}))
    })
    .unwrap();
    assert_eq!(first["notice"], encrypt::preview(true));
    assert!(!folder.exists());
    assert!(git(
        &a.remote,
        &["log", "--format=%H", "main", "--", "skills/paper"]
    )
    .is_empty());
    let prev = a.head();
    a.run("secret.set", json!({"id":"paper"})).unwrap();
    assert_eq!(a.head(), prev);
    assert!(!a.s.files(&prev).unwrap().contains_key("secrets/paper.age"));
    let state = fs::read_to_string(a.env().paths().state().join("secrets/device.json")).unwrap();
    assert!(!state.contains(VALUE));
    a.run("secret.publish", json!({})).unwrap();
    let b = Device::new("second", Some(&a.remote), a.input.clone());
    assert!(!b.key().exists());
    let before = b.head();
    b.create();
    assert_eq!(b.bytes(WRAP), wrapped);
    assert!(b.text(LIST).contains("generation = 2"));
    for p in [
        "notes/paper.md.age",
        "skills/paper.tar.age",
        "secrets/paper.age",
    ] {
        assert_ne!(b.bytes(p), b.s.show(&before, p).unwrap().unwrap());
        assert_eq!(b.plaintext(p), a.plaintext(p));
        assert!(b.text(MANIFEST).contains(&sha256_hex(&b.bytes(p))));
    }
    assert_eq!(b.plaintext("secrets/paper.age"), VALUE.as_bytes());
    assert_eq!(b.plaintext("notes/paper.md.age"), NOTE.as_bytes());
    assert!(a.pull().is_err());
    a.run("device.confirm_recipient", json!({"generation":2}))
        .unwrap();
    a.pull().unwrap();
    for path in [
        "secrets/paper.age",
        "notes/paper.md.age",
        "skills/paper.tar.age",
    ] {
        assert_eq!(a.plaintext(path), b.plaintext(path));
    }
    let dest = b.env().home().join("paper-copy");
    let vault = b.vault();
    let proof = approve(&vault.copy_binding("paper", &dest).unwrap());
    let restored = vault
        .install_copy(&b.lock(), "paper", &dest, &proof)
        .unwrap();
    for dir in [&dest, &restored] {
        assert_eq!(fs::symlink_metadata(dir).unwrap().mode() & 0o777, 0o700);
        assert_eq!(fs::read_to_string(dir.join("SKILL.md")).unwrap(), SKILL);
        assert_eq!(fs::read(dir.join("bin/run")).unwrap(), b"sample script");
        assert_eq!(
            fs::symlink_metadata(dir.join("bin/run")).unwrap().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::symlink_metadata(dir.join("SKILL.md")).unwrap().mode() & 0o777,
            0o600
        );
    }
    fs::write(dest.join("SKILL.md"), "my edits").unwrap();
    assert!(vault
        .install_copy(&b.lock(), "paper", &dest, &proof)
        .is_err());
    assert_eq!(
        fs::read_to_string(dest.join("SKILL.md")).unwrap(),
        "my edits"
    );
    assert_eq!(
        fs::read_to_string(restored.join("SKILL.md")).unwrap(),
        SKILL
    );
    for p in b.s.files(&b.head()).unwrap().keys() {
        let bytes = b.bytes(p);
        let string = String::from_utf8_lossy(&bytes);
        assert!(
            !string.contains(VALUE)
                && !string.contains(a.env().home().to_str().unwrap())
                && !string.contains(b.env().home().to_str().unwrap())
        );
        assert!(!string.contains("AGE-SECRET-KEY-"));
    }
}

fn raw_tar(paths: &[(&str, u8)]) -> Vec<u8> {
    let mut out = vec![];
    for (path, kind) in paths {
        let mut h = tar::Header::new_ustar();
        h.set_size(0);
        h.set_mode(0o644);
        h.set_entry_type(tar::EntryType::new(*kind));
        h.as_mut_bytes()[..path.len()].copy_from_slice(path.as_bytes());
        h.set_cksum();
        out.extend_from_slice(h.as_bytes());
    }
    out.resize(out.len() + 1024, 0);
    out
}
#[test]
fn tar_rejects_absolute_traversal_drive_and_duplicate_aliases() {
    let good = raw_tar(&[("SKILL.md", b'0')]);
    encrypt::unpack(&good).unwrap();
    for name in [
        "/abs",
        "C:/file",
        "../file",
        "a/../file",
        "a//b",
        "a/./b",
        "a/",
        "a\\b",
        ".git/config",
        "SKILL.md",
        "skill.md",
        "SKILL.md/sub",
        "bad\0alias",
    ] {
        assert!(
            encrypt::unpack(&raw_tar(&[("SKILL.md", b'0'), (name, b'0')])).is_err(),
            "{name}"
        );
    }
}
#[test]
fn tar_rejects_links_special_files_extensions_and_corruption() {
    for kind in b"1234567xgKLSD" {
        assert!(encrypt::unpack(&raw_tar(&[("SKILL.md", b'0'), ("unsafe", *kind)])).is_err());
    }
    let skill = Skill::from([("SKILL.md".into(), RepoBlob::text(SKILL))]);
    let bytes = encrypt::pack(&skill).unwrap();
    assert_eq!(encrypt::unpack(&bytes).unwrap(), skill);
    assert!(encrypt::unpack(&bytes[..bytes.len() - 512]).is_err());
    for i in [0, 511, 900, bytes.len() - 1] {
        let mut bad = bytes.clone();
        bad[i] ^= 1;
        assert!(encrypt::unpack(&bad).is_err());
    }
}
#[test]
fn interactive_secret_input_and_passphrase_reentry_precede_all_writes_to_git() {
    let wrong = Rc::new(Input {
        wrong: true,
        ..Default::default()
    });
    let mut a = Device::new("paper", None, wrong);
    let before = a.head();
    for caller in [
        Caller::mcp(Policy::FULL),
        Caller::cli_batch(Policy::FULL),
        Caller::background(Policy::FULL),
        Caller::web(Policy::FULL),
    ] {
        for (m, p) in [
            ("recovery.create", json!({})),
            ("secret.set", json!({"id":"foo"})),
            ("library.encrypt", json!({"kind":"note","id":"paper"})),
        ] {
            assert_eq!(
                a.as_caller(&caller, m, p).unwrap_err().code,
                "needs_local_confirmation"
            );
        }
    }
    assert!(!a.key().exists());
    assert!(a
        .run("secret.set", json!({"id":"foo","value":VALUE}))
        .is_err());
    assert_eq!(
        a.run("recovery.create", json!({})).unwrap_err().code,
        "blocked"
    );
    assert_eq!(a.head(), before);
    assert!(!a.s.files(&before).unwrap().contains_key(WRAP));
    assert!(
        !a.key().exists(),
        "nothing is made before the passphrase is typed"
    );
    a.input = Rc::new(Input::default());
    a.create();
    assert_ne!(a.head(), before);
    assert_eq!(fs::metadata(a.key()).unwrap().mode() & 0o777, 0o600);
}
/// A person typing holds up nothing else on this machine, and what they typed is only used for
/// the plan they confirmed.
#[test]
fn typing_holds_no_lock_and_is_discarded_when_the_plan_changed() {
    let a = Device::source();
    let now = a.env().clone().with_lock_wait(Duration::ZERO);
    let free = Rc::new(Cell::new(0));
    let during = |act: Box<dyn FnOnce()>| {
        let (now, free) = (now.clone(), free.clone());
        a.input.at_ask.replace(Some(Box::new(move || {
            drop(now.lock().expect("the lock is free while a person types"));
            drop(now.round().expect("and a sync may run"));
            free.set(free.get() + 1);
            act();
        })));
    };
    during(Box::new(|| ()));
    a.create();
    during(Box::new(|| ()));
    a.run("secret.set", json!({"id":"paper"})).unwrap();
    assert_eq!(free.get(), 2);

    // Another value is saved meanwhile: this one belongs to a plan that is gone.
    let env = a.env().clone();
    let kept = |a: &Device| a.run("secret.list", json!({})).unwrap()["drafts"].clone();
    during(Box::new(move || {
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(Yes));
        with_local_input(Rc::new(Input::default()), || {
            Service::new(env).call_with(
                &caller,
                "secret.set",
                json!({"id":"other"}),
                handler("secret.set").unwrap(),
            )
        })
        .unwrap();
    }));
    let state = a.env().paths().state();
    let e = a.run("secret.set", json!({"id":"third"})).unwrap_err();
    assert_eq!(
        (e.code.as_str(), &e.details.unwrap()["typed"]),
        ("plan_changed", &json!("discarded"))
    );
    assert_eq!(kept(&a), json!(["other", "paper"]));
    nowhere(&state, VALUE.as_bytes());

    // Closing the input changes nothing, and is told apart from a failure. What the host said
    // stays with the host.
    for (code, answer) in [
        ("confirmation_declined", "confirmation_declined"),
        ("io_error", "blocked"),
    ] {
        a.input.fails.replace(Some(code));
        for (method, params) in [
            ("secret.set", json!({"id":"third"})),
            ("recovery.create", json!({})),
        ] {
            let e = a.run(method, params).unwrap_err();
            assert_eq!(e.code, answer, "{method}");
            assert_eq!(
                e.details
                    .as_ref()
                    .is_some_and(|d| d["reason"] == "input_cancelled"),
                answer != "blocked"
            );
            assert!(!format!("{e:?}").contains("host words"));
        }
    }
    a.input.fails.replace(None);
    assert_eq!(kept(&a), json!(["other", "paper"]));
}
/// No file below `dir` has `bytes` in it.
fn nowhere(dir: &Path, bytes: &[u8]) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            nowhere(&path, bytes);
        } else if let Ok(all) = fs::read(&path) {
            assert!(!all.windows(bytes.len()).any(|w| w == bytes), "{path:?}");
        }
    }
}
#[test]
fn refuses_hand_edits_and_skill_symlinks_without_writing() {
    let a = Device::source();
    let before = a.head();
    fs::write(a.active.join("notes/paper.md"), "hand edit").unwrap();
    assert_eq!(
        a.run("library.encrypt", json!({"kind":"note","id":"paper"}))
            .unwrap_err()
            .code,
        "external_change"
    );
    assert_eq!(
        fs::read_to_string(a.active.join("notes/paper.md")).unwrap(),
        "hand edit"
    );
    let package = a.active.join("skills/paper");
    fs::create_dir_all(&package).unwrap();
    symlink(a.active.join("notes/paper.md"), package.join("SKILL.md")).unwrap();
    assert!(a
        .run("library.encrypt", json!({"kind":"skill","id":"paper"}))
        .is_err());
    assert_eq!(a.head(), before);
    assert!(!a.key().exists());
}
#[test]
fn file_store_never_adopts_a_link_a_permissive_key_or_a_lost_identity() {
    let a = Device::source();
    a.create();
    let original = fs::read(a.key()).unwrap();
    let outside = a.env().home().join("elsewhere");
    fs::rename(a.key(), &outside).unwrap();
    let set = || a.run("secret.set", json!({"id":"paper"}));
    assert!(set().is_err());
    assert!(!a.key().exists());
    symlink(&outside, a.key()).unwrap();
    assert!(set().is_err());
    fs::remove_file(a.key()).unwrap();
    fs::hard_link(&outside, a.key()).unwrap();
    assert!(set().is_err());
    fs::remove_file(a.key()).unwrap();
    private(&a.key(), &original);
    fs::set_permissions(a.key(), fs::Permissions::from_mode(0o644)).unwrap();
    assert!(set().is_err());
    assert_eq!(fs::read(&outside).unwrap(), original);
}

fn edit(s: &Staging, lock: &TxLock, entries: &[(&str, Vec<u8>)]) -> String {
    let head = s.head().unwrap().unwrap();
    let changes = entries
        .iter()
        .map(|(p, b)| RepoFileChange {
            path: p.to_string(),
            before: s.show(&head, p).unwrap().map(|b| {
                RepoBlob {
                    content: b,
                    executable: false,
                }
                .entry()
            }),
            after: Some(RepoBlob {
                content: b.clone(),
                executable: false,
            }),
        })
        .collect();
    s.commit(
        lock,
        &RepoChangeset {
            parent: Some(head),
            message: "edit: reviewed fixture".into(),
            changes,
        },
    )
    .unwrap()
}
fn raw_push(a: &Device, oid: &str) {
    git(
        a.s.dir(),
        &[
            "push",
            "--no-follow-tags",
            a.remote.to_str().unwrap(),
            &format!("{oid}:refs/heads/main"),
        ],
    );
}
#[test]
fn pairing_code_and_local_approval_precede_rotation_then_revoke_before_ordinary_conflict() {
    let a = Device::source();
    a.create();
    a.run("secret.set", json!({"id":"paper"})).unwrap();
    a.run("secret.publish", json!({})).unwrap();
    let b = Device::new("second", Some(&a.remote), Rc::new(Input::default()));
    let before = b.run("device.list", json!({})).unwrap();
    assert_eq!(
        before["this_device"],
        json!({"id":"second","member":false,"key":null}),
        "{before}"
    );
    let request = b.run("device.request", json!({})).unwrap();
    a.pull().unwrap();
    let req = "secrets/pending/second.toml";
    assert!(a.text(req).contains("request_id"));
    // Both devices show the code and fingerprint of the same key.
    let asked = b.run("device.list", json!({})).unwrap();
    assert_eq!(
        asked["this_device"],
        json!({"id":"second","member":false,"key":"file","pairing_code":request["pairing_code"]}),
        "{asked}"
    );
    let waiting = a.run("device.list", json!({})).unwrap();
    assert_eq!(
        waiting["pending"],
        json!([{
            "device": "second",
            "pairing_code": request["pairing_code"],
            "fingerprint": waiting["pending"][0]["fingerprint"],
        }]),
        "{waiting}"
    );
    assert!(waiting["pending"][0]["fingerprint"].is_string());
    assert_eq!(
        waiting["this_device"],
        json!({"id":"first","member":true,"key":"file"}),
        "{waiting}"
    );
    let preview = a.as_caller(
        &Caller::mcp(Policy::FULL),
        "device.approve",
        json!({"device":"second"}),
    );
    assert_eq!(preview.unwrap_err().code, "needs_local_confirmation");
    struct CheckCode(String);
    impl LocalConfirmer for CheckCode {
        fn confirm(&self, r: &ConfirmationRequest) -> Decision {
            if r.summary.iter().any(|line| line.contains(&self.0)) {
                continuo_core::v2::contract::owner::testing::approve(r)
            } else {
                Decision::Decline
            }
        }
    }
    let approve_device = |code: &str| {
        a.as_caller(
            &Caller::app(Policy::FULL, Box::new(CheckCode(code.into()))),
            "device.approve",
            json!({"device":"second"}),
        )
    };
    assert!(approve_device("wrong-code").is_err());
    approve_device(request["pairing_code"].as_str().unwrap()).unwrap();
    assert!(a.s.show(&a.head(), req).unwrap().is_none());
    assert!(a.run("device.approve", json!({"device":"second"})).is_err());
    assert_eq!(b.pull().unwrap_err().code, "blocked");
    assert!(b
        .run("device.confirm_recipient", json!({"generation":1}))
        .is_err());
    b.run("device.confirm_recipient", json!({"generation":2}))
        .unwrap();
    b.pull().unwrap();
    assert_eq!(b.plaintext("secrets/paper.age"), VALUE.as_bytes());
    let joined = b.run("device.list", json!({})).unwrap();
    assert_eq!(joined["pending"], json!([]), "{joined}");
    assert_eq!(
        joined["this_device"],
        json!({"id":"second","member":true,"key":"file"}),
        "{joined}"
    );
    b.run("secret.set", json!({"id":"offline"})).unwrap();
    let local = edit(
        &b.s,
        &b.lock(),
        &[("notes/paper.md", b"local note".to_vec())],
    );
    grades::check("device.revoke", || {
        a.run("device.revoke", json!({"device":"second"}))
    })
    .unwrap();
    let remote = edit(
        &a.s,
        &a.lock(),
        &[("notes/paper.md", b"remote note".to_vec())],
    );
    a.s.push(&a.lock()).unwrap();
    assert_eq!(b.pull().unwrap_err().code, "blocked");
    let status = b.run("secret.list", json!({})).unwrap();
    assert_eq!(status["paused"], true);
    assert_eq!(status["drafts"], json!(["offline"]));
    assert!(b.run("secret.publish", json!({})).is_err());
    assert!(b
        .run("device.confirm_recipient", json!({"generation":3}))
        .is_err());
    assert_eq!(b.head(), local);
    assert_eq!(git(&a.remote, &["rev-parse", "main"]), remote);
    assert!(git(&a.remote, &["log", "main", "--", "secrets/offline.age"]).is_empty());
    let key: Identity = fs::read_to_string(b.key()).unwrap().parse().unwrap();
    let ciphertext = a.bytes("secrets/paper.age");
    assert!(age::Decryptor::new(&ciphertext[..])
        .unwrap()
        .decrypt(std::iter::once(&key as &dyn age::Identity))
        .is_err());
}
/// Whoever can write the repository may swap the key in a request, and add a code or
/// fingerprint of their own. What the approving device shows comes from the key that is there,
/// what the asking device shows from the key it made, so the two codes differ. Neither reads
/// the private key: a keychain would ask.
#[test]
fn a_swapped_pairing_key_shows_a_different_code_than_the_asking_device() {
    let a = Device::source();
    a.create();
    let b = Device::new("second", Some(&a.remote), Rc::new(Input::default()));
    let request = b.run("device.request", json!({})).unwrap();
    a.pull().unwrap();
    let honest = a.run("device.list", json!({})).unwrap()["pending"][0].clone();
    assert_eq!(honest["pairing_code"], request["pairing_code"]);
    let req = "secrets/pending/second.toml";
    let mut swapped: toml::Table = a.text(req).parse().unwrap();
    swapped["public_key"] = Identity::generate().to_public().to_string().into();
    let body = toml_edit::ser::to_string(&swapped).unwrap();
    edit(&a.s, &a.lock(), &[(req, body.into_bytes())]);
    fs::rename(a.key(), a.key().with_extension("away")).unwrap();
    fs::rename(b.key(), b.key().with_extension("away")).unwrap();
    let shown = a.run("device.list", json!({})).unwrap()["pending"][0].clone();
    assert_eq!(shown["device"], "second");
    for field in ["pairing_code", "fingerprint"] {
        assert!(shown[field].is_string(), "{shown}");
        assert_ne!(shown[field], honest[field], "{field}");
    }
    let own = b.run("device.list", json!({})).unwrap()["this_device"].clone();
    assert_eq!(own["pairing_code"], request["pairing_code"], "{own}");

    // A request nobody can check has neither, whatever it claims.
    let claims = format!(
        "pairing_code = {}\nfingerprint = {}\n",
        honest["pairing_code"], honest["fingerprint"]
    );
    edit(&a.s, &a.lock(), &[(req, claims.into_bytes())]);
    assert_eq!(
        a.run("device.list", json!({})).unwrap()["pending"],
        json!([{"device":"second","pairing_code":null,"fingerprint":null}])
    );
}
#[test]
fn same_generation_different_recipient_set_cannot_be_approved_or_publish_a_draft() {
    let a = Device::source();
    a.create();
    a.run("secret.set", json!({"id":"paper"})).unwrap();
    let old = a.head();
    let b = Device::new("other", Some(&a.remote), Rc::new(Input::default()));
    let mut list: toml::Table = toml::from_str(&b.text(LIST)).unwrap();
    list.insert(
        "recovery".into(),
        toml::Value::String(Identity::generate().to_public().to_string()),
    );
    let oid = edit(
        &b.s,
        &b.lock(),
        &[(LIST, toml_edit::ser::to_string(&list).unwrap().into_bytes())],
    );
    raw_push(&b, &oid);
    assert!(a.run("secret.publish", json!({})).is_err());
    assert!(a
        .run("device.confirm_recipient", json!({"generation":1}))
        .is_err());
    assert_eq!(a.head(), old);
    assert_eq!(
        a.run("secret.list", json!({})).unwrap()["drafts"],
        json!(["paper"])
    );
    assert!(!a.s.files(&old).unwrap().contains_key("secrets/paper.age"));
}
#[test]
fn concurrent_publication_abandons_only_the_unpublished_child_and_keeps_drafts() {
    let a = Device::source();
    a.create();
    a.run("secret.set", json!({"id":"paper"})).unwrap();
    let head = a.head();
    let b = Device::new("other", Some(&a.remote), Rc::new(Input::default()));
    let winner = edit(
        &b.s,
        &b.lock(),
        &[("notes/paper.md", b"concurrent".to_vec())],
    );
    let other = winner.clone();
    a.input
        .at_create
        .replace(Some(Box::new(move || raw_push(&b, &other))));
    assert_eq!(
        a.run("recovery.create", json!({})).unwrap_err().code,
        "push_rejected"
    );
    assert_eq!(a.head(), head);
    assert_eq!(git(&a.remote, &["rev-parse", "main"]), winner);
    assert_eq!(
        a.run("secret.list", json!({})).unwrap()["drafts"],
        json!(["paper"])
    );
    a.pull().unwrap();
    a.run("secret.publish", json!({})).unwrap();
    assert_eq!(a.s.parents(&a.head()).unwrap(), [winner]);
    assert_eq!(a.plaintext("secrets/paper.age"), VALUE.as_bytes());
}
#[test]
fn wrong_recovery_passphrase_cannot_admit_a_new_device() {
    let a = Device::source();
    a.create();
    let input = Rc::new(Input::default());
    input.phrase.replace(Some("wrong".to_owned().into()));
    let b = Device::new("other", Some(&a.remote), input);
    assert!(b.run("recovery.create", json!({})).is_err());
    assert_eq!(a.head(), b.head());
    assert_eq!(git(&a.remote, &["rev-parse", "main"]), a.head());
}

fn encrypted_package() -> Device {
    let a = Device::source();
    a.create();
    let dir = a.active.join("skills/paper");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("SKILL.md"), SKILL).unwrap();
    a.run("library.encrypt", json!({"id":"paper","kind":"skill"}))
        .unwrap();
    assert!(!dir.exists());
    // Keep an independently installed original for interruption / corruption tests.
    let vault = a.vault();
    let original = a.env().home().join("previous-copy");
    let proof = approve(&vault.copy_binding("paper", &original).unwrap());
    vault
        .install_copy(&a.lock(), "paper", &original, &proof)
        .unwrap();
    a
}
#[test]
fn interrupted_publication_preserves_the_original_and_blocks_install_until_reconciled() {
    let a = encrypted_package();
    let before = a.head();
    // The connection is lost while the commit is on its way: nobody can say whether it arrived.
    let offline = a.remote.with_extension("away");
    let hook = a.remote.join("hooks/pre-receive");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    let lose = format!(
        "#!/bin/sh\nmv '{}' '{}'\nexit 1\n",
        a.remote.display(),
        offline.display()
    );
    fs::write(&hook, lose).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(a.run("recovery.create", json!({})).is_err());
    assert_ne!(a.head(), before);
    let destination = a.env().home().join("interrupted");
    let vault = a.vault();
    let proof = approve(&vault.copy_binding("paper", &destination).unwrap());
    assert!(vault
        .install_copy(&a.lock(), "paper", &destination, &proof)
        .is_err());
    assert!(!destination.exists());
    assert!(a.run("secret.set", json!({"id":"paper"})).is_err());
    assert_eq!(
        fs::read_to_string(a.env().home().join("previous-copy/SKILL.md")).unwrap(),
        SKILL
    );
    fs::rename(offline, &a.remote).unwrap();
    fs::remove_file(hook).unwrap();
    a.vault().reconcile(&a.lock()).unwrap();
    assert_eq!(a.head(), before);
    assert_eq!(git(&a.remote, &["rev-parse", "main"]), before);
    assert!(a
        .vault()
        .install_copy(&a.lock(), "paper", &destination, &proof)
        .is_err());
}
#[test]
fn authenticated_but_damaged_tar_or_modified_ciphertext_never_installs() {
    use std::io::Write;
    let a = encrypted_package();
    let path = "skills/paper.tar.age";
    let key: Identity = fs::read_to_string(a.key()).unwrap().parse().unwrap();
    let mut out =
        age::Encryptor::with_recipients(std::iter::once(&key.to_public() as &dyn age::Recipient))
            .unwrap()
            .wrap_output(vec![])
            .unwrap();
    out.write_all(&raw_tar(&[("SKILL.md", b'0'), ("../escape", b'0')]))
        .unwrap();
    let mut corrupt = out.finish().unwrap();
    for i in 0..2 {
        if i == 1 {
            *corrupt.last_mut().unwrap() ^= 1;
        }
        let previous = sha256_hex(&a.bytes(path));
        let manifest = a.text(MANIFEST).replace(&previous, &sha256_hex(&corrupt));
        let oid = edit(
            &a.s,
            &a.lock(),
            &[(path, corrupt.clone()), (MANIFEST, manifest.into_bytes())],
        );
        raw_push(&a, &oid);
        let dest = a.env().home().join("test-install");
        let vault = a.vault();
        let proof = approve(&vault.copy_binding("paper", &dest).unwrap());
        assert!(vault
            .install_copy(&a.lock(), "paper", &dest, &proof)
            .is_err());
        assert!(!dest.exists());
        assert!(!a.env().home().join("escape").exists());
        assert_eq!(
            fs::read_to_string(a.env().home().join("previous-copy/SKILL.md")).unwrap(),
            SKILL
        );
    }
}
#[test]
fn after_local_review_the_exact_source_is_rechecked_before_any_publication() {
    struct Edit(PathBuf);
    impl LocalConfirmer for Edit {
        fn confirm(&self, r: &ConfirmationRequest) -> Decision {
            fs::write(&self.0, "new draft").unwrap();
            continuo_core::v2::contract::owner::testing::approve(r)
        }
    }
    let a = Device::source();
    let head = a.head();
    let original = a.active.join("notes/untracked.md");
    fs::write(&original, "original").unwrap();
    let err = a
        .as_caller(
            &Caller::app(Policy::FULL, Box::new(Edit(original.clone()))),
            "library.encrypt",
            json!({"id":"untracked","kind":"note"}),
        )
        .unwrap_err();
    assert_eq!(err.code, "confirmation_stale");
    assert_eq!(fs::read_to_string(original).unwrap(), "new draft");
    assert_eq!(a.head(), head);
    assert!(!a.key().exists());
}
#[test]
fn active_local_secret_drafts_never_authorize_plain_git_push_and_forget_records_a_tombstone() {
    let a = Device::source();
    a.create();
    let old = a.head();
    let external = edit(
        &a.s,
        &a.lock(),
        &[(
            "secrets/pending/other.toml",
            format!(
                "request_id = '{}'\npublic_key = '{}'\n",
                uuid::Uuid::new_v4(),
                Identity::generate().to_public()
            )
            .into_bytes(),
        )],
    );
    {
        let lock = a.lock();
        let v = a.vault();
        assert!(a
            .s
            .push_checked(&lock, &external, None, &|r| v.check(&lock, r))
            .is_err());
        assert!(a
            .s
            .fetch_incoming(&lock, &Drafts::new(), &|r| v.check(&lock, r))
            .is_err());
    }
    assert_eq!(git(&a.remote, &["rev-parse", "main"]), old);
    git(
        a.s.dir(),
        &["update-ref", "refs/heads/main", &old, &external],
    );
    a.run("secret.set", json!({"id":"paper"})).unwrap();
    a.run("secret.publish", json!({})).unwrap();
    grades::check("secret.forget", || {
        a.run("secret.forget", json!({"id":"paper"}))
    })
    .unwrap();
    assert!(a.s.show(&a.head(), "secrets/paper.age").unwrap().is_none());
    assert!(a.text("deleted/secrets/paper.toml").contains("previous"));
}
#[test]
fn first_run_fallback_binds_the_store_and_replaces_only_the_placeholder() {
    use continuo_core::v2::secrets::identity::Backend;
    let a = Device::source();
    let local = a.env().paths().local_toml();
    private(
        &local,
        "key = 'keychain:continuo'\n# hand-written layout choice\n",
    );
    let mut vault = a.vault();
    let wrong = approve(&vault.setup_binding(Backend::Keychain).unwrap());
    assert!(vault.setup(&a.lock(), Backend::File, &wrong).is_err());
    assert!(!a.key().exists());
    let proof = approve(&vault.setup_binding(Backend::File).unwrap());
    let public = vault.setup(&a.lock(), Backend::File, &proof).unwrap();
    let config = fs::read_to_string(&local).unwrap();
    assert!(
        config.contains(Backend::File.reference())
            && config.contains("# hand-written layout choice")
    );
    assert!(!config.contains("AGE-SECRET-KEY-"));
    assert!(a.vault().setup_binding(Backend::Keychain).is_err());
    fs::remove_file(local).unwrap();
    a.create();
    assert!(a.text(LIST).contains(&public));
}

// Cross-review fixtures. All remotes and identities are temporary.
#[derive(Clone, Default)]
struct Record(std::sync::Arc<std::sync::Mutex<Vec<String>>>);
impl LocalConfirmer for Record {
    fn confirm(&self, r: &ConfirmationRequest) -> Decision {
        self.0.lock().unwrap().extend(r.summary.clone());
        continuo_core::v2::contract::owner::testing::approve(r)
    }
}
impl Record {
    fn caller(&self) -> Caller {
        Caller::app(Policy::FULL, Box::new(self.clone()))
    }
    fn text(&self) -> String {
        self.0.lock().unwrap().join("\n")
    }
}
fn decrypts(key: &Identity, bytes: &[u8]) -> bool {
    age::Decryptor::new(bytes)
        .unwrap()
        .decrypt(std::iter::once(key as &dyn age::Identity))
        .is_ok()
}

#[test]
fn review_sync_before_pairing_or_recovery_does_not_stick() {
    let a = Device::source();
    a.create();
    let b = Device::new("second", Some(&a.remote), Rc::new(Input::default()));
    b.pull().unwrap();
    assert_eq!(b.run("device.list", json!({})).unwrap()["paused"], false);
    let req = b.run("device.request", json!({})).unwrap();
    assert_eq!(req["pairing_code"].as_str().unwrap().len(), 39);
    assert!(b
        .run("device.confirm_recipient", json!({"generation":1}))
        .is_err());
    a.pull().unwrap();
    a.run("device.approve", json!({"device":"second"})).unwrap();
    assert!(b.pull().is_err());
    let seen = Record::default();
    b.as_caller(
        &seen.caller(),
        "device.confirm_recipient",
        json!({"generation":2}),
    )
    .unwrap();
    assert!(seen.text().contains("新增设备「second」"));
    b.pull().unwrap();
    let c = Device::new("third", Some(&a.remote), a.input.clone());
    c.pull().unwrap();
    let seen = Record::default();
    c.as_caller(&seen.caller(), "recovery.create", json!({}))
        .unwrap();
    assert!(seen.text().contains("共 4 方"));
    assert!(seen.text().contains("另一台可信设备"));
    assert!(c.text(LIST).contains("third"));
}

#[test]
fn review_legacy_nonmember_pause_is_cleared_after_fresh_fetch() {
    let a = Device::source();
    a.create();
    let b = Device::new("second", Some(&a.remote), Rc::new(Input::default()));
    let state = b.env().paths().state().join("secrets/device.json");
    fs::create_dir_all(state.parent().unwrap()).unwrap();
    private(&state, json!({"hold":b.head(),"drafts":{}}).to_string());
    b.run("device.request", json!({})).unwrap();
    assert_eq!(b.run("device.list", json!({})).unwrap()["paused"], false);
}

#[test]
fn review_offline_third_device_never_encrypts_to_revoked_device() {
    let a = Device::source();
    a.create();
    a.run("secret.set", json!({"id":"paper"})).unwrap();
    a.run("secret.publish", json!({})).unwrap();
    let b = Device::new("second", Some(&a.remote), Rc::new(Input::default()));
    b.run("device.request", json!({})).unwrap();
    a.pull().unwrap();
    a.run("device.approve", json!({"device":"second"})).unwrap();
    let c = Device::new("third", Some(&a.remote), Rc::new(Input::default()));
    c.run("device.request", json!({})).unwrap();
    a.pull().unwrap();
    a.run("device.approve", json!({"device":"third"})).unwrap();
    let gen = |d: &Device| -> u64 {
        let t: toml::Table = toml::from_str(&d.text(LIST)).unwrap();
        t["generation"].as_integer().unwrap() as u64
    };
    let _ = c.pull();
    c.run("device.confirm_recipient", json!({"generation":gen(&a)}))
        .unwrap();
    c.pull().unwrap();
    // C goes offline and edits a secret.
    c.run("secret.set", json!({"id":"late"})).unwrap();
    // A revokes B meanwhile.
    a.run("device.revoke", json!({"device":"second"})).unwrap();
    let g = gen(&a);
    // C comes back: publication must pause until the new list is confirmed.
    assert!(c.run("secret.publish", json!({})).is_err());
    assert!(c.pull().is_err());
    let seen = Record::default();
    c.as_caller(
        &seen.caller(),
        "device.confirm_recipient",
        json!({"generation":g}),
    )
    .unwrap();
    assert!(seen.text().contains("移除设备「second」"));
    c.pull().unwrap();
    c.run("secret.publish", json!({})).unwrap();
    let bkey: Identity = fs::read_to_string(b.key()).unwrap().parse().unwrap();
    let akey: Identity = fs::read_to_string(a.key()).unwrap().parse().unwrap();
    let late = c.bytes("secrets/late.age");
    assert!(
        !decrypts(&bkey, &late),
        "revoked device can read the new value"
    );
    assert!(decrypts(&akey, &late));
    for p in c.s.files(&c.head()).unwrap().keys() {
        if p.ends_with(".age") && p != WRAP {
            assert!(
                !decrypts(&bkey, &c.bytes(p)),
                "{p} still readable by revoked device"
            );
        }
    }
}

#[test]
fn review_forged_local_approval_blocks_confirmation_and_publication() {
    let a = Device::source();
    a.create();
    let b = Device::new("other", Some(&a.remote), Rc::new(Input::default()));
    // The extra device falsely attributes its own approval to this machine.
    let mut list: toml::Table = toml::from_str(&b.text(LIST)).unwrap();
    let evil = Identity::generate();
    {
        let devices = list["devices"].as_array_mut().unwrap();
        devices.push(toml::Value::Table({
            let mut t = toml::Table::new();
            t.insert("id".into(), "first-laptop".into());
            t.insert("public_key".into(), evil.to_public().to_string().into());
            t.insert(
                "joined_at".into(),
                toml::Value::String("2026-12-21T00:00:00Z".into()),
            );
            t.insert("approved_by".into(), "first".into());
            t
        }));
    }
    list.insert("generation".into(), toml::Value::Integer(2));
    let oid = edit(
        &b.s,
        &b.lock(),
        &[(LIST, toml_edit::ser::to_string(&list).unwrap().into_bytes())],
    );
    raw_push(&b, &oid);
    assert!(a.pull().is_err());
    let seen = Record::default();
    let error = a
        .as_caller(
            &seen.caller(),
            "device.confirm_recipient",
            json!({"generation":2}),
        )
        .unwrap_err();
    assert!(error.message.contains("签发记录"));
    assert!(seen.text().is_empty());
    assert!(a.run("secret.set", json!({"id":"paper"})).is_err());
    assert!(a.run("secret.publish", json!({})).is_err());
    assert_eq!(git(&a.remote, &["rev-parse", "main"]), oid);
    assert!(a.s.show(&a.head(), "secrets/paper.age").unwrap().is_none());
}

#[test]
fn review_one_bad_ciphertext_blocks_whole_recovery() {
    let a = Device::source();
    a.create();
    a.run("secret.set", json!({"id":"paper"})).unwrap();
    a.run("secret.publish", json!({})).unwrap();
    let (m, p) = cli::parse(&["notes/paper.md".into()]).unwrap();
    a.run(m, p).unwrap();
    // A stray secret encrypted only to an unknown key, manifest updated consistently
    // (e.g. a device that published with a key nobody else holds).
    let stray = {
        use std::io::Write;
        let k = Identity::generate();
        let mut w =
            age::Encryptor::with_recipients(std::iter::once(&k.to_public() as &dyn age::Recipient))
                .unwrap()
                .wrap_output(vec![])
                .unwrap();
        w.write_all(b"x").unwrap();
        w.finish().unwrap()
    };
    let t: toml::Table = toml::from_str(&a.text(LIST)).unwrap();
    let g = t["generation"].as_integer().unwrap();
    let mut mt: toml::Table = toml::from_str(&a.text(MANIFEST)).unwrap();
    {
        let files = mt.get_mut("files").unwrap().as_array_mut().unwrap();
        let mut it = toml::Table::new();
        it.insert("path".into(), "secrets/stray.age".into());
        it.insert("generation".into(), toml::Value::Integer(g));
        it.insert("sha256".into(), sha256_hex(&stray).into());
        files.push(toml::Value::Table(it));
    }
    let manifest = toml_edit::ser::to_string(&mt).unwrap();
    let oid = edit(
        &a.s,
        &a.lock(),
        &[
            ("secrets/stray.age", stray),
            (MANIFEST, manifest.into_bytes()),
        ],
    );
    raw_push(&a, &oid);
    let b = Device::new("second", Some(&a.remote), a.input.clone());
    let before = b.head();
    let r = b.run("recovery.create", json!({}));
    assert_eq!(b.head(), before);
    assert!(r.unwrap_err().message.contains("secrets/stray.age"));
}

#[test]
fn review_wrong_passphrase_then_correct_and_damaged_wrap() {
    let a = Device::source();
    a.create();
    let input = Rc::new(Input::default());
    input.phrase.replace(Some("wrong-words".to_owned().into()));
    let b = Device::new("second", Some(&a.remote), input.clone());
    let r = b.run("recovery.create", json!({}));
    assert!(r.unwrap_err().message.contains("口令"));
    input.phrase.replace(a.input.phrase.borrow().clone());
    let r = b.run("recovery.create", json!({}));
    assert!(r.is_ok());
    // Damaged wrap: flip one byte / truncate.
    let c0 = Device::source();
    c0.create();
    for mode in ["flip", "truncate"] {
        let mut w = c0.bytes(WRAP);
        if mode == "flip" {
            let n = w.len() - 3;
            w[n] ^= 1;
        } else {
            w.truncate(w.len() - 10);
        }
        let oid = edit(&c0.s, &c0.lock(), &[(WRAP, w)]);
        raw_push(&c0, &oid);
        let d = Device::new("fresh", Some(&c0.remote), c0.input.clone());
        let before = d.head();
        let r = d.run("recovery.create", json!({}));
        assert!(r.is_err());
        assert_eq!(d.head(), before);
        assert_eq!(git(&c0.remote, &["rev-parse", "main"]), oid);
        // restore for next round
        let good = c0.s.show(&format!("{oid}~1"), WRAP).unwrap().unwrap();
        let oid2 = edit(&c0.s, &c0.lock(), &[(WRAP, good)]);
        raw_push(&c0, &oid2);
    }
}

#[test]
fn review_unmanifested_ciphertext_stops_before_revocation() {
    let a = Device::source();
    a.create();
    let b = Device::new("second", Some(&a.remote), Rc::new(Input::default()));
    b.run("device.request", json!({})).unwrap();
    a.pull().unwrap();
    a.run("device.approve", json!({"device":"second"})).unwrap();
    let _ = b.pull();
    let t: toml::Table = toml::from_str(&a.text(LIST)).unwrap();
    b.run(
        "device.confirm_recipient",
        json!({"generation": t["generation"].as_integer().unwrap()}),
    )
    .unwrap();
    b.pull().unwrap();
    let bkey: Identity = fs::read_to_string(b.key()).unwrap().parse().unwrap();
    // Another tool/device commits a ciphertext without a manifest entry.
    let extra = {
        use std::io::Write;
        let akey: Identity = fs::read_to_string(a.key()).unwrap().parse().unwrap();
        let rs = [akey.to_public(), bkey.to_public()];
        let mut w = age::Encryptor::with_recipients(rs.iter().map(|r| r as &dyn age::Recipient))
            .unwrap()
            .wrap_output(vec![])
            .unwrap();
        w.write_all(b"extra").unwrap();
        w.finish().unwrap()
    };
    // Bypass Staging validation: a plain git client with push access.
    let work = b.env().home().join("plain");
    git(
        b.env().home(),
        &[
            "clone",
            "-q",
            b.remote.to_str().unwrap(),
            work.to_str().unwrap(),
        ],
    );
    fs::write(work.join("notes/extra.md.age"), &extra).unwrap();
    git(&work, &["add", "notes/extra.md.age"]);
    git(
        &work,
        &[
            "-c",
            "user.name=x",
            "-c",
            "user.email=x@x",
            "commit",
            "-qm",
            "extra",
        ],
    );
    git(&work, &["push", "-q", "origin", "HEAD:main"]);
    assert_eq!(a.pull().unwrap_err().code, "scan_rejected");
    assert!(a.run("device.revoke", json!({"device":"second"})).is_err());
    assert!(a.s.show(&a.head(), "notes/extra.md.age").unwrap().is_none());
}

#[test]
fn review_first_encrypt_removes_untracked_plaintext_from_active_tree() {
    let a = Device::source();
    a.create();
    let path = a.active.join("notes/fresh.md");
    fs::write(&path, NOTE).unwrap();
    let seen = Record::default();
    let result = a
        .as_caller(
            &seen.caller(),
            "library.encrypt",
            json!({"kind":"note","id":"fresh"}),
        )
        .unwrap();
    assert!(seen.text().contains("删除本机的明文 notes/fresh.md"));
    assert!(result["notice"].as_str().unwrap().contains("删除"));
    assert!(!path.exists());
    assert!(!git(
        &a.active,
        &["status", "--porcelain", "--untracked-files=all"]
    )
    .contains("notes/fresh.md"));
    assert!(git(
        &a.remote,
        &["log", "--format=%H", "main", "--", "notes/fresh.md"]
    )
    .is_empty());
    assert_eq!(a.plaintext("notes/fresh.md.age"), NOTE.as_bytes());
}

#[test]
fn cleanup_failure_after_confirmed_push_reports_once_and_unpauses() {
    use continuo_core::v2::contract::{digest_json, NodeState, RepoEntry};

    let a = Device::source();
    a.create();
    let state_path = a.env().paths().state().join("secrets/device.json");
    let mut state: Value = serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
    let parent = a.head();
    let path = a.active.join("notes/fresh.md");
    private(&path, NOTE);
    let active = a.s.worktree_head(&a.active).unwrap().unwrap();
    let meta = fs::symlink_metadata(&a.active).unwrap();
    let checkout = digest_json(&(&a.active, &active, meta.dev(), meta.ino())).unwrap();
    let digest = NodeState::file_mode(NOTE.as_bytes(), 0o600).sha256();
    a.run("library.encrypt", json!({"kind":"note","id":"fresh"}))
        .unwrap();
    let child = a.head();

    // Replay the crash window after remote acceptance and before local cleanup.
    // Reconstruct the durable intent from the actual published child.
    let after: BTreeMap<_, _> =
        a.s.changed(&parent, &child)
            .unwrap()
            .into_iter()
            .map(|p| {
                let entry =
                    a.s.show(&child, &p)
                        .unwrap()
                        .map(|b| RepoEntry::of(&b, false));
                (p, entry)
            })
            .collect();
    state["pending"] = json!({
        "parent":parent, "remote":state["approved"]["remote"], "public":state["approved"]["public"],
        "after":after, "clear_drafts":false,
        "cleanup":{"checkout":checkout, "nodes":{"notes/fresh.md":digest}}
    });
    private(&state_path, serde_json::to_vec(&state).unwrap());
    // A new hard link makes the protected read fail, even with unchanged bytes.
    let other = a.env().home().join("other.md");
    private(&other, NOTE);
    fs::hard_link(&other, &path).unwrap();
    let error = a.vault().reconcile(&a.lock()).unwrap_err();
    assert_eq!(error.code, "external_change");
    assert_eq!(error.details.as_ref().unwrap()["published"], true);
    assert_eq!(error.details.as_ref().unwrap()["cleanup_error"], "blocked");
    assert!(error.message.contains("密文已发布"));
    assert!(error.message.contains("文件保护检查未通过"));
    assert!(!format!("{error:?}").contains("Private paper note"));
    assert!(!format!("{error:?}").contains(path.to_str().unwrap()));
    assert_eq!(fs::read(&path).unwrap(), NOTE.as_bytes());
    a.vault().reconcile(&a.lock()).unwrap();
    assert_eq!(a.run("device.list", json!({})).unwrap()["paused"], false);
    a.run("secret.set", json!({"id":"later"})).unwrap();
    assert_eq!(a.head(), child);
    assert_eq!(git(&a.remote, &["rev-parse", "main"]), child);
    assert_eq!(a.plaintext("notes/fresh.md.age"), NOTE.as_bytes());
}

#[test]
fn publication_requires_network_and_admin_before_confirmation() {
    let a = Device::source();
    let policy = Policy {
        write: true,
        network: false,
        admin: true,
    };
    struct Never;
    impl LocalConfirmer for Never {
        fn confirm(&self, _: &ConfirmationRequest) -> Decision {
            panic!("must check permissions before confirmation")
        }
    }
    let caller = Caller::app(policy, Box::new(Never));
    for (m, p) in [
        ("library.encrypt", json!({"kind":"note","id":"paper"})),
        ("secret.forget", json!({"id":"paper"})),
        ("recovery.create", json!({})),
    ] {
        assert_eq!(
            a.as_caller(&caller, m, p).unwrap_err().code,
            "permission_denied"
        );
    }
}

#[test]
fn confirmation_highlights_changed_device_and_recovery_keys_before_approval() {
    let a = Device::source();
    a.create();
    let b = Device::new("second", Some(&a.remote), Rc::new(Input::default()));
    b.run("device.request", json!({})).unwrap();
    a.pull().unwrap();
    a.run("device.approve", json!({"device":"second"})).unwrap();
    assert!(b.pull().is_err());
    b.run("device.confirm_recipient", json!({"generation":2}))
        .unwrap();
    b.pull().unwrap();
    let mut list: toml::Table = toml::from_str(&a.text(LIST)).unwrap();
    list["generation"] = 3i64.into();
    list["recovery"] = Identity::generate().to_public().to_string().into();
    for d in list["devices"].as_array_mut().unwrap() {
        if d["id"].as_str() == Some("first") {
            d["public_key"] = Identity::generate().to_public().to_string().into();
        }
    }
    let oid = edit(
        &a.s,
        &a.lock(),
        &[(LIST, toml_edit::ser::to_string(&list).unwrap().into_bytes())],
    );
    raw_push(&a, &oid);
    assert!(b.pull().is_err());
    struct Decline(Record);
    impl LocalConfirmer for Decline {
        fn confirm(&self, r: &ConfirmationRequest) -> Decision {
            // Records what it was shown without approving (no verification is scripted).
            let mut shown = self.0 .0.lock().unwrap();
            shown.extend(r.summary.clone());
            shown.extend(r.details.clone());
            Decision::Decline
        }
    }
    let seen = Record::default();
    let caller = Caller::app(Policy::FULL, Box::new(Decline(seen.clone())));
    assert!(b
        .as_caller(&caller, "device.confirm_recipient", json!({"generation":3}))
        .is_err());
    let text = seen.text();
    assert!(text.contains("设备「first」换了钥匙"), "{text}");
    assert!(text.contains("恢复口令换过了"), "{text}");
    // Both keys can be compared, before and after.
    for line in ["first 的公钥指纹 ", "恢复公钥指纹 "] {
        let line = text.lines().find(|l| l.starts_with(line)).unwrap();
        let (before, after) = line.split_once(" → ").unwrap();
        assert!(!before.ends_with(after), "{line}");
    }
    assert_eq!(b.run("device.list", json!({})).unwrap()["paused"], true);
}

#[test]
fn stale_draft_identifies_only_the_conflicting_id_and_keeps_both_drafts() {
    let a = Device::source();
    a.create();
    let b = Device::new("second", Some(&a.remote), a.input.clone());
    b.create();
    assert!(a.pull().is_err());
    a.run("device.confirm_recipient", json!({"generation":2}))
        .unwrap();
    a.pull().unwrap();
    for id in ["paper", "spare"] {
        a.run("secret.set", json!({"id":id})).unwrap();
    }
    b.run("secret.set", json!({"id":"paper"})).unwrap();
    b.run("secret.publish", json!({})).unwrap();
    a.pull().unwrap();
    let before = a.head();
    let error = a.run("secret.publish", json!({})).unwrap_err();
    assert!(error.message.contains("paper"));
    assert!(!error.message.contains("spare"));
    assert_eq!(
        a.run("secret.list", json!({})).unwrap()["drafts"],
        json!(["paper", "spare"])
    );
    assert_eq!(a.head(), before);
}

/// `ApprovedBinding` for this one digest. When it approves a request that needs the device
/// owner, the simulated owner passes the macOS verification for that one request
/// (`owner::testing::approve`); Presence requests script nothing (`tests/v2_owner.rs` covers
/// refusals, `tests/grades` the grade of each operation).
fn approved(
    binding: impl Into<String>,
) -> continuo_core::v2::contract::owner::testing::OwnerPresent<ApprovedBinding> {
    continuo_core::v2::contract::owner::testing::OwnerPresent(ApprovedBinding::new(binding))
}

/// `library.*` lists and describes encrypted entries, and never gives their text: not in the
/// answers, not in a preview, not in a refusal.
#[test]
fn the_library_page_never_shows_what_is_encrypted() {
    let a = Device::source();
    private(
        &a.env().paths().local_toml(),
        "repo = '~/library'\ndevice = 'first'\nlayout = 'default'\nkey = '~/.config/continuo/keys/device.key'\n",
    );
    a.create();
    fs::create_dir_all(a.active.join("skills/paper/scripts")).unwrap();
    private(&a.active.join("skills/paper/SKILL.md"), SKILL);
    private(
        &a.active.join("skills/paper/scripts/fold.sh"),
        "Private crease\n",
    );
    for kind in ["skill", "note"] {
        a.run("library.encrypt", json!({"kind":kind,"id":"paper"}))
            .unwrap();
    }
    let owner = Caller::cli_interactive(Policy::FULL, Box::new(Yes));
    let call = |method: &str, params: Value| {
        let answer = a.service.call(&owner, method, params);
        let shown = match &answer {
            Ok(value) => value.to_string(),
            Err(e) => format!("{e:?} {e} {:?}", e.details),
        };
        for text in ["Private paper note", "test head", "fold a sheet", "crease"] {
            assert!(!shown.contains(text), "{method}: {shown}");
        }
        answer
    };
    let head = a.head();
    let rows = call("library.list", json!({})).unwrap();
    for kind in ["note", "skill"] {
        let row = rows["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["kind"] == kind && r["id"] == "paper")
            .unwrap();
        assert_eq!(
            (&row["encrypted"], &row["title"]),
            (&json!(true), &json!("paper"))
        );

        let entry = json!({"kind":kind,"id":"paper"});
        let read = call("library.read", entry.clone()).unwrap();
        assert_eq!(read["content"], Value::Null);
        assert_eq!(read["unavailable"], "encrypted");
        assert_eq!(read["version"], row["version"]);

        let mut edit = entry.clone();
        edit["action"] = json!("write");
        edit["content"] = json!("Private paper note, edited\n");
        edit["expected"] = read["version"].clone();
        let refused = call("library.preview", edit.clone()).unwrap_err();
        assert_eq!(refused.code, "blocked");
        edit.as_object_mut().unwrap().remove("action");
        assert_eq!(call("library.write", edit).unwrap_err().code, "blocked");
        if kind != "skill" {
            continue;
        }
        // One file of it cannot be edited here either.
        for (action, more) in [
            ("write", json!({"path": "run.sh", "content": "x\n"})),
            (
                "write",
                json!({"from": "a.md", "path": "b.md", "content": "x\n"}),
            ),
            ("delete", json!({"path": "a.md"})),
        ] {
            let mut edit = more;
            edit["kind"] = json!(kind);
            edit["id"] = json!("paper");
            edit["expected"] = read["version"].clone();
            let method = format!("library.{action}");
            assert_eq!(call(&method, edit.clone()).unwrap_err().code, "blocked");
            edit["action"] = json!(action);
            let refused = call("library.preview", edit).unwrap_err();
            assert_eq!(refused.code, "blocked");
        }
    }
    assert_eq!(a.head(), head);
}
