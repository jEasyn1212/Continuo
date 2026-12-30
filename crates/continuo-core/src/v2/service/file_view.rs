//! Repository files as the pages show them: what changed, a redacted diff with a size limit,
//! and why there is none (ciphertext, binary, too large). No value is ever quoted for a file
//! that is not plain text.
use crate::v2::{contract::api::Change, diff::Differ};
use serde::Serialize;

/// Largest text one file contributes to a response, on either side.
pub(super) use crate::v2::library::TEXT_LIMIT;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Unavailable {
    Encrypted,
    Binary,
    TooLarge,
}

/// One changed repository file.
#[derive(Debug, Clone, Serialize)]
pub(super) struct FileView {
    pub path: String,
    pub change: Change,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
    /// The diff was cut; the rest is not shown.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// Why there is no diff, or not all of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<Unavailable>,
    /// Whether the file can be run afterwards, when that changes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub executable: Option<bool>,
}

impl FileView {
    /// A file whose text stays as it is.
    pub fn same(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            change: Change::Modify,
            diff: None,
            truncated: false,
            unavailable: None,
            executable: None,
        }
    }

    /// Only that the file changes: its text is about to be encrypted.
    pub fn conceal(&mut self) {
        (self.diff, self.truncated) = (None, false);
        self.unavailable = Some(Unavailable::Encrypted);
    }
}

/// Whole-file ciphertext by its repository name.
pub(super) fn encrypted(path: &str) -> bool {
    path.ends_with(".age")
}

/// `bytes` of `path` as text, or why it is not shown.
pub(super) fn readable<'a>(path: &str, bytes: &'a [u8]) -> Result<&'a str, Unavailable> {
    if encrypted(path) {
        return Err(Unavailable::Encrypted);
    }
    if bytes.len() > TEXT_LIMIT {
        return Err(Unavailable::TooLarge);
    }
    std::str::from_utf8(bytes)
        .ok()
        .filter(|t| !t.contains('\0'))
        .ok_or(Unavailable::Binary)
}

/// `before` → `after` of one repository file; `None` when nothing changed.
pub(super) fn file_view(
    path: &str,
    before: Option<&[u8]>,
    after: Option<&[u8]>,
    differ: &Differ,
) -> Option<FileView> {
    if before == after {
        return None;
    }
    let side = |bytes: Option<&[u8]>| bytes.map(|b| readable(path, b).map(str::to_owned));
    Some(compared(path, side(before), side(after), differ))
}

/// The same for sides already read: `None` when the file is not there, `Err` when its text is
/// not shown.
pub(super) fn compared(
    path: &str,
    before: Option<Result<String, Unavailable>>,
    after: Option<Result<String, Unavailable>>,
    differ: &Differ,
) -> FileView {
    let mut view = FileView {
        path: path.to_owned(),
        change: Change::between(before.is_some(), after.is_some(), false),
        diff: None,
        truncated: false,
        unavailable: None,
        executable: None,
    };
    match (
        before.unwrap_or(Ok(String::new())),
        after.unwrap_or(Ok(String::new())),
    ) {
        (Ok(a), Ok(b)) => {
            // Not a source of a native file: whoever calls this decided whether to show it.
            let shown = differ.text([], &a, &b, path);
            (view.diff, view.truncated) = (shown.diff, shown.truncated);
            view.unavailable = view.truncated.then_some(Unavailable::TooLarge);
        }
        (Err(why), _) | (_, Err(why)) => view.unavailable = Some(why),
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::{diff::FILE_LIMIT, secrets::sealed::Confidential};
    use std::path::Path;

    const HOME: &str = "/Users/fictional";

    fn view(path: &str, a: Option<&[u8]>, b: Option<&[u8]>) -> FileView {
        file_view(
            path,
            a,
            b,
            &Differ::new(Path::new(HOME), Confidential::default()),
        )
        .unwrap()
    }

    #[test]
    fn both_sides_are_redacted_before_the_diff_is_cut_into_hunks() {
        // Only the last lines of the key block change, so its header is outside the hunk.
        let body: String = (0..20)
            .map(|n| format!("QUJDREVGR0hJSktMTU5P{n}\n"))
            .collect();
        let key = |end: &str| {
            format!("intro\n-----BEGIN OPENSSH PRIVATE KEY-----\n{body}{end}\n-----END OPENSSH PRIVATE KEY-----\n")
        };
        let old = key("b2xkLXNlY3JldA");
        let new = format!("{}tail\n", key("bmV3LXNlY3JldA"));
        let diff = view("notes/a.md", Some(old.as_bytes()), Some(new.as_bytes()))
            .diff
            .unwrap();
        for leak in ["b2xkLXNlY3JldA", "bmV3LXNlY3JldA", "QUJDREVGR0hJSktMTU5P"] {
            assert!(!diff.contains(leak), "{diff}");
        }
        assert!(diff.contains("+tail"), "{diff}");
        let diff = view(
            "notes/a.md",
            Some(b"see /Users/fictional/work\n"),
            Some(b"see /Users/fictional/other\n"),
        )
        .diff
        .unwrap();
        assert!(
            !diff.contains(HOME) && diff.contains("+see ~/other"),
            "{diff}"
        );
    }

    #[test]
    fn ciphertext_binary_and_large_files_say_why_and_a_long_diff_is_marked() {
        let v = view("notes/a.md.age", Some(b"age-encryption"), Some(b"other"));
        assert_eq!(
            (v.diff, v.unavailable),
            (None, Some(Unavailable::Encrypted))
        );
        let v = view("skills/a/icon", None, Some(&[0xff, 0xfe, 0]));
        assert_eq!((v.diff, v.unavailable), (None, Some(Unavailable::Binary)));
        assert_eq!(v.change, Change::Create);
        let big = "x\n".repeat(TEXT_LIMIT);
        let v = view("notes/a.md", Some(b"x\n"), Some(big.as_bytes()));
        assert_eq!((v.diff, v.unavailable), (None, Some(Unavailable::TooLarge)));
        let long: String = (0..9000).map(|n| format!("line {n}\n")).collect();
        let v = view("notes/a.md", None, Some(long.as_bytes()));
        let diff = v.diff.unwrap();
        assert!(v.truncated && diff.len() <= FILE_LIMIT && diff.ends_with('\n'));
        assert_eq!(v.unavailable, Some(Unavailable::TooLarge));
        assert!(file_view(
            "notes/a.md",
            Some(b"x"),
            Some(b"x"),
            &Differ::new(Path::new(HOME), Confidential::default())
        )
        .is_none());
    }
}
