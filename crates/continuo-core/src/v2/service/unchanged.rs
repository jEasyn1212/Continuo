//! Whether anything changed since a round last found everything in order.
//!
//! A round that brings nothing new (the remote, the trusted baseline and `main` are one commit)
//! would check the same files of the same commit again. It may leave that out only when all
//! that those checks depend on is still the same, down to the byte:
//!
//! - the commit, and the library and remote it was approved for;
//! - the rules, which are part of this program: another build is another set of rules;
//! - everything this machine keeps about the library: the layout and the choices in `local.toml`
//!   and `programs.toml`, recipients, grants, the remote record, what is live or waits for a
//!   decision (the effective ledger), and any trace of an operation (`state/`).
//!
//! The files are compared by identity, size and times, so writing the same bytes again counts
//! as a change, too. Whatever cannot be determined is a change: the round then checks
//! everything. What the agents have on disk is no part of this; every round looks at it.
use super::{state::write_private, Ctx};
use crate::{
    v2::{
        contract::{digest_json, TxLock},
        effective::status::Status,
    },
    Result,
};
use serde_json::json;
use std::{
    fs::{self, Metadata},
    path::{Path, PathBuf},
};

/// More files than this machine's state ever has; reading on would cost more than the checks.
const FILES: usize = 20_000;

/// The digest of all of the above at one moment.
pub(super) struct Unchanged(String);

impl Unchanged {
    /// `None`: it cannot be told. Call it with the transaction lock held, after recovery.
    pub fn now(ctx: &Ctx, commit: &str) -> Result<Option<Self>> {
        let paths = ctx.env.paths();
        let mut status = Status::load(paths)?;
        // Every round moves these two; neither says anything about the library.
        status.fetched_at = None;
        status.last_remote_check = None;
        let Some(program) = program() else {
            return Ok(None);
        };
        // Git keeps its own refs and configuration there, which a round reads anew; the others
        // are only output and caches.
        let apart = [
            paths.staging(),
            paths.out(),
            paths.vendor_cache(),
            paths.state().join("effective/status.json"),
            file(ctx),
        ];
        let Some(files) = files(paths.config_dir(), &apart) else {
            return Ok(None);
        };
        let roots = [ctx.env.home(), paths.config_dir()];
        let physical = roots.map(|r| fs::canonicalize(r).ok());
        digest_json(&(commit, program, roots, physical, status, files)).map(|d| Some(Self(d)))
    }

    pub fn recorded(&self, ctx: &Ctx) -> bool {
        super::state::read_state(ctx.env, &file(ctx))
            .is_ok_and(|text| text.as_deref() == Some(self.text().as_str()))
    }

    /// Everything was found in order under `lock`, and this is how it was. Without the record
    /// the next round only does more, so failing to write it stops nothing.
    pub fn record(&self, ctx: &Ctx, _: &TxLock) {
        let _ = write_private(ctx.env, &file(ctx), &self.text());
    }

    fn text(&self) -> String {
        json!({"format": 1, "digest": self.0}).to_string()
    }
}

fn file(ctx: &Ctx) -> PathBuf {
    ctx.env.paths().state().join("checked.json")
}

/// This very build.
fn program() -> Option<Vec<String>> {
    let path = std::env::current_exe().ok()?;
    let meta = fs::metadata(&path).ok()?;
    Some(vec![path.to_str()?.to_owned(), identity(&meta)?])
}

#[cfg(unix)]
fn identity(meta: &Metadata) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    Some(format!(
        "{} {} {:o} {} {}.{} {}.{}",
        meta.dev(),
        meta.ino(),
        meta.mode(),
        meta.len(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
    ))
}

#[cfg(not(unix))]
fn identity(_: &Metadata) -> Option<String> {
    None
}

/// Every node below `root` with its identity, directories by name only.
fn files(root: &Path, apart: &[PathBuf]) -> Option<Vec<(String, Option<String>)>> {
    let mut found = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).ok()? {
            let path = entry.ok()?.path();
            if apart.contains(&path) {
                continue;
            }
            if found.len() == FILES {
                return None;
            }
            let name = path.strip_prefix(root).ok()?.to_str()?.to_owned();
            let meta = fs::symlink_metadata(&path).ok()?;
            if meta.is_symlink() {
                // What it points to may change without a trace here.
                return None;
            }
            if meta.is_dir() {
                found.push((name, None));
                dirs.push(path);
            } else {
                found.push((name, Some(identity(&meta)?)));
            }
        }
    }
    found.sort_unstable();
    Some(found)
}

#[cfg(all(test, unix))]
mod tests {
    use crate::v2::{
        contract::{
            owner::testing::approve, Caller, ConfirmationRequest, Decision, LegacyDirs,
            LocalConfirmer, Policy,
        },
        git::{control::Git, scan::TREES},
        service::{Service, ServiceEnv},
    };
    use serde_json::{json, Value};
    use std::{fs, path::PathBuf};

    struct Yes;
    impl LocalConfirmer for Yes {
        fn confirm(&self, request: &ConfirmationRequest) -> Decision {
            approve(request)
        }
    }

    struct Lab {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        home: PathBuf,
        service: Service,
    }

