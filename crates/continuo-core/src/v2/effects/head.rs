//! Which change of the settings at the start of a `SKILL.md` is certainly only text (§12.9.1).
//!
//! Only `name` and `description` are, and only written in one of the few ways that every
//! reader takes the same: agents disagree on where the head ends, on what ends a line in it and
//! on what a head they cannot read means. Anything else asks, also when the head is as it was:
//! what it sets was never certain, so neither is what a new body does to it.
use super::bounded;
use serde_yaml::Value;
use std::collections::BTreeSet;

#[derive(Default)]
struct Head {
    /// Everything it sets besides `name` and `description`, as it is written.
    settings: Vec<String>,
    /// Why readers may take it differently.
    odd: Option<String>,
}

/// One `key:` and the lines that belong to it.
struct Block<'a> {
    key: &'a str,
    value: &'a str,
    more: Vec<&'a str>,
    first: &'a str,
}

/// What is to be asked about when the head of `new` takes the place of that of `old`, one thing
/// each.
pub(super) fn changes(old: Option<&str>, new: &str) -> Vec<String> {
    let (old, new) = (old.map(head).unwrap_or_default(), head(new));
    let mut out = Vec::new();
    match (&old.odd, &new.odd) {
        (_, Some(odd)) => out.push(format!("写法各家可能读得不一样，按改了权限处理：{odd}")),
        (Some(odd), None) => out.push(format!(
            "原来的写法各家可能读得不一样，按改了权限处理：{odd}"
        )),
        _ => {}
    }
    let mut left = old.settings;
    let mut added = Vec::new();
    for setting in new.settings {
        match left.iter().position(|s| *s == setting) {
            Some(at) => drop(left.remove(at)),
            None => added.push(setting),
        }
    }
    let key = |setting: &str| setting.split(':').next().unwrap_or_default().to_owned();
    let again: BTreeSet<String> = added.iter().map(|s| key(s)).collect();
    left.retain(|s| !again.contains(&key(s)));
    out.extend(added.iter().map(|s| format!("新增或改成：{s}")));
    out.extend(left.iter().map(|s| format!("去掉了：{s}")));
    out
}

fn head(text: &str) -> Head {
    let text = text.replace("\r\n", "\n");
    let start = text.trim_start_matches(|c: char| c == '\u{feff}' || c.is_whitespace());
    if !start.starts_with("---") {
        return Head::default();
    }
    let mut out = Head::default();
    let mut lines = start.split('\n');
    let open = lines.next().unwrap_or_default();
    if open != "---" {
        out.doubt(open);
    }
    let mut inside: Vec<&str> = Vec::new();
    let mut end = None;
    for line in lines {
        if line.trim_end() == "---" {
            end = Some(line);
            break;
        }
        inside.push(line);
    }
    match end {
        None => out.doubt("开头的 --- 没有收尾"),
        Some(end) if end != "---" => out.doubt(end),
        _ => {}
    }
    for line in &inside {
        // Some end the head at the first `---`, and a line at more than a line feed.
        let ends = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}');
        if line.contains("---") || line.contains(ends) {
            out.doubt(line);
        }
    }
    let blocks = out.blocks(&inside);
    let mut keys = BTreeSet::new();
    for block in blocks {
        if !keys.insert(block.key) {
            out.doubt(block.first);
        }
        if matches!(block.key, "name" | "description") {
            if let Err(line) = block.ordinary() {
                out.doubt(line);
            }
            continue;
        }
        let whole = [&[block.first], block.more.as_slice()].concat().join("\n");
        // The parser below drops these without a word.
        let tag = |mark: &str| {
            let mut found = whole.match_indices(mark);
            found.any(|(at, _)| whole[..at].ends_with([' ', '[', '{', ',', ':']))
        };
        if tag("!!") || tag("!<") {
            out.doubt(block.first);
        }
        out.settings.push(whole.trim_end().to_owned());
    }
    let read = match serde_yaml::from_str(&inside.join("\n")) {
        Ok(Value::Null) => Some(BTreeSet::new()),
        Ok(Value::Mapping(map)) if !unusual(&Value::Mapping(map.clone())) => map
            .keys()
            .map(|key| key.as_str().map(str::to_owned))
            .collect(),
        _ => None,
    };
    if !read.is_some_and(|read: BTreeSet<String>| read.iter().map(String::as_str).eq(keys)) {
        out.doubt("开头的设置不是规范的写法");
    }
    // Some do not look for a head behind anything, and then what it sets is off.
    let before = &text[..text.len() - start.len()];
    if !before.is_empty() && !out.settings.is_empty() {
        let before = bounded(before, 40);
        out.settings
            .push(format!("（开头的 --- 前面有：{before}）"));
    }
    out
}

