//! A2 acceptance: declarative manifest framework, marked block transform and the Claude Code
//! manifest. Pure translation runs on `MemoryView`; file-system behaviour on temporary
//! directories through `ScopedView`. All configuration here is fictional.
use continuo_core::v2::{
    adapter::{self, first_party, manifest, transforms, transforms::marked},
    contract::{
        sha256_hex, Adapter, Capability, Changeset, Column, EffectKind, EntryKind, FileOp,
        Fragment, FragmentSource, HostEnv, ImportClass, ImportContent, Instance, Layer, LoadMode,
        MemoryView, NodeState, OwnedRegion, PathScope, PlanOp, ReadOnlyView, Receipt, ReceiptEntry,
        ResolvedNote, ResolvedSkill, ResolvedTarget, Resource, ScopedView, SkillInstall,
        SkipReason, Support, Tier,
    },
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const SAMPLES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/v2/adapter/first_party/claude-code/samples"
);

fn sample(name: &str) -> String {
    fs::read_to_string(Path::new(SAMPLES).join(name)).unwrap()
}

fn claude() -> Box<dyn Adapter> {
    adapter::builtin("claude-code").unwrap()
}

/// Write scope the host would pass to the materializer for a Claude Code root.
fn write_scope(home: &Path) -> Vec<PathScope> {
    claude().scope(&instance(home)).unwrap().write
}

fn instance(home: &Path) -> Instance {
    Instance {
        agent: "claude-code".into(),
        home: home.to_path_buf(),
        native_profile: None,
        version: Some("2.1.143".into()),
        read_only: false,
        skills_home: None,
        skills_with: Vec::new(),
    }
}

/// What `detect` finds; the host asks for the version afterwards.
fn detected(home: &Path) -> Instance {
    Instance {
        version: None,
        ..instance(home)
    }
}

fn note(id: &str, body: &str) -> ResolvedNote {
    ResolvedNote {
        id: id.into(),
        layer: Layer::Common,
        title: id.into(),
        body: body.into(),
        sha256: sha256_hex(body.as_bytes()),
    }
}

fn target(home: &Path, always: Vec<ResolvedNote>) -> ResolvedTarget {
    ResolvedTarget {
        layout: "desk".into(),
        id: "claude-desk".into(),
        agent: "claude-code".into(),
        home: home.to_path_buf(),
        native_profile: None,
        persona: None,
        install: SkillInstall::Symlink,
        always,
        on_demand: vec![],
        manual: vec![],
        skills: vec![],
        mcp: vec![],
        extension: Default::default(),
    }
}

fn sample_notes() -> Vec<ResolvedNote> {
    let notes: Vec<Value> = serde_json::from_str(&sample("notes.json")).unwrap();
    notes
        .iter()
        .map(|n| ResolvedNote {
            title: n["title"].as_str().unwrap().into(),
            ..note(n["id"].as_str().unwrap(), n["body"].as_str().unwrap())
        })
        .collect()
}

fn file_after(set: &Changeset) -> Vec<u8> {
    match set.changes[0].after.as_ref().unwrap() {
        NodeState::File { content, .. } => content.clone(),
        other => panic!("expected a file, got {other:?}"),
    }
}

