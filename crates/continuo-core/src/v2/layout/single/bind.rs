//! Bind the roots an import read (review B M1, core-model 6.6): `layouts/<layout>.toml` gains a
//! `[[targets]]` for every root it does not bind yet, together with the persona set the import
//! files that root's content under, so what was chosen reaches its agent without editing a file.
//!
//! What a person already wrote stays: only a binding without a persona is completed, and one
//! that names another set is reported as a [`Conflict`] for the person to settle. Comments and
//! the order of the existing text are kept.
use super::{check_id, check_portable, expand_path, local::Selection};
use crate::{
    format_v1::{self, Layout, Target},
    v2::contract::{is_id, Code},
    Result,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use toml_edit::{value, DocumentMut, InlineTable, Item, Table, TableLike, Value};

/// A root an import read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedRoot {
    pub agent: String,
    /// The root on this machine, compared with what existing bindings expand to here.
    pub root: PathBuf,
    /// Portable root for a new binding: `~/…`, never absolute.
    pub home: String,
    pub native_profile: Option<String>,
    /// The persona set this root's content belongs to; `None`: the common set only.
    pub persona: Option<String>,
    /// Every native profile of this agent reads its default instruction file (Codex).
    pub shared: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bound {
    /// The new layout text; `None` when nothing has to change.
    pub text: Option<String>,
    /// IDs of the bindings added.
    pub added: Vec<String>,
    /// Landings of an existing binding that got the persona it was missing.
    pub filled: Vec<String>,
    /// Landings that are new on this machine, of added bindings and of added profiles.
    pub landings: Vec<String>,
    pub conflicts: Vec<Conflict>,
}

/// The layout already says something else about a root. Nothing is overwritten.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Conflict {
    pub kind: ConflictKind,
    /// The existing landing; `None` when the root has no binding yet.
    pub target: Option<String>,
    pub agent: String,
    pub home: String,
    pub native_profile: Option<String>,
    /// The set the layout names now.
    pub bound: Option<String>,
    /// The set this import would bind.
    pub wanted: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    /// The binding names another set.
    OtherSet,
    /// Every native profile reads this root, so it cannot belong to one persona.
    SharedRoot,
}

/// One binding of the layout with the root it means on this machine.
struct Binding {
    spec: Target,
    root: Option<PathBuf>,
}

impl Binding {
    fn is(&self, root: &ImportedRoot) -> bool {
        self.spec.agent == root.agent
            && match &self.root {
                Some(dir) => *dir == root.root,
                // A variable without a value here: only the same text means the same root.
                None => self.spec.home == root.home,
            }
    }
}

/// The set the layout, or this machine's override, already gives to `root`: the inner `None`
/// is a binding without a persona, the outer one no binding at all.
pub fn bound_set(
    layout: &str,
    existing: Option<&str>,
    home: &Path,
    selection: &Selection,
    root: &ImportedRoot,
) -> Result<Option<Option<String>>> {
    let bindings = read(layout, existing, home, selection)?;
    Ok(find(&bindings, root).map(|(index, profile)| {
        let spec = &bindings[index].spec;
        let id = landing(&spec.id, profile);
        let set = match profile {
            Some(name) => spec.native_profiles.as_ref().and_then(|m| m.get(name)),
            None => spec.set.as_ref(),
        };
        selection.set_override.get(&id).or(set).cloned()
    }))
}

fn landing(binding: &str, profile: Option<&str>) -> String {
    match profile {
        Some(profile) => format!("{binding}/{profile}"),
        None => binding.to_owned(),
    }
}

fn read(
    layout: &str,
    existing: Option<&str>,
    home: &Path,
    selection: &Selection,
) -> Result<Vec<Binding>> {
    check_id(layout)?;
    let Some(text) = existing else {
        return Ok(vec![]);
    };
    let spec: Layout = format_v1::parse(&format!("layouts/{layout}.toml"), text)?;
    Ok(spec
        .targets
        .into_iter()
        .map(|target| Binding {
            root: expand_path(&target.home, home, &spec.vars, &selection.vars, true).ok(),
            spec: target,
        })
        .collect())
}

/// The binding that already covers `root`, and the key when it does so through
/// `native_profiles`.
fn find<'a>(bindings: &[Binding], root: &'a ImportedRoot) -> Option<(usize, Option<&'a str>)> {
    let same = |b: &&(usize, &Binding)| b.1.is(root);
    let all: Vec<_> = bindings.iter().enumerate().collect();
    if let Some(profile) = root.native_profile.as_deref() {
        let listed = all.iter().filter(same).find(|(_, b)| {
            b.spec
                .native_profiles
                .as_ref()
                .is_some_and(|m| m.contains_key(profile))
        });
        if let Some((index, _)) = listed {
            return Some((*index, Some(profile)));
        }
    }
    all.iter()
        .filter(same)
        .find(|(_, b)| b.spec.native_profile == root.native_profile)
        .map(|(index, _)| (*index, None))
}

