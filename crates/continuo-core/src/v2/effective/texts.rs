//! Texts of this machine's own records, each kept once under `state/texts/` and named by its
//! digest. What refers to one holds a [`TextId`] and has it checked every time it is read, so a
//! damaged file is no more than a missing one, and only for whoever needs that text.
//!
//! A text is complete on the disk before anything may refer to it, and goes only once nothing
//! does ([`sweep`]). Stopped in between, there are files too many, never too few.
//!
//! Plaintext of an encrypted entry, or with a released secret in it, is never shared
//! ([`Kept::Apart`]): it has a file of its own for everyone who refers to it, which goes with
//! that one.
use crate::{
    v2::{
        contract::{
            limits::TEXT,
            paths::{self, LocalPaths, PathGuard},
            Code, TxLock,
        },
        writer::Writer,
    },
    Result,
};
use rand::{distributions::Alphanumeric, Rng};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

const UNFINISHED: &str = ".text-";
const DAMAGED: &str = ".damaged-";
/// Letters or digits after the digest of a text that is kept apart.
const APART: usize = 12;

/// The name of one text: its SHA-256, and for one kept apart a random end.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TextId(String);

impl TextId {
    pub(crate) fn of(text: &[u8], kept: Kept) -> Self {
        let digest = format!("{:x}", Sha256::digest(text));
        Self(match kept {
            Kept::Shared => digest,
            Kept::Apart => {
                let end = rand::thread_rng().sample_iter(Alphanumeric).take(APART);
                // Names that differ in case only are one file on most Macs.
                let end: String = end.map(|b| char::from(b).to_ascii_lowercase()).collect();
                format!("{digest}.{end}")
            }
        })
    }

    pub fn sha256(&self) -> &str {
        &self.0[..64]
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_apart(&self) -> bool {
        self.0.len() > 64
    }

    pub fn path(&self, paths: &LocalPaths) -> PathBuf {
        self.file(paths)
    }

    fn file(&self, paths: &LocalPaths) -> PathBuf {
        dir(paths).join(&self.0)
    }
}

impl TryFrom<String> for TextId {
    type Error = crate::Error;

    /// Only a name [`put`] gives, so what a record says never leads out of the directory.
    fn try_from(name: String) -> Result<Self> {
        let of = |part: &str, len: usize, more: fn(&u8) -> bool| {
            part.len() == len && part.bytes().all(|b| b.is_ascii_digit() || more(&b))
        };
        let digest = |part: &str| of(part, 64, |b| (b'a'..=b'f').contains(b));
        let known = match name.split_once('.') {
            None => digest(&name),
            Some((first, end)) => digest(first) && of(end, APART, u8::is_ascii_lowercase),
        };
        match known {
            true => Ok(Self(name)),
            false => Err(Code::InvalidFormat.err("not the name of a kept text")),
        }
    }
}

impl From<TextId> for String {
    fn from(id: TextId) -> Self {
        id.0
    }
}

/// Whether others with the same text may refer to the same file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    Shared,
    Apart,
}

/// Why a text cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lost {
    Gone,
    /// The file is something else than what was written.
    Changed,
    /// It may be right, but it cannot be read now.
    Unread(ErrorKind),
}

pub fn dir(paths: &LocalPaths) -> PathBuf {
    paths.state().join("texts")
}

/// Texts whose names were chosen while planning, to be written under the lock before anything
/// refers to them. Planning never touches the disk.
#[derive(Debug, Clone, Default)]
pub struct Pending {
    entries: BTreeMap<TextId, Vec<u8>>,
    applies: BTreeMap<PathBuf, Vec<u8>>,
}

impl Pending {
    /// Choose a name for `bytes` and remember to write it when [`Self::write`] runs.
    /// `Kept::Apart` picks its random end once per call; `Kept::Shared` is stored once.
    pub fn add(&mut self, bytes: Vec<u8>, kept: Kept) -> TextId {
        let id = TextId::of(&bytes, kept);
        self.entries.entry(id.clone()).or_insert(bytes);
        id
    }

