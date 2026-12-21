//! B3 · zero-dependency semantic version and range comparator for manifest `supported_versions`
//! and `[[variants]]`.
use crate::{v2::contract::error::Code, Result};
use std::cmp::Ordering;

/// Parsed numeric version `major.minor.patch` (missing minor/patch default to 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    /// Parse a version string such as `0.177.4`, `v0.22.5`, `2.1.341`, or `0.150`.
    /// Optional `-prerelease` or `+build` suffixes are stripped after numeric components.
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        let s = s
            .strip_prefix('v')
            .or_else(|| s.strip_prefix('V'))
            .unwrap_or(s);
        let core = s.split(['-', '+']).next()?;
        if core.is_empty() {
            return None;
        }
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
    fn matches(&self, v: Version) -> bool {
        match self.op {
            Op::Eq => v == self.version,
            Op::Ne => v != self.version,
            Op::Lt => v.cmp(&self.version) == Ordering::Less,
            Op::Le => v.cmp(&self.version) != Ordering::Greater,
            Op::Gt => v.cmp(&self.version) == Ordering::Greater,
            Op::Ge => v.cmp(&self.version) != Ordering::Less,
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
        self.clauses.iter().all(|c| c.matches(version))
    }

    /// Parse `version_str` and evaluate the requirement; unparseable versions never match.
    pub fn matches_str(&self, version_str: &str) -> bool {
        Version::parse(version_str).is_some_and(|v| self.matches(v))
    }
}
