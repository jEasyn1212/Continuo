//! Whole-file encrypted entries end to end (exit criteria 6 and 9): import and encrypt, publish,
//! apply to three agents, recover on a second HOME, apply there. Also what surrounds it: who may
//! read the files, what an operation may return, a batch without a private repository, and the
//! first sync after choosing a layout.
//!
//! Real local service, temporary homes and a temporary bare repository, fictional configuration.
//! No system identity, no keychain, no macOS dialog.
#![cfg(unix)]
use age::secrecy::SecretString;
use continuo_core::{
    v2::{
        contract::{
            catalog, sha256_hex, Caller, Confirm, ConfirmationRequest, Decision, LegacyDirs,
            LocalConfirmer, LocalInput, Policy, Secret,
        },
        git::{control::Git, publish::Staging},
        service::{Service, ServiceEnv},
    },
    Error, Result,
};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::BTreeSet,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::TempDir;

mod sealed_retention;
mod stored;

/// In every encrypted entry, and in nothing else. No operation may return it, and nothing but
/// owner-only native files and local copies may hold it.
const MARK: &str = "quokka lantern";
/// A file the encrypted text refers to, in the middle of a sentence, and a setting in the head
/// of the encrypted skill. What describes an effect names both, up to the next space, so they
/// have none.
const REFERENCE: &str = "confidential-waypoint";
const FIELD: &str = "ledger-of-cranes";
const MARKS: [&str; 3] = [MARK, REFERENCE, FIELD];
/// What stands where the description of an effect would quote one of them.
const HIDDEN: &str = "来自整份加密的条目，内容不显示";
/// What a preview and a confirmation say about a file that stops being readable by others.
const TIGHTENED: &str = "因为含加密内容，权限会收紧为仅本人可读";
const AGENTS: [&str; 3] = ["claude-code", "codex", "hermes"];
const NATIVES: [&str; 3] = [".claude/CLAUDE.md", ".codex/AGENTS.md", ".hermes/SOUL.md"];
/// Where each agent keeps the skill package.
const SKILLS: [&str; 3] = [
    ".claude/skills/paper",
    ".agents/skills/paper",
    ".hermes/skills/paper",
];
const SKILL: &str = "---\nname: paper\ndescription: Fold paper.\nledger-of-cranes: true\n---\nFold it by the quokka lantern.\n";
const SCRIPT: &str = "#!/bin/sh\necho 'quokka lantern'\n";

thread_local! {
    static PASSPHRASE: RefCell<Option<SecretString>> = const { RefCell::new(None) };
    /// Confirmations shown by the current test, as text.
    static SHOWN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Whether bytes hold one of the marks, as it is or inside base64.
fn holds(bytes: &[u8]) -> bool {
    use base64::{engine::general_purpose::STANDARD_NO_PAD, Engine};
    let has = |part: &str| bytes.windows(part.len()).any(|w| w == part.as_bytes());
    MARKS.iter().any(|mark| {
        has(mark)
            || (0..3).any(|shift| {
                // Whole groups in the middle of the encoding do not depend on what surrounds
                // them.
                let encoded = STANDARD_NO_PAD.encode(&mark.as_bytes()[shift..]);
                has(&encoded[..encoded.len() / 4 * 4 - 4])
            })
    })
}
fn quotes(text: &str) -> bool {
    holds(text.as_bytes())
}
/// The instructions one agent starts with, and what is imported from them. `word` is `MARK`
/// when they are going to be encrypted; they then refer to a file too.
fn rules(agent: &str, word: &str) -> String {
    let see = match word {
        MARK => format!("Start from @{REFERENCE}.md when in doubt.\n"),
        _ => String::new(),
    };
    format!("Paper rules of {agent}, {word}.\n{see}")
}
/// A package file for `word`: without the marks when it stays plain.
fn package(text: &str, word: &str) -> String {
    match word {
        MARK => text.to_owned(),
        _ => text
            .replace(MARK, word)
            .replace(&format!("{FIELD}: true\n"), ""),
    }
}

/// Records what a confirmation shows; nothing it shows may quote an encrypted entry.
fn record(r: &ConfirmationRequest) {
    let text = format!("{r:?}");
    assert!(!quotes(&text), "{} shows encrypted text", r.method);
    SHOWN.with_borrow_mut(|s| s.push(text));
}
fn shown() -> String {
    SHOWN.take().join("\n")
}

/// The person looks and declines.
struct No;
impl LocalConfirmer for No {
    fn confirm(&self, r: &ConfirmationRequest) -> Decision {
        record(r);
        Decision::Decline
    }
    fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
        Some(Arc::new(Yes))
    }
}
struct Yes;
impl LocalConfirmer for Yes {
    fn confirm(&self, r: &ConfirmationRequest) -> Decision {
        record(r);
        continuo_core::v2::contract::owner::testing::approve(r)
    }
    fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
        Some(Arc::new(Yes))
    }
}
impl LocalInput for Yes {
    fn retype(&self, p: &SecretString) -> Result<SecretString> {
        PASSPHRASE.set(Some(p.clone()));
        Ok(p.clone())
    }
    fn passphrase(&self) -> Result<SecretString> {
        Ok(PASSPHRASE.with_borrow(|p| p.clone()).unwrap())
    }
    fn value(&self, _: &str) -> Result<Secret> {
        Ok(Secret::new(b"fictional-value".to_vec()))
    }
}

