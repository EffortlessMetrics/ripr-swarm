//! Manifest-derived package roster for retained-byte publication (#1648/#1649).
//!
//! Cargo enumerates the workspace, including inherited fields and implicit
//! members. Its observed manifests must be the exact committed source/stage
//! manifests. A normalized archive is never the authority for package origin.

use crate::blind_journey::sha256_hex;
use crate::release_crates_io_transaction::registry_name;
use crate::run::{self, ByteCaptureBudget};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

const MANIFEST_BYTES: usize = 1024 * 1024;

#[cfg(test)]
pub(crate) mod test_fixture;

#[cfg(test)]
mod tests;

#[derive(Debug, Eq, PartialEq, Serialize)]
pub(crate) struct RosterPackage {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) manifest_path: String,
    pub(crate) manifest_sha256: String,
    pub(crate) requires: Vec<String>,
    #[serde(skip)]
    pub(crate) manifest: Vec<u8>,
}

/// Read-only preparation evidence, not a verified execution capability.
#[derive(Debug, Serialize)]
pub(crate) struct PackageRoster {
    pub(crate) candidate_sha: String,
    pub(crate) candidate_tree: String,
    pub(crate) workspace_manifest_sha256: String,
    pub(crate) packages: Vec<RosterPackage>,
}

#[derive(Deserialize)]
struct Metadata {
    version: u32,
    workspace_root: PathBuf,
    workspace_members: Vec<String>,
    packages: Vec<Member>,
    resolve: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Member {
    id: String,
    name: String,
    version: String,
    manifest_path: PathBuf,
    source: Option<String>,
    publish: Option<Vec<String>>,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
    req: String,
    source: Option<String>,
    path: Option<PathBuf>,
    kind: Option<String>,
    optional: bool,
    target: Option<String>,
    registry: Option<String>,
}

/// Observe the complete Cargo workspace roster, then bind every manifest to
/// both exact Git trees and both on-disk inputs. No package selection flag is
/// accepted and no registry request, dependency fetch, build or upload occurs.
pub(crate) fn capture(source: &Path, stage: &Path) -> Result<PackageRoster, String> {
    let source = root(source)?;
    let stage = root(stage)?;
    let sha = git_text(&source, &["rev-parse", "--verify", "HEAD"])?;
    let tree = git_text(&source, &["rev-parse", "--verify", "HEAD^{tree}"])?;
    if !crate::release_github_transaction::model::is_hex(&sha, 40)
        || !crate::release_github_transaction::model::is_hex(&tree, 40)
        || git_text(&stage, &["rev-parse", "--verify", "HEAD"])? != sha
        || git_text(&stage, &["rev-parse", "--verify", "HEAD^{tree}"])? != tree
    {
        return Err("package roster source and stage must name one exact commit/tree".into());
    }
    let args = [
        "metadata",
        "--format-version=1",
        "--no-deps",
        "--offline",
        "--locked",
        "--manifest-path",
        "Cargo.toml",
    ]
    .map(str::to_string);
    let bytes = command("cargo", &args, &stage, 16 * MANIFEST_BYTES, &[])?;
    let metadata: Metadata = serde_json::from_slice(&bytes)
        .map_err(|error| format!("Cargo workspace metadata: {error}"))?;
    // Cargo and fs::canonicalize can spell the same Windows root with and
    // without the verbatim prefix. Bind the root by filesystem identity,
    // then use Cargo's one spelling for its relative manifest projection.
    let metadata_root = metadata.workspace_root.clone();
    if !metadata_root.is_absolute()
        || metadata_root
            .canonicalize()
            .map_err(|error| format!("Cargo workspace root: {error}"))?
            != stage
    {
        return Err("Cargo metadata names another workspace root".into());
    }
    let manifests = |path: &str| exact_manifest(&source, &stage, &sha, path);
    let result = project(
        metadata,
        &metadata_root,
        sha.clone(),
        tree.clone(),
        manifests,
    )?;
    // Refuse an input moved during observation rather than returning a roster
    // assembled across two source generations.
    if git_text(&source, &["rev-parse", "--verify", "HEAD"])? != sha
        || git_text(&stage, &["rev-parse", "--verify", "HEAD"])? != sha
    {
        return Err("package roster source/stage moved during capture".into());
    }
    Ok(result)
}

fn project(
    metadata: Metadata,
    stage: &Path,
    candidate_sha: String,
    candidate_tree: String,
    mut manifest: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<PackageRoster, String> {
    if metadata.version != 1
        || metadata.resolve.is_some()
        || metadata.workspace_root != stage
        || metadata.packages.len() > 64
    {
        return Err("Cargo metadata is not the bounded exact workspace projection".into());
    }
    let members: BTreeSet<_> = metadata.workspace_members.iter().collect();
    let ids: BTreeSet<_> = metadata
        .packages
        .iter()
        .map(|package| &package.id)
        .collect();
    if members.is_empty()
        || members.len() != metadata.workspace_members.len()
        || ids.len() != metadata.packages.len()
        || members != ids
    {
        return Err("Cargo metadata has missing, duplicated or non-workspace packages".into());
    }
    let root_manifest = manifest("Cargo.toml")?;
    let mut by_name = BTreeMap::new();
    let mut manifests = BTreeMap::new();
    let mut paths = BTreeSet::new();
    for package in &metadata.packages {
        let path = relative_manifest(stage, &package.manifest_path)?;
        if package.source.is_some()
            || !paths.insert(path.clone())
            || by_name
                .insert(registry_name(&package.name), package)
                .is_some()
        {
            return Err(
                "workspace members have a foreign origin or ambiguous package identity".into(),
            );
        }
        // Non-publishable members matter too: dropping one here could hide a
        // path dependency or a changed workspace membership declaration.
        manifests.insert(package.id.clone(), (path.clone(), manifest(&path)?));
    }
    let publishable = |package: &Member| match &package.publish {
        None => Ok(true),
        Some(registries) if registries.is_empty() => Ok(false),
        Some(registries) if registries.as_slice() == ["crates-io"] => Ok(true),
        Some(_) => Err("workspace package has an unsupported publication registry set".to_string()),
    };
    let mut pending = BTreeMap::new();
    for package in &metadata.packages {
        if !publishable(package)? {
            continue;
        }
        let mut requires = BTreeSet::new();
        for dependency in &package.dependencies {
            let first_party = by_name.get(&registry_name(&dependency.name));
            if dependency.path.is_some() && first_party.is_none() {
                return Err("publishable package has a path dependency outside the complete workspace roster".into());
            }
            let Some(required) = first_party else {
                continue;
            };
            let required_dir = required
                .manifest_path
                .parent()
                .ok_or("workspace dependency manifest has no parent")?;
            if dependency.name != required.name
                || !publishable(required)?
                || dependency.req != format!("={}", required.version)
                || dependency.optional
                || dependency.target.is_some()
                || dependency.kind.as_deref().is_some_and(|kind| kind != "dev")
                || dependency.registry.is_some()
                || dependency.path.as_deref() != Some(required_dir)
                || dependency.source.is_some()
            {
                return Err("first-party edge must be exact, unconditional, publishable and bound to its workspace origin".into());
            }
            requires.insert(required.name.clone());
        }
        let (path, bytes) = manifests
            .remove(&package.id)
            .ok_or("workspace package manifest was not captured")?;
        pending.insert(
            package.name.clone(),
            RosterPackage {
                name: package.name.clone(),
                version: package.version.clone(),
                manifest_path: path,
                manifest_sha256: sha256_hex(&bytes),
                manifest: bytes,
                requires: requires.into_iter().collect(),
            },
        );
    }
    if pending.is_empty() || pending.len() > 16 {
        return Err(
            "workspace publishable package roster is empty or exceeds the selected bound".into(),
        );
    }
    let mut packages = Vec::new();
    let mut emitted = BTreeSet::new();
    while !pending.is_empty() {
        let next = pending
            .iter()
            .find(|(_, package)| package.requires.iter().all(|name| emitted.contains(name)))
            .map(|(name, _)| name.clone())
            .ok_or("first-party publication graph has a cycle")?;
        let package = pending.remove(&next).ok_or("ordered package disappeared")?;
        emitted.insert(next);
        packages.push(package);
    }
    Ok(PackageRoster {
        candidate_sha,
        candidate_tree,
        workspace_manifest_sha256: sha256_hex(&root_manifest),
        packages,
    })
}

fn root(path: &Path) -> Result<PathBuf, String> {
    let path = path
        .canonicalize()
        .map_err(|error| format!("package source root: {error}"))?;
    let observed = git_text(&path, &["rev-parse", "--show-toplevel"])?;
    if Path::new(&observed)
        .canonicalize()
        .map_err(|error| error.to_string())?
        != path
    {
        return Err("package preparation requires explicit workspace/repository roots".into());
    }
    Ok(path)
}

fn relative_manifest(root: &Path, manifest: &Path) -> Result<String, String> {
    let relative = manifest
        .strip_prefix(root)
        .map_err(|_error| "workspace manifest is outside its admitted root")?;
    let parts: Result<Vec<_>, _> = relative
        .components()
        .map(|part| match part {
            Component::Normal(part) => part
                .to_str()
                .filter(|part| !part.contains(['\\', ':']) && !part.chars().any(char::is_control))
                .ok_or("workspace manifest component is not portable UTF-8"),
            _ => Err("workspace manifest has an unsafe component"),
        })
        .collect();
    let path = parts?.join("/");
    if manifest.file_name().and_then(|name| name.to_str()) != Some("Cargo.toml") {
        return Err("workspace manifest is not Cargo.toml".into());
    }
    Ok(path)
}

fn exact_manifest(source: &Path, stage: &Path, sha: &str, path: &str) -> Result<Vec<u8>, String> {
    let object = format!("{sha}:{path}");
    let committed = git_bytes(source, &["show", &object])?;
    if git_bytes(stage, &["show", &object])? != committed {
        return Err("source/stage committed manifests disagree".into());
    }
    for root in [source, stage] {
        let mut current = root.to_path_buf();
        for part in Path::new(path).components() {
            current.push(part);
            let metadata =
                std::fs::symlink_metadata(&current).map_err(|error| error.to_string())?;
            if metadata.file_type().is_symlink() {
                return Err("package manifest input contains a symlink".into());
            }
        }
        if read_bounded(&current, MANIFEST_BYTES)? != committed {
            return Err("package manifest input differs from its exact committed bytes".into());
        }
    }
    Ok(committed)
}

pub(crate) fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let metadata = std::fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err("retained preparation input is not a bounded regular file".into());
    }
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > limit {
        return Err("retained preparation input grew beyond its bound".into());
    }
    Ok(bytes)
}

