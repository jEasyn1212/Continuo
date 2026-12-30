//! What the library holds already of the things a scan finds. A second batch reads the same
//! places again: what is in the library is recognised by its content, whatever it is called
//! there, and a name that means something else now is shown with both texts.
use super::{
    private::{encode_query_value, substitute},
    *,
};
use crate::v2::{adapter::transforms::mcp::find_secret_handles, compose::home, library::Storage};

/// A find the library has. It is not offered again, and nothing about it changes.
#[derive(Debug, Serialize)]
pub struct Existing {
    pub kind: EntryKind,
    /// Its ID in the library; the import may have been told another name than the found one.
    pub id: String,
    pub found_as: String,
    pub sources: Vec<Location>,
    pub compared: Compared,
    /// The sets that use it, and the agents each one limits it to (empty: every agent).
    pub sets: Vec<InSet>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Compared {
    Same,
    /// The connection is the same; its secret values were not looked at.
    ExceptSecrets,
    /// A link to a third-party skill the library has a snapshot of: only the name was read.
    NameOnly,
}

#[derive(Debug, Serialize)]
pub struct InSet {
    pub set: String,
    pub only: Vec<String>,
}

/// One thing that is not the same in the library and where it was found.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Difference {
    /// A file of a skill or a setting of a connection; empty for a note.
    pub path: String,
    pub library: Option<String>,
    pub found: Option<String>,
    /// Why no text is given although there is something.
    pub omitted: Option<Omitted>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Omitted {
    /// The library's copy is encrypted as a whole.
    Encrypted,
    /// The library's is a third-party snapshot.
    ThirdParty,
    /// The name was deleted from the library and stays taken.
    Deleted,
    Secret,
    Binary,
    Large,
    /// Same bytes; only the executable bit differs.
    Permission,
    /// A setting of a connection, by name.
    Setting,
}

const LARGEST: usize = 256 * 1024;

pub(super) struct Held<'a> {
    view: &'a Reviewed<'a>,
    stored: BTreeMap<(EntryKind, String), Storage>,
    /// Plain notes and connections, by ID.
    notes: BTreeMap<String, String>,
    connections: BTreeMap<String, Value>,
    skills: BTreeMap<String, Vec<SkillFile>>,
    sets: BTreeMap<String, Set>,
}

/// A connection the way the library stores it, with every secret as the same placeholder.
fn masked(fields: &Value, agent: Option<&str>) -> Result<(Value, bool)> {
    let mut fields = fields.clone();
    let handles = find_secret_handles(&fields);
    for handle in &handles {
        substitute(
            &mut fields,
            &format!("${{secret:{}}}", handle.0),
            Some("（密钥）"),
        )?;
    }
    namespace(&mut fields, agent);
    Ok((fields, !handles.is_empty()))
}

/// Whether a native string containing `${secret:...}` handles matches a stored library string
/// `held` (where every stored secret handle has already been replaced by `"（密钥）"`).
/// Recognized secrets match only `"（密钥）"`; uncertain fields match `"（密钥）"` (previously
/// encrypted/local-only) or their exact original plain value (previously imported as plain or
/// already in the library).
fn match_string(held: &str, found: &str, ledger: &SecretLedger, used_secret: &mut bool) -> bool {
    if !found.contains("${secret:") {
        return held == found;
    }
    if let Some((f_base, f_query)) = found.split_once('?') {
        let (h_base, h_query) = match held.split_once('?') {
            Some((b, q)) => (b, Some(q)),
            None => (held, None),
        };
        if !match_plain_string(h_base, f_base, ledger, used_secret) {
            return false;
        }
        let h_pairs: Vec<&str> = h_query.map(|q| q.split('&').collect()).unwrap_or_default();
        let mut h_idx = 0usize;
        for f_pair in f_query.split('&') {
            let Some((fk, fv)) = f_pair.split_once('=') else {
                if !h_pairs
                    .get(h_idx)
                    .is_some_and(|h| match_plain_string(h, f_pair, ledger, used_secret))
                {
                    return false;
                }
                h_idx += 1;
                continue;
            };
            if !fv.contains("${secret:") {
                if h_pairs.get(h_idx) != Some(&f_pair) {
                    return false;
                }
                h_idx += 1;
                continue;
            }
            // Secret or uncertain query parameter: may match masked, raw plain (if uncertain),
            // or be omitted (if discarded).
            if let Some(h_pair) = h_pairs.get(h_idx) {
                if let Some((hk, hv)) = h_pair.split_once('=') {
                    if hk == fk {
                        let mut matched = false;
                        let mut local_secret = false;
                        if hv == "（密钥）" {
                            matched = true;
                            local_secret = true;
                        } else if let Some(handle_id) = fv
                            .strip_prefix("${secret:")
                            .and_then(|r| r.strip_suffix('}'))
                        {
                            let rec = ledger.records().iter().find(|r| r.handle.0 == handle_id);
                            if rec.is_some_and(|r| r.uncertain) {
                                if let Some(raw) = ledger.raw_value(&SecretHandle(handle_id.into()))
                                {
                                    if let Ok(raw_s) = std::str::from_utf8(raw.as_bytes()) {
                                        if hv == encode_query_value(raw_s) || hv == raw_s {
                                            matched = true;
                                        }
                                    }
                                }
                            }
                        }
                        if matched {
                            *used_secret |= local_secret;
                            h_idx += 1;
                            continue;
                        }
                    }
                }
            }
            // Treated as discarded (absent from `held`).
            *used_secret = true;
        }
        return h_idx == h_pairs.len();
    }
    match_plain_string(held, found, ledger, used_secret)
}

