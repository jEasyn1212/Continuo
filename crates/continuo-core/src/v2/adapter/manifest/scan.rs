//! The agent behaviours a manifest can name in `instructions.effects`: what its agent does with
//! rendered text. Which text that is about is not decided here but by the one rule for every
//! text (`effects::note_effects`).
use crate::v2::contract::EffectKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Detector {
    /// `` !`command` ``: Claude Code runs the command when the text loads.
    BangCommand,
    /// `@path`: Claude Code pulls in another file.
    AtImport,
}

impl Detector {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "bang_command" => Some(Detector::BangCommand),
            "at_import" => Some(Detector::AtImport),
            _ => None,
        }
    }

    pub fn kind(self) -> EffectKind {
        match self {
            Detector::BangCommand => EffectKind::DynamicCommand,
            Detector::AtImport => EffectKind::ExternalReference,
        }
    }
}

const SCRIPT_EXTENSIONS: &[&str] = &[
    "sh", "bash", "zsh", "fish", "py", "rb", "pl", "js", "mjs", "cjs", "ts", "mts", "ps1", "bat",
    "cmd", "exe", "bin", "so", "dylib", "dll",
];

/// True when a relative skill file path looks like a script or binary (executable content).
pub fn is_script_path(rel_path: &str) -> bool {
    if rel_path.starts_with("scripts/") || rel_path.contains("/scripts/") {
        return true;
    }
    let ext = rel_path
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, e)| e.to_ascii_lowercase());
    ext.is_some_and(|e| SCRIPT_EXTENSIONS.contains(&e.as_str()))
}
