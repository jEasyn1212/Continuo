//! Every place a value stands in the text of an agent's file: a connection, another setting, a
//! comment, whoever put it there. The text itself is searched, with its escapes undone, so
//! nothing that is written there is missed for the way it is read. A value somebody cut in two
//! is not found.
use super::*;
use crate::v2::contract::StructFormat;
use std::ops::Range;
use zeroize::Zeroizing;

/// The setting a value stands in: where it is, and whether the value is (in) its name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Key {
    pub at: String,
    pub name: bool,
}

impl Key {
    /// This is the member at `pointer`, or in it.
    pub fn within(&self, pointer: &str) -> bool {
        let rest = self.at.strip_prefix(pointer);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Spot {
    /// Counted from 1, as the person's editor does.
    pub line: usize,
    /// What of the text it covers.
    pub range: Range<usize>,
    /// The settings that say it when the file is read. None: a comment, a setting another one
    /// of the same name hides, or a file nobody can read.
    pub keys: BTreeSet<Key>,
}

impl Spot {
    /// Read as part of the member at `pointer`, and of nothing else.
    pub fn within(&self, pointer: &str) -> bool {
        !self.keys.is_empty() && self.keys.iter().all(|key| key.within(pointer))
    }
}

/// Every place `value` stands in `text`, in order.
pub(super) fn spots(format: StructFormat, text: &str, value: &str) -> Vec<Spot> {
    let ranges = ranges(format, text, value);
    let keys = keys(format, text, &ranges);
    let line = |at: usize| text[..at].matches('\n').count() + 1;
    let spots = ranges.into_iter().zip(keys);
    spots
        .map(|(range, keys)| Spot {
            line: line(range.start),
            range,
            keys,
        })
        .collect()
}

/// `text` with `put(n)` in the place of the n-th of `ranges`, which are in order.
pub(super) fn replaced(
    text: &str,
    ranges: &[Range<usize>],
    put: impl Fn(usize) -> String,
) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(text.len()));
    let mut from = 0;
    for (n, range) in ranges.iter().enumerate() {
        out.push_str(&text[from..range.start]);
        out.push_str(&put(n));
        from = range.end;
    }
    out.push_str(&text[from..]);
    out
}

/// The text as somebody reads it.
struct Read {
    bytes: Zeroizing<Vec<u8>>,
    /// The pieces that are spelled another way: where they are here, and in the file.
    pieces: Vec<(Range<usize>, Range<usize>)>,
}

impl Read {
    /// What of the file `range` comes from.
    fn origin(&self, range: Range<usize>) -> Range<usize> {
        let piece = |at: usize| {
            let next = self.pieces.partition_point(|(here, _)| here.start <= at);
            next.checked_sub(1).map(|n| &self.pieces[n])
        };
        let start = |at: usize| match piece(at) {
            Some((here, there)) if at < here.end => there.start,
            Some((here, there)) => there.end + (at - here.end),
            None => at,
        };
        let last = range.end - 1;
        let end = match piece(last) {
            Some((here, there)) if last < here.end => there.end,
            _ => start(last) + 1,
        };
        start(range.start)..end
    }
}

/// How a piece of text may be spelled.
#[derive(Clone, Copy, PartialEq)]
enum Spelling {
    Plain,
    /// `\u0061`, a line that goes on after `\`, or a string over several lines.
    Escaped,
    /// The same in a comment: every line has the mark of one in front.
    Comment,
    /// The same in an address: `%61`.
    Address,
    /// `''` in a YAML string.
    Quoted,
}