fn match_plain_string(
    held: &str,
    found: &str,
    ledger: &SecretLedger,
    used_secret: &mut bool,
) -> bool {
    if !found.contains("${secret:") {
        return held == found;
    }
    let handles = find_secret_handles(&Value::String(found.to_owned()));
    let mut all_masked = found.to_owned();
    let mut with_plain = found.to_owned();
    let mut has_detected = false;
    for handle in &handles {
        let token = format!("${{secret:{}}}", handle.0);
        all_masked = all_masked.replace(&token, "（密钥）");
        let rec = ledger.records().iter().find(|r| r.handle == *handle);
        if rec.is_some_and(|r| r.uncertain) {
            if let Some(raw) = ledger.raw_value(handle) {
                if let Ok(raw_s) = std::str::from_utf8(raw.as_bytes()) {
                    with_plain = with_plain.replace(&token, raw_s);
                    continue;
                }
            }
        }
        has_detected = true;
        with_plain = with_plain.replace(&token, "（密钥）");
    }
    if held == all_masked {
        *used_secret = true;
        return true;
    }
    if held == with_plain {
        *used_secret |= has_detected;
        return true;
    }
    false
}

/// True when `v` contains only secret/uncertain placeholders that could be omitted via `Discard`.
fn all_discardable(v: &Value) -> bool {
    match v {
        Value::String(s) => s.contains("${secret:") && !s.contains('?'),
        Value::Object(map) => !map.is_empty() && map.values().all(all_discardable),
        _ => false,
    }
}

fn match_value(held: &Value, found: &Value, ledger: &SecretLedger, used_secret: &mut bool) -> bool {
    match (held, found) {
        (Value::String(h), Value::String(f)) => match_string(h, f, ledger, used_secret),
        (Value::Array(ha), Value::Array(fa)) => {
            ha.len() == fa.len()
                && ha
                    .iter()
                    .zip(fa)
                    .all(|(h, f)| match_value(h, f, ledger, used_secret))
        }
        (Value::Object(hm), Value::Object(fm)) => {
            for (k, hv) in hm {
                let Some(fv) = fm.get(k) else {
                    return false;
                };
                if !match_value(hv, fv, ledger, used_secret) {
                    return false;
                }
            }
            for (k, fv) in fm {
                if !hm.contains_key(k) {
                    if !all_discardable(fv) {
                        return false;
                    }
                    *used_secret = true;
                }
            }
            true
        }
        _ => held == found,
    }
}

fn connection_matches(
    held: &Value,
    fields: &Value,
    agent: Option<&str>,
    ledger: &SecretLedger,
) -> Option<bool> {
    let mut found = fields.clone();
    namespace(&mut found, agent);
    let mut used_secret = false;
    match_value(held, &found, ledger, &mut used_secret).then_some(used_secret)
}

