//! Why nothing can go to a place of the agent's as it is, whoever agrees: either nothing may be
//! written there at all, or what is there could not be put back exactly. Only that place stops
//! (docs/m1-interfaces.md §12.40), and it says which file it is and what the person can do.
use crate::{
    v2::{
        adapter::{host::MaterializeView, transforms},
        contract::{Code, FileOp, NodeKind, NodeState, ScopedView},
    },
    Error, Result,
};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq)]
pub enum Stuck {
    /// Which of several marks is the region: nobody can say.
    Marks,
    /// The file the region is in is a link, and nothing is written through one.
    Link {
        to: PathBuf,
    },
    /// A directory where a file goes.
    Folder(PathBuf),
    /// A file where a directory goes.
    File(PathBuf),
    /// A link where a directory goes: a copy is not written through one.
    LinkedFolder(PathBuf),
    /// Neither a file, a directory nor a link.
    Special(PathBuf),
    NotText,
    /// The structured file cannot be taken apart, or has one name twice.
    Broken,
    Unread(PathBuf, String),
    /// More than is read in one piece: a file by its size, a directory by what is in it.
    Large(PathBuf),
    /// A file with another name, a hard link: that one would not come back with it.
    Named(PathBuf),
    /// Permissions the writer does not write, so they could not come back.
    Mode(PathBuf),
    /// The same name written another way, on a file system that takes both for one.
    Spelled(PathBuf),
}

impl Stuck {
    /// The node that is in the way at or below `place`.
    pub fn at<'a>(&'a self, place: &'a Path) -> &'a Path {
        match self {
            Self::Marks | Self::Link { .. } | Self::NotText | Self::Broken => place,
            Self::Folder(at)
            | Self::File(at)
            | Self::LinkedFolder(at)
            | Self::Special(at)
            | Self::Unread(at, _)
            | Self::Large(at)
            | Self::Named(at)
            | Self::Mode(at)
            | Self::Spelled(at) => at,
        }
    }

    /// For the person: what is wrong there and what to do about it. `agent` is its name.
    pub fn words(&self, agent: &str, place: &Path) -> String {
        let at = self.at(place).display();
        let (why, then) = match self {
            Self::Marks => (
                "里 Continuo 的标记不成对或者重复，分不清哪一段是它写的".to_owned(),
                "先在文件里删掉多余的标记",
            ),
            Self::Link { to } => {
                let there = place.parent().unwrap_or(place).join(to);
                let gone = match fs::metadata(&there) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => "，那里没有这个文件",
                    _ => "",
                };
                return format!(
                    "{agent} 的 {at} 是一个链接，指到 {}{gone}。Continuo 不顺着链接写，没有动它。有三条路：把链接换成普通文件（要留着那边的文字，就复制过来），再同步一次；或者重新交给 Continuo，链接会换成 Continuo 的文件，指到的那个文件不动，还原到交接前就换回链接；要一直用这个链接，就选「不要」这一条",
                    to.display()
                );
            }
            Self::Folder(_) => (
                "是一个目录，这里要放的是文件".to_owned(),
                "先把它移走或者改名",
            ),
            Self::File(_) => (
                "是一个文件，技能要在这里放一个目录".to_owned(),
                "先把这个文件移走",
            ),
            Self::LinkedFolder(_) => (
                "是一个链接，技能要在这里放一个目录，Continuo 不顺着链接写".to_owned(),
                "先把链接移走，或者换成普通目录",
            ),
            Self::Special(_) => (
                "不是普通的文件或目录（可能是命名管道）".to_owned(),
                "先把它移走",
            ),
            Self::NotText => (
                "不是 UTF-8 文本，没法只改其中一段".to_owned(),
                "先把它另存成 UTF-8",
            ),
            Self::Broken => (
                "格式坏了、同一个名字写了两遍，或者放连接的地方不是一组连接，没法只改其中一条"
                    .to_owned(),
                "先改好它",
            ),
            Self::Unread(_, said) => (
                format!("读不了（{said}），没法判断，也没法先备份"),
                "先让它能正常读取，或者把它移走",
            ),
            Self::Large(at) => (
                match at.is_dir() {
                    true => "里的文件太多，没法先备份".to_owned(),
                    false => format!(
                        "太大，超过 {} MB，没法先备份",
                        ScopedView::DEFAULT_LIMIT / 1024 / 1024
                    ),
                },
                "先把它移走",
            ),
            Self::Named(_) => (
                "还有别的名字（硬链接），换掉以后没法照原样放回来".to_owned(),
                "先把它换成一份单独的文件，或者移走",
            ),
            Self::Mode(_) => (
                "带特殊权限位（setuid、setgid 或 sticky），或者不让属主读写，换掉以后没法原样放回来"
                    .to_owned(),
                "先改权限",
            ),
            Self::Spelled(_) => (
                "和知识库里的名字只差大小写，换掉以后没法用原来的写法放回来".to_owned(),
                "先改名，或者把它移走",
            ),
        };
        format!("{agent} 的 {at} {why}，没有动它。{then}，再同步一次")
    }

    pub fn refusal(&self, agent: &str, place: &Path) -> Error {
        let mut details = serde_json::json!({ "path": self.at(place) });
        if let Self::Mode(_) = self {
            details["reason"] = "special_permissions".into();
        }
        Code::Blocked.err(self.words(agent, place)).details(details)
    }
}

