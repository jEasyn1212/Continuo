use super::{error, Host};
use continuo_core::{api::Policy, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Duration,
};
struct Inner {
    child: Mutex<Child>,
    input: Mutex<ChildStdin>,
    pending: Mutex<HashMap<u64, mpsc::Sender<Result<Value>>>>,
    alive: AtomicBool,
    next: AtomicU64,
}
impl Inner {
    fn fail(&self) {
        self.alive.store(false, Ordering::SeqCst);
        if let Ok(mut p) = self.pending.lock() {
            for (_, tx) in p.drain() {
                let _ = tx.send(Err(error(
                    "ssh_result_uncertain",
                    "SSH ended or timed out. A write may have completed; inspect before retrying",
                )));
            }
        }
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
        }
    }
}
impl Drop for Inner {
    fn drop(&mut self) {
        if let Ok(c) = self.child.get_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
pub(crate) struct Rpc {
    inner: Arc<Inner>,
    pub tools: Vec<Value>,
    pub version: Value,
}
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}
pub(crate) fn arguments(h: &Host, limit: Policy) -> Vec<String> {
    let p = h.permissions.policy(limit);
    let mut remote = format!(
        "exec {} --data-dir {} mcp",
        quote(&h.binary),
        quote(&h.data_dir)
    );
    for (on, flag) in [
        (p.writes, "--allow-writes"),
        (p.admin, "--allow-admin"),
        (p.sync, "--allow-sync"),
        (p.probes, "--allow-mcp-probes"),
        (p.processes, "--allow-managed-processes"),
    ] {
        if on {
            remote.push(' ');
            remote.push_str(flag);
        }
    }
    vec![
        "-T".into(),
        "-oBatchMode=yes".into(),
        "-oStrictHostKeyChecking=yes".into(),
        "-oConnectTimeout=8".into(),
        "-oServerAliveInterval=15".into(),
        "-oServerAliveCountMax=2".into(),
        "--".into(),
        h.destination.clone(),
        remote,
    ]
}
impl Rpc {
    pub fn connect(h: &Host, limit: Policy) -> Result<Self> {
        h.validate()?;
        Self::spawn(Command::new("/usr/bin/ssh").args(arguments(h, limit)))
    }
    fn spawn(command: &mut Command) -> Result<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| {
                error(
                    "ssh_unavailable",
                    "Could not start SSH; configure keys and a verified known_hosts entry first",
                )
            })?;
        let stdout = child.stdout.take().unwrap();
        let input = child.stdin.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut BufReader::new(stderr), &mut std::io::sink());
        });
        let inner = Arc::new(Inner {
            child: Mutex::new(child),
            input: Mutex::new(input),
            pending: Mutex::new(HashMap::new()),
            alive: AtomicBool::new(true),
            next: AtomicU64::new(0),
        });
        let weak = Arc::downgrade(&inner);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut bytes = vec![];
                let outcome = (|| -> std::io::Result<()> {
                    loop {
                        let b = reader.fill_buf()?;
                        if b.is_empty() {
                            return Err(std::io::ErrorKind::UnexpectedEof.into());
                        }
                        let n = b
                            .iter()
                            .position(|v| *v == b'\n')
                            .map(|n| n + 1)
                            .unwrap_or(b.len());
                        if bytes.len() + n > 16 * 1024 * 1024 {
                            return Err(std::io::ErrorKind::InvalidData.into());
                        }
                        let done = b[n - 1] == b'\n';
                        bytes.extend_from_slice(&b[..n]);
                        reader.consume(n);
                        if done {
                            return Ok(());
                        }
                    }
                })();
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                if outcome.is_err() {
                    inner.fail();
                    break;
                }
                let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
                    inner.fail();
                    break;
                };
                if v["jsonrpc"] != "2.0" {
                    inner.fail();
                    break;
                }
                if let Some(id) = v["id"].as_u64() {
                    if let Ok(mut p) = inner.pending.lock() {
                        if let Some(tx) = p.remove(&id) {
                            let result = if v.get("error").is_some() {
                                Err(error(
                                    "ssh_protocol_error",
                                    "Remote core rejected the request",
                                ))
                            } else if let Some(r) = v.get("result") {
                                Ok(r.clone())
                            } else {
                                Err(error(
                                    "ssh_protocol_error",
                                    "Invalid response from remote core",
                                ))
                            };
                            let _ = tx.send(result);
                        }
                    }
                }
            }
        });
        let mut rpc = Self {
            inner,
            tools: vec![],
            version: Value::Null,
        };
        let info=rpc.request("initialize",json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"continuo-ssh","version":"0.7.0"}}),Duration::from_secs(25))?;
        if info["serverInfo"]["name"] != "continuo" {
            rpc.inner.fail();
            return Err(error(
                "ssh_protocol_error",
                "Remote command is not a Continuo MCP server",
            ));
        }
        rpc.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        let catalog = rpc.request("tools/list", json!({}), Duration::from_secs(10))?;
        rpc.tools = catalog["tools"]
            .as_array()
            .cloned()
            .ok_or_else(|| error("ssh_protocol_error", "Missing remote operation catalog"))?;
        if !rpc
            .tools
            .iter()
            .any(|t| t["name"] == "continuo_system_status")
        {
            rpc.inner.fail();
            return Err(error(
                "ssh_protocol_error",
                "Remote core does not provide the required API",
            ));
        }
        rpc.version = if rpc
            .tools
            .iter()
            .any(|t| t["name"] == "continuo_system_version")
        {
            rpc.call("system.version", json!({}))?
        } else {
            json!({"version":info["serverInfo"]["version"],"features":[],"legacy":true})
        };
        Ok(rpc)
    }
    fn send(&self, v: Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(&v)?;
        if bytes.len() > 1024 * 1024 {
            return Err(error("ssh_input_limit", "RPC input exceeds 1 MiB"));
        }
        bytes.push(b'\n');
        let mut input = self
            .inner
            .input
            .lock()
            .map_err(|_| error("ssh_disconnected", "SSH input unavailable"))?;
        input
            .write_all(&bytes)
            .and_then(|_| input.flush())
            .map_err(|_| {
                self.inner.fail();
                error(
                    "ssh_result_uncertain",
                    "SSH write failed; inspect remote state before retrying",
                )
            })
    }
    fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        if !self.alive() {
            return Err(error(
                "ssh_disconnected",
                "Reconnect explicitly; no automatic replay",
            ));
        }
        let id = self.inner.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = mpsc::channel();
        {
            let mut p = self
                .inner
                .pending
                .lock()
                .map_err(|_| error("connection_busy", "SSH request state unavailable"))?;
            if p.len() >= 32 {
                return Err(error(
                    "connection_busy",
                    "Too many in-flight remote operations",
                ));
            }
            p.insert(id, tx);
        }
        // Cover a blocked stdin write as well as waiting for its response.
        let (done_tx, done_rx) = mpsc::channel();
        let watchdog = Arc::downgrade(&self.inner);
        std::thread::spawn(move || {
            if done_rx.recv_timeout(timeout).is_err() {
                if let Some(inner) = watchdog.upgrade() {
                    inner.fail();
                }
            }
        });
        struct Finish(mpsc::Sender<()>);
        impl Drop for Finish {
            fn drop(&mut self) {
                let _ = self.0.send(());
            }
        }
        let _finish = Finish(done_tx);
        if let Err(e) = self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
        {
            if let Ok(mut p) = self.inner.pending.lock() {
                p.remove(&id);
            }
            return Err(e);
        }
        match rx.recv_timeout(timeout) {
            Ok(r) => r,
            Err(_) => {
                self.inner.fail();
                Err(error(
                    "ssh_result_uncertain",
                    "SSH timed out; do not replay a write without inspecting remote state",
                ))
            }
        }
    }
    pub fn alive(&self) -> bool {
        self.inner.alive.load(Ordering::SeqCst)
    }
    pub fn call(&self, method: &str, params: Value) -> Result<Value> {
        let name = format!("continuo_{}", method.replace('.', "_"));
        if !self.tools.iter().any(|t| t["name"] == name) {
            return Err(error(
                "permission_denied",
                "This operation is not enabled on the remote host",
            ));
        }
        let response = self.request(
            "tools/call",
            json!({"name":name,"arguments":params}),
            Duration::from_secs(120),
        )?;
        let e = &response["structuredContent"];
        if e["api_version"] != "1" || !e["ok"].is_boolean() {
            return Err(error(
                "ssh_protocol_error",
                "Remote core returned an incompatible envelope",
            ));
        }
        if e["ok"] == true {
            Ok(e["data"].clone())
        } else {
            let error = continuo_core::Error::new(
                e["error"]["code"].as_str().unwrap_or("remote_error"),
                e["error"]["message"]
                    .as_str()
                    .unwrap_or("Remote operation failed"),
            );
            Err(if let Some(details) = e["error"].get("details") {
                error.details(details.clone())
            } else {
                error
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_shell_paths_are_quoted_and_request_permissions_are_narrowed() {
        let h = Host {
            id: "test".into(),
            label: "Test".into(),
            destination: "mini".into(),
            binary: "/opt/name'$(touch bad)/continuo".into(),
            data_dir: "/data/space name".into(),
            revision: "".into(),
            permissions: super::super::Permissions {
                writes: true,
                admin: true,
                sync: true,
                probes: true,
                processes: true,
            },
        };
        let args = arguments(&h, Policy::read_only());
        assert!(args.contains(&"-oStrictHostKeyChecking=yes".into()));
        assert!(args.contains(&"-oBatchMode=yes".into()));
        let command = args.last().unwrap();
        assert!(command.contains("'\\''"));
        assert!(!command.contains("--allow-"));
        assert!(command.contains("'/data/space name'"));
    }
    #[test]
    fn persistent_mcp_transport_runs_real_core_supports_concurrent_reads_and_detects_closed_pipe() {
        let t = tempfile::tempdir().unwrap();
        let binary =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/continuo");
        assert!(
            binary.is_file(),
            "Build the workspace CLI before this integration test"
        );
        let rpc = Arc::new(
            Rpc::spawn(Command::new(binary).args([
                "--data-dir",
                t.path().join("remote-vault").to_str().unwrap(),
                "mcp",
            ]))
            .unwrap(),
        );
        let mut threads = vec![];
        for _ in 0..4 {
            let r = rpc.clone();
            threads.push(std::thread::spawn(move || {
                r.call("system.status", json!({})).unwrap()
            }));
        }
        for thread in threads {
            assert!(thread.join().unwrap()["device_id"].is_string());
        }
        assert_eq!(
            rpc.call(
                "entity.create",
                json!({"kind":"task","name":"denied","data":{}})
            )
            .unwrap_err()
            .code,
            "permission_denied"
        );
        rpc.inner.fail();
        assert_eq!(
            rpc.call("system.status", json!({})).unwrap_err().code,
            "ssh_disconnected"
        );
    }
}
