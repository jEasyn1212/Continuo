//! Shared operation catalog (操作目录) for App, Web, CLI and MCP (core-model 11.1).
//! Every interface lists and calls exactly these methods through `Service::call`.
//!
//! * `access` is checked against the caller's `Policy` before anything else runs.
//! * `confirm` says when a local interactive confirmation is needed: `Always` (★ in 11.1),
//!   `IfHighRisk` (decided from the real plan's effects) or `Never` (reads).
//! * `owner` is the package whose code answers the operation; batch-1 handlers are registered by
//!   A6, later ones by the integrator. Unregistered operations return `not_implemented`.
//! * Schemas use a small JSON Schema subset (see `service::validate`) and always forbid extra
//!   properties. The closed schemas and the interface-built `Caller` are what keep a request
//!   from approving itself; as an extra guard no parameter name may contain `confirm` or
//!   `approv`.
//! * `Always` operations are refused up front for callers that cannot confirm, with only the
//!   method in the error. The App gets the binding to show from the matching read-only preview
//!   (`local.plan`, `local.takeover_preview`, …); when the webview asks to confirm it, Rust
//!   shows its own native dialog with the request core computed, and high-risk effects also
//!   need macOS to verify the device owner (`contract::owner`).
//! * `admin` covers anything about this machine beyond the library: native agent files,
//!   devices and recipients, adapter trust and local settings, including listing them.
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Access {
    pub write: bool,
    pub network: bool,
    pub admin: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Confirm {
    Never,
    IfHighRisk,
    Always,
}

#[derive(Debug, Clone, Serialize)]
pub struct Operation {
    pub method: &'static str,
    pub description: &'static str,
    pub owner: &'static str,
    pub access: Access,
    pub confirm: Confirm,
    pub input_schema: Value,
}

impl Operation {
    /// MCP tool name: `continuo_<group>_<name>`.
    pub fn tool(&self) -> String {
        format!("continuo_{}", self.method.replace('.', "_"))
    }
}

/// Packages that may own an operation. `M2`/`M3` mark later milestones.
pub const OWNERS: &[&str] = &[
    "A0", "A4", "A6", "B1", "B2", "B3", "B7", "B8", "C1", "C2", "C3", "C4", "C5", "M2", "M3",
];

/// Operations whose handlers A6 registers for the batch-1 CLI loop.
pub const BATCH_ONE: &[&str] = &[
    "system.describe",
    "system.version",
    "repo.init",
    "local.scan",
    "import.preview",
    "import.commit",
    "local.plan",
    "local.apply",
    "local.rollback",
    "sync.run",
];

pub fn catalog() -> &'static [Operation] {
    static CATALOG: OnceLock<Vec<Operation>> = OnceLock::new();
    CATALOG.get_or_init(build)
}

pub fn operation(method: &str) -> Option<&'static Operation> {
    catalog().iter().find(|o| o.method == method)
}

/// What people see an operation as when it asks them something: the same words as in the App
/// (`apps/desktop/src/operations.ts`), checked by a test.
pub fn title(method: &str) -> &str {
    match method {
        "repo.init" => "建立知识库",
        "repo.join" => "从私有仓库恢复",
        "repo.remote" => "更换私有仓库",
        "library.write" => "保存条目",
        "library.delete" => "删除条目",
        "library.rename_id" => "修改条目名",
        "library.encrypt" => "整份加密",
        "vendor.add" => "从链接添加技能",
        "vendor.update" => "更新别人写的技能",
        "local.apply" => "写进 agent",
        "local.rollback" => "退回这次写入",
        "local.recover" => "处理中断的写入",
        "local.reclaim" => "处理本机改动",
        "local.takeover" => "换过去",
        "local.takeover_revert" => "全部还原到交接前",
        "import.commit" => "收进来",
        "import.batch_commit" => "整批收进来",
        "layout.select" => "换一套配置",
        "layout.set_vars" => "设置本机文件夹",
        "layout.save_from_local" => "另存为一套配置",
        "sync.remove_path_backup" => "删除修复备份",
        "sync.repair" => "修复同步",
        "sync.rebuild" => "从私有仓库重建",
        "sync.run" => "同步",
        "sync.decide" => "决定一项改动",
        "sync.undo_apply" => "撤回自动写入",
        "sync.unpin" => "重新跟着更新",
        "sync.acknowledge" => "标为已看",
        "sync.resolve" => "解决冲突",
        "secret.set" => "填写密钥",
        "secret.forget" => "移除密钥",
        "secret.publish" => "发布密钥",
        "secret.grant" => "允许用密钥",
        "secret.grant_again" => "一起允许用密钥",
        "secret.revoke" => "不再允许用密钥",
        "device.setup" => "设置本机钥匙",
        "device.request" => "申请加入",
        "device.approve" => "批准设备",
        "device.confirm_recipient" => "确认能打开密钥的电脑",
        "device.revoke" => "撤销设备",
        "recovery.create" => "创建恢复口令",
        "merge_driver.register" => "登记合并程序",
        "adapter.install" => "安装适配器",
        "adapter.trust" => "信任适配器",
        "migrate07.commit" => "迁移旧库",
        other => other,
    }
}

