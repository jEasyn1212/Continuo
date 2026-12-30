//! `continuo`: the formal command line (A6's `continuo-v2`, merged into the formal command by
//! D1). Every command is one catalog operation sent through `Service::call`; the response
//! envelope is printed as one JSON line on stdout and any error exits non-zero. Diagnostics go
//! to stderr and carry only fixed messages and codes. `continuo mcp` serves the same
//! operations over MCP (`mcp.rs`).
//!
//! On a controlling terminal in the foreground (`terminal.rs`) the caller is
//! `Caller::cli_interactive` and a plan that needs confirmation is confirmed there, with
//! secret values and passphrases typed with echo off. Otherwise it is `Caller::cli_batch`,
//! which can never confirm and only receives `needs_local_confirmation` with the binding to
//! review. No flag or parameter can stand in for that confirmation.
pub mod encrypt;
pub mod mcp;
mod terminal;

use continuo_core::{
    v2::{
        contract::{
            display::{bounded, is_unsafe, DETAIL_LIMIT},
            Caller, LegacyDirs, Policy,
        },
        service::{envelope, Service, ServiceEnv},
    },
    Error, Result,
};
use serde_json::{json, Map, Value};
use std::{
    collections::BTreeSet,
    io::{Read, Write},
    path::PathBuf,
};

const USAGE: &str = "\
continuo init --repo PATH --device ID [--remote PATH]
continuo join --repo PATH --device ID --remote URL
continuo device setup --backend file|keychain
continuo scan [--root PATH]...
continuo import --agent ID --root PATH [--select ID]... (--preview | --digest SHA256)
continuo plan [--target ID [--action abandon]]
continuo apply [--target ID [--action abandon]] [--plan SHA256]
continuo rollback [--target ID] [--receipt ID] [--plan SHA256]
continuo recover [--plan SHA256]
continuo status
continuo reclaim --target ID --path PATH --action reclaim|restore|unmanage [--locator TEXT]
                 [--plan SHA256]
continuo compose [--target ID]
continuo layout list | preview --layout ID | select --layout ID --plan SHA256
continuo layout vars [--layout ID]
continuo layout set [NAME=VALUE]... [--unset NAME]... [--plan SHA256]
continuo encrypt notes/ID.md | skills/ID
continuo vendor add LINK [--skill FOLDER[=ID]]... [--set ID] [--only AGENT]...
continuo vendor add REPO --commit OID --skill FOLDER[=ID]... [--branch NAME] [--set ID]
                    [--only AGENT]... [--plan SHA256]
continuo vendor update ID [--branch NAME] [--commit OID [--plan SHA256]]
continuo sync [--background]
continuo sync status | check
continuo sync resolve --entry KIND/ID --choice local|remote [--version SHA256]
continuo sync repair --action review_main|resume_import|abandon|normalize_paths|
                          skip_history|give_up|publish_again|rebuild_record
continuo sync remove-path-backup --commit OID
continuo sync rebuild [--path PATH]...
continuo unpin --item TARGET:SLOT:ID [--item ITEM]...
continuo acknowledge [--kind notices|summary|disclosure]
continuo held
continuo decide --item TARGET:SLOT:ID --decision accept|defer|revoke [--version SHA256] [--plan SHA256]
continuo decide --item ITEM --item ITEM ... --decision ...   (what one change of library code stopped)
continuo undo --record ID [--revert-repository]
continuo describe | version
continuo call METHOD [--input FILE|-]
continuo mcp [--allow-writes] [--allow-network] [--allow-admin] [--client mcp|web]

Output is one JSON envelope per call. Any error exits non-zero (2 for usage errors).
On a controlling terminal in the foreground, changes that need your confirmation are
confirmed at the prompt; otherwise they return needs_local_confirmation and nothing is
changed. MCP is read-only unless each capability is allowed; it can never confirm.
`sync --background` (the launchd template) never confirms anything, even on a terminal.";

