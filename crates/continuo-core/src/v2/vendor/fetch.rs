//! Fetching a third-party source into isolation. Nothing here is trusted or stored:
//! `prepare_import` checks origin, commit and every byte again before anything becomes a
//! snapshot. Each look has a folder of its own, which goes away with it however it ends, so a
//! confirmation fetches the commit that was shown once more: its ID stands for the same bytes.
use super::*;
use crate::lease::FileLease;
use std::{ffi::OsString, io::ErrorKind, thread, time::Duration};

/// A path is a source for tests alone (`ServiceEnv::with_mirror`); a product build has no way
/// to one.
#[cfg(not(any(test, feature = "test-mirror")))]
const PROTOCOLS: &str = "https:ssh";
#[cfg(any(test, feature = "test-mirror"))]
const PROTOCOLS: &str = "file:https:ssh";

#[cfg(all(feature = "test-mirror", not(debug_assertions)))]
compile_error!("`test-mirror` fetches from a path; it can never be part of a release build");

/// Which commit to look at.
pub(crate) enum Want<'a> {
    /// What the source calls its default branch now.
    Latest,
    Branch(&'a str),
    Tag(&'a str),
    /// A full commit ID.
    Commit(&'a str),
}

const REF: &str = "refs/continuo/upstream";
/// In the folder of a look: the file that is locked, and the checkout.
const MARK: &str = "mark";
const SOURCE: &str = "source";
/// The longest a source may take, and the most text Git may answer with.
pub(crate) const PATIENCE: Duration = Duration::from_secs(300);
const OUTPUT: usize = 8 * 1024 * 1024;
/// The largest download, and the largest a stored skill may become by an update: one imported
/// from this machine can be larger than what a link brings.
pub(crate) const MOST: u64 = 1_000_000_000;
/// The user's own SSH keys and credential helper work, a prompt never appears: not Git's, and
/// not the window of a helper that would like to sign somebody in.
const TRANSPORT: [(&str, &str); 5] = [
    ("GIT_ASKPASS", "/usr/bin/true"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GCM_INTERACTIVE", "never"),
    ("GH_PROMPT_DISABLED", "1"),
    ("GIT_ALLOW_PROTOCOL", PROTOCOLS),
];
/// Files are written without the user's filters (LFS, say): the snapshot is what Git stores.
const PLAIN: [(&str, &str); 3] = [
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_ALLOW_PROTOCOL", ""),
];
/// A source is somebody else's server. It gets the sign-in the person has for it and nothing
/// else, no headers and no cookies, and it cannot send Git to another address.
const FOREIGN: [(&str, &str); 4] = [
    ("followRedirects", "false"),
    ("extraHeader", ""),
    ("cookieFile", ""),
    ("saveCookies", "false"),
];
/// In front of the options of the person's own `ssh`, which keeps the first value it is given:
/// no agent and no port of this machine is lent to the server, and nothing is asked.
const SSH: &str = "-o ForwardAgent=no -o ForwardX11=no -o ClearAllForwardings=yes \
                   -o PermitLocalCommand=no -o BatchMode=yes";
/// Beats every `.gitattributes` in the source: files are checked out as they are stored, with
/// other line ends, encodings, keywords and filters switched off.
const ATTRIBUTES: &str = "* -text !eol !ident !filter !working-tree-encoding\n";

/// Whether `repo` names a host somewhere else. An IP address is not a name, however it is
/// written, and `localhost`, `*.localhost` and `*.local` are this machine and its neighbours.
/// Where a name leads is not asked: the server of a company is a source like any other.
pub(crate) fn named_host(repo: &str) -> bool {
    let host = match repo.strip_prefix("git@") {
        Some(rest) => rest.split_once(':').map(|(host, _)| host.to_owned()),
        None => url::Url::parse(repo)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned)),
    };
    let Some(Ok(url::Host::Domain(name))) = host.map(|host| url::Host::parse(&host)) else {
        return false;
    };
    let last = name.trim_end_matches('.').rsplit('.').next();
    !matches!(last, None | Some("" | "localhost" | "local"))
}

/// The environment of a command that talks to the source at `url`. Settings for exactly this
/// address win over every other one the person has, also over one for its server.
fn transport(dir: &Path, url: &str) -> Vec<(String, OsString)> {
    let mut env: Vec<(String, OsString)> = TRANSPORT
        .iter()
        .map(|(key, value)| ((*key).to_owned(), value.into()))
        .collect();
    let scopes = ["http".to_owned(), format!("http.{url}")];
    let settings = scopes
        .iter()
        .flat_map(|scope| FOREIGN.map(|(key, value)| (format!("{scope}.{key}"), value)));
    let mut count = 0;
    for (key, value) in settings {
        env.push((format!("GIT_CONFIG_KEY_{count}"), key.into()));
        env.push((format!("GIT_CONFIG_VALUE_{count}"), value.into()));
        count += 1;
    }
    env.push(("GIT_CONFIG_COUNT".into(), count.to_string().into()));
    let set = |name: &str| {
        std::env::var(name)
            .ok()
            .filter(|own| !own.trim().is_empty())
    };
    let own = set("GIT_SSH_COMMAND")
        .or_else(|| {
            let said = Git::default().run(dir, &["config", "--get", "core.sshCommand"], None);
            String::from_utf8(said.ok()?).ok()
        })
        .or_else(|| set("GIT_SSH"));
    env.push(("GIT_SSH_COMMAND".into(), ssh(own.as_deref()).into()));
    env
}

/// The person's own `ssh` command, which knows the key that signs in, with [`SSH`] in front of
/// its options. One that does not start with a plain program is not used.
fn ssh(own: Option<&str>) -> String {
    let own = own.unwrap_or_default().trim();
    let (program, options) = own.split_once(char::is_whitespace).unwrap_or((own, ""));
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+~".contains(c);
    match !program.is_empty() && program.chars().all(plain) {
        true => format!("{program} {SSH} {options}"),
        false => format!("ssh {SSH}"),
    }
}

/// `git` with an environment of its own.
fn run(git: &Git, dir: &Path, args: &[&str], env: &[(String, OsString)]) -> Result<Vec<u8>> {
    let env: Vec<_> = env
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_os_str()))
        .collect();
    git.run_env(dir, args, None, &env)
}

