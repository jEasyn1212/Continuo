//! Continuo desktop App (D1): the React UI over the v2 local service.
//!
//! Every command is one `Service::call` from `Caller::app`. A change that needs local
//! confirmation first answers `needs_local_confirmation` with the exact request (binding,
//! summary, effects, assurance and confirmation code) so the webview can explain it. The
//! webview can only ask: `api_confirm` runs the call again, and when core asks for the
//! confirmation, Rust shows its own native dialog with the request core computed (never text
//! from the webview). Only a press of "确认" in that dialog approves, and only for the binding
//! the webview showed; anything that changed since is `confirmation_stale`. When the effects
//! need the device owner (review B M3), core then asks macOS for Touch ID or the login
//! password for that one binding (`continuo_core::v2::contract::owner`). The 0.7 execution
//! manager and SSH hosts are gone.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod checking;
mod dialog;
mod leaving;

use checking::Checks;
use continuo_core::{
    v2::{
        contract::{
            Caller, Cancel, ConfirmationRequest, Decision, LegacyDirs, LocalConfirmer, LocalInput,
            Policy,
        },
        service::{envelope, Service, ServiceEnv},
    },
    Error, Result,
};
use dialog::{Alert, Dialog, Typed};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

/// Records what would need confirmation and declines, so the App can show its dialog.
struct Present(Arc<Mutex<Option<ConfirmationRequest>>>);

impl LocalConfirmer for Present {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some(request.clone());
        }
        Decision::Decline
    }
}

/// `api_confirm`'s confirmer. The webview's binding only says which preview it showed; the
/// person still has to confirm core's own request in the native dialog.
struct Native {
    expected: String,
    dialog: Arc<dyn Dialog>,
}

impl LocalConfirmer for Native {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        if request.binding != self.expected {
            return Decision::Stale;
        }
        if self.dialog.ask(request) {
            Decision::Approve
        } else {
            Decision::Decline
        }
    }

    /// Asked for by core only after the confirmation (and macOS) approved this binding.
    fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
        Some(Arc::new(Typed(self.dialog.clone())))
    }
}

struct App {
    env: ServiceEnv,
    dialog: Arc<dyn Dialog>,
    checks: Arc<Checks>,
    calls: Arc<Calls>,
}

/// Calls the page may still stop, by the ticket it gave each.
#[derive(Default)]
struct Calls(Mutex<BTreeMap<String, Cancel>>);

impl Calls {
    fn begin(&self, ticket: &Option<String>) -> Cancel {
        let cancel = Cancel::new();
        if let (Some(ticket), Ok(mut calls)) = (ticket, self.0.lock()) {
            calls.insert(ticket.clone(), cancel.clone());
        }
        cancel
    }

    fn end(&self, ticket: &str) -> Option<Cancel> {
        self.0.lock().ok()?.remove(ticket)
    }
}

fn env() -> Result<ServiceEnv> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
        .ok_or_else(|| Error::new("out_of_scope", "HOME must be an absolute path"))?;
    let legacy = LegacyDirs::from_env(&home);
    Ok(ServiceEnv::new(home, legacy)?.for_page())
}

fn present(env: ServiceEnv, method: &str, params: Value, cancel: Cancel) -> Value {
    let shown = Arc::new(Mutex::new(None));
    let caller = Caller::app(Policy::FULL, Box::new(Present(shown.clone()))).with_cancel(cancel);
    let result = Service::new(env).call(&caller, method, params);
    let request = shown.lock().ok().and_then(|mut s| s.take());
    match (result, request) {
        (Err(e), Some(request)) if e.code == "confirmation_declined" => envelope(Err(Error::new(
            "needs_local_confirmation",
            "confirm this change in the Continuo App",
        )
        .details(request.fields()))),
        (result, _) => envelope(result),
    }
}

