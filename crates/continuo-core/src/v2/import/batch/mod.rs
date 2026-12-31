//! B7. The host supplies selected roots and a verified library. Scan produces only
//! metadata. Store repeats the whole scan under TxLock, then hands exact source
//! bytes to the service's staging transaction. There is no native apply here.
mod discover;
mod external;
pub(crate) use discover::vendor_problem;
pub use external::external_sources;
pub(crate) use external::{external_entry, External as ListedSource};
mod held;
pub use held::{Compared, Difference, Existing, InSet, Omitted};
mod plan;
mod private;
mod state;
mod suggest;

use crate::{
    format_v1::{Demand, Set},
    v2::{
        adapter::host::{AdapterHost, HostView, SecretLedger},
        contract::*,
        library::{head, Reviewed},
        secrets::encrypt,
        vendor::{self, Checkout, Import, ImportStatus},
        writer::Writer,
    },
    Result,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub use private::PrivateInputs;
pub use state::{incomplete, sources};
pub use suggest::{Basis, Suggestion};

/// One selected instance. A persona is the host's proposed set for an
/// instance-specific instruction, not permission to widen its readership.
#[derive(Clone, Serialize)]
pub struct Source {
    pub instance: Instance,
    pub persona: Option<String>,
}

pub struct Batch<'a> {
    pub host: &'a AdapterHost,
    pub library: &'a Reviewed<'a>,
    pub parent: &'a str,
    pub sources: &'a [Source],
    pub ownership: &'a Ownership,
    /// Additional explicit grants for @imports and skill links only.
    pub trusted: &'a [PathScope],
    /// Host-verified checkout locations, never derived from a native link alone.
    pub vendors: &'a BTreeMap<String, Vec<Checkout>>,
    pub capacity: u64,
    pub guard: &'a PathGuard,
    /// A library change the host adds to the same commit when anything is imported: the
    /// layout targets of the imported roots (review B M1). It is part of the previewed
    /// changes and of the binding the person confirms.
    pub layout: Option<&'a RepoFileChange>,
    /// Persona sets that layout binds: a missing one is created empty in the same commit.
    pub personas: &'a BTreeSet<String>,
    /// Store `layout` even when nothing is chosen: a new agent whose content the library has
    /// already still has to be connected.
    pub connect: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Instructions,
    Identity,
    Rules,
    Reference,
    Package,
    Vendor,
    LocalLink,
    Connection,
}

