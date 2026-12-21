// Resolve state/git once. Every descent and removal below the pinned directory
// is relative to a live descriptor, including nested temporary tree contents.
impl Staging {
    #[cfg(not(unix))]
    fn clean_scratch(&self, _: &TxLock) -> Result<()> {
        Err(Code::Blocked.err("safe Git cleanup requires Unix directory handles"))
    }

    #[cfg(unix)]
    fn clean_scratch(&self, lock: &TxLock) -> Result<()> {
        let Some(git) = self.pin_git(lock)? else {
            return Ok(());
        };
        self.at("recover:pinned");
        clean_directory(git, true)
    }

    #[cfg(unix)]
    fn pin_git(&self, lock: &TxLock) -> Result<Option<fs::File>> {
        use std::{
            fs::File,
            os::unix::fs::{MetadataExt, OpenOptionsExt},
        };
        let before = match fs::symlink_metadata(&self.state) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
            Ok(m) if m.is_dir() => m,
            Ok(_) => return Err(Code::OutOfScope.err("expected a real Git state directory")),
        };
        let state = File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(lock.paths().state())?;
        let git = open_child(&state, c"git")?;
        let pinned = git.metadata()?;
        lock.guard().verify(&self.state)?;
        let after = fs::symlink_metadata(&self.state)?;
        if [&before, &after]
            .iter()
            .any(|m| (m.dev(), m.ino()) != (pinned.dev(), pinned.ino()))
        {
            return Err(Code::OutOfScope.err("Git state changed during cleanup"));
        }
        Ok(Some(git))
    }

    fn scratch(&self, lock: &TxLock) -> Result<Scratch> {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            self.state_dir(lock)?;
            let parent = self
                .pin_git(lock)?
                .ok_or_else(|| Code::OutOfScope.err("Git state disappeared"))?;
            let leaf = format!("tree-{}", uuid::Uuid::new_v4());
            let name = std::ffi::CString::new(leaf.as_str())
                .map_err(|_| Code::Internal.err("invalid scratch file name"))?;
            // SAFETY: the descriptor and NUL-terminated name are live for the call.
            if unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) } != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            Ok(Scratch {
                parent,
                name,
                path: self.state.join(leaf),
            })
        }
        #[cfg(not(unix))]
        Err(Code::Blocked.err("safe Git scratch space requires Unix"))
    }
}

#[cfg(unix)]
fn open_child(parent: &fs::File, name: &std::ffi::CStr) -> std::io::Result<fs::File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    // SAFETY: name is NUL terminated, parent stays open, and a successful openat
    // returns a new owned descriptor which is transferred to File exactly once.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { fs::File::from_raw_fd(fd) })
}

#[cfg(unix)]
fn clean_directory(parent: fs::File, top: bool) -> Result<()> {
    use std::{
        ffi::CStr,
        io,
        os::fd::{AsRawFd, IntoRawFd},
    };
    struct Stream(*mut libc::DIR);
    impl Drop for Stream {
        fn drop(&mut self) {
            // SAFETY: only successful fdopendir results are wrapped.
            unsafe {
                libc::closedir(self.0);
            }
        }
    }
    let fd = parent.try_clone()?.into_raw_fd();
    // SAFETY: fd is owned by the stream on success, otherwise close it here.
    let ptr = unsafe { libc::fdopendir(fd) };
    if ptr.is_null() {
        let e = io::Error::last_os_error();
        unsafe {
            libc::close(fd);
        }
        return Err(e.into());
    }
    let stream = Stream(ptr);
    loop {
        // SAFETY: readdir's name remains valid until the next call on this
        // stream. Recursion uses independent streams. No d_type assumptions.
        let entry = unsafe { libc::readdir(stream.0) };
        if entry.is_null() {
            break;
        }
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        let key = name.to_bytes();
        if key == b"." || key == b".." {
            continue;
        }
        let tree = key.starts_with(b"tree-");
        if top && !tree && !key.starts_with(b"index-") && !key.starts_with(b".remote-") {
            continue;
        }
        let mut stat = std::mem::MaybeUninit::uninit();
        // SAFETY: the output is read only after a successful fstatat.
        if unsafe {
            libc::fstatat(
                parent.as_raw_fd(),
                name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let kind = unsafe { stat.assume_init() }.st_mode & libc::S_IFMT;
        let flags = if kind == libc::S_IFDIR {
            if top && !tree {
                continue;
            }
            clean_directory(open_child(&parent, name)?, false)?;
            libc::AT_REMOVEDIR
        } else {
            if top && (tree || kind != libc::S_IFREG) {
                continue;
            }
            0
        };
        // SAFETY: parent and name are live. unlinkat does not follow a symlink.
        if unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), flags) } != 0 {
            return Err(io::Error::last_os_error().into());
        }
    }
    Ok(())
}

// Even the ordinary (non-crash) cleanup of an export and isolated index uses
// the original state/git handle. On failure, recover retries under TxLock.
struct Scratch {
    path: PathBuf,
    #[cfg(unix)]
    parent: fs::File,
    #[cfg(unix)]
    name: std::ffi::CString,
}
impl Scratch {
    fn path(&self) -> &Path {
        &self.path
    }
}
#[cfg(unix)]
impl Drop for Scratch {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        if let Ok(tree) = open_child(&self.parent, &self.name) {
            if clean_directory(tree, false).is_ok() {
                // SAFETY: parent and our generated leaf remain live throughout.
                unsafe {
                    libc::unlinkat(
                        self.parent.as_raw_fd(),
                        self.name.as_ptr(),
                        libc::AT_REMOVEDIR,
                    );
                }
            }
        }
    }
}