fn namespace(fields: &mut Value, agent: Option<&str>) {
    let own = fields.as_object_mut().and_then(|map| map.remove("x"));
    if let Some(x) = own {
        fields["x"] = match agent {
            Some(agent) => serde_json::json!({ agent: x }),
            None => x,
        };
    }
}

impl<'a> Held<'a> {
    pub fn new(view: &'a Reviewed<'a>, home: &Path) -> Result<Self> {
        let stored = view.stored();
        let mut out = Self {
            view,
            notes: BTreeMap::new(),
            connections: BTreeMap::new(),
            skills: BTreeMap::new(),
            sets: BTreeMap::new(),
            stored: BTreeMap::new(),
        };
        for ((kind, id), _) in stored.iter().filter(|(_, s)| **s == Storage::Plain) {
            match kind {
                EntryKind::Note => {
                    let version = match view.read_note(id)? {
                        Ok((.., version)) | Err((_, version)) => version,
                    };
                    out.notes.insert(id.clone(), version);
                }
                EntryKind::Skill => {
                    let files = view.skill_files(&format!("skills/{id}"))?;
                    out.skills.insert(id.clone(), files);
                }
                EntryKind::Mcp => {
                    let mut fields: Value = view.parse(&format!("mcp/{id}.toml"))?;
                    for key in home::FIELDS {
                        if let Some(value) = fields.get_mut(key) {
                            home::expand(key, value, home);
                        }
                    }
                    out.connections.insert(id.clone(), masked(&fields, None)?.0);
                }
                EntryKind::Set => {
                    out.sets
                        .insert(id.clone(), view.parse(&format!("sets/{id}.toml"))?);
                }
                _ => {}
            }
        }
        out.stored = stored;
        Ok(out)
    }

