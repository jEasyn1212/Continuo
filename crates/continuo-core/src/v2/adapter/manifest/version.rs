//! B3 · zero-dependency semantic version and range comparator for manifest `supported_versions`
//! and `[[variants]]`.
use crate::{v2::contract::error::Code, Result};

// Declaration order implements SemVer precedence. Numeric identifiers sort by digit
// count and then lexically, without constraining prerelease numbers to u64.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Identifier {
    Numeric(usize, String),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Release {
    Pre(Vec<Identifier>),
    Stable,
}

fn valid_identifier(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

/// Parsed numeric version `major.minor.patch` (missing minor/patch default to 0).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    release: Release,
}

impl Version {
    /// Parse a version string such as `0.177.4`, `v0.22.5`, `2.1.341`, or `0.150`.
    /// Build metadata is validated but does not participate in comparison.
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        let s = s
            .strip_prefix('v')
            .or_else(|| s.strip_prefix('V'))
            .unwrap_or(s);
        let version = match s.split_once('+') {
            Some((version, build)) if build.split('.').all(valid_identifier) => version,
            Some(_) => return None,
            None => s,
        };
        let (core, release) = match version.split_once('-') {
            None => (version, Release::Stable),
            Some((core, suffix)) => {
                let mut identifiers = Vec::new();
                for id in suffix.split('.') {
                    if !valid_identifier(id) {
                        return None;
                    }
                    identifiers.push(if id.bytes().all(|b| b.is_ascii_digit()) {
                        if id.len() > 1 && id.starts_with('0') {
                            return None;
                        }
                        Identifier::Numeric(id.len(), id.into())
                    } else {
                        Identifier::Text(id.into())
                    });
                }
                (core, Release::Pre(identifiers))
            }
        };
        let parts: Vec<&str> = core.split('.').collect();
        if parts.is_empty() || parts.len() > 3 {
            return None;
        }
        let major = parts[0].parse::<u64>().ok()?;
        let minor = if parts.len() >= 2 {
            parts[1].parse::<u64>().ok()?
        } else {
            0
        };
        let patch = if parts.len() == 3 {
            parts[2].parse::<u64>().ok()?
        } else {
            0
        };
        Some(Self {
            major,
            minor,
            patch,
            release,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Clause {
    op: Op,
    version: Version,
}

impl Clause {
    fn matches(&self, v: &Version) -> bool {
        match self.op {
            Op::Eq => v == &self.version,
            Op::Ne => v != &self.version,
            Op::Lt => v < &self.version,
            Op::Le => v <= &self.version,
            Op::Gt => v > &self.version,
            Op::Ge => v >= &self.version,
        }
    }
}

/// A conjunction of version comparison clauses (comma-separated), e.g. `">=0.150, <0.200"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionReq {
    raw: String,
    clauses: Vec<Clause>,
}

impl VersionReq {
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(Code::InvalidParams.err("version constraint must not be empty"));
        }
        let mut clauses = Vec::new();
        for part in trimmed.split(',') {
            let item = part.trim();
            if item.is_empty() {
                return Err(Code::InvalidParams.err("version constraint has an empty clause"));
            }
            let (op, rest) = if let Some(r) = item.strip_prefix(">=") {
                (Op::Ge, r)
            } else if let Some(r) = item.strip_prefix("<=") {
                (Op::Le, r)
            } else if let Some(r) = item.strip_prefix("!=") {
                (Op::Ne, r)
            } else if let Some(r) = item.strip_prefix("==") {
                (Op::Eq, r)
            } else if let Some(r) = item.strip_prefix('>') {
                (Op::Gt, r)
            } else if let Some(r) = item.strip_prefix('<') {
                (Op::Lt, r)
            } else if let Some(r) = item.strip_prefix('=') {
                (Op::Eq, r)
            } else {
                (Op::Eq, item)
            };
            let version = Version::parse(rest).ok_or_else(|| {
                Code::InvalidParams.err("version constraint contains an invalid version number")
            })?;
            clauses.push(Clause { op, version });
        }
        Ok(Self {
            raw: trimmed.to_string(),
            clauses,
        })
    }

    pub fn as_str(&self) -> &str {
        &self.raw
    }

    pub fn matches(&self, version: Version) -> bool {
        // A broad range of verified stable releases must not authorize a preview.
        // Require the manifest to name the specific prerelease before testing bounds.
        (version.release == Release::Stable || self.clauses.iter().any(|c| c.version == version))
            && self.clauses.iter().all(|c| c.matches(&version))
    }

    /// Parse `version_str` and evaluate the requirement; unparseable versions never match.
    pub fn matches_str(&self, version_str: &str) -> bool {
        Version::parse(version_str).is_some_and(|v| self.matches(v))
    }
}
