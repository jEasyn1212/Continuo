//! Real C2 publication, reviewed Git tree, B2 expansion, B3 host and A3 writes.
//! All identities, remote repositories and native configurations are temporary.
#![cfg(unix)]
#[path = "c3/sets.rs"]
mod sets;
use age::secrecy::SecretString;
use continuo_core::{
    v2::{
        adapter::host::{AdapterHost, Answer, Probes},
        contract::{
            sha256_hex, Caller, ConfirmationRequest, Decision, LegacyDirs, LocalConfirmer, Policy,
            RepoBlob, RepoChangeset, RepoFileChange, TxLock,
        },
        git::{control::Git, publish::Staging},
        library::Library,
        secrets::{
            envelope::{LocalInput, Secret},
            grants::{self, Host, Publication, PublicationState, Status},
            publish,
        },
        service::{envelope, Service, ServiceEnv},
        writer::Writer,
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    rc::Rc,
};
use tempfile::TempDir;

const ROTATED: &str = "fictional-replacement-of-paper";
const TOKEN: &str = "fictional-value&part=x+y/z";
const MCP: &str = "mcp/archive.toml";
const LAYOUT: &str = "layouts/work.toml";
const MANIFEST: &str = r#"
id = "lab"
name = "Fictional"
api = 1
[detect]
home = "~/desk"
[instructions]
file = "INSTRUCTIONS.md"
transform = "marked_block"
scope = "user"
include_persona = true
import_id = "lab-instructions"
[skills]
writes = ["skills"]
scope = "user"
[mcp]
file = "{home}/native.json"
transform = "json_pointer_merge"
table = "mcpServers"
scope = "user"
type_field = "type"
secret_style = "dollar_brace"
[mcp.stdio]
command = "command"
args = "args"
env = "env"
cwd = "cwd"
[mcp.http]
url = "url"
headers = "headers"
"#;
fn layout(home: &str) -> String {
    format!("[[targets]]\nid='desk'\nagent='lab'\nhome='~/{home}'\n")
}
fn http(host: &str) -> String {
    format!("transport='http'\nurl='https://{host}.invalid/mcp?lang=zh'\n[headers]\nAuthorization='Bearer ${{secret:paper}}'\n")
}
fn stdio(command: &str, arg: &str, field: &str) -> String {
    format!("transport='stdio'\ncommand='{command}'\nargs=['{arg}']\n[env]\n{field}='${{secret:paper}}'\n")
}
fn query(name: &str) -> String {
    format!("transport='http'\nurl='https://paper.invalid/mcp?lang=zh&{name}=${{secret:paper}}'\n")
}
fn clean(s: &str) {
    assert!(
        !s.contains(ROTATED)
            && !s.contains(TOKEN)
            && !s.contains("fictional-value")
            && !s.contains("AGE-SECRET-KEY-")
    );
}
struct Yes;
impl LocalConfirmer for Yes {
    fn confirm(&self, r: &ConfirmationRequest) -> Decision {
        clean(&format!("{r:?}"));
        continuo_core::v2::contract::owner::testing::approve(r)
    }
}
struct Input(&'static str);
impl LocalInput for Input {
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
fn interactive() -> Caller {
    Caller::app(Policy::FULL, Box::new(Yes))
}
fn private(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}
struct Rig {
    _dir: TempDir,
    service: Service,
    s: Staging,
    root: PathBuf,
    remote: PathBuf,
    host: Host,
}
impl Rig {
    fn env(&self) -> &ServiceEnv {
        self.service.env()
    }
    fn lock(&self) -> TxLock {
        self.env().lock().unwrap()
    }
    fn head(&self) -> String {
        self.s.head().unwrap().unwrap()
    }
    fn file(&self) -> PathBuf {
        self.env().home().join("desk/native.json")
    }
    fn ledger(&self) -> PathBuf {
        self.env().paths().config_dir().join("grants.json")
    }
    fn native(&self) -> Value {
        serde_json::from_slice(&fs::read(self.file()).unwrap()).unwrap()
    }
    fn init(mcp: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap().join("home");
        let root = home.join("library");
        let remote = home.join("origin.git");
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let lock = env.lock().unwrap();
        let s = Staging::new(env.paths(), Git::default()).with_guard(env.guard().clone());
        s.init(&lock).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let initial = s
            .commit(&lock, &Library::init_changeset(&id, "common").unwrap())
            .unwrap();
        fs::create_dir(&remote).unwrap();
        Git::default()
            .run(
                &remote,
                &["init", "--bare", "--template=", "--initial-branch=main"],
                None,
            )
            .unwrap();
        s.set_remote(&lock, remote.to_str().unwrap()).unwrap();
        s.push(&lock).unwrap();
        s.checkout(&lock, &root, &initial).unwrap();
        private(
            &env.paths().repo_state(),
            &format!("repo={root:?}\nrepo_id='{id}'\ndevice='test'\n"),
        );
        private(&env.paths().local_toml(),"repo='~/library'\ndevice='test'\nlayout='work'\nkey='~/.config/continuo/keys/device.key'\n");
        fs::create_dir(home.join("desk")).unwrap();
        fs::create_dir(home.join("other")).unwrap();
        drop(lock);
        let mut adapters = AdapterHost::new(home);
        adapters
            .register_trusted(
                MANIFEST,
                &format!("sha256:{}", sha256_hex(MANIFEST.as_bytes())),
            )
            .unwrap();
        let mut host = Host::new(adapters);
        for name in ["paper", "different", "sh"] {
            let path = env.home().join(format!("fake-{name}"));
            fs::write(&path, b"fixture program").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            host.programs.insert(("desk".into(), name.into()), path);
        }
        let rig = Self {
            _dir: dir,
            service: Service::new(env),
            s,
            root,
            remote,
            host,
        };
        rig.c2("recovery.create", json!({}));
        rig.c2("secret.set", json!({"id":"paper"}));
        rig.c2("secret.publish", json!({}));
        rig.change(&[
            (LAYOUT, &layout("desk")),
            ("sets/common.toml", "mcp=['archive']\n"),
            (MCP, mcp),
        ]);
        rig
    }
    fn c2(&self, method: &str, params: Value) {
        self.c2_with(method, params, TOKEN);
    }
    fn c2_with(&self, method: &str, params: Value, value: &'static str) {
        let res = publish::with_local_input(Rc::new(Input(value)), || {
            self.service.call_with(
                &interactive(),
                method,
                params,
                publish::handler(method).unwrap(),
            )
        })
        .unwrap();
        clean(&res.to_string());
    }
    fn commit(&self, edits: &[(&str, &str)]) -> String {
        let parent = self.head();
        let changes = edits
            .iter()
            .map(|(path, data)| RepoFileChange {
                path: path.to_string(),
                before: self.s.show(&parent, path).unwrap().map(|content| {
                    RepoBlob {
                        content,
                        executable: false,
                    }
                    .entry()
                }),
                after: Some(RepoBlob::text(*data)),
            })
            .collect();
        self.s
            .commit(
                &self.lock(),
                &RepoChangeset {
                    message: "edit: reviewed connection".into(),
                    parent: Some(parent),
                    changes,
                },
            )
            .unwrap()
    }
    fn change(&self, edits: &[(&str, &str)]) {
        let head = self.commit(edits);
        self.s.push(&self.lock()).unwrap();
        self.s.checkout(&self.lock(), &self.root, &head).unwrap();
        self.approve_connection();
    }
    // Model C4 approval for this fixture's synthetic adapter. The service test
    // uses the built-in adapter and sync.decide.
    fn approve_connection(&self) {
        use continuo_core::v2::{
            compose,
            contract::{Changeset, Instance},
            effective::{Landing, Ledger},
            layout::single,
        };
        let paths = self.env().paths();
        let writer = Writer::new(paths);
        let mut loaded = Ledger::load(paths, &writer).unwrap();
        let lib = Library::open(&self.root).unwrap();
        let entries = self.s.approved_entries(&self.head()).unwrap();
        let view = lib.reviewed(&entries).unwrap();
        let selection = single::Selection {
            layout: Some("work".into()),
            ..Default::default()
        };
        let expansion =
            single::expand(&view, self.env().home(), &selection, &Default::default()).unwrap();
        let target = compose::resolve(
            &view,
            expansion.get("desk").unwrap().ready().unwrap().clone(),
            None,
            &expansion.vars,
        )
        .unwrap()
        .target;
        let instance = Instance {
            agent: target.agent.clone(),
            home: target.home.clone(),
            native_profile: None,
            version: None,
            read_only: false,
            skills_home: None,
            skills_with: Vec::new(),
        };
        // The person applied it: a secret is released to a landing Continuo writes (§12.38).
        let started = loaded.ledger.started.get_or_insert_default();
        started.insert(target.id.clone(), instance.clone());
        loaded.ledger.landings.insert(
            target.id.clone(),
            Landing {
                target,
                instance,
                commits: Default::default(),
                bound: Default::default(),
            },
        );
        // Outside the service, whose lock lets nothing but an apply open a landing.
        let lock = TxLock::acquire(self.env().guard(), paths).unwrap();
        writer
            .apply(
                &lock,
                &Changeset {
                    changes: vec![loaded.ledger.change(&lock, &loaded.node).unwrap()],
                    ..Default::default()
                },
            )
            .unwrap();
    }
    fn status(&self) -> Status {
        grants::with_host(Rc::new(self.host.clone()), || {
            grants::inspect(self.env(), &self.lock(), "desk", "archive", "paper")
        })
        .unwrap()
    }
    fn call(&self, caller: &Caller, params: Value) -> Result<Value> {
        let result = grants::with_host(Rc::new(self.host.clone()), || {
            self.service
                .call_with(caller, "secret.grant", params, grants::handler())
        });
        clean(&format!("{result:?}"));
        result
    }
    fn grant(&self) -> Value {
        let value = self
            .call(&interactive(), json!({"id":"paper","target":"desk"}))
            .unwrap();
        assert_eq!(value["status"], "已放行");
        value
    }
}
#[test]
fn mcp_address_change_keeps_the_token_out_of_the_new_destination_until_local_confirmation() {
    let a = Rig::init(&http("original"));
    let params = json!({"id":"paper","target":"desk"});
    clean(&params.to_string());
    assert_eq!(a.status(), Status::Pending);
    assert!(!a.file().exists());
    a.grant();
    assert_eq!(a.status(), Status::Granted);
    assert_eq!(fs::metadata(a.file()).unwrap().mode() & 0o777, 0o600);
    let first = fs::read(a.file()).unwrap();
    assert_eq!(
        a.native()["mcpServers"]["archive"]["headers"]["Authorization"],
        format!("Bearer {TOKEN}")
    );
    let ledger = fs::read_to_string(a.ledger()).unwrap();
    clean(&ledger);
    for text in ["desk", "paper", "original", "Authorization", "native.json"] {
        assert!(!ledger.contains(text));
    }
    a.change(&[(MCP, &http("replacement"))]);
    assert_eq!(a.status(), Status::Pending);
    for caller in [
        Caller::web(Policy::FULL),
        Caller::mcp(Policy::FULL),
        Caller::background(Policy::FULL),
        Caller::cli_batch(Policy::FULL),
    ] {
        let response = envelope(a.call(&caller, params.clone()));
        clean(&response.to_string());
        assert!(response.to_string().contains("needs_local_confirmation"));
    }
    assert!(a
        .call(
            &interactive(),
            json!({"id":"paper","target":"desk","approved":true})
        )
        .is_err());
    assert_eq!(fs::read(a.file()).unwrap(), first);
    assert!(!String::from_utf8(first).unwrap().contains("replacement"));
    a.grant();
    assert_eq!(
        a.native()["mcpServers"]["archive"]["url"],
        "https://replacement.invalid/mcp?lang=zh"
    );
    assert_eq!(a.status(), Status::Granted);
    assert_eq!(a.grant()["receipt"], Value::Null);
    for path in a.s.files(&a.head()).unwrap().keys() {
        let blob = a.s.show(&a.head(), path).unwrap().unwrap();
        let text = String::from_utf8_lossy(&blob);
        clean(&text);
        assert!(!text.contains(a.env().home().to_str().unwrap()));
    }
}

#[test]
fn every_stdio_component_and_physical_landing_require_reapproval() {
    let a = Rig::init(&stdio("paper", "one", "PAPER_TOKEN"));
    a.grant();
    for edited in [
        stdio("different", "one", "PAPER_TOKEN"),
        stdio("different", "two", "PAPER_TOKEN"),
        stdio("different", "two", "OTHER_TOKEN"),
    ] {
        let before = fs::read(a.file()).unwrap();
        a.change(&[(MCP, &edited)]);
        assert_eq!(a.status(), Status::Pending);
        assert_eq!(fs::read(a.file()).unwrap(), before);
        a.grant();
        let native = a.native();
        let server = &native["mcpServers"]["archive"];
        clean(&server["args"].to_string());
        clean(&server["command"].to_string());
        assert_eq!(a.status(), Status::Granted);
    }
    let old = fs::read(a.file()).unwrap();
    a.change(&[(LAYOUT, &layout("other"))]);
    assert_eq!(a.status(), Status::Pending);
    assert!(!a.env().home().join("other/native.json").exists());
    assert_eq!(fs::read(a.file()).unwrap(), old);
    a.change(&[(LAYOUT, &layout("desk"))]);
    assert_eq!(a.status(), Status::Pending);
}
#[test]
fn decoded_query_names_are_bound_and_only_the_value_is_encoded() {
    let a = Rig::init(&query("api_key"));
    a.grant();
    let original = a.native();
    let url = original["mcpServers"]["archive"]["url"].as_str().unwrap();
    let parsed = url::Url::parse(url).unwrap();
    let pairs = parsed.query_pairs().collect::<Vec<_>>();
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0].1, "zh");
    assert_eq!(pairs[1].1, TOKEN);
    assert!(!url.contains(TOKEN));
    a.change(&[(MCP, &query("to%6ben"))]);
    assert_eq!(a.status(), Status::Pending);
    assert_eq!(a.native(), original);
    a.grant();
    let newer = a.native();
    let parsed = url::Url::parse(newer["mcpServers"]["archive"]["url"].as_str().unwrap()).unwrap();
    assert_eq!(parsed.query_pairs().nth(1).unwrap().0, "token");
    a.change(&[(MCP, &query("api_key"))]);
    assert_eq!(a.status(), Status::Pending);
}
#[test]
fn native_reference_wins_and_must_match_the_local_mapping() {
    let mut a = Rig::init(&http("paper"));
    let key = ("desk".to_string(), "paper".to_string());
    a.host.variables.insert(key.clone(), "LOCAL_AUTH".into());
    a.grant();
    let native = a.native();
    assert_eq!(
        native["mcpServers"]["archive"]["headers"]["Authorization"],
        "Bearer ${LOCAL_AUTH}"
    );
    clean(&native.to_string());
    a.host.variables.insert(key.clone(), "ANOTHER_AUTH".into());
    assert_eq!(a.status(), Status::Pending);
    a.host.variables.insert(key, "LOCAL_AUTH".into());
    assert_eq!(a.status(), Status::Pending);
    assert_eq!(a.native(), native);
}
#[test]
fn credential_free_plans_and_plugin_import_after_a_native_write() {
    use continuo_core::v2::contract::{Instance, ReadOnlyView};
    let a = Rig::init(&http("paper"));
    a.grant();
    let instance = Instance {
        agent: "lab".into(),
        home: a.env().home().join("desk"),
        native_profile: None,
        version: None,
        read_only: false,
        skills_home: None,
        skills_with: Vec::new(),
    };
    let view = a.host.adapters.open_read_view(&instance).unwrap();
    let visible = view.read(&a.file()).unwrap().unwrap();
    clean(&String::from_utf8_lossy(&visible));
    let ledger = view.ledger();
    assert!(ledger.leaks_into(&fs::read(a.file()).unwrap()));
    clean(&format!("{ledger:?}"));
    let imported = a.host.adapters.import(&instance, &view).unwrap();
    clean(&serde_json::to_string(&imported.import).unwrap());
    clean(&format!("{imported:?}"));
    let records = Writer::new(a.env().paths()).receipts().unwrap();
    clean(&serde_json::to_string(&records).unwrap());
}
#[test]
fn hand_edits_and_unreviewed_mcp_never_get_overwritten_or_approved() {
    let a = Rig::init(&http("paper"));
    private(&a.file(), r#"{"profile":"keep"}"#);
    a.grant();
    assert_eq!(a.native()["profile"], "keep");
    let before = fs::read(a.file()).unwrap();
    fs::write(a.root.join(MCP), http("unreviewed")).unwrap();
    assert_eq!(a.status(), Status::Pending);
    assert!(a
        .call(&interactive(), json!({"id":"paper","target":"desk"}))
        .is_err());
    assert_eq!(fs::read(a.file()).unwrap(), before);
    fs::write(a.root.join(MCP), http("paper")).unwrap();
    assert_eq!(a.status(), Status::Pending);
    let edit = r#"{"mcpServers":{"archive":{"url":"https://manual.invalid/"}}}"#;
    fs::write(a.file(), edit).unwrap();
    assert!(a
        .call(&interactive(), json!({"id":"paper","target":"desk"}))
        .is_err());
    assert_eq!(fs::read_to_string(a.file()).unwrap(), edit);
}
#[test]
fn unsafe_query_and_ambiguous_destinations_are_configuration_only() {
    let a = Rig::init(&query("api_key"));
    let bad="transport='http'\nurl='https://paper.invalid/mcp?token=${secret:paper}&to%6ben=${secret:paper}'\n";
    a.change(&[(MCP, bad)]);
    assert_eq!(a.status(), Status::Pending);
    assert_eq!(
        a.call(&interactive(), json!({"id":"paper","target":"desk"}))
            .unwrap_err()
            .message,
        "配置 desk 的连接「archive」没允许用密钥：网址里有重名的查询参数，请改成不同的名字再允许用密钥"
    );
    assert!(!a.file().exists());
    a.change(&[
        (MCP, &http("one")),
        ("mcp/second.toml", &http("two")),
        ("sets/common.toml", "mcp=['archive','second']\n"),
    ]);
    let e = a
        .call(&interactive(), json!({"id":"paper","target":"desk"}))
        .unwrap_err();
    assert_eq!(
        e.details.unwrap(),
        json!({"reason": "ambiguous_route", "entries": ["archive", "second"]})
    );
    assert!(!a.file().exists());
    // One at a time, each confirmed for itself.
    let ask = |entry: &str| json!({"id":"paper","target":"desk","entry":entry});
    let done = a.call(&interactive(), ask("second")).unwrap();
    assert_eq!(done["entry"], "second");
    assert_eq!(a.status(), Status::Pending);
    let native = a.native()["mcpServers"].clone();
    assert!(native["second"].to_string().contains(TOKEN));
    assert!(!native["archive"].to_string().contains(TOKEN));
    a.call(&interactive(), ask("archive")).unwrap();
    assert_eq!(a.status(), Status::Granted);
    assert_eq!(a.native()["mcpServers"]["second"], native["second"]);
    let e = a.call(&interactive(), ask("third")).unwrap_err();
    assert_eq!(e.details.unwrap()["reason"], "no_route");
}
/// Says yes when the confirmation has these lines about where the secret goes, and no others.
struct Places(&'static [&'static str]);
impl LocalConfirmer for Places {
    fn confirm(&self, r: &ConfirmationRequest) -> Decision {
        clean(&format!("{r:?}"));
        let lines: Vec<&str> = (r.summary.iter())
            .filter(|line| line.starts_with("放在"))
            .map(String::as_str)
            .collect();
        assert_eq!(lines.len(), self.0.len(), "{r:#?}");
        for (line, start) in lines.iter().zip(self.0) {
            assert!(line.starts_with(start), "{line}");
        }
        continuo_core::v2::contract::owner::testing::approve(r)
    }
}
impl Rig {
    fn grant_at(&self, places: &'static [&'static str]) {
        let caller = Caller::app(Policy::FULL, Box::new(Places(places)));
        let params = json!({"id":"paper","target":"desk"});
        assert_eq!(self.call(&caller, params).unwrap()["status"], "已放行");
        assert_eq!(self.status(), Status::Granted);
    }
}
/// The connection is one destination: what it gets in both places is said and released once.
#[test]
fn a_secret_in_two_places_of_one_connection_is_released_with_both_shown() {
    let a = Rig::init(&(http("one") + "X-Api-Key='${secret:paper}'\n"));
    a.grant_at(&["放在请求头 Authorization、请求头 X-Api-Key；密钥写进 "]);
    let headers = a.native()["mcpServers"]["archive"]["headers"].clone();
    assert_eq!(headers["Authorization"], format!("Bearer {TOKEN}"));
    assert_eq!(headers["X-Api-Key"], TOKEN);

    let both = stdio("paper", "one", "API_KEY") + "PAPER_TOKEN='${secret:paper}'\n";
    a.change(&[(MCP, &both)]);
    a.grant_at(&["放在环境变量 API_KEY、环境变量 PAPER_TOKEN；密钥写进 "]);
    let env = a.native()["mcpServers"]["archive"]["env"].clone();
    assert_eq!(env, json!({"API_KEY":TOKEN,"PAPER_TOKEN":TOKEN}));
}
/// A query cannot name a variable, so the secret itself is written there: the confirmation does
/// not say of one place what is only true of the other.
#[test]
fn each_place_of_a_secret_says_what_is_written_there() {
    let both = query("api_key") + "[headers]\nAuthorization='Bearer ${secret:paper}'\n";
    let mut a = Rig::init(&both);
    let key = ("desk".to_string(), "paper".to_string());
    a.host.variables.insert(key, "LOCAL_AUTH".into());
    a.grant_at(&[
        "放在地址里的参数 api_key；密钥写进 ",
        "放在请求头 Authorization；",
    ]);
    let server = a.native()["mcpServers"]["archive"].clone();
    assert_eq!(server["headers"]["Authorization"], "Bearer ${LOCAL_AUTH}");
    let url = url::Url::parse(server["url"].as_str().unwrap()).unwrap();
    assert_eq!(url.query_pairs().nth(1).unwrap().1, TOKEN);
}
#[test]
fn one_more_place_or_another_one_for_a_released_secret_is_asked_again() {
    let one = http("one");
    let a = Rig::init(&one);
    a.grant_at(&["放在请求头 Authorization；"]);
    let changed = |mcp: String, places| {
        let before = fs::read(a.file()).unwrap();
        a.change(&[(MCP, &mcp)]);
        assert_eq!(a.status(), Status::Pending);
        assert_eq!(fs::read(a.file()).unwrap(), before);
        a.grant_at(places);
    };
    changed(
        one.clone() + "X-Api-Key='${secret:paper}'\n",
        &["放在请求头 Authorization、请求头 X-Api-Key；"],
    );
    changed(
        one.clone() + "X-Api-Token='${secret:paper}'\n",
        &["放在请求头 Authorization、请求头 X-Api-Token；"],
    );
    changed(one, &["放在请求头 Authorization；"]);
}
#[test]
fn recheck_unknown_publication_uses_observed_history_never_a_second_push() {
    let a = Rig::init(&http("paper"));
    let old = a.head();
    let head = a.commit(&[("notes/unchanged.md", "reviewed")]);
    let check = Publication::capture(a.env()).unwrap();
    let away = a.remote.with_extension("away");
    fs::rename(&a.remote, &away).unwrap();
    assert_eq!(
        check.reconcile(a.env(), &a.lock()),
        PublicationState::Unknown
    );
    fs::rename(&away, &a.remote).unwrap();
    assert_eq!(
        check.reconcile(a.env(), &a.lock()),
        PublicationState::NotPublished
    );
    assert_eq!(
        String::from_utf8(
            Git::default()
                .run(&a.remote, &["rev-parse", "main"], None)
                .unwrap()
        )
        .unwrap()
        .trim(),
        old
    );
    // A response was lost after the remote accepted the update.
    Git::default()
        .run(
            a.s.dir(),
            &[
                "push",
                "--no-follow-tags",
                a.remote.to_str().unwrap(),
                &format!("{head}:refs/heads/main"),
            ],
            None,
        )
        .unwrap();
    assert_eq!(
        check.reconcile(a.env(), &a.lock()),
        PublicationState::Published
    );
    assert_eq!(a.head(), head);
    a.change(&[("notes/later.md", "later")]);
    assert_eq!(
        check.reconcile(a.env(), &a.lock()),
        PublicationState::Published
    );
}