    impl Lab {
        /// A library that was synchronized, on a machine with a fictional Claude Code setup.
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            let home = root.join("home");
            fs::create_dir_all(home.join(".claude")).unwrap();
            fs::write(home.join(".claude/CLAUDE.md"), "# Paper rules\n\nFold.\n").unwrap();
            let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
            let lab = Self {
                _tmp: tmp,
                root,
                home,
                service: Service::new(env),
            };
            lab.git(&[
                "init",
                "-q",
                "--bare",
                "--initial-branch=main",
                "origin.git",
            ]);
            lab.ok(
                "repo.init",
                json!({"repo":"~/library","device":"paper-desk"}),
            );
            let mut source = json!({"agent":"claude-code","root":"~/.claude"});
            source["preview"] = lab.ok("import.preview", source.clone())["digest"].clone();
            lab.ok("import.commit", source);
            lab.ok("repo.remote", json!({"remote":lab.root.join("origin.git")}));
            lab.ok("sync.run", json!({}));
            lab
        }

        fn git(&self, args: &[&str]) {
            Git::default().run(&self.root, args, None).unwrap();
        }

        fn ok(&self, method: &str, params: Value) -> Value {
            let caller = Caller::cli_interactive(Policy::FULL, Box::new(Yes));
            (self.service.call(&caller, method, params))
                .unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
        }

        fn config(&self, path: &str) -> PathBuf {
            self.home.join(".config/continuo").join(path)
        }

        /// Whether a round checked the library's files, and what it found.
        fn round(&self) -> (bool, Value) {
            let before = TREES.get();
            let value = self.ok("sync.run", json!({}));
            (TREES.get() > before, value)
        }

        /// Rounds until one had nothing to check.
        fn settle(&self) {
            assert!((0..3).any(|_| !self.round().0), "a round always checks");
        }
    }

    #[test]
    fn only_a_round_after_which_nothing_changed_is_shorter() {
        let lab = Lab::new();
        lab.settle();
        assert!(!lab.round().0);

        // Everything this machine keeps counts, whatever it says and even when rewritten as it
        // was. After a full check the next round is short again.
        for path in [
            "local.toml",
            "effective.json",
            "state/repo.toml",
            "state/remote.toml",
            "state/git/remote.json",
        ] {
            let bytes = fs::read(lab.config(path)).unwrap();
            fs::write(lab.config(path), bytes).unwrap();
            assert!(lab.round().0, "{path}");
            assert!(!lab.round().0, "{path}");
        }
        for path in ["programs.toml", "state/import/left", "state/secrets/left"] {
            fs::create_dir_all(lab.config(path).parent().unwrap()).unwrap();
            fs::write(lab.config(path), "").unwrap();
            assert!(lab.round().0, "{path}");
            assert!(!lab.round().0, "{path}");
            fs::remove_file(lab.config(path)).unwrap();
            assert!(lab.round().0, "{path} is gone");
            assert!(!lab.round().0);
        }
        // So do a remembered pause and a choice made through the service.
        let status = lab.config("state/effective/status.json");
        let mut said: Value = serde_json::from_slice(&fs::read(&status).unwrap()).unwrap();
        said["fetched_at"] = json!(1);
        fs::write(&status, said.to_string()).unwrap();
        assert!(!lab.round().0, "the time of the last fetch says nothing");
        said["disclosed"] = json!(!said["disclosed"].as_bool().unwrap_or(false));
        fs::write(&status, said.to_string()).unwrap();
        assert!(lab.round().0);

        // A record that is not exactly this machine's, is gone or cannot be read.
        lab.settle();
        let record = lab.config("state/checked.json");
        let mut said: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
        said["digest"] = json!("0".repeat(64));
        fs::write(&record, said.to_string()).unwrap();
        assert!(lab.round().0);
        fs::write(&record, [0xff]).unwrap();
        assert!(lab.round().0);
        fs::remove_file(&record).unwrap();
        assert!(lab.round().0);
        assert!(!lab.round().0);

        // What cannot be judged is never taken for unchanged.
        std::os::unix::fs::symlink("local.toml", lab.config("elsewhere")).unwrap();
        for _ in 0..3 {
            assert!(lab.round().0);
        }
        fs::remove_file(lab.config("elsewhere")).unwrap();
        lab.settle();
    }

    #[test]
    fn a_new_commit_on_either_side_is_checked() {
        let lab = Lab::new();
        lab.settle();
        let note = json!({"kind":"note","id":"mine","content":"mine\n"});
        lab.ok("library.write", note);
        let (checked, value) = lab.round();
        assert!(checked && value["pushed"] == json!(true), "{value}");
        lab.settle();

        lab.git(&["clone", "-q", "origin.git", "other"]);
        fs::write(lab.root.join("other/notes/theirs.md"), "theirs\n").unwrap();
        lab.git(&["-C", "other", "add", "notes"]);
        lab.git(&["-C", "other", "commit", "-qm", "note"]);
        lab.git(&["-C", "other", "push", "-q", "origin", "HEAD:main"]);
        let (checked, value) = lab.round();
        assert!(checked && value["remote"] == value["head"], "{value}");
        assert!(lab.home.join("library/notes/theirs.md").is_file());
        lab.settle();
    }

    /// The short round still looks at the agents' files, and at the library's own.
    #[test]
    fn a_short_round_still_finds_a_hand_edit() {
        let lab = Lab::new();
        lab.settle();
        let native = lab.home.join(".claude/CLAUDE.md");
        let edited = "# Paper rules\n\nTear.\n";
        fs::write(&native, edited).unwrap();
        let (checked, short) = lab.round();
        assert!(!checked);
        fs::remove_file(lab.config("state/checked.json")).unwrap();
        let (checked, full) = lab.round();
        assert!(checked);
        assert_eq!(short["apply"], full["apply"]);
        println!("{:#}", short["apply"]);
        assert_eq!(fs::read_to_string(&native).unwrap(), edited);
    }
}
