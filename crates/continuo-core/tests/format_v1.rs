use continuo_core::format_v1::{validate, Set, SkillMetadata};
use std::{fs, path::Path};
use tempfile::TempDir;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/format-v1");
const LOCAL: &str = include_str!("../../../fixtures/format-v1/local.toml");

fn sample() -> TempDir {
    fn copy(src: &Path, dst: &Path) {
        for entry in fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            let path = dst.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                fs::create_dir(&path).unwrap();
                copy(&entry.path(), &path);
            } else {
                assert!(entry.file_type().unwrap().is_file());
                fs::copy(entry.path(), path).unwrap();
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    copy(&Path::new(FIXTURES).join("sample-repo"), dir.path());
    dir
}

fn replace(root: &Path, path: &str, old: &str, new: &str) {
    let path = root.join(path);
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(old));
    fs::write(path, text.replacen(old, new, 1)).unwrap();
}

fn rejects(root: &Path, local: &str, path: &str, hint: &str) {
    let e = validate(root, Some(local)).unwrap_err();
    assert_eq!(e.code, "invalid_format_v1");
    assert!(e.message.contains(path) && e.message.contains(hint), "{e}");
}

#[test]
fn sample_expands_profiles_and_keeps_local_settings_separate() {
    let root = sample();
    let targets = validate(root.path(), Some(LOCAL)).unwrap();
    assert_eq!(
        targets["mini-daily"]
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        [
            "claude-personal",
            "claude-work",
            "codex",
            "codex/personal",
            "codex/work",
            "hermes-personal",
            "hermes-work"
        ]
    );
    assert_eq!(targets["air-light"].len(), 2);
    assert_eq!(validate(root.path(), None).unwrap(), targets);
    fs::write(root.path().join("local.toml"), LOCAL).unwrap();
    rejects(root.path(), LOCAL, "local.toml", "unexpected");
}

#[test]
fn rejects_broken_references_and_shapes_with_file_context() {
    for (file, old, new, hint) in [
        ("continuo.toml", "format = 1", "format = 2", "format 1"),
        (
            "continuo.toml",
            "\"common\"",
            "\"lost\"",
            "missing common set",
        ),
        ("sets/common.toml", "labels", "lost", "missing note lost"),
        ("sets/personal.toml", "manual", "extends", "不认识的字段"),
        ("sets/common.toml", "palette", "catalog", "requires when"),
        ("sets/common.toml", "folio", "lost", "missing skill"),
        (
            "sets/work.toml",
            "\"archive\",\n]\nonly = { mcp = { archive",
            "\"lost\",\n]\nonly = { mcp = { lost",
            "missing MCP",
        ),
        ("skills.d/folio.toml", "swatches", "lost", "requires"),
        ("skills.d/folio.toml", "requires", "needs", "不认识的字段"),
        (
            "notes/palette.md",
            "name: palette",
            "name: wrong",
            "第 2 行的 name",
        ),
        (
            "layouts/mini-daily.toml",
            "claude-work",
            "codex",
            "duplicate target",
        ),
        (
            "layouts/mini-daily.toml",
            "home = \"",
            "home = \"../",
            "home",
        ),
        (
            "layouts/mini-daily.toml",
            "work = \"work\"",
            "work = \"lost\"",
            "missing persona",
        ),
        (
            "layouts/air-light.toml",
            "install =",
            "set = \"work\"\ninstall =",
            "exclusive",
        ),
        ("mcp/archive.toml", "archive-pass", "lost", "不在知识库里"),
        (
            "mcp/archive.toml",
            "Bearer ${secret:archive-pass}",
            "literal",
            "Authorization",
        ),
        (
            "mcp/archive.toml",
            "invalid/mcp",
            "invalid/mcp?token=literal",
            "URL",
        ),
        (
            "secrets/manifest.toml",
            "generation = 1",
            "generation = 2",
            "generation",
        ),
        (
            "secrets/manifest.toml",
            "archive-pass",
            "recovery-key",
            "unexpected path",
        ),
        ("secrets/archive-pass.age", "BEGIN", "CHANGED", "digest"),
        (
            "vendor/swatches/lock.toml",
            "4fd7dc1342c2fe9f3b086068ae89b02a7b722ec4",
            "main",
            "invalid snapshot",
        ),
        (".gitattributes", "binary", "filter=unexpected", "attribute"),
    ] {
        let tmp = sample();
        replace(tmp.path(), file, old, new);
        let diagnostic = match file {
            // A person knows the note by its name.
            "notes/palette.md" => "笔记「palette」",
            _ if file.ends_with(".age") => "secrets/manifest.toml",
            _ => file,
        };
        rejects(tmp.path(), LOCAL, diagnostic, hint);
    }
}

