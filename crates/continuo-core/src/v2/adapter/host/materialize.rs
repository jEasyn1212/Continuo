//! Native materialization has to preserve bytes the adapter must never receive.
//! This view deliberately implements neither ReadOnlyView nor Debug/Serialize.
use super::HostView;
use crate::{
    v2::{
        adapter::transforms,
        contract::{Code, FileOp, NodeKind, NodeState, ReadOnlyView, StructFormat},
    },
    Result,
};
use std::path::Path;

/// Input to the single-target and shared materializers. For structured native files use
/// `HostView::materializer` on the host's write scope, with the manifest's field rules.
pub struct MaterializeView<'a> {
    view: &'a dyn ReadOnlyView,
    native: Option<&'a HostView>,
}

impl HostView {
    pub fn materializer(&self) -> MaterializeView<'_> {
        MaterializeView {
            view: self,
            native: Some(self),
        }
    }
}

// Keep existing plain-file and fixture callers on their original restricted views.
impl<'a, V: ReadOnlyView> From<&'a V> for MaterializeView<'a> {
    fn from(view: &'a V) -> Self {
        Self { view, native: None }
    }
}

impl<'a> From<&'a dyn ReadOnlyView> for MaterializeView<'a> {
    fn from(view: &'a dyn ReadOnlyView) -> Self {
        Self { view, native: None }
    }
}

impl MaterializeView<'_> {
    pub(in crate::v2::adapter) fn is_link(&self, path: &Path) -> Result<bool> {
        Ok(self
            .view
            .stat(path)?
            .is_some_and(|s| s.kind == NodeKind::Symlink))
    }

    /// The node at `path` itself, a directory with its permissions.
    pub(in crate::v2::adapter) fn node(&self, path: &Path) -> Result<Option<NodeState>> {
        match self.view.stat(path)? {
            Some(stat) if stat.kind == NodeKind::Dir => {
                Ok(Some(NodeState::DirMode { mode: stat.mode }))
            }
            _ => transforms::current_node(self.view, path),
        }
    }

    pub(in crate::v2::adapter) fn list(&self, dir: &Path) -> Result<Vec<String>> {
        self.view.list(dir)
    }

    pub(in crate::v2::adapter) fn current(&self, op: &FileOp) -> Result<Option<NodeState>> {
        let path = op.path();
        let (Some(host), FileOp::StructKey { format, .. }) = (self.native, op) else {
            return transforms::current_node(self.view, path);
        };
        let Some(stat) = host.stat(path)? else {
            return Ok(None);
        };
        if stat.kind != NodeKind::File {
            return Err(Code::Blocked.err("structured key target is not a regular file"));
        }
        let (real, content) = host
            .read_raw(path)?
            .ok_or_else(|| Code::ExternalChange.err("file vanished while reading"))?;
        if !host
            .find_rule(path, &real)
            .is_some_and(|rule| rule.format == *format)
        {
            return Err(Code::OutOfScope.err("structured target lacks a matching field rule"));
        }
        Ok(Some(NodeState::file_mode(content, stat.mode)))
    }

    pub(in crate::v2::adapter) fn apply(
        &self,
        op: &FileOp,
        current: Option<&NodeState>,
    ) -> Result<Option<NodeState>> {
        if let Some(host) = self.native {
            check_operation(host, op)?;
        }
        let mut next = transforms::materialize(op, current)?;
        // Keep the codec's semantics, but splice only the changed JSON member into the
        // native text. Re-serializing a whole account document loses escapes and formatting.
        if let (
            Some(_),
            FileOp::StructKey {
                format: StructFormat::Json,
                pointer,
                ..
            },
            Some(NodeState::File { content: old, .. }),
            Some(NodeState::File { content: new, .. }),
        ) = (self.native, op, current, &mut next)
        {
            *new = super::json_splice::preserve(old, new, pointer)?;
        }
        Ok(next)
    }
}

// A path grant alone must not allow replacing an account file or its entire server table.
fn check_operation(host: &HostView, op: &FileOp) -> Result<()> {
    let rule = host.find_rule(op.path(), op.path());
    let FileOp::StructKey {
        format, pointer, ..
    } = op
    else {
        return if rule.is_some() {
            Err(Code::OutOfScope.err("only managed keys can be written to a structured file"))
        } else {
            Ok(())
        };
    };
    let rule = rule
        .filter(|r| r.format == *format)
        .ok_or_else(|| Code::OutOfScope.err("structured target lacks a matching field rule"))?;
    let key = transforms::structured::parse_pointer(pointer)?;
    for pattern in &rule.portable {
        let parts = transforms::structured::parse_pointer(pattern)?;
        // A manifest declaring /servers/*/url also manages a single /servers/id entry.
        if (key.len() == parts.len() || (key.len() < parts.len() && parts[key.len() - 1] == "*"))
            && parts.iter().zip(&key).all(|(p, k)| p == "*" || p == k)
        {
            return Ok(());
        }
    }
    Err(Code::OutOfScope.err("structured key outside declared fields"))
}
