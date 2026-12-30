//! One file of a skill package the person keeps: adding, replacing, renaming and removing it
//! (`docs/m1-interfaces.md` § 12.14). `SKILL.md` is only ever replaced. What is refused says
//! why in words a page shows as they are.
use super::{change, checked_file, Edit, Reviewed};
use crate::{
    format_v1::{self, SkillMetadata},
    v2::contract::{display::bounded, Code, EntryKind, RepoBlob, RepoChangeset, RepoFileChange},
    Error, Result,
};
use serde_json::json;

/// Largest text a page shows, and the largest it may write.
pub(crate) const TEXT_LIMIT: usize = 512 * 1024;

const HEAD: &str = "SKILL.md";

/// `details.reason` of everything refused here: `message` and `details.next` are for people.
fn refused(code: Code, message: String, next: &str) -> Error {
    code.err(message)
        .details(json!({"reason": "skill_file", "next": next}))
}

/// A name no file of a package may get, in any of its folders.
fn check_name(path: &str) -> Result<()> {
    let (why, next) = if bounded(path, path.len()) != path {
        ("文件名里有看不见的字符", "把名字重新打一遍，不要从别处粘贴")
    } else if path.contains(['\\', ':']) {
        (
            "文件名里不能有反斜杠和冒号",
            "换个名字。放进子目录用斜杠，例如 scripts/run.sh",
        )
    } else if path.split('/').any(|part| matches!(part, "" | "." | "..")) {
        (
            "这个位置不在技能自己的目录里，或者没有写完整",
            "从技能目录开始写，例如 scripts/run.sh，前后都不要多写斜杠",
        )
    } else if path.split('/').any(format_v1::unlisted) {
        ("这个名字是 Git 或者系统自己用的，不能放进技能", "换个名字")
    } else if format_v1::nfc(path) != path {
        (
            "文件名里有字符用了少见的写法，换台电脑会认不出是同一个文件",
            "把名字重新打一遍，不要从别处粘贴",
        )
    } else {
        return Ok(());
    };
    Err(refused(Code::OutOfScope, why.into(), next))
}

/// Text the page can show again after it was written.
fn is_text(bytes: &[u8]) -> bool {
    bytes.len() <= TEXT_LIMIT && std::str::from_utf8(bytes).is_ok_and(|t| !t.contains('\0'))
}

impl Reviewed<'_> {
    /// Why `path` cannot be a new file of the package: a file is there, one is there whose name
    /// differs only in case, or one of the two would have to be a folder.
    fn check_free(&self, id: &str, path: &str) -> Result<()> {
        let root = format!("skills/{id}/");
        for there in self.entries.keys().filter_map(|p| p.strip_prefix(&root)) {
            let (mut new, mut old) = (path.split('/'), there.split('/'));
            let why = loop {
                match (new.next(), old.next()) {
                    (Some(a), Some(b)) if a == b => {}
                    (Some(a), Some(b)) if a.to_lowercase() == b.to_lowercase() => {
                        break format!("技能里已经有「{there}」，只差大小写，在 Mac 上分不开")
                    }
                    (Some(_), Some(_)) => break String::new(),
                    (None, None) => break format!("技能里已经有「{there}」"),
                    (None, Some(_)) => break format!("「{path}」已经是一个文件夹"),
                    (Some(_), None) => break format!("「{there}」是一个文件，不能当文件夹用"),
                }
            };
            if !why.is_empty() {
                return Err(refused(Code::AlreadyExists, why, "换一个名字"));
            }
        }
        Ok(())
    }

    /// The text file `path` of the package, as the page may change it.
    fn check_text(&self, id: &str, path: &str) -> Result<RepoBlob> {
        let blob = self.package_file(id, path)?;
        if !is_text(&blob.content) {
            return Err(refused(
                Code::Blocked,
                format!("「{path}」不是文字，或者太大，这里只能看有它、能删掉它"),
                "要换内容，请直接改知识库文件夹里的这个文件",
            ));
        }
        Ok(blob)
    }

    fn package_file(&self, id: &str, path: &str) -> Result<RepoBlob> {
        let file = format!("skills/{id}/{path}");
        if !self.contains(&file) {
            return Err(refused(
                Code::NotFound,
                format!("技能里没有「{}」", bounded(path, 200)),
                "它可能已经被删掉或改名，刷新后再看",
            ));
        }
        self.read(&file)
    }

    /// `skills.d/<id>.toml` without the recorded review of `gone`, when it has one. The record
    /// is of the exact bytes, so it goes with them.
    fn unreviewed(&self, id: &str, gone: &str) -> Result<Option<RepoFileChange>> {
        let path = format!("skills.d/{id}.toml");
        if !self.contains(&path) {
            return Ok(None);
        }
        let mut meta: SkillMetadata = self.parse(&path)?;
        if meta.binary_sha256.remove(gone).is_none() {
            return Ok(None);
        }
        let before = self.entries.get(&path).cloned();
        Ok(Some(change(path, before, meta.canonical_toml()?)))
    }

    fn removed(&self, id: &str, path: &str) -> RepoFileChange {
        let path = format!("skills/{id}/{path}");
        RepoFileChange {
            before: self.entries.get(&path).cloned(),
            path,
            after: None,
        }
    }

    /// What writing `edit` into the package changes. With `from` that file is renamed in the
    /// same commit, and keeps its execute bit unless `edit` says otherwise.
    pub(super) fn write_file(&self, id: &str, edit: Edit<'_>) -> Result<Vec<RepoFileChange>> {
        let path = edit.path.unwrap_or(HEAD);
        if edit.content.len() > TEXT_LIMIT {
            return Err(refused(
                Code::TooLarge,
                "内容超过 512 KB，存进去以后这里就打不开了".into(),
                "拆成几个小一点的文件",
            ));
        }
        let mut changes = Vec::new();
        let mut executable = false;
        if let Some(from) = edit.from {
            check_head(from)?;
            executable = self.check_text(id, from)?.executable;
            changes.push(self.removed(id, from));
        }
        let file = format!("skills/{id}/{path}");
        if edit.from.is_none() && self.contains(&file) {
            executable = self.check_text(id, path)?.executable;
        } else {
            check_name(path)?;
            self.check_free(id, path)?;
            // No link on the way either.
            checked_file(&self.library.root, &file)?;
        }
        changes.push(RepoFileChange {
            before: self.entries.get(&file).cloned(),
            path: file,
            after: Some(RepoBlob {
                content: edit.content.into(),
                executable: edit.executable.unwrap_or(executable),
            }),
        });
        changes.extend(self.unreviewed(id, edit.from.unwrap_or(path))?);
        Ok(changes)
    }

    /// Take one file out of a package; the rest of the skill stays. `expected` as in `write`.
    pub fn delete_file(
        &self,
        parent: &str,
        id: &str,
        path: &str,
        expected: &str,
    ) -> Result<RepoChangeset> {
        self.check_editable(EntryKind::Skill, id, Some(expected))?;
        check_head(path)?;
        self.package_file(id, path)?;
        let mut changes = vec![self.removed(id, path)];
        changes.extend(self.unreviewed(id, path)?);
        Ok(RepoChangeset {
            message: format!("library: delete a file of skills/{id}"),
            parent: Some(parent.to_owned()),
            changes,
        })
    }
}

fn check_head(path: &str) -> Result<()> {
    if path != HEAD {
        return Ok(());
    }
    Err(refused(
        Code::Blocked,
        "SKILL.md 是这个技能的说明，没有它就不是技能，不能删，也不能改名".into(),
        "整个技能都不要了，就在下面的「管理」里删除它",
    ))
}
