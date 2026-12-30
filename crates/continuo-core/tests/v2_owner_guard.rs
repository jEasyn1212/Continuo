//! Review B M3, "no back door": the macOS device-owner verification has a test double, and
//! this checks that no shipped build can contain it or switch the verification off.
//!
//! * `test-owner-auth` is defined by `continuo-core` alone, enabled by nothing by default, and
//!   requested only from `[dev-dependencies]`, so `cargo build` and the App bundle never
//!   resolve it (Cargo's feature resolver 2 does not unify dev-dependency features into
//!   ordinary builds).
//! * A release build with it does not compile (`compile_error!` keyed on `debug_assertions`,
//!   and no profile turns debug assertions on for release).
//! * The double and its `CONTINUO_TEST_OWNER_AUTH` exist only behind
//!   `cfg(any(test, feature = "test-owner-auth"))`, and nothing else in the product reads an
//!   environment variable, configuration key or argument that reaches the verification.
//!
//! * The double passes one scripted verification at a time; it has no process-wide "pass"
//!   that would hide how an operation is graded, and every row of the operation × grade table
//!   (`tests/grades`) is checked by a real call somewhere (recheck F3).
//!
//! `cargo check --release -p continuo-core --features test-owner-auth` failing is the manual
//! counterpart (tests do not run Cargo).
mod grades;
use std::{fs, path::PathBuf};

const FEATURE: &str = "test-owner-auth";
const GATE: &str = r#"#[cfg(any(test, feature = "test-owner-auth"))]"#;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn manifest(path: &str) -> toml::Table {
    let text = fs::read_to_string(root().join(path)).unwrap();
    toml::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Every place in a dependency table that requests `FEATURE`.
fn requests(deps: Option<&toml::Value>) -> Vec<String> {
    let Some(deps) = deps.and_then(toml::Value::as_table) else {
        return Vec::new();
    };
    deps.iter()
        .filter(|(_, spec)| {
            spec.get("features")
                .and_then(toml::Value::as_array)
                .is_some_and(|f| f.iter().any(|v| v.as_str() == Some(FEATURE)))
        })
        .map(|(name, _)| name.clone())
        .collect()
}

#[test]
fn only_dev_dependencies_enable_the_test_double() {
    let manifests = [
        "Cargo.toml",
        "crates/continuo-core/Cargo.toml",
        "crates/continuo-cli/Cargo.toml",
        "apps/desktop/src-tauri/Cargo.toml",
    ];
    let workspace = manifest("Cargo.toml");
    assert_eq!(workspace["workspace"]["resolver"].as_str(), Some("2"));
    for path in manifests {
        let m = manifest(path);
        let mut normal = requests(m.get("dependencies"));
        normal.extend(requests(m.get("build-dependencies")));
        normal.extend(requests(
            m.get("workspace").and_then(|w| w.get("dependencies")),
        ));
        if let Some(targets) = m.get("target").and_then(toml::Value::as_table) {
            for spec in targets.values() {
                normal.extend(requests(spec.get("dependencies")));
                normal.extend(requests(spec.get("build-dependencies")));
            }
        }
        assert!(normal.is_empty(), "{path}: {normal:?} enable {FEATURE}");
        // No other feature of any package turns it on, and nothing is on by default.
        if let Some(features) = m.get("features").and_then(toml::Value::as_table) {
            for (name, enables) in features {
                let enables: Vec<&str> = enables
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(toml::Value::as_str)
                    .collect();
                assert!(
                    !enables.iter().any(|e| e.contains(FEATURE)),
                    "{path}: feature {name} enables {FEATURE}"
                );
                if name == FEATURE {
                    assert_eq!(path, "crates/continuo-core/Cargo.toml");
                    assert!(enables.is_empty(), "{FEATURE} pulls in nothing");
                }
            }
            if path == "crates/continuo-core/Cargo.toml" {
                assert!(!features.contains_key("default"), "no default features");
            }
        }
        // Release profiles keep debug assertions off, which the release guard relies on.
        if let Some(profiles) = m.get("profile").and_then(toml::Value::as_table) {
            for (name, profile) in profiles {
                assert_ne!(
                    profile
                        .get("debug-assertions")
                        .and_then(toml::Value::as_bool),
                    Some(true),
                    "{path}: profile {name} enables debug assertions"
                );
            }
        }
    }
    // The dev-dependencies that do request it.
    for path in [
        "crates/continuo-core/Cargo.toml",
        "crates/continuo-cli/Cargo.toml",
        "apps/desktop/src-tauri/Cargo.toml",
    ] {
        let dev = requests(manifest(path).get("dev-dependencies"));
        assert_eq!(dev, ["continuo-core"], "{path}");
    }
}