#[test]
fn rollback_restores_only_handles_and_never_the_old_grant() {
    let a = Rig::init(&http("original"));
    private(&a.file(), r#"{"profile":"keep"}"#);
    a.grant();
    a.change(&[(MCP, &http("changed"))]);
    // No intermediate observer. The former grant exists in the backup.
    let receipt = a.grant();
    let id = receipt["receipt"].as_str().unwrap();
    let plan = || {
        grants::with_host(Rc::new(a.host.clone()), || {
            grants::rollback_plan(a.env(), id)
        })
    };
    let refused = plan().unwrap_err();
    assert_eq!(refused.code, "blocked");
    for part in ["archive", "改回当时的内容", "什么都没改"] {
        assert!(refused.message.contains(part), "{}", refused.message);
    }
    clean(&refused.message);
    let details = refused.details.unwrap();
    assert_eq!(details["reason"], "source_changed");
    clean(&details.to_string());
    // Keep the effective ledger of this receipt while checking the inverse.
    let head = a.commit(&[(MCP, &http("original"))]);
    a.s.push(&a.lock()).unwrap();
    a.s.checkout(&a.lock(), &a.root, &head).unwrap();
    let changes = plan().unwrap();
    Writer::new(a.env().paths())
        .apply(&a.lock(), &changes)
        .unwrap()
        .unwrap();
    let native = a.native();
    assert_eq!(native["profile"], "keep");
    let server = &native["mcpServers"]["archive"];
    assert_eq!(server["url"], "https://original.invalid/mcp?lang=zh");
    assert_eq!(server["headers"]["Authorization"], "Bearer ${secret:paper}");
    clean(&native.to_string());
    a.approve_connection();
    assert_eq!(a.status(), Status::Pending);
    a.grant();
    assert_eq!(a.status(), Status::Granted);
}

#[test]
fn no_revival_after_unobserved_git_revert_or_ledger_rollback() {
    let a = Rig::init(&http("one"));
    a.grant();
    a.change(&[(MCP, &http("two"))]);
    a.change(&[(MCP, &http("one"))]);
    assert_eq!(a.status(), Status::Pending);
    a.grant();
    let mut host = a.host.clone();
    host.variables
        .insert(("desk".into(), "paper".into()), "LOCAL_AUTH".into());
    let status = grants::with_host(Rc::new(host), || {
        grants::inspect(a.env(), &a.lock(), "desk", "archive", "paper")
    })
    .unwrap();
    assert_eq!(status, Status::Pending);
    let writer = Writer::new(a.env().paths());
    let old = writer.receipts().unwrap().pop().unwrap();
    // Even a raw rollback of just the invalidation receipt cannot revive it.
    let inverse = writer.rollback_plan(&old.id).unwrap();
    writer.apply(&a.lock(), &inverse).unwrap().unwrap();
    assert_eq!(a.status(), Status::Pending);
}

#[test]
fn new_ciphertext_and_recipient_generation_require_confirmation() {
    let a = Rig::init(&http("one"));
    a.grant();
    for method in ["secret.publish", "recovery.create"] {
        if method == "secret.publish" {
            a.c2("secret.set", json!({"id":"paper"}));
        }
        a.c2(method, json!({}));
        a.s.checkout(&a.lock(), &a.root, &a.head()).unwrap();
        assert_eq!(a.status(), Status::Pending);
        a.grant();
        assert_eq!(a.status(), Status::Granted);
    }
}

#[test]
fn all_slots_must_be_confirmed_before_the_first_native_write() {
    let a = Rig::init(&http("one"));
    a.c2("secret.set", json!({"id":"second"}));
    a.c2("secret.publish", json!({}));
    a.change(&[(
        MCP,
        &format!("{}X-Second-Token='${{secret:second}}'\n", http("one")),
    )]);
    let first = a
        .call(&interactive(), json!({"target":"desk","id":"paper"}))
        .unwrap();
    assert_eq!(first["status"], "待配置");
    assert_eq!(a.status(), Status::Pending);
    assert!(!a.file().exists());
    let second = a
        .call(&interactive(), json!({"target":"desk","id":"second"}))
        .unwrap();
    assert_eq!(second["status"], "已放行");
    assert_eq!(
        a.native()["mcpServers"]["archive"]["headers"]["X-Second-Token"],
        TOKEN
    );
    assert_eq!(a.status(), Status::Granted);
}

#[test]
fn hand_edit_while_prompt_open_and_public_permissions_block_release() {
    struct Edit(PathBuf);
    impl LocalConfirmer for Edit {
        fn confirm(&self, r: &ConfirmationRequest) -> Decision {
            private(&self.0, r#"{"profile":"edited"}"#);
            continuo_core::v2::contract::owner::testing::approve(r)
        }
    }
    let a = Rig::init(&http("one"));
    let caller = Caller::app(Policy::FULL, Box::new(Edit(a.file())));
    assert!(a
        .call(&caller, json!({"target":"desk","id":"paper"}))
        .is_err());
    assert_eq!(a.native(), json!({"profile":"edited"}));
    assert!(!a.ledger().exists());
    a.grant();
    fs::set_permissions(a.file(), fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(a.status(), Status::Pending);
    fs::set_permissions(a.file(), fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(a.status(), Status::Pending);
}

/// Between the last look under the lock and the write: whatever the release rests on is
/// compared once more, and a difference writes nothing and asks for a new confirmation.
#[test]
fn what_changes_right_before_the_write_stops_the_release() {
    use continuo_core::v2::{
        contract::Confirmation,
        service::{Ctx, Handler, Prepared, Tx},
    };
    thread_local! {
        static LATE: std::cell::RefCell<(PathBuf, String)> = Default::default();
    }
    fn commit(ctx: &Ctx, tx: Tx, prepared: Prepared, proof: Option<Confirmation>) -> Result<Value> {
        LATE.with_borrow(|(path, text)| fs::write(path, text).unwrap());
        let Handler::Mutate { commit, .. } = grants::handler() else {
            unreachable!()
        };
        commit(ctx, tx, prepared, proof)
    }
    let Handler::Mutate { prepare, .. } = grants::handler() else {
        unreachable!()
    };
    let a = Rig::init(&stdio("paper", "one", "PAPER_TOKEN"));
    private(&a.file(), r#"{"profile":"mine"}"#);
    let config = a.env().paths().config_dir().to_path_buf();
    let local = a.env().paths().local_toml();
    let program = a.host.programs[&("desk".into(), "paper".into())].clone();
    for (path, text) in [
        (
            config.join("programs.toml"),
            "[variables.desk]\npaper = 'PAPER_TOKEN'\n".to_owned(),
        ),
        (
            local.clone(),
            fs::read_to_string(&local).unwrap() + "\n[vars]\nedge = 'x'\n",
        ),
        (program, "changed program".to_owned()),
    ] {
        let before = fs::read(&path).ok();
        LATE.set((path.clone(), text));
        let e = grants::with_host(Rc::new(a.host.clone()), || {
            a.service.call_with(
                &interactive(),
                "secret.grant",
                json!({"id":"paper","target":"desk"}),
                Handler::Mutate { prepare, commit },
            )
        })
        .unwrap_err();
        clean(&format!("{e:?}"));
        assert_eq!(e.code, "plan_changed", "{}: {e}", path.display());
        assert!(!format!("{e:?}").contains("PAPER_TOKEN"));
        assert_eq!(a.native(), json!({"profile":"mine"}), "{}", path.display());
        assert!(!a.ledger().exists(), "{}", path.display());
        match before {
            Some(bytes) => fs::write(&path, bytes).unwrap(),
            None => fs::remove_file(&path).unwrap(),
        }
    }
    a.grant();
}

/// The host is read when something first needs it, once under one lock, and again under the
/// next one: every pass of an operation sees this machine as it is then.
#[test]
fn the_host_is_read_again_under_every_lock() {
    let a = Rig::init(&http("one"));
    let read = Rc::new(std::cell::Cell::new(0));
    let (count, host) = (read.clone(), a.host.clone());
    let load = move || {
        count.set(count.get() + 1);
        Ok(Rc::new(host.clone()))
    };
    grants::with_host_from(load, || {
        assert_eq!(read.get(), 0);
        for pass in 1..=2 {
            let lock = a.lock();
            for _ in 0..2 {
                grants::inspect(a.env(), &lock, "desk", "archive", "paper").unwrap();
                assert_eq!(read.get(), pass);
            }
        }
        a.service
            .call_with(
                &interactive(),
                "secret.grant",
                json!({"id":"paper","target":"desk"}),
                grants::handler(),
            )
            .unwrap();
    });
    assert!(read.get() >= 4, "once per look: {}", read.get());
}

impl Rig {
    /// Exercise the actual adapter inputs. Checking only a redacted service
    /// response would miss a leak to the adapter itself.
    fn only_handles(&self, slots: &[&str]) {
        use continuo_core::v2::{
            adapter::host::AdapterStatus,
            contract::{Adapter, ReadOnlyView},
            effective::Ledger,
        };
        let host = &self.host.adapters;
        let writer = Writer::new(self.env().paths());
        let live = Ledger::load(self.env().paths(), &writer).unwrap();
        let landing = &live.ledger.landings["desk"];
        let inst = &landing.instance;
        let AdapterStatus::Available(adapter) = host.resolve(&inst.agent) else {
            panic!()
        };
        let rendered = host.render(inst, &landing.target).unwrap();
        let plan = serde_json::to_string(&rendered.plan).unwrap();
        clean(&plan);
        assert!(plan.contains("${secret:"));
        let receipts = writer.receipts().unwrap();
        let receipt = receipts
            .iter()
            .rev()
            .find(|r| r.entries.iter().any(|e| e.path == self.file()))
            .unwrap();
        let view = host.open_read_view(inst).unwrap();
        let raw = String::from_utf8(view.read(&self.file()).unwrap().unwrap()).unwrap();
        clean(&raw);
        let ledger = view.ledger();
        for slot in slots {
            let rec = ledger
                .records()
                .iter()
                .find(|r| r.pointer == format!("/mcpServers/archive{slot}"))
                .unwrap();
            assert!(raw.contains(&format!("${{secret:{}}}", rec.handle.0)));
        }
        // Status and reclaim both get the owned region through read_owned.
        let state = adapter.read_owned(inst, &view, receipt).unwrap();
        let owned = serde_json::to_string(&state).unwrap();
        clean(&owned);
        assert_eq!(owned.matches("${secret:").count(), slots.len());
        for input in [
            view,
            host.open_read_view(inst)
                .unwrap()
                .with_uncertain(self.env().home()),
        ] {
            let found = host.import(inst, &input).unwrap();
            let result = serde_json::to_string(&found.import).unwrap();
            clean(&result);
            // Batch intake additionally asks about positional arguments.
            // Match the handles by native slot, independently of these extras.
            for slot in slots {
                let pointer = format!("/mcpServers/archive{slot}");
                assert!(found.secrets.records().iter().any(|r| r.pointer == pointer
                    && result.contains(&format!("${{secret:{}}}", r.handle.0))));
            }
        }
    }
}

#[test]
fn unrecognised_slots_are_named_confirmed_and_read_back_as_handles() {
    let both = query("locale") + "[headers]\nX-Other='${secret:paper}'\n";
    let a = Rig::init(&both);
    a.grant_at(&["放在地址里的参数 locale、请求头 X-Other；密钥写进 "]);
    let server = &a.native()["mcpServers"]["archive"];
    let url = url::Url::parse(server["url"].as_str().unwrap()).unwrap();
    assert_eq!(url.query_pairs().nth(1).unwrap().1, TOKEN);
    assert_eq!(server["headers"]["X-Other"], TOKEN);
    a.only_handles(&["/url?locale", "/headers/X-Other"]);
    a.change(&[(MCP, &stdio("paper", "one", "LABEL"))]);
    a.grant_at(&["放在环境变量 LABEL；密钥写进 "]);
    assert_eq!(a.native()["mcpServers"]["archive"]["env"]["LABEL"], TOKEN);
    a.only_handles(&["/env/LABEL"]);
}

#[test]
fn an_existing_connection_can_receive_a_separately_created_secret() {
    let a = Rig::init("transport='stdio'\ncommand='paper'\nargs=['one']\n");
    a.c2("secret.set", json!({"id":"later"}));
    a.c2("secret.publish", json!({}));
    a.change(&[(
        MCP,
        &stdio("paper", "one", "LABEL").replace("secret:paper", "secret:later"),
    )]);
    let caller = Caller::app(
        Policy::FULL,
        Box::new(Places(&["放在环境变量 LABEL；密钥写进 "])),
    );
    let out = a
        .call(&caller, json!({"id":"later","target":"desk"}))
        .unwrap();
    assert_eq!(out["status"], "已放行");
    assert_eq!(a.native()["mcpServers"]["archive"]["env"]["LABEL"], TOKEN);
    a.only_handles(&["/env/LABEL"]);
}

#[test]
fn a_changed_value_can_be_released_again_to_an_unrecognised_slot() {
    let a = Rig::init(&stdio("paper", "one", "LABEL"));
    a.grant_at(&["放在环境变量 LABEL；密钥写进 "]);
    a.c2_with("secret.set", json!({"id":"paper"}), ROTATED);
    a.c2("secret.publish", json!({}));
    a.s.checkout(&a.lock(), &a.root, &a.head()).unwrap();
    assert_eq!(a.status(), Status::Pending);
    assert_eq!(a.native()["mcpServers"]["archive"]["env"]["LABEL"], TOKEN);
    a.grant_at(&["放在环境变量 LABEL；密钥写进 "]);
    assert_eq!(a.native()["mcpServers"]["archive"]["env"]["LABEL"], ROTATED);
    a.only_handles(&["/env/LABEL"]);
}

#[test]
fn still_refuse_a_slot_the_read_filter_leaves_visible() {
    let a = Rig::init(&stdio("paper", "one", "LOG_LEVEL"));
    assert_eq!(
        a.call(&interactive(), json!({"id":"paper","target":"desk"}))
            .unwrap_err()
            .message,
        "待配置"
    );
    assert!(!a.file().exists());
    assert!(!a.ledger().exists());
}

#[test]
fn separate_native_bearer_variable_does_not_write_a_literal() {
    let mut a = Rig::init(&http("original"));
    let text = MANIFEST.replace("dollar_brace", "env_key") + "bearer_env='bearer_token_env_var'\n";
    a.host.adapters.register_verified(&text).unwrap();
    a.host
        .variables
        .insert(("desk".into(), "paper".into()), "LOCAL_TOKEN".into());
    a.grant();
    let native = a.native();
    let server = &native["mcpServers"]["archive"];
    assert_eq!(server["bearer_token_env_var"], "LOCAL_TOKEN");
    assert!(server.get("headers").is_none());
    clean(&native.to_string());
}

/// Where a secret goes depends on the agent's version. An agent that does not say it once must
/// not cost the person what they released.
#[test]
fn an_agent_that_does_not_answer_leaves_every_release_on_record() {
    let mut a = Rig::init(&http("original"));
    let manifest = MANIFEST.replace("id = \"lab\"", "id = \"codex\"");
    a.host.adapters.register_verified(&manifest).unwrap();
    a.change(&[(LAYOUT, &layout("desk").replace("'lab'", "'codex'"))]);
    a.grant();
    assert_eq!(a.status(), Status::Granted);

    let bin = a.env().home().join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("codex"), b"#!/bin/sh\nexit 3\n").unwrap();
    fs::set_permissions(bin.join("codex"), fs::Permissions::from_mode(0o700)).unwrap();
    let probes = Probes::for_operation();
    let answer = probes.ask("codex", a.env().guard());
    assert_eq!(answer, Some(Answer::Silent("failed")));
    let hears = a.host.adapters.clone();
    a.host.adapters = hears.clone().with_probes(probes);
    assert_eq!(a.status(), Status::Pending, "not decided on a guess");
    let e = a
        .call(&interactive(), json!({"id":"paper","target":"desk"}))
        .unwrap_err();
    assert_eq!(e.code, "probe_failed", "{e}");

    a.host.adapters = hears;
    assert_eq!(a.status(), Status::Granted, "nothing to release again");
}

#[test]
fn relative_stdio_cwd_is_absolute_in_confirmation_and_native_config_only() {
    struct Check(PathBuf);
    impl LocalConfirmer for Check {
        fn confirm(&self, r: &ConfirmationRequest) -> Decision {
            clean(&format!("{r:?}"));
            // Under the home directory the summary writes `~/`; the details keep the whole path.
            let whole = self.0.to_str().unwrap();
            let rest = whole.split_once("/home/").unwrap().1;
            let cwd = format!("工作目录 ~/{rest}");
            assert!(r.summary.iter().any(|line| line.contains(&cwd)), "{r:#?}");
            assert!(r.details.iter().any(|line| line.contains(whole)), "{r:#?}");
            continuo_core::v2::contract::owner::testing::approve(r)
        }
    }
    let source = format!("cwd='skills/tool'\n{}", stdio("sh", "run", "PAPER_TOKEN"));
    let a = Rig::init(&source);
    a.change(&[
        (
            "skills/tool/SKILL.md",
            "---\nname: tool\ndescription: helper\n---\nbody\n",
        ),
        ("skills/tool/run", "echo local\n"),
    ]);
    let cwd = a.root.join("skills/tool");
    let caller = Caller::app(Policy::FULL, Box::new(Check(cwd.clone())));
    a.call(&caller, json!({"target":"desk","id":"paper"}))
        .unwrap();
    let server = &a.native()["mcpServers"]["archive"];
    assert_eq!(server["cwd"], cwd.to_str().unwrap());
    assert_eq!(server["args"][0], cwd.join("run").to_str().unwrap());
    assert_eq!(a.status(), Status::Granted);
    assert_eq!(
        a.s.show(&a.head(), MCP).unwrap().unwrap(),
        source.as_bytes()
    );
}

// Cross-review fixtures. Only the bytes of a reviewed script change.
#[test]
fn review_program_content_in_library_requires_fresh_grant() {
    let skill = "---\nname: tool\ndescription: helper\n---\nbody\n";
    let a = Rig::init(&stdio("sh", "./skills/tool/run.sh", "PAPER_TOKEN"));
    let script = "skills/tool/run.sh";
    assert!(a
        .call(&interactive(), json!({"target":"desk","id":"paper"}))
        .is_err());
    a.change(&[("skills/tool/SKILL.md", skill), (script, "echo first\n")]);
    a.grant();
    assert_eq!(a.status(), Status::Granted);
    let installed = a.native();
    assert_eq!(
        installed["mcpServers"]["archive"]["cwd"],
        a.root.to_str().unwrap()
    );
    assert_eq!(
        installed["mcpServers"]["archive"]["args"][0],
        a.root.join(script).to_str().unwrap()
    );
    a.change(&[(script, "echo changed\n")]);
    assert_eq!(a.status(), Status::Pending);
    assert_eq!(a.native(), installed);
    a.grant();
    a.change(&[(script, "echo temporary\n")]);
    a.change(&[(script, "echo changed\n")]);
    assert_eq!(a.status(), Status::Pending);
}

#[test]
fn review_local_unpushed_commit_preserves_grants() {
    let a = Rig::init(&http("one"));
    a.grant();
    let ledger = fs::read(a.ledger()).unwrap();
    let head = a.commit(&[("notes/offline.md", "local edit\n")]);
    a.s.checkout(&a.lock(), &a.root, &head).unwrap();
    assert_eq!(a.status(), Status::Pending);
    assert_eq!(fs::read(a.ledger()).unwrap(), ledger);
    a.s.push(&a.lock()).unwrap();
    assert_eq!(a.status(), Status::Granted);
}
#[test]
fn review_untracked_file_in_active_tree_preserves_grants() {
    let a = Rig::init(&http("one"));
    a.grant();
    let path = a.root.join("notes/leftover.md");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "---\ndescription: x\n---\nplain\n").unwrap();
    assert_eq!(a.status(), Status::Pending);
    fs::remove_file(path).unwrap();
    assert_eq!(a.status(), Status::Granted);
}

#[test]
fn review_lagging_active_tree_preserves_grants() {
    let a = Rig::init(&http("one"));
    a.grant();
    let head = a.commit(&[("notes/frozen.md", "awaiting review\n")]);
    a.s.push(&a.lock()).unwrap();
    assert_eq!(a.status(), Status::Pending);
    a.s.checkout(&a.lock(), &a.root, &head).unwrap();
    assert_eq!(a.status(), Status::Granted);
}

#[test]
fn first_encrypt_does_not_remove_an_unrelated_grant() {
    let a = Rig::init(&http("one"));
    a.grant();
    let path = a.root.join("notes/new.md");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "temporary note\n").unwrap();
    a.c2("library.encrypt", json!({"kind":"note","id":"new"}));
    assert!(!path.exists());
    assert_eq!(a.status(), Status::Pending);
    a.s.checkout(&a.lock(), &a.root, &a.head()).unwrap();
    assert_eq!(a.status(), Status::Granted);
}

#[test]
fn local_executable_must_be_pinned_and_unchanged() {
    let mut a = Rig::init(&stdio("paper", "one", "PAPER_TOKEN"));
    a.grant();
    let path = a.host.programs[&("desk".into(), "paper".into())].clone();
    assert_eq!(
        a.native()["mcpServers"]["archive"]["command"],
        path.to_str().unwrap()
    );
    fs::write(&path, b"another fixture program").unwrap();
    assert_eq!(a.status(), Status::Pending);
    a.host.programs.clear();
    assert!(a
        .call(&interactive(), json!({"target":"desk","id":"paper"}))
        .is_err());
}

#[test]
fn literal_loopback_http_requires_approval_for_each_address() {
    let ipv4 = http("one").replace("https://one.invalid", "http://127.0.0.1");
    let a = Rig::init(&ipv4);
    assert_eq!(a.status(), Status::Pending);
    assert!(!a.file().exists());
    a.grant();
    let installed = a.native();
    let server = &installed["mcpServers"]["archive"];
    assert_eq!(server["url"], "http://127.0.0.1/mcp?lang=zh");
    assert_eq!(
        server["headers"]["Authorization"],
        format!("Bearer {TOKEN}")
    );
    let ipv6 = query("token").replace("https://paper.invalid", "http://[::1]:8123");
    a.change(&[(MCP, &ipv6)]);
    assert_eq!(a.status(), Status::Pending);
    assert_eq!(a.native(), installed);
    a.grant();
    let native = a.native();
    let url = native["mcpServers"]["archive"]["url"].as_str().unwrap();
    assert!(url.starts_with("http://[::1]:8123/mcp?"));
    assert_eq!(
        url::Url::parse(url)
            .unwrap()
            .query_pairs()
            .nth(1)
            .unwrap()
            .1,
        TOKEN
    );
    assert_eq!(a.status(), Status::Granted);
}

#[test]
fn refuse_non_loopback_http_for_header_and_query_references() {
    let a = Rig::init(&http("one").replace("https://", "http://"));
    for m in [http("one"), query("token")] {
        let insecure = m.replace("https://", "http://");
        if a.s.show(&a.head(), MCP).unwrap().unwrap() != insecure.as_bytes() {
            a.change(&[(MCP, &insecure)]);
        }
        assert_eq!(a.status(), Status::Pending);
        assert!(a
            .call(&interactive(), json!({"target":"desk","id":"paper"}))
            .is_err());
        assert!(!a.file().exists());
    }
}

#[test]
fn a_new_library_file_with_the_argument_name_requires_a_fresh_grant() {
    let script = "skills/tool/run.sh";
    let a = Rig::init(&stdio("sh", script, "PAPER_TOKEN"));
    a.grant();
    let old = a.native();
    assert_eq!(old["mcpServers"]["archive"]["args"][0], script);
    a.change(&[
        (
            "skills/tool/SKILL.md",
            "---\nname: tool\ndescription: helper\n---\nbody\n",
        ),
        (script, "echo first\n"),
    ]);
    assert_eq!(a.status(), Status::Pending);
    assert_eq!(a.native(), old);
    a.grant();
    assert_eq!(
        a.native()["mcpServers"]["archive"]["args"][0],
        a.root.join(script).to_str().unwrap()
    );
    assert_eq!(a.status(), Status::Granted);
}
