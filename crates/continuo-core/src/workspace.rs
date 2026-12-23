//! Portable virtual workspaces with device-local project bindings and immutable materializations.
//! Source preparation is explicit; generated workspaces link to source without copying it.
pub(crate) mod projects;
use crate::{
    adapters::Registry,
    capability, composition,
    lease::FileLease,
    model::Event,
    store::{private_permissions, Store},
    Error, Result,
};
pub use projects::{choose_directory, clone_preview, clone_project, find_projects};
use rusqlite::{Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};
use uuid::Uuid;

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    pub description: String,
    pub instructions: String,
    pub source_id: Option<String>,
    pub prompt_ids: Vec<String>,
    pub reference_ids: Vec<String>,
    pub capability_ids: Vec<String>,
    pub projects: Vec<Project>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub remote: Option<String>,
}
fn uuid(id: &str) -> bool {
    Uuid::parse_str(id).ok().map(|u| u.to_string()).as_deref() == Some(id)
}
fn invalid(message: &str) -> Error {
    Error::new("invalid_workspace", message)
}
fn remote_valid(remote: &str) -> bool {
    if remote.len() > 2048
        || remote.chars().any(|c| c.is_whitespace() || c.is_control())
        || remote.contains(['?', '#', '\\'])
    {
        return false;
    }
    let tail = if let Some(t) = remote.strip_prefix("https://") {
        t
    } else {
        return false;
    };
    let (host, path) = tail.split_once('/').unwrap_or((tail, ""));
    !host.is_empty()
        && !host.contains('@')
        && host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-:".contains(&c))
        && !path.is_empty()
        && !path.split('/').any(|c| c == ".." || c == ".")
}
impl Profile {
    pub fn parse(data: &Value) -> Result<Self> {
        let p: Self = serde_json::from_value(data.clone())
            .map_err(|_| invalid("Invalid workspace fields"))?;
        if p.description.len() > 8192
            || p.instructions.len() > 65536
            || p.instructions.contains('\0')
            || p.projects.len() > 32
        {
            return Err(invalid(
                "Description max 8 KiB, instructions max 64 KiB, projects max 32",
            ));
        }
        for list in [&p.prompt_ids, &p.reference_ids, &p.capability_ids] {
            let mut seen = BTreeSet::new();
            if list.len() > 64 || list.iter().any(|id| !uuid(id) || !seen.insert(id)) {
                return Err(invalid("Bindings require unique UUIDs, max 64"));
            }
        }
        if p.source_id.as_deref().is_some_and(|id| !uuid(id)) {
            return Err(invalid("Invalid source ID"));
        }
        let mut seen = BTreeSet::new();
        for project in &p.projects {
            if !uuid(&project.id)
                || !seen.insert(&project.id)
                || project.name.trim().is_empty()
                || project.name.len() > 256
                || project.name.chars().any(char::is_control)
                || !["git", "svn", "local"].contains(&project.kind.as_str())
            {
                return Err(invalid(
                    "Projects require unique UUIDs, names and git/svn/local kind",
                ));
            }
            if project.kind == "local" {
                if project.remote.is_some() {
                    return Err(invalid(
                        "Local-only projects have no portable path or remote",
                    ));
                }
            } else if !project.remote.as_deref().is_some_and(remote_valid) {
                return Err(invalid("Git/SVN reference must be a credential-free HTTPS URL without query or fragment"));
            }
        }
        Ok(p)
    }
}
pub(crate) fn validate_local(store: &Store, event: &Event) -> Result<()> {
    if event.kind != "workspace" || event.deleted {
        return Ok(());
    }
    let p = Profile::parse(&event.data)?;
    if let Some(id) = p.source_id {
        let e = store.get(&id)?;
        if !["identity", "preset"].contains(&e.kind.as_str()) {
            return Err(invalid("Source must be an identity or preset"));
        }
        composition::live(store, &id, &e.kind)?;
    }
    for (kind, ids) in [
        ("prompt", p.prompt_ids),
        ("reference", p.reference_ids),
        ("capability", p.capability_ids),
    ] {
        for id in ids {
            composition::live(store, &id, kind)?;
        }
    }
    Ok(())
}
#[derive(Default, Clone, Serialize, Deserialize)]
struct Bindings {
    revision: String,
    projects: BTreeMap<String, Bound>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Bound {
    path: PathBuf,
    project_digest: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct Generation {
    directory: PathBuf,
    digest: String,
    workspace_revision: String,
    files: BTreeMap<String, String>,
    versions: Vec<Value>,
    binding_revision: String,
    #[serde(default)]
    links: BTreeMap<String, PathBuf>,
    #[serde(default)]
    format_version: u32,
    #[serde(default)]
    mcp_bindings: BTreeMap<String, Value>,
    #[serde(default)]
    mcp_fingerprint: String,
}
fn hash(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes.as_ref()))
}
fn digest(v: &impl Serialize) -> Result<String> {
    Ok(hash(serde_json::to_vec(v)?))
}
fn bindings(store: &Store, id: &str) -> Result<Bindings> {
    Ok(store
        .metadata(&format!("workspace_bindings:{id}"))?
        .map(|s| serde_json::from_str(&s))
        .transpose()?
        .unwrap_or_else(|| Bindings {
            revision: "none".into(),
            projects: BTreeMap::new(),
        }))
}
fn generations(store: &Store, id: &str) -> Result<BTreeMap<String, Generation>> {
    Ok(store
        .metadata(&format!("workspace_generations:{id}"))?
        .map(|s| serde_json::from_str(&s))
        .transpose()?
        .unwrap_or_default())
}
fn current(store: &Store, id: &str) -> Result<(Event, Profile)> {
    let e = composition::live(store, id, "workspace")?;
    let p = Profile::parse(&e.data)?;
    Ok((e, p))
}
fn guard(path: &Path) -> Result<()> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(Error::new(
            "invalid_path",
            "Use an absolute path without traversal",
        ));
    }
    let mut cursor = PathBuf::new();
    for c in path.components() {
        cursor.push(c);
        match fs::symlink_metadata(&cursor) {
            Ok(m) => {
                if m.file_type().is_symlink()
                    || (!m.is_dir() && cursor != path)
                    || (!m.is_dir() && !m.is_file())
                {
                    return Err(Error::new(
                        "unsafe_workspace_path",
                        "Symlinks and special files are not supported",
                    ));
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if m.is_file() && m.nlink() != 1 {
                        return Err(Error::new(
                            "unsafe_workspace_path",
                            "Hard-linked files are not supported",
                        ));
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
fn source_directory(store: &Store, path: &Path) -> Result<PathBuf> {
    guard(path)?;
    if !path.is_dir() {
        return Err(Error::new(
            "invalid_path",
            "Choose an existing project directory",
        ));
    }
    let path = fs::canonicalize(path)?;
    let vault = fs::canonicalize(&store.data_dir)?;
    if path.starts_with(&vault) || vault.starts_with(&path) {
        return Err(Error::new(
            "unsafe_project_directory",
            "Source and Continuo data must be separate directories",
        ));
    }
    Ok(path)
}
fn link_name(project: &Project) -> String {
    let slug: String = project
        .name
        .chars()
        .take(48)
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!(
        "projects/{}-{}",
        if slug.trim_matches('-').is_empty() {
            "project"
        } else {
            &slug
        },
        project.id
    )
}
fn link_state(directory: &Path, relative: &str, target: &Path) -> &'static str {
    let parts: Vec<_> = Path::new(relative).components().collect();
    let source_link = parts.len() == 2 && parts[0] == Component::Normal("projects".as_ref());
    let skill_link = parts.len() == 3
        && matches!(parts[0],Component::Normal(p) if p==".agents"||p==".claude"||p==".hermes")
        && parts[1] == Component::Normal("skills".as_ref());
    if (!source_link && !skill_link) || parts.iter().any(|p| !matches!(p, Component::Normal(_))) {
        return "unsafe";
    }
    let path = directory.join(relative);
    if guard(path.parent().unwrap()).is_err() {
        return "unsafe";
    }
    match fs::symlink_metadata(&path) {
        Err(_) => "missing",
        Ok(meta) if !meta.file_type().is_symlink() => "replaced",
        Ok(_)
            if fs::read_link(&path).is_err()
                || fs::read_link(&path).ok().as_deref() != Some(target) =>
        {
            "changed"
        }
        Ok(_) if guard(target).is_err() => "unsafe",
        Ok(_) if !target.is_dir() => "source_missing",
        Ok(_) => "ready",
    }
}
pub(crate) fn lock(store: &Store) -> Result<FileLease> {
    let p = fs::canonicalize(&store.data_dir)?.join(".continuo/workspace.lock");
    guard(&p)?;
    let f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&p)?;
    private_permissions(&p, false)?;
    FileLease::try_exclusive(f).map_err(|e| Error::new("workspace_busy", e.to_string()))
}
pub fn map_project(
    store: &Store,
    id: &str,
    expected: &str,
    expected_mapping: &str,
    project_id: &str,
    path: Option<&str>,
) -> Result<Value> {
    let _lock = lock(store)?;
    crate::markdown::refresh(store)?;
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
    let (e, p) = current(store, id)?;
    let mut b = bindings(store, id)?;
    if e.revision != expected || b.revision != expected_mapping {
        return Err(Error::new(
            "workspace_mapping_conflict",
            "Workspace or local bindings changed",
        ));
    }
    let project = p
        .projects
        .iter()
        .find(|p| p.id == project_id)
        .ok_or_else(|| invalid("Project is not linked to this workspace"))?;
    if let Some(path) = path {
        let path = source_directory(store, Path::new(path))?;
        b.projects.insert(
            project_id.into(),
            Bound {
                path,
                project_digest: digest(project)?,
            },
        );
    } else {
        b.projects.remove(project_id);
    }
    b.revision = Uuid::new_v4().to_string();
    store.set_metadata(
        &format!("workspace_bindings:{id}"),
        &serde_json::to_string(&b)?,
    )?;
    tx.commit()?;
    crate::markdown::flush_metadata(store)?;
    inspect(store, id)
}
fn project_views(p: &Profile, b: &Bindings) -> Result<Vec<Value>> {
    p.projects
        .iter()
        .map(|p| {
            let bound = b.projects.get(&p.id);
            let state = match bound {
                None => "unbound",
                Some(b) if b.project_digest != digest(p)? => "reference_changed",
                Some(b) if guard(&b.path).is_err() || !b.path.is_dir() => "unavailable",
                Some(_) => "bound",
            };
            Ok(json!({"project":p,"path":bound.map(|b|&b.path),"state":state,"workspace_path":link_name(p)}))
        })
        .collect()
}
fn generated_intact(g: &Generation) -> bool {
    g.files.iter().all(|(rel, sha)| {
        let path = g.directory.join(rel);
        guard(&path).is_ok()
            && fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= 1024 * 1024)
            && fs::read(&path).is_ok_and(|v| hash(v) == *sha)
    }) && g
        .links
        .iter()
        .all(|(relative, target)| link_state(&g.directory, relative, target) == "ready")
}
pub fn inspect(store: &Store, id: &str) -> Result<Value> {
    let (e, p) = current(store, id)?;
    let b = bindings(store, id)?;
    let g = generations(store, id)?;
    let views:BTreeMap<_,_>=g.iter().map(|(agent,g)| (agent,json!({"directory":g.directory,"digest":g.digest,"workspace_revision":g.workspace_revision,"versions":g.versions,"files_intact":generated_intact(g),"mcp_bindings":g.mcp_bindings,"links":g.links.iter().map(|(path,target)|json!({"path":path,"target":target,"state":link_state(&g.directory,path,target)})).collect::<Vec<_>>(),"source_changed":g.format_version!=3||crate::mcp::scope::fingerprint(store,id,agent).map_or(true,|f|f!=g.mcp_fingerprint)||g.binding_revision!=b.revision||g.versions.iter().any(|v|store.get(v["id"].as_str().unwrap_or("")).map_or(true,|e|e.conflicted||e.heads[0].deleted||e.heads[0].revision!=v["revision"]))}))).collect();
    Ok(
        json!({"workspace":e,"profile":p,"binding_revision":b.revision,"projects":project_views(&p,&b)?,"generations":views,"document":crate::markdown::info(store,id)?,"project_source_copied":false,"scope":"device"}),
    )
}
/// Read only generated instruction/reference files, never MCP credentials or project code.
pub(crate) fn identity_files(
    store: &Store,
    registry: &Registry,
    id: &str,
    agent: &str,
) -> Result<Value> {
    let layout = registry.get(agent)?.workspace_layout()?;
    let inspected = inspect(store, id)?;
    let all = generations(store, id)?;
    let generation = all.get(agent);
    let mut files = vec![];
    let mut source_id = None;
    if let Some(g) = generation {
        for v in &g.versions {
            if let Some(id) = v["id"].as_str() {
                if store
                    .get(id)
                    .is_ok_and(|e| matches!(e.kind.as_str(), "identity" | "preset"))
                {
                    source_id = Some(id.to_string());
                    break;
                }
            }
        }
        for rel in g
            .files
            .keys()
            .filter(|rel| rel.as_str() == layout.instruction_file || rel.starts_with("references/"))
        {
            let mut file = crate::native::current_file(
                &g.directory.join(rel),
                if rel.as_str() == layout.instruction_file {
                    "resident_instructions"
                } else {
                    "reference_on_demand"
                },
            );
            file["relative_path"] = json!(rel);
            file["managed_whole_file"] = json!(true);
            files.push(file);
        }
    }
    let configured_source_id = inspected["profile"]["source_id"].clone();
    Ok(
        json!({"files":files,"source_id":source_id,"configured_source_id":configured_source_id,"generation":inspected["generations"][agent],"workspace":inspected["workspace"],"instruction_file":layout.instruction_file,"current_session_verified":false}),
    )
}
pub(crate) struct Plan {
    pub(crate) public: Value,
    files: BTreeMap<String, String>,
    directory: PathBuf,
    needs_git: bool,
    workspace_revision: String,
    links: BTreeMap<String, PathBuf>,
}
fn build(store: &Store, registry: &Registry, id: &str, agent: &str) -> Result<Plan> {
    build_inner(store, registry, id, agent, None)
}
pub(crate) fn build_mcp(
    store: &Store,
    registry: &Registry,
    id: &str,
    agent: &str,
    selected: &BTreeMap<String, bool>,
) -> Result<Plan> {
    build_inner(store, registry, id, agent, Some(selected))
}
fn build_inner(
    store: &Store,
    registry: &Registry,
    id: &str,
    agent: &str,
    mcp_selection: Option<&BTreeMap<String, bool>>,
) -> Result<Plan> {
    let adapter = registry.get(agent)?;
    let layout = adapter.workspace_layout()?;
    let (e, p) = current(store, id)?;
    let b = bindings(store, id)?;
    let mut versions = vec![json!({"id":id,"revision":e.revision})];
    let mut text = String::new();
    let mut refs = BTreeMap::new();
    let mut skills = BTreeMap::new();
    let mut mcp_ids = vec![];
    if let Some(source) = &p.source_id {
        let c = composition::compose(store, source, adapter)?;
        text = c.instructions;
        versions.extend(c.versions);
        mcp_ids = c.mcp_ids;
        for r in c.references {
            refs.insert(r.entity_id.clone(), r);
        }
        for skill in c.capabilities {
            skills.insert(skill.entity_id.clone(), skill);
        }
    }
    for id in &p.prompt_ids {
        let r = composition::live(store, id, "prompt")?;
        text.push_str(&format!("\n\n{}", r.data["body"].as_str().unwrap_or("")));
        versions.push(json!({"id":id,"revision":r.revision}));
    }
    text.push_str(&format!(
        "\n\n# 工作区：{}\n\n{}",
        composition::one_line(&e.name),
        p.instructions
    ));
    for id in &p.reference_ids {
        let r = composition::live(store, id, "reference")?;
        versions.push(json!({"id":id,"revision":r.revision}));
        refs.insert(id.clone(), r);
    }
    let prepared = capability::prepare_inner(store, &p.capability_ids, adapter)?;
    for a in prepared["applications"].as_array().unwrap() {
        let id = a["id"].as_str().unwrap();
        let r = composition::live(store, id, "capability")?;
        versions.push(json!({"id":id,"revision":r.revision}));
        skills.insert(id.into(), r);
    }
    let selection = crate::skill_scope::workspace_selection(store, id, agent)?;
    let selected =
        crate::skill_scope::selected(store, adapter, skills.into_values().collect(), &selection)?;
    let skills: BTreeMap<_, _> = selected
        .into_iter()
        .map(|e| (e.entity_id.clone(), e))
        .collect();
    for e in skills.values() {
        if !versions.iter().any(|v| v["id"] == e.entity_id) {
            versions.push(json!({"id":e.entity_id,"revision":e.revision}));
        }
    }
    let mcp = crate::mcp::scope::files(store, registry, id, agent, mcp_selection)?;
    versions.extend(mcp.versions.clone());
    let mut files = BTreeMap::new();
    if let (Some(path), Some(content)) = (&mcp.path, &mcp.content) {
        files.insert(path.clone(), content.clone());
    }
    text.push_str("\n\n## 按需资料与技能\n只在任务需要时读取以下文件，不要预加载正文。\n");
    for (id, r) in &refs {
        let path = format!("references/{id}.md");
        text.push_str(&format!(
            "- {}：{}；读取 `{path}`。\n",
            composition::one_line(&r.name),
            composition::one_line(r.data["description"].as_str().unwrap_or(""))
        ));
        files.insert(path, r.data["body"].as_str().unwrap_or("").into());
    }
    let mut skill_links = BTreeMap::new();
    for (id, r) in &skills {
        let path = format!("{}/continuo-{id}/SKILL.md", layout.skills_directory);
        let p = capability::Profile::parse(&r.data)?;
        if let Some(package) = &p.package {
            let relative = format!("{}/{}", layout.skills_directory, package.name);
            if skill_links.contains_key(&relative) {
                return Err(Error::new(
                    "skill_name_conflict",
                    "Selected Skills have the same directory name",
                ));
            }
            skill_links.insert(
                relative.clone(),
                crate::skill::ensure_package(store, package)?,
            );
            text.push_str(&format!(
                "- Skill {}：{}；按需读取 `{relative}/SKILL.md`。\n",
                package.name,
                composition::one_line(&package.description)
            ));
            continue;
        }
        let description = composition::one_line(if p.description.is_empty() {
            &r.name
        } else {
            &p.description
        });
        text.push_str(&format!(
            "- Skill {}：{}；读取 `{path}`。\n",
            composition::one_line(&r.name),
            description
        ));
        let mut body = format!(
            "---\nname: {}\ndescription: {}\n---\n\n{}\n",
            serde_json::to_string(&format!("continuo-{id}"))?,
            serde_json::to_string(&description)?,
            p.body
        );
        if !p.requires.is_empty() {
            body.push_str("\nRead required skills on demand before using this skill:\n");
            for dep in &p.requires {
                body.push_str(&format!("- `../continuo-{dep}/SKILL.md`\n"));
            }
        }
        files.insert(path, body);
    }
    text.push_str("\n## 关联项目\n按需读取 `PROJECTS.md` 获取项目位置。`projects/` 下是指向本机真实源码目录的软链接，编辑链接中的文件会修改原项目。使用明确的项目路径搜索；若工具不跟随软链接，使用索引中的真实路径。访问须遵守 agent 原生权限，软链接不授予额外权限。修改前读取该项目自己的 AGENTS.md、CLAUDE.md 或其他约定；未准备的项目先请用户在 Continuo 中选择源码或明确克隆，不自动克隆。\n");
    let projects = project_views(&p, &b)?;
    let mut links = skill_links;
    let mut index = String::from("# 关联项目（本机生成，不同步）\n\n");
    for view in &projects {
        let project = &view["project"];
        index.push_str(&format!(
            "## {}\n\n类型：{}\n引用：{}\n本机状态：{}\n本机路径：{}\n工作区入口：{}\n\n",
            composition::one_line(project["name"].as_str().unwrap()),
            project["kind"].as_str().unwrap(),
            project["remote"].as_str().unwrap_or("仅本地"),
            view["state"].as_str().unwrap(),
            if view["state"] == "bound" {
                view["path"].as_str().unwrap_or("未绑定")
            } else {
                "未绑定或需重新确认"
            },
            if view["state"] == "bound" {
                view["workspace_path"].as_str().unwrap()
            } else {
                "尚未建立"
            }
        ));
        if view["state"] == "bound" {
            let path = source_directory(store, Path::new(view["path"].as_str().unwrap()))?;
            links.insert(view["workspace_path"].as_str().unwrap().into(), path);
        }
    }
    files.insert("PROJECTS.md".into(), index);
    files.insert(layout.instruction_file.into(), text.clone());
    files.insert("README.md".into(),format!("# {}\n\nContinuo 生成的本机虚拟工作区。\n\n{}\n\n这是版本化应用结果；在 Continuo 编辑 Markdown 真源后重新生成，并在新目录开启会话。旧目录和个人新增文件保留。不要把此目录作为跨设备同步真源，它包含本机路径。\n\nMCP 请在 Continuo 的安装页按工作区与 agent 明确启用。身份与预设的关联仅作建议，不自动安装。原生信任、授权和认证由 agent 管理。\n",composition::one_line(&e.name),layout.guidance));
    if text.len() > 131072 || files.values().map(String::len).sum::<usize>() > 1024 * 1024 {
        return Err(invalid(
            "Generated workspace exceeds 1 MiB or resident instructions exceed 128 KiB",
        ));
    }
    for rel in files.keys() {
        if Path::new(rel)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(Error::new(
                "workspace_adapter_unsupported",
                "Adapter generated unsafe workspace paths",
            ));
        }
    }
    let plan_digest = digest(&(
        3u32,
        agent,
        &versions,
        &b.revision,
        &files,
        &links,
        &layout,
        &mcp.fingerprint,
    ))?;
    let directory = fs::canonicalize(&store.data_dir)?
        .join(".continuo/workspace-runs")
        .join(id)
        .join(agent)
        .join(&plan_digest);
    guard(&directory)?;
    let launch = adapter.prepare_launch(&crate::adapters::LaunchRequest {
        cwd: directory.to_string_lossy().into(),
        ..Default::default()
    })?;
    let manifests: Vec<_> = files
        .iter()
        .map(|(path, content)| json!({"path":path,"bytes":content.len()}))
        .collect();
    let identity_files: Vec<_> = files.iter().filter(|(path,_)|path.as_str()==layout.instruction_file || path.starts_with("references/")).map(|(path,content)|json!({"path":directory.join(path),"relative_path":path,"content":content,"purpose":if path.as_str()==layout.instruction_file{"resident_instructions"}else{"reference_on_demand"}})).collect();
    let public = json!({"identity_files":identity_files,"source_id":p.source_id,"workspace_id":id,"workspace_revision":e.revision,"target_agent":agent,"plan_digest":plan_digest,"directory":directory,"resident_instructions":text,"files":manifests,"links":links.iter().map(|(path,target)|json!({"path":path,"target":target})).collect::<Vec<_>>(),"projects":projects,"reference_count":refs.len(),"skill_count":skills.len(),"versions":versions,"binding_revision":b.revision,"launch_plan":launch,"guidance":layout.guidance,"needs_git_root":layout.needs_git_root,"mcp_ids":mcp_ids,"mcp_installed":!mcp.bindings.is_empty(),"mcp_bindings":mcp.bindings,"mcp_fingerprint":mcp.fingerprint,"mcp_guidance":mcp.guidance,"project_source_copied":false,"agent_started":false,"current_session_verified":false,"reload":"new_session_or_restart_required"});
    Ok(Plan {
        public,
        files,
        directory,
        needs_git: layout.needs_git_root,
        workspace_revision: e.revision,
        links,
    })
}
pub fn preview(store: &Store, registry: &Registry, id: &str, agent: &str) -> Result<Value> {
    if !store.conn.is_autocommit() {
        return Ok(build(store, registry, id, agent)?.public);
    }
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Deferred)?;
    let plan = build(store, registry, id, agent)?.public;
    tx.commit()?;
    Ok(plan)
}
pub fn generate(
    store: &Store,
    registry: &Registry,
    id: &str,
    agent: &str,
    expected_digest: &str,
) -> Result<Value> {
    let _lock = lock(store)?;
    crate::markdown::refresh(store)?;
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
    let plan = build(store, registry, id, agent)?;
    if plan.public["plan_digest"] != expected_digest {
        return Err(Error::new(
            "workspace_plan_changed",
            "Workspace content or local bindings changed; preview again",
        ));
    }
    let result = publish_plan(store, id, agent, plan)?;
    tx.commit()?;
    crate::markdown::flush_metadata(store)?;
    Ok(result)
}
pub(crate) fn publish_plan(store: &Store, id: &str, agent: &str, plan: Plan) -> Result<Value> {
    let g = Generation {
        directory: plan.directory.clone(),
        digest: plan.public["plan_digest"].as_str().unwrap().into(),
        workspace_revision: plan.workspace_revision,
        files: plan
            .files
            .iter()
            .map(|(p, v)| (p.clone(), hash(v)))
            .collect(),
        versions: serde_json::from_value(plan.public["versions"].clone())?,
        binding_revision: plan.public["binding_revision"].as_str().unwrap().into(),
        links: plan.links.clone(),
        format_version: 3,
        mcp_bindings: serde_json::from_value(plan.public["mcp_bindings"].clone())?,
        mcp_fingerprint: plan.public["mcp_fingerprint"].as_str().unwrap().into(),
    };
    if plan.directory.exists() {
        if !generated_intact(&g) {
            return Err(Error::new(
                "workspace_modified",
                "Generated files changed externally; preserving them",
            ));
        }
    } else {
        let parent = plan.directory.parent().unwrap();
        guard(parent)?;
        fs::create_dir_all(parent)?;
        private_permissions(parent, true)?;
        let temp = tempfile::Builder::new()
            .prefix(".generating-")
            .tempdir_in(parent)?;
        for (rel, content) in &plan.files {
            let path = temp.path().join(rel);
            fs::create_dir_all(path.parent().unwrap())?;
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)?;
            private_permissions(&path, false)?;
            f.write_all(content.as_bytes())?;
            f.sync_all()?;
        }
        for (relative, target) in &plan.links {
            if relative.starts_with("projects/") {
                source_directory(store, target)?;
            } else {
                guard(target)?;
                if !target.is_dir() {
                    return Err(Error::new(
                        "skill_content_missing",
                        "Skill snapshot is missing",
                    ));
                }
            }
            let path = temp.path().join(relative);
            fs::create_dir_all(path.parent().unwrap())?;
            #[cfg(unix)]
            std::os::unix::fs::symlink(target, path)?;
            #[cfg(not(unix))]
            return Err(Error::new(
                "workspace_links_unsupported",
                "Source links currently require macOS or Linux",
            ));
        }
        if plan.needs_git {
            let output = Command::new("git")
                .args([
                    "-c",
                    "init.templateDir=",
                    "-c",
                    "core.hooksPath=/dev/null",
                    "init",
                    "--quiet",
                    "--initial-branch=main",
                    "--",
                ])
                .arg(temp.path())
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .stdin(Stdio::null())
                .output()
                .map_err(|_| {
                    Error::new(
                        "git_unavailable",
                        "Git is needed for Hermes project skill discovery",
                    )
                })?;
            if !output.status.success() {
                return Err(Error::new(
                    "git_failed",
                    "Could not initialize local workspace skill root",
                ));
            }
        }
        projects::rename_new(temp.path(), &plan.directory)?;
        #[cfg(unix)]
        fs::File::open(parent)?.sync_all()?;
    }
    let mut all = generations(store, id)?;
    all.insert(agent.into(), g);
    store.set_metadata(
        &format!("workspace_generations:{id}"),
        &serde_json::to_string(&all)?,
    )?;
    Ok(plan.public)
}
pub fn reveal(store: &Store, id: &str, agent: &str) -> Result<Value> {
    current(store, id)?;
    let all = generations(store, id)?;
    let g = all
        .get(agent)
        .ok_or_else(|| Error::new("workspace_not_generated", "Generate this workspace first"))?;
    guard(&g.directory)?;
    if !generated_intact(g) {
        return Err(Error::new(
            "workspace_modified",
            "Check generated files first",
        ));
    }
    #[cfg(target_os = "macos")]
    {
        let status = Command::new("/usr/bin/open")
            .arg(&g.directory)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        if !status.success() {
            return Err(Error::new(
                "workspace_open_failed",
                "Could not open the generated directory",
            ));
        }
        Ok(json!({"requested":true,"directory":g.directory,"agent_started":false}))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err(Error::new(
            "workspace_open_unsupported",
            "Copy the generated directory into your file manager or agent",
        ))
    }
}

