//! A value that is a word like any other.
use super::{known::renew, taken_back::says, *};

const SHORT: &str = "made-up-4711";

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
