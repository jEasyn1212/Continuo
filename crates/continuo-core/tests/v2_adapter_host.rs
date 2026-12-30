//! B3 acceptance tests: independent manifest API, `targets.x.<agent>` & `mcp.x.<agent>`
//! validation, version variants & unknown-version/missing-plugin read-only enforcement, host-side
//! field filtering & secret handle substitution (import + render), structured JSON/TOML/YAML
//! partial transforms & legacy MCP codec with effect reporting, and multi-target shared-resource
//! planning (physical path & fragment merging, install-mode conflict blocking, visibility
//! expansion confirmation, copy-skill integrity, hand-edit blocking).
//!
//! All tests use temporary directories and fictional configurations only.
use continuo_core::v2::{
    adapter::{
        host::{AdapterHost, AdapterStatus, HostView, MemNode},
        manifest,
        planner::{self, KnownReader, PhysicalPaths, PlanConflict, TargetPlan},
        transforms::{
            self,
            mcp::{HttpFields, McpCodec, SecretStyle, StdioFields},
            structured,
        },
    },
    contract::{
        authorize, sha256_hex, Adapter, ApprovedBinding, Caller, Confirm, ConfirmationBinding,
        EffectKind, Effects, EntryKind, FileOp, Fragment, FragmentSource, HostEnv, Instance, Layer,
        LegacyDirs, LocalPaths, MemoryView, NodeState, Ownership, PathGuard, PathScope, Plan,
        PlanOp, Policy, ReadOnlyView, ResolvedMcp, ResolvedNote, ResolvedOnDemand, ResolvedSkill,
        ResolvedTarget, SkillFile, SkillInstall, StructFormat, Tier, TxLock,
    },
    writer::Writer,
};
use serde_json::{json, Map, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const CODEX_LIKE_MANIFEST: &str = r#"
id = "codex-demo"
name = "Codex Demo"
api = 1
supported_versions = ">=0.100, <1.0"
exclude = ["auth.json", "sessions", "memories_1.sqlite"]

[detect]
home = "~/.codex-demo"
profile_file_suffix = ".config.toml"

[instructions]
file = "AGENTS.md"
transform = "marked_block"
scope = "shared"
include_persona = false
import_id = "codex-demo-instructions"
effects = ["at_import"]

[persona]
file = "{native_profile}.config.toml"
transform = "toml_string_key"
key = "/developer_instructions"
scope = "profile"
import_id = "codex-demo-persona"

[on_demand]
common_mode = "skill"
persona_mode = "index"

[skills]
writes = ["~/.agents/skills"]
reads = ["~/.agents/skills", "{home}/skills"]
scope = "shared"
ignore = [".system"]

[mcp]
file = "config.toml"
transform = "toml_table_merge"
table = "mcp_servers"
scope = "shared"
secret_style = "env_key"

[mcp.stdio]
command = "command"
args = "args"
env = "env"
env_vars = "env_vars"
cwd = "cwd"

[mcp.http]
url = "url"
headers = "http_headers"
headers_env = "env_http_headers"
bearer_env = "bearer_token_env_var"

[x.target.skills_mode]
type = "string"
default = "shared"
enum = ["shared", "isolated"]

[x.target.max_parallel]
type = "integer"
min = 1
max = 8
default = 2

[x.mcp.startup_timeout_sec]
type = "integer"
min = 1
max = 600
default = 30

[x.mcp.enabled]
type = "boolean"
default = true

[[variants]]
version = "<0.150"
[variants.skills]
writes = ["{home}/skills"]
reads = ["{home}/skills"]
scope = "shared"
ignore = [".system"]

[[variants]]
version = ">=0.900"
read_only = true
"#;

const CLAUDE_FULL_MANIFEST: &str = r#"
id = "claude-demo"
name = "Claude Demo"
api = 1
exclude = ["projects", ".credentials.json"]

[detect]
home = "~/.claude-demo"

[instructions]
file = "CLAUDE.md"
transform = "marked_block"
scope = "user"
include_persona = true
import_id = "claude-demo-instructions"
effects = ["bang_command", "at_import"]

[skills]
writes = ["skills"]
scope = "user"

[mcp]
file = "{home}/.claude.json"
default_root_file = "~/.claude.json"
transform = "json_pointer_merge"
table = "mcpServers"
scope = "user"
type_field = "type"
secret_style = "dollar_brace"

[mcp.stdio]
command = "command"
args = "args"
env = "env"

[mcp.http]
url = "url"
headers = "headers"

[x.mcp.timeout_ms]
type = "integer"
min = 100
max = 60000
"#;

const HERMES_LIKE_MANIFEST: &str = r#"
id = "hermes-demo"
name = "Hermes Demo"
api = 1
exclude = ["memories", "sessions", "auth.json", ".env"]

[detect]
home = "~/.hermes-demo"
profiles_dir = "profiles"

[profiles]
dir = "profiles/{native_profile}"

[instructions]
file = "{profile_root}/SOUL.md"
transform = "marked_block"
scope = "profile"
include_persona = true
import_id = "hermes-demo-soul"

[skills]
writes = ["{profile_root}/skills"]
scope = "profile"
categories = true
bundled_manifest = ".bundled_manifest"
ignore = [".curator_*", ".bundled_manifest"]

[mcp]
file = "{profile_root}/config.yaml"
transform = "yaml_block_merge"
table = "mcp_servers"
scope = "profile"
default_enabled = true
secret_style = "dollar_brace"

[mcp.stdio]
command = "command"
args = "args"
env = "env"

[mcp.http]
url = "url"
headers = "headers"
"#;

fn make_note(id: &str, layer: Layer, body: &str) -> ResolvedNote {
    ResolvedNote {
        id: id.into(),
        layer,
        title: id.into(),
        body: body.into(),
        sha256: sha256_hex(body.as_bytes()),
    }
}

fn empty_target(id: &str, agent: &str, home: &Path) -> ResolvedTarget {
    ResolvedTarget {
        layout: "mini-daily".into(),
        id: id.into(),
        agent: agent.into(),
        home: home.to_path_buf(),
        native_profile: None,
        persona: None,
        install: SkillInstall::Symlink,
        always: vec![],
        on_demand: vec![],
        manual: vec![],
        skills: vec![],
        mcp: vec![],
        extension: Map::new(),
    }
}

// ---------------------------------------------------------------------------------------------
// 1. Independent manifest API & targets.x.<agent> / mcp.x.<agent> validation

#[test]
fn manifest_api_validates_body_and_extensions_and_rejects_unsafe_options() {
    let summary = manifest::validate(CODEX_LIKE_MANIFEST).unwrap();
    assert_eq!(summary.info.id, "codex-demo");
    assert_eq!(summary.info.api, manifest::ADAPTER_API);
    assert_eq!(summary.variants, 2);
    assert_eq!(summary.supported_versions.as_deref(), Some(">=0.100, <1.0"));
    assert!(summary.target_extensions.fields.contains_key("skills_mode"));
    assert!(summary
        .mcp_extensions
        .fields
        .contains_key("startup_timeout_sec"));

    // What it was tried with is one of the versions it is for.
    let tried = |version: &str| {
        let line = "supported_versions = \">=0.100, <1.0\"\n";
        let with = format!("{line}tried_version = \"{version}\"\n");
        manifest::validate(&CODEX_LIKE_MANIFEST.replace(line, &with))
    };
    tried("0.177.4").unwrap();
    for version in ["0.99.9", "1.0.0", "0.177.4-rc.1", "soon"] {
        assert_eq!(
            tried(version).unwrap_err().code,
            "invalid_params",
            "{version}"
        );
    }

    // Valid target extension fills in defaults.
    let mut raw = Map::new();
    raw.insert("skills_mode".into(), json!("isolated"));
    let validated = manifest::validate_target_extension(CODEX_LIKE_MANIFEST, &raw).unwrap();
    assert_eq!(validated["skills_mode"], json!("isolated"));
    assert_eq!(validated["max_parallel"], json!(2));

    // Unknown option -> blocked.
    let mut unknown = Map::new();
    unknown.insert("rogue_flag".into(), json!(true));
    assert_eq!(
        manifest::validate_target_extension(CODEX_LIKE_MANIFEST, &unknown)
            .unwrap_err()
            .code,
        "blocked"
    );

    // Out-of-range integer or bad enum -> blocked.
    let mut bad_range = Map::new();
    bad_range.insert("max_parallel".into(), json!(99));
    assert_eq!(
        manifest::validate_target_extension(CODEX_LIKE_MANIFEST, &bad_range)
            .unwrap_err()
            .code,
        "blocked"
    );
    let mut bad_enum = Map::new();
    bad_enum.insert("skills_mode".into(), json!("magic"));
    assert_eq!(
        manifest::validate_target_extension(CODEX_LIKE_MANIFEST, &bad_enum)
            .unwrap_err()
            .code,
        "blocked"
    );

    // Local absolute path and secret references in targets.x.<agent> are refused even on a
    // free-form string extension (counterexample: local path / secret never enter layout).
    let free_string_manifest =
        format!("{CLAUDE_FULL_MANIFEST}\n[x.target.note_prefix]\ntype = \"string\"\n");
    for forbidden in [
        "/Users/alice/private",
        "/home/bob/config",
        "file:///tmp/x",
        "use ${secret:my-token}",
        &format!("ghp_{}", "A1b2C3d4".repeat(5)),
    ] {
        let mut ext = Map::new();
        ext.insert("note_prefix".into(), json!(forbidden));
        let e = manifest::validate_target_extension(&free_string_manifest, &ext).unwrap_err();
        assert_eq!(e.code, "blocked", "expected blocked for {forbidden}");
    }

    // Manifest itself cannot declare security-sensitive extension keys (command, hooks, trust...).
    for bad_key in [
        "command",
        "hooks",
        "permissions",
        "trusted_adapters",
        "confirm_all",
        "api_secret",
    ] {
        let bad_manifest =
            format!("{CLAUDE_FULL_MANIFEST}\n[x.target.{bad_key}]\ntype = \"string\"\n");
        assert_eq!(
            manifest::validate(&bad_manifest).unwrap_err().code,
            "invalid_params",
            "key {bad_key}"
        );
    }

    // Valid MCP extension passes; unknown key blocked.
    let mut mcp_x = Map::new();
    mcp_x.insert("startup_timeout_sec".into(), json!(45));
    let mcp_out = manifest::validate_mcp_extension(CODEX_LIKE_MANIFEST, &mcp_x).unwrap();
    assert_eq!(mcp_out["startup_timeout_sec"], json!(45));
    assert_eq!(mcp_out["enabled"], json!(true));
}

// ---------------------------------------------------------------------------------------------
// 2. Version variant selection & missing-plugin / unknown-version read-only enforcement

#[test]
fn version_variants_select_correctly_and_unknown_version_or_missing_plugin_is_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("fake-home");
    let codex_home = home.join(".codex-demo");
    fs::create_dir_all(&codex_home).unwrap();
    fs::write(codex_home.join("AGENTS.md"), "# Existing rules\n").unwrap();

    let mut host = AdapterHost::new(&home);
    host.register_verified(CODEX_LIKE_MANIFEST).unwrap();

    // Wrong hash pin is rejected (`blocked`).
    assert_eq!(
        host.register_trusted(CODEX_LIKE_MANIFEST, &format!("sha256:{}", "0".repeat(64)))
            .unwrap_err()
            .code,
        "blocked"
    );

    let AdapterStatus::Available(adapter) = host.resolve("codex-demo") else {
        panic!("expected available adapter");
    };

    // Old version <0.150 selects variant writing to {home}/skills.
    let old_inst = Instance {
        agent: "codex-demo".into(),
        home: codex_home.clone(),
        native_profile: None,
        version: Some("0.140.2".into()),
        read_only: false,
        skills_home: None,
        skills_with: Vec::new(),
    };
    assert_eq!(adapter.selected_variant(Some("0.140.2")), Some("<0.150"));
    let old_scope = adapter.scope(&old_inst).unwrap();
    assert!(old_scope
        .write
        .iter()
        .any(|s| s.root == codex_home && s.trees.contains(&"skills".to_string())));

    // Current version 0.177.4 uses base spec writing to ~/.agents/skills.
    let cur_inst = Instance {
        version: Some("0.177.4".into()),
        ..old_inst.clone()
    };
    assert_eq!(adapter.selected_variant(Some("0.177.4")), None);
    let cur_scope = adapter.scope(&cur_inst).unwrap();
    assert!(cur_scope
        .write
        .iter()
        .any(|s| s.root == home && s.trees.contains(&".agents/skills".to_string())));

    // Unknown / out-of-range version (2.0.0 or unparseable) -> read-only!
    for unknown_ver in ["2.0.0", "0.950.0", "unparseable-beta"] {
        let inst = Instance {
            version: Some(unknown_ver.into()),
            ..old_inst.clone()
        };
        let prepared = host.prepare_instance(&inst);
        assert!(prepared.read_only, "{unknown_ver}");
        let scope = host.scope(&inst).unwrap();
        assert!(
            scope.write.is_empty(),
            "{unknown_ver} must have empty write scope"
        );
        assert!(
            !scope.read.is_empty(),
            "{unknown_ver} must still allow read"
        );
        assert!(
            adapter
                .capabilities(&prepared)
                .0
                .iter()
                .all(|c| c.read && !c.write),
            "{unknown_ver}"
        );

        // Import still works in read-only mode.
        let view = host.open_read_view(&inst).unwrap();
        let imported = host.import(&inst, &view).unwrap();
        assert_eq!(imported.import.items.len(), 1);

        // Render returns a blocked plan with EffectKind::Unknown -> never applied.
        let mut tgt = empty_target("codex", "codex-demo", &codex_home);
        tgt.always
            .push(make_note("labels", Layer::Common, "Keep labels.\n"));
        let rendered = host.render(&inst, &tgt).unwrap();
        assert!(rendered.plan.blocked());
        assert_eq!(rendered.plan.effects.tier(), Tier::Pause);
        assert!(rendered
            .plan
            .effects
            .0
            .iter()
            .any(|e| e.kind == EffectKind::Unknown));
    }

    // Missing plugin -> read-only / blocked plan, zero ops, never crashes.
    assert!(matches!(
        host.resolve("missing-agent"),
        AdapterStatus::Missing { .. }
    ));
    let missing_inst = Instance {
        agent: "missing-agent".into(),
        home: home.join(".missing"),
        native_profile: None,
        version: None,
        read_only: false,
        skills_home: None,
        skills_with: Vec::new(),
    };
    assert!(host.prepare_instance(&missing_inst).read_only);
    assert!(host.scope(&missing_inst).unwrap().write.is_empty());
    let missing_tgt = empty_target("missing", "missing-agent", &home.join(".missing"));
    let missing_render = host.render(&missing_inst, &missing_tgt).unwrap();
    assert!(missing_render.plan.blocked());
    assert!(missing_render.plan.ops.is_empty());
    assert_eq!(missing_render.plan.effects.tier(), Tier::Pause);
    assert_eq!(
        host.validate_target_extension("missing-agent", &Map::new())
            .unwrap_err()
            .code,
        "blocked"
    );
}

