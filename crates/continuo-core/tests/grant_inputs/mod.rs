//! What a confirmed operation takes from this machine's own files is read again under the lock:
//! `programs.toml` and the agents' versions for a released secret, `local.toml` for everything
//! else that writes connections. A file that changes while the person looks at the request never
//! lets the old plan through (docs/m1-interfaces.md §12.27).
use super::*;

const TOKEN: &str = "paper-token";
const NATIVE: &str = ".claude.json";
const HTTP: &str = "transport='http'\nurl='https://paper.example.invalid/mcp'\n[headers]\nAuthorization='Bearer ${secret:paper-token}'\n";
const STDIO: &str = "transport='stdio'\ncommand='fold-mcp'\nargs=['--even']\n[env]\nPAPER_TOKEN='${secret:paper-token}'\n";

/// The person approves, and meanwhile something on this machine changes.
struct Meanwhile<F>(F);
impl<F: Fn() + Send + Sync> LocalConfirmer for Meanwhile<F> {
    fn confirm(&self, r: &ConfirmationRequest) -> Decision {
        assert!(!format!("{r:?}").contains(PRIVATE));
        (self.0)();
        continuo_core::v2::contract::owner::testing::approve(r)
    }
}

impl Device {
    /// `sets/common.toml` uses the connection `paper`, whose secret is published. It waits for
    /// a decision.
    fn with_connection(mcp: &str) -> Self {
        let a = Device::imported();
        setup_device(&a);
        a.call("secret.set", json!({ "id": TOKEN })).unwrap();
        a.call("secret.publish", json!({})).unwrap();
        a.reviewed("mcp/paper.toml", mcp);
        a.reviewed(
            "sets/common.toml",
            "always=['claude-code-instructions']\nmcp=['paper']\n",
        );
        a.put(NATIVE, r#"{"unmanaged":true}"#, 0o600);
        a.timed().unwrap();
        a
    }

    fn accept(&self) {
        self.call(
            "sync.decide",
            json!({"item":"claude-code:mcp:paper","decision":"accept"}),
        )
        .unwrap();
    }

    fn put(&self, path: &str, text: &str, mode: u32) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = self.home.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        path
    }

    fn programs(&self) -> PathBuf {
        self.svc.env().paths().config_dir().join("programs.toml")
    }

    /// Confirm `method` while `change` happens: refused, and no file of an agent moved.
    fn refused(
        &self,
        method: &str,
        params: Value,
        natives: &[&str],
        change: impl Fn() + Send + Sync + 'static,
    ) -> continuo_core::Error {
        let read = || -> Vec<_> {
            let read = |p: &&str| fs::read(self.home.join(p)).ok();
            natives.iter().map(read).collect()
        };
        let before = read();
        let caller = Caller::app(Policy::FULL, Box::new(Meanwhile(change)));
        let e = self.svc.call(&caller, method, params).unwrap_err();
        assert!(read() == before, "{method} wrote: {e}");
        let shown = format!("{e:?}");
        assert!(!shown.contains(PRIVATE), "{shown}");
        e
    }

    fn grant(&self) -> Value {
        json!({"target":"claude-code","id":TOKEN})
    }

    fn native(&self) -> String {
        fs::read_to_string(self.home.join(NATIVE)).unwrap()
    }

    fn use_of_token(&self) -> Value {
        self.call("secret.list", json!({})).unwrap()["uses"][0]["status"].clone()
    }
}

