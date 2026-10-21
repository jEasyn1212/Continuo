mod mcp;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize)]
pub struct Descriptor {
    pub id: &'static str,
    pub name: &'static str,
    pub executable: &'static str,
    pub capabilities: Value,
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchRequest {
    pub cwd: String,
    pub prompt: Option<String>,
    pub native_session_id: Option<String>,
    pub identity_instructions: Option<String>,
}
#[derive(Serialize)]
pub struct LaunchPlan {
    pub agent: String,
    pub executable: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: BTreeMap<String, String>,
    pub executed: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ManagedConfig {
    pub relative_path: String,
    pub content: String,
    /// Values are relative to the generated home; credential files are never copied.
    pub environment_roots: BTreeMap<String, String>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct NativeLayout {
    pub profile_home: PathBuf,
    pub instruction_path: PathBuf,
    pub skills_path: PathBuf,
    pub references_path: PathBuf,
    pub reload: String,
    pub instruction_scope: String,
}
fn native_layout(home: PathBuf, filename: &str, scope: &str) -> NativeLayout {
    NativeLayout {
        instruction_path: home.join(filename),
        skills_path: home.join("skills"),
        references_path: home.join("continuo-references"),
        profile_home: home,
        reload: "new_session_or_restart_required".into(),
        instruction_scope: scope.into(),
    }
}
#[derive(Clone, Serialize)]
pub struct WorkspaceLayout {
    pub instruction_file: &'static str,
    pub skills_directory: &'static str,
    pub needs_git_root: bool,
    pub guidance: &'static str,
}
#[derive(Clone, Serialize)]
pub struct WorkspaceMcpLayout {
    pub relative_path: &'static str,
    pub guidance: &'static str,
}
fn skill_settings_text(path: &Path) -> Result<Option<String>> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 1024 * 1024 {
        return Err(Error::new(
            "skill_settings_invalid",
            "Native Skill settings must be a regular file up to 1 MiB",
        ));
    }
    Ok(Some(std::fs::read_to_string(path)?))
}
pub trait AgentAdapter: Send + Sync {
    fn workspace_mcp_layout(&self) -> Option<WorkspaceMcpLayout> {
        None
    }
    fn workspace_layout(&self) -> Result<WorkspaceLayout> {
        Err(Error::new(
            "workspace_adapter_unsupported",
            "Adapter has no workspace contract",
        ))
    }