#[test]
fn the_double_is_gated_and_release_builds_refuse_it() {
    let owner =
        fs::read_to_string(root().join("crates/continuo-core/src/v2/contract/owner.rs")).unwrap();
    assert!(owner.contains(
        "#[cfg(all(feature = \"test-owner-auth\", not(debug_assertions)))]\ncompile_error!("
    ));
    // The real verification is the only `evaluate` outside the gate ...
    let real = "#[cfg(not(any(test, feature = \"test-owner-auth\")))]";
    let evaluate =
        "fn evaluate(reason: &str, show: &mut dyn FnMut() -> Result<()>) -> Result<Outcome>";
    assert!(owner.contains(&format!(
        "{real}\n{evaluate} {{\n    system(reason, show)\n}}"
    )));
    assert!(owner.contains(&format!(
        "{GATE}\n{evaluate} {{\n    testing::evaluate(reason, show)\n}}"
    )));
    // ... it counts for the account, never for the HOME somebody sets ...
    assert!(owner.contains(&format!(
        "{real}\nfn attempts() -> Result<Option<Attempts>> {{\n    let guard = super::paths::account_home()"
    )));
    // ... and right before the dialog appears, in the only place that shows one.
    let (before, dialog) = owner.split_once("    show()?;\n").unwrap();
    assert!(!before.contains("evaluatePolicy_localizedReason_reply("));
    assert_eq!(
        dialog
            .matches("evaluatePolicy_localizedReason_reply(")
            .count(),
        1
    );
    // ... and the double, including its environment variable, sits inside it.
    let gate = owner.find(&format!("{GATE}\npub mod testing {{")).unwrap();
    let env = owner
        .find("std::env::var(\"CONTINUO_TEST_OWNER_AUTH\")")
        .unwrap();
    assert!(env > gate);
    assert_eq!(owner.matches("std::env::").count(), 1);
    // Nothing passes for a whole process or thread: no default to flip, only a queue.
    let testing = &owner[gate..];
    for forbidden in ["set_default", "Atomic", "static DEFAULT"] {
        assert!(!testing.contains(forbidden), "the double has {forbidden}");
    }
}

/// A path is a source for tests alone (`test-mirror`): only `[dev-dependencies]` ask for it, a
/// release build with it does not compile, and nothing else names the protocol of paths.
#[test]
fn only_tests_fetch_a_skill_from_a_path() {
    let fetch =
        fs::read_to_string(root().join("crates/continuo-core/src/v2/vendor/fetch.rs")).unwrap();
    let product = fetch.split("#[cfg(test)]\nmod tests {").next().unwrap();
    assert!(product.contains(
        "#[cfg(not(any(test, feature = \"test-mirror\")))]\nconst PROTOCOLS: &str = \"https:ssh\";"
    ));
    assert!(product.contains(
        "#[cfg(any(test, feature = \"test-mirror\"))]\nconst PROTOCOLS: &str = \"file:https:ssh\";"
    ));
    assert_eq!(product.matches("\"file:").count(), 1);
    assert!(product.contains(
        "#[cfg(all(feature = \"test-mirror\", not(debug_assertions)))]\ncompile_error!("
    ));
    for path in [
        "Cargo.toml",
        "crates/continuo-core/Cargo.toml",
        "crates/continuo-cli/Cargo.toml",
        "apps/desktop/src-tauri/Cargo.toml",
    ] {
        let mut manifest = manifest(path);
        let tests = manifest.remove("dev-dependencies");
        if let Some(features) = manifest.get_mut("features").and_then(|f| f.as_table_mut()) {
            let own = features.remove("test-mirror");
            assert_eq!(own.is_some(), path == "crates/continuo-core/Cargo.toml");
        }
        assert!(!format!("{manifest:?}").contains("test-mirror"), "{path}");
        let asked = tests.is_some_and(|t| format!("{t:?}").contains("test-mirror"));
        assert_eq!(asked, path == "crates/continuo-core/Cargo.toml", "{path}");
    }
}

/// Operations that always ask on this machine but have no handler yet. Each needs a grade row
/// when it lands (review B M3 recheck 2, N3).
const NOT_YET: &[&str] = &["adapter.install", "adapter.trust", "merge_driver.register"];

#[test]
fn every_operation_that_always_asks_has_a_grade() {
    use continuo_core::v2::{
        contract::{catalog, Confirm},
        service::Service,
    };
    for op in catalog().iter().filter(|o| o.confirm == Confirm::Always) {
        let graded = grades::TABLE
            .iter()
            .any(|r| r.asks.iter().any(|(method, _)| *method == op.method));
        let waiting = NOT_YET.contains(&op.method);
        assert_eq!(Service::implemented(op.method), !waiting, "{}", op.method);
        assert_eq!(graded, !waiting, "{} needs a grade row", op.method);
    }
}

