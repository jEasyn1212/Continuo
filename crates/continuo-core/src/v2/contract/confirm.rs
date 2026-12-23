//! Local confirmation bound to the actual plan (core-model 7.6, AGENTS.md).
//!
//! A confirmation is never a request parameter. `Service::call` prepares the real plan, builds a
//! `ConfirmationBinding` over the old content digest, target version, expanded operations and
//! scope, and asks the caller's `LocalConfirmer` about exactly that digest. Any change in those
//! inputs changes the digest, so an earlier approval becomes `confirmation_stale`. Callers
//! without a confirmer get `needs_local_confirmation` with the digest and summary.
//!
//! Review B M3: what the confirmation must prove comes from its effects
//! ([`Effects::assurance`]). Presence is the interface's own answer (`y` at the controlling
//! terminal, the App's native dialog). Owner adds macOS device-owner verification for this one
//! binding, run here after the interface approved, so no interface can leave it out
//! (`contract::owner`).
//!
//! Every line a request shows (summary, effect details, paths and entries) is redacted and
//! then made display-safe here (`contract::display`, recheck F1): names an agent can write
//! never reach a terminal, the App's dialog or the macOS prompt as control, direction or
//! invisible characters. Interfaces print only these lines.
//!
//! The summary and the effects say in plain words what happens, to whom, and where it comes
//! from. Digests, commits, fingerprints and full copies of long lines are in `details`: nobody
//! reads them at a glance, but a person who wants to compare them finds them in the same
//! dialog. [`ConfirmationRequest::text`] lays both out for the terminal and the App.
use super::{
    caller::{Caller, Decision},
    catalog::{self, Confirm},
    digest_json,
    display::{bounded, DETAIL_LIMIT, LINE_LIMIT},
    effects::{Assurance, Effect, Effects, Tier},
    error::Code,
    owner,
    redact::redact,
};
use crate::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmationBinding {
    pub method: String,
    /// Sorted target IDs, resource paths or entry IDs the plan touches.
    pub scope: Vec<String>,
    /// Digest of the current local content the plan was computed from
    /// (e.g. `Changeset` before-states, staging head, native bytes).
    pub before: String,
    /// Version the plan renders (e.g. `ResolvedTarget::digest()` or a commit ID).
    pub target_version: String,
    /// Digest of the expanded operations (e.g. `Changeset::digest()`).
    pub operations: String,
}

impl ConfirmationBinding {
    pub fn new(
        method: &str,
        mut scope: Vec<String>,
        before: impl Into<String>,
        target_version: impl Into<String>,
        operations: impl Into<String>,
    ) -> Self {
        scope.sort();
        scope.dedup();
        Self {
            method: method.into(),
            scope,
            before: before.into(),
            target_version: target_version.into(),
            operations: operations.into(),
        }
    }

    pub fn digest(&self) -> Result<String> {
        digest_json(self)
    }
}

/// What a confirmer is shown. Summary lines and effect details pass through `redact` first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmationRequest {
    pub method: String,
    /// What people call the operation (`catalog::title`).
    #[serde(default)]
    pub title: String,
    /// `ConfirmationBinding::digest()`.
    pub binding: String,
    /// What happens, in plain words: what is done, to which entries, targets and files, and
    /// where it comes from.
    pub summary: Vec<String>,
    /// What only matters when somebody checks it: digests, commits, fingerprints, complete
    /// settings, and in full every line too long for the summary or the effects.
    #[serde(default)]
    pub details: Vec<String>,
    pub effects: Effects,
    /// What the confirmation must prove, from `effects` alone.
    #[serde(default)]
    pub assurance: Assurance,
}

impl ConfirmationRequest {
    /// Short form of the binding digest (`3F9A-1C2E`) that the CLI, the App's dialog and the
    /// macOS verification all show, so the person can see they are about the same change.
    pub fn code(&self) -> String {
        short_code(&self.binding)
    }

    /// The `details` of `needs_local_confirmation`: what an interface needs to show the request
    /// and to ask for it, for every caller and every step of an operation.
    pub fn fields(&self) -> serde_json::Value {
        json!({
            "method": self.method,
            "title": self.title,
            "binding": self.binding,
            "code": self.code(),
            "assurance": self.assurance,
            "summary": self.summary,
            "details": self.details,
            "effects": self.effects,
        })
    }