    fn additional_skill_roots(&self, _layout: &NativeLayout) -> Vec<PathBuf> {
        vec![]
    }
    fn nested_skill_directories(&self) -> bool {
        false
    }
    fn disabled_skill_paths(&self, _layout: &NativeLayout) -> Result<BTreeSet<PathBuf>> {
        Ok(BTreeSet::new())
    }
    fn mcp_config_path(&self, _layout: &NativeLayout) -> Result<PathBuf> {
        Err(Error::new(
            "mcp_adapter_unsupported",
            "No native MCP configuration contract",
        ))
    }
    fn mcp_entries(&self, _text: Option<&str>) -> Result<BTreeMap<String, Value>> {
        Err(Error::new(
            "mcp_adapter_unsupported",
            "No native MCP reader",
        ))
    }
    fn merge_mcp_entry(
        &self,
        _text: Option<&str>,
        _key: &str,
        _entry: Option<&Value>,
    ) -> Result<String> {
        Err(Error::new(
            "mcp_adapter_unsupported",
            "No native MCP writer",
        ))
    }
    fn mcp_entry(
        &self,
        profile: &crate::mcp::Profile,
        mapping: Option<&crate::mcp::Mapping>,
    ) -> Result<Value> {
        let m = mapping.ok_or_else(|| Error::new("mcp_not_ready", "Local mapping required"))?;
        let r = self.prepare_mcp(
            &profile.server_key,
            &m.executable,
            &m.args,
            m.cwd.as_deref(),
        )?;
        let doc = r["document"]
            .as_object()
            .ok_or_else(|| Error::new("mcp_adapter_unsupported", "No registration document"))?;
        doc.values()
            .next()
            .and_then(|v| v.get(&profile.server_key))
            .cloned()
            .ok_or_else(|| Error::new("mcp_adapter_unsupported", "No registration entry"))
    }
    fn prepare_mcp_profile(
        &self,
        profile: &crate::mcp::Profile,
        mapping: Option<&crate::mcp::Mapping>,
    ) -> Result<Value> {
        let m = mapping.ok_or_else(|| Error::new("mcp_not_ready", "Local mapping required"))?;
        self.prepare_mcp(
            &profile.server_key,
            &m.executable,
            &m.args,
            m.cwd.as_deref(),
        )
    }
    fn descriptor(&self) -> Descriptor;
    fn native_config_directory(&self) -> &'static str {
        ""
    }
    fn native_home_variable(&self) -> &'static str {
        ""
    }
    fn supports_native_profiles(&self) -> bool {
        false
    }
    fn native_layout(&self, _root: &Path, _profile: &str) -> Result<NativeLayout> {
        Err(Error::new(
            "native_target_unsupported",
            "Adapter has no native identity deployment contract",
        ))
    }
    fn prepare_launch(&self, request: &LaunchRequest) -> Result<LaunchPlan>;
    fn mcp_registration(&self, executable: &str, args: &[String]) -> Value;
    fn prepare_managed_config(&self, _registration: &Value) -> Result<ManagedConfig> {
        Err(Error::new(
            "managed_config_unsupported",
            "Adapter has no managed configuration contract",
        ))
    }
    fn prepare_resume(&self, _cwd: &str, _native_session_id: &str) -> Result<LaunchPlan> {
        Err(Error::new(
            "session_adapter_unsupported",
            "Adapter does not implement native session resume plans",
        ))
    }
    fn prepare_mcp(
        &self,
        _key: &str,
        _executable: &str,
        _args: &[String],
        _cwd: Option<&str>,
    ) -> Result<Value> {
        Err(Error::new(
            "mcp_adapter_unsupported",
            "Adapter does not implement MCP definition registration",
        ))
    }
    fn prepare_capability(
        &self,
        _event: &crate::model::Event,
        _profile: &crate::capability::Profile,
    ) -> Result<Value> {
        Err(Error::new(
            "capability_unsupported",
            "This adapter does not implement capability application",
        ))
    }
}

