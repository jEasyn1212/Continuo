//! What a fetched commit holds: which folders are skills and, for each, what a person wants to
//! know before it is stored. Names, sizes and links come from Git's own list, and only the
//! folders that pass on those are written out and read. Nothing of it runs and nothing is trusted
//! here; `prepare_import` checks every byte again. What cannot be stored is said in words a
//! person can act on, instead of the first check that fails.
use super::{fetch::MOST, *};
use crate::v2::contract::{display::bounded, display_safe};

/// The largest skill taken from a link. An import that knows the folder has no such limit; a
/// stranger's repository could otherwise fill the memory of this machine.
pub(crate) const ADD_LIMIT: u64 = TOTAL_WARNING;
/// Skills looked at in one repository; the others are only counted.
const SKILLS: usize = 200;
/// Characters of a description, a license or a dependency that are shown.
const SHOWN: usize = 600;
/// The longest path a link may name, and the most links in a row, as a system has them.
const PATH: u64 = 4096;
const HOPS: usize = 40;

/// One entry of `git ls-tree -l`.
#[derive(Clone)]
struct Entry {
    mode: String,
    oid: String,
    path: String,
    size: u64,
}

/// A file as the library would hold it, where a link is what it leads to: its name there, and
/// the entry of the source it is.
pub(crate) struct Stored {
    name: String,
    from: Entry,
}