    /// The request as text, the same in the terminal and in the App's dialog.
    pub fn text(&self) -> Text {
        let mut body = self.summary.clone();
        if !self.effects.is_empty() {
            if !body.is_empty() {
                body.push(String::new());
            }
            body.push("影响：".into());
            body.extend(self.effects.0.iter().map(|e| format!("· {}", describe(e))));
        }
        let mut details = self.details.clone();
        details.push(format!("绑定摘要 {}", self.binding));
        Text { body, details }
    }
}

/// A confirmation laid out for a person, one entry per line. Every line is display-safe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub body: Vec<String>,
    pub details: Vec<String>,
}

/// One effect as a line: its kind, what it is, and the entry and path when the words do not
/// name them already.
fn describe(effect: &Effect) -> String {
    let at: Vec<&str> = [&effect.entry, &effect.path]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .filter(|at| !effect.detail.contains(at))
        .collect();
    let at = match at.is_empty() {
        true => String::new(),
        false => format!("（{}）", at.join("，")),
    };
    format!("{}：{}{at}", effect.kind.label(), effect.detail)
}

/// The first eight hex digits of a binding digest, upper case, in two groups.
pub fn short_code(binding: &str) -> String {
    let head: String = binding
        .chars()
        .filter(char::is_ascii_hexdigit)
        .take(8)
        .collect::<String>()
        .to_ascii_uppercase();
    match head.len() {
        8 => format!("{}-{}", &head[..4], &head[4..]),
        _ => head,
    }
}

/// Proof that the person approved one binding. Only `authorize` can create it, and it is not
/// `Clone`: `Service::call` hands it to that one commit, which consumes it. Every confirmation
/// is a new `authorize` call (and, for the device owner, a new macOS verification).
#[derive(Debug, PartialEq, Eq)]
pub struct Confirmation {
    binding: String,
}

impl Confirmation {
    pub fn binding(&self) -> &str {
        &self.binding
    }
}

/// Lines as a confirmation shows them: credentials redacted, then display-safe. A line that is
/// too long is cut where it stands and says so; the whole of it joins the details.
struct Shown(Vec<String>);

impl Shown {
    const CUT: &'static str = "（太长，全文见详情）";

    fn line(&mut self, line: &str) -> String {
        let line = redact(line);
        let whole = bounded(&line, DETAIL_LIMIT);
        if whole.chars().count() <= LINE_LIMIT {
            return whole;
        }
        if !self.0.contains(&whole) {
            self.0.push(whole);
        }
        bounded(&line, LINE_LIMIT - Self::CUT.chars().count()) + Self::CUT
    }
}

/// The request for one prepared plan, with every line safe to show.
pub(crate) fn request(
    binding: &ConfirmationBinding,
    effects: &Effects,
    summary: &[String],
    details: &[String],
) -> Result<ConfirmationRequest> {
    let mut shown = Shown(
        details
            .iter()
            .map(|line| bounded(&redact(line), DETAIL_LIMIT))
            .collect(),
    );
    let summary = summary.iter().map(|line| shown.line(line)).collect();
    let effects = Effects(
        effects
            .0
            .iter()
            .map(|e| Effect {
                kind: e.kind,
                path: e.path.as_deref().map(|line| shown.line(line)),
                entry: e.entry.as_deref().map(|line| shown.line(line)),
                detail: shown.line(&e.detail),
            })
            .collect(),
    );
    Ok(ConfirmationRequest {
        method: binding.method.clone(),
        title: catalog::title(&binding.method).to_owned(),
        binding: binding.digest()?,
        summary,
        details: shown.0,
        assurance: effects.assurance(),
        effects,
    })
}

/// Decide whether the prepared plan may proceed for this caller.
///
/// * undetermined effects → `blocked` (cannot be confirmed);
/// * no high-risk effect and the operation is not `Confirm::Always` → `Ok(None)`;
/// * otherwise the caller's confirmer must approve this exact binding, else
///   `needs_local_confirmation`, `confirmation_declined` or `confirmation_stale`;
/// * when the effects need the device owner, macOS must then verify them for this binding
///   (`contract::owner`); failure, cancellation or unavailability is `confirmation_declined`
///   with the reason. Callers without a confirmer never get that far, so MCP, Web, background
///   and batch calls never bring up a system dialog.
pub fn authorize(
    confirm: Confirm,
    caller: &Caller,
    binding: &ConfirmationBinding,
    effects: &Effects,
    summary: &[String],
) -> Result<Option<Confirmation>> {
    authorize_with(confirm, caller, binding, effects, summary, &[])
}