/// Add or complete the bindings of `roots`. `sets` that are bound must exist in the same
/// commit; the caller creates the missing ones.
pub fn bind_roots(
    layout: &str,
    existing: Option<&str>,
    home: &Path,
    selection: &Selection,
    roots: &[ImportedRoot],
) -> Result<Bound> {
    let path = format!("layouts/{layout}.toml");
    let mut doc: DocumentMut = existing
        .unwrap_or_default()
        .parse()
        .map_err(|_| Code::InvalidFormat.err(format!("{path}: invalid TOML")))?;
    let mut out = Bound::default();
    let mut text = existing.map(str::to_owned);
    for root in roots {
        check_id(&root.agent)?;
        check_portable(&root.home, false)?;
        for id in root.native_profile.iter().chain(&root.persona) {
            check_id(id)?;
        }
        // Each step reads the text the previous one wrote: two profiles of one root meet in
        // one binding.
        let bindings = read(layout, text.as_deref(), home, selection)?;
        let conflict = |kind, target: Option<String>, bound: Option<String>| Conflict {
            kind,
            target,
            agent: root.agent.clone(),
            home: root.home.clone(),
            native_profile: root.native_profile.clone(),
            bound,
            wanted: root.persona.clone(),
        };
        if let Some((index, profile)) = find(&bindings, root) {
            let spec = &bindings[index].spec;
            let id = landing(&spec.id, profile);
            let current = match profile {
                Some(name) => spec.native_profiles.as_ref().and_then(|m| m.get(name)),
                None => spec.set.as_ref(),
            };
            let current = selection.set_override.get(&id).or(current).cloned();
            if current == root.persona {
                continue;
            }
            let shared = root.native_profile.is_none()
                && (root.shared || spec.native_profiles.is_some())
                && root.persona.is_some();
            if shared {
                out.conflicts
                    .push(conflict(ConflictKind::SharedRoot, Some(id), current));
                continue;
            }
            let (None, Some(set)) = (&current, &root.persona) else {
                out.conflicts
                    .push(conflict(ConflictKind::OtherSet, Some(id), current));
                continue;
            };
            edit(&mut doc, &path, index, |table| {
                table.insert("set", value(set.as_str()));
                Ok(())
            })?;
            // Completing a binding this same import just added is not a change of an old one.
            if !out.landings.contains(&id) {
                out.filled.push(id);
            }
        } else if let Some((index, profile, set)) = join(&bindings, root) {
            // The profile joins the binding of its root, next to the shared part.
            let spec = &bindings[index].spec;
            if spec.set.is_some() {
                out.conflicts.push(conflict(
                    ConflictKind::OtherSet,
                    Some(spec.id.clone()),
                    spec.set.clone(),
                ));
                continue;
            }
            edit(&mut doc, &path, index, |table| {
                if table.get("native_profiles").is_none() {
                    table.insert("native_profiles", value(InlineTable::new()));
                }
                table
                    .get_mut("native_profiles")
                    .and_then(Item::as_table_like_mut)
                    .ok_or_else(|| Code::InvalidFormat.err(format!("{path}: native_profiles")))?
                    .insert(profile, value(set));
                Ok(())
            })?;
            out.landings.push(landing(&spec.id, Some(profile)));
        } else if root.shared && root.persona.is_none() && root.native_profile.is_some() {
            // A profile that adds nothing of its own: the shared root is all it needs.
            if !bindings.iter().any(|b| b.is(root)) {
                let plain = ImportedRoot {
                    native_profile: None,
                    ..root.clone()
                };
                add(&mut doc, &path, &bindings, &plain, &mut out)?;
            }
        } else if root.shared && root.persona.is_some() && root.native_profile.is_none() {
            out.conflicts
                .push(conflict(ConflictKind::SharedRoot, None, None));
            continue;
        } else {
            add(&mut doc, &path, &bindings, root, &mut out)?;
        }
        text = Some(doc.to_string());
    }
    if out.added.is_empty() && out.filled.is_empty() && out.landings.is_empty() {
        return Ok(out);
    }
    let text = doc.to_string();
    let _: Layout = format_v1::parse(&path, &text)?;
    out.text = Some(text);
    Ok(out)
}

