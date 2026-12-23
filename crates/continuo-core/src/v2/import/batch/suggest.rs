//! Where each find is suggested to go, from where it was found: only what several agents share
//! is proposed for everyone, what one persona's profiles hold is proposed for that persona, and
//! what a single agent has stays with that agent (core-model 6.6). A suggestion is advice with
//! its reason; the person's [`Choice`] decides.
use super::*;

/// Proposed destination of one candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Suggestion {
    pub set: String,
    /// Agents to limit it to; empty: every agent the set reaches.
    pub only: Vec<String>,
    pub basis: Basis,
    /// The same in a sentence, for the person choosing.
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    /// The same content was found in several agents or several personas.
    Shared,
    /// Every place it was found in belongs to one persona.
    Persona,
    /// Found in one agent only.
    OneAgent,
}

impl Suggestion {
    /// Whether `choice` shows the entry to more agents or personas than this suggestion does.
    pub(super) fn widened_by(&self, choice: &Choice, common: &str) -> bool {
        let personas = self.set != common && choice.set != self.set;
        let agents = !self.only.is_empty()
            && (choice.only.is_empty() || choice.only.iter().any(|a| !self.only.contains(a)));
        personas || agents
    }
}

/// `None` as a persona: found where every persona reads it.
fn suggest(row: &Candidate, common: &str) -> Suggestion {
    let agents: BTreeSet<&str> = row.sources.iter().map(|s| s.agent.as_str()).collect();
    let personas: BTreeSet<Option<&str>> =
        row.sources.iter().map(|s| s.persona.as_deref()).collect();
    let names = agents.iter().copied().collect::<Vec<_>>().join("、");
    let one_agent = agents.len() == 1;
    let only = || agents.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
    match personas.iter().copied().collect::<Vec<_>>().as_slice() {
        [Some(set)] if *set != common => {
            // Text of one persona is what the whole persona should follow; a skill or a
            // connection that one agent has is not installed for the others unasked.
            let limited = one_agent && row.kind != EntryKind::Note;
            Suggestion {
                set: (*set).to_owned(),
                only: if limited { only() } else { vec![] },
                basis: Basis::Persona,
                reason: if limited {
                    format!("只在 {names} 的 {set} 配置里出现")
                } else {
                    format!("来自 {set} 的配置（{names}）")
                },
            }
        }
        _ if !one_agent => Suggestion {
            set: common.to_owned(),
            only: vec![],
            basis: Basis::Shared,
            // A third-party skill may come in one version per agent.
            reason: if row.pins.len() > 1 {
                format!("{names} 都在用")
            } else {
                format!("{names} 里内容相同")
            },
        },
        many => Suggestion {
            set: common.to_owned(),
            only: only(),
            basis: Basis::OneAgent,
            reason: if many.len() > 1 {
                format!("{names} 的几份配置里内容相同，其他 agent 没有")
            } else {
                format!("只在 {names} 出现")
            },
        },
    }
}

impl Inventory {
    pub(super) fn suggest(&mut self, common: &str) {
        for Found { row, .. } in &mut self.found {
            if row.column == Column::Local {
                continue;
            }
            let suggestion = suggest(row, common);
            if matches!(row.column, Column::Common | Column::Persona { .. }) {
                row.column = if suggestion.set == common {
                    Column::Common
                } else {
                    Column::Persona {
                        set: suggestion.set.clone(),
                    }
                };
            }
            // Text several agents share is not called after one of them.
            let agents: BTreeSet<&str> = row.sources.iter().map(|s| s.agent.as_str()).collect();
            if row.kind == EntryKind::Note
                && agents.len() > 1
                && agents.iter().any(|a| row.id.starts_with(a))
            {
                let owner = if suggestion.set == common {
                    "shared"
                } else {
                    &suggestion.set
                };
                let id = format!("{owner}-instructions");
                if is_id(&id) {
                    row.id = id;
                }
            }
            row.suggestion = Some(suggestion);
        }
        self.name_apart();
    }

    /// Two agents call their own instructions by the same ID: tell notes apart by where they
    /// came from. Skills and connections keep the name their agent knows them by, so those are
    /// left for the person.
    fn name_apart(&mut self) {
        let mut groups = BTreeMap::<(EntryKind, String), Vec<usize>>::new();
        for (index, Found { row, .. }) in self.found.iter().enumerate() {
            groups
                .entry((row.kind, row.id.clone()))
                .or_default()
                .push(index);
        }
        let mut taken: BTreeSet<(EntryKind, String)> = groups.keys().cloned().collect();
        for ((kind, id), rows) in groups.iter().filter(|(_, rows)| rows.len() > 1) {
            let named = |parts: fn(&Location) -> [Option<&str>; 2]| -> Vec<String> {
                rows.iter()
                    .map(|i| {
                        let source = &self.found[*i].row.sources[0];
                        std::iter::once(id.as_str())
                            .chain(parts(source).into_iter().flatten())
                            .collect::<Vec<_>>()
                            .join("-")
                    })
                    .collect()
            };
            let free = |ids: &Vec<String>| {
                ids.iter().collect::<BTreeSet<_>>().len() == ids.len()
                    && ids.iter().all(|new| {
                        is_id(new) && (new == id || !taken.contains(&(*kind, new.clone())))
                    })
            };
            let chosen = (*kind == EntryKind::Note)
                .then(|| {
                    [
                        named(|s| [s.persona.as_deref().or(s.profile.as_deref()), None]),
                        named(|s| [Some(&s.agent), None]),
                        named(|s| {
                            [
                                Some(&s.agent),
                                s.persona.as_deref().or(s.profile.as_deref()),
                            ]
                        }),
                    ]
                    .into_iter()
                    .find(free)
                })
                .flatten();
            for (at, index) in rows.iter().enumerate() {
                let row = &mut self.found[*index].row;
                match &chosen {
                    Some(ids) => {
                        taken.insert((*kind, ids[at].clone()));
                        row.id = ids[at].clone();
                    }
                    None if row.column != Column::Local => {
                        row.column = attention("同名但内容不同，请分别选择 ID");
                    }
                    None => (),
                }
            }
        }
    }
}
