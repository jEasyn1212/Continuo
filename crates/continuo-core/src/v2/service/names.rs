//! What people call what the library has. A sentence for a person says the name where there is
//! one; what a program reads, and every digest, keeps the ID.
use super::{
    adapter_ops,
    entry_ops::{heading, Index},
    targets::Approved,
    ServiceEnv,
};
use crate::{
    v2::{
        contract::{display::bounded, Effect, Effects, EntryKind},
        layout::single::Expansion,
        library::Reviewed,
    },
    Error,
};
use serde_json::Value;
use std::collections::BTreeMap;

const LIMIT: usize = 60;
const KINDS: [EntryKind; 5] = [
    EntryKind::Note,
    EntryKind::Skill,
    EntryKind::Mcp,
    EntryKind::Set,
    EntryKind::Layout,
];

/// A title is written by anybody who can write the library. In a sentence it stays one line,
/// and it cannot end the quotes around it.
fn spoken(title: &str) -> String {
    bounded(title.trim(), LIMIT)
        .replace('「', "『")
        .replace('」', "』")
}

/// Titles by ID, and the ID with those that several have.
fn told_apart<K: Ord + Clone>(
    titles: Vec<(K, String)>,
    id: impl Fn(&K) -> &str,
    alike: impl Fn(&K, &K) -> bool,
) -> BTreeMap<K, String> {
    let name = |(key, title): &(K, String)| {
        let shared = titles
            .iter()
            .any(|(k, t)| k != key && t == title && alike(k, key));
        let name = match shared {
            true => format!("{title}（{}）", id(key)),
            false => title.clone(),
        };
        (key.clone(), name)
    };
    titles.iter().map(name).collect()
}

/// Names of entries, sets and layouts.
#[derive(Default)]
pub(super) struct Names(BTreeMap<(EntryKind, String), String>);

impl Names {
    /// An encrypted entry, or one that cannot be read, has only its ID.
    pub fn of(view: &Reviewed<'_>, index: &Index) -> Self {
        let titles = view.stored().into_iter().map(|((kind, id), storage)| {
            let (title, _) = heading(view, index, kind, &id, storage);
            ((kind, id), spoken(&title))
        });
        Self(told_apart(titles.collect(), |k| &k.1, |a, b| a.0 == b.0))
    }

    pub fn entry(&self, kind: EntryKind, id: &str) -> String {
        let known = self.0.get(&(kind, id.to_owned()));
        known.cloned().unwrap_or_else(|| id.to_owned())
    }

    pub fn entries<'i>(&self, kind: EntryKind, ids: impl IntoIterator<Item = &'i str>) -> String {
        let names: Vec<String> = ids.into_iter().map(|id| self.entry(kind, id)).collect();
        names.join("、")
    }

    /// The names of what this machine approved; none where that cannot be read now.
    fn here(env: &ServiceEnv) -> Self {
        let read = || {
            let (approved, _) = Approved::readable(env)?;
            let view = approved.view()?;
            Ok::<_, Error>(Self::of(&view, &Index::new(&view)?))
        };
        read().unwrap_or_default()
    }

    /// In the sentences of effects. Saying it twice changes nothing.
    pub fn say(&self, effects: &mut Effects) {
        for effect in &mut effects.0 {
            if let Some(id) = &effect.entry {
                self.put(id, &mut effect.detail);
            }
        }
    }

    fn put(&self, id: &str, sentence: &mut String) {
        let Some((before, after)) = around(id, sentence) else {
            return;
        };
        let kind = KINDS.into_iter().find(|k| before.ends_with(k.label()));
        let known = |k: &EntryKind| self.0.contains_key(&(*k, id.to_owned()));
        let kind = kind.or_else(|| {
            let mut having = KINDS.into_iter().filter(known);
            having.next().filter(|_| having.next().is_none())
        });
        if let Some(kind) = kind {
            *sentence = format!("{before}「{}」{after}", self.entry(kind, id));
        }
    }
}

/// What is before and after the ID an effect's sentence quotes. That is what it quotes first;
/// whatever comes after it may be the entry's own words and is never rewritten.
fn around<'s>(id: &str, sentence: &'s str) -> Option<(&'s str, &'s str)> {
    let (before, quoted) = sentence.split_once('「')?;
    Some((before, quoted.strip_prefix(id)?.strip_prefix('」')?))
}

/// Effects a person is asked about, with the names of this machine's library.
pub(super) fn asked(env: &ServiceEnv, effects: &mut Effects) {
    let quotes =
        |e: &Effect| (e.entry.as_deref()).is_some_and(|id| around(id, &e.detail).is_some());
    if effects.0.iter().any(quotes) {
        Names::here(env).say(effects);
    }
}

/// The same for every effect in what an operation answers.
pub(super) fn answered(env: &ServiceEnv, answer: &mut Value) {
    fn each(value: &mut Value, put: &mut impl FnMut(&str, &mut String)) {
        match value {
            Value::Array(all) => all.iter_mut().for_each(|v| each(v, put)),
            Value::Object(fields) => {
                let id = fields
                    .get("entry")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                if let (Some(id), Some(Value::String(detail))) = (id, fields.get_mut("detail")) {
                    put(&id, detail);
                }
                fields.values_mut().for_each(|v| each(v, put));
            }
            _ => {}
        }
    }
    let mut names = None;
    each(answer, &mut |id, detail| {
        if around(id, detail).is_some() {
            names
                .get_or_insert_with(|| Names::here(env))
                .put(id, detail);
        }
    });
}

/// Names of the landings of one or two versions of a layout, or of two layouts.
#[derive(Default)]
pub(super) struct LandingNames(BTreeMap<String, String>);

impl LandingNames {
    pub fn of(titles: BTreeMap<String, String>) -> Self {
        let titles = titles.into_iter().map(|(id, title)| (id, spoken(&title)));
        Self(told_apart(titles.collect(), |id| id, |_, _| true))
    }

    pub fn among<'a>(sides: impl IntoIterator<Item = (&'a Reviewed<'a>, &'a Expansion)>) -> Self {
        let titles = sides.into_iter().map(|(v, e)| adapter_ops::titles(v, e));
        Self::of(titles.flatten().collect())
    }

    pub fn name(&self, id: &str) -> String {
        self.0.get(id).cloned().unwrap_or_else(|| id.to_owned())
    }

    pub fn names<'i>(&self, ids: impl IntoIterator<Item = &'i str>) -> String {
        let names: Vec<String> = ids.into_iter().map(|id| self.name(id)).collect();
        names.join("、")
    }
}