/// Explicit registry: adding an agent never changes domain storage or API routing.
pub struct Registry {
    adapters: Vec<Box<dyn AgentAdapter>>,
}
impl Default for Registry {
    fn default() -> Self {
        Self {
            adapters: vec![Box::new(ClaudeCode), Box::new(Codex), Box::new(Hermes)],
        }
    }
}
impl Registry {
    pub fn new(adapters: Vec<Box<dyn AgentAdapter>>) -> Result<Self> {
        let mut ids = std::collections::BTreeSet::new();
        for adapter in &adapters {
            let id = adapter.descriptor().id;
            if id.is_empty()
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                || !ids.insert(id)
            {
                return Err(Error::new(
                    "invalid_adapter",
                    "Adapter IDs must be unique lowercase identifiers",
                ));
            }
        }
        Ok(Self { adapters })
    }
    pub fn list(&self) -> Vec<Descriptor> {
        self.adapters
            .iter()
            .map(|a| {
                let mut d = a.descriptor();
                d.capabilities["workspace_mcp"] = json!(a.workspace_mcp_layout().is_some());
                d.capabilities["workspace_mcp_layout"] = json!(a.workspace_mcp_layout());
                d
            })
            .collect()
    }
    pub fn get(&self, id: &str) -> Result<&dyn AgentAdapter> {
        self.adapters
            .iter()
            .find(|a| a.descriptor().id == id)
            .map(|a| a.as_ref())
            .ok_or_else(|| {
                Error::new(
                    "unsupported_agent",
                    format!(
                        "Supported agents: {}",
                        self.list()
                            .iter()
                            .map(|a| a.id)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                )
            })
    }
}

struct ClaudeCode;
struct Codex;
struct Hermes;
fn descriptor(
    id: &'static str,
    name: &'static str,
    executable: &'static str,
    identity: &str,
) -> Descriptor {
    Descriptor {
        id,
        name,
        executable,
        capabilities: json!({"launch_plan":true,"native_resume_plan":true,"mcp_stdio_registration":true,"mcp_http_registration":true,"mcp_native_install":true,"mcp_native_preview":true,"identity_injection":identity,"config_apply":false,"managed_config_plan":true,"managed_config_generation":true,"process_execution":false,"internal_state_transfer":false,"runtime_verified":false,"capability_text_context":true,"native_skill_install":true,"skill_scope_preview":true,"skill_scope_toggle":true,"workspace_instructions":true,"workspace_skills":true,"workspace_generation":true,"native_identity_apply":true,"references_loading":"on_demand","live_reload_verified":false}),
    }
}
fn base(descriptor: &Descriptor, r: &LaunchRequest) -> Result<LaunchPlan> {
    if !Path::new(&r.cwd).is_absolute() {
        return Err(Error::new(
            "invalid_path",
            "cwd must be an absolute path on the destination device",
        ));
    }
    if r.native_session_id
        .as_ref()
        .is_some_and(|s| s.is_empty() || s.starts_with('-') || s.contains('\0'))
    {
        return Err(Error::new(
            "invalid_session",
            "Invalid native session identifier",
        ));
    }
    Ok(LaunchPlan {agent:descriptor.id.into(),executable:descriptor.executable.into(),args:vec![],cwd:r.cwd.clone(),env:BTreeMap::new(),executed:false,warnings:vec!["Plan only: verify the installed runtime version, login and permissions before executing.".into(),"Identity instructions are context, not account switching or security isolation.".into()]})
}
impl AgentAdapter for ClaudeCode {
    fn workspace_mcp_layout(&self) -> Option<WorkspaceMcpLayout> {
        Some(WorkspaceMcpLayout {
            relative_path: ".mcp.json",
            guidance: "从生成目录打开 Claude Code，并在原生界面批准项目 MCP。用户或本地同名连接可能影响实际加载，以 agent 的 MCP 状态为准。",
        })
    }
    fn prepare_mcp_profile(
        &self,
        profile: &crate::mcp::Profile,
        mapping: Option<&crate::mcp::Mapping>,
    ) -> Result<Value> {
        mcp::Format::Claude.registration(profile, mapping)
    }
    fn mcp_config_path(&self, layout: &NativeLayout) -> Result<PathBuf> {
        Ok(mcp::Format::Claude.path(layout))
    }
    fn mcp_entries(&self, text: Option<&str>) -> Result<BTreeMap<String, Value>> {
        mcp::Format::Claude.entries(text)
    }
    fn merge_mcp_entry(
        &self,
        text: Option<&str>,
        key: &str,
        entry: Option<&Value>,
    ) -> Result<String> {
        mcp::Format::Claude.merge(text, key, entry)
    }
    fn mcp_entry(
        &self,
        profile: &crate::mcp::Profile,
        mapping: Option<&crate::mcp::Mapping>,
    ) -> Result<Value> {
        mcp::Format::Claude.entry(profile, mapping)
    }
    fn workspace_layout(&self) -> Result<WorkspaceLayout> {
        Ok(WorkspaceLayout {
            instruction_file: "CLAUDE.md",
            skills_directory: ".claude/skills",
            needs_git_root: false,
            guidance: "从此目录启动 Claude Code。关联项目仍需其原生访问授权。",
        })
    }
    fn native_config_directory(&self) -> &'static str {
        ".claude"
    }
    fn native_home_variable(&self) -> &'static str {
        "CLAUDE_CONFIG_DIR"
    }
    fn native_layout(&self, root: &Path, profile: &str) -> Result<NativeLayout> {
        if profile != "default" {
            return Err(Error::new(
                "native_profile_unsupported",
                "Claude config instances use separate configuration roots",
            ));
        }
        Ok(native_layout(
            root.into(),
            "CLAUDE.md",
            "native_user_instructions",
        ))
    }
    fn prepare_managed_config(&self, registration: &Value) -> Result<ManagedConfig> {
        managed_config(registration, ".claude.json", "CLAUDE_CONFIG_DIR", ".claude")
    }
    fn prepare_resume(&self, cwd: &str, native_session_id: &str) -> Result<LaunchPlan> {
        self.prepare_launch(&LaunchRequest {
            cwd: cwd.into(),
            native_session_id: Some(native_session_id.into()),
            ..LaunchRequest::default()
        })
    }
    fn prepare_mcp(
        &self,
        key: &str,
        executable: &str,
        args: &[String],
        cwd: Option<&str>,
    ) -> Result<Value> {
        if cwd.is_some() {
            return Err(Error::new("mcp_adapter_unsupported", "This registration schema does not safely represent a working directory; clear cwd or use an explicitly reviewed launcher"));
        }
        let entry = json!({"type":"stdio","command":executable,"args":args});
        Ok(registration("json", "mcpServers", key, entry))
    }
    fn prepare_capability(
        &self,
        event: &crate::model::Event,
        profile: &crate::capability::Profile,
    ) -> Result<Value> {
        Ok(capability_application(
            event,
            profile,
            "append_system_prompt",
        ))
    }
    fn descriptor(&self) -> Descriptor {
        descriptor(
            "claude-code",
            "Claude Code",
            "claude",
            "append_system_prompt",
        )
    }
    fn prepare_launch(&self, r: &LaunchRequest) -> Result<LaunchPlan> {
        let mut p = base(&self.descriptor(), r)?;
        if let Some(id) = &r.native_session_id {
            p.args.push(format!("--resume={id}"));
        }
        if let Some(instructions) = &r.identity_instructions {
            p.args
                .extend(["--append-system-prompt".into(), instructions.clone()]);
        }
        if let Some(prompt) = &r.prompt {
            p.args.extend(["--".into(), prompt.clone()]);
        }
        Ok(p)
    }
    fn mcp_registration(&self, executable: &str, args: &[String]) -> Value {
        json!({"format":"json","document":{"mcpServers":{"continuo":{"type":"stdio","command":executable,"args":args}}}})
    }
}
impl AgentAdapter for Codex {
    fn workspace_mcp_layout(&self) -> Option<WorkspaceMcpLayout> {
        Some(WorkspaceMcpLayout {
            relative_path: ".codex/config.toml",
            guidance: "在 Codex 桌面版添加生成目录为 project，或在此目录运行 CLI。项目须经 Codex 原生信任后才能加载项目配置；同名设置与全局配置的合并由 Codex 决定。",
        })
    }
    fn prepare_mcp_profile(
        &self,
        profile: &crate::mcp::Profile,
        mapping: Option<&crate::mcp::Mapping>,
    ) -> Result<Value> {
        mcp::Format::Codex.registration(profile, mapping)
    }
    fn mcp_config_path(&self, layout: &NativeLayout) -> Result<PathBuf> {
        Ok(mcp::Format::Codex.path(layout))
    }
    fn mcp_entries(&self, text: Option<&str>) -> Result<BTreeMap<String, Value>> {
        mcp::Format::Codex.entries(text)
    }
    fn merge_mcp_entry(
        &self,
        text: Option<&str>,
        key: &str,
        entry: Option<&Value>,
    ) -> Result<String> {
        mcp::Format::Codex.merge(text, key, entry)
    }
    fn mcp_entry(
        &self,
        profile: &crate::mcp::Profile,
        mapping: Option<&crate::mcp::Mapping>,
    ) -> Result<Value> {
        mcp::Format::Codex.entry(profile, mapping)
    }
    fn additional_skill_roots(&self, layout: &NativeLayout) -> Vec<PathBuf> {
        if layout
            .profile_home
            .file_name()
            .is_some_and(|n| n == ".codex")
        {
            vec![
                layout.profile_home.join("skills"),
                PathBuf::from("/etc/codex/skills"),
            ]
        } else {
            vec![]
        }
    }
    fn disabled_skill_paths(&self, layout: &NativeLayout) -> Result<BTreeSet<PathBuf>> {
        let Some(text) = skill_settings_text(&layout.profile_home.join("config.toml"))? else {
            return Ok(BTreeSet::new());
        };
        let config: toml::Value = toml::from_str(&text).map_err(|_| {
            Error::new(
                "skill_settings_invalid",
                "Could not parse native Skill settings",
            )
        })?;
        let mut disabled = BTreeSet::new();
        if let Some(entries) = config
            .get("skills")
            .and_then(|v| v.get("config"))
            .and_then(|v| v.as_array())
        {
            for e in entries {
                if e.get("enabled").and_then(|v| v.as_bool()) == Some(false) {
                    if let Some(path) = e.get("path").and_then(|v| v.as_str()) {
                        let path = PathBuf::from(path);
                        if path.is_absolute() {
                            disabled.insert(path);
                        } else {
                            return Err(Error::new(
                                "skill_settings_invalid",
                                "Native disabled Skill path is not absolute",
                            ));
                        }
                    }
                }
            }
        }
        Ok(disabled)
    }
    fn workspace_layout(&self) -> Result<WorkspaceLayout> {
        Ok(WorkspaceLayout {
            instruction_file: "AGENTS.md",
            skills_directory: ".agents/skills",
            needs_git_root: false,
            guidance: "在 Codex 桌面版添加此目录为本地 project，或在此目录启动 Codex CLI。",
        })
    }
    fn native_config_directory(&self) -> &'static str {
        ".codex"
    }
    fn native_home_variable(&self) -> &'static str {
        "CODEX_HOME"
    }
    fn native_layout(&self, root: &Path, profile: &str) -> Result<NativeLayout> {
        if profile != "default" {
            return Err(Error::new("native_profile_unsupported", "Codex named configuration profiles share global AGENTS.md; use a distinct CODEX_HOME for a distinct identity target"));
        }
        let file = if root.join("AGENTS.override.md").exists() {
            "AGENTS.override.md"
        } else {
            "AGENTS.md"
        };
        let mut layout = native_layout(root.into(), file, "global_developer_instructions");
        // Standard home uses the documented shared user Skill directory. Explicit custom
        // CODEX_HOME roots retain the compatible instance directory; they do not infer HOME.
        if root.file_name().is_some_and(|n| n == ".codex") {
            layout.skills_path = root
                .parent()
                .ok_or_else(|| Error::new("unsafe_native_path", "Missing user home"))?
                .join(".agents/skills");
        }
        Ok(layout)
    }
    fn prepare_managed_config(&self, registration: &Value) -> Result<ManagedConfig> {
        managed_config(registration, ".codex/config.toml", "CODEX_HOME", ".codex")
    }
    fn prepare_resume(&self, cwd: &str, native_session_id: &str) -> Result<LaunchPlan> {
        self.prepare_launch(&LaunchRequest {
            cwd: cwd.into(),
            native_session_id: Some(native_session_id.into()),
            ..LaunchRequest::default()
        })
    }
    fn prepare_mcp(
        &self,
        key: &str,
        executable: &str,
        args: &[String],
        cwd: Option<&str>,
    ) -> Result<Value> {
        if cwd.is_some() {
            return Err(Error::new("mcp_adapter_unsupported", "This registration schema does not safely represent a working directory; clear cwd or use an explicitly reviewed launcher"));
        }
        let entry = json!({"command":executable,"args":args});
        Ok(registration("toml", "mcp_servers", key, entry))
    }
    fn prepare_capability(
        &self,
        event: &crate::model::Event,
        profile: &crate::capability::Profile,
    ) -> Result<Value> {
        Ok(capability_application(
            event,
            profile,
            "developer_instructions_override",
        ))
    }
    fn descriptor(&self) -> Descriptor {
        descriptor("codex", "Codex", "codex", "developer_instructions_override")
    }
    fn prepare_launch(&self, r: &LaunchRequest) -> Result<LaunchPlan> {
        let mut p = base(&self.descriptor(), r)?;
        if r.native_session_id.is_some() {
            p.args.push("resume".into());
        }
        p.args.extend(["-C".into(), r.cwd.clone()]);
        if let Some(instructions) = &r.identity_instructions {
            p.args.extend([
                "-c".into(),
                format!(
                    "developer_instructions={}",
                    serde_json::to_string(instructions)?
                ),
            ]);
        }
        if r.native_session_id.is_some() || r.prompt.is_some() {
            p.args.push("--".into());
        }
        if let Some(id) = &r.native_session_id {
            p.args.push(id.clone());
        }
        if let Some(prompt) = &r.prompt {
            p.args.push(prompt.clone());
        }
        Ok(p)
    }
    fn mcp_registration(&self, executable: &str, args: &[String]) -> Value {
        json!({"format":"toml","document":{"mcp_servers":{"continuo":{"command":executable,"args":args}}}})
    }
}
impl AgentAdapter for Hermes {
    fn prepare_mcp_profile(
        &self,
        profile: &crate::mcp::Profile,
        mapping: Option<&crate::mcp::Mapping>,
    ) -> Result<Value> {
        mcp::Format::Hermes.registration(profile, mapping)
    }
    fn mcp_config_path(&self, layout: &NativeLayout) -> Result<PathBuf> {
        Ok(mcp::Format::Hermes.path(layout))
    }
    fn mcp_entries(&self, text: Option<&str>) -> Result<BTreeMap<String, Value>> {
        mcp::Format::Hermes.entries(text)
    }
    fn merge_mcp_entry(
        &self,
        text: Option<&str>,
        key: &str,
        entry: Option<&Value>,
    ) -> Result<String> {
        mcp::Format::Hermes.merge(text, key, entry)
    }
    fn mcp_entry(
        &self,
        profile: &crate::mcp::Profile,
        mapping: Option<&crate::mcp::Mapping>,
    ) -> Result<Value> {
        mcp::Format::Hermes.entry(profile, mapping)
    }
    fn additional_skill_roots(&self, layout: &NativeLayout) -> Vec<PathBuf> {
        let Some(text) = skill_settings_text(&layout.profile_home.join("config.yaml"))
            .ok()
            .flatten()
        else {
            return vec![];
        };
        let Ok(config) = serde_yaml::from_str::<Value>(&text) else {
            return vec![];
        };
        config["skills"]["external_dirs"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .take(32)
                    .filter_map(|v| {
                        let raw = v.as_str()?;
                        let path = if let Some(tail) = raw.strip_prefix("~/") {
                            // Infer the user home only from the standard .hermes/profile hierarchy.
                            let mut ancestor = Some(layout.profile_home.as_path());
                            let mut home = None;
                            while let Some(p) = ancestor {
                                if p.file_name().is_some_and(|n| n == ".hermes") {
                                    home = p.parent();
                                    break;
                                }
                                ancestor = p.parent();
                            }
                            home?.join(tail)
                        } else {
                            PathBuf::from(raw)
                        };
                        if path.is_absolute()
                            && !path.components().any(|c| {
                                matches!(
                                    c,
                                    std::path::Component::ParentDir | std::path::Component::CurDir
                                )
                            })
                        {
                            Some(path)
                        } else {
                            None
                        }
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
    fn disabled_skill_paths(&self, layout: &NativeLayout) -> Result<BTreeSet<PathBuf>> {
        if let Some(text) = skill_settings_text(&layout.profile_home.join("config.yaml"))? {
            serde_yaml::from_str::<Value>(&text).map_err(|_| {
                Error::new(
                    "skill_settings_invalid",
                    "Could not parse native Skill directory settings",
                )
            })?;
        }
        Ok(BTreeSet::new())
    }
    fn nested_skill_directories(&self) -> bool {
        true
    }
    fn workspace_layout(&self) -> Result<WorkspaceLayout> {
        Ok(WorkspaceLayout { instruction_file: "AGENTS.md", skills_directory: ".hermes/skills", needs_git_root: true, guidance: "选择此目录为 Hermes 工作区。首次加载项目 skills 需在该目录执行 hermes skills trust；Continuo 不自动信任。" })
    }
    fn native_config_directory(&self) -> &'static str {
        ".hermes"
    }
    fn native_home_variable(&self) -> &'static str {
        "HERMES_HOME"
    }
    fn supports_native_profiles(&self) -> bool {
        true
    }
    fn native_layout(&self, root: &Path, profile: &str) -> Result<NativeLayout> {
        if profile != "default"
            && (profile.is_empty()
                || profile.len() > 128
                || profile == "."
                || profile == ".."
                || !profile
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.'))
        {
            return Err(Error::new(
                "invalid_native_profile",
                "Use a profile directory name without separators",
            ));
        }
        let home = if profile == "default" {
            root.into()
        } else {
            root.join("profiles").join(profile)
        };
        Ok(native_layout(home, "SOUL.md", "system_identity"))
    }
    fn prepare_managed_config(&self, registration: &Value) -> Result<ManagedConfig> {
        managed_config(
            registration,
            ".hermes/config.yaml",
            "HERMES_HOME",
            ".hermes",
        )
    }
    fn prepare_resume(&self, cwd: &str, native_session_id: &str) -> Result<LaunchPlan> {
        self.prepare_launch(&LaunchRequest {
            cwd: cwd.into(),
            native_session_id: Some(native_session_id.into()),
            ..LaunchRequest::default()
        })
    }
    fn prepare_mcp(
        &self,
        key: &str,
        executable: &str,
        args: &[String],
        cwd: Option<&str>,
    ) -> Result<Value> {
        if cwd.is_some() {
            return Err(Error::new("mcp_adapter_unsupported", "This registration schema does not safely represent a working directory; clear cwd or use an explicitly reviewed launcher"));
        }
        let entry = json!({"command":executable,"args":args,"enabled":true});
        Ok(registration("yaml", "mcp_servers", key, entry))
    }
    fn prepare_capability(
        &self,
        event: &crate::model::Event,
        profile: &crate::capability::Profile,
    ) -> Result<Value> {
        Ok(capability_application(event, profile, "initial_prompt"))
    }
    fn descriptor(&self) -> Descriptor {
        descriptor("hermes", "Hermes", "hermes", "initial_prompt")
    }
    fn prepare_launch(&self, r: &LaunchRequest) -> Result<LaunchPlan> {
        let mut p = base(&self.descriptor(), r)?;
        p.args.extend(["--in".into(), r.cwd.clone()]);
        if let Some(id) = &r.native_session_id {
            p.args.push(format!("--resume={id}"));
        }
        p.args.push("chat".into());
        let prompt = match (&r.identity_instructions, &r.prompt) {
            (Some(i), Some(q)) => Some(format!("Identity context:\n{i}\n\nTask:\n{q}")),
            (Some(i), None) => Some(format!("Identity context:\n{i}")),
            (None, q) => q.clone(),
        };
        if let Some(prompt) = prompt {
            p.args.push(format!("--query={prompt}"));
        }
        if r.identity_instructions.is_some() {
            p.warnings.push(
                "Hermes identity context is sent as an initial user prompt in this prototype."
                    .into(),
            );
        }
        Ok(p)
    }
    fn mcp_registration(&self, executable: &str, args: &[String]) -> Value {
        json!({"format":"yaml","document":{"mcp_servers":{"continuo":{"command":executable,"args":args,"enabled":true}}}})
    }
}

fn capability_application(
    event: &crate::model::Event,
    p: &crate::capability::Profile,
    strategy: &str,
) -> Value {
    json!({"id":event.entity_id,"revision":event.revision,"name":event.name,"version":p.version,"capability_type":p.capability_type,"digest":p.reviewed_digest,"source_ref":p.source_ref,"source_revision":p.source_revision,"source_license":p.source_license,"strategy":strategy,"instructions":format!("Capability: {} [{} / {}]\n{}",event.name,p.capability_type,p.version,p.body),"permissions_granted":false,"scripts_executed":false})
}

fn registration(format: &str, root: &str, key: &str, entry: Value) -> Value {
    let document = json!({root:{key:entry}});
    let native_text = if format == "toml" {
        let mut text = format!("[{}.{}]\n", root, serde_json::to_string(key).unwrap());
        for (field, value) in document[root][key].as_object().unwrap() {
            text.push_str(&format!(
                "{} = {}\n",
                serde_json::to_string(field).unwrap(),
                value
            ));
        }
        text
    } else {
        // JSON is also a valid YAML document; this typed subset avoids YAML quoting ambiguity.
        serde_json::to_string_pretty(&document).unwrap() + "\n"
    };
    json!({"format":format,"document":document,"native_text":native_text,"runtime_verified":false})
}

fn managed_config(
    registration: &Value,
    path: &str,
    variable: &str,
    subdir: &str,
) -> Result<ManagedConfig> {
    let content = registration["native_text"]
        .as_str()
        .ok_or_else(|| Error::new("managed_config_unsupported", "Missing typed native text"))?;
    Ok(ManagedConfig {
        relative_path: path.into(),
        content: content.into(),
        environment_roots: BTreeMap::from([
            ("HOME".into(), ".".into()),
            (variable.into(), subdir.into()),
        ]),
    })
}