struct Device {
    _tmp: TempDir,
    home: PathBuf,
    svc: Service,
    s: Staging,
}
impl Device {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap().join("home");
        fs::create_dir(&home).unwrap();
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let s = Staging::new(env.paths(), Git::default()).with_guard(env.guard().clone());
        let d = Self {
            _tmp: dir,
            home,
            svc: Service::new(env),
            s,
        };
        // Versions come from installed metadata: nothing runs, so a busy machine cannot make a
        // probe time out in the middle of a test.
        d.write(
            ".local/lib/node_modules/@anthropic-ai/claude-code/package.json",
            r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#,
            0o644,
        );
        d.write(
            ".local/lib/node_modules/@openai/codex/package.json",
            "{\"name\":\"@openai/codex\",\"version\":\"0.177.4\"}",
            0o644,
        );
        d.write(".hermes/hermes-agent/VERSION", "0.22.5\n", 0o644);
        d.write(".claude/settings.json", "{}\n", 0o644);
        d.write(".codex/config.toml", "model = \"fictional\"\n", 0o644);
        d
    }

    /// One call, whose result and error never quote an encrypted entry.
    fn by(&self, caller: &Caller, m: &str, p: Value) -> Result<Value> {
        let out = self.svc.call(caller, m, p);
        assert!(!quotes(&format!("{out:?}")), "{m} returns encrypted text");
        out
    }
    fn call(&self, m: &str, p: Value) -> Result<Value> {
        self.by(&Caller::cli_interactive(Policy::FULL, Box::new(Yes)), m, p)
    }
    fn ok(&self, m: &str, p: Value) -> Value {
        self.call(m, p)
            .unwrap_or_else(|e| panic!("{m}: {e} {:?}", e.details))
    }
    /// The scheduled sync: nobody is there to confirm anything.
    fn timed(&self) -> Value {
        let round = self
            .by(&Caller::background(Policy::FULL), "sync.run", json!({}))
            .unwrap_or_else(|e| panic!("sync.run: {e} {:?}", e.details));
        assert!(round["apply"]["error"].is_null(), "{}", round["apply"]);
        round
    }
    fn head(&self) -> String {
        self.s.head().unwrap().unwrap()
    }
    fn remote(&self) -> PathBuf {
        self.home.join("origin.git")
    }
    fn root(&self) -> PathBuf {
        self.home.join("library")
    }

    fn write(&self, path: &str, text: &str, mode: u32) {
        let file = self.home.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
        self.chmod(path, mode);
    }
    fn chmod(&self, path: &str, mode: u32) {
        fs::set_permissions(self.home.join(path), fs::Permissions::from_mode(mode)).unwrap();
    }
    fn mode(&self, path: &str) -> u32 {
        let meta = fs::symlink_metadata(self.home.join(path)).unwrap();
        assert!(!meta.is_symlink(), "{path} is a link");
        meta.permissions().mode() & 0o7777
    }
    fn text(&self, path: &str) -> String {
        fs::read_to_string(self.home.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    /// Each agent's own instructions, readable by everyone as usual, and a skill with a script.
    /// `word` is `MARK` when the text is going to be encrypted.
    fn natives(&self, word: &str) {
        for (path, agent) in NATIVES.iter().zip(AGENTS) {
            self.write(path, &rules(agent, word), 0o644);
        }
        let skill = SKILLS[0];
        self.write(&format!("{skill}/SKILL.md"), &package(SKILL, word), 0o644);
        self.write(
            &format!("{skill}/scripts/run.sh"),
            &package(SCRIPT, word),
            0o755,
        );
    }

    fn publish(&self) {
        bare(&self.remote());
        self.ok(
            "repo.init",
            json!({"device":"alpha","repo":"~/library","remote":self.remote()}),
        );
        self.ok("sync.run", json!({}));
    }
    /// Create the recovery key, or restore with its passphrase on a machine that joined.
    fn enroll(&self) {
        self.ok("device.setup", json!({"backend":"file"}));
        self.ok("recovery.create", json!({}));
        self.ok("sync.run", json!({}));
    }
    fn select(&self) {
        let switch = self.ok("layout.preview_switch", json!({"layout":"default"}));
        self.ok(
            "layout.select",
            json!({"layout":"default","plan":switch["digest"]}),
        );
    }
    /// A second machine that restored the library and picked its layout.
    fn joined(a: &Device) -> Device {
        let b = Device::new();
        b.ok(
            "repo.join",
            json!({"device":"bravo","repo":"~/library","remote":a.remote()}),
        );
        b
    }

    /// The person edits library files on this machine: one commit, checked out here.
    fn edit(&self, files: &[(&str, Option<&str>)]) {
        let files: Vec<_> = files
            .iter()
            .map(|(p, t)| (*p, t.map(|t| t.as_bytes().to_vec())))
            .collect();
        let head = commit(self.s.dir(), &files);
        self.s
            .checkout(&self.svc.env().lock().unwrap(), &self.root(), &head)
            .unwrap();
    }

    fn apply(&self, target: &str) -> Value {
        self.ok("local.apply", json!({"target":target}))
    }
    fn blocked(&self, m: &str, p: Value) -> Error {
        let e = self.call(m, p).unwrap_err();
        assert_eq!(e.code, "blocked", "{m}: {e} {:?}", e.details);
        e
    }
    /// Entries of one target that wait for a decision.
    fn held(&self, target: &str) -> Vec<String> {
        self.ok("sync.held", json!({}))["held"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["item"].as_str().unwrap().to_owned())
            .filter(|item| item.starts_with(target))
            .collect()
    }
    /// Everything these targets have on this machine is what the library says.
    fn clean(&self, targets: &[&str]) -> Value {
        let status = self.ok("local.status", json!({}));
        for id in targets {
            let rows = status["targets"].as_array().unwrap();
            let row = rows.iter().find(|r| r["target"] == *id).unwrap();
            for region in row["regions"].as_array().unwrap() {
                assert_eq!(region["status"], "clean", "{id}: {}", region["region"]);
            }
        }
        status
    }

    /// Every file of this HOME that holds encrypted text, with its permission bits. Git keeps
    /// objects compressed, so repositories are searched separately.
    fn plain(&self) -> Vec<(String, u32)> {
        let mut out = Vec::new();
        let mut stack = vec![self.home.clone()];
        while let Some(path) = stack.pop() {
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                stack.extend(fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            } else if meta.is_file() && holds(&fs::read(&path).unwrap()) {
                let rel = path.strip_prefix(&self.home).unwrap();
                out.push((rel.display().to_string(), meta.permissions().mode() & 0o777));
            }
        }
        out
    }
    /// No plain text outside native files and the local copies of this machine, all of them
    /// readable by the owner only; none in any object of any repository.
    fn private(&self) {
        for (path, mode) in self.plain() {
            let place = [
                ".claude/",
                ".codex/",
                ".agents/",
                ".hermes/",
                ".config/continuo/out/held/",
                ".config/continuo/state/writer/",
                // The agents' own files as they were before a takeover.
                ".config/continuo/state/takeover/",
                ".config/continuo/state/texts/",
                ".config/continuo/effective.json",
            ];
            assert!(
                place.iter().any(|p| path.starts_with(p)),
                "plain text at {path}"
            );
            assert_eq!(mode & 0o077, 0, "{path} is {mode:o}");
        }
        for repo in [self.s.dir().to_path_buf(), self.remote(), self.root()] {
            if repo.exists() {
                let all = Git::default()
                    .run(&repo, &["cat-file", "--batch-all-objects", "--batch"], None)
                    .unwrap();
                assert!(!all.is_empty() && !holds(&all), "{}", repo.display());
            }
        }
    }
}

fn git(dir: &Path, args: &[&str], input: Option<&[u8]>) -> String {
    String::from_utf8(Git::default().run(dir, args, input).unwrap())
        .unwrap()
        .trim()
        .into()
}
fn bare(path: &Path) {
    fs::create_dir_all(path).unwrap();
    git(
        path,
        &["init", "--bare", "--template=", "--initial-branch=main"],
        None,
    );
}

/// One commit on `main` of a repository without a working tree.
fn commit(dir: &Path, files: &[(&str, Option<Vec<u8>>)]) -> String {
    let parent = git(dir, &["rev-parse", "main"], None);
    git(dir, &["read-tree", &parent], None);
    for (path, bytes) in files {
        match bytes {
            Some(bytes) => {
                let oid = git(
                    dir,
                    &["hash-object", "-w", "--stdin", "--no-filters"],
                    Some(bytes),
                );
                let info = ["update-index", "--add", "--cacheinfo", "100644", &oid, path];
                git(dir, &info, None);
            }
            None => {
                let gone = format!("0 {}\t{path}\n", "0".repeat(parent.len()));
                git(
                    dir,
                    &["update-index", "--index-info"],
                    Some(gone.as_bytes()),
                );
            }
        }
    }
    let tree = git(dir, &["write-tree"], None);
    let new = git(
        dir,
        &[
            "commit-tree",
            &tree,
            "-p",
            &parent,
            "-m",
            "edit: test fixture",
        ],
        None,
    );
    git(dir, &["update-ref", "refs/heads/main", &new, &parent], None);
    new
}

const LIST: &str = "secrets/recipients.toml";
const MANIFEST: &str = "secrets/manifest.toml";

/// Encrypt `plain` for everyone on the recipient list of `dir`'s `main`.
fn seal(dir: &Path, plain: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let list: toml::Table = git(dir, &["show", &format!("main:{LIST}")], None)
        .parse()
        .unwrap();
    let mut keys = vec![list["recovery"].as_str().unwrap().to_owned()];
    for device in list["devices"].as_array().unwrap() {
        keys.push(device["public_key"].as_str().unwrap().to_owned());
    }
    let keys: Vec<age::x25519::Recipient> = keys.iter().map(|k| k.parse().unwrap()).collect();
    let mut w = age::Encryptor::with_recipients(keys.iter().map(|k| k as &dyn age::Recipient))
        .unwrap()
        .wrap_output(vec![])
        .unwrap();
    w.write_all(plain).unwrap();
    w.finish().unwrap()
}

/// Someone else pushes new bytes for existing ciphertext files; `listed` keeps the manifest in
/// step, as a trusted device would.
fn push(remote: &Path, files: &[(&str, Vec<u8>)], listed: bool) -> String {
    let mut manifest: toml::Table = git(remote, &["show", &format!("main:{MANIFEST}")], None)
        .parse()
        .unwrap();
    let mut edits: Vec<(&str, Option<Vec<u8>>)> = Vec::new();
    for (path, bytes) in files {
        let rows = manifest["files"].as_array_mut().unwrap();
        let row = rows
            .iter_mut()
            .find(|r| r["path"].as_str() == Some(path))
            .unwrap();
        row.as_table_mut()
            .unwrap()
            .insert("sha256".into(), sha256_hex(bytes).into());
        edits.push((path, Some(bytes.clone())));
    }
    if listed {
        let text = toml_edit::ser::to_string(&manifest).unwrap();
        edits.push((MANIFEST, Some(text.into_bytes())));
    }
    commit(remote, &edits)
}

/// Reviewed parameters of a batch with everything these three roots hold; `route` is where a
/// connection's credential goes.
fn choose(d: &Device, encrypt: bool, route: &str) -> (Value, Value) {
    let mut params = json!({"sources":[
        {"agent":"claude-code","root":"~/.claude"},
        {"agent":"codex","root":"~/.codex"},
        {"agent":"hermes","root":"~/.hermes"}
    ]});
    let found = d.ok("import.batch_preview", params.clone());
    let mut choices = json!({});
    for row in found["items"].as_array().unwrap() {
        let id = match row["kind"].as_str() {
            Some("note") => row["sources"][0]["agent"].clone(),
            _ => row["id"].clone(),
        };
        let mut secrets = json!({});
        for field in row["secrets"].as_array().unwrap() {
            secrets[field["key"].as_str().unwrap()] = json!(route);
        }
        choices[row["key"].as_str().unwrap()] = json!({
            "id": id,
            "set": "common",
            "encrypt": encrypt && row["kind"] != "mcp",
            "secrets": secrets,
        });
    }
    params["choices"] = choices;
    let preview = d.ok("import.batch_preview", params.clone());
    params["preview"] = preview["digest"].clone();
    (params, preview)
}
fn import(d: &Device, encrypt: bool) -> Value {
    d.ok("import.batch_commit", choose(d, encrypt, "encrypted").0)
}

type Edit = (&'static str, Option<&'static str>);

/// Every landing uses encrypted text, an encrypted note on demand and the encrypted skill.
const SHARED: &[Edit] = &[(
    "sets/common.toml",
    Some("always = [\"claude-code\", \"codex\"]\nskills = [\"paper\"]\n\n[[on_demand]]\nnote = \"hermes\"\nwhen = \"packing paper\"\n"),
)];

/// Only the Claude Code landing uses encrypted entries; Codex and Hermes use plain text.
const SPLIT: &[Edit] = &[
    ("notes/open.md", Some("Open paper rules.\n")),
    ("sets/common.toml", Some("always = [\"open\"]\n")),
    (
        "sets/desk.toml",
        Some("always = [\"claude-code\"]\nskills = [\"paper\"]\n\n[[on_demand]]\nnote = \"hermes\"\nwhen = \"packing paper\"\n"),
    ),
    (
        "layouts/default.toml",
        Some("[[targets]]\nid = \"claude-code\"\nagent = \"claude-code\"\nhome = \"~/.claude\"\nset = \"desk\"\n\n[[targets]]\nid = \"codex\"\nagent = \"codex\"\nhome = \"~/.codex\"\n\n[[targets]]\nid = \"hermes\"\nagent = \"hermes\"\nhome = \"~/.hermes\"\n"),
    ),
];

/// The first machine: everything it has is imported, encrypted and published, then arranged.
fn origin(layout: &[Edit]) -> Device {
    let a = Device::new();
    a.publish();
    a.natives(MARK);
    a.enroll();
    let done = import(&a, true);
    assert_eq!(done["published"], true, "{done}");
    a.edit(layout);
    // The package now comes from the library; replacing the original folder is a takeover.
    fs::remove_dir_all(a.home.join(".claude/skills/paper")).unwrap();
    a
}

/// One agent holds exactly what was imported, readable by its owner only, scripts still
/// executable, and the package is a copy: `mode` refuses links.
fn landed(d: &Device, i: usize) {
    let text = d.text(NATIVES[i]);
    assert!(text.contains(&rules("claude-code", MARK)), "{text}");
    assert_eq!(d.mode(NATIVES[i]), 0o600);
    let (skill, scripts) = (SKILLS[i], format!("{}/scripts", SKILLS[i]));
    assert_eq!((d.mode(skill), d.mode(&scripts)), (0o700, 0o700), "{skill}");
    let (doc, run) = (format!("{skill}/SKILL.md"), format!("{scripts}/run.sh"));
    assert_eq!((d.text(&doc).as_str(), d.mode(&doc)), (SKILL, 0o600));
    assert_eq!((d.text(&run).as_str(), d.mode(&run)), (SCRIPT, 0o700));
}
/// The encrypted note every agent reads on demand, installed as a small skill.
fn demanded(d: &Device, i: usize) {
    let doc = format!(
        "{}/hermes/SKILL.md",
        SKILLS[i].strip_suffix("/paper").unwrap()
    );
    assert!(d.text(&doc).contains(&rules("hermes", MARK)));
    assert_eq!(d.mode(&doc), 0o600);
}

#[test]
fn encrypted_entries_reach_three_agents_on_two_machines() {
    let a = origin(SHARED);
    for (i, target) in AGENTS.iter().enumerate() {
        let plan = a.ok("local.plan", json!({"target":target}));
        assert_eq!(plan["tier"], "confirm", "a script needs the owner: {plan}");
        assert!(
            plan["manual_steps"].to_string().contains(TIGHTENED),
            "{plan}"
        );
        let alone = a
            .by(
                &Caller::background(Policy::FULL),
                "local.apply",
                json!({"target":target}),
            )
            .unwrap_err();
        assert_eq!(alone.code, "needs_local_confirmation", "{alone}");
        shown();
        assert_ne!(a.apply(target)["writes"], 0);
        let asked = shown();
        assert!(asked.contains("assurance: Owner"), "{asked}");
        assert!(asked.contains(TIGHTENED), "{asked}");
        landed(&a, i);
        demanded(&a, i);
        assert_eq!(a.apply(target)["writes"], 0, "{target} again");
    }
    assert_eq!(a.timed()["apply"]["held"], json!([]));
    a.clean(&AGENTS);
    a.private();

    let b = Device::joined(&a);
    b.write(NATIVES[1], "My own line.\n", 0o644);
    b.enroll();
    b.select();
    for (i, target) in AGENTS.iter().enumerate() {
        assert_ne!(b.apply(target)["writes"], 0);
        landed(&b, i);
        demanded(&b, i);
        assert_eq!(b.apply(target)["writes"], 0, "{target} again");
    }
    assert!(b.text(NATIVES[1]).starts_with("My own line.\n"));
    assert_eq!(b.timed()["apply"]["held"], json!([]));
    b.clean(&AGENTS);
    b.private();

    // The new recipient list waits for this machine's own confirmation: syncing pauses and
    // says so, and what is live stays and can still be read.
    let e = a.blocked("sync.run", json!({}));
    let details = e.details.unwrap();
    assert_eq!(details["reason"], "recipient_confirmation", "{details}");
    assert_eq!(details["generation"], 2, "{details}");
    a.ok("local.plan", json!({"target":"codex"}));
    a.ok("device.confirm_recipient", json!({"generation":2}));
    assert_eq!(a.timed()["apply"]["held"], json!([]));
    for (i, target) in AGENTS.iter().enumerate() {
        landed(&a, i);
        assert_eq!(a.apply(target)["writes"], 0, "{target}");
    }
    a.clean(&AGENTS);
    a.private();
}

#[test]
fn a_machine_without_recovery_only_misses_the_encrypted_landing() {
    let a = origin(SPLIT);
    for i in [1, 2] {
        a.write(NATIVES[i], "My own line.\n", 0o644);
    }
    a.apply("claude-code");
    landed(&a, 0);
    // The note Claude Code reads on demand is a local copy next to its index line.
    let index = a.text(NATIVES[0]);
    let note = index
        .split(['`', '(', ')', ' ', '\n'])
        .find(|w| w.ends_with("/hermes.md"))
        .unwrap_or_else(|| panic!("{index}"));
    let note = Path::new(note.trim_start_matches("~/"));
    let note = note.strip_prefix(&a.home).unwrap_or(note).to_str().unwrap();
    assert_eq!(a.text(note), rules("hermes", MARK));
    assert_eq!(a.mode(note), 0o600);
    assert_eq!(
        a.mode(Path::new(note).parent().unwrap().to_str().unwrap()),
        0o700
    );
    a.ok("sync.run", json!({}));
    a.private();

    let c = Device::joined(&a);
    // Claude Code has run here, so a takeover does not pass it over as not installed.
    c.write(".claude.json", "{}\n", 0o600);
    c.select();
    for m in ["local.plan", "local.apply"] {
        let e = c.blocked(m, json!({"target":"claude-code"}));
        assert!(e.message.contains("加密文字 `claude-code`"), "{e}");
        let details = e.details.unwrap();
        assert_eq!(details["reason"], "not_recipient", "{details}");
        assert_eq!(details["encrypted"], "notes/claude-code", "{details}");
        assert!(!details["next"].is_null(), "{details}");
    }
    for i in [1, 2] {
        assert_eq!(c.apply(AGENTS[i])["writes"], 1);
        assert!(c.text(NATIVES[i]).contains("Open paper rules."));
    }
    println!("sync {}", c.timed());
    println!("status {}", c.ok("local.status", json!({})));
    println!("compose {}", c.ok("compose.preview", json!({})));
    let takeover = c.ok("local.takeover_preview", json!({}));
    println!("takeover {} {}", takeover["ready"], takeover["blockers"]);
    assert_eq!(takeover["ready"], false);
    assert!(takeover["blockers"]
        .to_string()
        .contains("加密文字 `claude-code`"));
    assert!(!c.home.join(NATIVES[0]).exists() && !c.home.join(SKILLS[0]).exists());
    assert_eq!(c.plain(), []);

    // Recovering later is enough; nothing has to be chosen again.
    c.enroll();
    assert_ne!(c.apply("claude-code")["writes"], 0);
    landed(&c, 0);
    c.timed();
    c.clean(&AGENTS);
    c.private();
}

/// The five permission rules, and grading by real effect: a round, a decision, an apply and a
/// restore treat the same file the same way.
#[test]
fn files_with_encrypted_text_stay_private_and_commands_still_ask() {
    let a = origin(SHARED);
    let (target, file) = (AGENTS[0], NATIVES[0]);
    // What it said before is encrypted now; only the managed block repeats it.
    a.write(file, "My own line.\n", 0o644);
    AGENTS.iter().for_each(|target| drop(a.apply(target)));
    a.timed();
    landed(&a, 0);
    let version = |tail: &str| {
        let text = format!("{}{tail}\n", rules("claude-code", MARK));
        let bytes = seal(&a.remote(), text.as_bytes());
        push(&a.remote(), &[("notes/claude-code.md.age", bytes)], true);
    };

    // Another program opens the file to everyone: shown, not a hand edit, and not fought over
    // by a round that has nothing to write. The next apply closes it.
    a.chmod(file, 0o644);
    let status = a.clean(&[target]);
    assert_eq!(
        status["readable_by_others"]["paths"],
        json!([a.home.join(file)]),
        "{status}"
    );
    a.timed();
    assert_eq!(a.held(target), [""; 0]);
    assert_eq!(a.mode(file), 0o644);
    assert_ne!(a.apply(target)["writes"], 0);
    assert_eq!(a.mode(file), 0o600);
    assert!(a.clean(&[target])["readable_by_others"].is_null());

    // Plain text applies by itself, and writing it closes the file as well.
    a.chmod(file, 0o644);
    version("Fold twice.");
    a.timed();
    assert_eq!(a.held(target), [""; 0]);
    assert!(a.text(file).contains("Fold twice."));
    assert_eq!(a.mode(file), 0o600);

    // A command in encrypted text waits like one in plain text.
    a.chmod(file, 0o644);
    version("Fold twice.\n\n!`date`");
    a.timed();
    let item = "claude-code:always:claude-code";
    assert_eq!(a.held(target), [item]);
    assert!(!a.text(file).contains("date"));
    let accept = json!({"item":item,"decision":"accept"});
    let alone = a
        .by(
            &Caller::background(Policy::FULL),
            "sync.decide",
            accept.clone(),
        )
        .unwrap_err();
    assert_eq!(alone.code, "needs_local_confirmation");
    shown();
    a.ok("sync.decide", accept);
    let asked = shown();
    assert!(
        asked.contains("assurance: Owner") && asked.contains(TIGHTENED),
        "{asked}"
    );
    assert!(a.text(file).contains("!`date`"));
    assert_eq!(a.mode(file), 0o600);

    // So does a script inside an encrypted package, and the approved one stays until then.
    let run = format!("{}/scripts/run.sh", SKILLS[0]);
    let changed = format!("{SCRIPT}echo folded\n");
    let mut files = continuo_core::v2::secrets::encrypt::Skill::new();
    for (path, text, executable) in [
        ("SKILL.md", SKILL, false),
        ("scripts/run.sh", changed.as_str(), true),
    ] {
        let mut blob = continuo_core::v2::contract::RepoBlob::text(text);
        blob.executable = executable;
        files.insert(path.into(), blob);
    }
    let packed = continuo_core::v2::secrets::encrypt::pack(&files).unwrap();
    let packed = seal(&a.remote(), &packed);
    push(&a.remote(), &[("skills/paper.tar.age", packed)], true);
    a.timed();
    let item = "claude-code:skill:paper";
    assert_eq!(a.held(target), [item]);
    assert_eq!(a.text(&run), SCRIPT);
    shown();
    a.ok("sync.decide", json!({"item":item,"decision":"accept"}));
    assert!(shown().contains("assurance: Owner"));
    assert_eq!((a.text(&run), a.mode(&run)), (changed, 0o700));

    // A hand edit never goes back to the library as plain text; restoring closes the file.
    let written = a.text(file);
    fs::write(
        a.home.join(file),
        written.replace("Fold twice.", "Fold once."),
    )
    .unwrap();
    a.chmod(file, 0o644);
    let head = a.head();
    let params = |action: &str| json!({"target":target,"path":format!("~/{file}"),"action":action});
    let e = a.blocked("local.reclaim", params("reclaim"));
    assert_eq!(
        e.details.unwrap()["actions"],
        json!(["restore", "unmanage"])
    );
    assert_eq!(a.head(), head);
    a.ok("local.reclaim", params("restore"));
    assert_eq!((a.text(file), a.mode(file)), (written, 0o600));
    a.timed();
    a.clean(&[target]);
    a.private();
    // Copies of versions nothing uses any more are gone: the other two still have the first.
    let copies = a.home.join(".config/continuo/out/held/skills-paper");
    assert_eq!(fs::read_dir(&copies).unwrap().count(), 2);
    for other in &AGENTS[1..] {
        let item = format!("{other}:skill:paper");
        a.ok("sync.decide", json!({"item":item,"decision":"accept"}));
    }
    a.timed();
    assert_eq!(fs::read_dir(copies).unwrap().count(), 1);

    // Without encrypted text the file keeps the permissions it has.
    a.edit(&[
        ("notes/open.md", Some("Open paper rules.\n")),
        ("sets/common.toml", Some("always = [\"open\"]\n")),
    ]);
    a.timed();
    for item in a.held(target) {
        // One decision may settle several entries.
        if a.held(target).contains(&item) {
            a.ok("sync.decide", json!({"item":item,"decision":"accept"}));
        }
    }
    assert!(!holds(a.text(file).as_bytes()) && a.text(file).contains("Open paper rules."));
    assert_eq!(a.mode(file), 0o600);
    a.timed();
    assert_eq!(a.mode(file), 0o600);
}

#[test]
fn rollback_and_takeover_give_back_the_original_files() {
    let a = origin(SHARED);
    let original = |i: usize| {
        let text = rules(AGENTS[i], MARK);
        assert_eq!((a.text(NATIVES[i]), a.mode(NATIVES[i])), (text, 0o644));
        assert!(!a.home.join(SKILLS[i]).exists());
    };
    a.apply("codex");
    landed(&a, 1);
    a.ok("local.rollback", json!({"target":"codex"}));
    original(1);

    let preview = a.ok("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], true, "{}", preview["blockers"]);
    assert!(
        preview["manual_steps"].to_string().contains(TIGHTENED),
        "{preview}"
    );
    (0..3).for_each(original);
    shown();
    let done = a.ok("local.takeover", json!({"plan":preview["plan"]}));
    let asked = shown();
    assert!(
        asked.contains("assurance: Owner") && asked.contains(TIGHTENED),
        "{asked}"
    );
    for i in 0..3 {
        landed(&a, i);
        demanded(&a, i);
    }
    a.timed();
    a.clean(&AGENTS);
    a.private();
    let batch = json!({"batch":done["batch_id"]});
    let preview = a.ok("local.takeover_revert_preview", batch.clone());
    assert_eq!(preview["ready"], true, "{preview}");
    shown();
    a.ok("local.takeover_revert", batch);
    let asked = shown();
    let line = asked.lines().find(|l| l.contains("接管前的明文"));
    let line = line.unwrap_or_else(|| panic!("{asked}"));
    for file in NATIVES {
        let plain = format!("~/{file}（0644）");
        assert!(line.contains(&plain), "{line}");
    }
    (0..3).for_each(original);
    // They are the person's again: no round writes the encrypted text back.
    a.timed();
    a.edit(&[("notes/open.md", Some("Open paper rules.\n"))]);
    a.timed();
    (0..3).for_each(original);
}

#[test]
fn damaged_or_replaced_ciphertext_keeps_the_approved_version() {
    let a = origin(SHARED);
    AGENTS.iter().for_each(|target| drop(a.apply(target)));
    a.timed();
    landed(&a, 1);
    let path = "notes/claude-code.md.age";
    let text = format!("{}New.\n", rules("claude-code", MARK));
    let good = seal(&a.remote(), text.as_bytes());
    let other = seal(&a.remote(), b"Other text.\n");
    let stranger = {
        use std::io::Write;
        let key = age::x25519::Identity::generate().to_public();
        let mut w = age::Encryptor::with_recipients(std::iter::once(&key as &dyn age::Recipient))
            .unwrap()
            .wrap_output(vec![])
            .unwrap();
        w.write_all(b"Someone else's text.\n").unwrap();
        w.finish().unwrap()
    };
    let package = Git::default()
        .run(&a.remote(), &["show", "main:skills/paper.tar.age"], None)
        .unwrap();
    for (what, bytes, listed) in [
        ("cut off", good[..good.len() - 8].to_vec(), true),
        ("only for someone else", stranger, true),
        ("a package where a note belongs", package, true),
        ("binary", seal(&a.remote(), b"\xff\xfe\x00"), true),
        ("good again", good, true),
        ("not what the manifest lists", other, false),
    ] {
        push(&a.remote(), &[(path, bytes)], listed);
        let round = a.by(&Caller::background(Policy::FULL), "sync.run", json!({}));
        let plan = a.call("local.plan", json!({"target":"codex"}));
        let brief = |r: &Result<Value>| match r {
            Ok(v) => format!("ok held {}", v["apply"]["held"]),
            Err(e) => format!("{e} {:?}", e.details),
        };
        println!(
            "{what}: sync {}\n{what}: plan {}",
            brief(&round),
            brief(&plan)
        );
        match what {
            "good again" => assert!(a.text(NATIVES[1]).contains("New.")),
            "not what the manifest lists" => assert_eq!(round.unwrap_err().code, "scan_rejected"),
            _ => {
                assert!(!a.text(NATIVES[1]).contains("New."));
                let e = plan.unwrap_err();
                assert_eq!(e.code, "blocked", "{e}");
                assert_eq!(e.details.unwrap()["encrypted"], "notes/claude-code");
            }
        }
        landed(&a, 1);
    }
    a.clean(&["codex"]);
    a.private();
}

/// Encrypted entries leave the agents like any others, with their plain text, and only when
/// they really were removed: while one of them does not open, the landing keeps everything.
/// What the writer's backups still hold stays with the owner, and nothing shown quotes it.
#[test]
fn encrypted_entries_leave_the_agents_only_when_they_were_removed() {
    let a = origin(SHARED);
    for target in AGENTS {
        a.apply(target);
    }
    a.timed();
    let remote = a.remote();
    let landed = |i: usize| {
        landed(&a, i);
        demanded(&a, i);
    };

    // The same sync takes the package out of the set and damages a note next to it.
    let good = seal(&remote, rules("codex", MARK).as_bytes());
    let note = "notes/codex.md.age";
    push(&remote, &[(note, seal(&remote, b"\xff\xfe\x00"))], true);
    let less = "always = [\"claude-code\", \"codex\"]\n\n[[on_demand]]\nnote = \"hermes\"\nwhen = \"packing paper\"\n";
    commit(
        &remote,
        &[("sets/common.toml", Some(less.as_bytes().to_vec()))],
    );
    a.timed();
    for (i, target) in AGENTS.iter().enumerate() {
        landed(i);
        for item in a.held(target) {
            let params = json!({"item":item,"decision":"accept"});
            assert!(a.call("sync.decide", params).is_err(), "{item}");
        }
        let e = a.call("local.apply", json!({"target":target})).unwrap_err();
        assert_eq!(e.code, "blocked", "{e}");
        landed(i);
    }

    // It opens again: now the removal can be decided, and undone.
    push(&remote, &[(note, good)], true);
    a.timed();
    a.timed();
    let mut records = Vec::new();
    for (i, target) in AGENTS.iter().enumerate() {
        landed(i);
        let item = format!("{target}:skill:paper");
        assert_eq!(a.held(target), [item.clone()]);
        let done = a.ok("sync.decide", json!({"item":item,"decision":"accept"}));
        records.push(done["record"].clone());
        assert!(!a.home.join(SKILLS[i]).exists(), "{target}");
        demanded(&a, i);
    }
    a.ok("sync.undo_apply", json!({"record":records[0]}));
    landed(0);
    a.ok("sync.unpin", json!({"item":"claude-code:skill:paper"}));
    a.timed();
    let item = "claude-code:skill:paper";
    a.ok("sync.decide", json!({"item":item,"decision":"accept"}));
    assert!(!a.home.join(SKILLS[0]).exists());

    // From this machine: the texts go too, in one confirmed apply per agent.
    a.edit(&[
        ("notes/open.md", Some("Open paper rules.\n")),
        ("sets/common.toml", Some("always = [\"open\"]\n")),
    ]);
    for (i, target) in AGENTS.iter().enumerate() {
        let plan = a.ok("local.plan", json!({"target":target}));
        let removes = |v: &Value| {
            let files = v["files"].as_array().unwrap();
            let mut gone = files.iter().filter(|f| f["change"] == "remove");
            gone.any(|f| f["path"].as_str().unwrap().ends_with("/hermes/SKILL.md"))
        };
        assert!(removes(&plan), "{plan}");
        let done = a.ok(
            "local.apply",
            json!({"target":target,"plan":plan["binding"]}),
        );
        let receipts = a.ok("local.receipts", json!({"target":target}));
        assert_eq!(receipts["receipts"][0]["id"], done["receipt"]);
        assert!(removes(&receipts["receipts"][0]), "{receipts}");
        a.ok("local.rollback_preview", json!({"receipt":done["receipt"]}));
        let text = a.text(NATIVES[i]);
        assert!(text.contains("Open paper rules."));
        // Only the person's own original is left, which waits for a takeover. The permissions
        // are not widened by themselves.
        assert_eq!(text.matches(MARK).count(), 1, "{text}");
        assert_eq!(a.mode(NATIVES[i]), 0o600);
    }
    assert_eq!(a.timed()["apply"]["held"], json!([]));
    a.clean(&AGENTS);
    a.private();
    let left: Vec<String> = a.plain().into_iter().map(|(path, _)| path).collect();
    assert!(
        left.iter()
            .all(|p| p.starts_with(".config/continuo/state/writer/")
                || p.starts_with(".config/continuo/state/texts/")
                || p == ".config/continuo/effective.json"
                || NATIVES.contains(&p.as_str())),
        "{left:?}"
    );
}

/// Taking a hand edit or a write back brings the commands and imports of an encrypted entry
/// back: the kinds are named, what they run and load is not.
#[test]
fn what_an_encrypted_entry_imports_is_not_quoted_when_it_comes_back() {
    // One word, so that no scanner cuts it short.
    const WORD: &str = "wallaby-lantern";
    let a = origin(SHARED);
    let lines = format!("!`echo {WORD}`\n@~/{WORD}.md\n");
    let text = format!("Paper rules.\n\n{lines}");
    let sealed = seal(&a.remote(), text.as_bytes());
    a.apply("claude-code");
    push(&a.remote(), &[("notes/claude-code.md.age", sealed)], true);
    a.timed();
    let item = "claude-code:always:claude-code";
    a.ok("sync.decide", json!({"item":item,"decision":"accept"}));
    let with = a.text(NATIVES[0]);
    assert!(with.contains(&lines), "{with}");
    let named = |v: &Value| {
        for kind in ["dynamic_command", "external_reference"] {
            let mut found = v["effects"].as_array().unwrap().iter();
            let entry = found.find(|e| e["kind"] == kind).map(|e| &e["entry"]);
            assert_eq!(entry, Some(&json!("claude-code")), "{kind}: {v}");
        }
        assert!(!v["effects"].to_string().contains(WORD), "{v}");
    };
    let quiet = || {
        let asked = shown();
        assert!(asked.contains("assurance: Owner"), "{asked}");
        assert!(!asked.contains(WORD), "{asked}");
    };

    let edited = with.replace(&lines, "");
    fs::write(a.home.join(NATIVES[0]), edited).unwrap();
    let place = format!("~/{}", NATIVES[0]);
    let restore = json!({"target":"claude-code","path":place,"action":"restore"});
    named(&a.ok("local.reclaim_preview", restore.clone()));
    shown();
    a.ok("local.reclaim", restore);
    quiet();
    assert_eq!(a.text(NATIVES[0]), with);

    a.edit(&[
        ("notes/open.md", Some("Open paper rules.\n")),
        ("sets/common.toml", Some("always = [\"open\"]\n")),
    ]);
    let done = a.apply("claude-code");
    assert!(!a.text(NATIVES[0]).contains(WORD));
    let back = json!({"receipt":done["receipt"]});
    named(&a.ok("local.rollback_preview", back.clone()));
    for caller in [Caller::mcp(Policy::FULL), Caller::background(Policy::FULL)] {
        let e = a.by(&caller, "local.rollback", back.clone()).unwrap_err();
        assert_eq!(e.code, "needs_local_confirmation", "{e}");
        assert!(!format!("{e} {:?}", e.details).contains(WORD), "{e}");
    }
    shown();
    a.ok("local.rollback", back);
    quiet();
    assert_eq!(a.text(NATIVES[0]), with);
}

const PLAIN: &str = "paper lamp";
const CONNECTION: &str = r#"{"mcpServers":{"gallery":{"type":"http","url":"https://gallery.invalid","headers":{"Authorization":"Bearer fictional-value"}}}}"#;

/// Local first: a batch without secrets or encrypted entries needs no remote. What it cannot
/// store without one is listed by kind, and nothing is written. The first push still reviews
/// the destination and scans all of the history.
#[test]
fn a_batch_without_a_private_repository_stays_local_until_the_first_push() {
    let a = Device::new();
    a.natives(PLAIN);
    a.write(".claude.json", CONNECTION, 0o600);
    a.ok("repo.init", json!({"device":"alpha","repo":"~/library"}));
    let head = a.head();
    for (encrypt, route, filled) in [
        (true, "discard", "encrypted"),
        (false, "encrypted", "synced_secrets"),
        (false, "local_only", "local_secrets"),
    ] {
        let (params, preview) = choose(&a, encrypt, route);
        let e = a.blocked("import.batch_commit", params);
        assert!(e.message.contains("什么都没有写入"), "{e}");
        let details = e.details.unwrap();
        assert_eq!(details["reason"], "private_remote_required", "{details}");
        assert_eq!(details["next"], "repo.remote", "{details}");
        assert_eq!(
            preview["local_only"]["needs_remote"],
            details["needs_remote"]
        );
        for kind in ["encrypted", "synced_secrets", "local_secrets"] {
            let rows = details["needs_remote"][kind].as_array().unwrap();
            assert_eq!(rows.is_empty(), kind != filled, "{route}: {details}");
        }
        if !encrypt {
            assert_eq!(
                details["needs_remote"][filled][0]["id"], "gallery",
                "{details}"
            );
        }
        assert_eq!(a.head(), head, "{route}");
        assert!(!a.svc.env().paths().local_toml().exists());
    }
    let (params, _) = choose(&a, false, "discard");
    shown();
    let done = a.ok("import.batch_commit", params);
    assert!(
        shown().contains("不推送"),
        "the confirmation says it stays local"
    );
    assert_eq!(
        (&done["published"], &done["commit"]),
        (&json!(false), &json!(a.head())),
        "{done}"
    );
    assert_eq!(done["layout"]["selected"], true, "{done}");
    a.apply("codex");
    assert!(a.text(NATIVES[1]).contains("<!-- continuo:start -->"));

    // Connected later: the same review of the destination, then everything is pushed.
    bare(&a.remote());
    let unknown = a.by(
        &Caller::background(Policy::FULL),
        "repo.remote",
        json!({"remote":a.remote()}),
    );
    assert_eq!(unknown.unwrap_err().code, "needs_local_confirmation");
    a.ok("repo.remote", json!({"remote":a.remote()}));
    let round = a.ok("sync.run", json!({}));
    assert_eq!(round["pushed"], true, "{round}");
    assert_eq!(git(&a.remote(), &["rev-parse", "main"], None), a.head());
}

#[test]
fn a_batch_before_the_first_push_is_stored_and_its_history_is_still_scanned() {
    let a = Device::new();
    a.natives(PLAIN);
    bare(&a.remote());
    a.ok(
        "repo.init",
        json!({"device":"alpha","repo":"~/library","remote":a.remote()}),
    );
    let e = a.blocked("import.batch_commit", choose(&a, true, "discard").0);
    assert_eq!(e.details.unwrap()["next"], "sync.run");
    let done = import(&a, false);
    assert_eq!(done["published"], false, "{done}");
    let refs = || git(&a.remote(), &["for-each-ref"], None);
    assert_eq!(refs(), "", "nothing leaves this machine");
    // A credential added and removed again before the first push is still found.
    let token = format!("ghp_{}", "pA9c".repeat(9));
    a.edit(&[("notes/late.md", Some(token.as_str()))]);
    a.edit(&[("notes/late.md", None)]);
    let e = a.call("sync.run", json!({})).unwrap_err();
    assert_eq!(e.code, "scan_rejected", "{e}");
    assert_eq!(refs(), "");
}

/// A device that chose a layout and synced first is asked once per target, for the whole
/// target; nothing is let through that this machine wrote before, or that was not previewed.
#[test]
fn the_first_write_of_a_target_is_confirmed_once() {
    let a = Device::new();
    a.publish();
    a.natives(PLAIN);
    import(&a, false);
    let b = Device::joined(&a);
    b.select();
    b.timed();
    let round = b.ok("sync.run", json!({}));
    assert_eq!(round["apply"]["not_started"], json!(AGENTS));
    assert_eq!(b.held(""), [""; 0]);
    for target in AGENTS {
        let plan = b.ok("local.plan", json!({"target":target}));
        assert_eq!(plan["tier"], "confirm", "{plan}");
        let alone = b.by(
            &Caller::background(Policy::FULL),
            "local.apply",
            json!({"target":target}),
        );
        assert_eq!(alone.unwrap_err().code, "needs_local_confirmation");
    }

    // New content after the preview: the reviewed plan no longer applies.
    let plan = b.ok("local.plan", json!({"target":"codex"}));
    let reviewed = json!({"target":"codex","plan":plan["binding"]});
    let note = format!("Paper rules of codex, {PLAIN}. Later.\n");
    commit(&a.remote(), &[("notes/codex.md", Some(note.into_bytes()))]);
    b.timed();
    let e = b.call("local.apply", reviewed).unwrap_err();
    assert_eq!(e.code, "plan_changed", "{e}");
    assert!(!b.home.join(NATIVES[1]).exists());

    for (i, target) in AGENTS.iter().enumerate() {
        shown();
        assert_ne!(b.apply(target)["writes"], 0);
        assert_eq!(shown().matches("method: \"local.apply\"").count(), 1);
        assert_eq!(b.held(target), [""; 0]);
        assert!(b.text(NATIVES[i]).contains("Later."));
    }
    b.timed();
    assert_eq!(b.held(""), [""; 0]);
    b.clean(&AGENTS);

    // Taking the first write back takes the start back too: all of it is confirmed again. One
    // that is no longer managed is decided entry by entry as before.
    b.ok("local.rollback", json!({"target":"codex"}));
    let edited = b.text(NATIVES[2]).replace("Later.", "Now.");
    fs::write(b.home.join(NATIVES[2]), edited).unwrap();
    let file = json!({"target":"hermes","path":format!("~/{}", NATIVES[2]),"action":"unmanage"});
    b.ok("local.reclaim", file);
    let note = format!("Paper rules of codex, {PLAIN}. Again.\n!`date`\n");
    commit(&a.remote(), &[("notes/codex.md", Some(note.into_bytes()))]);
    b.timed();
    println!("held {:?}", b.held(""));
    let round = b.ok("sync.run", json!({}));
    assert_eq!(round["apply"]["not_started"], json!(["codex"]), "{round}");
    assert_eq!(b.held("codex"), [""; 0]);
    let codex = json!({"target":"codex"});
    let alone = b.by(
        &Caller::background(Policy::FULL),
        "local.apply",
        codex.clone(),
    );
    assert_eq!(alone.unwrap_err().code, "needs_local_confirmation");
    assert!(!b.home.join(NATIVES[1]).exists());
    let native = b.home.join(NATIVES[2]);
    let before = fs::read(&native).ok();
    let e = b.call("local.apply", json!({"target":"hermes"}));
    assert_eq!(e.unwrap_err().code, "blocked");
    assert_eq!(fs::read(&native).ok(), before);
}

/// Plain packages are installed as links. Returns two machines that both have one, both on the
/// recipient list.
fn linked() -> (Device, Device) {
    let a = Device::new();
    a.publish();
    a.natives(PLAIN);
    a.enroll();
    import(&a, false);
    fs::remove_dir_all(a.home.join(SKILLS[0])).unwrap();
    a.apply("claude-code");
    a.ok("sync.run", json!({}));
    let b = Device::joined(&a);
    b.enroll();
    b.select();
    b.apply("claude-code");
    b.ok("sync.run", json!({}));
    a.blocked("sync.run", json!({}));
    a.ok("device.confirm_recipient", json!({"generation":2}));
    a.ok("sync.run", json!({}));
    for d in [&a, &b] {
        assert!(d.home.join(SKILLS[0]).is_symlink());
    }
    (a, b)
}
const LINKED: &str = "claude-code:skill:paper";

#[test]
fn an_encryption_that_cannot_happen_has_no_preview() {
    let d = Device::new();
    d.publish();
    d.ok(
        "library.write",
        json!({"kind":"note","id":"lamp","content":"Paper lamps.\n"}),
    );
    let refused = |kind: &str, id: &str| {
        let p = json!({"action": "encrypt", "kind": kind, "id": id});
        d.call("library.preview", p).unwrap_err()
    };
    let e = refused("note", "lamp");
    assert_eq!(e.code, "blocked", "{e}");
    let next = json!({"reason": "no_recipients", "next": "recovery.create"});
    assert_eq!(e.details, Some(next));
    assert_eq!(refused("note", "nowhere").code, "not_found");
    assert_eq!(refused("layout", "default").code, "invalid_params");
}
/// The link still leads to the approved package, scripts included.
fn still_linked(d: &Device) {
    assert!(d.home.join(SKILLS[0]).is_symlink());
    assert_eq!(
        d.text(&format!("{}/SKILL.md", SKILLS[0])),
        package(SKILL, PLAIN)
    );
    let run = d.home.join(SKILLS[0]).join("scripts/run.sh");
    assert_eq!(fs::read_to_string(&run).unwrap(), package(SCRIPT, PLAIN));
    assert_ne!(fs::metadata(&run).unwrap().permissions().mode() & 0o100, 0);
}
/// The link became an owner-only copy of the encrypted package.
fn copied(d: &Device) {
    let (doc, run) = (
        format!("{}/SKILL.md", SKILLS[0]),
        format!("{}/scripts/run.sh", SKILLS[0]),
    );
    assert_eq!(d.mode(SKILLS[0]), 0o700);
    assert_eq!((d.text(&doc), d.mode(&doc)), (package(SKILL, PLAIN), 0o600));
    assert_eq!(
        (d.text(&run), d.mode(&run)),
        (package(SCRIPT, PLAIN), 0o700)
    );
    assert_eq!(d.apply("claude-code")["writes"], 0);
    d.clean(&["claude-code"]);
}

/// The package becomes encrypted where it was linked: on the machine that encrypts, and on
/// another one that receives it. It waits as it was, whole, until the person accepts it; then
/// the link becomes an owner-only copy. The first machine takes that back and accepts it again.
#[test]
fn a_linked_package_that_becomes_encrypted_turns_into_a_private_copy() {
    let (a, b) = linked();
    let before = (a.head(), a.held(""));
    let encrypt = |kind: &str, id: &str| json!({"action": "encrypt", "kind": kind, "id": id});
    let seen = a.ok("library.preview", encrypt("skill", "paper"));
    let readers = json!(["claude-code", "codex", "hermes"]);
    assert_eq!(seen["readers"], readers, "{seen}");
    let notice = seen["notice"].as_str().unwrap();
    for place in ["历史里的明文仍然看得到", "备份", "库工作目录"] {
        assert!(notice.contains(place), "{notice}");
    }
    assert_eq!(seen["tightens"], json!([]), "a link is not followed");
    assert_eq!(
        (&seen["plan"], &seen["next_version"]),
        (&json!(null), &json!(null))
    );
    assert_eq!(
        (&seen["tier"], &seen["assurance"]),
        (&json!("confirm"), &json!("owner"))
    );
    // The link is what changes, as the round after it finds.
    let landing = &seen["targets"][0];
    assert_eq!(landing["items"], json!([LINKED]), "{landing}");
    assert_eq!(landing["class"], "confirm", "{landing}");
    assert!(
        landing["files"].to_string().contains(SKILLS[0]),
        "{landing}"
    );
    let paths = seen["changes"].to_string();
    assert!(paths.contains("skills/paper.tar.age") && paths.contains("skills/paper/SKILL.md"));
    assert!(!seen.to_string().contains(PLAIN), "{seen}");
    // Text inside an instruction file reads the same afterwards.
    let seen = a.ok("library.preview", encrypt("note", "codex"));
    assert_eq!(seen["readers"], readers, "{seen}");
    let landings = seen["targets"].as_array().unwrap();
    assert!(landings.iter().all(|t| t["items"] == json!([])), "{seen}");
    assert_eq!((a.head(), a.held("")), before, "a preview changes nothing");
    let done = a.ok("library.encrypt", json!({"kind":"skill","id":"paper"}));
    // The link leads to the approved copy, so the library has nothing plain any more.
    assert_eq!(done["apply"]["held"][0]["item"], LINKED, "{done}");
    still_linked(&a);
    assert_eq!(
        done["notice"],
        continuo_core::v2::secrets::encrypt::HISTORY_WARNING
    );
    assert!(!a.root().join("skills/paper/SKILL.md").exists());
    a.blocked("library.preview", encrypt("skill", "paper"));
    for d in [&a, &b] {
        d.timed();
        still_linked(d);
        assert_eq!(d.held("claude-code"), [LINKED]);
        let done = d.ok("sync.decide", json!({"item":LINKED,"decision":"accept"}));
        copied(d);
        d.timed();
        copied(d);
        if d.home == a.home {
            d.ok("sync.undo_apply", json!({"record":done["record"]}));
            still_linked(d);
        }
    }
    a.ok("sync.unpin", json!({"item":LINKED}));
    a.timed();
    a.ok("sync.decide", json!({"item":LINKED,"decision":"accept"}));
    copied(&a);
}

/// What `library.encrypt` does at once to the files that already hold the entry.
mod encrypting_an_entry_closes_the_files_that_hold_it {
    use super::*;
    use continuo_core::v2::{
        effective,
        secrets::{encrypt, publish::Vault},
        writer::Writer,
    };

    const NOTE: &str = "codex";
    fn encrypt() -> Value {
        json!({"kind": "note", "id": NOTE})
    }

    /// Three agents read the note as plain text, in files everybody may read.
    fn open() -> Device {
        let a = Device::new();
        a.publish();
        a.natives(PLAIN);
        a.enroll();
        import(&a, false);
        fs::remove_dir_all(a.home.join(SKILLS[0])).unwrap();
        AGENTS.iter().for_each(|target| drop(a.apply(target)));
        a.timed();
        assert_eq!(modes(&a), [0o644; 3]);
        a
    }
    fn modes(a: &Device) -> [u32; 3] {
        NATIVES.map(|file| a.mode(file))
    }
    fn paths(a: &Device) -> Vec<Value> {
        NATIVES.map(|file| json!(a.home.join(file))).to_vec()
    }
    fn all(a: &Device) -> [String; 3] {
        NATIVES.map(|file| a.text(file))
    }
    fn receipts(a: &Device) -> Value {
        a.ok("local.receipts", json!({}))["receipts"].clone()
    }
    fn ledger(a: &Device) -> String {
        fs::read_to_string(effective::Ledger::path(a.svc.env().paths())).unwrap()
    }

    /// A version that waits is on record as it is. Once the entry is encrypted it is not.
    #[test]
    fn and_what_waits_is_no_longer_on_record_as_plain_text() {
        let a = open();
        let word = "waiting-lantern";
        let text = format!(
            "{}Look at @~/desk/{word}.md first.\n",
            rules("codex", PLAIN)
        );
        a.edit(&[("notes/codex.md", Some(&text))]);
        a.timed();
        assert_eq!(a.held("").len(), 3);
        assert!(ledger(&a).contains(word));
        let done = a.ok("library.encrypt", encrypt());
        assert_eq!(done["notice"], encrypt::HISTORY_WARNING);
        assert!(!a.root().join("notes/codex.md").exists());
        assert!(!ledger(&a).contains(word));
        let now = ledger(&a);
        a.timed();
        assert_eq!(a.held("").len(), 3);
        assert_eq!(ledger(&a), now, "the round after it has nothing to do");
    }

    /// The person has read what automatic writing means.
    fn explained() -> Device {
        let a = open();
        a.ok("sync.acknowledge", json!({"kind": "disclosure"}));
        a
    }
    const NEWS: &str = "Paper is counted twice now.\n";
    /// One more change, which every sync takes to those it may write to.
    fn with_news(a: &Device) {
        a.edit(&[("notes/hermes.md", Some(NEWS))]);
        a.timed();
    }
    /// Which of the three files say it.
    fn news(a: &Device) -> [bool; 3] {
        all(a).map(|text| text.contains(NEWS))
    }
    /// What the round right after it did. The plain text is gone in any case.
    fn encrypted(a: &Device) -> Value {
        let done = a.ok("library.encrypt", encrypt());
        assert!(done["apply"]["error"].is_null(), "{done}");
        assert_eq!(done["notice"], encrypt::HISTORY_WARNING);
        assert!(!a.root().join("notes/codex.md").exists());
        assert!(a.root().join("notes/codex.md.age").exists());
        done["apply"].clone()
    }
    fn codex(a: &Device, version: &str) {
        let package = json!({"name": "@openai/codex", "version": version}).to_string();
        let path = ".local/lib/node_modules/@openai/codex/package.json";
        a.write(path, &package, 0o644);
    }

    /// Codex could not be written to when the change came, and now it can. Whether that is done
    /// right after the encryption is up to what the person has read.
    #[test]
    fn and_nothing_else_is_written_before_automatic_writing_was_explained() {
        for a in [open(), explained()] {
            codex(&a, "1.0.0");
            with_news(&a);
            assert_eq!(news(&a), [true, false, true]);
            codex(&a, "0.177.4");
            let texts = all(&a);
            let apply = encrypted(&a);
            if apply["disclosure"].is_null() {
                assert_eq!(news(&a), [true; 3], "{apply}");
                continue;
            }
            assert_eq!(apply["applied"], json!([]), "{apply}");
            assert_eq!(all(&a), texts);
            a.ok("sync.acknowledge", json!({"kind": "disclosure"}));
            a.timed();
            assert_eq!(news(&a), [true; 3]);
        }
    }

    /// The files of an agent cannot be written: that one waits, and nothing else does.
    #[test]
    fn and_an_agent_that_cannot_be_written_to_waits_alone() {
        let a = explained();
        codex(&a, "1.0.0");
        with_news(&a);
        codex(&a, "0.177.4");
        a.chmod(".codex/AGENTS.md", 0o600);
        a.chmod(".codex", 0o555);
        encrypted(&a);
        a.chmod(".codex", 0o755);
        assert_eq!(news(&a), NATIVES.map(|file| !file.starts_with(".codex/")));
        a.timed();
        assert_eq!(news(&a), [true; 3]);
    }

    /// What this machine has to do cannot be worked out: the entry is encrypted all the same, and
    /// it is said when the plain text in the library goes.
    #[test]
    fn and_a_round_that_fails_says_when_the_plain_text_goes() {
        let a = explained();
        codex(&a, "1.0.0");
        with_news(&a);
        codex(&a, "0.177.4");
        a.write(".config/continuo/programs.toml", "[programs.codex\n", 0o600);
        let done = a.call("library.encrypt", encrypt()).unwrap();
        fs::remove_file(a.home.join(".config/continuo/programs.toml")).unwrap();
        let why = done["apply"]["error"]["message"].as_str();
        let why = why.unwrap_or_else(|| panic!("{done:#}"));
        let end = format!(
            "这次没清掉：更新这台电脑上的文件时出错，下一次同步成功后才没有。出错的原因：{why}"
        );
        let notice = done["notice"].as_str().unwrap();
        assert!(notice.ends_with(&end), "{notice}");
        assert!(a.root().join("notes/codex.md").exists());
        a.timed();
        assert!(!a.root().join("notes/codex.md").exists());
        assert_eq!(news(&a), [true; 3]);
    }

    #[test]
    fn and_what_asks_goes_on_waiting_for_an_answer() {
        let a = explained();
        let asks = format!("{}See @~/desk/asks.md.\n", rules("claude-code", PLAIN));
        a.edit(&[("notes/claude-code.md", Some(&asks))]);
        with_news(&a);
        let (texts, held) = (all(&a), a.held(""));
        assert_eq!((news(&a), held.len()), ([true; 3], 3));
        let apply = encrypted(&a);
        assert_eq!(apply["held"].as_array().unwrap().len(), 3, "{apply}");
        assert_eq!((all(&a), a.held("")), (texts, held));
    }

    #[test]
    fn and_a_landing_nobody_applied_stays_empty() {
        let a = explained();
        a.write(".claude-desk/settings.json", "{}\n", 0o644);
        let layout = fs::read_to_string(a.root().join("layouts/default.toml")).unwrap();
        let more =
            "\n[[targets]]\nid = \"desk\"\nagent = \"claude-code\"\nhome = \"~/.claude-desk\"\n";
        a.edit(&[("layouts/default.toml", Some(&(layout + more)))]);
        with_news(&a);
        assert_eq!(news(&a), [true; 3]);
        let apply = encrypted(&a);
        assert_eq!(apply["not_started"], json!(["desk"]), "{apply}");
        assert!(!a.home.join(".claude-desk/CLAUDE.md").exists());
    }

    #[test]
    fn and_landings_that_were_given_back_are_left_alone() {
        let a = explained();
        let preview = a.ok("local.takeover_preview", json!({}));
        assert_eq!(preview["ready"], true, "{}", preview["blockers"]);
        let done = a.ok("local.takeover", json!({"plan": preview["plan"]}));
        let batch = json!({"batch": done["batch_id"]});
        a.ok("local.takeover_revert", batch);
        let texts = all(&a);
        with_news(&a);
        let apply = encrypted(&a);
        assert_eq!(apply["given_back"], json!(AGENTS), "{apply}");
        assert_eq!(all(&a), texts);
    }

    #[test]
    fn and_an_agent_of_a_version_nobody_knows_is_left_alone() {
        let a = explained();
        codex(&a, "1.0.0");
        with_news(&a);
        let apply = encrypted(&a);
        assert_eq!(apply["stopped"][0]["target"], "codex", "{apply}");
        assert_eq!(news(&a), [true, false, true]);
    }

    #[test]
    fn once_it_is_published_and_no_rollback_opens_them_again() {
        let a = open();
        // One more version, applied by hand for one agent and by a round for the others.
        let second = "Second paper lamp.\n";
        a.edit(&[("notes/codex.md", Some(second))]);
        a.apply(AGENTS[0]);
        let round = a.timed();
        let texts = all(&a);
        assert!(texts.iter().all(|t| t.contains(second)), "{texts:?}");
        assert_eq!(modes(&a), [0o644; 3]);
        let undo = receipts(&a);

        let mut look = encrypt();
        look["action"] = json!("encrypt");
        let seen = a.ok("library.preview", look);
        let row = |path: Value| json!({"path": path, "from": "0644"});
        let rows: Vec<Value> = paths(&a).into_iter().map(row).collect();
        assert_eq!(seen["tightens"], json!(rows), "{seen}");
        assert_eq!(modes(&a), [0o644; 3], "a preview changes nothing");

        shown();
        let done = a.ok("library.encrypt", encrypt());
        let asked = shown();
        for file in NATIVES {
            let line = format!("推送成功后把 ~/{file} 的权限从 0644 收紧为 0600，只有你能读");
            assert!(asked.contains(&line), "{asked}");
        }
        assert!(asked.contains("assurance: Owner"), "{asked}");
        assert_eq!(done["tightened"], json!(paths(&a)), "{done}");
        assert_eq!(done["not_tightened"], json!([]), "{done}");
        assert_eq!((modes(&a), all(&a)), ([0o600; 3], texts));
        // The library of this machine has moved on by now.
        assert!(done["apply"]["error"].is_null(), "{done}");
        assert_eq!(done["notice"], encrypt::HISTORY_WARNING);
        assert!(!a.root().join("notes/codex.md").exists());
        assert!(a.root().join("notes/codex.md.age").exists());

        // Nothing of it is a hand edit, and nothing writes the files again.
        a.timed();
        assert!(a.clean(&AGENTS)["readable_by_others"].is_null());
        assert_eq!(a.held(""), [""; 0]);
        assert_eq!(modes(&a), [0o600; 3]);

        // Each file has a receipt and a backup nobody else reads. None of them is offered.
        assert_eq!(receipts(&a), undo);
        let writer = Writer::new(a.svc.env().paths());
        let closed: Vec<_> = (writer.receipts().unwrap().into_iter())
            .filter(|r| r.tightens)
            .collect();
        assert_eq!(closed.len(), 3);
        for receipt in &closed {
            assert_eq!((receipt.writes, receipt.entries.len()), (1, 1));
            assert!(receipt.entries[0].backup.is_some());
            let e = a.call("local.rollback", json!({"receipt": receipt.id}));
            assert_eq!(e.unwrap_err().code, "not_found");
        }
        for file in fs::read_dir(writer.dir()).unwrap() {
            let file = file.unwrap();
            let mode = file.metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "{:?} is {mode:o}", file.file_name());
        }

        // The writes before it still go back, to text that is encrypted by now.
        a.ok("local.rollback", json!({"target": AGENTS[0]}));
        let record = round["apply"]["record"].as_str().unwrap();
        a.ok("sync.undo_apply", json!({"record": record}));
        let texts = all(&a);
        assert!(!texts.iter().any(|t| t.contains(second)), "{texts:?}");
        assert!(texts.iter().all(|t| t.contains(&rules("codex", PLAIN))));
        assert_eq!(modes(&a), [0o600; 3]);
        let status = a.ok("local.status", json!({}));
        assert!(status["readable_by_others"].is_null(), "{status}");
        for word in ["\"edited\"", "\"conflict\""] {
            assert!(!status.to_string().contains(word), "{status}");
        }
    }

    /// The person confirms; meanwhile each file becomes something else.
    struct Meanwhile(PathBuf);
    impl LocalConfirmer for Meanwhile {
        fn confirm(&self, r: &ConfirmationRequest) -> Decision {
            let file = |i: usize| self.0.join(NATIVES[i]);
            let text = fs::read_to_string(file(0)).unwrap();
            fs::write(file(0), format!("{text}Mine.\n")).unwrap();
            fs::rename(file(1), self.0.join("elsewhere.md")).unwrap();
            std::os::unix::fs::symlink(self.0.join("elsewhere.md"), file(1)).unwrap();
            let locked = fs::Permissions::from_mode(0o500);
            fs::set_permissions(file(2).parent().unwrap(), locked).unwrap();
            Yes.confirm(r)
        }
        fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
            Yes.local_input()
        }
    }

    #[test]
    fn except_those_that_changed_after_the_confirmation() {
        let a = open();
        let meanwhile = Box::new(Meanwhile(a.home.clone()));
        let caller = Caller::cli_interactive(Policy::FULL, meanwhile);
        let done = a.by(&caller, "library.encrypt", encrypt());
        a.chmod(".hermes", 0o755);
        let done = done.unwrap();
        assert_eq!(done["tightened"], json!([]), "{done}");
        let rows = paths(&a).into_iter().zip(["edited", "edited", "denied"]);
        let rows: Vec<Value> = rows
            .map(|(path, reason)| json!({"path": path, "reason": reason}))
            .collect();
        assert_eq!(done["not_tightened"], json!(rows), "{done}");
        // The entry is encrypted all the same, and the files are as they were found.
        let remote = git(&a.remote(), &["ls-tree", "-r", "--name-only", "main"], None);
        assert!(remote.contains("notes/codex.md.age") && !remote.contains("notes/codex.md\n"));
        assert!(a.text(NATIVES[0]).ends_with("Mine.\n"));
        assert_eq!((a.mode(NATIVES[0]), a.mode(NATIVES[2])), (0o644, 0o644));
        assert!(a.home.join(NATIVES[1]).is_symlink());
        assert_eq!(a.mode("elsewhere.md"), 0o644);
        // Nothing is left half done: the next apply closes what it may write.
        a.timed();
        a.apply(AGENTS[2]);
        assert_eq!(a.mode(NATIVES[2]), 0o600);
    }

    #[test]
    fn except_one_with_another_name_elsewhere() {
        let a = open();
        let other = a.home.join("another-name.md");
        fs::hard_link(a.home.join(NATIVES[1]), &other).unwrap();
        let why = "这个文件在别处还有一个硬链接";
        let mut look = encrypt();
        look["action"] = json!("encrypt");
        let seen = a.ok("library.preview", look);
        let says = |row: &Value| row["why"].as_str().is_some_and(|w| w.contains(why));
        let rows = seen["tightens"].as_array().unwrap().iter();
        assert_eq!(rows.map(says).collect::<Vec<_>>(), [false, true, false]);

        shown();
        let done = a.ok("library.encrypt", encrypt());
        let asked = shown();
        let line = format!(
            "~/{} 的权限是 0644，收不紧，别的账户还能读：{why}",
            NATIVES[1]
        );
        assert!(asked.contains(&line), "{asked}");
        let open = done["not_tightened"].as_array().unwrap();
        assert_eq!(open.len(), 1, "{done}");
        assert_eq!(open[0]["path"], paths(&a)[1]);
        assert_eq!(open[0]["reason"], "hard_link");
        assert!(says(&open[0]), "{done}");
        assert_eq!(modes(&a), [0o600, 0o644, 0o600]);
        // It is named as long as it is open, and closed once it is the only name.
        let status = a.ok("local.status", json!({}));
        assert!(status["readable_by_others"]
            .to_string()
            .contains(NATIVES[1]));
        let e = a.call("local.apply", json!({"target": AGENTS[1]}));
        let e = e.unwrap_err();
        assert_eq!(e.code, "blocked");
        assert!(says(&json!({"why": e.details.unwrap()["reason"]})));
        fs::remove_file(other).unwrap();
        a.apply(AGENTS[1]);
        assert_eq!(modes(&a), [0o600; 3]);
    }

    #[test]
    fn but_not_before_the_push_is_known_to_have_arrived() {
        let a = open();
        let hook = |name: &str, script: String| {
            let file = a.remote().join("hooks").join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, script).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
            file
        };
        // Refused.
        let refuse = hook("pre-receive", "#!/bin/sh\nexit 1\n".into());
        let e = a.call("library.encrypt", encrypt()).unwrap_err();
        assert!(e.details.is_none_or(|d| d["tightened"].is_null()));
        assert_eq!(modes(&a), [0o644; 3]);
        fs::remove_file(refuse).unwrap();

        // Received, but nobody could tell: the connection breaks before the answer, and the
        // remote is gone when it is asked again.
        let (here, away) = (a.remote(), a.remote().with_extension("away"));
        let lose = format!(
            "#!/bin/sh\n[ \"$1\" = committed ] || exit 0\nmv '{}' '{}'\nkill -9 $PPID\n",
            here.display(),
            away.display()
        );
        let lose = hook("reference-transaction", lose);
        let e = a.call("library.encrypt", encrypt()).unwrap_err();
        assert!(e.details.is_none_or(|d| d["tightened"].is_null()));
        assert_eq!(modes(&a), [0o644; 3]);
        fs::rename(away, here).unwrap();
        fs::remove_file(lose).unwrap();
        // One of them is edited before the answer is known.
        let mine = format!("{}Mine.\n", a.text(NATIVES[0]));
        fs::write(a.home.join(NATIVES[0]), &mine).unwrap();
        let env = a.svc.env();
        Vault::open(env)
            .unwrap()
            .reconcile(&env.lock().unwrap())
            .unwrap();
        assert_eq!(modes(&a), [0o644, 0o600, 0o600]);
        assert_eq!(a.text(NATIVES[0]), mine);
    }
}