/// Stand-in for the writer: bring every effective change onto disk.
fn write_changes(set: &Changeset) {
    for change in set.effective() {
        match &change.after {
            Some(NodeState::File { content, .. }) => fs::write(&change.path, content).unwrap(),
            None => fs::remove_file(&change.path).unwrap(),
            other => panic!("unexpected node {other:?}"),
        }
    }
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                stack.push(path.clone());
                out.insert(path, b"<dir>".to_vec());
            } else if meta.file_type().is_symlink() {
                out.insert(
                    path.clone(),
                    fs::read_link(&path)
                        .unwrap()
                        .into_os_string()
                        .into_encoded_bytes(),
                );
            } else {
                out.insert(path.clone(), fs::read(&path).unwrap());
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// marked block transform

#[test]
fn marked_extract_finds_one_block_and_refuses_broken_markers() {
    let (s, e) = (marked::START, marked::END);
    assert_eq!(marked::extract("plain\n", s, e).unwrap(), None);
    assert_eq!(marked::extract("", s, e).unwrap(), None);
    let text = format!("a\n{s}\nbody\n{e}\nz\n");
    assert_eq!(
        marked::extract(&text, s, e).unwrap().as_deref(),
        Some("body\n")
    );
    // Empty block, CRLF lines and indented markers.
    assert_eq!(
        marked::extract(&format!("{s}\n{e}"), s, e)
            .unwrap()
            .as_deref(),
        Some("")
    );
    assert_eq!(
        marked::extract(&format!("x\r\n  {s}\r\nb\r\n{e}\r\n"), s, e)
            .unwrap()
            .as_deref(),
        Some("b\r\n")
    );
    // A marker inside other text is ordinary text.
    assert_eq!(
        marked::extract(&format!("see `{s}` and {e} here\n"), s, e).unwrap(),
        None
    );
    for broken in [
        format!("{s}\nx\n"),
        format!("x\n{e}\n"),
        format!("{e}\nx\n{s}\n"),
        format!("{s}\n{s}\nx\n{e}\n"),
        format!("{s}\nx\n{e}\n{e}\n"),
        format!("{s}\na\n{e}\n{s}\nb\n{e}\n"),
    ] {
        assert_eq!(
            marked::extract(&broken, s, e).unwrap_err().code,
            "blocked",
            "{broken:?}"
        );
        assert_eq!(
            marked::splice(Some(&broken), s, e, Some("new"))
                .unwrap_err()
                .code,
            "blocked"
        );
    }
    for (bad_s, bad_e) in [("", e), (s, s), ("a\nb", e), (" x", e)] {
        assert_eq!(
            marked::extract("x", bad_s, bad_e).unwrap_err().code,
            "invalid_params"
        );
    }
}

#[test]
fn marked_splice_changes_only_the_block() {
    let (s, e) = (marked::START, marked::END);
    // New file.
    assert_eq!(
        marked::splice(None, s, e, Some("rules")).unwrap(),
        format!("{s}\nrules\n{e}\n")
    );
    assert_eq!(marked::splice(None, s, e, None).unwrap(), "");
    // Append to a file with and without a trailing newline; outside bytes stay a prefix.
    for before in ["mine\n", "mine", ""] {
        let after = marked::splice(Some(before), s, e, Some("x\n")).unwrap();
        assert!(after.starts_with(before));
        assert!(after.ends_with(&format!("{s}\nx\n{e}\n")));
        assert_eq!(
            marked::extract(&after, s, e).unwrap().as_deref(),
            Some("x\n")
        );
        let removed = marked::splice(Some(&after), s, e, None).unwrap();
        let expected = if before == "mine" { "mine\n" } else { before };
        assert_eq!(removed, expected);
    }
    // Replace keeps CRLF, indentation of markers and every outside byte.
    let text = format!("head\r\n  {s}\r\nold\r\n{e}  \r\ntail no newline");
    let out = marked::splice(Some(&text), s, e, Some("new")).unwrap();
    assert_eq!(
        out,
        format!("head\r\n  {s}\r\nnew\n{e}  \r\ntail no newline")
    );
    // Same body again is byte-identical (idempotent).
    let again = marked::splice(Some(&out), s, e, Some("new\n")).unwrap();
    assert_eq!(again, out);
    // Remove the block with its markers, keep the rest.
    assert_eq!(
        marked::splice(Some(&out), s, e, None).unwrap(),
        "head\r\ntail no newline"
    );
    // Without a block and with `None`, nothing changes.
    assert_eq!(marked::splice(Some("x"), s, e, None).unwrap(), "x");
    // A body may not carry the block's own markers.
    assert_eq!(
        marked::splice(Some("x"), s, e, Some(&format!("a\n{e}\nb")))
            .unwrap_err()
            .code,
        "blocked"
    );
}

// ---------------------------------------------------------------------------------------------
// manifest loading

const MINIMAL: &str = r#"
id = "lamp"
name = "Lamp"
api = 1

[detect]
home = "~/.lamp"

[instructions]
file = "rules/LAMP.md"
transform = "marked_block"
scope = "user"
import_id = "lamp-rules"
"#;

#[test]
fn builtin_manifest_loads_and_describes_claude_code() {
    let cc = claude();
    let info = cc.info();
    assert_eq!(
        (info.id.as_str(), info.name.as_str(), info.api),
        ("claude-code", "Claude Code", 1)
    );
    assert_eq!(
        adapter::builtin_ids().collect::<Vec<_>>(),
        ["claude-code", "codex", "hermes"]
    );
    assert_eq!(
        adapter::builtin("cursor").err().map(|e| e.code).as_deref(),
        Some("not_found")
    );
    let home = Path::new("/h/.claude");
    let scope = cc.scope(&instance(home)).unwrap();
    assert!(scope.read.iter().any(|s| s.allows(&home.join("CLAUDE.md"))));
    assert!(scope
        .read
        .iter()
        .any(|s| s.allows(&home.join("skills/folio/SKILL.md"))));
    assert!(scope
        .read
        .iter()
        .any(|s| s.allows(Path::new("/h/.claude.json"))));
    assert!(!scope.read.iter().any(|s| s.allows(Path::new("/h/.other"))));
    assert!(!scope
        .read
        .iter()
        .any(|s| s.allows(&home.join("projects/p/session.jsonl"))));
    assert_eq!(scope.read, scope.write);
    assert_eq!(scope.fields.len(), 1);
    assert_eq!(scope.fields[0].path, Path::new("/h/.claude.json"));
    // Detection looks only at the default root's instruction file (excluding runtime dirs).
    let host = HostEnv {
        home: "/h".into(),
        ..Default::default()
    };
    let detect = cc.detect_scope(&host).unwrap();
    assert_eq!(detect.len(), 1);
    assert!(detect[0].allows(Path::new("/h/.claude/CLAUDE.md")));
    assert!(!detect[0].allows(Path::new("/h/.claude/projects/x")));
    let caps = cc.capabilities(&instance(home));
    assert_eq!(
        caps.0,
        [
            Capability {
                scope: "user".into(),
                resource: Resource::Instructions,
                read: true,
                write: true,
                reclaim: true,
            },
            Capability {
                scope: "user".into(),
                resource: Resource::Skills,
                read: true,
                write: true,
                reclaim: true,
            },
            Capability {
                scope: "user".into(),
                resource: Resource::Mcp,
                read: true,
                write: true,
                reclaim: true,
            },
        ]
    );
    let read_only = Instance {
        read_only: true,
        ..instance(home)
    };
    assert!(
        !cc.capabilities(&read_only)
            .get("user", Resource::Instructions)
            .unwrap()
            .write
    );
    assert!(cc.scope(&read_only).unwrap().write.is_empty());
    // A nested instruction file is joined below the root.
    let lamp = manifest::load(MINIMAL).unwrap();
    let inst = Instance {
        agent: "lamp".into(),
        ..instance(Path::new("/h/.lamp"))
    };
    assert_eq!(
        lamp.scope(&inst).unwrap().read,
        [PathScope::new("/h/.lamp").file("rules/LAMP.md")]
    );
}

#[test]
fn manifest_rejects_unknown_keys_transforms_and_behaviours() {
    let edit = |from: &str, to: &str| {
        assert!(MINIMAL.contains(from), "{from}");
        MINIMAL.replacen(from, to, 1)
    };
    let invalid = [
        "not toml = = 1".to_string(),
        format!("{MINIMAL}\nextra = 1\n"),
        edit("[detect]\n", "[detect]\nprobe = \"x\"\n"),
        edit(
            "scope = \"user\"",
            "scope = \"user\"\nwrite_anywhere = true",
        ),
        edit("marked_block", "shell_exec"),
        edit(
            "scope = \"user\"",
            "scope = \"user\"\neffects = [\"telepathy\"]",
        ),
        edit(
            "scope = \"user\"",
            "scope = \"user\"\neffects = [\"at_import\", \"at_import\"]",
        ),
        edit("api = 1", "api = 0"),
        edit("api = 1", "api = \"1\""),
        edit("id = \"lamp\"", "id = \"Lamp\""),
        edit("name = \"Lamp\"", "name = \" \""),
        edit("~/.lamp", "/etc/lamp"),
        edit("~/.lamp", "~/../lamp"),
        edit("rules/LAMP.md", "/etc/passwd"),
        edit("rules/LAMP.md", "../LAMP.md"),
        edit("rules/LAMP.md", "rules//LAMP.md"),
        edit("import_id = \"lamp-rules\"", "import_id = \"Lamp Rules\""),
        MINIMAL.split("[instructions]").next().unwrap().to_string(),
    ];
    for text in &invalid {
        let e = manifest::load(text).unwrap_err();
        assert_eq!(e.code, "invalid_params", "{text}\n{e}");
    }
    let blocked = [
        edit("api = 1", "api = 2"),
        format!("{MINIMAL}\n[portable]\nkeys = [\"x\"]\n"),
        edit("[detect]\n", "[detect]\nbinary = \"lamp\"\n"),
        edit(
            "[detect]\n",
            "[detect]\nversion = [\"lamp\", \"--version\"]\n",
        ),
        edit("[detect]\n", "[detect]\nhome_env = \"LAMP_HOME\"\n"),
        edit("marked_block", "plugin_bundle"),
        edit("marked_block", "mdc_rule"),
    ];
    for text in &blocked {
        let e = manifest::load(text).unwrap_err();
        assert_eq!(e.code, "blocked", "{text}\n{e}");
    }
    assert!(manifest::load(MINIMAL).is_ok());
}

// ---------------------------------------------------------------------------------------------
// detect

#[test]
fn detect_looks_only_at_declared_roots() {
    let cc = manifest::load(first_party::manifest("claude-code").unwrap()).unwrap();
    let host = HostEnv {
        home: "/h".into(),
        env: BTreeMap::from([("CLAUDE_CONFIG_DIR".into(), "/elsewhere".into())]),
        roots: vec![],
    };
    // Default root comes from the manifest; the environment is not consulted.
    assert_eq!(
        cc.detect_roots(&host).unwrap(),
        [PathBuf::from("/h/.claude")]
    );
    let view = MemoryView::new().file("/h/.claude/CLAUDE.md", "x");
    assert_eq!(
        cc.detect(&host, &view).unwrap(),
        [detected(Path::new("/h/.claude"))]
    );
    let view = MemoryView::new().file("/elsewhere/CLAUDE.md", "x");
    assert!(cc.detect(&host, &view).unwrap().is_empty());
    // A root directory without the file is still an instance.
    let view = MemoryView::new().dir("/h/.claude");
    assert_eq!(cc.detect(&host, &view).unwrap().len(), 1);
    // Chosen roots replace the default; duplicates collapse; missing ones are skipped.
    let host = HostEnv {
        roots: vec![
            "/w/claude-work".into(),
            "/w/claude-work".into(),
            "/w/missing".into(),
        ],
        ..host
    };
    let view = MemoryView::new()
        .file("/w/claude-work/CLAUDE.md", "x")
        .file("/h/.claude/CLAUDE.md", "x");
    assert_eq!(
        cc.detect(&host, &view).unwrap(),
        [detected(Path::new("/w/claude-work"))]
    );
    let relative = HostEnv {
        roots: vec!["claude".into()],
        ..host
    };
    assert_eq!(
        cc.detect(&relative, &view).unwrap_err().code,
        "out_of_scope"
    );
    let no_home = HostEnv::default();
    assert_eq!(cc.detect(&no_home, &view).unwrap_err().code, "out_of_scope");
}

// ---------------------------------------------------------------------------------------------
// import

#[test]
fn import_matches_the_contract_sample() {
    let home = Path::new("/h/.claude");
    let native = sample("native.CLAUDE.md");
    let view = MemoryView::new().file(home.join("CLAUDE.md"), native.clone());
    let set = claude().import(&instance(home), &view).unwrap();
    assert_eq!(set.agent, "claude-code");
    assert_eq!(set.home, home);
    assert!(set.skipped.is_empty());
    let expected: Vec<Value> = serde_json::from_str(&sample("import.json")).unwrap();
    assert_eq!(set.items.len(), expected.len());
    for (item, want) in set.items.iter().zip(&expected) {
        assert_eq!(item.id, want["id"].as_str().unwrap());
        assert!(continuo_core::v2::contract::is_id(&item.id));
        assert_eq!(
            serde_json::to_value(item.class).unwrap(),
            want["class"],
            "{}",
            item.id
        );
        assert_eq!(
            serde_json::to_value(&item.column).unwrap()["column"],
            want["column"]
        );
        assert_eq!(item.load, Some(LoadMode::Always));
        assert_eq!(item.source.path, home.join("CLAUDE.md"));
        assert_eq!(item.source.sha256, sha256_hex(native.as_bytes()));
        assert_eq!(item.source.locator.as_deref(), want["locator"].as_str());
        assert!(item.secrets.is_empty());
        let ImportContent::Note { markdown } = &item.content else {
            panic!("note expected");
        };
        assert_eq!(markdown, want["markdown"].as_str().unwrap());
    }
}

#[test]
fn import_classifies_edge_cases_without_reading_more() {
    let cc = claude();
    let home = Path::new("/h/.claude");
    let path = home.join("CLAUDE.md");
    let inst = instance(home);
    // Missing file: nothing to import.
    let set = cc.import(&inst, &MemoryView::new()).unwrap();
    assert!(set.items.is_empty() && set.skipped.is_empty());
    // Only a managed block: one Managed item, no External one.
    let only = format!("{}\nx\n{}\n", marked::START, marked::END);
    let set = cc
        .import(&inst, &MemoryView::new().file(&path, only))
        .unwrap();
    assert_eq!(set.items.len(), 1);
    assert_eq!(set.items[0].class, ImportClass::Managed);
    // Blank outside text is not a note.
    let set = cc
        .import(&inst, &MemoryView::new().file(&path, "\n  \n"))
        .unwrap();
    assert!(set.items.is_empty());
    // Imports and dynamic commands go to the attention column.
    let risky = "Read @~/notes/extra.md first.\nStatus: !`git status`\nMail me@example.invalid\n";
    let set = cc
        .import(&inst, &MemoryView::new().file(&path, risky))
        .unwrap();
    let Column::Attention { reason } = &set.items[0].column else {
        panic!("attention expected: {:?}", set.items[0].column);
    };
    assert!(reason.contains("external_reference") && reason.contains("dynamic_command"));
    // The item carries the same effects (in detector order), so the host can refuse it.
    let kinds: Vec<_> = set.items[0].effects.0.iter().map(|e| e.kind).collect();
    assert_eq!(
        kinds,
        [EffectKind::DynamicCommand, EffectKind::ExternalReference]
    );
    // Whatever stands before the import.
    for before in ["\u{feff}", "See\u{2028}", "See\u{85}", "See\r"] {
        let text = format!("{before}@~/notes/extra.md\n");
        let view = MemoryView::new().file(&path, text);
        let kinds: Vec<_> = cc.import(&inst, &view).unwrap().items[0]
            .effects
            .0
            .iter()
            .map(|e| e.kind)
            .collect();
        assert_eq!(kinds, [EffectKind::ExternalReference], "{before:?}");
    }
    assert!(cc
        .import(&inst, &MemoryView::new().file(&path, "plain\n"))
        .unwrap()
        .items[0]
        .effects
        .is_empty());
    // A file that looks like it holds a credential is skipped, never read into an item.
    let token = format!("ghp_{}", "Z9y8X7w6".repeat(5));
    let set = cc
        .import(
            &inst,
            &MemoryView::new().file(&path, format!("key {token}\n")),
        )
        .unwrap();
    assert!(set.items.is_empty());
    assert_eq!(set.skipped[0].reason, SkipReason::NotRead);
    assert!(!serde_json::to_string(&set).unwrap().contains(&token));
    // Plain e-mail addresses are not imports.
    let set = cc
        .import(
            &inst,
            &MemoryView::new().file(&path, "Mail me@example.invalid\n"),
        )
        .unwrap();
    assert_eq!(set.items[0].column, Column::Common);
    // Broken markers stop the import.
    let broken = format!("{}\n{}\n", marked::START, marked::START);
    assert_eq!(
        cc.import(&inst, &MemoryView::new().file(&path, broken))
            .unwrap_err()
            .code,
        "blocked"
    );
    // Non-UTF-8 and directories are skipped, not guessed at.
    let set = cc
        .import(&inst, &MemoryView::new().file(&path, vec![0xff, 0xfe]))
        .unwrap();
    assert!(set.items.is_empty());
    assert_eq!(set.skipped[0].reason, SkipReason::Unsupported);
    let set = cc.import(&inst, &MemoryView::new().dir(&path)).unwrap();
    assert_eq!(set.skipped[0].reason, SkipReason::Unsupported);
    // Another agent's instance is refused.
    let other = Instance {
        agent: "codex".into(),
        ..inst
    };
    assert_eq!(
        cc.import(&other, &MemoryView::new()).unwrap_err().code,
        "invalid_params"
    );
}

// ---------------------------------------------------------------------------------------------
// render

#[test]
fn render_matches_the_contract_sample_and_only_plans() {
    let cc = claude();
    let home = Path::new("/h/.claude");
    let path = home.join("CLAUDE.md");
    let tgt = target(home, sample_notes());
    let plan = cc.render(&instance(home), &tgt).unwrap();
    assert_eq!(plan.target, "claude-desk");
    assert_eq!(plan.agent, "claude-code");
    assert!(plan.effects.is_empty());
    assert_eq!(plan.effects.tier(), Tier::Auto);
    assert!(plan.degradations.is_empty());
    let [PlanOp {
        op:
            FileOp::MarkedBlock {
                path: op_path,
                start,
                end,
                body: Some(body),
            },
        sources,
    }] = plan.ops.as_slice()
    else {
        panic!("one marked block expected: {:?}", plan.ops);
    };
    // Every rendered note is listed as a source of the block, in order.
    assert_eq!(
        sources,
        &tgt.always
            .iter()
            .map(|n| FragmentSource {
                kind: EntryKind::Note,
                id: n.id.clone(),
                layer: n.layer,
                sha256: n.sha256.clone(),
            })
            .collect::<Vec<_>>()
    );
    assert_eq!(
        (op_path, start.as_str(), end.as_str()),
        (&path, marked::START, marked::END)
    );
    assert_eq!(plan.budget.resident_chars, body.chars().count() as u64);
    // Rendering is deterministic.
    assert_eq!(cc.render(&instance(home), &tgt).unwrap(), plan);
    // Materialized against the native sample, the result is the expected native file.
    let w = write_scope(home);
    let view = MemoryView::new().file(&path, sample("native.CLAUDE.md"));
    let set = transforms::changeset(&plan, &w, &view).unwrap();
    assert_eq!(set.changes.len(), 1);
    let fragment = &set.changes[0].fragments[0];
    assert_eq!(fragment.locator.as_deref(), Some(marked::START));
    assert_eq!(fragment.readers, ["claude-desk"]);
    assert_eq!(fragment.sha256, Some(sha256_hex(body.as_bytes())));
    assert_eq!(
        String::from_utf8(file_after(&set)).unwrap(),
        sample("rendered.CLAUDE.md")
    );
    // Against the rendered file the same plan changes nothing.
    let view = MemoryView::new().file(&path, sample("rendered.CLAUDE.md"));
    assert!(transforms::changeset(&plan, &w, &view).unwrap().is_noop());
    // A missing file is created with only the block; an empty set removes the block.
    let set = transforms::changeset(&plan, &w, &MemoryView::new()).unwrap();
    assert!(String::from_utf8(file_after(&set))
        .unwrap()
        .starts_with(marked::START));
    let empty = cc.render(&instance(home), &target(home, vec![])).unwrap();
    assert_eq!(plan.ops.len(), 1);
    let view = MemoryView::new().file(&path, sample("rendered.CLAUDE.md"));
    let set = transforms::changeset(&empty, &w, &view).unwrap();
    let removed = String::from_utf8(file_after(&set)).unwrap();
    assert!(!removed.contains("continuo:"));
    assert!(removed.starts_with("# Lantern workshop\n"));
    assert!(transforms::changeset(&empty, &w, &MemoryView::new())
        .unwrap()
        .is_noop());
}

#[test]
fn render_reports_effects_and_blocks_what_the_manifest_does_not_declare() {
    let cc = claude();
    let home = Path::new("/h/.claude");
    let inst = instance(home);
    let tgt = target(
        home,
        vec![
            note("imports", "See @~/notes/extra.md and @./local.md.\n"),
            note("status", "Branch: !`git branch --show-current`\n"),
            note("mail", "Write to someone@example.invalid.\n"),
        ],
    );
    let plan = cc.render(&inst, &tgt).unwrap();
    let kinds: Vec<_> = plan
        .effects
        .0
        .iter()
        .map(|e| (e.kind, e.entry.clone()))
        .collect();
    assert_eq!(
        kinds,
        [
            (EffectKind::ExternalReference, Some("imports".into())),
            (EffectKind::DynamicCommand, Some("status".into())),
        ]
    );
    assert!(plan.effects.0[0].detail.contains("@~/notes/extra.md"));
    assert!(plan.effects.0[1].detail.contains("git branch"));
    assert_eq!(plan.effects.tier(), Tier::Confirm);
    assert!(!plan.blocked());

    let blocked_items = |tgt: &ResolvedTarget, inst: &Instance| -> Vec<String> {
        let plan = cc.render(inst, tgt).unwrap();
        assert!(plan.blocked());
        assert!(plan
            .degradations
            .iter()
            .all(|d| d.support == Support::Blocked));
        // A blocked plan never reaches the writer.
        assert_eq!(
            transforms::changeset(&plan, &write_scope(home), &MemoryView::new())
                .unwrap_err()
                .code,
            "blocked"
        );
        plan.degradations.into_iter().map(|d| d.item).collect()
    };
    let read_only = Instance {
        read_only: true,
        ..inst.clone()
    };
    assert_eq!(
        blocked_items(&target(home, vec![note("a", "x")]), &read_only),
        ["claude-desk"]
    );
    // Claude Code has no native_profile (uses separate config roots) -> blocked; a minimal
    // manifest without persona or skills blocks both.
    let mut with_profile = target(home, vec![note("a", "x")]);
    with_profile.native_profile = Some("work".into());
    assert_eq!(blocked_items(&with_profile, &inst), ["claude-desk"]);
    let lamp = manifest::load(MINIMAL).unwrap();
    let lamp_home = Path::new("/h/.lamp");
    let lamp_inst = Instance {
        agent: "lamp".into(),
        ..instance(lamp_home)
    };
    let mut more = ResolvedTarget {
        agent: "lamp".into(),
        home: lamp_home.to_path_buf(),
        persona: Some("work".into()),
        ..target(lamp_home, vec![note("a", "x")])
    };
    more.skills.push(ResolvedSkill {
        id: "folio".into(),
        layer: Layer::Common,
        root: "skills/folio".into(),
        install: SkillInstall::Symlink,
        sha256: "0".repeat(64),
        source: "/h/approved/skills/folio".into(),
        files: vec![],
    });
    let lamp_plan = lamp.render(&lamp_inst, &more).unwrap();
    assert!(lamp_plan.blocked());
    assert_eq!(
        lamp_plan
            .degradations
            .into_iter()
            .map(|d| d.item)
            .collect::<Vec<_>>(),
        ["claude-desk", "folio"]
    );
    for evil in [
        format!("x\n{}\n", marked::END),
        format!("  {}\n", marked::START),
        "<!-- continuo:note other -->\n".to_string(),
    ] {
        assert_eq!(
            blocked_items(&target(home, vec![note("evil", &evil)]), &inst),
            ["evil"]
        );
    }
    // Mismatched agent or root is refused outright.
    let mut wrong = target(home, vec![]);
    wrong.agent = "codex".into();
    assert_eq!(cc.render(&inst, &wrong).unwrap_err().code, "invalid_params");
    let elsewhere = target(Path::new("/h/.claude-personal"), vec![]);
    assert_eq!(
        cc.render(&inst, &elsewhere).unwrap_err().code,
        "invalid_params"
    );
    let relative = instance(Path::new("claude"));
    assert_eq!(
        cc.render(&relative, &target(Path::new("claude"), vec![]))
            .unwrap_err()
            .code,
        "out_of_scope"
    );
}

// ---------------------------------------------------------------------------------------------
// real file system: round trip, zero writes, scope

#[test]
fn round_trip_on_disk_keeps_outside_bytes_and_reapply_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("fake-home/.claude");
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join("settings.json"), b"{\"theme\":\"dark\"}").unwrap();
    let path = home.join("CLAUDE.md");
    let original = "# Fictional rules\n\nUse tabs in Makefiles.\n\n## Mine\n\nKeep this.";
    fs::write(&path, original).unwrap();
    let cc = claude();
    let host = HostEnv {
        home: dir.path().join("fake-home"),
        ..Default::default()
    };
    let detect_view = ScopedView::new(&cc.detect_scope(&host).unwrap()).unwrap();
    let found = cc.detect(&host, &detect_view).unwrap();
    assert_eq!(found, [detected(&home)]);
    let inst = &instance(&home);
    let scope = cc.scope(inst).unwrap();
    let view = ScopedView::new(&scope.read).unwrap();
    let untouched = snapshot(dir.path());

    // Import: the person's text becomes one External note, nothing is written.
    let set = cc.import(inst, &view).unwrap();
    assert_eq!(set.items.len(), 1);
    assert_eq!(set.items[0].class, ImportClass::External);
    let ImportContent::Note { markdown } = &set.items[0].content else {
        panic!()
    };
    assert_eq!(markdown, original);

    // Render the imported note back: original text plus a new managed block.
    let tgt = target(&home, vec![note(&set.items[0].id, markdown)]);
    let plan = cc.render(inst, &tgt).unwrap();
    let first = transforms::changeset(&plan, &scope.write, &view).unwrap();
    assert_eq!(
        snapshot(dir.path()),
        untouched,
        "import or plan wrote files"
    );
    let after = String::from_utf8(file_after(&first)).unwrap();
    assert!(after.starts_with(original));
    assert_eq!(
        marked::extract(&after, marked::START, marked::END)
            .unwrap()
            .unwrap(),
        format!("<!-- continuo:note claude-code-instructions -->\n{original}\n")
    );
    write_changes(&first);

    // The person edits outside the block; a changed note re-renders only the block.
    let mut edited = fs::read_to_string(&path).unwrap();
    edited.insert_str(0, "Top line added by hand.\n");
    edited.push_str("\nBottom line added by hand.");
    fs::write(&path, &edited).unwrap();
    let tgt = target(&home, vec![note("tone", "Be brief.\n")]);
    let plan = cc.render(inst, &tgt).unwrap();
    let second = transforms::changeset(&plan, &scope.write, &view).unwrap();
    let next = String::from_utf8(file_after(&second)).unwrap();
    let outside = |t: &str| marked::splice(Some(t), marked::START, marked::END, None).unwrap();
    assert_eq!(outside(&next), outside(&edited));
    assert!(next.starts_with("Top line added by hand.\n# Fictional rules\n"));
    assert!(next.ends_with("\nBottom line added by hand."));
    write_changes(&second);

    // Re-rendering and re-materializing the same plan is a no-op: zero writes.
    let again = cc.render(inst, &tgt).unwrap();
    assert_eq!(again, plan);
    let third = transforms::changeset(&again, &scope.write, &view).unwrap();
    assert!(third.is_noop());
    assert_eq!(third.effective().count(), 0);

    // read_owned reports the current block for the receipt's block fragment only.
    let receipt = Receipt {
        id: "r1".into(),
        changeset: second.digest().unwrap(),
        writes: 1,
        entries: vec![
            ReceiptEntry {
                path: path.clone(),
                before: second.changes[0].before.as_ref().map(NodeState::sha256),
                after: second.changes[0].after.as_ref().map(NodeState::sha256),
                before_mode: None,
                after_mode: None,
                backup: None,
                baseline: None,
                written: true,
                fragments: second.changes[0].fragments.clone(),
            },
            ReceiptEntry {
                path: home.join("settings.json"),
                before: None,
                after: None,
                before_mode: None,
                after_mode: None,
                backup: None,
                baseline: None,
                written: false,
                fragments: vec![],
            },
        ],
        reverts: None,
        rebuilt: None,
        tightens: false,
    };
    let block = "<!-- continuo:note tone -->\nBe brief.\n";
    let owned = cc.read_owned(inst, &view, &receipt).unwrap();
    assert_eq!(
        owned.regions,
        [OwnedRegion {
            path: path.clone(),
            locator: Some(marked::START.into()),
            recorded: Some(sha256_hex(block.as_bytes())),
            current: Some(sha256_hex(block.as_bytes())),
            text: Some(block.into()),
        }]
    );
    // No hand edit inside the block: the recorded and current fragment digests agree.
    assert_eq!(owned.regions[0].recorded, owned.regions[0].current);
    // settings.json was never part of the read scope.
    assert_eq!(
        view.read(&home.join("settings.json")).unwrap_err().code,
        "out_of_scope"
    );
}

