//! Continuo v2 domain (M1). Interface contract and handoff: `docs/m1-interfaces.md`.
//!
//! Module ownership in M1 batch 1 (see `docs/plan-m1.md`). Each package edits only its own
//! files; this file, `contract/` and `service/` belong to A0 and are then handed to the
//! integrator (A6, later D1). Adding a module or changing a contract type goes through them.
//!
//! | Module | Owner | Role |
//! |---|---|---|
//! | `contract` | A0 | Shared data types, traits, operation catalog, callers, confirmation, error codes |
//! | `service` | A0 → A6 | `Service::call`: permission, schema, confirmation gate, handler registry |
//! | `library` | A1 | Minimal format-1 library read and write |
//! | `layout` (`single.rs`) | A1 | Generate and resolve one layout target into a `ResolvedTarget` |
//! | `adapter` (`manifest/`, `transforms/marked.rs`, `first_party/claude-code/`) | A2 | Declarative manifest, marked block transform, Claude Code manifest |
//! | `writer` | A3 | Transactional native writer: journal, backup, receipt, rollback, recovery |
//! | `import` | A4 | Read-only import preview and repository change set |
//! | `git` (`control/`, `scan/`, `publish/`) | A5 | Restricted Git, pre-commit and pre-push scans, staging commit and push |
//!
//! v2 never opens, writes or reuses `~/.continuo` or `CONTINUO_DATA_DIR`
//! (`contract::paths::LegacyDirs`). Nothing here touches the 0.7 `Store`.
pub mod adapter;
pub mod compose;
pub mod contract;
pub mod diff;
pub mod drift;
pub mod effective;
pub mod effects;
pub mod git;
pub mod import;
pub mod layout;
pub mod library;
mod programs;
pub mod secrets;
pub mod service;
pub mod sync;
pub mod takeover;
pub mod vendor;
pub mod writer;
