//! Only B7's locked store callback can supply these inputs. Secret bytes
//! never pass through JSON, the Git index, or a plaintext working directory.
use super::*;
use crate::v2::import::batch::{Destination, PrivateInputs};

impl Vault<'_> {
    pub(crate) fn import_context(&self) -> Result<String> {
        digest_json(&(
            &self.repo.repo_id,
            &self.repo.device,
            &self.repo.repo,
            &self.config,
            &self.original,
            self.s.remote()?,
        ))
    }

    /// The same reviewed change set as a local commit only, for a library that has no remote
    /// yet or was never pushed. Nothing in it may need encryption. The first push still reviews
    /// the destination and scans the whole history, like any other local commit.
    pub(crate) fn store_import(
        &self,
        lock: &TxLock,
        change: &RepoChangeset,
        inputs: &PrivateInputs,
    ) -> Result<String> {
        if !inputs.is_empty()
            || change
                .paths()
                .any(|p| p.starts_with("secrets/") || p.ends_with(".age"))
        {
            return Err(invalid());
        }
        self.current(lock)?;
        if self.state.pending.is_some() || self.state.hold.is_some() {
            return Err(blocked());
        }
        self.s.commit(lock, change)
    }

    pub(crate) fn publish_import(
        &mut self,
        lock: &TxLock,
        change: &RepoChangeset,
        inputs: PrivateInputs,
    ) -> Result<String> {
        let parent = change.parent.as_deref().ok_or_else(invalid)?;
        if change
            .paths()
            .any(|p| p.starts_with("secrets/") || p.ends_with(".age"))
        {
            return Err(invalid());
        }
        self.fresh(lock, parent, None)?;
        self.require_member()?;
        let mut plan = change.clone();
        let mut public = None;
        let mut local = BTreeMap::new();
        if !inputs.is_empty() {
            let list = self
                .list(parent)?
                .ok_or_else(|| Code::Blocked.err("请先在本机创建恢复密钥或加入设备名单"))?;
            let key = self.key(lock, false)?;
            self.require_trust(parent, &key)?;
            public = Some(key.to_public().to_string());
            let recipients = list.keys()?;
            let mut manifest = self.manifest(parent)?;
            for (id, route) in inputs.routes() {
                let path = if id.starts_with("notes/") && id.ends_with(".md.age")
                    || id.starts_with("skills/") && id.ends_with(".tar.age")
                {
                    if route != Destination::Encrypted {
                        return Err(invalid());
                    }
                    id.to_owned()
                } else {
                    if checked(id)? == "recovery-key"
                        || manifest.local_only.iter().any(|s| s == id)
                        || self.state.drafts.contains_key(id)
                    {
                        return Err(blocked());
                    }
                    format!("secrets/{id}.age")
                };
                if self.s.show(parent, &path)?.is_some() {
                    return Err(blocked());
                }
                let value = inputs.value(id)?;
                if value.is_empty() {
                    return Err(invalid());
                }
                if route == Destination::LocalOnly {
                    if self.backend != Backend::Keychain {
                        return Err(Code::Blocked.err("仅本机密钥需要设备钥匙串，未提交本次导入"));
                    }
                    // Keep only a device-encrypted pending value until the remote
                    // is verified. Retry of the same keychain insertion is safe.
                    local.insert(
                        id.to_owned(),
                        envelope::encrypt(&value, &[key.to_public()])?,
                    );
                    manifest.local_only.push(id.to_owned());
                    continue;
                }
                if route != Destination::Encrypted {
                    return Err(invalid());
                }
                encrypt::verify(&path, &value)?;
                let content = envelope::encrypt(&value, &recipients)?;
                manifest.files.push(Item {
                    path: path.clone(),
                    generation: list.generation,
                    sha256: sha256_hex(&content),
                });
                plan.changes.push(RepoFileChange {
                    path,
                    before: None,
                    after: Some(RepoBlob {
                        content,
                        executable: false,
                    }),
                });
            }
            manifest.files.sort_by(|a, b| a.path.cmp(&b.path));
            manifest.local_only.sort();
            plan.changes.push(RepoFileChange {
                path: MANIFEST.into(),
                before: Some(RepoEntry::of(&self.bytes(parent, MANIFEST)?, false)),
                after: Some(RepoBlob {
                    content: encode(&manifest)?,
                    executable: false,
                }),
            });
        }
        self.submit_changes(lock, &plan, public, None, local)
    }
}
