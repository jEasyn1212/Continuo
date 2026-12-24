//! Nobody waits for an agent while holding the transaction lock. An agent that never answers
//! costs its own landings a round and delays only what needs its version; the lock is held for
//! this machine's own work alone (watched with [`locked`]).
use super::*;
use continuo_core::v2::{
    contract::{Cancel, TxLock},
    takeover::store::{load_state, save_state},
};
use std::{
    collections::BTreeSet,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

/// How long an agent may take here: long enough for the pages to be read meanwhile, also on a
/// busy machine.
const PATIENCE: Duration = Duration::from_secs(15);

fn patient(lab: &Lab) -> Service {
    Service::new(lab.service.env().clone().with_version_wait(PATIENCE))
}

/// Codex or Hermes, installed as a program that never answers. It writes down its process ID.
fn hangs(lab: &Lab, program: &str) {
    let says = match program {
        "codex" => ".local/lib/node_modules/@openai/codex/package.json",
        _ => ".hermes/hermes-agent/VERSION",
    };
    fs::remove_file(lab.home.join(says)).unwrap();
    let pids = pids(lab, program);
    let script = format!("echo $$ >> '{}'\nexec sleep 600", pids.display());
    stopped::run(&lab.home.join(".local/bin").join(program), &script);
}

fn pids(lab: &Lab, program: &str) -> PathBuf {
    lab.home.join(format!("{program}.pids"))
}

/// Wait until `program` is being asked.
fn asked(lab: &Lab, program: &str) {
    let until = Instant::now() + Duration::from_secs(60);
    while fs::read_to_string(pids(lab, program)).map_or(true, |all| !all.ends_with('\n')) {
        assert!(Instant::now() < until, "{program} was never started");
        thread::sleep(Duration::from_millis(10));
    }
}

/// What was seen of the transaction lock during a call.
struct Seen {
    /// Nobody else held it for longer. The machine's speed counts here, so it is only printed.
    longest: Duration,
    /// So many programs were being asked at the same time.
    together: usize,
}

/// Run `call`. Whoever waits for a program while holding the lock holds it for all of the
/// program's life, so the lock has to be free at some moment of each.
fn locked<T>(lab: &Lab, call: impl FnOnce() -> T) -> (T, Seen) {
    let started = || -> BTreeSet<i32> {
        let of = |program| fs::read_to_string(pids(lab, program)).unwrap_or_default();
        let all = of("codex") + &of("hermes");
        all.lines().map(|pid| pid.parse().unwrap()).collect()
    };
    // SAFETY: signal 0 only asks whether the process is there.
    let runs = |pid: &i32| unsafe { libc::kill(*pid, 0) } == 0;
    let (env, over) = (lab.service.env(), AtomicBool::new(false));
    thread::scope(|scope| {
        let watch = scope.spawn(|| {
            let (mut longest, mut since) = (Duration::ZERO, None);
            let (mut free, mut together) = (BTreeSet::new(), 0);
            while !over.load(Ordering::SeqCst) {
                match TxLock::acquire_within(env.guard(), env.paths(), Duration::ZERO) {
                    Ok(_lock) => {
                        since = None;
                        let asked: Vec<i32> = started().into_iter().filter(runs).collect();
                        together = together.max(asked.len());
                        free.extend(asked);
                    }
                    Err(_) => {
                        let since: &mut Instant = since.get_or_insert_with(Instant::now);
                        longest = longest.max(since.elapsed());
                    }
                }
                thread::sleep(Duration::from_millis(5));
            }
            (free, Seen { longest, together })
        });
        struct Over<'a>(&'a AtomicBool);
        impl Drop for Over<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let out = {
            let _over = Over(&over);
            call()
        };
        let (free, seen) = watch.join().unwrap();
        assert_eq!(
            free,
            started(),
            "the lock was held while a program was asked"
        );
        (out, seen)
    })
}

