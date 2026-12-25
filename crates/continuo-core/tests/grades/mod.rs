//! Operation × grade (review B M3 recheck F3): which confirmations each operation asks for, in
//! order, and whether each needs the person's presence or macOS to verify the device owner.
//!
//! Every row is checked against a real `Service::call` in a test (`check`), which also proves
//! the grade is what drives the verification: test confirmers approve through
//! `owner::testing::approve`, which scripts one passing verification only for an approved
//! `Owner` request. Nothing passes for a whole test or process, so a Presence grade that should
//! be Owner fails the call (the double answers "unavailable"), and an Owner grade that should be
//! Presence shows up as an extra dialog here. `tests/v2_owner_guard.rs` checks every row is used.
//!
//! Before the person's call, the same call is made by everybody else (`nobody_else`): the
//! browser, an agent through MCP, the scheduled run and a script. None of them gets further
//! than "a person at this machine has to confirm it" (M1 item 9). The answers are kept in
//! `target/acceptance/m1/alone/<case>.json`.
#![allow(dead_code)]
use continuo_core::{
    v2::contract::{
        catalog,
        owner::testing::{take_approved, take_shown},
        Assurance::{self, Owner, Presence},
        Caller, Policy,
    },
    Error,
};
use std::cell::Cell;

thread_local! {
    /// The row `check` is at, until the others have tried its call.
    static UNTRIED: Cell<Option<&'static Row>> = const { Cell::new(None) };
}

pub struct Row {
    /// Name used by `check`; the operation, plus the case when one operation has several.
    pub case: &'static str,
    /// Every confirmation of the call, in order: request method and grade.
    pub asks: &'static [(&'static str, Assurance)],
}

