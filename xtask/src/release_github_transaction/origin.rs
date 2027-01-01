//! Capture actual retained origins named by the single verified ship catalog.
//!
//! No local fallback, artifact-name search, attempt inference or qualification
//! claim is made here. Every artifact is downloaded once and its complete ZIP
//! inventory, including retained controls, must equal the authenticated catalog.

use super::model::is_hex;
use super::observe::GitHubRead;
use crate::blind_journey::sha256_hex;
use crate::release_authority::publication_inputs::{
    RetainedMember, RetainedSource, VerifiedShipInputs,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const JSON: &str = "application/vnd.github+json";
const RAW: &str = "application/vnd.github.raw+json";
const BYTES: &str = "application/octet-stream";
const MAX_BYTES: u64 = 512 * 1024 * 1024;
const MAX_MEMBERS: usize = 256;

#[cfg(test)]
#[path = "origin_tests.rs"]
mod tests;

/// Owned bytes remain paired with the actual verified metadata and request
/// binding. Retained controls stay visible and cannot become upload subjects.
pub(crate) struct CapturedRetained<'a> {
    ship: &'a VerifiedShipInputs,
    members: Vec<(&'a RetainedMember, Vec<u8>)>,
}

impl<'a> CapturedRetained<'a> {
    pub(super) fn capture(
        api: &mut dyn GitHubRead,
        ship: &'a VerifiedShipInputs,
    ) -> Result<Self, String> {
        let members = capture_members(api, ship.retained_members())?;
        Ok(Self { ship, members })
    }

    pub(crate) fn require_request(&self, request_id: &str) -> Result<(), String> {
        self.ship.check_request_id(request_id)
    }

    pub(crate) fn members(&self) -> impl Iterator<Item = (&RetainedMember, &[u8])> {
        self.members
            .iter()
            .map(|(member, bytes)| (*member, bytes.as_slice()))
    }

    pub(crate) fn receipt_evidence(
        &self,
        ship: &VerifiedShipInputs,
        request_id: &str,
    ) -> Result<Value, String> {
        self.require_request(request_id)?;
        ship.check_request_id(request_id)?;
        if self.ship.ship_packet_sha256() != ship.ship_packet_sha256()
            || self.ship.retained_catalog_sha256() != ship.retained_catalog_sha256()
        {
            return Err("captured inputs belong to another authenticated ship catalog".into());
        }
        let captured = self
            .members()
            .map(|(member, bytes)| {
                serde_json::json!({
                    "name": member.name(),
                    "size": bytes.len(),
                    "sha256": sha256_hex(bytes),
                })
            })
            .collect::<Vec<_>>();
        Ok(serde_json::json!({
            "ship_packet_sha256": ship.ship_packet_sha256(),
            "retained_catalog_sha256": ship.retained_catalog_sha256(),
            "captured_members": captured,
            "artifact_creation_attempt_origin": "not_established",
        }))
    }
}

fn capture_members<'a>(
    api: &mut dyn GitHubRead,
    members: &'a [RetainedMember],
) -> Result<Vec<(&'a RetainedMember, Vec<u8>)>, String> {
    if members.is_empty() || members.len() > MAX_MEMBERS {
        return Err("retained catalog exceeds the complete member bound".into());
    }
    let mut total = 0_u64;
    let mut names = BTreeSet::new();
    let mut physical = BTreeSet::new();
    for member in members {
        total = total
            .checked_add(member.size())
            .filter(|total| *total <= MAX_BYTES)
            .ok_or("retained catalog exceeds the complete captured byte bound")?;
        if !names.insert(member.name().to_ascii_lowercase()) || !is_hex(member.sha256(), 64) {
            return Err("retained catalog has an aliased name or invalid byte digest".into());
        }
        let key = match member.source() {
            RetainedSource::GitBlob {
                repository,
                commit,
                path,
                ..
            } => {
                format!("git:{repository}:{commit}:{path}")
            }
            RetainedSource::GithubActionsArtifact {
                repository,
                artifact_id,
                member,
                ..
            } => {
                format!("artifact:{repository}:{artifact_id}:{member}")
            }
        };
        if !physical.insert(key) {
            return Err(
                "one retained origin member cannot be aliased to another role or name".into(),
            );
        }
    }
    let mut artifacts = BTreeSet::new();
    let mut captured = BTreeMap::new();
    let mut compressed_total = 0_u64;
    for member in members {
        match member.source() {
            RetainedSource::GitBlob {
                repository,
                repository_id,
                commit,
                path,
                blob,
            } => {
                let bytes = git_blob(api, repository, *repository_id, commit, path, blob)?;
                exact_member(member, &bytes)?;
                captured.insert(member.name(), bytes);
            }
            RetainedSource::GithubActionsArtifact {
                repository,
                artifact_id,
                ..
            } => {
                if !artifacts.insert((repository.as_str(), *artifact_id)) {
                    continue;
                }
                let group = artifact_group(members, repository, *artifact_id)?;
                let bytes = artifact(api, member.source())?;
                compressed_total = compressed_total
                    .checked_add(bytes.len() as u64)
                    .filter(|total| *total <= MAX_BYTES)
                    .ok_or("retained artifacts exceed the complete compressed byte bound")?;
                let mut archive = super::origin_archive::read(&bytes)?;
                if archive.len() != group.len() {
                    return Err(
                        "retained artifact member set differs from the complete catalog".into(),
                    );
                }
                for (path, expected) in group {
                    let bytes = archive
                        .remove(path)
                        .ok_or("retained artifact is missing an exact catalog member")?;
                    exact_member(expected, &bytes)?;
                    captured.insert(expected.name(), bytes);
                }
                if !archive.is_empty() {
                    return Err("retained artifact contains unaccounted members".into());
                }
            }
        }
    }
    members
        .iter()
        .map(|member| {
            captured
                .remove(member.name())
                .map(|bytes| (member, bytes))
                .ok_or_else(|| "retained capture did not account for every catalog member".into())
        })
        .collect()
}