fn new_note(lab: &Lab) -> Value {
    let note =
        json!({"action": "write", "kind": "note", "id": "fresh", "content": "# Fresh\n\nA.\n"});
    let preview = lab.ok("library.preview", note);
    json!({"kind": "note", "id": "fresh", "content": "# Fresh\n\nA.\n", "plan": preview["plan"]})
}

fn holds(round: &Value) -> BTreeSet<&str> {
    let held = round["apply"]["held"].as_array().unwrap().iter();
    held.map(|h| {
        assert_eq!(h["reasons"], json!([{"reason": "no_answer"}]), "{h}");
        h["key"]["target"].as_str().unwrap()
    })
    .collect()
}

/// A save right after a round began, and what the pages read meanwhile. Before, the round held
/// the lock until the agent's time was over, and the save gave up with `busy`.
#[test]
fn a_save_and_the_pages_go_on_beside_a_round_that_asks() {
    let lab = Lab::new();
    three_agents(&lab);
    lab.take_over();
    lab.note("Something new.\n");
    let note = new_note(&lab);
    hangs(&lab, "hermes");
    let service = patient(&lab);
    let page = Service::new(service.env().clone().for_page());
    let batch = || Caller::cli_batch(Policy::FULL);
    let began = Instant::now();
    let ((), seen) = locked(&lab, || {
        thread::scope(|scope| {
            let round = scope.spawn(|| service.call(&batch(), "sync.run", json!({})).unwrap());
            asked(&lab, "hermes");
            let save = scope.spawn(|| service.call(&batch(), "library.write", note).unwrap());
            for method in ["library.list", "local.status", "sync.held"] {
                let began = Instant::now();
                let caller = Caller::web(Policy::FULL);
                let read = page.call(&caller, method, json!({})).unwrap();
                if method == "local.status" {
                    assert_eq!(read["asking"], json!(["hermes"]));
                }
                assert!(
                    began.elapsed() < PATIENCE,
                    "{method}: {:?}",
                    began.elapsed()
                );
            }
            assert_eq!(holds(&round.join().unwrap()), BTreeSet::from(["hermes"]));
            assert_eq!(save.join().unwrap()["written"], true);
        })
    });
    println!(
        "one silent: all {:?}, lock {:?}",
        began.elapsed(),
        seen.longest
    );
    assert!(lab.claude_md().contains("Something new."));
}

/// Two that do not answer are asked at the same time and cost the time of one.
#[test]
fn two_silent_agents_take_the_time_of_one() {
    let lab = Lab::new();
    three_agents(&lab);
    lab.take_over();
    lab.note("Something new.\n");
    for program in ["codex", "hermes"] {
        hangs(&lab, program);
    }
    let service = patient(&lab);
    let caller = Caller::cli_batch(Policy::FULL);
    let began = Instant::now();
    let (round, seen) = locked(&lab, || service.call(&caller, "sync.run", json!({})));
    println!(
        "two silent: round {:?}, lock {:?}",
        began.elapsed(),
        seen.longest
    );
    assert_eq!(holds(&round.unwrap()), BTreeSet::from(["codex", "hermes"]));
    assert_eq!(seen.together, 2, "one after the other");
    assert!(lab.claude_md().contains("Something new."));
}

