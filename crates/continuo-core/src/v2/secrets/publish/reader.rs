//! This device's approved key, for opening encrypted entries in memory (`secrets::sealed`).
//! Reads only: no lock, no new key, no rewrite of `local.toml` or the device state.
use super::*;

pub(in crate::v2::secrets) struct Reader {
    key: Identity,
    device: String,
    public: String,
}

impl Reader {
    /// Only a device this machine confirmed on the recipient list opens anything; the error
    /// carries the step that makes it one.
    pub fn open(env: &ServiceEnv) -> Result<Self> {
        let vault = Vault::open(env)?;
        let Some(approved) = &vault.state.approved else {
            vault.require_member()?;
            return Err(non_member());
        };
        let account = digest_json(&(&vault.repo.repo_id, &vault.repo.device))?;
        let key = identity::existing(env.guard(), env.paths(), vault.backend, &account)?;
        let public = key.to_public().to_string();
        if public != approved.public {
            return Err(blocked());
        }
        Ok(Self {
            key,
            device: vault.repo.device.clone(),
            public,
        })
    }

    pub fn decrypt(&self, cipher: &[u8]) -> Result<Secret> {
        envelope::decrypt(cipher, &self.key)
    }

    /// Whether a recipient list names this device with this key.
    pub fn listed(&self, list: &[u8]) -> bool {
        parse::<List>(list).is_ok_and(|l| l.member(&self.device, &self.public))
    }
}
