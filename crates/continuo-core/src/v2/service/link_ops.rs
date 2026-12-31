//! Adding third-party skills from a pasted address (core-model 6.9). The address is fetched into
//! isolation, what is there is shown, and the chosen skills are stored exactly like imported
//! ones: a snapshot and a lock each, in one commit, with the set they go into when one is named.
//! The commit, its effects and its confirmation are those of every library edit (`entry_ops`).
//!
//! Only `https://` and `git@` addresses of a named host, never with a user name or a token. The
//! fetch uses what Git on this machine can already sign in with and asks nobody anything.
use super::{entry_ops::with_main, repo_ops::text, vendor_ops, Ctx};
use crate::{
    format_v1::{git_branch, git_remote, is_id},
    v2::{
        contract::{
            caller::Origin, digest_json, display_safe, Code, EntryKind, PathGuard, RepoChangeset,
        },
        library::{Reviewed, Storage},
        vendor::{self, told, Checkout, FileKind, Import, Isolated, Named, Skill, Want, ADD_LIMIT},
    },
    Error, Result,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// A name can be judged by the person who reads it, and never leads to this machine by itself.
fn named(repo: &str) -> Result<()> {
    match vendor::named_host(repo) {
        true => Ok(()),
        false => Err(told(
            Code::InvalidParams,
            "这个地址是一个 IP，或者是这台电脑、局域网里的名字，不能从那里添加",
            "用网站的域名，比如 https://github.com/作者/仓库。公司自己的网站也要用它的域名",
        )),
    }
}

const PASTE: &str = "打开仓库页面，把浏览器地址栏里的地址整个复制过来。也可以贴某个技能文件夹，或者它的 SKILL.md 的地址";

/// What a pasted address names.
#[derive(Debug, PartialEq, Eq)]
struct Link {
    /// The address Git fetches, as the lock records it.
    repo: String,
    /// Branch or tag and the folder below it, still in one: both may hold a `/`.
    place: Vec<String>,
    /// The address of a file, not of a folder.
    file: bool,
}

fn parse(given: &str) -> Result<Link> {
    let no = |what: &str| told(Code::InvalidParams, what, PASTE);
    let given = given.trim();
    if given.is_empty() || given.len() > 2048 || display_safe(given).len() != given.len() {
        return Err(no("这不是一个能用的地址"));
    }
    if given.starts_with("git@") {
        let repo = given.trim_end_matches('/').to_owned();
        let plain = |c: char| c.is_ascii_alphanumeric() || "._-/~".contains(c);
        let parts = repo.strip_prefix("git@").and_then(|r| r.split_once(':'));
        return match parts {
            Some((host, path))
                if git_remote(&repo)
                    && host.starts_with(|c: char| c.is_ascii_alphanumeric())
                    && host
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || ".-".contains(c))
                    && !path.starts_with(['-', '/'])
                    && path.chars().all(plain)
                    && !path.split('/').any(|part| matches!(part, "" | "." | "..")) =>
            {
                named(&repo)?;
                Ok(Link {
                    repo,
                    place: Vec::new(),
                    file: false,
                })
            }
            _ => Err(no(
                "这个 git@ 地址不完整，应该像 git@github.com:作者/仓库.git",
            )),
        };
    }
    // The way a browser shows it when it hides the scheme.
    let full = match given.starts_with("github.com/") {
        true => format!("https://{given}"),
        false => given.to_owned(),
    };
    if !full.starts_with("https://") {
        return Err(no("只能贴 https:// 或 git@ 开头的地址"));
    }
    let mut url = url::Url::parse(&full).map_err(|_| no("这不是一个能用的地址"))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(told(
            Code::InvalidParams,
            "地址里带着用户名或令牌，没有用它",
            "把 @ 前面的那一段去掉再贴。私有仓库用这台电脑的 git 已有的登录",
        ));
    }
    url.set_query(None);
    url.set_fragment(None);
    let mut parts = url
        .path_segments()
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .map(|part| decoded(part).ok_or_else(|| no("这不是一个能用的地址")))
        .collect::<Result<Vec<String>>>()?;
    // GitLab puts a `-` before `tree`; its projects may lie deeper than two folders.
    let kinds = ["tree", "blob"];
    let at = match parts.iter().position(|part| part == "-") {
        Some(dash)
            if parts
                .get(dash + 1)
                .is_some_and(|k| kinds.contains(&k.as_str())) =>
        {
            parts.remove(dash);
            Some(dash)
        }
        _ => (parts.len() > 2 && kinds.contains(&parts[2].as_str())).then_some(2),
    };
    let github = url.host_str() == Some("github.com");
    if parts.len() < 2 || at.is_some_and(|at| at < 2) || (github && at.is_none() && parts.len() > 2)
    {
        return Err(no("这个地址不是一个仓库，也不是仓库里的文件夹"));
    }
    let mut place = at.map(|at| parts.split_off(at)).unwrap_or_default();
    let file = place.first().is_some_and(|kind| kind == "blob");
    if at.is_some() {
        place.remove(0);
        if place.is_empty() {
            return Err(no("地址不完整，少了分支"));
        }
    }
    if let Some(last) = parts.last_mut().filter(|last| !last.ends_with(".git")) {
        last.push_str(".git");
    }
    url.path_segments_mut()
        .map_err(|()| no("这不是一个能用的地址"))?
        .clear()
        .extend(&parts);
    let repo = url.to_string();
    if !git_remote(&repo) {
        return Err(no("这不是一个能用的地址"));
    }
    named(&repo)?;
    Ok(Link { repo, place, file })
}