/// One parsed command: the catalog method and its parameters.
#[derive(Debug, PartialEq)]
pub struct Command {
    pub method: &'static str,
    pub params: Value,
    /// `sync --background`: `Caller::background`, which never confirms.
    pub background: bool,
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

/// `item` when `--item` was given once, else `items`.
fn item_or_items(params: &mut Map<String, Value>) {
    let Some(Value::Array(mut items)) = params.remove("item") else {
        return;
    };
    if items.len() == 1 {
        params.insert("item".into(), items.remove(0));
    } else {
        let items = items.into_iter().map(|item| json!({ "item": item }));
        params.insert("items".into(), items.collect());
    }
}

pub fn parse(args: &[String]) -> Result<Command> {
    let (name, rest) = args
        .split_first()
        .ok_or_else(|| usage("no command; see --help"))?;
    let none: Spec = &[];
    let (method, (params, switches)) = match name.as_str() {
        "init" | "join" => {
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
            if name == "join" {
                require(&parsed.0, &["remote"])?;
                ("repo.join", parsed)
            } else {
                ("repo.init", parsed)
            }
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
            flags(
                rest,
                &[("--target", "target", false), ("--action", "action", false)],
                &[],
            )?,
        ),
        "apply" => (
            "local.apply",
            flags(
                rest,
                &[
                    ("--target", "target", false),
                    ("--action", "action", false),
                    ("--plan", "plan", false),
                ],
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
                    ("--plan", "plan", false),
                ],
                &[],
            )?,
        ),
        "recover" => (
            "local.recover",
            flags(rest, &[("--plan", "plan", false)], &[])?,
        ),
        "status" => ("local.status", flags(rest, none, &[])?),
        "reclaim" => {
            let parsed = flags(
                rest,
                &[
                    ("--target", "target", false),
                    ("--path", "path", false),
                    ("--locator", "locator", false),
                    ("--action", "action", false),
                    ("--plan", "plan", false),
                ],
                &[],
            )?;
            require(&parsed.0, &["target", "path", "action"])?;
            ("local.reclaim", parsed)
        }
        "compose" => (
            "compose.preview",
            flags(rest, &[("--target", "target", false)], &[])?,
        ),
        "layout" => {
            let (sub, rest) = rest
                .split_first()
                .ok_or_else(|| usage("layout needs list, preview, select, vars or set"))?;
            match sub.as_str() {
                "list" => ("layout.list", flags(rest, none, &[])?),
                "preview" => {
                    let parsed = flags(rest, &[("--layout", "layout", false)], &[])?;
                    require(&parsed.0, &["layout"])?;
                    ("layout.preview_switch", parsed)
                }
                "select" => {
                    let parsed = flags(
                        rest,
                        &[("--layout", "layout", false), ("--plan", "plan", false)],
                        &[],
                    )?;
                    require(&parsed.0, &["layout", "plan"])?;
                    ("layout.select", parsed)
                }
                "vars" => (
                    "layout.vars",
                    flags(rest, &[("--layout", "layout", false)], &[])?,
                ),
                // Without a plan: show what the values would change, and the plan to confirm.
                "set" => {
                    let given = rest.iter().take_while(|a| !a.starts_with("--")).count();
                    let (values, rest) = rest.split_at(given);
                    let spec: Spec = &[("--unset", "unset", true), ("--plan", "plan", false)];
                    let (mut params, set) = flags(rest, spec, &[])?;
                    let mut vars = Map::new();
                    for pair in values {
                        let (name, value) = pair
                            .split_once('=')
                            .ok_or_else(|| usage("a variable is given as NAME=VALUE"))?;
                        vars.insert(name.to_owned(), json!(value));
                    }
                    let unset = params.remove("unset").unwrap_or_default();
                    for name in unset.as_array().into_iter().flatten() {
                        vars.insert(name.as_str().unwrap_or_default().to_owned(), Value::Null);
                    }
                    if vars.is_empty() || vars.len() != given + unset.as_array().map_or(0, Vec::len)
                    {
                        return Err(usage(
                            "name each variable once, as NAME=VALUE or --unset NAME",
                        ));
                    }
                    let method = match params.contains_key("plan") {
                        true => "layout.set_vars",
                        false => "layout.preview_vars",
                    };
                    params.insert("vars".into(), Value::Object(vars));
                    (method, (params, set))
                }
                _ => return Err(usage("layout needs list, preview, select, vars or set")),
            }
        }
        "device" if rest.first().is_some_and(|s| s == "setup") => {
            let parsed = flags(&rest[1..], &[("--backend", "backend", false)], &[])?;
            require(&parsed.0, &["backend"])?;
            ("device.setup", parsed)
        }
        "encrypt" => {
            let (method, params) = encrypt::parse(rest)?;
            let Value::Object(params) = params else {
                return Err(usage("invalid encrypt arguments"));
            };
            (method, (params, Vec::new()))
        }
        "sync" if rest.first().is_some_and(|s| s == "status" || s == "check") => (
            if rest[0] == "status" {
                "sync.status"
            } else {
                "sync.check"
            },
            flags(&rest[1..], none, &[])?,
        ),
        "sync" if rest.first().is_some_and(|s| s == "resolve") => {
            let parsed = flags(
                &rest[1..],
                &[
                    ("--entry", "entry", false),
                    ("--choice", "choice", false),
                    ("--version", "version", false),
                ],
                &[],
            )?;
            require(&parsed.0, &["entry", "choice"])?;
            ("sync.resolve", parsed)
        }
        "sync" if rest.first().is_some_and(|s| s == "repair") => {
            let parsed = flags(&rest[1..], &[("--action", "action", false)], &[])?;
            require(&parsed.0, &["action"])?;
            ("sync.repair", parsed)
        }
        "sync" if rest.first().is_some_and(|s| s == "remove-path-backup") => {
            let parsed = flags(&rest[1..], &[("--commit", "commit", false)], &[])?;
            require(&parsed.0, &["commit"])?;
            ("sync.remove_path_backup", parsed)
        }
        "sync" if rest.first().is_some_and(|s| s == "rebuild") => (
            "sync.rebuild",
            flags(&rest[1..], &[("--path", "paths", true)], &[])?,
        ),
        // Without a commit: fetch and show which skills there are, or what adding some would do.
        "vendor" if rest.first().is_some_and(|s| s == "add") => {
            let (link, rest) = rest[1..]
                .split_first()
                .filter(|(link, _)| !link.starts_with("--"))
                .ok_or_else(|| usage("vendor add needs the address of a repository"))?;
            let (mut params, set) = flags(
                rest,
                &[
                    ("--skill", "skills", true),
                    ("--branch", "branch", false),
                    ("--commit", "commit", false),
                    ("--set", "set", false),
                    ("--only", "only", true),
                    ("--plan", "plan", false),
                ],
                &[],
            )?;
            params.insert("link".into(), json!(link));
            for skill in params
                .get_mut("skills")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                let named = skill.as_str().unwrap_or_default().to_owned();
                *skill = match named.rsplit_once('=') {
                    Some((path, id)) => json!({"path": path, "id": id}),
                    None => json!({ "path": named }),
                };
            }
            let add = params.contains_key("commit");
            if add {
                require(&params, &["skills"])?;
            } else if params.contains_key("plan") {
                return Err(usage("vendor add takes --plan only with --commit"));
            }
            let method = if add {
                "vendor.add"
            } else {
                "vendor.preview_add"
            };
            (method, (params, set))
        }
        // Without a commit: fetch and show what would change, and the commit to confirm.
        "vendor" if rest.first().is_some_and(|s| s == "update") => {
            let (id, rest) = rest[1..]
                .split_first()
                .filter(|(id, _)| !id.starts_with("--"))
                .ok_or_else(|| usage("vendor update needs the ID of a skill"))?;
            let (mut params, set) = flags(
                rest,
                &[
                    ("--branch", "branch", false),
                    ("--commit", "commit", false),
                    ("--plan", "plan", false),
                ],
                &[],
            )?;
            params.insert("id".into(), json!(id));
            let update = params.contains_key("commit");
            if !update && params.contains_key("plan") {
                return Err(usage("vendor update takes --plan only with --commit"));
            }
            let method = if update {
                "vendor.update"
            } else {
                "vendor.preview_update"
            };
            (method, (params, set))
        }
        "unpin" => {
            let mut parsed = flags(rest, &[("--item", "item", true)], &[])?;
            require(&parsed.0, &["item"])?;
            item_or_items(&mut parsed.0);
            ("sync.unpin", parsed)
        }
        "acknowledge" => (
            "sync.acknowledge",
            flags(rest, &[("--kind", "kind", false)], &[])?,
        ),
        "sync" => {
            let (params, switches) = flags(rest, none, &["--background"])?;
            return Ok(Command {
                method: "sync.run",
                params: Value::Object(params),
                background: !switches.is_empty(),
            });
        }
        "held" => ("sync.held", flags(rest, none, &[])?),
        "decide" => {
            let mut parsed = flags(
                rest,
                &[
                    ("--item", "item", true),
                    ("--decision", "decision", false),
                    ("--version", "version", false),
                    ("--plan", "plan", false),
                ],
                &[],
            )?;
            require(&parsed.0, &["item", "decision"])?;
            item_or_items(&mut parsed.0);
            if parsed.0.contains_key("items") && parsed.0.contains_key("version") {
                return Err(usage(
                    "--version goes with one --item; use --plan for several",
                ));
            }
            ("sync.decide", parsed)
        }
        "undo" => {
            let (mut params, switches) = flags(
                rest,
                &[("--record", "record", false)],
                &["--revert-repository"],
            )?;
            require(&params, &["record"])?;
            if !switches.is_empty() {
                params.insert("revert_repository".into(), json!(true));
            }
            ("sync.undo_apply", (params, Vec::new()))
        }
        "describe" => ("system.describe", flags(rest, none, &[])?),
        "version" => ("system.version", flags(rest, none, &[])?),
        "call" => return call_command(rest),
        _ => return Err(usage("unknown command; see --help")),
    };
    debug_assert!(switches.is_empty());
    Ok(Command {
        method,
        params: Value::Object(params),
        background: false,
    })
}

