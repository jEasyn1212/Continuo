//! `continuo mcp`: the v2 MCP server over stdio (D1).
//!
//! - stdout carries only newline-delimited JSON-RPC; diagnostics go to stderr.
//! - A frame over 1 MiB is discarded without being buffered whole and answered with a parse
//!   error; the next frame is read normally.
//! - Every `tools/call` is one `Service::call` from an MCP (or, with `--client web`, Web)
//!   caller: neither can confirm, so anything that needs local confirmation answers
//!   `needs_local_confirmation` with the binding to review in the App or an interactive CLI.
//! - Calls run on worker threads, so `notifications/cancelled` is read while they run. The
//!   call's `Cancel` stops Git and returns before `commit`; a committing transaction finishes.
//!   A cancelled request gets no response (MCP cancellation).
use continuo_core::{
    v2::{
        contract::{Caller, Cancel, Policy},
        service::{envelope, Service, ServiceEnv},
    },
    Error, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{BufRead, Write},
    sync::{Arc, Mutex},
    thread::JoinHandle,
};

const VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
const LIMIT: usize = 1024 * 1024;
/// Calls in flight at once; more are refused, never queued without bound.
const WORKERS: usize = 8;

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub policy: Policy,
    /// The loopback Web bridge: `Caller::web` instead of `Caller::mcp`.
    pub web: bool,
}

impl Options {
    fn caller(&self) -> Caller {
        if self.web {
            Caller::web(self.policy)
        } else {
            Caller::mcp(self.policy)
        }
    }
}

type Output = Arc<Mutex<std::io::Stdout>>;
/// In-flight `tools/call` requests by JSON-RPC id (its JSON text).
type Flights = Arc<Mutex<HashMap<String, Cancel>>>;

fn send(output: &Output, message: &Value) {
    if let Ok(mut out) = output.lock() {
        let _ = writeln!(out, "{message}");
        let _ = out.flush();
    }
}

struct Server {
    env: ServiceEnv,
    options: Options,
    output: Output,
    flights: Flights,
    workers: Vec<JoinHandle<()>>,
    initialized: bool,
    ready: bool,
}

pub fn serve(env: ServiceEnv, options: Options) -> Result<()> {
    let mut server = Server {
        // The browser reads again; an agent that calls a tool wants the answer.
        env: if options.web { env.for_page() } else { env },
        options,
        output: Arc::new(Mutex::new(std::io::stdout())),
        flights: Arc::default(),
        workers: Vec::new(),
        initialized: false,
        ready: false,
    };
    let mut input = std::io::stdin().lock();
    loop {
        let (frame, eof) = read_frame(&mut input)?;
        match frame {
            Frame::None => {}
            Frame::Oversized => send(
                &server.output,
                &error(Value::Null, -32700, "Frame exceeds 1 MiB"),
            ),
            Frame::Line(line) => {
                let response = match serde_json::from_slice::<Value>(&line) {
                    Err(_) => Some(error(Value::Null, -32700, "Invalid JSON")),
                    Ok(request) => server.handle(request),
                };
                if let Some(response) = response {
                    send(&server.output, &response);
                }
            }
        }
        if eof {
            break;
        }
    }
    for worker in server.workers {
        let _ = worker.join();
    }
    Ok(())
}

enum Frame {
    None,
    Oversized,
    Line(Vec<u8>),
}

/// One newline-terminated frame, never holding more than 1 MiB of it.
fn read_frame(input: &mut impl BufRead) -> Result<(Frame, bool)> {
    let mut line = Vec::new();
    let mut oversized = false;
    loop {
        let available = input.fill_buf()?;
        if available.is_empty() {
            let frame = if oversized {
                Frame::Oversized
            } else if line.iter().all(u8::is_ascii_whitespace) {
                Frame::None
            } else {
                Frame::Line(line)
            };
            return Ok((frame, true));
        }
        let newline = available.iter().position(|b| *b == b'\n');
        let consumed = newline.map_or(available.len(), |i| i + 1);
        if !oversized && line.len() + consumed > LIMIT {
            oversized = true;
            line = Vec::new();
        }
        if !oversized {
            line.extend_from_slice(&available[..consumed]);
        }
        input.consume(consumed);
        if newline.is_some() {
            let frame = if oversized {
                Frame::Oversized
            } else if line.iter().all(u8::is_ascii_whitespace) {
                Frame::None
            } else {
                Frame::Line(line)
            };
            return Ok((frame, false));
        }
    }
}

impl Server {
    fn handle(&mut self, request: Value) -> Option<Value> {
        let id = request.get("id").cloned();
        let method = request.get("method").and_then(Value::as_str);
        if !request.is_object()
            || request.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
            || method.is_none()
            || id
                .as_ref()
                .is_some_and(|id| !id.is_string() && !id.is_number())
        {
            return Some(error(Value::Null, -32600, "Invalid JSON-RPC request"));
        }
        let method = method.expect("checked");
        let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
        let Some(id) = id else {
            self.notification(method, &params);
            return None;
        };
        if !params.is_object() {
            return Some(error(id, -32602, "params must be an object"));
        }
        match method {
            "initialize" => Some(self.initialize(id, &params)),
            "ping" => Some(success(id, json!({}))),
            _ if !self.ready => Some(error(
                id,
                -32002,
                "Complete initialize and notifications/initialized first",
            )),
            "tools/list" => Some(self.list(id, &params)),
            "tools/call" => self.call(id, &params),
            _ => Some(error(id, -32601, "Method not found")),
        }
    }

