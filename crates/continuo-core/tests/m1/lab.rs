//! The machines, the repository between them, and the record of what was compared.
use crate::record::{changed, walk, Tree};
use age::secrecy::SecretString;
use continuo_core::{
    v2::{
        contract::{
            owner::testing::approve, Caller, ConfirmationRequest, Decision, LegacyDirs,
            LocalConfirmer, LocalInput, Policy, Secret,
        },
        git::control::Git,
        service::{Service, ServiceEnv},
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tempfile::TempDir;

pub fn now() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.unwrap().as_secs()
}

/// Tells the test program to be `Machine::as_a_child`.
const CHILD: &str = "CONTINUO_M1_CHILD";

/// The third-party source of the skill `crane`; `Pair` answers for it from a local repository.
pub const SOURCE: &str = "https://crane.paper.invalid/skills.git";
/// In the connection of the first machine. Fictional, and it must never be seen again outside
/// ciphertext and the native file it belongs in.
pub const TOKEN: &str = "fictional-quokka-lantern-7";

/// A small library for `Pair::sharing`: a note, a skill with a script and a local connection,
/// read by Claude Code through links and by Hermes as copies.
pub const SHARED: [(&str, &str); 6] = [
    ("notes/rules.md", "Label every folder.\n"),
    (
        "skills/fold/SKILL.md",
        "---\nname: fold\ndescription: Fold a paper crane\n---\nFold once.\n",
    ),
    ("skills/fold/scripts/crease.sh", "#!/bin/sh\necho A\n"),
    (
        "mcp/press.toml",
        "transport = \"stdio\"\ncommand = \"press-a\"\nargs = []\n",
    ),
    (
        "sets/common.toml",
        "title = \"Common\"\nalways = [\"rules\"]\nskills = [\"fold\"]\nmcp = [\"press\"]\n",
    ),
    (
        "layouts/default.toml",
        r#"title = "Paper hall"

[[targets]]
id = "claude-code"
agent = "claude-code"
home = "~/.claude"

[[targets]]
id = "hermes"
agent = "hermes"
home = "~/.hermes"
"#,
    ),
];
/// Both landings of `SHARED`.
pub const TWO: [&str; 2] = ["claude-code", "hermes"];
/// The layout of `SHARED` with Codex between the two.
pub const WITH_CODEX: &str = r#"title = "Paper hall"

[[targets]]
id = "claude-code"
agent = "claude-code"
home = "~/.claude"

[[targets]]
id = "codex"
agent = "codex"
home = "~/.codex"

[[targets]]
id = "hermes"
agent = "hermes"
home = "~/.hermes"
"#;
pub const THREE: [&str; 3] = ["claude-code", "codex", "hermes"];

/// `SHARED` for all three agents.
pub fn for_three() -> [(&'static str, &'static str); 6] {
    let mut files = SHARED;
    files[5].1 = WITH_CODEX;
    files
}

pub fn chmod(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Git::default()
        .run(dir, args, None)
        .unwrap_or_else(|e| panic!("git {args:?}: {e} {:?}", e.details));
    String::from_utf8(out).unwrap().trim().to_owned()
}

/// The person at one machine: agrees to everything, writes down the recovery passphrase, and
/// remembers what was asked.
#[derive(Clone, Default)]
struct Person {
    asked: Arc<Mutex<Vec<ConfirmationRequest>>>,
    /// Everything anybody was told at this machine: answers, errors, confirmations.
    said: Arc<Mutex<String>>,
    paper: Arc<Mutex<Option<SecretString>>>,
    meanwhile: Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>,
    /// Somebody has the pages of the App open at the same time (`Look`).
    looking: Arc<AtomicBool>,
    /// Something was `busy` because of them, and is tried again.
    kept_out: Arc<AtomicBool>,
}
impl LocalConfirmer for Person {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        self.asked.lock().unwrap().push(request.clone());
        let text = request.text();
        let text = format!("{} {:?} {:?}\n", request.fields(), text.body, text.details);
        self.said.lock().unwrap().push_str(&text);
        if let Some(act) = self.meanwhile.lock().unwrap().take() {
            act();
        }
        approve(request)
    }
    fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
        Some(Arc::new(self.clone()))
    }
}
impl LocalInput for Person {
    fn retype(&self, shown: &SecretString) -> Result<SecretString> {
        *self.paper.lock().unwrap() = Some(shown.clone());
        Ok(shown.clone())
    }
    fn passphrase(&self) -> Result<SecretString> {
        Ok(self.paper.lock().unwrap().clone().expect("no passphrase"))
    }
    fn value(&self, _: &str) -> Result<Secret> {
        Ok(Secret::new(TOKEN.into()))
    }
}