/// `call METHOD [--input FILE|-]`: any catalog operation with a JSON object as input. The
/// method must be in the catalog; reading `-` uses stdin, which then is not a terminal, so the
/// call can never confirm.
fn call_command(args: &[String]) -> Result<Command> {
    let (name, rest) = args
        .split_first()
        .ok_or_else(|| usage("call needs a method; see describe"))?;
    let method = continuo_core::v2::contract::operation(name)
        .map(|o| o.method)
        .ok_or_else(|| Error::new("unknown_method", "unknown method"))?;
    let (params, _) = flags(rest, &[("--input", "input", false)], &[])?;
    let params = match params.get("input").and_then(Value::as_str) {
        None => json!({}),
        Some(source) => {
            let mut bytes = Vec::new();
            let limit = INPUT_LIMIT as u64 + 1;
            if source == "-" {
                std::io::stdin()
                    .lock()
                    .take(limit)
                    .read_to_end(&mut bytes)?;
            } else {
                std::fs::File::open(source)
                    .map_err(|_| usage("cannot read the input file"))?
                    .take(limit)
                    .read_to_end(&mut bytes)?;
            }
            if bytes.len() > INPUT_LIMIT {
                return Err(Error::new("input_too_large", "input exceeds 1 MiB"));
            }
            serde_json::from_slice(&bytes)
                .map_err(|_| usage("the input must be one JSON object"))?
        }
    };
    if !params.is_object() {
        return Err(usage("the input must be one JSON object"));
    }
    Ok(Command {
        method,
        params,
        background: false,
    })
}

