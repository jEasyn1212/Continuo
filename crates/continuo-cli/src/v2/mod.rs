//! `continuo-v2`: the batch-1 command line (A6). Every command is one catalog operation sent
//! through `Service::call`; the response envelope is printed as one JSON line on stdout and any
//! error exits non-zero. Diagnostics go to stderr and carry only fixed messages and codes.
//!
//! With a terminal on stdin the caller is `Caller::cli_interactive` and a high-risk plan is
//! confirmed at the terminal; otherwise it is `Caller::cli_batch`, which can never confirm and
//! only receives `needs_local_confirmation` with the binding to review. No flag or parameter
//! can stand in for that confirmation.
use continuo_core::{
    v2::{
        contract::{Caller, ConfirmationRequest, Decision, LegacyDirs, LocalConfirmer, Policy},
        service::{envelope, Service, ServiceEnv},
    },
    Error, Result,
};
use serde_json::{json, Map, Value};
use std::{
    io::{BufRead, IsTerminal, Write},
    path::PathBuf,
};

const USAGE: &str = "\
continuo-v2 init --repo PATH --device ID [--remote PATH]
continuo-v2 scan [--root PATH]...
continuo-v2 import --agent ID --root PATH [--select ID]... (--preview | --digest SHA256)
continuo-v2 plan [--target ID]
continuo-v2 apply [--target ID] [--plan SHA256]
continuo-v2 rollback [--target ID] [--receipt ID]
continuo-v2 sync
continuo-v2 describe | version

Output is one JSON envelope per call. Any error exits non-zero (2 for usage errors).
With a terminal on stdin, high-risk plans are confirmed at the prompt; without one,
they return needs_local_confirmation and nothing is changed.";

/// One parsed command: the catalog method and its parameters.
#[derive(Debug, PartialEq)]
pub struct Command {
    pub method: &'static str,
    pub params: Value,
}

fn usage(message: &str) -> Error {
    Error::new("usage", message)
}

/// Flags of one command: `(flag, parameter, repeatable)`.
type Spec = &'static [(&'static str, &'static str, bool)];

fn flags(
    args: &[String],
    spec: Spec,
    switches: &[&str],
) -> Result<(Map<String, Value>, Vec<String>)> {
    let mut params = Map::new();
    let mut set = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if switches.contains(&arg) {
            if set.iter().any(|s| s == arg) {
                return Err(usage("a switch is given twice"));
            }
            set.push(arg.to_owned());
            i += 1;
            continue;
        }
        let Some((_, key, repeat)) = spec.iter().find(|(flag, _, _)| *flag == arg) else {
            return Err(usage("unknown argument; see --help"));
        };
        let value = args
            .get(i + 1)
            .filter(|v| !v.starts_with("--"))
            .ok_or_else(|| usage("a flag needs a value"))?;
        if *repeat {
            params
                .entry(*key)
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .expect("array")
                .push(json!(value));
        } else if params.insert((*key).to_owned(), json!(value)).is_some() {
            return Err(usage("a flag is given twice"));
        }
        i += 2;
    }
    Ok((params, set))
}

fn require(params: &Map<String, Value>, keys: &[&str]) -> Result<()> {
    if keys.iter().all(|k| params.contains_key(*k)) {
        Ok(())
    } else {
        Err(usage("a required flag is missing; see --help"))
    }
}

pub fn parse(args: &[String]) -> Result<Command> {
    let (name, rest) = args
        .split_first()
        .ok_or_else(|| usage("no command; see --help"))?;
    let none: Spec = &[];
    let (method, (params, switches)) = match name.as_str() {
        "init" => {
            let parsed = flags(
                rest,
                &[
                    ("--repo", "repo", false),
                    ("--device", "device", false),
                    ("--remote", "remote", false),
                ],
                &[],
            )?;
            require(&parsed.0, &["repo", "device"])?;
            ("repo.init", parsed)
        }
        "scan" => (
            "local.scan",
            flags(rest, &[("--root", "roots", true)], &[])?,
        ),
        "import" => {
            let (mut params, switches) = flags(
                rest,
                &[
                    ("--agent", "agent", false),
                    ("--root", "root", false),
                    ("--select", "select", true),
                    ("--digest", "preview", false),
                ],
                &["--preview"],
            )?;
            require(&params, &["agent", "root"])?;
            let preview = switches.iter().any(|s| s == "--preview");
            let method = match (preview, params.contains_key("preview")) {
                (true, false) => "import.preview",
                (false, true) => "import.commit",
                _ => return Err(usage("import needs exactly one of --preview or --digest")),
            };
            if preview {
                params.remove("preview");
            }
            (method, (params, Vec::new()))
        }
        "plan" => (
            "local.plan",
            flags(rest, &[("--target", "target", false)], &[])?,
        ),
        "apply" => (
            "local.apply",
            flags(
                rest,
                &[("--target", "target", false), ("--plan", "plan", false)],
                &[],
            )?,
        ),
        "rollback" => (
            "local.rollback",
            flags(
                rest,
                &[
                    ("--target", "target", false),
                    ("--receipt", "receipt", false),
                ],
                &[],
            )?,
        ),
        "sync" => ("sync.run", flags(rest, none, &[])?),
        "describe" => ("system.describe", flags(rest, none, &[])?),
        "version" => ("system.version", flags(rest, none, &[])?),
        _ => return Err(usage("unknown command; see --help")),
    };
    debug_assert!(switches.is_empty());
    Ok(Command {
        method,
        params: Value::Object(params),
    })
}