#[derive(Debug, Clone, Serialize)]
pub struct Location {
    pub agent: String,
    pub profile: Option<String>,
    pub source: SourceRef,
    pub origin: Origin,
    /// The persona this place belongs to; `None` where every persona of the agent reads it.
    pub persona: Option<String>,
    pub takeover: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Destination {
    Encrypted,
    LocalOnly,
    Discard,
    Plain,
}

#[derive(Debug, Clone, Serialize)]
pub struct SecretField {
    pub key: String,
    pub field: String,
    pub options: Vec<Destination>,
    /// True when the field name and value do not match known secret rules, so the person must
    /// decide whether to encrypt it or store it in plain text.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uncertain: bool,
    /// Fixed warning explaining that storing without encryption writes plain text to the library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    /// Explicit destination, never guessed from an ambiguous proposed name.
    pub id: String,
    pub set: String,
    /// Agents to limit it to (`only` of the set); empty: every agent the set reaches.
    #[serde(default)]
    pub only: Vec<String>,
    #[serde(default)]
    pub secrets: BTreeMap<String, Destination>,
    /// Encrypt every secret or unrecognized field on this connection not explicitly set in
    /// `secrets`.
    #[serde(default)]
    pub encrypt_all_secrets: bool,
    /// Encrypt an entire note or own skill before its first commit.
    #[serde(default)]
    pub encrypt: bool,
    /// Import the skill with its description in quotes ([`Candidate::quote`]); the native file
    /// stays as it is.
    #[serde(default)]
    pub quote_description: bool,
}

impl Choice {
    /// The chosen destination for `field`, honoring `encrypt_all_secrets` when no per-field
    /// route was given.
    pub fn route_for(&self, field: &SecretField) -> Option<Destination> {
        self.secrets
            .get(&field.key)
            .copied()
            .or_else(|| self.encrypt_all_secrets.then_some(Destination::Encrypted))
    }
}

pub type Selection = BTreeMap<String, Choice>;

/// A skill link that leads out of what the selected configuration may read.
#[derive(Debug, Serialize)]
pub struct External {
    /// Where the link leads. Only its text was read, not what is there.
    pub path: PathBuf,
    /// Where my-skills keeps its source list beside such a checkout; not looked at either.
    pub manifest: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct Candidate {
    pub key: String,
    pub id: String,
    pub kind: EntryKind,
    pub column: Column,
    pub sources: Vec<Location>,
    pub sha256: String,
    pub load: Option<LoadMode>,
    pub effects: Effects,
    pub secrets: Vec<SecretField>,
    pub encryption_prompt: Option<&'static str>,
    pub fields: Vec<String>,
    pub pins: Vec<vendor::Pin>,
    /// A skill whose `SKILL.md` cannot be read: why, in words. It cannot be chosen, unless as
    /// `quote` says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unreadable: Option<String>,
    /// All that is wrong is that the description has no quotes: it can be chosen with
    /// `quote_description`. The two texts are the person's and not part of the answer by
    /// themselves, like [`Preview::differences`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote: Option<Quote>,
    /// Set where the person could say what third-party skill this is.
    pub external: Option<External>,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grant_warning: Option<String>,
    pub selectable: bool,
    /// Where to put it and why; `None` for something that stays on this machine.
    pub suggestion: Option<Suggestion>,
}

/// One line of a `SKILL.md`, as it is and as it would be stored.
#[derive(Debug, Serialize)]
pub struct Quote {
    pub line: usize,
    #[serde(skip)]
    pub before: String,
    #[serde(skip)]
    pub after: String,
}

#[derive(Debug, Serialize)]
pub struct Skip {
    pub path: PathBuf,
    /// D1 extended `contract::SkipReason` with `managed` and `existing`, replacing B7's local
    /// `Omitted` and A4's `unsupported` plus detail.
    pub reason: SkipReason,
}

#[derive(Debug, Serialize)]
pub struct Preview {
    pub digest: String,
    pub items: Vec<Candidate>,
    /// Each place that is not offered. What the library has already is listed in `existing`
    /// too, by entry.
    pub skipped: Vec<Skip>,
    pub existing: Vec<Existing>,
    /// By `items[].key`: both texts where the library has another content under the same name.
    /// Not part of the answer by itself; the service decides who gets to see native text.
    #[serde(skip)]
    pub differences: BTreeMap<String, Vec<Difference>>,
    pub choices: Selection,
    pub effects: Effects,
    pub changes: Vec<api::RepoFileSummary>,
    pub incomplete: Vec<String>,
    pub binding: ConfirmationBinding,
}

#[derive(Debug, Serialize)]
pub struct Outcome {
    pub incomplete: Vec<String>,
    pub published: bool,
}

// No Debug or Serialize on payloads, including native server arguments.
enum Content {
    Note(String),
    Package(BTreeMap<String, RepoBlob>),
    Vendor(Import),
    Connection(Value, usize),
    Withheld(Option<String>),
    Local,
}
struct Found {
    row: Candidate,
    content: Content,
    real: PathBuf,
}
impl Found {
    /// The package as `quote` would store it.
    fn quoted(&self) -> Option<BTreeMap<String, RepoBlob>> {
        let (Some(_), Content::Package(files)) = (&self.row.quote, &self.content) else {
            return None;
        };
        let mut files = files.clone();
        let file = files.get_mut("SKILL.md")?;
        file.content = head::quoted(std::str::from_utf8(&file.content).ok()?)?
            .text
            .into_bytes();
        Some(files)
    }
}
#[derive(Default)]
struct Inventory {
    found: Vec<Found>,
    ledgers: Vec<SecretLedger>,
    skipped: Vec<Skip>,
    // Include even unselected and empty sources and changes of mode/link identity.
    evidence: Vec<String>,
}

fn invalid() -> crate::Error {
    Code::InvalidParams.err("invalid import choice or source")
}
fn stale() -> crate::Error {
    Code::PlanChanged.err("import changed since review; preview again")
}
fn blocked() -> crate::Error {
    Code::Blocked.err(
        "安全检查没通过，没能定位到具体条目。请核对来源文件，移除明文密钥或本机路径后再收进来。",
    )
}
fn attention(reason: &str) -> Column {
    Column::Attention {
        reason: reason.into(),
    }
}

struct Prepared {
    preview: Preview,
    changes: RepoChangeset,
    private: PrivateInputs,
    vendors: Vec<String>,
}

impl Batch<'_> {
    pub fn preview(&self, choices: &Selection) -> Result<Preview> {
        Ok(self.prepare(choices, None)?.preview)
    }

    pub(crate) fn preview_for(&self, choices: &Selection, context: &str) -> Result<Preview> {
        Ok(self.prepare(choices, Some(context))?.preview)
    }

    fn prepare(&self, choices: &Selection, context: Option<&str>) -> Result<Prepared> {
        if self.parent.is_empty() || self.host.user_home() != self.guard.home() {
            return Err(invalid());
        }
        self.library.recheck()?;
        let mut inventory = self.discover()?;
        inventory.deduplicate()?;
        inventory.suggest(self.library.library().common());
        let mut plan = self.plan(inventory, choices)?;
        if let Some(context) = context {
            let binding = &mut plan.preview.binding;
            binding.method = "import.batch_commit".into();
            binding.before = digest_json(&(&binding.before, context))?;
            plan.preview.digest = binding.digest()?;
        }
        Ok(plan)
    }