// ---------------------------------------------------------------------------------------------
// 3. Host-side field filtering and secret handle substitution (import AND render)

#[test]
fn host_filters_fields_and_replaces_secrets_with_handles_before_adapter_on_import_and_render() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("fake-home");
    let claude_home = home.join(".claude-demo");
    fs::create_dir_all(&claude_home).unwrap();

    let fake_oauth = format!("ghp_{}", "O9a8U7t6".repeat(5));
    let fake_bearer = format!("sk-ant-{}", "B1e2A3r4".repeat(4));
    let fake_query_key = "super-secret-query-value-98765";
    let fake_env_secret = format!("xoxb-{}", "1234567890".repeat(2));

    // Native ~/.claude.json mixing oauthAccount, projects, sibling keys, unknown server fields,
    // and real-looking credentials in headers, URL query params, and env.
    let native_json = json!({
        "oauthAccount": {
            "email": "fictional@example.invalid",
            "accessToken": fake_oauth,
        },
        "projects": {
            "/Users/fictional/work": { "trusted": true }
        },
        "mcpServers": {
            "archive": {
                "type": "http",
                "url": format!("https://catalog.paper.invalid/mcp?locale=zh&api_key={fake_query_key}"),
                "headers": {
                    "Authorization": format!("Bearer {fake_bearer}"),
                    "X-Custom-Plain": "visible-header"
                },
                "timeout_ms": 5000,
                "localOnlyInternalFlag": "must-stay-native"
            },
            "helper": {
                "type": "stdio",
                "command": "npx",
                "args": ["-y", "demo-mcp"],
                "env": {
                    "API_TOKEN": fake_env_secret,
                    "LOG_LEVEL": "info"
                }
            }
        }
    });
    let claude_json_path = home.join(".claude.json");
    fs::write(
        &claude_json_path,
        serde_json::to_string_pretty(&native_json).unwrap(),
    )
    .unwrap();

    // Symlink alias inside the same scope must ALSO be filtered identically (review item 19).
    #[cfg(unix)]
    std::os::unix::fs::symlink(".claude.json", home.join(".claude-alias.json")).unwrap();

    let mut host = AdapterHost::new(&home);
    host.register_verified(CLAUDE_FULL_MANIFEST).unwrap();

    let inst = Instance {
        agent: "claude-demo".into(),
        home: claude_home.clone(),
        native_profile: None,
        version: None,
        read_only: false,
        skills_home: None,
        skills_with: Vec::new(),
    };

    let scope = host.scope(&inst).unwrap();
    assert_eq!(scope.fields.len(), 1);
    assert_eq!(scope.fields[0].path, claude_json_path);

    // Open HostView and inspect the exact bytes an adapter receives!
    let view = host.open_read_view(&inst).unwrap();
    let adapter_seen = String::from_utf8(view.read(&claude_json_path).unwrap().unwrap()).unwrap();

    // Unknown top-level subtrees (`oauthAccount`, `projects`) and unknown server field NEVER reach adapter!
    assert!(!adapter_seen.contains("oauthAccount"));
    assert!(!adapter_seen.contains("projects"));
    assert!(!adapter_seen.contains("localOnlyInternalFlag"));
    // ZERO raw secret values reach the adapter!
    for secret in [&fake_oauth, &fake_bearer, fake_query_key, &fake_env_secret] {
        assert!(
            !adapter_seen.contains(secret),
            "adapter saw raw secret in filtered view: {adapter_seen}"
        );
    }
    // Portable fields, non-sensitive params (`locale=zh`, `LOG_LEVEL=info`, `timeout_ms=5000`),
    // and `${secret:...}` handles DO reach the adapter!
    assert!(adapter_seen.contains("locale=zh"));
    assert!(adapter_seen.contains("Bearer ${secret:"));
    assert!(adapter_seen.contains("api_key=${secret:"));
    assert!(adapter_seen.contains("\"LOG_LEVEL\": \"info\""));
    assert!(adapter_seen.contains("\"timeout_ms\": 5000"));

    // Symlink alias also goes through the same FieldRule!
    #[cfg(unix)]
    {
        let alias_scope = vec![PathScope::new(&home)
            .file(".claude.json")
            .file(".claude-alias.json")];
        let alias_view = HostView::open(&alias_scope, &scope.fields).unwrap();
        let alias_seen = String::from_utf8(
            alias_view
                .read(&home.join(".claude-alias.json"))
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert!(!alias_seen.contains(&fake_bearer));
        assert!(!alias_seen.contains("oauthAccount"));
    }

    // Full import via AdapterHost attaches handles & stripped keys and never leaks secrets.
    let imported = host.import(&inst, &view).unwrap();
    let serialized = serde_json::to_string(&imported.import).unwrap();
    for secret in [&fake_oauth, &fake_bearer, fake_query_key, &fake_env_secret] {
        assert!(!serialized.contains(secret), "secret leaked into ImportSet");
    }
    // SecretBytes Debug output never prints raw secret bytes either.
    let debug_ledger = format!("{:?}", imported.secrets);
    for secret in [&fake_oauth, &fake_bearer, fake_query_key, &fake_env_secret] {
        assert!(!debug_ledger.contains(secret), "secret leaked into Debug");
    }
    let archive_item = imported
        .import
        .items
        .iter()
        .find(|i| i.id == "archive")
        .expect("archive MCP imported");
    assert_eq!(archive_item.kind, EntryKind::Mcp);
    assert!(archive_item.secrets.len() >= 2);
    assert!(archive_item
        .untranslatable
        .contains(&"localOnlyInternalFlag".to_string()));
    assert!(archive_item
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::McpConnection));
    assert!(archive_item
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::SecretDestination));

    // Render direction: host filters undeclared MCP fields and replaces any raw secrets with
    // handles BEFORE calling adapter.render!
    let mut tgt = empty_target("claude-work", "claude-demo", &claude_home);
    tgt.mcp.push(ResolvedMcp {
        id: "archive".into(),
        layer: Layer::Common,
        transport: "http".into(),
        fields: json!({
            "transport": "http",
            "url": format!("https://catalog.paper.invalid/mcp?locale=zh&token={fake_query_key}"),
            "headers": {
                "Authorization": format!("Bearer {fake_bearer}")
            },
            "undeclaredTopLevel": "drop-me",
            "x": {
                "timeout_ms": 2500,
                "undeclaredX": "drop-me-too"
            }
        }),
        sha256: "a".repeat(64),
    });

    let rendered = host.render(&inst, &tgt).unwrap();
    let plan_json = serde_json::to_string(&rendered.plan).unwrap();
    assert!(!plan_json.contains(&fake_bearer));
    assert!(!plan_json.contains(fake_query_key));
    assert!(!plan_json.contains("undeclaredTopLevel"));
    assert!(!plan_json.contains("undeclaredX"));
    assert!(plan_json.contains("Bearer ${secret:"));
    assert!(plan_json.contains("token=${secret:"));
    assert!(plan_json.contains("\"timeout_ms\":2500"));
    assert!(rendered
        .plan
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::McpConnection));
    assert!(rendered
        .plan
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::SecretDestination));

    // Raw credential inside a Markdown note is refused before render.
    let mut bad_note_tgt = empty_target("claude-work", "claude-demo", &claude_home);
    bad_note_tgt.always.push(make_note(
        "leaked",
        Layer::Common,
        &format!("Do not commit {fake_oauth}\n"),
    ));
    assert_eq!(
        host.render(&inst, &bad_note_tgt).unwrap_err().code,
        "blocked"
    );
}