    /// The owner was shown this exact name before the write.
    pub(crate) fn reviewed(&mut self, id: &TextId, bytes: &[u8], apart: bool) -> Result<()> {
        if id.is_apart() != apart || crate::v2::contract::sha256_hex(bytes) != id.sha256() {
            return Err(Code::PlanChanged.err("备份内容或保留方式已改变，请重新预览"));
        }
        self.entries
            .entry(id.clone())
            .or_insert_with(|| bytes.to_vec());
        Ok(())
    }

    pub fn extend(&mut self, other: Pending) {
        self.entries.extend(other.entries);
        self.applies.extend(other.applies);
    }

    pub(super) fn apply(&mut self, path: PathBuf, bytes: Vec<u8>) -> Result<()> {
        TEXT.room(&path, bytes.len())?;
        self.applies.insert(path, bytes);
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.applies.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len() + self.applies.len()
    }

    /// Check that every planned text fits within [`TEXT`], without touching the disk.
    pub fn check(&self, paths: &LocalPaths) -> Result<()> {
        for (id, bytes) in &self.entries {
            TEXT.room(&id.file(paths), bytes.len())?;
        }
        Ok(())
    }

    /// Write every planned text to `state/texts/` and sync the directory. Already-valid private
    /// copies stay as they are. Preserve a damaged copy beside the repaired one.
    pub fn write(&self, lock: &TxLock) -> Result<()> {
        self.write_with_fault(lock, &mut |_| false)
    }

    #[doc(hidden)]
    pub fn write_with_fault(
        &self,
        lock: &TxLock,
        fault: &mut dyn FnMut(&str) -> bool,
    ) -> Result<()> {
        let (guard, paths) = (lock.guard(), lock.paths());
        self.check(paths)?;
        if self.entries.is_empty() {
            return super::records::persist(lock, &self.applies, fault);
        }
        let dir = dir(paths);
        guard.create_dir_all(&dir)?;
        for (id, text) in &self.entries {
            if ensure(lock, id, text)? && fault("text") {
                return Err(Code::Io.err("injected text store interruption"));
            }
        }
        if fault("sync") {
            return Err(Code::Io.err("injected text store interruption"));
        }
        fs::File::open(dir)?.sync_all()?;
        super::records::persist(lock, &self.applies, fault)
    }
}

/// Keep every one of `texts`, and return their names in the same order. Once it returns they
/// outlast a power cut, also those that were there already. When
/// one is too large nothing is written at all.
pub fn put(lock: &TxLock, texts: &[(&[u8], Kept)]) -> Result<Vec<TextId>> {
    let mut pending = Pending::default();
    let ids: Vec<TextId> = texts
        .iter()
        .map(|(t, kept)| pending.add(t.to_vec(), *kept))
        .collect();
    pending.write(lock)?;
    Ok(ids)
}

/// Every directory along `config/state/texts` must be a real directory, never a link.
fn verify_dirs(paths: &LocalPaths, dir: &Path) -> std::result::Result<(), Lost> {
    let lost = |e: std::io::Error| match e.kind() {
        ErrorKind::NotFound => Lost::Gone,
        other => Lost::Unread(other),
    };
    for p in [paths.config_dir(), &paths.state(), dir] {
        let meta = fs::symlink_metadata(p).map_err(lost)?;
        if !meta.is_dir() {
            return Err(Lost::Changed);
        }
    }
    Ok(())
}

fn read_checked(file: &Path, digest: &str) -> std::result::Result<Vec<u8>, Lost> {
    let lost = |e: std::io::Error| match e.kind() {
        ErrorKind::NotFound => Lost::Gone,
        other => Lost::Unread(other),
    };
    let meta = fs::symlink_metadata(file).map_err(lost)?;
    if !meta.is_file() || meta.len() > TEXT.most {
        return Err(Lost::Changed);
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut text = Vec::new();
    let open = options.open(file).map_err(lost)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = open.metadata().map_err(lost)?;
        if m.mode() & 0o077 != 0 || m.nlink() != 1 {
            return Err(Lost::Changed);
        }
    }
    open.take(TEXT.most + 1)
        .read_to_end(&mut text)
        .map_err(lost)?;
    match format!("{:x}", Sha256::digest(&text)) == digest {
        true => Ok(text),
        false => Err(Lost::Changed),
    }
}

