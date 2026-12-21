//! Built-in effect detectors a manifest can name in `instructions.effects`. Each one recognizes
//! an agent behaviour in rendered text and reports it as an `EffectKind`. They over-report on
//! purpose: a false positive asks for confirmation, a false negative would auto-apply
//! something that runs or pulls in other files. Code spans and fences are scanned too.
use crate::v2::contract::EffectKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Detector {
    /// `` !`command` ``: Claude Code runs the command when the text loads.
    BangCommand,
    /// `@path` at the start of a word: Claude Code pulls in another file.
    AtImport,
}

/// One finding: what kind, and a short description without the matched command text.
pub(super) struct Finding {
    pub kind: EffectKind,
    pub detail: String,
}

impl Detector {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "bang_command" => Some(Detector::BangCommand),
            "at_import" => Some(Detector::AtImport),
            _ => None,
        }
    }

    /// At most one finding per detector and text, summarizing every match.
    pub fn scan(self, text: &str) -> Option<Finding> {
        match self {
            Detector::BangCommand => {
                let count = text.matches("!`").count();
                (count > 0).then(|| Finding {
                    kind: EffectKind::DynamicCommand,
                    // Command text may carry credentials, so only the count is reported.
                    detail: format!("{count} dynamic command(s) (!`…`) run when the text loads"),
                })
            }
            Detector::AtImport => {
                let found = at_imports(text);
                (!found.is_empty()).then(|| {
                    let shown: Vec<String> = found
                        .iter()
                        .take(3)
                        .map(|t| t.chars().take(80).collect())
                        .collect();
                    let more = if found.len() > 3 {
                        format!(" and {} more", found.len() - 3)
                    } else {
                        String::new()
                    };
                    Finding {
                        kind: EffectKind::ExternalReference,
                        detail: format!("imports other files: {}{more}", shown.join(", ")),
                    }
                })
            }
        }
    }
}

fn path_start(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '~' | '.' | '/' | '_' | '-' | '$' | '{')
}

fn token_end(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            ')' | ']' | '}' | '"' | '\'' | '`' | ',' | ';' | '<' | '>'
        )
}

/// `@token`s that start a word: at line start, after whitespace or after an opening bracket or
/// quote. E-mail addresses (`a@b`) do not start a word and are not reported.
fn at_imports(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut prev: Option<char> = None;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let word_start = prev.map_or(true, |p| {
            p.is_whitespace() || matches!(p, '(' | '[' | '{' | '"' | '\'' | '`' | '<')
        });
        if c == '@' && word_start {
            if let Some(&(_, next)) = chars.peek() {
                if path_start(next) {
                    let rest = &text[i + 1..];
                    let end = rest.find(token_end).unwrap_or(rest.len());
                    let token = format!("@{}", &rest[..end]);
                    if !found.contains(&token) {
                        found.push(token);
                    }
                }
            }
        }
        prev = Some(c);
    }
    found
}
