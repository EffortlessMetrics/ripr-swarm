//! Transient match-arm owner admission from the actual producer index.
//! No index clone, filesystem discovery, or serialized authority.
use super::consumed_source::{ConsumedRustSources, ContextCommitment};
use super::facts::{FunctionImplContext, RustIndex, source_digest};
use crate::domain::{Finding, ProbeFamily};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RustMatchArmScope {
    epoch: ContextCommitment,
    input_identity: Option<String>,
    receipts: BTreeMap<String, MatchArmOwnerReceipt>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MatchArmOwnerReceipt {
    finding_digest: String,
    callers: Vec<(PathBuf, usize, String)>,
    owner: String,
    sources: BTreeMap<PathBuf, String>,
    admitted: bool,
}

impl RustMatchArmScope {
    pub(crate) fn from_index(
        root: &Path,
        index: &RustIndex,
        complete: bool,
        findings: &[Finding],
        consumed: &ConsumedRustSources,
    ) -> Option<Self> {
        if !complete {
            return None;
        }
        let epoch = ConsumedRustSources::establish_agreement(consumed, consumed).ok()?;
        let syntax = super::classify::OwnerPinSyntax::default();
        let mut receipts = BTreeMap::new();
        for finding in findings
            .iter()
            .filter(|f| f.probe.family == ProbeFamily::MatchArm)
        {
            let Some(id) = finding.probe.owner.as_ref() else {
                continue;
            };
            let functions = index.functions();
            let Some(owner) = functions.iter().find(|f| f.id == *id) else {
                continue;
            };
            let mut sources = BTreeMap::new();
            let mut callers = Vec::new();
            let owner_facts = index.files().get(&owner.file)?;
            sources.insert(
                owner.file.clone(),
                source_digest(owner_facts.source.as_bytes()),
            );
            let mut admitted =
                super::test_grip_evidence::match_arm_owner_identity_is_admitted(owner, index)
                    && !finding.related_tests.is_empty();
            for related in &finding.related_tests {
                let path = if related.file.is_absolute() {
                    related.file.strip_prefix(root).ok()?.to_path_buf()
                } else {
                    related.file.clone()
                };
                let tests = index.tests();
                let mut matching = tests
                    .iter()
                    .filter(|t| t.file == path && t.start_line == related.line);
                let (Some(test), None) = (matching.next(), matching.next()) else {
                    admitted = false;
                    continue;
                };
                callers.push((
                    test.file.clone(),
                    test.start_line,
                    source_digest(test.body.as_bytes()),
                ));
                let facts = index.files().get(&test.file)?;
                sources.insert(test.file.clone(), source_digest(facts.source.as_bytes()));
                admitted &= super::test_grip_evidence::match_arm_owner_call_is_admitted(
                    test, owner, index, &syntax,
                );
            }
            // Unknown owner placement cannot borrow an inherent/free admission.
            admitted &= !matches!(owner.impl_context, FunctionImplContext::Unknown);
            receipts.insert(
                finding.id.clone(),
                MatchArmOwnerReceipt {
                    finding_digest: finding_digest(finding)?,
                    callers,
                    owner: owner.id.0.clone(),
                    sources,
                    admitted,
                },
            );
        }
        Some(Self {
            epoch,
            input_identity: None,
            receipts,
        })
    }

    /// Seal only the bytes this producer actually consumed; another producer's
    /// carrier or a conflicting/unavailable observation never supplies authority.
    pub(crate) fn bind_input(
        mut self,
        input: Option<&str>,
        consumed: &ConsumedRustSources,
    ) -> Option<Self> {
        if input.is_none()
            || ConsumedRustSources::establish_agreement(consumed, consumed)
                .ok()?
                .ne(&self.epoch)
        {
            return None;
        }
        self.input_identity = input.map(str::to_owned);
        Some(self)
    }

    pub(crate) fn receipt(
        &self,
        finding: &Finding,
        input: Option<&str>,
    ) -> Option<&MatchArmOwnerReceipt> {
        if input.is_none() || self.input_identity.as_deref() != input {
            return None;
        }
        let receipt = self.receipts.get(&finding.id)?;
        (receipt.admitted && finding_digest(finding).as_ref() == Some(&receipt.finding_digest))
            .then_some(receipt)
    }
}

impl MatchArmOwnerReceipt {
    /// Compare only already-loaded bounded facts, without rereading sources or
    /// treating those facts as a certificate of workspace-wide uniqueness.
    pub(crate) fn matches_index(&self, index: &RustIndex) -> bool {
        self.admitted
            && index
                .functions()
                .iter()
                .any(|owner| owner.id.0 == self.owner)
            && self.callers.iter().all(|(file, line, digest)| {
                index.tests().iter().any(|test| {
                    test.file == *file
                        && test.start_line == *line
                        && source_digest(test.body.as_bytes()) == *digest
                })
            })
            && self.sources.iter().all(|(path, expected)| {
                index
                    .files()
                    .get(path)
                    .is_some_and(|facts| source_digest(facts.source.as_bytes()) == *expected)
            })
    }
}

fn finding_digest(finding: &Finding) -> Option<String> {
    serde_json::to_vec(&(&finding.probe, &finding.related_tests))
        .ok()
        .map(|bytes| source_digest(&bytes))
}

#[cfg(test)]
mod tests;
