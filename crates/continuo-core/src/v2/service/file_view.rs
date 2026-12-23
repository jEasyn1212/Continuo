//! Repository files as the pages show them: what changed, a redacted diff with a size limit,
//! and why there is none (ciphertext, binary, too large). No value is ever quoted for a file
//! that is not plain text.
use super::native_ops::line_diff;
use crate::v2::contract::{api::Change, redact::redact};
use serde::Serialize;
use std::path::Path;

/// Largest text one file contributes to a response, on either side.
pub(super) const TEXT_LIMIT: usize = 512 * 1024;
/// Largest diff of one file; a longer one is cut at a line and marked.
pub(super) const DIFF_LIMIT: usize = 64 * 1024;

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
    /// Why there is no diff.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<Unavailable>,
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

/// Text for display: credentials removed, and this machine's home shown as `~`.
pub(super) fn shown(text: &str, home: &Path) -> String {
    let text = redact(text);
    match home.to_str().filter(|h| h.len() > 1) {
        Some(home) => text.replace(home, "~"),
        None => text,
    }
}

/// `before` → `after` of one repository file; `None` when nothing changed.
pub(super) fn file_view(
    path: &str,
    before: Option<&[u8]>,
    after: Option<&[u8]>,
    home: &Path,
) -> Option<FileView> {
    if before == after {
        return None;
    }
    let side = |bytes: Option<&[u8]>| bytes.map(|b| readable(path, b).map(str::to_owned));
    Some(compared(path, side(before), side(after), home))
}

/// The same for sides already read: `None` when the file is not there, `Err` when its text is
/// not shown.
pub(super) fn compared(
    path: &str,
    before: Option<Result<String, Unavailable>>,
    after: Option<Result<String, Unavailable>>,
    home: &Path,
) -> FileView {
    let change = match (&before, &after) {
        (None, _) => Change::Create,
        (_, None) => Change::Remove,
        _ => Change::Modify,
    };
    let mut view = FileView {
        path: path.to_owned(),
        change,
        diff: None,
        truncated: false,
        unavailable: None,
    };
    let side = |text: Option<Result<String, Unavailable>>| match text {
        None => Ok(String::new()),
        Some(text) => text.map(|t| shown(&t, home)),
    };
    match (side(before), side(after)) {
        (Ok(a), Ok(b)) => match line_diff(&a, &b, &format!("/{path}")) {
            Some(diff) => (view.diff, view.truncated) = cut(diff),
            None => view.unavailable = Some(Unavailable::TooLarge),
        },
        (Err(why), _) | (_, Err(why)) => view.unavailable = Some(why),
    }
    view
}

/// At most `DIFF_LIMIT` bytes, whole lines only.
fn cut(mut diff: String) -> (Option<String>, bool) {
    if diff.len() <= DIFF_LIMIT {
        return (Some(diff), false);
    }
    let mut end = DIFF_LIMIT;
    while !diff.is_char_boundary(end) {
        end -= 1;
    }
    let end = diff[..end].rfind('\n').map_or(end, |at| at + 1);
    diff.truncate(end);
    (Some(diff), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/Users/fictional";

    fn view(path: &str, a: Option<&[u8]>, b: Option<&[u8]>) -> FileView {
        file_view(path, a, b, Path::new(HOME)).unwrap()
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
        assert!(v.truncated && diff.len() <= DIFF_LIMIT && diff.ends_with('\n'));
        assert!(file_view("notes/a.md", Some(b"x"), Some(b"x"), Path::new(HOME)).is_none());
    }
}