/// [`authorize`] for a plan that also has `details` to check.
pub fn authorize_with(
    confirm: Confirm,
    caller: &Caller,
    binding: &ConfirmationBinding,
    effects: &Effects,
    summary: &[String],
    details: &[String],
) -> Result<Option<Confirmation>> {
    let tier = effects.tier();
    if tier == Tier::Pause {
        return Err(
            Code::Blocked.err("the effect of this change could not be determined; it stays paused")
        );
    }
    if confirm != Confirm::Always && tier == Tier::Auto {
        return Ok(None);
    }
    let request = request(binding, effects, summary, details)?;
    let Some(confirmer) = caller.confirmer() else {
        return Err(Code::NeedsLocalConfirmation
            .err("confirm this change in the Continuo App or an interactive CLI")
            .details(request.fields()));
    };
    match confirmer.confirm(&request) {
        Decision::Approve => {
            if request.assurance == Assurance::Owner {
                owner::verify(&request)?;
            }
            Ok(Some(Confirmation {
                binding: request.binding,
            }))
        }
        Decision::Decline => Err(Code::ConfirmationDeclined.err("the change was not confirmed")),
        Decision::Stale => Err(Code::ConfirmationStale
            .err("the plan changed since it was confirmed; preview again")
            .details(json!({"binding": request.binding}))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::contract::{display::is_unsafe, EffectKind};

    fn plan(effects: Effects, summary: &[&str], details: &[&str]) -> ConfirmationRequest {
        let lines = |all: &[&str]| all.iter().map(|l| (*l).to_owned()).collect::<Vec<_>>();
        let binding = ConfirmationBinding::new("library.write", vec![], "a", "b", "c");
        request(&binding, &effects, &lines(summary), &lines(details)).unwrap()
    }

    /// The App lists its own names for operations; both must say the same.
    #[test]
    fn titles_are_the_words_of_the_app() {
        let app = include_str!("../../../../../apps/desktop/src/operations.ts");
        for op in catalog::catalog() {
            if op.confirm == Confirm::Never {
                continue;
            }
            let title = catalog::title(op.method);
            assert_ne!(title, op.method, "no title");
            let entry = format!("  \"{}\": \"{title}\",", op.method);
            assert!(app.contains(&entry), "{entry}");
        }
    }

    #[test]
    fn long_digests_stay_out_of_the_body() {
        let mut effects = Effects::none();
        effects.0.push(Effect {
            kind: EffectKind::McpConnection,
            path: Some("~/.claude.json".into()),
            entry: Some("press".into()),
            detail: "新增 MCP 连接「press」".into(),
        });
        let digest = "9".repeat(64);
        let r = plan(effects, &["保存 MCP 连接「press」"], &[&digest]);
        let text = r.text();
        assert_eq!(
            text.body,
            [
                "保存 MCP 连接「press」",
                "",
                "影响：",
                // The entry is in the words already; the file is not.
                "· MCP 连接：新增 MCP 连接「press」（~/.claude.json）",
            ]
        );
        assert_eq!(text.details, [digest, format!("绑定摘要 {}", r.binding)]);
        assert_eq!(r.fields()["code"], r.code());
        assert_eq!(r.fields()["title"], "保存条目");
    }

    /// A long command is where something would hide: the body says it was cut, and the details
    /// hold all of it, escaped like everything else.
    #[test]
    fn a_line_that_is_cut_says_so_and_is_whole_in_the_details() {
        let long = format!("命令 {}\u{202e}; rm -rf ~", "x".repeat(LINE_LIMIT));
        let mut effects = Effects::none();
        effects.push(EffectKind::DynamicCommand, None, long.clone());
        let r = plan(effects, &[&long], &[]);
        for line in [&r.summary[0], &r.effects.0[0].detail] {
            assert_eq!(line.chars().count(), LINE_LIMIT);
            assert!(line.ends_with("…（太长，全文见详情）"), "{line}");
        }
        assert_eq!(r.details.len(), 1, "once, not twice");
        assert!(r.details[0].ends_with("\\u{202e}; rm -rf ~"));
        assert!(!r.details[0].chars().any(is_unsafe));
        // Longer than anybody could check: still said, never silent.
        let huge = plan(Effects::none(), &[&"y".repeat(DETAIL_LIMIT * 2)], &[]);
        assert_eq!(huge.details[0].chars().count(), DETAIL_LIMIT);
        assert!(huge.details[0].ends_with('…'));
    }
}
