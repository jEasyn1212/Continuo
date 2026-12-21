use super::*;
use age::x25519::Recipient;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Device {
    pub id: String,
    pub public_key: String,
    pub joined_at: String,
    pub approved_by: String,
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct List {
    pub generation: u64,
    pub recovery: String,
    pub devices: Vec<Device>,
}
impl List {
    pub fn keys(&self) -> Result<Vec<Recipient>> {
        if self.generation == 0 || self.devices.is_empty() {
            return Err(invalid());
        }
        let mut ids = BTreeSet::new();
        let mut unique = BTreeSet::from([&self.recovery]);
        let mut keys = vec![envelope::public(&self.recovery)?];
        for d in &self.devices {
            checked(&d.id)?;
            checked(&d.approved_by)?;
            if !ids.insert(&d.id)
                || !unique.insert(&d.public_key)
                || !d.joined_at.ends_with('Z')
                || d.joined_at
                    .parse::<toml::value::Datetime>()
                    .ok()
                    .is_none_or(|t| t.time.is_none() || t.date.is_none())
            {
                return Err(invalid());
            }
            keys.push(envelope::public(&d.public_key)?);
        }
        Ok(keys)
    }
    pub fn member(&self, id: &str, public: &str) -> bool {
        self.devices
            .iter()
            .any(|d| d.id == id && d.public_key == public)
    }
    pub fn add(&mut self, id: &str, public: String, by: &str) -> Result<()> {
        self.devices.push(Device {
            id: checked(id)?.into(),
            public_key: public,
            approved_by: by.into(),
            joined_at: utc()?,
        });
        self.keys()?;
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pending {
    pub public_key: String,
    pub request_id: uuid::Uuid,
}
impl Pending {
    pub fn code(&self, repo_id: &str) -> Result<String> {
        envelope::public(&self.public_key)?;
        if self.request_id.get_version_num() != 4
            || self.request_id.get_variant() != uuid::Variant::RFC4122
        {
            return Err(invalid());
        }
        let hash = digest_json(&(repo_id, self.request_id, &self.public_key))?;
        Ok(review::grouped(&hash))
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    #[serde(default)]
    pub local_only: Vec<String>,
    #[serde(default)]
    pub files: Vec<Item>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Item {
    pub path: String,
    pub generation: u64,
    pub sha256: String,
}

#[cfg(unix)]
pub(super) fn utc() -> Result<String> {
    // Display only. Generation and parent commits determine causality.
    let time = unsafe { libc::time(std::ptr::null_mut()) };
    let mut t = std::mem::MaybeUninit::uninit();
    if unsafe { libc::gmtime_r(&time, t.as_mut_ptr()) }.is_null() {
        return Err(blocked());
    }
    let t = unsafe { t.assume_init() };
    Ok(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        t.tm_year + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec
    ))
}
#[cfg(not(unix))]
pub(super) fn utc() -> Result<String> {
    Err(blocked())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pairing_code_binds_repo_request_and_key_with_128_bits() {
        let mut pending = Pending {
            request_id: uuid::Uuid::new_v4(),
            public_key: Identity::generate().to_public().to_string(),
        };
        let code = pending.code("first").unwrap();
        assert_eq!(code.split('-').count(), 8);
        assert_eq!(code.replace('-', "").len(), 32);
        assert_ne!(pending.code("second").unwrap(), code);
        let original = pending.request_id;
        pending.request_id = uuid::Uuid::new_v4();
        assert_ne!(pending.code("first").unwrap(), code);
        pending.request_id = original;
        pending.public_key = Identity::generate().to_public().to_string();
        assert_ne!(pending.code("first").unwrap(), code);
    }
}