/// Several operations at once that all need both answers: while the agents take their time,
/// whatever that is, the lock is free, and in the end all of them succeed.
#[test]
fn the_lock_is_free_while_several_operations_ask() {
    let lab = Lab::new();
    three_agents(&lab);
    lab.take_over();
    lab.note("Something new.\n");
    let note = new_note(&lab);
    let open = lab.home.join("open");
    for (program, says) in [
        ("codex", "codex-cli 0.177.4"),
        ("hermes", "Hermes Agent v0.22.5"),
    ] {
        hangs(&lab, program);
        let (pids, open) = (pids(&lab, program), open.display().to_string());
        let script = format!(
            "echo $$ >> '{}'\nuntil [ -e '{open}' ]; do sleep 0.05; done\necho '{says}'",
            pids.display()
        );
        stopped::run(&lab.home.join(".local/bin").join(program), &script);
    }
    let minutes = Duration::from_secs(300);
    let env = lab.service.env().clone().with_version_wait(minutes);
    let service = Service::new(env.with_lock_wait(Duration::from_secs(60)));
    let call = |method: &str, params: Value| {
        let caller = Caller::cli_batch(Policy::FULL);
        let out = service.call(&caller, method, params);
        out.unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
    };
    thread::scope(|scope| {
        let round = scope.spawn(|| call("sync.run", json!({})));
        let save = scope.spawn(|| call("library.write", note));
        for method in ["adapter.list", "local.status", "local.takeover_preview"] {
            scope.spawn(move || call(method, json!({})));
        }
        asked(&lab, "codex");
        asked(&lab, "hermes");
        // Each of them takes it for a moment, sees what it has to ask and gives it back.
        let mut free = 0;
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            let env = service.env();
            drop(env.lock().expect("held while the agents are asked"));
            free += 1;
            thread::sleep(Duration::from_millis(100));
        }
        assert!(free > 0);
        fs::write(&open, "").unwrap();
        let round = round.join().unwrap();
        assert_eq!(round["apply"].get("stopped"), None, "{round}");
        assert_eq!(save.join().unwrap()["written"], true);
    });
    for text in native(&lab) {
        assert!(text.contains("Something new."));
    }
}

/// Cancelled while the agents are asked: the call ends there, the program with it, and nothing
/// happened. The lock was free all the time.
#[test]
fn a_cancelled_round_stops_asking() {
    let lab = Lab::new();
    three_agents(&lab);
    lab.take_over();
    lab.note("Something new.\n");
    hangs(&lab, "hermes");
    let before = native(&lab);
    let env = lab.service.env().clone();
    let service = Service::new(env.with_version_wait(Duration::from_secs(300)));
    let cancel = Cancel::new();
    let caller = Caller::cli_batch(Policy::FULL).with_cancel(cancel.clone());
    let e = thread::scope(|scope| {
        let round = scope.spawn(|| service.call(&caller, "sync.run", json!({})));
        asked(&lab, "hermes");
        let env = lab.service.env();
        drop(TxLock::acquire_within(env.guard(), env.paths(), PATIENCE).unwrap());
        cancel.cancel();
        round.join().unwrap().unwrap_err()
    });
    assert_eq!(e.code, "cancelled", "{e}");
    let pid = fs::read_to_string(pids(&lab, "hermes")).unwrap();
    let alive = Command::new("/bin/kill").args(["-0", pid.trim()]).output();
    assert!(!alive.unwrap().status.success(), "{pid} still runs");
    assert_eq!(native(&lab), before);
}

/// The program that answered is not the one that is there when the lock is taken. The old
/// answer does not count: it is asked again, once.
#[test]
fn a_program_replaced_after_it_answered_is_asked_again() {
    let lab = waiting();
    let modes = |all: &str| {
        script(&lab, "ok", 1, "ok");
        fs::write(lab.home.join(".local/bin/fake/modes"), all).unwrap();
    };
    let before = native(&lab);

    // Another version by then: what was confirmed does not hold.
    modes("ok\nmoved\nnew\n");
    let e = accept(&lab, "codex").0.unwrap_err();
    assert_eq!(e.code, "confirmation_stale", "{e}");
    let changed = json!([{"agent": "codex", "before": "0.177.4", "now": "9.9.9"}]);
    assert_eq!(details(&e)["versions"], changed);
    assert_eq!((starts(&lab), native(&lab)), (3, before.clone()));

    // Replaced every time it is asked: it says so and stops.
    script(&lab, "moved", 1, "moved");
    let e = accept(&lab, "codex").0.unwrap_err();
    assert_eq!(e.code, "probe_failed", "{e}");
    assert!(e.message.contains("程序又换了"), "{e}");
    assert_eq!(details(&e)["agents"], json!({"codex": "replaced"}));
    assert_eq!((starts(&lab), native(&lab)), (3, before));
}

