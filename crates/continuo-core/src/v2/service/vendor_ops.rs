//! Third-party skills (core-model 6.9). The person names the folder an agent's skill link leads
//! to; from its Git checkout, and optionally a `skills.external.json`, this works out what the
//! lock has to record and says what is missing. Nothing is read before the folder is named, and
//! a grant from MCP or a background run is refused: an agent cannot open a folder to itself.
use super::{
    entry_ops::with_main,
    repo_ops::text,
    state::{checked, expand_path},
    Ctx, ServiceEnv,
};
use crate::{
    format_v1::{git_branch, git_remote, is_id},
    v2::{
        contract::{caller::Origin, Code, PathScope, ReadOnlyView, ScopedView},
        import::batch::{external_entry, vendor_problem, ListedSource},
        vendor::{self, Checkout, Isolated, Pin, Want},
    },
    Error, Result,
};
use serde_json::{json, Value};
use std::{
    cell::OnceCell,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) const DEFAULT: &str = "default";
pub(super) const NOT_A_BRANCH: &str = "分支名不能用：只写名字，比如 main，不带 refs/heads/";

/// What `vendors` of a batch import came to.
#[derive(Default)]
pub(super) struct Granted {
    /// Ready to be stored, by skill.
    pub checkouts: BTreeMap<String, Vec<Checkout>>,
    /// Every grant with what was found and what is missing, in the order given.
    pub views: Vec<Value>,
}

fn invalid() -> Error {
    Code::InvalidParams.err("invalid third-party source")
}

pub(super) fn granted(ctx: &Ctx, params: &Value) -> Result<Granted> {
    let mut out = Granted::default();
    let Some(grants) = params.get("vendors").and_then(Value::as_array) else {
        return Ok(out);
    };
    if !grants.is_empty() && matches!(ctx.caller.origin(), Origin::Mcp | Origin::Background) {
        return Err(Code::NeedsLocalConfirmation
            .err("only the person at this machine can name a folder to read a skill from"));
    }
    for grant in grants {
        let id = text(grant, "id").ok_or_else(invalid)?;
        // Whatever is wrong with one folder stays with that skill.
        let found = source(ctx.env, id, grant).unwrap_or_else(|e| Found {
            problem: Some(vendor_problem(&e)),
            ..Found::default()
        });
        if found.missing.is_empty() && found.problem.is_none() {
            let checkouts = found.checkouts.clone();
            if out.checkouts.insert(id.to_owned(), checkouts).is_some() {
                return Err(invalid());
            }
        }
        out.views.push(found.view(id));
    }
    Ok(out)
}

#[derive(Default)]
struct Found {
    checkouts: Vec<Checkout>,
    /// Agent, folder as named, and the variant it gets.
    places: Vec<(String, PathBuf, Option<String>)>,
    repo: Option<String>,
    repo_from: Option<&'static str>,
    license: Option<String>,
    /// The branch to follow, only when the person named one.
    branch: Option<String>,
    /// The one their source list has, for them to take or leave.
    listed_branch: Option<String>,
    /// `checkout`: no Git checkout around the folder; `repo`: no usable address.
    missing: Vec<&'static str>,
    problem: Option<String>,
    warnings: Vec<String>,
}

