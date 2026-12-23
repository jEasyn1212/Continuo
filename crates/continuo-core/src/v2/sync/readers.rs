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
//! `~` end up at the same one. What cannot be followed counts as leading there: a link that is
//! broken, a name that stands for others (`lib*`, `$PLACE`), more paths than anybody writes.
//!
//! Markdown changes all the time and is hardly ever run, so it does not count as code. That
//! holds while it is certain ([`runs_anything`]): a line for a shell, a name that stands for
//! others and a file that is named and is words by its name may all be Markdown that is run.
//! Then any file of the library counts. Nobody tells apart here which one it is.
use crate::{
    format_v1::nfc,
    v2::contract::{paths::identity, ResolvedMcp},
};
use serde_json::Value;
use std::{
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

/// Programs that run the line after `-c`, among them those that have a shell do it.
const SHELLS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "fish",
    "csh",
    "tcsh",
    "busybox",
    "pwsh",
    "powershell",
    "su",
    "script",
    "flock",
    "npx",
    "npm",
    "pnpm",
    "pnpx",
    "yarn",
];

/// Programs that fetch and start a package or a container. What else is said to them goes to it
/// as it is: they make no names of a pattern, and run no Markdown.
const PACKAGES: &[&str] = &[
    "npx", "npm", "pnpm", "pnpx", "yarn", "bunx", "uvx", "pipx", "docker", "podman", "nerdctl",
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
    one_of(INTERPRETERS, command)
}