pub struct Machine {
    pub home: PathBuf,
    source: PathBuf,
    person: Person,
}

impl Machine {
    /// A new HOME with the three agents installed and nothing of the person's in them.
    fn new(home: PathBuf, person: Person, source: &Path) -> Self {
        fs::create_dir_all(&home).unwrap();
        let machine = Self {
            home,
            source: source.into(),
            person,
        };
        // Versions are read from what an installation leaves behind: no program is started.
        machine.put(
            ".local/lib/node_modules/@anthropic-ai/claude-code/package.json",
            r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#,
        );
        machine.put(
            ".local/lib/node_modules/@openai/codex/package.json",
            r#"{"name":"@openai/codex","version":"0.177.4"}"#,
        );
        machine.put(".hermes/hermes-agent/VERSION", "0.22.5\n");
        // What is not Continuo's, and has to stay as it is.
        machine.put(".claude/settings.json", "{}\n");
        machine.put(".claude-personal/settings.json", "{}\n");
        machine.put(
            ".claude.json",
            "{\n  \"oauthAccount\": \"paper\",\n  \"projects\": {}\n}\n",
        );
        machine.put(".codex/config.toml", "model = \"paper\"\n");
        machine.put(".codex/work.config.toml", "model = \"card\"\n");
        machine.put(".codex/personal.config.toml", "model = \"tissue\"\n");
        machine.put(".hermes/config.yaml", "model: paper\n");
        machine.put(".hermes/profiles/mambo/config.yaml", "model: tissue\n");
        machine.put(".continuo/sentinel.txt", "0.7 data\n");
        machine
    }