/// One commit of a source, in a folder of its own that is removed with this value. Git has all of
/// it; its files are on disk only where [`Isolated::write`] put them.
pub(crate) struct Isolated {
    dir: PathBuf,
    repo: String,
    commit: String,
    /// Locked for as long as somebody looks.
    mark: Option<FileLease>,
}

impl Isolated {
    fn new(guard: &PathGuard, paths: &LocalPaths, repo: &str) -> Result<Self> {
        let cache = paths.vendor_cache();
        guard.create_dir_all(&cache)?;
        // One at a time: a folder another program has only just made is not marked yet.
        let gate = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(cache.join("lock"))?;
        let _gate = FileLease::exclusive(gate)?;
        sweep(&cache);
        let dir = tempfile::Builder::new()
            .prefix("look-")
            .tempdir_in(&cache)?;
        let mark = File::create(dir.path().join(MARK))?;
        let source = Self {
            mark: Some(FileLease::try_exclusive(mark)?),
            dir: dir.keep(),
            repo: repo.to_owned(),
            commit: String::new(),
        };
        let root = source.path();
        fs::create_dir(&root)?;
        source.local(&["init", "--quiet", "--template="])?;
        source.local(&["config", "--local", "remote.origin.url", repo])?;
        fs::create_dir_all(root.join(".git/info"))?;
        fs::write(root.join(".git/info/attributes"), ATTRIBUTES)?;
        Ok(source)
    }

    /// Get what the source at `url` calls `from`: one version alone, never the history of a
    /// source that does not give one out.
    fn download(&mut self, git: &Git, url: &str, from: &str) -> Result<()> {
        let root = self.path();
        let refspec = format!("+{from}:{REF}");
        let args = [
            // One pack, whose size has a limit, and no housekeeping that outlives the look.
            "-c",
            "fetch.unpackLimit=1",
            "-c",
            "gc.auto=0",
            "-c",
            "maintenance.auto=false",
            "fetch",
            "--quiet",
            "--depth=1",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            "--refmap=",
            "--",
            url,
            &refspec,
        ];
        run(git, &root, &args, &transport(&root, url))?;
        let name = format!("{REF}^{{commit}}");
        let commit = self
            .local(&["rev-parse", "--verify", "--quiet", &name])
            .map_err(|_| Code::NotFound.err("the source has no commit"))?;
        self.commit = String::from_utf8_lossy(&commit).trim().to_owned();
        self.local(&["update-ref", "--no-deref", "HEAD", &self.commit])?;
        Ok(())
    }

    /// The root of the checkout.
    pub fn path(&self) -> PathBuf {
        self.dir.join(SOURCE)
    }

