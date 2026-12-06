//! Read-only preparation from one manifest-derived roster and captured bytes.

use super::custody::{CapturedPackages, PackageCustody};
use super::plan::REQUEST_SCHEMA;
use super::{CratesIoTransactionRequest, PackageNode, package_set_sha256};
use crate::blind_journey::sha256_hex;
use crate::publish_rehearsal::roster::{self, PackageRoster};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

const USAGE: &str = "usage: release-crates-io-transaction-prepare --source <root> --stage <root> --packages <directory> --ship-packet <file> --stable-decision <file>";

#[cfg(test)]
mod tests;

#[derive(Serialize)]
struct PreparationReceipt {
    schema: &'static str,
    request_id: String,
    request: CratesIoTransactionRequest,
    roster: PackageRoster,
    packages: Vec<PackageCustody>,
    boundary: &'static str,
}

pub(crate) fn prepare_command(args: &[String]) -> Result<(), String> {
    let paths = paths(args)?;
    let get = |key: &str| {
        paths
            .get(key)
            .map(Path::new)
            .ok_or_else(|| USAGE.to_string())
    };
    let roster = roster::capture(get("--source")?, get("--stage")?)?;
    let ship = roster::read_bounded(get("--ship-packet")?, 4 * 1024 * 1024)?;
    let decision = roster::read_bounded(get("--stable-decision")?, 4 * 1024 * 1024)?;
    if ship.is_empty() || decision.is_empty() {
        return Err("ship packet and stable decision inputs must be nonempty".into());
    }
    let receipt = prepare(roster, get("--packages")?, &ship, &decision)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&receipt).map_err(|error| error.to_string())?
    );
    Ok(())
}

fn paths(args: &[String]) -> Result<BTreeMap<&'static str, &str>, String> {
    const FLAGS: [&str; 5] = [
        "--source",
        "--stage",
        "--packages",
        "--ship-packet",
        "--stable-decision",
    ];
    let mut paths = BTreeMap::new();
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let name = FLAGS
            .iter()
            .find(|name| **name == flag.as_str())
            .ok_or_else(|| USAGE.to_string())?;
        let value = args
            .next()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| USAGE.to_string())?;
        if paths.insert(*name, value.as_str()).is_some() {
            return Err(format!("{name} repeated; {USAGE}"));
        }
    }
    if paths.len() != FLAGS.len() {
        return Err(USAGE.into());
    }
    Ok(paths)
}

fn prepare(
    roster: PackageRoster,
    root: &Path,
    ship: &[u8],
    decision: &[u8],
) -> Result<PreparationReceipt, String> {
    let expected = roster
        .packages
        .iter()
        .map(|package| {
            (
                package.name.clone(),
                format!("{}-{}.crate", package.name, package.version),
            )
        })
        .collect();
    let archives = super::custody::read_archive_set(root, &expected)?;
    let packages: Result<Vec<_>, String> = roster
        .packages
        .iter()
        .map(|package| {
            let bytes = archives
                .get(&package.name)
                .ok_or("manifest-derived package archive is missing")?;
            Ok(PackageNode {
                name: package.name.clone(),
                version: package.version.clone(),
                crate_sha256: sha256_hex(bytes),
                size: bytes.len() as u64,
                requires: package.requires.clone(),
            })
        })
        .collect();
    let packages = packages?;
    let request = CratesIoTransactionRequest {
        schema: REQUEST_SCHEMA.into(),
        registry: "crates.io".into(),
        candidate_sha: roster.candidate_sha.clone(),
        candidate_tree: roster.candidate_tree.clone(),
        ship_packet_sha256: sha256_hex(ship),
        stable_decision_sha256: sha256_hex(decision),
        package_set_sha256: package_set_sha256(&packages)?,
        packages,
    };
    let captured = CapturedPackages::from_bytes(&request, &archives)?;
    for package in &roster.packages {
        let actual = captured.get(&package.name)?;
        let package_path = package
            .manifest_path
            .strip_suffix("Cargo.toml")
            .ok_or("roster manifest has another filename")?
            .trim_end_matches('/');
        if actual.original_manifest() != package.manifest || actual.path_in_vcs() != package_path {
            return Err("captured archive original manifest or repository path differs from its source/stage roster".into());
        }
    }
    Ok(PreparationReceipt {
        schema: "ripr.release.crates_io_transaction.preparation.v1",
        request_id: request.request_id()?,
        packages: captured.receipts(&request)?,
        request,
        roster,
        boundary: "read-only request and retained-byte custody; live authorization, qualification and publication remain separate",
    })
}

/// The prepared request and exact retained archives of a roster fixture, for
/// transport tests that need real `.crate` bytes.
#[cfg(test)]
pub(super) fn fixture_request(
    fixture: &crate::publish_rehearsal::roster::test_fixture::Fixture,
) -> Result<(CratesIoTransactionRequest, BTreeMap<String, Vec<u8>>), String> {
    let roster = roster::capture(&fixture.source, &fixture.stage)?;
    let expected = roster
        .packages
        .iter()
        .map(|package| {
            (
                package.name.clone(),
                format!("{}-{}.crate", package.name, package.version),
            )
        })
        .collect();
    let archives = super::custody::read_archive_set(&fixture.packages, &expected)?;
    let receipt = prepare(roster, &fixture.packages, b"ship", b"decision")?;
    Ok((receipt.request, archives))
}