impl Head {
    /// Keeps the first reason.
    fn doubt(&mut self, why: &str) {
        self.odd.get_or_insert_with(|| why.to_owned());
    }

    /// The settings of a head line by line; comments and empty lines between them are left out.
    fn blocks<'a>(&mut self, lines: &[&'a str]) -> Vec<Block<'a>> {
        let mut out: Vec<Block> = Vec::new();
        for line in lines.iter().copied() {
            let ours = |key: &str| matches!(key, "name" | "description");
            if line.starts_with('#') {
                // In a quoted text it is part of that.
                let quoted = |b: &&mut Block| {
                    let mut lines = b.more.iter().chain([&b.first]);
                    !ours(b.key) && lines.any(|line| line.contains(['"', '\'']))
                };
                if let Some(block) = out.last_mut().filter(quoted) {
                    block.more.push(line);
                }
                continue;
            }
            let list = line == "-" || line.starts_with("- ");
            let more = line.trim().is_empty() || line.starts_with(' ');
            match out.last_mut() {
                Some(block) if more || (list && !ours(block.key)) => {
                    block.more.push(line);
                    continue;
                }
                None if line.trim().is_empty() => continue,
                _ => {}
            }
            let named = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
            match line.split_once(':') {
                Some((key, value))
                    if !key.is_empty()
                        && key.chars().all(named)
                        && (value.is_empty() || value.starts_with(' ')) =>
                {
                    out.push(Block {
                        key,
                        value: value.trim(),
                        more: Vec::new(),
                        first: line,
                    });
                }
                _ => self.doubt(line),
            }
        }
        out
    }
}

impl<'a> Block<'a> {
    /// Whether the value is written in a way that leaves no doubt: plain words, a quoted text or
    /// a block of text, with every further line indented. Else the line that does.
    fn ordinary(&self) -> Result<(), &'a str> {
        let more = || {
            let lines = self.more.iter().copied();
            lines.filter(|line| !line.trim().is_empty())
        };
        match self.value.chars().next() {
            Some('|' | '>') => {
                let indent = |line: &str| line.len() - line.trim_start_matches(' ').len();
                let first = more().next().map_or(0, indent);
                match (&self.value[1..], more().find(|line| indent(line) < first)) {
                    ("" | "-" | "+", None) => Ok(()),
                    (_, Some(line)) => Err(line),
                    _ => Err(self.first),
                }
            }
            Some(quote @ ('"' | '\'')) => {
                let whole = [&[self.value], self.more.as_slice()].concat().join("\n");
                match quoted(&whole[1..], quote) {
                    true => Ok(()),
                    false => Err(self.first),
                }
            }
            _ => {
                if self.value.starts_with(|c| "&*!%@`{}[],".contains(c)) {
                    return Err(self.first);
                }
                let lines = std::iter::once((self.first, self.value));
                let lines = lines.chain(more().map(|line| (line, line.trim())));
                for (line, text) in lines {
                    let list = |mark: &str| text == mark || text.starts_with(&format!("{mark} "));
                    if text.starts_with('#')
                        || ["-", "?", ":"].into_iter().any(list)
                        || text.contains(": ")
                        || text.ends_with(':')
                        || text.contains(" #")
                    {
                        return Err(line);
                    }
                }
                Ok(())
            }
        }
    }
}

/// Whether `text` ends with the quote that ends it, and holds only the plainest escapes.
fn quoted(text: &str, quote: char) -> bool {
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && quote == '"' {
            if !matches!(chars.next(), Some('"' | '\\' | '/' | 'n' | 't')) {
                return false;
            }
        } else if c == quote {
            if quote == '\'' && chars.peek() == Some(&quote) {
                chars.next();
                continue;
            }
            return chars.all(char::is_whitespace);
        }
    }
    false
}

