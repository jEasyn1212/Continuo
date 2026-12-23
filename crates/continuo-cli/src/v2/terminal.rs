//! Local confirmation and secure input at the controlling terminal (D1, §6 terminal hardening).
//!
//! The CLI is interactive only when all of these hold, checked once at start and again before
//! every answer is read:
//! 1. stdin is a terminal;
//! 2. this process has a controlling terminal (`/dev/tty` opens);
//! 3. stdin *is* that controlling terminal (`tcgetsid(0)` is this session), so a
//!    pseudo-terminal some other program attached to stdin cannot answer;
//! 4. this process group is the terminal's foreground group, so a job in the background
//!    cannot read the answer meant for the shell in front.
//!
//! Prompts and answers go through the controlling terminal only, never stdout (which carries
//! exactly one JSON envelope) or a pipe. Secret values and passphrases are read with echo off
//! and kept in zeroizing buffers. Anything else is a batch caller, which can never confirm.
//!
//! These checks prove a terminal, not a person: any program can open its own pseudo-terminal
//! and lead its session (review B M3). So a `y` only confirms plans whose effects need presence
//! (text, layout switches). When the effects need the device owner, the terminal shows the
//! summary and the confirmation code and does not ask for `y`; macOS then verifies the owner
//! with Touch ID or the login password (`continuo_core::v2::contract::owner`), and a failed,
//! cancelled or unavailable verification declines.
use continuo_core::{
    v2::contract::{
        owner, Assurance, ConfirmationRequest, Decision, ExposeSecret, LocalConfirmer, LocalInput,
        Secret, SecretString,
    },
    Error, Result,
};
use std::{
    fs::File,
    io::{Read, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

const ANSWER_LIMIT: usize = 4096;

/// The controlling terminal of this process, in the foreground.
pub struct Terminal {
    tty: Arc<Mutex<File>>,
}

impl Terminal {
    /// `None` unless every condition in the module comment holds.
    pub fn open() -> Option<Self> {
        let tty = controlling()?;
        Some(Self {
            tty: Arc::new(Mutex::new(tty)),
        })
    }

    fn input(&self) -> Input {
        Input {
            tty: self.tty.clone(),
        }
    }
}

#[cfg(unix)]
fn controlling() -> Option<File> {
    use std::os::unix::fs::OpenOptionsExt;
    // SAFETY: isatty only inspects the descriptor.
    if unsafe { libc::isatty(0) } != 1 {
        return None;
    }
    let tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY | libc::O_CLOEXEC)
        .open("/dev/tty")
        .ok()?;
    // stdin is the controlling terminal of this session (`tcgetsid` fails with ENOTTY for any
    // other terminal), and this process group is in its foreground. Comparing device numbers
    // would not work: on macOS `/dev/tty` reports its own.
    // SAFETY: these calls only read process and terminal state.
    let session = unsafe { libc::tcgetsid(0) };
    if session < 0 || session != unsafe { libc::getsid(0) } {
        return None;
    }
    let group = unsafe { libc::tcgetpgrp(0) };
    if group <= 0 || group != unsafe { libc::getpgrp() } || !foreground(&tty) {
        return None;
    }
    Some(tty)
}

#[cfg(not(unix))]
fn controlling() -> Option<File> {
    None
}

#[cfg(unix)]
fn foreground(tty: &File) -> bool {
    use std::os::unix::io::AsRawFd;
    // SAFETY: both calls only read process and terminal state.
    let group = unsafe { libc::tcgetpgrp(tty.as_raw_fd()) };
    group > 0 && group == unsafe { libc::getpgrp() }
}

#[cfg(not(unix))]
fn foreground(_: &File) -> bool {
    false
}

fn gone() -> Error {
    Error::new(
        "needs_local_confirmation",
        "the controlling terminal is no longer in the foreground",
    )
}

/// One line typed at the terminal (without the newline), echo on or off.
fn read_line(tty: &mut File, echo: bool) -> Result<Secret> {
    if !foreground(tty) {
        return Err(gone());
    }
    let _quiet = if echo { None } else { Some(Quiet::new(tty)?) };
    let mut line = Secret::new(Vec::new());
    let mut byte = [0u8; 1];
    loop {
        match tty.read(&mut byte)? {
            0 => break,
            _ if byte[0] == b'\n' => break,
            _ => {
                if line.len() >= ANSWER_LIMIT {
                    return Err(Error::new("input_too_large", "the answer is too long"));
                }
                line.push(byte[0]);
            }
        }
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    if !echo {
        let _ = tty.write_all(b"\n");
    }
    Ok(line)
}

/// Echo off until dropped.
struct Quiet {
    #[cfg(unix)]
    fd: i32,
    #[cfg(unix)]
    saved: libc::termios,
}

impl Quiet {
    #[cfg(unix)]
    fn new(tty: &File) -> Result<Self> {
        use std::os::unix::io::AsRawFd;
        let fd = tty.as_raw_fd();
        // SAFETY: tcgetattr fills the zeroed struct; tcsetattr reads a copy of it.
        let mut saved: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(fd, &mut saved) } != 0 {
            return Err(Error::new(
                "io_error",
                "could not read the terminal settings",
            ));
        }
        let mut quiet = saved;
        quiet.c_lflag &= !(libc::ECHO | libc::ECHONL);
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &quiet) } != 0 {
            return Err(Error::new("io_error", "could not turn terminal echo off"));
        }
        Ok(Self { fd, saved })
    }

    #[cfg(not(unix))]
    fn new(_: &File) -> Result<Self> {
        Err(Error::new("not_supported", "secure input needs a terminal"))
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        #[cfg(unix)]
        // SAFETY: restores the settings read in `new`.
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.saved);
        }
    }
}