// ---------------------------------------------------------------------------------------------
// 4. Structured transforms (JSON / TOML / YAML), legacy MCP codec, review 16, hand-edit guard

#[test]
fn structured_transforms_preserve_unknown_fields_comments_and_block_null_and_hand_edits() {
    // Review item 16: StructKey with Some(Value::Null) is rejected (`invalid_params`).
    let null_op = FileOp::StructKey {
        path: "/h/config.toml".into(),
        format: StructFormat::Toml,
        pointer: "/mcp_servers/archive".into(),
        value: Some(Value::Null),
    };
    assert_eq!(
        transforms::materialize(&null_op, None).unwrap_err().code,
        "invalid_params"
    );

    // TOML partial merge keeps comments, unrelated tables, and sibling MCP servers intact.
    let original_toml = r#"# User top comment
model = "gpt-5"

[projects."/work"]
trust_level = "trusted"

[mcp_servers.keep_me]
command = "local-tool"
args = ["--stdio"]
"#;
    let set_archive = FileOp::StructKey {
        path: "/h/config.toml".into(),
        format: StructFormat::Toml,
        pointer: "/mcp_servers/archive".into(),
        value: Some(json!({
            "url": "https://catalog.paper.invalid/mcp",
            "bearer_token_env_var": "ARCHIVE_TOKEN",
            "startup_timeout_sec": 30
        })),
    };
    let after = transforms::materialize(
        &set_archive,
        Some(&NodeState::file(original_toml.as_bytes())),
    )
    .unwrap()
    .unwrap();
    let NodeState::File { content, .. } = &after else {
        panic!("file expected");
    };
    let updated_toml = String::from_utf8(content.clone()).unwrap();
    assert!(updated_toml.contains("# User top comment"));
    assert!(updated_toml.contains("trust_level = \"trusted\""));
    assert!(updated_toml.contains("[mcp_servers.keep_me]"));
    assert!(updated_toml.contains("bearer_token_env_var = \"ARCHIVE_TOKEN\""));
    assert!(updated_toml.contains("startup_timeout_sec = 30"));

    // Idempotent second materialize produces identical bytes.
    let again = transforms::materialize(&set_archive, Some(&after))
        .unwrap()
        .unwrap();
    assert_eq!(again, after);

    // Canonical fragment digest matches extracted value.
    let frag_sha = transforms::fragment_sha256(&set_archive, Some(&after))
        .unwrap()
        .unwrap();
    let extracted = structured::extract(StructFormat::Toml, &updated_toml, "/mcp_servers/archive")
        .unwrap()
        .unwrap();
    assert_eq!(frag_sha, structured::canonical_digest(&extracted).unwrap());

    // YAML partial merge keeps unrelated top-level sections byte-for-byte intact.
    let original_yaml =
        "# Hermes header\nmodel: claude\n# Keep this comment\nsessions:\n  max: 50\n";
    let hermes_op = FileOp::StructKey {
        path: "/h/config.yaml".into(),
        format: StructFormat::Yaml,
        pointer: "/mcp_servers/archive".into(),
        value: Some(json!({
            "url": "https://catalog.paper.invalid/mcp",
            "headers": { "Authorization": "Bearer ${ARCHIVE_PASS}" },
            "enabled": true
        })),
    };
    let yaml_after =
        transforms::materialize(&hermes_op, Some(&NodeState::file(original_yaml.as_bytes())))
            .unwrap()
            .unwrap();
    let NodeState::File {
        content: ybytes, ..
    } = &yaml_after
    else {
        panic!();
    };
    let ytext = String::from_utf8(ybytes.clone()).unwrap();
    assert!(ytext.starts_with(original_yaml));
    assert!(ytext.contains("mcp_servers:"));
    assert!(ytext.contains("https://catalog.paper.invalid/mcp"));

    // Legacy MCP codec merge preserves unknown fields inside an existing server object.
    let codec = McpCodec {
        format: StructFormat::Json,
        table: "mcpServers".into(),
        type_field: Some("type".into()),
        default_enabled: false,
        stdio: StdioFields {
            command: "command".into(),
            args: "args".into(),
            env: Some("env".into()),
            env_vars: None,
            cwd: None,
        },
        http: HttpFields {
            url: "url".into(),
            headers: Some("headers".into()),
            headers_env: None,
            bearer_env: None,
        },
        secret_style: SecretStyle::DollarBrace,
    };
    let existing_json = r#"{
  "oauthAccount": {"id": "keep"},
  "mcpServers": {
    "archive": {
      "type": "http",
      "url": "https://old.invalid",
      "customLocalField": 42
    }
  }
}"#;
    let merged = codec
        .merge_document(
            Some(existing_json),
            "archive",
            Some(&json!({"type": "http", "url": "https://new.invalid"})),
            &[],
        )
        .unwrap()
        .unwrap();
    let parsed: Value = serde_json::from_str(&merged).unwrap();
    assert_eq!(parsed["oauthAccount"]["id"], json!("keep"));
    assert_eq!(
        parsed["mcpServers"]["archive"]["url"],
        json!("https://new.invalid")
    );
    assert_eq!(
        parsed["mcpServers"]["archive"]["customLocalField"],
        json!(42)
    );

    // Real Writer::apply + idempotency (zero writes) + hand-edit counterexample on StructKey!
    let tmp = tempfile::tempdir().unwrap();
    let fake_home = tmp.path().join("home");
    let codex_dir = fake_home.join(".codex-demo");
    fs::create_dir_all(&codex_dir).unwrap();
    let cfg_path = codex_dir.join("work.config.toml");
    fs::write(&cfg_path, "# keep comment\nmodel = \"o3\"\n").unwrap();

    let paths = LocalPaths::new(fake_home.join(".config/continuo"));
    let guard = PathGuard::new(fake_home.clone(), LegacyDirs::new(&fake_home, None)).unwrap();
    let lock = TxLock::acquire(&guard, &paths).unwrap();
    let writer = Writer::new(&paths);

    let scope = vec![PathScope::new(&codex_dir).file("work.config.toml")];
    let plan = Plan {
        target: "codex/work".into(),
        agent: "codex-demo".into(),
        ops: vec![PlanOp::new(
            FileOp::StructKey {
                path: cfg_path.clone(),
                format: StructFormat::Toml,
                pointer: "/developer_instructions".into(),
                value: Some(json!("<!-- continuo:note catalog -->\nBe concise.\n")),
            },
            vec![FragmentSource {
                kind: EntryKind::Note,
                id: "catalog".into(),
                layer: Layer::Persona,
                sha256: "b".repeat(64),
            }],
        )],
        effects: Effects::none(),
        degradations: vec![],
        budget: Default::default(),
        manual_steps: vec![],
    };

    let view1 = HostView::open(&scope, &[]).unwrap();
    let cs1 = transforms::changeset(&plan, &scope, &view1).unwrap();
    let receipt = writer
        .apply(&lock, &cs1)
        .unwrap()
        .expect("first apply writes");
    assert_eq!(receipt.writes, 1);

    // Second apply is a zero-write no-op.
    let view2 = HostView::open(&scope, &[]).unwrap();
    let cs2 = transforms::changeset(&plan, &scope, &view2).unwrap();
    assert!(cs2.is_noop());
    assert!(writer.apply(&lock, &cs2).unwrap().is_none());

    // Hand-edit `/developer_instructions` on disk -> check_owned MUST block (`external_change`)
    // and never overwrite the hand edit!
    let edited = fs::read_to_string(&cfg_path)
        .unwrap()
        .replace("Be concise.", "Hand edited by user.");
    fs::write(&cfg_path, &edited).unwrap();
    let view3 = HostView::open(&scope, &[]).unwrap();
    let cs3 = transforms::changeset(&plan, &scope, &view3).unwrap();
    let owned = writer.ownership().unwrap();
    assert_eq!(
        transforms::check_owned(&plan, &cs3, &owned)
            .unwrap_err()
            .code,
        "external_change"
    );

    // Editing an UNRELATED key (`model`) keeps our fragment digest intact so check_owned passes.
    let restored_with_unrelated_edit = edited
        .replace("Hand edited by user.", "Be concise.")
        .replace("model = \"o3\"", "model = \"o4\"");
    fs::write(&cfg_path, &restored_with_unrelated_edit).unwrap();
    let view4 = HostView::open(&scope, &[]).unwrap();
    let cs4 = transforms::changeset(&plan, &scope, &view4).unwrap();
    transforms::check_owned(&plan, &cs4, &owned).unwrap();
}