/// The same in a round: only its own landing waits, with the reason, and the next round goes on.
#[test]
fn a_program_that_keeps_being_replaced_holds_its_own_landing_only() {
    let lab = Lab::new();
    faked(&lab);
    lab.take_over();
    lab.note("Plain words.\n");
    script(&lab, "moved", 1, "moved");
    let round = lab.ok("sync.run", json!({}));
    assert_eq!(starts(&lab), 2);
    let stopped = &round["apply"]["stopped"];
    assert_eq!(stopped.as_array().unwrap().len(), 1, "{stopped}");
    assert_eq!(stopped[0]["target"], "codex");
    assert_eq!(stopped[0]["reason"], "no_answer");
    assert!(lab.claude_md().contains("Plain words."), "{round}");
    assert!(!agents_md(&lab).contains("Plain words."));

    // Replaced once, by the same version: asked again and written.
    script(&lab, "ok", 1, "moved");
    let round = lab.ok("sync.run", json!({}));
    assert_eq!(round["apply"].get("stopped"), None, "{round}");
    assert_eq!(starts(&lab), 2);
    assert!(agents_md(&lab).contains("Plain words."));
}

/// The layout dropped a landing, and Continuo does not write for the version its agent has:
/// taking it away waits for the version, not for the person.
#[test]
fn a_dropped_landing_waits_for_the_version_of_its_agent() {
    let lab = Lab::new();
    three_agents(&lab);
    lab.take_over();
    let codex = lab
        .home
        .join(".local/lib/node_modules/@openai/codex/package.json");
    let good = fs::read(&codex).unwrap();
    fs::write(&codex, r#"{"name":"@openai/codex","version":"9.9.9"}"#).unwrap();
    let layout = fs::read_to_string(lab.library().join("layouts/default.toml")).unwrap();
    let landing = "[[targets]]\nid = \"codex\"\nagent = \"codex\"\nhome = \"~/.codex\"\n";
    let less = layout.replace(landing, "");
    assert_ne!(less, layout);
    lab.reviewed_edit("layouts/default.toml", less.as_bytes());
    let before = native(&lab);

    let round = lab.ok("sync.run", json!({}));
    let says = round["apply"]["stopped"][0].clone();
    assert_eq!(says["target"], "codex");
    assert_eq!(says["reason"], "version_unsupported");
    assert_eq!(says["version"], "9.9.9");
    let list = lab.ok("sync.held", json!({}));
    assert_eq!(list["stopped"], json!([says]));
    let held = list["held"].as_array().unwrap();
    assert!(!held.is_empty());
    for h in held {
        assert_eq!(h["key"]["target"], "codex");
        assert_eq!(h["class"], "pause", "{h}");
        let reasons = h["reasons"].as_array().unwrap();
        assert!(reasons.contains(&json!({"reason": "version_unsupported"})));
    }
    let left = lab.ok("local.status", json!({}))["left"][0].clone();
    assert_eq!(left["target"], "codex");
    assert_eq!(left["stopped"]["what"], says["what"]);

    // Asking for it all the same says what is wrong, before anybody confirms anything.
    let item = json!({"item": held[0]["item"], "decision": "accept"});
    let (result, asked) = lab.confirmed("sync.decide", item.clone());
    let e = result.unwrap_err();
    assert_eq!((e.code.as_str(), asked.len()), ("blocked", 0), "{e}");
    assert!(e.message.starts_with(says["what"].as_str().unwrap()), "{e}");
    assert_eq!(details(&e)["reason"], "version_unsupported");
    assert_eq!(native(&lab), before);
    let e = lab.fail("local.plan", json!({"target": "codex"}), "blocked");
    assert_eq!(details(&e)["reason"], "version_unsupported");

    // With a version again the next round asks the person, and then it goes.
    fs::write(&codex, good).unwrap();
    let round = lab.ok("sync.run", json!({}));
    assert_eq!(round["apply"].get("stopped"), None);
    for h in round["apply"]["held"].as_array().unwrap() {
        assert_eq!(h["class"], "confirm", "{h}");
    }
    let (result, asked) = lab.confirmed("sync.decide", item);
    result.unwrap();
    assert_eq!(asked.len(), 1);
}

/// Before there is a library nothing is locked, but the agents are asked all the same: by the
/// call itself, or for the page when it looks again.
#[test]
fn a_machine_without_a_library_asks_its_agents() {
    let lab = Lab::new();
    fs::create_dir_all(lab.home.join(".codex")).unwrap();
    fs::write(lab.home.join(".codex/AGENTS.md"), "# Paper\n").unwrap();
    let says = "echo 'codex-cli 0.177.4'";
    fs::create_dir_all(lab.home.join(".local/bin")).unwrap();
    stopped::run(&lab.home.join(".local/bin/codex"), says);
    let codex = |list: &Value| {
        let mut all = list["adapters"].as_array().unwrap().iter();
        let found = all.find(|a| a["id"] == "codex").unwrap();
        found["instances"][0]["support"].clone()
    };
    let page = Service::new(lab.service.env().clone().for_page());
    let read = || {
        let caller = Caller::web(Policy::FULL);
        page.call(&caller, "adapter.list", json!({})).unwrap()
    };
    let until = Instant::now() + Duration::from_secs(60);
    let mut list = read();
    assert_eq!(codex(&list), "asking");
    while list.get("asking").is_some() {
        assert!(Instant::now() < until, "nobody asked");
        thread::sleep(Duration::from_millis(50));
        list = read();
    }
    assert_eq!(codex(&list), "supported");
    assert_eq!(codex(&lab.ok("adapter.list", json!({}))), "supported");
}

/// Confirms, and does something else to the machine while the person reads.
struct Meanwhile<F>(F);

impl<F: Fn() + Send + Sync> LocalConfirmer for Meanwhile<F> {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        (self.0)();
        continuo_core::v2::contract::owner::testing::approve(request)
    }
}