fn read(text: &str, how: Spelling) -> Read {
    let mut out = Read {
        bytes: Zeroizing::new(Vec::with_capacity(text.len())),
        pieces: Vec::new(),
    };
    let mut at = 0;
    let comment = how == Spelling::Comment;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let piece = match how {
            Spelling::Plain => None,
            Spelling::Quoted => rest.starts_with("''").then(|| (b"'".to_vec(), 2)),
            _ if c == '\\' => escape(rest, comment),
            Spelling::Address if c == '%' => percent(rest),
            // A string that goes on in the next line has a space there.
            _ => turn(rest, comment).map(|len| (b" ".to_vec(), len)),
        };
        let Some((bytes, len)) = piece else {
            out.bytes.extend(&rest.as_bytes()[..c.len_utf8()]);
            at += c.len_utf8();
            continue;
        };
        let from = out.bytes.len();
        out.bytes.extend(bytes);
        out.pieces.push((from..out.bytes.len(), at..at + len));
        at += len;
    }
    out
}

/// How far it is to where the text goes on, when that is in another line; the marks of a
/// `comment` in front of it are no part of it.
fn turn(text: &str, comment: bool) -> Option<usize> {
    let rest = text.trim_start();
    if !text[..text.len() - rest.len()].contains('\n') {
        return None;
    }
    let mark = |c: char| comment && (c == '#' || c.is_whitespace());
    Some(text.len() - rest.trim_start_matches(mark).len())
}

/// What an escape at the start of `text` stands for, and how long it is.
fn escape(text: &str, comment: bool) -> Option<(Vec<u8>, usize)> {
    let mark = text[1..].chars().next()?;
    let hex = |at: usize, len: usize| {
        let digits = text.get(at..at + len)?;
        let all = digits.bytes().all(|b| b.is_ascii_hexdigit());
        all.then(|| u32::from_str_radix(digits, 16).ok()).flatten()
    };
    let (code, len) = match mark {
        'x' => (hex(2, 2)?, 4),
        'U' => (hex(2, 8)?, 10),
        'u' => match hex(2, 4)? {
            high @ 0xd800..=0xdbff if text.get(6..8) == Some("\\u") => {
                let low = hex(8, 4).filter(|low| (0xdc00..0xe000).contains(low))?;
                (0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00), 12)
            }
            code => (code, 6),
        },
        c if c.is_whitespace() => {
            // The line goes on where the next word starts.
            if let Some(len) = turn(&text[1..], comment) {
                return Some((Vec::new(), 1 + len));
            }
            (c.into(), 1 + c.len_utf8())
        }
        '0' => (0, 2),
        'a' => (7, 2),
        'b' => (8, 2),
        't' => (9, 2),
        'n' => (10, 2),
        'v' => (11, 2),
        'f' => (12, 2),
        'r' => (13, 2),
        'e' => (27, 2),
        '_' => (0xa0, 2),
        c @ ('"' | '\\' | '/' | '\'') => (c.into(), 2),
        _ => return None,
    };
    Some((char::from_u32(code)?.to_string().into_bytes(), len))
}

fn percent(text: &str) -> Option<(Vec<u8>, usize)> {
    let digits = text.get(1..3)?;
    let all = digits.bytes().all(|b| b.is_ascii_hexdigit());
    let byte = all.then(|| u8::from_str_radix(digits, 16).ok()).flatten()?;
    Some((vec![byte], 3))
}

/// The spellings `value` itself may have: as it is, and what it is in an address or out of one.
fn forms(value: &str) -> BTreeSet<Vec<u8>> {
    let plain = |plus: bool| {
        let text = match plus {
            true => value.replace('+', " "),
            false => value.to_owned(),
        };
        let mut read = read(&text, Spelling::Address);
        std::mem::take(&mut *read.bytes)
    };
    let mut out = BTreeSet::from([value.as_bytes().to_vec(), value.replace(' ', "+").into()]);
    if value.contains(['%', '+']) {
        out.extend([plain(false), plain(true)]);
    }
    out.retain(|form| !form.is_empty());
    out
}

