//! Exclusive advisory lock on a private lock file, held by one operation.
use fs2::FileExt;
use std::{fs::File, io};

pub(crate) struct FileLease(File);

impl FileLease {
    /// Take the lock without waiting; `WouldBlock` when another holder has it.
    pub(crate) fn try_exclusive(file: File) -> io::Result<Self> {
        file.try_lock_exclusive()?;
        Ok(Self(file))
    }

    /// Take the lock, waiting for whoever has it.
    pub(crate) fn exclusive(file: File) -> io::Result<Self> {
        file.lock_exclusive()?;
        Ok(Self(file))
    }

    /// A second descriptor of the same open file, as a child forked by another thread holds
    /// until it executes its program.
    #[cfg(test)]
    pub(crate) fn inherited(&self) -> File {
        self.0.try_clone().unwrap()
    }
}

impl Drop for FileLease {
    fn drop(&mut self) {
        // Closing alone can leave flock held by a descriptor inherited during another thread's fork.
        let _ = FileExt::unlock(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, panic, path::Path};

    fn take(path: &Path) -> io::Result<FileLease> {
        FileLease::try_exclusive(File::create(path)?)
    }

    #[test]
    fn an_early_error_and_a_panic_both_release_the_lock() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("lease.lock");
        let copies = RefCell::new(vec![]);
        let failed = || -> io::Result<()> {
            let lease = take(&path)?;
            copies.borrow_mut().push(lease.inherited());
            Err(io::Error::other("stopped"))
        };
        assert_eq!(failed().unwrap_err().to_string(), "stopped");
        let unwound = panic::catch_unwind(panic::AssertUnwindSafe(|| {
            let lease = take(&path).expect("an early error released the lock");
            copies.borrow_mut().push(lease.inherited());
            panic::resume_unwind(Box::new("unwound"));
        }));
        assert_eq!(unwound.unwrap_err().downcast_ref(), Some(&"unwound"));
        assert!(take(&path).is_ok(), "unwinding released the lock");
        assert_eq!(copies.borrow().len(), 2);
    }
}
