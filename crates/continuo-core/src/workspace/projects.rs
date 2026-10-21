//! Explicit, bounded, device-local source preparation. No API accepts executable/argv.
use super::*;
use std::{
    ffi::CString,
    io::Read,
    process::Child,
    thread,
    time::{Duration, Instant},
};

fn project(store: &Store, id: &str, project_id: &str) -> Result<(Event, Project, Bindings)> {
    let (e, p) = current(store, id)?;
    let project = p
        .projects
        .into_iter()
        .find(|p| p.id == project_id)
        .ok_or_else(|| invalid("Project is not linked to this workspace"))?;
    Ok((e, project, bindings(store, id)?))
}
fn small_text(path: &Path, limit: u64) -> Option<String> {
    guard(path).ok()?;
    let m = fs::metadata(path).ok()?;
    if !m.is_file() || m.len() > limit {
        return None;
    }
    fs::read_to_string(path).ok()
}
fn remote_key(value: &str) -> Option<String> {
    let value = value.trim().trim_matches('"').trim_end_matches('/');
    let tail = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
        .or_else(|| value.strip_prefix("ssh://git@"));
    let (host, path) = if let Some(tail) = tail {
        tail.split_once('/')?
    } else {
        value.strip_prefix("git@")?.split_once(':')?
    };
    if host.contains('@') || value.contains(['?', '#']) {
        return None;
    }
    Some(format!(
        "{}/{}",
        host.to_lowercase(),
        path.trim_end_matches('/').trim_end_matches(".git")
    ))
}
fn git_remotes(root: &Path) -> Vec<String> {
    let marker = root.join(".git");
    let mut git_dir = if marker.is_dir() && guard(&marker).is_ok() {
        marker
    } else if let Some(text) = small_text(&marker, 4096) {
        let Some(dir) = text.trim().strip_prefix("gitdir: ") else {
            return vec![];
        };
        let Ok(dir) = fs::canonicalize(root.join(dir)) else {
            return vec![];
        };
        dir
    } else {
        return vec![];
    };
    if let Some(common) = small_text(&git_dir.join("commondir"), 4096) {
        if let Ok(dir) = fs::canonicalize(git_dir.join(common.trim())) {
            git_dir = dir;
        }
    }
    let Some(config) = small_text(&git_dir.join("config"), 65536) else {
        return vec![];
    };
    let mut remote = false;
    let mut values = vec![];
    for line in config.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            remote = line.starts_with("[remote ");
        } else if remote {
            if let Some((key, value)) = line.split_once('=') {
                if key.trim().eq_ignore_ascii_case("url") {
                    if let Some(value) = remote_key(value) {
                        values.push(value);
                    }
                }
            }
        }
    }
    values
}
pub fn find_projects(
    store: &Store,
    id: &str,
    project_id: &str,
    root: &str,
    max_depth: u64,
) -> Result<Value> {
    let (_, p, _) = project(store, id, project_id)?;
    let root = PathBuf::from(root);
    guard(&root)?;
    if !root.is_dir() || root.parent().is_none() {
        return Err(Error::new(
            "invalid_path",
            "Choose a specific code directory, not the filesystem root",
        ));
    }
    if max_depth > 6 {
        return Err(invalid("Search depth max 6"));
    }
    let root = fs::canonicalize(root)?;
    let wanted = p.remote.as_deref().and_then(remote_key);
    let wanted_name = p
        .remote
        .as_deref()
        .and_then(|s| s.rsplit('/').next())
        .unwrap_or(&p.name)
        .trim_end_matches(".git")
        .to_lowercase();
    let started = Instant::now();
    let mut queue = vec![(root.clone(), 0u64)];
    let mut candidates = vec![];
    let mut visited = 0;
    let mut skipped = 0;
    let mut truncated = false;
    let vault = fs::canonicalize(&store.data_dir)?;
    while let Some((dir, depth)) = queue.pop() {
        if visited >= 2000 || candidates.len() >= 50 || started.elapsed() > Duration::from_secs(3) {
            truncated = true;
            break;
        }
        if dir.starts_with(&vault) || guard(&dir).is_err() {
            skipped += 1;
            continue;
        }
        visited += 1;
        let kind = if dir.join(".git").exists() {
            "git"
        } else if dir.join(".svn").is_dir() {
            "svn"
        } else {
            "local"
        };
        let matches = p.kind == "git"
            && kind == "git"
            && wanted
                .as_ref()
                .is_some_and(|w| git_remotes(&dir).contains(w));
        let name = dir.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let hint = name.to_lowercase() == wanted_name || name.eq_ignore_ascii_case(&p.name);
        if (matches || hint)
            && (p.kind == "local" || p.kind == kind)
            && source_directory(store, &dir).is_ok()
        {
            candidates.push(json!({"path":dir,"name":name,"kind":kind,"match":if matches {"remote"}else{"name"},"verified_remote":matches}));
        }
        if depth < max_depth {
            if let Ok(entries) = fs::read_dir(&dir) {
                let mut children = vec![];
                let capacity = 2000usize.saturating_sub(visited + queue.len());
                for (i, entry) in entries.enumerate() {
                    if i >= 2000 || children.len() >= capacity {
                        truncated = true;
                        break;
                    }
                    let Ok(entry) = entry else {
                        skipped += 1;
                        continue;
                    };
                    let name = entry.file_name();
                    if name.to_string_lossy().starts_with('.')
                        || ["node_modules", "target", "vendor", "dist", "build"]
                            .contains(&name.to_string_lossy().as_ref())
                    {
                        continue;
                    }
                    if entry
                        .file_type()
                        .is_ok_and(|t| t.is_dir() && !t.is_symlink())
                    {
                        children.push(entry.path());
                    }
                }
                children.sort();
                queue.extend(children.into_iter().rev().map(|d| (d, depth + 1)));
            } else {
                skipped += 1;
            }
        }
    }
    candidates.sort_by_key(|c| {
        (
            c["match"] != "remote",
            c["path"].as_str().unwrap_or("").to_string(),
        )
    });
    Ok(
        json!({"root":root,"candidates":candidates,"visited":visited,"skipped":skipped,"truncated":truncated,"scope":"device","automatic_binding":false}),
    )
}