fn confirmed(
    env: ServiceEnv,
    dialog: Arc<dyn Dialog>,
    method: &str,
    params: Value,
    binding: String,
) -> Value {
    let native = Native {
        expected: binding,
        dialog,
    };
    let caller = Caller::app(Policy::FULL, Box::new(native));
    envelope(Service::new(env).call(&caller, method, params))
}

fn unavailable() -> Value {
    envelope(Err(Error::new(
        "service_unavailable",
        "Application operation failed",
    )))
}

#[tauri::command]
async fn api_call(
    app: tauri::State<'_, App>,
    method: String,
    params: Value,
    ticket: Option<String>,
) -> std::result::Result<Value, ()> {
    let env = app.env.clone();
    let checks = app.checks.clone();
    let cancel = app.calls.begin(&ticket);
    let answer = tauri::async_runtime::spawn_blocking(move || {
        let read = params["kind"] == "disclosure";
        let answer = present(env, &method, params, cancel);
        checks.after(&method, read, &answer);
        answer
    })
    .await
    .unwrap_or_else(|_| unavailable());
    if let Some(ticket) = &ticket {
        app.calls.end(ticket);
    }
    Ok(answer)
}

/// The person changed their mind about a call they are waiting for. Changes that are being made
/// are finished: core lets go of the token by then.
#[tauri::command]
fn api_cancel(app: tauri::State<'_, App>, ticket: String) {
    if let Some(cancel) = app.calls.end(&ticket) {
        cancel.cancel();
    }
}

/// The webview asks to confirm the preview it showed (`binding`). Nothing is approved until the
/// person confirms Rust's own dialog, and macOS verifies the owner when the effects need it.
#[tauri::command]
async fn api_confirm(
    app: tauri::State<'_, App>,
    method: String,
    params: Value,
    binding: String,
) -> std::result::Result<Value, ()> {
    let env = app.env.clone();
    let dialog = app.dialog.clone();
    let checks = app.checks.clone();
    Ok(tauri::async_runtime::spawn_blocking(move || {
        let read = params["kind"] == "disclosure";
        let answer = confirmed(env, dialog, &method, params, binding);
        checks.after(&method, read, &answer);
        answer
    })
    .await
    .unwrap_or_else(|_| unavailable()))
}

/// How the App's own last look at the remote ended. The page reads it again when the event
/// `continuo:checked` says there was another one.
#[tauri::command]
fn last_check(app: tauri::State<'_, App>) -> Value {
    app.checks.last()
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            use tauri::Manager;
            #[cfg(target_os = "macos")]
            let dialog: Arc<dyn Dialog> = Arc::new(Alert(app.handle().clone()));
            #[cfg(not(target_os = "macos"))]
            let dialog: Arc<dyn Dialog> = Arc::new(Alert);
            let env = env()?;
            let checks = Checks::new();
            let window = app.handle().clone();
            checks.clone().start(env.clone(), move || {
                for page in window.webview_windows().into_values() {
                    let _ = page.eval("dispatchEvent(new Event('continuo:checked'))");
                }
            });
            app.manage(App {
                env,
                dialog,
                checks,
                calls: Arc::default(),
            });
            #[cfg(target_os = "macos")]
            leaving::guard_quit();
            Ok(())
        })
        .on_window_event(|_, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if !leaving::may_leave() {
                    api.prevent_close();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            api_call,
            api_cancel,
            api_confirm,
            last_check,
            leaving::drafts
        ])
        .run(tauri::generate_context!())
        .expect("Continuo desktop failed to start");
}

#[cfg(test)]
mod tests {
    //! Review B M3: what the webview sends can never confirm by itself. These tests drive the
    //! same functions as the two commands against a temporary HOME and bare repository, with a
    //! scripted dialog and the core test double for the macOS verification.
    use super::*;
    use checking::Look;
    use continuo_core::v2::{
        contract::{
            owner::testing::{script, take_shown, Outcome},
            Assurance, ExposeSecret, Secret,
        },
        sync::cadence::Due,
    };
    use dialog::{dialog_text, DialogText, Question};
    use serde_json::json;
    use std::{
        collections::VecDeque,
        path::Path,
        process::Command,
        sync::atomic::{AtomicUsize, Ordering},
    };