fn ranges(format: StructFormat, text: &str, value: &str) -> Vec<Range<usize>> {
    let mut ways = vec![Spelling::Plain, Spelling::Escaped, Spelling::Address];
    if format == StructFormat::Yaml {
        ways.push(Spelling::Quoted);
    }
    if format != StructFormat::Json {
        ways.push(Spelling::Comment);
    }
    let forms = Zeroizing::new(forms(value).into_iter().collect::<Vec<_>>());
    let mut found: Vec<Range<usize>> = Vec::new();
    for how in ways {
        let read = read(text, how);
        for form in forms.iter() {
            let mut at = 0;
            let next = |at: usize| read.bytes[at..].iter().position(|b| *b == form[0]);
            while let Some(skip) = next(at) {
                at += skip;
                match read.bytes[at..].starts_with(form) {
                    true => {
                        found.push(read.origin(at..at + form.len()));
                        at += form.len();
                    }
                    false => at += 1,
                }
            }
        }
    }
    // One place that is found in two ways is one place.
    found.sort_by_key(|range| (range.start, range.end));
    let mut out: Vec<Range<usize>> = Vec::new();
    for range in found {
        match out.last_mut().filter(|last| range.start < last.end) {
            Some(last) => last.end = last.end.max(range.end),
            None => out.push(range),
        }
    }
    out
}

/// More places than this in a file nobody can read as a whole are not looked at one by one.
const EACH: usize = 50;

/// The settings each of `ranges` is read as. A mark in its place says so: whatever has the mark
/// when the file is read had the value.
fn keys(format: StructFormat, text: &str, ranges: &[Range<usize>]) -> Vec<BTreeSet<Key>> {
    let mut out = vec![BTreeSet::new(); ranges.len()];
    if ranges.is_empty() {
        return out;
    }
    let mut prefix = "continuomark".to_owned();
    while text.contains(&prefix) {
        prefix.push('q');
    }
    let mark = |n: usize| format!("{prefix}{n}z");
    let marked = |which: &[usize]| {
        let ranges: Vec<_> = which.iter().map(|n| ranges[*n].clone()).collect();
        let text = replaced(text, &ranges, |n| mark(which[n]));
        let doc = transforms::structured::parse_document(format, Some(&text));
        doc.ok().map(private::Json)
    };
    let mut note = |doc: &Value| {
        walk(doc, &mut Vec::new(), &mut |at, text, name| {
            for (n, keys) in out.iter_mut().enumerate() {
                if text.contains(&mark(n)) {
                    // The name of a setting is no part of what is told or compared.
                    let parts = at.iter().map(|part| match part.contains(&prefix) {
                        true => "\u{0}",
                        false => part.as_str(),
                    });
                    let parts: Vec<&str> = parts.collect();
                    let at = transforms::structured::encode_pointer(parts);
                    keys.insert(Key { at, name });
                }
            }
        });
    };
    let all: Vec<usize> = (0..ranges.len()).collect();
    if let Some(doc) = marked(&all) {
        note(&doc.0);
    } else if ranges.len() <= EACH {
        for n in all {
            if let Some(doc) = marked(&[n]) {
                note(&doc.0);
            }
        }
    }
    out
}

