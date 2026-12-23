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
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tempfile::TempDir;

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
}
impl LocalConfirmer for Person {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        self.asked.lock().unwrap().push(request.clone());
        let text = request.text();
        let text = format!("{} {:?} {:?}\n", request.fields(), text.body, text.details);
        self.said.lock().unwrap().push_str(&text);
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
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(self.person.clone()));
        self.by(caller, method, params)
    }

    pub fn ok(&self, method: &str, params: Value) -> Value {
        self.call(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
    }

    pub fn by(&self, caller: Caller, method: &str, params: Value) -> Result<Value> {
        // Nothing is carried from one call to the next: each is a program that just started.
        let env = ServiceEnv::new(self.home.clone(), LegacyDirs::new(&self.home, None))
            .unwrap()
            .with_mirror(SOURCE, self.source.to_str().unwrap());
        let answer = Service::new(env).call(&caller, method, params);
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

    /// Accept everything that waits. One answer may settle several landings that read one place.
    pub fn accept(&self) {
        let waiting = || self.ok("sync.held", json!({}))["held"].clone();
        let mut held = waiting();
        assert_ne!(held, json!([]), "nothing waits");
        while held != json!([]) {
            let item = held[0]["item"].clone();
            self.ok("sync.decide", json!({"item": item, "decision": "accept"}));
            let left = waiting();
            assert_ne!(left, held, "{item} was accepted and still waits");
            held = left;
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

    /// The scheduled round, with nobody there to confirm anything.
    pub fn alone(&self) -> Value {
        let round = self
            .by(Caller::background(Policy::FULL), "sync.run", json!({}))
            .unwrap_or_else(|e| panic!("scheduled sync.run: {e} {:?}", e.details));
        assert!(round["apply"]["error"].is_null(), "{}", round["apply"]);
        round
    }

    /// What the person was asked since the last time.
    pub fn asked(&self) -> Vec<ConfirmationRequest> {
        std::mem::take(&mut self.person.asked.lock().unwrap())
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
                    asked: Default::default(),
                    said: Default::default(),
                    ..person.clone()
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
    fn by_hand(&self, files: &[(&str, &str)]) {
        let dir = self.remote.with_file_name("by-hand");
        fs::create_dir(&dir).unwrap();
        git(&dir, &["init", "--template=", "--initial-branch=main"]);
        let remote = self.remote.to_str().unwrap();
        git(&dir, &["fetch", remote, "refs/heads/main"]);
        git(&dir, &["reset", "--hard", "FETCH_HEAD"]);
        for (path, text) in files {
            let file = dir.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, text).unwrap();
            if text.starts_with("#!") {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
            }
            git(&dir, &["add", "--", path]);
        }
        git(&dir, &["commit", "-m", "edit: by hand"]);
        git(&dir, &["push", remote, "HEAD:refs/heads/main"]);
    }

    pub fn source(&self) -> PathBuf {
        self.remote.with_file_name("crane.git")
    }

    /// The tip everybody else sees.
    pub fn published(&self) -> String {
        git(&self.remote, &["rev-parse", "refs/heads/main"])
    }
}