    /// A call the person waits for to the end.
    fn present(env: ServiceEnv, method: &str, params: Value) -> Value {
        super::present(env, method, params, Cancel::new())
    }

    /// The person's answer in the native dialog, and how often it was shown.
    struct Scripted(bool, AtomicUsize, Mutex<Vec<String>>);

    impl Dialog for Scripted {
        fn ask(&self, request: &ConfirmationRequest) -> bool {
            self.1.fetch_add(1, Ordering::SeqCst);
            self.2.lock().unwrap().push(dialog_text(request).text);
            self.0
        }

        fn read(&self, _: Question) -> Option<Secret> {
            panic!("nothing to type here")
        }
    }

    /// Confirms everything and types what the script says; keeps what the fields said.
    #[derive(Default)]
    struct Typist {
        script: Mutex<VecDeque<Box<dyn Fn(&Question) -> Option<String> + Send>>>,
        shown: Mutex<Vec<String>>,
        phrase: Mutex<Option<String>>,
    }

    impl Typist {
        fn will(&self, answers: Vec<Box<dyn Fn(&Question) -> Option<String> + Send>>) {
            assert!(self.script.lock().unwrap().is_empty());
            self.script.lock().unwrap().extend(answers);
        }
    }

    impl Dialog for Typist {
        fn ask(&self, _: &ConfirmationRequest) -> bool {
            script([Outcome::Pass]);
            true
        }

        fn read(&self, question: Question) -> Option<Secret> {
            let next = self.script.lock().unwrap().pop_front();
            let typed = next.expect("asked once too often")(&question);
            if let Some(shown) = &question.shown {
                *self.phrase.lock().unwrap() = Some(shown.expose_secret().to_owned());
            }
            let said = format!("{}\n{}", question.title, question.text);
            self.shown.lock().unwrap().push(said);
            typed.map(|t| Secret::new(t.into_bytes()))
        }
    }

    struct Lab {
        _tmp: tempfile::TempDir,
        home: PathBuf,
        params: Value,
    }

    impl Lab {
        fn new() -> Self {
            let tmp = tempfile::TempDir::new().unwrap();
            let home = tmp.path().join("home");
            std::fs::create_dir_all(&home).unwrap();
            let remote = tmp.path().join("remote.git");
            std::fs::create_dir_all(&remote).unwrap();
            let ok = Command::new("git")
                .args([
                    "-c",
                    "core.hooksPath=/dev/null",
                    "init",
                    "--bare",
                    "--quiet",
                ])
                .current_dir(&remote)
                .env("GIT_ASKPASS", "/usr/bin/true")
                .env("GIT_TERMINAL_PROMPT", "0")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("HOME", &home)
                .status()
                .unwrap()
                .success();
            assert!(ok);
            let params = json!({
                "repo": "~/library",
                "device": "paper-desk",
                "remote": remote.to_str().unwrap(),
            });
            Self {
                _tmp: tmp,
                home,
                params,
            }
        }

        fn env(&self) -> ServiceEnv {
            let legacy = LegacyDirs::from_env(&self.home);
            ServiceEnv::new(self.home.clone(), legacy).unwrap()
        }

        /// What `api_call` answers: the request the webview would show.
        fn preview(&self) -> Value {
            let answer = present(self.env(), "repo.init", self.params.clone());
            assert_eq!(answer["ok"], false, "{answer}");
            assert_eq!(answer["error"]["code"], "needs_local_confirmation");
            answer["error"]["details"].clone()
        }

        fn confirm(&self, dialog: &Arc<Scripted>, binding: &str) -> Value {
            let dialog: Arc<dyn Dialog> = dialog.clone();
            confirmed(
                self.env(),
                dialog,
                "repo.init",
                self.params.clone(),
                binding.to_owned(),
            )
        }

