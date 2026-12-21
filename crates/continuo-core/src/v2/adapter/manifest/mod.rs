//! A2 · declarative manifest (`docs/m1-interfaces.md` § A2).
//!
//! `load` parses and validates one manifest TOML (adapter API 1) and returns an adapter that
//! implements `contract::Adapter` purely from it: declared read paths become `read_scope`,
//! named built-in transforms do import and render. Unknown keys, transforms or behaviours are
//! rejected, never ignored. No file, network or process access anywhere in this module.
//!
//! # Manifest schema, adapter API 1 (M1 batch 1)
//!
//! ```toml
//! id   = "claude-code"          # format-1 ID, required
//! name = "Claude Code"          # non-empty, required
//! api  = 1                      # required; any other positive value → `blocked`
//!
//! [detect]                      # required
//! home = "~/.claude"            # default configuration root, `~/` + relative path
//!
//! [instructions]                # required: the resident instruction file
//! file      = "CLAUDE.md"       # relative to the instance root, no `..`
//! transform = "marked_block"    # the only transform in this API so far
//! scope     = "user"            # native scope reported by `capabilities`
//! import_id = "claude-code-instructions"  # library ID for text outside the block
//! effects   = ["bang_command", "at_import"] # effect detectors run over rendered text
//! ```
//!
//! Validation, in order: invalid TOML or a missing / non-positive `api` → `invalid_params`;
//! `api` other than 1 → `blocked`; a section from the design that this API does not have yet
//! (`persona`, `skills`, `mcp`, `variants`, `x`, `portable`) → `blocked`; `detect.binary`,
//! `detect.version` or `detect.home_env` (running programs, reading the environment) →
//! `blocked`; any other unknown key anywhere → `invalid_params`; a transform from the design
//! library that is not implemented → `blocked`, any other name → `invalid_params`; an unknown
//! effect detector → `invalid_params`.
//!
//! Effect detectors: `bang_command` reports `` !`cmd` `` as `DynamicCommand`; `at_import`
//! reports a word starting with `@` followed by a path character as `ExternalReference`.
//!
//! # Behaviour
//!
//! - `read_scope`: `<home>/<instructions.file>` only.
//! - `detect`: each of `host.roots` (or `~/<detect.home>` when empty) that exists as a
//!   directory or holds the instruction file becomes one instance. No programs, no environment.
//! - `import`: the managed block becomes a `Managed` item `<import_id>-managed`; text outside
//!   the block, when not blank, becomes one `External` note `<import_id>` with the outside bytes
//!   verbatim (block lines removed), `load = always`, column `common`, or column `attention`
//!   when a detector fires. `SourceRef.sha256` covers the whole file. A file the view refuses
//!   (symlink leaving the root), too large, a directory or not UTF-8 is `skipped`, not read.
//! - `render`: the block body is every `target.always` note in order, each as
//!   `<!-- continuo:note <id> -->\n<body>` with the body ending in `\n` and one blank line
//!   between notes; no notes → the block is removed. Persona, native profiles, on-demand notes,
//!   skills and MCP are not declared, so they add `blocked` degradations, as do a read-only
//!   instance and a note body containing a marker line. `budget.resident_chars` counts the
//!   characters of the block body. `render` reads nothing.
//! - `read_owned`: receipt entries at the instruction file whose locator is the start marker,
//!   with the current block body.
mod scan;
mod schema;

use crate::{
    v2::{
        adapter::transforms::marked,
        contract::{
            error::Code, plan::Budget, sha256_hex, Adapter, AdapterInfo, Capabilities, Capability,
            Column, Degradation, Effect, Effects, EntryKind, FileOp, HostEnv, ImportClass,
            ImportContent, ImportItem, ImportSet, Instance, LoadMode, NodeKind, OwnedRegion,
            OwnedState, Plan, ReadOnlyView, Receipt, ResolvedTarget, Resource, SkipReason, Skipped,
            SourceRef, Support,
        },
    },
    Result,
};
use std::path::{Path, PathBuf};

/// An adapter defined entirely by a manifest. Private fields are A2's to change.
#[derive(Debug, Clone)]
pub struct DeclarativeAdapter {
    info: AdapterInfo,
    spec: schema::Spec,
}

/// Parse and validate a manifest.
pub fn load(text: &str) -> Result<DeclarativeAdapter> {
    let spec = schema::parse(text)?;
    Ok(DeclarativeAdapter {
        info: spec.info.clone(),
        spec,
    })
}

/// Boundary line written before each note inside the block, so later reclaim can tell notes
/// apart. Note bodies must not contain such a line themselves.
fn note_marker(id: &str) -> String {
    format!("<!-- continuo:note {id} -->")
}

fn is_note_marker(line: &str) -> bool {
    let line = line.trim();
    line.starts_with("<!-- continuo:note ") && line.ends_with("-->")
}