/// `%E6%8A%98` as it was meant; `None` for what is no text or would be another path.
fn decoded(part: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut bytes = part.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let pair = [bytes.next()?, bytes.next()?];
        out.push(u8::from_str_radix(std::str::from_utf8(&pair).ok()?, 16).ok()?);
    }
    let text = String::from_utf8(out).ok()?;
    let safe = !text.contains(['/', '\\', ':']) && !matches!(text.as_str(), "." | "..");
    (safe && !text.chars().any(char::is_control)).then_some(text)
}

/// Which name of `place` is the branch or the tag, and which folder is left: the longest name
/// the source has. A full commit ID names itself.
fn split(place: &[String], names: &[Named]) -> Option<(Named, String)> {
    for end in (1..=place.len()).rev() {
        let name = place[..end].join("/");
        let rest = match &place[end..] {
            [] => ".".to_owned(),
            rest => rest.join("/"),
        };
        for named in [Named::Branch(name.clone()), Named::Tag(name)] {
            if names.contains(&named) {
                return Some((named, rest));
            }
        }
    }
    None
}

/// Whose repository it is and where, for a person: `github.com`, `art/paper-kit`.
fn whose(repo: &str) -> (String, String) {
    let rest = match repo.strip_prefix("git@") {
        Some(rest) => rest.replacen(':', "/", 1),
        None => repo.split_once("://").map_or(repo, |(_, r)| r).to_owned(),
    };
    let (host, path) = rest.split_once('/').unwrap_or((&rest, ""));
    let path = path.strip_suffix(".git").unwrap_or(path);
    (display_safe(host), display_safe(path))
}

/// A source fetched into isolation.
struct Fetched<'a> {
    repo: String,
    branch: Option<String>,
    tag: Option<String>,
    source: &'a Isolated,
    /// The folder the address names; `.` is all of it.
    under: String,
}

impl Fetched<'_> {
    fn skills(&self, ctx: &Ctx, under: &str) -> Result<(Vec<Skill>, usize)> {
        vendor::skills(ctx.env.guard(), self.source, under).map_err(|e| unreached(e, &self.repo))
    }

    fn view(&self) -> Value {
        let (host, owner) = whose(&self.repo);
        json!({
            "repo": self.repo,
            "host": host,
            "name": owner,
            "branch": self.branch,
            "tag": self.tag,
            "commit": self.source.commit(),
            "date": vendor::committed(self.source).ok(),
            "folder": self.under,
        })
    }
}

