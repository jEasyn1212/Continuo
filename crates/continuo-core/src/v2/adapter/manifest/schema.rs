//! Manifest body schema for adapter API 1 (B3 full M1 declarative schema) and its validation.
//!
//! Supported sections:
//! - Outer identity: `id`, `name`, `api = 1`, optional `supported_versions`, `tried_version`,
//!   `require_version`, `exclude`
//! - `[detect]`: `home`, optional `profiles_dir`, `profile_file_suffix`
//! - `[profiles]`: optional `dir` (with `{native_profile}`)
//! - `[instructions]`: `file`, `transform` (`marked_block` | `toml_string_key`), optional `key`,
//!   `scope`, optional `include_persona`, `import_id`, `effects`
//! - `[persona]`: optional `file`, `transform` (`toml_string_key` | `marked_block`), optional
//!   `key`, `scope`, optional `import_id`, `effects`
//! - `[on_demand]`: optional `common_mode` (`skill` | `index`), `persona_mode` (`index` | `skill`)
//! - `[skills]`: optional `writes`, `reads`, `scope`, `ignore`, `bundled_manifest`, `categories`,
//!   `install_modes`
//! - `[mcp]`: optional `file`, `default_root_file`, `transform` (`json_pointer_merge` |
//!   `toml_table_merge` | `yaml_block_merge`), `table`, `scope`, `type_field`, `default_enabled`,
//!   `secret_style`, `stdio`, `http`
//! - `[x.target.<field>]` & `[x.mcp.<field>]`: typed extension schemas
//! - `[[variants]]`: version-gated overrides (`version`, optional `read_only`, and overrides for
//!   `instructions`, `persona`, `on_demand`, `skills`, `mcp`)
use super::{
    extension::{ExtensionField, ExtensionSchema, ExtensionType},
    scan::Detector,
    version::{Version, VersionReq},
};
use crate::{
    v2::{
        adapter::transforms::{
            mcp::{HttpFields, McpCodec, SecretStyle, StdioFields},
            structured,
        },
        contract::{error::Code, is_id, AdapterInfo, SkillInstall, StructFormat},
    },
    Result,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Component, Path},
};

/// The only adapter API this loader understands.
pub const API: u32 = 1;

/// Top-level sections reserved for future milestones: present → `blocked`, never ignored.
const DEFERRED_SECTIONS: &[&str] = &["portable"];

/// `[detect]` keys that would make an adapter spawn programs or read the process environment:
/// present → `blocked`.
const DEFERRED_DETECT: &[&str] = &["binary", "version", "home_env"];

/// Transform names from the M3 design library not yet implemented in M1: present → `blocked`.
const DEFERRED_TRANSFORMS: &[&str] = &[
    "import_lines",
    "inline_concat",
    "mdc_rule",
    "plugin_bundle",
    "skill_copy_fix_frontmatter",
    "env_ref_syntax",
];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    id: String,
    name: String,
    api: u32,
    #[serde(default)]
    supported_versions: Option<String>,
    #[serde(default)]
    tried_version: Option<String>,
    #[serde(default)]
    require_version: bool,
    #[serde(default)]
    exclude: Vec<String>,
    detect: RawDetect,
    #[serde(default)]
    profiles: Option<RawProfiles>,
    instructions: Option<RawInstructions>,
    #[serde(default)]
    persona: Option<RawPersona>,
    #[serde(default)]
    on_demand: Option<RawOnDemand>,
    #[serde(default)]
    skills: Option<RawSkills>,
    #[serde(default)]
    mcp: Option<RawMcp>,
    #[serde(default)]
    x: Option<RawExtensions>,
    #[serde(default)]
    variants: Vec<RawVariant>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDetect {
    home: String,
    #[serde(default)]
    profiles_dir: Option<String>,
    #[serde(default)]
    profile_file_suffix: Option<String>,
    #[serde(default)]
    siblings: Option<Siblings>,
}

