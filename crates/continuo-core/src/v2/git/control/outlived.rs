//! What a transfer leaves behind when the process that started it is killed: a real child
//! process, a HTTP server of this test that answers as slowly as a test needs, and Git's own
//! credential daemon with fictional credentials.
use super::*;
use crate::v2::{contract::LegacyDirs, service::ServiceEnv};
use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::PathBuf,
    process::{Child, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
};

const HOME: &str = "CONTINUO_TEST_TRANSFER_HOME";
const LONG: Duration = Duration::from_secs(120);

fn env(home: &Path) -> ServiceEnv {
    ServiceEnv::new(home.into(), LegacyDirs::new(home, None))
        .unwrap()
        .with_lock_wait(Duration::from_millis(50))
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < LONG, "waited too long for {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// Not a test of its own: the process that is killed.
#[test]
fn another_process() {
    let Some(home) = std::env::var_os(HOME).map(PathBuf::from) else {
        return;
    };
    let var = |name: &str| std::env::var(name).unwrap();
    let limit = Duration::from_secs(var("CONTINUO_TEST_LIMIT").parse().unwrap());
    let round = env(&home).round().unwrap();
    let url = var("CONTINUO_TEST_URL");
    // Matches nothing, so Git has nothing to write to a process that is gone.
    let args = ["ls-remote", &url, "refs/heads/other"];
    let _ = Git::new(limit, 1024 * 1024).transfer(&home, &args, &[], Some(&round));
}

struct Machine {
    home: PathBuf,
    sockets: Vec<PathBuf>,
    _tmp: tempfile::TempDir,
}

impl Machine {
    /// Nothing but this test's own settings: no system configuration, no keychain helper.
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap().join("home");
        fs::create_dir_all(home.join(".config")).unwrap();
        fs::write(home.join(".gitconfig"), "[credential]\n\thelper =\n").unwrap();
        Self {
            home,
            sockets: Vec::new(),
            _tmp: tmp,
        }
    }

    fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(program);
        for (key, _) in std::env::vars_os() {
            let name = key.to_string_lossy().to_ascii_lowercase();
            if name.ends_with("_proxy") || name.starts_with("git_") {
                command.env_remove(key);
            }
        }
        command
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("GIT_CONFIG_NOSYSTEM", "1");
        command
    }

    fn socket(&mut self, name: &str) -> PathBuf {
        let dir = self.home.with_file_name(name);
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let socket = dir.join("s");
        self.sockets.push(socket.clone());
        socket
    }

    /// `git credential-cache <action>` on one daemon.
    fn cache(&self, socket: &Path, action: &str, input: &str) -> String {
        let mut child = self
            .command("git")
            .args(["credential-cache", "--timeout=600", "--socket"])
            .arg(socket)
            .arg(action)
            .current_dir(&self.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let _ = stdin.write_all(input.as_bytes());
        drop(stdin);
        String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
    }

    fn remembers(&self, socket: &Path, host: &str) -> bool {
        let answer = self.cache(socket, "get", &format!("protocol=http\nhost={host}\n\n"));
        answer.contains("password=fictional")
    }

    fn transfer(&self, url: &str, limit: u32) -> Child {
        self.command(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "v2::git::control::outlived::another_process",
                "--nocapture",
            ])
            .env(HOME, &self.home)
            .env("CONTINUO_TEST_URL", url)
            .env("CONTINUO_TEST_LIMIT", limit.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    /// `None` while something still keeps the round.
    fn round(&self) -> Option<()> {
        match env(&self.home).round() {
            Ok(_) => Some(()),
            Err(e) => {
                assert!(Code::Syncing.is(&e), "{e}");
                None
            }
        }
    }
}
impl Drop for Machine {
    fn drop(&mut self) {
        for socket in &self.sockets {
            if socket.exists() {
                self.cache(socket, "exit", "");
            }
        }
    }
}

/// Answers every connection on a thread of its own.
fn serve(answer: impl Fn(TcpStream, String) + Send + Sync + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let answer = Arc::new(answer);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let (mut stream, answer) = (stream.unwrap(), answer.clone());
            thread::spawn(move || {
                let (mut request, mut byte) = (Vec::new(), [0]);
                while !request.ends_with(b"\r\n\r\n") {
                    match stream.read(&mut byte) {
                        Ok(1) => request.push(byte[0]),
                        _ => return,
                    }
                }
                answer(stream, String::from_utf8_lossy(&request).into_owned());
            });
        }
    });
    host
}

/// A server that keeps sending a little is never stalled, and outlives Git's main process if
/// only that is ended. At the limit the whole transfer is over, and nothing else is: a
/// credential daemon the person already had goes on.
#[test]
fn a_transfer_without_an_end_frees_the_round_without_its_service() {
    let mut machine = Machine::new();
    let theirs = machine.socket("theirs");
    let known = "protocol=http\nhost=example.invalid\nusername=fictional\npassword=fictional\n\n";
    machine.cache(&theirs, "store", known);
    let (asked, gone) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let host = {
        let (asked, gone) = (asked.clone(), gone.clone());
        serve(move |mut stream, _| {
            let head =
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 9999999\r\n\r\n";
            let _ = stream.write_all(head.as_bytes());
            asked.store(true, Ordering::SeqCst);
            while stream.write_all(b"#").is_ok() {
                thread::sleep(Duration::from_millis(100));
            }
            gone.store(true, Ordering::SeqCst);
        })
    };
    let mut service = machine.transfer(&format!("http://{host}/drip"), 5);
    until("the request", || asked.load(Ordering::SeqCst));
    service.kill().unwrap();
    service.wait().unwrap();
    assert!(machine.round().is_none(), "the transfer goes on");
    until("the end of the transfer", || machine.round().is_some());
    until("the end of its helper", || gone.load(Ordering::SeqCst));
    assert!(machine.remembers(&theirs, "example.invalid"));
}