pub(crate) fn toggle_skill(
    store: &Store,
    registry: &Registry,
    id: &str,
    agent: &str,
    skill_id: &str,
    enabled: bool,
    expected: &str,
    revision: &str,
) -> Result<Value> {
    let _lock = lock(store)?;
    crate::markdown::refresh(store)?;
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
    let scope = format!("workspace:{id}:{agent}");
    crate::skill_scope::check(store, registry, &scope, expected, skill_id, revision)?;
    let mut selection = crate::skill_scope::workspace_selection(store, id, agent)?;
    selection.insert(skill_id.into(), enabled);
    store.set_metadata(
        &format!("workspace_skill_selection:{id}:{agent}"),
        &serde_json::to_string(&selection)?,
    )?;
    let plan = build(store, registry, id, agent)?;
    publish_plan(store, id, agent, plan)?;
    tx.commit()?;
    crate::markdown::flush_metadata(store)?;
    let mut result = crate::skill_scope::inspect(store, registry, &scope, None)?;
    result["new_workspace_directory"] = result["scope"]["directory"].clone();
    Ok(result)
}

#[cfg(test)]
mod lease_tests {
    use super::*;
    #[test]
    fn workspace_lock_release_is_not_delayed_by_an_inherited_file_description() {
        let t = tempfile::tempdir().unwrap();
        let store = Store::open(t.path()).unwrap();
        let held = lock(&store).unwrap();
        let inherited = held.inherited();
        assert_eq!(lock(&store).err().unwrap().code, "workspace_busy");
        drop(held);
        assert!(lock(&store).is_ok(), "completed owner's lock must release even while a fork-like descriptor copy still exists");
        drop(inherited);
    }
}
