//! Values that are like other text in the same file: a part of another connection's, or a word
//! like any other.
use super::{
    known::renew,
    taken_back::{row, says},
    *,
};

const SHORT: &str = "made-up-4711";
const LONG: &str = "user:made-up-4711-and-more";

fn lines(text: &str, value: &str) -> Vec<usize> {
    let all = text.lines().enumerate();
    all.filter_map(|(n, l)| l.contains(value).then_some(n + 1))
        .collect()
}

/// The value of `small` stands inside the one of `large` too. That line is not one to delete:
/// `large` is taken back first.
fn inside(small: &str, large: &str) {
    let desk = Desk::new();
    renew(&desk, small, SHORT);
    renew(&desk, large, LONG);
    for entry in [small, large] {
        desk.release("codex/work", entry);
    }
    let whole = desk.text(CONFIG);
    let theirs = lines(&whole, LONG);
    assert_eq!((theirs.len(), lines(&whole, SHORT).len()), (1, 2));
    let there = format!("第 {} 行", theirs[0]);
    let first = format!("先收回「{large}」");
    let revoke = |entry: &str| {
        let params = json!({"target": "codex/work", "id": desk.secret(entry), "entry": entry});
        desk.call("secret.revoke", params)
    };
    let e = revoke(small).unwrap_err();
    says(&e.message, &[CONFIG, &there, "不要删", &first]);
    assert!(!e.message.contains("那一份删掉"), "{e}");
    assert_eq!(desk.text(CONFIG), whole);

    // The same to somebody who edited the connection.
    let edited = whole.replace("press.paper.invalid", "x.paper.invalid");
    fs::write(desk.d.home.join(CONFIG), &edited).unwrap();
    if small == "press" {
        let (_, said) = row(&desk, "codex/work", small);
        says(&said, &[&there, "不要删", &first]);
    }
    fs::write(desk.d.home.join(CONFIG), &whole).unwrap();

    revoke(large).unwrap();
    assert_eq!(lines(&desk.text(CONFIG), SHORT).len(), 1);
    revoke(small).unwrap();
    assert!(!desk.text(CONFIG).contains(SHORT));
    desk.settled(&["codex/work"]);
}

#[test]
fn a_value_inside_the_one_of_another_connection_waits_for_it() {
    inside("press", "fold");
    inside("fold", "press");
}

/// Once released it could not be told from other text: the person is told to take another one.
#[test]
fn a_value_that_is_too_short_or_too_common_is_not_released() {
    let desk = Desk::new();
    let words = [
        ("press", "a"),
        ("press", "press"),
        ("press", "Authorization"),
        ("fold", "PAPER_TOKEN"),
        ("fold", "mcp"),
    ];
    for (entry, value) in words {
        renew(&desk, entry, value);
        let before = desk.files();
        let e = desk.grant("codex/work", entry).expect_err(value);
        assert_eq!(e.code, "blocked", "{value}: {e}");
        says(&e.message, &[entry, CONFIG, "太短或太常见", "换一个密钥"]);
        assert_eq!(e.details.unwrap()["reason"], "secret_too_common");
        assert_eq!(desk.files(), before, "{value}");
    }
    renew(&desk, "press", SHORT);
    desk.release("codex/work", "press");
    assert!(desk.text(CONFIG).contains(SHORT));
}
