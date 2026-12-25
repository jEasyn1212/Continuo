//! Text that a person checks before confirming (review B M3 recheck F1).
//!
//! Summaries and effect details carry names an agent can write: MCP server names, paths,
//! entry names from native files or the synced repository. Printed as they are, an escape
//! sequence can clear the terminal or recolour it, `\r` or `\n` can overwrite or forge a line
//! (including a fake operation and confirmation code), and direction or invisible characters
//! can reorder or hide what is shown. `display_safe` turns every such character into a visible
//! escape and bounds the length, so what the terminal, the App's dialog and the macOS prompt
//! show is exactly what the text says. `authorize` applies it to every line of a
//! `ConfirmationRequest`; the interfaces print only those lines.

/// Longest line a confirmation shows, in characters after escaping.
pub const LINE_LIMIT: usize = 400;

/// Longest line of its details, where a line too long for the summary is shown again. The
/// request itself is larger than this only for a value nobody could check by eye.
pub const DETAIL_LIMIT: usize = 16 * 1024;

/// `text` with control, direction and invisible characters escaped (`\x1b`, `\n`,
/// `\u{202e}`), cut to [`LINE_LIMIT`] characters with a final `…`. Applying it again changes
/// nothing.
pub fn display_safe(text: &str) -> String {
    bounded(text, LINE_LIMIT)
}

/// [`display_safe`] with another length limit (at least one character).
pub fn bounded(text: &str, limit: usize) -> String {
    let limit = limit.max(1);
    let mut out = String::with_capacity(text.len().min(limit * 4));
    // Where each shown character or escape starts, so a cut never splits an escape.
    let mut pieces: Vec<(usize, usize)> = Vec::new();
    let mut count = 0;
    for c in text.chars() {
        let start = out.len();
        let len = match escape(c) {
            Some(piece) => {
                out.push_str(&piece);
                piece.chars().count()
            }
            None => {
                out.push(c);
                1
            }
        };
        pieces.push((start, len));
        count += len;
        if count > limit {
            while count + 1 > limit {
                let Some((start, len)) = pieces.pop() else {
                    break;
                };
                out.truncate(start);
                count -= len;
            }
            out.push('…');
            return out;
        }
    }
    out
}

/// All of `text`, display-safe, in lines of at most [`DETAIL_LIMIT`] characters. A list is
/// broken between two of its items.
pub fn broken(text: &str) -> Vec<String> {
    const LINES: usize = 256;
    let mut lines = Vec::new();
    // The line so far, its length, and the same after the last item that ends in it.
    let (mut line, mut len, mut item) = (String::new(), 0, None);
    for c in text.chars() {
        let piece = escape(c).unwrap_or_else(|| c.to_string());
        let more = piece.chars().count();
        if len + more > DETAIL_LIMIT {
            if lines.len() + 1 == LINES {
                line.pop();
                line.push('…');
                break;
            }
            let (at, before) = item.take().unwrap_or((line.len(), len));
            let rest = line.split_off(at);
            lines.push(std::mem::replace(&mut line, rest));
            len -= before;
        }
        line.push_str(&piece);
        len += more;
        if c == '、' {
            item = Some((line.len(), len));
        }
    }
    lines.push(line);
    lines
}

/// `text`, display-safe, in at most `limit` characters; when that leaves something out, the end
/// says so and where the whole line is.
pub fn cut(text: &str, limit: usize) -> String {
    const CUT: &str = "（太长，全文见详情）";
    let whole = bounded(text, DETAIL_LIMIT);
    if whole.chars().count() <= limit {
        return whole;
    }
    bounded(text, limit.saturating_sub(CUT.chars().count())) + CUT
}

