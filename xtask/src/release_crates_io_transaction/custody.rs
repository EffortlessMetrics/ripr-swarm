//! Capture once; the captured archive drives identity, metadata and upload.

use super::{CratesIoTransactionRequest, PackageNode, metadata};
use crate::blind_journey::sha256_hex;
use crate::publish_rehearsal::roster::read_bounded;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const ARCHIVE_LIMIT: usize = 16 * 1024 * 1024;
const SET_LIMIT: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PackageCustody {
    pub(super) name: String,
    pub(super) version: String,
    pub(super) crate_sha256: String,
    pub(super) crate_bytes: u64,
    pub(super) cargo_vcs_dirty: bool,
    pub(super) inventory_sha256: String,
    pub(super) metadata_sha256: String,
    pub(super) payload_sha256: String,
    pub(super) payload_bytes: u64,
}

pub(super) struct CapturedPackage {
    pub(super) custody: PackageCustody,
    payload: Vec<u8>,
    original_manifest: Vec<u8>,
    path_in_vcs: String,
}

impl CapturedPackage {
    pub(super) fn payload(&self) -> &[u8] {
        &self.payload
    }

    pub(super) fn original_manifest(&self) -> &[u8] {
        &self.original_manifest
    }

    pub(super) fn path_in_vcs(&self) -> &str {
        &self.path_in_vcs
    }
}

pub(super) struct CapturedPackages {
    packages: BTreeMap<String, CapturedPackage>,
}

impl CapturedPackages {
    pub(super) fn from_bytes(
        request: &CratesIoTransactionRequest,
        archives: &BTreeMap<String, Vec<u8>>,
    ) -> Result<Self, String> {
        let violations = request.violations();
        if !violations.is_empty() {
            return Err(format!(
                "package request rejected: {}",
                violations.join("; ")
            ));
        }
        if request.packages.len() > 16 || archives.len() != request.packages.len() {
            return Err("captured archive set differs from the complete request".into());
        }
        let mut total = 0_usize;
        let mut packages = BTreeMap::new();
        for node in &request.packages {
            let bytes = archives
                .get(&node.name)
                .ok_or("captured package is missing")?;
            total = total
                .checked_add(bytes.len())
                .ok_or("captured set length overflows")?;
            if bytes.len() > ARCHIVE_LIMIT || total > SET_LIMIT {
                return Err("retained package set exceeds its selected resource bounds".into());
            }
            packages.insert(node.name.clone(), capture(request, node, bytes)?);
        }
        Ok(Self { packages })
    }

    pub(super) fn get(&self, name: &str) -> Result<&CapturedPackage, String> {
        self.packages
            .get(name)
            .ok_or_else(|| "package is outside the captured set".into())
    }

    pub(super) fn receipts(
        &self,
        request: &CratesIoTransactionRequest,
    ) -> Result<Vec<PackageCustody>, String> {
        request
            .packages
            .iter()
            .map(|node| {
                let package = self.get(&node.name)?;
                let mut custody = package.custody.clone();
                custody.payload_bytes = package.payload().len() as u64;
                Ok(custody)
            })
            .collect()
    }
}

/// The input directory is a closed set, not a search path with fallback.
/// Capture these bytes once; later parsing and framing never reopen a path.
pub(super) fn read_archive_set(
    root: &Path,
    expected: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    if expected.is_empty() || expected.len() > 16 {
        return Err("retained package roster is empty or exceeds its selected bound".into());
    }
    let root_type = std::fs::symlink_metadata(root)
        .map_err(|error| format!("retained package root: {error}"))?;
    if !root_type.file_type().is_dir() {
        return Err("retained package root must be a directory, not a symlink".into());
    }
    let names: BTreeSet<_> = expected.values().cloned().collect();
    if names.len() != expected.len() {
        return Err("retained package roster repeats an archive filename".into());
    }
    let mut actual = BTreeSet::new();
    for entry in
        std::fs::read_dir(root).map_err(|error| format!("retained package inventory: {error}"))?
    {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_name| "retained package filename is not UTF-8")?;
        if !entry
            .file_type()
            .map_err(|error| error.to_string())?
            .is_file()
            || !names.contains(&name)
            || !actual.insert(name)
        {
            return Err(
                "retained package directory has an extra, non-regular or duplicated member".into(),
            );
        }
    }
    if actual != names {
        return Err("retained package directory is missing a manifest-derived archive".into());
    }
    let mut archives = BTreeMap::new();
    let mut total = 0_usize;
    for (name, filename) in expected {
        let bytes = read_bounded(&root.join(filename), ARCHIVE_LIMIT)?;
        total = total
            .checked_add(bytes.len())
            .ok_or("retained set length overflows")?;
        if total > SET_LIMIT {
            return Err("retained package set exceeds its resource bound".into());
        }
        archives.insert(name.clone(), bytes);
    }
    Ok(archives)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CargoVcs {
    git: CargoGit,
    path_in_vcs: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CargoGit {
    sha1: String,
    #[serde(default)]
    dirty: bool,
}

pub(super) fn capture(
    request: &CratesIoTransactionRequest,
    node: &PackageNode,
    bytes: &[u8],
) -> Result<CapturedPackage, String> {
    if bytes.len() as u64 != node.size || sha256_hex(bytes) != node.crate_sha256 {
        return Err("retained archive bytes differ from the requested package identity".into());
    }
    let closed = crate::source_package_contents::read_closed_crate(
        bytes,
        &format!("{}-{}", node.name, node.version),
    )?;
    let vcs: CargoVcs = serde_json::from_slice(
        closed
            .members
            .get(".cargo_vcs_info.json")
            .ok_or("retained package has no Cargo VCS identity")?,
    )
    .map_err(|error| format!("retained Cargo VCS identity: {error}"))?;
    if vcs.git.sha1 != request.candidate_sha {
        return Err("retained package Cargo VCS identity names another source commit".into());
    }
    let original_manifest = closed
        .members
        .get("Cargo.toml.orig")
        .ok_or("retained package has no original Cargo manifest")?
        .clone();
    let metadata = metadata::derive(request, node, &closed)?;
    if metadata.len() > 1024 * 1024 {
        return Err("retained registry metadata exceeds its one-MiB bound".into());
    }
    let metadata_length = u32::try_from(metadata.len()).map_err(|error| error.to_string())?;
    let archive_length = u32::try_from(bytes.len()).map_err(|error| error.to_string())?;
    let mut payload = Vec::with_capacity(metadata.len() + bytes.len() + 8);
    payload.extend_from_slice(&metadata_length.to_le_bytes());
    payload.extend_from_slice(&metadata);
    payload.extend_from_slice(&archive_length.to_le_bytes());
    payload.extend_from_slice(bytes);
    Ok(CapturedPackage {
        custody: PackageCustody {
            name: node.name.clone(),
            version: node.version.clone(),
            crate_sha256: node.crate_sha256.clone(),
            crate_bytes: node.size,
            cargo_vcs_dirty: vcs.git.dirty,
            inventory_sha256: closed.inventory_sha256,
            metadata_sha256: sha256_hex(&metadata),
            payload_sha256: sha256_hex(&payload),
            payload_bytes: payload.len() as u64,
        },
        payload,
        original_manifest,
        path_in_vcs: vcs.path_in_vcs,
    })
}
