//! The head of a `SKILL.md`: the name and the description between two `---` lines. Agents put
//! up with heads YAML refuses; the library does not, and says which line is in the way.
use serde::{Deserialize, Serialize};

/// Why a head cannot be used. Never quotes it: an encrypted skill has one too.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BadHead {
    /// 1-based line of the file, where there is one to name.
    pub line: Option<usize>,
    pub problem: Problem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    /// The description has to be in quotes, and with them the head can be read ([`quoted`]).
    Unquoted,
    /// Not YAML in some other way.
    Syntax,
    /// The file does not start with a head, or the head never ends.
    NoHead,
    NoName,
    NoDescription,
}

impl BadHead {
    pub fn words(&self) -> String {
        let at = match self.line {
            Some(line) => format!("SKILL.md 第 {line} 行"),
            None => "SKILL.md 的开头".into(),
        };
        let why = match self.problem {
            Problem::Unquoted => {
                "读不了：说明里有要加引号才能用的写法（多半是冒号后面有空格），给说明加上引号就行"
            }
            Problem::Syntax => "读不了，不合 YAML 的写法",
            Problem::NoHead => "不对：要用两行 --- 把名字和说明括起来",
            Problem::NoName => "缺少名字（name）",
            Problem::NoDescription => "缺少说明（description）",
        };
        format!("{at}{why}")
    }
}

/// `name` and `description`; both are required.
pub fn read(text: &str) -> Result<(String, String), BadHead> {
    parse(text).map_err(|bad| match quoted(text) {
        Some(fix) => BadHead {
            line: Some(fix.line),
            problem: Problem::Unquoted,
        },
        None => bad,
    })
}

fn parse(text: &str) -> Result<(String, String), BadHead> {
    let bad = |line, problem| BadHead { line, problem };
    let mut lines = text.lines();
    if lines.next() != Some("---") {
        return Err(bad(Some(1), Problem::NoHead));
    }
    let head: Vec<&str> = lines.by_ref().take_while(|line| *line != "---").collect();
    if text.lines().nth(head.len() + 1).is_none() {
        return Err(bad(Some(1), Problem::NoHead));
    }
    let fields: serde_yaml::Mapping = serde_yaml::from_str(&(head.join("\n") + "\n"))
        .map_err(|e| bad(e.location().map(|at| at.line() + 1), Problem::Syntax))?;
    let field = |key: &str, problem| {
        let line = || head.iter().position(|line| key_of(line) == Some(key));
        fields
            .get(key)
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(|| bad(line().map(|at| at + 2), problem))
    };
    let description = field("description", Problem::NoDescription)?;
    Ok((field("name", Problem::NoName)?, description))
}

fn key_of(line: &str) -> Option<&str> {
    line.split_once(':').map(|(key, _)| key)
}

/// A `SKILL.md` whose description got the quotes it needs. Nothing else in it is different.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quoted {
    /// 1-based line of the description.
    pub line: usize,
    pub before: String,
    pub after: String,
    pub text: String,
}

/// [`Quoted`] for a head that cannot be read only because its description has no quotes.
/// `None` where that is not what is wrong, and where the description is not on one line: how
/// an agent reads the rest of one then is anybody's guess.
pub fn quoted(text: &str) -> Option<Quoted> {
    if parse(text).is_ok() {
        return None;
    }
    let mut at = 0;
    for (number, whole) in text.split_inclusive('\n').enumerate() {
        let line = whole.trim_end_matches('\n').trim_end_matches('\r');
        if number > 0 && line == "---" {
            return None;
        }
        if number > 0 && key_of(line) == Some("description") {
            let value = line.split_once(':')?.1.trim();
            if value.is_empty() || value.starts_with(['"', '\'', '|', '>']) {
                return None;
            }
            // JSON strings are YAML strings.
            let after = format!("description: {}", serde_json::to_string(value).ok()?);
            let fixed = format!("{}{after}{}", &text[..at], &text[at + line.len()..]);
            let same = parse(&fixed).is_ok_and(|(_, description)| description == value);
            return same.then(|| Quoted {
                line: number + 1,
                before: line.to_owned(),
                after,
                text: fixed,
            });
        }
        at += whole.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> (Option<usize>, Problem) {
        let bad = read(text).unwrap_err();
        (bad.line, bad.problem)
    }

    #[test]
    fn a_description_that_only_lacks_quotes_is_told_and_fixed() {
        for (value, line_end) in [
            ("Use when: folding", "\n"),
            ("用于折纸: \"对折\" 或 C:\\纸 #1", "\n"),
            ("[draft] fold", "\r\n"),
            ("@crane and `fold`", "\n"),
            ("true", "\n"),
        ] {
            let text = [
                "---",
                "name: fold",
                &format!("description: {value}"),
                "---",
                "",
                "One: two",
                "",
            ]
            .join(line_end);
            assert_eq!(at(&text), (Some(3), Problem::Unquoted), "{value}");
            let fix = quoted(&text).unwrap();
            assert_eq!(fix.before, format!("description: {value}"));
            assert_eq!(
                read(&fix.text),
                Ok(("fold".into(), value.to_owned())),
                "{}",
                fix.text
            );
            assert_eq!(fix.text.replace(&fix.after, &fix.before), text);
        }
        let fine = "---\nname: fold\ndescription: Fold it\n---\n";
        assert!(read(fine).is_ok() && quoted(fine).is_none());
    }

    #[test]
    fn what_quotes_do_not_cure_is_told_by_its_line() {
        for (text, line, problem) in [
            ("Fold\n", Some(1), Problem::NoHead),
            (
                "---\nname: fold\ndescription: a\n",
                Some(1),
                Problem::NoHead,
            ),
            ("---\nname: fold\n---\n", None, Problem::NoDescription),
            (
                "---\nname: fold\ndescription:\n---\n",
                Some(3),
                Problem::NoDescription,
            ),
            (
                "---\nname: 7\ndescription: a\n---\n",
                Some(2),
                Problem::NoName,
            ),
            (
                "---\nname: fold\ndescription: \"a\nx: b\n---\n",
                Some(3),
                Problem::Syntax,
            ),
            (
                "---\nname: fold\ndescription: a: b\n  and more\n---\n",
                Some(3),
                Problem::Syntax,
            ),
            (
                "---\nname: fold\ndescription: a\nargument-hint: b: c\n---\n",
                Some(4),
                Problem::Syntax,
            ),
        ] {
            assert!(quoted(text).is_none(), "{text}");
            let (at, why) = at(text);
            assert_eq!(why, problem, "{text}");
            if text.contains('"') {
                assert!(at.is_some());
            } else {
                assert_eq!(at, line, "{text}");
            }
        }
    }
}
