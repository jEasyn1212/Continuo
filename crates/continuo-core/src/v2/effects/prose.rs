//! Which change of a text is certainly only text (§12.9.1); [`super::head`] does the same for
//! the settings at the start of a `SKILL.md`.
//!
//! This does not try to tell what is a command or a file read in: agents and their versions
//! read the same text differently, and there is always one more way to write it. It finds the
//! whole lines that *may* be one to any of them ([`Live`]), and asks when the new text has one
//! the old text did not have, or has it in another place: a line that leaves a code block is
//! not what it was. Fewer of them never ask.
//!
//! What stands around a line is only looked at as far as it is certain how everybody reads it.
//! From the first line on where it is not, everything above counts.
use crate::v2::contract::EffectKind;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, ops::Range};

/// Lines an agent may act on when it loads the text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Live {
    kind: EffectKind,
    /// The whole lines, as they are.
    lines: String,
    /// What else decides how they are read; empty in an ordinary paragraph.
    place: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Why {
    /// The line is new, or not what it was.
    New,
    /// The line is what it was, but what stands around it is not.
    Moved,
    /// Something is still open where the text ends, so that what comes after the text may be
    /// inside it.
    LeftOpen,
}

/// What an agent may act on in `new` and not in `old`: whether it may run (`DynamicCommand`) or
/// be read in (`ExternalReference`), and the whole lines. `followed` is whether other text
/// comes after this one in the same file.
pub(super) fn found(
    old: Option<&str>,
    new: &str,
    followed: bool,
) -> Vec<(EffectKind, Why, String)> {
    let (old, old_end) = old.map(live).unwrap_or_default();
    let (new, new_end) = live(new);
    let mut there: BTreeMap<Live, usize> = BTreeMap::new();
    // How many more of a line there are than there were, wherever they stand.
    let mut more: BTreeMap<(EffectKind, String), isize> = BTreeMap::new();
    for l in &new {
        *more.entry((l.kind, l.lines.clone())).or_default() += 1;
    }
    for l in old {
        *more.entry((l.kind, l.lines.clone())).or_default() -= 1;
        *there.entry(l).or_default() += 1;
    }
    let mut out = Vec::new();
    for l in new {
        if let Some(left) = there.get_mut(&l).filter(|left| **left > 0) {
            *left -= 1;
            continue;
        }
        let why = match more.get(&(l.kind, l.lines.clone())) {
            Some(more) if *more > 0 => Why::New,
            _ => Why::Moved,
        };
        out.push((l.kind, why, l.lines));
    }
    if followed && new_end.is_some() && new_end != old_end {
        out.extend(new_end.map(|end| (end.kind, Why::LeftOpen, end.lines)));
    }
    out
}

/// A line without what quotes, lists and indentation put before it.
struct Margin<'a> {
    before: &'a str,
    /// How many `>`.
    quotes: usize,
    /// Indented far enough to be code, unless a list around it says otherwise.
    deep: bool,
    rest: &'a str,
}

fn margin(line: &str) -> Margin<'_> {
    let (mut rest, mut quotes, mut deep) = (line, 0, false);
    loop {
        let inner = rest.trim_start_matches([' ', '\t']);
        let gap = &rest[..rest.len() - inner.len()];
        deep |= gap.len() >= 4 || gap.contains('\t');
        rest = inner;
        if let Some(quoted) = rest.strip_prefix('>') {
            quotes += 1;
            rest = quoted;
        } else if let Some(item) = item(rest) {
            rest = item;
        } else {
            break;
        }
    }
    Margin {
        before: &line[..line.len() - rest.len()],
        quotes,
        deep,
        rest,
    }
}

/// What follows the marker of a list item.
fn item(text: &str) -> Option<&str> {
    let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let after = match digits {
        0 => text.strip_prefix(['-', '*', '+'])?,
        1..=9 => text[digits..].strip_prefix(['.', ')'])?,
        _ => return None,
    };
    after.starts_with([' ', '\t']).then_some(after)
}

/// Whether there is nothing but spaces: the only white space Markdown takes for that.
fn empty(text: &str) -> bool {
    text.trim_start_matches([' ', '\t']).is_empty()
}

/// How often `mark` stands at the start of `text`.
fn run(text: &str, mark: char) -> usize {
    text.chars().take_while(|c| *c == mark).count()
}

