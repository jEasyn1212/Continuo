//! A lookup failure does not turn an approved entry into a new one. Recreate only
//! missing objects, from the exact revision the receipt-backed landing approved.
use super::{
    slot_key,
    store::{StoredLanding, StoredSkill},
    texts::{self, Lost, TextId},
    Ledger, Slot,
};
use crate::{
    v2::{
        contract::{sha256_hex, TxLock},
        git::publish::Staging,
        sync::Hooks,
    },
    Result,
};

impl Ledger {
    pub(crate) fn repair(&self, lock: &TxLock, staging: &Staging, hooks: &dyn Hooks) -> Result<()> {
        let paths = lock.paths();
        for (target, (name, _)) in &self.kept.unavailable {
            let Ok(bytes) = texts::read(paths, name) else {
                continue;
            };
            let Ok(landing) = serde_json::from_slice::<StoredLanding>(&bytes) else {
                continue;
            };
            let restore = |id: &TextId, content: &[u8]| -> Result<()> {
                if sha256_hex(content) == id.sha256() {
                    texts::restore(lock, id, content)?;
                }
                Ok(())
            };
            let t = &landing.target;
            let notes = t
                .always
                .iter()
                .map(|n| (Slot::Always, &n.id, &n.body))
                .chain(t.on_demand.iter().map(|n| (Slot::OnDemand, &n.id, &n.body)));
            for (slot, id, body) in notes {
                if texts::read(paths, body) != Err(Lost::Gone) {
                    continue;
                }
                let Some(commit) = landing.commits.get(&slot_key(slot, id)) else {
                    continue;
                };
                let Ok(Some(raw)) = staging.clear(commit, &format!("notes/{id}.md")) else {
                    continue;
                };
                let Ok(text) = std::str::from_utf8(&raw) else {
                    continue;
                };
                if let Ok((_, words)) = crate::format_v1::split_note(id, text) {
                    restore(body, words.as_bytes())?;
                }
            }
            let skill = |s: &StoredSkill, commit: &str| -> Result<()> {
                if texts::read(paths, &s.files) != Err(Lost::Gone) {
                    return Ok(());
                }
                let Ok(pairs) = hooks.landings(commit) else {
                    return Ok(());
                };
                let matches = pairs
                    .iter()
                    .filter(|(_, t)| t.id == *target)
                    .flat_map(|(_, t)| &t.skills);
                for found in matches.filter(|a| a.id == s.id && a.sha256 == s.sha256) {
                    restore(&s.files, &serde_json::to_vec(&found.files)?)?;
                }
                Ok(())
            };
            for s in &t.skills {
                if let Some(commit) = landing.commits.get(&slot_key(Slot::Skill, &s.id)) {
                    skill(s, commit)?;
                }
            }
            for b in landing.bound.values().flatten() {
                skill(&b.skill, &b.commit)?;
            }
        }
        Ok(())
    }
}
