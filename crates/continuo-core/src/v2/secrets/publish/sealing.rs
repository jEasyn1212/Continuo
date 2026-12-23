//! What `library.encrypt` would store, for its preview. Nothing is written or sent, and the
//! device key is not read: the ciphertext only stands for the entry in the previewed library.
use super::*;

pub(crate) struct Sealing {
    pub changes: RepoChangeset,
    /// Path and bytes of the ciphertext, and what it holds.
    pub path: String,
    pub cipher: Vec<u8>,
    pub plain: Secret,
    pub effects: Effects,
    pub notice: &'static str,
}

/// The grade of `library.encrypt` for an entry the library already has.
pub(super) const REMOVES_PLAIN: &str = "存入密文的同时移除知识库里的明文";
pub(super) const DECIDES_READERS: &str = "决定谁能解开密钥和加密内容";

impl Vault<'_> {
    /// `kind`/`id`, stored in the library as plain text, as `library.encrypt` would leave it.
    pub(crate) fn sealing(&self, kind: &str, id: &str) -> Result<Sealing> {
        self.require_member()?;
        if self.state.hold.is_some() || self.state.pending.is_some() {
            return Err(blocked());
        }
        let head = self.head()?;
        let list = self.list(&head)?;
        let own = self.state.approved.as_ref().map(|t| &t.public);
        let Some(list) = list.filter(|l| own.is_some_and(|k| l.member(&self.repo.device, k)))
        else {
            return Err(Code::Blocked
                .err("还不能加密：先给这台电脑准备钥匙，再创建恢复口令")
                .details(json!({"reason": "no_recipients", "next": "recovery.create"})));
        };
        let guard = self.env.guard();
        let src = encrypt::source(&self.s, guard, &self.repo.repo, &head, kind, id)?;
        let cipher = envelope::encrypt(&src.bytes, &list.keys()?)?;
        let mut manifest = self.manifest(&head)?;
        manifest.files.push(Item {
            path: src.path.clone(),
            generation: list.generation,
            sha256: sha256_hex(&cipher),
        });
        manifest.files.sort_by(|a, b| a.path.cmp(&b.path));

        let files = self.s.files(&head)?;
        let mut changes = Vec::new();
        let edits = src.tracked.into_iter().map(|path| (path, None)).chain([
            (src.path.clone(), Some(cipher.clone())),
            (MANIFEST.to_owned(), Some(encode(&manifest)?)),
        ]);
        for (path, after) in edits {
            let before = self.s.show(&head, &path)?;
            changes.push(RepoFileChange {
                before: before.map(|b| RepoEntry::of(&b, files.get(&path) == Some(&true))),
                after: after.map(|content| RepoBlob {
                    content,
                    executable: false,
                }),
                path,
            });
        }
        let mut effects = Effects::none();
        effects.push(EffectKind::Deletion, None, REMOVES_PLAIN);
        effects.push(EffectKind::SecretDestination, None, DECIDES_READERS);
        Ok(Sealing {
            changes: RepoChangeset {
                parent: Some(head),
                message: "secrets: library.encrypt".into(),
                changes,
            },
            path: src.path,
            cipher,
            plain: src.bytes,
            effects,
            notice: encrypt::preview(false),
        })
    }
}
