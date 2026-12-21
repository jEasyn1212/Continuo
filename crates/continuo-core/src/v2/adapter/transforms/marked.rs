//! A2 · marked block transform (`docs/m1-interfaces.md` § A2).
//!
//! Pure text functions over the managed block between `START` and `END` marker lines. Bytes
//! outside the block are never changed. Duplicate, nested or unbalanced markers are errors
//! (`blocked`), never repaired. Recognizing legacy my-hub / my-skills blocks is C5's.
//!
//! Rules:
//!
//! - A **marker line** is a line whose content, after trimming surrounding whitespace (including
//!   a trailing `\r`), equals the marker exactly. A marker inside other text on the same line
//!   is ordinary text.
//! - A file has **no block** when it has no marker line at all, and **one block** when it has
//!   exactly one start line followed later by exactly one end line. Anything else (a second
//!   start or end, an end before the start, a lone marker) is `blocked`.
//! - The **body** is the bytes from just after the start line's `\n` up to the first byte of the
//!   end line, so it is empty or ends with `\n`. `splice` adds a final `\n` to a non-empty body
//!   that lacks one; a body that itself contains a marker line is `blocked`.
//! - **Replace** keeps both existing marker lines and every byte around them. **Append** (no
//!   block yet) adds `\n` first only when the file is non-empty and does not end with one, then
//!   `start\n`, the body and `end\n`. **Remove** (`body: None`) deletes the start line through the
//!   end line including its line break; a newline that append added before the block stays.
//! - New marker lines always use `\n`; existing CRLF files keep their own marker lines.
use crate::{v2::contract::error::Code, Result};

pub const START: &str = "<!-- continuo:start -->";
pub const END: &str = "<!-- continuo:end -->";

/// Byte offsets of the one block in a text.
struct Block {
    /// First byte of the start line.
    start_line: usize,
    /// First byte after the start line's `\n`.
    body_start: usize,
    /// First byte of the end line.
    body_end: usize,
    /// First byte after the end line (its `\n` included), or the text length.
    after_end: usize,
}

fn check_markers(start: &str, end: &str) -> Result<()> {
    for marker in [start, end] {
        if marker.is_empty() || marker.contains(['\n', '\r']) || marker.trim() != marker {
            return Err(Code::InvalidParams
                .err("block markers must be non-empty single lines without surrounding spaces"));
        }
    }
    if start == end {
        return Err(Code::InvalidParams.err("start and end markers must differ"));
    }
    Ok(())
}

/// `(line start, line end excluding '\n', next line start)` for every line of `text`.
fn lines(text: &str) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        if at >= text.len() {
            return None;
        }
        let begin = at;
        let (end, next) = match text[at..].find('\n') {
            Some(i) => (at + i, at + i + 1),
            None => (text.len(), text.len()),
        };
        at = next;
        Some((begin, end, next))
    })
}

fn is_marker(line: &str, marker: &str) -> bool {
    line.trim() == marker
}

fn locate(text: &str, start: &str, end: &str) -> Result<Option<Block>> {
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    for (begin, stop, next) in lines(text) {
        let line = &text[begin..stop];
        if is_marker(line, start) {
            starts.push((begin, next));
        } else if is_marker(line, end) {
            ends.push((begin, next));
        }
    }
    match (starts.as_slice(), ends.as_slice()) {
        ([], []) => Ok(None),
        ([(start_line, body_start)], [(body_end, after_end)]) if start_line < body_end => {
            Ok(Some(Block {
                start_line: *start_line,
                body_start: *body_start,
                body_end: *body_end,
                after_end: *after_end,
            }))
        }
        (s, e) if s.len() > 1 || e.len() > 1 => Err(Code::Blocked
            .err("the file has duplicate or nested managed block markers; fix them by hand")),
        _ => {
            Err(Code::Blocked
                .err("the file has an unbalanced managed block marker; fix it by hand"))
        }
    }
}

/// Body between the markers, `None` when the file has no block.
pub fn extract(text: &str, start: &str, end: &str) -> Result<Option<String>> {
    check_markers(start, end)?;
    Ok(locate(text, start, end)?.map(|b| text[b.body_start..b.body_end].to_string()))
}

/// New file text with the block set to `body` (inserted when absent, removed with its markers
/// when `body` is `None`). `current: None` means the file does not exist.
pub fn splice(current: Option<&str>, start: &str, end: &str, body: Option<&str>) -> Result<String> {
    check_markers(start, end)?;
    let body = match body {
        None => None,
        Some(body) => {
            if lines(body)
                .any(|(b, e, _)| is_marker(&body[b..e], start) || is_marker(&body[b..e], end))
            {
                return Err(
                    Code::Blocked.err("the block body contains one of its own marker lines")
                );
            }
            let mut body = body.to_string();
            if !body.is_empty() && !body.ends_with('\n') {
                body.push('\n');
            }
            Some(body)
        }
    };
    let Some(text) = current else {
        return Ok(match body {
            None => String::new(),
            Some(body) => format!("{start}\n{body}{end}\n"),
        });
    };
    Ok(match (locate(text, start, end)?, body) {
        (Some(block), Some(body)) => {
            let mut out = String::with_capacity(text.len() + body.len());
            out.push_str(&text[..block.body_start]);
            out.push_str(&body);
            out.push_str(&text[block.body_end..]);
            out
        }
        (Some(block), None) => {
            let mut out = String::with_capacity(text.len());
            out.push_str(&text[..block.start_line]);
            out.push_str(&text[block.after_end..]);
            out
        }
        (None, Some(body)) => {
            let mut out = String::with_capacity(text.len() + body.len() + 64);
            out.push_str(text);
            if !text.is_empty() && !text.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(start);
            out.push('\n');
            out.push_str(&body);
            out.push_str(end);
            out.push('\n');
            out
        }
        (None, None) => text.to_string(),
    })
}