impl DeclarativeAdapter {
    /// Roots `detect` looks at for `host`: `host.roots`, or the manifest default under
    /// `host.home`. The host builds the detection view from these.
    pub fn detect_roots(&self, host: &HostEnv) -> Result<Vec<PathBuf>> {
        let roots = if host.roots.is_empty() {
            if !host.home.is_absolute() {
                return Err(Code::OutOfScope.err("the home directory must be an absolute path"));
            }
            vec![host.home.join(&self.spec.default_home)]
        } else {
            host.roots.clone()
        };
        if roots.iter().any(|r| !r.is_absolute()) {
            return Err(Code::OutOfScope.err("configuration roots must be absolute paths"));
        }
        Ok(roots)
    }

    fn check_instance(&self, instance: &Instance) -> Result<PathBuf> {
        if instance.agent != self.info.id {
            return Err(Code::InvalidParams.err(format!(
                "instance belongs to {}, not {}",
                instance.agent, self.info.id
            )));
        }
        if !instance.home.is_absolute() {
            return Err(Code::OutOfScope.err("the configuration root must be an absolute path"));
        }
        Ok(self.instructions_path(&instance.home))
    }

    fn instructions_path(&self, home: &Path) -> PathBuf {
        self.spec
            .instructions
            .file
            .split('/')
            .fold(home.to_path_buf(), |p, part| p.join(part))
    }

    fn skip(set: &mut ImportSet, path: &Path, reason: SkipReason, detail: &str) {
        set.skipped.push(Skipped {
            path: path.to_path_buf(),
            reason,
            detail: detail.into(),
        });
    }

    fn effects_of(&self, text: &str, path: &Path, entry: Option<&str>) -> Effects {
        let mut effects = Effects::none();
        for detector in &self.spec.instructions.detectors {
            if let Some(found) = detector.scan(text) {
                effects.0.push(Effect {
                    kind: found.kind,
                    path: Some(path.display().to_string()),
                    entry: entry.map(str::to_string),
                    detail: found.detail,
                });
            }
        }
        effects
    }
}

impl Adapter for DeclarativeAdapter {
    fn info(&self) -> &AdapterInfo {
        &self.info
    }

    fn read_scope(&self, instance: &Instance) -> Vec<PathBuf> {
        vec![self.instructions_path(&instance.home)]
    }

    fn detect(&self, host: &HostEnv, view: &dyn ReadOnlyView) -> Result<Vec<Instance>> {
        let mut found: Vec<Instance> = Vec::new();
        for root in self.detect_roots(host)? {
            let is_dir = matches!(view.stat(&root)?, Some(s) if s.kind == NodeKind::Dir);
            let has_file = view.stat(&self.instructions_path(&root))?.is_some();
            if (is_dir || has_file) && !found.iter().any(|i| i.home == root) {
                found.push(Instance {
                    agent: self.info.id.clone(),
                    home: root,
                    native_profile: None,
                    version: None,
                    read_only: false,
                });
            }
        }
        Ok(found)
    }

    fn capabilities(&self, instance: &Instance) -> Capabilities {
        Capabilities(vec![Capability {
            scope: self.spec.instructions.scope.clone(),
            resource: Resource::Instructions,
            read: true,
            write: !instance.read_only,
            reclaim: true,
        }])
    }