/// Every operation in the catalog, called with parameters that reach an encrypted entry. An
/// operation added later has to be listed here before this passes.
fn reaching(d: &Device, method: &str) -> Vec<Value> {
    let none = json!({});
    let zero = "0".repeat(64);
    let targets = || {
        AGENTS
            .iter()
            .map(|t| json!({ "target": t }))
            .collect::<Vec<_>>()
    };
    let encrypted = [
        ("note", "claude-code"),
        ("note", "hermes"),
        ("skill", "paper"),
    ];
    let entries = |more: Value| {
        encrypted
            .iter()
            .map(|(kind, id)| {
                let mut p = json!({"kind":kind,"id":id});
                p.as_object_mut()
                    .unwrap()
                    .extend(more.as_object().unwrap().clone());
                p
            })
            .collect::<Vec<_>>()
    };
    // An edit of a set the landings with encrypted entries use: it takes the package out.
    let dropped = || {
        let set = json!({"kind":"set","id":"common"});
        let read = d.ok("library.read", set);
        let content = read["content"].as_str().unwrap();
        assert!(content.contains("\"paper\""), "{content}");
        let content = content.replace("\"paper\"", "");
        json!({"kind":"set","id":"common","content":content,"expected":read["version"]})
    };
    let import = json!({"agent":"claude-code","root":"~/.claude"});
    // A batch of whatever these roots still offer, or of nothing, which is refused.
    let batch = || {
        let mut p = json!({"sources":[
            {"agent":"claude-code","root":"~/.claude"},
            {"agent":"codex","root":"~/.codex"},
            {"agent":"hermes","root":"~/.hermes"}
        ]});
        let found = d.ok("import.batch_preview", p.clone());
        let mut choices = json!({});
        for (n, row) in found["items"].as_array().unwrap().iter().enumerate() {
            if row["selectable"] == true {
                choices[row["key"].as_str().unwrap()] =
                    json!({"id":format!("again-{n}"),"set":"common","encrypt":n % 2 == 0});
            }
        }
        p["choices"] = choices;
        p["preview"] = d
            .call("import.batch_preview", p.clone())
            .map_or(json!(zero), |v| v["digest"].clone());
        p
    };
    match method {
        "system.describe"
        | "system.version"
        | "local.scan"
        | "local.status"
        | "local.takeover_preview"
        | "layout.list"
        | "layout.vars"
        | "sync.status"
        | "sync.check"
        | "sync.held"
        | "secret.list"
        | "device.list"
        | "adapter.list"
        | "sync.run"
        | "secret.publish"
        | "device.request"
        | "recovery.create" => vec![none],
        "library.list" => vec![none, json!({"kind":"note"}), json!({"kind":"skill"})],
        "library.read" | "library.encrypt" => entries(none),
        "library.write" => {
            let mut all = entries(json!({"content":"Replaced.\n","expected":zero}));
            all.push(dropped());
            all
        }
        "library.preview" => {
            let mut all = entries(json!({"action":"write","content":"Replaced.\n"}));
            all.extend(entries(json!({"action":"delete"})));
            all.extend(entries(json!({"action":"encrypt"})));
            all.extend(entries(json!({"action":"rename_id","new_id":"renamed"})));
            let mut set = dropped();
            set["action"] = json!("write");
            all.push(set);
            all
        }
        "library.delete" => entries(json!({"expected":zero})),
        "library.rename_id" => entries(json!({"new_id":"renamed"})),
        "compose.preview"
        | "local.plan"
        | "local.apply"
        | "local.rollback"
        | "local.receipts"
        | "local.rollback_preview" => targets(),
        "local.reclaim" | "local.reclaim_preview" => [
            Some("reclaim"),
            Some("restore"),
            Some("unmanage"),
            // The edit alone.
            None,
        ]
        .iter()
        .flat_map(|action| {
            [0, 1].into_iter().flat_map(move |i| {
                [NATIVES[i].to_owned(), format!("{}/SKILL.md", SKILLS[i])].map(|path| {
                    let mut p = json!({"target":AGENTS[i],"path":format!("~/{path}")});
                    if let Some(action) = action {
                        p["action"] = json!(action);
                    }
                    p
                })
            })
        })
        .collect(),
        "local.takeover" => {
            let plan = d.ok("local.takeover_preview", none)["plan"].clone();
            // Empty while something blocks the batch.
            vec![json!({"plan": if plan == "" { json!(zero) } else { plan }})]
        }
        "local.recover" | "local.recover_preview" => vec![none],
        "local.takeover_revert" | "local.takeover_revert_preview" => vec![json!({"batch":"none"})],
        "import.preview" => vec![import],
        "import.commit" => {
            let mut p = import;
            p["preview"] = json!(zero);
            vec![p]
        }
        "import.batch_preview" => {
            let mut p = batch();
            p.as_object_mut().unwrap().remove("preview");
            vec![p]
        }
        "import.batch_commit" => vec![batch()],
        "layout.preview_switch" | "layout.save_from_local" => vec![json!({"layout":"default"})],
        "layout.select" => vec![json!({"layout":"default","plan":zero})],
        "layout.preview_vars" => vec![json!({"vars":{"desk":"~/desk"}})],
        "layout.set_vars" => {
            let vars = json!({"desk":"~/desk"});
            let preview = d.ok("layout.preview_vars", json!({"vars":vars}));
            vec![json!({"vars":vars,"plan":preview["plan"]})]
        }
        "sync.decide" => ["defer", "revoke", "accept"]
            .iter()
            .flat_map(|decision| {
                d.held("")
                    .into_iter()
                    .map(move |item| json!({"item":item,"decision":decision}))
            })
            .collect(),
        // The newest ones: what was accepted, then what a round applied by itself.
        "sync.undo_apply" => d.ok("sync.held", none)["records"]
            .as_array()
            .unwrap()
            .iter()
            .take(3)
            .flat_map(|r| {
                [false, true].map(|source| json!({"record":r["id"],"revert_repository":source}))
            })
            .collect(),
        "sync.unpin" => vec![json!({"item":"claude-code:always:claude-code"})],
        "sync.acknowledge" => ["summary", "notices", "disclosure"]
            .map(|kind| json!({ "kind": kind }))
            .to_vec(),
        "sync.resolve" => ["local", "remote", "merged"]
            .map(|c| json!({"entry":"notes/claude-code.md.age","choice":c}))
            .to_vec(),
        "sync.repair" => [
            "review_main",
            "resume_import",
            "abandon",
            "normalize_paths",
            "skip_history",
        ]
        .map(|action| json!({ "action": action }))
        .to_vec(),
        "sync.rebuild" => vec![none, json!({"paths":["notes/claude-code.md.age"]})],
        "sync.remove_path_backup" => vec![json!({"commit":d.head()})],
        "repo.init" => vec![json!({"repo":"~/library","device":"alpha"})],
        "repo.join" => {
            vec![json!({"repo":"~/library","device":"alpha","remote":d.home.join("other.git")})]
        }
        "repo.remote" => vec![json!({"remote":d.home.join("other.git")})],
        "secret.set" | "secret.forget" => vec![json!({"id":"lamp"})],
        "secret.grant" | "secret.revoke" => vec![json!({"id":"lamp","target":"claude-code"})],
        "secret.grant_again" => vec![none],
        "device.setup" => vec![json!({"backend":"file"})],
        "device.approve" | "device.revoke" => vec![json!({"device":"bravo"})],
        "device.confirm_recipient" => vec![json!({"generation":1})],
        "vendor.preview_add" => vec![json!({"link":"https://source.invalid/art/kit"})],
        "vendor.add" => vec![json!({
            "link":"https://source.invalid/art/kit","commit":"0".repeat(40),"skills":[{"path":"."}],
        })],
        "vendor.preview_update" => vec![json!({"id":"paper"})],
        "vendor.update" => vec![json!({"id":"paper","commit":"0".repeat(40)})],
        "adapter.install" | "merge_driver.register" => vec![json!({"id":"lamp"})],
        "adapter.trust" => vec![json!({"id":"lamp","sha256":zero})],
        "migrate07.preview" => vec![json!({"snapshot":"~/none"})],
        "migrate07.commit" => vec![json!({"snapshot":"~/none","preview":zero})],
        other => panic!(
            "{other} is new in the catalog: list it in `reaching` with parameters that touch an \
             encrypted entry, so its result and its confirmation are checked for encrypted text"
        ),
    }
}