#[test]
fn home_placeholder_and_crlf_note_are_portable() {
    let tmp = sample();
    let root = tmp.path();
    let layout = "layouts/day.toml";
    fs::write(
        root.join(layout),
        "[[targets]]\nid='desk'\nagent='demo'\nhome='${home}/desk'\n",
    )
    .unwrap();
    fs::write(root.join("notes/test.md"), "---\r\nname: test\r\n---").unwrap();
    assert!(validate(root, None).unwrap()["day"].contains("desk"));
    replace(root, layout, "${home}/desk", "${home}/../escape");
    rejects(root, LOCAL, layout, "home");
}

#[test]
fn minimal_repository_needs_only_a_header_and_common_set() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("sets")).unwrap();
    fs::copy(
        Path::new(FIXTURES).join("sample-repo/continuo.toml"),
        root.join("continuo.toml"),
    )
    .unwrap();
    fs::write(root.join("sets/common.toml"), "").unwrap();
    assert!(validate(root, None).unwrap().is_empty());
}

#[test]
fn portable_query_is_allowed_but_credentials_are_not_reported_verbatim() {
    let tmp = sample();
    let path = "mcp/archive.toml";
    let root = tmp.path();
    replace(root, path, "invalid/mcp", "invalid/mcp?locale=en");
    validate(root, None).unwrap();
    replace(root, path, "locale=en", "access_token=must-not-echo");
    let error = validate(root, None).unwrap_err();
    assert!(error.message.contains("URL"));
    assert!(!error.message.contains("must-not-echo"));
}

#[test]
fn local_only_takes_the_place_of_ciphertext() {
    let tmp = sample();
    let path = tmp.path().join("secrets/manifest.toml");
    fs::write(path, "local_only = [\"archive-pass\"]\n").unwrap();
    rejects(tmp.path(), LOCAL, "manifest.toml", "unlisted ciphertext");
    fs::remove_file(tmp.path().join("secrets/archive-pass.age")).unwrap();
    validate(tmp.path(), Some(LOCAL)).unwrap();
}

#[test]
fn rejects_stale_local_overrides_and_automatic_all() {
    let tmp = sample();
    for (from, to, hint) in [
        ("mini-daily", "missing", "missing layout"),
        ("hermes-personal", "missing", "unknown target"),
        ("text", "all", "auto_apply"),
    ] {
        rejects(tmp.path(), &LOCAL.replace(from, to), "local.toml", hint);
    }
}

#[test]
fn shared_profile_root_cannot_be_replaced_and_layout_cannot_supply_a_driver_command() {
    let tmp = sample();
    let root = tmp.path();
    let local = LOCAL.replace("# \"claude-personal\"", "\"codex\"");
    rejects(root, &local, "local.toml", "shared profile root");
    let file = "layouts/air-light.toml";
    let text = fs::read_to_string(root.join(file)).unwrap();
    fs::write(root.join(file), format!("{text}\n[[companions]]\nid = 'demo'\npath = '~/demo'\nremote = 'https://paper.invalid/demo.git'\ncommand = ['unexpected']\n")).unwrap();
    rejects(root, LOCAL, file, "不认识的字段");
}

#[test]
fn lock_and_snapshot_must_match_both_ways() {
    let tmp = sample();
    let root = tmp.path();
    let file = "vendor/swatches/default/references/pairs.md";
    fs::write(root.join(file), "changed").unwrap();
    rejects(root, LOCAL, "vendor/swatches/lock.toml", "digest");
    fs::remove_file(root.join("vendor/swatches/default/SKILL.md")).unwrap();
    rejects(root, LOCAL, "vendor/swatches/lock.toml", "SKILL.md");
    fs::remove_file(root.join("vendor/swatches/lock.toml")).unwrap();
    rejects(root, LOCAL, "vendor/swatches/default/", "missing matching");
}

