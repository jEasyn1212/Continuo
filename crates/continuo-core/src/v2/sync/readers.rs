//! Readers of the active worktree that cannot be redirected to an approved copy.
//!
//! A stdio connection that hands its arguments to a shell or interpreter (`sh -c 'cd …; sh
//! run'`, `python -m skills.tool.server`, `node .`), sets a module search path in its
//! environment (`PYTHONPATH`, `NODE_PATH`, …) or names a working directory can load any code
//! of the library checkout. C3 binds a grant to the programs a connection names; code loaded
//! this way is not named, so C4 treats such a connection as reading every code path of the
//! active worktree: a code change holds the connection (with its credential) until confirmed,
//! and until then the worktree does not advance (review N1).
use crate::v2::contract::ResolvedMcp;
use serde_json::Value;

const INTERPRETERS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "fish",
    "csh",
    "tcsh",
    "python",
    "python2",
    "python3",
    "node",
    "nodejs",
    "deno",
    "bun",
    "ruby",
    "perl",
    "php",
    "lua",
    "uv",
    "uvx",
    "npx",
    "pnpm",
    "yarn",
    "npm",
    "env",
    "pwsh",
    "powershell",
    "osascript",
    "java",
    "go",
    "cargo",
    "make",
];

const LOADER_ENV: &[&str] = &[
    "PYTHONPATH",
    "PYTHONSTARTUP",
    "PYTHONHOME",
    "NODE_PATH",
    "NODE_OPTIONS",
    "RUBYLIB",
    "RUBYOPT",
    "PERL5LIB",
    "PERLLIB",
    "PERL5OPT",
    "CLASSPATH",
    "GEM_PATH",
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "DYLD_INSERT_LIBRARIES",
    "DYLD_LIBRARY_PATH",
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

/// A stdio connection whose loaded code is not pinned by the programs it names.
pub fn opaque(mcp: &ResolvedMcp) -> bool {
    if mcp.transport != "stdio" {
        return false;
    }
    let fields = &mcp.fields;
    let command = fields.get("command").and_then(Value::as_str).unwrap_or("");
    if command.is_empty() || interpreter(command) {
        return true;
    }
    if fields.get("cwd").is_some_and(|c| !c.is_null()) {
        return true;
    }
    if let Some(env) = fields.get("env").and_then(Value::as_object) {
        if env
            .keys()
            .any(|k| LOADER_ENV.iter().any(|l| l.eq_ignore_ascii_case(k)))
        {
            return true;
        }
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