/// Why a source could not be reached, as far as Git says so.
fn unreached(e: Error, repo: &str) -> Error {
    if !Code::GitFailed.is(&e) {
        return e;
    }
    let details = e.details.clone().unwrap_or_default();
    let said = details["stderr"]
        .as_str()
        .unwrap_or_default()
        .to_lowercase()
        // The address is the author's: a repository may be called `ssl-redirect`.
        .replace(&repo.to_lowercase(), "");
    let any = |words: &[&str]| words.iter().any(|w| said.contains(w));
    let private = "仓库可能不存在，也可能是私有的。私有仓库要先在这台电脑的终端里用 git 拉得下来，Continuo 只用那份登录，不会弹出登录窗口";
    let (what, next) = if details["command"] == "checkout" {
        (
            "来源里有不能放进文件夹的文件名，已经停下",
            "这个仓库不能用。什么都没有存",
        )
    } else if details.get("timeout_ms").is_some() {
        (
            "来源太慢或者太大，等太久了，已经停下",
            "过一会儿再试。仓库很大的话，请作者把技能单独放一个仓库",
        )
    } else if details.get("limit").is_some() {
        ("来源太大，已经停下", "换一个小一点的仓库")
    } else if any(&["host key verification failed", "no matching host key"]) {
        (
            "这台电脑还没有连过这个网站，不能确认它是真的",
            "改贴 https:// 开头的地址，或者先在终端里用 ssh 连一次",
        )
    } else if any(&[
        "could not resolve",
        "failed to connect",
        "couldn't connect",
        "timed out",
        "unreachable",
        "connection re",
        "ssl_",
        "ssl certificate",
        "recv failure",
    ]) {
        ("连不上来源", "检查网络，过几分钟再试一次")
    } else if any(&["from redirection", "error: 30"]) {
        ("这个仓库搬了家", "在浏览器里打开它，把新的地址复制过来")
    } else if any(&["couldn't find remote ref", "not our ref"]) {
        (
            "来源里没有这个分支或者这一版了",
            "在浏览器里打开它，把现在的地址复制过来",
        )
    } else {
        ("拉不到这个仓库", private)
    };
    Code::GitFailed.err(what).details(json!({
        "reason": "link",
        "next": next,
        "repo": repo,
        "stderr": details["stderr"],
    }))
}

/// `link` with `branch` left out finds the branch in the address; with it, the address is the
/// repository alone, as `source.repo` of an earlier answer.
fn fetched<'a>(ctx: &Ctx<'a>, params: &Value, stored: bool) -> Result<Fetched<'a>> {
    let env = ctx.env;
    let link = parse(text(params, "link").unwrap_or_default())?;
    let given = text(params, "branch");
    if !link.place.is_empty() && (given.is_some() || stored) {
        return Err(Code::InvalidParams.err(
            "with a branch or a commit, name the repository alone: `source.repo` of the preview",
        ));
    }
    if given.is_some_and(|name| !name.is_empty() && !git_branch(name)) {
        return Err(Code::InvalidParams.err(vendor_ops::NOT_A_BRANCH));
    }
    let mut branch = given.filter(|name| !name.is_empty()).map(str::to_owned);
    let (mut tag, mut commit, mut under) = (None, None, ".".to_owned());
    if let Some(first) = link.place.first() {
        let url = env.upstream_url(&link.repo);
        let patience = vendor_ops::patience(env);
        let names = vendor::branches(env.guard(), env.paths(), url, patience)
            .map_err(|e| unreached(e, &link.repo))?;
        match split(&link.place, &names) {
            Some((Named::Branch(name), rest)) => (branch, under) = (Some(name), rest),
            Some((Named::Tag(name), rest)) => (tag, under) = (Some(name), rest),
            None if first.len() == 40 && first.bytes().all(|b| b.is_ascii_hexdigit()) => {
                commit = Some(first.to_ascii_lowercase());
                if link.place.len() > 1 {
                    under = link.place[1..].join("/");
                }
            }
            None => {
                return Err(told(
                    Code::NotFound,
                    format!("来源里没有叫「{}」的分支或标签", display_safe(first)),
                    PASTE,
                ))
            }
        }
    }
    if link.file {
        under = match under.strip_suffix("SKILL.md") {
            Some("") => ".".into(),
            Some(dir) if dir.ends_with('/') => dir.trim_end_matches('/').into(),
            _ => {
                return Err(told(
                    Code::InvalidParams,
                    "这是一个文件的地址，但它不是 SKILL.md",
                    "贴技能文件夹的地址，或者里面那个 SKILL.md 的地址",
                ))
            }
        };
    }
    let commit = text(params, "commit").map(str::to_owned).or(commit);
    let want = match (&commit, &branch, &tag) {
        (Some(commit), ..) => Want::Commit(commit),
        (_, Some(name), _) => Want::Branch(name),
        (_, _, Some(name)) => Want::Tag(name),
        _ => Want::Latest,
    };
    let source =
        vendor_ops::isolated(ctx, &link.repo, &want).map_err(|e| unreached(e, &link.repo))?;
    Ok(Fetched {
        repo: link.repo,
        branch,
        tag,
        source,
        under,
    })
}

