//! Pure TOML codecs and three-way merge for ordered reference lists.
//! Git transport, conflict UI and registration of a driver belong to the host.
use super::{invalid, Demand, Map, Names, Only, Result, Set, SkillMetadata};
use crate::v2::contract::EntryKind;
use serde::Serialize;
use toml_edit::Item;

fn encode(value: &impl Serialize) -> Result<String> {
    let mut doc = toml_edit::ser::to_document(value).map_err(|e| invalid("list", e))?;
    for (_, item) in doc.iter_mut() {
        // on_demand is an array of inline tables, not [[on_demand]].
        if item.is_array_of_tables() {
            *item = Item::Value(
                std::mem::take(item)
                    .into_value()
                    .map_err(|_| invalid("on_demand", "expected array"))?,
            );
        }
        if let Some(array) = item.as_array_mut() {
            for entry in array.iter_mut() {
                entry.decor_mut().set_prefix("\n  ");
            }
            array.set_trailing_comma(true);
            array.set_trailing("\n");
        }
    }
    Ok(doc.to_string())
}

fn choose<'a, T: Eq>(key: &str, base: &'a T, left: &'a T, right: &'a T) -> Result<&'a T> {
    if left == base {
        Ok(right)
    } else if right == base || left == right {
        Ok(left)
    } else {
        Err(invalid(key, "conflicting changes to the same item"))
    }
}

fn merge_map<T: Eq + Clone>(base: &Map<T>, left: &Map<T>, right: &Map<T>) -> Result<Map<T>> {
    let mut result = Map::new();
    for key in left.keys().chain(right.keys()) {
        if let Some(value) = choose(key, &base.get(key), &left.get(key), &right.get(key))? {
            result.insert(key.clone(), (*value).clone());
        }
    }
    Ok(result)
}

// Preserve adjacency constraints from each changed sequence. Lexical order only
// breaks ties between unconstrained items, so both devices get the same bytes.
fn ordered(
    field: &str,
    base: &[String],
    left: &[String],
    right: &[String],
    keep: impl Fn(&str) -> bool,
) -> Result<Vec<String>> {
    let mut before: Map<Names> = Map::new();
    for side in [left, right] {
        if side == base && left != right {
            continue;
        }
        let mut prev: Option<&String> = None;
        let mut seen = Names::new();
        for item in side.iter().filter(|s| keep(s) && seen.insert((*s).clone())) {
            let deps = before.entry(item.clone()).or_default();
            if let Some(p) = prev {
                deps.insert(p.clone());
            }
            prev = Some(item);
        }
    }
    let mut merged = Vec::new();
    while !before.is_empty() {
        let next = before
            .iter()
            .find(|(_, deps)| deps.is_empty())
            .map(|(k, _)| k.clone())
            .ok_or_else(|| invalid(field, "conflicting relative order"))?;
        before.remove(&next);
        for deps in before.values_mut() {
            deps.remove(&next);
        }
        merged.push(next);
    }
    Ok(merged)
}

/// Keep the references a merge kept. `kept` already decided every removal.
fn kept_ids<T>(
    field: &str,
    [base, left, right]: [&[String]; 3],
    kept: &Map<T>,
) -> Result<Vec<String>> {
    ordered(field, base, left, right, |id| kept.contains_key(id))
}

fn members(field: &str, base: &[String], left: &[String], right: &[String]) -> Result<Vec<String>> {
    // A unilateral removal of an existing member must not be resurrected.
    ordered(field, base, left, right, |id| {
        let has = |list: &[String]| list.iter().any(|s| s == id);
        !has(base) || (has(left) && has(right))
    })
}

impl Only {
    pub fn is_empty(&self) -> bool {
        self.notes.is_empty() && self.skills.is_empty() && self.mcp.is_empty()
    }

    fn of(&self, kind: EntryKind) -> Option<&Map<Vec<String>>> {
        match kind {
            EntryKind::Note => Some(&self.notes),
            EntryKind::Skill => Some(&self.skills),
            EntryKind::Mcp => Some(&self.mcp),
            EntryKind::Set | EntryKind::Layout => None,
        }
    }