fn git_text(root: &Path, args: &[&str]) -> Result<String, String> {
    String::from_utf8(git_bytes(root, args)?)
        .map(|value| value.trim_end_matches(['\r', '\n']).to_string())
        .map_err(|error| error.to_string())
}

fn git_bytes(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    git_bytes_with(root, args, &[])
}

/// `git_bytes` with more environment entries for this one command.
fn git_bytes_with(
    root: &Path,
    args: &[&str],
    environment: &[(&str, &str)],
) -> Result<Vec<u8>, String> {
    let mut fixed = vec![
        "--no-pager".to_string(),
        "--no-replace-objects".to_string(),
        "--literal-pathspecs".to_string(),
    ];
    fixed.extend(args.iter().map(|arg| (*arg).to_string()));
    command("git", &fixed, root, MANIFEST_BYTES, environment)
}

fn command(
    program: &str,
    args: &[String],
    root: &Path,
    limit: usize,
    environment: &[(&str, &str)],
) -> Result<Vec<u8>, String> {
    let mut set = vec![("CARGO_NET_OFFLINE", "true"), ("GIT_TERMINAL_PROMPT", "0")];
    set.extend(environment.iter().copied());
    let output = run::capture_bytes_in_dir_with_env_budget(
        Path::new(program),
        args,
        root,
        (
            &set,
            &[
                "GIT_DIR",
                "GIT_WORK_TREE",
                "GIT_INDEX_FILE",
                "GIT_COMMON_DIR",
            ],
        ),
        ByteCaptureBudget {
            timeout: Duration::from_secs(30),
            stdout_bytes: limit,
            stderr_bytes: 16 * 1024,
        },
        "retained package preparation",
    )?;
    if output.timed_out || !output.status.is_some_and(|status| status.success()) {
        return Err("retained package preparation command failed or timed out".into());
    }
    Ok(output.stdout)
}