// Access shorthands.
const R: Access = Access {
    write: false,
    network: false,
    admin: false,
};
const RA: Access = Access {
    write: false,
    network: false,
    admin: true,
};
const RN: Access = Access {
    write: false,
    network: true,
    admin: false,
};
const RNA: Access = Access {
    write: false,
    network: true,
    admin: true,
};
const W: Access = Access {
    write: true,
    network: false,
    admin: false,
};
const WA: Access = Access {
    write: true,
    network: false,
    admin: true,
};
const WN: Access = Access {
    write: true,
    network: true,
    admin: false,
};
const WNA: Access = Access {
    write: true,
    network: true,
    admin: true,
};

fn string() -> Value {
    json!({"type": "string", "minLength": 1})
}
/// A branch of a third-party source; empty is its default branch.
fn branch() -> Value {
    json!({"type": "string"})
}
fn id() -> Value {
    json!({"type": "string", "format": "id"})
}
fn sha256() -> Value {
    json!({"type": "string", "format": "sha256"})
}
/// Skills to take from a source: the folder of each and the ID it gets.
fn picked() -> Value {
    let one = schema(&[("path", string()), ("id", id())], &["path"]);
    json!({"type": "array", "minItems": 1, "uniqueItems": true, "items": one})
}
/// Entries as `sync.held` lists them, each at the version that was seen. `more` is only there
/// for whoever shows them.
fn versioned_items() -> Value {
    json!({"type": "array", "minItems": 1, "items": {
        "type": "object", "additionalProperties": false, "required": ["item"],
        "properties": {"item": string(), "version": sha256(), "more": {"type": "boolean"}},
    }})
}
fn ids() -> Value {
    json!({"type": "array", "items": {"type": "string", "format": "id"}, "minItems": 1, "uniqueItems": true})
}
fn strings() -> Value {
    json!({"type": "array", "items": {"type": "string", "minLength": 1}, "minItems": 1, "uniqueItems": true})
}
fn one_of(values: &[&str]) -> Value {
    json!({"type": "string", "enum": values})
}
fn kind() -> Value {
    one_of(&["note", "skill", "mcp", "set", "layout"])
}

/// Variable name → value on this machine; `null` takes it away.
fn vars() -> Value {
    let value = json!({"type": ["string", "null"], "minLength": 1});
    json!({"type": "object", "propertyNames": string(), "additionalProperties": value})
}

/// Link → which copy it leads to after a revert.
fn copies() -> Value {
    json!({"type": "object", "propertyNames": string(), "additionalProperties": one_of(&["edited", "original"])})
}