/// The binding a persona profile is written into: the one that already lists profiles of this
/// root, or for a shared root its plain binding.
fn join<'a>(bindings: &[Binding], root: &'a ImportedRoot) -> Option<(usize, &'a str, &'a str)> {
    let profile = root.native_profile.as_deref()?;
    let set = root.persona.as_deref()?;
    bindings
        .iter()
        .position(|b| {
            b.is(root)
                && b.spec.native_profile.is_none()
                && (b.spec.native_profiles.is_some() || root.shared)
        })
        .map(|index| (index, profile, set))
}

/// A new binding, named after its agent and what it is for: `claude-code-work`, else the agent
/// alone, else numbered.
fn add(
    doc: &mut DocumentMut,
    path: &str,
    bindings: &[Binding],
    root: &ImportedRoot,
    out: &mut Bound,
) -> Result<()> {
    let taken: BTreeSet<&str> = bindings.iter().map(|b| b.spec.id.as_str()).collect();
    let base = root
        .persona
        .as_ref()
        .or(root.native_profile.as_ref())
        .filter(|_| !root.shared)
        .map(|name| format!("{}-{name}", root.agent))
        .filter(|id| is_id(id))
        .unwrap_or_else(|| root.agent.clone());
    let id = std::iter::once(base.clone())
        .chain((2..).map(|n| format!("{base}-{n}")))
        .find(|id| !taken.contains(id.as_str()))
        .expect("an unused ID");
    check_id(&id)?;
    let mut table = Table::new();
    table.insert("id", value(id.as_str()));
    table.insert("agent", value(root.agent.as_str()));
    table.insert("home", value(root.home.as_str()));
    out.landings.push(id.clone());
    match (&root.native_profile, &root.persona) {
        (Some(profile), Some(set)) if root.shared => {
            let mut map = InlineTable::new();
            map.insert(profile, Value::from(set.as_str()));
            table.insert("native_profiles", value(map));
            out.landings.push(landing(&id, Some(profile)));
        }
        (profile, set) => {
            if let Some(profile) = profile {
                table.insert("native_profile", value(profile.as_str()));
            }
            if let Some(set) = set {
                table.insert("set", value(set.as_str()));
            }
        }
    }
    match doc.get_mut("targets") {
        None => {
            let mut array = toml_edit::ArrayOfTables::new();
            array.push(table);
            doc.insert("targets", Item::ArrayOfTables(array));
        }
        Some(Item::ArrayOfTables(array)) => array.push(table),
        Some(Item::Value(Value::Array(array))) => array.push(table.into_inline_table()),
        Some(_) => return Err(Code::InvalidFormat.err(format!("{path}: targets"))),
    }
    out.added.push(id);
    Ok(())
}

fn edit(
    doc: &mut DocumentMut,
    path: &str,
    index: usize,
    f: impl FnOnce(&mut dyn TableLike) -> Result<()>,
) -> Result<()> {
    let table: Option<&mut dyn TableLike> = match doc.get_mut("targets") {
        Some(Item::ArrayOfTables(array)) => array.get_mut(index).map(|t| t as &mut dyn TableLike),
        Some(Item::Value(Value::Array(array))) => array
            .get_mut(index)
            .and_then(Value::as_inline_table_mut)
            .map(|t| t as &mut dyn TableLike),
        _ => None,
    };
    f(table.ok_or_else(|| Code::InvalidFormat.err(format!("{path}: targets")))?)
}

