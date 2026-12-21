//! Conversion of selected legacy skills.external.json records. Only the
//! host can supply the selected local checkout, approved variants and full
//! commit. A branch in the old list can never authorize a fetch or pin HEAD.
use super::*;

#[derive(Deserialize)]
struct External {
    repo: String,
    branch: String,
    path: BTreeMap<String, String>,
    license: Option<String>,
}

/// The service reads the selected manifest through a scoped view and invokes
/// this again at commit. B9 verifies origin, HEAD and the complete file tree.
/// No binary approvals are inherited from a legacy manifest.
pub fn external_sources(
    bytes: &[u8],
    id: &str,
    checkout: &Path,
    commit: &str,
    variants: &[&str],
) -> Result<Vec<Checkout>> {
    if !is_id(id)
        || !checkout.is_absolute()
        || variants.is_empty()
        || !matches!(commit.len(), 40 | 64)
        || !commit
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        return Err(invalid());
    }
    let mut data: Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    let entries = if data.get("skills").is_some() {
        &mut data["skills"]
    } else {
        &mut data
    };
    let src: External = serde_json::from_value(entries.get_mut(id).ok_or_else(invalid)?.take())
        .map_err(|_| invalid())?;
    if !crate::format_v1::git_remote(&src.repo) || src.branch.trim().is_empty() {
        return Err(invalid());
    }
    let mut result = vec![];
    let mut seen = BTreeSet::new();
    for &variant in variants {
        if !is_id(variant) || !seen.insert(variant) {
            return Err(invalid());
        }
        let path = src.path.get(variant).ok_or_else(invalid)?;
        if path != "." {
            PathScope::new(checkout).file(path).validate()?;
        }
        result.push(Checkout {
            checkout: checkout.into(),
            variant: variant.into(),
            repo: src.repo.clone(),
            commit: commit.into(),
            subdir: path.clone(),
            license: src.license.clone().unwrap_or_else(|| "UNKNOWN".into()),
            binary_sha256: BTreeMap::new(),
        });
    }
    Ok(result)
}