/// Another operation gives a takeover back while the person reads, and is cut off before the
/// round that follows. The one they confirm finishes that first. The round needs an agent this
/// operation never asked: it is asked with the lock free, in the same call. What the round comes
/// to is not looked at here.
#[test]
fn the_round_of_a_revert_that_was_cut_off_asks_whom_it_needs() {
    let lab = Lab::new();
    three_agents(&lab);
    let codex = json!({"target": "codex"});
    let (done, _) = lab.confirmed("local.apply", codex.clone());
    assert_eq!(done.unwrap()["writes"], 1);
    hangs(&lab, "hermes");
    let script = format!(
        "echo $$ >> '{}'\nsleep 1\necho 'Hermes Agent v0.22.5'",
        pids(&lab, "hermes").display()
    );
    stopped::run(&lab.home.join(".local/bin/hermes"), &script);
    let (env, asked) = (lab.service.env().clone(), pids(&lab, "hermes"));
    let cut_off = move || {
        assert!(!asked.exists(), "asked before");
        let mut state = load_state(env.paths()).unwrap();
        state.catch_up = true;
        save_state(&env.lock().unwrap(), &state).unwrap();
    };
    let caller = Caller::cli_interactive(Policy::FULL, Box::new(Meanwhile(cut_off)));
    // Taking a write back waits for no version. The landing is as if never applied after it,
    // so the person is asked.
    let (done, _) = locked(&lab, || lab.service.call(&caller, "local.rollback", codex));
    done.unwrap();
    let state = load_state(lab.service.env().paths()).unwrap();
    assert!(!state.catch_up, "the round is still to come");
    assert!(pids(&lab, "hermes").exists());
}