/// Sets named by the bindings of a layout text, so the caller can create the missing ones.
pub fn bound_sets(layout: &str, text: &str) -> Result<BTreeSet<String>> {
    let spec: Layout = format_v1::parse(&format!("layouts/{layout}.toml"), text)?;
    Ok(spec
        .targets
        .into_iter()
        .flat_map(|t| {
            let profiles: BTreeMap<_, _> = t.native_profiles.unwrap_or_default();
            t.set.into_iter().chain(profiles.into_values())
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(agent: &str, home: &str, profile: Option<&str>, set: Option<&str>) -> ImportedRoot {
        ImportedRoot {
            agent: agent.into(),
            root: Path::new("/paper").join(home.trim_start_matches("~/")),
            home: home.into(),
            native_profile: profile.map(Into::into),
            persona: set.map(Into::into),
            shared: agent == "codex",
        }
    }

    fn bind(existing: Option<&str>, roots: &[ImportedRoot]) -> Bound {
        bind_roots(
            "default",
            existing,
            Path::new("/paper"),
            &Selection::none(),
            roots,
        )
        .unwrap()
    }

    #[test]
    fn imported_roots_become_targets_once_and_keep_the_existing_text() {
        let roots = [
            root("claude-code", "~/.claude", None, None),
            root("codex", "~/.codex", None, None),
        ];
        let bound = bind(None, &roots);
        assert_eq!(bound.added, ["claude-code", "codex"]);
        let text = bound.text.unwrap();
        assert_eq!(bind(Some(&text), &roots), Bound::default());

        let existing = "# chosen by hand\n[vars]\ndesk = \"~/work\"\n[[targets]]\nid = \"codex\"\nagent = \"codex\"\nhome = \"${var:desk}/.codex\" # work\n";
        let bound = bind(
            Some(existing),
            &[
                // The same root as the binding above once its variable is expanded.
                root("codex", "~/work/.codex", None, None),
                root("codex", "~/.codex", None, None),
                root("hermes", "~/.hermes", None, None),
            ],
        );
        assert_eq!(bound.added, ["codex-2", "hermes"]);
        assert!(bound.text.unwrap().starts_with(existing));
        assert!(bind_roots(
            "default",
            None,
            Path::new("/paper"),
            &Selection::none(),
            &[root("codex", "/abs/.codex", None, None)]
        )
        .is_err());
    }

    #[test]
    fn personas_use_a_set_per_root_and_one_binding_for_the_profiles_of_a_shared_root() {
        let roots = [
            root("claude-code", "~/desk", None, Some("work")),
            root("claude-code", "~/trip", None, Some("personal")),
            root("codex", "~/cx", None, None),
            root("codex", "~/cx", Some("personal"), Some("personal")),
            root("codex", "~/cx", Some("work"), Some("work")),
            root("hermes", "~/hm", None, Some("work")),
            root("hermes", "~/hm", Some("postcards"), Some("personal")),
        ];
        let bound = bind(None, &roots);
        assert_eq!(
            bound.added,
            [
                "claude-code-work",
                "claude-code-personal",
                "codex",
                "hermes-work",
                "hermes-personal"
            ]
        );
        assert_eq!(bound.landings.len(), 7);
        assert!(bound.filled.is_empty() && bound.conflicts.is_empty());
        let text = bound.text.unwrap();
        let spec: Layout = format_v1::parse("layouts/default.toml", &text).unwrap();
        let codex = &spec.targets[2];
        assert_eq!(codex.native_profiles.as_ref().unwrap().len(), 2);
        assert!(codex.set.is_none());
        assert_eq!(bound_sets("default", &text).unwrap().len(), 2);
        assert_eq!(bind(Some(&text), &roots), Bound::default());
        // Without the default root ticked, and in another order: the same single binding.
        let mut other = roots.to_vec();
        other.remove(2);
        assert_eq!(bind(None, &other).added.len(), 5);
    }

    #[test]
    fn only_missing_personas_are_filled_and_other_choices_are_conflicts() {
        let existing = "[[targets]]\nid = \"desk\"\nagent = \"claude-code\"\nhome = \"~/desk\" # mine\n\
             [[targets]]\nid = \"trip\"\nagent = \"claude-code\"\nhome = \"~/trip\"\nset = \"travel\"\n\
             [[targets]]\nid = \"cx\"\nagent = \"codex\"\nhome = \"~/cx\"\n";
        let roots = [
            root("claude-code", "~/desk", None, Some("work")),
            root("claude-code", "~/trip", None, Some("personal")),
            root("codex", "~/cx", Some("work"), Some("work")),
            root("codex", "~/cx", None, Some("work")),
        ];
        let bound = bind(Some(existing), &roots);
        assert!(bound.added.is_empty());
        assert_eq!(bound.filled, ["desk"]);
        assert_eq!(bound.landings, ["cx/work"]);
        let kinds: Vec<_> = bound.conflicts.iter().map(|c| c.kind).collect();
        assert_eq!(kinds, [ConflictKind::OtherSet, ConflictKind::SharedRoot]);
        assert_eq!(bound.conflicts[0].target.as_deref(), Some("trip"));
        assert_eq!(bound.conflicts[0].bound.as_deref(), Some("travel"));
        let text = bound.text.unwrap();
        assert!(text.contains("# mine") && text.contains("set = \"travel\""));
        // What this machine overrides is what the binding means here.
        let mut selection = Selection::none();
        selection
            .set_override
            .insert("trip".into(), "personal".into());
        let bound = bind_roots(
            "default",
            Some(existing),
            Path::new("/paper"),
            &selection,
            &roots[1..2],
        )
        .unwrap();
        assert_eq!(bound, Bound::default());
        assert_eq!(
            bound_set(
                "default",
                Some(existing),
                Path::new("/paper"),
                &Selection::none(),
                &roots[1]
            )
            .unwrap(),
            Some(Some("travel".into()))
        );
    }
}
