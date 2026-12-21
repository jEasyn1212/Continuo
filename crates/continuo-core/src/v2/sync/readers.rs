//! Readers of the active worktree that cannot be redirected to an approved copy.
//!
//! A stdio connection that hands its arguments to a shell or interpreter (`sh -c 'cd …; sh
//! run'`, `python -m skills.tool.server`, `node .`), sets a search path or loader option in its
//! environment (`PATH`, `PYTHONPATH`, `NODE_OPTIONS`, …) or names a working directory can load
//! any code of the library checkout. C3 binds a grant to the programs a connection names; code
//! loaded this way is not named, so C4 treats such a connection as reading every code path of
//! the active worktree: a code change holds the connection (with its credential) until
//! confirmed, and until then the worktree does not advance (review N1).
//!
//! The test is a whitelist (review B M5): a connection is only taken as loading nothing but
//! what it names when its program is a fixed absolute path (or a file of the bound skill copy
//! `${skill_dir:ID}`) that is not an interpreter or launcher, it names no working directory,
//! its environment sets no search path or loader option, and no argument or environment value
//! names a library path, an interpreter or a source file. Everything else is indirect.
use crate::v2::contract::ResolvedMcp;
use serde_json::Value;
use std::path::Path;

/// Interpreters, shells and launchers that run whatever their arguments name. Matching is by
/// base name, with or without a version suffix (`python3.12`, `pypy3`).
const INTERPRETERS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "fish",
    "csh",
    "tcsh",
    "busybox",
    "python",
    "pypy",
    "node",
    "nodejs",
    "deno",
    "bun",
    "bunx",
    "tsx",
    "ts-node",
    "ruby",
    "perl",
    "php",
    "lua",
    "luajit",
    "tclsh",
    "wish",
    "expect",
    "awk",
    "gawk",
    "rscript",
    "julia",
    "dotnet",
    "java",
    "kotlin",
    "scala",
    "groovy",
    "go",
    "cargo",
    "make",
    "just",
    "gradle",
    "gradlew",
    "mvn",
    "uv",
    "uvx",
    "pipx",
    "poetry",
    "pdm",
    "hatch",
    "npx",
    "pnpm",
    "pnpx",
    "yarn",
    "npm",
    "env",
    "exec",
    "xargs",
    "nohup",
    "timeout",
    "nice",
    "ionice",
    "time",
    "stdbuf",
    "setsid",
    "sudo",
    "doas",
    "su",
    "flock",
    "watch",
    "script",
    "caffeinate",
    "arch",
    "chroot",
    "taskset",
    "find",
    "ssh",
    "docker",
    "podman",
    "nerdctl",
    "kubectl",
    "pwsh",
    "powershell",
    "osascript",
    "gdb",
    "lldb",
    "strace",
    "valgrind",
];

/// Environment keys that load code without naming it, beyond the patterns in `loader_key`.
const LOADER_ENV: &[&str] = &[
    "PYTHONSTARTUP",
    "PYTHONHOME",
    "PYTHONUSERBASE",
    "RUBYGEMS_GEMDEPS",
    "BASH_ENV",
    "ENV",
    "ZDOTDIR",
];

fn basename(command: &str) -> &str {
    command.rsplit(['/', '\\']).next().unwrap_or(command)
}

fn interpreter(command: &str) -> bool {
    let name = basename(command).to_ascii_lowercase();
    let name = name.trim_end_matches(".exe");
    INTERPRETERS.iter().any(|i| {
        name == *i
            || name
                .strip_prefix(i)
                .is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'))
    })
}

/// `PATH` and every search path, loader option or preload: `*PATH`, `*OPTIONS`, `*PRELOAD`,
/// `*LIB`, `*OPT`, `DYLD_*`, `LD_*`, plus the named few.
fn loader_key(key: &str) -> bool {
    let k = key.to_ascii_uppercase();
    k.ends_with("PATH")
        || k.ends_with("OPTIONS")
        || k.ends_with("PRELOAD")
        || k.ends_with("LIB")
        || k.ends_with("OPT")
        || k.starts_with("DYLD_")
        || k.starts_with("LD_")
        || LOADER_ENV.contains(&k.as_str())
}

/// A value that may name something in the library checkout: a relative or home path, for an
/// argument also a file name with an extension (resolved against the library root), or
/// anything climbing out of a bound skill copy. Absolute paths outside it, URLs, numbers and
/// plain words do not.
fn library_path(value: &str, bare_files: bool) -> bool {
    let value = match value.split_once('=') {
        Some((flag, rest)) if flag.starts_with('-') => rest,
        _ => value,
    };
    if value.is_empty() || value.contains("://") {
        return false;
    }
    if value.split(['/', '\\']).any(|part| part == "..") {
        return true;
    }
    if let Some(rest) = value.strip_prefix("${skill_dir:") {
        return !rest.contains('}');
    }
    if value.starts_with('/') {
        return false;
    }
    if value.starts_with(['~', '.']) || value.contains(['/', '\\']) {
        return true;
    }
    bare_files
        && !value.starts_with('-')
        && value.parse::<f64>().is_err()
        && Path::new(value).extension().is_some()
}

