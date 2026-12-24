//! One skills directory for several configuration roots of an agent (core-model 6.4).
//!
//! The skills directory of one root may be a link to that of another, as in
//! `~/.claude-personal/skills -> ~/.claude/skills`. Both landings then read one directory. It is
//! only ever opened, written and owned at its real path: the adapter is told which root that is
//! ([`Instance::skills_home`]), so the refusal to write through links stays as it is.
//!
//! One step only, and only for the skills directory itself: the link is the person's, it leads
//! straight to the skills directory of another root of the same agent, and that one is a real
//! directory of the person's which nobody else can write.
use super::{AdapterHost, AdapterStatus};
use crate::{
    v2::{
        adapter::manifest::{DeclarativeAdapter, Siblings},
        contract::{error::Code, links::node, Changeset, DirLink, Instance, PathGuard},
    },
    Result,
};
use serde_json::json;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

/// Why a skills directory that is a link is not followed.
const FOREIGN_LINK: &str = "这个链接不是当前用户的";
const ELSEWHERE: &str =
    "它是一个链接，但指向的不是同一个 agent 另一个配置目录里的技能目录；只认家目录第一层里的配置目录";
const MISSING: &str = "它指向的目录不存在";
const SECOND_LINK: &str = "它指向的地方又是一个链接，只认一层";
const NOT_A_DIRECTORY: &str = "它指向的不是目录";
const BEHIND_A_LINK: &str = "它指向的目录，上层还有别的链接";
const DETOUR: &str = "它的写法绕过了别的链接，实际通到的不是写的那个目录";
const BROKEN: &str = "它的写法经过一个不存在的目录，实际通不到写的那个目录";
const FOREIGN: &str = "它指向的目录不是当前用户的";
const OPEN: &str = "它指向的目录别的用户也能写";

#[cfg(unix)]
fn own(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.uid() == unsafe { libc::geteuid() }
}

#[cfg(unix)]
fn writable_by_others(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.mode() & 0o022 != 0
}

#[cfg(not(unix))]
fn own(_: &fs::Metadata) -> bool {
    false
}

#[cfg(not(unix))]
fn writable_by_others(_: &fs::Metadata) -> bool {
    true
}

/// Where the link at `link` leads by its text alone.
fn led(link: &Path) -> Result<PathBuf> {
    let mut out = link.parent().unwrap_or(link).to_path_buf();
    for c in fs::read_link(link)?.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    Ok(out)
}

/// Why the link at `link`, right by its text, leads elsewhere.
fn astray(link: &Path) -> Result<&'static str> {
    let mut at = link.parent().unwrap_or(link).to_path_buf();
    for c in fs::read_link(link)?.components() {
        if c != Component::ParentDir {
            at.push(c);
            continue;
        }
        match node(&at)? {
            Some(meta) if meta.file_type().is_symlink() => return Ok(DETOUR),
            None => return Ok(BROKEN),
            Some(_) => at.pop(),
        };
    }
    Ok(DETOUR)
}

impl AdapterHost {
    /// The configuration roots of an agent below HOME: the default one, and the others its
    /// manifest describes, told by their name and by what lies in them. Nothing is opened.
    pub fn roots(&self, agent: &str) -> Result<Vec<PathBuf>> {
        match self.resolve(agent) {
            AdapterStatus::Available(adapter) => self.roots_of(&adapter),
            AdapterStatus::Missing { reason, .. } => Err(Code::Blocked.err(reason)),
        }
    }

    fn roots_of(&self, adapter: &DeclarativeAdapter) -> Result<Vec<PathBuf>> {
        let (default, siblings) = adapter.roots();
        let mut others = Vec::new();
        if let Some(Siblings { prefix, marks, .. }) = siblings {
            for entry in fs::read_dir(&self.user_home)? {
                let entry = entry?;
                let named = entry.file_name().to_str().is_some_and(|name| {
                    name.strip_prefix(&**prefix)
                        .is_some_and(|rest| !rest.is_empty())
                });
                let root = entry.path();
                if named
                    && entry.file_type()?.is_dir()
                    && marks
                        .iter()
                        .any(|m| root.join(m).symlink_metadata().is_ok())
                {
                    others.push(root);
                }
            }
        }
        others.sort();
        others.insert(0, self.user_home.join(default));
        Ok(others)
    }