/// `path` cannot be looked at because of `error`.
pub fn unread(path: &Path, error: &Error) -> Stuck {
    let special = fs::symlink_metadata(path).is_ok_and(|meta| {
        let kind = meta.file_type();
        !kind.is_file() && !kind.is_dir() && !kind.is_symlink()
    });
    match special {
        true => Stuck::Special(path.to_path_buf()),
        false if Code::TooLarge.is(error) => Stuck::Large(path.to_path_buf()),
        false => Stuck::Unread(path.to_path_buf(), error.message.clone()),
    }
}

/// The digest of what is at the place of `op`, or why it cannot be one the person decides on.
pub fn look(op: &FileOp, view: &MaterializeView<'_>) -> std::result::Result<Option<String>, Stuck> {
    let path = op.path();
    let region = matches!(op, FileOp::MarkedBlock { .. } | FileOp::StructKey { .. });
    if region {
        let stat = view.stat(path).map_err(|e| unread(path, &e))?;
        match stat {
            None => return Ok(None),
            Some(stat) => match stat.kind {
                NodeKind::File if stat.mode & 0o7000 != 0 => {
                    return Err(Stuck::Mode(path.to_path_buf()))
                }
                NodeKind::File => {}
                NodeKind::Dir => return Err(Stuck::Folder(path.to_path_buf())),
                NodeKind::Symlink => {
                    let to = stat.link.unwrap_or_default();
                    return Err(Stuck::Link { to });
                }
            },
        }
    }
    let node = view.current(op).map_err(|e| unread(path, &e))?;
    if let (true, Some(NodeState::File { content, .. })) = (region, &node) {
        if std::str::from_utf8(content).is_err() {
            return Err(Stuck::NotText);
        }
    }
    let sha256 = transforms::fragment_sha256(op, node.as_ref()).map_err(|e| match op {
        FileOp::MarkedBlock { .. } => Stuck::Marks,
        FileOp::StructKey { .. } => Stuck::Broken,
        _ => unread(path, &e),
    })?;
    // It can be read, and still not be changed in this one member: the same name twice in JSON.
    if matches!(op, FileOp::StructKey { .. }) {
        match transforms::materialize(op, node.as_ref()) {
            Err(e) if !transforms::in_their_hands(&e) => return Err(Stuck::Broken),
            _ => {}
        }
    }
    Ok(sha256)
}