fn artifact_group<'a>(
    members: &'a [RetainedMember],
    repository: &str,
    artifact_id: u64,
) -> Result<BTreeMap<&'a str, &'a RetainedMember>, String> {
    let mut group = BTreeMap::new();
    let mut identity = None;
    for member in members {
        if let RetainedSource::GithubActionsArtifact {
            repository: repo,
            repository_id,
            run_id,
            artifact_id: id,
            head_sha,
            artifact_sha256,
            member: path,
        } = member.source()
            && repo == repository
            && *id == artifact_id
        {
            let current = (*repository_id, *run_id, head_sha, artifact_sha256);
            if identity
                .replace(current)
                .is_some_and(|prior| prior != current)
                || group.insert(path.as_str(), member).is_some()
            {
                return Err("one retained artifact has contradictory origin identities".into());
            }
        }
    }
    Ok(group)
}

fn exact_member(member: &RetainedMember, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() as u64 != member.size() || sha256_hex(bytes) != member.sha256() {
        return Err(format!(
            "retained member `{}` has other size or bytes",
            member.name()
        ));
    }
    Ok(())
}

fn repository(api: &mut dyn GitHubRead, name: &str, id: u64) -> Result<(), String> {
    let parts: Vec<_> = name.split('/').collect();
    if id == 0
        || parts.len() != 2
        || parts.iter().any(|part| {
            part.is_empty()
                || matches!(*part, "." | "..")
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        })
    {
        return Err("retained source has an invalid repository identity".into());
    }
    let value = json(api, &format!("repos/{name}"))?;
    if value["id"].as_u64() != Some(id) || value["full_name"].as_str() != Some(name) {
        return Err("retained source repository id or name changed".into());
    }
    Ok(())
}

