//! The machines, the repository between them, and the record of what was compared.
use crate::record::{walk, Tree};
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
    service: Service,
    person: Person,
}

impl Machine {
    /// A new HOME with the three agents installed and nothing of the person's in them.
    fn new(home: PathBuf, person: Person, source: &Path) -> Self {
        fs::create_dir_all(&home).unwrap();
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None))
            .unwrap()
            .with_mirror(SOURCE, source.to_str().unwrap());
        let service = Service::new(env);
        let machine = Self {
            home,
            service,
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
        let answer = self.service.call(&caller, method, params);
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

    pub fn source(&self) -> PathBuf {
        self.remote.with_file_name("crane.git")
    }

    /// The tip everybody else sees.
    pub fn published(&self) -> String {
        git(&self.remote, &["rev-parse", "refs/heads/main"])
    }
}
