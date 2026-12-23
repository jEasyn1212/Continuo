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
//!
//! Variables are filled in before a connection gets here, so an absolute path may well lead
//! into the library. Paths are compared by the directory they lead to: links, another case and
//! `~` end up at the same one. What cannot be followed counts as leading there.
use crate::{
    format_v1::nfc,
    v2::contract::{paths::identity, ResolvedMcp},
};
use serde_json::Value;
use std::{
    cell::OnceCell,
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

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

/// Stand-ins for `${skill_dir:ID}`, an approved copy outside the library, and for
/// `${secret:ID}`. No path has them.
const COPY: char = '\u{1}';
const SECRET: char = '\u{2}';

/// `text` with every reference as one character. `$` stays for those nobody here can follow.
fn masked(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find('}').map_or(rest.len(), |i| i + 1);
        out.push(match &rest[..end] {
            r if r.starts_with("${skill_dir:") && r.ends_with('}') => COPY,
            r if r.starts_with("${secret:") && r.ends_with('}') => SECRET,
            _ => '$',
        });
        rest = &rest[end..];
    }
    out + rest
}

/// What may stand between two paths, or between a path and what comes before it.
fn separator(c: char) -> bool {
    c.is_whitespace() || "'\"`=:,;|&<>()@".contains(c)
}

/// The library checkout on this machine.
struct Checkout {
    /// `None` when it cannot be read.
    at: Option<(u64, u64)>,
}

fn id(path: &Path) -> Option<(u64, u64)> {
    fs::metadata(path).ok().map(|meta| identity(&meta))
}

enum Place {
    Outside,
    /// In the library, at this path from its root.
    Inside(PathBuf),
    Unknown,
}

impl Checkout {
    fn new(worktree: &Path) -> Self {
        Self { at: id(worktree) }
    }

    /// Where the absolute path that `text` starts with may lead. Its end is not marked: anything
    /// may follow the last name.
    fn places(&self, text: &str) -> Vec<Place> {
        let names: Vec<&str> = text
            .split('/')
            .filter(|n| !n.is_empty() && *n != ".")
            .collect();
        let mut there = PathBuf::from("/");
        let mut found = 0;
        for name in &names {
            match fs::symlink_metadata(there.join(name)) {
                Ok(_) => there.push(name),
                Err(e) if missing(&e) => break,
                Err(_) => return vec![Place::Unknown],
            }
            found += 1;
        }
        let next = names.get(found).into_iter();
        let ends = next.flat_map(|name| name.match_indices(separator).map(|(i, _)| &name[..i]));
        let ends: Vec<PathBuf> = ends
            .filter(|name| !name.is_empty())
            .map(|name| there.join(name))
            .filter(|path| fs::symlink_metadata(path).is_ok())
            .collect();
        let rest: PathBuf = names[found..].iter().collect();
        let mut out = vec![self.within(&there, &rest)];
        out.extend(ends.iter().map(|end| self.within(end, Path::new(""))));
        out
    }

    fn within(&self, there: &Path, rest: &Path) -> Place {
        let (Some(at), Ok(real)) = (self.at, fs::canonicalize(there)) else {
            return Place::Unknown;
        };
        for up in real.ancestors() {
            match id(up) {
                None => return Place::Unknown,
                Some(up_id) if up_id == at => {
                    let inner = real.strip_prefix(up).unwrap_or(Path::new(""));
                    return Place::Inside(inner.components().chain(rest.components()).collect());
                }
                Some(_) => {}
            }
        }
        Place::Outside
    }

    /// Where the absolute paths written in `text` may lead, wherever they start.
    fn all<'t>(&'t self, text: &'t str) -> impl Iterator<Item = (&'t str, Place)> {
        text.match_indices('/')
            .filter(|(i, _)| !text[..*i].ends_with('/'))
            .map(|(i, _)| &text[i..])
            .flat_map(|path| self.places(path).into_iter().map(move |p| (path, p)))
    }

    /// Whether `text`, or some part of it, names something in the library or cannot be told
    /// not to. `bare_files`: a file name with an extension is one.
    fn reached(&self, text: &str, bare_files: bool) -> bool {
        let text = masked(text);
        let mut parts = text
            .split(|c: char| c.is_whitespace() || ",;".contains(c))
            .flat_map(|part| match part.contains("://") {
                true => vec![part],
                false => part.split(':').collect(),
            });
        let path = Path::new(without_flag(&text));
        text.contains(['$', '`', '\\'])
            || self
                .all(&text)
                .any(|(_, place)| !matches!(place, Place::Outside))
            || relative(&text, bare_files)
            // One path, spaces and all.
            || !(path.is_absolute() && path.exists())
                && parts.any(|part| relative(part, bare_files))
    }
}