#[cfg(unix)]
#[test]
fn executable_bit_counts_and_links_are_not_followed() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let tmp = sample();
    let root = tmp.path();
    let path = root.join("vendor/swatches/default/SKILL.md");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    rejects(root, LOCAL, "vendor/swatches/lock.toml", "digest");
    symlink("missing", root.join("notes/link.md")).unwrap();
    rejects(root, LOCAL, "notes/link.md", "symlink");
}

#[test]
fn nested_git_metadata_is_rejected_before_snapshot_checks() {
    let tmp = sample();
    let root = tmp.path();
    for dir in ["skills/folio/test", "vendor/swatches/default/test"] {
        fs::create_dir(root.join(dir)).unwrap();
        for name in [
            ".git",
            ".gitignore",
            ".gitattributes",
            ".gitmodules",
            ".lfsconfig",
            ".GitIgnore",
        ] {
            let path = format!("{dir}/{name}");
            fs::write(root.join(&path), "*.md filter=other").unwrap();
            rejects(root, LOCAL, &path, "nested Git metadata");
            fs::remove_file(root.join(&path)).unwrap();
        }
    }
}

#[test]
fn git_keeps_original_skill_bytes_and_disables_per_file_vendor_merges() {
    use std::process::Command;
    let tmp = sample();
    let root = tmp.path();
    let home = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(root)
            .env("HOME", home.path())
            .env("GIT_ASKPASS", "/usr/bin/true")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["-c", "core.hooksPath=/dev/null", "-c", "core.autocrlf=true"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    git(&["init", "-q"]);
    for path in [
        "skills/folio/SKILL.md",
        "vendor/swatches/default/SKILL.md",
        "vendor/swatches/lock.toml",
    ] {
        let bytes = b"first\r\nsecond\r\n";
        fs::write(root.join(path), bytes).unwrap();
        git(&["add", "--", path]);
        assert_eq!(git(&["show", &format!(":{path}")]), bytes);
        if path.starts_with("vendor/") {
            assert_eq!(
                git(&["check-attr", "merge", "--", path]),
                format!("{path}: merge: unset\n").as_bytes()
            );
        }
    }
}

#[test]
fn lock_belongs_to_one_skill_and_cannot_live_at_root() {
    let tmp = sample();
    let root = tmp.path();
    let lock = "vendor/swatches/lock.toml";
    replace(root, lock, "id = \"swatches\"", "id = \"other\"");
    rejects(root, LOCAL, lock, "invalid snapshot");
    fs::rename(root.join(lock), root.join("vendor.lock")).unwrap();
    rejects(root, LOCAL, "vendor.lock", "unexpected");
}

#[test]
fn a_lock_may_name_the_branch_it_follows() {
    let lock = "vendor/swatches/lock.toml";
    for branch in ["next", "release/2.x"] {
        let tmp = sample();
        let line = format!("branch = \"{branch}\"\ncommit = ");
        replace(tmp.path(), lock, "commit = ", &line);
        validate(tmp.path(), Some(LOCAL)).unwrap();
    }
    for branch in ["", "--upload-pack=x", "main~1", "refs/heads/main", "a:b"] {
        let tmp = sample();
        let line = format!("branch = \"{branch}\"\ncommit = ");
        replace(tmp.path(), lock, "commit = ", &line);
        rejects(tmp.path(), LOCAL, lock, "invalid snapshot");
    }
}

#[test]
fn canonical_lists_match_fixture_and_merge_concurrent_insertions() {
    for path in [
        "sets/common.toml",
        "sets/work.toml",
        "sets/personal.toml",
        "skills.d/folio.toml",
    ] {
        let text = fs::read_to_string(Path::new(FIXTURES).join("sample-repo").join(path)).unwrap();
        let actual = if path.starts_with("sets/") {
            toml::from_str::<Set>(&text)
                .unwrap()
                .canonical_toml()
                .unwrap()
        } else {
            toml::from_str::<SkillMetadata>(&text)
                .unwrap()
                .canonical_toml()
                .unwrap()
        };
        assert_eq!(actual, text);
    }
    let set = |text: &str| toml::from_str::<Set>(text).unwrap();
    let base = set("always=['a','z']");
    let left = set("always=['a','c','b','z']");
    let right = set("always=['a','d','z']");
    let merged = Set::merge(&base, &left, &right).unwrap();
    assert_eq!(merged.always, ["a", "c", "b", "d", "z"]);
    assert_eq!(
        Set::merge(&base, &right, &left).unwrap().always,
        merged.always
    );
    let removed = set("always=['a']");
    assert_eq!(
        Set::merge(&base, &removed, &right).unwrap().always,
        ["a", "d"]
    );
    let metadata = |text: &str| toml::from_str::<SkillMetadata>(text).unwrap();
    let merged = SkillMetadata::merge(
        &metadata(""),
        &metadata("requires=['ink']"),
        &metadata("requires=['paper']"),
    )
    .unwrap();
    assert_eq!(
        merged.canonical_toml().unwrap(),
        "requires = [\n  \"ink\",\n  \"paper\",\n]\n"
    );
}

#[test]
fn same_note_with_competing_modes_triggers_or_order_needs_resolution() {
    let set = |text: &str| toml::from_str::<Set>(text).unwrap();
    for (one, two) in [
        ("always=['a']", "manual=['a']"),
        (
            "on_demand=[{note='a',when='ink'}]",
            "on_demand=[{note='a',when='paper'}]",
        ),
        ("always=['b','a']", "always=['a','b']"),
    ] {
        assert!(Set::merge(&Set::default(), &set(one), &set(two)).is_err());
    }
}

#[test]
fn encrypted_note_requires_trigger_at_reference() {
    use sha2::{Digest, Sha256};
    let tmp = sample();
    let root = tmp.path();
    let data = fs::read(root.join("secrets/archive-pass.age")).unwrap();
    fs::remove_file(root.join("notes/palette.md")).unwrap();
    fs::write(root.join("notes/palette.md.age"), &data).unwrap();
    let manifest = "secrets/manifest.toml";
    let old = fs::read_to_string(root.join(manifest)).unwrap();
    fs::write(
        root.join(manifest),
        format!(
            "{old}\n[[files]]\npath='notes/palette.md.age'\ngeneration=1\nsha256='{:x}'\n",
            Sha256::digest(data)
        ),
    )
    .unwrap();
    let path = "sets/common.toml";
    rejects(root, LOCAL, path, "requires explicit when");
    replace(
        root,
        path,
        "note = \"palette\"",
        "note = \"palette\", when = 'print'",
    );
    validate(root, None).unwrap();
}

#[test]
fn format_dispatch_precedes_strict_schema_checks() {
    let tmp = sample();
    let root = tmp.path();
    let header = "continuo.toml";
    replace(root, header, "format = 1", "format = 2\nfuture = true");
    rejects(root, LOCAL, header, "unsupported format 2");
    replace(root, header, "format = 2", "format = 1");
    rejects(root, LOCAL, header, "不认识的字段");
}

#[test]
fn reserved_paths_reject_wrong_extensions_kinds_and_nesting() {
    let tmp = sample();
    let root = tmp.path();
    for path in [
        "adapters/run.sh",
        "adapters/bad/id.toml",
        "adapters/Bad.toml",
        "deleted/notes.toml",
        "deleted/unknown/a.toml",
        "deleted/sets/a/b.toml",
        "secrets/pending/test.json",
        "secrets/pending/Bad.toml",
        "secrets/pending/a/b.toml",
    ] {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "").unwrap();
        rejects(
            root,
            LOCAL,
            path,
            if path.starts_with("deleted/") {
                "deletion path"
            } else {
                "unexpected"
            },
        );
        fs::remove_file(file).unwrap();
    }
}