pub(super) fn artifact(
    api: &mut dyn GitHubRead,
    source: &RetainedSource,
) -> Result<Vec<u8>, String> {
    let RetainedSource::GithubActionsArtifact {
        repository: repo,
        repository_id,
        run_id,
        artifact_id,
        head_sha,
        artifact_sha256,
        ..
    } = source
    else {
        return Err("retained source is not an Actions artifact".into());
    };
    repository(api, repo, *repository_id)?;
    if *run_id == 0 || *artifact_id == 0 || !is_hex(head_sha, 40) || !is_hex(artifact_sha256, 64) {
        return Err("retained artifact locator is malformed".into());
    }
    let run = json(api, &format!("repos/{repo}/actions/runs/{run_id}"))?;
    if run["id"].as_u64() != Some(*run_id)
        || run["repository"]["id"].as_u64() != Some(*repository_id)
        || run["repository"]["full_name"].as_str() != Some(repo.as_str())
        || run["head_sha"].as_str() != Some(head_sha.as_str())
    {
        return Err("retained artifact run repository or head differs".into());
    }
    // No run_attempt/status/conclusion is borrowed as proof of artifact origin
    // or qualification. Only the exact immutable run/head locator is consumed.
    let path = format!("repos/{repo}/actions/artifacts/{artifact_id}");
    let value = json(api, &path)?;
    if value["id"].as_u64() != Some(*artifact_id)
        || value["expired"].as_bool() != Some(false)
        || value["workflow_run"]["id"].as_u64() != Some(*run_id)
        || value["workflow_run"]["repository_id"].as_u64() != Some(*repository_id)
        || value["workflow_run"]["head_sha"].as_str() != Some(head_sha.as_str())
        || value["digest"].as_str() != Some(format!("sha256:{artifact_sha256}").as_str())
    {
        return Err("retained artifact identity, origin, availability or digest differs".into());
    }
    let bytes = get(api, &format!("{path}/zip"), BYTES)?;
    if sha256_hex(&bytes) != *artifact_sha256 {
        return Err("downloaded retained artifact archive digest differs".into());
    }
    Ok(bytes)
}

fn git_blob(
    api: &mut dyn GitHubRead,
    repo: &str,
    id: u64,
    commit: &str,
    path: &str,
    blob: &str,
) -> Result<Vec<u8>, String> {
    repository(api, repo, id)?;
    let parts: Vec<_> = path.split('/').collect();
    if !is_hex(commit, 40)
        || !is_hex(blob, 40)
        || parts.len() > 32
        || parts
            .iter()
            .any(|part| matches!(*part, "" | "." | "..") || part.contains(['\\', '\r', '\n', '\0']))
    {
        return Err("retained Git source has an invalid exact locator".into());
    }
    let object = json(api, &format!("repos/{repo}/git/commits/{commit}"))?;
    if object["sha"].as_str() != Some(commit) {
        return Err("retained Git commit differs".into());
    }
    let mut tree = object["tree"]["sha"]
        .as_str()
        .ok_or("commit has no tree")?
        .to_string();
    for (index, part) in parts.iter().enumerate() {
        if !is_hex(&tree, 40) {
            return Err("retained Git tree identity is malformed".into());
        }
        let value = json(api, &format!("repos/{repo}/git/trees/{tree}"))?;
        if value["sha"].as_str() != Some(tree.as_str())
            || value["truncated"].as_bool() != Some(false)
        {
            return Err("retained Git tree identity or completeness differs".into());
        }
        let entries = value["tree"].as_array().ok_or("Git tree has no entries")?;
        let mut matches = entries
            .iter()
            .filter(|entry| entry["path"].as_str() == Some(*part));
        let entry = matches.next().ok_or("retained Git path is absent")?;
        if matches.next().is_some() {
            return Err("retained Git path is ambiguous".into());
        }
        let last = index + 1 == parts.len();
        if last {
            if entry["type"].as_str() != Some("blob")
                || !matches!(entry["mode"].as_str(), Some("100644" | "100755"))
                || entry["sha"].as_str() != Some(blob)
            {
                return Err("retained Git path is not the exact regular blob".into());
            }
        } else if entry["type"].as_str() != Some("tree") || entry["mode"].as_str() != Some("040000")
        {
            return Err("retained Git path traverses a non-directory object".into());
        }
        tree = entry["sha"]
            .as_str()
            .ok_or("Git entry has no identity")?
            .to_string();
    }
    get(api, &format!("repos/{repo}/git/blobs/{blob}"), RAW)
}

fn get(api: &mut dyn GitHubRead, path: &str, accept: &str) -> Result<Vec<u8>, String> {
    let response = api.get(path, accept)?;
    if response.status != 200 || response.body.len() as u64 > MAX_BYTES {
        return Err(format!(
            "retained source GET {path} did not yield complete bounded bytes"
        ));
    }
    Ok(response.body)
}

fn json(api: &mut dyn GitHubRead, path: &str) -> Result<Value, String> {
    let bytes = get(api, path, JSON)?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err("retained source JSON exceeds its byte bound".into());
    }
    let text = std::str::from_utf8(&bytes).map_err(|_error| "retained source JSON is not UTF-8")?;
    crate::python_judged_panel::parse_json_without_duplicate_keys(text)
        .map_err(|_error| "retained source metadata is not one unambiguous JSON document".into())
}
