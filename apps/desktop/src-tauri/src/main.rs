//! Continuo desktop App (D1): the React UI over the v2 local service.
//!
//! Every command is one `Service::call` from `Caller::app`. A change that needs local
//! confirmation first answers `needs_local_confirmation` with the exact request (binding,
//! summary, effects) for the App's own dialog; only after the person presses confirm in this
//! window does `api_confirm` run it again with `ApprovedBinding`, which approves that one
//! binding and refuses anything that changed since (`confirmation_stale`). The webview cannot
//! reach any other path, and the 0.7 execution manager and SSH hosts are gone.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use continuo_core::{
    v2::{
        contract::{
            ApprovedBinding, Caller, ConfirmationRequest, Decision, LegacyDirs, LocalConfirmer,
            Policy,
        },
        service::{envelope, Service, ServiceEnv},
    },
    Error, Result,
};
use serde_json::{json, Value};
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

struct App {
    env: ServiceEnv,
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
        .details(json!({
            "method": request.method,
            "binding": request.binding,
            "summary": request.summary,
            "effects": request.effects,
        })))),
        (result, _) => envelope(result),
    }
}

fn confirmed(env: ServiceEnv, method: &str, params: Value, binding: String) -> Value {
    let caller = Caller::app(Policy::FULL, Box::new(ApprovedBinding::new(binding)));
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

/// Only the App's own confirm button calls this, with the binding it showed.
#[tauri::command]
async fn api_confirm(
    app: tauri::State<'_, App>,
    method: String,
    params: Value,
    binding: String,
) -> std::result::Result<Value, ()> {
    let env = app.env.clone();
    Ok(
        tauri::async_runtime::spawn_blocking(move || confirmed(env, &method, params, binding))
            .await
            .unwrap_or_else(|_| unavailable()),
    )
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            use tauri::Manager;
            app.manage(App { env: env()? });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![api_call, api_confirm])
        .run(tauri::generate_context!())
        .expect("Continuo desktop failed to start");
}