/// Entries that are looked at as they are.
fn plain(entries: Vec<Entry>) -> Vec<Stored> {
    let named = |from: Entry| Stored {
        name: from.path.clone(),
        from,
    };
    entries.into_iter().map(named).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FileKind {
    Text,
    /// Meant to be run: its mode or its name says so.
    Program,
    /// Not text: nobody can read here what it is.
    Binary,
    /// Only in a skill that cannot be stored; any other is shown with what its links lead to.
    Link,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct FileRow {
    pub path: String,
    pub size: u64,
    pub kind: FileKind,
}

/// Something the author says the skill needs, in the author's words.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Need {
    /// `software`, `environment`, `tools` or `file` (a list of software in the skill).
    pub what: &'static str,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct Skill {
    /// The folder in the repository; `.` is all of it.
    pub path: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub files: Vec<FileRow>,
    pub size: u64,
    pub license: String,
    pub needs: Vec<Need>,
    /// Git's own settings, which are not stored with the skill.
    pub left_out: Vec<String>,
    /// Files that only name what Git LFS holds elsewhere.
    pub pointers: Vec<String>,
    /// Why this one cannot be stored.
    pub problem: Option<String>,
}

/// Every skill below `under` (`.`: the whole repository) and how many more there are. What lies
/// inside a skill belongs to it; only a repository that is one as a whole may still hold others.
pub(crate) fn skills(
    guard: &PathGuard,
    source: &Isolated,
    under: &str,
) -> Result<(Vec<Skill>, usize)> {
    if under != "." && !relative(under) {
        return Ok((Vec::new(), 0));
    }
    let entries = tree(source, under)?;
    let mut found: Vec<String> = entries
        .iter()
        .filter(|e| e.path == "SKILL.md" || e.path.ends_with("/SKILL.md"))
        .map(|e| match e.path.rsplit_once('/') {
            Some((dir, _)) => dir.to_owned(),
            None => ".".to_owned(),
        })
        .collect();
    // The address itself is a skill: that one is meant, not an example inside it.
    if under != "." && found.iter().any(|dir| dir == under) {
        found = vec![under.to_owned()];
    }
    let all: Names = found.iter().cloned().collect();
    found.retain(|dir| {
        !dir.split('/').any(|part| part == "node_modules")
            && !ancestors(dir).any(|parent| all.contains(parent))
    });
    found.sort();
    let more = found.len().saturating_sub(SKILLS);
    found.truncate(SKILLS);
    let shared = match found.is_empty() {
        true => None,
        false => license_file(source, &plain(list(source, &[source.commit()])?))?,
    };
    let mut room = (ADD_LIMIT, ScopedView::MAX_ENTRIES);
    let mut looked = Vec::new();
    for path in found {
        let own = own(&entries, &path);
        let mut skill = Skill {
            path,
            ..Skill::default()
        };
        let files = match layout(&own, &targets(source, &own)?, ADD_LIMIT, &mut skill) {
            Ok(files) => files,
            Err(why) => {
                skill.problem = Some(why);
                plain(own)
            }
        };
        if skill.problem.is_none() {
            let size = room.0.checked_sub(skill.size);
            match size.zip(room.1.checked_sub(skill.files.len())) {
                Some(left) => room = left,
                None => {
                    let why =
                        "这个仓库里的技能加起来太大，一次看不完。单独贴这个技能文件夹的地址再看";
                    skill.problem = Some(why.into());
                }
            }
        }
        looked.push((skill, files));
    }
    let fine = looked.iter().filter(|(skill, _)| skill.problem.is_none());
    let fine: Vec<&str> = fine.map(|(skill, _)| skill.path.as_str()).collect();
    source.write(&fine)?;
    let mut skills = Vec::new();
    for (mut skill, files) in looked {
        inspect(guard, source, &files, &mut skill, shared.as_ref())?;
        skills.push(skill);
    }
    Ok((skills, more))
}

/// Write out the folder of a stored skill for an update, once its names and sizes are known, and
/// name the files with something in them that nobody sees ([`no_news`] judges those). `None`:
/// the source has no skill there any more.
pub(crate) fn unpack(source: &Isolated, dir: &str) -> Result<Option<Vec<Stored>>> {
    let own = own(&tree(source, dir)?, dir);
    if !own.iter().any(|e| e.path == "SKILL.md") {
        return Ok(None);
    }
    let mut skill = Skill::default();
    skill.path = dir.to_owned();
    let files = layout(&own, &targets(source, &own)?, MOST, &mut skill).map_err(refused)?;
    source.write(&[dir])?;
    let base = source.path().join(dir);
    let mut veiled = Vec::new();
    for file in files {
        if hidden(&written(&base, &file)?, markdown(&file.name), "").is_some() {
            veiled.push(file);
        }
    }
    Ok(Some(veiled))
}

/// Refuse what nobody sees in `files` of the new version, except in lines that the stored
/// variant at `root` has as well.
pub(crate) fn no_news(
    view: &Reviewed<'_>,
    root: &str,
    source: &Isolated,
    dir: &str,
    files: &[Stored],
) -> Result<()> {
    let base = source.path().join(dir);
    for file in files {
        let path = format!("{root}/{}", file.name);
        let stored = match view.contains(&path) {
            true => String::from_utf8(view.read(&path)?.content).unwrap_or_default(),
            false => String::new(),
        };
        let text = written(&base, file)?;
        if let Some(found) = hidden(&text, markdown(&file.name), &stored) {
            return Err(refused(unseen(&file.name, found)));
        }
    }
    Ok(())
}

fn refused(why: String) -> Error {
    told(
        Code::Blocked,
        format!("来源的新版本不能存：{why}"),
        "已经存好的那一份照常能用。等作者改好再更新",
    )
}

/// The text of a file of the checkout; empty for one that is no text or too large to look
/// through.
fn written(base: &Path, file: &Stored) -> Result<String> {
    let mut bytes = Vec::new();
    if file.from.size <= ScopedView::DEFAULT_LIMIT {
        let (source, _, len) = open(base, &file.from.path)?;
        source.take(len).read_to_end(&mut bytes)?;
    }
    let text = String::from_utf8(bytes).unwrap_or_default();
    Ok(match text.contains('\0') {
        true => String::new(),
        false => text,
    })
}

/// The day the commit was made, as its author's clock said it.
pub(crate) fn committed(source: &Isolated) -> Result<String> {
    let out = source.local(&["show", "-s", "--format=%cs", "HEAD"])?;
    Ok(display_safe(String::from_utf8_lossy(&out).trim()))
}

/// `a/b` and `a` of `a/b/c`.
fn ancestors(dir: &str) -> impl Iterator<Item = &str> {
    dir.match_indices('/').map(|(at, _)| &dir[..at])
}

fn tree(source: &Isolated, under: &str) -> Result<Vec<Entry>> {
    list(source, &["-r", source.commit(), "--", under])
}

fn list(source: &Isolated, what: &[&str]) -> Result<Vec<Entry>> {
    let args = ["--literal-pathspecs", "ls-tree", "-l", "-z", "--full-tree"];
    let out = source.local(&[&args[..], what].concat()).map_err(|e| {
        match e.details.as_ref().is_some_and(|d| d["limit"].is_u64()) {
            true => told(
                Code::TooLarge,
                "这个仓库里的文件太多，列不完",
                "贴里面某一个技能文件夹的地址，只看那一个",
            ),
            false => e,
        }
    })?;
    out.split(|&b| b == 0)
        .filter(|record| !record.is_empty())
        .map(|record| {
            // A name that is not UTF-8 keeps a mark, which `inspect` refuses.
            let text = String::from_utf8_lossy(record);
            let (head, path) = text.split_once('\t').ok_or_else(dirty)?;
            let fields: Vec<&str> = head.split_ascii_whitespace().collect();
            let [mode, _, oid, size] = fields.as_slice() else {
                return Err(dirty());
            };
            Ok(Entry {
                mode: (*mode).to_owned(),
                oid: (*oid).to_owned(),
                path: path.to_owned(),
                size: size.parse().unwrap_or_default(),
            })
        })
        .collect()
}

/// The entries of the folder `dir`, named from there.
fn own(entries: &[Entry], dir: &str) -> Vec<Entry> {
    let prefix = match dir {
        "." => String::new(),
        dir => format!("{dir}/"),
    };
    let inside = entries.iter().filter_map(|e| {
        Some(Entry {
            path: e.path.strip_prefix(&prefix)?.to_owned(),
            ..e.clone()
        })
    });
    inside.collect()
}

/// Where the links among `own` lead. `None`: out of the skill, or nowhere a link can.
fn targets(source: &Isolated, own: &[Entry]) -> Result<Map<Option<String>>> {
    let links: Vec<&Entry> = own.iter().filter(|e| e.mode == "120000").collect();
    // More than a skill may have files: refused for that, without a look at one of them.
    if links.is_empty() || links.len() > ScopedView::MAX_ENTRIES {
        return Ok(Map::new());
    }
    let oids: Vec<&str> = links.iter().map(|e| e.oid.as_str()).collect();
    let said = read_blobs(&Git::default(), &source.path(), &oids, PATH)?;
    let leads = links.into_iter().map(|e| {
        let to = said.get(&e.oid).and_then(|to| std::str::from_utf8(to).ok());
        let to = to.and_then(|to| link_target(&e.path, Path::new(to)).ok());
        (e.path.clone(), to)
    });
    Ok(leads.collect())
}

/// The text of a file as Git keeps it. `None`: more than anybody writes.
fn text(source: &Isolated, file: &Entry) -> Result<Option<String>> {
    let limit = ScopedView::DEFAULT_LIMIT;
    let found = read_blobs(&Git::default(), &source.path(), &[&file.oid], limit)?;
    Ok(found.get(&file.oid).map(|bytes| header(bytes).to_owned()))
}

fn inspect(
    guard: &PathGuard,
    source: &Isolated,
    files: &[Stored],
    skill: &mut Skill,
    shared: Option<&License>,
) -> Result<()> {
    let root = source.path();
    let base = root.join(&skill.path);
    let roots = [
        guard.home().to_str().unwrap_or_default().to_owned(),
        root.to_str().unwrap_or_default().to_owned(),
    ];
    let head = files.iter().find(|f| f.name == "SKILL.md" && file(&f.from));
    let head = match head {
        Some(file) => text(source, &file.from)?,
        None => None,
    };
    if let Some(text) = &head {
        match head::read(text) {
            Ok((name, description)) => {
                skill.name = Some(display_safe(name.trim()));
                skill.description = Some(bounded(&flat(&description), SHOWN));
            }
            Err(why) => {
                skill.problem.get_or_insert_with(|| why.words());
            }
        }
        skill.needs = needs(text);
    }
    if skill.problem.is_none() {
        guard.verify(&base)?;
        skill.problem = contents(&base, &roots, files, skill).err();
    }
    let lists: Vec<Need> = skill
        .files
        .iter()
        .filter(|f| LISTS.contains(&f.path.rsplit('/').next().unwrap_or_default()))
        .map(|f| Need {
            what: "file",
            text: f.path.clone(),
        })
        .collect();
    skill.needs.extend(lists);
    let own = license_file(source, files)?;
    skill.license = license(head.as_deref(), own.as_ref(), shared);
    Ok(())
}

fn file(e: &Entry) -> bool {
    matches!(e.mode.as_str(), "100644" | "100755")
}

/// Where a program's own requirements are written down.
const LISTS: [&str; 8] = [
    "requirements.txt",
    "pyproject.toml",
    "Pipfile",
    "environment.yml",
    "package.json",
    "Gemfile",
    "go.mod",
    "Cargo.toml",
];

/// Git's own settings of a folder. They say nothing to an agent, and in the library they would
/// change how Git treats it: left out, and said so.
pub(super) fn left_out(path: &str, mode: &str) -> bool {
    matches!(
        path.rsplit('/').next(),
        Some(".gitignore" | ".gitattributes")
    ) && matches!(mode, "100644" | "100755")
}

/// The names, sizes and links of a skill, before any of its content is read: its files as they
/// would be stored, or why it cannot be.
fn layout(
    own: &[Entry],
    targets: &Map<Option<String>>,
    limit: u64,
    skill: &mut Skill,
) -> std::result::Result<Vec<Stored>, String> {
    let mut kept = Map::new();
    let mut seen: BTreeMap<String, &str> = BTreeMap::new();
    let mut dirs: BTreeMap<String, &str> = BTreeMap::new();
    let mut problem = None;
    let plain =
        |path: &str| relative(path) && display_safe(path) == path && format_v1::nfc(path) == path;
    if skill.path != "." && !plain(&skill.path) {
        let shown = display_safe(&skill.path);
        problem = Some(format!("文件夹「{shown}」的名字里有不能用的或看不见的字符"));
    }
    for e in own {
        let shown = display_safe(&e.path);
        let mut refuse = |why: String| problem = problem.take().or(Some(why));
        if left_out(&e.path, &e.mode) {
            skill.left_out.push(shown);
            continue;
        }
        if e.mode == "160000" {
            refuse(format!(
                "「{shown}」是套在里面的另一个 git 仓库，拉不到它的内容"
            ));
            continue;
        }
        kept.insert(e.path.clone(), e);
        skill.size = skill.size.saturating_add(e.size);
        skill.files.push(FileRow {
            path: shown.clone(),
            size: e.size,
            kind: match e.mode.as_str() {
                "120000" => FileKind::Link,
                "100755" => FileKind::Program,
                _ if program(&e.path) => FileKind::Program,
                _ => FileKind::Text,
            },
        });
        if !relative(&e.path) {
            let git = e.path.split('/').any(|part| {
                let part = part.to_ascii_lowercase();
                part.starts_with(".git") || part == ".lfsconfig"
            });
            refuse(match git {
                true => format!("「{shown}」是 git 自己的文件，不能放进知识库"),
                false => format!("文件名「{shown}」里有不能用的字符"),
            });
        } else if shown != e.path || e.path.contains('\u{fffd}') {
            refuse(format!("文件名「{shown}」里有看不见的或认不出的字符"));
        } else if format_v1::nfc(&e.path) != e.path {
            refuse(format!("文件名「{shown}」的写法换一台电脑会变，不能存"));
        } else if part_name(&e.path) {
            refuse(format!("文件名「{shown}」和分块存放用的名字一样，不能存"));
        }
        let lower = e.path.to_lowercase();
        for (at, _) in e.path.match_indices('/') {
            dirs.entry(e.path[..at].to_lowercase()).or_insert(&e.path);
        }
        if let Some(other) = seen.insert(lower, &e.path) {
            refuse(format!(
                "「{}」和「{shown}」只差大小写，在 Mac 上是同一个文件",
                display_safe(other)
            ));
        }
    }
    if let Some((_, path)) = seen.iter().find(|(lower, _)| dirs.contains_key(*lower)) {
        let why = format!("「{}」又是文件又是文件夹", display_safe(path));
        problem = problem.or(Some(why));
    }
    if let Some(why) = problem {
        return Err(why);
    }
    if skill.files.len() > ScopedView::MAX_ENTRIES {
        return Err(format!(
            "里面有 {} 个文件，太多了（最多 {} 个）",
            skill.files.len(),
            ScopedView::MAX_ENTRIES
        ));
    }
    // The skill itself: what an agent is told has to be all there to be looked at.
    if let Some(head) = kept.get("SKILL.md") {
        if !file(head) {
            return Err("「SKILL.md」是一个链接，它是技能本身，要是一个真的文件".into());
        }
        if head.size > ScopedView::DEFAULT_LIMIT {
            return Err(format!(
                "「SKILL.md」太大了，看不全里面有没有藏东西（最多 {} MB）",
                ScopedView::DEFAULT_LIMIT / 1_000_000
            ));
        }
    }
    links(&kept, targets)?;
    // Stored are files alone, each as often as a link leads to it.
    let names = expand_links(&kept, |e| targets.get(&e.path)?.as_deref());
    let names = names.map_err(|e| match Code::TooLarge.is(&e) {
        true => format!(
            "里面的链接展开以后，文件太多了（最多 {} 个）",
            ScopedView::MAX_ENTRIES
        ),
        false => "里面的链接展开以后绕成了圈，或者有文件重名".to_owned(),
    })?;
    let stored = names.into_iter().map(|(name, from)| Stored {
        name,
        from: kept[&from].clone(),
    });
    let stored: Vec<Stored> = stored.collect();
    skill.size = stored
        .iter()
        .fold(0, |sum, f| u64::saturating_add(sum, f.from.size));
    let rows = stored.iter().map(|f| FileRow {
        path: f.name.clone(),
        size: f.from.size,
        // Either name may be the one that says what it is for.
        kind: match f.from.mode == "100755" || program(&f.name) || program(&f.from.path) {
            true => FileKind::Program,
            false => FileKind::Text,
        },
    });
    skill.files = rows.collect();
    if skill.size > limit {
        return Err(format!(
            "里面的文件一共 {} MB，太大了（最多 {} MB）",
            skill.size / 1_000_000,
            limit / 1_000_000
        ));
    }
    Ok(stored)
}

/// Every link stays inside the skill and leads to something there.
fn links(own: &Map<&Entry>, targets: &Map<Option<String>>) -> std::result::Result<(), String> {
    for (from, to) in targets {
        let mut at = to
            .as_ref()
            .ok_or_else(|| format!("「{from}」是一个链接，指到了技能文件夹外面"))?;
        let mut hops = 0;
        while let Some(Some(next)) = targets.get(at) {
            at = next;
            hops += 1;
            if hops > HOPS {
                return Err(format!("「{from}」是一个链接，绕了一圈又指回自己"));
            }
        }
        let inside = format!("{at}/");
        let mut below = own.range(inside.clone()..).take(1);
        if !own.contains_key(at) && !below.any(|(path, _)| path.starts_with(&inside)) {
            return Err(format!("「{from}」是一个链接，它指的东西不在这个技能里"));
        }
    }
    Ok(())
}

/// What the files hold. Refused with the name of the file, never with what was found.
fn contents(
    base: &Path,
    roots: &[String],
    files: &[Stored],
    skill: &mut Skill,
) -> std::result::Result<(), String> {
    let roots: Vec<&str> = roots.iter().map(String::as_str).collect();
    for (file, stored) in skill.files.iter_mut().zip(files) {
        let path = file.path.clone();
        let unread = |_| format!("「{path}」读不出来");
        let (source, _, len) = open(base, &stored.from.path).map_err(unread)?;
        let mut stream = Stream::new("");
        // Larger text is still screened, only not looked through for hidden characters.
        let mut whole = (len <= ScopedView::DEFAULT_LIMIT).then(Vec::new);
        consume(source, len, |data| {
            stream.feed(data, &roots)?;
            if let Some(whole) = &mut whole {
                whole.extend_from_slice(data);
            }
            Ok(())
        })
        .map_err(|e| match Code::ScanRejected.is(&e) {
            true => format!("「{path}」里有像密钥的内容，或者写着某台电脑上的位置，不能放进知识库"),
            false => format!("「{path}」读不出来"),
        })?;
        if stream.binary_digest().is_some() {
            file.kind = FileKind::Binary;
            continue;
        }
        let whole = whole.unwrap_or_default();
        let text = std::str::from_utf8(&whole).unwrap_or_default();
        if text.starts_with("version https://git-lfs.github.com/spec/") {
            skill.pointers.push(path);
            continue;
        }
        if let Some(found) = hidden(text, markdown(&path), "") {
            return Err(unseen(&path, found));
        }
    }
    Ok(())
}

fn unseen(path: &str, (line, c): (usize, char)) -> String {
    format!(
        "「{path}」第 {line} 行藏着看不见的字符 U+{:04X}：屏幕上看不到，agent 却读得到",
        c as u32
    )
}

/// The first character nobody sees that an agent still reads: controls, marks that turn the
/// direction of the text, invisible signs and tags. In a program only what makes it look like
/// another one counts. Joiners and a single variation selector belong to emoji and scripts.
/// A line that `stored` has as well is no news, as often as it is there.
fn hidden(text: &str, prompt: bool, stored: &str) -> Option<(usize, char)> {
    let mut known: BTreeMap<&str, usize> = BTreeMap::new();
    for line in stored.split('\n') {
        *known.entry(line).or_default() += 1;
    }
    text.split('\n').enumerate().find_map(|(at, line)| {
        let c = hidden_in(line, prompt, at == 0)?;
        match known.get_mut(line) {
            Some(left) if *left > 0 => {
                *left -= 1;
                None
            }
            _ => Some((at + 1, c)),
        }
    })
}

fn hidden_in(line: &str, prompt: bool, first: bool) -> Option<char> {
    let mut before = '\0';
    line.char_indices().find_map(|(at, c)| {
        let selector = |c: char| matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}');
        let turns = matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{e0000}'..='\u{e007f}');
        let unseen = c.is_control() && !matches!(c, '\r' | '\t' | '\u{c}')
            || matches!(
                c,
                '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}' | '\u{2029}'
            )
            || matches!(c, '\u{2060}'..='\u{2065}' | '\u{206a}'..='\u{206f}' | '\u{fff9}'..='\u{fffb}')
            || (c == '\u{feff}' && !(first && at == 0))
            || (selector(c) && (selector(before) || !matches!(c, '\u{fe00}'..='\u{fe0f}')));
        before = c;
        (turns || (prompt && unseen)).then_some(c)
    })
}