/// The end of the next run of exactly `len` backticks.
fn ticks(text: &str, len: usize) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = text[from..].find('`') {
        let found = run(&text[from + at..], '`');
        from += at + found;
        if found == len {
            return Some(from);
        }
    }
    None
}

enum Step {
    Inside,
    Ends,
    /// Readers need not agree on whether it is still open.
    Unclear,
}

/// A code block or comment that is open.
struct Block {
    /// The fence, or `None` for a comment.
    fence: Option<(char, usize)>,
    quotes: usize,
    /// Columns before it, after the last `>`.
    indent: usize,
    /// The line it starts on.
    line: usize,
    /// What it stands under, and whether it is only a block because of that.
    above: String,
    deep: bool,
}

impl Block {
    fn place(&self) -> String {
        let kind = if self.fence.is_some() { "```" } else { "<!--" };
        let above = if self.deep { self.above.as_str() } else { "" };
        format!("{kind}{above}")
    }

    fn step(&self, line: &str) -> Step {
        let mut rest = line;
        for _ in 0..self.quotes {
            match rest.trim_start_matches(' ').strip_prefix('>') {
                Some(quoted) => rest = quoted,
                None => return Step::Unclear,
            }
        }
        let inner = rest.trim_start_matches([' ', '\t']);
        if inner.is_empty() {
            return Step::Inside;
        }
        let columns = rest[..rest.len() - inner.len()].chars().fold(0, |at, c| {
            if c == '\t' {
                at / 4 * 4 + 4
            } else {
                at + 1
            }
        });
        if columns < self.indent {
            return Step::Unclear;
        }
        let Some((mark, len)) = self.fence else {
            return match inner.split_once("-->") {
                None => Step::Inside,
                Some((_, after)) if after.contains("<!--") => Step::Unclear,
                Some(_) => Step::Ends,
            };
        };
        let found = run(inner, mark);
        let after = &inner[found..];
        if found < len || !after.trim().is_empty() {
            Step::Inside
        } else if columns == self.indent && empty(after) {
            Step::Ends
        } else {
            Step::Unclear
        }
    }
}

/// Whether nothing in the line reaches into the next one: code spans, tags and links all end
/// on it.
fn closed(line: &str) -> bool {
    if line.contains("\\`") {
        return false;
    }
    let mut plain = String::new();
    let mut rest = line;
    while let Some(at) = rest.find('`') {
        let len = run(&rest[at..], '`');
        let Some(end) = ticks(&rest[at + len..], len) else {
            return false;
        };
        plain.push_str(&rest[..at]);
        rest = &rest[at + len + end..];
    }
    plain.push_str(rest);
    let tags = plain.match_indices('<').all(|(at, _)| {
        let tag = &plain[at + 1..];
        let starts = |c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?');
        !tag.starts_with(starts)
            || tag.split_once('>').is_some_and(|(tag, _)| {
                ['"', '\'']
                    .iter()
                    .all(|quote| tag.matches(*quote).count() % 2 == 0)
            })
    });
    let count = |c: char| plain.matches(c).count();
    let links = !plain.contains('[')
        || (count('[') == count(']')
            && count('(') == count(')')
            && !plain.contains('\\')
            && !plain.contains("]:"));
    tags && links
}

/// One line and what decides how it is read.
struct Line<'a> {
    text: &'a str,
    /// The block it is in, what a deep line stands under and, once the structure is not
    /// certain, everything above since.
    inside: String,
    /// The lines of its paragraph; none inside a block.
    paragraph: Range<usize>,
}

fn hex(digest: &Sha256) -> String {
    format!("{:x}", digest.clone().finalize())
}

fn add(digest: &mut Sha256, line: &str) {
    digest.update(line.as_bytes());
    digest.update(b"\n");
}

/// Reads a text line by line.
#[derive(Default)]
struct Reader<'a> {
    lines: Vec<Line<'a>>,
    block: Option<Block>,
    /// From the first line on whose meaning is not certain, every line counts.
    unsure: Option<(usize, Sha256)>,
    /// How the lines before are indented, back to one that ends every list: whether a deep
    /// line is code depends on it.
    outline: Sha256,
    /// First line of the paragraph, and whether a tag starts one of its lines: then it need
    /// not be Markdown.
    paragraph: usize,
    tag: bool,
}