/// More configuration roots than the default one: directories right below HOME whose name starts
/// with `prefix` and which hold one of `marks`. One is taken to be in use when it also holds one
/// of `used`, which the agent writes when it runs with that root, and no word of its name is one
/// of `others`, the names other programs give their own directories.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Siblings {
    pub prefix: String,
    pub marks: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub used: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProfiles {
    dir: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawInstructions {
    file: String,
    transform: String,
    #[serde(default)]
    key: Option<String>,
    scope: String,
    #[serde(default)]
    include_persona: bool,
    import_id: String,
    #[serde(default)]
    effects: Vec<String>,
    /// Files that, when present and non-empty, replace `file` for the agent (Codex
    /// `AGENTS.override.md`). The host pauses the target instead of writing a file nobody reads.
    #[serde(default)]
    shadowed_by: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPersona {
    file: String,
    transform: String,
    #[serde(default)]
    key: Option<String>,
    #[serde(default = "default_profile_scope")]
    scope: String,
    #[serde(default)]
    import_id: Option<String>,
    #[serde(default)]
    effects: Vec<String>,
}

fn default_profile_scope() -> String {
    "profile".to_string()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOnDemand {
    #[serde(default = "default_skill_mode")]
    common_mode: String,
    #[serde(default = "default_index_mode")]
    persona_mode: String,
}

fn default_skill_mode() -> String {
    "skill".to_string()
}

fn default_index_mode() -> String {
    "index".to_string()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSkills {
    writes: Vec<String>,
    #[serde(default)]
    reads: Vec<String>,
    #[serde(default = "default_user_scope")]
    scope: String,
    #[serde(default)]
    ignore: Vec<String>,
    #[serde(default)]
    bundled_manifest: Option<String>,
    #[serde(default)]
    categories: bool,
    #[serde(default)]
    install_modes: Vec<String>,
}

fn default_user_scope() -> String {
    "user".to_string()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMcp {
    file: String,
    #[serde(default)]
    default_root_file: Option<String>,
    transform: String,
    table: String,
    #[serde(default = "default_user_scope")]
    scope: String,
    #[serde(default)]
    type_field: Option<String>,
    #[serde(default)]
    default_enabled: bool,
    #[serde(default = "default_secret_style")]
    secret_style: String,
    stdio: RawStdioFields,
    http: RawHttpFields,
}

fn default_secret_style() -> String {
    "dollar_brace".to_string()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStdioFields {
    command: String,
    args: String,
    #[serde(default)]
    env: Option<String>,
    #[serde(default)]
    env_vars: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawHttpFields {
    url: String,
    #[serde(default)]
    headers: Option<String>,
    #[serde(default)]
    headers_env: Option<String>,
    #[serde(default)]
    bearer_env: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawExtensions {
    #[serde(default)]
    target: BTreeMap<String, RawExtensionField>,
    #[serde(default)]
    mcp: BTreeMap<String, RawExtensionField>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawExtensionField {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    default: Option<toml::Value>,
    #[serde(default, rename = "enum")]
    allowed: Vec<String>,
    #[serde(default)]
    min: Option<i64>,
    #[serde(default)]
    max: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawVariant {
    version: String,
    #[serde(default)]
    read_only: bool,
    #[serde(default)]
    instructions: Option<RawInstructions>,
    #[serde(default)]
    persona: Option<RawPersona>,
    #[serde(default)]
    on_demand: Option<RawOnDemand>,
    #[serde(default)]
    skills: Option<RawSkills>,
    #[serde(default)]
    mcp: Option<RawMcp>,
}

/// Validated manifest specification.
#[derive(Debug, Clone)]
pub(super) struct Spec {
    pub info: AdapterInfo,
    pub supported_versions: Option<VersionReq>,
    /// The newest version the agent was tried with, one of the supported ones.
    pub tried_version: Option<Version>,
    pub require_version: bool,
    pub exclude: Vec<String>,
    /// Default configuration root relative to the user home (the part after `~/`).
    pub default_home: String,
    pub profiles_dir: Option<String>,
    pub profile_file_suffix: Option<String>,
    pub siblings: Option<Siblings>,
    pub profile_dir_template: Option<String>,
    pub base: VariantBody,
    pub variants: Vec<Variant>,
    pub target_x: ExtensionSchema,
    pub mcp_x: ExtensionSchema,
}

#[derive(Debug, Clone)]
pub(super) struct VariantBody {
    pub instructions: Instructions,
    pub persona: Option<Persona>,
    pub on_demand: Option<OnDemand>,
    pub skills: Option<Skills>,
    pub mcp: Option<Mcp>,
}

#[derive(Debug, Clone)]
pub(super) struct Variant {
    pub version: VersionReq,
    pub read_only: bool,
    pub instructions: Option<Instructions>,
    pub persona: Option<Persona>,
    pub on_demand: Option<OnDemand>,
    pub skills: Option<Skills>,
    pub mcp: Option<Mcp>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TextTransform {
    MarkedBlock,
    TomlStringKey { pointer: String },
}

#[derive(Debug, Clone)]
pub(super) struct Instructions {
    pub file: String,
    pub transform: TextTransform,
    pub scope: String,
    pub include_persona: bool,
    pub import_id: String,
    pub managed_id: String,
    pub detectors: Vec<Detector>,
    pub shadowed_by: Vec<String>,
}

#[derive(Debug, Clone)]
pub(super) struct Persona {
    pub file: String,
    pub transform: TextTransform,
    pub scope: String,
    pub import_id: String,
    pub managed_id: String,
    pub detectors: Vec<Detector>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OnDemandMode {
    Skill,
    Index,
}

#[derive(Debug, Clone)]
pub(super) struct OnDemand {
    pub common_mode: OnDemandMode,
    pub persona_mode: OnDemandMode,
}

#[derive(Debug, Clone)]
pub(super) struct Skills {
    pub writes: Vec<String>,
    pub reads: Vec<String>,
    pub scope: String,
    pub ignore: Vec<String>,
    pub bundled_manifest: Option<String>,
    pub categories: bool,
    pub install_modes: Vec<SkillInstall>,
}

#[derive(Debug, Clone)]
pub(super) struct Mcp {
    pub file: String,
    pub default_root_file: Option<String>,
    pub scope: String,
    pub codec: McpCodec,
}

fn invalid(message: impl Into<String>) -> crate::Error {
    Code::InvalidParams.err(message)
}

/// A relative, `/`-separated path with only normal components (no `.`, `..`, `\`).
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

/// Validate a manifest path template:
/// - `<rel>` (inside `{home}`)
/// - `{home}/<rel>`
/// - `{profile_root}/<rel>`
/// - `~/<rel>`
/// And allow `{native_profile}` as a placeholder inside normal components.
fn path_template(field: &str, value: &str, allow_tilde: bool) -> Result<()> {
    if value.is_empty() || value.contains('\\') || value.ends_with('/') {
        return Err(invalid(format!(
            "manifest {field} is not a valid path template"
        )));
    }
    let body = if let Some(rest) = value.strip_prefix("~/") {
        if !allow_tilde {
            return Err(invalid(format!(
                "manifest {field} must be relative to the configuration root"
            )));
        }
        rest
    } else if let Some(rest) = value.strip_prefix("{home}/") {
        rest
    } else if let Some(rest) = value.strip_prefix("{profile_root}/") {
        rest
    } else if value == "{home}" || value == "{profile_root}" {
        return Err(invalid(format!(
            "manifest {field} must name a path below the root"
        )));
    } else if value.starts_with('/') {
        return Err(invalid(format!(
            "manifest {field} must not be an absolute path"
        )));
    } else {
        value
    };
    if body.is_empty() {
        return Err(invalid(format!("manifest {field} is empty")));
    }
    // Check unknown template tokens.
    let mut rest = body;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            return Err(invalid(format!(
                "manifest {field} has an unclosed placeholder"
            )));
        };
        let token = &after[..close];
        if token != "native_profile" {
            return Err(invalid(format!(
                "manifest {field} uses unknown placeholder `{{{token}}}`"
            )));
        }
        rest = &after[close + 1..];
    }
    let substituted = body.replace("{native_profile}", "profile");
    relative(field, &substituted)
}

fn parse_detectors(names: &[String]) -> Result<Vec<Detector>> {
    let mut detectors = Vec::new();
    for name in names {
        let detector = Detector::from_name(name)
            .ok_or_else(|| invalid(format!("unknown effect detector `{name}`")))?;
        if detectors.contains(&detector) {
            return Err(invalid(format!("effect detector `{name}` is listed twice")));
        }
        detectors.push(detector);
    }
    Ok(detectors)
}

fn parse_text_transform(field: &str, name: &str, key: Option<&str>) -> Result<TextTransform> {
    match name {
        "marked_block" => {
            if key.is_some() {
                return Err(invalid(format!(
                    "manifest {field}.key is only valid for structured key transforms"
                )));
            }
            Ok(TextTransform::MarkedBlock)
        }
        "toml_string_key" => {
            let raw_key = key.ok_or_else(|| {
                invalid(format!(
                    "manifest {field}.key is required for transform `toml_string_key`"
                ))
            })?;
            let pointer = if raw_key.starts_with('/') {
                raw_key.to_string()
            } else {
                format!("/{raw_key}")
            };
            structured::parse_pointer(&pointer)?;
            Ok(TextTransform::TomlStringKey { pointer })
        }
        other if DEFERRED_TRANSFORMS.contains(&other) => Err(Code::Blocked.err(format!(
            "transform `{other}` is not available in adapter API {API} yet"
        ))),
        other => Err(invalid(format!("unknown transform `{other}`"))),
    }
}

fn parse_instructions(raw: RawInstructions) -> Result<Instructions> {
    path_template("instructions.file", &raw.file, false)?;
    for shadow in &raw.shadowed_by {
        path_template("instructions.shadowed_by", shadow, false)?;
    }
    let transform = parse_text_transform("instructions", &raw.transform, raw.key.as_deref())?;
    if !is_id(&raw.scope) {
        return Err(invalid(
            "manifest instructions.scope must be an ID such as `user`",
        ));
    }
    let managed_id = format!("{}-managed", raw.import_id);
    if !is_id(&raw.import_id) || !is_id(&managed_id) {
        return Err(invalid(
            "manifest instructions.import_id must be a format-1 ID of at most 56 characters",
        ));
    }
    let detectors = parse_detectors(&raw.effects)?;
    Ok(Instructions {
        file: raw.file,
        transform,
        scope: raw.scope,
        include_persona: raw.include_persona,
        import_id: raw.import_id,
        managed_id,
        detectors,
        shadowed_by: raw.shadowed_by,
    })
}

fn parse_persona(agent_id: &str, raw: RawPersona) -> Result<Persona> {
    path_template("persona.file", &raw.file, false)?;
    let transform = parse_text_transform("persona", &raw.transform, raw.key.as_deref())?;
    if !is_id(&raw.scope) {
        return Err(invalid("manifest persona.scope must be a format-1 ID"));
    }
    let import_id = raw
        .import_id
        .unwrap_or_else(|| format!("{agent_id}-persona"));
    let managed_id = format!("{import_id}-managed");
    if !is_id(&import_id) || !is_id(&managed_id) {
        return Err(invalid(
            "manifest persona.import_id must be a format-1 ID of at most 56 characters",
        ));
    }
    let detectors = parse_detectors(&raw.effects)?;
    Ok(Persona {
        file: raw.file,
        transform,
        scope: raw.scope,
        import_id,
        managed_id,
        detectors,
    })
}

fn parse_on_demand_mode(field: &str, mode: &str) -> Result<OnDemandMode> {
    match mode {
        "skill" => Ok(OnDemandMode::Skill),
        "index" => Ok(OnDemandMode::Index),
        other => Err(invalid(format!(
            "manifest on_demand.{field} must be `skill` or `index`, got `{other}`"
        ))),
    }
}

fn parse_on_demand(raw: RawOnDemand) -> Result<OnDemand> {
    Ok(OnDemand {
        common_mode: parse_on_demand_mode("common_mode", &raw.common_mode)?,
        persona_mode: parse_on_demand_mode("persona_mode", &raw.persona_mode)?,
    })
}

fn parse_skills(raw: RawSkills) -> Result<Skills> {
    if raw.writes.is_empty() {
        return Err(invalid(
            "manifest skills.writes must list at least one directory",
        ));
    }
    for w in &raw.writes {
        path_template("skills.writes", w, true)?;
    }
    let reads = if raw.reads.is_empty() {
        raw.writes.clone()
    } else {
        for r in &raw.reads {
            path_template("skills.reads", r, true)?;
        }
        raw.reads
    };
    if !is_id(&raw.scope) {
        return Err(invalid("manifest skills.scope must be a format-1 ID"));
    }
    for pat in &raw.ignore {
        if pat.is_empty() || pat.contains('/') || pat.contains('\\') || pat == "." || pat == ".." {
            return Err(invalid(
                "manifest skills.ignore entries must be file or directory names",
            ));
        }
    }
    if let Some(bm) = &raw.bundled_manifest {
        relative("skills.bundled_manifest", bm)?;
    }
    let install_modes = if raw.install_modes.is_empty() {
        vec![SkillInstall::Symlink, SkillInstall::Copy]
    } else {
        let mut out = Vec::new();
        for m in &raw.install_modes {
            let mode = match m.as_str() {
                "symlink" => SkillInstall::Symlink,
                "copy" => SkillInstall::Copy,
                other => {
                    return Err(invalid(format!(
                        "manifest skills.install_modes: unknown mode `{other}`"
                    )))
                }
            };
            if !out.contains(&mode) {
                out.push(mode);
            }
        }
        out
    };
    Ok(Skills {
        writes: raw.writes,
        reads,
        scope: raw.scope,
        ignore: raw.ignore,
        bundled_manifest: raw.bundled_manifest,
        categories: raw.categories,
        install_modes,
    })
}

fn parse_mcp(raw: RawMcp) -> Result<Mcp> {
    path_template("mcp.file", &raw.file, true)?;
    if let Some(dr) = &raw.default_root_file {
        path_template("mcp.default_root_file", dr, true)?;
    }
    let format = match raw.transform.as_str() {
        "json_pointer_merge" => StructFormat::Json,
        "toml_table_merge" => StructFormat::Toml,
        "yaml_block_merge" => StructFormat::Yaml,
        other if DEFERRED_TRANSFORMS.contains(&other) => {
            return Err(Code::Blocked.err(format!(
                "transform `{other}` is not available in adapter API {API} yet"
            )))
        }
        other => return Err(invalid(format!("unknown MCP transform `{other}`"))),
    };
    if raw.table.is_empty() || raw.table.contains('/') {
        return Err(invalid(
            "manifest mcp.table must be a non-empty top-level key",
        ));
    }
    if !is_id(&raw.scope) {
        return Err(invalid("manifest mcp.scope must be a format-1 ID"));
    }
    let secret_style = match raw.secret_style.as_str() {
        "dollar_brace" | "env_ref" => SecretStyle::DollarBrace,
        "env_key" => SecretStyle::EnvKey,
        "handle" => SecretStyle::Handle,
        other => {
            return Err(invalid(format!(
                "manifest mcp.secret_style: unknown style `{other}`"
            )))
        }
    };
    if raw.stdio.command.is_empty() || raw.stdio.args.is_empty() || raw.http.url.is_empty() {
        return Err(invalid("manifest mcp field mappings must be non-empty"));
    }
    Ok(Mcp {
        file: raw.file,
        default_root_file: raw.default_root_file,
        scope: raw.scope,
        codec: McpCodec {
            format,
            table: raw.table,
            type_field: raw.type_field,
            default_enabled: raw.default_enabled,
            stdio: StdioFields {
                command: raw.stdio.command,
                args: raw.stdio.args,
                env: raw.stdio.env,
                env_vars: raw.stdio.env_vars,
                cwd: raw.stdio.cwd,
            },
            http: HttpFields {
                url: raw.http.url,
                headers: raw.http.headers,
                headers_env: raw.http.headers_env,
                bearer_env: raw.http.bearer_env,
            },
            secret_style,
        },
    })
}

fn parse_extension_schema(
    namespace: &str,
    raw: BTreeMap<String, RawExtensionField>,
) -> Result<ExtensionSchema> {
    let mut schema = ExtensionSchema::default();
    for (name, field) in raw {
        let kind = match field.kind.as_str() {
            "string" => ExtensionType::String,
            "integer" => ExtensionType::Integer,
            "boolean" => ExtensionType::Boolean,
            "string_array" => ExtensionType::StringArray,
            other => {
                return Err(invalid(format!(
                    "manifest x.{namespace}.{name}: unknown type `{other}`"
                )))
            }
        };
        let default = match field.default {
            Some(v) => Some(
                serde_json::to_value(v)
                    .map_err(|_| invalid("manifest extension default is not valid JSON"))?,
            ),
            None => None,
        };
        schema.insert_raw(
            namespace,
            name,
            ExtensionField {
                kind,
                default,
                allowed: field.allowed,
                min: field.min,
                max: field.max,
            },
        )?;
    }
    Ok(schema)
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
    let supported_versions = raw
        .supported_versions
        .as_deref()
        .map(VersionReq::parse)
        .transpose()?;
    let tried_version = match raw.tried_version.as_deref() {
        None => None,
        Some(tried) => {
            let supported = |v: &Version| {
                let req = supported_versions.as_ref();
                req.is_none_or(|req| req.matches(v.clone()))
            };
            let version = Version::parse(tried).filter(supported);
            Some(version.ok_or_else(|| {
                invalid("manifest tried_version must be one of supported_versions")
            })?)
        }
    };
    for ex in &raw.exclude {
        relative("exclude", ex)?;
    }
    let default_home = raw
        .detect
        .home
        .strip_prefix("~/")
        .ok_or_else(|| invalid("manifest detect.home must start with ~/"))?
        .to_string();
    relative("detect.home", &default_home)?;
    if let Some(pd) = &raw.detect.profiles_dir {
        relative("detect.profiles_dir", pd)?;
    }
    if let Some(suffix) = &raw.detect.profile_file_suffix {
        if suffix.is_empty() || suffix.contains('/') || suffix.contains('\\') {
            return Err(invalid(
                "manifest detect.profile_file_suffix must be a file suffix without path separators",
            ));
        }
    }
    if let Some(siblings) = &raw.detect.siblings {
        let Siblings {
            prefix,
            marks,
            used,
            others,
        } = siblings;
        relative("detect.siblings.prefix", prefix)?;
        for mark in marks.iter().chain(used) {
            relative("detect.siblings.marks", mark)?;
        }
        let word = |w: &String| {
            w.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        };
        if others.iter().any(|w| w.is_empty() || !word(w)) {
            return Err(invalid(
                "manifest detect.siblings.others must be single lowercase words",
            ));
        }
        if prefix.len() < 2
            || marks.is_empty()
            || [prefix]
                .into_iter()
                .chain(marks)
                .chain(used)
                .any(|n| n.contains('/'))
        {
            return Err(invalid(
                "manifest detect.siblings needs a name prefix and the names to look for",
            ));
        }
    }
    let profile_dir_template = match raw.profiles {
        Some(p) => {
            if !p.dir.contains("{native_profile}") {
                return Err(invalid(
                    "manifest profiles.dir must contain `{native_profile}`",
                ));
            }
            path_template("profiles.dir", &p.dir, false)?;
            Some(p.dir)
        }
        None => None,
    };

    let raw_ins = raw
        .instructions
        .ok_or_else(|| invalid("manifest declares no resource; [instructions] is required"))?;
    let instructions = parse_instructions(raw_ins)?;
    let persona = raw.persona.map(|p| parse_persona(&raw.id, p)).transpose()?;
    let on_demand = raw.on_demand.map(parse_on_demand).transpose()?;
    let skills = raw.skills.map(parse_skills).transpose()?;
    let mcp = raw.mcp.map(parse_mcp).transpose()?;

    let (target_x, mcp_x) = match raw.x {
        Some(ext) => (
            parse_extension_schema("target", ext.target)?,
            parse_extension_schema("mcp", ext.mcp)?,
        ),
        None => (ExtensionSchema::default(), ExtensionSchema::default()),
    };

    let mut variants = Vec::with_capacity(raw.variants.len());
    for v in raw.variants {
        let req = VersionReq::parse(&v.version)?;
        variants.push(Variant {
            version: req,
            read_only: v.read_only,
            instructions: v.instructions.map(parse_instructions).transpose()?,
            persona: v.persona.map(|p| parse_persona(&raw.id, p)).transpose()?,
            on_demand: v.on_demand.map(parse_on_demand).transpose()?,
            skills: v.skills.map(parse_skills).transpose()?,
            mcp: v.mcp.map(parse_mcp).transpose()?,
        });
    }

    Ok(Spec {
        info: AdapterInfo {
            id: raw.id,
            name: raw.name,
            api: raw.api,
        },
        supported_versions,
        tried_version,
        require_version: raw.require_version,
        exclude: raw.exclude,
        default_home,
        profiles_dir: raw.detect.profiles_dir,
        profile_file_suffix: raw.detect.profile_file_suffix,
        siblings: raw.detect.siblings,
        profile_dir_template,
        base: VariantBody {
            instructions,
            persona,
            on_demand,
            skills,
            mcp,
        },
        variants,
        target_x,
        mcp_x,
    })
}