        /// Fictional instructions of an agent, so that there is a layout.
        fn import(&self) {
            let claude = self.home.join(".claude");
            std::fs::create_dir_all(&claude).unwrap();
            // What npm leaves: the version without starting a program.
            let package = self
                .home
                .join(".local/lib/node_modules/@anthropic-ai/claude-code");
            std::fs::create_dir_all(&package).unwrap();
            std::fs::write(
                package.join("package.json"),
                r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#,
            )
            .unwrap();
            std::fs::write(claude.join("CLAUDE.md"), "Fold on paper lines.\n").unwrap();
            let mut params = json!({"agent": "claude-code", "root": "~/.claude"});
            let preview = present(self.env(), "import.preview", params.clone());
            params["preview"] = preview["data"]["digest"].clone();
            let imported = present(self.env(), "import.commit", params);
            assert_eq!(imported["ok"], true, "{imported}");
        }

        fn created(&self) -> bool {
            let state = Path::new(&self.home).join(".config/continuo/state");
            state.join("repo.toml").exists() || Path::new(&self.home).join("library").exists()
        }
    }

    fn dialog(answer: bool) -> Arc<Scripted> {
        Arc::new(Scripted(
            answer,
            AtomicUsize::new(0),
            Mutex::new(Vec::new()),
        ))
    }

    #[test]
    fn the_webview_binding_alone_never_confirms() {
        let lab = Lab::new();
        let details = lab.preview();
        assert_eq!(details["assurance"], "owner", "{details}");
        let binding = details["binding"].as_str().unwrap();
        // The exact binding, with macOS ready to pass, but nobody pressed confirm.
        let refused = dialog(false);
        script([Outcome::Pass]);
        let answer = lab.confirm(&refused, binding);
        assert_eq!(answer["error"]["code"], "confirmation_declined", "{answer}");
        assert_eq!(refused.1.load(Ordering::SeqCst), 1);
        assert!(
            take_shown().is_empty(),
            "macOS is asked only after the dialog"
        );
        assert!(!lab.created());
        // Another binding never reaches the dialog.
        let pressed = dialog(true);
        let answer = lab.confirm(&pressed, &"0".repeat(64));
        assert_eq!(answer["error"]["code"], "confirmation_stale", "{answer}");
        assert_eq!(pressed.1.load(Ordering::SeqCst), 0);
        assert!(!lab.created());
        let _ = take_shown();
    }

    #[test]
    fn a_high_risk_confirmation_needs_the_dialog_and_then_macos() {
        let lab = Lab::new();
        let details = lab.preview();
        let binding = details["binding"].as_str().unwrap();
        let code = details["code"].as_str().unwrap();
        let pressed = dialog(true);
        for (outcome, reason) in [
            (Outcome::Fail, "failed"),
            (Outcome::Cancel, "cancelled"),
            (Outcome::Unavailable, "unavailable"),
        ] {
            script([outcome]);
            let answer = lab.confirm(&pressed, binding);
            assert_eq!(answer["error"]["code"], "confirmation_declined", "{answer}");
            assert_eq!(answer["error"]["details"]["reason"], reason, "{answer}");
            assert!(!lab.created());
        }
        script([Outcome::Pass]);
        let answer = lab.confirm(&pressed, binding);
        assert_eq!(answer["ok"], true, "{answer}");
        assert!(lab.created());
        // The native dialog and every macOS prompt showed core's own code.
        let shown = pressed.2.lock().unwrap().clone();
        assert_eq!(shown.len(), 4);
        assert!(shown
            .iter()
            .all(|t| t.contains(code) && t.contains("Touch ID")));
        let prompts = take_shown();
        assert_eq!(prompts.len(), 4);
        assert!(prompts.iter().all(|p| p.contains(code)), "{prompts:?}");
    }