impl<'a> Reader<'a> {
    /// The paragraph ends before line `to`; the next one starts at `next`.
    fn end_paragraph(&mut self, to: usize, next: usize) {
        let from = self.paragraph.min(to);
        for line in &mut self.lines[from..to] {
            line.paragraph = from..to;
        }
        self.paragraph = next;
        self.tag = false;
    }

    /// From line `from` on, which stands under `above`, it is not certain what a line is.
    fn doubt(&mut self, from: usize, above: &str) {
        let mut since = Sha256::new();
        add(&mut since, above);
        for line in &self.lines[from..] {
            add(&mut since, line.text);
        }
        self.unsure = Some((from, since));
    }

    fn line(&mut self, text: &'a str) {
        let m = margin(text);
        let blank = empty(text);
        let i = self.lines.len();
        let after_blank = self.lines.last().map_or(true, |l| empty(l.text));
        if !blank && m.before.is_empty() && after_blank {
            self.outline = Sha256::new();
        }
        let above = hex(&self.outline);
        add(&mut self.outline, m.before.trim_end());
        // Which words they are does not matter, whether they are a heading or a rule does.
        let words = !m.rest.starts_with(|c: char| c.is_ascii_punctuation());
        let shape = if words && !blank { "x" } else { m.rest };
        add(&mut self.outline, shape);
        let deep = if m.deep { above.as_str() } else { "" };
        let inside = match (&self.unsure, &self.block) {
            (Some((_, since)), _) => hex(since) + deep,
            (None, Some(b)) => b.place(),
            (None, None) => deep.to_owned(),
        };
        self.lines.push(Line {
            text,
            inside,
            paragraph: 0..0,
        });
        if let Some((_, since)) = &mut self.unsure {
            add(since, text);
        }
        if let Some(b) = self.block.take() {
            self.paragraph = i + 1;
            match b.step(text) {
                Step::Inside => self.block = Some(b),
                Step::Ends => {}
                Step::Unclear => {
                    self.doubt(b.line, &b.above);
                    let since = self.unsure.as_ref().map(|(_, since)| hex(since));
                    self.lines[i].inside = since.unwrap_or_default();
                    self.paragraph = i;
                }
            }
            return;
        }
        if blank {
            return self.end_paragraph(i, i + 1);
        }
        if text.trim_end_matches([' ', '\t']) == "---" && !self.tag {
            // Belongs to what is above it, if to anything.
            return self.end_paragraph(i + 1, i + 1);
        }
        if self.unsure.is_none() {
            let mark = m.rest.chars().next().unwrap_or(' ');
            let len = run(m.rest, mark);
            let fence = len >= 3 && (mark == '~' || (mark == '`' && !m.rest[len..].contains('`')));
            let comments = m.rest.matches("<!--").count();
            let ended = m.rest.rfind("<!--").map(|at| &m.rest[at + 4..]);
            let comment = ended.is_some_and(|after| !after.contains("-->"));
            let lower = m.rest.to_ascii_lowercase();
            // These go on over blank lines, each to an end of its own.
            let raw = ["<!", "<?", "<pre", "<script", "<style", "<textarea"]
                .iter()
                .any(|start| lower.starts_with(start) && !lower.starts_with("<!--"));
            let certain = !self.tag
                && match fence {
                    true => true,
                    // Some take `<!-->` for a whole comment.
                    false => {
                        let text = m.rest.strip_prefix("<!--");
                        let text = text.filter(|t| !t.starts_with('>') && !t.starts_with("->"));
                        comments == 1 && text.is_some() && !m.deep
                    }
                };
            if raw || ((fence || comment) && !certain) {
                // Up to here it depends on how the paragraph starts.
                self.doubt(self.paragraph, &above);
            } else if fence || comment {
                let quoted = m.before.rfind('>').map_or(0, |at| at + 1);
                self.block = Some(Block {
                    fence: fence.then_some((mark, len)),
                    quotes: m.quotes,
                    indent: m.before.len() - quoted,
                    line: i,
                    above,
                    deep: m.deep,
                });
                return self.end_paragraph(i, i + 1);
            }
        }
        self.tag |= m.rest.starts_with('<') && !m.rest.starts_with("<!--");
    }