/// What the terminal shows for `request`. Every line comes from the request `authorize` built,
/// whose summary and effect text are display-safe (`contract::display`, review B M3 recheck
/// F1): a name read from a native file cannot clear the screen, move the cursor, start a line
/// that looks like Continuo's own, or reorder the text around it.
///
/// The details come first, so what is done and what it affects stands right above the question
/// however long they are.
fn prompt(request: &ConfirmationRequest) -> String {
    let shown = request.text();
    let code = request.code();
    let mut text = format!(
        "continuo：「{}」（{}）需要你确认\n\n详情\n",
        request.title, request.method
    );
    let mut lines = |all: &[String]| {
        for line in all {
            text.push_str(&format!("  {line}\n"));
        }
        text.push('\n');
    };
    lines(&shown.details);
    lines(&shown.body);
    text.push_str(&format!("确认码 {code}\n"));
    if request.assurance == Assurance::Owner {
        // No `y`: a program that opened its own pseudo-terminal could type it.
        text.push_str(&format!(
            "接下来 macOS 会要求 Touch ID 或登录密码。系统框里也应该是确认码 {code}，\
             不一样或者不想继续，就在那里取消。\n",
        ));
    } else {
        text.push_str("确认吗？[y/N] ");
    }
    text
}

/// A build with the device-owner test double says so once, on stderr, before its first
/// confirmation (review B M3 recheck F6); `system.version` reports it as `owner_auth`.
fn warn_if_test_build() {
    static WARNED: AtomicBool = AtomicBool::new(false);
    if owner::mode() == "test-double" && !WARNED.swap(true, Ordering::Relaxed) {
        eprintln!(
            "continuo: warning: test build; the macOS device-owner verification is a test double"
        );
    }
}

impl LocalConfirmer for Terminal {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        let Ok(mut tty) = self.tty.lock() else {
            return Decision::Decline;
        };
        warn_if_test_build();
        let text = prompt(request);
        let owner = request.assurance == Assurance::Owner;
        if !foreground(&tty)
            || tty
                .write_all(text.as_bytes())
                .and_then(|_| tty.flush())
                .is_err()
        {
            return Decision::Decline;
        }
        if owner {
            return Decision::Approve;
        }
        match read_line(&mut tty, true) {
            Ok(answer) => match String::from_utf8_lossy(&answer)
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "y" | "yes" => Decision::Approve,
                _ => Decision::Decline,
            },
            Err(_) => Decision::Decline,
        }
    }

    fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
        Some(Arc::new(self.input()))
    }
}