/// The program is fixed: an absolute path, or a file inside the bound skill copy. A command
/// with whitespace, quotes or shell metacharacters is a command line, not one program: some
/// agents hand it to a shell, so it is indirect whatever it starts with (review B N1).
fn fixed_program(command: &str) -> bool {
    // `${skill_dir:ID}` is the one expansion a fixed program may carry.
    let program = match command.strip_prefix("${skill_dir:") {
        Some(rest) => match rest.split_once('}') {
            Some((id, path)) if path.starts_with('/') && !command_line(id) => path,
            _ => return false,
        },
        None if command.starts_with('/') => command,
        None => return false,
    };
    !command_line(program)
        && !program.split(['/', '\\']).any(|part| part == "..")
        && !interpreter(command)
}

/// Quotes and anything a shell expands or splits on.
const SHELL: &str = ";&|$`'\"<>()*?[]{}!\\";

/// Whitespace, control characters or a [`SHELL`] character.
fn command_line(text: &str) -> bool {
    text.chars()
        .any(|c| c.is_whitespace() || c.is_control() || SHELL.contains(c))
}

/// A stdio connection whose loaded code is not pinned by the programs it names.
pub fn opaque(mcp: &ResolvedMcp) -> bool {
    if mcp.transport != "stdio" {
        return false;
    }
    let fields = &mcp.fields;
    let command = fields.get("command").and_then(Value::as_str).unwrap_or("");
    if !fixed_program(command) {
        return true;
    }
    if fields.get("cwd").is_some_and(|c| !c.is_null()) {
        return true;
    }
    match fields.get("args") {
        None | Some(Value::Null) => {}
        Some(Value::Array(args)) => {
            for arg in args {
                let Some(arg) = arg.as_str() else {
                    return true;
                };
                if interpreter(arg) || library_path(arg, true) {
                    return true;
                }
            }
        }
        Some(_) => return true,
    }
    match fields.get("env") {
        None | Some(Value::Null) => {}
        Some(Value::Object(env)) => {
            for (key, value) in env {
                if loader_key(key) || value.as_str().is_none_or(|v| library_path(v, false)) {
                    return true;
                }
            }
        }
        Some(_) => return true,
    }
    false
}