/// Names in use, and which folder of which source a stored skill came from.
struct Taken {
    /// `true`: a skill of this name was deleted, and the name is never used again.
    ids: BTreeMap<String, bool>,
    sources: BTreeMap<(String, String), String>,
}

fn taken(view: &Reviewed<'_>) -> Result<Taken> {
    let mut out = Taken {
        ids: BTreeMap::new(),
        sources: BTreeMap::new(),
    };
    for path in view.approved_paths() {
        let gone = path.strip_prefix("deleted/skills/");
        if let Some(id) = gone.and_then(|p| p.strip_suffix(".toml")) {
            out.ids.insert(id.to_owned(), true);
        }
    }
    for ((kind, id), storage) in view.stored() {
        if kind != EntryKind::Skill {
            continue;
        }
        if storage == Storage::ThirdParty {
            for pin in vendor::pins(view, &id)? {
                let from = (vendor_ops::identity(&pin.repo), pin.subdir);
                out.sources.insert(from, id.clone());
            }
        }
        out.ids.insert(id, false);
    }
    Ok(out)
}

/// A name the library can use for a skill: its own, else its folder's.
fn suggested(skill: &Skill, repo: &str) -> String {
    let plain = |text: &str| {
        let words = text
            .to_ascii_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        let start = words.trim_start_matches(|c: char| !c.is_ascii_lowercase());
        let id = start[..start.len().min(64)]
            .trim_end_matches('-')
            .to_owned();
        is_id(&id).then_some(id)
    };
    let folder = match skill.path.as_str() {
        "." => whose(repo).1,
        path => path.to_owned(),
    };
    let named = skill.name.as_deref().and_then(plain);
    named
        .or_else(|| plain(folder.rsplit('/').next().unwrap_or_default()))
        .unwrap_or_else(|| "skill".into())
}

fn row(skill: &Skill, id: &str, taken: &Taken, repo: &str) -> Result<Value> {
    let mut out = serde_json::to_value(skill)?;
    out["id"] = json!(id);
    out["programs"] = json!(count(skill, FileKind::Program));
    out["binaries"] = json!(count(skill, FileKind::Binary));
    let from = (vendor_ops::identity(repo), skill.path.clone());
    out["stored_as"] = json!(taken.sources.get(&from));
    out["taken"] = json!(taken.ids.get(id).map(|deleted| match deleted {
        true => "deleted",
        false => "used",
    }));
    Ok(out)
}

fn count(skill: &Skill, kind: FileKind) -> usize {
    skill.files.iter().filter(|f| f.kind == kind).count()
}

/// `vendor.preview_add` before anything is chosen: which skills the address leads to.
pub(super) fn look(ctx: &Ctx, params: &Value) -> Result<Value> {
    only_the_person(ctx)?;
    // A machine without a library has nowhere to put them; said before anything is fetched.
    let taken = with_main(ctx, false, |main| taken(main.view))?;
    let from = fetched(ctx, params, false)?;
    let (skills, more) = from.skills(ctx, &from.under)?;
    if skills.is_empty() {
        return Err(told(
            Code::NotFound,
            match from.under.as_str() {
                "." => "这个仓库里没有技能：没有找到 SKILL.md".to_owned(),
                dir => format!("「{}」里没有技能：没有找到 SKILL.md", display_safe(dir)),
            },
            "一个技能是一个文件夹，里面有一个叫 SKILL.md 的文件。确认地址是不是贴对了",
        ));
    }
    let rows = skills
        .iter()
        .map(|skill| row(skill, &suggested(skill, &from.repo), &taken, &from.repo))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"source": from.view(), "skills": rows, "more": more}))
}

/// The address is the person's to name: an agent could otherwise have this machine fetch
/// anything with the person's sign-in.
fn only_the_person(ctx: &Ctx) -> Result<()> {
    match ctx.caller.origin() {
        Origin::Mcp | Origin::Background => Err(Code::NeedsLocalConfirmation
            .err("only the person at this machine can name an address to fetch a skill from")),
        _ => Ok(()),
    }
}

/// The chosen skills, checked out.
pub(super) struct Adding<'a> {
    from: Fetched<'a>,
    skills: Vec<(String, Skill, Checkout)>,
    set: Option<String>,
    only: Vec<String>,
}