    /// The ticket stops the call it was given with and no other, also before it began to work.
    #[test]
    fn a_call_is_stopped_by_its_ticket() {
        let lab = Lab::new();
        let calls = Calls::default();
        let [one, other] = ["1", "2"].map(|t| calls.begin(&Some(t.to_owned())));
        let unnamed = calls.begin(&None);
        calls.end("1").unwrap().cancel();
        assert!(calls.end("1").is_none());
        assert!(!other.is_cancelled() && !unnamed.is_cancelled());
        let look = json!({"link": "https://source.invalid/art/paper-kit"});
        let answer = super::present(lab.env(), "vendor.preview_add", look, one);
        assert_eq!(answer["error"]["code"], "cancelled", "{answer}");
    }

    /// After three dialogs that did not pass neither window comes up again for a while, and the
    /// page learns how long already when it asks for the preview.
    #[test]
    fn after_three_refusals_no_dialog_comes_up_for_a_while() {
        let lab = Lab::new();
        let binding = lab.preview()["binding"].as_str().unwrap().to_owned();
        let pressed = dialog(true);
        for _ in 0..3 {
            script([Outcome::Cancel]);
            let answer = lab.confirm(&pressed, &binding);
            assert_eq!(answer["error"]["code"], "confirmation_declined", "{answer}");
        }
        let _ = take_shown();
        for answer in [
            lab.confirm(&pressed, &binding),
            present(lab.env(), "repo.init", lab.params.clone()),
        ] {
            assert_eq!(answer["error"]["code"], "needs_local_confirmation");
            let details = &answer["error"]["details"];
            assert_eq!(details["reason"], "owner_paused", "{answer}");
            assert!(details["wait_seconds"].as_u64().unwrap() > 0, "{answer}");
        }
        assert_eq!(pressed.1.load(Ordering::SeqCst), 3);
        assert!(take_shown().is_empty());
        assert!(!lab.created());
    }