/// A repository path holding code (anything an indirect loader could execute): everything but
/// Markdown and the library's own TOML records outside packages.
pub fn code_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".md") || lower.ends_with(".markdown") {
        return false;
    }
    let packaged = lower.starts_with("skills/") || lower.starts_with("vendor/");
    if !packaged && (lower.ends_with(".toml") || lower.ends_with(".age")) {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::contract::Layer;

    fn mcp(fields: Value) -> ResolvedMcp {
        ResolvedMcp {
            id: "tool".into(),
            layer: Layer::Common,
            transport: "stdio".into(),
            fields,
            sha256: String::new(),
        }
    }

    #[test]
    fn indirect_loaders_are_opaque() {
        // Review N1 counterexamples.
        assert!(opaque(&mcp(serde_json::json!({
            "command": "sh",
            "args": ["-c", "cd; cd library; cd skills; cd tool; sh run"]
        }))));
        assert!(opaque(&mcp(serde_json::json!({
            "command": "python3",
            "args": ["-m", "skills.tool.server"]
        }))));
        assert!(opaque(&mcp(serde_json::json!({
            "command": "/usr/bin/node", "args": ["."], "cwd": "skills/tool"
        }))));
        assert!(opaque(&mcp(serde_json::json!({
            "command": "/opt/bin/server", "env": {"PYTHONPATH": "skills"}
        }))));
        assert!(opaque(&mcp(serde_json::json!({"command": "python3.12"}))));
        // A fixed program with literal arguments is bound by C3.
        assert!(!opaque(&mcp(serde_json::json!({
            "command": "/opt/bin/server", "args": ["--port", "1"]
        }))));
        let mut http = mcp(serde_json::json!({"url": "https://x.invalid"}));
        http.transport = "http".into();
        assert!(!opaque(&http));
    }

    /// Review B M5: anything outside the whitelist is indirect, including a search path,
    /// interpreters and launchers no list named before, and arguments that name library files.
    #[test]
    fn only_fixed_programs_without_loaders_are_direct() {
        let indirect = [
            // A bare name found through a PATH that points into the library.
            serde_json::json!({"command": "server", "env": {"PATH": "skills/tool/bin"}}),
            // Any bare name, even without an environment.
            serde_json::json!({"command": "fold-mcp", "args": ["--quiet"]}),
            serde_json::json!({"command": "/opt/bin/server", "env": {"PATH": "/opt/bin"}}),
            serde_json::json!({"command": "/opt/bin/server", "env": {"path": "/opt/bin"}}),
            // Interpreters and launchers outside the old list.
            serde_json::json!({"command": "/usr/bin/xargs", "args": ["-0"]}),
            serde_json::json!({"command": "/usr/bin/nohup", "args": ["python3", "-m", "skills.tool"]}),
            serde_json::json!({"command": "/usr/local/bin/julia", "args": ["server.jl"]}),
            serde_json::json!({"command": "/usr/local/bin/Rscript", "args": ["--vanilla"]}),
            serde_json::json!({"command": "/opt/homebrew/bin/tsx", "args": []}),
            serde_json::json!({"command": "/usr/local/bin/pypy3"}),
            serde_json::json!({"command": "/usr/bin/timeout", "args": ["5", "/opt/bin/server"]}),
            // A launcher hidden behind a fixed program's arguments.
            serde_json::json!({"command": "/opt/bin/wrap", "args": ["bash", "-c", "run"]}),
            // Arguments that name library files, relative to the library root.
            serde_json::json!({"command": "/opt/bin/server", "args": ["skills/tool/conf"]}),
            serde_json::json!({"command": "/opt/bin/server", "args": ["--config=./tool.toml"]}),
            serde_json::json!({"command": "/opt/bin/server", "args": ["main.ts"]}),
            serde_json::json!({"command": "/opt/bin/server", "args": ["~/library/x"]}),
            serde_json::json!({"command": "/opt/bin/server", "args": [1]}),
            // Loader options and preloads the old list missed.
            serde_json::json!({"command": "/opt/bin/server", "env": {"JAVA_TOOL_OPTIONS": "-x"}}),
            serde_json::json!({"command": "/opt/bin/server", "env": {"_JAVA_OPTIONS": "-x"}}),
            serde_json::json!({"command": "/opt/bin/server", "env": {"DYLD_FALLBACK_LIBRARY_PATH": "/x"}}),
            serde_json::json!({"command": "/opt/bin/server", "env": {"DYLD_FRAMEWORK_PATH": "/x"}}),
            serde_json::json!({"command": "/opt/bin/server", "env": {"LD_AUDIT": "/x"}}),
            serde_json::json!({"command": "/opt/bin/server", "env": {"PYTHONUSERBASE": "/x"}}),
            serde_json::json!({"command": "/opt/bin/server", "env": {"RUBYGEMS_GEMDEPS": "-"}}),
            serde_json::json!({"command": "/opt/bin/server", "env": {"CONFIG": "skills/tool/x"}}),
            // A bound copy cannot be climbed out of.
            serde_json::json!({"command": "${skill_dir:tool}/../../library/run"}),
            serde_json::json!({"command": "${skill_dir:tool}"}),
            serde_json::json!({"command": "/opt/bin/../../library/run"}),
            // Review B N1: a command line is handed to a shell, whatever it starts with.
            serde_json::json!({"command": "/bin/sh -c 'skills/tool/run'"}),
            serde_json::json!({"command": "/opt/bin/server --config skills/tool/conf"}),
            serde_json::json!({"command": "/opt/bin/server;skills/tool/run"}),
            serde_json::json!({"command": "/opt/bin/server|tee"}),
            serde_json::json!({"command": "/opt/bin/$(cat skills/tool/x)"}),
            serde_json::json!({"command": "/opt/bin/`x`"}),
            serde_json::json!({"command": "/opt/bin/server\tskills"}),
            serde_json::json!({"command": "/opt/bin/server\nskills/tool/run"}),
            serde_json::json!({"command": "/opt/bin/serv*"}),
            serde_json::json!({"command": "/opt/bin/server>out"}),
            serde_json::json!({"command": "${skill_dir:tool}/run --quiet"}),
            serde_json::json!({"command": "${skill_dir:tool}/run&&skills/x"}),
            serde_json::json!({"command": "${skill_dir:to ol}/run"}),
        ];
        for fields in indirect {
            assert!(opaque(&mcp(fields.clone())), "{fields}");
        }
        let direct = [
            serde_json::json!({"command": "/opt/bin/server"}),
            serde_json::json!({
                "command": "/opt/bin/server",
                "args": ["--port", "8080", "--level=debug", "--url", "https://x.invalid/a", "/etc/x.conf"],
                "env": {"TOKEN": "${secret:tool-token}", "LANG": "en_US.UTF-8", "HOME_DIR": "/srv"},
            }),
            serde_json::json!({"command": "${skill_dir:tool}/run", "args": ["--quiet"]}),
            serde_json::json!({"command": "/opt/my-tools/server_v2.1"}),
        ];
        for fields in direct {
            assert!(!opaque(&mcp(fields.clone())), "{fields}");
        }
    }

    #[test]
    fn code_paths() {
        assert!(code_path("skills/tool/run"));
        assert!(code_path("skills/tool/server.py"));
        assert!(code_path("skills/tool/pyproject.toml"));
        assert!(!code_path("skills/tool/SKILL.md"));
        assert!(!code_path("notes/a.md"));
        assert!(!code_path("mcp/tool.toml"));
        assert!(!code_path("sets/common.toml"));
    }
}