    pub fn put(&self, path: &str, text: &str) {
        let path = self.home.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// The person at this machine.
    pub fn call(&self, method: &str, params: Value) -> Result<Value> {
        let person = || Caller::cli_interactive(Policy::FULL, Box::new(self.person.clone()));
        self.again_while_busy(|| self.by(person(), method, params.clone()))
    }

    /// `busy`: nothing was done because somebody read something at that moment. The scheduled
    /// round never waits in line, so the pages, which are read here without a pause as no
    /// window does it, leave one then. A round that could not note its push (`recorded`) leaves
    /// that to the next one.
    fn again_while_busy(&self, call: impl Fn() -> Result<Value>) -> Result<Value> {
        let mut done = call();
        for _ in 0..600 {
            let kept_out = match &done {
                Ok(done) => done["recorded"] == false,
                Err(e) => e.code == "busy",
            };
            if !kept_out || !self.person.looking.load(Ordering::SeqCst) {
                break;
            }
            self.person.kept_out.store(true, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(100));
            done = call();
        }
        done
    }

    pub fn ok(&self, method: &str, params: Value) -> Value {
        self.call(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
    }

    pub fn env(&self) -> ServiceEnv {
        ServiceEnv::new(self.home.clone(), LegacyDirs::new(&self.home, None))
            .unwrap()
            .with_mirror(SOURCE, self.source.to_str().unwrap())
    }

    pub fn by(&self, caller: Caller, method: &str, params: Value) -> Result<Value> {
        // Nothing is carried from one call to the next: each is a program that just started.
        let answer = Service::new(self.env()).call(&caller, method, params);
        let text = match &answer {
            Ok(value) => format!("{method} {value}\n"),
            Err(e) => format!("{method} {} {e} {e:?} {:?}\n", e.code, e.details),
        };
        self.person.said.lock().unwrap().push_str(&text);
        answer
    }

    pub fn said(&self) -> String {
        self.person.said.lock().unwrap().clone()
    }

    /// Edit an entry the way the Library page does. `path`: a script of the skill.
    pub fn write(&self, kind: &str, id: &str, path: Option<&str>, content: &str) {
        let read = self.ok("library.read", json!({"kind": kind, "id": id}));
        let mut params =
            json!({"kind": kind, "id": id, "content": content, "expected": read["version"]});
        if let Some(path) = path {
            params["path"] = json!(path);
            params["executable"] = json!(true);
        }
        self.ok("library.write", params);
    }

    /// Accept everything that waits, the way the Sync page does: a change of code that several
    /// connections run is one question, and one answer may settle several landings that read
    /// one place.
    pub fn accept(&self) {
        let waiting = || self.ok("sync.held", json!({}));
        let mut now = waiting();
        assert_ne!(now["held"], json!([]), "nothing waits");
        while now["held"] != json!([]) {
            let mut answer = match now["code_changes"].get(0) {
                Some(change) => json!({"items": change["items"]}),
                None => json!({"item": now["held"][0]["item"]}),
            };
            answer["decision"] = json!("accept");
            self.ok("sync.decide", answer.clone());
            let left = waiting();
            assert_ne!(
                left["held"], now["held"],
                "accepted and still waits: {answer}"
            );
            now = left;
        }
    }

    /// `target:slot:ID` of what waits for a decision.
    pub fn waiting(&self) -> Vec<String> {
        let held = self.ok("sync.held", json!({}))["held"].clone();
        let items = held.as_array().unwrap().iter();
        let mut items: Vec<_> = items
            .map(|h| h["item"].as_str().unwrap().to_owned())
            .collect();
        items.sort();
        items
    }

    /// Choose the layout and write it to these landings, as the restore wizard does.
    pub fn settle(&self, targets: &[&str]) {
        let switch = self.ok("layout.preview_switch", json!({"layout": "default"}));
        self.ok(
            "layout.select",
            json!({"layout": "default", "plan": switch["digest"]}),
        );
        for target in targets {
            self.ok("local.apply", json!({"target": target}));
        }
    }

    /// What the scheduled round answers.
    pub fn unattended(&self) -> Result<Value> {
        let round = || self.by(Caller::background(Policy::FULL), "sync.run", json!({}));
        self.again_while_busy(round)
    }

    /// The scheduled round, with nobody there to confirm anything.
    pub fn alone(&self) -> Value {
        let round = self
            .unattended()
            .unwrap_or_else(|e| panic!("sync.run: {e} {:?}", e.details));
        assert!(round["apply"]["error"].is_null(), "{}", round["apply"]);
        round
    }

    /// What the person was asked since the last time.
    pub fn asked(&self) -> Vec<ConfirmationRequest> {
        std::mem::take(&mut self.person.asked.lock().unwrap())
    }

    /// Something else happens on this machine while the person decides the next question.
    pub fn meanwhile(&self, act: impl FnOnce() + Send + 'static) {
        *self.person.meanwhile.lock().unwrap() = Some(Box::new(act));
    }

    /// Do `call` in a program of its own, and kill that as soon as `now` holds. `false`: it was
    /// done before.
    pub fn killed(&self, method: &str, params: &Value, now: impl Fn() -> bool) -> bool {
        let call =
            json!({"home": self.home, "source": self.source, "method": method, "params": params});
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "killed::a_program_of_its_own"])
            .env(CHILD, call.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        while child.try_wait().unwrap().is_none() {
            if now() {
                child.kill().unwrap();
                break;
            }
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
        child.wait().unwrap().code().is_none()
    }

    /// The other side of `killed`; nothing in a test run by itself.
    pub fn as_a_child() {
        let Ok(call) = std::env::var(CHILD) else {
            return;
        };
        let call: Value = serde_json::from_str(&call).unwrap();
        let path = |name: &str| PathBuf::from(call[name].as_str().unwrap());
        let machine = Self {
            home: path("home"),
            source: path("source"),
            person: Person::default(),
        };
        machine.ok(call["method"].as_str().unwrap(), call["params"].clone());
    }

    /// Another window at this machine, with a person of its own.
    pub fn again(&self) -> Self {
        Self {
            home: self.home.clone(),
            source: self.source.clone(),
            person: Person::default(),
        }
    }

    /// Open the pages of the App on this machine and read them again and again.
    pub fn looked_at(&self) -> Look {
        self.person.looking.store(true, Ordering::SeqCst);
        let looking = self.person.looking.clone();
        let kept_out = self.person.kept_out.clone();
        let window = self.again();
        let answers = Arc::new(AtomicUsize::new(0));
        let count = answers.clone();
        let refused = thread::spawn(move || {
            let mut refused = BTreeSet::new();
            let mut took: BTreeMap<&str, Vec<u128>> = BTreeMap::new();
            for pass in 0.. {
                if !looking.load(Ordering::SeqCst) {
                    break;
                }
                // Until there is a library and a layout the App shows the wizard, not its pages.
                if !window.env().paths().local_toml().exists() {
                    thread::sleep(Duration::from_millis(50));
                    continue;
                }
                for page in PAGES {
                    // The records are opened now and then: P20 in docs/acceptance-m1.md.
                    if page == "local.receipts" && pass % 5 != 0 {
                        continue;
                    }
                    let caller = Caller::cli_interactive(Policy::FULL, Box::new(Person::default()));
                    let start = Instant::now();
                    match Service::new(window.env()).call(&caller, page, json!({})) {
                        Ok(value) => {
                            let ms = start.elapsed().as_millis();
                            took.entry(page).or_default().push(ms);
                            assert!(!value.to_string().contains(TOKEN), "{page}");
                            count.fetch_add(1, Ordering::SeqCst);
                        }
                        Err(e) => {
                            assert!(!format!("{e:?}").contains(TOKEN), "{page}");
                            refused.insert(format!("{}: {page}: {e}", e.code));
                        }
                    }
                    let pause = match kept_out.swap(false, Ordering::SeqCst) {
                        true => 1000,
                        false => 50,
                    };
                    thread::sleep(Duration::from_millis(pause));
                }
            }
            // How long each page kept the others waiting: `-- --nocapture` shows it.
            for (page, ms) in took {
                let (count, most) = (ms.len(), ms.iter().max().unwrap());
                let mean = ms.iter().sum::<u128>() / count as u128;
                eprintln!("{page}: read {count} times, {mean} ms on average, {most} ms at most");
            }
            refused
        });
        Look {
            looking: self.person.looking.clone(),
            answers,
            refused: Some(refused),
        }
    }

    pub fn chmod(&self, path: &str, mode: u32) {
        chmod(&self.home.join(path), mode);
    }

    /// Everything the agents could read, and the 0.7 data nobody may touch.
    pub fn agents(&self) -> Tree {
        let mut tree = Tree::new();
        for place in [
            ".claude",
            ".claude.json",
            ".claude-personal",
            ".codex",
            ".agents",
            ".hermes",
            ".continuo",
        ] {
            walk(&self.home, &self.home.join(place), &mut tree);
        }
        tree
    }
}

/// What the pages of the App read when they open.
const PAGES: [&str; 9] = [
    "local.status",
    "sync.status",
    "sync.held",
    "library.list",
    "adapter.list",
    "layout.list",
    "secret.list",
    "local.receipts",
    "local.scan",
];

/// Somebody has these pages open until this is dropped.
pub struct Look {
    looking: Arc<AtomicBool>,
    answers: Arc<AtomicUsize>,
    refused: Option<JoinHandle<BTreeSet<String>>>,
}
impl Look {
    /// How often a page was read, and with which codes it could not be.
    pub fn end(mut self) -> (usize, BTreeSet<String>) {
        self.looking.store(false, Ordering::SeqCst);
        let refused = self.refused.take().unwrap().join().unwrap();
        (self.answers.load(Ordering::SeqCst), refused)
    }
}
impl Drop for Look {
    fn drop(&mut self) {
        self.looking.store(false, Ordering::SeqCst);
        if let Some(refused) = self.refused.take() {
            let _ = refused.join();
        }
    }
}

/// Two machines of one person and the bare repository between them.
pub struct Pair {
    pub remote: PathBuf,
    pub a: Machine,
    pub b: Machine,
    // Last, so everything in it is closed before it is removed.
    _tmp: TempDir,
}

impl Pair {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (remote, source) = (root.join("origin.git"), root.join("crane.git"));
        for bare in [&remote, &source] {
            fs::create_dir(bare).unwrap();
            git(
                bare,
                &["init", "--bare", "--template=", "--initial-branch=main"],
            );
        }
        let person = Person::default();
        let machine = |name: &str| {
            Machine::new(
                root.join(name),
                Person {
                    paper: person.paper.clone(),
                    ..Default::default()
                },
                &source,
            )
        };
        Self {
            a: machine("a"),
            b: machine("b"),
            remote,
            _tmp: tmp,
        }
    }

    /// Both machines read a library made of `files` and are in step.
    pub fn sharing(files: &[(&str, &str)], targets: &[&str]) -> Self {
        Self::new().share(files, targets)
    }

    pub fn share(self, files: &[(&str, &str)], targets: &[&str]) -> Self {
        let pair = self;
        let (a, b) = (&pair.a, &pair.b);
        a.ok(
            "repo.init",
            json!({"device": "desk", "repo": "~/library", "remote": pair.remote}),
        );
        a.ok("sync.run", json!({}));
        pair.by_hand(files);
        a.ok("sync.run", json!({}));
        a.settle(targets);
        b.ok(
            "repo.join",
            json!({"device": "travel", "repo": "~/library", "remote": pair.remote}),
        );
        b.ok("sync.run", json!({}));
        b.settle(targets);
        assert_eq!(changed(&a.agents(), &b.agents()), [""; 0]);
        for m in [a, b] {
            m.asked();
        }
        pair
    }

    /// Publish these files from neither machine; a script is what starts with `#!`.
    pub fn by_hand(&self, files: &[(&str, &str)]) {
        let dir = self.remote.with_file_name("by-hand");
        fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "--template=", "--initial-branch=main"]);
        let remote = self.remote.to_str().unwrap();
        git(&dir, &["fetch", remote, "refs/heads/main"]);
        git(&dir, &["reset", "--hard", "FETCH_HEAD"]);
        for (path, text) in files {
            let file = dir.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, text).unwrap();
            if text.starts_with("#!") {
                chmod(&file, 0o755);
            }
            git(&dir, &["add", "--", path]);
        }
        git(&dir, &["commit", "-m", "edit: by hand"]);
        git(&dir, &["push", remote, "HEAD:refs/heads/main"]);
    }

    pub fn source(&self) -> PathBuf {
        self.remote.with_file_name("crane.git")
    }

    /// One more machine of the same person, which read the library and chose nothing yet.
    pub fn another(&self, name: &str) -> Machine {
        let person = Person {
            paper: self.a.person.paper.clone(),
            ..Default::default()
        };
        let m = Machine::new(self.remote.with_file_name(name), person, &self.source());
        m.ok(
            "repo.join",
            json!({"device": name, "repo": "~/library", "remote": self.remote}),
        );
        m
    }

    /// The tip everybody else sees.
    pub fn published(&self) -> String {
        git(&self.remote, &["rev-parse", "refs/heads/main"])
    }
}