    /// What is still open where the text ends.
    fn end(&mut self) -> Option<Live> {
        self.end_paragraph(self.lines.len(), self.lines.len());
        let (from, place) = match (&self.unsure, &self.block) {
            (Some((from, since)), _) => (*from, hex(since)),
            (None, Some(b)) => (b.line, b.place()),
            (None, None) => return None,
        };
        Some(Live {
            kind: EffectKind::ExternalReference,
            lines: self.lines[from].text.to_owned(),
            place,
        })
    }
}

/// Whether the line may read a file in, and if so whether something stands right before an `@`
/// of it: then it depends on the rest of the paragraph where that ends.
fn reads(line: &str) -> Option<bool> {
    let mut tight = None;
    for (at, _) in line.match_indices('@') {
        if line[at + 1..].is_empty() || line[at + 1..].starts_with([' ', '\t']) {
            continue;
        }
        let before = &line[..at];
        let address = |c: char| c.is_ascii_alphanumeric() || "._%+-@".contains(c);
        let part = before.rsplit(|c| !address(c)).next().unwrap_or_default();
        if part.ends_with(|c: char| c.is_ascii_alphanumeric()) && !part.contains('@') {
            // An address, or a version of a package.
            continue;
        }
        let word = !before.is_empty() && !before.ends_with([' ', '\t']);
        tight = Some(tight.unwrap_or(false) || word);
    }
    tight
}

