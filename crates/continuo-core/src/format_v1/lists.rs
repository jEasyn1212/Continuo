//! Pure TOML codecs and three-way merge for ordered reference lists.
//! Git transport, conflict UI and registration of a driver belong to the host.
use super::{invalid, Demand, Map, Names, Result, Set, SkillMetadata};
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

fn members(field: &str, base: &[String], left: &[String], right: &[String]) -> Result<Vec<String>> {
    // A unilateral removal of an existing member must not be resurrected.
    ordered(field, base, left, right, |id| {
        let has = |list: &[String]| list.iter().any(|s| s == id);
        !has(base) || (has(left) && has(right))
    })
}

#[derive(Clone, PartialEq, Eq)]
enum Mode {
    Always,
    OnDemand(Option<String>),
    Manual,
}

impl Set {
    pub fn canonical_toml(&self) -> Result<String> {
        encode(self)
    }

    fn modes(&self) -> Result<Map<Mode>> {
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

    /// Both loading mode and trigger belong to a single note reference.
    pub fn merge(base: &Self, left: &Self, right: &Self) -> Result<Self> {
        let modes = merge_map(&base.modes()?, &left.modes()?, &right.modes()?)?;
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
            skills: members("skills", &base.skills, &left.skills, &right.skills)?,
            mcp: members("mcp", &base.mcp, &left.mcp, &right.mcp)?,
        })
    }
}

impl SkillMetadata {
    pub fn canonical_toml(&self) -> Result<String> {
        encode(self)
    }

    pub fn merge(base: &Self, left: &Self, right: &Self) -> Result<Self> {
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