/// The text of `id`, verified by digest and never through a link below `config_dir`.
pub(crate) fn read(paths: &LocalPaths, id: &TextId) -> std::result::Result<Vec<u8>, Lost> {
    read_private(paths, &id.file(paths), id.sha256())
}

pub(super) fn read_private(
    paths: &LocalPaths,
    file: &Path,
    digest: &str,
) -> std::result::Result<Vec<u8>, Lost> {
    verify_dirs(paths, file.parent().ok_or(Lost::Changed)?)?;
    read_checked(file, digest)
}

/// The text of `id`, just as it was put. Never through a link.
pub fn get(
    guard: &PathGuard,
    paths: &LocalPaths,
    id: &TextId,
) -> std::result::Result<Vec<u8>, Lost> {
    let file = id.file(paths);
    let lost = |e: std::io::Error| match e.kind() {
        ErrorKind::NotFound => Lost::Gone,
        other => Lost::Unread(other),
    };
    let meta = fs::symlink_metadata(&file).map_err(lost)?;
    if !meta.is_file() || meta.len() > TEXT.most {
        return Err(Lost::Changed);
    }
    guard.verify_node(&file).map_err(|_| Lost::Changed)?;
    read_checked(&file, id.sha256())
}

/// Only the exact bytes named by this reference may fill its place. Keep a damaged
/// file under a fresh private directory that neither sweep nor a later repair reuses.
fn ensure(lock: &TxLock, id: &TextId, content: &[u8]) -> Result<bool> {
    let paths = lock.paths();
    let path = id.file(paths);
    lock.guard().verify_node(&path)?;
    let lost = match read(paths, id) {
        Ok(_) => return Ok(false),
        Err(lost) => lost,
    };
    if crate::v2::contract::sha256_hex(content) != id.sha256() {
        return Err(Code::Io.err("补回的正文和记录的摘要不同"));
    }
    if lost != Lost::Gone {
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_file() && !meta.is_symlink() {
            return Err(Code::Io.err("本机保存的正文位置不是文件"));
        }
        let dir = dir(paths);
        let mut saved = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            saved.permissions(fs::Permissions::from_mode(0o700));
        }
        let saved = saved.prefix(DAMAGED).rand_bytes(6).tempdir_in(&dir)?.keep();
        fs::rename(&path, saved.join(id.as_str()))?;
        fs::File::open(saved)?.sync_all()?;
        fs::File::open(dir)?.sync_all()?;
    }
    paths::write_file(&path, content, UNFINISHED)?;
    Ok(true)
}