#[test]
fn every_grade_row_is_checked_by_a_real_call() {
    let mut checked = std::collections::BTreeSet::new();
    let dir = root().join("crates/continuo-core/tests");
    let list = |dir: PathBuf| fs::read_dir(dir).unwrap().map(|e| e.unwrap().path());
    // Test files, and the modules some of them keep in a directory of their own.
    let files = list(dir).flat_map(|path| match path.is_dir() {
        true => list(path).collect(),
        false => vec![path],
    });
    for path in files {
        // This file names the call too, in the loop below.
        if path.extension().is_none_or(|e| e != "rs") || path.ends_with("v2_owner_guard.rs") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        for call in text.split("grades::check(").skip(1) {
            let Some(literal) = call.trim_start().strip_prefix('"') else {
                panic!("{}: name the row literally", path.display());
            };
            checked.insert(literal[..literal.find('"').unwrap()].to_owned());
        }
    }
    let rows: std::collections::BTreeSet<String> =
        grades::TABLE.iter().map(|r| r.case.to_owned()).collect();
    assert_eq!(checked, rows);
    for required in [
        "secret.grant",
        "local.takeover_revert",
        "local.takeover_revert keep",
        "local.takeover_revert restore",
        "local.apply mcp and script",
        "local.rollback script",
        "local.rollback remove",
        "sync.decide accept script",
        "sync.decide defer",
        "sync.decide revoke",
        "secret.set",
        "secret.publish",
        "secret.forget",
        "device.setup",
        "device.request",
        "device.approve",
        "device.confirm_recipient",
        "device.revoke",
        "recovery.create",
        "library.encrypt",
        "local.reclaim restore mcp",
        "local.reclaim unmanage",
        "repo.init remote",
        "repo.join",
        "import.commit",
        "sync.undo_apply script",
        "sync.undo_apply mcp",
        "library.write mcp",
        "library.write script",
        "library.write layout",
        "library.delete",
        "library.rename_id",
    ] {
        assert!(rows.contains(required), "{required}");
    }
    let join = grades::TABLE
        .iter()
        .find(|r| r.case == "repo.join")
        .unwrap();
    assert_eq!(join.asks.len(), 2, "repo.join is confirmed in two steps");
}

#[test]
fn nothing_else_can_reach_or_skip_the_verification() {
    let mut sources = Vec::new();
    for dir in [
        "crates/continuo-core/src",
        "crates/continuo-cli/src",
        "apps/desktop/src-tauri/src",
    ] {
        collect(&root().join(dir), &mut sources);
    }
    let owner = root().join("crates/continuo-core/src/v2/contract/owner.rs");
    let confirm = root().join("crates/continuo-core/src/v2/contract/confirm.rs");
    assert!(sources.contains(&owner) && sources.contains(&confirm));
    for file in sources.iter().filter(|f| **f != owner) {
        let text = fs::read_to_string(file).unwrap();
        // Unit-test modules (`tests.rs` behind `#[cfg(test)]`, or an inline `mod tests`) may
        // script the double; product code may not name it at all.
        let product = if file.ends_with("tests.rs") {
            ""
        } else {
            text.split("#[cfg(test)]\nmod tests {").next().unwrap()
        };
        for forbidden in ["CONTINUO_TEST_OWNER_AUTH", FEATURE, "owner::testing"] {
            assert!(
                !product.contains(forbidden),
                "{} names {forbidden}",
                file.display()
            );
        }
        assert!(
            *file == confirm || !text.contains("owner::verify"),
            "{} calls the verification",
            file.display()
        );
    }
    for file in sources.iter().filter(|f| f.ends_with("tests.rs")) {
        let parent = file.parent().unwrap().join("mod.rs");
        let declared = fs::read_to_string(&parent).unwrap_or_default();
        assert!(
            declared.contains("#[cfg(all(test, unix))]\nmod tests;")
                || declared.contains("#[cfg(test)]\nmod tests;"),
            "{} is not test-only",
            file.display()
        );
    }
    // `authorize` is the one caller, for every approval whose effects need the owner.
    let text = fs::read_to_string(&confirm).unwrap();
    assert!(text.contains(
        "if request.assurance == Assurance::Owner {\n                owner::verify(&request)?;\n            }"
    ));
}

fn collect(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path.canonicalize().unwrap());
        }
    }
}