fn markdown(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".md", ".markdown", ".mdx", ".txt"]
        .iter()
        .any(|end| lower.ends_with(end))
}

fn program(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    name.rsplit_once('.').is_some_and(|(stem, end)| {
        !stem.is_empty()
            && matches!(
                end,
                "sh" | "bash"
                    | "zsh"
                    | "fish"
                    | "command"
                    | "py"
                    | "js"
                    | "mjs"
                    | "cjs"
                    | "ts"
                    | "tsx"
                    | "jsx"
                    | "rb"
                    | "pl"
                    | "php"
                    | "lua"
                    | "go"
                    | "rs"
                    | "swift"
                    | "java"
                    | "ps1"
                    | "psm1"
                    | "bat"
                    | "cmd"
                    | "applescript"
                    | "scpt"
                    | "jar"
                    | "exe"
                    | "dll"
                    | "so"
                    | "dylib"
                    | "wasm"
            )
    })
}

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What the head of a `SKILL.md` asks for, next to its name and description.
fn needs(text: &str) -> Vec<Need> {
    let fields = fields(text);
    [
        ("software", "dependencies"),
        ("software", "requires"),
        ("environment", "compatibility"),
        ("tools", "allowed-tools"),
    ]
    .into_iter()
    .filter_map(|(what, key)| {
        let text = bounded(&flat(&said(fields.get(key)?)), SHOWN);
        (!text.is_empty()).then_some(Need { what, text })
    })
    .collect()
}

