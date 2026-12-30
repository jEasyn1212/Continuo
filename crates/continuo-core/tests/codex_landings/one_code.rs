//! There is one checkout of the library, so every connection that loads code from it runs the
//! same code (§12.16). Whatever happens, that is the code each of them was approved with.
use super::{at_once::checkout, decide::round, halfway::tree, *};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

pub(super) const SERVER: &str = "skills/tool/server.py";
const RUN: &str = "skills/fold/scripts/run.sh";
pub(super) const TRIO: [&str; 3] = ["claude-desk", "claude-trip", "codex"];

/// Where the agent of `target` has its connections, below home.
pub(super) fn file_of(target: &str) -> String {
    match target {
        "codex" => ".codex/config.toml".into(),
        "hermes-desk" => ".hermes/config.yaml".into(),
        claude => format!(".{claude}/.claude.json"),
    }
}

pub(super) fn ledger(lab: &Lab) -> Value {
    use continuo_core::v2::{effective::Ledger, writer::Writer};
    let paths = lab.service.env().paths();
    serde_json::to_value(Ledger::load(paths, &Writer::new(paths)).unwrap().ledger).unwrap()
}

/// The files in packages of the library that are no Markdown, each with its mode and blob.
type Code = BTreeMap<String, String>;

/// What commits have, which stays the same.
#[derive(Default)]
struct Seen {
    code: BTreeMap<String, Code>,
    text: BTreeMap<String, String>,
}

impl Seen {
    fn code(&mut self, lab: &Lab, commit: &str) -> &Code {
        self.code.entry(commit.to_owned()).or_insert_with(|| {
            let list = git(&lab.staging(), &["ls-tree", "-r", commit, "--", "skills"]);
            let row = |line: &str| {
                let (blob, path) = line.split_once('\t').unwrap();
                (path.to_owned(), blob.to_owned())
            };
            let mut all: Code = list.lines().map(row).collect();
            all.retain(|path, _| !path.ends_with(".md"));
            all
        })
    }

    /// The script [`RUN`] at `commit`.
    fn script(&mut self, lab: &Lab, commit: &str) -> &str {
        let blob = self.code(lab, commit)[RUN].clone();
        let id = blob.rsplit(' ').next().unwrap().to_owned();
        let text = self.text.entry(blob);
        text.or_insert_with(|| git(&lab.staging(), &["cat-file", "-p", &id]))
    }

    /// What is on disk in the checkout, in the same form.
    fn on_disk(&mut self, lab: &Lab) -> Code {
        use std::os::unix::fs::PermissionsExt;
        let mut all = self.code(lab, &checkout(lab)).clone();
        let files: Vec<PathBuf> = all.keys().map(|p| lab.library().join(p)).collect();
        let mut hash = vec!["hash-object"];
        hash.extend(files.iter().map(|file| file.to_str().unwrap()));
        let hashes = git(&lab.library(), &hash);
        for ((blob, file), hash) in all.values_mut().zip(&files).zip(hashes.lines()) {
            let mode = fs::metadata(file).unwrap().permissions().mode();
            let kind = if mode & 0o100 != 0 {
                "100755"
            } else {
                "100644"
            };
            *blob = format!("{kind} blob {hash}");
        }
        all
    }
}

/// What does not hold of this machine. Every connection that loads code from the checkout finds
/// what it was approved with, one that starts a skill finds that skill as it was approved, and so
/// does every skill an agent has. Where the library has other code by now, that waits for the
/// person or is listed as refused.
pub(super) fn odd(lab: &Lab) -> Vec<String> {
    odd_in(lab, &mut Seen::default())
}

