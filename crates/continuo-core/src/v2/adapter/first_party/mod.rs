//! First-party declarative manifests, compiled in. Each agent has a data directory named by its
//! ID (`claude-code/`, `codex/`, `hermes/`) holding `manifest.toml` and contract samples;
//! the owning package edits only that directory. Registering a new directory here is an
//! integrator change.
pub const BUILTIN: &[(&str, &str)] = &[
    ("claude-code", include_str!("claude-code/manifest.toml")),
    ("codex", include_str!("codex/manifest.toml")),
    ("hermes", include_str!("hermes/manifest.toml")),
];

pub fn manifest(agent: &str) -> Option<&'static str> {
    BUILTIN
        .iter()
        .find(|(id, _)| *id == agent)
        .map(|(_, text)| *text)
}