/// Without its service and without the process that watches it, Git ends itself at the limit.
/// So does its helper when the server is silent; one that is kept busy stays, as documented.
#[test]
fn a_transfer_ends_itself_when_nobody_is_left_to_end_it() {
    let (asked, stop) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let host = {
        let (asked, stop) = (asked.clone(), stop.clone());
        serve(move |mut stream, request| {
            asked.store(true, Ordering::SeqCst);
            if request.starts_with("GET /silent") {
                // Returns when the other side is gone.
                let _ = stream.read(&mut [0]);
                return;
            }
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\n";
            let _ = stream.write_all(head.as_bytes());
            while !stop.load(Ordering::SeqCst) && stream.write_all(b"####").is_ok() {
                thread::sleep(Duration::from_millis(100));
            }
        })
    };
    for path in ["silent", "busy"] {
        asked.store(false, Ordering::SeqCst);
        let machine = Machine::new();
        let url = format!("http://{host}/{path}");
        // Parent, process and command of everything started for this address.
        let running = || -> Vec<[String; 3]> {
            let out = Command::new("ps")
                .args(["-A", "-ww", "-o", "ppid=,pid=,command="])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .filter(|line| line.contains(&url))
                .map(|line| {
                    let mut fields = line.split_whitespace().map(str::to_owned);
                    let ids = [fields.next().unwrap(), fields.next().unwrap()];
                    let [parent, pid] = ids;
                    [parent, pid, fields.collect::<Vec<_>>().join(" ")]
                })
                .collect()
        };
        let child = |of: &str| -> String {
            let all = running();
            let mut children = all.iter().filter(|[parent, ..]| parent == of);
            children.next().unwrap_or_else(|| panic!("{of}: {all:?}"))[1].clone()
        };
        let mut service = machine.transfer(&url, 3);
        until("the request", || asked.load(Ordering::SeqCst));
        let watcher = child(&service.id().to_string());
        let git = child(&watcher);
        let helper = child(&git);
        service.kill().unwrap();
        service.wait().unwrap();
        let there = |id: &str| running().iter().any(|[_, pid, _]| pid == id);
        assert_eq!(
            unsafe { libc::kill(watcher.parse().unwrap(), libc::SIGKILL) },
            0
        );
        // Nobody keeps the round any more, though Git is still there.
        until("the round", || machine.round().is_some());
        assert!(there(&git), "{path}");
        until("the end of Git", || !there(&git));
        if path == "busy" {
            assert!(there(&helper));
            stop.store(true, Ordering::SeqCst);
        }
        until("the end of its helper", || running().is_empty());
    }
}

/// `credential.helper=cache` starts a daemon during the transfer that stays for its own time.
/// It keeps neither the round nor is it ended with the transfer.
#[test]
fn a_credential_daemon_does_not_keep_the_round() {
    let mut machine = Machine::new();
    let socket = machine.socket("cache");
    let helper = machine.home.join("helper");
    fs::write(
        &helper,
        "#!/bin/sh\n[ \"$1\" = get ] && printf 'username=fictional\\npassword=fictional\\n'\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o755)).unwrap();
    let settings = format!(
        "[credential]\n\thelper =\n\thelper = cache --timeout=600 --socket={}\n\thelper = {}\n",
        socket.display(),
        helper.display()
    );
    fs::write(machine.home.join(".gitconfig"), settings).unwrap();
    let (asked, go) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let host = {
        let (asked, go) = (asked.clone(), go.clone());
        serve(move |mut stream, request| {
            let answer = if request.to_ascii_lowercase().contains("authorization:") {
                asked.store(true, Ordering::SeqCst);
                until("the test", || go.load(Ordering::SeqCst));
                let refs = format!("{}\trefs/heads/main\n", "a".repeat(40));
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n{refs}",
                    refs.len()
                )
            } else {
                "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"paper\"\r\n\
                 Content-Length: 0\r\nConnection: close\r\n\r\n"
                    .into()
            };
            let _ = stream.write_all(answer.as_bytes());
        })
    };
    // Far longer than this takes: the round is free because the transfer is over.
    let mut service = machine.transfer(&format!("http://{host}/auth"), 600);
    until("the request", || asked.load(Ordering::SeqCst));
    service.kill().unwrap();
    service.wait().unwrap();
    assert!(machine.round().is_none(), "the transfer goes on");
    go.store(true, Ordering::SeqCst);
    until("the end of the transfer", || machine.round().is_some());
    assert!(
        machine.remembers(&socket, &host),
        "the daemon is still there"
    );
}
