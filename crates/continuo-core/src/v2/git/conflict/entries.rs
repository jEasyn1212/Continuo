// Merge at the format's logical ID boundary. Work on Git entries (OID + mode)
// until a changed blob is actually needed. In particular a vendor lock cannot be
// accepted separately from one of its variants.
type Tree = BTreeMap<String, Entry>;
type Groups = BTreeMap<String, Tree>;

/// Source paths mapped to host-owned revision digests. Include pending edits and
/// debounced saves. Only the host can read or discard the original drafts.
pub type Drafts = BTreeMap<String, String>;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub enum Side {
    Local,
    Remote,
}

/// Return the stable logical entry ID, shared by plaintext, ciphertext, tombstones
/// and (for skills) installation metadata. README is derived.
pub fn logical_entry(path: &str) -> Option<String> {
    let parts: Vec<_> = path.split('/').collect();
    let id = |name: &str| name.split('.').next().unwrap_or_default().to_string();
    Some(match parts.as_slice() {
        ["README.md"] => return None,
        ["deleted", kind, file] => format!("{kind}/{}", id(file)),
        ["skills" | "vendor" | "skills.d", name, ..] => format!("skills/{}", id(name)),
        ["notes" | "mcp" | "layouts" | "sets" | "adapters", file] => {
            format!("{}/{}", parts[0], id(file))
        }
        ["secrets", file] if file.ends_with(".age") => format!("secrets/{}", id(file)),
        _ => path.to_owned(),
    })
}

fn grouped(tree: &Tree) -> Groups {
    let mut groups = Groups::new();
    for (path, entry) in tree {
        if let Some(key) = logical_entry(path) {
            groups
                .entry(key)
                .or_default()
                .insert(path.clone(), entry.clone());
        }
    }
    groups
}

fn parse_list<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| toml::from_str(text).ok())
        .ok_or_else(|| Code::InvalidFormat.err("invalid structured library entry"))
}

#[derive(Default)]
struct Merge {
    conflicts: BTreeSet<String>,
    drafts: BTreeSet<String>,
    take_remote: BTreeSet<String>,
    lists: BTreeMap<String, RepoBlob>,
}

impl Staging {
    fn entries(&self, commit: &str) -> Result<Tree> {
        self.checked_entries(commit, false)
    }
    fn checked_entries(&self, commit: &str, historical: bool) -> Result<Tree> {
        let mut tree = Tree::new();
        let mut names = BTreeSet::new();
        let mut entries = ls_tree(&self.git, &self.dir, commit)?;
        // Only deletion-marker comparisons against already scanned history.
        if historical {
            crate::v2::git::control::project_paths(&mut entries)?;
        }
        for e in entries {
            if !e.regular() || !safe_relative(&e.path) || !names.insert(e.path.to_lowercase()) {
                return Err(Code::ScanRejected.err("unsafe entry or ambiguous repository path"));
            }
            tree.insert(e.path.clone(), e);
        }
        Ok(tree)
    }

    fn blob(&self, entry: &Entry) -> Result<RepoBlob> {
        let content = read_blobs(&self.git, &self.dir, &[&entry.oid], MAX_BLOB)?
            .remove(&entry.oid)
            .ok_or_else(|| Code::TooLarge.err("repository blob exceeds the limit"))?;
        Ok(RepoBlob {
            content,
            executable: entry.mode == "100755",
        })
    }