#[test]
fn only_envelope_depends_on_format_and_previous_is_a_content_digest() {
    let tmp = sample();
    let root = tmp.path();
    fs::create_dir(root.join("adapters")).unwrap();
    fs::create_dir_all(root.join("deleted/notes")).unwrap();
    let adapter = "adapters/paper.toml";
    let marker = "deleted/notes/memo.toml";
    fs::write(
        root.join(adapter),
        "id='paper'\nname='Paper'\napi=4\n[future]\nshape='new'",
    )
    .unwrap();
    fs::write(
        root.join(marker),
        format!("id='memo'\nprevious='{}'", "f".repeat(64)),
    )
    .unwrap();
    validate(root, None).unwrap();
    replace(root, marker, &"f".repeat(64), &"f".repeat(40));
    rejects(root, LOCAL, marker, "SHA-256");
    replace(root, adapter, "id='paper'", "id='other'");
    rejects(root, LOCAL, adapter, "adapter id");
}

#[test]
fn target_options_use_only_the_declared_agent_namespace() {
    let tmp = sample();
    let root = tmp.path();
    let layout = "layouts/air-light.toml";
    replace(
        root,
        layout,
        "install = \"copy\"",
        "install = \"copy\"\n[targets.x.codex]\noption = true",
    );
    validate(root, None).unwrap();
    replace(root, layout, "targets.x.codex", "targets.x.other");
    rejects(root, LOCAL, layout, "namespace");
}

