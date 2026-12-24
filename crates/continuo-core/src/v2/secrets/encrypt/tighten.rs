//! Encrypting an entry closes the native files that hold it: other accounts lose their
//! permissions once the ciphertext is published, not a word of the text changes. Only files on
//! the ownership record that name the entry, never through a link. The person confirms the list;
//! a file that is not what they confirmed any more is left alone, and the entry stays encrypted.
use crate::{
    v2::{
        adapter::host::{twice, TWICE},
        contract::{Changeset, Code, FileChange, NodeState, Ownership, TxLock},
        secrets::sealed::{open_to_others, OTHERS},
        service::ServiceEnv,
        takeover::verify::read_node,
        writer::Writer,
    },
    Error, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;

/// A file as it was confirmed.
#[derive(Clone, Serialize, Deserialize)]
struct Open {
    path: PathBuf,
    mode: u32,
    sha256: String,
}

/// What a confirmed encryption closes. Kept with the publication attempt, so a push whose
/// outcome is only known later closes the same files.
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Tighten(Vec<Open>);

/// What became of the files.
#[derive(Default, Serialize)]
pub(crate) struct Tightened {
    tightened: Vec<PathBuf>,
    not_tightened: Vec<Value>,
}

impl Tightened {
    /// Put both lists into the answer (or the details of an error) of the operation.
    pub fn report(&self, out: &mut Value) {
        out["tightened"] = json!(self.tightened);
        out["not_tightened"] = json!(self.not_tightened);
    }
}

fn octal(mode: u32) -> String {
    format!("{mode:04o}")
}

impl Tighten {
    /// The native files that hold `entry` (`notes/<id>`, `skills/<id>`) and are open to others.
    pub fn find(env: &ServiceEnv, entry: &str) -> Result<Self> {
        let owned = Writer::new(env.paths()).ownership()?;
        let read = |path: &_| read_node(env.guard(), path).ok().flatten();
        let open = open_to_others(
            &owned,
            |s| format!("{}/{}", s.kind.dir(), s.id) == entry,
            read,
        );
        Ok(Self(
            open.map(|(path, node)| Open {
                path: path.clone(),
                mode: node.mode().unwrap_or_default(),
                sha256: node.sha256(),
            })
            .collect(),
        ))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `tightens` of the preview. One with `why` cannot be closed as it is now.
    pub fn rows(&self) -> Vec<Value> {
        let row = |f: &Open| {
            let mut row = json!({"path": f.path, "from": octal(f.mode)});
            if twice(&f.path) {
                row["why"] = json!(TWICE);
            }
            row
        };
        self.0.iter().map(row).collect()
    }

    /// The path of each file and its line in the confirmation.
    pub fn lines(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.0.iter().map(|f| {
            let (path, from, to) = (f.path.display(), octal(f.mode), octal(f.mode & !OTHERS));
            let line = match twice(&f.path) {
                true => format!("{path} 的权限是 {from}，收不紧，别的账户还能读：{TWICE}"),
                false => format!("推送成功后把 {path} 的权限从 {from} 收紧为 {to}，只有你能读"),
            };
            (path.to_string(), line)
        })
    }

    /// Close them, each on its own, so one that cannot be does not keep the others open. The
    /// publication is proven by now and stands whatever happens here. Repeating it is harmless.
    pub fn finish(&self, lock: &TxLock) -> Tightened {
        let writer = Writer::new(lock.paths());
        let owned = writer.ownership();
        let mut out = Tightened::default();
        for file in &self.0 {
            let owned = owned.as_ref().map_err(Error::clone);
            let closed = owned.and_then(|owned| file.close(lock, &writer, owned));
            let reason = match closed {
                Ok(true) => {
                    out.tightened.push(file.path.clone());
                    continue;
                }
                Ok(false) => "edited",
                // Taking permissions from one name would take them from the other.
                Err(_) if twice(&file.path) => "hard_link",
                Err(e) => reason(&e),
            };
            let mut row = json!({"path": file.path, "reason": reason});
            if reason == "hard_link" {
                row["why"] = json!(TWICE);
            }
            out.not_tightened.push(row);
        }
        out
    }
}

fn reason(e: &Error) -> &'static str {
    let refused = [libc::EACCES, libc::EPERM].map(|code| format!("(os error {code})"));
    match e.code.as_str() {
        "external_change" => "edited",
        "io_error" if refused.iter().any(|r| e.message.ends_with(r)) => "denied",
        _ => "failed",
    }
}

impl Open {
    /// False when the file is not the confirmed one any more.
    fn close(&self, lock: &TxLock, writer: &Writer, owned: &Ownership) -> Result<bool> {
        let now = match read_node(lock.guard(), &self.path) {
            Ok(node) => node,
            // Reached through a link now.
            Err(e) if Code::OutOfScope.is(&e) => return Ok(false),
            Err(e) => return Err(e),
        };
        let (Some(NodeState::File { content, mode }), Some(recorded)) =
            (&now, owned.get(&self.path))
        else {
            return Ok(false);
        };
        let private = self.mode & !OTHERS;
        let confirmed = NodeState::file_mode(content.clone(), self.mode).sha256();
        if confirmed != self.sha256 || ![self.mode, private].contains(mode) {
            return Ok(false);
        }
        let after = NodeState::file_mode(content.clone(), private);
        let mut fragments = recorded.clone();
        // The record of a whole file covers its permissions. One that says something else (the
        // file was edited by hand before) keeps saying so.
        for f in fragments.iter_mut().filter(|f| f.locator.is_none()) {
            if f.sha256.as_ref() == Some(&confirmed) {
                f.sha256 = Some(after.sha256());
            }
        }
        let changes = Changeset {
            changes: vec![FileChange {
                path: self.path.clone(),
                before: now,
                after: Some(after),
                fragments,
            }],
            reverts: None,
            links: Vec::new(),
        };
        if let Err(e) = writer.apply(lock, &changes) {
            writer.recover(lock)?;
            return Err(e);
        }
        Ok(true)
    }
}