/// The reported case: a variable is mapped while the request is on screen. The old plan would
/// write the secret itself.
#[test]
fn a_variable_mapped_while_confirming_never_lets_the_secret_itself_through() {
    let a = Device::with_connection(HTTP);
    a.accept();
    let programs = a.programs();
    let write = |name: Option<&'static str>| {
        let programs = programs.clone();
        move || match name {
            Some(name) => fs::write(
                &programs,
                format!("[variables.claude-code]\n{TOKEN}='{name}'\n"),
            )
            .unwrap(),
            None => fs::remove_file(&programs).unwrap(),
        }
    };
    // Mapped, mapped to another name, and no longer mapped.
    for name in [Some("FIRST_TOKEN"), Some("SECOND_TOKEN"), None] {
        let e = a.refused("secret.grant", a.grant(), &[NATIVE], write(name));
        assert_eq!(e.code, "confirmation_stale", "{e}");
        assert!(!format!("{e:?}").contains("_TOKEN"), "{e:?}");
        assert_eq!(a.use_of_token(), "pending");
    }
    // A file that cannot be read stops too, and says which.
    let broken = programs.clone();
    let e = a.refused("secret.grant", a.grant(), &[NATIVE], move || {
        fs::write(&broken, "[elsewhere]\nx = 1\n").unwrap()
    });
    assert_eq!(e.code, "invalid_format_v1", "{e}");

    // Confirmed again for what the file says now: only the name is written.
    write(Some("FIRST_TOKEN"))();
    a.call("secret.grant", a.grant()).unwrap();
    let native = a.native();
    assert!(native.contains("${FIRST_TOKEN}"), "{native}");
    assert!(!native.contains(PRIVATE));
    assert_eq!(a.use_of_token(), "granted");
    // A release is not lost because the file cannot be read for a moment.
    let mapped = fs::read(&programs).unwrap();
    fs::write(&programs, "[elsewhere]\nx = 1\n").unwrap();
    assert_eq!(a.timed().unwrap_err().code, "invalid_format_v1");
    fs::write(&programs, mapped).unwrap();
    a.timed().unwrap();
    assert_eq!(a.use_of_token(), "granted");
    assert_eq!(a.native(), native);
}

/// The same for the program a command name stands for: the secret would go to the old one.
#[test]
fn a_program_mapped_elsewhere_while_confirming_gets_no_secret() {
    let a = Device::with_connection(STDIO);
    let first = a.put("bin/first", "#!/bin/sh\n", 0o700);
    let second = a.put("bin/second", "#!/bin/sh\n# other\n", 0o700);
    let programs = a.programs();
    let map = |program: &Path| {
        let (programs, program) = (programs.clone(), program.to_owned());
        move || {
            let line = format!("fold-mcp = {:?}\n", program.to_str().unwrap());
            fs::write(&programs, format!("[programs.claude-code]\n{line}")).unwrap();
        }
    };
    map(&first)();
    a.accept();
    let e = a.refused("secret.grant", a.grant(), &[NATIVE], map(&second));
    assert_eq!(e.code, "confirmation_stale", "{e}");
    // The file stays the same, the program does not.
    let program = second.clone();
    let e = a.refused("secret.grant", a.grant(), &[NATIVE], move || {
        fs::write(&program, "#!/bin/sh\n# changed\n").unwrap()
    });
    assert_eq!(e.code, "confirmation_stale", "{e}");
    a.call("secret.grant", a.grant()).unwrap();
    let native = a.native();
    assert!(native.contains(second.to_str().unwrap()), "{native}");
    assert!(native.contains(PRIVATE) && !native.contains(first.to_str().unwrap()));
}

