//! Whether a configuration that was found is one a person uses, told by names alone: the name of
//! its directory or profile, and which files lie in it. Nothing is opened. What is in doubt is
//! still listed; only ticking it is left to the person (`docs/m1-interfaces.md`, A6, `local.scan`).
use super::{AdapterHost, AdapterStatus};
use crate::{
    v2::{adapter::manifest::Siblings, contract::Instance},
    Result,
};

/// Words that say a directory was put away or duplicated. `backup` also counts inside a word.
const COPY: [&str; 14] = [
    "bak",
    "old",
    "copy",
    "orig",
    "save",
    "saved",
    "archive",
    "archived",
    "tmp",
    "temp",
    "prev",
    "previous",
    "trash",
    "conflicted",
];

impl AdapterHost {
    /// Why `instance` should not be taken for one in use, if anything speaks against it:
    /// `backup` or `dated` (a copy, by its name), `other_tool` (named like the directory of
    /// another program), `unclear` (nothing in it says the agent ran with it). The usual root of
    /// an agent is never in doubt.
    pub fn doubt(&self, instance: &Instance) -> Result<Option<&'static str>> {
        let AdapterStatus::Available(adapter) = self.resolve(&instance.agent) else {
            return Ok(None);
        };
        let (default, siblings) = adapter.roots();
        let usual = self.user_home.join(default);
        if let Some(profile) = &instance.native_profile {
            let scope = self.scope(instance)?;
            let mut files =
                (scope.read.iter()).flat_map(|s| s.files.iter().map(|f| s.root.join(f)));
            let there = files.any(|f| f.symlink_metadata().is_ok());
            return Ok(copied(profile).or((!there).then_some("unclear")));
        }
        let home = &instance.home;
        let Some(name) = home.file_name().and_then(|n| n.to_str()) else {
            return Ok(None);
        };
        if *home == usual {
            return Ok(None);
        }
        if let Some(why) = copied(name) {
            return Ok(Some(why));
        }
        let beside = siblings.filter(|_| home.parent() == Some(&self.user_home));
        let Some((Siblings { used, others, .. }, rest)) =
            beside.and_then(|s| Some((s, name.strip_prefix(&s.prefix)?)))
        else {
            return Ok(None);
        };
        let has = |file: &str| home.join(file).symlink_metadata().is_ok();
        let rest = rest.to_ascii_lowercase();
        let mut words = rest.split(|c: char| !c.is_ascii_alphanumeric());
        if words.any(|w| others.iter().any(|o| o == w)) {
            return Ok(Some("other_tool"));
        }
        // Somebody made it share the skills of the usual root, and it has instructions.
        let shares = instance.skills_with.contains(&usual);
        let shares = shares && has(adapter.instructions_file());
        let used = shares || used.iter().any(|file| has(file));
        Ok((!used).then_some("unclear"))
    }
}

/// Why something with this name is more likely a copy than the one in use.
fn copied(name: &str) -> Option<&'static str> {
    let name = name.to_lowercase();
    let copy = ["backup", "备份", "副本", "拷贝"];
    // The Finder and browsers number duplicates: `name 2`, `name (1)`.
    let last = name.rsplit(' ').next().filter(|last| *last != name);
    let last = last.unwrap_or_default();
    let number = last.strip_prefix('(').and_then(|n| n.strip_suffix(')'));
    let number = number.unwrap_or(last);
    let numbered = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    if numbered || name.ends_with('~') || copy.iter().any(|w| name.contains(w)) {
        return Some("backup");
    }
    let mut words = name.split(|c: char| !c.is_ascii_alphanumeric()).peekable();
    let mut dated = false;
    while let Some(word) = words.next() {
        let plain = word.trim_end_matches(|c: char| c.is_ascii_digit());
        if COPY.contains(&plain) {
            return Some("backup");
        }
        let digits = |w: &str| w.bytes().take_while(u8::is_ascii_digit).count();
        // 20261223, 20261223T0930 or 2026-12-23
        dated |= digits(word) >= 6
            || word.len() == 4
                && word.starts_with("20")
                && digits(word) == 4
                && words.peek().is_some_and(|w| w.len() == 2 && digits(w) == 2);
    }
    dated.then_some("dated")
}