fn one_of(programs: &[&str], command: &str) -> bool {
    let name = basename(command).to_ascii_lowercase();
    let name = name.trim_end_matches(".exe");
    programs.iter().any(|i| {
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

/// Whether a path may end before `c`: at what separates it from another one, and before the
/// part of a file or the question to an address (`library#tool`, `library?x=1`).
fn ends(c: char) -> bool {
    c.is_whitespace() || "'\"`=:,;|&<>()@#?".contains(c)
}

/// `text` as the parts an address or a path in a list may be, with what follows each.
fn pieces(text: &str) -> impl Iterator<Item = &str> {
    text.split_inclusive(|c: char| c.is_whitespace() || "'\",;".contains(c))
}

/// The address of something on the network. A path may come after `://` as well, when there is
/// no host in front of it, and a `file:` is always one.
fn address(part: &str) -> bool {
    part.split_once("://").is_some_and(|(scheme, rest)| {
        let scheme = scheme.to_ascii_lowercase();
        !scheme.contains('/') && !scheme.ends_with("file") && !rest.starts_with('/')
    })
}

/// Whether an absolute path in `text` has a name that stands for others. A path may have spaces
/// in it, so what follows its start belongs to it.
fn stands_for_others(text: &str) -> bool {
    let mut path = false;
    pieces(text).any(|part| {
        let address = address(part);
        path |= !address && part.contains('/');
        path && part.contains(['*', '[', '{', '\\', '$']) || path && !address && part.contains('?')
    })
}

/// More names in one value than anybody writes. Each one would be looked up on the disk.
fn endless(text: &str) -> bool {
    let up = text.split(['/', '\\']).filter(|name| *name == "..");
    text.matches('/').nth(MOST_NAMES).is_some()
        || up.count() > MOST_STEPS_UP
        || text.split(ends).nth(MOST_NAMES).is_some()
}

const MOST_NAMES: usize = 100;
const MOST_STEPS_UP: usize = 20;

/// The library checkout on this machine, and what the names in a connection may start from.
struct Checkout {
    /// `None` when it cannot be read.
    at: Option<(u64, u64)>,
    root: PathBuf,
    home: PathBuf,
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
    fn new(worktree: &Path, home: &Path) -> Self {
        Self {
            at: id(worktree),
            root: worktree.to_owned(),
            home: home.to_owned(),
        }
    }

    /// Where the absolute path that `text` starts with may lead. Its end is not marked: anything
    /// may follow the last name, and a name may go on after it.
    fn places(&self, text: &str) -> Vec<Place> {
        let names: Vec<&str> = text
            .split('/')
            .filter(|n| !n.is_empty() && *n != ".")
            .collect();
        let mut out = Vec::new();
        let mut there = PathBuf::from("/");
        let mut found = 0;
        for name in &names {
            let shorter = name.match_indices(ends).map(|(i, _)| &name[..i]);
            for path in shorter.filter(|n| !n.is_empty()).map(|n| there.join(n)) {
                if fs::symlink_metadata(&path).is_ok() {
                    out.push(self.within(&path, Path::new("")));
                }
            }
            match fs::symlink_metadata(there.join(name)) {
                Ok(_) => there.push(name),
                Err(e) if missing(&e) => break,
                Err(_) => return vec![Place::Unknown],
            }
            found += 1;
        }
        // Where that would lead depends on a directory that is not there.
        out.push(match names[found..].contains(&"..") {
            true => Place::Unknown,
            false => self.within(&there, &names[found..].iter().collect::<PathBuf>()),
        });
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
    fn all<'t>(&'t self, text: &'t str) -> impl Iterator<Item = Place> + 't {
        text.match_indices('/')
            .filter(|(i, _)| !text[..*i].ends_with('/'))
            .flat_map(|(i, _)| self.places(&text[i..]))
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
            || endless(&text)
            || stands_for_others(&text)
            || relative(&text, bare_files)
            // One path, spaces and all.
            || !(path.is_absolute() && path.exists())
                && parts.any(|part| relative(part, bare_files))
            || self.all(&text).any(|place| !matches!(place, Place::Outside))
    }

    /// Whether `text` may name a file that is words by its name ([`code_path`]), or cannot be
    /// told not to. `open` are the characters that make a text stand for others where it is
    /// used; a relative path may start at `cwd`.
    fn words(&self, text: &str, open: &str, cwd: Option<&Path>) -> bool {
        if endless(text) || markdown(text) {
            return true;
        }
        match serde_json::from_str(text) {
            Ok(Value::Array(items)) => return items.iter().any(|v| self.words_in(v, open, cwd)),
            Ok(Value::Object(map)) => return map.values().any(|v| self.words_in(v, open, cwd)),
            _ => {}
        }
        let text = masked(text);
        let unclear = |part: &str| {
            part.contains(|c| open.contains(c))
                || part.starts_with('~') && !part.starts_with("~/") && part != "~"
                || part.contains(SECRET) && part.contains('/')
                || part.contains('%') && part.to_ascii_lowercase().contains("file:")
        };
        let named = |place: Place| match place {
            Place::Outside => false,
            Place::Inside(path) => !code_path(&path.to_string_lossy()),
            Place::Unknown => true,
        };
        if pieces(&text).any(|part| !address(part) && unclear(part)) || self.all(&text).any(named) {
            return true;
        }
        let words = text.split(ends).chain([text.as_str()]);
        // `-frun` too.
        let words = words.flat_map(|word| {
            let flag = word.strip_prefix('-').and_then(|_| word.get(2..));
            [word, flag.unwrap_or("")]
        });
        let mut words = words.filter(|word| !word.is_empty() && !word.starts_with('/'));
        words.any(|word| self.starting(word, cwd).into_iter().any(named))
    }

    /// Where the relative path `word` may lead, from every place it may start that has its first
    /// name.
    fn starting(&self, word: &str, cwd: Option<&Path>) -> Vec<Place> {
        let (word, starts) = match word.strip_prefix("~/") {
            Some(rest) => (rest, vec![self.home.as_path()]),
            None => {
                let known = [self.root.as_path(), self.home.as_path()];
                (word, cwd.into_iter().chain(known).collect())
            }
        };
        let first = word.split('/').next().unwrap_or(word);
        starts
            .into_iter()
            .filter(|start| fs::symlink_metadata(start.join(first)).is_ok())
            .flat_map(|start| self.places(&start.join(word).to_string_lossy()))
            .collect()
    }

    fn words_in(&self, value: &Value, open: &str, cwd: Option<&Path>) -> bool {
        match value {
            Value::String(text) => self.words(text, open, cwd),
            Value::Array(items) => items.iter().any(|v| self.words_in(v, open, cwd)),
            Value::Object(map) => map.values().any(|v| self.words_in(v, open, cwd)),
            _ => false,
        }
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

/// Whether `text` names Markdown: `.md` with no letter after it.
fn markdown(text: &str) -> bool {
    let text = nfc(text).to_lowercase();
    [".md", ".markdown"].iter().any(|ending| {
        let mut all = text.match_indices(ending);
        all.any(|(i, _)| !text[i + ending.len()..].starts_with(char::is_alphanumeric))
    })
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

/// What makes a name stand for others, or for something nobody here knows.
const WILD: &str = "*?[]{}$`\\";

/// Of [`SHELL`], what is left to stand for itself in `paper[cli]>=1.2` or `*`.
const PATTERN: &str = "*?[]<>!";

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

/// Whether the connection may run a file of the library that is words by its name: it has a line
/// for a shell, says something that stands for others, or names such a file.
fn runs_anything(fields: &Value, library: &Checkout) -> bool {
    let said = |key: &str| match fields.get(key) {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(Value::String(one)) => Some(vec![one.as_str()]),
        Some(Value::Array(all)) => all.iter().map(Value::as_str).collect(),
        Some(Value::Object(all)) => all.values().map(Value::as_str).collect(),
        Some(_) => None,
    };
    let all = [said("command"), said("args"), said("cwd"), said("env")];
    let [Some(command), Some(args), Some(cwd), Some(env)] = all else {
        return true;
    };
    let all: Vec<&str> = [command.as_slice(), &args].concat();
    let has = |programs: &[&str]| all.iter().any(|a| one_of(programs, a));
    let flag = |letter: char, long: &[&str]| {
        args.iter().any(|a| {
            let a = a.to_ascii_lowercase();
            let short = a.strip_prefix('-').is_some_and(|a| {
                a.len() < 6 && a.contains(letter) && a.chars().all(|c| c.is_ascii_alphabetic())
            });
            short || long.iter().any(|long| a.starts_with(long))
        })
    };
    if has(SHELLS) && flag('c', &["-command", "-enc", "--command", "--call"])
        || has(&["env"])
            && args
                .iter()
                .any(|a| a.starts_with("-S") || a.starts_with("--split"))
        || command.iter().any(|c| c.contains(char::is_whitespace))
    {
        return true;
    }
    let start = cwd.first().map(|c| match c.strip_prefix('~') {
        Some(rest) => library.home.join(rest.trim_start_matches('/')),
        None => library.root.join(c),
    });
    let start = start.as_deref();
    // Without a shell or an interpreter, and started somewhere else, an argument is only words to
    // whatever is started: all of it one variable, or a pattern with neither a directory in it
    // nor Markdown.
    let outside = |at: &Path| {
        let places = library.places(&at.to_string_lossy());
        places.iter().all(|place| matches!(place, Place::Outside))
    };
    let packaged = command.iter().any(|c| one_of(PACKAGES, c))
        && all.iter().all(|a| !interpreter(a) || one_of(PACKAGES, a))
        && start.is_none_or(outside);
    let plain: String = SHELL.chars().filter(|c| !PATTERN.contains(*c)).collect();
    let mut args = args.into_iter().filter(|a| !(packaged && one_variable(a)));
    let pattern = |a: &str| packaged && !a.contains(|c: char| c == '/' || c.is_whitespace());
    // A variable that is all of a setting says as little about a file as a secret does.
    let mut env = env.into_iter().filter(|v| masked(v) != "$");
    (command.iter().chain(&cwd)).any(|text| library.words(text, SHELL, start))
        || args.any(|a| library.words(a, if pattern(a) { &plain } else { SHELL }, start))
        || env.any(|text| library.words(text, WILD, start))
}

/// Whether all of `text` is one `${env:NAME}`.
fn one_variable(text: &str) -> bool {
    let name = text
        .strip_prefix("${env:")
        .and_then(|t| t.strip_suffix('}'));
    name.is_some_and(|name| !name.contains(['$', '{', '}']))
}

/// What a connection that loads code indirectly may read of the library.
pub struct Reads {
    /// Any file, also one that is only words by its name.
    anything: bool,
}

/// `None`: the connection `mcp` loads nothing but what it pins. `worktree` is the library
/// checkout its paths may lead to, `home` what `~` is.
pub fn reads(mcp: &ResolvedMcp, worktree: &Path, home: &Path) -> Option<Reads> {
    let library = Checkout::new(worktree, home);
    opaque(mcp, &library).then(|| Reads {
        anything: runs_anything(&mcp.fields, &library),
    })
}

impl Reads {
    /// Whether another version of the library file `path` may be other code to it.
    pub fn code(&self, path: &str) -> bool {
        self.anything || code_path(path)
    }
}

/// `files` with those first that the words of one of `mcps` name, by path or by file name.
pub fn named_first<'a>(
    mcps: impl IntoIterator<Item = &'a ResolvedMcp>,
    files: impl IntoIterator<Item = String>,
) -> Vec<String> {
    fn texts<'v>(value: &'v Value, out: &mut Vec<&'v str>) {
        match value {
            Value::String(text) => out.push(text),
            Value::Array(all) => all.iter().for_each(|v| texts(v, out)),
            Value::Object(all) => all.values().for_each(|v| texts(v, out)),
            _ => {}
        }
    }
    let mut said = Vec::new();
    for mcp in mcps {
        texts(&mcp.fields, &mut said);
    }
    let says = |part: &str| said.iter().any(|text| text.contains(part));
    let mut files: Vec<String> = files.into_iter().collect();
    files.sort_by_cached_key(|path| {
        let name = path.rsplit('/').next().unwrap_or(path);
        (!says(path), !says(name), path.clone())
    });
    files
}

/// A repository path holding code (anything an indirect loader could execute): everything but
/// Markdown and the library's own TOML records outside packages. Those count as well for a
/// connection that may run anything ([`runs_anything`]).
pub(super) fn code_path(path: &str) -> bool {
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
        reads(mcp, library.path(), library.path()).is_some()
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

    /// A library in the home directory whose path has a space, reached by other names too: `way`
    /// leads to it, `tool` to a folder of it, `run` to a file of it and `gone` to one it does not
    /// have yet.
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
            fs::create_dir_all(base.join("My Library/mcp")).unwrap();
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

        /// `@/` in `text` is the directory all of it is in.
        fn at(&self, text: &str) -> String {
            text.replace("@/", &format!("{}/", self.base.display()))
        }

        fn reads(&self, fields: Value) -> Option<Reads> {
            reads(&mcp(fields), &self.base.join("My Library"), &self.base)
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
        let many = [
            "/nope".repeat(3000),
            "/..".repeat(3000),
            vec!["@/other"; 3000].join(","),
        ];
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
            // Names that stand for others.
            "@/My L*/skills/tool/serve.py",
            "@/*/skills/tool/serve.py",
            "@/w?y/skills",
            "@/w[a]y/skills",
            "@/{way,other}/skills",
            "@/wa\\y/skills",
            "--code=@/other/*.py",
            "sqlite://@/other/*.db",
            // A part of it, or a question to it.
            "@/way#tool",
            "@/My Library#tool",
            "@/way?x=1",
            "file://@/way?x=1#y",
            "@/nowhere/../way/run",
        ];
        for arg in within.into_iter().chain(many.iter().map(String::as_str)) {
            let short: String = arg.chars().take(80).collect();
            assert!(paths.args(&[arg]).is_some(), "{short}");
            let env = serde_json::json!({
                "command": "/opt/bin/server", "env": {"PLACE": paths.at(arg)},
            });
            assert!(paths.reads(env).is_some(), "{short}");
        }
        for arg in [
            "@/other/skills/tool/serve.py",
            "@/Card Box/run",
            "--box=@/Card Box/run",
            "--code=@/other",
            "@/other:/opt/lib",
            "@/other#tool",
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
        assert!(reads(&mcp(plain), &gone, &paths.base).is_some());
    }

    /// Words are no code as long as it is certain that none of them are run. Otherwise any file
    /// counts, and it does not matter which one is meant.
    #[test]
    fn words_count_when_it_is_not_certain() {
        use serde_json::json;
        let paths = Paths::new();
        let line = |line: &str| json!({"command": "sh", "args": ["-c", paths.at(line)]});
        let python = |arg: &str| json!({"command": "python3", "args": [paths.at(arg)]});
        let env = |value: &str| {
            let env = json!({ "START": paths.at(value) });
            json!({"command": "npx", "args": ["paper"], "env": env})
        };
        let mut any = vec![
            // A line for a shell, whatever it says.
            json!({"command": "/bin/sh -c run"}),
            json!({"command": "npx paper"}),
            json!({"command": "/usr/bin/env", "args": ["bash", "-lc", "run"]}),
            json!({"command": "env", "args": ["-S", "sh run"]}),
            json!({"command": "npx", "args": ["-c", "run"]}),
            json!({"command": "pwsh", "args": ["-Command", "run"]}),
            json!({"command": "fish", "args": ["--command=run"]}),
            json!({"command": "python3", "args": ["-c", "exec(open('run.' + 'md').read())"]}),
            // From where it starts.
            json!({"command": "sh", "args": ["-frun.md"], "cwd": "skills/tool"}),
            json!({"command": "python3", "args": ["run"], "cwd": "~"}),
            json!({"command": "python3", "args": ["run"], "cwd": paths.at("@/")}),
            json!({"command": "python3", "args": ["skills/tool/serve.py"], "cwd": "$PLACE"}),
        ];
        any.extend(
            [
                "run",
                "sh skills/tool/run.md",
                "cat @/way/*.md | sh",
                "cat skills/tool/* | sh",
                "sh ~/run",
                "cd ~; sh run",
                "f=run; sh skills/tool/$f.md",
                "sh skills/tool/{run,x}.md",
                "sh skills/tool/run'.'md",
                "sh skills/tool/ru\\n.md",
            ]
            .map(line),
        );
        any.extend(
            [
                "skills/tool/run.md",
                "./skills/other/../tool/RUN.MD",
                "--code=skills/tool/run.markdown",
                "@/My Library/skills/tool/run.md",
                "@/nowhere/../way/skills/tool/run.md",
                "~/way/skills/tool/run.md",
                "skills/tool/run.md#L1",
                "skills/tool/run.md:main",
                "file://@/way/skills/tool/run.md?x",
                "file://@/way/skills/tool/run%2Emd",
                "{\"start\": [\"skills/tool/run.md\"]}",
                // Where a link leads counts, not what it is called.
                "@/run",
                "~/run",
                "--code=@/run",
                "-frun",
                "run",
                // Names that stand for others, and what cannot be followed.
                "skills/*/run",
                "skills/tool/$NAME",
                "${env:PLACE}",
                "${home}/way/skills/tool/serve.py",
                "/opt/${secret:place}/run",
                "~desk/run",
                "@/gone",
                // One of the library's own records.
                "mcp/tool.toml",
                "@/way/mcp/tool.toml",
            ]
            .map(python),
        );
        any.extend(
            [
                "skills/tool/run.md",
                "@/run",
                "skills/*",
                "${env:PLACE}/run",
                "$PLACE",
            ]
            .map(env),
        );
        any.push(python(&"/nope".repeat(3000)));
        // To a package, a pattern that is a path or Markdown, and what a shell or an interpreter
        // gets after all.
        any.extend([
            json!({"command": "npx", "args": ["paper", "skills/*"]}),
            json!({"command": "npx", "args": ["paper", "*.md"]}),
            json!({"command": "npx", "args": ["paper", "run.md[x]"]}),
            json!({"command": "uvx", "args": ["paper", "r*.markdown"]}),
            json!({"command": "npx", "args": ["paper", "--run", "sh run*"]}),
            json!({"command": "npx", "args": ["paper", "{run,x}"]}),
            json!({"command": "npx", "args": ["paper", "$NAME"]}),
            json!({"command": "npx", "args": ["paper", "${home}"]}),
            json!({"command": "npx", "args": ["paper", "${env:A}${env:B}"]}),
            json!({"command": "npx", "args": ["paper", "Authorization:${env:TOKEN}"]}),
            json!({"command": "npx", "args": ["paper", "run"]}),
            json!({"command": "npx", "args": ["-c", "paper *"]}),
            json!({"command": "npx", "args": ["-c", "${env:NAME}"]}),
            json!({"command": "npx", "args": ["tsx", "${env:NAME}"]}),
            json!({"command": "uv", "args": ["run", "python", "*"]}),
            json!({"command": "docker", "args": ["exec", "paper", "sh", "${env:NAME}"]}),
            json!({"command": "sh", "args": ["${env:NAME}"]}),
            json!({"command": "watch", "args": ["npx", "run*"]}),
            json!({"command": "wrap", "args": ["npx", "run*"]}),
            json!({"command": "npx", "args": ["paper", "*"], "cwd": "skills/tool"}),
            json!({"command": "npx", "args": ["paper", "${env:NAME}"], "cwd": "~/way"}),
        ]);
        for fields in any {
            let short: String = fields.to_string().chars().take(200).collect();
            let reads = paths.reads(fields).unwrap();
            assert!(reads.code("notes/house.md"), "{short}");
            assert!(reads.code("mcp/other.toml"), "{short}");
        }

        let mut certain = vec![
            json!({"command": "paper-server"}),
            json!({"command": "python3", "args": ["-m", "skills.tool.serve"]}),
            json!({"command": "python3", "args": ["skills/tool/serve.py", "--title", "Paper tools"]}),
            json!({"command": "python3", "args": ["serve.py"], "cwd": "skills/tool"}),
            json!({"command": "sh", "args": ["-e", "skills/tool/run.sh"]}),
            json!({"command": "npx", "args": ["-y", "@paper/server@1.2.3"]}),
            json!({"command": "npx", "args": [
                "-y", "remote", "https://x.invalid/mcp?a=b&c=d",
                "--header", "Authorization: Bearer ${secret:token}",
            ]}),
            json!({"command": "docker", "args": ["exec", "-i", "-e", "TOKEN", "paper/server"]}),
            json!({"command": "uvx", "args": ["paper-server[cli]>=1.2"]}),
            json!({"command": "uvx", "args": ["--from", "paper[cli,web]!=1.3,<2", "paper"]}),
            json!({"command": "npx", "args": ["-y", "paper@1.*", "--allow", "*"]}),
            json!({"command": "/opt/bin/npx", "args": ["-y", "remote", "--header", "${env:AUTH}"]}),
            json!({"command": "npx", "args": ["paper", "${env:A}"], "cwd": paths.at("@/other")}),
            json!({"command": "java", "args": ["-cp", paths.at("@/other/paper.jar"), "Main"]}),
            json!({"command": "/opt/bin/server", "args": [paths.at("@/tool")]}),
            json!({"command": "/opt/bin/server", "args": ["--config", "skills/tool/conf.toml"]}),
        ];
        certain.extend(
            [
                "@/My Library/skills/tool/serve.py",
                "~/way/skills/tool/serve.py",
            ]
            .map(python),
        );
        // A setting that is one variable, or a secret, says nothing about a file.
        certain.extend(
            [
                "${env:REGION}",
                "${secret:token}",
                "{\"Authorization\": \"Bearer ${secret:token}\"}",
                "skills/tool/serve.py",
                "8080",
            ]
            .map(env),
        );
        for fields in certain {
            let short = fields.to_string();
            let reads = paths.reads(fields).unwrap();
            assert!(!reads.code("notes/house.md"), "{short}");
            assert!(!reads.code("skills/tool/run.md"), "{short}");
            assert!(reads.code("skills/tool/run.py"), "{short}");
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