const fn row(case: &'static str, asks: &'static [(&'static str, Assurance)]) -> Row {
    Row { case, asks }
}

pub const TABLE: &[Row] = &[
    // Repository: the first remote is an outside destination; the first checkout is layout.
    row("repo.init remote", &[("repo.init", Owner)]),
    row(
        "repo.join",
        &[("repo.join", Owner), ("repo.join", Presence)],
    ),
    row("repo.remote", &[("repo.remote", Owner)]),
    // Device trust, pairing, recipients and recovery decide where ciphertext can be read.
    row("device.setup", &[("device.setup", Owner)]),
    row("recovery.create", &[("recovery.create", Owner)]),
    row("device.request", &[("device.request", Owner)]),
    row("device.approve", &[("device.approve", Owner)]),
    row(
        "device.confirm_recipient",
        &[("device.confirm_recipient", Owner)],
    ),
    row("device.revoke", &[("device.revoke", Owner)]),
    // Secrets: values, their recipients, their destinations.
    row("secret.set", &[("secret.set", Owner)]),
    row("secret.publish", &[("secret.publish", Owner)]),
    row("secret.forget", &[("secret.forget", Owner)]),
    row("secret.grant", &[("secret.grant", Owner)]),
    row("secret.grant_again", &[("secret.grant_again", Owner)]),
    row("secret.revoke", &[("secret.revoke", Owner)]),
    row("library.encrypt", &[("library.encrypt", Owner)]),
    // Native configuration changing hands.
    row("import.batch_commit mcp", &[("import.batch_commit", Owner)]),
    // One source: only plain text is imported this way, anything with an effect is refused.
    row("import.commit", &[]),
    row("local.takeover", &[("local.takeover", Owner)]),
    row("local.takeover_revert", &[("local.takeover_revert", Owner)]),
    // Taking back an interrupted write is graded by what it puts back.
    row("local.recover text", &[("local.recover", Presence)]),
    row("local.recover script", &[("local.recover", Owner)]),
    // `plan` and `keep` choose what is confirmed, never how.
    row(
        "local.takeover_revert keep",
        &[("local.takeover_revert", Owner)],
    ),
    row(
        "local.takeover_revert restore",
        &[("local.takeover_revert", Owner)],
    ),
    // Writing a layout and taking it back are graded by what they do to the native files.
    // The first one of a landing starts the automatic writes there: that alone is confirmed.
    row("local.apply first", &[("local.apply", Presence)]),
    row("local.apply text", &[]),
    row("local.apply mcp and script", &[("local.apply", Owner)]),
    row("local.rollback text", &[]),
    // Taking a first apply away only removes code and connections; giving an earlier script
    // back writes one.
    row("local.rollback remove", &[("local.rollback", Presence)]),
    row("local.rollback script", &[("local.rollback", Owner)]),
    // A connection that is not there now is a new one.
    row("local.rollback mcp", &[("local.rollback", Owner)]),
    // Incoming changes held for review: accepting code needs the owner, holding it does not.
    row("sync.decide accept script", &[("sync.decide", Owner)]),
    row("sync.decide defer", &[("sync.decide", Presence)]),
    row("sync.decide revoke", &[("sync.decide", Presence)]),
    // Undoing puts older content back: graded by that content, nothing asked for plain text.
    row("sync.undo_apply text", &[]),
    row("sync.undo_apply script", &[("sync.undo_apply", Owner)]),
    row("sync.undo_apply mcp", &[("sync.undo_apply", Owner)]),
    // Sync housekeeping on this machine and the repository.
    row("sync.unpin", &[("sync.unpin", Presence)]),
    row("sync.acknowledge", &[("sync.acknowledge", Presence)]),
    row("sync.resolve", &[("sync.resolve", Presence)]),
    row("sync.repair", &[("sync.repair", Presence)]),
    row("sync.repair give up", &[("sync.repair", Presence)]),
    // Accepts that the remote went back, or sends to it once more.
    row("sync.repair give up taken back", &[("sync.repair", Owner)]),
    row("sync.repair publish again", &[("sync.repair", Owner)]),
    // Takes the devices this machine approved from the library's list.
    row("sync.repair rebuild record", &[("sync.repair", Owner)]),
    row("sync.rebuild", &[("sync.rebuild", Presence)]),
    row(
        "sync.remove_path_backup",
        &[("sync.remove_path_backup", Presence)],
    ),
    // Hand edits: restoring an MCP connection needs the owner; text and unmanaging do not.
    row("local.reclaim restore mcp", &[("local.reclaim", Owner)]),
    row("local.reclaim restore text", &[("local.reclaim", Presence)]),
    row("local.reclaim unmanage", &[("local.reclaim", Presence)]),
    row("layout.select", &[("layout.select", Presence)]),
    row("layout.set_vars", &[("layout.set_vars", Presence)]),
    // Library edits: code and connections need the owner wherever they are used; removals,
    // ID changes and bindings need the person's presence; plain text asks nothing.
    row("library.write mcp", &[("library.write", Owner)]),
    row("library.write script", &[("library.write", Owner)]),
    row("library.write layout", &[("library.write", Presence)]),
    // One text file of a skill gets another name, or goes.
    row("library.write rename", &[("library.write", Presence)]),
    row("library.delete", &[("library.delete", Presence)]),
    row("library.delete file", &[("library.delete", Presence)]),
    row("library.delete script", &[("library.delete", Owner)]),
    row("library.rename_id", &[("library.rename_id", Presence)]),
    // Somebody else's skills come in only when the person says so, even if they are only words.
    row("vendor.add text", &[("vendor.add", Presence)]),
    row("vendor.add script", &[("vendor.add", Owner)]),
    // A third-party snapshot is replaced only when the person says so, even if only words change.
    row("vendor.update text", &[("vendor.update", Presence)]),
    row("vendor.update script", &[("vendor.update", Owner)]),
];

/// Runs `call` and checks it asked exactly the confirmations of row `case`, and that macOS was
/// asked once per Owner confirmation, naming that operation.
pub fn check<T>(case: &str, call: impl FnOnce() -> T) -> T {
    let row = TABLE
        .iter()
        .find(|r| r.case == case)
        .unwrap_or_else(|| panic!("no grade row {case}"));
    take_approved();
    take_shown();
    UNTRIED.set((!row.asks.is_empty()).then_some(row));
    let out = call();
    assert!(
        UNTRIED.take().is_none(),
        "{case}: the helper that calls the service does not use `nobody_else`"
    );
    let asked = take_approved();
    let expected: Vec<(String, Assurance)> =
        row.asks.iter().map(|(m, a)| (m.to_string(), *a)).collect();
    assert_eq!(asked, expected, "{case}: confirmations and grades");
    let shown = take_shown();
    let owners: Vec<&str> = row
        .asks
        .iter()
        .filter(|(_, a)| *a == Owner)
        .map(|(m, _)| *m)
        .collect();
    assert_eq!(shown.len(), owners.len(), "{case}: macOS dialogs {shown:?}");
    for (reason, method) in shown.iter().zip(owners) {
        assert!(
            reason.starts_with(&format!("确认「{}」（确认码 ", catalog::title(method))),
            "{case}: {reason}"
        );
    }
    out
}

/// Called by the helper through which a test calls the service, with that call. Inside `check`
/// it is made by everybody who cannot confirm, with every permission there is.
pub fn nobody_else<T: std::fmt::Debug>(call: impl Fn(&Caller) -> Result<T, Error>) {
    let Some(row) = UNTRIED.take() else {
        return;
    };
    let others = [
        ("web", Caller::web(Policy::FULL)),
        ("mcp", Caller::mcp(Policy::FULL)),
        ("background", Caller::background(Policy::FULL)),
        ("script", Caller::cli_batch(Policy::FULL)),
    ];
    let answers: std::collections::BTreeMap<_, _> = others
        .iter()
        .map(|(name, caller)| match call(caller) {
            Ok(done) => panic!("{}: {name} did it: {done:?}", row.case),
            Err(e) => (*name, e.code),
        })
        .collect();
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let dir = dir.with_file_name("acceptance/m1/alone");
    std::fs::create_dir_all(&dir).unwrap();
    let record = serde_json::json!({"case": row.case, "method": row.asks[0].0, "answers": answers});
    std::fs::write(
        dir.join(format!("{}.json", row.case.replace(' ', "-"))),
        format!("{record:#}\n"),
    )
    .unwrap();
    for (name, code) in &answers {
        assert_eq!(code, "needs_local_confirmation", "{}: {name}", row.case);
    }
    assert!(take_approved().is_empty() && take_shown().is_empty());
}