/// Where a secret is written depends on the version of the agent.
#[test]
fn an_agent_that_changes_its_version_while_confirming_gets_no_secret() {
    let a = Device::with_connection(STDIO);
    a.accept();
    let package = ".local/lib/node_modules/@openai/codex/package.json";
    let version = |v: &str| format!("{{\"name\":\"@openai/codex\",\"version\":\"{v}\"}}");
    let installed = a.put(package, &version("0.177.4"), 0o644);
    a.put(".codex/config.toml", "model = \"fictional\"\n", 0o600);
    let program = a.put("bin/fold", "#!/bin/sh\n", 0o700);
    fs::write(
        a.programs(),
        format!("[programs.claude-code]\nfold-mcp = {program:?}\n[programs.codex]\nfold-mcp = {program:?}\n"),
    )
    .unwrap();
    let layout = fs::read_to_string(a.root().join("layouts/default.toml")).unwrap();
    let codex = "\n[[targets]]\nid = \"codex\"\nagent = \"codex\"\nhome = \"~/.codex\"\n";
    a.reviewed("layouts/default.toml", &format!("{layout}{codex}"));
    a.timed().unwrap();
    a.call("local.apply", json!({"target":"codex"})).unwrap();
    let grant = json!({"target":"codex","id":TOKEN});
    let config = ".codex/config.toml";
    let (path, newer) = (installed.clone(), version("0.178.0"));
    let e = a.refused("secret.grant", grant.clone(), &[config], move || {
        fs::write(&path, &newer).unwrap()
    });
    assert!(
        ["blocked", "confirmation_stale"].contains(&e.code.as_str()),
        "{e}"
    );
    fs::write(&installed, version("0.177.4")).unwrap();
    a.call("secret.grant", grant).unwrap();
    let text = fs::read_to_string(a.home.join(config)).unwrap();
    assert!(text.contains(PRIVATE), "{e}");
}

/// The other operations that write connections compute them from `local.toml` in each pass: its
/// variables and the layout it follows.
#[test]
fn a_changed_local_file_stops_every_confirmed_write_of_a_connection() {
    let a = Device::with_connection(HTTP);
    a.accept();
    let layout = fs::read_to_string(a.root().join("layouts/default.toml")).unwrap();
    let vars = |desk: &str| format!("[vars]\ndesk='{desk}'\n");
    let spare = "\n[[targets]]\nid='spare'\nagent='claude-code'\nhome='~/.claude-two'\n";
    let (title, targets) = layout.split_once("[[targets]]").unwrap();
    for (id, desk) in [("default", "paper"), ("other", "folded")] {
        let text = format!("{title}{}\n[[targets]]{targets}{spare}", vars(desk));
        a.reviewed(&format!("layouts/{id}.toml"), &text);
    }
    a.reviewed(
        "mcp/paper.toml",
        "transport='http'\nurl='https://paper.example.invalid/mcp'\n[headers]\nX-Desk='${var:desk}'\n",
    );
    fs::create_dir_all(a.home.join(".claude-two")).unwrap();
    a.timed().unwrap();
    let file = a.svc.env().paths().local_toml();
    let original = fs::read_to_string(&file).unwrap();
    let edited = |edit: fn(&mut toml_edit::DocumentMut)| {
        let mut doc: toml_edit::DocumentMut = original.parse().unwrap();
        edit(&mut doc);
        let (file, text) = (file.clone(), doc.to_string());
        move || fs::write(&file, &text).unwrap()
    };
    let decide = json!({"item":"claude-code:mcp:paper","decision":"accept"});
    let try_all = |method: &str, params: &Value| {
        type Edit = fn(&mut toml_edit::DocumentMut);
        let edits: [Edit; 2] = [
            |doc| doc["vars"]["desk"] = toml_edit::value("elsewhere"),
            |doc| doc["layout"] = toml_edit::value("other"),
        ];
        for edit in edits {
            let natives = [NATIVE, ".claude-two/.claude.json", ".claude-two/CLAUDE.md"];
            let e = a.refused(method, params.clone(), &natives, edited(edit));
            assert!(
                ["confirmation_stale", "plan_changed", "blocked", "not_found"]
                    .contains(&e.code.as_str()),
                "{method}: {e}"
            );
            fs::write(&file, &original).unwrap();
        }
    };
    try_all("sync.decide", &decide);
    try_all("local.apply", &json!({"target":"spare"}));
    a.call("sync.decide", decide).unwrap();
    let native: Value = serde_json::from_str(&a.native()).unwrap();
    let headers = &native["mcpServers"]["paper"]["headers"];
    assert_eq!(headers, &json!({"X-Desk":"paper"}));
}
