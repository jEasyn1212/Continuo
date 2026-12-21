use super::*;

/// Capture the destination *before* a push. A lost response is not proof
/// of failure. Reconcile against that same approved remote, never retry a
/// push merely to learn whether the first one went through.
#[derive(Serialize, Deserialize)]
pub struct Publication {
    commit: String,
    remote: String,
}
#[derive(PartialEq, Eq, Debug)]
pub enum PublicationState {
    Published,
    NotPublished,
    Unknown,
}
fn stage(env: &ServiceEnv) -> Staging {
    Staging::new(env.paths(), Git::default()).with_guard(env.guard().clone())
}
impl Publication {
    pub fn capture(env: &ServiceEnv) -> Result<Self> {
        let s = stage(env);
        Ok(Self {
            commit: s.head()?.ok_or_else(pending)?,
            remote: sha256_hex(s.remote()?.ok_or_else(pending)?.as_bytes()),
        })
    }
    pub fn reconcile(&self, env: &ServiceEnv, lock: &TxLock) -> PublicationState {
        self.verify(env, lock).unwrap_or(PublicationState::Unknown)
    }
    fn verify(&self, env: &ServiceEnv, lock: &TxLock) -> Result<PublicationState> {
        let s = stage(env);
        if self.commit.len() != 40
            || !self.commit.bytes().all(|b| b.is_ascii_hexdigit())
            || sha256_hex(s.remote()?.ok_or_else(pending)?.as_bytes()) != self.remote
        {
            return Err(pending());
        }
        Vault::open(env)?.reconcile(lock)?;
        let vault = Vault::open(env)?;
        let observed = s.fetch_incoming(lock, &Drafts::new(), &|r| vault.check(lock, r))?;
        if observed.remote() == self.commit {
            return Ok(PublicationState::Published);
        }
        let base = Git::default().run(
            s.dir(),
            &["merge-base", &self.commit, observed.remote()],
            None,
        )?;
        if std::str::from_utf8(&base).map_err(|_| pending())?.trim() == self.commit {
            Ok(PublicationState::Published)
        } else {
            Ok(PublicationState::NotPublished)
        }
    }
}