    /// The entry with the same content: the one of the same name first, else any other.
    pub fn find(
        &self,
        row: &Candidate,
        content: &Content,
        ledgers: &[SecretLedger],
    ) -> Result<Option<(String, Compared)>> {
        fn named<'b, T>(
            all: &'b BTreeMap<String, T>,
            id: &str,
            same: impl Fn(&T) -> bool,
        ) -> Option<&'b String> {
            all.get_key_value(id)
                .into_iter()
                .chain(all)
                .find(|(_, held)| same(held))
                .map(|(id, _)| id)
        }
        let same = |id: &String| (id.clone(), Compared::Same);
        Ok(match content {
            Content::Note(_) => named(&self.notes, &row.id, |sha| *sha == row.sha256).map(same),
            Content::Package(files) => named(&self.skills, &row.id, |held| {
                held.len() == files.len()
                    && held.iter().all(|f| {
                        files.get(&f.path).is_some_and(|b| {
                            b.executable == f.executable && b.entry().sha256 == f.sha256
                        })
                    })
            })
            .map(same),
            Content::Vendor(Import::Ready { plan, .. }) if plan.changes.is_empty() => {
                Some(same(&row.id))
            }
            // A stripped variable slot must not disappear as a match with a
            // stored connection that lacks the rejected field.
            Content::Connection(..) if !row.selectable => None,
            Content::Connection(fields, ledger_idx) => {
                let agent = Some(row.sources[0].agent.as_str());
                let ledger = &ledgers[*ledger_idx];
                self.connections
                    .get_key_value(&row.id)
                    .into_iter()
                    .chain(&self.connections)
                    .find_map(|(id, held)| {
                        let used_secret = connection_matches(held, fields, agent, ledger)?;
                        let compared = match used_secret {
                            true => Compared::ExceptSecrets,
                            false => Compared::Same,
                        };
                        Some((id.clone(), compared))
                    })
            }
            Content::Local
                if row.external.is_some()
                    && self.stored.get(&(EntryKind::Skill, row.id.clone()))
                        == Some(&Storage::ThirdParty) =>
            {
                Some((row.id.clone(), Compared::NameOnly))
            }
            _ => None,
        })
    }

    pub fn existing(&self, row: Candidate, id: String, compared: Compared) -> Existing {
        let sets = self
            .sets
            .iter()
            .filter(|(_, set)| {
                let has = |list: &[String]| list.contains(&id);
                match row.kind {
                    EntryKind::Note => {
                        has(&set.always)
                            || has(&set.manual)
                            || set.on_demand.iter().any(|d| d.note == id)
                    }
                    EntryKind::Skill => has(&set.skills),
                    EntryKind::Mcp => has(&set.mcp),
                    _ => false,
                }
            })
            .map(|(name, set)| InSet {
                set: name.clone(),
                only: set.only.agents(row.kind, &id).unwrap_or_default().to_vec(),
            })
            .collect();
        Existing {
            kind: row.kind,
            id,
            found_as: row.id,
            sources: row.sources,
            compared,
            sets,
        }
    }

    /// What differs between the entry that has this name and the find, for a person to compare.
    /// Secret values never get this far; text that looks like one is left out.
    pub fn differences(
        &self,
        row: &Candidate,
        content: &Content,
        ledgers: &[SecretLedger],
    ) -> Result<Vec<Difference>> {
        let id = &row.id;
        let whole = |omitted| {
            vec![Difference {
                omitted: Some(omitted),
                ..Difference::default()
            }]
        };
        match self.stored.get(&(row.kind, id.clone())) {
            None => return Ok(whole(Omitted::Deleted)),
            Some(Storage::Encrypted) => return Ok(whole(Omitted::Encrypted)),
            Some(Storage::ThirdParty) => return Ok(whole(Omitted::ThirdParty)),
            Some(_) => {}
        }
        let pair = |path: &str, held: Option<&RepoBlob>, found: Option<&RepoBlob>| {
            let text = |blob: Option<&RepoBlob>| match blob {
                None => Ok(None),
                Some(blob) if blob.content.len() > LARGEST => Err(Omitted::Large),
                Some(blob) => match std::str::from_utf8(&blob.content) {
                    Err(_) => Err(Omitted::Binary),
                    Ok(_)
                        if redact::suspect(&blob.content).is_some()
                            || ledgers.iter().any(|l| l.leaks_into(&blob.content)) =>
                    {
                        Err(Omitted::Secret)
                    }
                    Ok(text) => Ok(Some(text.to_owned())),
                },
            };
            let out = |library, found, omitted| Difference {
                path: path.to_owned(),
                library,
                found,
                omitted,
            };
            if held.map(|b| &b.content) == found.map(|b| &b.content) {
                return out(None, None, Some(Omitted::Permission));
            }
            match (text(held), text(found)) {
                (Ok(library), Ok(found)) => out(library, found, None),
                (Err(why), _) | (_, Err(why)) => out(None, None, Some(why)),
            }
        };
        Ok(match content {
            Content::Note(text) => {
                let held = self.view.read(&format!("notes/{id}.md"))?;
                vec![pair("", Some(&held), Some(&RepoBlob::text(text.clone())))]
            }
            // Values of a native connection are never serialized, also those that do not look
            // like a secret: only which settings differ.
            Content::Connection(fields, ledger_idx) => {
                let agent = Some(row.sources[0].agent.as_str());
                let ledger = &ledgers[*ledger_idx];
                let mut found = fields.clone();
                namespace(&mut found, agent);
                let held = &self.connections[id];
                let keys = |v: &Value| v.as_object().map(|m| m.keys().cloned().collect::<Vec<_>>());
                keys(held)
                    .into_iter()
                    .chain(keys(&found))
                    .flatten()
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .filter(|key| match (held.get(key), found.get(key)) {
                        (Some(hv), Some(fv)) => {
                            let mut used = false;
                            !match_value(hv, fv, ledger, &mut used)
                        }
                        (None, Some(fv)) => !all_discardable(fv),
                        (Some(_), None) => true,
                        (None, None) => false,
                    })
                    .map(|path| Difference {
                        path,
                        omitted: Some(Omitted::Setting),
                        ..Difference::default()
                    })
                    .collect()
            }
            Content::Package(files) => {
                let held = self
                    .skills
                    .get(id)
                    .into_iter()
                    .flatten()
                    .map(|f| {
                        let blob = self.view.read(&format!("skills/{id}/{}", f.path))?;
                        Ok((f.path.clone(), blob))
                    })
                    .collect::<Result<BTreeMap<_, _>>>()?;
                held.keys()
                    .chain(files.keys())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .filter(|path| held.get(*path) != files.get(*path))
                    .map(|path| pair(path, held.get(path), files.get(path)))
                    .collect()
            }
            _ => vec![],
        })
    }
}