/// Confirms at the terminal on stdin. Shows the redacted summary, effects and binding.
struct Terminal;

impl LocalConfirmer for Terminal {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        let mut err = std::io::stderr().lock();
        let _ = writeln!(
            err,
            "continuo-v2: {} needs your confirmation",
            request.method
        );
        for line in &request.summary {
            let _ = writeln!(err, "  {line}");
        }
        for effect in &request.effects.0 {
            let kind = serde_json::to_value(effect.kind).unwrap_or_default();
            let _ = writeln!(
                err,
                "  effect {}: {}",
                kind.as_str().unwrap_or("?"),
                effect.detail
            );
        }
        let _ = writeln!(err, "  binding {}", request.binding);
        let _ = write!(err, "Confirm? [y/N] ");
        let _ = err.flush();
        let mut answer = String::new();
        if std::io::stdin().lock().read_line(&mut answer).is_err() {
            return Decision::Decline;
        }
        match answer.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => Decision::Approve,
            _ => Decision::Decline,
        }
    }
}

fn service() -> Result<Service> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
        .ok_or_else(|| Error::new("out_of_scope", "HOME must be an absolute path"))?;
    let legacy = LegacyDirs::from_env(&home);
    Ok(Service::new(ServiceEnv::new(home, legacy)?))
}

fn caller() -> Caller {
    if std::io::stdin().is_terminal() {
        Caller::cli_interactive(Policy::FULL, Box::new(Terminal))
    } else {
        Caller::cli_batch(Policy::FULL)
    }
}

/// Run one invocation and return the process exit code.
pub fn main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return 0;
    }
    // No arguments is a usage error like any other: one JSON line, exit 2.
    let (result, code) = match parse(&args) {
        Err(e) => (Err(e), 2),
        Ok(command) => {
            let result = service().and_then(|s| s.call(&caller(), command.method, command.params));
            let code = i32::from(result.is_err());
            (result, code)
        }
    };
    // Both streams print the sanitized envelope, never the raw error.
    let envelope = envelope(result);
    if let Some(error) = envelope.get("error") {
        diagnose(error);
    }
    // Things the person has to do by hand (for example a duplicate the takeover removes).
    for step in envelope["data"]["manual_steps"]
        .as_array()
        .into_iter()
        .flatten()
    {
        eprintln!("continuo-v2: note: {}", step.as_str().unwrap_or_default());
    }
    println!("{envelope}");
    code
}

/// One stderr line per error, plus what to do next when the service says so (an interrupted
/// write: which paths, which journal, and the next step).
fn diagnose(error: &Value) {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let mut err = std::io::stderr().lock();
    let _ = writeln!(
        err,
        "continuo-v2: {}: {}",
        text(&error["code"]),
        text(&error["message"])
    );
    let details = &error["details"];
    if let Some(journal) = details["journal"].as_str() {
        let _ = writeln!(err, "  journal {journal}");
    }
    for path in details["paths"].as_array().into_iter().flatten() {
        let _ = writeln!(err, "  unresolved {}", text(path));
    }
    if let Some(next) = details["next"].as_str() {
        let _ = writeln!(err, "  next: {next}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn commands_map_to_catalog_operations() {
        let c = parse(&args(
            "import --agent claude-code --root ~/.claude --select a --select b --preview",
        ))
        .unwrap();
        assert_eq!(c.method, "import.preview");
        assert_eq!(
            c.params,
            json!({"agent": "claude-code", "root": "~/.claude", "select": ["a", "b"]})
        );
        let c = parse(&args("import --agent x --root /r --digest abc")).unwrap();
        assert_eq!(c.method, "import.commit");
        assert_eq!(c.params["preview"], "abc");
        assert_eq!(parse(&args("sync")).unwrap().method, "sync.run");
        for bad in [
            "import --agent x --root /r",
            "import --agent x --root /r --preview --digest a",
            "init --repo /r",
            "apply --plan",
            "apply --target a --target b",
            "sync --force",
            "push",
        ] {
            assert_eq!(parse(&args(bad)).unwrap_err().code, "usage", "{bad}");
        }
    }
}