// ---------------------------------------------------------------------------------------------
// 5. Shared-resource planner: physical merging, install-mode conflicts, visibility expansion,
//    copy-skill expansion & integrity, last-reader removal

#[test]
fn planner_merges_physical_paths_and_fragments_and_blocks_install_mode_conflicts() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("fake-home");
    let cc_work = home.join(".claude-work");
    let cc_personal = home.join(".claude-personal");
    let skill_src = home.join("repo/skills/folio");
    fs::create_dir_all(cc_work.join("skills")).unwrap();
    fs::create_dir_all(&cc_personal).unwrap();
    fs::create_dir_all(&skill_src).unwrap();
    let skill_md = b"---\nname: folio\ndescription: demo\n---\n# Folio\n";
    fs::write(skill_src.join("SKILL.md"), skill_md).unwrap();

    // Real disk symlink: ~/.claude-personal/skills -> ~/.claude-work/skills
    #[cfg(unix)]
    std::os::unix::fs::symlink(cc_work.join("skills"), cc_personal.join("skills")).unwrap();

    let mut host = AdapterHost::new(&home);
    host.register_verified(CLAUDE_FULL_MANIFEST).unwrap();

    let skill = |install| ResolvedSkill {
        id: "folio".into(),
        layer: Layer::Common,
        root: "skills/folio".into(),
        install,
        sha256: sha256_hex(skill_md),
        source: skill_src.clone(),
        files: vec![SkillFile {
            path: "SKILL.md".into(),
            sha256: sha256_hex(skill_md),
            executable: false,
            len: skill_md.len() as u64,
        }],
    };

    let inst_work = Instance {
        agent: "claude-demo".into(),
        home: cc_work.clone(),
        native_profile: None,
        version: None,
        read_only: false,
        skills_home: None,
        skills_with: Vec::new(),
    };
    let inst_personal = Instance {
        agent: "claude-demo".into(),
        home: cc_personal.clone(),
        native_profile: None,
        version: None,
        read_only: false,
        skills_home: None,
        skills_with: Vec::new(),
    };

    // Case A: Both targets install `folio` as Symlink -> merged into ONE physical FileChange!
    let mut t_work = empty_target("claude-work", "claude-demo", &cc_work);
    t_work.skills.push(skill(SkillInstall::Symlink));
    let mut t_personal = empty_target("claude-personal", "claude-demo", &cc_personal);
    t_personal.skills.push(skill(SkillInstall::Symlink));

    let r_work = host.render(&inst_work, &t_work).unwrap();
    let r_personal = host.render(&inst_personal, &t_personal).unwrap();

    let targets = vec![
        TargetPlan {
            target_id: "claude-work".into(),
            plan: r_work.plan.clone(),
            write_scope: r_work.scope.write.clone(),
            read_paths: vec![cc_work.join("skills")],
            skills: t_work.skills.clone(),
        },
        TargetPlan {
            target_id: "claude-personal".into(),
            plan: r_personal.plan.clone(),
            write_scope: r_personal.scope.write.clone(),
            read_paths: vec![cc_personal.join("skills")],
            skills: t_personal.skills.clone(),
        },
    ];

    let resolver = PhysicalPaths::from_fs();
    let view = MemoryView::new();
    let owned = Ownership::new();

    let merged = planner::plan(&targets, &[], &resolver, &view, None, &owned).unwrap();
    let phys_folio = resolver.resolve(&cc_work.join("skills/folio")).unwrap();
    let folio_changes: Vec<_> = merged
        .changeset
        .changes
        .iter()
        .filter(|c| c.path == phys_folio)
        .collect();
    assert_eq!(
        folio_changes.len(),
        1,
        "shared physical symlink written once"
    );
    assert_eq!(
        folio_changes[0].fragments[0].readers,
        vec!["claude-personal".to_string(), "claude-work".to_string()]
    );

    // Case B: Install-mode conflict (claude-work = Symlink, claude-personal = Copy) -> BLOCKED!
    let mut t_personal_copy = empty_target("claude-personal", "claude-demo", &cc_personal);
    t_personal_copy.skills.push(skill(SkillInstall::Copy));
    let r_personal_copy = host.render(&inst_personal, &t_personal_copy).unwrap();

    let conflict_targets = vec![
        TargetPlan {
            target_id: "claude-work".into(),
            plan: r_work.plan,
            write_scope: r_work.scope.write,
            read_paths: vec![cc_work.join("skills")],
            skills: t_work.skills,
        },
        TargetPlan {
            target_id: "claude-personal".into(),
            plan: r_personal_copy.plan,
            write_scope: r_personal_copy.scope.write,
            read_paths: vec![cc_personal.join("skills")],
            skills: t_personal_copy.skills,
        },
    ];

    let src_view = MemoryView::new().file(skill_src.join("SKILL.md"), skill_md.to_vec());
    let outcome = planner::inspect(
        &conflict_targets,
        &[],
        &resolver,
        &view,
        Some(&src_view),
        &owned,
    )
    .unwrap();
    assert!(outcome.merged.is_none());
    assert!(
        outcome
            .conflicts
            .iter()
            .any(|c| matches!(c, PlanConflict::InstallMode { .. })),
        "expected InstallMode conflict, got {:?}",
        outcome.conflicts
    );
    assert_eq!(
        planner::plan(
            &conflict_targets,
            &[],
            &resolver,
            &view,
            Some(&src_view),
            &owned
        )
        .unwrap_err()
        .code,
        "blocked"
    );
}