fn odd_in(lab: &Lab, seen: &mut Seen) -> Vec<String> {
    let ledger = ledger(lab);
    let mut out = Vec::new();
    let there = seen.on_disk(lab);
    let head = lab.head();
    let newer = ledger["applied"] == head.as_str() && *seen.code(lab, &head) != there;
    let mut other = BTreeSet::new();
    for (target, landing) in ledger["landings"].as_object().unwrap() {
        for m in landing["target"]["mcp"].as_array().unwrap() {
            let id = m["id"].as_str().unwrap();
            if let Some(skill) = landing["bound"][id].get(0) {
                // Nothing starts it while the file is not there.
                if !lab.home.join(file_of(target)).exists() {
                    continue;
                }
                let native = native(lab, target, id);
                let runs = fs::read_to_string(native["command"].as_str().unwrap());
                let approved = seen.script(lab, skill["commit"].as_str().unwrap());
                if runs.as_ref().ok().map(|s| s.trim()) != Some(approved) {
                    out.push(format!("{target}:mcp:{id} starts {runs:?}"));
                }
                continue;
            }
            let commit = landing["commits"][format!("mcp:{id}")].as_str().unwrap();
            if *seen.code(lab, commit) != there {
                out.push(format!("{target}:mcp:{id} was approved at {commit}"));
            }
            if newer {
                other.insert(format!("{target}:mcp:{id}"));
            }
        }
        for s in landing["target"]["skills"].as_array().unwrap() {
            let id = s["id"].as_str().unwrap();
            let commit = landing["commits"][format!("skill:{id}")].as_str().unwrap();
            let root = match target.as_str() {
                "codex" => ".agents".to_owned(),
                "hermes-desk" => ".hermes".to_owned(),
                claude => format!(".{claude}"),
            };
            let has = text(lab, &format!("{root}/skills/{id}/scripts/run.sh"));
            if has.trim() != seen.script(lab, commit) {
                out.push(format!("{target}:skill:{id} is {has:?}"));
            }
        }
    }
    if !other.is_empty() {
        let list = lab.ok("sync.held", json!({}));
        let mut said: BTreeSet<String> = items(&list["held"]).into_keys().collect();
        for row in list["declined"].as_array().unwrap() {
            said.extend(items(&row["items"]).into_keys());
        }
        let hidden = other.difference(&said);
        out.extend(hidden.map(|item| format!("nothing says that {item} has other code to get")));
    }
    out
}

/// The connection `id` as the agent of `target` has it.
fn native(lab: &Lab, target: &str, id: &str) -> Value {
    let text = text(lab, &file_of(target));
    if target == "codex" {
        let config: toml::Value = toml::from_str(&text).unwrap();
        return serde_json::to_value(&config["mcp_servers"][id]).unwrap();
    }
    if target == "hermes-desk" {
        let config: Value = serde_yaml::from_str(&text).unwrap();
        return config["mcp_servers"][id].clone();
    }
    let config: Value = serde_json::from_str(&text).unwrap();
    config["mcpServers"][id].clone()
}

/// `item` → `version`.
fn items(rows: &Value) -> BTreeMap<String, Value> {
    let rows = rows.as_array().unwrap().iter();
    rows.map(|r| (r["item"].as_str().unwrap().to_owned(), r["version"].clone()))
        .collect()
}

pub(super) fn server(command: &str, args: &str) -> String {
    format!("transport = \"stdio\"\ncommand = \"{command}\"\nargs = [{args}]\n")
}

/// Three landings with a skill, a connection that starts it, and two that load code from the
/// checkout.
pub(super) fn trio() -> Lab {
    let lab = house();
    let skill = FOLD.replace("fold", "tool");
    let set = b"title = \"Shared\"\nalways = [\"house\"]\nskills = [\"fold\"]\nmcp = [\"crane\", \"kite\", \"press\"]\n";
    lab.reviewed(&[
        ("skills/tool/SKILL.md", skill.as_bytes(), false),
        (SERVER, b"zero = 0\n", false),
        ("skills/fold/SKILL.md", FOLD.as_bytes(), false),
        (RUN, b"#!/bin/sh\necho zero\n", true),
        (
            "mcp/crane.toml",
            server("python3", &format!("\"{SERVER}\"")).as_bytes(),
            false,
        ),
        (
            "mcp/kite.toml",
            server("npx", "\"paper-kite\"").as_bytes(),
            false,
        ),
        (
            "mcp/press.toml",
            b"transport = \"stdio\"\ncommand = \"${skill_dir:fold}/scripts/run.sh\"\n",
            false,
        ),
        ("sets/common.toml", set, false),
    ]);
    TRIO.map(|target| apply(&lab, target));
    lab
}

fn files_of(lab: &Lab) -> [Vec<u8>; 2] {
    [SERVER, RUN].map(|path| fs::read(lab.library().join(path)).unwrap())
}

/// Numbers that are the same in every run.
struct Dice(u64);

impl Dice {
    fn of(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as usize % sides
    }

    /// All of `rows`, or some of them.
    fn some(&mut self, rows: &Value) -> Vec<Value> {
        let mut all = rows.as_array().unwrap().clone();
        while all.len() > 1 && self.of(3) == 0 {
            all.remove(self.of(all.len()));
        }
        all
    }

    fn one<'v>(&mut self, rows: &'v Value) -> Option<&'v Value> {
        let rows = rows.as_array().unwrap();
        (!rows.is_empty()).then(|| &rows[self.of(rows.len())])
    }
}

/// The person saves `content`, as the page does.
pub(super) fn save(
    lab: &Lab,
    kind: &str,
    id: &str,
    path: Option<&str>,
    content: &str,
) -> Result<Value, Error> {
    let mut edit = json!({"kind": kind, "id": id, "content": content});
    edit["expected"] = lab.read(kind, id)["version"].clone();
    if let Some(path) = path {
        edit["path"] = json!(path);
        edit["executable"] = json!(path.ends_with(".sh"));
    }
    lab.confirmed("library.write", edit).0
}

