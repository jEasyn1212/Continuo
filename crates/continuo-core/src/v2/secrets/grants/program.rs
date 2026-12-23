//! Resolve stdio programs without consulting or executing the ambient PATH.
//! Only the trusted host supplies local executables. Repository scripts come
//! from the same reviewed inventory used by composition.
use super::*;
use crate::v2::git::control::safe_relative;

#[derive(Default, Serialize)]
pub(super) struct Program {
    local: Option<(PathBuf, String)>,
    files: BTreeMap<String, RepoEntry>,
}

fn executable(env: &ServiceEnv, path: &Path) -> Result<String> {
    if !path.is_absolute() || path.starts_with(env.paths().config_dir()) {
        return Err(pending());
    }
    let bytes = identity::read(env.guard(), path, false)?.ok_or_else(pending)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = std::fs::symlink_metadata(path)?;
        if !metadata.is_file() || metadata.mode() & 0o111 == 0 {
            return Err(pending());
        }
        Ok(sha256_hex(&bytes))
    }
    #[cfg(not(unix))]
    {
        let _ = bytes;
        Err(pending())
    }
}

impl Program {
    pub fn bind(
        env: &ServiceEnv,
        host: &Host,
        target: &str,
        repo: &Path,
        entries: &BTreeMap<String, RepoEntry>,
        supports_cwd: bool,
        m: &mut ResolvedMcp,
    ) -> Result<Self> {
        let mut program = Self::default();
        if m.transport != "stdio" {
            return Ok(program);
        }
        let cwd = m
            .fields
            .get("cwd")
            .and_then(Value::as_str)
            .map(|p| repo.join(p))
            .unwrap_or_else(|| repo.to_owned());
        // Pin the same directory used below in the host-only native entry.
        // Relative paths would otherwise depend on the agent's launch directory.
        if supports_cwd {
            m.fields["cwd"] = Value::String(cwd.to_str().ok_or_else(pending)?.into());
        }
        let command = m.fields["command"].as_str().ok_or_else(pending)?;
        let mapped = host.programs.get(&(target.to_owned(), command.to_owned()));
        let path = if command.contains('/') {
            cwd.join(command)
        } else {
            // Every landing says for itself what the name stands for.
            mapped
                .cloned()
                .ok_or_else(|| about(reason("program_not_mapped"), "command", json!(command)))?
        };
        if path.starts_with(repo) {
            if !program.bind_file(repo, &path, entries)?.executable {
                return Err(pending());
            }
        } else {
            if mapped != Some(&path) {
                return Err(pending());
            }
            program.local = Some((path.clone(), executable(env, &path)?));
        }
        // Never leave a bare name to be re-resolved by a different agent PATH.
        m.fields["command"] = Value::String(path.to_str().ok_or_else(pending)?.into());
        if let Some(args) = m.fields.get_mut("args").and_then(Value::as_array_mut) {
            for arg in args {
                let text = arg.as_str().ok_or_else(pending)?;
                let (prefix, value) = text
                    .split_once('=')
                    .map_or(("", text), |(name, value)| (&text[..name.len() + 1], value));
                let path = cwd.join(value);
                let known = path
                    .strip_prefix(repo)
                    .ok()
                    .and_then(Path::to_str)
                    .is_some_and(|s| entries.contains_key(s));
                // Plain arguments remain opaque. Path-shaped operands must
                // resolve to a specific reviewed file, including --flag=path.
                if known
                    || value.contains('/')
                    || Path::new(value).extension().is_some_and(|x| {
                        matches!(
                            x.to_str(),
                            Some("sh" | "py" | "rb" | "js" | "ts" | "mjs" | "cjs" | "pl")
                        )
                    })
                {
                    program.bind_file(repo, &path, entries)?;
                    *arg = Value::String(format!("{prefix}{}", path.to_str().ok_or_else(pending)?));
                }
            }
        }
        Ok(program)
    }
    fn bind_file(
        &mut self,
        repo: &Path,
        path: &Path,
        entries: &BTreeMap<String, RepoEntry>,
    ) -> Result<&RepoEntry> {
        let relative = path
            .strip_prefix(repo)
            .ok()
            .and_then(Path::to_str)
            .ok_or_else(pending)?;
        if !safe_relative(relative) {
            return Err(pending());
        }
        let entry = entries.get(relative).ok_or_else(pending)?;
        Ok(self
            .files
            .entry(relative.into())
            .or_insert_with(|| entry.clone()))
    }
    pub fn history_paths(&self) -> Vec<String> {
        self.files
            .keys()
            .map(|p| format!(":(literal){p}"))
            .collect()
    }
    pub fn recheck(&self, env: &ServiceEnv) -> Result<()> {
        if let Some((path, sha)) = &self.local {
            if executable(env, path)? != *sha {
                return Err(pending());
            }
        }
        Ok(())
    }
}