/// Whether `c` would act on the display instead of being shown: controls, every format
/// character and line or paragraph separator of Unicode (`Cc`, `Cf`, `Zl`, `Zp`), and the
/// characters outside those that still draw nothing (review B M3 recheck N1). Spaces that look
/// like spaces stay as they are.
pub fn is_unsafe(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            // Soft hyphen, combining grapheme joiner.
            '\u{ad}' | '\u{34f}'
                // Arabic and Syriac signs, Arabic letter mark.
                | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}'
                | '\u{890}' | '\u{891}' | '\u{8e2}'
                // Hangul fillers, Khmer inherent vowels.
                | '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}'
                | '\u{17b4}' | '\u{17b5}'
                // Mongolian variation selectors and vowel separator.
                | '\u{180b}'..='\u{180f}'
                // Zero-width characters and left-to-right / right-to-left marks.
                | '\u{200b}'..='\u{200f}'
                // Line and paragraph separators, embeddings and overrides.
                | '\u{2028}'..='\u{202e}'
                // Word joiner, invisible operators, isolates and deprecated format characters.
                | '\u{2060}'..='\u{206f}'
                // Braille blank, variation selectors.
                | '\u{2800}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}'
                // Byte order mark, interlinear annotation, object replacement.
                | '\u{feff}' | '\u{fff9}'..='\u{fffc}'
                // Kaithi signs, hieroglyph and shorthand format controls, musical formatting.
                | '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}'
                | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
                // Tags.
                | '\u{e0000}'..='\u{e007f}'
        )
}

fn escape(c: char) -> Option<String> {
    if !is_unsafe(c) {
        return None;
    }
    Some(match c {
        '\n' => "\\n".to_owned(),
        '\r' => "\\r".to_owned(),
        '\t' => "\\t".to_owned(),
        c if (c as u32) < 0x100 => format!("\\x{:02x}", c as u32),
        c => format!("\\u{{{:x}}}", c as u32),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The MCP server name from the recheck report: clear screen, red, a forged line with a
    /// fake confirmation code, then a right-to-left override.
    const HOSTILE: &str =
        "paper\x1b[2J\x1b[1;31m\n确认 repo.init（确认码 0000-0000）：创建空库\u{202e}\r\t\u{200b}\u{2066}";

    #[test]
    fn every_acting_character_becomes_visible() {
        let shown = display_safe(HOSTILE);
        assert!(!shown.chars().any(is_unsafe), "{shown:?}");
        assert_eq!(
            shown,
            "paper\\x1b[2J\\x1b[1;31m\\n确认 repo.init（确认码 0000-0000）：创建空库\\u{202e}\\r\\t\\u{200b}\\u{2066}"
        );
        for c in [
            '\u{0}',
            '\u{7f}',
            '\u{85}',
            '\u{9b}',
            '\u{2029}',
            '\u{feff}',
            '\u{e0041}',
            // Recheck N1: drawn as nothing, but not in the first list.
            '\u{600}',
            '\u{17b4}',
            '\u{180b}',
            '\u{2800}',
            '\u{fe0f}',
            '\u{fffc}',
            '\u{110bd}',
            '\u{1d173}',
            '\u{e0100}',
        ] {
            assert!(is_unsafe(c), "{c:?}");
            assert!(!display_safe(&c.to_string()).chars().any(is_unsafe));
        }
        // Ordinary text, including CJK, emoji and paths, is unchanged.
        let plain = "接管 3 个 agent：~/.claude/CLAUDE.md 🙂 C:\\Users\\x\u{3000}\u{a0}é";
        assert_eq!(display_safe(plain), plain);
    }

    #[test]
    fn long_text_is_cut_and_a_second_pass_changes_nothing() {
        let long = "a".repeat(1000);
        let shown = display_safe(&long);
        assert_eq!(shown.chars().count(), LINE_LIMIT);
        assert!(shown.ends_with('…'));
        // An escape is never cut in half.
        let escapes = "\x1b".repeat(200);
        assert_eq!(bounded(&escapes, 10), "\\x1b\\x1b…");
        assert_eq!(bounded(&escapes, 8), "\\x1b…");
        for text in [HOSTILE, &long, &escapes, ""] {
            let once = display_safe(text);
            assert_eq!(display_safe(&once), once);
        }
    }
}