const INPUT_LIMIT: usize = 1024 * 1024;

fn service_env() -> Result<ServiceEnv> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
        .ok_or_else(|| Error::new("out_of_scope", "HOME must be an absolute path"))?;
    let legacy = LegacyDirs::from_env(&home);
    ServiceEnv::new(home, legacy)
}

fn caller() -> Caller {
    match terminal::Terminal::open() {
        Some(tty) => Caller::cli_interactive(Policy::FULL, Box::new(tty)),
        None => Caller::cli_batch(Policy::FULL),
    }
}

/// Run one invocation and return the process exit code.
pub fn main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("mcp") {
        // stdout belongs to JSON-RPC; a startup failure is reported on stderr only.
        let started = mcp::options(&args[1..])
            .and_then(|options| service_env().and_then(|env| mcp::serve(env, options)));
        return match started {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("continuo mcp: {}: {}", e.code, e.message);
                if e.code == "usage" {
                    2
                } else {
                    1
                }
            }
        };
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return 0;
    }
    // No arguments is a usage error like any other: one JSON line, exit 2.
    let (result, code) = match parse(&args) {
        Err(e) => (Err(e), 2),
        Ok(command) => {
            let caller = if command.background {
                Caller::background(Policy::FULL)
            } else {
                caller()
            };
            let result = service_env()
                .and_then(|env| Service::new(env).call(&caller, command.method, command.params));
            let code = i32::from(result.is_err());
            (result, code)
        }
    };
    // Both streams print the sanitized envelope, never the raw error.
    let envelope = envelope(result);
    if let Some(error) = envelope.get("error") {
        diagnose(error);
    }
    for note in notes(&envelope["data"]) {
        eprintln!("continuo: note: {note}");
    }
    println!("{envelope}");
    code
}

/// Things the person has to do by hand (for example a duplicate the takeover removes), and the
/// agents nothing is written for because of their version: a round goes on without them, so
/// the exit code does not tell.
fn notes(data: &Value) -> BTreeSet<String> {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let steps = list(&data["manual_steps"]).into_iter();
    let steps = steps.filter_map(|step| Some(step.as_str()?.to_owned()));
    // `sync.run`, `sync.held` and `local.status`.
    let landings = list(&data["targets"]).into_iter();
    let stopped = (list(&data["apply"]["stopped"]).into_iter())
        .chain(list(&data["stopped"]))
        .chain(landings.map(|landing| landing["stopped"].clone()));
    let stopped = stopped.filter_map(|s| {
        let (what, next) = (s["what"].as_str()?, s["next"].as_str()?);
        Some(format!("{what}，先不写它。{next}"))
    });
    steps.chain(stopped).collect()
}