/// What a [`sweep`] reached. A guard that only meets refusals proves nothing.
#[derive(Debug, Default)]
struct Reached {
    /// Operations that answered.
    done: BTreeSet<&'static str>,
    /// Operations that got as far as showing a confirmation.
    asked: BTreeSet<&'static str>,
    /// Operations whose answer or confirmation names an effect and leaves its text out.
    hid: BTreeSet<&'static str>,
}
impl Reached {
    fn all(&self, done: &[&str], asked: &[&str], hid: &[&str]) {
        for (what, found, wanted) in [
            ("answers", &self.done, done),
            ("asks", &self.asked, asked),
            ("hides", &self.hid, hid),
        ] {
            for method in wanted {
                assert!(found.contains(method), "{method} never {what}: {self:?}");
            }
        }
    }
}

/// Call every operation `wanted` as an MCP client, a background round and a person who
/// declines.
fn sweep(d: &Device, wanted: impl Fn(&str) -> bool) -> Reached {
    let policy = Policy::FULL;
    let mut reached = Reached::default();
    // Reads first: what they return must not depend on what a later call changes.
    let mut operations: Vec<_> = catalog().iter().filter(|o| wanted(o.method)).collect();
    operations.sort_by_key(|o| o.confirm != Confirm::Never);
    for op in operations {
        for params in reaching(d, op.method) {
            for caller in [
                Caller::mcp(policy),
                Caller::background(policy),
                Caller::cli_interactive(policy, Box::new(No)),
            ] {
                shown();
                let out = d.by(&caller, op.method, params.clone());
                let asked = shown();
                if !asked.is_empty() {
                    reached.asked.insert(op.method);
                }
                if out.is_ok() {
                    reached.done.insert(op.method);
                }
                if asked.contains(HIDDEN) || format!("{out:?}").contains(HIDDEN) {
                    reached.hid.insert(op.method);
                }
                println!(
                    "{} {params}: {}",
                    op.method,
                    out.map_or_else(|e| format!("{}: {}", e.code, e.message), |_| "ok".into())
                );
            }
        }
    }
    reached
}