/// Lines that may run something: from `` !` `` to the backtick that ends it, and a block that
/// starts with three backticks or more and a `!`. What shares a line is one piece, because where
/// one ends decides where the next starts.
fn runs(text: &str, lines: &[Line]) -> Vec<Range<usize>> {
    let mut starts = Vec::with_capacity(lines.len());
    let mut at = 0;
    for line in lines {
        starts.push(at);
        at += line.text.len() + 1;
    }
    let line_of = |at: usize| starts.partition_point(|start| *start <= at).max(1) - 1;
    let mut found: Vec<Range<usize>> = Vec::new();
    for (at, _) in text.match_indices("!`") {
        let next = text[at + 2..].find('`').map(|end| at + 2 + end);
        let len = run(&text[at + 1..], '`');
        let same = ticks(&text[at + 1 + len..], len).map(|end| at + len + end);
        // One that never ends may do so in what comes after the text.
        let end = next.max(same).unwrap_or(text.len());
        found.push(line_of(at)..line_of(end) + 1);
    }
    for (at, _) in text.match_indices("```!") {
        let first = line_of(at);
        let before = &text[..at + 3];
        let len = before.len() - before.trim_end_matches('`').len();
        let ends = |line: &Line| {
            let rest = line.text.trim_start_matches([' ', '\t', '>']);
            let found = run(rest, '`');
            found >= len && rest[found..].trim().is_empty()
        };
        let after = lines[first + 1..].iter().position(ends);
        found.push(first..after.map_or(lines.len(), |n| first + n + 2));
    }
    found.sort_by_key(|r| (r.start, r.end));
    let mut out: Vec<Range<usize>> = Vec::new();
    for r in found {
        match out.last_mut() {
            Some(last) if r.start < last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// Everything in `text` an agent may act on, and what is still open at its end.
fn live(text: &str) -> (Vec<Live>, Option<Live>) {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut reader = Reader::default();
    text.split('\n').for_each(|line| reader.line(line));
    let end = reader.end();
    let lines = reader.lines;
    // A paragraph as a whole, and whether something in it reaches over the end of a line.
    let mut paragraphs: BTreeMap<usize, (String, bool)> = BTreeMap::new();
    let mut place = |i: usize, tight: bool| {
        let Line {
            inside, paragraph, ..
        } = &lines[i];
        if paragraph.is_empty() {
            return inside.clone();
        }
        let (whole, loose) = paragraphs.entry(paragraph.start).or_insert_with(|| {
            let mut whole = Sha256::new();
            let mut loose = false;
            for line in &lines[paragraph.clone()] {
                add(&mut whole, line.text);
                let rest = margin(line.text).rest;
                let tag = rest.starts_with('<') && !rest.starts_with("<!--");
                loose |= tag || !closed(rest);
            }
            (hex(&whole), loose)
        });
        match tight || *loose {
            true => format!("{inside}{whole}"),
            false => inside.clone(),
        }
    };
    let mut out = Vec::new();
    for r in runs(&text, &lines) {
        let whole: Vec<&str> = lines[r.clone()].iter().map(|l| l.text).collect();
        out.push(Live {
            kind: EffectKind::DynamicCommand,
            lines: whole.join("\n"),
            place: place(r.start, false),
        });
    }
    for (i, line) in lines.iter().enumerate() {
        if let Some(tight) = reads(line.text) {
            out.push(Live {
                kind: EffectKind::ExternalReference,
                lines: line.text.to_owned(),
                place: place(i, tight),
            });
        }
    }
    (out, end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{rngs::StdRng, seq::SliceRandom, Rng, SeedableRng};

    type Acts = BTreeMap<String, usize>;

    /// Commands the way a pattern over the whole text finds them: from one backtick to the next,
    /// over the ends of lines, only after white space.
    fn over_lines(text: &str) -> Acts {
        let mut out = Acts::new();
        let mut from = 0;
        while let Some(at) = text[from..].find("!`").map(|at| from + at) {
            let starts = text[..at]
                .chars()
                .next_back()
                .map_or(true, char::is_whitespace);
            match text[at + 2..].find('`') {
                Some(len) if len > 0 && starts => {
                    let end = at + 2 + len;
                    *out.entry(text[at + 2..end].to_owned()).or_default() += 1;
                    from = end + 1;
                }
                _ => from = at + 1,
            }
        }
        out
    }

    /// The same, but never over the end of a line.
    fn line_by_line(text: &str) -> Acts {
        let mut out = Acts::new();
        for line in text.lines() {
            let mut rest = line;
            while let Some((_, after)) = rest.split_once("!`") {
                let Some((command, after)) = after.split_once('`') else {
                    break;
                };
                *out.entry(command.to_owned()).or_default() += 1;
                rest = after;
            }
        }
        out
    }

    /// Blocks that run: from the mark to the next three backticks, wherever they are.
    fn blocks(text: &str) -> Acts {
        let mut out = Acts::new();
        let mut rest = text;
        while let Some((_, after)) = rest.split_once("```!") {
            let Some((command, after)) = after.split_once("```") else {
                break;
            };
            *out.entry(command.trim().to_owned()).or_default() += 1;
            rest = after;
        }
        out
    }

    /// Files read in by a reader that knows code blocks, comments, indented code and code in a
    /// line, and takes what follows any other mark for a reference.
    fn references(text: &str) -> Acts {
        let mut out = Acts::new();
        let mut plain = String::new();
        let mut fence: Option<(char, usize)> = None;
        let (mut comment, mut blank) = (false, true);
        for line in text.split('\n').chain([""]) {
            let inner = line.trim_start_matches(' ');
            let mark = inner.chars().next().unwrap_or(' ');
            let len = inner.chars().take_while(|c| *c == mark).count();
            let after = &inner[len * mark.len_utf8()..];
            let code = blank && line.starts_with("    ");
            if let Some((open, least)) = fence {
                if mark == open && len >= least && after.trim().is_empty() {
                    fence = None;
                }
                continue;
            }
            if comment {
                comment = !line.contains("-->");
                continue;
            }
            blank = inner.is_empty();
            if !code && matches!(mark, '`' | '~') && len >= 3 && !after.contains('`') {
                fence = Some((mark, len));
            } else if !code && inner.starts_with("<!--") && !inner.contains("-->") {
                comment = true;
            } else if !code && !blank {
                plain.push_str(line);
                plain.push('\n');
                continue;
            }
            // The paragraph ends: leave out the code in its lines.
            let mut rest = plain.as_str();
            let mut words = String::new();
            while let Some(at) = rest.find('`') {
                let len = run(&rest[at..], '`');
                let end = ticks(&rest[at + len..], len).map_or(at + len, |end| at + len + end);
                words.push_str(&rest[..at]);
                words.push(if end > at + len { 'x' } else { ' ' });
                rest = &rest[end..];
            }
            words.push_str(rest);
            for word in words.split_whitespace() {
                if let Some((before, file)) = word.split_once('@') {
                    if !before.ends_with(char::is_alphanumeric) && !file.is_empty() {
                        *out.entry(file.to_owned()).or_default() += 1;
                    }
                }
            }
            plain.clear();
        }
        out
    }

    const LINES: &[&str] = &[
        "Fold once.",
        "Then crease the other half.",
        "",
        "",
        "",
        "# Fold",
        "- first",
        "1. second",
        "  more of it",
        "> said",
        "Use `paper fold` for that.",
        "Mail a@example.org.",
        "```sh",
        "```",
        "~~~",
        "````",
        "---",
        "<!-- a -->",
        "|a|b|",
    ];
    const MARKS: &[&str] = &[
        "!`", "`", "``", "```", "```!", "~~~", "@", "@~/a.md", " @~/b.md", "!`date`", "<!--",
        "-->", "\n", "\n\n", "    ", "- ", "> ", "*", "_", "<b>", "\u{2028}", "\u{85}", "\u{feff}",
        "\\", "(", "[", "|", " ",
    ];

    /// Marks put into ordinary text and taken out again at random: whatever any of the readers
    /// above would do more of than before is asked about.
    #[test]
    fn whatever_starts_to_act_is_asked_about_wherever_marks_are_put() {
        let mut rng = StdRng::seed_from_u64(20_261_223);
        let (mut acted, mut quiet) = (0, 0);
        for _ in 0..6000 {
            let some = rng.gen_range(2..12);
            let mut lines: Vec<&str> = Vec::new();
            lines.extend((0..some).filter_map(|_| LINES.choose(&mut rng)));
            let mut old = lines.join("\n");
            let mut change = |text: &str, times: usize| {
                let mut chars: Vec<char> = text.chars().collect();
                for _ in 0..times {
                    let at = rng.gen_range(0..=chars.len());
                    if rng.gen_bool(0.3) {
                        let to = (at + rng.gen_range(1..6)).min(chars.len());
                        chars.drain(at..to);
                    } else {
                        let mark = MARKS.choose(&mut rng).copied().unwrap_or_default();
                        chars.splice(at..at, mark.chars());
                    }
                }
                chars.into_iter().collect::<String>()
            };
            old = change(&old, 6);
            let new = change(&old, 2);
            let asked = !found(Some(&old), &new, true).is_empty();
            let mut acts = false;
            for read in [over_lines, line_by_line, blocks, references] {
                let (was, now) = (read(&old), read(&new));
                acts |= now
                    .iter()
                    .any(|(what, n)| was.get(what).map_or(true, |m| m < n));
            }
            assert!(asked || !acts, "{old:?}\n{new:?}");
            acted += usize::from(acts);
            quiet += usize::from(!asked);
        }
        // Both happen often enough to mean something.
        assert!(acted > 500 && quiet > 500, "{acted} {quiet}");
    }

    /// Changing words of ordinary paragraphs is never asked about, whatever else the text holds
    /// as long as everybody reads that the same.
    #[test]
    fn words_change_without_a_question_next_to_anything_well_formed() {
        const PIECES: &[&str] = &[
            "Fold it.",
            "看这里：先折后剪。",
            "- a\n- b `c`\n  - d",
            "See @~/a.md for more.",
            "- @~/a.md\n- @~/b.md",
            "!`date`",
            "```!\ndate\n```",
            "```py\n@app.route\ndef x(): pass\n```",
            "1. a\n   ```sh\n   paper @b\n   ```\n2. b",
            "> said `@c`",
            "<!-- a\n@~/d.md\n-->",
            "| a | b |\n|---|---|\n| @~/e.md | c |",
        ];
        let mut rng = StdRng::seed_from_u64(7);
        for _ in 0..1000 {
            let mut pieces: Vec<&str> = Vec::new();
            pieces.extend((0..6).filter_map(|_| PIECES.choose(&mut rng)));
            let at = rng.gen_range(0..=pieces.len());
            let mut with = |words: &'static str| {
                let mut all = pieces.clone();
                all.insert(at, words);
                all.join("\n\n")
            };
            let old = with("Fold once, then `crease`.");
            for new in [with("Fold twice (really)."), pieces.join("\n\n")] {
                assert_eq!(found(Some(&old), &new, true), [], "{old:?}\n{new:?}");
            }
        }
    }
}
