//! The variables of a layout as one machine sees them: the layout's default, this machine's
//! override in `local.toml`, the value that results, and which landings and connections need it.
//!
//! A variable is listed when the layout gives it a default, this machine overrides it, or a
//! binding's root or a connection of one of its landings names it, directly or through another
//! variable. One that nothing gives a value has `value: None`: the landings that need it wait.
use super::{
    expand::{expand_layout, LayoutState, Rules, Status},
    local::Selection,
};
use crate::{
    format_v1::Layout,
    v2::{
        compose::{self, references},
        contract::Code,
        library::Reviewed,
    },
    Result,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Variable {
    pub name: String,
    /// `[vars]` of the layout, as written.
    pub default: Option<String>,
    /// `[vars]` of `local.toml`, as written. Wins over the default.
    pub local: Option<String>,
    /// What it stands for here: an absolute path, or the text. `None`: no usable value.
    pub value: Option<String>,
    /// Landings that are not written without it.
    pub targets: BTreeSet<String>,
    /// Connections that name it.
    pub mcp: BTreeSet<String>,
}

pub fn variables(
    view: &Reviewed<'_>,
    layout: &str,
    home: &Path,
    selection: &Selection,
    rules: &Rules,
) -> Result<Vec<Variable>> {
    let expansion = expand_layout(view, layout, home, selection, rules)?;
    if let LayoutState::Missing { available } = &expansion.state {
        return Err(Code::NotFound
            .err("there is no such layout")
            .details(serde_json::json!({"layout": layout, "available": available})));
    }
    let spec: Layout = view.parse(&format!("layouts/{layout}.toml"))?;
    // A root that waits for a variable has no binding to ask for its connections: expand once
    // more with something in the place of each missing one.
    let mut probe = selection.clone();
    let bound = loop {
        let expansion = expand_layout(view, layout, home, &probe, rules)?;
        let missing: BTreeSet<String> = expansion
            .landings
            .iter()
            .filter_map(|l| match &l.status {
                Status::Pending { missing } => Some(missing.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        let before = probe.vars.clone();
        for name in missing {
            probe.vars.insert(name, "~".into());
        }
        if probe.vars == before {
            break expansion;
        }
    };

    let mut out: BTreeMap<String, Variable> = BTreeMap::new();
    for name in spec.vars.keys().chain(selection.vars.keys()) {
        out.entry(name.clone()).or_default();
    }
    let raw = |name: &str| selection.vars.get(name).or_else(|| spec.vars.get(name));
    let closure = |names: BTreeSet<String>| {
        let mut seen = BTreeSet::new();
        let mut queue: Vec<String> = names.into_iter().collect();
        while let Some(name) = queue.pop() {
            if let Some(value) = raw(&name) {
                queue.extend(
                    references(value)
                        .map(str::to_owned)
                        .filter(|n| !seen.contains(n)),
                );
            }
            seen.insert(name);
        }
        seen
    };
    for landing in &bound.landings {
        let root = spec
            .targets
            .iter()
            .filter(|t| t.id == landing.binding)
            .flat_map(|t| references(&t.home))
            .map(str::to_owned)
            .collect();
        for name in closure(root) {
            let row = out.entry(name).or_default();
            row.targets.insert(landing.id.clone());
        }
        let Some(target) = &landing.target else {
            continue;
        };
        for (id, names) in compose::variables(view, target)? {
            for name in closure(names) {
                let row = out.entry(name).or_default();
                row.targets.insert(landing.id.clone());
                row.mcp.insert(id.clone());
            }
        }
    }
    view.recheck()?;
    Ok(out
        .into_iter()
        .map(|(name, row)| Variable {
            default: spec.vars.get(&name).cloned(),
            local: selection.vars.get(&name).cloned(),
            value: expansion.vars.get(&name).cloned(),
            name,
            ..row
        })
        .collect())
}