    fn import(&self, instance: &Instance, view: &dyn ReadOnlyView) -> Result<ImportSet> {
        let path = self.check_instance(instance)?;
        let mut set = ImportSet {
            agent: self.info.id.clone(),
            home: instance.home.clone(),
            items: Vec::new(),
            skipped: Vec::new(),
        };
        let stat = match view.stat(&path) {
            Ok(Some(stat)) => stat,
            Ok(None) => return Ok(set),
            Err(e) if Code::OutOfScope.is(&e) => {
                Self::skip(
                    &mut set,
                    &path,
                    SkipReason::OutOfScope,
                    "outside the read scope",
                );
                return Ok(set);
            }
            Err(e) => return Err(e),
        };
        if stat.kind == NodeKind::Dir {
            Self::skip(
                &mut set,
                &path,
                SkipReason::Unsupported,
                "not a regular file",
            );
            return Ok(set);
        }
        let bytes = match view.read(&path) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                Self::skip(&mut set, &path, SkipReason::Unsupported, "dangling symlink");
                return Ok(set);
            }
            Err(e) if Code::OutOfScope.is(&e) => {
                Self::skip(
                    &mut set,
                    &path,
                    SkipReason::OutOfScope,
                    "symlink leaves the read scope",
                );
                return Ok(set);
            }
            Err(e) if Code::TooLarge.is(&e) => {
                Self::skip(
                    &mut set,
                    &path,
                    SkipReason::TooLarge,
                    "exceeds the read limit",
                );
                return Ok(set);
            }
            Err(e) if Code::InvalidParams.is(&e) => {
                Self::skip(
                    &mut set,
                    &path,
                    SkipReason::Unsupported,
                    "not a regular file",
                );
                return Ok(set);
            }
            Err(e) => return Err(e),
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            Self::skip(&mut set, &path, SkipReason::Unsupported, "not UTF-8 text");
            return Ok(set);
        };
        let source = |locator: Option<&str>| SourceRef {
            path: path.clone(),
            locator: locator.map(str::to_string),
            link: stat.link.clone(),
            sha256: sha256_hex(&bytes),
        };
        let ins = &self.spec.instructions;
        let managed = marked::extract(text, marked::START, marked::END)?;
        let outside = marked::splice(Some(text), marked::START, marked::END, None)?;
        if !outside.trim().is_empty() {
            let effects = self.effects_of(&outside, &path, Some(&ins.import_id));
            let column = if effects.is_empty() {
                Column::Common
            } else {
                let kinds: Vec<String> = effects
                    .0
                    .iter()
                    .map(|e| {
                        serde_json::to_value(e.kind)
                            .ok()
                            .and_then(|v| v.as_str().map(str::to_string))
                            .unwrap_or_default()
                    })
                    .collect();
                Column::Attention {
                    reason: format!("contains {}", kinds.join(", ")),
                }
            };
            set.items.push(ImportItem {
                kind: EntryKind::Note,
                id: ins.import_id.clone(),
                source: source(None),
                class: ImportClass::External,
                load: Some(LoadMode::Always),
                when: None,
                column,
                content: ImportContent::Note { markdown: outside },
                secrets: Vec::new(),
                untranslatable: Vec::new(),
            });
        }
        if let Some(body) = managed {
            set.items.push(ImportItem {
                kind: EntryKind::Note,
                id: ins.managed_id.clone(),
                source: source(Some(marked::START)),
                class: ImportClass::Managed,
                load: Some(LoadMode::Always),
                when: None,
                column: Column::Common,
                content: ImportContent::Note { markdown: body },
                secrets: Vec::new(),
                untranslatable: Vec::new(),
            });
        }
        Ok(set)
    }

    fn render(&self, instance: &Instance, target: &ResolvedTarget) -> Result<Plan> {
        let path = self.check_instance(instance)?;
        if target.agent != self.info.id {
            return Err(Code::InvalidParams.err(format!(
                "target {} is for {}, not {}",
                target.id, target.agent, self.info.id
            )));
        }
        if target.home != instance.home {
            return Err(Code::InvalidParams.err("target and instance have different roots"));
        }
        let mut degradations = Vec::new();
        let mut block = |item: &str, reason: &str| {
            degradations.push(Degradation {
                item: item.to_string(),
                support: Support::Blocked,
                reason: reason.to_string(),
            })
        };
        if instance.read_only {
            block(
                &target.id,
                "the instance is read-only (unknown version or missing capability)",
            );
        }
        if target.persona.is_some() || target.native_profile.is_some() {
            block(
                &target.id,
                "personas and native profiles are not declared by this manifest",
            );
        }
        for note in &target.on_demand {
            block(
                &note.id,
                "on-demand notes are not declared by this manifest",
            );
        }
        for skill in &target.skills {
            block(&skill.id, "skills are not declared by this manifest");
        }
        for mcp in &target.mcp {
            block(&mcp.id, "MCP servers are not declared by this manifest");
        }
        let mut effects = Effects::none();
        let mut body = String::new();
        for (i, note) in target.always.iter().enumerate() {
            let collides = note.body.lines().any(|line| {
                let line = line.trim();
                line == marked::START || line == marked::END || is_note_marker(line)
            });
            if collides {
                block(&note.id, "the note contains a Continuo block marker line");
            }
            effects.extend(self.effects_of(&note.body, &path, Some(&note.id)));
            if i > 0 {
                body.push('\n');
            }
            body.push_str(&note_marker(&note.id));
            body.push('\n');
            body.push_str(&note.body);
            if !note.body.is_empty() && !note.body.ends_with('\n') {
                body.push('\n');
            }
        }
        let resident_chars = body.chars().count() as u64;
        Ok(Plan {
            target: target.id.clone(),
            agent: self.info.id.clone(),
            ops: vec![FileOp::MarkedBlock {
                path,
                start: marked::START.to_string(),
                end: marked::END.to_string(),
                body: (!target.always.is_empty()).then_some(body),
            }],
            effects,
            degradations,
            budget: Budget {
                resident_chars,
                ..Default::default()
            },
            manual_steps: Vec::new(),
        })
    }

    fn read_owned(
        &self,
        instance: &Instance,
        view: &dyn ReadOnlyView,
        receipt: &Receipt,
    ) -> Result<OwnedState> {
        let path = self.check_instance(instance)?;
        let mut regions = Vec::new();
        for entry in &receipt.entries {
            if entry.path != path || entry.locator.as_deref() != Some(marked::START) {
                continue;
            }
            let current = match view.read(&path)? {
                None => None,
                Some(bytes) => {
                    let text = String::from_utf8(bytes)
                        .map_err(|_| Code::Blocked.err("the instruction file is not UTF-8 text"))?;
                    marked::extract(&text, marked::START, marked::END)?
                }
            };
            regions.push(OwnedRegion {
                path: path.clone(),
                locator: entry.locator.clone(),
                recorded: entry.after.clone(),
                current,
            });
        }
        Ok(OwnedState { regions })
    }
}
