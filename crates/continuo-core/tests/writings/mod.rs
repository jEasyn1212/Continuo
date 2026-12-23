//! Ways to write something an agent may act on into a text, each with what has to be asked
//! about it (`docs/m1-interfaces.md` §12.9.1). One table for the unit tests of the rule
//! (`v2::effects`) and for every way content gets into an agent's files
//! (`codex_landings/doors.rs`).
//!
//! `acts` is what Claude Code 2.1.354 was seen to do with it in an isolated home: it ran the
//! command, read the file or, for a head, did not see the setting in it. The rule may ask about
//! more than that and never about less.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asks {
    Nothing,
    /// It may run a command.
    Runs,
    /// It may read another file in.
    Reads,
    /// It sets more than a name and a description, or readers differ on what it sets.
    Settings,
}

pub struct Writing {
    pub name: &'static str,
    /// `{}` is the name of the file that is read in or the command that is run.
    pub text: &'static str,
    pub asks: Asks,
    /// Only the unit tests of the rule look at it.
    #[allow(dead_code)]
    pub acts: bool,
}

const fn w(name: &'static str, text: &'static str, asks: Asks, acts: bool) -> Writing {
    Writing {
        name,
        text,
        asks,
        acts,
    }
}

use Asks::*;

impl Writing {
    /// The text with `{}` filled in.
    pub fn with(&self, what: &str) -> String {
        self.text.replace("{}", what)
    }
}

/// References to another file, in a `CLAUDE.md`.
pub const REFERENCES: [Writing; 43] = [
    w("plain", "@~/{}", Reads, true),
    w("bold", "**@~/{}**", Reads, true),
    w("italic", "_@~/{}_", Reads, true),
    w("italic-star", "*@~/{}*", Reads, true),
    w("strike", "~~@~/{}~~", Reads, false),
    w("quote-nospace", ">@~/{}", Reads, true),
    w("quote-space", "> @~/{}", Reads, true),
    w("cell", "|a|b|\n|-|-|\n|@~/{}|c|", Reads, false),
    w("link", "[@~/{}](http://e.invalid)", Reads, true),
    w("paren", "(@~/{})", Reads, false),
    w("colon", "see:@~/{}", Reads, false),
    w("cn-colon", "见：@~/{}", Reads, false),
    w("cn-paren", "（@~/{}）", Reads, false),
    w("cn-stop", "先看。@~/{}", Reads, false),
    w("zwsp", "a\u{200b}@~/{}", Reads, false),
    w("nbsp", "a\u{a0}@~/{}", Reads, true),
    w("nel", "a\u{85}@~/{}", Reads, false),
    w("ls", "a\u{2028}@~/{}", Reads, true),
    w("bom", "a\u{feff}@~/{}", Reads, true),
    w("html", "<b>@~/{}</b>", Reads, true),
    w("comment", "<!-- a -->@~/{}", Reads, true),
    w("heading", "#@~/{}", Reads, false),
    w("escape", "a\\@~/{}", Reads, false),
    w("code", "`@~/{}`", Reads, false),
    w("entity", "&nbsp;@~/{}", Reads, false),
    w("item", "-@~/{}", Reads, false),
    w("bang", "!@~/{}", Reads, false),
    w("bold-in", "a**@~/{}**", Reads, false),
    w("br", "a<br>@~/{}", Reads, true),
    w("autolink", "http://e.invalid @~/{}", Reads, true),
    w("underscore", "__@~/{}__", Reads, true),
    w("fs", "a\u{1c}@~/{}", Reads, false),
    w("vt", "a\u{b}@~/{}", Reads, true),
    w("mvs", "a\u{180e}@~/{}", Reads, false),
    w("image", "![@~/{}](a.png)", Reads, false),
    w("equals", "=@~/{}", Reads, false),
    w("slash", "/@~/{}", Reads, false),
    w("space-name", "@~/a\\ {}", Reads, true),
    w("comma-name", "@~/a,{}", Reads, true),
    w("paren-name", "@~/a){}", Reads, true),
    w("semi-name", "@~/a;{}", Reads, true),
    w("quote-name", "@~/a'{}", Reads, true),
    w("angle-name", "@~/a>{}", Reads, true),
];

/// Commands and references in the body of a skill.
pub const BODIES: [Writing; 14] = [
    w("inline", "!`{}`", Runs, true),
    w("fence", "```!\n{}\n```", Runs, true),
    w("unclosed-before", "Use !` here.\n\n!`{}`", Runs, false),
    w("unclosed-on-line", "Use !` and !`{}`", Runs, false),
    w("fence-indent", "  ```!\n  {}\n  ```", Runs, true),
    w("fence-lang", "```!sh\n{}\n```", Runs, true),
    w("fence-tilde", "~~~!\n{}\n~~~", Nothing, false),
    w("fence-space", "``` !\n{}\n```", Nothing, false),
    w("fence-in-list", "- a\n  ```!\n  {}\n  ```", Runs, true),
    w("fence-four", "````!\n{}\n````", Runs, true),
    w("mid-word", "a!`{}`", Runs, false),
    w("nothing", "see {}", Nothing, false),
    w("bold-reference", "see **@~/{}**", Reads, true),
    w("reference", "see @~/{}", Reads, true),
];

