use super::{taken_back::solo, *};
use continuo_core::v2::git::control::Git;

const SECRET_HDR: &str = "fictional-unrecognized-hdr-99887766";
const SECRET_ENV: &str = "fictional-unrecognized-env-88776655";
const SECRET_URL: &str = "fictional-unrecognized-url-77665544";

fn git_all_objects(repo: &Path) -> Vec<u8> {
    Git::default()
        .run(repo, &["cat-file", "--batch-all-objects", "--batch"], None)
        .unwrap()
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

pub(super) fn assert_absent_in_tree(root: &Path, needle: &[u8], label: &str) {
    if !root.exists() {
        return;
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                let bytes = fs::read(&path).unwrap();
                assert!(
                    !contains_bytes(&bytes, needle),
                    "{label}: leaked into {}",
                    path.display()
                );
            }
        }
    }
}

fn find_item<'a>(found: &'a Value, id: &str) -> &'a Value {
    found["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .unwrap_or_else(|| panic!("missing item {id} in {found:#}"))
}

/// Repro case converted into assertions, covering all four vectors:
/// HTTP headers (`X-Other`), env vars (`CUSTOM_VAR`), URL query params (`?x=`), and CLI args
/// (`--api-key`, `--other=...`, `--flag val`, positional).
/// Preview lists names without values and warns "会明文进库"; missing choices refuse to write.
#[test]
fn unrecognized_header_env_url_and_args_require_choice_and_never_leak_values() {
    let desk = solo();
    let path = desk.d.home.join(CONFIG);
    let positional = "fictional-positional-value-445566";
    let own = format!(
        "{}\n\
         [mcp_servers.kept-hdr]\n\
         url = \"https://kept.paper.invalid/mcp\"\n\
         [mcp_servers.kept-hdr.http_headers]\n\
         X-Other = \"{PRIVATE}\"\n\n\
         [mcp_servers.kept-env]\n\
         command = \"fold-mcp\"\n\
         args = [\"--quiet\"]\n\
         [mcp_servers.kept-env.env]\n\
         CUSTOM_VAR = \"{PRIVATE}\"\n\n\
         [mcp_servers.kept-url]\n\
         url = \"https://kept.paper.invalid/mcp?x={PRIVATE}\"\n\n\
         [mcp_servers.kept-args-secret]\n\
         command = \"fold-mcp\"\n\
         args = [\"--api-key=ghp_0123456789abcdef0123456789abcdef0123\"]\n\n\
         [mcp_servers.kept-args]\n\
         command = \"fold-mcp\"\n\
         args = [\"--other={PRIVATE}\", \"--flag\", \"{PRIVATE}\", \"{positional}\"]\n",
        desk.text(CONFIG)
    );
    fs::write(&path, &own).unwrap();

    let params = json!({ "sources": [{"agent": "codex", "root": "~/.codex"}] });
    let found = desk.ok("import.batch_preview", params.clone());
    let serialized = serde_json::to_string(&found).unwrap();
    assert!(!serialized.contains("ghp_0123456789"));
    assert!(!serialized.contains(PRIVATE), "{serialized}");
    assert!(!serialized.contains(positional), "{serialized}");

    let hdr = find_item(&found, "kept-hdr");
    assert_eq!(hdr["secrets"].as_array().unwrap().len(), 1);
    assert_eq!(hdr["secrets"][0]["field"], "/http_headers/X-Other");
    assert_eq!(hdr["secrets"][0]["uncertain"], true);
    assert!(hdr["secrets"][0]["notice"]
        .as_str()
        .unwrap()
        .contains("会明文进库"));
    assert!(hdr["secrets"][0]["options"]
        .as_array()
        .unwrap()
        .contains(&json!("plain")));

    let env = find_item(&found, "kept-env");
    assert_eq!(env["secrets"].as_array().unwrap().len(), 1);
    assert_eq!(env["secrets"][0]["field"], "/env/CUSTOM_VAR");
    assert_eq!(env["secrets"][0]["uncertain"], true);
    assert!(env["secrets"][0]["notice"]
        .as_str()
        .unwrap()
        .contains("会明文进库"));

    let url = find_item(&found, "kept-url");
    assert_eq!(url["secrets"].as_array().unwrap().len(), 1);
    assert_eq!(url["secrets"][0]["field"], "/url?x");
    assert_eq!(url["secrets"][0]["uncertain"], true);
    assert!(url["secrets"][0]["notice"]
        .as_str()
        .unwrap()
        .contains("会明文进库"));

    // A detected secret in CLI args (--api-key) is blocked outright because format_v1 forbids
    // `${secret:...}` in argv and never allows silent plaintext leak.
    let args_secret = find_item(&found, "kept-args-secret");
    assert_eq!(args_secret["selectable"], false, "{args_secret:#}");
    let secret_arg_fields = args_secret["secrets"].as_array().unwrap();
    assert_eq!(secret_arg_fields.len(), 1, "{secret_arg_fields:#?}");
    assert_eq!(secret_arg_fields[0]["field"], "第 1 个参数");
    assert!(secret_arg_fields[0].get("uncertain").is_none());
    assert_eq!(secret_arg_fields[0]["options"], json!([]));

    // Unrecognized CLI args are listed with name + "会明文进库" + env guidance, and allow only
    // explicit `plain` confirmation (never silent import, never `${secret:...}` in args).
    let args = find_item(&found, "kept-args");
    assert_eq!(args["selectable"], true, "{args:#}");
    let arg_fields = args["secrets"].as_array().unwrap();
    assert_eq!(arg_fields.len(), 4);
    for (i, arg) in arg_fields.iter().enumerate() {
        assert_eq!(arg["field"], format!("第 {} 个参数", i + 1));
        assert_eq!(arg["uncertain"], true);
        assert_eq!(arg["options"], json!(["plain"]));
        assert!(arg["notice"].as_str().unwrap().contains("会明文进库"));
    }

    // Without choices, preview refuses and nothing enters the library or remote.
    let head_before = desk.ok("sync.status", json!({}))["head"].clone();
    for id in ["kept-hdr", "kept-env", "kept-url", "kept-args"] {
        let row = find_item(&found, id);
        let mut p = params.clone();
        p["choices"] = json!({
            row["key"].as_str().unwrap(): {
                "id": id,
                "set": "solo",
                "encrypt": false,
                "secrets": {}
            }
        });
        let err = desk.call("import.batch_preview", p).unwrap_err();
        assert_eq!(err.code, "invalid_params", "{id}: {err}");
        assert!(err.message.contains("不会写入知识库"), "{id}: {err}");
        assert!(!err.message.contains(PRIVATE), "{id}: {err}");
        assert!(!desk.d.root().join(format!("mcp/{id}.toml")).exists());
    }
    // Choosing kept-args-secret (selectable == false) is refused even with plain or encrypt_all.
    for choice in [
        json!({ "id": "kept-args-secret", "set": "solo", "encrypt": false, "encrypt_all_secrets": true, "secrets": {} }),
        json!({
            "id": "kept-args-secret",
            "set": "solo",
            "encrypt": false,
            "secrets": { secret_arg_fields[0]["key"].as_str().unwrap(): "plain" }
        }),
    ] {
        let mut p = params.clone();
        p["choices"] = json!({ args_secret["key"].as_str().unwrap(): choice });
        let err = desk.call("import.batch_preview", p).unwrap_err();
        assert_eq!(err.code, "invalid_params", "{err}");
    }
    // encrypt_all_secrets on kept-args is cleanly blocked (never silently writes plain or breaks format_v1).
    let mut enc_args = params.clone();
    enc_args["choices"] = json!({
        args["key"].as_str().unwrap(): {
            "id": "kept-args",
            "set": "solo",
            "encrypt": false,
            "encrypt_all_secrets": true,
            "secrets": {}
        }
    });
    let err = desk.call("import.batch_preview", enc_args).unwrap_err();
    assert_eq!(err.code, "blocked", "{err}");
    assert!(
        err.message.contains("环境变量") && err.message.contains("第 1 个参数"),
        "{err}"
    );
    assert_eq!(desk.ok("sync.status", json!({}))["head"], head_before);
}

/// `encrypt_all_secrets: true` encrypts every secret and unrecognized field at once.
/// Zero occurrences of the encrypted value appear in Git objects (staging & remote), active
/// worktree, backups/state, preview JSON, confirmation prompts, or RPC outputs.
#[test]
fn encrypt_all_secrets_leaves_zero_plaintext_in_repo_backups_preview_and_prompts() {
    let desk = solo();
    let path = desk.d.home.join(CONFIG);
    let own = format!(
        "{}\n\
         [mcp_servers.kept-hdr]\n\
         url = \"https://hdr.paper.invalid/mcp\"\n\
         [mcp_servers.kept-hdr.http_headers]\n\
         X-Other = \"{SECRET_HDR}\"\n\n\
         [mcp_servers.kept-env]\n\
         command = \"fold-mcp\"\n\
         args = [\"--quiet\"]\n\
         [mcp_servers.kept-env.env]\n\
         CUSTOM_VAR = \"{SECRET_ENV}\"\n\n\
         [mcp_servers.kept-url]\n\
         url = \"https://url.paper.invalid/mcp?x={SECRET_URL}\"\n",
        desk.text(CONFIG)
    );
    fs::write(&path, &own).unwrap();

    let all_secrets = [SECRET_HDR, SECRET_ENV, SECRET_URL];
    let mut params = json!({ "sources": [{"agent": "codex", "root": "~/.codex"}] });
    let found = desk.ok("import.batch_preview", params.clone());
    for s in all_secrets {
        assert!(!serde_json::to_string(&found).unwrap().contains(s));
    }

    let mut choices = json!({});
    for id in ["kept-hdr", "kept-env", "kept-url"] {
        let row = find_item(&found, id);
        choices[row["key"].as_str().unwrap()] = json!({
            "id": id,
            "set": "solo",
            "encrypt": false,
            "encrypt_all_secrets": true,
            "secrets": {}
        });
    }
    params["choices"] = choices;
    let preview = desk.ok("import.batch_preview", params.clone());
    for s in all_secrets {
        assert!(!serde_json::to_string(&preview).unwrap().contains(s));
    }

    params["preview"] = preview["digest"].clone();
    desk.asked();
    let done = desk.ok("import.batch_commit", params);
    assert_eq!(done["published"], true, "{done}");
    for s in all_secrets {
        assert!(!serde_json::to_string(&done).unwrap().contains(s));
    }

    let asked = desk.asked();
    assert_eq!(asked.len(), 1);
    let summary = asked[0].summary.join("\n");
    for s in all_secrets {
        assert!(!format!("{asked:?}").contains(s), "{asked:?}");
    }
    for expected in [
        "kept-hdr",
        "/http_headers/X-Other",
        "kept-env",
        "/env/CUSTOM_VAR",
        "kept-url",
        "/url?x",
        "不加密会明文进库",
        "已选加密",
    ] {
        assert!(
            summary.contains(expected),
            "missing {expected} in {summary}"
        );
    }

    // Active worktree entries contain handles, never raw values.
    for id in ["kept-hdr", "kept-env", "kept-url"] {
        let entry = fs::read_to_string(desk.d.root().join(format!("mcp/{id}.toml"))).unwrap();
        for s in all_secrets {
            assert!(!entry.contains(s), "{id}: {entry}");
        }
        assert!(entry.contains("${secret:import-"), "{id}: {entry}");
    }

    // Zero occurrences across ALL Git objects (staging & remote), active worktree, and local
    // Continuo config/state/backups/journals/logs.
    let paths = desk.d.svc.env().paths();
    let staging_objs = git_all_objects(&paths.staging());
    let remote_objs = git_all_objects(&desk.d.remote());
    for s in all_secrets {
        let needle = s.as_bytes();
        assert!(
            !contains_bytes(&staging_objs, needle),
            "leaked {s} in staging git objects"
        );
        assert!(
            !contains_bytes(&remote_objs, needle),
            "leaked {s} in remote git objects"
        );
        assert_absent_in_tree(&desk.d.root(), needle, "active worktree");
        assert_absent_in_tree(paths.config_dir(), needle, "local config, state & backups");
    }

    // Re-importing the exact same native file recognizes all 3 as existing and does not re-ask.
    let again = desk.ok(
        "import.batch_preview",
        json!({ "sources": [{"agent": "codex", "root": "~/.codex"}] }),
    );
    for id in ["kept-hdr", "kept-env", "kept-url"] {
        assert!(
            !again["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["id"] == id),
            "{id} re-asked after encrypted import: {again:#}"
        );
        let held = again["existing"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == id)
            .unwrap_or_else(|| panic!("{id} missing from existing: {again:#}"));
        assert_eq!(held["compared"], "except_secrets", "{held:#}");
    }

    // Encrypted unrecognized header, env, and URL query params are published and can be released
    // cleanly via `secret.grant`.
    fs::write(
        &path,
        desk.text(CONFIG)
            .split("[mcp_servers.kept-hdr]")
            .next()
            .unwrap(),
    )
    .unwrap();
    desk.ok("local.apply", json!({ "target": "codex/work" }));
    let list = desk.ok("secret.list", json!({}));
    for (id, expected_fragment) in [
        ("kept-hdr", format!("X-Other = \"{SECRET_HDR}\"")),
        ("kept-env", format!("CUSTOM_VAR = \"{SECRET_ENV}\"")),
        ("kept-url", format!("?x={SECRET_URL}")),
    ] {
        let secret_id = list["uses"]
            .as_array()
            .unwrap()
            .iter()
            .find(|u| u["entry"] == id && u["target"] == "codex/work")
            .unwrap_or_else(|| panic!("no secret use for {id}: {list:#}"))["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            list["published"]
                .as_array()
                .unwrap()
                .contains(&json!(secret_id)),
            "{id} secret not published"
        );
        let granted = desk.ok(
            "secret.grant",
            json!({ "target": "codex/work", "id": secret_id }),
        );
        assert_eq!(granted["status"], "已放行", "{id}: {granted}");
        assert!(
            desk.text(CONFIG).contains(&expected_fragment),
            "{id} missing {expected_fragment} in {}",
            desk.text(CONFIG)
        );
    }
    desk.settled(&CODEX);

    // A fresh adapter process sees only handles, even if an adjacent field
    // changed since release and the digest of the installed region no longer matches.
    use continuo_core::v2::contract::{Instance, ReadOnlyView};
    let check = |edited: bool| {
        let host = continuo_core::v2::adapter::host::AdapterHost::new(&desk.d.home);
        let inst = Instance {
            agent: "codex".into(),
            home: desk.d.home.join(".codex"),
            native_profile: Some("work".into()),
            version: Some("0.177.4".into()),
            read_only: false,
            skills_home: None,
            skills_with: Vec::new(),
        };
        let hidden = |text: &str| {
            for value in all_secrets {
                assert!(!text.contains(value));
            }
        };
        for view in [
            host.open_read_view(&inst).unwrap(),
            host.open_read_view(&inst)
                .unwrap()
                .with_uncertain(&desk.d.home),
        ] {
            let bytes = view.read(&path).unwrap().unwrap();
            let text = std::str::from_utf8(&bytes).unwrap();
            hidden(text);
            let ledger = view.ledger();
            for slot in ["/http_headers/X-Other", "/env/CUSTOM_VAR", "/url?x"] {
                let rec = ledger
                    .records()
                    .iter()
                    .find(|r| r.pointer.ends_with(slot))
                    .unwrap();
                assert!(text.contains(&format!("${{secret:{}}}", rec.handle.0)));
            }
        }

        // Cover real service responses, including refusals on a hand-edited
        // release. No raw value may enter a confirmation or a library change.
        let head = desk.d.head();
        let before = desk.text(CONFIG);
        for (method, params) in [
            ("local.plan", json!({"target":"codex/work"})),
            ("local.status", json!({})),
            (
                "import.batch_preview",
                json!({"sources":[{"agent":"codex","root":"~/.codex"}]}),
            ),
        ] {
            let result = desk.call(method, params);
            hidden(&format!("{result:?}"));
            if edited && method == "local.plan" {
                assert_eq!(result.unwrap_err().code, "external_change");
            } else {
                assert!(result.is_ok(), "{method}: {result:?}");
            }
        }
        for id in ["kept-hdr", "kept-env", "kept-url"] {
            let params = json!({"target":"codex/work","path":path,"locator":format!("/mcp_servers/{id}"),"action":"reclaim"});
            for method in ["local.reclaim_preview", "local.reclaim"] {
                let result = desk.call(method, params.clone());
                hidden(&format!("{result:?}"));
                assert!(result.is_err(), "{method} accepted {id}");
            }
        }
        hidden(&format!("{:?}", desk.asked()));
        assert_eq!(desk.d.head(), head);
        assert_eq!(desk.text(CONFIG), before);
    };
    check(false);
    fs::write(
        &path,
        desk.text(CONFIG)
            .replace("--quiet", "--stdio")
            .replace("hdr.paper.invalid/mcp", "hdr.paper.invalid/mcp2")
            .replace("url.paper.invalid/mcp", "url.paper.invalid/mcp2"),
    )
    .unwrap();
    check(true);
}

/// Choosing `"plain"` explicitly confirms with "会明文进库" (still hiding values), stores the
/// plain values, and a second import of the exact same content does NOT re-ask.
#[test]
fn plain_choice_confirms_and_second_import_does_not_reask() {
    let desk = solo();
    let path = desk.d.home.join(CONFIG);
    let hdr_val = "fictional-plain-hdr-1122";
    let env_val = "fictional-plain-env-3344";
    let url_val = "fictional-plain-url-5566";
    let arg_val = "fictional-plain-arg-7788";
    let own = format!(
        "{}\n\
         [mcp_servers.kept-hdr]\n\
         url = \"https://kept.paper.invalid/mcp\"\n\
         [mcp_servers.kept-hdr.http_headers]\n\
         X-Other = \"{hdr_val}\"\n\n\
         [mcp_servers.kept-env]\n\
         command = \"fold-mcp\"\n\
         args = [\"--quiet\"]\n\
         [mcp_servers.kept-env.env]\n\
         CUSTOM_VAR = \"{env_val}\"\n\n\
         [mcp_servers.kept-url]\n\
         url = \"https://kept.paper.invalid/mcp?x={url_val}\"\n\n\
         [mcp_servers.kept-args]\n\
         command = \"fold-mcp\"\n\
         args = [\"--other={arg_val}\"]\n",
        desk.text(CONFIG)
    );
    fs::write(&path, &own).unwrap();

    let mut params = json!({ "sources": [{"agent": "codex", "root": "~/.codex"}] });
    let found = desk.ok("import.batch_preview", params.clone());
    let mut choices = json!({});
    for id in ["kept-hdr", "kept-env", "kept-url", "kept-args"] {
        let row = find_item(&found, id);
        let mut secrets = json!({});
        for f in row["secrets"].as_array().unwrap() {
            assert_eq!(f["uncertain"], true);
            secrets[f["key"].as_str().unwrap()] = json!("plain");
        }
        choices[row["key"].as_str().unwrap()] = json!({
            "id": id,
            "set": "solo",
            "encrypt": false,
            "secrets": secrets
        });
    }
    params["choices"] = choices;
    let preview = desk.ok("import.batch_preview", params.clone());
    let preview_str = serde_json::to_string(&preview).unwrap();
    for val in [hdr_val, env_val, url_val, arg_val] {
        assert!(!preview_str.contains(val), "leaked {val} into preview");
    }

    params["preview"] = preview["digest"].clone();
    desk.asked();
    let done = desk.ok("import.batch_commit", params);
    assert_eq!(done["published"], true, "{done}");

    let asked = desk.asked();
    assert_eq!(asked.len(), 1);
    let summary = asked[0].summary.join("\n");
    for val in [hdr_val, env_val, url_val, arg_val] {
        assert!(!summary.contains(val), "leaked {val} into confirmation");
    }
    for expected in [
        "kept-hdr",
        "/http_headers/X-Other",
        "kept-env",
        "/env/CUSTOM_VAR",
        "kept-url",
        "/url?x",
        "kept-args",
        "第 1 个参数",
        "已选照旧明文，会明文进库",
    ] {
        assert!(
            summary.contains(expected),
            "missing {expected} in {summary}"
        );
    }

    assert!(fs::read_to_string(desk.d.root().join("mcp/kept-hdr.toml"))
        .unwrap()
        .contains(hdr_val));
    assert!(fs::read_to_string(desk.d.root().join("mcp/kept-env.toml"))
        .unwrap()
        .contains(env_val));
    assert!(fs::read_to_string(desk.d.root().join("mcp/kept-url.toml"))
        .unwrap()
        .contains(url_val));
    assert!(fs::read_to_string(desk.d.root().join("mcp/kept-args.toml"))
        .unwrap()
        .contains(arg_val));

    // Second import of identical native content: none re-asked, all in `existing` as `same`.
    let again = desk.ok(
        "import.batch_preview",
        json!({ "sources": [{"agent": "codex", "root": "~/.codex"}] }),
    );
    for id in ["kept-hdr", "kept-env", "kept-url", "kept-args"] {
        assert!(
            !again["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["id"] == id),
            "{id} re-asked on second import: {again:#}"
        );
        let held = again["existing"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == id)
            .unwrap_or_else(|| panic!("{id} missing from existing: {again:#}"));
        assert_eq!(held["compared"], "same", "{held:#}");
    }

    // Editing one plain header value in native config makes only that connection reappear.
    fs::write(&path, own.replace(hdr_val, "fictional-plain-hdr-edited")).unwrap();
    let changed = desk.ok(
        "import.batch_preview",
        json!({ "sources": [{"agent": "codex", "root": "~/.codex"}] }),
    );
    assert!(changed["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == "kept-hdr"));
    for id in ["kept-env", "kept-url", "kept-args"] {
        assert!(changed["existing"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == id));
    }
}

/// Mixing encrypted and plain on the same connection works, blocks reusing an encrypted value
/// in plain text on the same connection, and does not re-ask on second import.
#[test]
fn mixed_encrypted_and_plain_fields_work_and_do_not_reask() {
    let desk = solo();
    let path = desk.d.home.join(CONFIG);
    let enc_val = "fictional-mix-encrypted-11223344";
    let plain_val = "fictional-mix-plain-55667788";
    let own = format!(
        "{}\n\
         [mcp_servers.mixed]\n\
         url = \"https://mixed.paper.invalid/mcp?x={enc_val}&y={plain_val}\"\n\
         [mcp_servers.mixed.http_headers]\n\
         Authorization = \"Bearer {PRIVATE}\"\n\
         X-Enc = \"{enc_val}\"\n\
         X-Plain = \"{plain_val}\"\n",
        desk.text(CONFIG)
    );
    fs::write(&path, &own).unwrap();

    let mut params = json!({ "sources": [{"agent": "codex", "root": "~/.codex"}] });
    let found = desk.ok("import.batch_preview", params.clone());
    let row = find_item(&found, "mixed");
    let fields = row["secrets"].as_array().unwrap();
    assert_eq!(fields.len(), 5, "{fields:#?}");
    let key_of = |name: &str| {
        fields
            .iter()
            .find(|f| f["field"] == name)
            .unwrap_or_else(|| panic!("missing {name} in {fields:#?}"))["key"]
            .as_str()
            .unwrap()
            .to_owned()
    };

    // Contradictory choice: encrypting X-Enc while keeping ?x (same value!) plain is blocked.
    let mut conflict = params.clone();
    conflict["choices"] = json!({
        row["key"].as_str().unwrap(): {
            "id": "mixed",
            "set": "solo",
            "encrypt": false,
            "secrets": {
                key_of("/http_headers/Authorization"): "encrypted",
                key_of("/http_headers/X-Enc"): "encrypted",
                key_of("/http_headers/X-Plain"): "plain",
                key_of("/url?x"): "plain",
                key_of("/url?y"): "plain",
            }
        }
    });
    let err = desk.call("import.batch_preview", conflict).unwrap_err();
    assert_eq!(err.code, "blocked", "{err}");

    // Consistent mix: Authorization, X-Enc, ?x encrypted; X-Plain, ?y plain.
    params["choices"] = json!({
        row["key"].as_str().unwrap(): {
            "id": "mixed",
            "set": "solo",
            "encrypt": false,
            "secrets": {
                key_of("/http_headers/Authorization"): "encrypted",
                key_of("/http_headers/X-Enc"): "encrypted",
                key_of("/http_headers/X-Plain"): "plain",
                key_of("/url?x"): "encrypted",
                key_of("/url?y"): "plain",
            }
        }
    });
    let preview = desk.ok("import.batch_preview", params.clone());
    params["preview"] = preview["digest"].clone();
    let done = desk.ok("import.batch_commit", params);
    assert_eq!(done["published"], true, "{done}");

    let entry = fs::read_to_string(desk.d.root().join("mcp/mixed.toml")).unwrap();
    assert!(entry.contains(plain_val), "{entry}");
    assert!(!entry.contains(enc_val), "{entry}");
    assert!(!entry.contains(PRIVATE), "{entry}");

    let paths = desk.d.svc.env().paths();
    assert!(!contains_bytes(
        &git_all_objects(&paths.staging()),
        enc_val.as_bytes()
    ));
    assert!(!contains_bytes(
        &git_all_objects(&desk.d.remote()),
        enc_val.as_bytes()
    ));
    assert_absent_in_tree(
        paths.config_dir(),
        enc_val.as_bytes(),
        "local config & state",
    );

    // Second import does not re-ask.
    let again = desk.ok(
        "import.batch_preview",
        json!({ "sources": [{"agent": "codex", "root": "~/.codex"}] }),
    );
    assert!(!again["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == "mixed"));
    assert!(again["existing"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["id"] == "mixed" && e["compared"] == "except_secrets"));
}

/// Connections already stored in the library with plain custom headers/env/query/args are
/// rendered and applied normally without error or re-asking.
#[test]
fn existing_library_connection_with_plain_fields_is_unaffected() {
    let desk = solo();
    let conn = "\
transport = \"http\"\n\
url = \"https://already.paper.invalid/mcp?x=kept-plain\"\n\
\n\
[headers]\n\
X-Custom = \"already-in-library\"\n";
    desk.d.reviewed("mcp/already.toml", conn);
    desk.d.reviewed(
        "sets/solo.toml",
        "title = \"Solo\"\nmcp = [\"press\", \"already\"]\n",
    );
    let applied = desk.ok("local.apply", json!({ "target": "codex/work" }));
    assert!(applied["writes"].as_u64().unwrap_or(0) >= 1, "{applied}");
    let config = desk.text(CONFIG);
    assert!(
        config.contains("X-Custom = \"already-in-library\""),
        "{config}"
    );
    assert!(config.contains("?x=kept-plain"), "{config}");
    desk.settled(&CODEX);

    // Second import preview sees nothing new to ask about `already`.
    let again = desk.ok(
        "import.batch_preview",
        json!({ "sources": [{"agent": "codex", "root": "~/.codex"}] }),
    );
    assert!(!again["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == "already"));
}

/// Short hardcoded allowlist items are not asked; known secret patterns inside allowlisted names
/// are still caught as mandatory secrets.
#[test]
fn harmless_allowlist_is_not_asked_but_suspect_values_are_still_caught() {
    let desk = solo();
    let path = desk.d.home.join(CONFIG);
    let fake_gh = "ghp_0123456789abcdef0123456789abcdef0123";
    let own = format!(
        "{}\n\
         [mcp_servers.harmless-http]\n\
         url = \"https://safe.paper.invalid/mcp?format=json&lang=zh&locale=zh_CN&version=2\"\n\
         [mcp_servers.harmless-http.http_headers]\n\
         Accept = \"application/json\"\n\
         Accept-Encoding = \"gzip\"\n\
         Accept-Language = \"zh-CN\"\n\
         Content-Type = \"application/json\"\n\
         User-Agent = \"paper-client/1.0\"\n\n\
         [mcp_servers.harmless-cli]\n\
         command = \"fold-mcp\"\n\
         args = [\"-y\", \"--yes\", \"--quiet\"]\n\
         [mcp_servers.harmless-cli.env]\n\
         LANG = \"en_US.UTF-8\"\n\
         LC_ALL = \"en_US.UTF-8\"\n\
         LOG_LEVEL = \"info\"\n\
         NO_COLOR = \"1\"\n\
         NODE_ENV = \"production\"\n\
         RUST_LOG = \"warn\"\n\
         TZ = \"UTC\"\n\n\
         [mcp_servers.disguised]\n\
         url = \"https://safe.paper.invalid/mcp?format={fake_gh}\"\n\
         [mcp_servers.disguised.http_headers]\n\
         User-Agent = \"{fake_gh}\"\n",
        desk.text(CONFIG)
    );
    fs::write(&path, &own).unwrap();

    let mut params = json!({ "sources": [{"agent": "codex", "root": "~/.codex"}] });
    let found = desk.ok("import.batch_preview", params.clone());
    assert!(!serde_json::to_string(&found).unwrap().contains(fake_gh));

    let http = find_item(&found, "harmless-http");
    assert_eq!(http["secrets"], json!([]), "{http:#}");
    let cli = find_item(&found, "harmless-cli");
    assert_eq!(cli["secrets"], json!([]), "{cli:#}");

    let disguised = find_item(&found, "disguised");
    let d_fields = disguised["secrets"].as_array().unwrap();
    assert_eq!(d_fields.len(), 2, "{d_fields:#?}");
    for f in d_fields {
        assert!(f.get("uncertain").is_none(), "{f:#}");
        assert!(!f["options"].as_array().unwrap().contains(&json!("plain")));
    }

    // Both harmless connections import cleanly with empty `secrets`.
    params["choices"] = json!({
        http["key"].as_str().unwrap(): {
            "id": "harmless-http", "set": "solo", "encrypt": false, "secrets": {}
        },
        cli["key"].as_str().unwrap(): {
            "id": "harmless-cli", "set": "solo", "encrypt": false, "secrets": {}
        },
    });
    let preview = desk.ok("import.batch_preview", params.clone());
    params["preview"] = preview["digest"].clone();
    let done = desk.ok("import.batch_commit", params);
    assert_eq!(done["published"], true, "{done}");
}

/// MCP, Web, background, and non-interactive CLI callers can never choose or commit on behalf
/// of the user; every attempt returns `needs_local_confirmation` and writes nothing.
#[test]
fn non_interactive_callers_only_get_needs_local_confirmation() {
    let desk = solo();
    let path = desk.d.home.join(CONFIG);
    let own = format!(
        "{}\n\
         [mcp_servers.kept-hdr]\n\
         url = \"https://kept.paper.invalid/mcp\"\n\
         [mcp_servers.kept-hdr.http_headers]\n\
         X-Other = \"{PRIVATE}\"\n",
        desk.text(CONFIG)
    );
    fs::write(&path, &own).unwrap();

    let base = json!({ "sources": [{"agent": "codex", "root": "~/.codex"}] });
    let found = desk.ok("import.batch_preview", base.clone());
    let row = find_item(&found, "kept-hdr");
    let key = row["key"].as_str().unwrap();
    let secret_key = row["secrets"][0]["key"].as_str().unwrap();

    let head_before = desk.ok("sync.status", json!({}))["head"].clone();
    for choice in [
        json!({ "id": "kept-hdr", "set": "solo", "encrypt": false, "secrets": { secret_key: "plain" } }),
        json!({ "id": "kept-hdr", "set": "solo", "encrypt": false, "secrets": { secret_key: "encrypted" } }),
        json!({ "id": "kept-hdr", "set": "solo", "encrypt": false, "encrypt_all_secrets": true, "secrets": {} }),
    ] {
        let mut params = base.clone();
        params["choices"] = json!({ key: choice });
        let preview = desk.ok("import.batch_preview", params.clone());
        params["preview"] = preview["digest"].clone();

        for (label, caller) in [
            ("mcp", Caller::mcp(Policy::FULL)),
            ("web", Caller::web(Policy::FULL)),
            ("background", Caller::background(Policy::FULL)),
            ("cli_batch", Caller::cli_batch(Policy::FULL)),
        ] {
            let err = desk
                .d
                .svc
                .call(&caller, "import.batch_commit", params.clone())
                .unwrap_err();
            assert_eq!(
                err.code, "needs_local_confirmation",
                "caller {label}: {err}"
            );
        }
    }
    assert!(!desk.d.root().join("mcp/kept-hdr.toml").exists());
    assert_eq!(desk.ok("sync.status", json!({}))["head"], head_before);
}

/// Run unchanged against 5a7773ad as well. Neither an approved argument nor a neighbour
/// we do not own can turn another connection into a blocked one.
#[test]
fn ordinary_flags_in_existing_and_unmanaged_connections_leave_grants_alone() {
    let desk = solo();
    desk.d.reviewed("mcp/ordinary.toml",
        "transport = \"stdio\"\ncommand = \"fold-mcp\"\nargs = [\"--max-tokens\", \"4096\", \"--auth\", \"fold\"]\n");
    desk.d.reviewed(
        "sets/solo.toml",
        "title = \"Solo\"\nmcp = [\"press\", \"ordinary\"]\n",
    );
    desk.d.timed().unwrap();
    desk.accept_all();
    assert!(desk.text(CONFIG).contains("4096"));
    let clean = || {
        let status = desk.ok("local.status", json!({}));
        for target in status["targets"].as_array().unwrap() {
            for region in target["regions"].as_array().unwrap() {
                assert_eq!(region["status"], "clean", "{region}");
            }
        }
    };
    clean();
    let mine = "\n[mcp_servers.mine]\ncommand = \"mine\"\nargs = [\"--max-tokens\", \"1\", \"--auth\", \"fold\"]\n";
    fs::write(desk.d.home.join(CONFIG), desk.text(CONFIG) + mine).unwrap();
    clean();
    desk.release("codex/work", "press");
    desk.settled(&CODEX);
    assert!(desk.text(CONFIG).contains(mine.trim()));
    let preview = desk.ok(
        "import.batch_preview",
        json!({"sources":[{"agent":"codex", "root":"~/.codex"}]}),
    );
    assert_eq!(
        preview["skipped"]
            .as_array()
            .unwrap()
            .iter()
            .filter(
                |row| row["reason"] == "managed" && row["path"].as_str().unwrap().ends_with(CONFIG)
            )
            .count(),
        3
    );
    assert_eq!(preview["items"].as_array().unwrap().len(), 1);
    assert!(preview["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == "mine"));
}

const CANARY: &str = "tulip-anchor-ninety";

#[test]
fn positional_fields_are_private_and_block_only_their_own_connection() {
    // Not the text of the others: what a credential is copied to is refused as a whole.
    const PASSWORD: &str = "maple-harbor-sixty";
    let desk = solo();
    let source = json!({"sources":[{"agent":"codex","root":"~/.codex"}]});
    let url =
        format!("https://zz.paper.invalid/s/{CANARY}/mcp?lang=zh&{CANARY}&{CANARY}=&{CANARY}==");
    let args = [
        format!("-p{CANARY}"),
        format!("--pin:{CANARY}"),
        format!("-HX-Site: {CANARY}"),
        "-y".into(),
        CANARY.into(),
        "--yes".into(),
        CANARY.into(),
        "-m".into(),
        CANARY.into(),
        "--max-tokens".into(),
        "1".into(),
        "--max-tokens".into(),
        "4096".into(),
        "--auth".into(),
        "off".into(),
        "--no-auth".into(),
        "server".into(),
        "--auth".into(),
        "yes".into(),
        "--key-file".into(),
        "./certs/a.pem".into(),
    ];
    let body = format!(
        r#"
[mcp_servers.inline]
command = "fold-mcp --pin {CANARY}"
args = {args:?}
[mcp_servers.address]
url = "{url}"
[mcp_servers.login]
url = "https://bob:{PASSWORD}@db.paper.invalid/mcp"
[mcp_servers.host]
command = "fold-mcp"
args = ["--host", "postgres://bob:{PASSWORD}@db.paper.invalid/x"]
[mcp_servers.attached]
command = "fold-mcp"
args = ["-pghp_0123456789abcdef0123456789abcdef0123"]
"#
    );
    fs::write(desk.d.home.join(CONFIG), desk.text(CONFIG) + &body).unwrap();
    let check = |s: &str| {
        for needle in [
            CANARY,
            PASSWORD,
            "bob",
            "ghp_0123456789",
            "certs/a.pem",
            "--no-auth",
        ] {
            assert!(!s.contains(needle));
        }
    };
    let found = desk.ok("import.batch_preview", source.clone());
    check(&found.to_string());
    for (id, position) in [
        ("login", "用户名或密码"),
        ("host", "第 2 个参数"),
        ("attached", "第 1 个参数"),
    ] {
        let row = find_item(&found, id);
        assert_eq!(row["selectable"], false);
        let msg = row["warnings"].to_string();
        assert!(msg.contains(position) && msg.contains(id), "{msg}");
        let mut invalid = source.clone();
        invalid["choices"] = json!({row["key"].as_str().unwrap(): {"id":id, "set":"solo"}});
        let err = desk.call("import.batch_preview", invalid).unwrap_err();
        assert!(err.message.contains(id) && err.message.contains(position));
        check(&format!("{err:?}"));
    }
    let mut choices = json!({});
    for id in ["inline", "address"] {
        let row = find_item(&found, id);
        let fields = row["secrets"].as_array().unwrap();
        let positions: BTreeSet<_> = fields
            .iter()
            .map(|f| f["field"].as_str().unwrap().to_owned())
            .collect();
        let expected: BTreeSet<String> = if id == "inline" {
            (1..=args.len())
                .filter(|n| !matches!(n, 4 | 6))
                .map(|n| format!("第 {n} 个参数"))
                .chain(["启动命令".to_owned()])
                .collect()
        } else {
            [
                "网址路径第 1 段",
                "网址路径第 2 段",
                "网址第 2 个查询参数",
                "网址第 3 个查询参数",
                "网址第 4 个查询参数",
            ]
            .map(String::from)
            .into()
        };
        assert_eq!(positions, expected);
        let key = row["key"].as_str().unwrap();
        let mut missing = source.clone();
        missing["choices"] = json!({key: {"id":id, "set":"solo"}});
        let err = desk.call("import.batch_preview", missing).unwrap_err();
        check(&format!("{err:?}"));
        for position in positions {
            assert!(err.message.contains(&position));
        }
        assert!(!desk.d.root().join(format!("mcp/{id}.toml")).exists());
        let mut answers = json!({});
        for f in fields {
            assert_eq!(f["options"], json!(["plain"]));
            answers[f["key"].as_str().unwrap()] = json!("plain");
        }
        choices[key] = json!({"id":id,"set":"solo","secrets":answers});
    }
    let mut params = source.clone();
    params["choices"] = choices;
    let preview = desk.ok("import.batch_preview", params.clone());
    check(&preview.to_string());
    params["preview"] = preview["digest"].clone();
    desk.asked();
    let done = desk.ok("import.batch_commit", params);
    check(&done.to_string());
    assert_eq!(done["published"], true);
    let asked = desk.asked();
    check(&format!("{asked:?}"));
    let summary = asked[0].summary.join("\n");
    for label in [
        "启动命令",
        "第 1 个参数",
        "网址路径第 2 段",
        "网址第 2 个查询参数",
        "网址第 3 个查询参数",
        "网址第 4 个查询参数",
        "会明文进库",
    ] {
        assert!(summary.contains(label));
    }
    for id in ["login", "host", "attached"] {
        assert!(!desk.d.root().join(format!("mcp/{id}.toml")).exists());
    }
    let read = |id: &str| -> Value {
        toml::from_str(&fs::read_to_string(desk.d.root().join(format!("mcp/{id}.toml"))).unwrap())
            .unwrap()
    };
    assert_eq!(read("inline")["args"], json!(args));
    assert_eq!(
        read("inline")["command"],
        format!("fold-mcp --pin {CANARY}")
    );
    assert_eq!(read("address")["url"], url);
    let again = desk.ok("import.batch_preview", source);
    check(&again.to_string());
    for id in ["inline", "address"] {
        assert!(
            again["existing"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["id"] == id),
            "{again}"
        );
    }
}

#[test]
fn reclaim_refuses_unreviewed_native_values_before_confirmation() {
    let desk = solo();
    desk.d.reviewed(
        "mcp/zu.toml",
        "transport = \"http\"\nurl = \"https://zu.paper.invalid/mcp\"\n",
    );
    desk.d.reviewed(
        "mcp/zz.toml",
        "transport = \"stdio\"\ncommand = \"fold-mcp\"\nargs = [\"--pin\", \"1\"]\n",
    );
    desk.d.reviewed(
        "sets/solo.toml",
        "title = \"Solo\"\nmcp = [\"press\", \"zu\", \"zz\"]\n",
    );
    desk.d.timed().unwrap();
    desk.accept_all();
    let path = desk.d.home.join(CONFIG);
    let original = desk.text(CONFIG);
    desk.asked();
    for (id, before, after, position) in [
        (
            "zu",
            "zu.paper.invalid/mcp",
            format!("zu.paper.invalid/mcp?{CANARY}="),
            "网址第 1 个查询参数",
        ),
        (
            "zu",
            "zu.paper.invalid/mcp",
            format!("zu.paper.invalid/mcp?{CANARY}=="),
            "网址第 1 个查询参数",
        ),
        (
            "zu",
            "zu.paper.invalid/mcp",
            format!("zu.paper.invalid/mcp?x={CANARY}"),
            "/url?x",
        ),
        (
            "zu",
            "zu.paper.invalid/mcp",
            format!("zu.paper.invalid/{CANARY}"),
            "网址路径第 1 段",
        ),
        (
            "zz",
            "\"--pin\", \"1\"",
            format!("\"--pin\", \"{CANARY}\""),
            "第 2 个参数",
        ),
        (
            "zz",
            "fold-mcp",
            format!("fold-mcp --pin {CANARY}"),
            "启动命令",
        ),
    ] {
        let text = original.replace(before, &after);
        assert_ne!(text, original);
        fs::write(&path, text).unwrap();
        let params = json!({"target":"codex/work","path":path,"locator":format!("/mcp_servers/{id}"),"action":"reclaim"});
        for method in ["local.reclaim_preview", "local.reclaim"] {
            let err = desk.call(method, params.clone()).unwrap_err();
            assert!(!format!("{err:?}").contains(CANARY));
            assert!(
                err.message.contains(id)
                    && err.message.contains(position)
                    && err
                        .message
                        .contains("先选「不再管理这一处」，再到导入页换个名字导入"),
                "{err}"
            );
        }
        assert!(desk.asked().is_empty());
    }
    let paths = desk.d.svc.env().paths();
    for repo in [paths.staging().to_path_buf(), desk.d.remote()] {
        assert!(!contains_bytes(&git_all_objects(&repo), CANARY.as_bytes()));
    }
    assert_absent_in_tree(
        paths.config_dir(),
        CANARY.as_bytes(),
        "local config and logs",
    );
}

#[test]
fn home_paths_follow_the_device_on_import_restore_and_reclaim() {
    let a = Device::new();
    a.publish();
    fs::create_dir(a.home.join(".claude")).unwrap();
    let config = a.home.join(".claude.json");
    let server = |root: &str, folder: &str| {
        json!({
            "type":"stdio",
            "command": format!("{root}/bin/fold"),
            "args": ["--stdio", format!("{root}/{folder}"), format!("--dir={root}/notes")],
            "env": {"WORK_DIR": format!("{root}/{folder}")}
        })
    };
    let home = a.home.to_str().unwrap();
    let outside = format!("/Users/other/{CANARY}");
    let native = json!({"mcpServers":{
        "files":server(home, "papers"),
        "badarg":{"command":"fold","args":["--stdio",outside]},
        "badcmd":{"command":outside},
        "sibling":{"command":format!("{home}-other/bin/fold")},
        "parent":{"command":"fold","args":[format!("{home}/../elsewhere")]},
        "badenv":{"command":"fold","env":{"WORK_DIR":outside}}
    }});
    fs::write(&config, native.to_string()).unwrap();
    let source = json!({"sources":[{"agent":"claude-code","root":"~/.claude"}]});
    let found = a.call("import.batch_preview", source.clone()).unwrap();
    assert!(!found.to_string().contains(CANARY));
    for (id, field) in [
        ("badarg", "第 2 个参数"),
        ("badcmd", "启动命令"),
        ("sibling", "启动命令"),
        ("parent", "第 1 个参数"),
        ("badenv", "环境变量 WORK_DIR"),
    ] {
        let row = find_item(&found, id);
        assert_eq!(row["selectable"], false, "{row}");
        let warning = row["warnings"].to_string();
        assert!(
            warning.contains(id) && warning.contains(field) && warning.contains("主目录"),
            "{warning}"
        );
    }
    let row = find_item(&found, "files");
    assert_eq!(row["selectable"], true, "{row}");
    for label in [
        "启动命令",
        "第 2 个参数",
        "第 3 个参数",
        "环境变量 WORK_DIR",
    ] {
        assert!(
            row["warnings"].as_array().unwrap().iter().any(|w| {
                let w = w.as_str().unwrap();
                w.contains(label) && w.contains("${home}") && !w.contains(home)
            }),
            "{row}"
        );
    }
    let mut answers = json!({});
    for f in row["secrets"].as_array().unwrap() {
        answers[f["key"].as_str().unwrap()] = json!("plain");
    }
    let mut params = source.clone();
    params["choices"] =
        json!({row["key"].as_str().unwrap():{"id":"files","set":"common","secrets":answers}});
    params["preview"] = a.call("import.batch_preview", params.clone()).unwrap()["digest"].clone();
    a.call("import.batch_commit", params).unwrap();
    let stored = || -> Value {
        let bytes = a.s.show(&a.head(), "mcp/files.toml").unwrap().unwrap();
        toml::from_str(std::str::from_utf8(&bytes).unwrap()).unwrap()
    };
    let check = |actual: &Value, expected: Value| {
        for key in ["command", "args", "env"] {
            assert_eq!(actual[key], expected[key], "{key}");
        }
    };
    check(&stored(), server("${home}", "papers"));
    let again = a.call("import.batch_preview", source).unwrap();
    assert!(
        again["existing"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == "files"),
        "{again}"
    );
    let before = fs::read(&config).unwrap();
    a.call("local.apply", json!({})).unwrap();
    assert_eq!(fs::read(&config).unwrap(), before);
    let read = |d: &Device| -> Value {
        serde_json::from_slice(&fs::read(d.home.join(".claude.json")).unwrap()).unwrap()
    };
    check(&read(&a)["mcpServers"]["files"], server(home, "papers"));
    assert_eq!(a.call("local.apply", json!({})).unwrap()["writes"], 0);
    a.quiet();
    let b = Device::new();
    b.call(
        "repo.join",
        json!({"device":"bravo","repo":"~/library","remote":a.remote()}),
    )
    .unwrap();
    fs::create_dir(b.home.join(".claude")).unwrap();
    let switch = b
        .call("layout.preview_switch", json!({"layout":"default"}))
        .unwrap();
    b.call(
        "layout.select",
        json!({"layout":"default","plan":switch["digest"]}),
    )
    .unwrap();
    b.call("local.apply", json!({})).unwrap();
    assert_ne!(a.home, b.home);
    check(
        &read(&b)["mcpServers"]["files"],
        server(b.home.to_str().unwrap(), "papers"),
    );
    assert_eq!(b.call("local.apply", json!({})).unwrap()["writes"], 0);
    b.quiet();
    let mut changed = read(&a);
    let original = changed["mcpServers"]["files"].clone();
    let reclaim = json!({"target":"claude-code","path":config,"locator":"/mcpServers/files","action":"reclaim"});
    for (pointer, field) in [
        ("/args/1", "第 2 个参数"),
        ("/env/WORK_DIR", "环境变量 WORK_DIR"),
        ("/command", "启动命令"),
    ] {
        let files = &mut changed["mcpServers"]["files"];
        *files = original.clone();
        *files.pointer_mut(pointer).unwrap() = json!(outside);
        fs::write(&config, changed.to_string()).unwrap();
        for method in ["local.reclaim_preview", "local.reclaim"] {
            let err = a.call(method, reclaim.clone()).unwrap_err();
            assert!(
                err.message.contains("files")
                    && err.message.contains(field)
                    && err.message.contains("主目录"),
                "{err}"
            );
            assert!(!format!("{err:?}").contains(CANARY));
        }
    }
    let before = a.head();
    for (at, field, suffix) in [
        ("/args/1", "第 2 个参数", "b --pin "),
        ("/args/1", "第 2 个参数", "b:"),
        ("/args/1", "第 2 个参数", "b,password="),
        ("/env/WORK_DIR", "WORK_DIR", "b;pin="),
        ("/command", "启动命令", "bin/fold:"),
        ("/args/1", "第 2 个参数", "b'"),
    ] {
        let files = &mut changed["mcpServers"]["files"];
        *files = original.clone();
        *files.pointer_mut(at).unwrap() = json!(format!("{home}/{suffix}{CANARY}"));
        fs::write(&config, changed.to_string()).unwrap();
        for method in ["local.reclaim_preview", "local.reclaim"] {
            let err = a.call(method, reclaim.clone()).unwrap_err();
            assert!(
                err.message.contains("files")
                    && err.message.contains(field)
                    && err.message.contains("不再管理这一处"),
                "{err}"
            );
            assert!(!format!("{err:?}").contains(CANARY));
        }
        assert_eq!(a.head(), before);
    }
    for at in ["/args/1", "/command", "/env/WORK_DIR"] {
        let files = &mut changed["mcpServers"]["files"];
        *files = original.clone();
        *files.pointer_mut(at).unwrap() = json!("${home}/x");
        fs::write(&config, changed.to_string()).unwrap();
        let err = a
            .call("local.reclaim_preview", reclaim.clone())
            .unwrap_err();
        assert!(
            err.message.contains("占位符") && err.message.contains("files"),
            "{err}"
        );
    }
    let edited = server(home, "drafts");
    let files = &mut changed["mcpServers"]["files"];
    files["args"] = edited["args"].clone();
    files["env"] = edited["env"].clone();
    files["command"] = json!(format!("{home}/bin/new"));
    fs::write(&config, changed.to_string()).unwrap();
    let preview = a.call("local.reclaim_preview", reclaim.clone()).unwrap();
    assert!(
        preview["effects"].to_string().contains("${home}"),
        "{preview}"
    );
    a.call("local.reclaim", reclaim).unwrap();
    let mut expected = server("${home}", "drafts");
    expected["command"] = json!("${home}/bin/new");
    check(&stored(), expected);
    assert_eq!(read(&a), changed);
    for repo in [a.svc.env().paths().staging().to_path_buf(), a.remote()] {
        let all = git_all_objects(&repo);
        assert!(!contains_bytes(&all, home.as_bytes()) && !contains_bytes(&all, CANARY.as_bytes()));
    }
}

#[test]
fn native_placeholders_and_compound_paths_need_review_before_writing() {
    let a = Device::new();
    a.publish();
    fs::create_dir(a.home.join(".claude")).unwrap();
    let root = a.home.to_str().unwrap();
    let mut servers = json!({
        "good":{"type":"stdio","command":format!("{root}/bin/fold"),"args":[root,format!("{root}/notes")],"env":{"DIR":format!("{root}/notes")}},
        "mixed":{"type":"stdio","command":format!("{root}/bin/fold:{CANARY}"),
                 "args":[format!("{root}/b --pin {CANARY}"),format!("{root}/b:{CANARY}"),format!("{root}/b,password={CANARY}")],
                 "env":{"DIR":format!("{root}/b;pin={CANARY}"),"LANG":format!("{root}/x={CANARY}")}},
        "uppercase":{"command":"fold","args":["${HOME}/x","$HOME","~"],"env":{"DIR":"${HOME}"}}
    });
    let literals = [
        "${home}",
        "${home}/x",
        "a${home}b",
        "$${home}/x",
        r"\${home}/x",
        "${var:work}",
        "${secret:old}",
        "${secret:host-secret-1}",
        "${env:NAME}",
        "${skill_dir:fold}",
    ];
    for (i, raw) in literals.iter().enumerate() {
        servers[format!("literal{i}")] = json!({"command":raw,"args":[raw],"env":{"DIR":raw}});
    }
    let file = a.home.join(".claude.json");
    let original = json!({"mcpServers":servers}).to_string();
    fs::write(&file, &original).unwrap();
    let mut params = json!({"sources":[{"agent":"claude-code","root":"~/.claude"}]});
    let found = a.call("import.batch_preview", params.clone()).unwrap();
    assert!(!found.to_string().contains(CANARY));
    assert_eq!(find_item(&found, "uppercase")["selectable"], true);
    for i in 0..literals.len() {
        let id = format!("literal{i}");
        let row = find_item(&found, &id);
        assert_eq!(row["selectable"], false, "{row}");
        for field in ["启动命令", "第 1 个参数", "DIR"] {
            assert!(
                row["warnings"].as_array().unwrap().iter().any(|warning| {
                    let msg = warning.as_str().unwrap();
                    msg.contains(&id) && msg.contains(field) && msg.contains("占位符")
                }),
                "{row}"
            );
        }
    }
    let mixed = find_item(&found, "mixed");
    assert_eq!(mixed["selectable"], true, "{mixed}");
    let fields: BTreeSet<_> = mixed["secrets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["field"].as_str().unwrap())
        .collect();
    assert_eq!(
        fields,
        BTreeSet::from([
            "启动命令",
            "第 1 个参数",
            "第 2 个参数",
            "第 3 个参数",
            "/env/DIR",
            "/env/LANG"
        ])
    );
    let good = find_item(&found, "good");
    assert_eq!(good["secrets"], json!([]), "{good}");
    params["choices"] = json!({good["key"].as_str().unwrap():{"id":"good","set":"common"},
        mixed["key"].as_str().unwrap():{"id":"mixed","set":"common"}});
    let err = a.call("import.batch_preview", params.clone()).unwrap_err();
    assert!(err.message.contains("mixed") && !format!("{err:?}").contains(CANARY));
    params["choices"]
        .as_object_mut()
        .unwrap()
        .remove(mixed["key"].as_str().unwrap());
    params["preview"] = a.call("import.batch_preview", params.clone()).unwrap()["digest"].clone();
    a.call("import.batch_commit", params).unwrap();
    a.call("local.apply", json!({})).unwrap();
    assert_eq!(fs::read_to_string(file).unwrap(), original);
    assert!(!contains_bytes(
        &git_all_objects(&a.remote()),
        CANARY.as_bytes()
    ));
}

#[test]
fn cwd_follows_codex_and_bad_paths_only_block_their_connection() {
    let a = Device::new();
    a.publish();
    a.three_natives(["A", "B", "C"]);
    let config = a.home.join(CONFIG);
    let home = a.home.to_str().unwrap();
    let native = format!(
        r#"[mcp_servers.files]
command = "fold"
cwd = "{home}/proj"

[mcp_servers.other]
command = "fold"
cwd = "/Users/other/{CANARY}"

[mcp_servers.header]
url = "https://header.paper.invalid/mcp"
http_headers = {{ X-Dir = "{home}/proj" }}

[mcp_servers.address]
url = "https://addr.paper.invalid/home/mcp"

[mcp_servers.reserved]
command = "fold"
cwd = "${{home}}/proj"
"#
    );
    fs::write(&config, &native).unwrap();
    let mut params = json!({"sources":[{"agent":"codex","root":"~/.codex"}]});
    let found = a.call("import.batch_preview", params.clone()).unwrap();
    assert!(!found.to_string().contains(CANARY));
    for (id, field) in [
        ("other", "cwd"),
        ("header", "请求头"),
        ("address", "网址"),
        ("reserved", "占位符"),
    ] {
        let row = find_item(&found, id);
        assert_eq!(row["selectable"], false, "{row}");
        let msg = row["warnings"].to_string();
        assert!(msg.contains(id) && msg.contains(field), "{msg}");
        let mut bad = params.clone();
        bad["choices"] = json!({row["key"].as_str().unwrap():{"id":id,"set":"common"}});
        let err = a.call("import.batch_preview", bad).unwrap_err();
        assert!(
            err.message.contains(id)
                && err.message.contains(field)
                && !format!("{err:?}").contains(CANARY),
            "{err}"
        );
    }
    let row = find_item(&found, "files");
    assert_eq!(row["selectable"], true, "{row}");
    assert_eq!(row["secrets"], json!([]), "{row}");
    let warnings = row["warnings"].to_string();
    assert!(warnings.contains("cwd") && warnings.contains("${home}"));
    params["choices"] = json!({row["key"].as_str().unwrap():{"id":"files","set":"common"}});
    params["preview"] = a.call("import.batch_preview", params.clone()).unwrap()["digest"].clone();
    a.call("import.batch_commit", params).unwrap();
    let stored = || -> Value {
        toml::from_str(
            std::str::from_utf8(&a.s.show(&a.head(), "mcp/files.toml").unwrap().unwrap()).unwrap(),
        )
        .unwrap()
    };
    assert_eq!(stored()["cwd"], "${home}/proj");
    a.call("local.apply", json!({})).unwrap();
    assert_eq!(fs::read_to_string(&config).unwrap(), native);
    let b = Device::new();
    b.call(
        "repo.join",
        json!({"device":"bravo","repo":"~/library","remote":a.remote()}),
    )
    .unwrap();
    b.three_natives(["A", "B", "C"]);
    let switch = b
        .call("layout.preview_switch", json!({"layout":"default"}))
        .unwrap();
    b.call(
        "layout.select",
        json!({"layout":"default","plan":switch["digest"]}),
    )
    .unwrap();
    b.call("local.apply", json!({})).unwrap();
    let restored: Value =
        toml::from_str(&fs::read_to_string(b.home.join(CONFIG)).unwrap()).unwrap();
    assert_eq!(
        restored["mcp_servers"]["files"]["cwd"],
        json!(b.home.join("proj"))
    );
    assert_eq!(b.call("local.apply", json!({})).unwrap()["writes"], 0);
    let p =
        json!({"target":"codex","path":config,"locator":"/mcp_servers/files","action":"reclaim"});
    let edit =
        |dir: &str| fs::write(&config, native.replacen(&format!("{home}/proj"), dir, 1)).unwrap();
    edit(&format!("{home}/proj:{CANARY}"));
    let err = a.call("local.reclaim", p.clone()).unwrap_err();
    assert!(
        err.message.contains("cwd") && !format!("{err:?}").contains(CANARY),
        "{err}"
    );
    edit(&format!("{home}/docs"));
    a.call("local.reclaim", p).unwrap();
    assert_eq!(stored()["cwd"], "${home}/docs");
    assert!(!contains_bytes(
        &git_all_objects(&a.remote()),
        CANARY.as_bytes()
    ));
}

#[test]
fn overlapping_protected_values_identify_the_connection_without_exposing_the_value() {
    let a = Device::new();
    a.publish();
    fs::create_dir(a.home.join(".claude")).unwrap();
    let file = a.home.join(".claude.json");
    let params = json!({"sources":[{"agent":"claude-code","root":"~/.claude"}]});
    let original = a.head();
    for (name, route) in [("API_TOKEN", "encrypted"), ("CUSTOM", "encrypted")] {
        let servers = json!({
            "protected":{"command":"fold","env":{name:CANARY}},
            "duplicate":{"command":"fold","args":[CANARY]}
        });
        fs::write(&file, json!({"mcpServers":servers}).to_string()).unwrap();
        let preview = a.call("import.batch_preview", params.clone()).unwrap();
        let mut chosen = json!({});
        for (id, dest) in [("protected", route), ("duplicate", "plain")] {
            let row = find_item(&preview, id);
            chosen[row["key"].as_str().unwrap()] = json!({"id":id,"set":"common",
                "secrets":{row["secrets"][0]["key"].as_str().unwrap():dest}});
        }
        let mut request = params.clone();
        request["choices"] = chosen;
        let err = a.call("import.batch_preview", request).unwrap_err();
        assert!(
            err.message.contains("protected") && !format!("{err:?}").contains(CANARY),
            "{err}"
        );
    }
    // This value collides with a fixed metadata key in the final preview.
    fs::write(
        &file,
        json!({"mcpServers":{"metadata":{"command":"fold","env":{
            "API_TOKEN":"selectable", "API_KEY":"external", "OTHER_TOKEN":"encrypted", "SERVICE_PASSWORD":"x"
        }}}})
            .to_string(),
    )
    .unwrap();
    let found = a.call("import.batch_preview", params).unwrap();
    let row = find_item(&found, "metadata");
    assert_eq!(row["selectable"], true);
    assert!(row["secrets"][0].get("uncertain").is_none());
    assert_eq!(a.head(), original);
}

#[test]
fn hermes_cwd_uses_the_same_path_check_as_codex() {
    let a = Device::new();
    a.publish();
    a.three_natives(["A", "B", "C"]);
    let file = a.home.join(".hermes/config.yaml");
    let servers = json!({"mcp_servers":{
        "files":{"enabled":true, "command":"fold","cwd":a.home.join("project")},
        "foreign":{"command":"fold","cwd":format!("/Users/other/{CANARY}")}
    }});
    let original = serde_yaml::to_string(&servers).unwrap();
    fs::write(&file, &original).unwrap();
    let mut params = json!({"sources":[{"agent":"hermes","root":"~/.hermes"}]});
    let found = a.call("import.batch_preview", params.clone()).unwrap();
    let foreign = find_item(&found, "foreign");
    assert_eq!(foreign["selectable"], false);
    assert!(foreign["warnings"].to_string().contains("cwd") && !found.to_string().contains(CANARY));
    let row = find_item(&found, "files");
    assert_eq!(row["selectable"], true);
    params["choices"] = json!({row["key"].as_str().unwrap():{"id":"files","set":"common"}});
    params["preview"] = a.call("import.batch_preview", params.clone()).unwrap()["digest"].clone();
    a.call("import.batch_commit", params).unwrap();
    let stored: Value =
        toml::from_str(&fs::read_to_string(a.root().join("mcp/files.toml")).unwrap()).unwrap();
    assert_eq!(stored["cwd"], "${home}/project");
    a.call("local.apply", json!({})).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
}

#[test]
fn settings_with_sensitive_names_are_explicit_choices_and_do_not_block_other_servers() {
    let a = Device::new();
    a.publish();
    fs::create_dir(a.home.join(".claude")).unwrap();
    let path = a.home.join(".claude.json");
    let values = json!({"MCP_AUTH_ENABLED":"true","TOKENIZERS_PARALLELISM":"false","MAX_TOKENS":"4096","AUTH_MODE":"none"});
    let servers = json!({"flags":{"command":"fold","env":values}, "good":{"command":"fold"},
        "query":{"url":"https://paper.invalid/mcp?auth=false","headers":{"X-Auth-Enabled":"true"}}});
    fs::write(&path, json!({"mcpServers":servers}).to_string()).unwrap();
    let mut params = json!({"sources":[{"agent":"claude-code","root":"~/.claude"}]});
    let preview = a.call("import.batch_preview", params.clone()).unwrap();
    let mut choices = json!({});
    let mut shown = preview.clone();
    for (id, count) in [("good", 0), ("flags", 4), ("query", 2)] {
        let row = find_item(&preview, id);
        assert_eq!(row["selectable"], true, "{row}");
        let mut answers = json!({});
        for field in row["secrets"].as_array().into_iter().flatten() {
            assert_eq!(field["uncertain"], true, "{row}");
            assert!(field["options"]
                .as_array()
                .unwrap()
                .contains(&json!("encrypted")));
            answers[field["key"].as_str().unwrap()] = json!("plain");
        }
        assert_eq!(answers.as_object().unwrap().len(), count);
        choices[row["key"].as_str().unwrap()] = json!({"id":id,"set":"common","secrets":answers});
        params["choices"] = choices.clone();
        shown = a.call("import.batch_preview", params.clone()).unwrap();
    }
    params["preview"] = shown["digest"].clone();
    a.call("import.batch_commit", params).unwrap();
    let bytes = a.s.show(&a.head(), "mcp/flags.toml").unwrap().unwrap();
    let stored: Value = toml::from_str(std::str::from_utf8(&bytes).unwrap()).unwrap();
    assert_eq!(stored["env"], values);
    a.call("local.apply", json!({})).unwrap();
    assert_eq!(a.call("local.apply", json!({})).unwrap()["writes"], 0);
    a.quiet();
}

fn import_headers(desk: &Desk, set: &str, body: &str, ids: &[&str]) -> Value {
    let base = desk.text(CONFIG);
    fs::write(desk.d.home.join(CONFIG), format!("{base}\n{body}")).unwrap();
    let mut params = json!({"sources":[{"agent":"codex","root":"~/.codex"}]});
    let found = desk.ok("import.batch_preview", params.clone());
    let mut choices = json!({});
    for &id in ids {
        let row = find_item(&found, id);
        assert_eq!(row["selectable"], true, "{row}");
        let mut secrets = json!({});
        for f in row["secrets"].as_array().unwrap() {
            secrets[f["key"].as_str().unwrap()] = match f["field"].as_str().unwrap() {
                "/http_headers/X-Team" => json!("plain"),
                "/http_headers/Authorization" => json!("encrypted"),
                field => panic!("unexpected credential {field}"),
            };
        }
        choices[row["key"].as_str().unwrap()] =
            json!({"id":id,"set":set,"encrypt":false,"secrets":secrets});
    }
    params["choices"] = choices;
    params["preview"] = desk.ok("import.batch_preview", params.clone())["digest"].clone();
    assert_eq!(desk.ok("import.batch_commit", params)["published"], true);
    // Restore the pre-import file to exercise rendering from the library.
    fs::write(desk.d.home.join(CONFIG), base).unwrap();
    desk.ok("local.apply", json!({"target":"codex/work"}));
    desk.d.timed().unwrap();
    desk.accept_all();
    found
}

#[test]
fn bearer_variable_round_trips_and_invalid_names_only_block_their_row() {
    let desk = solo();
    let found = import_headers(
        &desk,
        "solo",
        r#"
[mcp_servers.paper]
url = "https://paper.invalid/mcp"
bearer_token_env_var = "PAPER_TOKEN"
http_headers = { X-Team = "blue" }
[mcp_servers.invalid]
url = "https://bad.paper.invalid/mcp"
bearer_token_env_var = "bad-name"
[mcp_servers.conflicting]
url = "https://conflict.paper.invalid/mcp"
bearer_token_env_var = "OTHER_TOKEN"
http_headers = { authorization = "Bearer tulip-anchor" }
[mcp_servers.numeric]
url = "https://numeric.paper.invalid/mcp"
bearer_token_env_var = 12
[mcp_servers.other]
url = "https://other.paper.invalid/mcp"
"#,
        &["paper", "other"],
    );
    for id in ["invalid", "numeric", "conflicting"] {
        let invalid = find_item(&found, id);
        assert_eq!(invalid["selectable"], false);
        assert!(invalid["warnings"]
            .to_string()
            .contains("bearer_token_env_var"));
    }
    let stored = fs::read_to_string(desk.d.root().join("mcp/paper.toml")).unwrap();
    assert!(stored.contains("Bearer ${env:PAPER_TOKEN}"), "{stored}");
    let native: toml_edit::DocumentMut = desk.text(CONFIG).parse().unwrap();
    let paper = &native["mcp_servers"]["paper"];
    assert_eq!(paper["bearer_token_env_var"].as_str(), Some("PAPER_TOKEN"));
    assert_eq!(paper["http_headers"]["X-Team"].as_str(), Some("blue"));
    assert!(paper["http_headers"].get("Authorization").is_none());
    assert!(native["mcp_servers"].get("other").is_some());
    assert_eq!(
        desk.ok("local.apply", json!({"target":"codex/work"}))["writes"],
        0
    );
}

#[test]
fn mixed_lifecycle_one_landing() {
    mixed_lifecycle(solo(), "solo", &[CONFIG], 1);
}

#[test]
fn mixed_lifecycle_shared_landings() {
    mixed_lifecycle(Desk::new(), "common", &FILES, SEVEN.len());
}

fn mixed_lifecycle(desk: Desk, set: &str, files: &[&str], count: usize) {
    // Exercise all three release states together. The fourth row has no secret.
    let ids = ["waiting", "released", "revoked", "ordinary"];
    let mut body = String::new();
    for id in ids {
        body.push_str(&format!("[mcp_servers.{id}]\nurl = \"https://{id}.paper.invalid/mcp\"\n[mcp_servers.{id}.http_headers]\nX-Team = \"alpha-room\"\n"));
        if id != "ordinary" {
            body.push_str(&format!("Authorization = \"Bearer tulip-anchor-{id}\"\n"));
        }
    }
    import_headers(&desk, set, &body, &ids);
    let check = |expected: &str| {
        let status = desk.ok("local.status", json!({}));
        for id in ids {
            let mut seen = 0;
            for t in status["targets"].as_array().unwrap() {
                for r in t["regions"].as_array().unwrap() {
                    if r["region"]["locator"]
                        .as_str()
                        .unwrap_or_default()
                        .ends_with(&format!("/{id}"))
                    {
                        assert_eq!(r["status"], expected, "{} {r}", t["target"]);
                        seen += 1;
                    }
                }
            }
            assert_eq!(seen, count, "{id}");
        }
    };
    check("clean");
    let list = desk.ok("secret.list", json!({}));
    let prepare = || {
        for entry in ["released", "revoked"] {
            let usage = list["uses"]
                .as_array()
                .unwrap()
                .iter()
                .find(|u| u["target"] == "codex/work" && u["entry"] == entry)
                .unwrap();
            let p = json!({"target":"codex/work","entry":entry,"id":usage["id"]});
            if !desk.text(CONFIG).contains(&format!("tulip-anchor-{entry}")) {
                desk.ok("secret.grant", p.clone());
            }
            assert!(desk.text(CONFIG).contains(&format!("tulip-anchor-{entry}")));
            if entry == "revoked" {
                desk.ok("secret.revoke", p);
            }
        }
        let native = desk.text(CONFIG);
        assert!(native.contains("tulip-anchor-released"));
        assert!(
            !native.contains("tulip-anchor-revoked") && !native.contains("tulip-anchor-waiting")
        );
        check("clean");
    };
    prepare();
    for id in ids {
        let path = format!("mcp/{id}.toml");
        let stored = fs::read_to_string(desk.d.root().join(&path)).unwrap();
        assert!(stored.contains("alpha-room") && !stored.contains("tulip-anchor"));
        desk.d
            .reviewed(&path, &stored.replace("alpha-room", "beta-room"));
    }
    desk.d.timed().unwrap();
    desk.accept_all();
    check("clean");
    for path in files {
        assert_eq!(
            desk.text(path).matches("beta-room").count(),
            ids.len(),
            "{path}"
        );
    }
    prepare();
    let path = format!("sets/{set}.toml");
    let mut doc: toml_edit::DocumentMut = fs::read_to_string(desk.d.root().join(&path))
        .unwrap()
        .parse()
        .unwrap();
    doc["mcp"]
        .as_array_mut()
        .unwrap()
        .retain(|v| !ids.contains(&v.as_str().unwrap()));
    desk.d.reviewed(&path, &doc.to_string());
    desk.d.timed().unwrap();
    check("remove");
    desk.accept_all();
    for path in files {
        for id in ids {
            assert!(
                !desk.text(path).contains(&format!("{id}.paper.invalid")),
                "{path} {id}"
            );
        }
    }
}

#[test]
fn renamed_query_permits_release_after_duplicate_is_resolved() {
    let desk = solo();
    let original = format!(
        "transport = \"http\"\nurl = \"https://query.paper.invalid/mcp?x=${{secret:{}}}&x=1\"\n",
        desk.press
    );
    desk.d.reviewed("mcp/query.toml", &original);
    desk.d.reviewed(
        "sets/solo.toml",
        "title = \"Solo\"\nmcp = [\"press\", \"query\"]\n",
    );
    desk.d.timed().unwrap();
    desk.accept_all();
    let p = json!({"target":"codex/work","id":desk.press,"entry":"query"});
    assert!(desk.call("secret.grant", p.clone()).is_err());
    assert!(!desk.text(CONFIG).contains(PRIVATE));
    desk.d
        .reviewed("mcp/query.toml", &original.replace("&x=1", "&y=1"));
    desk.d.timed().unwrap();
    desk.accept_all();
    desk.ok("secret.grant", p);
    assert!(desk.text(CONFIG).contains(&format!("?x={PRIVATE}&y=1")));
}

fn invalid_bare_names() -> Vec<String> {
    vec![
        ["ghp_", "abcdefghijklmnopqrstuvwxyz0123456789"].concat(),
        "Hunter2fictional9081".into(),
        "a3f5c2d17e9b4406c8d1f0a2b3c4d5e6f7a8b9c0".into(),
        ["sk_live_", "fictional51H8abcdEFGHijkl"].concat(),
        "tulipanchorvalue".into(),
        ["lin_api_", "fictionalQx7TbN2vKd81Zp"].concat(),
        "ABCDEF9081F2CD38".into(),
        "paper_token".into(),
        "ABCDEFGHIJKLMNOPQRSTU".into(),
        "_PAPER_TOKEN".into(),
        ["AKIA", "ABCD1234EFGH5678", "_TOKEN"].concat(),
    ]
}

#[test]
fn pasted_bearer_values_never_reach_the_batch_or_history() {
    let a = Device::new();
    a.publish();
    a.three_natives(["A", "B", "C"]);
    let bad = invalid_bare_names();
    let mut native = String::from("[mcp_servers.good]\nurl = 'https://paper.invalid/mcp'\n");
    for (i, value) in bad.iter().enumerate() {
        native.push_str(&format!("[mcp_servers.bad{i}]\nurl = 'https://paper.invalid/mcp'\nbearer_token_env_var = '{value}'\n"));
    }
    fs::write(a.home.join(CONFIG), native).unwrap();
    let mut params = json!({"sources":[{"agent":"codex","root":"~/.codex"}]});
    let found = a.call("import.batch_preview", params.clone()).unwrap();
    let mut outputs = found.to_string();
    for i in 0..bad.len() {
        let id = format!("bad{i}");
        let row = find_item(&found, &id);
        assert_eq!(row["selectable"], false);
        let warning = row["warnings"].to_string();
        assert!(
            warning.contains(&id)
                && warning.contains("bearer_token_env_var")
                && warning.contains("这里应填变量名，看着像填了值")
        );
        let mut forced = params.clone();
        forced["choices"] = json!({row["key"].as_str().unwrap():{"id":id,"set":"common"}});
        let err = a.call("import.batch_preview", forced).unwrap_err();
        outputs.push_str(&format!("{err:?}"));
    }
    let good = find_item(&found, "good");
    params["choices"] = json!({good["key"].as_str().unwrap():{"id":"good","set":"common"}});
    let preview = a.call("import.batch_preview", params.clone()).unwrap();
    outputs.push_str(&preview.to_string());
    params["preview"] = preview["digest"].clone();
    let person = Person::default();
    let caller = Caller::cli_interactive(Policy::FULL, Box::new(person.clone()));
    let done = a.svc.call(&caller, "import.batch_commit", params).unwrap();
    assert_eq!(done["published"], true);
    let asked = person.asked.lock().unwrap();
    assert!(!asked.is_empty());
    outputs.push_str(&format!("{done:?}{asked:?}"));
    let again = a
        .call(
            "import.batch_preview",
            json!({"sources":[{"agent":"codex","root":"~/.codex"}]}),
        )
        .unwrap();
    outputs.push_str(&again.to_string());
    assert!(a.root().join("mcp/good.toml").exists());
    let local = git_all_objects(&a.svc.env().paths().staging());
    let remote = git_all_objects(&a.remote());
    for (i, value) in bad.iter().enumerate() {
        assert_eq!(find_item(&again, &format!("bad{i}"))["selectable"], false);
        assert!(!a.root().join(format!("mcp/bad{i}.toml")).exists());
        assert!(!outputs.contains(value), "output leaked fixture {i}");
        assert_absent_in_tree(
            a.svc.env().paths().config_dir(),
            value.as_bytes(),
            "local state",
        );
        assert!(
            !contains_bytes(&local, value.as_bytes()) && !contains_bytes(&remote, value.as_bytes()),
            "history leaked fixture {i}"
        );
    }
}

#[test]
fn forwarded_variables_survive_import_and_render_in_all_three_agents() {
    let a = Device::new();
    a.publish();
    a.three_natives(["A", "B", "C"]);
    fs::write(
        a.home.join(CONFIG),
        r#"
[mcp_servers.zenv]
command = "fold"
env_vars = ["GITHUB_TOKEN"]
[mcp_servers.zhead]
url = "https://head.paper.invalid/mcp"
env_http_headers = { X-API-Key = "API_KEY", Authorization = "API_AUTH" }
[mcp_servers.zbearer]
url = "https://auth.paper.invalid/mcp"
bearer_token_env_var = "PAPER_2_TOKEN"
[mcp_servers.badenv]
command = "fold"
env_vars = ["paper_token"]
[mcp_servers.badhead]
url = "https://head.paper.invalid/mcp"
env_http_headers = { X-API-Key = "paper_token" }
[mcp_servers.badboth]
url = "https://head.paper.invalid/mcp"
env_http_headers = { Authorization = "API_AUTH" }
bearer_token_env_var = "PAPER_TOKEN"
"#,
    )
    .unwrap();
    // Explicit aliases, lower-case references and defaults are allowed.
    // Exercise the same rejection paths with a recognized credential in each.
    let pasted = ["ghp_", "abcdefghijklmnopqrstuvwxyz0123456789"].concat();
    let claude = json!({"mcpServers":{
        "cenv":{"command":"paper","env":{"GITHUB_TOKEN":"${GITHUB_TOKEN}"}},
        "ckey":{"type":"http","url":"https://key.paper.invalid/mcp","headers":{"X-API-Key":"${API_KEY}","Authorization":"Bearer ${PAPER_TOKEN}"}},
        "alias":{"command":"other","env":{"GITHUB_TOKEN":format!("${{{pasted}}}")}},
        "lower":{"command":"other","env":{"GITHUB_TOKEN":format!("${{paper_token:-{pasted}}}")}},
        "defaulted":{"url":"https://default.paper.invalid/mcp","headers":{"Authorization":format!("Bearer ${{PAPER_TOKEN:-Hunter2fictional9081 {pasted}}}")}}
    }});
    fs::write(a.home.join(ACCOUNT), claude.to_string()).unwrap();
    let mut p = json!({"sources":[{"agent":"codex","root":"~/.codex"},{"agent":"claude-code","root":"~/.claude"},{"agent":"hermes","root":"~/.hermes"}]});
    let found = a.call("import.batch_preview", p.clone()).unwrap();
    assert!(!found.to_string().contains("paper_token"));
    assert!(!found.to_string().contains("Hunter2fictional9081"));
    assert!(!found.to_string().contains(&pasted));
    for (id, field) in [
        ("badenv", "env_vars"),
        ("badhead", "env_http_headers"),
        ("badboth", "bearer_token_env_var"),
        ("alias", "env"),
        ("lower", "env"),
        ("defaulted", "headers"),
    ] {
        let row = find_item(&found, id);
        assert_eq!(row["selectable"], false, "{id}");
        assert!(row["warnings"].to_string().contains(field), "{id}");
    }
    let mut choices = json!({});
    for id in ["zenv", "zhead", "zbearer", "cenv", "ckey"] {
        let row = find_item(&found, id);
        assert_eq!(row["selectable"], true, "{row}");
        assert_eq!(row["secrets"], json!([]));
        choices[row["key"].as_str().unwrap()] = json!({"id":id,"set":"common"});
    }
    p["choices"] = choices;
    p["preview"] = a.call("import.batch_preview", p.clone()).unwrap()["digest"].clone();
    a.call("import.batch_commit", p).unwrap();
    let stored = |id: &str| -> Value {
        toml::from_str(&fs::read_to_string(a.root().join(format!("mcp/{id}.toml"))).unwrap())
            .unwrap()
    };
    for id in ["zenv", "cenv"] {
        assert_eq!(stored(id)["env"]["GITHUB_TOKEN"], "${env:GITHUB_TOKEN}");
    }
    for id in ["zhead", "ckey"] {
        assert_eq!(stored(id)["headers"]["X-API-Key"], "${env:API_KEY}");
    }
    assert_eq!(
        stored("zhead")["headers"]["Authorization"],
        "${env:API_AUTH}"
    );
    assert_eq!(
        stored("ckey")["headers"]["Authorization"],
        "Bearer ${env:PAPER_TOKEN}"
    );
    fs::remove_file(a.home.join(CONFIG)).unwrap();
    fs::remove_file(a.home.join(ACCOUNT)).unwrap();
    for target in ["claude-code", "codex", "hermes"] {
        a.call("local.apply", json!({"target":target})).unwrap();
        assert_eq!(
            a.call("local.apply", json!({"target":target})).unwrap()["writes"],
            0
        );
    }
    let read = |path: &str| fs::read_to_string(a.home.join(path)).unwrap();
    let codex: Value = toml::from_str(&read(CONFIG)).unwrap();
    let codex = &codex["mcp_servers"];
    let account: Value = serde_json::from_str(&read(ACCOUNT)).unwrap();
    let hermes: Value = serde_yaml::from_str(&read(".hermes/config.yaml")).unwrap();
    for id in ["zenv", "cenv"] {
        assert_eq!(codex[id]["env_vars"], json!(["GITHUB_TOKEN"]));
    }
    for id in ["zhead", "ckey"] {
        assert_eq!(codex[id]["env_http_headers"]["X-API-Key"], "API_KEY");
    }
    assert_eq!(
        codex["zhead"]["env_http_headers"]["Authorization"],
        "API_AUTH"
    );
    assert_eq!(codex["ckey"]["bearer_token_env_var"], "PAPER_TOKEN");
    assert_eq!(codex["zbearer"]["bearer_token_env_var"], "PAPER_2_TOKEN");
    for native in [&account["mcpServers"], &hermes["mcp_servers"]] {
        for id in ["zenv", "cenv"] {
            assert_eq!(native[id]["env"]["GITHUB_TOKEN"], "${GITHUB_TOKEN}");
        }
        for id in ["zhead", "ckey"] {
            assert_eq!(native[id]["headers"]["X-API-Key"], "${API_KEY}");
        }
        assert_eq!(native["zhead"]["headers"]["Authorization"], "${API_AUTH}");
        assert_eq!(
            native["ckey"]["headers"]["Authorization"],
            "Bearer ${PAPER_TOKEN}"
        );
        assert_eq!(
            native["zbearer"]["headers"]["Authorization"],
            "Bearer ${PAPER_2_TOKEN}"
        );
    }
}

#[test]
fn yc_pasted_codex_names_and_short_names_in_one_batch() {
    let d = Device::new();
    d.publish();
    d.three_natives(["A", "B", "C"]);
    let mut native = String::from(
        r#"
[mcp_servers.valid]
command = "fold"
env_vars = ["S3", "PROXY2", "ABCDEFGHIJ1", "http_proxy", "https_proxy", "no_proxy", "all_proxy", "ftp_proxy"]
[mcp_servers.auth]
url = "https://auth.paper.invalid/mcp"
bearer_token_env_var = "PROXY2"
env_http_headers = { X-Team = "S3" }
"#,
    );
    let mut bad = invalid_bare_names();
    bad.extend([
        "QX7TBN2VKD81ZPFICTIONAL9081HUNTER2TULIP".to_owned(),
        "A3F5C2D17E9B4406C8D1F0A2B3C4D5E6F7A8B9C0".to_owned(),
        "ABCDEFGHIJK1".to_owned(),
        "trace_id".to_owned(),
    ]);
    for (i, value) in bad.iter().enumerate() {
        native.push_str(&format!(
            r#"
[mcp_servers.list{i}]
command = "fold"
env_vars = ["HOME", "{value}"]
[mcp_servers.header{i}]
url = "https://test.paper.invalid/mcp"
env_http_headers = {{ X-Trace = "{value}" }}
[mcp_servers.bearer{i}]
url = "https://test.paper.invalid/mcp"
bearer_token_env_var = "{value}"
"#
        ));
    }
    fs::write(d.home.join(CONFIG), native).unwrap();
    let mut params = json!({"sources":[{"agent":"codex","root":"~/.codex"}]});
    let found = d.call("import.batch_preview", params.clone()).unwrap();
    for i in 0..bad.len() {
        for (prefix, key) in [
            ("list", "env_vars"),
            ("header", "env_http_headers"),
            ("bearer", "bearer_token_env_var"),
        ] {
            let row = find_item(&found, &format!("{prefix}{i}"));
            assert_eq!(row["selectable"], false);
            assert!(row["warnings"].to_string().contains(key));
        }
    }
    let mut choices = json!({});
    for id in ["valid", "auth"] {
        let row = find_item(&found, id);
        assert_eq!(row["secrets"], json!([]));
        choices[row["key"].as_str().unwrap()] = json!({"id":id,"set":"common"});
    }
    params["choices"] = choices;
    let preview = d.call("import.batch_preview", params.clone()).unwrap();
    params["preview"] = preview["digest"].clone();
    let person = Person::default();
    let caller = Caller::cli_interactive(Policy::FULL, Box::new(person.clone()));
    let done = d.svc.call(&caller, "import.batch_commit", params).unwrap();
    let output = format!("{found}{preview}{done}{:?}", person.asked.lock().unwrap());
    let local = git_all_objects(&d.svc.env().paths().staging());
    let remote = git_all_objects(&d.remote());
    for value in bad {
        assert!(!output.contains(&value));
        assert!(
            !contains_bytes(&local, value.as_bytes()) && !contains_bytes(&remote, value.as_bytes())
        );
        assert_absent_in_tree(d.svc.env().paths().config_dir(), value.as_bytes(), "state");
    }
}

#[test]
fn yd_batch_rejects_only_connections_the_library_cannot_store() {
    let d = Device::new();
    d.publish();
    d.three_natives(["A", "B", "C"]);
    let servers = json!({
        "basic":{"type":"http","url":"https://basic.paper.invalid/mcp","headers":{"Authorization":"Basic ${PAPER_BASIC}"}},
        "token":{"type":"http","url":"https://token.paper.invalid/mcp","headers":{"Authorization":"Token ${PAPER_TOKEN}"}},
        "duplicate":{"url":"https://dup.paper.invalid/mcp","headers":{"X-Team":"${TEAM}","x-team":"${OTHER}"}},
        "newline":{"command":"fold\nmore"},
        "good":{"url":"https://good.paper.invalid/mcp","headers":{"Authorization":"Bearer ${PAPER_AUTH}"}},
    });
    fs::write(
        d.home.join(ACCOUNT),
        json!({"mcpServers":servers}).to_string(),
    )
    .unwrap();
    let mut params = json!({"sources":[{"agent":"claude-code","root":"~/.claude"}]});
    let found = d.call("import.batch_preview", params.clone()).unwrap();
    for (id, reason) in [
        ("basic", "Basic"),
        ("token", "Token"),
        ("duplicate", "重复"),
        ("newline", "command"),
    ] {
        let row = find_item(&found, id);
        assert_eq!(row["selectable"], false, "{id}");
        let warning = row["warnings"].to_string();
        assert!(
            warning.contains(id) && warning.contains(reason),
            "{warning}"
        );
        if matches!(id, "basic" | "token") {
            assert!(warning.contains("Authorization") && warning.contains("不支持"));
        }
    }
    let good = find_item(&found, "good");
    assert_eq!(good["selectable"], true);
    params["choices"] = json!({good["key"].as_str().unwrap():{"id":"good","set":"common"}});
    let preview = d.call("import.batch_preview", params.clone()).unwrap();
    params["preview"] = preview["digest"].clone();
    let person = Person::default();
    let caller = Caller::cli_interactive(Policy::FULL, Box::new(person.clone()));
    let done = d.svc.call(&caller, "import.batch_commit", params).unwrap();
    assert_eq!(done["published"], true);
    let shown = format!("{found}{preview}{done}{:?}", person.asked.lock().unwrap());
    assert!(!shown.contains("PAPER_BASIC") && !shown.contains("PAPER_TOKEN"));
    assert!(fs::read_to_string(d.root().join("mcp/good.toml"))
        .unwrap()
        .contains("Bearer ${env:PAPER_AUTH}"));
    for id in ["basic", "token", "duplicate", "newline"] {
        assert!(!d.root().join(format!("mcp/{id}.toml")).exists());
    }
}

#[test]
fn yd_pasted_references_use_the_name_rule_only_at_intake() {
    let d = Device::new();
    d.publish();
    d.three_natives(["A", "B", "C"]);
    let bad = invalid_bare_names();
    // The same nine fixtures as the review. The first and fourth are
    // recognized formats. Only the second and third meet the new rule.
    let cases = [
        (bad[0].as_str(), true),
        (bad[1].as_str(), true),
        (bad[2].as_str(), true),
        (bad[3].as_str(), true),
        (bad[4].as_str(), false),
        (bad[5].as_str(), false),
        (bad[6].as_str(), false),
        ("QX7TBN2VKD81ZPFICTIONAL9081HUNTER2TULIP", false),
        ("A3F5C2D17E9B4406C8D1F0A2B3C4D5E6F7A8B9C0", false),
        ("abcdefghijklmno1", true),
        ("abcdefghijklmn1", false),
    ];
    let mut servers = json!({
        "forward":{"command":"fold","env":{"forwardexample123":"${forwardexample123}"}},
        "defaulted":{"command":"fold","env":{"LOG_LEVEL":"${LOG_LEVEL:-exampledefault123}"}},
        "pastedarg":{"command":"fold","args":[format!("${{{}}}",bad[1])]}
    });
    for (i, (value, _)) in cases.iter().enumerate() {
        let var = format!("${{{value}}}");
        servers[format!("env{i}")] = json!({"command":"fold","env":{"GITHUB_TOKEN":var}});
        servers[format!("header{i}")] =
            json!({"url":"https://h.paper.invalid/mcp","headers":{"X-API-Key":var}});
        servers[format!("bearer{i}")] = json!({"url":"https://b.paper.invalid/mcp","headers":{"Authorization":format!("Bearer {var}")}});
    }
    fs::write(
        d.home.join(ACCOUNT),
        json!({"mcpServers":servers}).to_string(),
    )
    .unwrap();
    let mut params = json!({"sources":[{"agent":"claude-code","root":"~/.claude"}]});
    let found = d.call("import.batch_preview", params.clone()).unwrap();
    let mut choices = json!({});
    let mut choose = |id: &str, blocked: bool| {
        let row = find_item(&found, id);
        assert_eq!(row["selectable"], !blocked, "{id}");
        if blocked {
            assert!(
                row["warnings"]
                    .to_string()
                    .contains("这里应填变量名，看着像填了值"),
                "{id}"
            );
        } else {
            assert_eq!(row["secrets"], json!([]), "{id}");
            choices[row["key"].as_str().unwrap()] = json!({"id":id,"set":"common"});
        }
    };
    for (i, (_, blocked)) in cases.iter().enumerate() {
        for field in ["env", "header", "bearer"] {
            choose(&format!("{field}{i}"), *blocked);
        }
    }
    choose("pastedarg", true);
    choose("forward", false);
    choose("defaulted", false);
    params["choices"] = choices;
    let preview = d.call("import.batch_preview", params.clone()).unwrap();
    params["preview"] = preview["digest"].clone();
    let person = Person::default();
    let caller = Caller::cli_interactive(Policy::FULL, Box::new(person.clone()));
    let done = d.svc.call(&caller, "import.batch_commit", params).unwrap();
    assert_eq!(done["published"], true);
    let shown = format!("{found}{preview}{done}{:?}", person.asked.lock().unwrap());
    let local = git_all_objects(&d.svc.env().paths().staging());
    let remote = git_all_objects(&d.remote());
    for (i, (value, blocked)) in cases.iter().enumerate() {
        if *blocked {
            assert!(!shown.contains(value), "output leaked fixture {i}");
            assert!(
                !contains_bytes(&local, value.as_bytes())
                    && !contains_bytes(&remote, value.as_bytes()),
                "history leaked fixture {i}"
            );
            assert_absent_in_tree(d.svc.env().paths().config_dir(), value.as_bytes(), "state");
        }
        for field in ["env", "header", "bearer"] {
            let path = d.root().join(format!("mcp/{field}{i}.toml"));
            assert_eq!(path.exists(), !*blocked);
            if !blocked {
                assert!(fs::read_to_string(path)
                    .unwrap()
                    .contains(&format!("${{env:{value}}}")));
            }
        }
    }
}

#[test]
fn codex_note_overlap_is_local_to_the_affected_page() {
    let shaped = format!("ghp_{}", "z".repeat(36));
    for (args, note, protected, source) in [
        (
            vec!["--auth", "none", "--auth-type", "basic"],
            "If none apply, keep it basic.\n".to_owned(),
            "",
            "",
        ),
        (
            vec!["--auth-type", "persistentkey"],
            "Keep persistentkey notes.\n".into(),
            "persistentkey",
            "alpha",
        ),
        (
            vec!["--password", "abc12x"],
            "A word abc12x here.\n".into(),
            "abc12x",
            "alpha",
        ),
        (
            vec!["--password", &shaped],
            format!("甲{shaped}乙\n"),
            shaped.as_str(),
            "shape",
        ),
        (
            vec!["--password", &shaped],
            format!("left{shaped}right\n"),
            shaped.as_str(),
            "shape",
        ),
        (
            vec!["--auth", "none"],
            format!("before{SECRET_HDR}after\n"),
            SECRET_HDR,
            "gamma",
        ),
        (
            vec!["--password", "abc12x"],
            "密码是abc12x，别外传。\n".into(),
            "abc12x",
            "alpha",
        ),
        (
            vec!["--password", "abc12x"],
            "deskabc12xpaper\n".into(),
            "abc12x",
            "alpha",
        ),
        (
            vec!["--auth", "none"],
            format!("甲{PRIVATE}乙\n"),
            PRIVATE,
            "beta",
        ),
        (
            vec!["--auth", "none"],
            format!("left{PRIVATE}right\n"),
            PRIVATE,
            "beta",
        ),
    ] {
        let d = Device::new();
        d.publish();
        setup_device(&d);
        d.put(
            ".local/lib/node_modules/@openai/codex/package.json",
            r#"{"name":"@openai/codex","version":"0.177.4"}"#,
            0o644,
        );
        d.put(".codex/AGENTS.md", &note, 0o644);
        d.put(CONFIG, &format!(
            "[mcp_servers.alpha]\ncommand=\"npx\"\nargs={}\n\
             [mcp_servers.beta]\ncommand=\"node\"\nenv={{PAPER_TOKEN={PRIVATE:?}}}\n\
             [mcp_servers.gamma]\nurl=\"https://paper.invalid/mcp\"\nhttp_headers={{Authorization={SECRET_HDR:?}}}\n",
            json!(args)),0o600);
        if protected == "abc12x" {
            let file = d.home.join(CONFIG);
            let text = fs::read_to_string(&file).unwrap();
            fs::write(file, text + "[mcp_servers.abc12x]\ncommand=\"example\"\n").unwrap();
        }
        let desk = Desk {
            d,
            person: Person::default(),
            press: String::new(),
            fold: String::new(),
            original: vec![],
            batch: Value::Null,
        };
        let mut request = json!({"sources":[{"agent":"codex","root":"~/.codex"}]});
        let preview = desk.ok("import.batch_preview", request.clone());
        let rows = preview["items"].as_array().unwrap();
        if protected == "abc12x" {
            let hidden = rows
                .iter()
                .find(|row| row["id"].as_str().is_some_and(|s| s.starts_with("hidden-")))
                .unwrap();
            assert_eq!(hidden["selectable"], false);
            assert!(hidden["warnings"].to_string().contains("跳过"));
        }
        let page = rows.iter().find(|r| r["kind"] == "note").unwrap();
        let deferred = source == "alpha";
        assert_eq!(page["selectable"], source.is_empty() || deferred, "{page}");
        if !source.is_empty() && !deferred {
            let warning = page["warnings"].to_string();
            assert!(
                warning.contains("笔记") && warning.contains("跳过"),
                "{page}"
            );
            if source != "shape" {
                assert!(warning.contains(source), "{page}");
            }
        }
        assert_eq!(
            find_item(&preview, "alpha")["selectable"],
            !deferred && source != "shape"
        );
        let mut choices = json!({});
        for row in rows.iter().filter(|r| r["selectable"] == true) {
            let mut answers = json!({});
            for field in row["secrets"].as_array().unwrap() {
                answers[field["key"].as_str().unwrap()] = if field["uncertain"] == true {
                    json!("plain")
                } else {
                    json!("encrypted")
                };
            }
            let id = if row["kind"] == "note" {
                "guide"
            } else {
                row["id"].as_str().unwrap()
            };
            choices[row["key"].as_str().unwrap()] =
                json!({"id":id,"set":"common","secrets":answers});
        }
        request["choices"] = choices;
        if deferred {
            let err = desk
                .call("import.batch_preview", request.clone())
                .unwrap_err();
            assert!(
                err.message.contains("alpha")
                    && err.message.contains("guide")
                    && !format!("{err:?}").contains(protected),
                "{err}"
            );
            request["choices"]
                .as_object_mut()
                .unwrap()
                .remove(page["key"].as_str().unwrap());
        }
        let chosen = desk.ok("import.batch_preview", request.clone());
        request["preview"] = chosen["digest"].clone();
        let result = desk.ok("import.batch_commit", request);
        let output = format!("{preview} {chosen} {result} {:?}", desk.asked());
        assert!(desk.d.root().join("mcp/beta.toml").is_file());
        assert!(desk.d.root().join("mcp/gamma.toml").is_file());
        assert!(!output.contains(PRIVATE) && !output.contains(SECRET_HDR));
        if source.is_empty() {
            assert_eq!(
                fs::read_to_string(desk.d.root().join("notes/guide.md")).unwrap(),
                note
            );
            assert!(desk.d.root().join("mcp/alpha.toml").is_file());
        } else {
            assert!(!desk.d.root().join("notes/guide.md").exists());
            assert!(!output.contains(protected));
            assert_absent_in_tree(&desk.d.root(), protected.as_bytes(), "library");
            assert!(!contains_bytes(
                &git_all_objects(&desk.d.svc.env().paths().staging()),
                protected.as_bytes()
            ));
        }
    }
}

#[test]
fn credentials_inside_arguments_cannot_be_copied_to_other_imports() {
    let value = "tulip-anchor-771";
    let encoded = "tulip%2Danchor-771";
    let user = "desk";
    let arguments = [
        json!([format!("--api-key={value}")]),
        json!(["run", "-e", format!("API_KEY={value}"), "paper-image"]),
        json!(["--header", format!("Authorization: Bearer {value}")]),
        json!([
            "--config",
            json!({"secret":"other-protected-key", "nested":[{"apiKey":value}]}).to_string()
        ]),
        json!([
            "-c",
            format!("API_KEY=other-protected-key node tool --password {value}")
        ]),
        json!([format!("https://paper.invalid/mcp?api_key={encoded}")]),
        json!([format!("https://{user}:{encoded}@paper.invalid/mcp")]),
    ];
    let sources = arguments.into_iter().map(|args| (format!("command=\"node\"\nargs={args}"), false)).chain([
        (format!("command=\"node\"\nenv={{DATABASE_URL=\"postgres://{user}:{encoded}@paper.invalid/main\"}}"), true),
        (format!("url=\"https://paper.invalid/mcp?api_key={encoded}\""), true),
        (format!("url=\"https://{user}:{encoded}@paper.invalid/mcp\""), false),
    ]);
    for (case, (source, encrypt)) in sources.enumerate() {
        let d = Device::new();
        d.publish();
        setup_device(&d);
        d.put(
            ".local/lib/node_modules/@openai/codex/package.json",
            r#"{"name":"@openai/codex","version":"0.177.4"}"#,
            0o644,
        );
        d.put(".codex/AGENTS.md", &format!("甲{value}乙\n"), 0o644);
        let copied = if source.contains(encoded) {
            encoded
        } else {
            value
        };
        d.put(
            ".codex/skills/duplicate/SKILL.md",
            &format!("---\nname: duplicate\ndescription: example\n---\nbefore{copied}after\n"),
            0o644,
        );
        d.put(
            CONFIG,
            &format!(
                "[mcp_servers.alpha]\n{source}\n\
             [mcp_servers.copy]\ncommand=\"node\"\nargs=[\"--label={value}\"]\n\
             [mcp_servers.pending]\ncommand=\"node\"\nenv={{OTHER=\"{value}\"}}\n\
             [mcp_servers.clean]\ncommand=\"node\"\n"
            ),
            0o600,
        );
        let desk = Desk {
            d,
            person: Person::default(),
            press: String::new(),
            fold: String::new(),
            original: vec![],
            batch: Value::Null,
        };
        let mut request = json!({"sources":[{"agent":"codex","root":"~/.codex"}]});
        let preview = desk.ok("import.batch_preview", request.clone());
        let rows = preview["items"].as_array().unwrap();
        let alpha = find_item(&preview, "alpha");
        assert_eq!(alpha["selectable"], encrypt, "{alpha}");
        for row in [
            rows.iter().find(|r| r["kind"] == "note").unwrap(),
            rows.iter().find(|r| r["kind"] == "skill").unwrap(),
            find_item(&preview, "copy"),
        ] {
            assert_eq!(row["selectable"], false, "case {case}: {row}");
            assert!(row["warnings"].to_string().contains("alpha"), "{row}");
            let mut forced = request.clone();
            forced["choices"] =
                json!({row["key"].as_str().unwrap():{"id":"unsafe","set":"common"}});
            let err = desk.call("import.batch_preview", forced).unwrap_err();
            assert!(err.message.contains("alpha"));
            assert!(!format!("{err:?}").contains(value) && !format!("{err:?}").contains(encoded));
        }
        // A private setting still has a valid encrypted destination. Only
        // choosing plain text should trip the final, cross-file byte scan.
        let pending = find_item(&preview, "pending");
        assert_eq!(pending["selectable"], true);
        let mut plain = request.clone();
        plain["choices"] = json!({pending["key"].as_str().unwrap():{
            "id":"pending","set":"common","secrets":{pending["secrets"][0]["key"].as_str().unwrap():"plain"}
        }});
        let err = desk.call("import.batch_preview", plain).unwrap_err();
        assert!(
            err.message.contains("alpha") && err.message.contains("pending"),
            "{err}"
        );
        assert!(!format!("{err:?}").contains(value));
        let clean = find_item(&preview, "clean");
        assert_eq!(clean["selectable"], true);
        request["choices"] = json!({clean["key"].as_str().unwrap():{"id":"clean","set":"common"}});
        if encrypt {
            request["choices"][alpha["key"].as_str().unwrap()] =
                json!({"id":"alpha","set":"common","encrypt_all_secrets":true});
        }
        let chosen = desk.ok("import.batch_preview", request.clone());
        request["preview"] = chosen["digest"].clone();
        let result = desk.ok("import.batch_commit", request);
        assert!(desk.d.root().join("mcp/clean.toml").is_file());
        assert_eq!(desk.d.root().join("mcp/alpha.toml").is_file(), encrypt);
        let output = format!("{preview} {chosen} {result} {:?}", desk.asked());
        let objects = git_all_objects(&desk.d.svc.env().paths().staging());
        for secret in [value, encoded, "other-protected-key"] {
            assert!(!output.contains(secret));
            assert_absent_in_tree(&desk.d.root(), secret.as_bytes(), "library");
            assert!(!contains_bytes(&objects, secret.as_bytes()));
        }
    }
}

#[test]
fn session_words_do_not_block_importing_codex_profiles() {
    for name in ["work", "personal", "persistent"] {
        let d = Device::new();
        d.publish();
        setup_device(&d);
        d.put(
            ".local/lib/node_modules/@openai/codex/package.json",
            r#"{"name":"@openai/codex","version":"0.177.4"}"#,
            0o644,
        );
        d.put(
            &format!(".codex/{name}.config.toml"),
            "model = \"paper\"\n",
            0o644,
        );
        let note = if name == "persistent" {
            "Keep persistent notes.\n"
        } else {
            "Keep notes.\n"
        };
        d.put(".codex/AGENTS.md", note, 0o644);
        d.put(
            CONFIG,
            &format!(
                "[mcp_servers.alpha]\ncommand=\"node\"\nargs=[\"--session\", {name:?}]\n\
             [mcp_servers.clean]\ncommand=\"node\"\n"
            ),
            0o600,
        );
        let desk = Desk {
            d,
            person: Person::default(),
            press: String::new(),
            fold: String::new(),
            original: vec![],
            batch: Value::Null,
        };
        let mut request = json!({"sources":[{"agent":"codex","root":"~/.codex"},
            {"agent":"codex","root":"~/.codex","native_profile":name}]});
        let preview = desk.ok("import.batch_preview", request.clone());
        assert_eq!(find_item(&preview, "alpha")["selectable"], false);
        let clean = find_item(&preview, "clean");
        let page = preview["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["kind"] == "note")
            .unwrap();
        assert_eq!(page["selectable"], true);
        request["choices"] = json!({
            page["key"].as_str().unwrap():{"id":"guide","set":"common"},
            clean["key"].as_str().unwrap():{"id":"clean","set":"common"}
        });
        let chosen = desk.ok("import.batch_preview", request.clone());
        request["preview"] = chosen["digest"].clone();
        desk.ok("import.batch_commit", request);
        assert_eq!(
            fs::read_to_string(desk.d.root().join("notes/guide.md")).unwrap(),
            note
        );
        assert!(desk.d.root().join("mcp/clean.toml").is_file());
        assert!(!desk.d.root().join("mcp/alpha.toml").exists());
    }
}

#[test]
fn url_passwords_and_queries_do_not_withhold_ordinary_words() {
    let d = Device::new();
    d.publish();
    setup_device(&d);
    d.put(
        ".local/lib/node_modules/@openai/codex/package.json",
        r#"{"name":"@openai/codex","version":"0.177.4"}"#,
        0o644,
    );
    for (word, blocked) in [
        ("postgres", false),
        ("password", false),
        ("tulip-anchor-771", true),
    ] {
        let auth = format!("postgres:{word}");
        let url = format!("postgresql://{auth}@localhost:5432/app");
        d.put(
            ".codex/AGENTS.md",
            &format!("Prefer {word} locally.\n"),
            0o644,
        );
        d.put(
            ".codex/skills/example/SKILL.md",
            &format!("---\nname: example\ndescription: example\n---\nUse {word} here.\n"),
            0o644,
        );
        for setting in [
            format!("env = {{ DATABASE_URL = {url:?} }}"),
            format!("args = [{url:?}]"),
            format!("args = [\"https://paper.invalid/mcp?api_key={word}\"]"),
        ] {
            d.put(CONFIG, &format!(
                "[mcp_servers.source]\ncommand = \"node\"\n{setting}\n\
                 [mcp_servers.postgres]\ncommand = \"npx\"\nargs = [\"-y\", \"server-postgres\"]\n\
                 [mcp_servers.vault]\ncommand = \"npx\"\nargs = [\"-y\", \"password-manager-mcp\"]\n"
            ), 0o600);
            let preview = d
                .call(
                    "import.batch_preview",
                    json!({"sources":[{"agent":"codex","root":"~/.codex"}]}),
                )
                .unwrap();
            assert!(!preview.to_string().contains(&url));
            for id in ["postgres", "vault"] {
                assert_eq!(find_item(&preview, id)["selectable"], true);
            }
            for kind in ["note", "skill"] {
                let row = preview["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|row| row["kind"] == kind)
                    .unwrap();
                assert_eq!(row["selectable"], !blocked, "{row}");
                if blocked {
                    assert!(row["warnings"].to_string().contains("source"));
                    assert!(!preview.to_string().contains(word));
                }
            }
        }
    }
}