/// The value of `--flag=value`.
fn without_flag(value: &str) -> &str {
    match value.split_once('=') {
        Some((flag, rest)) if flag.starts_with('-') => rest,
        _ => value,
    }
}

fn missing(e: &io::Error) -> bool {
    use io::ErrorKind::{InvalidFilename, NotADirectory, NotFound};
    matches!(e.kind(), NotFound | NotADirectory | InvalidFilename)
}

/// A value that may name something in the library checkout without an absolute path: a relative
/// or home path, for an argument also a file name with an extension (resolved against the
/// library root), or anything climbing out of a bound skill copy. URLs, numbers and plain
/// words do not.
fn relative(value: &str, bare_files: bool) -> bool {
    let value = without_flag(value);
    if value.contains("://") {
        return value.contains('%') && value.to_ascii_lowercase().contains("file:");
    }
    if value.split(['/', '\\']).any(|part| part == "..") {
        return true;
    }
    // A secret in a path: nobody here knows where that leads.
    if value.contains(SECRET) && value.contains('/') {
        return true;
    }
    if value.is_empty() || value.starts_with(['/', COPY]) {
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
fn opaque(mcp: &ResolvedMcp, library: &Checkout) -> bool {
    if mcp.transport != "stdio" {
        return false;
    }
    let fields = &mcp.fields;
    let command = fields.get("command").and_then(Value::as_str).unwrap_or("");
    if !fixed_program(command) || library.reached(command, false) {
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
                if interpreter(arg) || library.reached(arg, true) {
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
                if loader_key(key) || value.as_str().is_none_or(|v| library.reached(v, false)) {
                    return true;
                }
            }
        }
        Some(_) => return true,
    }
    false
}

/// Library files a connection names, in lower case.
#[derive(Default)]
struct Names {
    /// From the library root.
    whole: BTreeSet<String>,
    /// From a place nobody here knows: only the last names count.
    ends: BTreeSet<Vec<String>>,
}

fn folded(text: &str) -> String {
    nfc(text).to_lowercase()
}

/// A name with `*`, `$` or the like in it stands for every name with the same two ends.
fn fits(pattern: &str, name: &str) -> bool {
    let open = |c: char| "*?[]{}$%!".contains(c);
    match (pattern.find(open), pattern.rfind(open)) {
        (Some(first), Some(last)) => {
            name.starts_with(&pattern[..first]) && name.ends_with(&pattern[last + 1..])
        }
        _ => pattern == name,
    }
}

impl Names {
    fn word(&mut self, word: &str) {
        let mut names: Vec<String> = Vec::new();
        for name in word.split(['/', '\\']) {
            match name {
                "" | "." => {}
                ".." => {
                    names.pop();
                }
                _ => names.push(folded(name)),
            }
        }
        // Nobody here knows what these stand for, so only the last name says something.
        let gap = |n: &String| n.starts_with('~') || n.contains(['$', '%']) || n.contains("**");
        if names.iter().any(gap) {
            names.drain(..names.len() - 1);
        }
        if names.iter().any(|n| !fits(n, "")) {
            self.ends.insert(names);
        }
    }

    fn of(fields: &Value, library: &Checkout) -> Self {
        fn words(value: &Value, found: &mut dyn FnMut(&str)) {
            match value {
                Value::String(s) => found(&masked(s)),
                Value::Array(items) => items.iter().for_each(|v| words(v, found)),
                Value::Object(map) => map.values().for_each(|v| words(v, found)),
                _ => {}
            }
        }
        let mut out = Self::default();
        for key in ["command", "args", "env", "cwd"] {
            words(&fields[key], &mut |text| {
                for (path, place) in library.all(text) {
                    match place {
                        Place::Inside(path) => {
                            let path = folded(&path.to_string_lossy());
                            let ends = path.match_indices(separator).map(|(i, _)| i);
                            let ends = ends.chain([path.len()]);
                            out.whole.extend(ends.map(|i| path[..i].to_owned()));
                        }
                        Place::Unknown => {
                            path.split(separator)
                                .filter_map(|part| part.rsplit('/').next())
                                .for_each(|name| out.word(name));
                        }
                        Place::Outside => {}
                    }
                }
                for word in std::iter::once(text).chain(text.split(separator)) {
                    if !word.starts_with('/') {
                        out.word(word);
                    }
                    // `-frun.md`
                    if word.starts_with('-') {
                        out.word(word.get(2..).unwrap_or(""));
                    }
                }
            });
        }
        out
    }

    fn have(&self, path: &str) -> bool {
        let path = folded(path);
        let names: Vec<&str> = path.split('/').collect();
        self.whole.contains(&path)
            || self.ends.iter().any(|end| {
                let mut last = end.iter().rev().zip(names.iter().rev());
                last.all(|(end, name)| fits(end, name))
            })
    }
}

/// What a connection that loads code indirectly may read of the library.
pub struct Reads {
    fields: Value,
    library: Checkout,
    names: OnceCell<Names>,
}

/// `None`: the connection `mcp` loads nothing but what it pins. `worktree` is the library
/// checkout its paths may lead to.
pub fn reads(mcp: &ResolvedMcp, worktree: &Path) -> Option<Reads> {
    let library = Checkout::new(worktree);
    opaque(mcp, &library).then(|| Reads {
        fields: mcp.fields.clone(),
        library,
        names: OnceCell::new(),
    })
}

impl Reads {
    /// Whether another version of the library file `path` may be other code to it: any code, and
    /// a file it names whatever that is called (`sh run.md`).
    pub fn code(&self, path: &str) -> bool {
        code_path(path) || self.names(path)
    }

    fn names(&self, path: &str) -> bool {
        self.names
            .get_or_init(|| Names::of(&self.fields, &self.library))
            .have(path)
    }
}

/// A repository path holding code (anything an indirect loader could execute): everything but
/// Markdown and the library's own TOML records outside packages. A connection that names one of
/// those reads it all the same ([`Reads::code`]).
fn code_path(path: &str) -> bool {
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

    /// Judged against a library that nothing here names.
    fn opaque(mcp: &ResolvedMcp) -> bool {
        let library = tempfile::tempdir().unwrap();
        reads(mcp, library.path()).is_some()
    }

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

    /// A library whose path has a space, reached by other names too: `way` leads to it, `tool`
    /// to a folder of it, `run` to a file of it and `gone` to one it does not have yet.
    struct Paths {
        _tmp: tempfile::TempDir,
        base: PathBuf,
    }

    impl Paths {
        fn new() -> Self {
            use std::os::unix::fs::symlink;
            let tmp = tempfile::tempdir().unwrap();
            let base = tmp.path().canonicalize().unwrap();
            fs::create_dir_all(base.join("My Library/skills/tool")).unwrap();
            fs::create_dir_all(base.join("other/skills/tool")).unwrap();
            fs::create_dir_all(base.join("Card Box/run")).unwrap();
            fs::write(base.join("My Library/skills/tool/run.md"), "").unwrap();
            for (name, to) in [
                ("way", "My Library"),
                ("tool", "way/skills/tool"),
                ("run", "tool/run.md"),
                ("gone", "tool/later.py"),
            ] {
                symlink(base.join(to), base.join(name)).unwrap();
            }
            Self { _tmp: tmp, base }
        }

        /// `@` in `text` is the directory all of it is in.
        fn at(&self, text: &str) -> String {
            text.replace('@', self.base.to_str().unwrap())
        }

        fn reads(&self, fields: Value) -> Option<Reads> {
            reads(&mcp(fields), &self.base.join("My Library"))
        }

        fn args(&self, args: &[&str]) -> Option<Reads> {
            let args: Vec<String> = args.iter().map(|a| self.at(a)).collect();
            self.reads(serde_json::json!({"command": "/opt/bin/server", "args": args}))
        }
    }

    /// An absolute path is judged by where it leads.
    #[test]
    fn absolute_paths_into_the_library_are_opaque() {
        let paths = Paths::new();
        let within = [
            "@/My Library/skills/tool/serve.py",
            "@/My Library",
            "@/My Library/",
            "@//My Library/./new/later.py",
            "@/way/skills/tool/serve.py",
            "@/tool/serve.py",
            "@/tool",
            "@/run",
            "@/gone",
            "@/other/../way/run",
            "--code=@/way/run.py",
            "-I@/way/skills",
            "/opt/lib:@/way",
            "/opt/lib:@/My Library:/opt/more",
            "exec '@/My Library' --quiet",
            "/opt/bin/run '@/My Library/skills/tool/run.md' now",
            "file://@/way/run.py",
            "file:///opt/My%20Library/run.py",
            "https://x.invalid/a,@/way/run.py",
            // Nobody here knows where these lead.
            "/opt/${env:PLACE}/run",
            "${env:PLACE}",
            "/opt/$PLACE/run",
            "/opt/${secret:place}/run",
            "/opt/lib:~/way",
            "/opt/lib:skills/tool",
        ];
        for arg in within {
            assert!(paths.args(&[arg]).is_some(), "{arg}");
            let env = serde_json::json!({
                "command": "/opt/bin/server", "env": {"PLACE": paths.at(arg)},
            });
            assert!(paths.reads(env).is_some(), "{arg}");
        }
        for arg in [
            "@/other/skills/tool/serve.py",
            "@/Card Box/run",
            "--box=@/Card Box/run",
            "--code=@/other",
            "@/other:/opt/lib",
            "https://x.invalid/a?b=c",
            "postgres://desk:${secret:pass}@localhost/paper",
            "${secret:pass}",
            "--token=${secret:pass}",
            "${skill_dir:tool}/card.json",
        ] {
            assert!(paths.args(&[arg]).is_none(), "{arg}");
        }
        for (command, within) in [
            ("@/way/skills/tool/serve", true),
            ("@/tool/serve", true),
            ("@/run", true),
            ("@/other/serve", false),
        ] {
            let found = paths.reads(serde_json::json!({ "command": paths.at(command) }));
            assert_eq!(found.is_some(), within, "{command}");
        }
        // On a disk that takes another case for the same name.
        if paths.base.join("WAY").exists() {
            assert!(paths.args(&["@/MY LIBRARY/run.py"]).is_some());
        }
        // Without the library to compare with, nothing is known to be outside.
        let gone = paths.base.join("nowhere");
        let plain = serde_json::json!({"command": "/opt/bin/server"});
        assert!(reads(&mcp(plain), &gone).is_some());
    }

    /// Words are no code, unless the connection names the file.
    #[test]
    fn a_named_file_is_code_whatever_it_is_called() {
        const RUN: &str = "skills/tool/run.md";
        let paths = Paths::new();
        let shell = |line: &str| {
            let line = paths.at(line);
            paths.reads(serde_json::json!({"command": "sh", "args": ["-c", line]}))
        };
        for reads in [
            paths.args(&["skills/tool/run.md"]),
            paths.args(&["./skills/other/../tool/RUN.MD"]),
            paths.args(&["--code=skills/tool/run.md"]),
            paths.args(&["@/My Library/skills/tool/run.md"]),
            paths.args(&["@/tool/run.md"]),
            paths.args(&["@/run"]),
            paths.args(&["~/way/skills/tool/run.md"]),
            paths.args(&["${home}/tool/run.md"]),
            shell("cd skills/tool; sh run.md"),
            shell("sh '@/way/skills/tool/run.md' --quiet"),
            shell("sh <run.md"),
            shell("cat skills/tool/*.md | sh"),
            shell("cat skills/tool/* | sh"),
            shell("sh skills/*/run.md"),
            paths.reads(serde_json::json!({
                "command": "sh", "args": ["-frun.md"], "cwd": "skills/tool",
            })),
            paths.reads(serde_json::json!({
                "command": "npx", "args": ["paper"], "env": {"START": "skills/tool/run.md"},
            })),
        ] {
            let reads = reads.unwrap();
            assert!(reads.code(RUN), "{}", reads.fields);
            assert!(!reads.code("notes/house.md"), "{}", reads.fields);
        }
        for reads in [
            paths.args(&["skills/tool/server.py"]),
            paths.args(&["skills/tool"]),
            paths.args(&["other/run.md"]),
            paths.args(&["@/way/skills/other/run.md"]),
            shell("sh ${skill_dir:other}/run.md"),
            shell("$PLACE; paper *"),
        ] {
            let reads = reads.unwrap();
            assert!(!reads.code(RUN), "{}", reads.fields);
            assert!(reads.code("skills/tool/run.py"), "{}", reads.fields);
        }
        // The same for the library's own records.
        let record = paths.args(&["mcp/tool.toml"]).unwrap();
        assert!(record.code("mcp/tool.toml") && !record.code("mcp/other.toml"));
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