    /// Service obtains Confirm::Always on preview.binding, then reopens the
    /// reviewed parent and passes the same selection here. The callback must
    /// store the complete batch atomically, including C2 inputs, or return Err.
    /// Only the service may supply the callback. Never infer success from preview.
    pub fn store(
        &self,
        lock: &TxLock,
        choices: &Selection,
        proof: &Confirmation,
        publish: impl FnOnce(&RepoChangeset, PrivateInputs) -> Result<()>,
    ) -> Result<Outcome> {
        self.store_for(lock, choices, proof, None, publish)
    }

    pub(crate) fn store_for(
        &self,
        lock: &TxLock,
        choices: &Selection,
        proof: &Confirmation,
        context: Option<&str>,
        publish: impl FnOnce(&RepoChangeset, PrivateInputs) -> Result<()>,
    ) -> Result<Outcome> {
        if lock.guard() != self.guard {
            return Err(invalid());
        }
        let Prepared {
            preview,
            changes,
            private,
            vendors,
        } = self.prepare(choices, context).map_err(|e| {
            if Code::InvalidParams.is(&e) {
                stale()
            } else {
                e
            }
        })?;
        if preview.binding.digest()? != proof.binding() {
            return Err(stale());
        }
        if preview.effects.tier() == Tier::Pause {
            return Err(blocked());
        }
        let repo_id = self.library.library().repo_id();
        let mut pending = incomplete(lock, repo_id)?;
        // Mark before storage so even interruption or an unknown push outcome
        // cannot be interpreted as a recoverable, complete import.
        if !vendors.is_empty() {
            let prior = pending.clone();
            pending.extend(vendors.iter().cloned());
            state::save(lock, repo_id, &prior, &pending)?;
            let checkouts = vendors
                .iter()
                .filter_map(|id| self.vendors.get(id))
                .flatten();
            let folders = checkouts.map(|c| match c.subdir.as_str() {
                "." => c.checkout.clone(),
                subdir => c.checkout.join(subdir),
            });
            state::approve(lock, repo_id, folders)?;
        }
        let published = if let Some(id) = preview.incomplete.first() {
            let item = Import::Incomplete { id: id.clone() };
            matches!(item.store(|_| Err(blocked()))?, ImportStatus::Stored)
        } else if changes.changes.is_empty() && private.is_empty() {
            false
        } else if let Some(id) = vendors.first() {
            // B9 classifies capacity / I/O / push failures. The plan includes
            // every selected snapshot, lock, reference and other source together.
            let item = Import::Ready {
                id: id.clone(),
                plan: changes,
                warnings: vec![],
            };
            matches!(
                item.store(|plan| publish(plan, private))?,
                ImportStatus::Stored
            )
        } else {
            publish(&changes, private)?;
            true
        };
        if published && !vendors.is_empty() {
            let prior = pending.clone();
            for id in &vendors {
                pending.remove(id);
            }
            state::save(lock, repo_id, &prior, &pending)?;
        }
        Ok(Outcome {
            incomplete: pending.into_iter().collect(),
            published,
        })
    }
}

impl Inventory {
    fn deduplicate(&mut self) -> Result<()> {
        // Physical path and locator first. A changed observation of the same
        // resource is a stale scan, never a reason to discard a conflicting copy.
        let mut paths = BTreeMap::new();
        let mut hashes = BTreeMap::new();
        let mut rows: Vec<Found> = vec![];
        for item in std::mem::take(&mut self.found) {
            let first = &item.row.sources[0];
            let address = (
                item.row.kind,
                item.real.clone(),
                first.source.locator.clone(),
            );
            let hash = (item.row.kind, item.row.sha256.clone(), item.row.selectable);
            let prior = paths.get(&address).or_else(|| hashes.get(&hash)).copied();
            let index: usize = prior.unwrap_or(rows.len());
            paths.insert(address, index);
            hashes.insert(hash, index);
            if let Some(existing) = rows.get_mut(index) {
                if existing.row.sha256 != item.row.sha256 {
                    return Err(stale());
                }
                existing.row.effects.extend(item.row.effects);
                if !matches!(
                    existing.row.column,
                    Column::Attention { .. } | Column::Local
                ) && matches!(item.row.column, Column::Attention { .. })
                {
                    existing.row.column = item.row.column.clone();
                }
                if existing.row.load != item.row.load {
                    existing.row.column = attention("相同内容有不同加载方式，需确认");
                    existing.row.warnings.push(
                        "同一来源既选了「每次对话都读」，又选了「用到再读」，默认用后者".into(),
                    );
                    existing.row.load = Some(LoadMode::OnDemand);
                }
                existing.row.sources.extend(item.row.sources);
            } else {
                rows.push(item);
            }
        }
        self.found = rows;
        Ok(())
    }
}
