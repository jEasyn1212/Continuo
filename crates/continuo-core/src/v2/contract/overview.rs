//! What a long confirmation shows first (review B M3 recheck N4). A plan over hundreds of
//! entries is more than a dialog can hold, and more than anybody reads: beyond [`ROWS`] the
//! body gives the totals, the effects that need the device owner before all others, and says
//! how many are left and that the details hold every one of them. What is confirmed (binding,
//! grade) does not depend on any of this.
use super::{
    display::cut,
    effects::{counts, Effect, EffectKind, Effects},
};
use serde::Serialize;
use std::collections::BTreeSet;

/// Rows of summary and effects a dialog can show with its buttons still on a small screen (the
/// App's then is about 730 points high), and how many of them the effects may always take.
const ROWS: usize = 24;
const EFFECT_ROWS: usize = 14;
/// Half-width columns in a row of the App's dialog.
const COLUMNS: usize = 72;
/// Longest line once the body is shortened, so that one line cannot take all rows.
const LINE: usize = 120;

/// The body of a confirmation that is too long to show whole. Every line is display-safe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Overview {
    /// The first lines of the summary.
    pub summary: Vec<String>,
    /// How many are left, when some are.
    pub summary_more: Option<String>,
    /// How many effects of each kind the plan has, the ones that need the owner first.
    pub totals: Option<String>,
    /// The first effects, those that need the owner before the others, and of each kind one
    /// before a second of any.
    pub effects: Vec<Line>,
    pub effects_more: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    pub kind: EffectKind,
    pub text: String,
}

impl Line {
    pub fn body(&self) -> String {
        format!("· {}：{}", self.kind.label(), self.text)
    }
}

/// What an effect says, with the entry and path when the words do not name them already. What
/// they quote is the entry, by its ID or by its name.
pub(super) fn line(effect: &Effect) -> Line {
    let quotes = effect.detail.contains('「');
    let at: Vec<&str> = [
        effect.entry.as_ref().filter(|_| !quotes),
        effect.path.as_ref(),
    ]
    .into_iter()
    .flatten()
    .map(String::as_str)
    .filter(|at| !effect.detail.contains(at))
    .collect();
    let at = match at.is_empty() {
        true => String::new(),
        false => format!("（{}）", at.join("，")),
    };
    Line {
        kind: effect.kind,
        text: format!("{}{at}", effect.detail),
    }
}

/// `None` when the whole body fits.
pub(super) fn overview(summary: &[String], effects: &Effects) -> Option<Overview> {
    let all: Vec<Line> = effects.0.iter().map(line).collect();
    let needed: usize = all.iter().map(|l| rows(&l.body())).sum();
    if summary.iter().map(|l| rows(l)).sum::<usize>() + needed <= ROWS {
        return None;
    }
    let lines: Vec<String> = summary.iter().map(|l| cut(l, LINE)).collect();
    let mut seen = BTreeSet::new();
    let mut ranked: Vec<(bool, bool, Line)> = Vec::with_capacity(all.len());
    for mut line in all {
        line.text = cut(&line.text, LINE);
        ranked.push((!line.kind.needs_owner(), !seen.insert(line.kind), line));
    }
    // Stable, so effects of one rank keep the order of the plan.
    ranked.sort_by_key(|(presence, again, _)| (*presence, *again));
    let owners = ranked.iter().filter(|(presence, ..)| !presence).count();
    let ranked: Vec<Line> = ranked.into_iter().map(|(.., line)| line).collect();

    let effect_rows: Vec<usize> = ranked.iter().map(|l| rows(&l.body())).collect();
    let reserved = effect_rows.iter().sum::<usize>().min(EFFECT_ROWS);
    let summary_rows: Vec<usize> = lines.iter().map(|l| rows(l)).collect();
    let said = fitting(&summary_rows, ROWS - reserved);
    let left = ROWS.saturating_sub(summary_rows[..said].iter().sum());
    let listed = fitting(&effect_rows, left);
    let (unsaid, unlisted) = (lines.len() - said, ranked.len() - listed);
    Some(Overview {
        summary: lines[..said].to_vec(),
        summary_more: (unsaid > 0).then(|| format!("还有 {unsaid} 行，全部见「详情」")),
        totals: (!ranked.is_empty()).then(|| {
            format!(
                "共 {} 项：{}",
                ranked.len(),
                counts(ranked.iter().map(|l| l.kind))
            )
        }),
        effects: ranked[..listed].to_vec(),
        effects_more: (unlisted > 0).then(|| {
            let risky = match owners.saturating_sub(listed) {
                0 => "没有高风险的".to_owned(),
                n => format!("其中高风险 {n} 项"),
            };
            format!("还有 {unlisted} 项（{risky}），全部见「详情」")
        }),
    })
}

/// How many of the first lines fit in `budget` rows; at least one, when there is one.
fn fitting(rows: &[usize], budget: usize) -> usize {
    let mut used = 0;
    let fit = rows
        .iter()
        .take_while(|r| {
            used += **r;
            used <= budget
        })
        .count();
    fit.max(1).min(rows.len())
}

fn rows(line: &str) -> usize {
    let columns: usize = line
        .chars()
        .map(|c| if c < '\u{1100}' { 1 } else { 2 })
        .sum();
    columns.div_ceil(COLUMNS).max(1)
}
