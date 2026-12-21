//! Git for the single-device loop (A5): restricted subprocess control, pre-commit and pre-push
//! scans, staging commits from exact confirmed bytes, and fast-forward push. C1 later adds
//! `incoming/`, `history/` and `conflict/` beside these.
pub mod control;
pub mod publish;
pub mod scan;
