//! Suspected-credential screen shared by every host path that could carry native bytes to an
//! adapter, a response, a diff or a log (review item 10). Batch 1 blocks instead of filtering:
//! `ScopedView::read` refuses files that match, and `authorize` redacts confirmation text.
//! The rules are deliberately simple token shapes; they find likely credentials, they do not
//! prove a file is clean. A5's commit and push scans may add rules on top of these.

/// One rule match: byte range and rule name. The name never contains matched bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Suspect {
    pub start: usize,
    pub end: usize,
    pub rule: &'static str,
}

fn token(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn bearer(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"._~+/=-".contains(&b)
}

/// Length of the run of bytes satisfying `ok` starting at `at`.
fn run(bytes: &[u8], at: usize, ok: impl Fn(u8) -> bool) -> usize {
    bytes[at.min(bytes.len())..]
        .iter()
        .take_while(|b| ok(**b))
        .count()
}

/// `(prefix, minimum body length, body byte class, rule)`.
type Shape = (&'static [u8], usize, fn(u8) -> bool, &'static str);

const SHAPES: &[Shape] = &[
    (b"ghp_", 36, |b| b.is_ascii_alphanumeric(), "github_token"),
    (b"gho_", 36, |b| b.is_ascii_alphanumeric(), "github_token"),
    (b"ghu_", 36, |b| b.is_ascii_alphanumeric(), "github_token"),
    (b"ghs_", 36, |b| b.is_ascii_alphanumeric(), "github_token"),
    (b"ghr_", 36, |b| b.is_ascii_alphanumeric(), "github_token"),
    (b"github_pat_", 22, token, "github_token"),
    (b"glpat-", 20, token, "gitlab_token"),
    (b"xoxa-", 10, token, "slack_token"),
    (b"xoxb-", 10, token, "slack_token"),
    (b"xoxp-", 10, token, "slack_token"),
    (b"xoxr-", 10, token, "slack_token"),
    (b"xoxs-", 10, token, "slack_token"),
    (b"sk-", 20, token, "api_key"),
    (b"AIza", 35, token, "google_api_key"),
    (b"npm_", 36, |b| b.is_ascii_alphanumeric(), "npm_token"),
    (
        b"AKIA",
        16,
        |b| b.is_ascii_uppercase() || b.is_ascii_digit(),
        "aws_access_key",
    ),
    (b"Bearer ", 20, bearer, "bearer_token"),
];

const PEM: &[u8] = b"-----BEGIN ";
const PEM_KEY: &[u8] = b"PRIVATE KEY-----";

/// Every suspected credential in `bytes`, in order, non-overlapping.
pub fn suspects(bytes: &[u8]) -> Vec<Suspect> {
    let mut found = Vec::new();
    let mut i = 0;
    'scan: while i < bytes.len() {
        let boundary = i == 0 || !token(bytes[i - 1]);
        if boundary && bytes[i..].starts_with(PEM) {
            let window = &bytes[i..bytes.len().min(i + PEM.len() + 40)];
            if window.windows(PEM_KEY.len()).any(|w| w == PEM_KEY) {
                let end = bytes[i..]
                    .windows(b"-----END".len())
                    .position(|w| w == b"-----END")
                    .map_or(bytes.len(), |p| i + p);
                found.push(Suspect {
                    start: i,
                    end,
                    rule: "private_key",
                });
                i = end.max(i + 1);
                continue;
            }
        }
        if boundary {
            for (prefix, min, ok, rule) in SHAPES {
                if bytes[i..].starts_with(prefix) {
                    let body = run(bytes, i + prefix.len(), ok);
                    if body >= *min {
                        let end = i + prefix.len() + body;
                        found.push(Suspect {
                            start: i,
                            end,
                            rule,
                        });
                        i = end;
                        continue 'scan;
                    }
                }
            }
        }
        i += 1;
    }
    found
}

/// First suspected credential, if any.
pub fn suspect(bytes: &[u8]) -> Option<Suspect> {
    suspects(bytes).into_iter().next()
}

/// `text` with every suspected credential replaced by `[redacted]`.
pub fn redact(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for s in suspects(bytes) {
        // Matches start and end on ASCII bytes, so both ends are char boundaries.
        out.push_str(&text[last..s.start]);
        out.push_str("[redacted]");
        last = s.end;
    }
    out.push_str(&text[last..]);
    out
}
