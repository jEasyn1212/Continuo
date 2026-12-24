//! For the tests of the pages, whose processes are real: `CONTINUO_TEST_HALFWAY=<n>:<file>`
//! makes the writer say so in that file (its process ID) after `n` changes of the agents'
//! files, and go on when the file is gone. Only in test builds.
use std::{
    fs,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::Duration,
};

#[cfg(not(debug_assertions))]
compile_error!("`test-halfway` stops writes on purpose; it can never be part of a release build");

static WRITES: AtomicUsize = AtomicUsize::new(0);

fn wanted() -> Option<(usize, String)> {
    let wanted = std::env::var("CONTINUO_TEST_HALFWAY").ok()?;
    let (writes, file) = wanted.split_once(':')?;
    Some((writes.parse().ok()?, file.to_owned()))
}

pub fn fault() -> Option<fn(&str, &str) -> bool> {
    wanted().map(|_| wait as fn(&str, &str) -> bool)
}

fn wait(phase: &str, step: &str) -> bool {
    let written = phase == "node" && ["dirsync", "chmod"].contains(&step);
    if let Some((writes, file)) = wanted().filter(|_| written) {
        if WRITES.fetch_add(1, Ordering::SeqCst) + 1 == writes {
            let _ = fs::write(&file, std::process::id().to_string());
            while Path::new(&file).exists() {
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
    false
}