pub(crate) fn restore(lock: &TxLock, id: &TextId, content: &[u8]) -> Result<()> {
    TEXT.room(&id.file(lock.paths()), content.len())?;
    let dir = dir(lock.paths());
    lock.guard().create_dir_all(&dir)?;
    if ensure(lock, id, content)? {
        fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

/// Take away every text that is not one of `referred`, and what a killed [`put`] left. Refused
/// while a write is unfinished, which may still go back to what refers to them. `referred` has to
/// name everything there is a reference to: when one of the records cannot be read, do not call
/// this. Returns how many went; one that does not go stays for the next time. What has no name of
/// ours is not touched.
pub fn sweep(lock: &TxLock, referred: &BTreeSet<TextId>) -> Result<usize> {
    sweep_unused(lock, referred, |_| true)
}

/// Incomplete references keep shared texts. Private copies have independent
/// lifetimes, so one unreadable record need not protect unrelated credentials.
pub(super) fn sweep_unused(
    lock: &TxLock,
    referred: &BTreeSet<TextId>,
    eligible: impl Fn(&TextId) -> bool,
) -> Result<usize> {
    let paths = lock.paths();
    Writer::new(paths).settled()?;
    let dir = dir(paths);
    lock.guard().verify(&dir)?;
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e.into()),
    };
    paths::sweep(&dir, UNFINISHED);
    let mut gone = 0;
    let mut problem = None;
    for entry in entries {
        let entry = entry?;
        let id = entry.file_name().into_string().ok();
        let id = id.and_then(|name| TextId::try_from(name).ok());
        let unused = id.is_some_and(|id| !referred.contains(&id) && eligible(&id));
        if unused && entry.file_type()?.is_file() {
            match fs::remove_file(entry.path()) {
                Ok(()) => gone += 1,
                Err(e) => problem = Some(e),
            }
        }
    }
    if gone > 0 {
        fs::File::open(dir)?.sync_all()?;
    }
    if let Some(e) = problem {
        return Err(e.into());
    }
    Ok(gone)
}