    fn notification(&mut self, method: &str, params: &Value) {
        match method {
            "notifications/initialized" if self.initialized => self.ready = true,
            "notifications/cancelled" => {
                let Some(target) = params.get("requestId") else {
                    return;
                };
                if let Ok(flights) = self.flights.lock() {
                    if let Some(cancel) = flights.get(&target.to_string()) {
                        cancel.cancel();
                    }
                }
            }
            _ => {}
        }
    }

    fn initialize(&mut self, id: Value, params: &Value) -> Value {
        if self.initialized {
            return error(id, -32600, "Already initialized");
        }
        let Some(requested) = params.get("protocolVersion").and_then(Value::as_str) else {
            return error(id, -32602, "protocolVersion is required");
        };
        if !params.get("capabilities").is_some_and(Value::is_object)
            || !params.get("clientInfo").is_some_and(Value::is_object)
        {
            return error(id, -32602, "capabilities and clientInfo are required");
        }
        let version = if VERSIONS.contains(&requested) {
            requested
        } else {
            VERSIONS[0]
        };
        self.initialized = true;
        success(
            id,
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "continuo", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Continuo keeps one personal library of agent instructions, \
                    skills and MCP servers, renders it into each agent's native files and syncs \
                    it through the user's own Git repository. Preview before you change \
                    anything. Operations that need a person's approval answer \
                    needs_local_confirmation with a binding: ask the person to confirm it in the \
                    Continuo App or an interactive terminal; no parameter can approve it. \
                    Personas are instructions, not a security boundary. Never put credentials \
                    into library entries.",
            }),
        )
    }

    fn list(&self, id: Value, params: &Value) -> Value {
        if params.get("cursor").is_some() {
            return error(id, -32602, "This catalog is not paginated");
        }
        let tools: Vec<Value> = Service::available(&self.options.caller())
            .into_iter()
            .map(|o| {
                json!({
                    "name": o.tool(),
                    "description": o.description,
                    "inputSchema": o.input_schema,
                    "annotations": {
                        "readOnlyHint": !o.access.write,
                        "destructiveHint": o.access.write,
                        "idempotentHint": !o.access.write,
                        "openWorldHint": o.access.network,
                    },
                })
            })
            .collect();
        success(id, json!({"tools": tools}))
    }

    fn call(&mut self, id: Value, params: &Value) -> Option<Value> {
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return Some(error(id, -32602, "Tool name is required"));
        };
        let caller = self.options.caller();
        let Some(op) = Service::available(&caller)
            .into_iter()
            .find(|o| o.tool() == name)
        else {
            return Some(error(id, -32602, "Tool is unknown or not enabled"));
        };
        let arguments = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        self.workers.retain(|w| !w.is_finished());
        let key = id.to_string();
        let cancel = Cancel::new();
        {
            let Ok(mut flights) = self.flights.lock() else {
                return Some(error(id, -32603, "Internal error"));
            };
            if flights.len() >= WORKERS {
                return Some(error(id, -32000, "Too many calls in flight"));
            }
            if flights.contains_key(&key) {
                return Some(error(id, -32600, "Request id is already in flight"));
            }
            flights.insert(key.clone(), cancel.clone());
        }
        let env = self.env.clone();
        let output = self.output.clone();
        let flights = self.flights.clone();
        let method = op.method;
        self.workers.push(std::thread::spawn(move || {
            let caller = caller.with_cancel(cancel.clone());
            let result = Service::new(env).call(&caller, method, arguments);
            let is_error = result.is_err();
            let data = envelope(result);
            let cancelled = {
                let mut flights = flights.lock().unwrap_or_else(|e| e.into_inner());
                flights.remove(&key);
                cancel.is_cancelled()
            };
            if !cancelled {
                send(
                    &output,
                    &success(
                        id,
                        json!({
                            "content": [{"type": "text", "text": data.to_string()}],
                            "structuredContent": data,
                            "isError": is_error,
                        }),
                    ),
                );
            }
        }));
        None
    }
}

fn success(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// Parse `mcp` flags: read-only by default; each capability is opted into separately.
pub fn options(args: &[String]) -> Result<Options> {
    let mut policy = Policy::READ_ONLY;
    let mut web = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--allow-writes" => policy.write = true,
            "--allow-network" => policy.network = true,
            "--allow-admin" => policy.admin = true,
            "--client" => {
                match args.get(i + 1).map(String::as_str) {
                    Some("web") => web = true,
                    Some("mcp") => web = false,
                    _ => return Err(Error::new("usage", "--client takes web or mcp")),
                }
                i += 1;
            }
            _ => return Err(Error::new("usage", "unknown mcp flag; see --help")),
        }
        i += 1;
    }
    Ok(Options { policy, web })
}