#[test]
fn paths_outside_the_declared_scope_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join(".claude");
    let other = dir.path().join("private");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("secret.md"), b"not for adapters").unwrap();
    let cc = claude();
    let inst = instance(&home);

    // A CLAUDE.md symlink that leaves the read scope is skipped, never read.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(other.join("secret.md"), home.join("CLAUDE.md")).unwrap();
        let view = ScopedView::new(&cc.scope(&inst).unwrap().read).unwrap();
        let set = cc.import(&inst, &view).unwrap();
        assert!(set.items.is_empty());
        assert_eq!(set.skipped[0].reason, SkipReason::OutOfScope);
        fs::remove_file(home.join("CLAUDE.md")).unwrap();
    }

    // A plan aimed at another instance's file fails in the materializer, before any writer.
    let scope = cc.scope(&inst).unwrap();
    let view = ScopedView::new(&scope.read).unwrap();
    let foreign = instance(&other);
    let plan = cc
        .render(&foreign, &target(&other, vec![note("a", "x\n")]))
        .unwrap();
    assert_eq!(
        transforms::changeset(&plan, &scope.write, &view)
            .unwrap_err()
            .code,
        "out_of_scope"
    );
    // A hand-made plan with a traversal path is refused as well.
    let mut sneaky = cc
        .render(&inst, &target(&home, vec![note("a", "x\n")]))
        .unwrap();
    sneaky.ops = vec![FileOp::MarkedBlock {
        path: home.join("../private/secret.md"),
        start: marked::START.into(),
        end: marked::END.into(),
        body: Some("x\n".into()),
    }
    .into()];
    assert_eq!(
        transforms::changeset(&sneaky, &scope.write, &view)
            .unwrap_err()
            .code,
        "out_of_scope"
    );
    // A non-UTF-8 or non-file target is blocked rather than rewritten.
    fs::write(home.join("CLAUDE.md"), [0xffu8, 0x00]).unwrap();
    let plan = cc
        .render(&inst, &target(&home, vec![note("a", "x\n")]))
        .unwrap();
    assert_eq!(
        transforms::changeset(&plan, &scope.write, &view)
            .unwrap_err()
            .code,
        "blocked"
    );
    assert_eq!(fs::read(home.join("CLAUDE.md")).unwrap(), [0xff, 0x00]);
    assert_eq!(
        fs::read(other.join("secret.md")).unwrap(),
        b"not for adapters"
    );
}

