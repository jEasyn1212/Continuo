//! Fetching a third-party source into an isolated checkout. Nothing here is trusted or stored:
//! `prepare_import` checks origin, commit and every byte again before anything becomes a
//! snapshot. The checkout is a cache kept between a preview and its confirmation, so that
//! confirming needs no network and gets the bytes that were shown.
use super::*;
use std::{ffi::OsString, time::Duration};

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
    /// A full commit ID; no network when it was fetched before.
    Commit(&'a str),
}

const REF: &str = "refs/continuo/upstream";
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

fn place(paths: &LocalPaths, repo: &str) -> PathBuf {
    paths
        .vendor_cache()
        .join(&sha256_hex(repo.as_bytes())[..16])
}

/// Forget the isolated checkout of `repo`.
pub(crate) fn discard(guard: &PathGuard, paths: &LocalPaths, repo: &str) -> Result<()> {
    let dir = place(paths, repo);
    guard.verify(&dir)?;
    match fs::remove_dir_all(&dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Forget the checkouts nobody fetched into for a day, all but the one of `repo`: what was only
/// looked at is not kept.
pub(crate) fn sweep(guard: &PathGuard, paths: &LocalPaths, repo: &str) {
    let keep = place(paths, repo);
    if guard.verify(&keep).is_err() {
        return;
    }
    let old = |dir: &Path| {
        let used = fs::metadata(dir.join(".git/info/attributes")).and_then(|m| m.modified());
        used.is_ok_and(|at| {
            at.elapsed()
                .is_ok_and(|age| age > Duration::from_secs(24 * 60 * 60))
        })
    };
    for entry in fs::read_dir(paths.vendor_cache()).into_iter().flatten() {
        let Ok(entry) = entry else { continue };
        if entry.path() != keep && entry.file_type().is_ok_and(|t| t.is_dir()) && old(&entry.path())
        {
            let _ = fs::remove_dir_all(entry.path());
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
pub(crate) fn branches(guard: &PathGuard, paths: &LocalPaths, url: &str) -> Result<Vec<Named>> {
    let dir = paths.vendor_cache();
    guard.create_dir_all(&dir)?;
    let git = Git::new(Duration::from_secs(60), 8 * 1024 * 1024);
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

/// Check out the wanted commit of `repo`, reached at `url`; returns the checkout and its commit.
pub(crate) fn fetch(
    guard: &PathGuard,
    paths: &LocalPaths,
    repo: &str,
    url: &str,
    want: &Want<'_>,
) -> Result<(PathBuf, String)> {
    if !named_host(repo) {
        return Err(told(
            Code::Blocked,
            "这个来源的地址是一个 IP，或者是这台电脑、局域网里的名字，不去那里拉",
            "存好的那一份照常能用。要更新，换成用域名的地址重新添加",
        ));
    }
    let dir = place(paths, repo);
    let git = Git::new(Duration::from_secs(300), 8 * 1024 * 1024);
    let plain = PLAIN.map(|(key, value)| (key.to_owned(), value.into()));
    let local = |args: &[&str]| run(&git, &dir, args, &plain);
    guard.create_dir_all(&dir)?;
    if !dir.join(".git").is_dir() {
        local(&["init", "--quiet", "--template="])?;
    }
    local(&["config", "--local", "remote.origin.url", repo])?;
    let away = transport(&dir, url);
    fs::create_dir_all(dir.join(".git/info"))?;
    fs::write(dir.join(".git/info/attributes"), ATTRIBUTES)?;
    let resolve = |name: &str| -> Option<String> {
        let name = format!("{name}^{{commit}}");
        let out = local(&["rev-parse", "--verify", "--quiet", &name]).ok()?;
        Some(String::from_utf8_lossy(&out).trim().to_owned())
    };
    let get = |shallow: bool, refspec: &str| {
        let mut args = vec!["fetch", "--quiet"];
        if shallow {
            args.push("--depth=1");
        }
        args.extend([
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            "--refmap=",
            "--",
            url,
            refspec,
        ]);
        run(&git, &dir, &args, &away).map_err(|e| {
            // Stopped by the person: that is no failure of the source.
            if !Code::GitFailed.is(&e) {
                return e;
            }
            let error = Code::GitFailed.err(
                "could not fetch the source of this skill; the stored snapshot is untouched and \
                 keeps working",
            );
            match e.details {
                Some(details) => error.details(details),
                None => error,
            }
        })
    };
    let commit = match want {
        Want::Commit(commit) => {
            if !oid(commit) {
                return Err(Code::InvalidParams.err("commit must be a full commit ID"));
            }
            if resolve(commit).is_none() && get(true, &format!("+{commit}:{REF}")).is_err() {
                // Some servers only hand out what a branch names.
                get(false, "+refs/heads/*:refs/continuo/heads/*")?;
            }
            resolve(commit)
                .ok_or_else(|| Code::NotFound.err("the source no longer has this commit"))?
        }
        Want::Latest | Want::Branch(_) | Want::Tag(_) => {
            let from = match want {
                Want::Tag(name) => {
                    if !format_v1::git_branch(name) {
                        return Err(Code::InvalidParams.err("not a tag name"));
                    }
                    format!("refs/tags/{name}")
                }
                Want::Branch(name) => {
                    if !format_v1::git_branch(name) {
                        return Err(Code::InvalidParams.err("not a branch name"));
                    }
                    format!("refs/heads/{name}")
                }
                _ => "HEAD".into(),
            };
            get(true, &format!("+{from}:{REF}"))?;
            resolve(REF).ok_or_else(|| Code::NotFound.err("the source has no commit"))?
        }
    };
    local(&["checkout", "--quiet", "--force", "--detach", &commit])?;
    local(&["clean", "-ffdxq"])?;
    Ok((dir, commit))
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
