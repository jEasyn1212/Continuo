//! Unix primitives for the transactional writer. Keep the parent open across
//! staging, verification and rename so a replaced parent cannot redirect a write.
//! Guard, write and link handling extracted from K/native.rs @ fb30d4a.
//! Read-back check extracted from K/mcp/install.rs @ fb30d4a.
use super::{
    changed,
    places::{DirId, Places},
    progress::BEGAN,
    same, Code, NodeState, Result, Step, Writer,
};
use crate::v2::contract::paths::InTheWay;
use std::{
    collections::BTreeSet,
    ffi::{CStr, CString, OsStr, OsString},
    fs::{self, File},
    io::{self, Read, Write},
    mem::MaybeUninit,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::PermissionsExt},
    },
    path::{Component, Path, PathBuf},
};

fn unsafe_path() -> crate::Error {
    Code::OutOfScope.err("这里不是普通的文件或目录，或者要经过一个链接才能到")
}

fn name(s: &OsStr) -> Result<CString> {
    CString::new(s.as_bytes()).map_err(|_| unsafe_path())
}

fn check(rc: libc::c_int) -> io::Result<libc::c_int> {
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(rc)
    }
}

// All *at operations below use a live directory fd and a single component
// (never a slash or ".."). No lookup traverses a caller-supplied symlink.
fn open_at(dir: &File, leaf: &CStr, flags: i32) -> io::Result<File> {
    let flags = flags | libc::O_CLOEXEC | libc::O_NOFOLLOW;
    // Nobody may open a new temporary file before it is finished, see `unfinished`.
    let mode = match flags & libc::O_EXCL {
        0 => 0o600,
        _ => 0,
    };
    // SAFETY: fd and string outlive the call. The variadic mode is promoted to int.
    let fd = check(unsafe { libc::openat(dir.as_raw_fd(), leaf.as_ptr(), flags, mode) })?;
    // SAFETY: openat returned a new, owned descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

pub(super) fn validate(path: &Path) -> Result<()> {
    if !path.is_absolute()
        || path.file_name().is_none()
        || path.components().any(|c| c == Component::ParentDir)
        || path.to_str().is_none()
        || path.as_os_str().as_bytes().contains(&0)
    {
        return Err(unsafe_path());
    }
    Ok(())
}

fn mkdir(dir: &File, leaf: &CStr) -> io::Result<()> {
    // SAFETY: dir and leaf are live and the mode is valid.
    check(unsafe { libc::mkdirat(dir.as_raw_fd(), leaf.as_ptr(), 0o700) })?;
    Ok(())
}

fn directory(path: &Path, create: bool) -> Result<Option<File>> {
    let mut dir = File::open("/")?;
    // macOS gives temporary HOMEs a /var or /tmp prefix. Use the fixed
    // physical system directories, never the destination of a symlink.
    #[cfg(target_os = "macos")]
    if path.starts_with("/var") || path.starts_with("/tmp") {
        dir = open_at(&dir, c"private", libc::O_DIRECTORY)?;
    }
    for part in path.components() {
        let Component::Normal(s) = part else {
            if part == Component::RootDir {
                continue;
            }
            return Err(unsafe_path());
        };
        let component = name(s)?;
        dir = match open_at(&dir, &component, libc::O_DIRECTORY) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                mkdir(&dir, &component)?;
                dir.sync_all()?;
                open_at(&dir, &component, libc::O_DIRECTORY)?
            }
            Err(e) if matches!(e.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) => {
                return Err(unsafe_path());
            }
            Err(e) => return Err(e.into()),
        };
    }
    Ok(Some(dir))
}

fn id(dir: &File) -> io::Result<DirId> {
    use std::os::unix::fs::MetadataExt;
    let meta = dir.metadata()?;
    Ok(DirId {
        dev: meta.dev(),
        ino: meta.ino(),
    })
}