#[test]
fn planner_requires_confirmation_when_persona_item_expands_readers_and_merges_mcp_fragments() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("fake-home");
    let codex_home = home.join(".codex-demo");
    fs::create_dir_all(&codex_home).unwrap();

    let mut host = AdapterHost::new(&home);
    host.register_verified(CODEX_LIKE_MANIFEST).unwrap();

    let inst_work = Instance {
        agent: "codex-demo".into(),
        home: codex_home.clone(),
        native_profile: Some("work".into()),
        version: Some("0.177.4".into()),
        read_only: false,
        skills_home: None,
        skills_with: Vec::new(),
    };
    let inst_personal = Instance {
        agent: "codex-demo".into(),
        home: codex_home.clone(),
        native_profile: Some("personal".into()),
        version: Some("0.177.4".into()),
        read_only: false,
        skills_home: None,
        skills_with: Vec::new(),
    };

    let common_note = make_note("labels", Layer::Common, "Shared rules.\n");
    let work_note = make_note("catalog", Layer::Persona, "Work instructions.\n");
    let personal_note = make_note("scrapbook", Layer::Persona, "Personal instructions.\n");

    let mut t_work = empty_target("codex/work", "codex-demo", &codex_home);
    t_work.native_profile = Some("work".into());
    t_work.persona = Some("work".into());
    t_work.always = vec![common_note.clone(), work_note];
    t_work.on_demand.push(ResolvedOnDemand {
        id: "captions".into(),
        layer: Layer::Persona,
        path: home.join("repo/notes/captions.md"),
        when: "When writing captions".into(),
        title: "Captions".into(),
        body: "Caption guide.\n".into(),
        sha256: "c".repeat(64),
        paths: Vec::new(),
    });
    // Work-only MCP server written into Codex's shared config.toml -> expands visibility to personal!
    t_work.mcp.push(ResolvedMcp {
        id: "archive".into(),
        layer: Layer::Persona,
        transport: "http".into(),
        fields: json!({
            "transport": "http",
            "url": "https://catalog.paper.invalid/mcp",
            "headers": { "Authorization": "Bearer ${env:ARCHIVE_TOKEN}" },
            "x": { "startup_timeout_sec": 30 }
        }),
        sha256: "d".repeat(64),
    });

    let mut t_personal = empty_target("codex/personal", "codex-demo", &codex_home);
    t_personal.native_profile = Some("personal".into());
    t_personal.persona = Some("personal".into());
    t_personal.always = vec![common_note, personal_note];
    // Separate MCP server written to the same shared config.toml -> folded into ONE FileChange!
    t_personal.mcp.push(ResolvedMcp {
        id: "notes-mcp".into(),
        layer: Layer::Common,
        transport: "stdio".into(),
        fields: json!({
            "transport": "stdio",
            "command": "notes-mcp",
            "args": ["--readonly"]
        }),
        sha256: "e".repeat(64),
    });

    let r_work = host.render(&inst_work, &t_work).unwrap();
    let r_personal = host.render(&inst_personal, &t_personal).unwrap();

    // Verify persona instructions NEVER enter Codex global AGENTS.md!
    let agents_md = codex_home.join("AGENTS.md");
    let agents_ops: Vec<_> = r_work
        .plan
        .ops
        .iter()
        .filter(|o| o.op.path() == agents_md)
        .collect();
    assert_eq!(agents_ops.len(), 1);
    let FileOp::MarkedBlock {
        body: Some(body), ..
    } = &agents_ops[0].op
    else {
        panic!("expected marked block for AGENTS.md");
    };
    assert!(body.contains("Shared rules."));
    assert!(!body.contains("Work instructions."));
    assert!(!body.contains("captions"));

    let config_toml = codex_home.join("config.toml");
    let targets = vec![
        TargetPlan {
            target_id: "codex/work".into(),
            plan: r_work.plan,
            write_scope: r_work.scope.write,
            read_paths: vec![
                agents_md.clone(),
                config_toml.clone(),
                home.join(".agents/skills"),
            ],
            skills: vec![],
        },
        TargetPlan {
            target_id: "codex/personal".into(),
            plan: r_personal.plan,
            write_scope: r_personal.scope.write,
            read_paths: vec![
                agents_md.clone(),
                config_toml.clone(),
                home.join(".agents/skills"),
            ],
            skills: vec![],
        },
    ];
    let external = vec![KnownReader {
        reader: "opencode".into(),
        paths: vec![home.join(".agents/skills")],
    }];

    let resolver = PhysicalPaths::from_aliases(BTreeMap::new());
    let view = MemoryView::new();
    let merged = planner::plan(
        &targets,
        &external,
        &resolver,
        &view,
        None,
        &Ownership::new(),
    )
    .unwrap();

    // config.toml is written ONCE with TWO distinct MCP fragments (/mcp_servers/archive & /mcp_servers/notes-mcp).
    let cfg_change = merged
        .changeset
        .changes
        .iter()
        .find(|c| c.path == config_toml)
        .expect("config.toml change");
    assert_eq!(cfg_change.fragments.len(), 2);

    // VisibilityExpansion effect MUST be present and mention codex/personal!
    assert!(merged.effects.0.iter().any(|e| {
        e.kind == EffectKind::VisibilityExpansion
            && e.entry.as_deref() == Some("archive")
            && e.detail.contains("codex/personal")
    }));
    assert_eq!(merged.effects.tier(), Tier::Confirm);
    assert_eq!(
        merged.known_readers.get(&config_toml).unwrap(),
        &vec!["codex/personal".to_string(), "codex/work".to_string()]
    );

    // Non-interactive caller (MCP / background) CANNOT auto-apply visibility expansion!
    let binding = ConfirmationBinding::new(
        "local.apply",
        vec!["codex/work".into(), "codex/personal".into()],
        "before",
        "v1",
        merged.changeset.digest().unwrap(),
    );
    assert_eq!(
        authorize(
            Confirm::IfHighRisk,
            &Caller::mcp(Policy::FULL),
            &binding,
            &merged.effects,
            &["apply shared config.toml".into()],
        )
        .unwrap_err()
        .code,
        "needs_local_confirmation"
    );

    // Interactive local confirmer bound to the exact plan succeeds.
    let app = Caller::app(Policy::FULL, Box::new(approved(binding.digest().unwrap())));
    assert!(authorize(
        Confirm::IfHighRisk,
        &app,
        &binding,
        &merged.effects,
        &["apply shared config.toml".into()],
    )
    .unwrap()
    .is_some());
}