#[test]
fn companion_remotes_reject_userinfo_without_echoing_credentials() {
    let tmp = sample();
    let root = tmp.path();
    let layout = "layouts/air-light.toml";
    let file = root.join(layout);
    let base = fs::read_to_string(&file).unwrap();
    let write = |remote: &str| {
        fs::write(
            &file,
            format!("{base}\n[[companions]]\nid='extra'\npath='~/extra'\nremote='{remote}'\n"),
        )
        .unwrap()
    };
    for remote in [
        "https://paper.invalid/demo.git",
        "git@paper.invalid:demo.git",
        "ssh://git@paper.invalid/demo.git",
    ] {
        write(remote);
        validate(root, None).unwrap();
    }
    for remote in [
        "https://do-not-echo@paper.invalid/demo.git",
        "https://user:do-not-echo@paper.invalid/demo.git",
        "ssh://git:do-not-echo@paper.invalid/demo.git",
        "https://paper.invalid/demo.git?token=do-not-echo",
    ] {
        write(remote);
        let err = validate(root, None).unwrap_err();
        assert!(err.message.contains(layout) && err.message.contains("companion remote"));
        assert!(!err.message.contains("do-not-echo"));
    }
}

#[test]
fn skill_binary_needs_current_digest_even_when_metadata_was_optional() {
    use sha2::{Digest, Sha256};
    let tmp = sample();
    let root = tmp.path();
    let path = "skills/folio/ink.bin";
    let metadata = "skills.d/folio.toml";
    fs::remove_file(root.join(metadata)).unwrap();
    let bytes = b"\0ink";
    fs::write(root.join(path), bytes).unwrap();
    rejects(root, LOCAL, path, "missing binary approval");
    fs::write(
        root.join(metadata),
        format!("[binary_sha256]\n'ink.bin'='{:x}'\n", Sha256::digest(bytes)),
    )
    .unwrap();
    validate(root, None).unwrap();
    fs::write(root.join(path), b"changed").unwrap();
    rejects(root, LOCAL, path, "binary approval digest mismatch");
}

#[test]
fn sensitive_url_query_values_must_be_whole_known_handles() {
    let tmp = sample();
    let root = tmp.path();
    let mcp = "mcp/archive.toml";
    replace(root, mcp, "invalid/mcp", "invalid/${secret:archive-pass}");
    rejects(root, LOCAL, mcp, "URL");
    replace(root, mcp, "invalid/${secret:archive-pass}", "invalid/mcp");
    replace(
        root,
        mcp,
        "invalid/mcp",
        "invalid/mcp?locale=en&api_key=${secret:archive-pass}",
    );
    validate(root, None).unwrap();
    let original = fs::read_to_string(root.join(mcp)).unwrap();
    for value in [
        "prefix-${secret:archive-pass}",
        "${secret:missing}",
        "${secret:archive-pass}#raw",
        "",
    ] {
        fs::write(
            root.join(mcp),
            original.replacen("${secret:archive-pass}", value, 1),
        )
        .unwrap();
        rejects(root, LOCAL, mcp, "URL");
    }
}
