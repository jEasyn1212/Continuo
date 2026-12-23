// An entry that one machine deleted and the other one edited. Deleting an entry takes it out of
// the sets in the same commit, so keeping it puts it back into exactly those, and deleting it
// takes it out of whatever the edit had added. The result does not depend on which of the two
// machines decides.

/// A set as people know it: its title, or its ID when it has none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct SetName {
    pub id: String,
    pub title: String,
}

/// What keeping the entry does to the sets that named it before.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Kept {
    /// They name it again, where it was and for the agents it was for.
    pub back: Vec<SetName>,
    /// They were deleted too. A person has to choose another place for the entry.
    pub gone: Vec<SetName>,
    /// The deletion was a rename: they name the new entry and stay as they are.
    pub replaced: Vec<Replaced>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Replaced {
    #[serde(flatten)]
    pub set: SetName,
    pub by: String,
}

/// Kind and ID of an entry a set can name.
fn named(key: &str) -> Option<(EntryKind, &str)> {
    let (dir, id) = key.split_once('/')?;
    let mut kinds = [EntryKind::Note, EntryKind::Skill, EntryKind::Mcp].into_iter();
    Some((kinds.find(|kind| kind.dir() == dir)?, id))
}

fn is_live(tree: &Tree, key: &str) -> bool {
    tree.keys()
        .any(|p| !p.starts_with("deleted/") && logical_entry(p).as_deref() == Some(key))
}

fn set_paths(tree: &Tree) -> impl Iterator<Item = &String> {
    tree.keys().filter(|path| path.starts_with("sets/"))
}

impl Staging {
    fn set(&self, tree: &Tree, path: &str) -> Result<Option<Set>> {
        tree.get(path)
            .map(|entry| parse_list(&self.blob(entry)?.content))
            .transpose()
    }

    /// The sets of this commit that name the entry.
    pub(crate) fn sets_naming(&self, commit: &str, key: &str) -> Result<Vec<SetName>> {
        let Some((kind, id)) = named(key) else {
            return Ok(Vec::new());
        };
        let tree = self.entries(commit)?;
        let mut out = Vec::new();
        for path in set_paths(&tree) {
            let set = self.set(&tree, path)?.unwrap_or_default();
            if set.references(kind, id) {
                out.push(set_name(path, &set));
            }
        }
        Ok(out)
    }

    /// The library before and after the one commit that deleted the entry. `None` when that
    /// cannot be told, as after a second deletion.
    fn deletion(&self, base: &str, tip: &str, key: &str) -> Result<Option<(Tree, Tree)>> {
        let (range, marker) = (format!("{base}..{tip}"), format!("deleted/{key}.toml"));
        let out = trim(self.run(&["rev-list", &range, "--", &marker], None)?)?;
        let mut commits = out.lines();
        let (Some(commit), None) = (commits.next(), commits.next()) else {
            return Ok(None);
        };
        let parents = self.parents(commit)?;
        let [parent] = parents.as_slice() else {
            return Ok(None);
        };
        Ok(Some((
            self.checked_entries(parent, true)?,
            self.checked_entries(commit, true)?,
        )))
    }

    /// Which side of a conflict still has the entry the other one deleted, and what keeping it
    /// does. `None` when both have it.
    pub(crate) fn kept(&self, local: &str, remote: &str, key: &str) -> Result<Option<(Side, Kept)>> {
        let (left, right) = (self.entries(local)?, self.entries(remote)?);
        let (side, keeps, lacks, tip) = match (is_live(&left, key), is_live(&right, key)) {
            (true, false) => (Side::Local, left, right, remote),
            (false, true) => (Side::Remote, right, left, local),
            _ => return Ok(None),
        };
        let mut kept = Kept::default();
        let Some((kind, id)) = named(key) else {
            return Ok(Some((side, kept)));
        };
        let base = self.common_base(local, remote)?;
        let deletion = self.deletion(&base, tip, key)?;
        let base = self.entries(&base)?;
        for path in set_paths(&base) {
            // A reference the edit took out itself is not missed.
            let Some(mine) = self.set(&keeps, path)?.filter(|s| s.references(kind, id)) else {
                continue;
            };
            let named = self.set(&base, path)?.unwrap_or_default();
            if !named.references(kind, id) {
                continue;
            }
            let set = set_name(path, &mine);
            if !lacks.contains_key(path) {
                kept.gone.push(set);
                continue;
            }
            let mut by = None;
            if let Some((before, after)) = &deletion {
                let old = self.set(before, path)?.unwrap_or_default();
                // Taken out on its own before the entry was deleted: that stays.
                if !old.references(kind, id) {
                    continue;
                }
                let new = self.set(after, path)?.unwrap_or_default();
                by = new.named(kind).into_iter().find(|other| {
                    let mut renamed = old.clone();
                    renamed.rewrite(kind, id, Some(other));
                    renamed == new
                });
            }
            match by {
                None => kept.back.push(set),
                Some(by) => kept.replaced.push(Replaced { set, by }),
            }
        }
        Ok(Some((side, kept)))
    }

    /// Bring the sets of a merge in line with what was chosen for entries one side deleted.
    fn settle_sets(
        &self,
        merged: &mut RepoChangeset,
        [local, remote]: [&str; 2],
        choices: &BTreeMap<String, Side>,
    ) -> Result<()> {
        let (left, right) = (self.entries(local)?, self.entries(remote)?);
        for (key, side) in choices {
            let Some((kind, id)) = named(key) else {
                continue;
            };
            let Some((keeps, kept)) = self.kept(local, remote, key)? else {
                continue;
            };
            if *side != keeps {
                for path in set_paths(&left).chain(set_paths(&right)) {
                    self.edit_set(merged, &left, path, |set| set.rewrite(kind, id, None))?;
                }
                continue;
            }
            let from = match keeps {
                Side::Local => &left,
                Side::Remote => &right,
            };
            for name in &kept.back {
                let path = format!("sets/{}.toml", name.id);
                if let Some(from) = self.set(from, &path)? {
                    self.edit_set(merged, &left, &path, |set| set.put_back(kind, id, &from))?;
                }
            }
        }
        Ok(())
    }

    /// Change a set in what a merge is about to commit on top of `local`.
    fn edit_set(
        &self,
        merged: &mut RepoChangeset,
        local: &Tree,
        path: &str,
        edit: impl FnOnce(&mut Set),
    ) -> Result<()> {
        let at = merged.changes.iter().position(|c| c.path == path);
        let before = local
            .get(path)
            .map(|e| self.blob(e).map(|b| b.entry()))
            .transpose()?;
        let text = match (at, local.get(path)) {
            (Some(at), _) => merged.changes[at].after.clone(),
            (None, entry) => entry.map(|e| self.blob(e)).transpose()?,
        };
        let Some(text) = text else {
            return Ok(());
        };
        let old: Set = parse_list(&text.content)?;
        let mut new = old.clone();
        edit(&mut new);
        if new == old {
            return Ok(());
        }
        let after = RepoBlob::text(new.canonical_toml()?);
        if let Some(at) = at {
            merged.changes.remove(at);
        }
        if before.as_ref() != Some(&after.entry()) {
            merged.changes.push(RepoFileChange {
                path: path.to_owned(),
                before,
                after: Some(after),
            });
        }
        Ok(())
    }
}

fn set_name(path: &str, set: &Set) -> SetName {
    let id = path.trim_start_matches("sets/").trim_end_matches(".toml");
    SetName {
        id: id.to_owned(),
        title: set.title.clone().unwrap_or_else(|| id.to_owned()),
    }
}