/// Whether a YAML value uses what readers resolve differently: a merge key or a tag.
fn unusual(value: &Value) -> bool {
    match value {
        Value::Tagged(_) => true,
        Value::Sequence(items) => items.iter().any(unusual),
        Value::Mapping(map) => map
            .iter()
            .any(|(key, value)| key.as_str() == Some("<<") || unusual(key) || unusual(value)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{rngs::StdRng, seq::SliceRandom, Rng, SeedableRng};
    use std::collections::BTreeMap;

    type Settings = BTreeMap<String, String>;

    /// What a head sets to a reader that falls back to reading it line by line when it is not
    /// YAML.
    fn sets(head: &str) -> Settings {
        let mut out: Settings = match serde_yaml::from_str(head) {
            Ok(Value::Mapping(map)) => map
                .iter()
                .map(|(key, value)| (format!("{key:?}"), format!("{value:?}")))
                .collect(),
            _ => head
                .lines()
                .filter_map(|line| line.split_once(':'))
                .filter(|(key, _)| !key.starts_with([' ', '\t', '#', '-']))
                .map(|(key, value)| (format!("{key:?}"), value.trim().to_owned()))
                .collect(),
        };
        out.retain(|key, _| !key.contains("name") && !key.contains("description"));
        out
    }

    /// The head ends at the first `---`, wherever that is.
    fn to_first_mark(text: &str) -> Settings {
        let inside = text.strip_prefix("---").and_then(|t| t.split_once("---"));
        inside.map(|(head, _)| sets(head)).unwrap_or_default()
    }

    /// The head ends at a line that is `---`, and lines end where Unicode says they do.
    fn to_mark_line(text: &str) -> Settings {
        let ends = |c: char| {
            matches!(c, '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{1c}'..='\u{1e}')
                || matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}')
        };
        let text = text.replace("\r\n", "\n");
        let mut lines = text.trim_start_matches('\u{feff}').split(ends);
        if lines.next().map(str::trim) != Some("---") {
            return Settings::new();
        }
        let mut head = String::new();
        for line in lines {
            if line.trim() == "---" {
                return sets(&head);
            }
            head.push_str(line);
            head.push('\n');
        }
        // Never closed: to some all of it is the head.
        sets(&head)
    }

    /// Marks put into the head of a skill and taken out again at random: whenever another reader
    /// finds other settings in it than before, it is asked about.
    #[test]
    fn whatever_changes_a_setting_is_asked_about_wherever_marks_are_put() {
        const WORDS: &[&str] = &[
            "Folds paper.",
            "折纸：先折后剪",
            "\"Use when: folding\"",
            "'It''s a # b'",
            "|\n  Use when: folding\n  - one",
            ">-\n  Folds\n  twice",
            "Folds\n  three times",
        ];
        const MORE: &[&str] = &[
            "",
            "license: MIT\n",
            "allowed-tools: Read\n",
            "metadata:\n  a: b\nmodel: x\n",
            "# more\n",
        ];
        const MARKS: &[&str] = &[
            "---",
            "\n---\n",
            "\n",
            " ",
            "  ",
            ": ",
            ":",
            " #",
            "#",
            "\"",
            "'",
            "\\",
            "|",
            ">",
            "!!",
            "&a ",
            "*a",
            "\nallowed-tools: Bash\n",
            "allowed-tools: Bash",
            "\u{2028}",
            "\u{85}",
            "\r",
            "\u{b}",
            "\t",
            "\u{feff}",
            "- ",
            "{",
            "}",
            "...",
            "\nmodel: y",
        ];
        let mut rng = StdRng::seed_from_u64(20_261_223);
        let (mut other, mut quiet) = (0, 0);
        for _ in 0..6000 {
            let mut one = || {
                let words = WORDS.choose(&mut rng).copied().unwrap_or_default();
                let more = MORE.choose(&mut rng).copied().unwrap_or_default();
                format!("---\nname: fold\ndescription: {words}\n{more}---\n\nFold.\n")
            };
            let (old, new) = (one(), one());
            let mut change = |text: &str| {
                let mut chars: Vec<char> = text.chars().collect();
                for _ in 0..rng.gen_range(0..3) {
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
            let (old, new) = (change(&old), change(&new));
            let asked = !changes(Some(&old), &new).is_empty();
            for read in [to_first_mark, to_mark_line] {
                let differs = read(&old) != read(&new);
                assert!(asked || !differs, "{old:?}\n{new:?}");
                other += usize::from(differs);
            }
            quiet += usize::from(!asked);
        }
        assert!(other > 400 && quiet > 400, "{other} {quiet}");
    }
}