/// The directory at `path`; `None` when nothing is there.
pub(super) fn dir_id(path: &Path) -> Result<Option<DirId>> {
    match directory(path, false)? {
        Some(dir) => Ok(Some(id(&dir)?)),
        None => Ok(None),
    }
}

pub(super) fn names(path: &Path) -> Result<Vec<OsString>> {
    validate(path)?;
    let Some(_dir) = directory(path, false)? else {
        return Ok(vec![]);
    };
    fs::read_dir(path)?
        .map(|entry| Ok(entry?.file_name()))
        .collect()
}

pub(super) fn private_dir(path: &Path) -> Result<()> {
    validate(path)?;
    let dir = directory(path, true)?.ok_or_else(unsafe_path)?;
    if dir.metadata()?.permissions().mode() & 0o7777 != 0o700 {
        dir.set_permissions(fs::Permissions::from_mode(0o700))?;
        dir.sync_all()?;
    }
    Ok(())
}

/// Add `text` to a file of the writer's own, or `start` it.
pub(super) fn append(path: &Path, start: bool, text: &str) -> Result<()> {
    validate(path)?;
    let dir = directory(path.parent().ok_or_else(unsafe_path)?, false)?.ok_or_else(changed)?;
    let new = if start {
        libc::O_CREAT | libc::O_TRUNC
    } else {
        0
    };
    let leaf = name(path.file_name().ok_or_else(unsafe_path)?)?;
    let mut file = open_at(&dir, &leaf, libc::O_WRONLY | libc::O_APPEND | new)?;
    if start {
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    Ok(file.write_all(text.as_bytes())?)
}

/// Makes the directory `path` is in, and those above it.
pub(super) fn make_parent(path: &Path) -> Result<()> {
    validate(path)?;
    directory(path.parent().ok_or_else(unsafe_path)?, true)?;
    Ok(())
}

pub(super) fn sync_parent(path: &Path) -> Result<()> {
    if let Some(dir) = directory(path.parent().ok_or_else(unsafe_path)?, false)? {
        dir.sync_all()?;
    }
    Ok(())
}

fn stat(dir: &File, leaf: &CStr) -> Result<Option<libc::stat>> {
    let mut buf = MaybeUninit::uninit();
    // SAFETY: fstatat initializes buf on success, with no final link traversal.
    let rc = unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            leaf.as_ptr(),
            buf.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    match check(rc) {
        // SAFETY: fstatat succeeded.
        Ok(_) => Ok(Some(unsafe { buf.assume_init() })),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn read_at(dir: &File, leaf: &CStr) -> Result<Option<NodeState>> {
    let Some(meta) = stat(dir, leaf)? else {
        return Ok(None);
    };
    let kind = meta.st_mode & libc::S_IFMT;
    if kind == libc::S_IFDIR {
        return Ok(Some(NodeState::DirMode {
            mode: meta.st_mode as u32 & 0o7777,
        }));
    }
    if meta.st_nlink != 1 {
        return Err(unsafe_path());
    }
    match kind {
        libc::S_IFREG => {
            use std::os::unix::fs::MetadataExt;
            let mut file = open_at(dir, leaf, libc::O_RDONLY | libc::O_NONBLOCK)?;
            let info = file.metadata()?;
            if !info.is_file() || info.nlink() != 1 {
                return Err(unsafe_path());
            }
            let mut content = Vec::new();
            file.read_to_end(&mut content)?;
            Ok(Some(NodeState::File {
                content,
                mode: info.mode() & 0o7777,
            }))
        }
        libc::S_IFLNK => {
            let mut bytes = vec![0; libc::PATH_MAX as usize + 1];
            // SAFETY: writable buffer has bytes.len() bytes. readlinkat does not append NUL.
            let len = unsafe {
                libc::readlinkat(
                    dir.as_raw_fd(),
                    leaf.as_ptr(),
                    bytes.as_mut_ptr().cast(),
                    bytes.len(),
                )
            };
            if len < 0 {
                return Err(io::Error::last_os_error().into());
            }
            if len as usize == bytes.len() {
                return Err(unsafe_path());
            }
            let target = PathBuf::from(OsStr::from_bytes(&bytes[..len as usize]));
            Ok(Some(NodeState::Symlink { target }))
        }
        _ => Err(unsafe_path()),
    }
}

/// Whether the file system gives anybody rights to `path` besides its permissions. Also when
/// it does not say.
#[cfg(target_os = "macos")]
fn granted(path: &Path) -> bool {
    use std::ffi::c_void;
    const ACL_TYPE_EXTENDED: libc::c_int = 0x100;
    extern "C" {
        fn acl_get_link_np(path: *const libc::c_char, kind: libc::c_int) -> *mut c_void;
        fn acl_free(list: *mut c_void) -> libc::c_int;
    }
    let Ok(path) = name(path.as_os_str()) else {
        return true;
    };
    // SAFETY: the string is live, and a list that is returned is freed once.
    let list = unsafe { acl_get_link_np(path.as_ptr(), ACL_TYPE_EXTENDED) };
    if list.is_null() {
        let none = [
            Some(libc::ENOENT),
            Some(libc::ENOTSUP),
            Some(libc::EOPNOTSUPP),
        ];
        return !none.contains(&io::Error::last_os_error().raw_os_error());
    }
    unsafe { acl_free(list) };
    true
}

#[cfg(target_os = "linux")]
fn granted(path: &Path) -> bool {
    let Ok(path) = name(path.as_os_str()) else {
        return true;
    };
    let list = c"system.posix_acl_access";
    // SAFETY: both strings are live, and nothing is written into a buffer of no length.
    let len = unsafe { libc::lgetxattr(path.as_ptr(), list.as_ptr(), std::ptr::null_mut(), 0) };
    let none = [Some(libc::ENODATA), Some(libc::ENOTSUP)];
    len >= 0 || !none.contains(&io::Error::last_os_error().raw_os_error())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn granted(_: &Path) -> bool {
    true
}

fn unfinished_at(dir: &File, path: &Path, most: usize) -> Result<bool> {
    let Some(meta) = stat(dir, &name(path.file_name().ok_or_else(unsafe_path)?)?)? else {
        return Ok(false);
    };
    // SAFETY: geteuid has no precondition and cannot fail.
    let own = meta.st_uid == unsafe { libc::geteuid() };
    let mode = meta.st_mode & (libc::S_IFMT | 0o7777);
    let short = u64::try_from(meta.st_size).is_ok_and(|size| size <= most as u64);
    Ok(mode == libc::S_IFREG && own && meta.st_nlink == 1 && short && !granted(path))
}

/// Whether the temporary file `path` is one [`Writer::replace`] had not finished when its
/// process ended. Until it holds all of the content nobody may open it, so whatever is in it
/// came from there, though it need not be the content: a process killed while it writes can
/// leave anything the kernel had in memory (macOS). `most` is how much it was to hold.
pub(super) fn unfinished(path: &Path, most: usize) -> Result<bool> {
    validate(path)?;
    match directory(path.parent().ok_or_else(unsafe_path)?, false)? {
        Some(dir) => unfinished_at(&dir, path, most),
        None => Ok(false),
    }
}

/// An error about a link says which one it is and what to do.
pub(super) fn read(path: &Path) -> Result<Option<NodeState>> {
    validate(path)?;
    // No home here: every link the person made is in the way.
    read_node(path).map_err(|e| match Code::OutOfScope.is(&e) {
        true => InTheWay::told(Path::new(""), path, e),
        false => e,
    })
}

fn read_node(path: &Path) -> Result<Option<NodeState>> {
    let Some(dir) = directory(path.parent().ok_or_else(unsafe_path)?, false)? else {
        return Ok(None);
    };
    read_at(&dir, &name(path.file_name().ok_or_else(unsafe_path)?)?)
}

/// [`read`] of several names in one directory, which is looked up once.
pub(super) fn read_in(path: &Path, leaves: &[&str]) -> Result<Vec<Option<NodeState>>> {
    validate(path)?;
    let Some(dir) = directory(path, false)? else {
        return Ok(vec![None; leaves.len()]);
    };
    leaves
        .iter()
        .map(|leaf| read_at(&dir, &name(OsStr::new(leaf))?))
        .collect()
}

/// Whether a node of `managed` above `path` is on disk as something other than a directory.
/// `path` then names nothing of its own, and is never looked up through that node.
pub(super) fn detached(managed: &BTreeSet<&Path>, path: &Path) -> bool {
    path.ancestors().skip(1).any(|above| {
        managed.contains(above) && fs::symlink_metadata(above).is_ok_and(|meta| !meta.is_dir())
    })
}

/// [`read`] for one of the nodes `managed`: absent when [`detached`].
pub(super) fn read_among(managed: &BTreeSet<&Path>, path: &Path) -> Result<Option<NodeState>> {
    if detached(managed, path) {
        validate(path)?;
        return Ok(None);
    }
    read(path)
}

fn unlink(dir: &File, leaf: &CStr, is_dir: bool) -> io::Result<()> {
    let flags = if is_dir { libc::AT_REMOVEDIR } else { 0 };
    // SAFETY: both inputs live through unlinkat; directory deletion is nonrecursive.
    check(unsafe { libc::unlinkat(dir.as_raw_fd(), leaf.as_ptr(), flags) })?;
    Ok(())
}

/// Move `from` over `to`, which the caller has just compared.
fn rename_over(dir: &File, from: &CStr, to: &CStr) -> io::Result<()> {
    let fd = dir.as_raw_fd();
    // SAFETY: both names are single components of the same pinned directory.
    check(unsafe { libc::renameat(fd, from.as_ptr(), fd, to.as_ptr()) })?;
    Ok(())
}

/// Move `from` to `to`, where nothing may be: the kernel judges that in the same step, so
/// whatever somebody else puts there first stays (`AlreadyExists`).
#[cfg(target_os = "macos")]
fn rename_new(dir: &File, from: &CStr, to: &CStr) -> io::Result<()> {
    let fd = dir.as_raw_fd();
    // SAFETY: as in `rename_over`.
    check(unsafe { libc::renameatx_np(fd, from.as_ptr(), fd, to.as_ptr(), libc::RENAME_EXCL) })?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn rename_new(dir: &File, from: &CStr, to: &CStr) -> io::Result<()> {
    let fd = dir.as_raw_fd();
    // The system call itself: older C libraries have no function for it.
    // SAFETY: as in `rename_over`; the arguments are those of renameat2(2).
    let rc = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            fd,
            from.as_ptr(),
            fd,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn rename_new(_: &File, _: &CStr, _: &CStr) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::ENOTSUP))
}

/// Directory `dir` is not where it was when it was opened, or when this transaction began. What
/// was written into it went along.
pub(super) fn displaced(dir: &Path) -> crate::Error {
    Code::ExternalChange
        .err("写的时候目录被挪走或者换掉了，写入的记录留着")
        .details(serde_json::json!({ "paths": [dir], "moved": [dir] }))
}

/// Why no node could be put at `path`, where nothing was.
fn not_placed(path: &Path, error: io::Error) -> crate::Error {
    match error.raw_os_error() {
        Some(libc::EEXIST) => Code::ExternalChange
            .err("要写的位置刚刚多了别的内容，那份内容留着，没有覆盖")
            .details(serde_json::json!({ "paths": [path] })),
        // `ENOTSUP` on macOS; Linux reports an unknown flag or system call.
        Some(libc::ENOTSUP | libc::EINVAL | libc::ENOSYS) => Code::Blocked
            .err("这个磁盘的格式没法保证不覆盖已有的内容，所以没有写")
            .details(serde_json::json!({ "paths": [path] })),
        _ => error.into(),
    }
}

/// Remove a regular file that has no other name. A link, a hard link or anything else in its
/// place stays.
pub(super) fn remove(path: &Path) -> Result<()> {
    validate(path)?;
    let dir = directory(path.parent().ok_or_else(unsafe_path)?, false)?.ok_or_else(changed)?;
    let leaf = name(path.file_name().ok_or_else(unsafe_path)?)?;
    let meta = stat(&dir, &leaf)?.ok_or_else(changed)?;
    if meta.st_mode & libc::S_IFMT != libc::S_IFREG || meta.st_nlink != 1 {
        return Err(unsafe_path());
    }
    Ok(unlink(&dir, &leaf, false)?)
}

struct Temp<'a> {
    dir: &'a File,
    name: &'a CStr,
    is_dir: bool,
}

impl Drop for Temp<'_> {
    fn drop(&mut self) {
        let _ = unlink(self.dir, self.name, self.is_dir);
    }
}

impl Writer {
    /// Take away the temporary file `path`, still as [`unfinished`] as recovery found it.
    pub(super) fn drop_unfinished(&self, path: &Path, most: usize, places: &Places) -> Result<()> {
        validate(path)?;
        let above = path.parent().ok_or_else(unsafe_path)?;
        let dir = directory(above, false)?.ok_or_else(changed)?;
        let opened = id(&dir)?;
        let in_place = || match places.hold(path, opened) {
            true => Ok(()),
            false => Err(displaced(above)),
        };
        if !unfinished_at(&dir, path, most)? {
            return Err(changed());
        }
        self.checkpoint("cleanup", "publish")?;
        in_place()?;
        let leaf = name(path.file_name().ok_or_else(unsafe_path)?)?;
        unlink(&dir, &leaf, false)?;
        self.checkpoint("cleanup", "remove")?;
        dir.sync_all()?;
        self.checkpoint("cleanup", "dirsync")?;
        in_place()
    }

    /// `step` belongs to the transaction; `None` for this writer's own files.
    pub(super) fn replace(
        &self,
        phase: &str,
        path: &Path,
        before: &Option<NodeState>,
        after: &Option<NodeState>,
        temp: &str,
        step: Option<Step<'_>>,
    ) -> Result<()> {
        validate(path)?;
        let dir = directory(
            path.parent().ok_or_else(unsafe_path)?,
            before.is_none() && after.is_some(),
        )?
        .ok_or_else(changed)?;
        let leaf = name(path.file_name().ok_or_else(unsafe_path)?)?;
        let tmp = name(OsStr::new(temp))?;
        let opened = id(&dir)?;
        let in_place = || match &step {
            Some(step) if !step.places.hold(path, opened) => {
                Err(displaced(path.parent().unwrap_or(path)))
            }
            _ => Ok(()),
        };
        let begin = || match step.as_ref().and_then(|step| step.begins) {
            Some(index) => self.note(BEGAN, index),
            None => Ok(()),
        };
        if let (Some(NodeState::DirMode { .. }), Some(NodeState::DirMode { mode })) =
            (before, after)
        {
            // The directory stays with everything in it; only its permissions change.
            if !same(&read_at(&dir, &leaf)?, before) {
                return Err(changed());
            }
            let node = open_at(&dir, &leaf, libc::O_DIRECTORY)?;
            begin()?;
            in_place()?;
            node.set_permissions(fs::Permissions::from_mode(*mode))?;
            self.checkpoint(phase, "chmod")?;
            node.sync_all()?;
            in_place()?;
            if !same(&read(path)?, after) {
                return Err(changed());
            }
            return self.checkpoint(phase, "readback");
        }
        let staged = match after {
            Some(NodeState::File { content, mode }) => {
                let mut file = open_at(&dir, &tmp, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
                let staged = Temp {
                    dir: &dir,
                    name: &tmp,
                    is_dir: false,
                };
                self.checkpoint(phase, "temp")?;
                file.write_all(content)?;
                self.checkpoint(phase, "write")?;
                // Whoever may open the file finds all of it, after a power failure too.
                file.sync_all()?;
                self.checkpoint(phase, "flush")?;
                // Exact bits from the plan; fchmod is not subject to the umask.
                file.set_permissions(fs::Permissions::from_mode(*mode))?;
                self.checkpoint(phase, "chmod")?;
                file.sync_all()?;
                self.checkpoint(phase, "fsync")?;
                Some(staged)
            }
            Some(NodeState::Symlink { target }) => {
                let target = name(target.as_os_str())?;
                // SAFETY: live strings. Only the link itself is created; its target is opaque.
                check(unsafe { libc::symlinkat(target.as_ptr(), dir.as_raw_fd(), tmp.as_ptr()) })?;
                let staged = Temp {
                    dir: &dir,
                    name: &tmp,
                    is_dir: false,
                };
                self.checkpoint(phase, "link")?;
                Some(staged)
            }
            Some(NodeState::DirMode { mode }) => {
                mkdir(&dir, &tmp)?;
                let staged = Temp {
                    dir: &dir,
                    name: &tmp,
                    is_dir: true,
                };
                self.checkpoint(phase, "tempdir")?;
                open_at(&dir, &tmp, libc::O_DIRECTORY)?
                    .set_permissions(fs::Permissions::from_mode(*mode))?;
                self.checkpoint(phase, "chmod")?;
                Some(staged)
            }
            _ => None,
        };
        let was_dir = before.as_ref().is_some_and(NodeState::is_dir);

        // Do not publish (or clean up) a replaced temporary file.
        if staged.is_some() && !read_at(&dir, &tmp).is_ok_and(|node| same(&node, after)) {
            std::mem::forget(staged);
            return Err(changed());
        }
        // Somebody else changed the node meanwhile: the new one stays staged next to it, which
        // tells recovery that it never took its place.
        let theirs = |staged: Option<Temp<'_>>| {
            if phase == "node" {
                std::mem::forget(staged);
            }
        };
        // Re-check late, after potentially slow staging and immediately before publication.
        if !same(&read_at(&dir, &leaf)?, before) {
            theirs(staged);
            return Err(changed().details(serde_json::json!({ "paths": [path] })));
        }
        begin()?;
        self.checkpoint(phase, "publish")?;
        in_place()?;
        if let Some(staged) = staged {
            // rename cannot put a directory and another node in each other's place. The old one
            // goes first (a directory only when it is empty); the journal has both.
            let swap = before.is_some() && was_dir != after.as_ref().is_some_and(NodeState::is_dir);
            if swap {
                unlink(&dir, &leaf, was_dir)?;
                self.checkpoint(phase, "swap")?;
                in_place()?;
            }
            if swap || before.is_none() {
                if let Err(e) = rename_new(&dir, &tmp, &leaf) {
                    if e.raw_os_error() == Some(libc::EEXIST) {
                        theirs(Some(staged));
                    }
                    return Err(not_placed(path, e));
                }
            } else {
                rename_over(&dir, &tmp, &leaf)?;
            }
            std::mem::forget(staged);
            self.checkpoint(phase, "rename")?;
        } else if after.is_some() {
            mkdir(&dir, &leaf).map_err(|e| not_placed(path, e))?;
            self.checkpoint(phase, "mkdir")?;
        } else {
            unlink(&dir, &leaf, was_dir)?;
            self.checkpoint(phase, "remove")?;
        }
        dir.sync_all()?;
        self.checkpoint(phase, "dirsync")?;
        in_place()?;
        if !same(&read(path)?, after) {
            return Err(changed());
        }
        self.checkpoint(phase, "readback")
    }
}