struct Running(Child, bool);
impl Drop for Running {
    fn drop(&mut self) {
        if self.1 {
            return;
        }
        #[cfg(unix)]
        unsafe {
            libc::kill(-(self.0.id() as i32), libc::SIGKILL);
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn output(command: Command, timeout: Duration) -> Result<Vec<u8>> {
    bounded_output(command, timeout, 1024 * 1024)
}
pub(crate) fn bounded_output(
    mut command: Command,
    timeout: Duration,
    limit: usize,
) -> Result<Vec<u8>> {
    #[cfg(not(unix))]
    {
        let _ = (command, timeout);
        return Err(Error::new(
            "project_transport_unsupported",
            "Bounded source preparation currently supports macOS/Linux",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::{fd::AsRawFd, unix::process::CommandExt};
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0);
        let mut child = Running(
            command.spawn().map_err(|_| {
                Error::new(
                    "project_tool_unavailable",
                    "Required Git/SVN or directory picker is unavailable",
                )
            })?,
            false,
        );
        let mut stdout = child.0.stdout.take().unwrap();
        let fd = stdout.as_raw_fd();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            return Err(Error::new(
                "project_tool_failed",
                "Could not bound command output",
            ));
        }
        let started = Instant::now();
        let mut bytes = vec![];
        let mut buffer = [0u8; 4096];
        let mut eof = false;
        loop {
            if started.elapsed() >= timeout {
                return Err(Error::new(
                    "project_clone_timeout",
                    "Source preparation timed out; existing directories were preserved",
                ));
            }
            match stdout.read(&mut buffer) {
                Ok(0) => eof = true,
                Ok(n) => {
                    bytes.extend_from_slice(&buffer[..n]);
                    if bytes.len() > limit {
                        return Err(Error::new(
                            "project_output_limit",
                            "Command output exceeds limit",
                        ));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => (),
                Err(_) => {
                    return Err(Error::new(
                        "project_tool_failed",
                        "Could not read command output",
                    ))
                }
            }
            // Do not reap before EOF: an owned zombie pins the process-group ID
            // while descendants still hold stdout, so timeout cleanup cannot hit a reused ID.
            if eof {
                if let Some(status) = child.0.try_wait()? {
                    child.1 = true;
                    if status.success() {
                        return Ok(bytes);
                    }
                    return Err(Error::new("project_checkout_failed", "Source checkout failed; check the URL, network and native credentials. Existing directories were preserved"));
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}
pub(crate) fn vcs_command(tool: &str, cwd: &Path) -> Command {
    let mut cmd = Command::new(tool);
    cmd.current_dir(cwd)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default());
    if let Some(home) = std::env::var_os("HOME") {
        cmd.env("HOME", home);
    }
    for key in [
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "https_proxy",
        "http_proxy",
        "all_proxy",
        "no_proxy",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    if tool == "git" {
        cmd.env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "/usr/bin/false")
            .env("SSH_ASKPASS", "/usr/bin/false")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "init.templateDir=",
                "-c",
                "http.sslVerify=true",
            ]);
        #[cfg(target_os = "macos")]
        cmd.args(["-c", "credential.helper=osxkeychain"]);
    }
    cmd
}
fn checkout_into(kind: &str, remote: &str, destination: &Path, timeout: Duration) -> Result<()> {
    let parent = destination.parent().unwrap();
    let mut cmd = vcs_command(if kind == "git" { "git" } else { "svn" }, parent);
    let svn_config = if kind == "svn" {
        Some(tempfile::tempdir_in(parent)?)
    } else {
        None
    };
    if kind == "git" {
        cmd.args(["clone", "--quiet", "--no-local", "--", remote])
            .arg(destination);
    } else {
        cmd.arg("checkout")
            .arg("--config-dir")
            .arg(svn_config.as_ref().unwrap().path());
        cmd.args([
            "--quiet",
            "--non-interactive",
            "--no-auth-cache",
            "--ignore-externals",
            "--",
            remote,
        ])
        .arg(destination);
    }
    output(cmd, timeout)?;
    Ok(())
}
// Atomic no-replace publication: never replace an existing destination, even an empty directory.
pub(crate) fn rename_new(from: &Path, to: &Path) -> Result<()> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use std::os::unix::ffi::OsStrExt;
        let from =
            CString::new(from.as_os_str().as_bytes()).map_err(|_| invalid("Invalid path"))?;
        let to = CString::new(to.as_os_str().as_bytes()).map_err(|_| invalid("Invalid path"))?;
        #[cfg(target_os = "macos")]
        let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
        #[cfg(target_os = "linux")]
        let result = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            ) as i32
        };
        if result != 0 {
            return Err(Error::new(
                "project_destination_exists",
                "Destination changed or already exists; no existing directory was replaced",
            ));
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (from, to);
        Err(Error::new(
            "project_transport_unsupported",
            "Atomic source publication currently requires macOS/Linux",
        ))
    }
}
fn parent_identity(path: &Path) -> Value {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(path)
            .map(|m| json!([m.dev(), m.ino()]))
            .unwrap_or(Value::Null)
    }
    #[cfg(not(unix))]
    {
        json!(path)
    }
}
fn clone_plan(
    store: &Store,
    id: &str,
    project_id: &str,
    parent: &str,
    directory_name: &str,
) -> Result<Value> {
    let (e, p, b) = project(store, id, project_id)?;
    if p.kind == "local" {
        return Err(invalid("Local-only projects cannot be cloned"));
    }
    if directory_name.trim().is_empty()
        || directory_name.len() > 128
        || directory_name.starts_with('.')
        || directory_name.contains(['/', '\\'])
        || directory_name.chars().any(char::is_control)
    {
        return Err(invalid(
            "Choose one non-hidden folder name without separators",
        ));
    }
    let parent = PathBuf::from(parent);
    guard(&parent)?;
    if !parent.is_dir() {
        return Err(Error::new(
            "invalid_path",
            "Choose an existing destination parent",
        ));
    }
    let parent = fs::canonicalize(parent)?;
    let destination = parent.join(directory_name);
    let vault = fs::canonicalize(&store.data_dir)?;
    if destination.starts_with(&vault) || vault.starts_with(&destination) {
        return Err(Error::new(
            "unsafe_project_directory",
            "Clone source outside Continuo data",
        ));
    }
    guard(&destination)?;
    if fs::symlink_metadata(&destination).is_ok() {
        return Err(Error::new(
            "project_destination_exists",
            "Choose a new directory; existing source is never overwritten",
        ));
    }
    let mut plan = json!({"workspace_id":id,"workspace_revision":e.revision,"project_id":project_id,"project":p,"binding_revision":b.revision,"parent":parent,"directory_name":directory_name,"destination":destination,"parent_identity":parent_identity(&parent),"network_required":true,"scope":"device","submodules_or_externals":false});
    plan["plan_digest"] = json!(digest(&plan)?);
    Ok(plan)
}
pub fn clone_preview(
    store: &Store,
    id: &str,
    project_id: &str,
    parent: &str,
    directory_name: &str,
) -> Result<Value> {
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Deferred)?;
    let plan = clone_plan(store, id, project_id, parent, directory_name)?;
    tx.commit()?;
    Ok(plan)
}
pub fn clone_project(
    store: &Store,
    id: &str,
    project_id: &str,
    parent: &str,
    directory_name: &str,
    expected_digest: &str,
    confirmed: bool,
    timeout_ms: u64,
) -> Result<Value> {
    clone_project_inner(
        store,
        id,
        project_id,
        parent,
        directory_name,
        expected_digest,
        confirmed,
        timeout_ms,
        &checkout_into,
    )
}
fn clone_project_inner(
    store: &Store,
    id: &str,
    project_id: &str,
    parent: &str,
    directory_name: &str,
    expected_digest: &str,
    confirmed: bool,
    timeout_ms: u64,
    checkout: &dyn Fn(&str, &str, &Path, Duration) -> Result<()>,
) -> Result<Value> {
    if !confirmed {
        return Err(Error::new(
            "project_clone_confirmation_required",
            "Review the URL and destination, then confirm source checkout",
        ));
    }
    if !(100..=90000).contains(&timeout_ms) {
        return Err(invalid("Clone timeout must be 100..90000 ms"));
    }
    let _lock = lock(store)?;
    crate::markdown::refresh(store)?;
    let plan = clone_preview(store, id, project_id, parent, directory_name)?;
    if plan["plan_digest"] != expected_digest {
        return Err(Error::new(
            "project_clone_plan_changed",
            "Project or destination changed; preview again",
        ));
    }
    let p: Project = serde_json::from_value(plan["project"].clone())?;
    let destination = PathBuf::from(plan["destination"].as_str().unwrap());
    let stage = tempfile::Builder::new()
        .prefix(".continuo-checkout-")
        .tempdir_in(destination.parent().unwrap())?;
    let source = stage.path().join("source");
    checkout(
        &p.kind,
        p.remote.as_deref().unwrap(),
        &source,
        Duration::from_millis(timeout_ms),
    )?;
    crate::markdown::refresh(store)?;
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
    let latest = clone_plan(store, id, project_id, parent, directory_name)?;
    if latest["plan_digest"] != expected_digest {
        return Err(Error::new(
            "project_clone_plan_changed",
            "Workspace changed during checkout; nothing was published",
        ));
    }
    rename_new(&source, &destination)?;
    let result = (|| -> Result<()> {
        #[cfg(unix)]
        fs::File::open(destination.parent().unwrap())?.sync_all()?;
        let mut b = bindings(store, id)?;
        b.projects.insert(
            project_id.into(),
            Bound {
                path: destination.clone(),
                project_digest: digest(&p)?,
            },
        );
        b.revision = Uuid::new_v4().to_string();
        store.set_metadata(
            &format!("workspace_bindings:{id}"),
            &serde_json::to_string(&b)?,
        )?;
        tx.commit()?;
        crate::markdown::flush_metadata(store)?;
        Ok(())
    })();
    if result.is_err() {
        return Err(Error {
            code: "project_clone_binding_failed".into(),
            message: "Source checkout succeeded and was preserved; refresh and bind this directory"
                .into(),
            details: Some(json!({"directory":destination,"checkout_preserved":true})),
        });
    }
    Ok(
        json!({"directory":destination,"bound":true,"inspection":inspect(store,id)?,"workspace_regeneration_required":true}),
    )
}
pub fn choose_directory(purpose: &str) -> Result<Value> {
    #[cfg(target_os = "macos")]
    {
        let prompt = match purpose {
            "source" => "选择已有项目的源码目录",
            "search" => "选择要查找仓库的代码目录",
            "clone" => "选择源码克隆的父目录",
            _ => return Err(invalid("Unknown directory purpose")),
        };
        let script = format!("activate\ntry\nreturn POSIX path of (choose folder with prompt \"{prompt}\")\non error number -128\nreturn \"__CONTINUO_CANCEL__\"\nend try");
        let mut cmd = Command::new("/usr/bin/osascript");
        cmd.args(["-e", &script]);
        let bytes = output(cmd, Duration::from_secs(90))?;
        let value = String::from_utf8(bytes)
            .map_err(|_| invalid("Directory picker returned invalid text"))?;
        if value.trim() == "__CONTINUO_CANCEL__" {
            return Ok(json!({"cancelled":true}));
        }
        let path = fs::canonicalize(value.trim())?;
        guard(&path)?;
        Ok(json!({"cancelled":false,"path":path}))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = purpose;
        Err(Error::new(
            "directory_picker_unsupported",
            "Use the path field on this platform",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_bare_git_checkout_is_atomic_and_does_not_reuse_existing_directories() {
        let t = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(t.path()).unwrap();
        let repo = root.join("original");
        fs::create_dir(&repo).unwrap();
        let git = |args: &[&str], cwd: &Path| {
            let mut cmd = vcs_command("git", cwd);
            cmd.args(args);
            output(cmd, Duration::from_secs(5)).unwrap();
        };
        git(&["init", "--quiet", "--initial-branch=main"], &repo);
        fs::write(repo.join("app.rs"), "ORIGINAL SOURCE").unwrap();
        git(&["add", "app.rs"], &repo);
        git(
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "--quiet",
                "-m",
                "fixture",
            ],
            &repo,
        );
        let bare = root.join("remote.git");
        git(
            &[
                "clone",
                "--quiet",
                "--bare",
                repo.to_str().unwrap(),
                bare.to_str().unwrap(),
            ],
            &root,
        );
        let source = root.join("staging");
        checkout_into(
            "git",
            bare.to_str().unwrap(),
            &source,
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(source.join("app.rs")).unwrap(),
            "ORIGINAL SOURCE"
        );
        let existing = root.join("existing");
        fs::create_dir(&existing).unwrap();
        assert!(rename_new(&source, &existing).is_err());
        assert!(source.join("app.rs").exists());
        let destination = root.join("checkout");
        rename_new(&source, &destination).unwrap();
        assert_eq!(
            fs::read_to_string(destination.join("app.rs")).unwrap(),
            "ORIGINAL SOURCE"
        );
        assert_eq!(
            fs::read_to_string(repo.join("app.rs")).unwrap(),
            "ORIGINAL SOURCE"
        );
    }
    #[test]
    fn failed_and_timed_out_commands_are_reaped_without_publishing_source() {
        let t = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(t.path()).unwrap();
        assert!(checkout_into(
            "git",
            root.join("missing.git").to_str().unwrap(),
            &root.join("checkout"),
            Duration::from_secs(2)
        )
        .is_err());
        assert!(!root.join("checkout").exists());
        let mut cmd = Command::new("/bin/sleep");
        cmd.arg("10");
        assert_eq!(
            output(cmd, Duration::from_millis(100)).unwrap_err().code,
            "project_clone_timeout"
        );
    }
    fn checkout_fixture() -> (
        tempfile::TempDir,
        PathBuf,
        PathBuf,
        crate::api::Service,
        Value,
        String,
    ) {
        use crate::api::{Policy, Service};
        let t = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(t.path()).unwrap();
        let bare = root.join("fixture.git");
        let mut cmd = vcs_command("git", &root);
        cmd.args(["init", "--quiet", "--bare", "--initial-branch=main"])
            .arg(&bare);
        output(cmd, Duration::from_secs(5)).unwrap();
        let s = Service::open(&root.join("vault"), Policy::local_user()).unwrap();
        let project_id = Uuid::new_v4().to_string();
        let w=s.call("entity.create",json!({"kind":"workspace","name":"Fixture","data":{"projects":[{"id":project_id,"name":"Fixture","kind":"git","remote":"https://example.invalid/fixture.git"}]}})).unwrap();
        (t, root, bare, s, w, project_id)
    }
    #[test]
    fn confirmed_checkout_engine_publishes_binds_and_materializes_source_link() {
        let (_t, root, bare, s, w, p) = checkout_fixture();
        let id = w["id"].as_str().unwrap();
        let plan = clone_preview(&s.store, id, &p, root.to_str().unwrap(), "checkout").unwrap();
        let result = clone_project_inner(
            &s.store,
            id,
            &p,
            root.to_str().unwrap(),
            "checkout",
            plan["plan_digest"].as_str().unwrap(),
            true,
            5000,
            &|kind, _, dest, timeout| checkout_into(kind, bare.to_str().unwrap(), dest, timeout),
        )
        .unwrap();
        assert_eq!(result["bound"], true);
        assert!(root.join("checkout/.git").is_dir());
        assert_eq!(
            result["inspection"]["projects"][0]["path"],
            root.join("checkout").to_str().unwrap()
        );
        assert!(!serde_json::to_string(&s.store.events().unwrap())
            .unwrap()
            .contains(root.to_str().unwrap()));
        let preview = s
            .call("workspace.preview", json!({"id":id,"target_agent":"codex"}))
            .unwrap();
        let generated = s
            .call(
                "workspace.generate",
                json!({"id":id,"target_agent":"codex","plan_digest":preview["plan_digest"]}),
            )
            .unwrap();
        let link = PathBuf::from(generated["directory"].as_str().unwrap())
            .join(generated["links"][0]["path"].as_str().unwrap());
        assert_eq!(fs::read_link(link).unwrap(), root.join("checkout"));
        assert!(!fs::read_dir(&root).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".continuo-checkout-")));
    }
    #[test]
    fn workspace_edit_during_checkout_rejects_publication_and_preserves_existing_source() {
        let (_t, root, bare, s, w, p) = checkout_fixture();
        let id = w["id"].as_str().unwrap();
        let plan = clone_preview(&s.store, id, &p, root.to_str().unwrap(), "checkout").unwrap();
        let result=clone_project_inner(&s.store,id,&p,root.to_str().unwrap(),"checkout",plan["plan_digest"].as_str().unwrap(),true,5000,&|kind,_,dest,timeout| {
            checkout_into(kind,bare.to_str().unwrap(),dest,timeout)?;
            let other=crate::api::Service::open(&root.join("vault"),crate::api::Policy::local_user())?;
            other.call("entity.update",json!({"id":id,"expected_revision":w["heads"][0]["revision"],"name":"Changed while downloading"}))?;
            Ok(())
        }).unwrap_err();
        assert_eq!(result.code, "project_clone_plan_changed");
        assert!(!root.join("checkout").exists());
        assert!(bare.join("HEAD").exists());
        assert_eq!(bindings(&s.store, id).unwrap().revision, "none");
        assert!(!fs::read_dir(&root).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".continuo-checkout-")));
    }
    #[test]
    fn available_svn_checks_out_with_isolated_configuration_and_no_externals() {
        let t = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(t.path()).unwrap();
        if !Command::new("svnadmin")
            .args(["--version", "--quiet"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
        {
            eprintln!("Optional SVN tools unavailable; local SVN fixture not exercised");
            return;
        }
        let remote = root.join("svn-fixture");
        let mut cmd = Command::new("svnadmin");
        cmd.arg("create").arg(&remote);
        output(cmd, Duration::from_secs(5)).unwrap();
        let source = root.join("source");
        checkout_into(
            "svn",
            &format!("file://{}", remote.display()),
            &source,
            Duration::from_secs(5),
        )
        .unwrap();
        assert!(source.join(".svn").is_dir());
    }
}
