//! What leaves this machine when a skill is fetched, with the Git settings of a person: their
//! own `ssh` signs in, and nothing else goes along. Temporary HOME; a script stands in for `ssh`
//! and answers from a local repository.
#![cfg(unix)]

use serde_json::Value;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::TempDir;

struct Desk {
    _tmp: TempDir,
    root: PathBuf,
    home: PathBuf,
}

impl Desk {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("home");
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::write(home.join(".claude/CLAUDE.md"), "Press the sheets.\n").unwrap();
        let desk = Self {
            _tmp: tmp,
            root,
            home,
        };
        desk.put(
            "home/.local/lib/node_modules/@anthropic-ai/claude-code/package.json",
            r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#,
        );
        desk.ok(&["init", "--repo", "~/library", "--device", "paper-desk"]);
        let from = ["import", "--agent", "claude-code", "--root", "~/.claude"];
        let seen = desk.ok(&[&from[..], &["--preview"]].concat());
        let digest = seen["digest"].as_str().unwrap();
        desk.ok(&[&from[..], &["--digest", digest]].concat());
        desk
    }

    fn put(&self, path: &str, text: &str) -> PathBuf {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn command(&self, program: &str, dir: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(dir)
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("GIT_ASKPASS", "/usr/bin/true")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::null());
        command
    }

    fn git(&self, dir: &str, args: &[&str]) {
        let own = [
            "-c",
            "user.name=Paper",
            "-c",
            "user.email=paper@example.invalid",
        ];
        let out = self
            .command("git", &self.root.join(dir))
            .args(own)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Value {
        let out = self
            .command(env!("CARGO_BIN_EXE_continuo"), &self.home)
            .args(args)
            .envs(env.iter().copied())
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{args:?}: {e} {out:?}"))
    }

    fn ok(&self, args: &[&str]) -> Value {
        let said = self.run(args, &[]);
        assert_eq!(said["ok"], true, "{args:?}: {said}");
        said["data"].clone()
    }
}

#[test]
fn the_ssh_of_the_person_signs_in_and_forwards_nothing() {
    let desk = Desk::new();
    for dir in ["author", "server/art/paper-kit.git"] {
        fs::create_dir_all(desk.root.join(dir)).unwrap();
    }
    let init = ["init", "--quiet", "--template=", "--initial-branch=main"];
    desk.git(
        "server/art/paper-kit.git",
        &[&init[..], &["--bare"]].concat(),
    );
    desk.git("author", &init);
    desk.put(
        "author/skills/fold/SKILL.md",
        "---\nname: fold\ndescription: Folds paper.\n---\nFold twice.\n",
    );
    desk.git("author", &["add", "--", "."]);
    desk.git("author", &["commit", "--quiet", "-m", "first"]);
    desk.git(
        "author",
        &[
            "push",
            "--quiet",
            "../server/art/paper-kit.git",
            "HEAD:main",
        ],
    );
    // What came in, a line each time, and then the command of the last argument, as a server.
    let server = desk.root.join("server");
    let log = desk.root.join("ssh.log");
    let ssh = desk.put(
        "bin/ssh",
        &format!(
            "#!/bin/sh\nprintf '%s ' \"$@\" >> '{}'\necho >> '{}'\nfor last; do :; done\ncd '{}' && exec sh -c \"$last\"\n",
            log.display(),
            log.display(),
            server.display()
        ),
    );
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o755)).unwrap();
    let own = format!("{} -i ~/.ssh/work -o ForwardAgent=yes", ssh.display());
    let look = ["vendor", "add", "git@source.invalid:art/paper-kit.git"];

    let from_config = || {
        desk.put(
            "home/.gitconfig",
            &format!("[core]\n\tsshCommand = {own}\n"),
        )
    };
    let from_nowhere = || desk.put("home/.gitconfig", "");
    for (settings, env) in [
        (&from_config as &dyn Fn() -> PathBuf, vec![]),
        (&from_nowhere, vec![("GIT_SSH_COMMAND", own.as_str())]),
    ] {
        settings();
        let _ = fs::remove_file(&log);
        let said = desk.run(&look, &env);
        assert_eq!(said["ok"], true, "{said}");
        assert_eq!(said["data"]["skills"][0]["name"], "fold", "{said}");
        let asked = fs::read_to_string(&log).unwrap();
        assert!(!asked.is_empty());
        for line in asked.lines() {
            // The first value of a setting is the one ssh takes: these have to come before the
            // person's own, which still say which key signs in.
            let at = |text: &str| {
                line.find(text)
                    .unwrap_or_else(|| panic!("{text} in {line}"))
            };
            let own = at("-i ").min(at("ForwardAgent=yes"));
            for forced in [
                "ForwardAgent=no",
                "ClearAllForwardings=yes",
                "BatchMode=yes",
            ] {
                assert!(at(&format!("-o {forced}")) < own, "{line}");
            }
        }
    }
}
