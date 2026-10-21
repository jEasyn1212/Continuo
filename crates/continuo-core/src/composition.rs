//! Portable prompt composition. Reference/skill bodies never enter resident instructions.
use crate::{
    adapters::AgentAdapter, capability, identity, model::Event, store::Store, Error, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Text {
    pub description: String,
    pub body: String,
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    pub description: String,
    pub identity_id: Option<String>,
    pub prompt_ids: Vec<String>,
    pub reference_ids: Vec<String>,
    pub capability_ids: Vec<String>,
    pub mcp_ids: Vec<String>,
}
fn ids(items: &[String]) -> Result<()> {
    let mut seen = BTreeSet::new();
    if items.len() > 64
        || items.iter().any(|id| {
            Uuid::parse_str(id).ok().map(|u| u.to_string()).as_ref() != Some(id) || !seen.insert(id)
        })
    {
        return Err(Error::new(
            "invalid_composition",
            "Bindings require at most 64 unique canonical UUIDs",
        ));
    }
    Ok(())
}
pub fn validate(kind: &str, data: &Value) -> Result<()> {
    if ["prompt", "reference"].contains(&kind) {
        let p: Text = serde_json::from_value(data.clone())?;
        if p.description.len() > 8192
            || p.body.len() > 65536
            || p.body.contains('\0')
            || p.body.contains("<!-- continuo:identity:")
        {
            return Err(Error::new(
                "invalid_composition",
                "Description max 8 KiB; body max 64 KiB; reserved markers and NUL are forbidden",
            ));
        }
    }
    if kind == "preset" {
        let p: Preset = serde_json::from_value(data.clone())?;
        if p.description.len() > 8192 {
            return Err(Error::new("invalid_composition", "Description max 8 KiB"));
        }
        for list in [
            &p.prompt_ids,
            &p.reference_ids,
            &p.capability_ids,
            &p.mcp_ids,
        ] {
            ids(list)?;
        }
        if let Some(id) = p.identity_id {
            ids(&[id])?;
        }
    }
    Ok(())
}
pub fn live(store: &Store, id: &str, kind: &str) -> Result<Event> {
    let view = store.get(id)?;
    if view.kind != kind || view.conflicted || view.heads[0].deleted {
        return Err(Error::new(
            "composition_unavailable",
            "A linked record is deleted, conflicted or has the wrong kind",
        )
        .details(json!({"id":id,"kind":kind})));
    }
    Ok(view.heads[0].clone())
}
pub(crate) fn validate_local(store: &Store, event: &Event) -> Result<()> {
    if event.kind != "preset" || event.deleted {
        return Ok(());
    }
    let p: Preset = serde_json::from_value(event.data.clone())?;
    if let Some(id) = p.identity_id {
        live(store, &id, "identity")?;
    }
    for (kind, list) in [
        ("prompt", p.prompt_ids),
        ("reference", p.reference_ids),
        ("capability", p.capability_ids),
        ("mcp", p.mcp_ids),
    ] {
        for id in list {
            live(store, &id, kind)?;
        }
    }
    Ok(())
}
#[derive(Serialize)]
pub struct Composition {
    pub source: Event,
    pub instructions: String,
    pub prompts: Vec<Event>,
    pub references: Vec<Event>,
    pub capabilities: Vec<Event>,
    pub mcp_ids: Vec<String>,
    pub versions: Vec<Value>,
}
fn union(a: &mut Vec<String>, b: Vec<String>) {
    for id in b {
        if !a.contains(&id) {
            a.push(id);
        }
    }
}
pub fn compose(store: &Store, id: &str, adapter: &dyn AgentAdapter) -> Result<Composition> {
    let view = store.get(id)?;
    let source = live(store, id, &view.kind)?;
    let mut p = identity::Profile::default();
    let mut versions = vec![json!({"id":id,"revision":source.revision})];
    if source.kind == "identity" {
        p = identity::Profile::parse(&source.data)?;
    } else if source.kind == "preset" {
        let preset: Preset = serde_json::from_value(source.data.clone())?;
        if let Some(identity_id) = preset.identity_id {
            let e = live(store, &identity_id, "identity")?;
            versions.push(json!({"id":e.entity_id,"revision":e.revision}));
            p = identity::Profile::parse(&e.data)?;
        }
        union(&mut p.prompt_ids, preset.prompt_ids);
        union(&mut p.reference_ids, preset.reference_ids);
        union(&mut p.capability_ids, preset.capability_ids);
        union(&mut p.mcp_ids, preset.mcp_ids);
    } else {
        return Err(Error::new(
            "invalid_composition",
            "Choose an identity or preset",
        ));
    }
    let mut instructions = p.instructions;
    let mut prompts = vec![];
    let mut references = vec![];
    for (kind, list, output) in [
        ("prompt", p.prompt_ids, &mut prompts),
        ("reference", p.reference_ids, &mut references),
    ] {
        for id in list {
            let e = live(store, &id, kind)?;
            let text: Text = serde_json::from_value(e.data.clone())?;
            if kind == "prompt" {
                instructions.push_str(&format!("\n\n{}", text.body));
            }
            versions.push(json!({"id":e.entity_id,"revision":e.revision}));
            output.push(e);
        }
    }
    let prepared = capability::prepare_inner(store, &p.capability_ids, adapter)?;
    let mut capabilities = vec![];
    for a in prepared["applications"].as_array().unwrap() {
        let e = live(store, a["id"].as_str().unwrap(), "capability")?;
        versions.push(json!({"id":e.entity_id,"revision":e.revision}));
        capabilities.push(e);
    }
    for id in &p.mcp_ids {
        let e = live(store, id, "mcp")?;
        versions.push(json!({"id":e.entity_id,"revision":e.revision}));
    }
    if instructions.len() > 131072
        || instructions.contains('\0')
        || instructions.contains("<!-- continuo:identity:")
    {
        return Err(Error::new(
            "invalid_composition",
            "Resident prompts exceed 128 KiB or contain reserved markers",
        ));
    }
    Ok(Composition {
        source,
        instructions,
        prompts,
        references,
        capabilities,
        mcp_ids: p.mcp_ids,
        versions,
    })
}
/// Index only. Never returns reference or skill bodies in resident text.
pub fn index_instruction(composed: &Composition) -> String {
    let mut text = composed.instructions.clone();
    if !composed.references.is_empty() || !composed.capabilities.is_empty() {
        text.push_str("\n\nRead the following resources only when their described purpose is relevant. Do not preload their bodies.\n");
    }
    for e in &composed.references {
        text.push_str(&format!(
            "- Reference {}: {}. Read using continuo_reference_read, id {}.\n",
            one_line(&e.name),
            one_line(e.data["description"].as_str().unwrap_or("")),
            e.entity_id
        ));
    }
    for e in &composed.capabilities {
        text.push_str(&format!(
            "- Skill {}: {}. Read using continuo_capability_inspect, id {}.\n",
            one_line(&e.name),
            one_line(e.data["description"].as_str().unwrap_or("")),
            e.entity_id
        ));
    }
    text
}
pub fn one_line(text: &str) -> String {
    text.lines()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('@', "＠")
        .replace('<', "＜")
        .replace('>', "＞")
        .chars()
        .take(512)
        .collect()
}
