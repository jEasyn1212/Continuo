//! Device identities are isolated from the repository. Keychain interaction
//! is disabled before opening the default keychain. A locked keychain is an
//! error, never permission to silently create a replacement file identity.
use super::{blocked, envelope::identity, invalid, MAX};
use crate::{
    v2::contract::{LocalPaths, PathGuard, TxLock},
    Result,
};
use age::{secrecy::ExposeSecret, x25519::Identity};
use std::{
    fs::{File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::Path,
};
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    Keychain,
    File,
}
impl Backend {
    pub fn reference(self) -> &'static str {
        match self {
            Self::Keychain => "keychain:continuo-device",
            Self::File => "~/.config/continuo/keys/device.key",
        }
    }
}
pub(super) fn read(
    guard: &PathGuard,
    path: &Path,
    private: bool,
) -> Result<Option<Zeroizing<Vec<u8>>>> {
    guard.verify(path)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = match options.open(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(blocked()),
        Ok(f) => f,
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX as u64 {
        return Err(invalid());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1
            || (private
                && (meta.mode() & 0o7777 != 0o600 || meta.uid() != unsafe { libc::geteuid() }))
        {
            return Err(blocked());
        }
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(meta.len() as usize + 1));
    file.take(meta.len() + 1).read_to_end(&mut bytes)?;
    if bytes.len() != meta.len() as usize {
        return Err(invalid());
    }
    Ok(Some(bytes))
}

// Bookkeeping and key material must never be copied into native writer receipts.
pub(super) fn save(lock: &TxLock, path: &Path, data: &[u8], replace: bool) -> Result<()> {
    let dir = path.parent().ok_or_else(invalid)?;
    lock.guard().create_dir_all(dir)?;
    lock.guard().verify(path)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    temp.write_all(data)?;
    temp.as_file().sync_all()?;
    lock.guard().verify(path)?;
    if replace {
        temp.persist(path)
    } else {
        temp.persist_noclobber(path)
    }
    .map_err(|_| blocked())?;
    File::open(dir)?.sync_all()?;
    if read(lock.guard(), path, true)?
        .as_deref()
        .map(Vec::as_slice)
        != Some(data)
    {
        return Err(blocked());
    }
    Ok(())
}

pub(super) fn load(
    lock: &TxLock,
    backend: Backend,
    account: &str,
    create: bool,
) -> Result<Identity> {
    if !create {
        return existing(lock.guard(), lock.paths(), backend, account);
    }
    match backend {
        Backend::File => {
            let path = key_file(lock.paths());
            if let Some(bytes) = read(lock.guard(), &path, true)? {
                return identity(&bytes);
            }
            let key = Identity::generate();
            save(
                lock,
                &path,
                key.to_string().expose_secret().as_bytes(),
                false,
            )?;
            Ok(key)
        }
        Backend::Keychain => keychain(lock.guard(), account, create),
    }
}

fn key_file(paths: &LocalPaths) -> std::path::PathBuf {
    paths.config_dir().join("keys/device.key")
}

/// The device key that already exists. Never creates one, writes nothing and needs no lock, so
/// reads and previews can open encrypted entries with it.
pub(super) fn existing(
    guard: &PathGuard,
    paths: &LocalPaths,
    backend: Backend,
    account: &str,
) -> Result<Identity> {
    match backend {
        Backend::File => match read(guard, &key_file(paths), true)? {
            Some(bytes) => identity(&bytes),
            None => Err(blocked()),
        },
        Backend::Keychain => keychain(guard, account, false),
    }
}
// The only Keychain operations used here are read and insert-if-absent.
// Tests substitute a private in-memory implementation of this interface.
trait Store {
    fn find(&self, account: &str) -> Result<Option<Identity>>;
    fn insert(&self, account: &str, key: &Identity) -> Result<()>;
}
fn access(store: &dyn Store, account: &str, create: bool) -> Result<Identity> {
    if let Some(key) = store.find(account)? {
        return Ok(key);
    }
    if !create {
        return Err(blocked());
    }
    let key = Identity::generate();
    store.insert(account, &key)?;
    let check = store.find(account)?.ok_or_else(blocked)?;
    if check.to_public().to_string() != key.to_public().to_string() {
        return Err(blocked());
    }
    Ok(check)
}

fn unavailable_keychain() -> crate::Error {
    crate::v2::contract::Code::Blocked
        .err("此环境无法访问登录钥匙串。首次配置请在本机执行 continuo device setup --backend file，再重试。")
        .details(serde_json::json!({"reason":"keychain_unavailable","next":"device.setup","backend":"file"}))
}

#[cfg(not(target_os = "macos"))]
fn keychain(_: &PathGuard, _account: &str, _create: bool) -> Result<Identity> {
    Err(unavailable_keychain())
}

#[cfg(any(test, target_os = "macos"))]
fn keychain_error(code: i32) -> crate::Error {
    use crate::v2::contract::Code;
    let reason = match code {
        -25308 | -25293 => Code::NeedsLocalConfirmation,
        _ => Code::Blocked,
    };
    reason.err(match code {
        -25308 => "钥匙串需要用户交互，自动化已暂停。请在本机检查解锁和访问权限。",
        -25293 => "钥匙串认证失败，请在本机核对访问权限。",
        -25307 | -25294 => "未找到可用的默认钥匙串。",
        _ => "无法访问设备钥匙串。",
    })
}

#[cfg(target_os = "macos")]
impl Store for security_framework::os::macos::keychain::SecKeychain {
    fn find(&self, account: &str) -> Result<Option<Identity>> {
        match self.find_generic_password("continuo-device", account) {
            Ok((password, _)) => identity(&password).map(Some),
            Err(e) if e.code() == -25300 => Ok(None), // errSecItemNotFound
            Err(e) => Err(keychain_error(e.code())),
        }
    }
    fn insert(&self, account: &str, key: &Identity) -> Result<()> {
        self.add_generic_password(
            "continuo-device",
            account,
            key.to_string().expose_secret().as_bytes(),
        )
        .map_err(|e| keychain_error(e.code()))
    }
}

#[cfg(target_os = "macos")]
fn keychain(guard: &PathGuard, account: &str, create: bool) -> Result<Identity> {
    quiet_keychain(guard, |kc| access(kc, account, create))
}

#[cfg(not(target_os = "macos"))]
pub(super) fn store_local(_: &TxLock, _: &str, _: &[u8]) -> Result<()> {
    Err(blocked())
}

#[cfg(target_os = "macos")]
pub(super) fn store_local(lock: &TxLock, account: &str, value: &[u8]) -> Result<()> {
    quiet_keychain(lock.guard(), |kc| {
        const SERVICE: &str = "continuo-local-secret";
        match kc.find_generic_password(SERVICE, account) {
            Ok((prior, _)) => {
                return if &*prior == value {
                    Ok(())
                } else {
                    Err(blocked())
                }
            }
            Err(e) if e.code() == -25300 => {}
            Err(e) => return Err(keychain_error(e.code())),
        }
        kc.add_generic_password(SERVICE, account, value)
            .map_err(|e| keychain_error(e.code()))?;
        let (check, _) = kc
            .find_generic_password(SERVICE, account)
            .map_err(|e| keychain_error(e.code()))?;
        if &*check != value {
            return Err(blocked());
        }
        Ok(())
    })
}

#[cfg(target_os = "macos")]
fn login_home(home: &Path) -> bool {
    use std::{
        ffi::{CStr, OsStr},
        os::unix::ffi::OsStrExt,
    };
    if cfg!(test)
        || std::env::var_os("CONTINUO_TEST").is_some()
        || std::env::var_os("HOME").as_deref() != Some(home.as_os_str())
    {
        return false;
    }
    let mut buffer = vec![0; 16384];
    let mut pwd = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut found = std::ptr::null_mut();
    // SAFETY: getpwuid_r stores the returned strings in our live buffer.
    unsafe {
        if libc::getpwuid_r(
            libc::geteuid(),
            pwd.as_mut_ptr(),
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut found,
        ) != 0
            || found.is_null()
            || (*found).pw_dir.is_null()
        {
            return false;
        }
        home.as_os_str() == OsStr::from_bytes(CStr::from_ptr((*found).pw_dir).to_bytes())
    }
}

#[cfg(target_os = "macos")]
fn quiet_keychain<T>(
    guard: &PathGuard,
    action: impl FnOnce(&security_framework::os::macos::keychain::SecKeychain) -> Result<T>,
) -> Result<T> {
    use security_framework::os::macos::keychain::SecKeychain;
    use std::sync::Mutex;
    // The login keychain is process-global, independent of HOME. Never open
    // it for a test, a redirected HOME or a service scoped to another user.
    if !login_home(guard.home()) {
        return Err(unavailable_keychain());
    }
    static SERIAL: Mutex<()> = Mutex::new(());
    let _held = SERIAL.lock().map_err(|_| blocked())?;
    let _quiet = if SecKeychain::user_interaction_allowed().map_err(|e| keychain_error(e.code()))? {
        Some(SecKeychain::disable_user_interaction().map_err(|e| keychain_error(e.code()))?)
    } else {
        None
    };
    let kc = SecKeychain::default().map_err(|e| keychain_error(e.code()))?;
    action(&kc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        collections::BTreeMap,
    };
    #[derive(Default)]
    struct MemoryKeychain {
        data: RefCell<BTreeMap<String, Zeroizing<Vec<u8>>>>,
        locked: Cell<bool>,
    }
    impl Store for MemoryKeychain {
        fn find(&self, account: &str) -> Result<Option<Identity>> {
            if self.locked.get() {
                return Err(blocked());
            }
            self.data
                .borrow()
                .get(account)
                .map(|b| identity(b))
                .transpose()
        }
        fn insert(&self, account: &str, key: &Identity) -> Result<()> {
            assert!(self
                .data
                .borrow_mut()
                .insert(
                    account.into(),
                    Zeroizing::new(key.to_string().expose_secret().as_bytes().to_vec())
                )
                .is_none());
            Ok(())
        }
    }
    #[test]
    fn independent_keychains_and_locked_or_missing_items_do_not_regenerate() {
        let a = MemoryKeychain::default();
        let b = MemoryKeychain::default();
        let public = access(&a, "one", true).unwrap().to_public().to_string();
        assert!(access(&b, "one", false).is_err());
        assert_ne!(
            access(&b, "one", true).unwrap().to_public().to_string(),
            public
        );
        assert_ne!(
            access(&a, "two", true).unwrap().to_public().to_string(),
            public
        );
        a.locked.set(true);
        assert!(access(&a, "one", true).is_err());
        a.locked.set(false);
        assert_eq!(
            access(&a, "one", false).unwrap().to_public().to_string(),
            public
        );
    }
}

#[cfg(test)]
#[test]
fn keychain_failures_are_distinct_and_never_include_raw_diagnostics() {
    assert!(crate::v2::contract::Code::NeedsLocalConfirmation.is(&keychain_error(-25308)));
    assert!(crate::v2::contract::Code::NeedsLocalConfirmation.is(&keychain_error(-25293)));
    assert!(keychain_error(-25308).message.contains("交互"));
    assert!(keychain_error(-25293).message.contains("认证失败"));
    assert!(keychain_error(-25307).message.contains("默认钥匙串"));
    assert_eq!(keychain_error(-42).message, "无法访问设备钥匙串。");
}