/// One stderr line per error, plus what to do next when the service says so (an interrupted
/// write: which paths, which journal, and the next step).
fn diagnose(error: &Value) {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let mut err = std::io::stderr().lock();
    let _ = writeln!(
        err,
        "continuo: {}: {}",
        text(&error["code"]),
        text(&error["message"])
    );
    let details = &error["details"];
    if let Some(journal) = details["journal"].as_str() {
        let _ = writeln!(err, "  journal {journal}");
    }
    for path in details["paths"].as_array().into_iter().flatten() {
        let _ = writeln!(err, "  unresolved {}", bounded(&text(path), DETAIL_LIMIT));
    }
    let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |t| t.as_secs());
    for line in earlier(details, now) {
        let _ = writeln!(err, "  first: {line}");
    }
    let commands = finish_batch(details);
    for command in &commands {
        let _ = writeln!(err, "  {command}");
    }
    if let Some(next) = details["next"].as_str().filter(|_| commands.is_empty()) {
        let _ = writeln!(err, "  next: {next}");
    }
}

/// `value` as JSON in which every character that would act on the display, or not be seen, is
/// written as a number: what is read is what runs.
fn visible(value: &Value) -> String {
    let mut out = String::new();
    // Outside of strings JSON is plain ASCII, so this only meets characters of a string.
    for c in value.to_string().chars() {
        match is_unsafe(c) {
            true => (c.encode_utf16(&mut [0; 2]).iter())
                .for_each(|unit| out.push_str(&format!("\\u{unit:04x}"))),
            false => out.push(c),
        }
    }
    out
}

/// An interrupted takeover or revert is finished with `local.takeover_revert`, which has no
/// command of its own yet: the calls, each to be run as it is printed. The parameters come from
/// a file descriptor, because the confirmation needs the terminal on stdin.
fn finish_batch(details: &Value) -> Vec<String> {
    let known = |key: &str| details[key].as_array().is_some();
    let mentioned = |v: &Value| {
        v.as_str()
            .is_some_and(|n| n.contains("local.takeover_revert"))
    };
    if !mentioned(&details["next"]) && !(details["batch"].is_string() && known("restorable")) {
        return Vec::new();
    }
    let Some(batch) = details["batch"].as_str().filter(|_| known("paths")) else {
        // `continuo recover` changes nothing then, and says which files there are to decide.
        return match details["batch_id"].is_string() {
            true => vec!["continuo recover".to_owned()],
            false => Vec::new(),
        };
    };
    let list = |key: &str| details[key].as_array().cloned().unwrap_or_default();
    let (paths, restorable) = (list("paths"), list("restorable"));
    let call = |method: &str, keep: Vec<&Value>, restore: Vec<&Value>, copies: &str| {
        let mut params = json!({"batch": batch});
        if !keep.is_empty() {
            params["keep"] = json!(keep);
        }
        if !restore.is_empty() {
            params["restore"] = json!(restore);
        }
        for copy in list("edited_copies") {
            if let Some(link) = copy["link"].as_str() {
                params["copies"][link] = json!(copies);
            }
        }
        let quoted = visible(&params).replace('\'', r"'\''");
        format!("continuo call {method} --input <(printf %s '{quoted}')")
    };
    let revert = "local.takeover_revert";
    let keep = || paths.iter().collect::<Vec<_>>();
    let mut out = vec![
        "先看会改哪些文件，什么都不写：".to_owned(),
        call(
            "local.takeover_revert_preview",
            keep(),
            Vec::new(),
            "edited",
        ),
    ];
    let undecided = !paths.is_empty() || !list("edited_copies").is_empty();
    out.push(match undecided {
        true => "整批退回，改过的文件留着现在的样子：".to_owned(),
        false => "整批退回：".to_owned(),
    });
    out.push(call(revert, keep(), Vec::new(), "edited"));
    if !restorable.is_empty() || !list("edited_copies").is_empty() {
        let (back, stay) = paths.iter().partition(|p| restorable.contains(p));
        out.push("整批退回，改过的文件也换回接管以前的样子（现在的内容另存一份）：".to_owned());
        out.push(call(revert, stay, back, "original"));
    }
    out
}