#[test]
fn planner_expands_copy_skills_verifies_digests_and_enforces_last_reader_removal() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("fake-home");
    let hm_home = home.join(".hermes-demo");
    let src_dir = home.join("repo/skills/deploy");
    fs::create_dir_all(&hm_home).unwrap();

    let skill_md =
        b"---\nname: deploy\ndescription: deploy tool\nallowed-tools: Bash\n---\n# Deploy\n";
    let script_sh = b"#!/bin/sh\necho ok\n";

    let mut host = AdapterHost::new(&home);
    host.register_verified(HERMES_LIKE_MANIFEST).unwrap();

    let inst = Instance {
        agent: "hermes-demo".into(),
        home: hm_home.clone(),
        native_profile: Some("postcards".into()),
        version: None,
        read_only: false,
        skills_home: None,
        skills_with: Vec::new(),
    };

    let skill = ResolvedSkill {
        id: "deploy".into(),
        layer: Layer::Common,
        root: "skills/deploy".into(),
        install: SkillInstall::Copy,
        sha256: sha256_hex(skill_md),
        source: src_dir.clone(),
        files: vec![
            SkillFile {
                path: "SKILL.md".into(),
                sha256: sha256_hex(skill_md),
                executable: false,
                len: skill_md.len() as u64,
            },
            SkillFile {
                path: "scripts/run.sh".into(),
                sha256: sha256_hex(script_sh),
                executable: true,
                len: script_sh.len() as u64,
            },
        ],
    };

    let mut tgt = empty_target("hermes-personal", "hermes-demo", &hm_home);
    tgt.native_profile = Some("postcards".into());
    tgt.skills.push(skill.clone());

    let rendered = host.render(&inst, &tgt).unwrap();
    // Auto-memory is excluded from Hermes scopes!
    assert!(rendered
        .scope
        .read
        .iter()
        .all(|s| !s.allows(&hm_home.join("memories/USER.md"))));
    assert!(rendered
        .scope
        .write
        .iter()
        .all(|s| !s.allows(&hm_home.join("memories/USER.md"))));

    let tp = TargetPlan {
        target_id: "hermes-personal".into(),
        plan: rendered.plan.clone(),
        write_scope: rendered.scope.write.clone(),
        read_paths: vec![hm_home.join("profiles/postcards/skills")],
        skills: vec![skill.clone()],
    };

    let good_sources = MemoryView::new()
        .file(src_dir.join("SKILL.md"), skill_md.to_vec())
        .executable(src_dir.join("scripts/run.sh"), script_sh.to_vec());
    let resolver = PhysicalPaths::from_aliases(BTreeMap::new());
    let merged = planner::plan(
        &[tp.clone()],
        &[],
        &resolver,
        &MemoryView::new(),
        Some(&good_sources),
        &Ownership::new(),
    )
    .unwrap();

    // Expanded copy has SKILL.md + executable scripts/run.sh with mode 0755 and ExecutableBit /
    // ExecutableContent effects! What SKILL.md brings is judged from what is there now, by the
    // service.
    let run_sh_dest = hm_home.join("profiles/postcards/skills/deploy/scripts/run.sh");
    let run_change = merged
        .changeset
        .changes
        .iter()
        .find(|c| c.path == run_sh_dest)
        .expect("run.sh copied");
    assert_eq!(run_change.after.as_ref().unwrap().mode(), Some(0o755));
    assert!(merged
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::ExecutableBit));
    assert!(merged
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::ExecutableContent));

    // Tampered skill source file (unreviewed bytes) is refused (`external_change`)!
    let tampered = MemoryView::new()
        .file(src_dir.join("SKILL.md"), skill_md.to_vec())
        .executable(
            src_dir.join("scripts/run.sh"),
            b"#!/bin/sh\necho tampered\n".to_vec(),
        );
    assert_eq!(
        planner::plan(
            &[tp],
            &[],
            &resolver,
            &MemoryView::new(),
            Some(&tampered),
            &Ownership::new(),
        )
        .unwrap_err()
        .code,
        "external_change"
    );

    // Last-reader removal rule: target A removes a shared symlink while target B still needs it ->
    // resource stays alive with only target B as reader; unowned removal is blocked.
    let shared_link = home.join(".agents/skills/folio");
    let scope_shared = vec![PathScope::new(&home).tree(".agents/skills")];
    let remove_plan = TargetPlan {
        target_id: "target-a".into(),
        plan: Plan {
            target: "target-a".into(),
            agent: "codex-demo".into(),
            ops: vec![PlanOp::from(FileOp::Remove {
                path: shared_link.clone(),
            })],
            effects: Effects::none(),
            degradations: vec![],
            budget: Default::default(),
            manual_steps: vec![],
        },
        write_scope: scope_shared.clone(),
        read_paths: vec![],
        skills: vec![],
    };
    let keep_plan = TargetPlan {
        target_id: "target-b".into(),
        plan: Plan {
            target: "target-b".into(),
            agent: "codex-demo".into(),
            ops: vec![PlanOp::from(FileOp::Symlink {
                path: shared_link.clone(),
                target: src_dir.clone(),
            })],
            effects: Effects::none(),
            degradations: vec![],
            budget: Default::default(),
            manual_steps: vec![],
        },
        write_scope: scope_shared,
        read_paths: vec![],
        skills: vec![],
    };

    let kept = planner::plan(
        &[remove_plan.clone(), keep_plan],
        &[],
        &resolver,
        &MemoryView::new(),
        None,
        &Ownership::new(),
    )
    .unwrap();
    assert!(matches!(
        kept.changeset.changes[0].after,
        Some(NodeState::Symlink { .. })
    ));
    assert_eq!(
        kept.changeset.changes[0].fragments[0].readers,
        vec!["target-b".to_string()]
    );

    // Removing without ownership -> blocked (`UnownedRemoval`).
    let unowned = planner::inspect(
        &[remove_plan.clone()],
        &[],
        &resolver,
        &MemoryView::new(),
        None,
        &Ownership::new(),
    )
    .unwrap();
    assert!(unowned
        .conflicts
        .iter()
        .any(|c| matches!(c, PlanConflict::UnownedRemoval { .. })));

    // Removing when owned and no other target needs it -> allowed, reports Deletion!
    let mut owned = Ownership::new();
    owned.insert(
        shared_link.clone(),
        vec![Fragment {
            locator: None,
            sources: vec![],
            readers: vec!["target-a".into()],
            sha256: Some(
                NodeState::Symlink {
                    target: src_dir.clone(),
                }
                .sha256(),
            ),
            mode: None,
        }],
    );
    let existing = MemoryView::new().symlink(&shared_link, &src_dir);
    let removed = planner::plan(&[remove_plan], &[], &resolver, &existing, None, &owned).unwrap();
    assert!(removed.changeset.changes[0].after.is_none());
    assert!(removed
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::Deletion));
}

