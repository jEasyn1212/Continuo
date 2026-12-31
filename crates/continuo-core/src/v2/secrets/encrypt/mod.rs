//! Strict ustar subset. Never ask a tar library to extract into a filesystem.
use super::{invalid, MAX};
use crate::{v2::contract::RepoBlob, Result};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
};
use tar::{Archive, Builder, Header};

pub type Skill = BTreeMap<String, RepoBlob>;

fn names<'a>(paths: impl Iterator<Item = &'a String>) -> Result<()> {
    let mut seen = BTreeSet::new();
    let mut dirs = BTreeSet::new();
    for path in paths {
        let mut prefix = String::new();
        for component in path.split('/') {
            if crate::format_v1::nfc(component) != component
                || component.is_empty()
                || component == "."
                || component == ".."
                || component.eq_ignore_ascii_case(".git")
                || component.contains(['\\', ':'])
                || component.chars().any(char::is_control)
                || component.ends_with(['.', ' '])
            {
                return Err(invalid());
            }
            if !prefix.is_empty() {
                if seen.contains(&prefix) {
                    return Err(invalid());
                }
                dirs.insert(prefix.clone());
                prefix.push('/');
            }
            prefix.push_str(&component.to_lowercase());
        }
        if dirs.contains(&prefix) || !seen.insert(prefix) {
            return Err(invalid());
        }
    }
    Ok(())
}

pub fn pack(files: &Skill) -> Result<Vec<u8>> {
    names(files.keys())?;
    if !files.contains_key("SKILL.md") || files.len() > 10_000 {
        return Err(invalid());
    }
    let mut builder = Builder::new(Vec::new());
    for (path, blob) in files {
        if builder.get_ref().len().saturating_add(blob.content.len()) + 1536 > MAX {
            return Err(invalid());
        }
        let mut h = Header::new_ustar();
        h.set_path(path).map_err(|_| invalid())?;
        h.set_size(blob.content.len() as u64);
        h.set_mode(if blob.executable { 0o755 } else { 0o644 });
        h.set_cksum();
        builder
            .append(&h, blob.content.as_slice())
            .map_err(|_| invalid())?;
    }
    builder.into_inner().map_err(|_| invalid())
}

pub fn unpack(data: &[u8]) -> Result<Skill> {
    if data.len() > MAX || data.len() % 512 != 0 {
        return Err(invalid());
    }
    let mut archive = Archive::new(data);
    let mut result = Skill::new();
    let mut end = 0;
    for entry in archive.entries().map_err(|_| invalid())?.raw(true) {
        let mut e = entry.map_err(|_| invalid())?;
        let h = e.header();
        let mode = h.mode().map_err(|_| invalid())?;
        if !h.entry_type().is_file()
            || h.link_name_bytes().is_some()
            || mode & !0o777 != 0
            || e.raw_header_position() != end as u64
            || e.size() > MAX as u64
            || result.len() >= 10_000
        {
            return Err(invalid());
        }
        // Reject a second name hidden behind a NUL in either ustar field.
        let raw = h.as_bytes();
        for field in [&raw[..100], &raw[345..500]] {
            if let Some(n) = field.iter().position(|&b| b == 0) {
                if field[n..].iter().any(|&b| b != 0) {
                    return Err(invalid());
                }
            }
        }
        let path = String::from_utf8(h.path_bytes().into_owned()).map_err(|_| invalid())?;
        let size = e.size() as usize;
        let stop = end + 512 + size;
        end = stop.next_multiple_of(512);
        if end > data.len() || data[stop..end].iter().any(|&b| b != 0) {
            return Err(invalid());
        }
        let mut content = Vec::with_capacity(size);
        e.read_to_end(&mut content).map_err(|_| invalid())?;
        if content.len() != size
            || result
                .insert(
                    path,
                    RepoBlob {
                        content,
                        executable: mode & 0o111 != 0,
                    },
                )
                .is_some()
        {
            return Err(invalid());
        }
    }
    if data.len() < end + 1024
        || data[end..].iter().any(|&b| b != 0)
        || !result.contains_key("SKILL.md")
    {
        return Err(invalid());
    }
    names(result.keys())?;
    Ok(result)
}

mod cleanup;
pub(super) use cleanup::Cleanup;
mod source;
mod tighten;
pub(super) use source::{source, verify};
pub(crate) use tighten::{Tighten, Tightened};
/// Where the plain text of an entry the library already had still is once it is encrypted.
macro_rules! still {
    () => {
        "历史里的明文仍然看得到，这台电脑和私有仓库的 Git 历史里都有。Continuo 的备份里也还有，满 30 天清掉，交接时留的备份不会自动删；本机清单里记着正在用的和能撤回的版本。这两处只有这个账户能读。agent 的文件里照旧是明文，它们要读。"
    };
}
pub const HISTORY_WARNING: &str = concat!(
    still!(),
    "库工作目录里的原文和等你决定的那份，加密成功后马上清掉"
);
/// The same, when the library of this machine could not move on at once: `error` is what went
/// wrong, without one something waits for a decision.
pub(crate) fn left_behind(error: Option<&str>) -> String {
    let rest = "库工作目录里的原文或者等你决定的那份，这次没清掉";
    let why = match error {
        Some(e) => {
            format!("更新这台电脑上的文件时出错，下一次同步成功后才没有。出错的原因：{e}")
        }
        None => "还有别的改动在等你决定，决定以后才没有".to_owned(),
    };
    format!("{}{rest}：{why}", still!())
}
pub fn preview(first: bool) -> &'static str {
    if first {
        "私有仓库只会收到加密后的内容。确认推送成功后，删除这台电脑上的明文；本机的备份里可能还留着一份"
    } else {
        HISTORY_WARNING
    }
}

#[test]
fn what_waits_keeps_the_plain_text_until_it_is_decided() {
    let end = "这次没清掉：还有别的改动在等你决定，决定以后才没有";
    assert!(left_behind(None).ends_with(end));
}

#[test]
fn archive_paths_have_one_canonical_spelling() {
    let canonical = "dir/café.md".to_string();
    let alias = "dir/cafe\u{301}.md".to_string();
    assert!(names([&canonical].into_iter()).is_ok());
    assert!(names([&alias].into_iter()).is_err());
    assert!(names([&canonical, &alias].into_iter()).is_err());
}