/// What has to be taken back first (`details.first`), in that order: the command for each, how
/// long ago it was and which entries it is about.
fn earlier(details: &Value, now: u64) -> Vec<String> {
    let rows = details["first"].as_array().into_iter().flatten();
    rows.filter_map(|row| {
        let id = |name: &str| row[name].as_str();
        let command = match row["kind"].as_str()? {
            "apply" => format!("continuo rollback --receipt {}", id("receipt")?),
            "round" => format!("continuo undo --record {}", id("record")?),
            "takeover" => format!(
                "continuo call local.takeover_revert --input <(printf %s '{}')",
                json!({ "batch": id("batch")? })
            ),
            _ => return None,
        };
        let when = row["at"]
            .as_u64()
            .map(|at| match now.saturating_sub(at) / 60 {
                0 => "刚才，".to_owned(),
                m @ 1..=59 => format!("{m} 分钟前，"),
                m @ 60..=1439 => format!("{} 小时前，", m / 60),
                m => format!("{} 天前，", m / 1440),
            });
        let items = row["items"].as_array().into_iter().flatten();
        let items: Vec<&str> = items.filter_map(Value::as_str).collect();
        let when = when.unwrap_or_default();
        Some(format!("{command}  （{when}{}）", items.join("、")))
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn an_agent_that_is_not_written_is_named_with_what_to_do() {
        let stopped = json!({"agent": "codex", "reason": "version_unknown",
            "what": "认不出 Codex 的版本", "next": "放一个链接。"});
        let said = BTreeSet::from(["认不出 Codex 的版本，先不写它。放一个链接。".to_owned()]);
        for data in [
            json!({"apply": {"stopped": [stopped, stopped]}}),
            json!({"held": [], "stopped": [stopped]}),
            json!({"targets": [{"target": "a", "stopped": stopped}, {"target": "b"}]}),
        ] {
            assert_eq!(notes(&data), said, "{data}");
        }
        assert_eq!(notes(&json!({"manual_steps": ["x"]})).len(), 1);
        assert!(notes(&Value::Null).is_empty());
    }

    /// What it prints is run as it is: the parameters survive the shell.
    #[test]
    fn an_interrupted_batch_says_the_commands_that_finish_it() {
        let details = json!({
            "batch": "b1", "paths": ["/lab/it's/CLAUDE.md", "/lab/own.md"],
            "restorable": ["/lab/it's/CLAUDE.md"],
            "edited_copies": [{"link": "/lab/fold", "copy": "/lab/copy", "files": []}],
            "next": "local.takeover_revert_preview for this batch, then local.takeover_revert",
        });
        let commands: Vec<String> = finish_batch(&details)
            .into_iter()
            .filter(|line| line.starts_with("continuo call "))
            .collect();
        let expected = [
            (
                "local.takeover_revert_preview",
                json!({"batch": "b1", "copies": {"/lab/fold": "edited"},
                "keep": ["/lab/it's/CLAUDE.md", "/lab/own.md"]}),
            ),
            (
                "local.takeover_revert",
                json!({"batch": "b1", "copies": {"/lab/fold": "edited"},
                "keep": ["/lab/it's/CLAUDE.md", "/lab/own.md"]}),
            ),
            (
                "local.takeover_revert",
                json!({"batch": "b1", "copies": {"/lab/fold": "original"},
                "keep": ["/lab/own.md"], "restore": ["/lab/it's/CLAUDE.md"]}),
            ),
        ];
        assert_eq!(commands.len(), expected.len());
        for (command, (method, params)) in commands.iter().zip(expected) {
            let script = format!("continuo() {{ echo \"$2\"; cat \"$4\"; }}; {command}");
            let ran = std::process::Command::new("bash")
                .args(["-c", &script])
                .output();
            let said = String::from_utf8(ran.unwrap().stdout).unwrap();
            let (called, given) = said.split_once('\n').unwrap();
            assert_eq!(called, method);
            assert_eq!(serde_json::from_str::<Value>(given).unwrap(), params);
        }
        // A name that turns the line around, or hides something, is seen as it is and still
        // names the same file.
        let name = "/lab/\u{202e}dm.edualc\u{200b}\u{e0041}\u{7f}/it's 中文";
        let details = json!({"batch": "b1", "paths": [name], "restorable": []});
        let commands = finish_batch(&details);
        for line in &commands {
            assert!(!line.chars().any(is_unsafe), "{line:?}");
        }
        assert!(commands[1].contains(r"/lab/\u202edm.edualc\u200b\udb40\udc41\u007f/"));
        for shell in ["bash", "zsh"] {
            let script = format!("continuo() {{ cat \"$4\"; }}; {}", commands[3]);
            let ran = std::process::Command::new(shell)
                .args(["-c", &script])
                .output();
            // The Linux of the CI has no zsh.
            let Ok(ran) = ran else { continue };
            let given: Value = serde_json::from_slice(&ran.stdout).unwrap();
            assert_eq!(given["keep"], json!([name]), "{shell}");
        }
        // Where only the batch is known, the command that lists the rest.
        let marked = json!({"batch_id": "b1", "paths": [], "next": "local.takeover_revert"});
        assert_eq!(finish_batch(&marked), ["continuo recover"]);
        assert!(finish_batch(&json!({"next": "sync.run"})).is_empty());
    }

    #[test]
    fn what_has_to_go_back_first_is_a_command_each() {
        let first = json!([
            {"kind": "round", "record": "r", "at": 9_000, "items": ["codex:always:a", "b:mcp:c"]},
            {"kind": "apply", "receipt": "x", "at": 1_000, "items": ["codex:skill:s"]},
            {"kind": "takeover", "batch": "t", "items": ["codex:skill:s"]},
            {"kind": "of a later version", "items": []},
        ]);
        assert_eq!(
            earlier(&json!({ "first": first }), 9_010),
            [
                "continuo undo --record r  （刚才，codex:always:a、b:mcp:c）",
                "continuo rollback --receipt x  （2 小时前，codex:skill:s）",
                "continuo call local.takeover_revert --input <(printf %s '{\"batch\":\"t\"}')  （codex:skill:s）",
            ]
        );
        assert!(earlier(&json!({"next": "x"}), 0).is_empty());
        for line in ["undo --record r", "rollback --receipt x"] {
            assert!(parse(&args(line)).is_ok());
        }
    }

    #[test]
    fn join_requires_all_three_fields_and_has_no_confirmation_flag() {
        let c = parse(&args(
            "join --device beta --repo library --remote origin.git",
        ))
        .unwrap();
        assert_eq!(c.method, "repo.join");
        assert_eq!(
            c.params,
            json!({"repo":"library","device":"beta","remote":"origin.git"})
        );
        assert!(parse(&args("join --device beta --repo library")).is_err());
        assert!(parse(&args(
            "join --device beta --repo library --remote origin.git --yes"
        ))
        .is_err());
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
        assert!(!parse(&args("sync")).unwrap().background);
        assert!(parse(&args("sync --background")).unwrap().background);
        assert_eq!(parse(&args("sync status")).unwrap().method, "sync.status");
        assert_eq!(parse(&args("sync check")).unwrap().method, "sync.check");
        assert_eq!(
            parse(&args("sync resolve --entry notes/test --choice remote"))
                .unwrap()
                .method,
            "sync.resolve"
        );
        let setup = parse(&args("device setup --backend file")).unwrap();
        assert_eq!(setup.method, "device.setup");
        assert_eq!(setup.params, json!({"backend":"file"}));
        assert!(parse(&args("device setup")).is_err());
        let cleanup = parse(&args("sync remove-path-backup --commit abc")).unwrap();
        assert_eq!(cleanup.method, "sync.remove_path_backup");
        assert_eq!(cleanup.params, json!({"commit":"abc"}));
        assert!(parse(&args("sync remove-path-backup")).is_err());
        let repair = parse(&args("sync repair --action review_main")).unwrap();
        assert_eq!(repair.method, "sync.repair");
        assert_eq!(repair.params, json!({"action": "review_main"}));
        assert!(parse(&args("sync repair")).is_err());
        let look = parse(&args("vendor update fold --branch next")).unwrap();
        assert_eq!(look.method, "vendor.preview_update");
        assert_eq!(look.params, json!({"id": "fold", "branch": "next"}));
        let update = parse(&args("vendor update fold --commit abc")).unwrap();
        assert_eq!(update.method, "vendor.update");
        assert_eq!(update.params, json!({"id": "fold", "commit": "abc"}));
        let follow = parse(&args("vendor update fold --commit abc --branch next")).unwrap();
        assert_eq!(
            follow.params,
            json!({"id": "fold", "commit": "abc", "branch": "next"})
        );
        let look = parse(&args("vendor add https://source.invalid/art/kit")).unwrap();
        assert_eq!(look.method, "vendor.preview_add");
        assert_eq!(
            look.params,
            json!({"link": "https://source.invalid/art/kit"})
        );
        let add = "vendor add https://source.invalid/art/kit --commit abc --skill skills/fold \
                   --skill skills/cut=paper-cut --set common --only codex";
        let add = parse(&args(add)).unwrap();
        assert_eq!(add.method, "vendor.add");
        assert_eq!(
            add.params,
            json!({
                "link": "https://source.invalid/art/kit", "commit": "abc", "set": "common",
                "skills": [{"path": "skills/fold"}, {"path": "skills/cut", "id": "paper-cut"}],
                "only": ["codex"],
            })
        );
        for bad in ["", " --skill x", " kit --commit abc", " kit --plan x"] {
            assert!(parse(&args(&format!("vendor add{bad}"))).is_err());
        }
        for bad in ["", " --commit abc", " fold --plan x"] {
            assert!(parse(&args(&format!("vendor update{bad}"))).is_err());
        }
        let rebuild = parse(&args("sync rebuild --path notes/a.md --path notes/b.md")).unwrap();
        assert_eq!(rebuild.method, "sync.rebuild");
        assert_eq!(
            rebuild.params,
            json!({"paths": ["notes/a.md", "notes/b.md"]})
        );
        assert_eq!(
            parse(&args("unpin --item x:always:y")).unwrap().params,
            json!({"item": "x:always:y"})
        );
        let both = parse(&args("unpin --item a:mcp:y --item b:mcp:y")).unwrap();
        assert_eq!(both.method, "sync.unpin");
        assert_eq!(
            both.params,
            json!({"items": [{"item": "a:mcp:y"}, {"item": "b:mcp:y"}]})
        );
        assert!(parse(&args("unpin")).is_err());
        assert_eq!(
            parse(&args("acknowledge --kind notices")).unwrap().method,
            "sync.acknowledge"
        );
        assert_eq!(
            parse(&args("undo --record record --revert-repository"))
                .unwrap()
                .params["revert_repository"],
            true
        );
        assert_eq!(parse(&args("held")).unwrap().method, "sync.held");
        let d = parse(&args("decide --item desk:mcp:fold --decision accept")).unwrap();
        assert_eq!(d.method, "sync.decide");
        assert_eq!(d.params["item"], "desk:mcp:fold");
        assert!(parse(&args("decide --item desk:mcp:fold")).is_err());
        let d = parse(&args(
            "decide --item desk:mcp:fold --decision accept --version abc",
        ))
        .unwrap();
        assert_eq!(d.params["version"], "abc");
        let two = "decide --item a:mcp:fold --item b:mcp:fold --decision accept --plan abc";
        assert_eq!(
            parse(&args(two)).unwrap().params,
            json!({"items": [{"item": "a:mcp:fold"}, {"item": "b:mcp:fold"}], "decision": "accept", "plan": "abc"})
        );
        assert!(parse(&args(&format!("{two} --version abc"))).is_err());
        assert_eq!(
            parse(&args("undo --record r1")).unwrap().params["record"],
            "r1"
        );
        assert_eq!(parse(&args("status")).unwrap().method, "local.status");
        for verb in ["plan", "apply"] {
            let cmd = parse(&args(&format!("{verb} --target old --action abandon"))).unwrap();
            assert_eq!(cmd.method, format!("local.{verb}"));
            assert_eq!(cmd.params, json!({"target":"old","action":"abandon"}));
        }
        let c = parse(&args(
            "reclaim --target t --path ~/.claude/CLAUDE.md --action restore --locator m --plan abc",
        ))
        .unwrap();
        assert_eq!(c.method, "local.reclaim");
        assert_eq!(c.params["locator"], "m");
        assert_eq!(c.params["plan"], "abc");
        assert_eq!(
            parse(&args("rollback --receipt r1 --plan abc"))
                .unwrap()
                .params,
            json!({"receipt": "r1", "plan": "abc"})
        );
        assert_eq!(
            parse(&args("layout select --layout work --plan abc"))
                .unwrap()
                .method,
            "layout.select"
        );
        let set = parse(&args("layout set desk=~/Desk --unset code")).unwrap();
        assert_eq!(set.method, "layout.preview_vars");
        assert_eq!(
            set.params,
            json!({"vars": {"desk": "~/Desk", "code": null}})
        );
        let set = parse(&args("layout set desk=a=b --plan abc")).unwrap();
        assert_eq!(set.method, "layout.set_vars");
        assert_eq!(set.params, json!({"vars": {"desk": "a=b"}, "plan": "abc"}));
        for bad in ["", " desk", " --plan abc", " desk=x --unset desk"] {
            assert!(parse(&args(&format!("layout set{bad}"))).is_err(), "{bad}");
        }
        assert_eq!(
            parse(&args("encrypt notes/paper.md")).unwrap().params,
            json!({"kind": "note", "id": "paper"})
        );
        assert_eq!(
            parse(&args("call local.status")).unwrap().method,
            "local.status"
        );
        assert_eq!(
            parse(&args("call no.such")).unwrap_err().code,
            "unknown_method"
        );
        for bad in [
            "import --agent x --root /r",
            "import --agent x --root /r --preview --digest a",
            "init --repo /r",
            "apply --plan",
            "apply --target a --target b",
            "sync --force",
            "push",
            "reclaim --target t --path p",
            "layout",
            "layout select --layout work",
            "call",
            "call local.status --approve yes",
        ] {
            assert_eq!(parse(&args(bad)).unwrap_err().code, "usage", "{bad}");
        }
    }
}
