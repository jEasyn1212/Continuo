//! Discover local programs without executing them. Only a confirmed release
//! can persist a choice. The executable's bytes, not the search results,
//! remain part of the same grant fingerprint as in older versions.
use super::*;
use crate::v2::{
    contract::{paths::physical_path, PathGuard},
    git::control::safe_relative,
};
use sha2::{Digest, Sha256};
use std::{fs, path::Component};

#[derive(Clone, Default, Serialize)]
pub(super) struct Program {
    local: Option<(PathBuf, String)>,
    files: BTreeMap<String, RepoEntry>,
    #[serde(skip)]
    pub info: Option<Info>,
    // For this request only: a named replacement for a broken mapping.
    #[serde(skip)]
    pub replaces: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Info {
    pub command: String,
    args: Vec<String>,
    pub warnings: Vec<String>,
    candidates: Vec<PathBuf>,
    pub selected: Option<PathBuf>,
    needs_choice: bool,
    pub fixed: bool,
    pub error: Option<String>,
    error_in: Option<&'static str>,
    #[serde(skip)]
    missing_target: Option<String>,
}

fn shown_args(fields: &Value) -> Vec<String> {
    arguments::display(fields)["args"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

pub(super) fn invalid_arguments(command: &str, fields: &Value, message: String) -> Value {
    json!(Info {
        command: command.into(),
        fixed: command.contains('/'),
        args: shown_args(fields),
        error: Some(message),
        error_in: Some("arguments"),
        ..Info::default()
    })
}

pub(super) fn problem(words: &str) -> crate::Error {
    Code::Blocked
        .err(words.to_owned())
        .details(json!({"reason":"program_invalid","says":words}))
}

fn executable(guard: &PathGuard, config: &Path, path: &Path) -> Result<PathBuf> {
    let invalid = || problem("请选择普通的可执行文件，或填写它的绝对路径");
    if !path.is_absolute() || path.to_str().is_none_or(|s| !safe_path(s)) {
        return Err(invalid());
    }
    let inside = || problem("程序链接和最终文件都不能放在 Continuo 配置目录里，请另选程序");
    if path.starts_with(config) {
        return Err(inside());
    }
    guard.refuse(path).map_err(|_| invalid())?;
    let folder = physical_path(config);
    // Check intermediate links too: an alias outside the config directory
    // must not route through a link inside it and then back out again.
    let mut link = path.to_owned();
    let mut seen = BTreeSet::new();
    loop {
        let parent = link.parent().ok_or_else(invalid)?;
        let here = physical_path(parent).join(link.file_name().ok_or_else(invalid)?);
        if here.starts_with(&folder) {
            return Err(inside());
        }
        if !seen.insert(here.clone()) {
            return Err(invalid());
        }
        let Ok(next) = fs::read_link(&here) else {
            break;
        };
        link = parent.join(next);
        guard.refuse(&link).map_err(|_| invalid())?;
    }
    let real = fs::canonicalize(path).map_err(|_| invalid())?;
    if real.starts_with(&folder) {
        return Err(inside());
    }
    guard.verify(&real).map_err(|_| invalid())?;
    let meta = fs::metadata(&real).map_err(|_| invalid())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.is_file() && meta.permissions().mode() & 0o111 != 0 {
            return Ok(real);
        }
    }
    Err(invalid())
}

fn safe_path(s: &str) -> bool {
    !s.chars().any(char::is_control) && redact::suspect(s.as_bytes()).is_none()
}

fn unreadable(path: &Path) -> crate::Error {
    problem(&format!(
        "无法读取所选程序「{}」来核对内容，请检查文件或另选程序",
        path.display()
    ))
}

// Call only after executable() has checked the path and followed links.
fn readable(real: &Path, path: &Path) -> Result<fs::File> {
    let bad = || unreadable(path);
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(real).map_err(|_| bad())?;
    if !file.metadata().map_err(|_| bad())?.is_file() {
        return Err(bad());
    }
    Ok(file)
}

fn digest(env: &ServiceEnv, path: &Path) -> Result<String> {
    let real = executable(env.guard(), env.paths().config_dir(), path)?;
    let mut file = readable(&real, path)?;
    // Executables such as node can be larger than the private state files.
    let mut sha = Sha256::new();
    std::io::copy(&mut file, &mut sha).map_err(|_| unreadable(path))?;
    Ok(format!("{:x}", sha.finalize()))
}

fn candidates(
    env: &ServiceEnv,
    name: &str,
    mapped: Option<&PathBuf>,
) -> (Vec<PathBuf>, Option<crate::Error>) {
    let home = env.home();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = [
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
        home.join(".local/bin"),
        home.join(".cargo/bin"),
        home.join(".bun/bin"),
    ];
    let found = dirs
        .into_iter()
        .chain(std::env::split_paths(&path))
        .map(|dir| dir.join(name));
    let mut seen = BTreeSet::new();
    let mut choices = Vec::new();
    let mut error = None;
    for path in mapped.cloned().into_iter().chain(found) {
        if !seen.insert(path.clone()) {
            continue;
        }
        if let Ok(real) = executable(env.guard(), env.paths().config_dir(), &path) {
            match readable(&real, &path) {
                Ok(_) => choices.push(path),
                Err(e) => {
                    error.get_or_insert(e);
                }
            }
        }
    }
    (choices, error)
}

fn location(repo: &Path, cwd: &Path, text: &str) -> Result<PathBuf> {
    let mut path = PathBuf::new();
    for part in cwd.join(text).components() {
        match part {
            Component::CurDir => (),
            Component::ParentDir => {
                if path == repo || !path.pop() {
                    return Err(problem(
                        "路径用 .. 跑出了知识库，请改成库内路径或明确的绝对路径",
                    ));
                }
            }
            _ => path.push(part),
        }
    }
    Ok(path)
}

fn downloads(command: &str, args: &[String]) -> bool {
    let name = Path::new(command).file_name().and_then(|s| s.to_str());
    match name {
        Some("npx" | "uvx" | "bunx") => true,
        Some("pnpm") => args.iter().any(|s| s == "dlx"),
        Some("docker" | "pipx") => args.iter().any(|s| s == "run"),
        _ => false,
    }
}

fn script(value: &str) -> bool {
    Path::new(value).extension().is_some_and(|x| {
        matches!(
            x.to_str(),
            Some("sh" | "py" | "rb" | "js" | "ts" | "mjs" | "cjs" | "pl")
        )
    })
}

fn operand(text: &str) -> (&str, &str) {
    if let Some((key, value)) = text.split_once('=') {
        if !key.contains('/') {
            return (&text[..key.len() + 1], value);
        }
    }
    ("", text)
}

fn argument(
    repo: &Path,
    cwd: &Path,
    value: &str,
    known: impl Fn(&str) -> bool,
) -> Result<Option<PathBuf>> {
    if value.contains("://") && url::Url::parse(value).is_ok() {
        return Ok(None);
    }
    let path = location(repo, cwd, value)?;
    let key = path.strip_prefix(repo).ok().and_then(Path::to_str);
    if key.is_some_and(known) {
        return Ok(Some(path));
    }
    // A slash alone says nothing about a file: image names, packages
    // and time zones all use it. Explicit relative paths must resolve.
    if value.starts_with("./") || value.split('/').any(|p| p == "..") {
        return Err(problem(
            "指向知识库里不存在的文件，请检查路径和工作目录，或把文件加入知识库",
        ));
    }
    Ok(None)
}

impl Program {
    pub fn bind(
        env: &ServiceEnv,
        host: &Host,
        target: &str,
        repo: &Path,
        entries: &BTreeMap<String, RepoEntry>,
        supports_cwd: bool,
        m: &mut ResolvedMcp,
    ) -> Result<Self> {
        let mut program = Self::default();
        if m.transport != "stdio" {
            return Ok(program);
        }
        let command = m.fields["command"].as_str().ok_or_else(pending)?.to_owned();
        let cwd = m.fields["cwd"]
            .as_str()
            .map(|p| repo.join(p))
            .unwrap_or_else(|| repo.to_owned());
        if supports_cwd {
            m.fields["cwd"] = Value::String(cwd.to_str().ok_or_else(pending)?.into());
        }
        let fixed = command.contains('/');
        let mapped = host.programs.get(&(target.to_owned(), command.clone()));
        let (choices, unreadable) = if fixed {
            (vec![], None)
        } else {
            candidates(env, &command, mapped)
        };
        let selected = if fixed {
            Some(cwd.join(&command))
        } else {
            mapped
                .cloned()
                .or_else(|| (choices.len() == 1).then(|| choices[0].clone()))
        };
        let mut info = Info {
            command,
            args: shown_args(&m.fields),
            candidates: choices,
            needs_choice: selected.is_none(),
            selected,
            fixed,
            ..Info::default()
        };
        let bound = (|| -> Result<()> {
            if let Some(path) = &info.selected {
                m.fields["command"] = Value::String(path.to_str().ok_or_else(pending)?.into());
                if path.starts_with(repo) {
                    if !program.bind_file(repo, path, entries)?.executable {
                        return Err(problem("知识库里的启动程序没有执行权限，请先修正"));
                    }
                } else {
                    if fixed && !Path::new(&info.command).is_absolute() {
                        return Err(problem("相对命令路径指向知识库外，请填写绝对路径"));
                    }
                    program.local = Some((path.clone(), digest(env, path)?));
                }
            } else if info.candidates.is_empty() {
                if let Some(e) = unreadable {
                    return Err(e);
                }
            }
            Ok(())
        })();
        if let Err(e) = bound {
            info.error = Some(e.message.clone());
            info.error_in = Some("program");
            if fixed {
                return Err(about(e, "program", json!(info)));
            }
            // Keep a broken mapping discoverable so chosen() can replace it
            // for all readers. require_program() refuses this proposal.
            info.needs_choice = true;
            info.selected = None;
        }
        let arguments = (|| -> Result<()> {
            if downloads(&info.command, &info.args) {
                info.warnings
                    .push(format!("{} 会下载并运行代码", info.command));
            }
            for (i, arg) in info.args.iter().enumerate() {
                // Bind real paths even when an operand is hidden for display.
                let (prefix, value) = operand(m.fields["args"][i].as_str().ok_or_else(pending)?);
                let path = argument(repo, &cwd, value, |s| entries.contains_key(s))
                    .map_err(|e| problem(&format!("第 {} 个参数：{}", i + 1, e.message)))?;
                if let Some(path) = path {
                    program.bind_file(repo, &path, entries)?;
                    m.fields["args"][i] =
                        Value::String(format!("{prefix}{}", path.to_str().ok_or_else(pending)?));
                } else {
                    let missing = if script(value) {
                        "知识库里没有这个文件。"
                    } else {
                        ""
                    };
                    info.warnings.push(format!(
                        "第 {} 个参数 {arg}：{missing}这段代码不归 Continuo 管，它以后变了不会再问你",
                        i + 1
                    ));
                }
            }
            Ok(())
        })();
        if let Err(e) = arguments {
            info.error = Some(e.message.clone());
            info.error_in = Some("arguments");
            return Err(about(e, "program", json!(info)));
        }
        program.info = Some(info);
        Ok(program)
    }
    fn bind_file(
        &mut self,
        repo: &Path,
        path: &Path,
        entries: &BTreeMap<String, RepoEntry>,
    ) -> Result<&RepoEntry> {
        let relative = path
            .strip_prefix(repo)
            .ok()
            .and_then(Path::to_str)
            .ok_or_else(|| problem("请指定知识库里已有的文件"))?;
        if !safe_relative(relative) {
            return Err(problem("请使用知识库内的有效文件路径"));
        }
        let entry = entries
            .get(relative)
            .ok_or_else(|| problem("请指定知识库里已有的文件"))?;
        Ok(self
            .files
            .entry(relative.into())
            .or_insert_with(|| entry.clone()))
    }
    pub fn history_paths(&self) -> Vec<String> {
        self.files
            .keys()
            .map(|p| format!(":(literal){p}"))
            .collect()
    }
    pub fn recheck(&self, env: &ServiceEnv) -> Result<()> {
        if let Some(error) = self.info.as_ref().and_then(|p| p.error.as_ref()) {
            return Err(problem(error));
        }
        if let Some((path, sha)) = &self.local {
            if digest(env, path)? != *sha {
                return Err(pending());
            }
        }
        Ok(())
    }
}

/// A newly added profile can share an existing file without yet sharing
/// the local program mapping. Let the person pick once for that file.
/// This placeholder is never writable: chosen() rebuilds every landing
/// with the selected path, and require_program() refuses an empty choice.
pub(super) fn ask_together(takers: &mut [place::Taker]) {
    let mut live = takers.iter().filter(|t| t.active);
    let Some(unset) = live
        .clone()
        .find(|t| t.asks.program.info.as_ref().is_some_and(|p| p.needs_choice))
    else {
        return;
    };
    if !live.any(|t| {
        t.asks
            .program
            .info
            .as_ref()
            .is_some_and(|p| p.selected.is_some())
    }) {
        return;
    }
    let mut proposal = unset.asks.program.clone();
    let Some(info) = &mut proposal.info else {
        return;
    };
    info.missing_target = Some(unset.target.id.clone());
    let display = unset.display.clone();
    let command = info.command.clone();
    for t in takers
        .iter_mut()
        .filter(|t| t.active && t.asks.mcp.fields["command"] == command)
    {
        t.asks.program = proposal.clone();
        t.asks.entry[&t.asks.codec.stdio.command] = json!(command);
        t.display.clone_from(&display);
    }
}

impl Route {
    pub(super) fn require_program(&self) -> Result<()> {
        if let Some(info) = &self.asks.program.info {
            if let Some(error) = &info.error {
                return Err(about(problem(error), "program", json!(info)));
            }
            if info.needs_choice {
                let words = if info.candidates.is_empty() {
                    "没有找到可执行程序，请填写程序的绝对路径"
                } else {
                    "找到了多个可执行程序，请选择其中一个"
                };
                let error = missing(&info.command, words);
                return Err(match &info.missing_target {
                    Some(target) => about(error, "target", json!(target)),
                    None => error,
                });
            }
        }
        Ok(())
    }
}

fn missing(command: &str, words: &str) -> crate::Error {
    Code::Blocked
        .err(format!("命令 {command}：{words}"))
        .details(json!({
            "reason":"program_not_mapped","command":command,"says":words
        }))
}

/// Resolve only the commands of the requested connections. A path from a
/// form is never a general-purpose host override, nor does it persist here.
impl Batch {
    pub(super) fn chosen(env: &ServiceEnv, params: &Value) -> Result<Self> {
        let current = host(env)?;
        let batch = Self::read(env, current.clone()).map_err(diagnostic)?;
        let items = params["items"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(std::slice::from_ref(params));
        let mut choices = BTreeMap::new();
        let mut replacing = BTreeMap::new();
        for item in items {
            let Some(path) = item["program_path"].as_str() else {
                continue;
            };
            let target = item["target"].as_str().ok_or_else(pending)?;
            let entry = item["entry"].as_str();
            let routes = batch.of(target);
            let route = if let Some(id) = item["id"].as_str() {
                let index = batch
                    .find(target, id, entry)
                    .map_err(|e| said(e, target, id))?;
                &routes[index]
            } else {
                routes
                    .iter()
                    .find(|r| {
                        r.takers.get(target).is_some_and(Option::is_some)
                            && Some(r.server.as_str()) == entry
                    })
                    .ok_or_else(|| problem("这条连接目前不能选择程序，请刷新列表"))?
            };
            let Some(info) = &route.asks.program.info else {
                return Err(problem("网址型连接不使用本机程序"));
            };
            let path = PathBuf::from(path);
            if info.fixed {
                if info.selected.as_ref() != Some(&path) {
                    return Err(problem("连接已指定程序，请在知识库里修改命令"));
                }
                continue;
            }
            if info.selected.as_ref() != Some(&path) {
                executable(env.guard(), env.paths().config_dir(), &path)?;
            }
            if info.error_in == Some("program") && item.get("entry").is_some() {
                replacing.insert((&route.path, &route.server), batch.basis(route)?.connection);
            }
            for (key, _) in route.takers.iter().filter(|(_, live)| live.is_some()) {
                let key = (key.clone(), info.command.clone());
                if choices
                    .insert(key, path.clone())
                    .is_some_and(|was| was != path)
                {
                    return Err(problem("同一配置的同一命令只能选择一个程序，请统一路径"));
                }
            }
        }
        if choices
            .iter()
            .all(|(k, p)| current.programs.get(k) == Some(p))
        {
            return Ok(batch);
        }
        let mut selected = (*current).clone();
        selected.programs.extend(choices);
        let mut updated = Self::read(env, Rc::new(selected)).map_err(diagnostic)?;
        for route in &mut updated.routes {
            route.asks.program.replaces = replacing.remove(&(&route.path, &route.server));
        }
        Ok(updated)
    }
}

/// The import has no approved program selection yet. A name is always
/// repairable at release time. A fixed path or a missing script is not.
pub(crate) fn import_warning(
    guard: &PathGuard,
    library: &crate::v2::library::Reviewed<'_>,
    fields: &Value,
) -> Option<String> {
    let repo = library.library().root();
    if fields.get("url").is_some() {
        return destination::http_warning(fields);
    }
    fields.get("command")?;
    let command = match destination::stdio(fields, &mut vec![], &mut vec![]) {
        Ok(command) => command,
        Err(words) => return Some(words),
    };
    let cwd = fields["cwd"]
        .as_str()
        .map(|p| repo.join(p))
        .unwrap_or_else(|| repo.to_owned());
    if command.contains('/') {
        let path = cwd.join(command);
        if let Ok(rel) = path.strip_prefix(repo) {
            if !rel
                .to_str()
                .is_some_and(|s| safe_relative(s) && library.read(s).is_ok_and(|f| f.executable))
            {
                return Some(
                    "启动命令指向的文件不在知识库里或没有执行权限，请检查命令和工作目录".into(),
                );
            }
        } else if !Path::new(command).is_absolute() {
            return Some("相对命令路径指向知识库外，请填写绝对路径".into());
        } else {
            let paths = crate::v2::contract::LocalPaths::for_home(guard.home());
            if let Err(e) =
                executable(guard, paths.config_dir(), &path).and_then(|real| readable(&real, &path))
            {
                return Some(format!("启动命令不可用。{}", e.message));
            }
        }
    }
    for (i, arg) in fields["args"].as_array()?.iter().enumerate() {
        let (_, value) = operand(arg.as_str()?);
        if let Err(e) = argument(repo, &cwd, value, |s| library.contains(s)) {
            return Some(format!("第 {} 个参数：{}", i + 1, e.message));
        }
    }
    None
}