impl Found {
    fn view(&self, id: &str) -> Value {
        json!({
            "id": id,
            "sources": self.places.iter().map(|(agent, path, variant)| json!({
                "agent": agent, "path": path, "variant": variant,
            })).collect::<Vec<_>>(),
            "variants": self.checkouts.iter().map(|c| json!({
                "variant": c.variant,
                "checkout": c.checkout,
                "subdir": c.subdir,
                "commit": c.commit,
                "binaries": c.binary_sha256.keys().collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "repo": self.repo,
            "repo_from": self.repo_from,
            "license": self.license,
            "branch": self.branch,
            "listed_branch": self.listed_branch,
            "missing": self.missing,
            "problem": self.problem,
            "warnings": self.warnings,
        })
    }
}

/// The Git checkout around a folder the person named, and the folder inside it.
fn locate(env: &ServiceEnv, path: &Path) -> Result<Option<(PathBuf, String)>> {
    // The folder may itself be a link; where it leads is checked before anything is read.
    env.check_path(path)?;
    let Ok(real) = fs::canonicalize(path) else {
        return Ok(None);
    };
    checked(env, &real)?;
    for dir in real.ancestors().take_while(|dir| *dir != env.home()) {
        // A worktree or submodule keeps its history elsewhere: not read.
        if dir
            .join(".git")
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir())
        {
            let inside = real.strip_prefix(dir).ok().and_then(Path::to_str);
            return Ok(inside.map(|inside| {
                let inside = if inside.is_empty() { "." } else { inside };
                (dir.to_owned(), inside.to_owned())
            }));
        }
    }
    Ok(None)
}

/// `host/owner/name` of an address, to compare SSH and HTTPS spellings of one repository.
pub(super) fn identity(repo: &str) -> String {
    let rest = repo
        .strip_prefix("git@")
        .map(|r| r.replacen(':', "/", 1))
        .or_else(|| {
            let (_, rest) = repo.split_once("://")?;
            Some(rest.strip_prefix("git@").unwrap_or(rest).to_owned())
        })
        .unwrap_or_else(|| repo.to_owned());
    let rest = rest.trim_end_matches('/');
    rest.strip_suffix(".git").unwrap_or(rest).to_lowercase()
}

fn listed(
    env: &ServiceEnv,
    grant: &Value,
    id: &str,
    out: &mut Found,
) -> Result<Option<ListedSource>> {
    let Some(raw) = text(grant, "manifest") else {
        return Ok(None);
    };
    let path = expand_path(env, raw)?;
    checked(env, &path)?;
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return Err(invalid());
    };
    let bytes = match dir.is_dir() {
        true => ScopedView::new(&[PathScope::new(dir).file(name)])?.read(&path)?,
        false => None,
    };
    let entry = match bytes.as_deref().map(|bytes| external_entry(bytes, id)) {
        Some(Ok(entry)) => entry,
        Some(Err(_)) => {
            out.warnings.push("来源清单里这一项读不懂，没有用它".into());
            return Ok(None);
        }
        None => None,
    };
    if entry.is_none() {
        out.warnings.push("来源清单里没有这个技能".into());
    }
    Ok(entry)
}

fn source(env: &ServiceEnv, id: &str, grant: &Value) -> Result<Found> {
    let mut out = Found::default();
    if !is_id(id) {
        return Err(invalid());
    }
    let list = listed(env, grant, id, &mut out)?;
    let mut used: BTreeMap<String, (PathBuf, String)> = BTreeMap::new();
    for place in grant["sources"].as_array().ok_or_else(invalid)? {
        let agent = text(place, "agent").ok_or_else(invalid)?;
        let path = expand_path(env, text(place, "path").ok_or_else(invalid)?)?;
        let found = locate(env, &path)?;
        out.places.push((agent.to_owned(), path, None));
        match found {
            None => {
                if !out.missing.contains(&"checkout") {
                    out.missing.push("checkout");
                }
            }
            Some(found) => {
                if let Some(first) = used.get(agent) {
                    if *first != found {
                        out.problem =
                            Some(format!("{agent} 的几处链到了不同的目录，没法定用哪一份"));
                    }
                }
                used.insert(agent.to_owned(), found);
            }
        }
    }
    let declared = text(grant, "repo");
    if declared.is_some_and(|repo| !git_remote(repo)) {
        out.problem = Some("来源地址不能用：要写 https 或 SSH 地址，不带用户名和令牌".into());
    }
    out.branch = text(grant, "branch")
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    if out.branch.as_deref().is_some_and(|name| !git_branch(name)) {
        out.branch = None;
        out.problem = Some(NOT_A_BRANCH.into());
    }
    out.listed_branch = list
        .as_ref()
        .map(|l| l.branch.clone())
        .filter(|name| git_branch(name));
    out.license = text(grant, "license")
        .map(str::to_owned)
        .or_else(|| list.as_ref()?.license.clone());
    if out.problem.is_some() || !out.missing.is_empty() {
        out.repo = declared.map(str::to_owned);
        return Ok(out);
    }

    // The folder most agents fall back to: what the list calls the default, else the first.
    let default = list
        .as_ref()
        .and_then(|l| l.path.get(DEFAULT))
        .and_then(|subdir| used.values().find(|(_, used)| used == subdir))
        .or_else(|| used.values().next())
        .cloned()
        .ok_or_else(invalid)?;
    let mut variants = vec![(DEFAULT.to_owned(), default.clone())];
    for (agent, place) in &used {
        let own = *place != default;
        if own {
            variants.push((agent.clone(), place.clone()));
        }
        for (_, _, variant) in out.places.iter_mut().filter(|(a, ..)| a == agent) {
            *variant = Some(if own { agent.clone() } else { DEFAULT.into() });
        }
        if let Some(expected) = list.as_ref().and_then(|l| {
            let short = agent.split('-').next().unwrap_or(agent);
            [agent.as_str(), short, DEFAULT]
                .iter()
                .find_map(|name| l.path.get(*name))
        }) {
            if *expected != place.1 {
                out.warnings.push(format!(
                    "清单里 {agent} 用的是 {expected}，实际链到 {}，按实际的存",
                    place.1
                ));
            }
        }
    }
    for (variant, (checkout, subdir)) in variants {
        let recorded = match vendor::origin(&checkout) {
            Ok(recorded) => recorded.filter(|url| git_remote(url)),
            Err(e) => {
                out.problem = Some(vendor_problem(&e));
                return Ok(out);
            }
        };
        let (repo, from) = match (&recorded, declared, &list) {
            (Some(url), Some(said), _) if identity(url) != identity(said) => {
                out.repo = Some(url.clone());
                out.problem = Some(format!("检出记录的来源是 {url}，和填的不一样"));
                return Ok(out);
            }
            (Some(url), _, _) => (url.clone(), "checkout"),
            (None, Some(said), _) => (said.to_owned(), "person"),
            (None, None, Some(list)) => (list.repo.clone(), "manifest"),
            (None, None, None) => {
                out.missing.push("repo");
                return Ok(out);
            }
        };
        if let (Some(url), Some(list)) = (&recorded, &list) {
            if identity(url) != identity(&list.repo) {
                out.warnings.push(format!(
                    "清单里写的来源是 {}，检出记录的是 {url}，按检出的存",
                    list.repo
                ));
            }
        }
        out.repo = Some(repo.clone());
        out.repo_from = Some(from);
        let mut checkout = Checkout {
            commit: match vendor::checked_out(&checkout) {
                Ok(commit) => commit,
                Err(e) => {
                    out.problem = Some(vendor_problem(&e));
                    return Ok(out);
                }
            },
            checkout,
            variant,
            repo,
            branch: out.branch.clone(),
            subdir,
            license: out.license.clone().unwrap_or_else(|| "UNKNOWN".into()),
            binary_sha256: BTreeMap::new(),
            declared: recorded.is_none(),
        };
        match vendor::binaries(env.guard(), &checkout) {
            Ok(found) => checkout.binary_sha256 = found,
            Err(e) => out.problem = Some(vendor_problem(&e)),
        }
        out.checkouts.push(checkout);
    }
    out.warnings.dedup();
    Ok(out)
}

/// The branch an update looks at and records: the one given (empty: the default branch of the
/// source), else the recorded one.
pub(super) fn branch(pins: &[Pin], given: Option<&str>) -> Result<Option<String>> {
    match given {
        Some("") => Ok(None),
        Some(name) if git_branch(name) => Ok(Some(name.to_owned())),
        Some(_) => Err(Code::InvalidParams.err(NOT_A_BRANCH)),
        None => match pins {
            [first, rest @ ..] if rest.iter().all(|p| p.branch == first.branch) => {
                Ok(first.branch.clone())
            }
            _ => Err(Code::InvalidParams
                .err("the variants of this skill follow different branches; name one")),
        },
    }
}

/// The third-party source a call looks at: fetched once, while the lock is free, and gone with
/// the call.
#[derive(Default)]
pub(super) struct Source {
    held: OnceCell<Result<Isolated>>,
    /// Repository and commit a plan under the lock needs.
    wanted: OnceCell<(String, String)>,
}

impl Source {
    /// Fetch what the plan that was just given up needed. The lock is free again. `false`: that
    /// was not why it was given up.
    pub fn bring(&self, env: &ServiceEnv) -> bool {
        let Some((repo, commit)) = self.wanted.get() else {
            return false;
        };
        let mut fetched = false;
        self.held.get_or_init(|| {
            fetched = true;
            fetch(env, repo, &Want::Commit(commit))
        });
        fetched
    }
}

/// How long a source may take.
pub(super) fn patience(env: &ServiceEnv) -> Duration {
    env.network.unwrap_or(vendor::PATIENCE)
}

fn fetch(env: &ServiceEnv, repo: &str, want: &Want<'_>) -> Result<Isolated> {
    let (guard, paths, url) = (env.guard(), env.paths(), env.upstream_url(repo));
    vendor::fetch(guard, paths, repo, url, want, patience(env))
}

/// The commit of `repo` this call looks at, in isolation. Under the lock nothing is fetched: the
/// plan is given up, and made again once `Source::bring` has it.
pub(super) fn isolated<'a>(ctx: &Ctx<'a>, repo: &str, want: &Want<'_>) -> Result<&'a Isolated> {
    let source = ctx.source;
    if let Want::Commit(commit) = want {
        if ctx.lock.is_some() && source.held.get().is_none() {
            let _ = source.wanted.set((repo.to_owned(), (*commit).to_owned()));
            return Err(Code::Busy.err("the source of this skill is fetched first"));
        }
    }
    let held = source.held.get_or_init(|| fetch(ctx.env, repo, want));
    let held = held.as_ref().map_err(Error::clone)?;
    match want {
        Want::Commit(commit) if held.repo() != repo || held.commit() != *commit => {
            Err(Code::PlanChanged.err("等待的时候知识库里的来源变了，请重新来一次"))
        }
        _ => Ok(held),
    }
}

/// The stored variants of a skill checked out again at one commit, for an update.
pub(super) fn upstream(
    ctx: &Ctx,
    id: &str,
    pins: &[Pin],
    want: &Want<'_>,
    branch: Option<&str>,
) -> Result<Vec<Checkout>> {
    let repo = match pins {
        [first, rest @ ..] if rest.iter().all(|p| p.repo == first.repo) => &first.repo,
        _ => {
            return Err(Code::Blocked
                .err("the variants of this skill come from different sources; import them again"))
        }
    };
    let source = isolated(ctx, repo, want)?;
    let (checkout, commit) = (source.path(), source.commit().to_owned());
    let guard = ctx.env.guard();
    let mut out = Vec::new();
    for pin in pins {
        let Some(files) = vendor::unpack(source, &pin.subdir)? else {
            return Err(Code::NotFound
                .err(format!(
                    "the source has no skill at {} any more; the stored snapshot keeps working",
                    pin.subdir
                ))
                .details(json!({"commit": commit, "subdir": pin.subdir})));
        };
        if !files.is_empty() {
            let root = format!("vendor/{id}/{}", pin.variant);
            with_main(ctx, true, |main| {
                vendor::no_news(main.view, &root, source, &pin.subdir, &files)
            })?;
        }
        let mut next = Checkout {
            checkout: checkout.clone(),
            variant: pin.variant.clone(),
            repo: pin.repo.clone(),
            branch: branch.map(str::to_owned),
            commit: commit.clone(),
            subdir: pin.subdir.clone(),
            license: pin.license.clone(),
            binary_sha256: BTreeMap::new(),
            declared: false,
        };
        next.binary_sha256 = vendor::binaries(guard, &next)?;
        out.push(next);
    }
    Ok(out)
}