/// Git dies while it writes `path` in the library checkout, or no longer does.
fn git_dies(lab: &Lab, path: &str, dies: bool) {
    let info = lab.staging().join("info");
    fs::create_dir_all(&info).unwrap();
    fs::write(info.join("attributes"), format!("{path} filter=other\n")).unwrap();
    let act = if dies { "kill -9 0" } else { ":" };
    let smudge = format!("sh -c '{act}; cat'");
    git(&lab.staging(), &["config", "filter.other.smudge", &smudge]);
}

/// One thing somebody does, at random: what it was, and what came of it.
fn step(lab: &Lab, dice: &mut Dice) -> (String, Result<Value, Error>) {
    let list = lab.ok("sync.held", json!({}));
    let decide = |params: Value| {
        let names: Vec<String> = items(&params["items"]).into_keys().collect();
        let what = format!("{} {}", params["decision"], names.join(" "));
        (what, lab.confirmed("sync.decide", params).0)
    };
    match dice.of(16) {
        // Saved here, or by another device: that waits for a round.
        0 | 1 => {
            let code = format!("n = {}\n", dice.of(4));
            (
                format!("code {code}"),
                save(lab, "skill", "tool", Some("server.py"), &code),
            )
        }
        2 => {
            let code = format!("#!/bin/sh\necho {}\n", dice.of(4));
            (
                format!("script {code}"),
                save(lab, "skill", "fold", Some("scripts/run.sh"), &code),
            )
        }
        3 => {
            let code = format!("n = {}\n", 10 + dice.of(90));
            // Its Git is not the one that dies: this process is in the same group.
            git_dies(lab, SERVER, false);
            lab.landed(&[(SERVER, code.as_bytes(), false)]);
            (format!("sent {code}"), Ok(Value::Null))
        }
        4 => {
            let body = note("House rules", &format!("Fold it {} times.\n", dice.of(90)));
            ("note".into(), save(lab, "note", "house", None, &body))
        }
        5 => {
            let args = format!("\"{SERVER}\", \"--n={}\"", dice.of(3));
            (
                format!("crane {args}"),
                save(lab, "mcp", "crane", None, &server("python3", &args)),
            )
        }
        6 | 7 | 8 => {
            let decision = ["accept", "accept", "revoke", "defer"][dice.of(4)];
            let Some(change) = dice.one(&list["code_changes"]) else {
                return ("round".into(), lab.batch("sync.run", json!({})));
            };
            decide(json!({"items": dice.some(&change["items"]), "decision": decision}))
        }
        9 => {
            let decision = ["accept", "revoke"][dice.of(2)];
            let Some(held) = dice.one(&list["held"]) else {
                return ("round".into(), lab.batch("sync.run", json!({})));
            };
            decide(json!({"items": [{"item": held["item"]}], "decision": decision}))
        }
        10 | 11 => {
            let Some(record) = dice.one(&list["records"]) else {
                return ("round".into(), lab.batch("sync.run", json!({})));
            };
            let params = json!({"record": record["id"]});
            (
                format!("undo {}", record["entries"]),
                lab.confirmed("sync.undo_apply", params).0,
            )
        }
        12 => {
            let target = TRIO[dice.of(3)];
            let method = ["local.apply", "local.rollback"][dice.of(2)];
            (
                format!("{method} {target}"),
                lab.confirmed(method, json!({"target": target})).0,
            )
        }
        // A file of an agent is moved away, and is back after a while. One that is there by then
        // is newer.
        13 | 14 => {
            let file = lab.home.join(file_of(TRIO[dice.of(3)]));
            let aside = file.with_extension("aside");
            let what = match (aside.exists(), file.exists()) {
                (false, false) => Ok("none"),
                (false, true) => fs::rename(&file, &aside).map(|()| "away"),
                (true, false) => fs::rename(&aside, &file).map(|()| "back"),
                (true, true) => fs::remove_file(&aside).map(|()| "newer than the one away"),
            };
            (
                format!("{} {}", what.unwrap(), file.display()),
                Ok(Value::Null),
            )
        }
        _ => {
            let Some(row) = dice.one(&list["declined"]) else {
                return ("round".into(), lab.batch("sync.run", json!({})));
            };
            let items = dice.some(&row["items"]);
            (
                format!("again, {} of it", items.len()),
                lab.confirmed("sync.unpin", json!({"items": items})).0,
            )
        }
    }
}

