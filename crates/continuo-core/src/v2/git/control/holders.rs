//! Which Git processes are at work in a directory, whoever started them.
use std::{io, path::PathBuf};

#[derive(Debug)]
pub(crate) struct Holder {
    pub pid: u32,
    pub name: String,
}

struct Process {
    holder: Holder,
    /// `None` when the system does not say.
    cwd: Option<PathBuf>,
}

/// Every running Git with its working directory below one of `dirs`, or with one that cannot be
/// told. Git goes to the top of a checkout before it takes a lock there, and stays. Wrappers and
/// other front ends have `git` in their name too.
pub(crate) fn at_work(dirs: &[PathBuf]) -> io::Result<Vec<Holder>> {
    let below = |cwd: &PathBuf| dirs.iter().any(|dir| cwd.starts_with(dir));
    Ok(running(|name| name.contains("git"))?
        .into_iter()
        .filter(|process| process.cwd.as_ref().is_none_or(below))
        .map(|process| process.holder)
        .collect())
}

/// Processes that end meanwhile are left out.
#[cfg(target_os = "macos")]
fn running(wanted: impl Fn(&str) -> bool) -> io::Result<Vec<Process>> {
    use std::{ffi::OsStr, mem, os::unix::ffi::OsStrExt, ptr};
    let mut pids: Vec<libc::pid_t> = Vec::new();
    // SAFETY (all calls): the system writes at most the given size into a live buffer.
    loop {
        let there = unsafe { libc::proc_listallpids(ptr::null_mut(), 0) };
        let room = usize::try_from(there).unwrap_or(0) + 256;
        pids.resize(room, 0);
        let size = (room * mem::size_of::<libc::pid_t>()) as libc::c_int;
        let filled = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
        if filled <= 0 {
            return Err(io::Error::last_os_error());
        }
        if (filled as usize) < room {
            pids.truncate(filled as usize);
            break;
        }
    }
    let mut found = Vec::new();
    for pid in pids {
        let mut name = [0u8; 64];
        let len = unsafe { libc::proc_name(pid, name.as_mut_ptr().cast(), name.len() as u32) };
        let name = String::from_utf8_lossy(&name[..usize::try_from(len).unwrap_or(0)]).into_owned();
        if !wanted(&name) {
            continue;
        }
        let mut info = mem::MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
        let size = mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
        let flavor = libc::PROC_PIDVNODEPATHINFO;
        let filled = unsafe { libc::proc_pidinfo(pid, flavor, 0, info.as_mut_ptr().cast(), size) };
        let cwd = if filled == size {
            // SAFETY: all of it was filled in, and any bytes are a value of it.
            let info = unsafe { info.assume_init() };
            let path = info.pvi_cdir.vip_path.as_flattened();
            let path: Vec<u8> = path
                .iter()
                .map(|c| *c as u8)
                .take_while(|c| *c != 0)
                .collect();
            Some(PathBuf::from(OsStr::from_bytes(&path)))
        } else if io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            continue;
        } else {
            None
        };
        let holder = Holder {
            pid: pid as u32,
            name,
        };
        found.push(Process { holder, cwd });
    }
    Ok(found)
}

#[cfg(target_os = "linux")]
fn running(wanted: impl Fn(&str) -> bool) -> io::Result<Vec<Process>> {
    use std::fs;
    let gone = |e: &io::Error| {
        e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH)
    };
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc")? {
        let dir = entry?;
        let Some(pid) = dir.file_name().to_str().and_then(|name| name.parse().ok()) else {
            continue;
        };
        let name = match fs::read_to_string(dir.path().join("comm")) {
            Ok(name) => name.trim_end().to_owned(),
            Err(e) if gone(&e) => continue,
            Err(e) => return Err(e),
        };
        if !wanted(&name) {
            continue;
        }
        let cwd = match fs::read_link(dir.path().join("cwd")) {
            Ok(cwd) => Some(cwd),
            Err(e) if gone(&e) => continue,
            Err(_) => None,
        };
        let holder = Holder { pid, name };
        found.push(Process { holder, cwd });
    }
    Ok(found)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn running(_: impl Fn(&str) -> bool) -> io::Result<Vec<Process>> {
    Err(io::ErrorKind::Unsupported.into())
}