pub(super) fn adding<'a>(ctx: &Ctx<'a>, params: &Value, stored: bool) -> Result<Adding<'a>> {
    only_the_person(ctx)?;
    let from = fetched(ctx, params, stored)?;
    let set = text(params, "set").map(str::to_owned);
    let mut only: Vec<String> = strings(&params["only"]);
    only.sort();
    if set.is_none() && !only.is_empty() {
        return Err(Code::InvalidParams.err("only limits a set; name the set as well"));
    }
    let guard = ctx.env.guard();
    let mut ids = BTreeSet::new();
    let mut skills = Vec::new();
    let mut room = ADD_LIMIT;
    for chosen in params["skills"].as_array().into_iter().flatten() {
        let path = text(chosen, "path").unwrap_or_default();
        let (mut found, _) = from.skills(ctx, path)?;
        found.retain(|skill| skill.path == path);
        let Some(skill) = found.pop() else {
            return Err(told(
                Code::NotFound,
                format!("来源的这一版里没有技能「{}」", display_safe(path)),
                "重新看一次这个地址，再选",
            ));
        };
        let id = match text(chosen, "id") {
            Some(id) => id.to_owned(),
            None => suggested(&skill, &from.repo),
        };
        if let Some(why) = &skill.problem {
            return Err(told(
                Code::Blocked,
                format!("「{id}」不能添加：{why}"),
                "去掉它，别的可以照常添加。什么都没有存",
            ));
        }
        if !ids.insert(id.clone()) {
            return Err(told(
                Code::AlreadyExists,
                format!("选中的技能里有两个英文名都是「{id}」"),
                "给其中一个换个英文名",
            ));
        }
        room = room.checked_sub(skill.size).ok_or_else(crowded)?;
        let mut checkout = Checkout {
            checkout: from.source.path(),
            variant: vendor_ops::DEFAULT.to_owned(),
            repo: from.repo.clone(),
            branch: from.branch.clone(),
            commit: from.source.commit().to_owned(),
            subdir: path.to_owned(),
            license: skill.license.clone(),
            binary_sha256: BTreeMap::new(),
            declared: false,
        };
        checkout.binary_sha256 = vendor::binaries(guard, &checkout)?;
        skills.push((id, skill, checkout));
    }
    if skills.is_empty() {
        return Err(Code::InvalidParams.err("choose at least one skill"));
    }
    Ok(Adding {
        from,
        skills,
        set,
        only,
    })
}

fn crowded() -> Error {
    told(
        Code::TooLarge,
        format!("选中的技能加起来超过 {} MB，太大了", ADD_LIMIT / 1_000_000),
        "少选几个，分几次添加。什么都没有存",
    )
}

fn strings(list: &Value) -> Vec<String> {
    let texts = list.as_array().into_iter().flatten();
    texts.filter_map(Value::as_str).map(str::to_owned).collect()
}