fn fields(text: &str) -> serde_yaml::Mapping {
    let head: Vec<&str> = text
        .lines()
        .skip(1)
        .take_while(|line| *line != "---")
        .collect();
    serde_yaml::from_str(&head.join("\n")).unwrap_or_default()
}

fn said(value: &serde_yaml::Value) -> String {
    use serde_yaml::Value;
    match value {
        Value::String(text) => text.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Sequence(all) => all.iter().map(said).collect::<Vec<_>>().join("、"),
        Value::Mapping(all) => all
            .iter()
            .map(|(k, v)| format!("{} {}", said(k), said(v)))
            .collect::<Vec<_>>()
            .join("、"),
        _ => String::new(),
    }
}

struct License {
    path: String,
    known: Option<&'static str>,
}

/// The license file among `files`.
fn license_file(source: &Isolated, files: &[Stored]) -> Result<Option<License>> {
    let named = |path: &str| {
        let name = path.to_ascii_uppercase();
        ["LICENSE", "LICENCE", "COPYING", "UNLICENSE"]
            .iter()
            .any(|word| name.starts_with(word))
    };
    let mut named = files
        .iter()
        .filter(|f| file(&f.from) && !f.name.contains('/') && named(&f.name));
    let Some(file) = named.next() else {
        return Ok(None);
    };
    Ok(text(source, &file.from)?.map(|text| License {
        path: display_safe(&file.name),
        known: known(&flat(&text)),
    }))
}

