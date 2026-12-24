//! What a case compared, kept for the acceptance table in a form a program can read.
use continuo_core::{v2::contract::sha256_hex, Error, Result};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, os::unix::fs::PermissionsExt, path::Path};

#[derive(Clone, PartialEq, Eq)]
pub enum Node {
    File(Vec<u8>, u32),
    Link(String),
    Dir(u32),
}
pub type Tree = BTreeMap<String, Node>;

impl Node {
    fn record(node: Option<&Node>) -> Value {
        match node {
            None => Value::Null,
            Some(Node::File(bytes, mode)) => {
                json!({"sha256": sha256_hex(bytes), "mode": format!("{mode:o}")})
            }
            Some(Node::Link(to)) => json!({ "link": to }),
            Some(Node::Dir(mode)) => json!({"directory": format!("{mode:o}")}),
        }
    }
    pub fn text(node: Option<&Node>) -> String {
        match node {
            Some(Node::File(bytes, mode)) => {
                format!("({mode:o})\n{}", String::from_utf8_lossy(bytes))
            }
            other => Node::record(other).to_string(),
        }
    }
}

/// A link is recorded with where it leads and, below its own path, what is read through it.
pub fn walk(home: &Path, path: &Path, tree: &mut Tree) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    let name = format!("~/{}", path.strip_prefix(home).unwrap().display());
    let mode = meta.permissions().mode() & 0o7777;
    if meta.is_symlink() {
        let to = fs::read_link(path).unwrap();
        let to = to.to_str().unwrap().replace(home.to_str().unwrap(), "~");
        tree.insert(name.clone(), Node::Link(to));
    } else if meta.is_dir() {
        tree.insert(name.clone(), Node::Dir(mode));
    }
    if path.is_dir() {
        // A folder closed to everybody is only that; its mode is on record.
        if mode == 0 {
            return;
        }
        for entry in fs::read_dir(path).unwrap() {
            walk(home, &entry.unwrap().path(), tree);
        }
    } else if !meta.is_symlink() {
        // So is a file, which is what a write cut short leaves behind.
        let bytes = match mode {
            0 => format!("closed, {} bytes", meta.len()).into_bytes(),
            _ => fs::read(path).unwrap(),
        };
        tree.insert(name, Node::File(bytes, mode));
    }
}

/// What differs, by path.
pub fn changed(before: &Tree, after: &Tree) -> Vec<String> {
    let mut paths: Vec<_> = before
        .keys()
        .chain(after.keys())
        .filter(|path| before.get(*path) != after.get(*path))
        .cloned()
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// `tree` and the folders that were made on the way to a file taken back since. They stay, empty:
/// the agent or the person may keep something of their own there.
pub fn and_empty(tree: &Tree, folders: &[&str]) -> Tree {
    let made = folders.iter().map(|f| (format!("~/{f}"), Node::Dir(0o700)));
    tree.clone().into_iter().chain(made).collect()
}

/// The record of one case, written when it ends, however it ends.
pub struct Case {
    id: &'static str,
    steps: Vec<Value>,
}

impl Case {
    pub fn new(id: &'static str) -> Self {
        Self { id, steps: vec![] }
    }

    /// The whole tree is what was expected, nothing more and nothing less.
    pub fn tree(&mut self, step: &str, expected: &Tree, actual: &Tree) {
        println!("{}: {step}", self.id);
        let differences = changed(expected, actual);
        let mut paths: Vec<_> = expected.keys().chain(actual.keys()).collect();
        paths.sort();
        paths.dedup();
        let files: Vec<_> = paths
            .into_iter()
            .map(|path| {
                json!({
                    "path": path,
                    "expected": Node::record(expected.get(path)),
                    "actual": Node::record(actual.get(path)),
                })
            })
            .collect();
        self.steps
            .push(json!({"step": step, "files": files, "differences": differences.len()}));
        for path in &differences {
            eprintln!(
                "{step}: {path}\n--- expected\n{}\n--- actual\n{}",
                Node::text(expected.get(path)),
                Node::text(actual.get(path))
            );
        }
        assert!(differences.is_empty(), "{step}: {differences:?}");
    }

    /// Any other fact: counts, receipts, codes.
    pub fn fact(&mut self, step: &str, expected: Value, actual: Value) {
        let differences = usize::from(expected != actual);
        self.steps.push(
            json!({"step": step, "expected": expected, "actual": actual, "differences": differences}),
        );
        assert_eq!(actual, expected, "{step}");
    }

    /// What was written left a receipt; which one differs with every run.
    pub fn receipt(&mut self, step: &str, id: &Value) {
        assert!(id.as_str().is_some_and(|id| !id.is_empty()), "{step}: {id}");
        self.steps
            .push(json!({"step": step, "receipt": id, "differences": 0}));
    }

    /// A call that has to be refused, and why.
    pub fn refused(&mut self, step: &str, code: &str, result: Result<Value>) -> Error {
        let error = match result {
            Err(error) => error,
            Ok(value) => panic!("{step} was not refused: {value}"),
        };
        self.fact(
            step,
            json!({ "error": code }),
            json!({ "error": error.code }),
        );
        error
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).with_file_name("acceptance/m1");
        let differences = self.steps.iter().filter_map(|s| s["differences"].as_u64());
        // Never a second panic: this also runs while a failed case unwinds.
        let head = std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output();
        let head = head.map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned());
        let record = json!({
            "id": self.id,
            "commit": head.unwrap_or_default(),
            "ok": !std::thread::panicking(),
            "differences": differences.sum::<u64>(),
            "steps": self.steps,
        });
        let _ = fs::create_dir_all(&dir);
        let text = serde_json::to_string_pretty(&record).unwrap_or_default();
        let _ = fs::write(dir.join(format!("{}.json", self.id)), text + "\n");
    }
}