    pub fn of_mut(&mut self, kind: EntryKind) -> Option<&mut Map<Vec<String>>> {
        match kind {
            EntryKind::Note => Some(&mut self.notes),
            EntryKind::Skill => Some(&mut self.skills),
            EntryKind::Mcp => Some(&mut self.mcp),
            EntryKind::Set | EntryKind::Layout => None,
        }
    }

    /// The agents an entry is limited to; `None` when it goes to every agent.
    pub fn agents(&self, kind: EntryKind, id: &str) -> Option<&[String]> {
        self.of(kind)?.get(id).map(Vec::as_slice)
    }

    pub fn allows(&self, kind: EntryKind, id: &str, agent: &str) -> bool {
        self.agents(kind, id)
            .is_none_or(|agents| agents.iter().any(|a| a == agent))
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Mode {
    Always,
    OnDemand(Option<String>),
    Manual,
}

impl Set {
    pub(super) fn check_fields(&self, path: &str) -> Result<()> {
        if self
            .always
            .iter()
            .chain(&self.manual)
            .chain(&self.skills)
            .chain(&self.mcp)
            .chain(self.on_demand.iter().map(|d| &d.note))
            .any(|name| !super::is_id(name))
        {
            return Err(invalid(path, "invalid reference ID"));
        }
        if self.title.as_ref().is_some_and(|v| v.trim().is_empty())
            || self
                .on_demand
                .iter()
                .any(|d| d.when.as_ref().is_some_and(|w| w.trim().is_empty()))
        {
            return Err(invalid(path, "empty title or trigger"));
        }
        for kind in [EntryKind::Note, EntryKind::Skill, EntryKind::Mcp] {
            for (id, agents) in self.only.of(kind).into_iter().flatten() {
                if !self.references(kind, id) {
                    return Err(invalid(path, "only names an entry this set does not use"));
                }
                if agents.is_empty()
                    || !agents.iter().all(|a| super::is_id(a))
                    || agents
                        .iter()
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        != agents.len()
                {
                    return Err(invalid(path, "only needs distinct agent IDs"));
                }
            }
        }
        Ok(())
    }

    /// Whether this set names the entry, however it is loaded.
    pub fn references(&self, kind: EntryKind, id: &str) -> bool {
        let has = |list: &[String]| list.iter().any(|v| v == id);
        match kind {
            EntryKind::Note => {
                has(&self.always)
                    || has(&self.manual)
                    || self.on_demand.iter().any(|d| d.note == id)
            }
            EntryKind::Skill => has(&self.skills),
            EntryKind::Mcp => has(&self.mcp),
            EntryKind::Set | EntryKind::Layout => false,
        }
    }

    /// The entries of this kind the set names, however they are loaded.
    pub(crate) fn named(&self, kind: EntryKind) -> Names {
        match kind {
            EntryKind::Note => {
                let demand = self.on_demand.iter().map(|d| &d.note);
                let lists = self.always.iter().chain(&self.manual);
                lists.chain(demand).cloned().collect()
            }
            EntryKind::Skill => self.skills.iter().cloned().collect(),
            EntryKind::Mcp => self.mcp.iter().cloned().collect(),
            EntryKind::Set | EntryKind::Layout => Names::new(),
        }
    }

    /// Name the entry `new` instead of `id`, or not at all.
    pub(crate) fn rewrite(&mut self, kind: EntryKind, id: &str, new: Option<&str>) {
        match kind {
            EntryKind::Note => {
                rewrite_ids(&mut self.always, id, new);
                rewrite_ids(&mut self.manual, id, new);
                self.on_demand.retain_mut(|d| rewrite(&mut d.note, id, new));
            }
            EntryKind::Skill => rewrite_ids(&mut self.skills, id, new),
            EntryKind::Mcp => rewrite_ids(&mut self.mcp, id, new),
            EntryKind::Set | EntryKind::Layout => return,
        }
        if let Some(only) = self.only.of_mut(kind) {
            if let (Some(agents), Some(to)) = (only.remove(id), new) {
                only.insert(to.to_owned(), agents);
            }
        }
    }

    /// Name the entry again as `from` does: loaded the same way, for the same agents, and next
    /// to the neighbour it has there.
    pub(crate) fn put_back(&mut self, kind: EntryKind, id: &str, from: &Self) {
        if self.references(kind, id) {
            return;
        }
        match kind {
            EntryKind::Note => {
                insert_near(&mut self.always, &from.always, String::as_str, id);
                insert_near(&mut self.manual, &from.manual, String::as_str, id);
                insert_near(&mut self.on_demand, &from.on_demand, |d| &d.note, id);
            }
            EntryKind::Skill => insert_near(&mut self.skills, &from.skills, String::as_str, id),
            EntryKind::Mcp => insert_near(&mut self.mcp, &from.mcp, String::as_str, id),
            EntryKind::Set | EntryKind::Layout => return,
        }
        if let (Some(only), Some(agents)) = (self.only.of_mut(kind), from.only.agents(kind, id)) {
            only.insert(id.to_owned(), agents.to_vec());
        }
    }

    /// The one written form: agent lists sorted, everything else in its own order.
    pub fn canonical_toml(&self) -> Result<String> {
        self.check_fields("sets")?;
        let mut set = self.clone();
        for kind in [EntryKind::Note, EntryKind::Skill, EntryKind::Mcp] {
            for agents in set.only.of_mut(kind).into_iter().flat_map(Map::values_mut) {
                agents.sort();
            }
        }
        encode(&set)
    }

    /// The text of a set still being edited; writing it to a library checks and orders it.
    pub(crate) fn draft_toml(&self) -> Result<String> {
        encode(self)
    }

    fn scope(&self, kind: EntryKind, id: &str) -> Option<Names> {
        self.only
            .agents(kind, id)
            .map(|agents| agents.iter().cloned().collect())
    }

    /// Every reference with the agents it is limited to: one value per entry, so that a merge
    /// can never keep a reference and lose its limit.
    fn scoped(&self, kind: EntryKind, ids: &[String]) -> Map<Option<Names>> {
        ids.iter()
            .map(|id| (id.clone(), self.scope(kind, id)))
            .collect()
    }

    pub(super) fn check_modes(&self) -> Result<()> {
        self.modes().map(|_| ())
    }

    fn modes(&self) -> Result<Map<Mode>> {
        self.check_fields("sets")?;
        let mut out = Map::new();
        let entries = self
            .always
            .iter()
            .map(|id| (id, Mode::Always))
            .chain(self.manual.iter().map(|id| (id, Mode::Manual)))
            .chain(
                self.on_demand
                    .iter()
                    .map(|d| (&d.note, Mode::OnDemand(d.when.clone()))),
            );
        for (id, mode) in entries {
            if out
                .insert(id.clone(), mode.clone())
                .is_some_and(|v| v != mode)
            {
                return Err(invalid(id, "incompatible loading modes"));
            }
        }
        Ok(out)
    }

    /// Loading mode, trigger and the agents it is limited to belong to a single reference.
    pub fn merge(base: &Self, left: &Self, right: &Self) -> Result<Self> {
        let notes = |set: &Self| -> Result<Map<(Mode, Option<Names>)>> {
            Ok(set
                .modes()?
                .into_iter()
                .map(|(id, mode)| {
                    let scope = set.scope(EntryKind::Note, &id);
                    (id, (mode, scope))
                })
                .collect())
        };
        let notes = merge_map(&notes(base)?, &notes(left)?, &notes(right)?)?;
        let modes: Map<Mode> = notes
            .iter()
            .map(|(id, (mode, _))| (id.clone(), mode.clone()))
            .collect();
        let merged = |kind, pick: fn(&Self) -> &Vec<String>| {
            merge_map(
                &base.scoped(kind, pick(base)),
                &left.scoped(kind, pick(left)),
                &right.scoped(kind, pick(right)),
            )
        };
        let skills = merged(EntryKind::Skill, |s| &s.skills)?;
        let mcp = merged(EntryKind::Mcp, |s| &s.mcp)?;
        let limits = |scopes: Vec<(&String, &Option<Names>)>| {
            scopes
                .into_iter()
                .filter_map(|(id, scope)| {
                    Some((id.clone(), scope.as_ref()?.iter().cloned().collect()))
                })
                .collect()
        };
        let only = Only {
            notes: limits(notes.iter().map(|(id, (_, s))| (id, s)).collect()),
            skills: limits(skills.iter().collect()),
            mcp: limits(mcp.iter().collect()),
        };
        let ids = |s: &Set| {
            s.on_demand
                .iter()
                .map(|d| d.note.clone())
                .collect::<Vec<_>>()
        };
        let on_demand = ordered("on_demand", &ids(base), &ids(left), &ids(right), |id| {
            matches!(modes.get(id), Some(Mode::OnDemand(_)))
        })?
        .into_iter()
        .filter_map(|note| match modes.get(&note) {
            Some(Mode::OnDemand(when)) => Some(Demand {
                note,
                when: when.clone(),
            }),
            _ => None,
        })
        .collect();
        Ok(Self {
            title: choose("title", &base.title, &left.title, &right.title)?.clone(),
            always: ordered("always", &base.always, &left.always, &right.always, |id| {
                modes.get(id) == Some(&Mode::Always)
            })?,
            on_demand,
            manual: ordered("manual", &base.manual, &left.manual, &right.manual, |id| {
                modes.get(id) == Some(&Mode::Manual)
            })?,
            skills: kept_ids(
                "skills",
                [&base.skills, &left.skills, &right.skills],
                &skills,
            )?,
            mcp: kept_ids("mcp", [&base.mcp, &left.mcp, &right.mcp], &mcp)?,
            only,
        })
    }
}

fn rewrite(value: &mut String, id: &str, new: Option<&str>) -> bool {
    if value != id {
        return true;
    }
    if let Some(to) = new {
        *value = to.to_owned();
        true
    } else {
        false
    }
}

fn rewrite_ids(values: &mut Vec<String>, id: &str, new: Option<&str>) {
    values.retain_mut(|v| rewrite(v, id, new));
}

/// Insert the item `id` of `from` after the closest one before it that `list` has, or else
/// before the closest one after it.
fn insert_near<T: Clone>(list: &mut Vec<T>, from: &[T], name: fn(&T) -> &str, id: &str) {
    let Some(at) = from.iter().position(|v| name(v) == id) else {
        return;
    };
    let find = |v: &T| list.iter().position(|w| name(w) == name(v));
    let after = from[..at].iter().rev().find_map(find).map(|i| i + 1);
    let to = after.or_else(|| from[at + 1..].iter().find_map(find));
    list.insert(to.unwrap_or(list.len()), from[at].clone());
}

impl SkillMetadata {
    pub fn canonical_toml(&self) -> Result<String> {
        self.check_fields("skills.d")?;
        encode(self)
    }

    pub fn merge(base: &Self, left: &Self, right: &Self) -> Result<Self> {
        for side in [base, left, right] {
            side.check_fields("skills.d")?;
        }
        Ok(Self {
            requires: members("requires", &base.requires, &left.requires, &right.requires)?,
            exclude: members("exclude", &base.exclude, &left.exclude, &right.exclude)?,
            variants: merge_map(&base.variants, &left.variants, &right.variants)?,
            binary_sha256: merge_map(
                &base.binary_sha256,
                &left.binary_sha256,
                &right.binary_sha256,
            )?,
        })
    }
}

/// Merge only set and skill metadata files. For two independent additions pass
/// an empty base. A missing *side* is a file deletion and belongs to the caller.
pub fn merge_list(path: &str, base: &str, left: &str, right: &str) -> Result<String> {
    let Some((dir, leaf)) = path.split_once('/') else {
        return Err(invalid("list", "expected a list path"));
    };
    if !leaf.strip_suffix(".toml").is_some_and(super::is_id) {
        return Err(invalid("list", "invalid list ID"));
    }
    match dir {
        "sets" => Set::merge(
            &super::parse(path, base)?,
            &super::parse(path, left)?,
            &super::parse(path, right)?,
        )?
        .canonical_toml(),
        "skills.d" => SkillMetadata::merge(
            &super::parse(path, base)?,
            &super::parse(path, left)?,
            &super::parse(path, right)?,
        )?
        .canonical_toml(),
        _ => Err(invalid("list", "unsupported list kind")),
    }
}