    /// The files below `dir` that have `text` in them.
    fn holding(dir: &Path, text: &str) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                found.extend(holding(&path, text));
            } else if let Ok(all) = std::fs::read(&path) {
                if all.windows(text.len()).any(|w| w == text.as_bytes()) {
                    found.push(path);
                }
            }
        }
        found
    }

    /// The recovery passphrase and a secret value are typed in native fields: a wrong or empty
    /// answer is asked for again, closing the window changes nothing, and what was typed is in
    /// no answer and in no file.
    #[test]
    fn what_is_typed_in_the_app_reaches_neither_the_webview_nor_a_file() {
        const VALUE: &str = "mock-paper-value-7731";
        const WRONG: &str = "mock-not-the-passphrase";
        let lab = Lab::new();
        let typist = Arc::new(Typist::default());
        let run = |method: &str, params: Value| {
            let asked = present(lab.env(), method, params.clone());
            assert_eq!(
                asked["error"]["code"], "needs_local_confirmation",
                "{asked}"
            );
            let binding = asked["error"]["details"]["binding"].as_str().unwrap();
            let answer = confirmed(
                lab.env(),
                typist.clone(),
                method,
                params,
                binding.to_owned(),
            );
            assert!(typist.script.lock().unwrap().is_empty(), "{answer}");
            for typed in [Some(VALUE.to_owned()), Some(WRONG.to_owned())]
                .into_iter()
                .chain([typist.phrase.lock().unwrap().clone()])
                .flatten()
            {
                assert!(!answer.to_string().contains(&typed), "{method}");
                assert_eq!(holding(lab._tmp.path(), &typed), Vec::<PathBuf>::new());
            }
            answer
        };
        assert_eq!(run("repo.init", lab.params.clone())["ok"], true);
        let first = present(lab.env(), "sync.run", json!({}));
        assert_eq!(first["ok"], true, "{first}");
        assert_eq!(run("device.setup", json!({"backend": "file"}))["ok"], true);

        typist.will(vec![Box::new(|_| None)]);
        let closed = run("recovery.create", json!({}));
        assert_eq!(closed["error"]["code"], "confirmation_declined", "{closed}");
        assert_eq!(closed["error"]["details"]["reason"], "input_cancelled");
        typist.will(vec![
            Box::new(|_| Some(WRONG.into())),
            Box::new(|q| {
                assert!(q.text.starts_with("和显示的口令不一样"), "{}", q.text);
                Some(q.shown.as_ref().unwrap().expose_secret().to_owned())
            }),
        ]);
        let created = run("recovery.create", json!({}));
        assert_eq!(created["ok"], true, "{created}");

        typist.will(vec![
            Box::new(|q| {
                assert!(q.title.contains("「paper」") && q.shown.is_none());
                Some(String::new())
            }),
            Box::new(|_| Some(format!("{VALUE}\nsecond line"))),
            Box::new(|_| Some(format!("{VALUE}\n"))),
        ]);
        let saved = run("secret.set", json!({"id": "paper"}));
        assert_eq!(saved["data"], json!({"draft": "paper"}), "{saved}");
        let shown = typist.shown.lock().unwrap().join("\n");
        assert!(shown.contains("还没有输入") && shown.contains("只能是一行"));
        assert!(!shown.contains(VALUE) && !shown.contains(WRONG));
    }

    /// The App syncs by itself only once the person has read what is applied without asking:
    /// right after that, after a save, and when it is opened again. Nobody is asked anything.
    #[test]
    fn the_app_syncs_by_itself_only_after_the_first_use_text_was_read() {
        let lab = Lab::new();
        let remote = PathBuf::from(lab.params["remote"].as_str().unwrap());
        let pushed = || remote.join("refs/heads/main").exists();
        let look = |due| checking::look(&lab.env(), due);
        let not_now = |due| matches!(look(due), Look::NotNow) && !pushed();
        let round = |due| match look(due) {
            Look::Ended(done) => done,
            Look::NotNow => panic!("not now"),
            Look::GaveWay => panic!("gave way"),
        };
        let done = |answer: Value| {
            assert_eq!(answer["ok"], true, "{answer}");
            answer
        };
        assert!(not_now(Due::Fetch), "no library yet");
        assert!(!lab.created());
        let person = dialog(true);
        let binding = lab.preview()["binding"].as_str().unwrap().to_owned();
        script([Outcome::Pass]);
        done(lab.confirm(&person, &binding));
        lab.import();
        assert!(not_now(Due::Fetch) && not_now(Due::Publish));

        let checks = Checks::new();
        let (tell, told) = std::sync::mpsc::channel();
        checks.clone().start(lab.env(), move || {
            let _ = tell.send(());
        });
        while checks.waits() == 0 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let params = json!({"kind": "disclosure"});
        let asked = present(lab.env(), "sync.acknowledge", params.clone());
        checks.after("sync.acknowledge", true, &asked);
        let binding = asked["error"]["details"]["binding"].as_str().unwrap();
        let read = done(confirmed(
            lab.env(),
            person.clone(),
            "sync.acknowledge",
            params,
            binding.to_owned(),
        ));
        assert!(told.try_recv().is_err() && !pushed());
        checks.after("sync.acknowledge", true, &read);
        told.recv_timeout(std::time::Duration::from_secs(60))
            .unwrap();
        assert!(checks.last()["error"].is_null(), "{}", checks.last());
        assert!(pushed());
        let _ = take_shown();
        let shown = person.1.load(Ordering::SeqCst);

        // Opened again: a new process has only what is on disk.
        let again = round(Due::Fetch).unwrap();
        assert_eq!(again["remote"], again["head"], "{again}");
        // The round for a save only takes place when there is something to push.
        assert!(matches!(look(Due::Publish), Look::NotNow));
        let mut note = json!({"action": "write", "kind": "note", "id": "ink",
            "content": "---\ntitle: Ink\n---\nTest the colour first.\n"});
        let preview = done(present(lab.env(), "library.preview", note.clone()));
        note.as_object_mut().unwrap().remove("action");
        note["plan"] = preview["data"]["plan"].clone();
        done(present(lab.env(), "library.write", note));
        let busy = lab.env().round().unwrap();
        assert!(matches!(look(Due::Publish), Look::GaveWay));
        drop(busy);
        assert_eq!(round(Due::Publish).unwrap()["sent"], 1);

        std::fs::rename(&remote, remote.with_extension("away")).unwrap();
        assert!(round(Due::Fetch).is_err());
        assert_eq!(person.1.load(Ordering::SeqCst), shown);
        assert!(take_shown().is_empty());
    }

    /// `off` applies nothing without asking, so there is nothing to read first.
    #[test]
    fn with_automatic_applying_off_the_app_syncs_at_once() {
        let lab = Lab::new();
        let binding = lab.preview()["binding"].as_str().unwrap().to_owned();
        script([Outcome::Pass]);
        assert_eq!(lab.confirm(&dialog(true), &binding)["ok"], true);
        let _ = take_shown();
        lab.import();
        let local = lab.home.join(".config/continuo/local.toml");
        let text = std::fs::read_to_string(&local).unwrap();
        assert!(!text.contains("auto_apply"));
        std::fs::write(&local, format!("auto_apply = \"off\"\n{text}")).unwrap();
        let Look::Ended(Ok(round)) = checking::look(&lab.env(), Due::Fetch) else {
            panic!("no round");
        };
        assert_eq!(round["pushed"], true, "{round}");
    }

    /// Review B M3 recheck F1: the MCP server name from the report (screen clear, colour, a
    /// line that looks like another confirmation, a right-to-left override) reaches the native
    /// dialog and the macOS prompt only escaped, from the request `authorize` builds.
    #[test]
    fn a_hostile_server_name_reaches_the_dialog_only_escaped() {
        use continuo_core::v2::contract::{
            authorize, display::is_unsafe, owner, Caller, Confirm, ConfirmationBinding, EffectKind,
            Effects, LocalConfirmer, Policy,
        };
        const HOSTILE: &str =
            "paper\x1b[2J\x1b[1;31m\n确认 repo.init（确认码 0000-0000）：创建空库\u{202e}";
        struct Capture(Mutex<Vec<ConfirmationRequest>>);
        impl LocalConfirmer for Capture {
            fn confirm(&self, request: &ConfirmationRequest) -> Decision {
                self.0.lock().unwrap().push(request.clone());
                Decision::Decline
            }
        }
        let seen = std::sync::Arc::new(Capture(Mutex::new(Vec::new())));
        struct Shared(std::sync::Arc<Capture>);
        impl LocalConfirmer for Shared {
            fn confirm(&self, request: &ConfirmationRequest) -> Decision {
                self.0.confirm(request)
            }
        }
        let caller = Caller::app(Policy::FULL, Box::new(Shared(seen.clone())));
        let binding = ConfirmationBinding::new(
            "import.batch_commit",
            vec![format!("mcp:{HOSTILE}")],
            "0".repeat(64),
            "1".repeat(64),
            "2".repeat(64),
        );
        let mut effects = Effects::none();
        effects.push(
            EffectKind::McpConnection,
            Some(format!("~/.claude.json#{HOSTILE}")),
            format!("new MCP server {HOSTILE}"),
        );
        let summary = [format!("导入 MCP 服务器 {HOSTILE}")];
        let _ = authorize(Confirm::Always, &caller, &binding, &effects, &summary);
        let request = seen.0.lock().unwrap().pop().unwrap();
        assert_eq!(request.assurance, Assurance::Owner);
        let DialogText {
            title,
            text,
            details,
        } = dialog_text(&request);
        let reason = owner::reason(&request);
        for shown in [&title, &text, &details, &reason] {
            for line in shown.split('\n') {
                assert!(!line.chars().any(is_unsafe), "{line:?}");
                assert!(!line.starts_with("确认 repo.init"), "{line:?}");
            }
            assert!(!shown.contains('\x1b') && !shown.contains('\u{202e}'));
        }
        assert!(text.contains("paper\\x1b[2J"), "{text}");
        assert!(!reason.contains('\n'), "{reason}");
    }
}
