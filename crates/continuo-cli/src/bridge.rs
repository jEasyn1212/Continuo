//! MCP interface adapter backed by a local/SSH execution manager.
use continuo_client::{control_tool, tool_result, Manager};
use continuo_core::{Error, Result};
use serde_json::{json, Value};
use std::{
    io::{BufRead, Write},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
fn reply(output: &Arc<Mutex<std::io::Stdout>>, id: Value, result: Value) {
    if let Ok(mut out) = output.lock() {
        let _ = writeln!(out, "{}", json!({"jsonrpc":"2.0","id":id,"result":result}));
        let _ = out.flush();
    }
}
pub fn serve(manager: Manager) -> Result<()> {
    let manager = Arc::new(manager);
    let output = Arc::new(Mutex::new(std::io::stdout()));
    let pending = Arc::new(AtomicUsize::new(0));
    let mut workers = vec![];
    let mut initialized = false;
    let mut ready = false;
    let mut reader = std::io::stdin().lock();
    loop {
        let mut bytes = vec![];
        loop {
            let b = reader.fill_buf()?;
            if b.is_empty() {
                break;
            }
            let n = b
                .iter()
                .position(|v| *v == b'\n')
                .map(|n| n + 1)
                .unwrap_or(b.len());
            if bytes.len() + n > 1024 * 1024 {
                return Err(Error::new("frame_limit", "Bridge frame exceeds 1 MiB"));
            }
            let done = b[n - 1] == b'\n';
            bytes.extend_from_slice(&b[..n]);
            reader.consume(n);
            if done {
                break;
            }
        }
        if bytes.is_empty() {
            break;
        }
        let request: Value = serde_json::from_slice(&bytes)?;
        if request["jsonrpc"] != "2.0" || !request["method"].is_string() {
            return Err(Error::new("invalid_request", "Invalid bridge request"));
        }
        let method = request["method"].as_str().unwrap();
        if request.get("id").is_none() {
            if method == "notifications/initialized" && initialized {
                ready = true;
            }
            continue;
        }
        let id = request["id"].clone();
        let params = &request["params"];
        match method {
            "initialize" if !initialized => {
                initialized = true;
                let requested = params["protocolVersion"].as_str().unwrap_or("");
                let version = if ["2025-11-25", "2025-06-18", "2025-03-26"].contains(&requested) {
                    requested
                } else {
                    "2025-11-25"
                };
                reply(
                    &output,
                    id,
                    json!({"protocolVersion":version,"capabilities":{"tools":{"listChanged":true}},"serverInfo":{"name":"continuo-client","version":env!("CARGO_PKG_VERSION")}}),
                );
            }
            "ping" => reply(&output, id, json!({})),
            "tools/list" if ready => {
                let mut tools = manager.tools().unwrap_or_default();
                tools.push(control_tool());
                reply(&output, id, json!({"tools":tools}));
            }
            "tools/call" if ready => {
                if pending.load(Ordering::SeqCst) >= 32 {
                    reply(
                        &output,
                        id,
                        tool_result(Err(Error::new(
                            "connection_busy",
                            "Too many bridge requests",
                        ))),
                    );
                    continue;
                }
                let args = params["arguments"].clone();
                let name = params["name"].as_str().unwrap_or("").to_string();
                let epoch = params["_meta"]["execution_epoch"]
                    .as_str()
                    .map(str::to_string);
                let manager = manager.clone();
                let output = output.clone();
                let pending = pending.clone();
                pending.fetch_add(1, Ordering::SeqCst);
                workers.retain(|w: &std::thread::JoinHandle<()>| !w.is_finished());
                workers.push(std::thread::spawn(move || {
                    let result = if name == "continuo_connection_control" {
                        manager.control(
                            args["action"].as_str().unwrap_or(""),
                            args.get("params").cloned().unwrap_or(json!({})),
                        )
                    } else {
                        let method = continuo_core::api::operations()
                            .into_iter()
                            .find(|op| op.tool == name)
                            .map(|op| op.method);
                        match method {
                            Some(method) => manager.call(method, args, epoch.as_deref()),
                            None => Err(Error::new(
                                "permission_denied",
                                "Operation is unknown or not enabled",
                            )),
                        }
                    };
                    reply(&output, id, tool_result(result));
                    pending.fetch_sub(1, Ordering::SeqCst);
                }));
            }
            _ => {
                if let Ok(mut out) = output.lock() {
                    writeln!(
                        out,
                        "{}",
                        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32600,"message":"Initialize bridge before calling tools"}})
                    )?;
                    out.flush()?;
                }
            }
        }
    }
    for worker in workers {
        let _ = worker.join();
    }
    Ok(())
}
