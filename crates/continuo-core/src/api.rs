use crate::{
    adapters::{LaunchRequest, Registry},
    capability, composition, crypto, deployment, identity, identity_scope, mcp,
    model::ACTIVE_KINDS,
    native, process, session, skill, skill_scope,
    store::Store,
    sync, task, workspace, Error, Result,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
pub struct Policy {
    pub writes: bool,
    pub sync: bool,
    pub admin: bool,
    pub probes: bool,
    pub processes: bool,
}
impl Policy {
    pub fn local_user() -> Self {
        Self {
            writes: true,
            sync: false,
            admin: true,
            probes: false,
            processes: false,
        }
    }
    pub fn read_only() -> Self {
        Self {
            writes: false,
            sync: false,
            admin: false,
            probes: false,
            processes: false,
        }
    }
}

#[derive(Serialize)]
pub struct Operation {
    pub method: &'static str,
    pub tool: String,
    pub description: &'static str,
    pub input_schema: Value,
    pub writes: bool,
    pub network: bool,
    pub admin: bool,
    pub execution: bool,
}
fn op(
    method: &'static str,
    description: &'static str,
    properties: Value,
    required: &[&str],
    writes: bool,
    network: bool,
    admin: bool,
) -> Operation {
    Operation {
        method,
        tool: format!("continuo_{}", method.replace('.', "_")),
        description,
        input_schema: json!({"type":"object","properties":properties,"required":required,"additionalProperties":false}),
        writes,
        network,
        admin,
        execution: matches!(method, "mcp.probe" | "process.start"),
    }
}
pub fn operations() -> Vec<Operation> {
    operations_for(&Registry::default())
}
fn operations_for(registry: &Registry) -> Vec<Operation> {
    let string = json!({"type":"string","minLength":1});
    let data = json!({"type":"object"});
    let kind = json!({"type":"string","enum":ACTIVE_KINDS});
    let agent =
        json!({"type":"string","enum":registry.list().iter().map(|a| a.id).collect::<Vec<_>>()});
    vec![
        op(
            "system.status",
            "Local device, entity counts, conflicts and synchronization status",
            json!({}),
            &[],
            false,
            false,
            false,
        ),
        op(
            "system.describe",
            "Describe the operations enabled for this interface and their input schemas",
            json!({}),
            &[],
            false,
            false,
            false,
        ),
        op("workspace.inspect", "Inspect a virtual workspace, device-local project bindings and generated directories", json!({"id":string}), &["id"], false,false,false),
        op("workspace.map_project", "Bind or unbind an existing local project without copying source or changing repositories", json!({"id":string,"expected_revision":string,"expected_mapping_revision":string,"project_id":string,"path":{"type":"string"}}), &["id","expected_revision","expected_mapping_revision","project_id"],true,false,true),
        op("workspace.choose_directory", "Show the native macOS folder chooser on the device running the service",json!({"purpose":{"type":"string","enum":["source","search","clone"]}}), &["purpose"],false,false,true),
        op("workspace.find_projects", "Find candidates within one explicitly selected root; bounded, no network or automatic binding",json!({"id":string,"project_id":string,"root":string,"max_depth":{"type":"integer","minimum":0,"maximum":6}}), &["id","project_id","root"],false,false,true),
        op("workspace.clone_preview", "Preview the repository and new destination directory for explicit source checkout",json!({"id":string,"project_id":string,"parent":string,"directory_name":string}), &["id","project_id","parent","directory_name"],false,false,true),
        op("workspace.clone_project", "Clone Git or check out SVN after exact preview confirmation; bind locally and never overwrite source",json!({"id":string,"project_id":string,"parent":string,"directory_name":string,"plan_digest":string,"confirm_clone":{"type":"boolean"},"timeout_ms":{"type":"integer","minimum":100,"maximum":90000}}), &["id","project_id","parent","directory_name","plan_digest","confirm_clone"],true,true,true),
        op("workspace.preview", "Compose workspace instructions and on-demand resources for one adapter; no files written",json!({"id":string,"target_agent":agent}), &["id","target_agent"],false,false,true),
        op("workspace.generate", "Generate an immutable local workspace with verified source symlinks from an exact preview; never clones source or starts agents",json!({"id":string,"target_agent":agent,"plan_digest":string}), &["id","target_agent","plan_digest"],true,false,true),
        op("workspace.reveal", "Ask the macOS file manager to show a generated workspace directory; does not launch agents",json!({"id":string,"target_agent":agent}), &["id","target_agent"],false,false,true),
        op(
            "entity.list",
            "List active product objects; retired metadata remains accessible by ID and history",
            json!({"kind":kind,"include_deleted":{"type":"boolean"}}),
            &[],
            false,
            false,
            false,
        ),
        op(
            "entity.get",
            "Read all current heads of an entity, including tombstones",
            json!({"id":string}),
            &["id"],
            false,
            false,
            false,
        ),
        op("entity.history", "List up to 200 causal history references; timestamps never decide conflict winners",json!({"id":string}), &["id"],false,false,false),
        op("entity.history_version", "Read one caller-selected historical version belonging to the specified entity",json!({"id":string,"revision":string}), &["id","revision"],false,false,false),
        op("entity.restore", "Restore a caller-selected live historical version from the exact current tombstone; preserve history and revalidate links",json!({"id":string,"expected_revision":string,"source_revision":string}), &["id","expected_revision","source_revision"],true,false,false),
        op(
            "entity.create",
            "Create a synchronized object; use credential references, never secrets",
            json!({"kind":kind,"name":string,"data":data}),
            &["kind", "name", "data"],
            true,
            false,
            false,
        ),
        op(
            "entity.update",
            "Replace data or name using optimistic concurrency; fetch revision first",
            json!({"id":string,"expected_revision":string,"name":string,"data":data}),
            &["id", "expected_revision"],
            true,
            false,
            false,
        ),
        op(
            "entity.delete",
            "Create a tombstone; history is retained and deletion synchronizes",
            json!({"id":string,"expected_revision":string}),
            &["id", "expected_revision"],
            true,
            false,
            false,
        ),
        op(
            "entity.resolve",
            "Resolve a conflict with a new version referencing every current head",
            json!({"id":string,"expected_heads":{"type":"array","items":{"type":"string"},"minItems":2,"uniqueItems":true},"name":string,"data":data,"deleted":{"type":"boolean"}}),
            &["id", "expected_heads", "name", "data"],
            true,
            false,
            false,
        ),
        op("filesystem.browse", "Browse existing directories on the selected execution host without reading files or following links",json!({"path":string,"include_hidden":{"type":"boolean"}}),&[],false,false,true),
        op("system.version", "Report interface version, local index and implemented feature contracts",json!({}),&[],false,false,false),
        op("document.info", "Locate the device-local Markdown source files and format for one record",json!({"id":string}),&["id"],false,false,false),
        op("document.reconcile", "Reconcile external source edits and deletions into causal Markdown versions and rebuild the content index",json!({}),&[],true,false,false),
        op("identity.inspect", "Inspect a portable identity and check capability/MCP bindings without deploying them", json!({"id":string}), &["id"], false, false, false),
        op("identity.current", "Read device-local current identity, its selection revision and availability", json!({}), &[], false, false, false),
        op("identity.activate", "Select a live identity on this device with optimistic identity and selection revisions", json!({"id":string,"expected_revision":string,"expected_selection_revision":string}), &["id","expected_revision","expected_selection_revision"], true, false, false),
        op("identity.clear", "Clear device-local current identity using its selection revision", json!({"expected_selection_revision":string}), &["expected_selection_revision"], true, false, false),
        op("reference.read", "Read one reference body on demand; never preload into identity instructions",json!({"id":string}),&["id"],false,false,false),
        op("target.discover", "Discover native profile names and deployment paths on this device; never read credentials or session state",json!({"target_agent":agent,"config_root":string}),&["target_agent"],false,false,true),
        op("target.list", "List device-local native configuration targets and exact profile paths",json!({}),&[],false,false,false),
        op("target.map", "Bind a native agent instance/profile on this device; does not switch the running agent profile",json!({"id":string,"expected_revision":string,"target_agent":agent,"config_root":string,"profile":string,"label":string}),&["expected_revision","target_agent","config_root","profile","label"],true,false,true),
        op("target.settings", "Set device-local automatic update policy for an exact target revision; does not update native files",json!({"id":string,"expected_revision":string,"auto_update":{"type":"boolean"}}),&["id","expected_revision","auto_update"],true,false,true),
        op("target.remove", "Detach an exact local target, retaining native files and rollback backups",json!({"id":string,"expected_revision":string,"confirm_detach":{"type":"boolean"}}),&["id","expected_revision","confirm_detach"],true,false,true),
        op("target.restore", "Restore a detached local target without changing native files; reject occupied profile homes",json!({"id":string,"expected_revision":string}),&["id","expected_revision"],true,false,true),
        op("identity.bundle_preview", "Review identity, references, Skills and associated MCP as one complete application; blockers prevent partial writes", json!({"scope_id":string,"id":string,"include_mcp":{"type":"boolean"}}), &["scope_id"], false,false,true),
        op("identity.bundle_apply", "Apply the exact complete application with local journals and preserved manual disabled choices", json!({"scope_id":string,"id":string,"include_mcp":{"type":"boolean"},"plan_digest":string,"confirm_apply":{"type":"boolean"}}), &["scope_id","plan_digest","confirm_apply"], true,false,true),
        op("identity.scopes", "List configured identity instances and independent virtual workspaces", json!({}), &[], false,false,true),
        op("identity.scope_inspect", "Read actual native identity and on-demand reference files without composing a source or claiming current-session loading", json!({"scope_id":string}), &["scope_id"], false,false,true),
        op("identity.scope_preview", "Preview identity or preset deployment to an instance, or the workspace's configured composition; reference bodies remain on-demand", json!({"scope_id":string,"id":string}), &["scope_id"], false,false,true),
        op("identity.scope_apply", "Apply reviewed identity files with optimistic verification; workspace publication preserves earlier directories", json!({"scope_id":string,"id":string,"plan_digest":string,"confirm_apply":{"type":"boolean"}}), &["scope_id","plan_digest","confirm_apply"], true,false,true),
        op("configuration.rollback_preview", "Preview exact restoration of the previous application; externally edited files block rollback", json!({"target_id":string}), &["target_id"], false,false,true),
        op("configuration.preview", "Preview resident prompts, on-demand resource paths and exact native file differences for an identity or preset",json!({"id":string,"target_id":string}),&["id","target_id"],false,false,true),
        op("configuration.apply", "Apply an exact reviewed native preview, preserving unmanaged instructions and credentials; never execute/restart an agent",json!({"id":string,"target_id":string,"plan_digest":string,"confirm_apply":{"type":"boolean"}}),&["id","target_id","plan_digest","confirm_apply"],true,false,true),
        op("configuration.inspect", "Inspect native file integrity, source revisions and reload requirements; file update is not current-session loading",json!({"target_id":string}),&["target_id"],false,false,true),
        op("configuration.reconcile", "Detect source and mapping changes and refresh only previously applied targets with saved automatic-update permission; never restart agents", json!({}), &[], true,false,true),
        op("configuration.refresh", "Update previously applied targets after an explicit source edit; external file changes block automatic projection",json!({"changed_id":string}),&["changed_id"],true,false,true),
        op("configuration.rollback", "Restore previous native files only if current contents match the last application; never overwrite external edits",json!({"target_id":string,"expected_revision":string}),&["target_id","expected_revision"],true,false,true),
        op("skill.scopes","List registered native/profile and virtual workspace Skill scopes",json!({}),&[],false,false,false),
        op("skill.scope_inspect","Preview on-disk Skill availability and manifest-proven ownership; never claim runtime loading",json!({"scope_id":string,"inherited_target_id":string}),&["scope_id"],false,false,false),
        op("skill.scope_toggle","Enable or disable a library Skill in one exact device-local scope; preserve unmanaged files and workspace generations",json!({"scope_id":string,"id":string,"enabled":{"type":"boolean"},"snapshot":string,"expected_revision":string}),&["scope_id","id","enabled","snapshot","expected_revision"],true,false,true),
        op("skill.scope_read","Preview SKILL.md from one registered scope row",json!({"scope_id":string,"key":string,"inherited_target_id":string}),&["scope_id","key"],false,false,false),
        op("skill.scope_import_preview","Preview copying a selected unmanaged Skill to the library; preserve its native directory",json!({"scope_id":string,"key":string,"inherited_target_id":string}),&["scope_id","key"],true,false,true),
        op("skill.choose_source","Choose a complete Skill directory or ZIP on the service device",json!({"kind":{"type":"string","enum":["directory","zip"]}}),&["kind"],false,false,true),
        op("skill.preview_local", "Preview complete Skills from a selected local directory or ZIP; no installation or scripts",json!({"path":string}), &["path"],true,false,true),
        op("skill.preview_github", "Fetch only a user-provided GitHub repository/ref and preview its complete Skills; no global marketplace",json!({"url":string,"reference":string,"directory":string}), &["url"],true,true,true),
        op("skill.import", "Import an exact previewed immutable package, or update an exact Skill revision",json!({"ticket":string,"package_digest":string,"id":string,"expected_revision":string,"confirm_import":{"type":"boolean"}}), &["ticket","package_digest","confirm_import"],true,false,true),
        op("skill.inspect", "Inspect the complete Skill tree, portable provenance and device-local source",json!({"id":string}), &["id"],false,false,false),
        op("skill.read_file", "Read one selected package file for preview; no execution",json!({"id":string,"ticket":string,"package_digest":string,"revision":string,"relative":string}), &["relative"],false,false,false),
        op("skill.compare_preview","Compare one previewed package with an exact current Skill revision",json!({"id":string,"expected_revision":string,"ticket":string,"package_digest":string}),&["id","expected_revision","ticket"],false,false,false),
        op("skill.update_preview", "Check the recorded GitHub source and preview exact package changes",json!({"id":string}), &["id"],true,true,true),
        op("skill.versions", "List immutable package versions and causal references",json!({"id":string}), &["id"],false,false,false),
        op("skill.restore_version", "Create a new causal version using a chosen historical package; never overwrite history",json!({"id":string,"expected_revision":string,"revision":string}), &["id","expected_revision","revision"],true,false,true),
        op("skill.set_tags", "Set portable organization tags without modifying original Skill files or content review",json!({"id":string,"expected_revision":string,"tags":{"type":"array","maxItems":32,"items":{"type":"string","minLength":1,"maxLength":32}}}), &["id","expected_revision","tags"],true,false,false),
        op("capability.inspect", "Inspect text, content digest, provenance, dependency graph and agent applicability without granting permissions", json!({"id":string,"target_agent":agent}), &["id"], false, false, false),
        op("capability.import_text", "Import caller-supplied rule or skill text as an unreviewed record; no fetching, scripts or native installation", json!({"name":string,"body":string,"capability_type":{"type":"string","enum":["rule","skill"]},"version":string,"source_ref":string,"source_revision":string,"source_license":string}), &["name","body"], true, false, false),
        op("capability.review", "Acknowledge the exact content digest and revision; grants no runtime permissions", json!({"id":string,"expected_revision":string,"expected_digest":string}), &["id","expected_revision","expected_digest"], true, false, false),
        op("capability.prepare", "Resolve selected capabilities and dependencies into adapter-specific text applications; no execution or config writes", json!({"capability_ids":{"type":"array","items":{"type":"string"},"maxItems":64},"target_agent":agent}), &["capability_ids","target_agent"], false, false, false),
        op("mcp.install_recover", "Recover an interrupted native MCP write without overwriting external edits",json!({}), &[],true,false,true),
        op("mcp.install_forget", "Explicitly detach an MCP management binding, preserving native entries and external edits",json!({"target_id":string,"id":string,"expected_revision":string}), &["target_id","id","expected_revision"],true,false,true),
        op("mcp.install_import_preview", "Preview importing an external native MCP; secret values never enter portable definitions",json!({"target_id":string,"key":string}), &["target_id","key"],false,false,true),
        op("mcp.install_import", "Import and explicitly adopt an exact native MCP, keeping credentials local and original config unchanged",json!({"target_id":string,"key":string,"plan_digest":string,"name":string,"confirm_import":{"type":"boolean"}}), &["target_id","key","plan_digest","name","confirm_import"],true,false,true),
        op("mcp.scopes","List native instances and independent virtual workspaces with adapter MCP support",json!({}),&[],false,false,false),
        op("mcp.scope_inspect","Inspect redacted native MCP configuration for an instance or workspace",json!({"scope_id":string}),&["scope_id"],false,false,false),
        op("mcp.scope_preview","Preview MCP enable/disable in an instance or a new immutable workspace generation",json!({"scope_id":string,"id":string,"enabled":{"type":"boolean"},"snapshot":string}),&["scope_id","id","enabled","snapshot"],false,false,true),
        op("mcp.scope_apply","Apply an exact reviewed MCP scope plan; preserve prior workspace generations",json!({"scope_id":string,"id":string,"enabled":{"type":"boolean"},"plan_digest":string,"confirm_apply":{"type":"boolean"}}),&["scope_id","id","enabled","plan_digest","confirm_apply"],true,false,true),
        op("mcp.install_inspect", "Inspect registered target MCP entries with redacted native values and proven ownership",json!({"target_id":string}), &["target_id"], false,false,false),
        op("mcp.install_preview", "Preview an exact native MCP enable/disable plan; preserve external entries and reject collisions",json!({"target_id":string,"id":string,"enabled":{"type":"boolean"},"snapshot":string}), &["target_id","id","enabled","snapshot"], false,false,true),
        op("mcp.install_apply", "Apply a reviewed native MCP plan with revision checks and local recovery journal; never start an agent",json!({"target_id":string,"id":string,"enabled":{"type":"boolean"},"plan_digest":string,"confirm_apply":{"type":"boolean"}}), &["target_id","id","enabled","plan_digest","confirm_apply"], true,false,true),
        op("mcp.inspect", "Inspect portable definition, device mapping, adaptation, connection state and interface authorization", json!({"id":string,"target_agent":agent}), &["id","target_agent"], false, false, false),
        op("mcp.map", "Set device-local executable/argv/environment references with definition and mapping revision checks", json!({"id":string,"expected_revision":string,"expected_mapping_revision":string,"mapping":data}), &["id","expected_revision","expected_mapping_revision","mapping"], true, false, true),
        op("mcp.clear_mapping", "Clear only the device-local MCP mapping; portable definition remains", json!({"id":string,"expected_mapping_revision":string}), &["id","expected_mapping_revision"], true, false, true),
        op("mcp.prepare", "Generate adapter registration document data for one MCP definition; no config writes or execution", json!({"id":string,"expected_revision":string,"target_agent":agent}), &["id","target_agent"], false, false, false),
        op("mcp.probe", "Explicit bounded stdio initialize/catalog check of the confirmed local command; never call tools", json!({"id":string,"expected_revision":string,"expected_mapping_revision":string,"probe_id":string,"confirm_execution":{"type":"boolean"},"timeout_ms":{"type":"integer","minimum":100,"maximum":5000}}), &["id","expected_revision","expected_mapping_revision","probe_id","confirm_execution"], true, false, true),
        op("mcp.cancel", "Request cancellation of the exact currently running check; does not change persistent authorization", json!({"id":string,"probe_id":string}), &["id","probe_id"], true, false, true),
        op("task.inspect", "Read task context, allowed status transitions and handoff readiness", json!({"id":string}), &["id"], false, false, false),
        op("task.transition", "Move task to an allowed state with a recorded reason; done requires a completion summary", json!({"id":string,"expected_revision":string,"status":{"type":"string","enum":task::STATES},"reason":string}), &["id","expected_revision","status","reason"], true, false, false),
        op("task.progress", "Append a progress entry and user-recorded checks to the exact expected task revision", json!({"id":string,"expected_revision":string,"summary":string,"checks":{"type":"array","items":{"type":"string"},"maxItems":128}}), &["id","expected_revision","summary"], true, false, false),
        op("task.decision", "Append a decision with its rationale to the exact expected task revision", json!({"id":string,"expected_revision":string,"summary":string,"reason":string}), &["id","expected_revision","summary","reason"], true, false, false),
        op("task.artifact", "Record a portable artifact reference and user verification notes; no file upload", json!({"id":string,"expected_revision":string,"title":string,"reference":string,"verification":string}), &["id","expected_revision","title","reference"], true, false, false),
        op("task.handoff", "Build a revision-bound task packet with identity, progress, decisions, artifacts and preflight checklist", json!({"task_id":string,"target_agent":agent,"expected_revision":string}), &["task_id","target_agent"], false, false, false),
        op("session.register", "Register a caller-supplied session reference; no history discovery or execution", json!({"name":string,"data":data}), &["name","data"], true,false,false),
        op("session.inspect", "Inspect logical links and device-local resume prerequisites; status is user recorded", json!({"id":string}), &["id"],false,false,false),
        op("session.transition", "Record a status change and reason; never terminate or start an agent process", json!({"id":string,"expected_revision":string,"status":{"type":"string","enum":session::STATES},"reason":string}), &["id","expected_revision","status","reason"],true,false,false),
        op("session.map", "Map local runtime and cwd and record caller confirmation of native state; no account login or history access", json!({"id":string,"expected_revision":string,"expected_mapping_revision":string,"mapping":data}), &["id","expected_revision","expected_mapping_revision","mapping"],true,false,true),
        op("session.clear_mapping", "Clear device-local resume environment with a revision tombstone", json!({"id":string,"expected_mapping_revision":string}), &["id","expected_mapping_revision"],true,false,true),
        op("session.resume_plan", "Prepare native resume argv on this device; does not execute or reapply identity instructions", json!({"id":string,"expected_revision":string,"expected_mapping_revision":string}), &["id","expected_revision","expected_mapping_revision"],false,false,false),
        op("session.packet", "Build portable task and session summary context for another agent, without native session ID or internal state transfer", json!({"id":string,"expected_revision":string,"target_agent":agent,"expected_task_revision":string}), &["id","expected_revision","target_agent","expected_task_revision"],false,false,false),
        op("session.continue_plan", "Prepare a fresh target-agent launch plan using a revision-bound session context packet", json!({"id":string,"expected_revision":string,"target_agent":agent,"expected_task_revision":string,"cwd":string}), &["id","expected_revision","target_agent","expected_task_revision","cwd"],false,false,false),
        op(
            "agent.list",
            "Describe registered agent adapters and their limits",
            json!({}),
            &[],
            false,
            false,
            false,
        ),
        op(
            "agent.prepare",
            "Prepare argv and environment without starting an agent or editing native config",
            json!({"agent":agent,"cwd":string,"prompt":string,"native_session_id":string,"identity_id":string,"use_current_identity":{"type":"boolean"},"task_id":string,"expected_task_revision":string,"capability_ids":{"type":"array","items":{"type":"string"},"maxItems":64}}),
            &["agent", "cwd"],
            false,
            false,
            false,
        ),
        op(
            "agent.mcp_registration",
            "Produce registration document data for the selected agent; does not write config",
            json!({"agent":agent,"executable":string,"data_dir":string,"allow_writes":{"type":"boolean"},"allow_sync":{"type":"boolean"},"allow_admin":{"type":"boolean"}}),
            &["agent", "executable", "data_dir"],
            false,
            false,
            false,
        ),
        op("process.list", "List up to 100 device-local simulation runs; no native agent execution or portable runtime state",json!({}),&[],false,false,false),
        op("process.inspect", "Read bounded output and lease-based ownership for one simulation run; PID is informational only",json!({"run_id":string}),&["run_id"],false,false,false),
        op("process.start", "Explicitly launch only the built-in Continuo simulator in the exact generated home; never execute agent or MCP commands",json!({"target_agent":agent,"expected_revision":string,"run_id":string,"confirm_simulation":{"type":"boolean"},"duration_ms":{"type":"integer","minimum":100,"maximum":10000},"timeout_ms":{"type":"integer","minimum":100,"maximum":15000},"exit_code":{"type":"integer","minimum":0,"maximum":125},"output_bytes":{"type":"integer","minimum":0,"maximum":131072},"ignore_stop":{"type":"boolean"}}),&["target_agent","expected_revision","run_id","confirm_simulation"],true,false,true),
        op("process.stop", "Confirm cancellation of the exact run revision; supervisor signals only its owned child, never a saved PID",json!({"run_id":string,"expected_control_revision":string,"confirm_stop":{"type":"boolean"}}),&["run_id","expected_control_revision","confirm_stop"],true,false,true),
        op("process.recover", "Confirm interruption after loss of the supervisor lease; does not kill or adopt a persisted PID, nor auto-restart",json!({"run_id":string,"expected_control_revision":string,"confirm_recovery":{"type":"boolean"}}),&["run_id","expected_control_revision","confirm_recovery"],true,false,true),
        op("deployment.inspect", "Inspect device-local generated configuration selection and file integrity; no account authentication",json!({"target_agent":agent}),&["target_agent"],false,false,false),
        op("deployment.plan", "Preview a single MCP native file for a new generated home; never merge personal configuration",json!({"target_agent":agent,"mcp_id":string}),&["target_agent","mcp_id"],false,false,false),
        op("deployment.apply", "Apply the exact reviewed plan to a new device-local home and CAS-select it; never execute an agent or copy credentials",json!({"target_agent":agent,"mcp_id":string,"expected_revision":string,"plan_digest":string,"confirm_generated_home":{"type":"boolean"}}),&["target_agent","mcp_id","expected_revision","plan_digest","confirm_generated_home"],true,false,true),
        op("deployment.rollback", "CAS-select a caller-chosen previous complete generated home, retaining files and runtime state; never stop a process",json!({"target_agent":agent,"expected_revision":string,"target_revision":string}),&["target_agent","expected_revision","target_revision"],true,false,true),
        op("deployment.launch_plan", "Prepare argv and a clean explicit environment for the exact generated home; no execution, login, keychain or project isolation",json!({"target_agent":agent,"expected_revision":string,"cwd":string,"prompt":string}),&["target_agent","expected_revision","cwd"],false,false,false),
        op(
            "session.handoff",
            "Build explicit task context for another agent; never migrate internal state",
            json!({"task_id":string,"target_agent":agent,"expected_revision":string}),
            &["task_id", "target_agent"],
            false,
            false,
            false,
        ),
        op("sync.inspect", "Read local settings, key readiness, last observed pending counts, conflicts and current job without network access",json!({}),&[],false,false,false),
        op("sync.job", "Read the exact synchronization job and publication certainty before retrying",json!({"run_id":string}),&["run_id"],false,false,false),
        op("sync.cancel", "Request cancellation of the exact running job; publication may already have completed",json!({"run_id":string}),&["run_id"],true,false,false),
        op("sync.preview", "Validate the remote snapshot and pending counts without importing or publishing events",json!({"run_id":string,"timeout_ms":{"type":"integer","minimum":100,"maximum":90000}}),&[],true,true,false),
        op("sync.set_enabled", "Pause or resume synchronization on this device; does not revoke keys or erase remote history",json!({"expected_config_revision":string,"enabled":{"type":"boolean"}}),&["expected_config_revision","enabled"],true,false,true),
        op(
            "sync.key_generate",
            "Generate a non-overwriting 32-byte key file; keep it outside the Git repository",
            json!({"path":string}),
            &["path"],
            true,
            false,
            true,
        ),
        op(
            "sync.configure",
            "Configure user-owned GitHub storage and an existing local encryption key",
            json!({"remote":string,"key_file":string,"expected_config_revision":string}),
            &["remote", "key_file"],
            true,
            false,
            true,
        ),
        op(
            "sync.run",
            "Exchange encrypted immutable events with bounded cancellation; uncertain publication is resolved by safe refetch and deduplication",
            json!({"run_id":string,"timeout_ms":{"type":"integer","minimum":100,"maximum":90000}}),
            &[],
            true,
            true,
            false,
        ),
    ]
}

pub struct Service {
    pub store: Store,
    pub registry: Registry,
    pub policy: Policy,
    pub simulator: Option<PathBuf>,
}
impl Service {
    pub fn open(path: &Path, policy: Policy) -> Result<Self> {
        Ok(Self {
            store: Store::open(path)?,
            registry: Registry::default(),
            policy,
            simulator: None,
        })
    }
    /// Interface supplies its own trusted executable; API input cannot select a program.
    pub fn with_simulator(mut self, path: PathBuf) -> Self {
        self.simulator = Some(path);
        self
    }
    fn execution_allowed(&self, method: &str) -> bool {
        if method == "process.start" {
            self.policy.processes
        } else {
            self.policy.probes
        }
    }
    pub fn available(&self) -> Vec<Operation> {
        operations_for(&self.registry)
            .into_iter()
            .filter(|o| {
                (!o.writes || self.policy.writes)
                    && (!o.network || self.policy.sync)
                    && (!o.admin || self.policy.admin)
                    && (!o.execution || self.execution_allowed(o.method))
            })
            .collect()
    }
    pub fn call(&self, method: &str, params: Value) -> Result<Value> {
        let mut result = self.call_inner(method, params);
        if result.is_ok()
            && self.policy.writes
            && self.policy.admin
            && [
                "entity.create",
                "entity.update",
                "entity.resolve",
                "entity.restore",
                "skill.import",
                "skill.update",
                "skill.rollback",
                "skill.restore_version",
                "capability.review",
                "skill.review",
                "mcp.map",
                "mcp.clear_mapping",
                "document.reconcile",
            ]
            .contains(&method)
        {
            // Configuration errors must not turn a committed content save into an uncertain failure.
            let refresh = native::reconcile(&self.store, &self.registry)
                .unwrap_or_else(|e| json!({"changed":false,"error":e}));
            if let Ok(Value::Object(ref mut value)) = result {
                value.insert("configuration_updates".into(), refresh);
            }
        }
        if self.store.conn.is_autocommit() {
            crate::markdown::flush_metadata(&self.store)?;
        }
        result
    }
    fn call_inner(&self, method: &str, params: Value) -> Result<Value> {
        let operation = operations_for(&self.registry)
            .into_iter()
            .find(|o| o.method == method)
            .ok_or_else(|| Error::new("unknown_method", "Unknown API method"))?;
        if (operation.writes && !self.policy.writes)
            || (operation.network && !self.policy.sync)
            || (operation.admin && !self.policy.admin)
            || (operation.execution && !self.execution_allowed(method))
        {
            return Err(Error::new(
                "permission_denied",
                "Operation is not enabled for this interface",
            ));
        }
        validate(&operation.input_schema, &params)?;
        crate::markdown::refresh(&self.store)?;
        let text = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_str)
                .ok_or_else(|| Error::new("invalid_params", format!("Missing string: {key}")))
        };
        if ["entity.create", "entity.update", "entity.resolve"].contains(&method) {
            if let Some(data) = params.get("data") {
                let is_capability =
                    params.get("kind").and_then(Value::as_str) == Some("capability")
                        || params.get("id").and_then(Value::as_str).is_some_and(|id| {
                            self.store.get(id).is_ok_and(|v| v.kind == "capability")
                        });
                if is_capability {
                    for id in capability::Profile::parse(data)?.agent_targets {
                        self.registry.get(&id)?;
                    }
                }
            }
        }
        match method {
            "system.version" => Ok(
                json!({"version":env!("CARGO_PKG_VERSION"),"api_version":"1","local_index":10,"features":["bundle_application","source_reconcile","directory_browse"],"agents":self.registry.list().iter().map(|a|a.id).collect::<Vec<_>>()}),
            ),
            "filesystem.browse" => crate::filesystem::browse(
                params.get("path").and_then(Value::as_str),
                params["include_hidden"] == true,
            ),
            "system.status" => self.store.status(),
            "workspace.inspect" => workspace::inspect(&self.store, text("id")?),
            "workspace.map_project" => workspace::map_project(
                &self.store,
                text("id")?,
                text("expected_revision")?,
                text("expected_mapping_revision")?,
                text("project_id")?,
                params
                    .get("path")
                    .and_then(Value::as_str)
                    .filter(|p| !p.is_empty()),
            ),
            "workspace.choose_directory" => workspace::choose_directory(text("purpose")?),
            "workspace.find_projects" => workspace::find_projects(
                &self.store,
                text("id")?,
                text("project_id")?,
                text("root")?,
                params["max_depth"].as_u64().unwrap_or(3),
            ),
            "workspace.clone_preview" => workspace::clone_preview(
                &self.store,
                text("id")?,
                text("project_id")?,
                text("parent")?,
                text("directory_name")?,
            ),
            "workspace.clone_project" => workspace::clone_project(
                &self.store,
                text("id")?,
                text("project_id")?,
                text("parent")?,
                text("directory_name")?,
                text("plan_digest")?,
                params["confirm_clone"] == true,
                params["timeout_ms"].as_u64().unwrap_or(90000),
            ),
            "workspace.preview" => workspace::preview(
                &self.store,
                &self.registry,
                text("id")?,
                text("target_agent")?,
            ),
            "workspace.generate" => workspace::generate(
                &self.store,
                &self.registry,
                text("id")?,
                text("target_agent")?,
                text("plan_digest")?,
            ),
            "workspace.reveal" => {
                workspace::reveal(&self.store, text("id")?, text("target_agent")?)
            }
            "document.info" => crate::markdown::info(&self.store, text("id")?),
            "document.reconcile" => self.store.status(),
            "system.describe" => Ok(json!({"operations":self.available()})),
            "entity.list" => Ok(
                json!({"entities":self.store.list(params.get("kind").and_then(Value::as_str),params.get("include_deleted").and_then(Value::as_bool).unwrap_or(false))?.into_iter().filter(|e|ACTIVE_KINDS.contains(&e.kind.as_str())).collect::<Vec<_>>()}),
            ),
            "entity.get" => Ok(serde_json::to_value(self.store.get(text("id")?)?)?),
            "entity.history" => self.store.history(text("id")?),
            "entity.history_version" => Ok(serde_json::to_value(
                self.store.history_version(text("id")?, text("revision")?)?,
            )?),
            "entity.restore" => Ok(serde_json::to_value(self.store.restore(
                text("id")?,
                text("expected_revision")?,
                text("source_revision")?,
            )?)?),
            "entity.create" => Ok(serde_json::to_value(self.store.create(
                text("kind")?,
                text("name")?,
                params["data"].clone(),
            )?)?),
            "entity.update" | "entity.delete" => Ok(serde_json::to_value(self.store.update(
                text("id")?,
                text("expected_revision")?,
                params.get("name").and_then(Value::as_str),
                params.get("data").cloned(),
                method == "entity.delete",
            )?)?),
            "entity.resolve" => {
                let heads: Vec<String> = serde_json::from_value(params["expected_heads"].clone())?;
                Ok(serde_json::to_value(
                    self.store.resolve(
                        text("id")?,
                        &heads,
                        text("name")?,
                        params["data"].clone(),
                        params
                            .get("deleted")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    )?,
                )?)
            }
            "identity.inspect" => identity::inspect(&self.store, text("id")?),
            "reference.read" => Ok(serde_json::to_value(composition::live(
                &self.store,
                text("id")?,
                "reference",
            )?)?),
            "target.discover" => native::discover(
                self.registry.get(text("target_agent")?)?,
                params.get("config_root").and_then(Value::as_str),
            ),
            "target.list" => native::list(&self.store, &self.registry),
            "target.map" => native::map(&self.store, &self.registry, &params),
            "target.settings" => native::settings(
                &self.store,
                text("id")?,
                text("expected_revision")?,
                params["auto_update"].as_bool().unwrap(),
            ),
            "target.remove" => native::remove(
                &self.store,
                text("id")?,
                text("expected_revision")?,
                params["confirm_detach"].as_bool().unwrap(),
            ),
            "target.restore" => native::restore_target(
                &self.store,
                &self.registry,
                text("id")?,
                text("expected_revision")?,
            ),
            "identity.scopes" => identity_scope::scopes(&self.store, &self.registry),
            "identity.scope_inspect" => {
                identity_scope::inspect(&self.store, &self.registry, text("scope_id")?)
            }
            "identity.bundle_preview" => identity_scope::bundle_preview(
                &self.store,
                &self.registry,
                text("scope_id")?,
                params.get("id").and_then(Value::as_str),
                params["include_mcp"] != false,
            ),
            "identity.bundle_apply" => identity_scope::bundle_apply(
                &self.store,
                &self.registry,
                text("scope_id")?,
                params.get("id").and_then(Value::as_str),
                text("plan_digest")?,
                params["confirm_apply"] == true,
                params["include_mcp"] != false,
            ),
            "identity.scope_preview" => identity_scope::preview(
                &self.store,
                &self.registry,
                text("scope_id")?,
                params.get("id").and_then(Value::as_str),
            ),
            "identity.scope_apply" => identity_scope::apply(
                &self.store,
                &self.registry,
                text("scope_id")?,
                params.get("id").and_then(Value::as_str),
                text("plan_digest")?,
                params["confirm_apply"].as_bool().unwrap_or(false),
            ),
            "configuration.rollback_preview" => {
                native::rollback_preview(&self.store, &self.registry, text("target_id")?)
            }
            "configuration.preview" => {
                native::preview(&self.store, &self.registry, text("id")?, text("target_id")?)
            }
            "configuration.apply" => native::apply(
                &self.store,
                &self.registry,
                text("id")?,
                text("target_id")?,
                text("plan_digest")?,
                params["confirm_apply"].as_bool().unwrap(),
            ),
            "configuration.inspect" => {
                native::inspect(&self.store, &self.registry, text("target_id")?)
            }
            "configuration.reconcile" => native::reconcile(&self.store, &self.registry),
            "configuration.refresh" => {
                native::refresh(&self.store, &self.registry, text("changed_id")?)
            }
            "configuration.rollback" => native::rollback(
                &self.store,
                &self.registry,
                text("target_id")?,
                text("expected_revision")?,
            ),
            "identity.current" => identity::current(&self.store),
            "identity.activate" => identity::select(
                &self.store,
                text("expected_selection_revision")?,
                Some((text("id")?, text("expected_revision")?)),
            ),
            "identity.clear" => {
                identity::select(&self.store, text("expected_selection_revision")?, None)
            }
            "skill.scopes" => skill_scope::scopes(&self.store, &self.registry),
            "skill.scope_inspect" => skill_scope::inspect(
                &self.store,
                &self.registry,
                text("scope_id")?,
                params["inherited_target_id"].as_str(),
            ),
            "skill.scope_toggle" => skill_scope::toggle(
                &self.store,
                &self.registry,
                text("scope_id")?,
                text("id")?,
                params["enabled"]
                    .as_bool()
                    .ok_or_else(|| Error::new("invalid_params", "enabled must be boolean"))?,
                text("snapshot")?,
                text("expected_revision")?,
            ),
            "skill.scope_read" => skill_scope::read(
                &self.store,
                &self.registry,
                text("scope_id")?,
                text("key")?,
                params["inherited_target_id"].as_str(),
            ),
            "skill.scope_import_preview" => skill_scope::import_preview(
                &self.store,
                &self.registry,
                text("scope_id")?,
                text("key")?,
                params["inherited_target_id"].as_str(),
            ),
            "skill.choose_source" => skill::choose_source(text("kind")?),
            "skill.preview_local" => skill::preview_local(&self.store, text("path")?),
            "skill.preview_github" => skill::preview_github(
                &self.store,
                text("url")?,
                params["reference"].as_str(),
                params["directory"].as_str(),
            ),
            "skill.import" => skill::import(
                &self.store,
                text("ticket")?,
                text("package_digest")?,
                params["id"].as_str(),
                params["expected_revision"].as_str(),
                params["confirm_import"] == true,
            ),
            "skill.inspect" => skill::inspect(&self.store, text("id")?),
            "skill.read_file" => skill::read_file(
                &self.store,
                params["id"].as_str(),
                params["ticket"].as_str(),
                params["package_digest"].as_str(),
                params["revision"].as_str(),
                text("relative")?,
            ),
            "skill.compare_preview" => skill::compare_preview(
                &self.store,
                text("id")?,
                text("expected_revision")?,
                text("ticket")?,
                params["package_digest"].as_str(),
            ),
            "skill.update_preview" => skill::update_preview(&self.store, text("id")?),
            "skill.versions" => skill::versions(&self.store, text("id")?),
            "skill.set_tags" => skill::set_tags(
                &self.store,
                text("id")?,
                text("expected_revision")?,
                &serde_json::from_value::<Vec<String>>(params["tags"].clone())?,
            ),
            "skill.restore_version" => skill::restore_version(
                &self.store,
                text("id")?,
                text("expected_revision")?,
                text("revision")?,
            ),
            "capability.inspect" => {
                let target = params.get("target_agent").and_then(Value::as_str);
                if let Some(id) = target {
                    self.registry.get(id)?;
                }
                capability::inspect(&self.store, text("id")?, target)
            }
            "capability.review" => capability::review(
                &self.store,
                text("id")?,
                text("expected_revision")?,
                text("expected_digest")?,
            ),
            "capability.prepare" => {
                let ids: Vec<String> = serde_json::from_value(params["capability_ids"].clone())?;
                capability::prepare(&self.store, &ids, self.registry.get(text("target_agent")?)?)
            }
            "capability.import_text" => {
                let mut data = params.clone();
                data.as_object_mut().unwrap().remove("name");
                data["reviewed_digest"] = Value::Null;
                Ok(serde_json::to_value(self.store.create(
                    "capability",
                    text("name")?,
                    data,
                )?)?)
            }
            "mcp.install_recover" => mcp::install::recover_installation(&self.store),
            "mcp.install_forget" => mcp::install::forget(
                &self.store,
                &self.registry,
                text("target_id")?,
                text("id")?,
                text("expected_revision")?,
            ),
            "mcp.install_import_preview" => mcp::install::import_preview(
                &self.store,
                &self.registry,
                text("target_id")?,
                text("key")?,
            ),
            "mcp.install_import" => mcp::install::import(
                &self.store,
                &self.registry,
                text("target_id")?,
                text("key")?,
                text("plan_digest")?,
                text("name")?,
                params["confirm_import"] == true,
            ),
            "mcp.scopes" => mcp::scope::scopes(&self.store, &self.registry),
            "mcp.scope_inspect" => {
                mcp::scope::inspect(&self.store, &self.registry, text("scope_id")?)
            }
            "mcp.scope_preview" => mcp::scope::preview(
                &self.store,
                &self.registry,
                text("scope_id")?,
                text("id")?,
                params["enabled"]
                    .as_bool()
                    .ok_or_else(|| Error::new("invalid_params", "enabled must be boolean"))?,
                text("snapshot")?,
            ),
            "mcp.scope_apply" => mcp::scope::apply(
                &self.store,
                &self.registry,
                text("scope_id")?,
                text("id")?,
                params["enabled"]
                    .as_bool()
                    .ok_or_else(|| Error::new("invalid_params", "enabled must be boolean"))?,
                text("plan_digest")?,
                params["confirm_apply"] == true,
            ),
            "mcp.install_inspect" => {
                mcp::install::inspect(&self.store, &self.registry, text("target_id")?)
            }
            "mcp.install_preview" => mcp::install::preview(
                &self.store,
                &self.registry,
                text("target_id")?,
                text("id")?,
                params["enabled"]
                    .as_bool()
                    .ok_or_else(|| Error::new("invalid_params", "enabled must be boolean"))?,
                text("snapshot")?,
            ),
            "mcp.install_apply" => mcp::install::apply(
                &self.store,
                &self.registry,
                text("target_id")?,
                text("id")?,
                params["enabled"]
                    .as_bool()
                    .ok_or_else(|| Error::new("invalid_params", "enabled must be boolean"))?,
                text("plan_digest")?,
                params["confirm_apply"] == true,
            ),
            "mcp.inspect" => mcp::inspect(
                &self.store,
                text("id")?,
                self.registry.get(text("target_agent")?)?,
                self.policy.probes,
            ),
            "mcp.map" => mcp::map(
                &self.store,
                text("id")?,
                text("expected_revision")?,
                text("expected_mapping_revision")?,
                params["mapping"].clone(),
            ),
            "mcp.clear_mapping" => {
                mcp::clear(&self.store, text("id")?, text("expected_mapping_revision")?)
            }
            "mcp.prepare" => mcp::prepare(
                &self.store,
                text("id")?,
                params.get("expected_revision").and_then(Value::as_str),
                self.registry.get(text("target_agent")?)?,
            ),
            "mcp.probe" => mcp::check(
                &self.store,
                text("id")?,
                text("expected_revision")?,
                text("expected_mapping_revision")?,
                text("probe_id")?,
                params["confirm_execution"].as_bool().unwrap(),
                params
                    .get("timeout_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(2000),
            ),
            "mcp.cancel" => mcp::cancel(&self.store, text("id")?, text("probe_id")?),
            "task.inspect" => task::inspect(&self.store, text("id")?),
            "task.transition" | "task.progress" | "task.decision" | "task.artifact" => {
                task::record(
                    &self.store,
                    text("id")?,
                    text("expected_revision")?,
                    method.strip_prefix("task.").unwrap(),
                    &params,
                )
            }
            "session.register" => {
                session::register(&self.store, text("name")?, params["data"].clone())
            }
            "session.inspect" => session::inspect(&self.store, text("id")?, &self.registry),
            "session.transition" => session::transition(
                &self.store,
                text("id")?,
                text("expected_revision")?,
                text("status")?,
                text("reason")?,
            ),
            "session.map" => session::map(
                &self.store,
                text("id")?,
                text("expected_revision")?,
                text("expected_mapping_revision")?,
                params["mapping"].clone(),
            ),
            "session.clear_mapping" => {
                session::clear(&self.store, text("id")?, text("expected_mapping_revision")?)
            }
            "session.resume_plan" => session::resume_plan(
                &self.store,
                text("id")?,
                text("expected_revision")?,
                text("expected_mapping_revision")?,
                &self.registry,
            ),
            "session.packet" | "session.continue_plan" => {
                let packet = session::packet(
                    &self.store,
                    text("id")?,
                    text("expected_revision")?,
                    text("target_agent")?,
                    text("expected_task_revision")?,
                    &self.registry,
                )?;
                if method == "session.packet" {
                    return Ok(packet);
                }
                let mut input = json!({"agent":text("target_agent")?,"cwd":text("cwd")?,"task_id":packet["task_id"],"expected_task_revision":packet["task_revision"],"prompt":packet["session_instructions"],"use_current_identity":false});
                if packet["effective_identity_id"].is_string() {
                    input["identity_id"] = packet["effective_identity_id"].clone();
                }
                let mut plan = self.call("agent.prepare", input)?;
                let current_session = self.store.get(text("id")?)?;
                if current_session.conflicted
                    || current_session.heads[0].deleted
                    || current_session.heads[0].revision != text("expected_revision")?
                    || plan["identity_context"]["identity"]["revision"]
                        != packet["session_context"]["identity_revision"]
                {
                    return Err(Error::new(
                        "revision_conflict",
                        "Source session changed while preparing the plan",
                    ));
                }
                plan["mode"] = json!("context_handoff");
                plan["session_context"] = packet["session_context"].clone();
                plan["native_session_id_transferred"] = json!(false);
                plan["internal_state_transferred"] = json!(false);
                Ok(plan)
            }
            "agent.list" => Ok(json!({"adapters":self.registry.list()})),
            "agent.prepare" => {
                if params.get("expected_task_revision").is_some() && params.get("task_id").is_none()
                {
                    return Err(Error::new(
                        "invalid_params",
                        "expected_task_revision requires task_id",
                    ));
                }
                let packet = params
                    .get("task_id")
                    .and_then(Value::as_str)
                    .map(|id| {
                        task::handoff(
                            &self.store,
                            id,
                            text("agent")?,
                            params.get("expected_task_revision").and_then(Value::as_str),
                        )
                    })
                    .transpose()?;
                let assigned = packet
                    .as_ref()
                    .and_then(|p| p["context"]["snapshot"]["profile"]["identity_id"].as_str());
                let explicit = params.get("identity_id").and_then(Value::as_str);
                if explicit.is_some() && assigned.is_some() && explicit != assigned {
                    return Err(Error::new("task_identity_mismatch","The selected identity differs from the task assignment; edit the assignment explicitly"));
                }
                let context = if assigned.is_some() {
                    let mut c =
                        packet.as_ref().unwrap()["context"]["snapshot"]["identity_context"].clone();
                    c["source"] = json!("task");
                    Some(c)
                } else {
                    identity::launch_context(
                        &self.store,
                        explicit,
                        params
                            .get("use_current_identity")
                            .and_then(Value::as_bool)
                            .unwrap_or(true),
                    )?
                };
                let prompt = match (
                    packet.as_ref(),
                    params.get("prompt").and_then(Value::as_str),
                ) {
                    (Some(p), Some(extra)) => Some(format!(
                        "{}\n\nAdditional user instructions:\n{}",
                        p["prompt"].as_str().unwrap(),
                        extra
                    )),
                    (Some(p), None) => p["prompt"].as_str().map(str::to_owned),
                    (None, extra) => extra.map(str::to_owned),
                };
                let mut instructions = context
                    .as_ref()
                    .and_then(|c| c["profile"]["instructions"].as_str())
                    .map(str::to_owned);
                let mut roots: Vec<String> = context
                    .as_ref()
                    .map(|c| serde_json::from_value(c["profile"]["capability_ids"].clone()))
                    .transpose()?
                    .unwrap_or_default();
                let extra: Vec<String> = params
                    .get("capability_ids")
                    .map(|v| serde_json::from_value(v.clone()))
                    .transpose()?
                    .unwrap_or_default();
                for id in extra {
                    if !roots.contains(&id) {
                        roots.push(id);
                    }
                }
                if roots.len() > 64 {
                    return Err(Error::new(
                        "capability_graph_too_large",
                        "At most 64 root capabilities may be selected",
                    ));
                }
                let applications =
                    capability::prepare(&self.store, &roots, self.registry.get(text("agent")?)?)?;
                let mut indexed_capabilities = std::collections::BTreeSet::new();
                if let Some(c) = &context {
                    let composed = composition::compose(
                        &self.store,
                        c["identity"]["entity_id"].as_str().unwrap(),
                        self.registry.get(text("agent")?)?,
                    )?;
                    if composed.source.revision != c["identity"]["revision"] {
                        return Err(Error::new(
                            "revision_conflict",
                            "Identity changed during preparation; retry",
                        ));
                    }
                    indexed_capabilities
                        .extend(composed.capabilities.iter().map(|e| e.entity_id.clone()));
                    instructions = Some(composition::index_instruction(&composed));
                }
                // Extra capabilities contribute discovery metadata only, never resident bodies.
                for application in applications["applications"].as_array().unwrap() {
                    if !indexed_capabilities.insert(application["id"].as_str().unwrap().to_owned())
                    {
                        continue;
                    }
                    let e = self.store.get(application["id"].as_str().unwrap())?;
                    let index = format!(
                        "\n- Skill {}: {}. Read using continuo_capability_inspect, id {}.",
                        composition::one_line(&e.heads[0].name),
                        composition::one_line(
                            e.heads[0].data["description"].as_str().unwrap_or("")
                        ),
                        e.id
                    );
                    instructions
                        .get_or_insert_with(String::new)
                        .push_str(&index);
                }
                let request = LaunchRequest {
                    cwd: text("cwd")?.into(),
                    prompt,
                    native_session_id: params
                        .get("native_session_id")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    identity_instructions: instructions,
                };
                let mut plan = serde_json::to_value(
                    self.registry
                        .get(text("agent")?)?
                        .prepare_launch(&request)?,
                )?;
                if context
                    .as_ref()
                    .is_some_and(|c| !c["bindings"].as_array().unwrap().is_empty())
                {
                    plan["warnings"].as_array_mut().unwrap().push(json!("Only discovery indexes are included for skills/references; bodies load on demand. This technical preview does not install native files."));
                }
                let mut mcp_context = vec![];
                if let Some(context) = &context {
                    let ids: Vec<String> =
                        serde_json::from_value(context["profile"]["mcp_ids"].clone())?;
                    for id in ids {
                        let inspection = mcp::inspect(
                            &self.store,
                            &id,
                            self.registry.get(text("agent")?)?,
                            self.policy.probes,
                        )?;
                        let registration = if inspection["ready"] == true {
                            match mcp::prepare(
                                &self.store,
                                &id,
                                inspection["definition"]["revision"].as_str(),
                                self.registry.get(text("agent")?)?,
                            ) {
                                Ok(plan) => json!({"state":"prepared","plan":plan}),
                                Err(e) => json!({"state":"unsupported","error":e}),
                            }
                        } else {
                            json!({"state":"needs_setup","issues":inspection["issues"]})
                        };
                        mcp_context.push(json!({"id":id,"definition_revision":inspection["definition"]["revision"],"connection":inspection["connection"],"registration":registration,"installed":false}));
                    }
                }
                plan["mcp_context"] = json!(mcp_context);
                plan["capability_context"] = applications;
                plan["identity_context"] = context.unwrap_or(Value::Null);
                plan["task_context"] = packet.unwrap_or(Value::Null);
                Ok(plan)
            }

            "agent.mcp_registration" => {
                if params
                    .get("allow_sync")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    && !params
                        .get("allow_writes")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                {
                    return Err(Error::new(
                        "invalid_params",
                        "allow_sync requires allow_writes",
                    ));
                }
                if params
                    .get("allow_admin")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    && !params
                        .get("allow_writes")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                {
                    return Err(Error::new(
                        "invalid_params",
                        "allow_admin requires allow_writes",
                    ));
                }
                if !Path::new(text("executable")?).is_absolute()
                    || !Path::new(text("data_dir")?).is_absolute()
                {
                    return Err(Error::new(
                        "invalid_path",
                        "executable and data_dir must be absolute device-local paths",
                    ));
                }
                let mut args = vec!["--data-dir".into(), text("data_dir")?.into(), "mcp".into()];
                if params
                    .get("allow_writes")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    args.push("--allow-writes".into());
                }
                if params
                    .get("allow_sync")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    args.push("--allow-sync".into());
                }
                if params
                    .get("allow_admin")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    args.push("--allow-admin".into());
                }
                Ok(self
                    .registry
                    .get(text("agent")?)?
                    .mcp_registration(text("executable")?, &args))
            }
            "session.handoff" | "task.handoff" => {
                self.registry.get(text("target_agent")?)?;
                task::handoff(
                    &self.store,
                    text("task_id")?,
                    text("target_agent")?,
                    params.get("expected_revision").and_then(Value::as_str),
                )
            }
            "sync.key_generate" => {
                crypto::generate_key(Path::new(text("path")?))?;
                Ok(json!({"created":true,"key_material_returned":false}))
            }
            "process.list" => process::list(&self.store),
            "process.inspect" => process::inspect(&self.store, text("run_id")?),
            "process.start" => process::start(
                &self.store,
                self.registry.get(text("target_agent")?)?,
                self.simulator.as_deref(),
                &params,
            ),
            "process.stop" => process::control(
                &self.store,
                text("run_id")?,
                text("expected_control_revision")?,
                params["confirm_stop"] == true,
                false,
            ),
            "process.recover" => process::control(
                &self.store,
                text("run_id")?,
                text("expected_control_revision")?,
                params["confirm_recovery"] == true,
                true,
            ),
            "deployment.inspect" => {
                deployment::inspect(&self.store, self.registry.get(text("target_agent")?)?)
            }
            "deployment.plan" => deployment::plan(
                &self.store,
                self.registry.get(text("target_agent")?)?,
                text("mcp_id")?,
            ),
            "deployment.apply" => {
                if params["confirm_generated_home"] != true {
                    return Err(Error::new(
                        "deployment_confirmation_required",
                        "Confirm the exact generated-home plan before applying",
                    ));
                }
                deployment::apply(
                    &self.store,
                    self.registry.get(text("target_agent")?)?,
                    text("mcp_id")?,
                    text("expected_revision")?,
                    text("plan_digest")?,
                )
            }
            "deployment.rollback" => deployment::rollback(
                &self.store,
                self.registry.get(text("target_agent")?)?,
                text("expected_revision")?,
                text("target_revision")?,
            ),
            "deployment.launch_plan" => deployment::launch_plan(
                &self.store,
                self.registry.get(text("target_agent")?)?,
                text("expected_revision")?,
                &LaunchRequest {
                    cwd: text("cwd")?.into(),
                    prompt: params
                        .get("prompt")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    ..LaunchRequest::default()
                },
            ),
            "sync.configure" => sync::configure_checked(
                &self.store,
                text("remote")?,
                text("key_file")?,
                params
                    .get("expected_config_revision")
                    .and_then(Value::as_str),
            ),
            "sync.inspect" => sync::inspect(&self.store),
            "sync.job" => sync::job(&self.store, text("run_id")?),
            "sync.cancel" => sync::cancel(&self.store, text("run_id")?),
            "sync.set_enabled" => sync::set_enabled(
                &self.store,
                text("expected_config_revision")?,
                params["enabled"].as_bool().unwrap(),
            ),
            "sync.run" | "sync.preview" => sync::run(
                &self.store,
                params.get("run_id").and_then(Value::as_str),
                method == "sync.preview",
                params
                    .get("timeout_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(30000),
            ),
            _ => Err(Error::new("unknown_method", "Unknown API method")),
        }
    }
}