/// Giving up a hand edit shows what comes back with the text, and nothing of the rest of the
/// landing. What an encrypted entry refers to or sets is not quoted, to anyone.
#[test]
fn restoring_encrypted_text_shows_its_own_effects_and_quotes_nothing() {
    let a = origin(SHARED);
    AGENTS.iter().for_each(|target| drop(a.apply(target)));
    a.timed();
    let doc = format!("{}/SKILL.md", SKILLS[0]);
    let run = format!("{}/scripts/run.sh", SKILLS[0]);
    let reference = format!("@{REFERENCE}.md");
    // Also in the person's own lines, which come first. With it there nothing would come back.
    let own = a.text(NATIVES[0]).replacen(&reference, "the shelf", 1);
    fs::write(a.home.join(NATIVES[0]), own).unwrap();
    for (file, from, kinds) in [
        (NATIVES[0], &*reference, vec!["external_reference"]),
        (&doc, "Fold it", vec!["tool_permission"]),
        (&run, "echo", vec!["executable_bit", "executable_content"]),
    ] {
        let written = a.text(file);
        assert!(written.contains(from), "{written}");
        fs::write(a.home.join(file), written.replace(from, "Mine")).unwrap();
        let params = json!({"target":"claude-code","path":format!("~/{file}"),"action":"restore"});
        let mut bindings = BTreeSet::new();
        for caller in [
            Caller::mcp(Policy::FULL),
            Caller::cli_interactive(Policy::FULL, Box::new(No)),
        ] {
            let preview = a.by(&caller, "local.reclaim_preview", params.clone());
            let preview = preview.unwrap_or_else(|e| panic!("{file}: {e} {:?}", e.details));
            bindings.insert(preview["binding"].as_str().unwrap().to_owned());
            let effects = preview["effects"].as_array().unwrap();
            let found: BTreeSet<_> = effects
                .iter()
                .map(|e| e["kind"].as_str().unwrap())
                .collect();
            assert_eq!(found, kinds.iter().copied().collect(), "{preview}");
            for e in effects {
                assert_eq!(e["path"], json!(a.home.join(file)), "{preview}");
                assert_eq!(e["detail"] == HIDDEN, file != run, "{preview}");
            }
        }
        assert_eq!(bindings.len(), 1);
        shown();
        let no = Caller::cli_interactive(Policy::FULL, Box::new(No));
        a.by(&no, "local.reclaim", params.clone()).unwrap_err();
        let asked = shown();
        assert!(asked.contains("assurance: Owner"), "{asked}");
        assert_eq!(asked.contains("run.sh"), file == run, "{asked}");
        assert_eq!(asked.contains(HIDDEN), file != run, "{asked}");
        a.ok("local.reclaim", params);
        assert_eq!(a.text(file), written);
    }
    a.clean(&["claude-code"]);
    a.private();
}

