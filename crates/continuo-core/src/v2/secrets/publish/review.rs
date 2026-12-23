//! Compare against the last locally confirmed list, never against a candidate
//! supplied as its own baseline. A repository attribution is not a receipt.
use super::*;

pub(super) fn fingerprint(key: &str) -> String {
    grouped(&sha256_hex(key.as_bytes()))
}
pub(super) fn grouped(digest: &str) -> String {
    // 128 bits, shown in groups for side-by-side comparison.
    (0..8)
        .map(|i| digest[i * 4..i * 4 + 4].to_ascii_uppercase())
        .collect::<Vec<_>>()
        .join("-")
}

impl Vault<'_> {
    fn baseline(&self) -> Result<Option<List>> {
        let Some(old) = &self.state.approved else {
            return Ok(None);
        };
        // A pre-upgrade device may still have its exact approved list at HEAD.
        let head = self.head()?;
        let oid = self.state.reviewed_at.as_deref().unwrap_or(&head);
        if sha256_hex(&self.bytes(oid, LIST)?) != old.list {
            return Err(blocked());
        }
        self.list(oid)
    }

    pub(super) fn check_attribution(&self, list: &List) -> Result<()> {
        for d in &list.devices {
            if d.approved_by == self.repo.device
                && self.state.issued.get(&d.id) != Some(&digest_json(d)?)
            {
                return Err(Code::Blocked.err(format!(
                    "名单声称 {} 由本机批准，但本机没有对应的签发记录，已拒绝",
                    d.id
                )));
            }
        }
        Ok(())
    }

    /// What the new list changes: who is on it in the summary, every fingerprint to compare in
    /// the details.
    pub(super) fn describe_review(
        &self,
        new: &List,
        summary: &mut Vec<String>,
        details: &mut Vec<String>,
    ) -> Result<()> {
        self.check_attribution(new)?;
        let previous = self.baseline()?;
        if let Some(old) = &previous {
            details.push(format!(
                "名单从第 {} 代换成第 {} 代",
                old.generation, new.generation
            ));
            if old.recovery != new.recovery {
                summary.push("恢复口令换过了".into());
                details.push(format!(
                    "恢复公钥指纹 {} → {}",
                    fingerprint(&old.recovery),
                    fingerprint(&new.recovery)
                ));
            }
            for before in &old.devices {
                if !new.devices.iter().any(|d| d.id == before.id) {
                    summary.push(format!("移除设备「{}」", before.id));
                    details.push(format!(
                        "{} 原来的公钥指纹 {}",
                        before.id,
                        fingerprint(&before.public_key)
                    ));
                }
            }
        } else {
            summary
                .push("这台电脑还没有确认过名单，请和一台可信设备逐个核对详情里的公钥指纹".into());
        }
        for d in &new.devices {
            match previous
                .as_ref()
                .and_then(|l| l.devices.iter().find(|p| p.id == d.id))
            {
                None => {
                    summary.push(format!("新增设备「{}」", d.id));
                    details.push(format!(
                        "{} 的公钥指纹 {}",
                        d.id,
                        fingerprint(&d.public_key)
                    ));
                }
                Some(before) if before.public_key != d.public_key => {
                    summary.push(format!("设备「{}」换了钥匙", d.id));
                    details.push(format!(
                        "{} 的公钥指纹 {} → {}",
                        d.id,
                        fingerprint(&before.public_key),
                        fingerprint(&d.public_key)
                    ));
                }
                Some(before) if before != d => summary.push(format!(
                    "设备「{}」的批准信息变了：原来由 {} 批准，现在写着由 {} 批准",
                    d.id, before.approved_by, d.approved_by
                )),
                _ => {}
            }
        }
        Ok(())
    }

    /// Called only after local confirmation or proof of our exact published
    /// child. Never infer an issuance from the incoming list.
    pub(super) fn remember(
        &mut self,
        oid: &str,
        public: &str,
        approved_id: Option<&str>,
    ) -> Result<()> {
        let list = self.list(oid)?.ok_or_else(blocked)?;
        let trust = self.trust(oid, public)?;
        let mut issued = BTreeMap::new();
        for d in &list.devices {
            if d.approved_by == self.repo.device {
                let digest = digest_json(d)?;
                if Some(d.id.as_str()) != approved_id
                    && self.state.issued.get(&d.id) != Some(&digest)
                {
                    return Err(blocked());
                }
                issued.insert(d.id.clone(), digest);
            }
        }
        self.state.issued = issued;
        self.state.approved = Some(trust);
        self.state.request = None;
        self.state.reviewed_at = Some(oid.to_owned());
        Ok(())
    }
}