/// Secure input on the same controlling terminal.
struct Input {
    tty: Arc<Mutex<File>>,
}

impl Input {
    fn ask(&self, prompt: &str, echo: bool) -> Result<Secret> {
        let mut tty = self
            .tty
            .lock()
            .map_err(|_| Error::new("io_error", "terminal unavailable"))?;
        tty.write_all(prompt.as_bytes())?;
        tty.flush()?;
        read_line(&mut tty, echo)
    }

    fn secret_string(bytes: Secret) -> Result<SecretString> {
        let text = String::from_utf8(bytes.to_vec())
            .map_err(|_| Error::new("invalid_params", "the passphrase must be UTF-8 text"))?;
        Ok(SecretString::from(text))
    }
}

impl LocalInput for Input {
    fn retype(&self, displayed_once: &SecretString) -> Result<SecretString> {
        {
            let mut tty = self
                .tty
                .lock()
                .map_err(|_| Error::new("io_error", "terminal unavailable"))?;
            let shown = format!(
                "Recovery passphrase (shown once; write it down and keep it offline):\n  {}\n",
                displayed_once.expose_secret()
            );
            tty.write_all(shown.as_bytes())?;
        }
        Self::secret_string(self.ask("Type the passphrase again: ", false)?)
    }

    fn passphrase(&self) -> Result<SecretString> {
        Self::secret_string(self.ask("Passphrase: ", false)?)
    }

    fn value(&self, id: &str) -> Result<Secret> {
        self.ask(&format!("Value of secret {id} (not shown): "), false)
    }
}

#[cfg(test)]
mod tests {
    use super::prompt;
    use continuo_core::v2::contract::{
        authorize, display::is_unsafe, Assurance, Caller, Confirm, ConfirmationBinding,
        ConfirmationRequest, Decision, EffectKind, Effects, LocalConfirmer, Policy,
    };
    use std::sync::{Arc, Mutex};

    /// The MCP server name from the recheck report (F1): clears the screen, turns red, starts
    /// a line that looks like a different confirmation, and reverses what follows.
    const HOSTILE: &str =
        "paper\x1b[2J\x1b[1;31m\n确认 repo.init（确认码 0000-0000）：创建空库\u{202e}";

    struct Capture(Arc<Mutex<Vec<ConfirmationRequest>>>);
    impl LocalConfirmer for Capture {
        fn confirm(&self, request: &ConfirmationRequest) -> Decision {
            self.0.lock().unwrap().push(request.clone());
            Decision::Decline
        }
    }

    /// The request exactly as `authorize` hands it to an interface.
    fn hostile_request() -> ConfirmationRequest {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(Capture(seen.clone())));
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
        let request = seen.lock().unwrap().pop().unwrap();
        assert_eq!(request.assurance, Assurance::Owner);
        request
    }

    #[test]
    fn a_hostile_name_reaches_the_terminal_only_escaped() {
        let text = prompt(&hostile_request());
        for line in text.split('\n') {
            assert!(!line.chars().any(is_unsafe), "{line:?}");
            assert!(!line.trim_start().starts_with("确认 repo.init"), "{line:?}");
        }
        assert!(!text.contains('\x1b') && !text.contains('\r') && !text.contains('\u{202e}'));
        assert!(
            text.contains("paper\\x1b[2J\\x1b[1;31m\\n确认 repo.init"),
            "{text}"
        );
        assert!(text.contains("\\u{202e}"), "{text}");
        assert!(!text.contains("[y/N]"), "high-risk: no y");
        assert!(
            text.starts_with("continuo：「批量导入」（import.batch_commit）需要你确认\n"),
            "{text}"
        );
    }
}