#[test]
fn read_owned_ignores_entries_it_does_not_own() {
    let cc = claude();
    let home = Path::new("/h/.claude");
    let path = home.join("CLAUDE.md");
    let entry = |path: PathBuf, locator: Option<&str>| ReceiptEntry {
        path,
        before: None,
        after: Some("a".repeat(64)),
        before_mode: None,
        after_mode: None,
        backup: None,
        baseline: None,
        written: true,
        fragments: vec![Fragment {
            locator: locator.map(str::to_string),
            sources: vec![],
            readers: vec!["claude-desk".into()],
            sha256: Some("b".repeat(64)),
            mode: None,
        }],
    };
    let receipt = Receipt {
        id: "r".into(),
        changeset: "c".into(),
        writes: 2,
        entries: vec![
            entry(path.clone(), Some("<!-- other:start -->")),
            entry(home.join("AGENTS.md"), Some(marked::START)),
            entry(path.clone(), Some(marked::START)),
        ],
        reverts: None,
        rebuilt: None,
        tightens: false,
    };
    // File gone: the region is reported as missing.
    let owned = cc
        .read_owned(&instance(home), &MemoryView::new(), &receipt)
        .unwrap();
    assert_eq!(owned.regions.len(), 1);
    assert_eq!(owned.regions[0].current, None);
    // Block removed by hand: also missing.
    let view = MemoryView::new().file(&path, "only mine\n");
    let owned = cc.read_owned(&instance(home), &view, &receipt).unwrap();
    assert_eq!(owned.regions[0].current, None);
}