/// Small validator for the schema subset used by the shared operation catalog.
fn validate(schema: &Value, params: &Value) -> Result<()> {
    let object = params
        .as_object()
        .ok_or_else(|| Error::new("invalid_params", "Parameters must be an object"))?;
    let properties = schema["properties"].as_object().expect("catalog schema");
    for required in schema["required"].as_array().expect("catalog required") {
        if !object.contains_key(required.as_str().expect("required field")) {
            return Err(Error::new(
                "invalid_params",
                format!("Missing required field: {required}"),
            ));
        }
    }
    for (key, value) in object {
        let spec = properties
            .get(key)
            .ok_or_else(|| Error::new("invalid_params", format!("Unknown field: {key}")))?;
        let type_ok = match spec["type"].as_str() {
            Some("string") => value.is_string() && !value.as_str().unwrap().is_empty(),
            Some("integer") => value.as_u64().is_some_and(|n| {
                n >= spec["minimum"].as_u64().unwrap_or(0)
                    && n <= spec["maximum"].as_u64().unwrap_or(u64::MAX)
            }),
            Some("boolean") => value.is_boolean(),
            Some("object") => value.is_object(),
            Some("array") => value.as_array().is_some_and(|a| {
                a.len() >= spec.get("minItems").and_then(Value::as_u64).unwrap_or(0) as usize
                    && a.len()
                        <= spec
                            .get("maxItems")
                            .and_then(Value::as_u64)
                            .unwrap_or(u64::MAX) as usize
                    && a.iter()
                        .all(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
            }),
            _ => true,
        };
        let enum_ok = spec
            .get("enum")
            .and_then(Value::as_array)
            .is_none_or(|values| values.contains(value));
        if !type_ok || !enum_ok {
            return Err(Error::new(
                "invalid_params",
                format!("Invalid value for {key}"),
            ));
        }
    }
    if serde_json::to_vec(params)?.len() > 1024 * 1024 {
        return Err(Error::new("input_too_large", "API input exceeds 1 MiB"));
    }
    Ok(())
}

pub fn envelope(result: Result<Value>) -> Value {
    match result {
        Ok(data) => json!({"api_version":"1","ok":true,"data":data}),
        Err(error) => json!({"api_version":"1","ok":false,"error":error}),
    }
}
