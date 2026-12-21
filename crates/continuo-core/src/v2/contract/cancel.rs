//! Cancellation channel for one call (review 17, D1). The interface that receives a request
//! owns a `Cancel` (MCP `notifications/cancelled`, a closed Web request) and attaches it to the
//! `Caller`. `Service::call` makes it the thread's current token while reads and `prepare` run,
//! so Git subprocesses started there stop and the call ends with `cancelled`. `commit` always
//! runs without a token: once the transaction has started it finishes or recovers, it is never
//! cut in half by a cancellation.
use super::error::Code;
use crate::Result;
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// `cancelled` once the interface cancelled the call.
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(Code::Cancelled.err("the call was cancelled before anything was committed"))
        } else {
            Ok(())
        }
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Cancel>> = const { RefCell::new(None) };
}

fn swap<T>(token: Option<Cancel>, call: impl FnOnce() -> T) -> T {
    struct Restore(Option<Cancel>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.set(self.0.take());
        }
    }
    let _restore = Restore(CURRENT.replace(token));
    call()
}

/// Run `call` with `token` as the thread's current cancellation token.
pub fn scope<T>(token: &Cancel, call: impl FnOnce() -> T) -> T {
    swap(Some(token.clone()), call)
}

/// Run `call` with no current token (a committing transaction).
pub fn uncancellable<T>(call: impl FnOnce() -> T) -> T {
    swap(None, call)
}

/// True when the thread's current call was cancelled. Long-running steps (Git subprocesses)
/// poll this and stop.
pub fn cancelled() -> bool {
    CURRENT.with(|c| c.borrow().as_ref().is_some_and(Cancel::is_cancelled))
}