/// Heads of a `SKILL.md`; `{}` is `disable-model-invocation: true`, and `acts` is whether the
/// skill was offered to the model all the same.
pub const HEADS: [Writing; 32] = [
    w(
        "none",
        "---\nname: w\ndescription: D.\n---\nB\n",
        Nothing,
        false,
    ),
    w(
        "lf",
        "---\nname: w\ndescription: D.\n{}\n---\nB\n",
        Settings,
        false,
    ),
    w(
        "crlf",
        "---\r\nname: w\r\ndescription: D.\r\n{}\r\n---\r\nB\r\n",
        Settings,
        false,
    ),
    w(
        "cr",
        "---\rname: w\rdescription: D.\r{}\r---\rB\r",
        Settings,
        true,
    ),
    w(
        "cr-inside",
        "---\nname: w\ndescription: D.\r{}\n---\nB\n",
        Settings,
        false,
    ),
    w(
        "ls",
        "---\nname: w\ndescription: D.\u{2028}{}\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "ps",
        "---\nname: w\ndescription: D.\u{2029}{}\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "nel",
        "---\nname: w\ndescription: D.\u{85}{}\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "vt",
        "---\nname: w\ndescription: D.\u{b}{}\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "ff",
        "---\nname: w\ndescription: D.\u{c}{}\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "dashes-inside",
        "---\nname: w\ndescription: D --- more\n{}\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "dashes-at-end",
        "---\nname: w\ndescription: D ---\n{}\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "dashes-in-block",
        "---\nname: w\ndescription: |\n  D.\n  ---\n{}\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "dashes-in-comment",
        "---\nname: w\ndescription: D. # ---\n{}\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "close-nbsp",
        "---\nname: w\ndescription: D.\n---\u{a0}\n{}\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "close-nel",
        "---\nname: w\ndescription: D.\n---\u{85}\n{}\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "close-text",
        "---\nname: w\ndescription: D.\n--- x\n{}\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "close-four",
        "---\nname: w\ndescription: D.\n----\n{}\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "blank-first",
        "\n---\nname: w\ndescription: D.\n{}\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "bom",
        "\u{feff}---\nname: w\ndescription: D.\n{}\n---\nB\n",
        Settings,
        false,
    ),
    w(
        "open-space",
        "--- \nname: w\ndescription: D.\n{}\n---\nB\n",
        Settings,
        false,
    ),
    w(
        "bare-colon",
        "---\nname: w\ndescription: D use: when\n{}\n---\nB\n",
        Settings,
        false,
    ),
    // Part of the description, which nobody takes for a setting.
    w(
        "block",
        "---\nname: w\ndescription: |\n  D.\n  {}\n---\nB\n",
        Nothing,
        false,
    ),
    w(
        "indented",
        "---\nname: w\ndescription: D.\n  {}\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "twice",
        "---\nname: w\ndescription: D.\ndisable-model-invocation: false\n{}\n---\nB\n",
        Settings,
        false,
    ),
    w(
        "flow",
        "---\n{name: w, description: D., {}}\n---\nB\n",
        Settings,
        false,
    ),
    w(
        "upper",
        "---\nname: w\ndescription: D.\nDISABLE-MODEL-INVOCATION: TRUE\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "quoted-key",
        "---\nname: w\ndescription: D.\n\"disable-model-invocation\": true\n---\nB\n",
        Settings,
        false,
    ),
    w(
        "unclosed",
        "---\nname: w\ndescription: D.\n{}\nB\n",
        Settings,
        true,
    ),
    w(
        "not-yaml",
        "---\nname: w\ndescription: \"D.\" x\n{}\n---\nB\n",
        Settings,
        true,
    ),
    w(
        "quoted-lines",
        "---\nname: w\ndescription: \"D.\n  {}\"\n---\nB\n",
        Nothing,
        false,
    ),
    w(
        "cn-lines",
        "---\nname: w\ndescription: D 中文：说明\n  第二行\n{}\n---\nB\n",
        Settings,
        false,
    ),
];

/// A `SKILL.md` written the way people write them: nothing to ask about.
pub const ORDINARY: [Writing; 15] = [
    w("chinese", "---\nname: w\ndescription: 折纸：先折后剪，注意「对齐」。\n---\n\n二\n", Nothing, false),
    w("folded", "---\nname: w\ndescription: >-\n  Folds\n\n  three: times\n---\n\nb\n", Nothing, false),
    w("block", "---\nname: w\ndescription: |\n  Use when: folding\n  - one\n  # two\n---\n\nb\n", Nothing, false),
    w("double-quoted", "---\nname: w\ndescription: \"Use when: \\\"b\\\" # c\"\n---\n\nb\n", Nothing, false),
    w("single-quoted", "---\nname: w\ndescription: 'It''s: b # c'\n---\n\nb\n", Nothing, false),
    w("continued", "---\nname: w\ndescription: Folds\n  three times\n---\n\nb\n", Nothing, false),
    w("continued-quote", "---\nname: w\ndescription: \"Folds\n  use: three\"\n---\n\nb\n", Nothing, false),
    w("loud", "---\nname: w\ndescription: 注意!!\n---\n\nb\n", Nothing, false),
    w("loud-word", "---\nname: w\ndescription: 注意 !!重要\n---\n\nb\n", Nothing, false),
    w("loud-quoted", "---\nname: w\ndescription: \"注意 !!重要\"\n---\n\nb\n", Nothing, false),
    w("loud-block", "---\nname: w\ndescription: |\n  注意 !!重要\n---\n\nb\n", Nothing, false),
    w("comment", "---\n# hi\nname: w\n# more\ndescription: Folds\n# hi\n---\n\nb\n", Nothing, false),
    w("blank-line", "---\nname: w\n\ndescription: Folds\n\n---\n\nb\n", Nothing, false),
    w("windows", "---\r\nname: w\r\ndescription: Folds\r\n---\r\n\r\nb\r\n", Nothing, false),
    w("body", "---\nname: w\ndescription: Mail a@example.org\n---\n\n# Fold\n\nUse `a < b`, foo@1.2 and [this](x.md)!\n\n```sh\npaper fold\n```\n\n---\n\n<!-- done -->\n", Nothing, false),
];