/// Thirty things in a row that a person, another device and a crash do to one machine, in an order
/// that nobody wrote down as a case. What is refused changes nothing, and [`odd`] holds after
/// every single one.
fn at_random(seed: u64) {
    let lab = trio();
    let mut dice = Dice(seed);
    let mut said = vec![format!("seed {seed}")];
    let mut seen = Seen::default();
    let state = |lab: &Lab| (tree(lab), checkout(lab), files_of(lab));
    assert_eq!(odd(&lab), Vec::<String>::new());
    for _ in 0..30 {
        let dies = dice.of(5) == 0;
        if dies {
            git_dies(&lab, SERVER, true);
        }
        let was = state(&lab);
        let (what, out) = step(&lab, &mut dice);
        git_dies(&lab, SERVER, false);
        let code = match &out {
            Err(e) => e.code.clone(),
            // A save is done even when what it does on this machine is not.
            Ok(v) => v["apply"]["error"]["code"]
                .as_str()
                .unwrap_or("ok")
                .to_owned(),
        };
        said.push(format!(
            "{what}{} → {code}",
            if dies { ", git dies" } else { "" }
        ));
        match code.as_str() {
            "ok" => {}
            "journal_pending" => {
                assert!(dies, "{said:#?}");
                let run = lab.ok("sync.run", json!({}));
                assert!(run["apply"]["error"].is_null(), "{said:#?} {run:#}");
            }
            "invalid_params" | "blocked" | "not_found" | "already_exists" | "external_change" => {
                assert!(state(&lab) == was, "{said:#?} {out:?}");
            }
            _ => panic!("{said:#?} {out:?}"),
        }
        let odd = odd_in(&lab, &mut seen);
        assert!(odd.is_empty(), "{odd:#?} after {said:#?} {out:#?}");
    }
}

#[test]
fn what_runs_is_what_was_approved_1() {
    at_random(1);
}

#[test]
fn what_runs_is_what_was_approved_2() {
    at_random(2);
}

#[test]
fn what_runs_is_what_was_approved_3() {
    at_random(3);
}

/// Found by a review: the file of one landing was away while the others were accepted.
#[test]
fn what_runs_is_what_was_approved_115() {
    at_random(115);
}

/// The same for longer, by hand.
#[test]
#[ignore = "takes many minutes"]
fn what_runs_is_what_was_approved_at_length() {
    for seed in 4..20 {
        at_random(seed);
        eprintln!("seed {seed} holds");
    }
}

const CHILD: [&str; 2] = ["CONTINUO_ONE_CODE_HOME", "CONTINUO_ONE_CODE_CALL"];

/// Not a test of its own: the process [`killed`] starts.
#[test]
fn a_process_to_be_killed() {
    let [Ok(home), Ok(call)] = CHILD.map(std::env::var) else {
        return;
    };
    let home = PathBuf::from(home);
    let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
    let lab = Lab {
        _tmp: TempDir::new().unwrap(),
        home,
        service: Service::new(env),
    };
    let call: Value = serde_json::from_str(&call).unwrap();
    done(lab.confirmed(call["method"].as_str().unwrap(), call["params"].clone()));
}

/// `method` runs in a process of its own that is killed `after` it began to write.
fn killed(lab: &Lab, method: &str, params: Value, after: Duration) {
    let journal = lab.home.join(".config/continuo/state/writer/journal.json");
    let call = json!({"method": method, "params": params}).to_string();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "codex_landings::one_code::a_process_to_be_killed",
        ])
        .envs(CHILD.into_iter().zip([lab.home.to_str().unwrap(), &call]))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    while !journal.exists() && child.try_wait().unwrap().is_none() {}
    std::thread::sleep(after);
    child.kill().unwrap();
    child.wait().unwrap();
}

/// The whole process is killed while it accepts, and while it takes that back: afterwards all of
/// it is done or none, whichever way the next round ends it.
#[test]
fn a_process_that_is_killed() {
    let lab = trio();
    let mut n = 0;
    for after in [0, 2, 5, 10, 20, 40, 80] {
        n += 1;
        save(
            &lab,
            "skill",
            "tool",
            Some("server.py"),
            &format!("n = {n}\n"),
        )
        .unwrap();
        let change = lab.ok("sync.held", json!({}))["code_changes"][0].clone();
        let all = json!({"items": change["items"], "decision": "accept"});
        killed(&lab, "sync.decide", all, Duration::from_millis(after));
        round(&lab);
        assert_eq!(odd(&lab), Vec::<String>::new(), "accept, {after} ms");
        let list = lab.ok("sync.held", json!({}));
        if let Some(left) = list["code_changes"].get(0) {
            assert_eq!(left["items"], change["items"]);
            done(lab.confirmed(
                "sync.decide",
                json!({"items": left["items"], "decision": "accept"}),
            ));
        }
        assert_eq!(checkout(&lab), lab.head());
        let record = lab.ok("sync.held", json!({}))["records"][0]["id"].clone();
        let undo = json!({ "record": record });
        killed(&lab, "sync.undo_apply", undo, Duration::from_millis(after));
        round(&lab);
        assert_eq!(odd(&lab), Vec::<String>::new(), "undo, {after} ms");
    }
}
