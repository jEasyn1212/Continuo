//! The M1 acceptance that a machine can check (`docs/acceptance-m1.md`). Every case goes through
//! `Service::call` against temporary HOMEs, fictional configurations and a temporary bare
//! repository, compares whole directories, and leaves what it expected and what it found in
//! `target/acceptance/m1/<case>.json`.
#![cfg(unix)]

mod conflicts;
mod connections;
mod files;
mod freeze;
mod grading;
mod killed;
mod lab;
mod leaving;
mod looked;
mod mainline;
mod offline;
mod reclaim;
mod record;
mod secrets;
mod stale;
mod takeover;
mod undo;