/// Whatever an operation returns or asks, to a person, a background round or an MCP client, it
/// never quotes an encrypted entry: `Device::by` and `record` check every result, error and
/// confirmation. Three states make the operations get past their first check: nothing written
/// yet; applied, with an automatic apply to undo and a hand edit; and changes to decide.
///
/// Nearly all of the time goes into the git processes each call starts, so every state is a
/// test of its own, and the last one is two: `local.*`, and the rest of the catalog.
mod no_operation_returns_the_text_of_an_encrypted_entry {
    use super::*;

    fn local(method: &str) -> bool {
        method.starts_with("local.")
    }

    fn version(a: &Device, path: &str, text: String) {
        push(
            &a.remote(),
            &[(path, seal(&a.remote(), text.as_bytes()))],
            true,
        );
        a.timed();
    }

    /// Every agent has its files, what arrived was applied by itself, and one more change was
    /// accepted.
    fn applied() -> Device {
        let a = origin(SHARED);
        // The note read on demand arrives after the first apply, so undoing it takes it away.
        let set = SHARED[0].1.unwrap();
        let (before, _) = set.split_once("\n[[on_demand]]").unwrap();
        a.edit(&[("sets/common.toml", Some(before))]);
        AGENTS.iter().for_each(|target| drop(a.apply(target)));
        a.edit(SHARED);
        a.timed();
        version(
            &a,
            "notes/claude-code.md.age",
            format!("{}Fold twice.\n", rules("claude-code", MARK)),
        );
        // Another reference is asked about, on the way in and on the way back.
        version(
            &a,
            "notes/claude-code.md.age",
            rules("claude-code", MARK).replace(REFERENCE, &format!("{REFERENCE}-two")),
        );
        for target in ["claude-code", "codex"] {
            let item = format!("{target}:always:claude-code");
            shown();
            a.ok("sync.decide", json!({"item":item,"decision":"accept"}));
            assert!(shown().contains(HIDDEN), "{item}");
        }
        a
    }