/// The license a text is, by the words that name it.
fn known(text: &str) -> Option<&'static str> {
    let text = text.to_lowercase();
    let has = |words: &str| text.contains(words);
    let gnu = |two, three| if has("version 3,") { three } else { two };
    Some(if has("gnu affero general public license") {
        "AGPL-3.0"
    } else if has("gnu lesser general public license") {
        gnu("LGPL-2.1", "LGPL-3.0")
    } else if has("gnu general public license") {
        gnu("GPL-2.0", "GPL-3.0")
    } else if has("apache license") && has("version 2.0") {
        "Apache-2.0"
    } else if has("mozilla public license") && has("2.0") {
        "MPL-2.0"
    } else if has("permission is hereby granted, free of charge") || text.starts_with("mit license")
    {
        "MIT"
    } else if has("permission to use, copy, modify, and/or distribute") {
        "ISC"
    } else if has("redistribution and use in source and binary forms") {
        match has("neither the name") {
            true => "BSD-3-Clause",
            false => "BSD-2-Clause",
        }
    } else if has("this is free and unencumbered software") {
        "Unlicense"
    } else if has("cc0 1.0 universal") {
        "CC0-1.0"
    } else {
        return None;
    })
}

/// What the lock records: a license this program knows, else what the author wrote, else the
/// file to read, else `UNKNOWN`. The skill's own file speaks before the repository's.
fn license(head: Option<&str>, own: Option<&License>, shared: Option<&License>) -> String {
    let written = head
        .and_then(|text| fields(text).get("license").map(said))
        .map(|text| bounded(&flat(&text), 120))
        .filter(|text| !text.is_empty());
    let name = |file: Option<&License>| file.and_then(|l| l.known).map(str::to_owned);
    let see = |file: Option<&License>| file.map(|l| format!("SEE LICENSE IN {}", l.path));
    name(own)
        .or_else(|| {
            written
                .clone()
                .filter(|_| own.is_some() || shared.is_none())
        })
        .or_else(|| see(own))
        .or(written)
        .or_else(|| name(shared))
        .or_else(|| see(shared))
        .unwrap_or_else(|| "UNKNOWN".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_characters_are_found_and_emoji_are_not() {
        assert_eq!(hidden("折纸 ⚙️ 👩‍🚀\n\t好\r\n", true, ""), None);
        assert_eq!(hidden("a\nb\u{200b}", true, ""), Some((2, '\u{200b}')));
        for c in ['\u{1b}', '\u{202e}', '\u{2066}', '\u{e0041}', '\u{e0101}'] {
            assert_eq!(hidden(&format!("fold {c}"), true, ""), Some((1, c)));
        }
        // Bytes hidden in a run of variation selectors.
        assert!(hidden("a\u{fe01}\u{fe02}", true, "").is_some());
        // A program may hold an escape sequence, never a mark that turns its text around.
        assert_eq!(hidden("printf '\u{1b}[1m'", false, ""), None);
        assert!(hidden("x = 1 \u{202e}", false, "").is_some());
    }

    #[test]
    fn licenses_come_from_the_nearest_words() {
        let file = |known| License {
            path: "LICENSE.txt".into(),
            known,
        };
        let head = "---\nname: fold\ndescription: d\nlicense: Complete terms in LICENSE.txt\n---\n";
        let (mit, apache, odd) = (file(Some("MIT")), file(Some("Apache-2.0")), file(None));
        assert_eq!(license(Some(head), Some(&apache), Some(&mit)), "Apache-2.0");
        assert_eq!(
            license(Some(head), Some(&odd), Some(&mit)),
            "Complete terms in LICENSE.txt"
        );
        assert_eq!(
            license(None, Some(&odd), Some(&mit)),
            "SEE LICENSE IN LICENSE.txt"
        );
        assert_eq!(license(None, None, Some(&mit)), "MIT");
        assert_eq!(license(None, None, None), "UNKNOWN");
        assert_eq!(known("All rights reserved."), None);
        assert_eq!(
            known(&flat("Apache License\n  Version 2.0, January 2004").to_uppercase()),
            Some("Apache-2.0")
        );
    }
}
