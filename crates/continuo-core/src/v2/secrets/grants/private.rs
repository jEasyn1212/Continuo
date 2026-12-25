//! Wipe host-owned temporaries on every exit, including validation errors.
//! A3 owns its own journal, backups and baselines.
use super::*;
use zeroize::Zeroize;

fn wipe(node: &mut Option<NodeState>) {
    if let Some(NodeState::File { content, .. }) = node {
        content.zeroize();
    }
}
fn wipe_json(value: &mut Value) {
    match value {
        Value::String(text) => text.zeroize(),
        Value::Array(items) => items.iter_mut().for_each(wipe_json),
        Value::Object(map) => map.values_mut().for_each(wipe_json),
        _ => {}
    }
}
impl Drop for Route {
    fn drop(&mut self) {
        wipe(&mut self.before);
    }
}
impl Route {
    /// The file has `after` now, and Continuo's members in it are `owners`.
    pub fn wrote(&mut self, after: &Option<NodeState>, owners: &[Fragment]) {
        wipe(&mut self.before);
        self.before.clone_from(after);
        self.owners = owners.to_vec();
    }
}

pub(super) struct Op(pub FileOp);
impl Drop for Op {
    fn drop(&mut self) {
        if let FileOp::StructKey {
            value: Some(value), ..
        } = &mut self.0
        {
            wipe_json(value);
        }
    }
}

pub(super) struct Node(pub Option<NodeState>);
impl Drop for Node {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

pub(super) struct Json(pub Value);
impl Drop for Json {
    fn drop(&mut self) {
        wipe_json(&mut self.0);
    }
}

/// Names of secrets with their values.
pub(super) struct Pairs(pub Vec<(String, String)>);
impl Drop for Pairs {
    fn drop(&mut self) {
        self.0.iter_mut().for_each(|(_, value)| value.zeroize());
    }
}

#[derive(Default)]
pub(super) struct Writes(pub Changeset);
impl Drop for Writes {
    fn drop(&mut self) {
        for change in &mut self.0.changes {
            wipe(&mut change.before);
            wipe(&mut change.after);
        }
    }
}