    fn merge_list(
        &self,
        key: &str,
        base: &Tree,
        left: &Tree,
        right: &Tree,
    ) -> Result<Option<(String, RepoBlob)>> {
        let path = if let Some(id) = key.strip_prefix("skills/") {
            format!("skills.d/{id}.toml")
        } else if key.starts_with("sets/") {
            format!("{key}.toml")
        } else {
            return Ok(None);
        };
        let (Some(l), Some(r)) = (left.get(&path), right.get(&path)) else {
            return Ok(None);
        };
        // A concurrent edit to the package body still conflicts, even when
        // both machines also happened to modify the installation manifest.
        if [left, right].iter().any(|side| {
            side.iter()
                .filter(|(p, _)| **p != path)
                .ne(base.iter().filter(|(p, _)| **p != path))
        }) {
            return Ok(None);
        }
        let original = base
            .get(&path)
            .map(|e| self.blob(e))
            .transpose()?
            .unwrap_or_else(|| RepoBlob::text(""));
        let left = self.blob(l)?;
        let right = self.blob(r)?;
        let text = |bytes| {
            std::str::from_utf8(bytes)
                .map_err(|_| Code::InvalidFormat.err("expected a UTF-8 reference list"))
        };
        match crate::format_v1::merge_list(
            &path,
            text(&original.content)?,
            text(&left.content)?,
            text(&right.content)?,
        ) {
            Ok(value) => Ok(Some((path, RepoBlob::text(value)))),
            Err(e) if Code::InvalidFormat.is(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn compare_entries(
        &self,
        base: &Tree,
        local: &Tree,
        remote: &Tree,
        drafts: &Drafts,
    ) -> Result<Merge> {
        let (base, left, right) = (grouped(base), grouped(local), grouped(remote));
        let mut pending = BTreeSet::new();
        for (path, version) in drafts {
            if !safe_relative(path) || version.is_empty() {
                return Err(
                    Code::InvalidParams.err("source drafts need a relative path and revision")
                );
            }
            if let Some(key) = logical_entry(path) {
                pending.insert(key);
            }
        }
        let mut result = Merge::default();
        let empty = Tree::new();
        for key in base.keys().chain(right.keys()).collect::<BTreeSet<_>>() {
            let original = base.get(key).unwrap_or(&empty);
            let mine = left.get(key).unwrap_or(&empty);
            let theirs = right.get(key).unwrap_or(&empty);
            if original == theirs {
                continue;
            }
            if pending.contains(key) {
                result.drafts.insert(key.clone());
            } else if mine == original {
                result.take_remote.insert(key.clone());
            } else if let Some((path, blob)) = self.merge_list(key, original, mine, theirs)? {
                result.lists.insert(path, blob);
            } else {
                result.conflicts.insert(key.clone());
            }
        }
        Ok(result)
    }

    fn readme(&self, tree: &Tree) -> Result<RepoBlob> {
        let header = tree
            .get("continuo.toml")
            .ok_or_else(|| Code::InvalidFormat.err("library header missing"))?;
        let header: crate::format_v1::Header = parse_list(&self.blob(header)?.content)?;
        let mut text = format!("# Continuo\n\nCommon set: `{}`\n", header.common);
        for (path, e) in tree {
            if !path.starts_with("layouts/") {
                continue;
            }
            let layout: crate::format_v1::Layout = parse_list(&self.blob(e)?.content)?;
            text.push_str(&format!(
                "\n## `{}`\n\n",
                path.trim_start_matches("layouts/")
                    .trim_end_matches(".toml")
            ));
            for t in layout.targets {
                let sets = t.set.map(|set| format!(" + `{set}`")).unwrap_or_default();
                text.push_str(&format!("- `{}` → `{}`{sets}\n", t.id, header.common));
                for (profile, set) in t.native_profiles.unwrap_or_default() {
                    text.push_str(&format!(
                        "  - `{}/{profile}` → `{}` + `{set}`\n",
                        t.id, header.common
                    ));
                }
            }
        }
        Ok(RepoBlob::text(text))
    }

    fn merged_changes(
        &self,
        parent: &str,
        mut merge: Merge,
        choices: &BTreeMap<String, Side>,
        local: &Tree,
        remote: &Tree,
    ) -> Result<RepoChangeset> {
        if !merge.drafts.is_empty() || choices.keys().ne(merge.conflicts.iter()) {
            return Err(Code::Blocked
                .err("resolve all entry conflicts and review overlapping drafts first"));
        }
        for (key, side) in choices {
            if *side == Side::Remote {
                merge.take_remote.insert(key.clone());
            }
        }
        let take =
            |path: &str| logical_entry(path).is_some_and(|key| merge.take_remote.contains(&key));
        let mut tree: Tree = local
            .iter()
            .filter(|(path, _)| !take(path))
            .map(|(p, e)| (p.clone(), e.clone()))
            .collect();
        tree.extend(
            remote
                .iter()
                .filter(|(path, _)| take(path))
                .map(|(p, e)| (p.clone(), e.clone())),
        );
        merge.lists.insert("README.md".into(), self.readme(&tree)?);
        let mut changes = Vec::new();
        for path in tree.keys().chain(local.keys()).collect::<BTreeSet<_>>() {
            let after = if let Some(blob) = merge.lists.remove(path) {
                Some(blob)
            } else if local.get(path) == tree.get(path) {
                continue;
            } else {
                tree.get(path).map(|entry| self.blob(entry)).transpose()?
            };
            changes.push(RepoFileChange {
                path: path.clone(),
                before: local
                    .get(path)
                    .map(|e| self.blob(e).map(|b| b.entry()))
                    .transpose()?,
                after,
            });
        }
        for (path, blob) in merge.lists {
            changes.push(RepoFileChange {
                path,
                before: None,
                after: Some(blob),
            });
        }
        Ok(RepoChangeset {
            message: "merge: reconcile library entries".into(),
            parent: Some(parent.into()),
            changes,
        })
    }
}

/// What was encrypted, and what says who may read or run something, never goes without the
/// marker it should have.
fn plain(key: &str, files: &Tree) -> bool {
    !key.starts_with("adapters/")
        && !key.starts_with("secrets/")
        && !files.keys().any(|path| path.ends_with(".age"))
}

const UNMARKED: &str = "a deletion marker stays";

// Validate removals against the actual parent, including a whole skill's
// manifest and all variants. A merge may inherit a tombstone from one parent
// while resolving the other parent's edit in favour of deletion.
impl Staging {
    fn deletion_digest(&self, entries: &Tree) -> Result<String> {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        for (path, e) in entries {
            hash.update(path.as_bytes());
            hash.update([0, u8::from(e.mode == "100755")]);
            hash.update(Sha256::digest(self.blob(e)?.content));
        }
        Ok(format!("{:x}", hash.finalize()))
    }

    fn validate_deletions(&self, base: Option<&str>, head: &str) -> Result<()> {
        self.check_deletions(base, head, None)
    }

    /// With `slips`, what [`Fault`] lists is added there and the check goes on.
    fn check_deletions(
        &self,
        base: Option<&str>,
        head: &str,
        mut slips: Option<&mut Found>,
    ) -> Result<()> {
        // Markers whose text is wrong: taking one away again is no removal of anything.
        let faulty: BTreeSet<(String, String)> = (slips.iter().flat_map(|slips| slips.iter()))
            .filter(|(_, slip)| slip.fault == Fault::Marker)
            .map(|(commit, slip)| (commit.clone(), slip.path.clone()))
            .collect();
        let mut wrong = |commit: &str, path: String, fault: Option<Fault>, reason: &str| {
            match (&mut slips, fault) {
                (Some(slips), Some(fault)) => {
                    let why = match (fault, reason) {
                        (Fault::Removed, UNMARKED) => "的删除标记被拿掉了".into(),
                        _ => format_v1::told(fault),
                    };
                    slips.push((commit.to_owned(), Slip { path, fault, why }));
                    Ok(())
                }
                _ => Err(Code::InvalidFormat.err(reason).details(json!({ "findings": [
                    scan::Finding { path, rule: scan::FORMAT.into(), commit: Some(commit.into()) }
                ]}))),
            }
        };
        for oid in &read(&self.git, &self.dir, |r| r.range(base, head))? {
            let current = grouped(&self.checked_entries(oid, oid != head)?);
            let mut markers = BTreeMap::new();
            for (key, files) in &current {
                if let Some(marker) = files.get(&format!("deleted/{key}.toml")) {
                    if files.len() != 1 {
                        let reason = "deletion marker and live entry coexist";
                        let fault = plain(key, files).then_some(Fault::Marker);
                        wrong(oid, marker.path.clone(), fault, reason)?;
                    }
                    markers.insert(key, marker);
                }
            }
            let mut inherited = BTreeSet::new();
            let mut removed = BTreeMap::new();
            for parent in self.parents(oid)? {
                for (key, files) in grouped(&self.checked_entries(&parent, true)?) {
                    if !matches!(
                        key.split_once('/').map(|(kind, _)| kind),
                        Some(
                            "notes"
                                | "skills"
                                | "mcp"
                                | "layouts"
                                | "sets"
                                | "adapters"
                                | "secrets"
                        )
                    ) || key.contains('.')
                        || key.matches('/').count() != 1
                    {
                        continue;
                    }
                    if !current.contains_key(&key) {
                        let marker = format!("deleted/{key}.toml");
                        let only_marked = files.contains_key(&marker) && files.len() == 1;
                        if only_marked && faulty.contains(&(parent.clone(), marker)) {
                            continue;
                        }
                        let reason = match only_marked {
                            true => UNMARKED,
                            false => "removing a library entry requires a deletion marker",
                        };
                        let fault = plain(&key, &files).then_some(Fault::Removed);
                        wrong(oid, key, fault, reason)?;
                        continue;
                    }
                    if let Some(marker) = markers.get(&key) {
                        if files.get(&marker.path) == Some(*marker) {
                            inherited.insert(key);
                        } else {
                            removed.entry(key).or_insert(files);
                        }
                    }
                }
            }
            for (key, files) in removed {
                if inherited.contains(&key) {
                    continue;
                }
                #[derive(Deserialize)]
                struct Tombstone {
                    previous: String,
                }
                let path = markers[&key].path.clone();
                let plain = plain(&key, &files);
                match parse_list::<Tombstone>(&self.blob(markers[&key])?.content) {
                    Ok(marker) if marker.previous == self.deletion_digest(&files)? => {}
                    Ok(_) => {
                        let reason = "deletion marker differs from the previous entry";
                        wrong(oid, path, plain.then_some(Fault::Digest), reason)?;
                    }
                    Err(e) => wrong(oid, path, plain.then_some(Fault::Marker), &e.message)?,
                }
            }
        }
        Ok(())
    }
}