/// Every text in `node` with the path to it, names of settings too.
fn walk(node: &Value, at: &mut Vec<String>, each: &mut dyn FnMut(&[String], &str, bool)) {
    match node {
        Value::String(text) => each(at, text, false),
        Value::Array(items) => {
            for (n, item) in items.iter().enumerate() {
                at.push(n.to_string());
                walk(item, at, each);
                at.pop();
            }
        }
        Value::Object(map) => {
            for (name, value) in map {
                at.push(name.clone());
                each(at, name, true);
                walk(value, at, each);
                at.pop();
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(format: StructFormat, text: &str, value: &str) -> Vec<(usize, String)> {
        let say = |spot: Spot| {
            let keys = spot.keys.iter().map(|k| match k.name {
                true => format!("{}!", k.at),
                false => k.at.clone(),
            });
            (spot.line, keys.collect::<Vec<_>>().join(" "))
        };
        spots(format, text, value).into_iter().map(say).collect()
    }

    fn found(all: &[(usize, &str)]) -> Vec<(usize, String)> {
        all.iter().map(|(n, key)| (*n, (*key).to_owned())).collect()
    }

    #[test]
    fn a_value_is_found_wherever_it_stands() {
        let toml = "# tok\nown = 'tok'\n[m.press]\nurl = \"https://a/?t=tok\"\nargs = [\"-t\", \"x tok y\"]\n[m.press.\"tok\"]\nk = 1\n";
        let all = [
            (1, ""),
            (2, "/own"),
            (4, "/m/press/url"),
            (5, "/m/press/args/1"),
            (6, "/m/press/\0!"),
        ];
        assert_eq!(at(StructFormat::Toml, toml, "tok"), found(&all));
        // A file nobody can read says it all the same.
        let torn = format!("{toml}[oops\n");
        let lines = [1, 2, 4, 5, 6].map(|n| (n, String::new()));
        assert_eq!(at(StructFormat::Toml, &torn, "tok"), lines);
        // The one of two that is hidden is there too.
        let json = "{\"a\": \"tok\",\n \"a\": \"tok\"}";
        let all = found(&[(1, ""), (2, "/a")]);
        assert_eq!(at(StructFormat::Json, json, "tok"), all);
        let yaml = "a: &t tok\nb: *t\nc: 1\n";
        assert_eq!(at(StructFormat::Yaml, yaml, "tok"), found(&[(1, "/a /b")]));
        assert!(at(StructFormat::Toml, toml, "tak").is_empty());
    }

    #[test]
    fn a_value_is_found_however_it_is_spelled() {
        let one = |format, text: &str, value: &str, key: &str| {
            assert_eq!(at(format, text, value), found(&[(1, key)]), "{text}");
        };
        let toml = StructFormat::Toml;
        one(toml, "a = \"Bearer t\\u006fk\"", "tok", "/a");
        one(toml, "# a = \"t\\U0000006fk\"", "tok", "");
        one(toml, "a = \"\"\"to\\\n   k\"\"\"", "tok", "/a");
        one(toml, "a = \"x\\\\y\\\"z\"", "x\\y\"z", "/a");
        one(toml, "a = 'x\\ny'", "x\\ny", "/a");
        one(toml, "a = \"https://a/?t=t%6Fk\"", "tok", "/a");
        // Moved out of an address, and into one.
        one(toml, "a = \"b+c/d\"", "b%2Bc%2Fd", "/a");
        one(toml, "a = \"https://a/?t=b%2bc%2Fd\"", "b+c/d", "/a");
        one(toml, "a = \"https://a/?t=b+c\"", "b c", "/a");
        one(toml, "a = \"b c!\"", "b+c%21", "/a");
        let json = StructFormat::Json;
        one(json, "{\"a\": \"t\\u006Fk\"}", "tok", "/a");
        one(json, "{\"a\": \"\\ud83d\\ude00k\"}", "😀k", "/a");
        let yaml = StructFormat::Yaml;
        one(yaml, "a: 'it''s'", "it's", "/a");
        one(yaml, "a: \"b\n  c\"", "b c", "/a");
        one(yaml, "a: \"t\\x6fk\"", "tok", "/a");
        // A line that goes on, and all of it in a comment later.
        one(toml, "# a = \"\"\"to\\\n#    k\"\"\"", "tok", "");
        one(yaml, "b: 1 # a: \"to\\\n    #  k\"", "tok", "");
        one(yaml, "# a: \"b\n#   c\"", "b c", "");
        assert!(at(json, "\"to\\\n#k\"", "tok").is_empty());
        // Escapes that are none, at the end and in the middle of a character.
        for text in ["a = '\\", "a = '\\u00é", "a = '%", "a = '%é", "\\ud83d"] {
            assert!(at(toml, text, "tok").is_empty());
        }
    }
}
