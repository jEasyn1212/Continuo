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
    display::{broken, cut, LINE_LIMIT},
    effects::{Assurance, Effect, Effects, Tier},
    error::Code,
    overview::{self, Line, Overview},
    owner,
    redact::redact,
};
use crate::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Nobody can tell what a change brings, so nobody is asked either.
pub(in crate::v2) const UNDETERMINED: &str =
    "现在判断不了这次改动会带来什么，所以先停着，什么都没改";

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
            "overview": self.overview(),
        })
    }

    /// What to show first when the summary and the effects are too long to show whole.
    pub fn overview(&self) -> Option<Overview> {
        overview::overview(&self.summary, &self.effects)
    }

    /// The request as text, the same in the terminal and in the App's dialog. A long one starts
    /// with its [`Overview`]; the details then begin with all of it.
    pub fn text(&self) -> Text {
        let all: Vec<String> = self
            .effects
            .0
            .iter()
            .map(|e| overview::line(e).body())
            .collect();
        let (mut body, effects, mut details) = match self.overview() {
            None => (self.summary.clone(), all, vec![]),
            Some(short) => {
                let mut whole = vec!["全部要做的事：".to_owned()];
                whole.extend(self.summary.iter().cloned());
                if !all.is_empty() {
                    whole.extend([String::new(), "全部影响：".to_owned()]);
                    whole.extend(all);
                }
                whole.push(String::new());
                let mut body = short.summary;
                body.extend(short.summary_more);
                let mut effects: Vec<String> = short.totals.into_iter().collect();
                effects.extend(short.effects.iter().map(Line::body));
                effects.extend(short.effects_more);
                (body, effects, whole)
            }
        };
        if !effects.is_empty() {
            if !body.is_empty() {
                body.push(String::new());
            }
            body.push("影响：".into());
            body.extend(effects);
        }
        details.extend(self.details.iter().cloned());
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
    fn line(&mut self, line: &str) -> String {
        let line = redact(line);
        let mut whole = broken(&line);
        if whole.len() == 1 && whole[0].chars().count() <= LINE_LIMIT {
            return whole.remove(0);
        }
        if !self.0.windows(whole.len()).any(|lines| lines == whole) {
            self.0.extend(whole);
        }
        cut(&line, LINE_LIMIT)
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
            .flat_map(|line| broken(&redact(line)))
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
///   with the reason. After several in a row, `needs_local_confirmation` for a while, before
///   the interface asks (`contract::attempts`). Callers without a confirmer never get that far, so MCP, Web, background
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
        return Err(Code::Blocked.err(UNDETERMINED));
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
    if request.assurance == Assurance::Owner {
        owner::open(&request)?;
    }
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
    use crate::v2::contract::{
        display::{is_unsafe, DETAIL_LIMIT},
        EffectKind,
    };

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
    }

    /// Hundreds of files in one line: the details break it between two of them, and none is
    /// missing. Only what nobody could check is cut there too, and says so.
    #[test]
    fn a_very_long_line_is_broken_in_the_details() {
        let files: Vec<String> = (0..601)
            .map(|n| format!("skills/tool/{}/m{n:03}.py", "long".repeat(12)))
            .collect();
        let line = format!("变了 601 个文件：{}", files.join("、"));
        let r = plan(Effects::none(), &[&line], &[&line]);
        assert!(r.details.len() > 1, "once, not twice");
        assert_eq!(r.details.concat(), line);
        for part in &r.details {
            assert!(part.chars().count() <= DETAIL_LIMIT);
            assert!(part.ends_with(".py") || part.ends_with(".py、"), "{part}");
        }
        let solid = "y".repeat(DETAIL_LIMIT * 2 + 1);
        let r = plan(Effects::none(), &[&solid], &[]);
        assert_eq!(r.details.concat(), solid);
        // An escape stays in one piece.
        let odd = format!("{}\u{202e}", "y".repeat(DETAIL_LIMIT - 1));
        let r = plan(Effects::none(), &[], &[&odd]);
        assert_eq!(r.details[1], "\\u{202e}");
        let huge = plan(Effects::none(), &[], &[&"y".repeat(DETAIL_LIMIT * 300)]);
        assert_eq!(huge.details.len(), 256);
        assert!(huge.details[255].ends_with('…'));
    }

    /// Hundreds of connections with one script and one removal at the very end: the body stays
    /// short, says how much there is, shows one effect of every kind with the high-risk ones
    /// first, and the details hold every line.
    #[test]
    fn a_long_plan_starts_with_totals_and_high_risk_and_keeps_all_of_it() {
        let mut effects = Effects::none();
        effects.push(EffectKind::LayoutChange, None, "布局「公司」多一个落点");
        for n in 0..300 {
            effects.push(
                EffectKind::McpConnection,
                None,
                format!("新增 MCP 连接「m{n}」"),
            );
        }
        effects.push(EffectKind::Deletion, None, "删除技能「old」");
        effects.push(EffectKind::ExecutableContent, None, "写入脚本 last.sh");
        let summary: Vec<String> = (0..300).map(|n| format!("导入 MCP 连接「m{n}」")).collect();
        let lines: Vec<&str> = summary.iter().map(String::as_str).collect();
        let r = plan(effects, &lines, &["提交 abc"]);
        let text = r.text();
        assert!(text.body.len() <= 31, "{:#?}", text.body);
        let at = |line: &str| text.body.iter().position(|l| l == line);
        let more = at("共 303 项：可执行内容、MCP 连接 300、删除、布局").unwrap();
        assert_eq!(text.body[0], "导入 MCP 连接「m0」");
        assert!(
            text.body[more - 3].starts_with("还有 ") && text.body[more - 3].contains("「详情」")
        );
        // One of each high-risk kind before a second of any.
        assert_eq!(text.body[more + 1], "· MCP 连接：新增 MCP 连接「m0」");
        assert_eq!(text.body[more + 2], "· 可执行内容：写入脚本 last.sh");
        assert_eq!(text.body[more + 3], "· MCP 连接：新增 MCP 连接「m1」");
        let last = text.body.last().unwrap();
        let listed = text.body.len() - more - 2;
        let left = format!(
            "还有 {} 项（其中高风险 {} 项），全部见「详情」",
            303 - listed,
            301 - listed
        );
        assert_eq!(last, &left);
        for line in summary.iter().cloned().chain([
            "· 删除：删除技能「old」".into(),
            "· MCP 连接：新增 MCP 连接「m299」".into(),
            "提交 abc".into(),
            format!("绑定摘要 {}", r.binding),
        ]) {
            assert!(text.details.contains(&line), "{line}");
        }
        assert_eq!(
            r.fields()["overview"]["effects"][1]["kind"],
            "executable_content"
        );
        assert_eq!(r.effects.0.len(), 303, "the request itself is whole");
    }

    /// Lines somebody else can write cannot push the rest out of the dialog, or drop out of it
    /// without a word.
    #[test]
    fn long_lines_do_not_fill_the_dialog() {
        let mut effects = Effects::none();
        for n in 0..40 {
            effects.push(
                EffectKind::VisibilityExpansion,
                None,
                format!("{n}{}", "长".repeat(390)),
            );
        }
        effects.push(EffectKind::McpConnection, None, "x".repeat(5000));
        let r = plan(effects, &[&"y ".repeat(190)], &[]);
        let text = r.text();
        let columns: usize = text
            .body
            .iter()
            .map(|l| l.chars().count() * 2 / 72 + 1)
            .sum();
        assert!(columns <= 34, "{columns} {:#?}", text.body);
        assert!(
            text.body.iter().any(|l| l.starts_with("· MCP 连接：x")),
            "{:#?}",
            text.body
        );
        assert!(text.body.last().unwrap().contains("（没有高风险的）"));
        assert!(text.details.iter().any(|l| l == &"x".repeat(5000)));
        // What fits is shown as it is.
        let short = plan(Effects::none(), &["一行"], &[]);
        assert!(short.overview().is_none() && short.fields()["overview"].is_null());
    }
}