#[test]
fn hermes_bundled_manifest_and_memory_exclusion_work_via_host_view() {
    let home = PathBuf::from("/fake-home");
    let hm = home.join(".hermes-demo");

    let mut host = AdapterHost::new(&home);
    host.register_verified(HERMES_LIKE_MANIFEST).unwrap();

    let inst = Instance {
        agent: "hermes-demo".into(),
        home: hm.clone(),
        native_profile: None,
        version: None,
        read_only: false,
        skills_home: None,
        skills_with: Vec::new(),
    };
    let scope = host.scope(&inst).unwrap();

    let mut nodes = BTreeMap::new();
    nodes.insert(
        hm.join("SOUL.md"),
        MemNode::File(b"# My Hermes soul\n".to_vec(), 0o644),
    );
    nodes.insert(
        hm.join("memories/USER.md"),
        MemNode::File(b"Auto memory must never be read\n".to_vec(), 0o644),
    );
    nodes.insert(
        hm.join("skills/.bundled_manifest"),
        MemNode::File(b"builtin-skill\n".to_vec(), 0o644),
    );
    nodes.insert(
        hm.join("skills/builtin-skill/SKILL.md"),
        MemNode::File(
            b"---\nname: builtin-skill\ndescription: built in\n---\n".to_vec(),
            0o644,
        ),
    );
    nodes.insert(
        hm.join("skills/.curator_auto/SKILL.md"),
        MemNode::File(
            b"---\nname: curator\ndescription: auto\n---\n".to_vec(),
            0o644,
        ),
    );
    nodes.insert(
        hm.join("skills/dev/my-skill/SKILL.md"),
        MemNode::File(
            b"---\nname: my-skill\ndescription: mine\n---\n# Mine\n".to_vec(),
            0o644,
        ),
    );

    let view = HostView::from_memory(&scope.read, &scope.fields, nodes).unwrap();
    // Auto-memory is refused as out_of_scope!
    assert_eq!(
        view.read(&hm.join("memories/USER.md")).unwrap_err().code,
        "out_of_scope"
    );

    let imported = host.import(&inst, &view).unwrap();
    let ids: Vec<&str> = imported
        .import
        .items
        .iter()
        .map(|i| i.id.as_str())
        .collect();
    assert!(ids.contains(&"hermes-demo-soul"));
    assert!(ids.contains(&"my-skill"));
    assert!(!ids.contains(&"builtin-skill"));
    assert!(!ids.contains(&"curator"));
    assert!(imported.import.skipped.len() >= 2);
}