impl Adding<'_> {
    pub fn ids(&self) -> Vec<String> {
        self.skills.iter().map(|(id, ..)| id.clone()).collect()
    }

    /// One commit: a snapshot and a lock for each skill, and the set that uses them.
    pub fn changes(
        &self,
        guard: &PathGuard,
        view: &Reviewed<'_>,
        head: &str,
    ) -> Result<RepoChangeset> {
        let taken = taken(view)?;
        let mut all = RepoChangeset {
            parent: Some(head.to_owned()),
            changes: Vec::new(),
            message: match self.ids().as_slice() {
                [id] => format!("import: vendor/{id}"),
                ids => format!("import: vendor/{{{}}}", ids.join(",")),
            },
        };
        let mut room = ADD_LIMIT;
        for (id, skill, checkout) in &self.skills {
            let from = (vendor_ops::identity(&self.from.repo), skill.path.clone());
            if let Some(stored) = taken.sources.get(&from) {
                return Err(told(
                    Code::AlreadyExists,
                    format!("这个技能已经在知识库里了，叫「{stored}」"),
                    "要换成新版本，在知识库里打开它，点「看有没有新版本」",
                ));
            }
            if let Some(deleted) = taken.ids.get(id) {
                return Err(told(
                    Code::AlreadyExists,
                    match deleted {
                        true => format!("知识库里删除过叫「{id}」的技能，这个英文名不能再用"),
                        false => format!("知识库里已经有叫「{id}」的技能"),
                    },
                    "给它换一个英文名",
                ));
            }
            let sources = std::slice::from_ref(checkout);
            let import = vendor::prepare_import(guard, view, head, id, sources, room)?;
            let Import::Ready { plan, .. } = import else {
                return Err(crowded());
            };
            room = room.saturating_sub(skill.size);
            all.changes.extend(plan.changes);
        }
        if let Some(name) = &self.set {
            let library = view.library();
            let mut set = library
                .set(name)?
                .ok_or_else(|| Code::NotFound.err("no such set in the library"))?;
            for (id, ..) in &self.skills {
                if !set.skills.contains(id) {
                    set.skills.push(id.clone());
                }
                if !self.only.is_empty() {
                    set.only.skills.insert(id.clone(), self.only.clone());
                }
            }
            all.changes.push(library.put_set(name, &set)?);
        }
        Ok(all)
    }

    /// What the person who confirms reads first, and the numbers behind it.
    pub fn describe(&self, summary: &mut Vec<String>, details: &mut Vec<String>) {
        let (host, owner) = whose(&self.from.repo);
        summary.push(format!("来自 {host} 上的 {owner}（{}）", self.from.repo));
        for (id, skill, checkout) in &self.skills {
            let programs = count(skill, FileKind::Program);
            let mut line = format!("「{id}」有 {} 个文件", skill.files.len());
            line.push_str(&match programs {
                0 => "，没有能执行的程序".to_owned(),
                n => format!("，其中 {n} 个是能执行的程序"),
            });
            if !checkout.binary_sha256.is_empty() {
                line.push_str(&format!(
                    "，{} 个不是文字、看不出内容",
                    checkout.binary_sha256.len()
                ));
            }
            line.push_str(&match skill.license.as_str() {
                "UNKNOWN" => "，来源没有写明许可".to_owned(),
                license => format!("，许可 {license}"),
            });
            summary.push(line);
            for need in &skill.needs {
                details.push(format!("「{id}」的作者写着需要：{}", need.text));
            }
            for (path, sha) in &checkout.binary_sha256 {
                details.push(format!("「{id}」的 {path} 不是文字，内容摘要 {sha}"));
            }
        }
        summary.push(match (&self.set, self.only.as_slice()) {
            (None, _) => "先不放进任何分组，还没有 agent 会用到".to_owned(),
            (Some(set), []) => format!("放进分组「{set}」，给用这个分组的所有 agent"),
            (Some(set), only) => format!("放进分组「{set}」，只给 {}", only.join("、")),
        });
        summary.push(match &self.from.branch {
            Some(name) => format!("以后看新版本跟来源的「{name}」分支"),
            None => "以后看新版本跟来源的默认分支".to_owned(),
        });
        details.push(format!("来源的提交 {}", self.from.source.commit()));
    }

    pub fn view(&self) -> Result<(Value, Vec<Value>)> {
        let none = Taken {
            ids: BTreeMap::new(),
            sources: BTreeMap::new(),
        };
        let rows = self
            .skills
            .iter()
            .map(|(id, skill, _)| row(skill, id, &none, &self.from.repo))
            .collect::<Result<_>>()?;
        Ok((self.from.view(), rows))
    }

    /// The versions the library has afterwards, as one digest.
    pub fn version(&self, view: &Reviewed<'_>) -> Result<String> {
        let versions = self
            .ids()
            .into_iter()
            .map(|id| Ok((id.clone(), view.previous(EntryKind::Skill, &id)?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        digest_json(&versions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(repo: &str, place: &[&str], file: bool) -> Link {
        Link {
            repo: repo.into(),
            place: place.iter().map(|p| (*p).to_owned()).collect(),
            file,
        }
    }

    #[test]
    fn every_way_to_write_an_address_names_one_repository() {
        const KIT: &str = "https://github.com/art/paper-kit.git";
        for given in [
            "https://github.com/art/paper-kit",
            "  https://github.com/art/paper-kit/ ",
            "https://github.com/art/paper-kit.git",
            "github.com/art/paper-kit",
            "https://github.com/art/paper-kit?tab=readme-ov-file#install",
        ] {
            assert_eq!(parse(given).unwrap(), link(KIT, &[], false), "{given}");
        }
        assert_eq!(
            parse("https://github.com/art/paper-kit/tree/next/skills/fold").unwrap(),
            link(KIT, &["next", "skills", "fold"], false)
        );
        assert_eq!(
            parse("https://github.com/art/paper-kit/blob/main/%E6%8A%98/SKILL.md").unwrap(),
            link(KIT, &["main", "折", "SKILL.md"], true)
        );
        assert_eq!(
            parse("git@github.com:art/paper-kit.git").unwrap(),
            link("git@github.com:art/paper-kit.git", &[], false)
        );
        assert_eq!(
            parse("https://git.example.invalid/a/b/kit/-/tree/main/fold").unwrap(),
            link(
                "https://git.example.invalid/a/b/kit.git",
                &["main", "fold"],
                false
            )
        );
    }

    #[test]
    fn nothing_but_https_and_git_at_is_an_address() {
        for given in [
            "",
            "/tmp/kit.git",
            "~/kit",
            "./kit",
            "file:///tmp/kit.git",
            "ext::sh -c touch% /tmp/x",
            "http://github.com/art/paper-kit",
            "ssh://git@github.com/art/paper-kit",
            "git://github.com/art/paper-kit",
            "https://me:token@github.com/art/paper-kit",
            "https://token@github.com/art/paper-kit",
            "https://github.com/art",
            "https://github.com/art/paper-kit/issues",
            "https://github.com/art/paper-kit/tree",
            "https://github.com/art/paper-kit/tree/main/%2e%2e%2fx",
            "https://github.com/art/paper-kit/tree/main/a%2Fb",
            "https://github.com/art/paper-kit/tree/main/a%0Ab",
            "git@-oProxyCommand=touch:x/y",
            "git@github.com:-x/y",
            "git@github.com:a/../b",
            "git@github.com:a/b --upload-pack=touch",
            "--upload-pack=touch",
            "https://github.com/art/paper\u{202e}kit",
        ] {
            let e = parse(given).unwrap_err();
            assert_eq!(e.code, "invalid_params", "{given}");
            assert!(!e.message.contains("token"));
        }
    }

    /// A number, in whatever way it is written, and the names of this machine and of the ones
    /// next to it. A name inside a company is a name like any other.
    #[test]
    fn a_number_or_a_name_of_this_machine_is_no_address() {
        for host in [
            "127.0.0.1",
            "10.0.0.8",
            "192.168.1.2:8443",
            "140.82.112.3",
            "2130706433",
            "0x7f000001",
            "0177.0.0.1",
            "127.1",
            "0",
            "127.0.0.1.",
            "%31%32%37.0.0.1",
            "１２７.0.0.1",
            "[::1]",
            "[::ffff:127.0.0.1]:443",
            "[fe80::1]",
            "localhost",
            "LOCALHOST",
            "localhost.",
            "localhost:3000",
            "paper.localhost",
            "studio.local",
            "studio.LOCAL.",
        ] {
            let e = parse(&format!("https://{host}/art/paper-kit")).unwrap_err();
            assert_eq!(e.code, "invalid_params", "{host}: {e}");
            assert!(e.message.contains("IP"), "{host}: {e}");
        }
        for host in [
            "127.0.0.1",
            "2130706433",
            "0x7f000001",
            "0177.0.0.1",
            "127.1",
            "localhost",
            "Localhost",
            "paper.localhost",
            "studio.local",
        ] {
            let e = parse(&format!("git@{host}:art/paper-kit.git")).unwrap_err();
            assert_eq!(e.code, "invalid_params", "{host}: {e}");
            assert!(e.message.contains("IP"), "{host}: {e}");
        }
        for host in [
            "git.paper.example",
            "gitlab",
            "localhost.paper.example",
            "local.paper.example",
            "10.paper.example",
        ] {
            assert!(parse(&format!("https://{host}/art/paper-kit")).is_ok());
            assert!(parse(&format!("git@{host}:art/paper-kit.git")).is_ok());
        }
    }

    #[test]
    fn the_longest_name_the_source_has_is_the_branch() {
        let place: Vec<String> = ["next", "wave", "skills"].map(str::to_owned).to_vec();
        let branch = |name: &str| Named::Branch(name.into());
        let names = [
            branch("next"),
            branch("next/wave"),
            Named::Tag("next/wave".into()),
        ];
        assert_eq!(
            split(&place, &names),
            Some((branch("next/wave"), "skills".into()))
        );
        assert_eq!(
            split(&place[..1], &names),
            Some((branch("next"), ".".into()))
        );
        assert_eq!(split(&place[1..], &names), None);
    }
}