    /// One note of the managed block, and one file of the installed package. The entries that
    /// were not edited keep arriving.
    fn edit(a: &Device, i: usize) {
        let doc = format!("{}/SKILL.md", SKILLS[i]);
        for (path, from) in [(NATIVES[i], "Paper rules of codex"), (&doc, "Fold it")] {
            let text = a.text(path);
            assert!(text.contains(from), "{path}");
            let text = text.replace(from, &format!("Edited by the {MARK}."));
            fs::write(a.home.join(path), text).unwrap();
        }
    }

    /// [`applied`] and edited by hand, with changes that wait for a decision.
    fn waiting() -> Device {
        let a = applied();
        edit(&a, 1);
        version(
            &a,
            "notes/codex.md.age",
            format!("Codex by the {MARK}, see @{REFERENCE}.md.\n\n!`echo {MARK}`\n@~/{MARK}.md\n"),
        );
        edit(&a, 0);
        assert!(a
            .held("claude-code")
            .contains(&"claude-code:always:codex".to_owned()));
        a
    }

    #[test]
    fn before_anything_is_written() {
        let a = origin(SHARED);
        sweep(&a, |m| local(m) || m == "compose.preview").all(
            &[
                "compose.preview",
                "local.plan",
                "local.status",
                "local.takeover_preview",
            ],
            &["local.apply", "local.takeover"],
            &[
                "local.plan",
                "local.apply",
                "local.takeover_preview",
                "local.takeover",
            ],
        );
    }

