//! In-process line in front of one lock file (`TxLock`).
//!
//! The file lock excludes every process. Inside one process the callers that wait for it stand
//! in line, so parallel calls are served in the order they arrived instead of racing each
//! other, and a thread that already holds the lock is refused at once instead of waiting for
//! itself.
use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Condvar, Mutex, MutexGuard},
    thread::{self, ThreadId},
    time::{Duration, Instant},
};

/// How often the first in line looks at a lock another process holds, and every caller in line
/// at its own cancellation.
const POLL: Duration = Duration::from_millis(10);

#[derive(Default)]
struct Line {
    waiting: VecDeque<u64>,
    holder: Option<ThreadId>,
}

struct Lines {
    next: u64,
    files: BTreeMap<PathBuf, Line>,
}

static LINES: Mutex<Lines> = Mutex::new(Lines {
    next: 0,
    files: BTreeMap::new(),
});
static MOVED: Condvar = Condvar::new();

fn lines() -> MutexGuard<'static, Lines> {
    LINES.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refused {
    Busy,
    Cancelled,
}

/// The holder's place, given up on drop. The owner releases the file lock first.
#[derive(Debug)]
pub(super) struct Place(PathBuf);

impl Drop for Place {
    fn drop(&mut self) {
        let mut lines = lines();
        if let Some(line) = lines.files.get_mut(&self.0) {
            line.holder = None;
            if line.waiting.is_empty() {
                lines.files.remove(&self.0);
            }
        }
        MOVED.notify_all();
    }
}

/// Wait at most `wait` for this caller's turn and for `lock` (a non-blocking attempt at the
/// file lock) to succeed. A zero `wait` attempts it once, and only when nobody is in line.
pub(super) fn take(
    path: &Path,
    wait: Duration,
    cancelled: impl Fn() -> bool,
    lock: impl Fn() -> bool,
) -> Result<Place, Refused> {
    let until = Instant::now() + wait;
    let me = thread::current().id();
    let mut lines = lines();
    let ticket = lines.next;
    lines.next += 1;
    let line = lines.files.entry(path.to_owned()).or_default();
    if line.holder == Some(me) {
        return Err(Refused::Busy);
    }
    line.waiting.push_back(ticket);
    loop {
        let line = lines.files.entry(path.to_owned()).or_default();
        let now = Instant::now();
        let refused = if cancelled() {
            Refused::Cancelled
        } else if line.holder.is_none() && line.waiting.front() == Some(&ticket) && lock() {
            line.waiting.pop_front();
            line.holder = Some(me);
            return Ok(Place(path.to_owned()));
        } else if now >= until {
            Refused::Busy
        } else {
            lines = MOVED
                .wait_timeout(lines, POLL.min(until - now))
                .unwrap_or_else(|e| e.into_inner())
                .0;
            continue;
        };
        line.waiting.retain(|t| *t != ticket);
        if line.waiting.is_empty() && line.holder.is_none() {
            lines.files.remove(path);
        }
        MOVED.notify_all();
        return Err(refused);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    const LONG: Duration = Duration::from_secs(60);

    fn in_line(path: &Path) -> usize {
        lines().files.get(path).map_or(0, |l| l.waiting.len())
    }

    #[test]
    fn callers_are_served_in_the_order_they_arrived() {
        let path = Path::new("/test/order.lock");
        let held = take(path, LONG, || false, || true).unwrap();
        let served = Mutex::new(Vec::new());
        thread::scope(|s| {
            for n in 0..6 {
                let served = &served;
                s.spawn(move || {
                    let place = take(path, LONG, || false, || true).unwrap();
                    served.lock().unwrap().push(n);
                    drop(place);
                });
                while in_line(path) != n + 1 {
                    thread::yield_now();
                }
            }
            drop(held);
        });
        assert_eq!(*served.lock().unwrap(), [0, 1, 2, 3, 4, 5]);
        assert!(!lines().files.contains_key(path));
    }

    #[test]
    fn a_holder_never_waits_for_itself_and_a_zero_wait_never_passes_the_line() {
        let path = Path::new("/test/self.lock");
        let held = take(path, LONG, || false, || true).unwrap();
        // Would wait a minute if it stood in line behind itself.
        assert_eq!(
            take(path, LONG, || false, || true).unwrap_err(),
            Refused::Busy
        );
        thread::scope(|s| {
            s.spawn(|| drop(take(path, LONG, || false, || true).unwrap()));
            while in_line(path) != 1 {
                thread::yield_now();
            }
            let barge = s.spawn(|| take(path, Duration::ZERO, || false, || true).err());
            assert_eq!(barge.join().unwrap(), Some(Refused::Busy));
            assert_eq!(in_line(path), 1);
            drop(held);
        });
        assert!(!lines().files.contains_key(path));
    }

    #[test]
    fn cancelling_or_running_out_leaves_the_line_to_the_others() {
        let path = Path::new("/test/leave.lock");
        let held = take(path, LONG, || false, || true).unwrap();
        let stop = AtomicBool::new(false);
        thread::scope(|s| {
            let first = s.spawn(|| take(path, LONG, || stop.load(Ordering::SeqCst), || true).err());
            while in_line(path) != 1 {
                thread::yield_now();
            }
            let second = s.spawn(|| take(path, LONG, || false, || true).map(drop));
            while in_line(path) != 2 {
                thread::yield_now();
            }
            let short = s.spawn(|| take(path, Duration::from_millis(30), || false, || true).err());
            assert_eq!(short.join().unwrap(), Some(Refused::Busy));
            stop.store(true, Ordering::SeqCst);
            assert_eq!(first.join().unwrap(), Some(Refused::Cancelled));
            drop(held);
            assert_eq!(second.join().unwrap(), Ok(()));
        });
        assert!(!lines().files.contains_key(path));
    }
}
