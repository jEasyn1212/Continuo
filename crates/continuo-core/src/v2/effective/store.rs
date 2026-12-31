//! On-disk format of the effective ledger (format 2): `effective.json` carries a [`TextId`] per
//! landing, and each landing file under `state/texts/` carries [`TextId`]s for its note bodies
//! and skill file lists.
use super::{
    texts::{self, Kept, Lost, Pending, TextId},
    Bound, Held, Landing, Pin, RecordIndex,
};
use crate::{
    v2::{
        adapter::onlookers::Told,
        contract::{
            Code, EntryKind, Instance, Layer, LocalPaths, ResolvedMcp, ResolvedNote,
            ResolvedOnDemand, ResolvedSkill, ResolvedTarget, SkillFile, SkillInstall,
        },
        secrets::sealed::Confidential,
    },
    Result,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredNote {
    pub id: String,
    pub layer: Layer,
    pub title: String,
    pub body: TextId,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredOnDemand {
    pub id: String,
    pub layer: Layer,
    pub path: PathBuf,
    pub when: String,
    pub title: String,
    pub body: TextId,
    pub sha256: String,
    #[serde(default)]
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredSkill {
    pub id: String,
    pub layer: Layer,
    pub root: String,
    pub install: SkillInstall,
    pub sha256: String,
    pub source: PathBuf,
    pub files: TextId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredBound {
    pub skill: StoredSkill,
    pub commit: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StoredTarget {
    pub layout: String,
    pub id: String,
    pub agent: String,
    pub home: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persona: Option<String>,
    pub install: SkillInstall,
    #[serde(default)]
    pub always: Vec<StoredNote>,
    #[serde(default)]
    pub on_demand: Vec<StoredOnDemand>,
    #[serde(default)]
    pub manual: Vec<String>,
    #[serde(default)]
    pub skills: Vec<StoredSkill>,
    #[serde(default)]
    pub mcp: Vec<ResolvedMcp>,
    #[serde(default)]
    pub extension: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StoredLanding {
    pub instance: Instance,
    pub target: StoredTarget,
    #[serde(default)]
    pub commits: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bound: BTreeMap<String, Vec<StoredBound>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct WireLedger {
    pub format: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout: Option<String>,
    #[serde(default)]
    pub landings: BTreeMap<String, TextId>,
    /// Private children are not shared. If one landing disappears, its exact
    /// children must stay without keeping every other expired private copy.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub private_texts: BTreeMap<TextId, Vec<TextId>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<BTreeMap<String, Instance>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub resumed: BTreeMap<String, String>,
    /// The owner released these damaged landings without changing their files.
    /// Only a takeover can identify and claim the unmanaged fragments again.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub abandoned: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub released: BTreeMap<String, String>,
    pub released_secrets: Option<super::Traces>,
    #[serde(default)]
    pub held: Vec<Held>,
    #[serde(default)]
    pub pins: Vec<Pin>,
    #[serde(default)]
    pub records: Vec<RecordIndex>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<Landing>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub told: BTreeSet<Told>,
}

fn kept_for(confidential: &Confidential, kind: EntryKind, id: &str) -> Kept {
    match confidential.holds(kind, id) {
        true => Kept::Apart,
        false => Kept::Shared,
    }
}

pub(crate) fn landing_confidential(landing: &Landing, confidential: &Confidential) -> bool {
    let notes = landing
        .target
        .always
        .iter()
        .map(|n| n.id.as_str())
        .chain(landing.target.on_demand.iter().map(|n| n.id.as_str()));
    let skills = landing.target.skills.iter().map(|s| s.id.as_str()).chain(
        landing
            .bound
            .values()
            .flatten()
            .map(|b| b.skill.id.as_str()),
    );
    notes
        .into_iter()
        .any(|id| confidential.holds(EntryKind::Note, id))
        || skills
            .into_iter()
            .any(|id| confidential.holds(EntryKind::Skill, id))
}

pub(super) fn store_skill(
    skill: &ResolvedSkill,
    pending: &mut Pending,
    confidential: &Confidential,
) -> Result<StoredSkill> {
    let kept = kept_for(confidential, EntryKind::Skill, &skill.id);
    let files = pending.add(serde_json::to_vec(&skill.files)?, kept);
    Ok(StoredSkill {
        id: skill.id.clone(),
        layer: skill.layer,
        root: skill.root.clone(),
        install: skill.install,
        sha256: skill.sha256.clone(),
        source: skill.source.clone(),
        files,
    })
}

pub(super) fn note(
    n: &ResolvedNote,
    pending: &mut Pending,
    confidential: &Confidential,
) -> StoredNote {
    let kept = kept_for(confidential, EntryKind::Note, &n.id);
    StoredNote {
        id: n.id.clone(),
        layer: n.layer,
        title: n.title.clone(),
        body: pending.add(n.body.as_bytes().to_vec(), kept),
        sha256: n.sha256.clone(),
    }
}
pub(super) fn on_demand(
    n: &ResolvedOnDemand,
    pending: &mut Pending,
    confidential: &Confidential,
) -> StoredOnDemand {
    let kept = kept_for(confidential, EntryKind::Note, &n.id);
    StoredOnDemand {
        id: n.id.clone(),
        layer: n.layer,
        path: n.path.clone(),
        when: n.when.clone(),
        title: n.title.clone(),
        body: pending.add(n.body.as_bytes().to_vec(), kept),
        sha256: n.sha256.clone(),
        paths: n.paths.clone(),
    }
}
pub(super) fn load_note(paths: &LocalPaths, n: StoredNote) -> Result<ResolvedNote> {
    let body = read_utf8(paths, "笔记正文", &n.body)?;
    Ok(ResolvedNote {
        id: n.id,
        layer: n.layer,
        title: n.title,
        body,
        sha256: n.sha256,
    })
}
pub(super) fn load_on_demand(paths: &LocalPaths, n: StoredOnDemand) -> Result<ResolvedOnDemand> {
    let body = read_utf8(paths, "用到再读的提示词正文", &n.body)?;
    Ok(ResolvedOnDemand {
        id: n.id,
        layer: n.layer,
        path: n.path,
        when: n.when,
        title: n.title,
        body,
        sha256: n.sha256,
        paths: n.paths,
    })
}

impl StoredLanding {
    pub(super) fn dependencies(&self) -> impl Iterator<Item = &TextId> {
        self.target
            .always
            .iter()
            .map(|n| &n.body)
            .chain(self.target.on_demand.iter().map(|n| &n.body))
            .chain(self.target.skills.iter().map(|s| &s.files))
            .chain(self.bound.values().flatten().map(|b| &b.skill.files))
    }
}

pub(crate) fn stage_landing(
    landing: &Landing,
    private_texts: &mut BTreeMap<TextId, Vec<TextId>>,
    pending: &mut Pending,
    confidential: &Confidential,
) -> Result<TextId> {
    let t = &landing.target;
    let always = t
        .always
        .iter()
        .map(|n| note(n, pending, confidential))
        .collect();
    let on_demand = t
        .on_demand
        .iter()
        .map(|n| on_demand(n, pending, confidential))
        .collect();
    let skills = t
        .skills
        .iter()
        .map(|s| store_skill(s, pending, confidential))
        .collect::<Result<Vec<_>>>()?;
    let mut bound = BTreeMap::new();
    for (mcp, list) in &landing.bound {
        let stored = list
            .iter()
            .map(|b| {
                Ok(StoredBound {
                    skill: store_skill(&b.skill, pending, confidential)?,
                    commit: b.commit.clone(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        bound.insert(mcp.clone(), stored);
    }
    let stored = StoredLanding {
        instance: landing.instance.clone(),
        target: StoredTarget {
            layout: t.layout.clone(),
            id: t.id.clone(),
            agent: t.agent.clone(),
            home: t.home.clone(),
            native_profile: t.native_profile.clone(),
            persona: t.persona.clone(),
            install: t.install,
            always,
            on_demand,
            manual: t.manual.clone(),
            skills,
            mcp: t.mcp.clone(),
            extension: t.extension.clone(),
        },
        commits: landing.commits.clone(),
        bound,
    };
    let kept = match landing_confidential(landing, confidential) {
        true => Kept::Apart,
        false => Kept::Shared,
    };
    let id = pending.add(serde_json::to_vec(&stored)?, kept);
    if id.is_apart() {
        let private = stored
            .dependencies()
            .filter(|t| t.is_apart())
            .cloned()
            .collect();
        private_texts.insert(id.clone(), private);
    }
    Ok(id)
}

fn lost_err(what: &str, id: &TextId, lost: Lost) -> crate::Error {
    let why = match lost {
        Lost::Gone => "不见了",
        Lost::Changed => "内容和摘要对不上",
        Lost::Unread(_) => "读不了",
    };
    Code::Io
        .err(format!("{what}（{}）{why}", id.as_str()))
        .details(serde_json::json!({ "text": id.as_str() }))
}

fn read_utf8(paths: &LocalPaths, what: &str, id: &TextId) -> Result<String> {
    let bytes = texts::read(paths, id).map_err(|lost| lost_err(what, id, lost))?;
    String::from_utf8(bytes).map_err(|_| Code::Io.err(format!("{what}（{}）不是文本", id.as_str())))
}

pub(super) fn load_skill(paths: &LocalPaths, stored: StoredSkill) -> Result<ResolvedSkill> {
    let bytes = texts::read(paths, &stored.files)
        .map_err(|lost| lost_err("技能文件清单", &stored.files, lost))?;
    let files: Vec<SkillFile> = serde_json::from_slice(&bytes)
        .map_err(|_| Code::Io.err(format!("技能文件清单（{}）损坏", stored.files.as_str())))?;
    Ok(ResolvedSkill {
        id: stored.id,
        layer: stored.layer,
        root: stored.root,
        install: stored.install,
        sha256: stored.sha256,
        source: stored.source,
        files,
    })
}

pub(crate) fn load_landing(paths: &LocalPaths, id: &TextId) -> Result<Landing> {
    let bytes = texts::read(paths, id).map_err(|lost| lost_err("配置记录", id, lost))?;
    let stored: StoredLanding = serde_json::from_slice(&bytes)
        .map_err(|_| Code::Io.err(format!("配置记录（{}）损坏", id.as_str())))?;
    let t = stored.target;
    let always = t
        .always
        .into_iter()
        .map(|n| load_note(paths, n))
        .collect::<Result<Vec<_>>>()?;
    let on_demand = t
        .on_demand
        .into_iter()
        .map(|n| load_on_demand(paths, n))
        .collect::<Result<Vec<_>>>()?;
    let skills = t
        .skills
        .into_iter()
        .map(|s| load_skill(paths, s))
        .collect::<Result<Vec<_>>>()?;
    let mut bound = BTreeMap::new();
    for (mcp, list) in stored.bound {
        let hydrated = list
            .into_iter()
            .map(|b| {
                Ok(Bound {
                    skill: load_skill(paths, b.skill)?,
                    commit: b.commit,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        bound.insert(mcp, hydrated);
    }
    Ok(Landing {
        instance: stored.instance,
        target: ResolvedTarget {
            layout: t.layout,
            id: t.id,
            agent: t.agent,
            home: t.home,
            native_profile: t.native_profile,
            persona: t.persona,
            install: t.install,
            always,
            on_demand,
            manual: t.manual,
            skills,
            mcp: t.mcp,
            extension: t.extension,
        },
        commits: stored.commits,
        bound,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::v2::{
        contract::{Changeset, LegacyDirs, NodeState, PathGuard, TxLock},
        effective::{Ledger, FORMAT},
        writer::Writer,
    };
    use serde_json::json;
    use std::{fs, path::Path};

    struct Desk {
        _tmp: tempfile::TempDir,
        home: PathBuf,
        paths: LocalPaths,
        lock: TxLock,
        writer: Writer,
    }

    impl Desk {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let home = tmp.path().canonicalize().unwrap();
            let paths = LocalPaths::for_home(&home);
            let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
            let lock = TxLock::acquire(&guard, &paths).unwrap();
            let writer = Writer::new(&paths);
            Self {
                _tmp: tmp,
                home,
                paths,
                lock,
                writer,
            }
        }

        fn write_ledger(&self, ledger: &Ledger, before: &Option<NodeState>, conf: &Confidential) {
            let change = ledger.change_with(&self.lock, before, conf).unwrap();
            self.writer
                .apply(
                    &self.lock,
                    &Changeset {
                        changes: vec![change],
                        ..Default::default()
                    },
                )
                .unwrap();
        }
    }

    fn skill(id: &str, root: &str, home: &Path, digest: &str) -> ResolvedSkill {
        ResolvedSkill {
            id: id.into(),
            layer: Layer::Common,
            root: root.into(),
            install: SkillInstall::Symlink,
            sha256: digest.into(),
            source: home.join("library").join(root),
            files: vec![SkillFile {
                path: "SKILL.md".into(),
                sha256: digest.into(),
                executable: false,
                len: 42,
            }],
        }
    }

    fn landing(
        home: &Path,
        id: &str,
        agent: &str,
        note_body: &str,
        skills_home: Option<PathBuf>,
    ) -> Landing {
        let root = home.join(format!(".{id}"));
        let s = skill("paper", "skills/paper", home, "s1");
        let bound_s = skill("helper", "skills/helper", home, "h1");
        Landing {
            instance: Instance {
                agent: agent.into(),
                home: root.clone(),
                native_profile: None,
                version: Some("1.0.0".into()),
                read_only: false,
                skills_home,
                skills_with: Vec::new(),
            },
            target: ResolvedTarget {
                layout: "default".into(),
                id: id.into(),
                agent: agent.into(),
                home: root,
                native_profile: None,
                persona: None,
                install: SkillInstall::Symlink,
                always: vec![ResolvedNote {
                    id: "rules".into(),
                    layer: Layer::Common,
                    title: "Rules".into(),
                    body: note_body.into(),
                    sha256: "n1".into(),
                }],
                on_demand: vec![ResolvedOnDemand {
                    id: "guide".into(),
                    layer: Layer::Persona,
                    path: home.join("library/notes/guide.md"),
                    when: "when folding".into(),
                    title: "Guide".into(),
                    body: "On-demand body.\n".into(),
                    sha256: "od1".into(),
                    paths: vec!["*.md".into()],
                }],
                manual: vec!["check".into()],
                skills: vec![s],
                mcp: vec![ResolvedMcp {
                    id: "fold".into(),
                    layer: Layer::Common,
                    transport: "stdio".into(),
                    fields: json!({"command": "${skill_dir:helper}/run.sh"}),
                    sha256: "m1".into(),
                }],
                extension: serde_json::Map::new(),
            },
            commits: BTreeMap::from([
                ("always:rules".into(), "c1".into()),
                ("skill:paper".into(), "c1".into()),
                ("mcp:fold".into(), "c1".into()),
            ]),
            bound: BTreeMap::from([(
                "fold".into(),
                vec![Bound {
                    skill: bound_s,
                    commit: "c1".into(),
                }],
            )]),
        }
    }

    #[test]
    fn round_trip_preserves_landings_bound_share_skills_and_started() {
        let desk = Desk::new();
        let owner_home = desk.home.join(".codex");
        let mut codex = landing(&desk.home, "codex", "codex", "Owner rules.\n", None);
        codex.target.skills[0].sha256 = "s-owner".into();
        codex.target.skills[0].files[0].sha256 = "s-owner".into();
        codex.commits.insert("skill:paper".into(), "c-owner".into());

        // Second landing shares skills_home with codex but stored an older skill version.
        let mut work = landing(
            &desk.home,
            "codex/work",
            "codex",
            "Work rules.\n",
            Some(owner_home),
        );
        work.target.skills[0].sha256 = "s-older".into();
        work.commits.insert("skill:paper".into(), "c-older".into());

        let mut ledger = Ledger {
            format: FORMAT,
            applied: Some("c-owner".into()),
            checkout: Some("c-owner".into()),
            landings: BTreeMap::from([
                ("codex".into(), codex.clone()),
                ("codex/work".into(), work.clone()),
            ]),
            // Omit `started` to verify legacy completion runs after texts are hydrated.
            started: None,
            ..Ledger::default()
        };

        desk.write_ledger(&ledger, &None, &Confidential::default());

        // On disk, effective.json stores only TextIds for landings, never note bodies.
        let raw = fs::read_to_string(super::super::ledger_path(&desk.paths)).unwrap();
        assert!(!raw.contains("Owner rules."), "{raw}");
        assert!(!raw.contains("On-demand body."), "{raw}");
        let disk: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(disk["format"], FORMAT);
        assert!(disk["landings"]["codex"].is_string());
        assert!(disk["landings"]["codex/work"].is_string());

        let loaded = Ledger::load(&desk.paths, &desk.writer).unwrap();
        // `share_skills` aligned codex/work's skill with owner codex, and `started` was filled in.
        let mut expected_work = work;
        expected_work.target.skills[0] = codex.target.skills[0].clone();
        expected_work
            .commits
            .insert("skill:paper".into(), "c-owner".into());
        ledger.landings.insert("codex/work".into(), expected_work);
        ledger.started = Some(BTreeMap::from([
            ("codex".into(), codex.instance.clone()),
            (
                "codex/work".into(),
                ledger.landings["codex/work"].instance.clone(),
            ),
        ]));
        assert_eq!(loaded.ledger, ledger);

        // Saving once after hydration persists the shared skill; staging a second time writes nothing.
        desk.write_ledger(&loaded.ledger, &loaded.node, &Confidential::default());
        let settled = Ledger::load(&desk.paths, &desk.writer).unwrap();
        let staged = settled
            .ledger
            .stage(&desk.paths, &settled.node, &Confidential::default())
            .unwrap();
        assert!(staged.texts.is_empty());
        assert_eq!(staged.change.before, staged.change.after);
    }

    #[test]
    fn old_and_future_formats_are_refused_clearly() {
        let desk = Desk::new();
        for (version, expect) in [(1u32, "旧格式"), (FORMAT + 1, "格式不认识")] {
            let node = Some(NodeState::file_mode(
                serde_json::to_vec(&json!({ "format": version, "landings": {} })).unwrap(),
                0o600,
            ));
            let err = Ledger::parse(&desk.paths, &node).unwrap_err();
            assert!(Code::InvalidFormat.is(&err), "{err:?}");
            assert!(err.message.contains(expect), "{}", err.message);
        }
    }

    #[test]
    fn confidential_landing_is_kept_apart_and_unchanged_landing_stays_untouched() {
        let desk = Desk::new();
        let a = landing(&desk.home, "claude", "claude-code", "Same text.\n", None);
        let mut b = landing(&desk.home, "codex", "codex", "Same text.\n", None);
        b.target.always[0].id = "secret-note".into();
        let conf = Confidential::of(&["notes/secret-note"]);
        let ledger = Ledger {
            format: FORMAT,
            started: Some(BTreeMap::new()),
            landings: BTreeMap::from([("claude".into(), a), ("codex".into(), b)]),
            ..Ledger::default()
        };
        desk.write_ledger(&ledger, &None, &conf);
        let loaded = Ledger::load(&desk.paths, &desk.writer).unwrap();
        let ids = loaded.ledger.landing_text_ids();
        assert!(!ids["claude"].is_apart());
        assert!(ids["codex"].is_apart());

        // Modifying only `claude` leaves `codex`'s landing text ID and file completely unchanged.
        let codex_file = ids["codex"].path(&desk.paths);
        let codex_mtime = fs::metadata(&codex_file).unwrap().modified().unwrap();
        let mut next = loaded.ledger.clone();
        next.landings.get_mut("claude").unwrap().target.always[0].body = "Edited text.\n".into();
        let staged = next.stage(&desk.paths, &loaded.node, &conf).unwrap();
        let wire: WireLedger = match &staged.change.after {
            Some(NodeState::File { content, .. }) => serde_json::from_slice(content).unwrap(),
            _ => unreachable!(),
        };
        assert_eq!(wire.landings["codex"], ids["codex"]);
        assert_ne!(wire.landings["claude"], ids["claude"]);

        // Interrupting halfway through writing texts leaves `effective.json` untouched.
        let before_disk = fs::read(super::super::ledger_path(&desk.paths)).unwrap();
        let err = staged
            .clone()
            .commit_with_fault(&desk.lock, &mut |step| step == "text")
            .unwrap_err();
        assert!(Code::Io.is(&err), "{err:?}");
        assert_eq!(
            fs::read(super::super::ledger_path(&desk.paths)).unwrap(),
            before_disk
        );
        let err = staged
            .clone()
            .commit_with_fault(&desk.lock, &mut |step| step == "sync")
            .unwrap_err();
        assert!(Code::Io.is(&err), "{err:?}");
        assert_eq!(
            fs::read(super::super::ledger_path(&desk.paths)).unwrap(),
            before_disk
        );

        // Retrying succeeds and never touched `codex`'s landing file.
        let change = staged.commit(&desk.lock).unwrap();
        desk.writer
            .apply(
                &desk.lock,
                &Changeset {
                    changes: vec![change],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            fs::metadata(&codex_file).unwrap().modified().unwrap(),
            codex_mtime
        );
        let after = Ledger::load(&desk.paths, &desk.writer).unwrap();
        assert_eq!(after.ledger, next);
    }

    #[test]
    fn interrupted_cleanup_leaves_both_the_current_and_the_backed_up_ledger_readable() {
        use crate::v2::effective::collect;
        let conf = Confidential::default();
        let desk = Desk::new();
        let first = landing(
            &desk.home,
            "codex",
            "codex",
            "Only in the old ledger.",
            None,
        );
        let ledger = Ledger {
            format: FORMAT,
            landings: BTreeMap::from([("codex".into(), first)]),
            ..Default::default()
        };
        desk.write_ledger(&ledger, &None, &conf);
        let old = Ledger::load(&desk.paths, &desk.writer).unwrap();
        desk.write_ledger(
            &Ledger {
                format: FORMAT,
                ..Default::default()
            },
            &old.node,
            &conf,
        );
        let current = Ledger::load(&desk.paths, &desk.writer).unwrap();
        let receipts = desk.writer.receipts().unwrap();
        let applies = desk.paths.state().join("applies");
        desk.lock.guard().create_dir_all(&applies).unwrap();
        let record = applies.join(format!("{}.json", uuid::Uuid::new_v4()));
        let batch = applies.join(format!("t123-{}.json", uuid::Uuid::new_v4()));
        let unrelated = applies.join("notes.json");
        fs::write(&unrelated, b"mine").unwrap();
        let orphan = texts::put(&desk.lock, &[(b"unused body", Kept::Shared)])
            .unwrap()
            .remove(0);
        fs::write(&record, orphan.as_str()).unwrap();
        let run = |w: &Writer| {
            collect(
                &desk.lock,
                w,
                &receipts,
                current.node.as_ref(),
                1,
                &conf,
                &BTreeSet::new(),
            )
        };
        for stop in ["record", "sync", "texts"] {
            let failure = Writer::new(&desk.paths).with_fault(match stop {
                "record" => |phase, step| phase == "collect" && step == "record",
                "sync" => |phase, step| phase == "collect" && step == "sync",
                _ => |phase, step| phase == "collect" && step == "texts",
            });
            if stop == "sync" {
                fs::write(&batch, orphan.as_str()).unwrap();
            }
            assert!(run(&failure).is_err());
            assert!(!batch.exists());
            assert!(!record.exists());
            assert!(unrelated.exists());
            assert_eq!(orphan.path(&desk.paths).exists(), stop != "texts");
            assert_eq!(Ledger::parse(&desk.paths, &old.node).unwrap(), old.ledger);
            assert_eq!(
                Ledger::load(&desk.paths, &desk.writer).unwrap().ledger,
                current.ledger
            );
        }
        run(&desk.writer).unwrap();
        // Only when both copies are gone may the first landing disappear.
        use crate::v2::writer::Side;
        desk.writer
            .discard(
                &desk.lock,
                [
                    (&receipts[0], 0, Side::After),
                    (&receipts[1], 0, Side::Before),
                ],
                2,
            )
            .unwrap();
        run(&desk.writer).unwrap();
        assert!(Ledger::parse(&desk.paths, &old.node).is_err());
        assert_eq!(
            Ledger::load(&desk.paths, &desk.writer).unwrap().ledger,
            current.ledger
        );
    }
}
