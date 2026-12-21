//! Local directory layout (format v1 section 8), 0.7 directory refusal and the one local
//! transaction lock. Constructors here never touch the file system; only `TxLock::acquire` does.
use super::error::Code;
use crate::Result;
use fs2::FileExt;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

/// `~/.config/continuo/` and its fixed subdirectories. Each package writes only below its own
/// state directory so parallel packages never collide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalPaths {
    config: PathBuf,
}

impl LocalPaths {
    pub fn new(config_dir: impl Into<PathBuf>) -> Self {
        Self {
            config: config_dir.into(),
        }
    }

    /// Default root for a given home: `<home>/.config/continuo`.
    pub fn for_home(home: &Path) -> Self {
        Self::new(home.join(".config").join("continuo"))
    }

    pub fn config_dir(&self) -> &Path {
        &self.config
    }

    /// Never pushed. Format v1 section 4.
    pub fn local_toml(&self) -> PathBuf {
        self.config.join("local.toml")
    }

    /// Staging repository holding `main` (A5).
    pub fn staging(&self) -> PathBuf {
        self.config.join("staging")
    }

    /// Required local state; never treated as a cache.
    pub fn state(&self) -> PathBuf {
        self.config.join("state")
    }

    /// Writer journals, backups and receipts (A3 only).
    pub fn writer_state(&self) -> PathBuf {
        self.state().join("writer")
    }

    /// Trusted remote commit and other Git bookkeeping (A5 only).
    pub fn git_state(&self) -> PathBuf {
        self.state().join("git")
    }

    /// Import bookkeeping, if any (A4 only).
    pub fn import_state(&self) -> PathBuf {
        self.state().join("import")
    }

    /// The single local transaction lock shared by App, CLI, Web and background runs.
    pub fn lock_file(&self) -> PathBuf {
        self.state().join("transaction.lock")
    }

    /// Generated output, including `out/held/`.
    pub fn out(&self) -> PathBuf {
        self.config.join("out")
    }

    /// Locally installed adapters.
    pub fn adapters(&self) -> PathBuf {
        self.config.join("adapters")
    }
}

/// Lexical normalization of an absolute path; `..` pops a component without touching disk.
fn lexical(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    Some(out)
}

/// 0.7 data directories v2 must never open, write or reuse: `~/.continuo` and the directory
/// named by `CONTINUO_DATA_DIR`. Checks are lexical and never stat these directories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyDirs {
    dirs: Vec<PathBuf>,
}

impl LegacyDirs {
    pub fn new(home: &Path, data_dir: Option<&Path>) -> Self {
        let mut dirs: Vec<PathBuf> = [
            Some(home.join(".continuo")),
            data_dir.map(Path::to_path_buf),
        ]
        .into_iter()
        .flatten()
        .filter_map(|d| lexical(&d))
        .collect();
        dirs.dedup();
        Self { dirs }
    }

    /// Reads the `CONTINUO_DATA_DIR` variable only to refuse that directory; v2 never chooses a
    /// path from it.
    pub fn from_env(home: &Path) -> Self {
        let data_dir = std::env::var_os("CONTINUO_DATA_DIR").map(PathBuf::from);
        Self::new(home, data_dir.as_deref())
    }

    pub fn dirs(&self) -> &[PathBuf] {
        &self.dirs
    }

    /// Refuse a path that is, contains, or lies inside a legacy directory, or is relative.
    pub fn refuse(&self, path: &Path) -> Result<()> {
        let Some(path) = lexical(path) else {
            return Err(Code::OutOfScope.err("v2 paths must be absolute"));
        };
        if self
            .dirs
            .iter()
            .any(|d| path.starts_with(d) || d.starts_with(&path))
        {
            return Err(Code::LegacyPathRefused
                .err("v2 never opens or writes the 0.7 data directory; choose another location"));
        }
        Ok(())
    }
}

/// Held for the duration of one mutating operation. The writer and Git publishing take
/// `&TxLock` to prove the caller holds it; the service acquires it once per call and never
/// re-acquires it while held. Released on drop.
#[derive(Debug)]
pub struct TxLock {
    file: fs::File,
}

impl TxLock {
    /// Creates `state/` (0700) if needed, then takes the lock without waiting.
    pub fn acquire(paths: &LocalPaths) -> Result<Self> {
        let state = paths.state();
        fs::create_dir_all(&state)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&state, fs::Permissions::from_mode(0o700))?;
        }
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(paths.lock_file())?;
        file.try_lock_exclusive()
            .map_err(|_| Code::Busy.err("another Continuo operation holds the local lock"))?;
        Ok(Self { file })
    }
}

impl Drop for TxLock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.file);
    }
}