    /// Says in `instance` which other roots its skills directory belongs to. A link that is not
    /// accepted says nothing here: whoever reads or writes there asks [`Self::own_skills`].
    pub(super) fn share(
        &self,
        adapter: &DeclarativeAdapter,
        instance: &mut Instance,
        guard: &PathGuard,
    ) -> Result<()> {
        (instance.skills_home, instance.skills_with) = (None, Vec::new());
        let Some(below) = adapter.skills_below(instance)? else {
            return Ok(());
        };
        let known = self.roots_of(adapter)?;
        let Ok(at) = self.skills_at(&instance.home, &below, &known, guard) else {
            return Ok(());
        };
        for root in known.iter().filter(|root| **root != instance.home) {
            if self
                .skills_at(root, &below, &known, guard)
                .is_ok_and(|other| other == at)
            {
                instance.skills_with.push(root.clone());
            }
        }
        instance.skills_home = (at != instance.home).then_some(at);
        Ok(())
    }

    /// Refuses an instance whose skills directory is a link that is not accepted, with the link
    /// and the reason.
    pub fn own_skills(&self, instance: &Instance, guard: &PathGuard) -> Result<()> {
        let AdapterStatus::Available(adapter) = self.resolve(&instance.agent) else {
            return Ok(());
        };
        let Some(below) = adapter.skills_below(instance)? else {
            return Ok(());
        };
        let known = self.roots_of(&adapter)?;
        self.skills_at(&instance.home, &below, &known, guard)
            .map(drop)
    }

    /// The skills directory `approved` was approved with, when that is not the one it has now: its
    /// link leads elsewhere, or there is a link where its directory was. It reads nothing there.
    pub(in crate::v2) fn left_skills(&self, approved: &Instance) -> Result<Option<PathBuf>> {
        let AdapterStatus::Available(adapter) = self.resolve(&approved.agent) else {
            return Ok(None);
        };
        let Some(below) = adapter.skills_below(approved)? else {
            return Ok(None);
        };
        let (at, dir) = (
            approved.home.join(&below),
            approved.skills_root().join(&below),
        );
        // Nothing can be said about a root nobody can look into; [`Self::obstacles`] names it.
        if self
            .root_obstacle(&approved.home)
            .is_some_and(|o| !o.is_link())
        {
            return Ok(None);
        }
        let there = match approved.skills_home {
            Some(_) => DirLink::of(&at, &dir).map(drop),
            None if node(&at)?.is_some_and(|m| m.file_type().is_symlink()) => return Ok(Some(dir)),
            None => Ok(()),
        };
        match there {
            Err(e) if Code::PlanChanged.is(&e) => Ok(Some(dir)),
            other => other.map(|()| None),
        }
    }

    /// The configuration root the skills directory of `root` really belongs to.
    fn skills_at(
        &self,
        root: &Path,
        below: &str,
        known: &[PathBuf],
        guard: &PathGuard,
    ) -> Result<PathBuf> {
        let link = root.join(below);
        let refused = |why: &str| {
            Code::OutOfScope
                .err("the skills directory is a link that is not followed")
                .details(json!({ "path": self.shown(&link), "reason": why }))
        };
        let Some(meta) = node(&link)?.filter(|m| m.file_type().is_symlink()) else {
            return Ok(root.to_path_buf());
        };
        if !own(&meta) {
            return Err(refused(FOREIGN_LINK));
        }
        let dir = self.at_home(led(&link)?);
        let other = known
            .iter()
            .find(|other| *other != root && other.join(below) == dir)
            .filter(|_| known.iter().any(|k| k == root))
            .ok_or_else(|| refused(ELSEWHERE))?;
        let meta = node(&dir)?.ok_or_else(|| refused(MISSING))?;
        if meta.file_type().is_symlink() {
            return Err(refused(SECOND_LINK));
        }
        if !meta.is_dir() {
            return Err(refused(NOT_A_DIRECTORY));
        }
        guard
            .verify(&dir)
            .map_err(|e| match Code::OutOfScope.is(&e) {
                true => refused(BEHIND_A_LINK),
                false => e,
            })?;
        if !own(&meta) {
            return Err(refused(FOREIGN));
        }
        if writable_by_others(&meta) {
            return Err(refused(OPEN));
        }
        // Nothing is accepted here that the check before a write refuses.
        match DirLink::of(&link, &dir) {
            Err(e) if Code::PlanChanged.is(&e) => Err(refused(astray(&link)?)),
            Err(e) => Err(e),
            Ok(_) => Ok(other.clone()),
        }
    }

