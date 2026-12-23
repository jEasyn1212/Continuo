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
use continuo_core::{
    v2::{
        contract::{
            Assurance, Caller, ConfirmationRequest, Decision, LegacyDirs, LocalConfirmer, Policy,
        },
        service::{envelope, Service, ServiceEnv},
    },
    Error, Result,
};
use serde_json::Value;
use std::{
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

/// A window drawn by the App itself, outside the webview.
trait Dialog: Send + Sync {
    /// Show `request`; true only when the person pressed confirm in it.
    fn ask(&self, request: &ConfirmationRequest) -> bool;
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
}

/// What the native dialog shows, from core's request only.
struct DialogText {
    title: String,
    text: String,
    /// In a scrolling box below the text: digests and whatever else somebody may compare.
    details: String,
}

fn dialog_text(request: &ConfirmationRequest) -> DialogText {
    let shown = request.text();
    let mut text = shown.body.join("\n");
    text.push_str(&format!("\n\n确认码 {}", request.code()));
    if request.assurance == Assurance::Owner {
        text.push_str(
            "\n点「确认」后 macOS 会要求 Touch ID 或登录密码；系统框里应显示同一个确认码，否则请取消。",
        );
    }
    DialogText {
        title: format!("确认「{}」？", request.title),
        text,
        details: format!("详情\n{}", shown.details.join("\n")),
    }
}

/// `NSAlert` on the main thread; the calling worker waits for the answer.
#[cfg(target_os = "macos")]
struct Alert(tauri::AppHandle);

#[cfg(target_os = "macos")]
impl Dialog for Alert {
    fn ask(&self, request: &ConfirmationRequest) -> bool {
        let shown = dialog_text(request);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let shown = self.0.run_on_main_thread(move || {
            let _ = tx.send(alert(&shown));
        });
        shown.is_ok() && rx.recv().unwrap_or(false)
    }
}

#[cfg(target_os = "macos")]
fn alert(shown: &DialogText) -> bool {
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSAlert, NSAlertSecondButtonReturn, NSAlertStyle, NSBorderType, NSFont, NSScrollView,
        NSTextView,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(NSAlertStyle::Warning);
    alert.setMessageText(&NSString::from_str(&shown.title));
    alert.setInformativeText(&NSString::from_str(&shown.text));
    // Read-only text the person can scroll through and copy from, however long it is.
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(420.0, 110.0));
    let details = NSTextView::initWithFrame(NSTextView::alloc(mtm), frame);
    details.setEditable(false);
    details.setFont(Some(&NSFont::systemFontOfSize(11.0)));
    details.setString(&NSString::from_str(&shown.details));
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
    scroll.setBorderType(NSBorderType::BezelBorder);
    scroll.setHasVerticalScroller(true);
    scroll.setDocumentView(Some(&details));
    alert.setAccessoryView(Some(&scroll));
    // "取消" comes first, so Return cancels; confirming takes a click on "确认".
    alert.addButtonWithTitle(&NSString::from_str("取消"));
    alert.addButtonWithTitle(&NSString::from_str("确认"));
    alert.runModal() == NSAlertSecondButtonReturn
}

/// Outside macOS the App has no native dialog yet, so it never confirms (the CLI can, for
/// plans that only need presence).
#[cfg(not(target_os = "macos"))]
struct Alert;

#[cfg(not(target_os = "macos"))]
impl Dialog for Alert {
    fn ask(&self, _: &ConfirmationRequest) -> bool {
        false
    }
}

struct App {
    env: ServiceEnv,
    dialog: Arc<dyn Dialog>,
}

fn env() -> Result<ServiceEnv> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
        .ok_or_else(|| Error::new("out_of_scope", "HOME must be an absolute path"))?;
    let legacy = LegacyDirs::from_env(&home);
    ServiceEnv::new(home, legacy)
}

fn present(env: ServiceEnv, method: &str, params: Value) -> Value {
    let shown = Arc::new(Mutex::new(None));
    let caller = Caller::app(Policy::FULL, Box::new(Present(shown.clone())));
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
) -> std::result::Result<Value, ()> {
    let env = app.env.clone();
    Ok(
        tauri::async_runtime::spawn_blocking(move || present(env, &method, params))
            .await
            .unwrap_or_else(|_| unavailable()),
    )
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
    Ok(tauri::async_runtime::spawn_blocking(move || {
        confirmed(env, dialog, &method, params, binding)
    })
    .await
    .unwrap_or_else(|_| unavailable()))
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            use tauri::Manager;
            #[cfg(target_os = "macos")]
            let dialog: Arc<dyn Dialog> = Arc::new(Alert(app.handle().clone()));
            #[cfg(not(target_os = "macos"))]
            let dialog: Arc<dyn Dialog> = Arc::new(Alert);
            app.manage(App {
                env: env()?,
                dialog,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![api_call, api_confirm])
        .run(tauri::generate_context!())
        .expect("Continuo desktop failed to start");
}

#[cfg(test)]
mod tests {
    //! Review B M3: what the webview sends can never confirm by itself. These tests drive the
    //! same functions as the two commands against a temporary HOME and bare repository, with a
    //! scripted dialog and the core test double for the macOS verification.
    use super::*;
    use continuo_core::v2::contract::owner::testing::{script, take_shown, Outcome};
    use serde_json::json;
    use std::{path::Path, process::Command, sync::atomic::AtomicUsize, sync::atomic::Ordering};

    /// The person's answer in the native dialog, and how often it was shown.
    struct Scripted(bool, AtomicUsize, Mutex<Vec<String>>);

    impl Dialog for Scripted {
        fn ask(&self, request: &ConfirmationRequest) -> bool {
            self.1.fetch_add(1, Ordering::SeqCst);
            self.2.lock().unwrap().push(dialog_text(request).text);
            self.0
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

        fn created(&self) -> bool {
            Path::new(&self.home).join(".config").exists()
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
