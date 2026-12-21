//! Manifest body schema for adapter API 1 and its validation. See the module docs in `mod.rs`.
use super::scan::Detector;
use crate::{
    v2::contract::{error::Code, is_id, AdapterInfo},
    Result,
};
use serde::Deserialize;
use std::path::{Component, Path};

/// The only adapter API this loader understands.
pub(super) const API: u32 = 1;

/// Top-level sections that belong to the manifest design (core-model 6.3) but are not available
/// in adapter API 1 as implemented in M1 batch 1. Present → `blocked`, never ignored.
const DEFERRED_SECTIONS: &[&str] = &["persona", "skills", "mcp", "variants", "x", "portable"];

/// `[detect]` keys from the design that would make the host run a program or read the process
/// environment. Present → `blocked`.
const DEFERRED_DETECT: &[&str] = &["binary", "version", "home_env"];

/// Transform names from the design's built-in library that are not implemented yet.
const DEFERRED_TRANSFORMS: &[&str] = &[
    "import_lines",
    "inline_concat",
    "toml_string_key",
    "toml_table_merge",
    "json_pointer_merge",
    "yaml_block_merge",
    "mdc_rule",
    "plugin_bundle",
    "skill_symlink",
    "skill_copy",
    "skill_copy_fix_frontmatter",
    "note_as_skill",
    "env_ref_syntax",
];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    id: String,
    name: String,
    api: u32,
    detect: RawDetect,
    instructions: Option<RawInstructions>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDetect {
    home: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawInstructions {
    file: String,
    transform: String,
    scope: String,
    import_id: String,
    #[serde(default)]
    effects: Vec<String>,
}

/// A validated manifest.
#[derive(Debug, Clone)]
pub(super) struct Spec {
    pub info: AdapterInfo,
    /// Default configuration root relative to the user home (the part after `~/`).
    pub default_home: String,
    pub instructions: Instructions,
}

#[derive(Debug, Clone)]
pub(super) struct Instructions {
    /// Instruction file relative to the instance root, `/`-separated.
    pub file: String,
    pub scope: String,
    /// Library ID proposed for text outside the managed block.
    pub import_id: String,
    /// ID reported for the managed block itself (never imported).
    pub managed_id: String,
    pub detectors: Vec<Detector>,
}

fn invalid(message: impl Into<String>) -> crate::Error {
    Code::InvalidParams.err(message)
}

/// A relative, `/`-separated path with only normal components.
fn relative(field: &str, value: &str) -> Result<()> {
    let path = Path::new(value);
    let ok = !value.is_empty()
        && !value.contains('\\')
        && !value.ends_with('/')
        && path
            .components()
            .all(|c| matches!(c, Component::Normal(s) if !s.is_empty()))
        && !value
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..");
    if ok {
        Ok(())
    } else {
        Err(invalid(format!(
            "manifest {field} must be a relative path inside the configuration root"
        )))
    }
}

pub(super) fn parse(text: &str) -> Result<Spec> {
    let table: toml::Table =
        toml::from_str(text).map_err(|e| invalid(format!("manifest is not valid TOML: {e}")))?;
    // The API version decides how the rest is read, so it is checked first.
    match table.get("api").and_then(toml::Value::as_integer) {
        Some(api) if api == i64::from(API) => {}
        Some(api) if api > 0 => {
            return Err(Code::Blocked.err(format!(
                "adapter API {api} is not supported (this build reads API {API})"
            )))
        }
        _ => return Err(invalid("manifest api must be a positive integer")),
    }
    for key in DEFERRED_SECTIONS {
        if table.contains_key(*key) {
            return Err(Code::Blocked.err(format!(
                "manifest section `{key}` is not supported in adapter API {API} yet"
            )));
        }
    }
    if let Some(detect) = table.get("detect").and_then(toml::Value::as_table) {
        for key in DEFERRED_DETECT {
            if detect.contains_key(*key) {
                return Err(Code::Blocked.err(format!(
                    "manifest detect.{key} would run a program or read the environment; not supported"
                )));
            }
        }
    }
    let raw: Raw = toml::from_str(text).map_err(|e| invalid(format!("manifest: {e}")))?;
    if !is_id(&raw.id) {
        return Err(invalid("manifest id must be a format-1 ID"));
    }
    if raw.name.trim().is_empty() {
        return Err(invalid("manifest name must not be empty"));
    }
    let default_home = raw
        .detect
        .home
        .strip_prefix("~/")
        .ok_or_else(|| invalid("manifest detect.home must start with ~/"))?
        .to_string();
    relative("detect.home", &default_home)?;
    let raw_ins = raw
        .instructions
        .ok_or_else(|| invalid("manifest declares no resource; [instructions] is required"))?;
    relative("instructions.file", &raw_ins.file)?;
    match raw_ins.transform.as_str() {
        "marked_block" => {}
        name if DEFERRED_TRANSFORMS.contains(&name) => {
            return Err(Code::Blocked.err(format!(
                "transform `{name}` is not available in adapter API {API} yet"
            )))
        }
        name => return Err(invalid(format!("unknown transform `{name}`"))),
    }
    if !is_id(&raw_ins.scope) {
        return Err(invalid(
            "manifest instructions.scope must be an ID such as `user`",
        ));
    }
    let managed_id = format!("{}-managed", raw_ins.import_id);
    if !is_id(&raw_ins.import_id) || !is_id(&managed_id) {
        return Err(invalid(
            "manifest instructions.import_id must be a format-1 ID of at most 56 characters",
        ));
    }
    let mut detectors = Vec::new();
    for name in &raw_ins.effects {
        let detector = Detector::from_name(name)
            .ok_or_else(|| invalid(format!("unknown effect detector `{name}`")))?;
        if detectors.contains(&detector) {
            return Err(invalid(format!("effect detector `{name}` is listed twice")));
        }
        detectors.push(detector);
    }
    Ok(Spec {
        info: AdapterInfo {
            id: raw.id,
            name: raw.name,
            api: raw.api,
        },
        default_home,
        instructions: Instructions {
            file: raw_ins.file,
            scope: raw_ins.scope,
            import_id: raw_ins.import_id,
            managed_id,
            detectors,
        },
    })
}