    #[test]
    fn when_an_apply_is_taken_back() {
        let a = applied();
        let undo = ["sync.undo_apply"];
        sweep(&a, |m| undo.contains(&m)).all(&[], &undo, &undo);
        sweep(&a, |m| m == "local.rollback").all(&[], &["local.rollback"], &[]);
    }

    #[test]
    fn after_a_hand_edit() {
        let a = applied();
        edit(&a, 1);
        sweep(&a, local).all(
            &[
                "local.status",
                "local.receipts",
                "local.rollback_preview",
                "local.reclaim_preview",
            ],
            &["local.reclaim"],
            &[],
        );
    }

    #[test]
    fn on_this_machine_while_changes_wait() {
        let a = waiting();
        sweep(&a, local).all(
            &["local.reclaim_preview"],
            &["local.reclaim"],
            &["local.reclaim_preview", "local.reclaim"],
        );
        a.private();
    }

    #[test]
    fn anywhere_else_while_changes_wait() {
        let a = waiting();
        sweep(&a, |m| !local(m)).all(
            &[
                "sync.held",
                "library.list",
                "library.read",
                "library.preview",
                "layout.preview_switch",
            ],
            &["sync.decide", "library.write"],
            &["sync.decide"],
        );
        a.private();
    }
}

/// Three Codex landings read one link to a package that becomes encrypted: accepting it for one
/// makes the owner-only copy for all of them, and taking it back brings the link back for all.
#[test]
fn a_package_several_landings_link_becomes_a_private_copy_for_all_at_once() {
    let a = Device::new();
    for profile in ["work", "personal"] {
        let file = format!(".codex/{profile}.config.toml");
        a.write(&file, "model = \"fictional\"\n", 0o644);
    }
    a.publish();
    a.natives(PLAIN);
    a.enroll();
    import(&a, false);
    let layout = "[[targets]]\nid = \"codex\"\nagent = \"codex\"\nhome = \"~/.codex\"\nnative_profiles = { work = \"work\", personal = \"personal\" }\n";
    a.edit(&[
        ("sets/work.toml", Some("title = \"Work\"\n")),
        ("sets/personal.toml", Some("title = \"Personal\"\n")),
        ("layouts/default.toml", Some(layout)),
    ]);
    let codex = ["codex", "codex/personal", "codex/work"];
    for target in codex {
        a.apply(target);
    }
    a.timed();
    let edge = a.home.join(SKILLS[1]);
    assert!(edge.is_symlink());
    a.ok("library.encrypt", json!({"kind":"skill","id":"paper"}));
    let waits = || {
        a.timed();
        let held = a.ok("sync.held", json!({}))["held"].clone();
        let held = held.as_array().unwrap().iter();
        held.map(|h| (h["item"].clone(), h["with"].clone()))
            .collect::<Vec<_>>()
    };
    let item = |target: &str| json!(format!("{target}:skill:paper"));
    let accept = |target: &str| json!({"item": item(target), "decision": "accept"});
    let all = codex.map(|id| {
        let others = codex.iter().filter(|o| **o != id);
        (item(id), json!(others.map(|o| item(o)).collect::<Vec<_>>()))
    });
    assert_eq!(waits(), all);
    assert!(edge.is_symlink());

    let done = a.ok("sync.decide", accept("codex/work"));
    assert_eq!(done["with"], json!([item("codex"), item("codex/personal")]));
    let private = || {
        let file = |name: &str| format!("{}/{name}", SKILLS[1]);
        assert_eq!(a.mode(SKILLS[1]), 0o700);
        assert_eq!(a.mode(&file("SKILL.md")), 0o600);
        assert_eq!(a.mode(&file("scripts/run.sh")), 0o700);
        assert_eq!(a.text(&file("SKILL.md")), package(SKILL, PLAIN));
        for target in codex {
            assert_eq!(a.apply(target)["writes"], 0, "{target}");
        }
        a.clean(&codex);
    };
    private();
    assert_eq!(waits(), []);

    a.ok("sync.undo_apply", json!({"record": done["record"]}));
    assert_eq!(waits(), []);
    assert_eq!(
        a.text(&format!("{}/SKILL.md", SKILLS[1])),
        package(SKILL, PLAIN)
    );
    assert!(edge.is_symlink());
    // Following the library again for one of them says which ones still keep the link.
    a.ok("sync.unpin", json!({"item": item("codex")}));
    assert_eq!(waits(), [(item("codex"), json!([]))]);
    let e = a.blocked("sync.decide", accept("codex"));
    let others = e.details.unwrap()["others"].clone();
    let wants = json!({"install": "symlink", "same_content": true});
    let kept = ["codex/personal", "codex/work"]
        .map(|id| json!({"item": item(id), "target": id, "state": "kept", "wants": wants.clone()}));
    assert_eq!(others, json!(kept));
    assert!(edge.is_symlink());
    for target in &codex[1..] {
        a.ok("sync.unpin", json!({"item": item(target)}));
    }
    assert_eq!(waits(), all);
    a.ok("sync.decide", accept("codex"));
    private();
}

/// Somebody replaces an encrypted note by plain text. The list of the ciphertexts has to name
/// every one there is, so an edit on the web stops the whole round, with a good head as with one
/// nobody can read. Where the list was edited along with it, such a head does not make it a note
/// that merely waits.
#[test]
fn an_encrypted_note_does_not_come_back_as_plain_text_nobody_can_read() {
    let a = origin(SHARED);
    AGENTS.iter().for_each(|target| drop(a.apply(target)));
    a.timed();
    let (remote, had) = (a.remote(), a.head());
    let main = git(&remote, &["rev-parse", "main"], None);
    let sealed = "notes/claude-code.md.age";
    let list = git(&remote, &["show", &format!("main:{MANIFEST}")], None);
    let mut list: toml::Table = list.parse().unwrap();
    let files = list["files"].as_array_mut().unwrap();
    files.retain(|row| row["path"].as_str() != Some(sealed));
    let list = toml_edit::ser::to_string(&list).unwrap().into_bytes();
    let bad = "---\ntitle: a: b\n---\nPlain.\n";
    let (marked, old_mac) = (format!("\u{feff}{bad}"), bad.replace('\n', "\r"));
    for (text, listed) in [
        ("Plain.\n", false),
        (bad, false),
        (bad, true),
        (&marked, true),
        (&old_mac, true),
    ] {
        let plain = ("notes/claude-code.md", Some(text.as_bytes().to_vec()));
        let mut edits = vec![(sealed, None), plain];
        if listed {
            edits.push((MANIFEST, Some(list.clone())));
        }
        let tip = commit(&remote, &edits);
        let e = a.call("sync.run", json!({})).unwrap_err();
        assert_eq!(e.code, "scan_rejected", "{e:?}");
        if listed {
            let details = e.details.as_ref().unwrap();
            assert_eq!(details["reason"], "note_unsealed", "{e:?}");
            assert!(e.message.contains("整份加密"), "{e}");
        }
        assert_eq!((a.head(), a.held("codex")), (had.clone(), vec![]));
        landed(&a, 1);
        let back = ["update-ref", "refs/heads/main", &main, &tip];
        git(&remote, &back, None);
    }
    a.timed();
    a.private();
}
