//! Undo of one apply when the entry changed again afterwards (plan-m1 C4 drill 「周一改共用…
//! 周三仅撤周一」): the baseline cannot be split by entry, so the note body is compared three
//! ways. The undone change (`to` → `from`) is reversed on top of the current body; overlapping
//! edits are refused instead of guessed.
use super::compute::Versioned;
use crate::{
    v2::{contract::sha256_hex, contract::Code, effective::Item},
    Result,
};

#[derive(Debug, Clone, PartialEq)]
struct Hunk<'a> {
    start: usize,
    end: usize,
    lines: Vec<&'a str>,
}

fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// Line hunks turning `a` into `b` (longest common subsequence).
fn diff<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<Hunk<'a>> {
    let (n, m) = (a.len(), b.len());
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut hunks: Vec<Hunk> = Vec::new();
    let mut open: Option<Hunk> = None;
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            if let Some(h) = open.take() {
                hunks.push(h);
            }
            i += 1;
            j += 1;
        } else if j < m && (i == n || lcs[i][j + 1] >= lcs[i + 1][j]) {
            open.get_or_insert(Hunk {
                start: i,
                end: i,
                lines: Vec::new(),
            })
            .lines
            .push(b[j]);
            j += 1;
        } else {
            let h = open.get_or_insert(Hunk {
                start: i,
                end: i,
                lines: Vec::new(),
            });
            h.end = i + 1;
            i += 1;
        }
    }
    if let Some(h) = open {
        hunks.push(h);
    }
    hunks
}

fn conflict() -> crate::Error {
    Code::Blocked.err(
        "this entry changed again on the same lines after that apply; undo the later apply first",
    )
}

/// Three-way merge: changes `base → ours` and `base → theirs` combined, `None` on overlap.
pub(super) fn merge3(base: &str, ours: &str, theirs: &str) -> Option<String> {
    let b = lines(base);
    let o = lines(ours);
    let t = lines(theirs);
    let mut all: Vec<(Hunk, bool)> = diff(&b, &o)
        .into_iter()
        .map(|h| (h, true))
        .chain(diff(&b, &t).into_iter().map(|h| (h, false)))
        .collect();
    all.sort_by_key(|(h, ours)| (h.start, h.end, !*ours));
    let mut chosen: Vec<Hunk> = Vec::new();
    for (h, _) in all {
        if let Some(last) = chosen.last() {
            // Hunk ranges are half-open. An append at the end of the
            // previous replacement is independent. Two insertions at the
            // same point still need review.
            let overlap = h.start < last.end || h.start == last.start;
            if overlap {
                if *last == h {
                    continue;
                }
                return None;
            }
        }
        chosen.push(h);
    }
    let mut out = String::new();
    let mut pos = 0;
    for h in chosen {
        for line in &b[pos..h.start] {
            out.push_str(line);
        }
        for line in &h.lines {
            out.push_str(line);
        }
        pos = h.end;
    }
    for line in &b[pos..] {
        out.push_str(line);
    }
    Some(out)
}

/// Reverse `to → from` on `current` for a resident note; anything else must be undone in
/// order.
pub(super) fn revert_note(
    current: Option<&Versioned>,
    to: Option<&Versioned>,
    from: Option<&Versioned>,
) -> Result<Versioned> {
    let (Some(current), Some(to), Some(from)) = (current, to, from) else {
        return Err(conflict());
    };
    let (Item::Always(c), Item::Always(t), Item::Always(f)) = (&current.item, &to.item, &from.item)
    else {
        return Err(conflict());
    };
    let body = merge3(&t.body, &c.body, &f.body).ok_or_else(conflict)?;
    let mut note = c.clone();
    note.sha256 = sha256_hex(body.as_bytes());
    note.body = body;
    Ok(Versioned {
        item: Item::Always(note),
        commit: current.commit.clone(),
        bound: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverses_an_older_change_and_keeps_later_ones() {
        let mon_before = "# Rules\n\nalpha\n\nbeta\n";
        let mon_after = "# Rules\n\nALPHA\n\nbeta\n";
        let tue = "# Rules\n\nALPHA\n\nBETA\n";
        // Undo Monday on top of Tuesday: Tuesday's line stays.
        assert_eq!(
            merge3(mon_after, tue, mon_before).unwrap(),
            "# Rules\n\nalpha\n\nBETA\n"
        );
        // Tuesday edited the same line again: refused, nothing guessed.
        let tue_same = "# Rules\n\nALPHA!\n\nbeta\n";
        assert!(merge3(mon_after, tue_same, mon_before).is_none());
        // Identical change on both sides merges once.
        assert_eq!(merge3("a\n", "b\n", "b\n").unwrap(), "b\n");
        assert_eq!(merge3("a\n", "a\nx\n", "b\n").unwrap(), "b\nx\n");
        assert!(merge3("a\n", "a\nx\n", "a\ny\n").is_none());
        // Insertions at the end.
        assert_eq!(merge3("a\n", "a\nx\n", "a\n").unwrap(), "a\nx\n");
    }
}