    pub fn repo(&self) -> &str {
        &self.repo
    }

    pub fn commit(&self) -> &str {
        &self.commit
    }

    /// Git without the settings of this machine, in the checkout.
    pub(super) fn local(&self, args: &[&str]) -> Result<Vec<u8>> {
        self.fed(args, None)
    }

    fn fed(&self, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>> {
        let plain = PLAIN.map(|(key, value)| (key, value.as_ref()));
        Git::new(PATIENCE, OUTPUT).run_env(&self.path(), args, input, &plain)
    }

    /// Write out the files of `folders` as Git keeps them.
    pub(super) fn write(&self, folders: &[&str]) -> Result<()> {
        if folders.is_empty() {
            return Ok(());
        }
        let args = [
            "--literal-pathspecs",
            "checkout",
            "--quiet",
            "--force",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
            &self.commit,
        ];
        let folders = folders.join("\0");
        self.fed(&args, Some(folders.as_bytes())).map_err(full)?;
        Ok(())
    }
}

impl Drop for Isolated {
    fn drop(&mut self) {
        // A helper of a Git that was ended a moment ago may still write. What stays all the
        // same goes with the next look.
        for _ in 0..50 {
            match fs::remove_dir_all(&self.dir) {
                Err(e) if e.kind() != ErrorKind::NotFound => {
                    thread::sleep(Duration::from_millis(20));
                }
                _ => break,
            }
        }
        self.mark = None;
    }
}

/// Remove the folders nobody looks at any more: those of programs that were killed.
fn sweep(cache: &Path) {
    for entry in fs::read_dir(cache).into_iter().flatten().flatten() {
        let dir = entry.path();
        let in_use = || {
            let mark = File::options().write(true).open(dir.join(MARK));
            mark.is_ok_and(|mark| FileLease::try_exclusive(mark).is_err())
        };
        if entry.file_type().is_ok_and(|t| t.is_dir()) && !in_use() {
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

/// What a source calls something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Named {
    Branch(String),
    Tag(String),
}

/// The branches and tags of the source at `url`. Nothing is fetched.
pub(crate) fn branches(
    guard: &PathGuard,
    paths: &LocalPaths,
    url: &str,
    patience: Duration,
) -> Result<Vec<Named>> {
    let dir = paths.vendor_cache();
    guard.create_dir_all(&dir)?;
    let git = Git::new(patience.min(Duration::from_secs(60)), OUTPUT);
    let kinds = ["--quiet", "--heads", "--tags", "--refs"];
    let args = [&["ls-remote"], &kinds[..], &["--", url]].concat();
    let out = run(&git, &dir, &args, &transport(&dir, url))?;
    Ok(String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|line| {
            let name = line.split_once('\t')?.1;
            match name.strip_prefix("refs/heads/") {
                Some(name) => Some(Named::Branch(name.to_owned())),
                None => Some(Named::Tag(name.strip_prefix("refs/tags/")?.to_owned())),
            }
        })
        .collect())
}

/// The wanted commit of `repo`, reached at `url`, checked out.
pub(crate) fn fetch(
    guard: &PathGuard,
    paths: &LocalPaths,
    repo: &str,
    url: &str,
    want: &Want<'_>,
    patience: Duration,
) -> Result<Isolated> {
    if !named_host(repo) {
        return Err(told(
            Code::Blocked,
            "这个来源的地址是一个 IP，或者是这台电脑、局域网里的名字，不去那里拉",
            "存好的那一份照常能用。要更新，换成用域名的地址重新添加",
        ));
    }
    let from = match want {
        Want::Latest => "HEAD".to_owned(),
        Want::Branch(name) if format_v1::git_branch(name) => format!("refs/heads/{name}"),
        Want::Tag(name) if format_v1::git_branch(name) => format!("refs/tags/{name}"),
        Want::Commit(commit) if oid(commit) => (*commit).to_owned(),
        _ => return Err(Code::InvalidParams.err("not a branch, a tag or a full commit ID")),
    };
    let bring = || {
        let mut source = Isolated::new(guard, paths, repo)?;
        let git = Git::new(patience, OUTPUT).with_largest_file(MOST);
        source.download(&git, url, &from)?;
        match want {
            Want::Commit(commit) if *commit != source.commit => Err(withheld()),
            _ => Ok(source),
        }
    };
    bring().map_err(|e| unfetched(full(e), want))
}

fn withheld() -> Error {
    told(
        Code::NotFound,
        "来源给不出这一版：可能已经被作者删掉，也可能这个网站不让单独拉某一版",
        "重新看一次来源里最新的那一版",
    )
}

fn unfetched(e: Error, want: &Want<'_>) -> Error {
    // Stopped by the person: that is no failure of the source.
    if !Code::GitFailed.is(&e) {
        return e;
    }
    let details = e.details.unwrap_or_default();
    let said = details["stderr"].as_str().unwrap_or_default();
    let refused = said.contains("not our ref") || said.contains("unadvertised object");
    if refused && matches!(want, Want::Commit(_)) {
        return withheld();
    }
    if said.contains("File too large") {
        return told(
            Code::TooLarge,
            "来源太大，已经停下",
            "换一个小一点的仓库，或者请作者把技能单独放一个仓库。什么都没有存",
        );
    }
    Code::GitFailed
        .err(
            "could not fetch the source of this skill; the stored snapshot is untouched and \
             keeps working",
        )
        .details(details)
}

/// The disk of this machine is full: said as that, whichever step ran into it.
fn full(e: Error) -> Error {
    let details = e.details.as_ref();
    let said = details.and_then(|d| d["stderr"].as_str());
    let no_room = |text: &str| text.contains("No space left on device");
    match no_room(&e.message) || said.is_some_and(no_room) {
        true => told(
            Code::Io,
            "这台电脑的磁盘满了，放不下来源",
            "清出一些空间再试。什么都没有存",
        ),
        false => e,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        sync::mpsc,
        thread,
    };

    /// A look in a home of its own, before anything is fetched.
    fn look(home: &Path) -> (PathGuard, LocalPaths) {
        let legacy = crate::v2::contract::LegacyDirs::new(home, None);
        let guard = PathGuard::new(home.to_owned(), legacy).unwrap();
        (guard, LocalPaths::for_home(home))
    }

    fn folders(paths: &LocalPaths) -> Vec<PathBuf> {
        let entries = fs::read_dir(paths.vendor_cache()).unwrap();
        let all = entries.map(|e| e.unwrap().path());
        all.filter(|p| p.is_dir()).collect()
    }

    #[test]
    fn a_look_goes_with_its_folder_and_leaves_the_others_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let (guard, paths) = look(&home);
        let new = || Isolated::new(&guard, &paths, "https://source.invalid/a/b.git").unwrap();
        let first = new();
        let old = paths.vendor_cache().join("look-old");
        fs::create_dir_all(old.join("source/.git")).unwrap();
        fs::write(old.join(MARK), "").unwrap();
        fs::write(old.join("source/.git/index.lock"), "").unwrap();
        let second = new();
        assert_ne!(first.path(), second.path());
        let mut both = [first.dir.clone(), second.dir.clone()];
        both.sort();
        let mut there = folders(&paths);
        there.sort();
        assert_eq!(
            there, both,
            "the one of a killed program is gone, those in use are not"
        );
        drop(first);
        assert_eq!(folders(&paths), [second.dir.clone()]);
        assert!(second.path().is_dir());
        drop(second);
        assert!(folders(&paths).is_empty());
    }

    #[test]
    fn a_download_that_is_too_large_ends_and_leaves_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let author = home.join("author");
        fs::create_dir(&author).unwrap();
        // Two megabytes nobody can make smaller, and the picture of a crane.
        let mut noise = vec![0u8; 2_000_000];
        rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut noise);
        fs::write(author.join("noise"), noise).unwrap();
        for args in [
            &["init", "--quiet", "--template="][..],
            &["add", "--", "."],
            &["commit", "--quiet", "-m", "first"],
        ] {
            Git::default().run(&author, args, None).unwrap();
        }
        let (guard, paths) = look(&home);
        let mut source = Isolated::new(&guard, &paths, "https://source.invalid/a/b.git").unwrap();
        let url = author.to_str().unwrap();
        let git = Git::default().with_largest_file(1_000_000);
        let e = source.download(&git, url, "HEAD").unwrap_err();
        assert_eq!(unfetched(e, &Want::Latest).message, "来源太大，已经停下");
        let git = Git::default().with_largest_file(4_000_000);
        source.download(&git, url, "HEAD").unwrap();
        assert!(!source.path().join("noise").exists());
        source.write(&["noise"]).unwrap();
        assert!(source.path().join("noise").exists());
        drop(source);
        assert!(folders(&paths).is_empty());
    }

    #[test]
    fn a_full_disk_is_said_as_that() {
        let git = Code::GitFailed
            .err("git fetch failed (exit 128)")
            .details(json!({"stderr": "fatal: write error: No space left on device"}));
        let own = Error::from(std::io::Error::from_raw_os_error(libc::ENOSPC));
        for e in [git, own] {
            let e = full(e);
            assert_eq!(e.message, "这台电脑的磁盘满了，放不下来源");
            assert_eq!(e.details.unwrap()["reason"], "link");
        }
        let other = Code::GitFailed.err("git fetch failed (exit 128)");
        assert_eq!(full(other).message, "git fetch failed (exit 128)");
    }

    #[test]
    fn the_ssh_of_the_person_keeps_its_options_behind_the_forced_ones() {
        assert_eq!(ssh(None), format!("ssh {SSH}"));
        assert_eq!(ssh(Some(" \n")), format!("ssh {SSH}"));
        assert_eq!(
            ssh(Some("~/bin/ssh -i ~/.ssh/work -o ForwardAgent=yes\n")),
            format!("~/bin/ssh {SSH} -i ~/.ssh/work -o ForwardAgent=yes")
        );
        for odd in ["FORWARD=yes ssh -A", "'/my bin/ssh' -A", "$(pick) -A"] {
            assert_eq!(ssh(Some(odd)), format!("ssh {SSH}"), "{odd}");
        }
        for forced in [
            "ForwardAgent=no",
            "ClearAllForwardings=yes",
            "BatchMode=yes",
        ] {
            assert!(SSH.contains(&format!("-o {forced}")));
        }
    }

    /// Settings a person has for one server beat the ones for every server: the ones forced here
    /// have to be about the very address.
    #[test]
    fn a_source_gets_no_header_and_no_cookie_and_cannot_send_git_elsewhere() {
        let elsewhere = TcpListener::bind("127.0.0.1:0").unwrap();
        elsewhere.set_nonblocking(true).unwrap();
        let there = elsewhere.local_addr().unwrap();
        let source = TcpListener::bind("127.0.0.1:0").unwrap();
        let here = source.local_addr().unwrap();
        let (send, heard) = mpsc::channel();
        thread::spawn(move || {
            for guest in source.incoming() {
                let mut guest = guest.unwrap();
                let lines = BufReader::new(guest.try_clone().unwrap()).lines();
                let asked: Vec<String> = lines
                    .map_while(|line| line.ok().filter(|line| !line.is_empty()))
                    .collect();
                let answer = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://{there}/kit.git/info/refs\r\n\
                     Content-Length: 0\r\nConnection: close\r\n\r\n"
                );
                guest.write_all(answer.as_bytes()).unwrap();
                send.send(asked.join("\n").to_lowercase()).unwrap();
            }
        });
        let tmp = tempfile::tempdir().unwrap();
        let own = |name: &str, text: String| {
            let path = tmp.path().join(name);
            fs::write(&path, text).unwrap();
            path.to_str().unwrap().to_owned()
        };
        let cookies = "127.0.0.1\tFALSE\t/\tFALSE\t0\tpaper\tcrane\n".to_owned();
        let cookies = own("cookies", cookies);
        let config = own(
            "config",
            format!(
                "[http]\n\textraHeader = X-Paper: every\n[http \"http://{here}/\"]\n\
                 \tfollowRedirects = true\n\textraHeader = X-Paper: one\n\
                 \tcookieFile = {cookies}\n"
            ),
        );
        let url = format!("http://{here}/art/kit.git");
        let mut env = transport(tmp.path(), &url);
        for (key, value) in &mut env {
            if key == "GIT_ALLOW_PROTOCOL" {
                *value = "http".into();
            }
        }
        env.push(("GIT_CONFIG_GLOBAL".into(), config.into()));
        env.push(("GIT_CONFIG_NOSYSTEM".into(), "1".into()));
        let git = Git::new(Duration::from_secs(30), 1024);
        let e = run(&git, tmp.path(), &["ls-remote", "--", &url], &env).unwrap_err();
        assert!(e.details.unwrap()["stderr"]
            .as_str()
            .unwrap()
            .contains("302"));
        let asked = heard.recv().unwrap();
        assert!(asked.starts_with("get /art/kit.git/info/refs"), "{asked}");
        assert!(
            !asked.contains("x-paper") && !asked.contains("cookie"),
            "{asked}"
        );
        assert!(elsewhere.accept().is_err(), "Git went where it was sent");
    }
}
