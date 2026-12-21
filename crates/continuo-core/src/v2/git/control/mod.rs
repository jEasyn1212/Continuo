//! A5 · restricted Git subprocess (`docs/m1-interfaces.md` § A5).
//!
//! Every invocation: `GIT_TERMINAL_PROMPT=0`, `GIT_ASKPASS` set, `-c core.autocrlf=false`,
//! hooks disabled (`core.hooksPath` to an empty directory), stdin closed unless given, output
//! capped, timeout and process-group cleanup. Extract the limits from `sync/control.rs` by
//! copying; do not call or edit the 0.7 module. Diagnostics never echo remote credentials.
//! Stub: `run` returns `not_implemented`.
use crate::{v2::contract::not_implemented, Result};
use std::{path::Path, time::Duration};

const OWNER: &str = "A5";

#[derive(Debug, Clone)]
pub struct Git {
    timeout: Duration,
    output_limit: usize,
}

impl Default for Git {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(60),
            output_limit: 8 * 1024 * 1024,
        }
    }
}

impl Git {
    pub fn new(timeout: Duration, output_limit: usize) -> Self {
        Self {
            timeout,
            output_limit,
        }
    }

    /// Run `git <args>` in `repo` with the fixed environment; returns stdout.
    /// Errors: `git_failed` (non-zero exit, timeout, output cap), `io_error`.
    pub fn run(&self, repo: &Path, args: &[&str], stdin: Option<&[u8]>) -> Result<Vec<u8>> {
        let _ = (repo, args, stdin, self.timeout, self.output_limit);
        Err(not_implemented("git::control::Git::run", OWNER))
    }
}