/// A damaged copy set aside for inspection may itself contain an old
/// credential. Keep ordinary evidence. Private evidence follows the same
/// deadline as its original, or thirty days from damage if now orphaned.
pub(super) fn expire_saved(lock: &TxLock, now: u64, retiring: &BTreeSet<TextId>) -> Result<()> {
    let parent = dir(lock.paths());
    lock.guard().verify(&parent)?;
    let dirs = match fs::read_dir(&parent) {
        Ok(dirs) => dirs,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    for entry in dirs {
        let entry = entry?;
        let ours = entry
            .file_name()
            .to_str()
            .and_then(|n| n.strip_prefix(DAMAGED))
            .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_alphanumeric()));
        if !ours || !entry.file_type()?.is_dir() {
            continue;
        }
        let saved = entry.path();
        lock.guard().verify(&saved)?;
        for file in fs::read_dir(&saved)? {
            let file = file?;
            let Some(id) = file
                .file_name()
                .into_string()
                .ok()
                .and_then(|n| TextId::try_from(n).ok())
            else {
                continue;
            };
            if !file.file_type()?.is_file() {
                continue;
            }
            let at = file
                .metadata()?
                .modified()?
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            if retiring.contains(&id)
                || (id.is_apart() && now.saturating_sub(at.as_secs()) >= super::KEEP_SECS)
            {
                fs::remove_file(file.path())?;
                fs::File::open(&saved)?.sync_all()?;
            }
        }
        if fs::remove_dir(&saved).is_ok() {
            fs::File::open(&parent)?.sync_all()?;
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::v2::contract::LegacyDirs;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use Kept::{Apart, Shared};

    struct Desk {
        _tmp: tempfile::TempDir,
        paths: LocalPaths,
        lock: TxLock,
    }

    impl Desk {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let home = tmp.path().canonicalize().unwrap();
            let paths = LocalPaths::for_home(&home);
            let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
            let lock = TxLock::acquire(&guard, &paths).unwrap();
            Self {
                _tmp: tmp,
                paths,
                lock,
            }
        }

        fn put(&self, text: &str, kept: Kept) -> TextId {
            put(&self.lock, &[(text.as_bytes(), kept)])
                .unwrap()
                .remove(0)
        }

        fn get(&self, id: &TextId) -> std::result::Result<String, Lost> {
            let text = get(self.lock.guard(), &self.paths, id)?;
            Ok(String::from_utf8(text).unwrap())
        }

        fn mode(&self, id: &TextId) -> u32 {
            let meta = fs::metadata(id.file(&self.paths)).unwrap();
            meta.permissions().mode() & 0o777
        }

        fn names(&self) -> Vec<String> {
            let all = fs::read_dir(dir(&self.paths)).into_iter().flatten();
            let mut all: Vec<_> = all
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            all.sort();
            all
        }
    }

    #[test]
    fn one_text_is_one_file_unless_it_is_kept_apart() {
        let desk = Desk::new();
        assert_eq!(put(&desk.lock, &[]).unwrap(), vec![]);
        assert!(!dir(&desk.paths).exists());
        let texts: [(&[u8], Kept); 5] = [
            (b"fold", Shared),
            (b"", Shared),
            (b"fold", Apart),
            (b"fold", Shared),
            (b"fold", Apart),
        ];
        let ids = put(&desk.lock, &texts).unwrap();
        assert_eq!(ids[0], ids[3]);
        assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), 4);
        assert_eq!(desk.names().len(), 4);
        for ((text, _), id) in texts.iter().zip(&ids) {
            assert_eq!(desk.get(id).unwrap().as_bytes(), *text);
            assert_eq!(desk.mode(id), 0o600);
        }
        let mode = fs::metadata(dir(&desk.paths)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        // It is there already: the same file stays.
        let file = ids[0].file(&desk.paths);
        let before = fs::metadata(&file).unwrap().modified().unwrap();
        assert_eq!(desk.put("fold", Shared), ids[0]);
        assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), before);
    }

    /// Preserve evidence of damage without ever writing through a link.
    #[test]
    fn a_damaged_text_is_preserved_and_repaired_only_from_matching_bytes() {
        let desk = Desk::new();
        let (id, other) = (desk.put("fold", Shared), desk.put("crane", Shared));
        let file = id.file(&desk.paths);
        let elsewhere = desk.paths.config_dir().join("elsewhere");
        fs::write(&elsewhere, "fold").unwrap();
        let damages: [(&dyn Fn(), Option<Lost>); 5] = [
            (&|| fs::remove_file(&file).unwrap(), Some(Lost::Gone)),
            (&|| fs::write(&file, "fo").unwrap(), Some(Lost::Changed)),
            (
                &|| fs::write(&file, "\0\0\0\0").unwrap(),
                Some(Lost::Changed),
            ),
            (
                &|| {
                    fs::remove_file(&file).unwrap();
                    symlink(&elsewhere, &file).unwrap();
                },
                Some(Lost::Changed),
            ),
            (
                &|| fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap(),
                Some(Lost::Changed),
            ),
        ];
        for (damage, lost) in damages {
            damage();
            assert_eq!(desk.get(&id).err(), lost);
            assert_eq!(desk.get(&other).unwrap(), "crane");
            assert!(restore(&desk.lock, &id, b"different").is_err());
            assert_eq!(desk.get(&id).err(), lost);
            let before = desk.names();
            assert_eq!(desk.put("fold", Shared), id);
            if lost != Some(Lost::Gone) {
                let saved = desk
                    .names()
                    .into_iter()
                    .find(|n| !before.contains(n))
                    .unwrap();
                assert!(saved.starts_with(".damaged-"));
                assert!(
                    fs::symlink_metadata(dir(&desk.paths).join(saved).join(id.as_str())).is_ok()
                );
            }
            assert_eq!(desk.get(&id).unwrap(), "fold");
            assert_eq!(desk.mode(&id), 0o600);
        }
        assert_eq!(fs::read_to_string(elsewhere).unwrap(), "fold");
        fs::set_permissions(&file, fs::Permissions::from_mode(0)).unwrap();
        assert_eq!(
            desk.get(&id),
            Err(Lost::Unread(ErrorKind::PermissionDenied))
        );
    }

    #[test]
    fn damaged_private_evidence_expires_without_touching_ordinary_evidence() {
        let desk = Desk::new();
        let private = desk.put("private", Apart);
        let shared = desk.put("ordinary", Shared);
        for (id, text) in [(&private, "private"), (&shared, "ordinary")] {
            fs::write(id.file(&desk.paths), "damaged").unwrap();
            restore(&desk.lock, id, text.as_bytes()).unwrap();
        }
        let saved = |id: &TextId| {
            desk.names()
                .iter()
                .any(|name| dir(&desk.paths).join(name).join(id.as_str()).is_file())
        };
        expire_saved(&desk.lock, 1, &BTreeSet::new()).unwrap();
        assert!(saved(&private) && saved(&shared));
        expire_saved(&desk.lock, u64::MAX, &BTreeSet::new()).unwrap();
        assert!(!saved(&private) && saved(&shared));
        assert_eq!(desk.get(&private).unwrap(), "private");
    }

    #[test]
    fn only_what_nobody_refers_to_goes() {
        let desk = Desk::new();
        assert_eq!(sweep(&desk.lock, &BTreeSet::new()).unwrap(), 0);
        let used = [desk.put("fold", Shared), desk.put("fold", Apart)];
        let unused = [desk.put("crane", Shared), desk.put("fold", Apart)];
        // Stopped while it wrote, somebody's own file, and a link where a text would be.
        let texts = dir(&desk.paths);
        fs::write(texts.join(".text-aB3dE9"), "cra").unwrap();
        fs::write(texts.join("notes.txt"), "mine").unwrap();
        let link = TextId::of(b"link", Shared).0;
        symlink(used[0].file(&desk.paths), texts.join(&link)).unwrap();

        let referred = BTreeSet::from(used.clone());
        assert_eq!(sweep(&desk.lock, &referred).unwrap(), 2);
        assert!(used.iter().all(|id| desk.get(id).unwrap() == "fold"));
        assert!(unused.iter().all(|id| desk.get(id) == Err(Lost::Gone)));
        let mut left = vec![
            used[0].0.clone(),
            used[1].0.clone(),
            link,
            "notes.txt".into(),
        ];
        left.sort();
        assert_eq!(desk.names(), left);
        assert_eq!(sweep(&desk.lock, &referred).unwrap(), 0);
    }

    /// What is unfinished may go back to a record that refers to them.
    #[test]
    fn nothing_goes_while_a_write_is_unfinished() {
        let desk = Desk::new();
        let id = desk.put("fold", Shared);
        let writer = desk.paths.writer_state();
        fs::create_dir_all(&writer).unwrap();
        let journal = writer.join("journal.json");
        fs::write(&journal, "{}").unwrap();
        let e = sweep(&desk.lock, &BTreeSet::new()).unwrap_err();
        assert!(Code::JournalPending.is(&e), "{e:?}");
        assert_eq!(desk.get(&id).unwrap(), "fold");
        fs::remove_file(journal).unwrap();
        assert_eq!(sweep(&desk.lock, &BTreeSet::new()).unwrap(), 1);
    }

    #[test]
    fn a_text_too_large_to_read_back_is_not_written() {
        let desk = Desk::new();
        let large = vec![b'x'; TEXT.most as usize + 1];
        let e = put(&desk.lock, &[(b"fold", Shared), (&large, Shared)]).unwrap_err();
        assert!(Code::TooLarge.is(&e), "{e:?}");
        assert!(!dir(&desk.paths).exists());
        let most = &large[1..];
        let id = put(&desk.lock, &[(most, Shared)]).unwrap().remove(0);
        assert_eq!(desk.get(&id).unwrap().len(), most.len());
    }

    /// A record on the disk cannot name another file.
    #[test]
    fn a_name_is_a_digest_or_nothing() {
        let digest = "0123456789abcdef".repeat(4);
        for name in [digest.clone(), format!("{digest}.abc123def456")] {
            let text = serde_json::to_string(&name).unwrap();
            let id: TextId = serde_json::from_str(&text).unwrap();
            assert_eq!(serde_json::to_string(&id).unwrap(), text);
            assert_eq!(id.sha256(), digest);
        }
        for name in [
            String::new(),
            "../effective.json".into(),
            digest.to_uppercase(),
            digest[1..].to_owned(),
            format!("{digest}."),
            format!("{digest}.abc123def45/"),
            format!("{digest}.ABC123DEF456"),
            format!("{digest}/../../x"),
        ] {
            assert!(TextId::try_from(name.clone()).is_err(), "{name}");
        }
    }
}
