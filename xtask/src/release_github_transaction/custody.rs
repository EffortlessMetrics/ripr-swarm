//! Closed byte custody for the selected GitHub transaction (ripr#1644).
//!
//! This is a byte check, not release authorization or a replacement for the
//! ship-input reader. The live facade must obtain the named bytes from that
//! reader's admitted retained inputs. No path, directory, glob or rebuild is
//! accepted here. Once captured, the writer borrows these same owned bytes.

use super::model::GitHubReleaseTransactionRequest;
use super::origin::CapturedRetained;
use crate::blind_journey::sha256_hex;
use crate::release_authority::publication_inputs::{
    CatalogChannel, RetainedRole, VerifiedShipInputs,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Transport resource bounds, not upload eligibility or package-size policy.
/// An admitted input exceeding one holds for a bounded implementation change.
const MAX_BODY_BYTES: usize = 1024 * 1024;
const MAX_SUBJECTS: usize = 256;
const MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;

pub(super) struct NamedBytes {
    pub(super) name: String,
    pub(super) bytes: Vec<u8>,
}

/// Not serializable or caller-constructible outside this owner. Holding this
/// value proves exact byte custody only; the live execution capability and
/// verified ship policy are independently required before a remote write.
pub(crate) struct CapturedGithubBytes {
    request_id: String,
    body: String,
    subjects: BTreeMap<String, Vec<u8>>,
}

impl CapturedGithubBytes {
    pub(super) fn capture(
        request: &GitHubReleaseTransactionRequest,
        body: Vec<u8>,
        subjects: Vec<NamedBytes>,
    ) -> Result<Self, String> {
        let violations = request.violations();
        if !violations.is_empty() {
            return Err(format!("byte custody: request rejected: {violations:?}"));
        }
        if body.len() > MAX_BODY_BYTES || sha256_hex(&body) != request.body_sha256 {
            return Err("byte custody: release body size or digest differs".to_string());
        }
        let body = String::from_utf8(body)
            .map_err(|_error| "byte custody: release body is not UTF-8".to_string())?;
        if subjects.len() != request.subjects.len() || subjects.len() > MAX_SUBJECTS {
            return Err("byte custody: subject count differs or exceeds the bound".to_string());
        }
        let mut captured = BTreeMap::new();
        let mut total = body.len() as u64;
        for supplied in subjects {
            let expected = request
                .subjects
                .iter()
                .find(|subject| subject.name == supplied.name)
                .ok_or_else(|| {
                    "byte custody: an unexpected or case-aliased subject was supplied".to_string()
                })?;
            if supplied.bytes.len() as u64 != expected.size
                || sha256_hex(&supplied.bytes) != expected.sha256
            {
                return Err(format!(
                    "byte custody: `{}` size or digest differs",
                    expected.name
                ));
            }
            total = total
                .checked_add(expected.size)
                .filter(|total| *total <= MAX_TOTAL_BYTES)
                .ok_or_else(|| "byte custody: total bytes exceed the bound".to_string())?;
            if captured.insert(supplied.name, supplied.bytes).is_some() {
                return Err("byte custody: a subject was supplied more than once".to_string());
            }
        }
        if captured.len() != request.subjects.len() {
            return Err("byte custody: the complete subject set is required".to_string());
        }
        Ok(Self {
            request_id: request.request_id()?,
            body,
            subjects: captured,
        })
    }

    pub(super) fn require_request(
        &self,
        request: &GitHubReleaseTransactionRequest,
    ) -> Result<(), String> {
        if self.request_id != request.request_id()? {
            return Err("byte custody belongs to another transaction request".to_string());
        }
        Ok(())
    }

    pub(super) fn body(&self) -> &str {
        &self.body
    }

    pub(super) fn subject(&self, name: &str) -> Result<&[u8], String> {
        self.subjects
            .get(name)
            .map(Vec::as_slice)
            .ok_or_else(|| "byte custody has no such exact subject".to_string())
    }
}

/// Select only the exact channel roles from already captured owned bytes.
/// Retained controls and packages for another channel can never become an
/// upload by being placed beside a public subject or given a convenient path.
pub(super) fn from_retained(
    request: &GitHubReleaseTransactionRequest,
    retained: &CapturedRetained<'_>,
) -> Result<CapturedGithubBytes, String> {
    retained.require_request(&request.request_id()?)?;
    let mut body = None;
    let mut subjects = Vec::new();
    for (member, bytes) in retained.members() {
        if member.channel() != CatalogChannel::Github {
            continue;
        }
        match member.role() {
            RetainedRole::ReleaseBody => {
                if body.replace(bytes.to_vec()).is_some() {
                    return Err("the retained GitHub release body is ambiguous".into());
                }
            }
            RetainedRole::PublicSubject => subjects.push(NamedBytes {
                name: member.name().to_string(),
                bytes: bytes.to_vec(),
            }),
            RetainedRole::RetainedControl => {}
            RetainedRole::PackageArchive => {
                return Err("a package archive cannot be a GitHub publication input".into());
            }
        }
    }
    CapturedGithubBytes::capture(
        request,
        body.ok_or("the retained GitHub release body is absent")?,
        subjects,
    )
}

/// Inspect the exact request and already captured bytes for the read-only
/// route. Serialized output cannot construct this closed value or a live lease.
pub(crate) fn inspect_retained_github_payload(
    ship: &VerifiedShipInputs,
    retained: &CapturedRetained<'_>,
    request_bytes: &[u8],
) -> Result<Value, String> {
    let request: GitHubReleaseTransactionRequest = serde_json::from_slice(request_bytes)
        .map_err(|_error| "the authenticated GitHub request cannot be decoded")?;
    let request_id = request.request_id()?;
    ship.check_request_id(&request_id)?;
    retained.receipt_evidence(ship, &request_id)?;
    let captured = from_retained(&request, retained)?;
    captured.require_request(&request)?;
    let subjects = captured
        .subjects
        .keys()
        .map(|name| {
            let bytes = captured.subject(name)?;
            Ok(json!({"name": name, "size": bytes.len(), "sha256": sha256_hex(bytes)}))
        })
        .collect::<Result<Vec<Value>, String>>()?;
    Ok(json!({
        "schema": "ripr.release.github_payload_custody.v1",
        "transaction_request_id": request_id,
        "body": {"size": captured.body().len(), "sha256": sha256_hex(captured.body().as_bytes())},
        "subjects": subjects,
        "live_write_authority": false,
        "qualification": "not_evaluated",
    }))
}

#[cfg(test)]
pub(super) mod tests;