    /// The links `instances` read their skills through, where `changes` writes behind them.
    /// `plan_changed` when one of them no longer leads where it did when the instance was looked
    /// at.
    pub(in crate::v2) fn links<'a>(
        &self,
        instances: impl IntoIterator<Item = &'a Instance>,
        changes: &Changeset,
    ) -> Result<Vec<DirLink>> {
        let mut out = Vec::new();
        for instance in instances {
            let AdapterStatus::Available(adapter) = self.resolve(&instance.agent) else {
                continue;
            };
            let below = adapter.skills_below(instance)?;
            let Some((home, below)) = instance.skills_home.as_ref().zip(below) else {
                continue;
            };
            let (link, dir) = (instance.home.join(&below), home.join(&below));
            if !changes.changes.iter().any(|c| c.path.starts_with(&dir)) {
                continue;
            }
            out.push(DirLink::of(&link, &dir)?);
        }
        out.sort_by(|a: &DirLink, b| a.link.cmp(&b.link));
        out.dedup();
        Ok(out)
    }

    /// [`Self::links`] of landings that go away. What one of them wrote through a link that leads
    /// elsewhere by now goes away all the same: it lies in the directory itself.
    pub(in crate::v2) fn links_left<'a>(
        &self,
        instances: impl IntoIterator<Item = &'a Instance>,
        changes: &Changeset,
    ) -> Result<Vec<DirLink>> {
        let mut out = Vec::new();
        for instance in instances {
            match self.links([instance], changes) {
                Ok(links) => out.extend(links),
                Err(e) if Code::PlanChanged.is(&e) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    /// `path` with the home directory written the way this host has it: a link may say it another
    /// way (macOS `/var` and `/private/var`, a home that was moved).
    fn at_home(&self, path: PathBuf) -> PathBuf {
        if path.starts_with(&self.user_home) {
            return path;
        }
        let home = |above: &&Path| fs::canonicalize(above).is_ok_and(|p| p == self.user_home);
        match path.ancestors().skip(1).find(home) {
            Some(above) => self
                .user_home
                .join(path.strip_prefix(above).unwrap_or(&path)),
            None => path,
        }
    }

    /// `~/…` for a path under home.
    pub(in crate::v2) fn shown(&self, path: &Path) -> String {
        match path.strip_prefix(&self.user_home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::v2::contract::{HostEnv, LegacyDirs};
    use std::os::unix::fs::{symlink, PermissionsExt};

    struct Home {
        dir: tempfile::TempDir,
    }

    impl Home {
        fn new() -> Self {
            let home = Self {
                dir: tempfile::tempdir().unwrap(),
            };
            for root in [".claude", ".claude-play", ".claude-shop"] {
                fs::create_dir(home.at(root)).unwrap();
                fs::write(home.at(root).join("CLAUDE.md"), "Fold.\n").unwrap();
            }
            fs::create_dir(home.at(".claude/skills")).unwrap();
            home
        }

        fn at(&self, path: &str) -> PathBuf {
            self.dir.path().join(path)
        }

        fn link(&self, from: &str, to: impl AsRef<Path>) {
            let _ = fs::remove_file(self.at(from));
            symlink(to, self.at(from)).unwrap();
        }

        fn guard(&self) -> PathGuard {
            let home = self.dir.path().to_path_buf();
            PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap()
        }

        fn host(&self) -> AdapterHost {
            AdapterHost::new(self.dir.path())
        }

        fn instance(&self, agent: &str, root: &str) -> Instance {
            let host = self.host();
            let AdapterStatus::Available(adapter) = host.resolve(agent) else {
                panic!("{agent}")
            };
            let env = HostEnv {
                home: self.dir.path().to_path_buf(),
                env: Default::default(),
                roots: vec![self.at(root)],
            };
            use crate::v2::contract::Adapter;
            let view =
                super::super::HostView::open(&adapter.detect_scope(&env).unwrap(), &[]).unwrap();
            let found = host.detect(&adapter, &env, &view, &self.guard()).unwrap();
            found.into_iter().find(|i| i.home == self.at(root)).unwrap()
        }

        fn why(&self) -> String {
            let instance = self.instance("claude-code", ".claude-play");
            assert_eq!(
                (instance.skills_home, instance.skills_with.len()),
                (None, 0)
            );
            let instance = self.instance("claude-code", ".claude-play");
            let e = self
                .host()
                .own_skills(&instance, &self.guard())
                .unwrap_err();
            assert_eq!(e.code, "out_of_scope");
            let details = e.details.unwrap();
            assert_eq!(details["path"], "~/.claude-play/skills");
            details["reason"].as_str().unwrap().to_owned()
        }
    }

    #[test]
    fn roots_that_share_their_skills_know_of_each_other() {
        let home = Home::new();
        let plain = home.instance("claude-code", ".claude-play");
        assert_eq!((plain.skills_home, plain.skills_with), (None, vec![]));
        // Written out, or relative to the root it is in.
        home.link(".claude-play/skills", home.at(".claude/skills"));
        home.link(".claude-shop/skills", "../.claude/skills/");
        for (root, home_of, with) in [
            (".claude", None, [".claude-play", ".claude-shop"]),
            (".claude-play", Some(".claude"), [".claude", ".claude-shop"]),
            (".claude-shop", Some(".claude"), [".claude", ".claude-play"]),
        ] {
            let instance = home.instance("claude-code", root);
            assert_eq!(instance.skills_home, home_of.map(|r| home.at(r)), "{root}");
            assert_eq!(instance.skills_with, with.map(|r| home.at(r)), "{root}");
            assert_eq!(instance.skills_root(), home.at(".claude"));
            home.host().own_skills(&instance, &home.guard()).unwrap();
        }
    }

    #[test]
    fn only_a_link_straight_to_the_skills_of_another_root_is_taken() {
        let home = Home::new();
        fs::create_dir_all(home.at(".claude/skills/press")).unwrap();
        fs::create_dir_all(home.at("shelf/skills")).unwrap();
        for (to, why) in [
            // A skill of the other root, a directory beside it, one that is no root, itself.
            (".claude/skills/press", ELSEWHERE),
            (".claude", ELSEWHERE),
            ("shelf/skills", ELSEWHERE),
            (".claude-play/skills", ELSEWHERE),
            (".hermes/skills", ELSEWHERE),
            (".claude-shop/skills", MISSING),
        ] {
            home.link(".claude-play/skills", home.at(to));
            assert_eq!(home.why(), why, "{to}");
        }
        home.link(".claude-shop/skills", home.at(".claude/skills"));
        assert_eq!(home.why(), SECOND_LINK);
        fs::remove_file(home.at(".claude-shop/skills")).unwrap();
        fs::write(home.at(".claude-shop/skills"), "x").unwrap();
        assert_eq!(home.why(), NOT_A_DIRECTORY);

        home.link(".claude-play/skills", home.at(".claude/skills"));
        for mode in [0o775, 0o757] {
            fs::set_permissions(home.at(".claude/skills"), fs::Permissions::from_mode(mode))
                .unwrap();
            assert_eq!(home.why(), OPEN);
        }
        fs::set_permissions(home.at(".claude/skills"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::rename(home.at(".claude"), home.at("away")).unwrap();
        home.link(".claude", home.at("away"));
        assert_eq!(home.why(), BEHIND_A_LINK);
    }

    /// Right by its text, but the way there goes by another link, or by nothing.
    #[test]
    fn a_link_that_does_not_get_where_it_says_tells_what_is_on_the_way() {
        let home = Home::new();
        fs::create_dir_all(home.at("shelf/skills")).unwrap();
        home.link("hop", home.at("shelf/skills"));
        for (to, why) in [
            ("../hop/../.claude/skills", DETOUR),
            ("../gap/../.claude/skills", BROKEN),
        ] {
            home.link(".claude-play/skills", to);
            assert_eq!(home.why(), why, "{to}");
        }
    }

    #[test]
    fn a_link_that_leads_elsewhere_or_to_another_directory_no_longer_holds() {
        let home = Home::new();
        home.link(".claude-play/skills", home.at(".claude/skills"));
        let play = home.instance("claude-code", ".claude-play");
        let mut changes = Changeset::default();
        let links = |changes: &Changeset| home.host().links([&play], changes);
        assert_eq!(links(&changes).unwrap(), []);
        changes.changes.push(crate::v2::contract::FileChange {
            path: home.at(".claude/skills/press"),
            before: None,
            after: None,
            fragments: Vec::new(),
        });
        let found = links(&changes).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].dir, home.at(".claude/skills"));
        found[0].verify().unwrap();

        let refused = |found: &DirLink| found.verify().unwrap_err().code;
        // Another directory at the same place, then the same one through another link.
        fs::rename(home.at(".claude/skills"), home.at("away")).unwrap();
        fs::create_dir(home.at(".claude/skills")).unwrap();
        assert_eq!(refused(&found[0]), "plan_changed");
        fs::remove_dir(home.at(".claude/skills")).unwrap();
        fs::rename(home.at("away"), home.at(".claude/skills")).unwrap();
        found[0].verify().unwrap();
        home.link(".claude-play/skills", "../.claude/skills");
        assert_eq!(refused(&found[0]), "plan_changed");
        // A directory of its own.
        fs::remove_file(home.at(".claude-play/skills")).unwrap();
        fs::create_dir(home.at(".claude-play/skills")).unwrap();
        assert_eq!(refused(&found[0]), "plan_changed");
        assert_eq!(links(&changes).unwrap_err().code, "plan_changed");
    }
}
