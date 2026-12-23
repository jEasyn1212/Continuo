//! The M1 acceptance that a machine can check (`docs/acceptance-m1.md`). Every case goes through
//! `Service::call` against temporary HOMEs, fictional configurations and a temporary bare
//! repository, compares whole directories, and leaves what it expected and what it found in
//! `target/acceptance/m1/<case>.json`.
#![cfg(unix)]

mod conflicts;
mod connections;
mod freeze;
mod lab;
mod mainline;
mod reclaim;
mod record;
mod secrets;
