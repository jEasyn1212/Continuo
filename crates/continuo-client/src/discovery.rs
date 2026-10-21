//! Read-only SSH discovery: fixed script, bounded output, no credentials or profile contents.
use super::{error, path, Host, Permissions};
use continuo_core::Result;
use serde_json::{json, Value};
use std::{
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}
const SCRIPT: &str = r#"
continuo_probe_binary=$1
continuo_probe_data=$2
if [ -z "$continuo_probe_binary" ]; then
  continuo_probe_binary=$(command -v continuo 2>/dev/null || true)
  if [ -z "$continuo_probe_binary" ]; then
    for continuo_probe_candidate in "$HOME/.local/bin/continuo" /opt/homebrew/bin/continuo /usr/local/bin/continuo "$HOME/Applications/Continuo-support/bin/continuo"; do
      if [ -x "$continuo_probe_candidate" ]; then continuo_probe_binary=$continuo_probe_candidate; break; fi
    done
  fi
fi
if [ -z "$continuo_probe_data" ]; then continuo_probe_data="$HOME/.continuo"; fi
printf 'CONTINUO_PROBE_V1\n%s\n%s\n' "$continuo_probe_binary" "$continuo_probe_data"
if [ -n "$continuo_probe_binary" ] && [ -x "$continuo_probe_binary" ]; then
  "$continuo_probe_binary" --help 2>/dev/null | head -n 1
else printf 'missing\n'; fi
if [ -d "$continuo_probe_data" ]; then printf 'existing\n'; else printf 'new\n'; fi
"#;
pub fn probe(params: &Value) -> Result<Value> {
    let destination = params["destination"]
        .as_str()
        .ok_or_else(|| error("invalid_connection", "SSH destination required"))?;
    let binary = params["binary"].as_str().unwrap_or("");
    let data = params["data_dir"].as_str().unwrap_or("");
    Host {
        id: String::new(),
        label: "Probe".into(),
        destination: destination.into(),
        binary: if binary.is_empty() {
            "/probe".into()
        } else {
            binary.into()
        },
        data_dir: if data.is_empty() {
            "/probe".into()
        } else {
            data.into()
        },
        permissions: Permissions::default(),
        revision: String::new(),
    }
    .validate()?;
    let remote = format!(
        "sh -c {} -- {} {}",
        quote(SCRIPT),
        quote(binary),
        quote(data)
    );
    let mut child = Command::new("/usr/bin/ssh")
        .args([
            "-T",
            "-oBatchMode=yes",
            "-oStrictHostKeyChecking=yes",
            "-oConnectTimeout=8",
            "-oServerAliveInterval=5",
            "-oServerAliveCountMax=2",
            "--",
            destination,
            &remote,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| error("ssh_unavailable", "OpenSSH is unavailable"))?;
    let stderr = child.stderr.take().unwrap();
    let (error_tx, error_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.take(8193).read_to_string(&mut text);
        let _ = error_tx.send(text);
    });
    let output = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = output.take(16385).read_to_string(&mut text);
        let _ = tx.send(text);
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error(
                "ssh_timeout",
                "SSH detection timed out; check the network and authentication",
            ));
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let text = rx
        .recv_timeout(Duration::from_secs(1))
        .map_err(|_| error("ssh_protocol_error", "Invalid discovery response"))?;
    if !status.success() {
        return Err(classify(
            &error_rx
                .recv_timeout(Duration::from_secs(1))
                .unwrap_or_default(),
        ));
    }
    parse(&text)
}
fn classify(stderr: &str) -> continuo_core::Error {
    let (code, message) = if stderr.contains("Host key verification failed")
        || stderr.contains("REMOTE HOST IDENTIFICATION HAS CHANGED")
    {
        (
            "ssh_host_key",
            "主机指纹未验证或已变更，请先在终端核对；不会自动接受新指纹。",
        )
    } else if stderr.contains("Permission denied") {
        (
            "ssh_authentication",
            "SSH 认证失败，请核对密钥、账号和密钥代理。",
        )
    } else if stderr.contains("Could not resolve hostname") {
        (
            "ssh_hostname",
            "无法解析 SSH 主机，请检查别名和 ~/.ssh/config。",
        )
    } else if stderr.contains("Connection refused") {
        ("ssh_refused", "远端拒绝连接，请检查 SSH 服务和端口。")
    } else if ["timed out", "No route to host", "Network is unreachable"]
        .iter()
        .any(|v| stderr.contains(v))
    {
        ("ssh_network", "网络无法到达远端，请先检查内网和路由。")
    } else {
        (
            "ssh_unavailable",
            "SSH 连接未完成，请先在终端验证系统 SSH 别名。",
        )
    };
    error(code, message)
}
fn parse(text: &str) -> Result<Value> {
    if text.len() > 16384 {
        return Err(error(
            "ssh_protocol_error",
            "Discovery output exceeded its limit",
        ));
    }
    let lines: Vec<_> = text.lines().collect();
    if lines.len() != 5 || lines[0] != "CONTINUO_PROBE_V1" {
        return Err(error(
            "ssh_protocol_error",
            "Unexpected remote output; check shell startup messages",
        ));
    }
    if lines[1].is_empty() || !lines[3].starts_with("Continuo ") {
        return Ok(
            json!({"ready":false,"code":"remote_cli_missing","message":"未找到 Continuo CLI，请安装后检测或填写绝对路径。","data_dir":lines[2]}),
        );
    }
    path(lines[1])?;
    path(lines[2])?;
    Ok(
        json!({"ready":true,"binary":lines[1],"data_dir":lines[2],"version":lines[3].trim_start_matches("Continuo "),"data_exists":lines[4]=="existing","read_only":true}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovery_is_bounded_and_never_accepts_arbitrary_shell_output() {
        assert!(parse("hello").is_err());
        assert!(parse(&"x".repeat(20000)).is_err());
        let r =
            parse("CONTINUO_PROBE_V1\n/a/continuo\n/a/vault\nContinuo 0.7.0\nexisting\n").unwrap();
        assert_eq!(r["binary"], "/a/continuo");
        assert_eq!(r["ready"], true);
        assert_eq!(
            parse("CONTINUO_PROBE_V1\n\n/a/vault\nmissing\nnew\n").unwrap()["ready"],
            false
        );
    }
    #[test]
    fn destination_and_paths_reject_option_and_shell_injection() {
        for destination in ["-Ffile", "mini;touch /tmp/x", "mini $(id)"] {
            assert_eq!(
                probe(&json!({"destination":destination})).unwrap_err().code,
                "invalid_connection"
            );
        }
    }
}

#[cfg(test)]
mod diagnosis_tests {
    use super::*;
    #[test]
    fn diagnoses_are_specific_without_returning_raw_private_diagnostics() {
        for (stderr, code) in [
            ("Permission denied PRIVATE_SECRET", "ssh_authentication"),
            ("Host key verification failed PRIVATE_PATH", "ssh_host_key"),
            ("Could not resolve hostname private-host", "ssh_hostname"),
            ("Connection refused", "ssh_refused"),
            ("Connection timed out", "ssh_network"),
        ] {
            let e = classify(stderr);
            assert_eq!(e.code, code);
            assert!(!e.message.contains("PRIVATE"));
        }
    }
}