/// Why the node at `path`, with everything in it, could not be replaced and put back exactly.
/// `files` go there with the folders they are in, relative to it; `None` when a link takes the whole place.
pub fn returns(
    path: &Path,
    files: Option<&BTreeSet<PathBuf>>,
    view: &MaterializeView<'_>,
) -> Option<Stuck> {
    let node = match view.node(path) {
        Ok(node) => node?,
        Err(e) => return Some(unread(path, &e)),
    };
    match spelled_otherwise(path) {
        Ok(None) => {}
        Ok(Some(name)) => return Some(Stuck::Spelled(name)),
        Err(e) => return Some(unread(path.parent().unwrap_or(path), &e)),
    }
    if let (Some(_), NodeState::File { .. }) = (files, &node) {
        return Some(Stuck::File(path.to_path_buf()));
    }
    whole(path, &node, view).err().or_else(|| {
        let files = files?;
        let mut last = files.iter().filter(|file| !holds(files, file));
        node.is_dir()
            .then(|| last.find_map(|file| beneath(path, file, view)))
            .flatten()
    })
}

/// `at` is a folder that others of `files` are in.
pub fn holds(files: &BTreeSet<PathBuf>, at: &Path) -> bool {
    files.iter().any(|f| f != at && f.starts_with(at))
}

/// Everything at `path` and below can be read, and its permissions written again.
fn whole(
    path: &Path,
    node: &NodeState,
    view: &MaterializeView<'_>,
) -> std::result::Result<(), Stuck> {
    let odd = match node {
        NodeState::File { mode, .. } => mode & 0o7000 != 0,
        NodeState::DirMode { mode } => mode & 0o700 != 0o700 || mode & 0o7000 != 0,
        _ => false,
    };
    if odd {
        return Err(Stuck::Mode(path.to_path_buf()));
    }
    #[cfg(unix)]
    if matches!(node, NodeState::File { .. }) {
        let meta = fs::symlink_metadata(path).map_err(|e| unread(path, &e.into()))?;
        if std::os::unix::fs::MetadataExt::nlink(&meta) > 1 {
            return Err(Stuck::Named(path.to_path_buf()));
        }
    }
    if !node.is_dir() {
        return Ok(());
    }
    for name in view.list(path).map_err(|e| unread(path, &e))? {
        let path = path.join(name);
        let node = view.node(&path).map_err(|e| unread(&path, &e))?;
        whole(&path, &node.unwrap_or(NodeState::Dir), view)?;
    }
    Ok(())
}

/// What stops the library's `file` from going below the directory `dir`.
fn beneath(dir: &Path, file: &Path, view: &MaterializeView<'_>) -> Option<Stuck> {
    let last = file.components().count();
    let mut at = dir.to_path_buf();
    for (n, part) in file.components().enumerate() {
        at.push(part);
        let node = view.node(&at).ok().flatten()?;
        if let Some(name) = spelled_otherwise(&at).ok().flatten() {
            return Some(Stuck::Spelled(name));
        }
        match node {
            NodeState::File { .. } if n + 1 < last => return Some(Stuck::File(at)),
            node if node.is_dir() && n + 1 == last => return Some(Stuck::Folder(at)),
            node if node.is_dir() => {}
            NodeState::Symlink { .. } if n + 1 < last => return Some(Stuck::LinkedFolder(at)),
            _ => return None,
        }
    }
    None
}

/// The name on disk of what is at `place`, when only its case differs.
pub fn spelled_otherwise(place: &Path) -> Result<Option<PathBuf>> {
    let (Some(dir), Some(name)) = (place.parent(), place.file_name()) else {
        return Ok(None);
    };
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        entries => entries?,
    };
    let mut other = None;
    for entry in entries {
        let entry = entry?.file_name();
        if entry == name {
            return Ok(None);
        }
        if entry.eq_ignore_ascii_case(name) {
            other = Some(dir.join(entry));
        }
    }
    Ok(other)
}