#[test]
fn detect_profiles_read_owned_struct_keys_and_planner_conflict_and_scope_guards() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("fake-home");
    let codex_home = home.join(".codex-demo");
    let hm_home = home.join(".hermes-demo");
    let outside = dir.path().join("outside");
    fs::create_dir_all(&codex_home).unwrap();
    fs::create_dir_all(hm_home.join("profiles/postcards")).unwrap();
    fs::create_dir_all(&outside).unwrap();

    fs::write(codex_home.join("AGENTS.md"), "# shared\n").unwrap();
    fs::write(
        codex_home.join("work.config.toml"),
        "developer_instructions = \"hi\"\n",
    )
    .unwrap();
    fs::write(hm_home.join("SOUL.md"), "# default\n").unwrap();
    fs::write(hm_home.join("profiles/postcards/SOUL.md"), "# personal\n").unwrap();
    fs::write(outside.join("secret.txt"), "do not read").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.join("secret.txt"), codex_home.join("escape.txt")).unwrap();

    // 1. Multi-profile detect for Codex (.config.toml) and Hermes (profiles/<name>).
    let codex = manifest::load(CODEX_LIKE_MANIFEST)
        .unwrap()
        .with_user_home(home.clone());
    let host_env = HostEnv {
        home: home.clone(),
        env: BTreeMap::new(),
        roots: vec![],
    };
    let codex_scopes = codex.detect_scope(&host_env).unwrap();
    let codex_view = HostView::open(&codex_scopes, &[]).unwrap();
    let codex_found = codex.detect(&host_env, &codex_view).unwrap();
    assert!(codex_found.iter().any(|i| i.native_profile.is_none()));
    assert!(codex_found
        .iter()
        .any(|i| i.native_profile.as_deref() == Some("work")));

    // Symlink escaping outside scope is refused by HostView!
    assert_eq!(
        codex_view
            .read(&codex_home.join("escape.txt"))
            .unwrap_err()
            .code,
        "out_of_scope"
    );

    let hermes = manifest::load(HERMES_LIKE_MANIFEST)
        .unwrap()
        .with_user_home(home.clone());
    let hm_scopes = hermes.detect_scope(&host_env).unwrap();
    let hm_view = HostView::open(&hm_scopes, &[]).unwrap();
    let hm_found = hermes.detect(&host_env, &hm_view).unwrap();
    assert!(hm_found.iter().any(|i| i.native_profile.is_none()));
    assert!(hm_found
        .iter()
        .any(|i| i.native_profile.as_deref() == Some("postcards")));

    // 2. read_owned on StructKey detects recorded == current and hand edits.
    let paths = LocalPaths::new(home.join(".config/continuo"));
    let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
    let lock = TxLock::acquire(&guard, &paths).unwrap();
    let writer = Writer::new(&paths);

    let work_inst = Instance {
        agent: "codex-demo".into(),
        home: codex_home.clone(),
        native_profile: Some("work".into()),
        version: Some("0.177.4".into()),
        read_only: false,
        skills_home: None,
        skills_with: Vec::new(),
    };
    let mut work_tgt = empty_target("codex/work", "codex-demo", &codex_home);
    work_tgt.native_profile = Some("work".into());
    work_tgt.persona = Some("work".into());
    work_tgt
        .always
        .push(make_note("catalog", Layer::Persona, "Catalog rules.\n"));
    let plan = codex.render(&work_inst, &work_tgt).unwrap();
    let scope = codex.scope(&work_inst).unwrap();
    let w_view = HostView::open(&scope.write, &[]).unwrap();
    let cs = transforms::changeset(&plan, &scope.write, &w_view).unwrap();
    let receipt = writer.apply(&lock, &cs).unwrap().unwrap();

    let r_view = HostView::open(&scope.read, &scope.fields).unwrap();
    let owned_state = codex.read_owned(&work_inst, &r_view, &receipt).unwrap();
    let dev_region = owned_state
        .regions
        .iter()
        .find(|r| r.locator.as_deref() == Some("/developer_instructions"))
        .expect("developer_instructions owned region");
    assert_eq!(dev_region.recorded, dev_region.current);

    // Edit developer_instructions on disk -> read_owned reports drift!
    let cfg = codex_home.join("work.config.toml");
    fs::write(&cfg, "developer_instructions = \"changed by hand\"\n").unwrap();
    let r_view2 = HostView::open(&scope.read, &scope.fields).unwrap();
    let owned_after = codex.read_owned(&work_inst, &r_view2, &receipt).unwrap();
    let dev_after = owned_after
        .regions
        .iter()
        .find(|r| r.locator.as_deref() == Some("/developer_instructions"))
        .unwrap();
    assert_ne!(dev_after.recorded, dev_after.current);

    // 3. Planner blocks content conflicts, whole-vs-fragment conflicts, and out-of-scope ops.
    let shared_cfg = codex_home.join("config.toml");
    let cfg_scope = vec![PathScope::new(&codex_home).file("config.toml")];
    let make_mcp_tp = |tid: &str, url: &str| TargetPlan {
        target_id: tid.into(),
        plan: Plan {
            target: tid.into(),
            agent: "codex-demo".into(),
            ops: vec![PlanOp::from(FileOp::StructKey {
                path: shared_cfg.clone(),
                format: StructFormat::Toml,
                pointer: "/mcp_servers/same".into(),
                value: Some(json!({"url": url})),
            })],
            effects: Effects::none(),
            degradations: vec![],
            budget: Default::default(),
            manual_steps: vec![],
        },
        write_scope: cfg_scope.clone(),
        read_paths: vec![],
        skills: vec![],
    };
    let resolver = PhysicalPaths::from_aliases(BTreeMap::new());
    let conflict = planner::inspect(
        &[
            make_mcp_tp("a", "https://one.invalid"),
            make_mcp_tp("b", "https://two.invalid"),
        ],
        &[],
        &resolver,
        &MemoryView::new(),
        None,
        &Ownership::new(),
    )
    .unwrap();
    assert!(conflict
        .conflicts
        .iter()
        .any(|c| matches!(c, PlanConflict::Content { .. })));

    let whole_tp = TargetPlan {
        target_id: "c".into(),
        plan: Plan {
            target: "c".into(),
            agent: "codex-demo".into(),
            ops: vec![PlanOp::from(FileOp::WholeFile {
                path: shared_cfg.clone(),
                content: b"raw".to_vec(),
                executable: false,
                private: false,
            })],
            effects: Effects::none(),
            degradations: vec![],
            budget: Default::default(),
            manual_steps: vec![],
        },
        write_scope: cfg_scope.clone(),
        read_paths: vec![],
        skills: vec![],
    };
    let kind_conflict = planner::inspect(
        &[make_mcp_tp("a", "https://one.invalid"), whole_tp],
        &[],
        &resolver,
        &MemoryView::new(),
        None,
        &Ownership::new(),
    )
    .unwrap();
    assert!(kind_conflict
        .conflicts
        .iter()
        .any(|c| matches!(c, PlanConflict::NodeKind { .. })));

    // Out-of-scope write op is rejected outright.
    let escape_tp = TargetPlan {
        target_id: "escape".into(),
        plan: Plan {
            target: "escape".into(),
            agent: "codex-demo".into(),
            ops: vec![PlanOp::from(FileOp::WholeFile {
                path: outside.join("pwn.txt"),
                content: b"nope".to_vec(),
                executable: false,
                private: false,
            })],
            effects: Effects::none(),
            degradations: vec![],
            budget: Default::default(),
            manual_steps: vec![],
        },
        write_scope: vec![PathScope::new(&codex_home).file("config.toml")],
        read_paths: vec![],
        skills: vec![],
    };
    assert_eq!(
        planner::plan(
            &[escape_tp],
            &[],
            &resolver,
            &MemoryView::new(),
            None,
            &Ownership::new(),
        )
        .unwrap_err()
        .code,
        "out_of_scope"
    );

    // 4. YAML MCP import via HostView strips unrelated keys and substitutes raw secrets.
    let hm_yaml = hm_home.join("config.yaml");
    let raw_secret = format!("sk-live-{}", "Q1w2E3r4".repeat(4));
    fs::write(
        &hm_yaml,
        format!(
            "model: claude\nmemories:\n  enabled: true\nmcp_servers:\n  archive:\n    url: https://catalog.paper.invalid/mcp\n    headers:\n      Authorization: \"Bearer {raw_secret}\"\n    enabled: true\n"
        ),
    )
    .unwrap();
    let mut host = AdapterHost::new(&home);
    host.register_verified(HERMES_LIKE_MANIFEST).unwrap();
    let hm_inst = Instance {
        agent: "hermes-demo".into(),
        home: hm_home.clone(),
        native_profile: None,
        version: None,
        read_only: false,
        skills_home: None,
        skills_with: Vec::new(),
    };
    let hm_read_view = host.open_read_view(&hm_inst).unwrap();
    let hm_import = host.import(&hm_inst, &hm_read_view).unwrap();
    let hm_json = serde_json::to_string(&hm_import.import).unwrap();
    assert!(!hm_json.contains(&raw_secret));
    assert!(!hm_json.contains("memories"));
    assert!(hm_import
        .import
        .items
        .iter()
        .any(|i| i.id == "archive" && i.kind == EntryKind::Mcp && !i.secrets.is_empty()));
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