fn schema(properties: &[(&str, Value)], required: &[&str]) -> Value {
    let properties: Map<String, Value> = properties
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect();
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

fn op(
    method: &'static str,
    owner: &'static str,
    access: Access,
    confirm: Confirm,
    description: &'static str,
    input_schema: Value,
) -> Operation {
    Operation {
        method,
        description,
        owner,
        access,
        confirm,
        input_schema,
    }
}

/// A persona set as `library.read` returns it (format v1 section 3).
fn set_fields() -> Value {
    let ids = || json!({"type":"array","uniqueItems":true,"items":id()});
    let limits = || json!({"type":"object","propertyNames":id(),"additionalProperties":ids()});
    let demand = schema(&[("note", id()), ("when", string())], &["note"]);
    schema(
        &[
            ("title", string()),
            ("always", ids()),
            ("on_demand", json!({"type":"array","items":demand})),
            ("manual", ids()),
            ("skills", ids()),
            ("mcp", ids()),
            (
                "only",
                schema(
                    &[("notes", limits()), ("skills", limits()), ("mcp", limits())],
                    &[],
                ),
            ),
        ],
        &[],
    )
}

fn batch(commit: bool) -> Value {
    let source = schema(
        &[
            ("agent", id()),
            ("root", string()),
            ("native_profile", id()),
            ("persona", id()),
        ],
        &["agent", "root"],
    );
    let routes = json!({"type":"object","propertyNames":id(),"additionalProperties":one_of(&["encrypted","local_only","discard","plain"])});
    let choice = schema(
        &[
            ("id", id()),
            ("set", id()),
            (
                "only",
                json!({"type":"array","uniqueItems":true,"items":id()}),
            ),
            ("encrypt", json!({"type":"boolean"})),
            ("encrypt_all_secrets", json!({"type":"boolean"})),
            ("quote_description", json!({"type":"boolean"})),
            ("secrets", routes),
        ],
        &["id", "set"],
    );
    let mut fields = vec![
        (
            "sources",
            json!({"type":"array","minItems":1,"uniqueItems":true,"items":source}),
        ),
        (
            "choices",
            json!({"type":"object","propertyNames":sha256(),"additionalProperties":choice}),
        ),
    ];
    let place = schema(&[("agent", id()), ("path", string())], &["agent", "path"]);
    let vendor = schema(
        &[
            ("id", id()),
            (
                "sources",
                json!({"type":"array","minItems":1,"uniqueItems":true,"items":place}),
            ),
            ("manifest", string()),
            ("repo", string()),
            ("license", string()),
            ("branch", branch()),
        ],
        &["id", "sources"],
    );
    fields.push((
        "vendors",
        json!({"type":"array","uniqueItems":true,"items":vendor}),
    ));
    fields.push(("connect", json!({"type":"boolean"})));
    if commit {
        fields.push(("preview", sha256()));
        schema(&fields, &["sources", "choices", "preview"])
    } else {
        schema(&fields, &["sources"])
    }
}

fn build() -> Vec<Operation> {
    use Confirm::{Always, IfHighRisk as Risk, Never};
    let none = || schema(&[], &[]);
    vec![
        // System
        op("system.describe", "A0", R, Never,
            "Operations enabled for this caller, with access, confirmation class, owner and schema",
            none()),
        op("system.version", "A0", R, Never,
            "Product version, API version and data format version",
            none()),
        // Repository
        op("repo.init", "A6", WA, Risk,
            "Create an empty library and the staging repository and record the trusted repository; local.toml follows the first layout. Batch 1 accepts only a local bare repository as remote",
            schema(&[("repo", string()), ("device", id()), ("remote", string())], &["repo", "device"])),
        op("repo.join", "C1", WNA, Always,
            "Restore from a private repository: clone without checkout, verify, then build the active worktree",
            schema(&[("remote", string()), ("repo", string()), ("device", id())], &["remote", "repo", "device"])),
        op("repo.remote", "C1", WNA, Always,
            "Review and approve the exact private remote for this library on this device",
            schema(&[("remote",string())],&["remote"])),
        // Library
        op("library.list", "B1", R, Never,
            "List library entries by kind",
            schema(&[("kind", kind())], &[])),
        op("library.read", "B1", R, Never,
            "Read one library entry, or one file of a skill",
            schema(&[("kind", kind()), ("id", id()), ("path", string())], &["kind", "id"])),
        op("library.preview", "B1", RA, Never,
            "Preview a library write, deletion or ID change: files, targets, native diffs and budget",
            schema(&[
                ("action", one_of(&["write", "delete", "rename_id", "encrypt"])),
                ("kind", kind()),
                ("id", id()),
                ("content", string()),
                ("fields", set_fields()),
                ("path", string()),
                ("from", string()),
                ("executable", json!({"type": "boolean"})),
                ("new_id", id()),
                ("expected", sha256()),
            ], &["action", "kind", "id"])),
        op("library.write", "B1", W, Risk,
            "Write one library entry against its expected digest and commit it; a set takes `content` or its `fields`, a skill one file at `path`, which with `from` is that file renamed",
            schema(&[
                ("kind", kind()),
                ("id", id()),
                ("content", string()),
                ("fields", set_fields()),
                ("path", string()),
                ("from", string()),
                ("executable", json!({"type": "boolean"})),
                ("expected", sha256()),
                ("plan", sha256()),
            ], &["kind", "id"])),
        op("library.delete", "B1", W, Risk,
            "Delete one entry with a deletion marker, or with `path` one file of a skill; removing an in-use resource needs confirmation",
            schema(&[("kind", kind()), ("id", id()), ("path", string()), ("expected", sha256()), ("plan", sha256())], &["kind", "id", "expected"])),
        op("library.rename_id", "B1", W, Risk,
            "Change an entry ID and every reference in one commit",
            schema(&[("kind", kind()), ("id", id()), ("new_id", id()), ("expected", sha256()), ("plan", sha256())], &["kind", "id", "new_id"])),
        op("library.encrypt", "C2", WNA, Risk,
            "Encrypt a whole note or skill package for every confirmed recipient",
            schema(&[("kind", one_of(&["note", "skill"])), ("id", id())], &["kind", "id"])),
        op("compose.preview", "B1", R, Never,
            "Resolve the composition of a target with impact, sources and budget",
            schema(&[("target", string())], &[])),
        op("vendor.preview_add", "M2", RNA, Never,
            "Fetch a repository a person names (`https://` or `git@`, also the address of a folder or a `SKILL.md` in it) into isolation and list its skills: files, programs, size, license, requirements and whatever keeps one from being stored. With `skills`, show what adding those would do; name the repository, `branch` and `commit` of the first answer then. Stores and runs nothing",
            schema(&[
                ("link", string()),
                ("branch", branch()),
                ("commit", string()),
                ("skills", picked()),
                ("set", id()),
                ("only", ids()),
            ], &["link"])),
        op("vendor.add", "M2", WN, Always,
            "Store the previewed skills as third-party snapshots with a lock each, and put them into `set` (for the agents in `only`) in the same commit; always confirmed on this machine",
            schema(&[
                ("link", string()),
                ("branch", branch()),
                ("commit", string()),
                ("skills", picked()),
                ("set", id()),
                ("only", ids()),
                ("plan", sha256()),
            ], &["link", "commit", "skills"])),
        op("vendor.preview_update", "M2", RN, Never,
            "Fetch a third-party skill from its recorded source into isolation and show what the stored snapshot would become; stores nothing",
            schema(&[("id", id()), ("commit", string()), ("branch", branch())], &["id"])),
        op("vendor.update", "M2", WN, Always,
            "Replace the stored snapshot of a third-party skill with the previewed commit; always confirmed on this machine",
            schema(&[("id", id()), ("commit", string()), ("branch", branch()), ("plan", sha256())], &["id", "commit"])),
        // This machine
        op("local.scan", "A6", RA, Never,
            "Detect agent configuration roots on this machine; reads nothing outside declared paths",
            schema(&[("roots", strings())], &[])),
        op("local.status", "B8", RA, Never,
            "Per-target state of the current layout: applied, pending, frozen, edited, unmanaged, blocked",
            none()),
        op("local.plan", "A6", RA, Never,
            "Render the current layout and preview exact native changes, effects and the confirmation binding",
            schema(&[("target", string()), ("action", one_of(&["abandon"]))], &[])),
        op("local.apply", "A6", WA, Risk,
            "Apply the current plan through the transactional writer; re-applying writes nothing",
            schema(&[("target", string()), ("action", one_of(&["abandon"])), ("plan", sha256())], &[])),
        op("local.receipts", "A6", RA, Never,
            "List what can still be rolled back on this machine, newest first: files, targets and whether an apply, a sync round or a takeover wrote them",
            schema(&[("target", string())], &[])),
        op("local.rollback_preview", "A6", RA, Never,
            "Preview a rollback: files with diffs, effects and the binding to pass to local.rollback as plan",
            schema(&[("target", string()), ("receipt", string())], &[])),
        op("local.rollback", "A6", WA, Risk,
            "Restore native files from a receipt; external edits are kept and block the rollback",
            schema(&[("target", string()), ("receipt", string()), ("plan", sha256())], &[])),
        op("local.recover_preview", "A6", RA, Never,
            "Preview what an interrupted write left: files it wrote, files it did not reach, files somebody else changed since, and the binding to pass to local.recover as plan. No files when nothing was interrupted",
            none()),
        op("local.recover", "A6", WA, Always,
            "Settle an interrupted write: files it wrote go back to what they were before it, files somebody else changed since stay as they are; always confirmed on this machine. An interrupted takeover or revert that met such files goes on with local.takeover_revert",
            schema(&[("plan", sha256())], &[])),
        op("local.reclaim_preview", "B8", RA, Never,
            "Preview resolving a native hand edit: the edit itself, what the native file and the library would become, and the binding to pass to local.reclaim as plan. Without an action, the edit alone",
            schema(&[("target", string()), ("path", string()), ("locator", string()), ("action", one_of(&["reclaim", "restore", "unmanage"]))], &["target", "path"])),
        op("local.reclaim", "B8", WA, Always,
            "Resolve a native hand edit: reclaim into the library, restore the library version, or unmanage; always confirmed on this machine. `locator` selects one fragment (an MCP server, a marked block) when a file holds several",
            schema(&[("target", string()), ("path", string()), ("locator", string()), ("action", one_of(&["reclaim", "restore", "unmanage"])), ("plan", sha256())], &["target", "path", "action"])),
        op("local.takeover_preview", "C5", RA, Never,
            "Preview taking over all three agents from earlier tools: managed fragments, links, entries and the binding to confirm. `replace_links` names links the blockers list as unverified_link, to move them away and use the library's; what they lead to stays. `skip` names agents a blocker lists as `may_skip`, to go on without them: nothing of theirs is written. Only the person at this machine may choose either",
            schema(&[("replace_links", strings()), ("skip", ids())], &[])),
        op("local.takeover", "C5", WA, Always,
            "Take over exactly the previewed batch, with the same `replace_links` and `skip`; always confirmed on this machine, even for plain text",
            schema(&[("plan", sha256()), ("replace_links", strings()), ("skip", ids())], &["plan"])),
        op("local.takeover_revert_preview", "C5", RA, Never,
            "Preview giving one takeover batch back, also after an unfinished revert: files to restore, already restored and changed since, and the binding to confirm",
            schema(&[("batch", string()), ("keep", strings()), ("restore", strings()), ("copies", copies())], &["batch"])),
        op("local.takeover_revert", "C5", WA, Always,
            "Roll one takeover batch back to the recorded earlier state, or finish an unfinished revert. `keep` names files the preview lists as changed since the takeover, to leave as they are, `restore` those of its `restorable` to have as they were before it, with what they hold now kept as a local backup; `copies` says for each link of its `edited_copies` which content the link shows",
            schema(&[("batch", string()), ("keep", strings()), ("restore", strings()), ("copies", copies()), ("plan", sha256())], &["batch"])),
        // Import
        op("import.preview", "A4", RA, Never,
            "Preview importing one agent root: sources, target repository paths and content digests",
            schema(&[("agent", id()), ("root", string()), ("select", ids())], &["agent", "root"])),
        op("import.commit", "A4", WA, Risk,
            "Commit exactly the previewed repository change set; native files are never written",
            schema(&[("agent", id()), ("root", string()), ("select", ids()), ("preview", sha256())], &["agent", "root", "preview"])),
        op("import.batch_preview","B7",RA,Never,
            "Review native sources and explicit per-item choices, with no private input values",batch(false)),
        op("import.batch_commit","B7",WNA,Always,
            "Recheck and publish the selected batch with all encrypted items in one verified commit",batch(true)),
        // Layouts
        op("layout.list", "B2", R, Never,
            "List layouts and their targets",
            none()),
        op("layout.preview_switch", "B2", RA, Never,
            "Preview switching layout: targets added, kept and removed",
            schema(&[("layout", id())], &["layout"])),
        op("layout.select", "B2", WA, Risk,
            "Switch this machine to a layout from an exact preview",
            schema(&[("layout", id()), ("plan", sha256())], &["layout", "plan"])),
        op("layout.vars", "B2", RA, Never,
            "List the variables of a layout: its defaults, this machine's values and who needs them",
            schema(&[("layout", id())], &[])),
        op("layout.preview_vars", "B2", RA, Never,
            "Preview giving layout variables a value on this machine: targets, connections and files that change",
            schema(&[("vars", vars())], &["vars"])),
        op("layout.set_vars", "B2", WA, Risk,
            "Set or remove this machine's values of layout variables from an exact preview",
            schema(&[("vars", vars()), ("plan", sha256())], &["vars", "plan"])),
        op("layout.save_from_local", "M2", WA, Risk,
            "Save this machine's differences as a new layout",
            schema(&[("layout", id())], &["layout"])),
        // Sync
        op("sync.remove_path_backup", "C1", WA, Always,
            "Remove a verified, unmodified local path repair backup by its original commit",
            schema(&[("commit",string())],&["commit"])),
        op("sync.repair", "C1", WNA, Always,
            "Repair non-NFC skill paths, pass over old mistakes in the history of the remote that its newest version no longer has, review staging, resume an interrupted import, quarantine an unpublished tip and abandon it, give up an interrupted publication or push it again after the remote was taken back, or rebuild a damaged device record",
            schema(&[("action",one_of(&["review_main","resume_import","abandon","normalize_paths","skip_history","give_up","publish_again","rebuild_record"]))],&["action"])),
        op("sync.rebuild", "C1", WNA, Always,
            "Quarantine unpublished history and rebuild from the trusted remote, retaining only explicitly selected paths",
            schema(&[("paths",strings())],&[])),
        op("sync.status", "C1", R, Never,
            "Unpushed commits, oldest backlog, last fetch, blocked entries",
            none()),
        op("sync.check", "C1", RA, Never,
            "Run the pre-commit and pre-push checks without committing or pushing",
            none()),
        op("sync.run", "A6", WNA, Risk,
            "Fetch, validate and merge in isolation, apply by risk and fast-forward push",
            none()),
        op("sync.held", "C4", RA, Never,
            "List frozen changes awaiting confirmation, from the effective version to the latest candidate",
            none()),
        // Accepting a frozen change always asks, even when it carries no high-risk effect
        // (ask-first and `off` entries); C4's `Prepared::confirm` is `Always` for it (D1).
        op("sync.decide", "C4", WA, Always,
            "Accept, defer or revoke one frozen change (`item`), or all or some `items` of one entry of `code_changes` in `sync.held`. Accepting one accepts what its `with` lists too",
            schema(&[("item", string()), ("decision", one_of(&["accept", "defer", "revoke"])), ("version", sha256()), ("plan", sha256()),
                ("items", versioned_items())], &["decision"])),
        op("sync.undo_apply", "C4", WA, Risk,
            "Undo one automatic apply on this machine without touching later changes",
            schema(&[("record", string()), ("revert_repository", json!({"type": "boolean"}))], &["record"])),
        op("sync.unpin", "C4", WA, Always,
            "Remove the local pin of one entry (`item`) and classify it again on the next sync, or of the `items` of one entry of `declined` in `sync.held`: their code change is asked about again at once",
            schema(&[("item",string()),("version",sha256()),("items",versioned_items())],&[])),
        op("sync.acknowledge", "C4", WA, Always,
            "Acknowledge the offline summary, automatic apply notices or first-use disclosure",
            schema(&[("kind",one_of(&["summary","notices","disclosure"])),("plan",sha256())],&[])),
        op("sync.resolve", "C1", WNA, Always,
            "Resolve source conflicts together against both reviewed parents, then apply by risk",
            schema(&[("entry", string()), ("choice", one_of(&["local", "remote", "merged"])), ("content", string()),
                ("version", sha256()),
                ("others",json!({"type":"object","propertyNames":string(),"additionalProperties":one_of(&["local","remote"])}))], &["entry", "choice"])),
        // Secrets and devices. Secret values and passphrases never travel as parameters; the
        // confirming interface collects them.
        op("secret.list", "C2", R, Never,
            "List secret names and states, never values",
            none()),
        op("secret.set", "C2", WA, Always,
            "Set a secret value entered on this machine; stays a local draft until published",
            schema(&[("id", id())], &["id"])),
        op("secret.forget", "C2", WNA, Risk,
            "Remove a secret",
            schema(&[("id", id())], &["id"])),
        op("secret.publish", "C2", WNA, Risk,
            "Re-encrypt and publish secrets serially against the current recipient generation",
            none()),
        op("secret.grant", "C3", WA, Always,
            "Release a secret to one connection of a target, with its program or address",
            schema(&[("id", id()), ("target", string()), ("entry", id()), ("program_path", string())], &["id", "target"])),
        op("secret.grant_again", "C3", WA, Always,
            "Release several connections with one confirmation: `again` in `secret.list` (released before, does not count any more), or the places in `items`. A place of `first` is only taken when `items` names it",
            schema(&[("items", json!({"type":"array","minItems":1,"uniqueItems":true,
                "items":schema(&[("target", string()), ("entry", id()), ("program_path", string())], &["target", "entry"])}))], &[])),
        op("secret.revoke", "C3", WA, Always,
            "Take a released secret back out of an agent's file now; its name stays there",
            schema(&[("id", id()), ("target", string()), ("entry", id())], &["id", "target"])),
        op("device.list", "C2", RA, Never,
            "List devices and recipients",
            none()),
        op("device.setup", "C2", WA, Always,
            "Choose local key storage before enrolling this device",
            schema(&[("backend",one_of(&["file","keychain"]))],&["backend"])),
        op("device.request", "C2", WNA, Risk,
            "Request to join as a new device",
            none()),
        op("device.approve", "C2", WNA, Always,
            "Approve a pairing request after checking its code",
            schema(&[("device", id())], &["device"])),
        op("device.confirm_recipient", "C2", WA, Always,
            "Confirm a new recipient list on this machine",
            schema(&[("generation", json!({"type": "integer", "minimum": 1}))], &["generation"])),
        op("device.revoke", "C2", WNA, Risk,
            "Revoke a device and re-encrypt for the remaining recipients",
            schema(&[("device", id())], &["device"])),
        op("recovery.create", "C2", WNA, Always,
            "Create or replace the recovery key; the passphrase is entered on this machine",
            none()),
        op("merge_driver.register", "M2", WA, Always,
            "Map a merge driver ID to a trusted local program and hash",
            schema(&[("id", id())], &["id"])),
        // Adapters
        op("adapter.list", "B3", RA, Never,
            "List built-in, installed and repository-carried adapters with trust state",
            none()),
        op("adapter.install", "M3", WA, Always,
            "Install an adapter on this machine; a subprocess adapter is fully trusted once installed",
            schema(&[("id", id())], &["id"])),
        op("adapter.trust", "M3", WA, Always,
            "Trust an adapter by hash on this machine",
            schema(&[("id", id()), ("sha256", sha256())], &["id", "sha256"])),
        // 0.7 migration (reads only a person-made read-only snapshot)
        op("migrate07.preview", "M2", RA, Never,
            "Preview importing a read-only snapshot of a 0.7 plaintext vault",
            schema(&[("snapshot", string())], &["snapshot"])),
        op("migrate07.commit", "M2", WA, Risk,
            "Commit the previewed 0.7 import",
            schema(&[("snapshot", string()), ("preview", sha256())], &["snapshot", "preview"])),
    ]
}
