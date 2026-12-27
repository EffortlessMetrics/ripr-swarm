//! Bounded registry identity receipt for SPEC-0197 rule 7a.
//!
//! Cargo's executable and ordinary registry-cache integrity are instrument
//! assumptions. This does not certify arbitrary CLI configuration or a compiler.
mod provider_pass;
pub(crate) use provider_pass::ProviderPass;
mod registry;
#[cfg(test)]
use registry::eligible_json_root;
pub(crate) use registry::locked_audited_version;
#[cfg(test)]
pub(crate) use registry::verified_bolero_identity;
#[cfg(all(test, unix))]
use registry::verified_json_identity;
#[cfg(test)]
use registry::{JSON_MEMBER_BUDGET, json_manifest_digests};
use registry::{
    JsonRootDeclaration, json_member_declares, json_member_manifests, json_root_declaration,
};

#[cfg(test)]
pub(crate) use registry::{locked_at_audited_version, verified_proptest_identity};

/// Previously parsed manifests, scoped to a drop-in authority. Every query
/// still reads the current bounded bytes; only the pure parses are reusable.
#[derive(Debug, Default)]
pub(crate) struct JsonRootEligibilityMemo {
    previous: Mutex<Option<(Vec<u8>, JsonRootDeclaration)>>,
    members: Mutex<Option<(MemberManifests, bool)>>,
}

type MemberManifests = Option<Vec<Vec<u8>>>;

impl JsonRootEligibilityMemo {
    /// Same verdict as [`registry::eligible_json_root`], reusing a parse only for
    /// byte-identical current inputs.
    pub(crate) fn eligible(&self, root: &Path) -> bool {
        // Read before locking or consulting the memo. Absence and read errors
        // cannot reuse a previously eligible manifest.
        let Some(bytes) = read_optional(&root.join("Cargo.toml")).flatten() else {
            return false;
        };
        match self.declaration(bytes) {
            JsonRootDeclaration::Declared => true,
            JsonRootDeclaration::Members(members) if members.is_empty() => false,
            JsonRootDeclaration::Members(members) => {
                // The member directories and manifests are read again too.
                let manifests = json_member_manifests(root, &members);
                let Ok(mut previous) = self.members.lock() else {
                    return json_member_declares(&manifests);
                };
                if let Some((old, verdict)) = previous.as_ref()
                    && old == &manifests
                {
                    return *verdict;
                }
                let verdict = json_member_declares(&manifests);
                *previous = Some((manifests, verdict));
                verdict
            }
        }
    }

    fn declaration(&self, bytes: Vec<u8>) -> JsonRootDeclaration {
        let Ok(mut previous) = self.previous.lock() else {
            return Self::counted_parse(&bytes);
        };
        if let Some((old, declaration)) = previous.as_ref()
            && old == &bytes
        {
            return declaration.clone();
        }
        let declaration = Self::counted_parse(&bytes);
        *previous = Some((bytes, declaration.clone()));
        declaration
    }

    fn counted_parse(bytes: &[u8]) -> JsonRootDeclaration {
        #[cfg(test)]
        JSON_ROOT_ELIGIBILITY_PARSES.with(|count| count.set(count.get() + 1));
        json_root_declaration(bytes)
    }
}

#[cfg(test)]
thread_local! {
    static JSON_ROOT_ELIGIBILITY_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod json_eligibility_tests;

use crate::analysis::committed_source::{CargoMetadataRoot, cargo_metadata_root};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

const SOURCE: &str = "registry+https://github.com/rust-lang/crates.io-index";
const CHECKSUM: &str = "a23eb6b1614318a8071c9b2521f36b424b2c83db5eb3a0fead4a6c0809af6e61";
const BUDGET: u64 = 8 * 1024 * 1024;
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug)]
pub(crate) struct AnyhowIdentity {
    pub(crate) semantic_digest: String,
    pub(crate) validation_digest: String,
    pub(crate) library_root: PathBuf,
    pub(crate) config_digest: String,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn read_optional(path: &Path) -> Option<Option<Vec<u8>>> {
    match crate::analysis::committed_source::committed_bytes_at(path) {
        Some(Ok(bytes)) => return (bytes.len() as u64 <= BUDGET).then_some(Some(bytes)),
        Some(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => return Some(None),
        Some(Err(_)) => return None,
        None => {}
    }
    match std::fs::symlink_metadata(path) {
        Ok(_) => {
            let meta = std::fs::metadata(path).ok()?;
            if !meta.is_file() || meta.len() > BUDGET {
                return None;
            }
            let mut bytes = Vec::new();
            std::fs::File::open(path)
                .ok()?
                .take(BUDGET + 1)
                .read_to_end(&mut bytes)
                .ok()?;
            (bytes.len() as u64 <= BUDGET).then_some(Some(bytes))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Some(None),
        _ => None,
    }
}

/// The real path of an input [`read_optional`] found. A committed file may be
/// gone from the working tree; it then resolves where `HEAD` holds it.
fn resolved_input(path: &Path) -> Option<PathBuf> {
    path.canonicalize().ok().or_else(|| {
        crate::analysis::committed_source::committed_bytes_at(path)?.ok()?;
        Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?))
    })
}

fn directory_identity(path: &Path) -> Option<String> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => {
            if !std::fs::metadata(path).ok()?.is_dir() {
                return None;
            }
            Some(path.canonicalize().ok()?.to_str()?.into())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Some("absent".into()),
        _ => None,
    }
}

fn parse(bytes: &[u8]) -> Option<toml::Value> {
    toml::from_str(std::str::from_utf8(bytes).ok()?).ok()
}

fn manifest_allowed(value: &toml::Value) -> bool {
    value.get("patch").is_none() && value.get("replace").is_none()
}

fn manifest_eligible(value: &toml::Value) -> bool {
    if !manifest_allowed(value)
        || value
            .get("package")
            .and_then(|p| p.get("workspace"))
            .is_some()
        || value.get("target").is_some()
        || value
            .get("lib")
            .and_then(|l| l.get("harness"))
            .is_some_and(|v| v.as_bool() != Some(true))
        || value
            .get("lib")
            .and_then(|l| l.get("test"))
            .is_some_and(|v| v.as_bool() != Some(true))
        || value
            .get("lib")
            .and_then(|l| l.get("proc-macro"))
            .is_some_and(|v| v.as_bool() != Some(false))
    {
        return false;
    }
    let Some(dep) = value.get("dependencies").and_then(|d| d.get("anyhow")) else {
        return false;
    };
    match dep {
        toml::Value::String(version) => version == "=1.0.100" || version == "1.0.100",
        toml::Value::Table(table) => {
            table.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "version" | "optional" | "default-features" | "features"
                )
            }) && table
                .get("version")
                .and_then(toml::Value::as_str)
                .is_some_and(|v| v == "=1.0.100" || v == "1.0.100")
                && table
                    .get("optional")
                    .is_none_or(|v| v.as_bool() == Some(false))
        }
        _ => false,
    }
}

/// Cheap eligibility refusal before the metadata process is considered.
pub(crate) fn eligible_manifest(root: &Path) -> bool {
    read_optional(&root.join("Cargo.toml"))
        .flatten()
        .and_then(|bytes| parse(&bytes))
        .is_some_and(|value| manifest_eligible(&value))
}

fn config_allowed(value: &toml::Value) -> bool {
    ["source", "paths", "patch", "replace"]
        .iter()
        .all(|key| value.get(key).is_none())
        && value.get("env").is_none_or(|env| {
            env.as_table()
                .is_some_and(|table| !table.keys().any(|key| key.starts_with("CARGO_")))
        })
}

/// `[env]` keys a directory-discovered Cargo configuration may set. Cargo
/// forwards `[env]` to the `rustc` target-information probe that a resolving
/// `cargo metadata` runs, so a key such as `LD_PRELOAD`, `RUSTC_BOOTSTRAP` or
/// `RUSTUP_TOOLCHAIN` would let the analyzed tree choose code that runs.
const DISCOVERED_CONFIG_ENV_ALLOWED: [&str; 7] = [
    "TEMP",
    "TMP",
    "TMPDIR",
    "RUST_BACKTRACE",
    "RUST_LOG",
    "RUST_MIN_STACK",
    "RUST_TEST_THREADS",
];

/// Whether a Cargo configuration found by walking up from the analysis root
/// (rather than the user's own Cargo home) leaves the metadata probe's
/// programs alone. The probe runs `rustc` for target information, and Cargo
/// takes that program, its wrappers, its flags and its environment from
/// these files: an analyzed tree could otherwise name a program the probe
/// runs (`build.rustc`, `build.rustc-wrapper`, `build.rustc-workspace-wrapper`),
/// load code into `rustc` (`[env]` `LD_PRELOAD`, or `RUSTC_BOOTSTRAP` with a
/// `-Z` flag in `rustflags`), or pull in an unsnapshotted file (`include`).
/// A refusal only withholds the assertion-dependency identity.
fn discovered_config_allowed(value: &toml::Value) -> bool {
    let build_allowed = value.get("build").is_none_or(|build| {
        [
            "rustc",
            "rustc-wrapper",
            "rustc-workspace-wrapper",
            "rustflags",
        ]
        .iter()
        .all(|key| build.get(key).is_none())
    });
    let target_allowed = value.get("target").is_none_or(|target| {
        target
            .as_table()
            .is_some_and(|table| table.values().all(|entry| entry.get("rustflags").is_none()))
    });
    let env_allowed = value.get("env").is_none_or(|env| {
        env.as_table().is_some_and(|table| {
            table.keys().all(|key| {
                DISCOVERED_CONFIG_ENV_ALLOWED
                    .iter()
                    .any(|allowed| key.eq_ignore_ascii_case(allowed))
            })
        })
    });
    build_allowed
        && target_allowed
        && env_allowed
        && ["include", "unstable", "host"]
            .iter()
            .all(|key| value.get(key).is_none())
}

fn environment_allowed(env: &BTreeMap<String, String>) -> bool {
    !env.keys().any(|key| {
        ["CARGO_SOURCE_", "CARGO_REGISTRIES_", "CARGO_REGISTRY_"]
            .iter()
            .any(|prefix| key.starts_with(prefix))
    })
}

// Select OS-string names first: unrelated bytes are not receipt inputs.
// Cargo prefixes remain relevant even when the rest of the name is invalid.
fn environment_key(key: String, case_insensitive: bool) -> String {
    if case_insensitive {
        key.to_ascii_uppercase()
    } else {
        key
    }
}

fn relevant_environment_name_with_case(name: &std::ffi::OsStr, case_insensitive: bool) -> bool {
    let bytes = if case_insensitive {
        name.as_encoded_bytes().to_ascii_uppercase()
    } else {
        name.as_encoded_bytes().to_vec()
    };
    bytes.starts_with(b"CARGO_")
        || [
            "PATH",
            "HOME",
            "USERPROFILE",
            "RUSTUP_HOME",
            "RUSTUP_TOOLCHAIN",
            "RUSTFLAGS",
        ]
        .iter()
        .any(|key| bytes == key.as_bytes())
}

fn relevant_environment_name(name: &std::ffi::OsStr) -> bool {
    relevant_environment_name_with_case(name, cfg!(windows))
}

// Capture flag changes for currentness without interpreting compiler flags.
fn environment_identity_inputs(env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    env.iter()
        .filter(|(key, _)| relevant_environment_name(std::ffi::OsStr::new(key)))
        .map(|(key, value)| (format!("env:{key}"), digest(value.as_bytes())))
        .collect()
}

fn snapshot(root: &Path) -> Option<BTreeMap<String, String>> {
    let env = std::env::vars_os()
        .filter(|(key, _)| relevant_environment_name(key))
        .map(|(key, value)| {
            Some((
                environment_key(key.into_string().ok()?, cfg!(windows)),
                value.into_string().ok()?,
            ))
        })
        .collect::<Option<BTreeMap<_, _>>>()?;
    snapshot_with_environment(root, &env, &home::env::OS_ENV)
}

fn snapshot_with_environment(
    root: &Path,
    env: &BTreeMap<String, String>,
    home_env: &dyn home::env::Env,
) -> Option<BTreeMap<String, String>> {
    let root = root.canonicalize().ok()?;
    if !environment_allowed(env) {
        return None;
    }
    // Use the same Cargo-maintained resolver as cargo_input_identity: a
    // quarantined child may lack HOME/CARGO_HOME while Cargo still discovers
    // its OS home. An empty CARGO_HOME also falls back rather than disabling
    // home configuration. This discovers a path; it forwards no environment.
    let home = home::env::cargo_home_with_cwd_env(home_env, &root).ok()?;
    // Relative homes are resolved by Cargo against the process directory.
    let home = if home.is_absolute() {
        home
    } else {
        root.join(home)
    };
    let mut identities = BTreeMap::new();
    identities.insert("effective-home".into(), home.to_str()?.into());
    identities.insert("effective-home-resolved".into(), directory_identity(&home)?);
    identities.extend(environment_identity_inputs(env));
    let mut configs = vec![home.join("config"), home.join("config.toml")];
    let canonical_home = home.canonicalize().ok();
    let mut manifests = Vec::new();
    for dir in root.ancestors() {
        configs.extend([dir.join(".cargo/config"), dir.join(".cargo/config.toml")]);
        manifests.extend([dir.join("Cargo.toml"), dir.join("Cargo.lock")]);
    }
    for path in configs {
        // The walk reaches the Cargo home itself when the root sits under it
        // (`~/project` finds `~/.cargo/config.toml`); that file is still the
        // user's own and keeps the home rules.
        let discovered = path.parent().and_then(|dir| dir.canonicalize().ok()) != canonical_home
            || canonical_home.is_none();
        identities.insert(
            format!("config-dir:{}", path.parent()?.to_str()?),
            directory_identity(path.parent()?)?,
        );
        let bytes = read_optional(&path)?;
        if let Some(ref bytes) = bytes {
            identities.insert(
                format!("resolved:{}", path.to_str()?),
                resolved_input(&path)?.to_str()?.into(),
            );
            let value = parse(bytes)?;
            if !config_allowed(&value) || (discovered && !discovered_config_allowed(&value)) {
                return None;
            }
        }
        identities.insert(
            format!("config:{}", path.to_str()?),
            bytes
                .as_ref()
                .map_or_else(|| "absent".into(), |b| digest(b)),
        );
    }
    for path in manifests {
        let bytes = read_optional(&path)?;
        if bytes.is_some() {
            identities.insert(
                format!("resolved:{}", path.to_str()?),
                resolved_input(&path)?.to_str()?.into(),
            );
        }
        if path.file_name()? == "Cargo.toml"
            && let Some(ref bytes) = bytes
            && !manifest_allowed(&parse(bytes)?)
        {
            return None;
        }
        identities.insert(
            format!("input:{}", path.to_str()?),
            bytes
                .as_ref()
                .map_or_else(|| "absent".into(), |b| digest(b)),
        );
    }
    Some(identities)
}

/// Frozen config/environment/manifest identity, without launching Cargo.
pub(crate) fn config_snapshot_identity(root: &Path) -> Option<String> {
    Some(digest(&serde_json::to_vec(&snapshot(root)?).ok()?))
}

fn valid_lock(bytes: &[u8]) -> bool {
    let Some(value) = parse(bytes) else {
        return false;
    };
    let Some(packages) = value.get("package").and_then(toml::Value::as_array) else {
        return false;
    };
    let found = packages
        .iter()
        .filter(|p| p.get("name").and_then(toml::Value::as_str) == Some("anyhow"))
        .collect::<Vec<_>>();
    found.len() == 1
        && found.iter().all(|p| {
            p.get("version").and_then(toml::Value::as_str) == Some("1.0.100")
                && p.get("source").and_then(toml::Value::as_str) == Some(SOURCE)
                && p.get("checksum").and_then(toml::Value::as_str) == Some(CHECKSUM)
        })
}

fn resolved_library(metadata: &serde_json::Value, root: &Path) -> Option<(PathBuf, String)> {
    let packages = metadata.get("packages")?.as_array()?;
    let owners = packages
        .iter()
        .filter(|p| {
            p.get("manifest_path")
                .and_then(serde_json::Value::as_str)
                .and_then(|p| Path::new(p).canonicalize().ok())
                == Some(root.join("Cargo.toml"))
        })
        .collect::<Vec<_>>();
    let [owner] = owners.as_slice() else {
        return None;
    };
    let dependencies = owner.get("dependencies")?.as_array()?;
    let direct = dependencies
        .iter()
        .filter(|d| d.get("name").and_then(serde_json::Value::as_str) == Some("anyhow"))
        .collect::<Vec<_>>();
    let [dependency] = direct.as_slice() else {
        return None;
    };
    if dependency.get("source")?.as_str()? != SOURCE
        || dependency.get("optional")?.as_bool()?
        || !dependency.get("kind")?.is_null()
        || !dependency.get("rename")?.is_null()
        || !dependency.get("target")?.is_null()
    {
        return None;
    }
    let anyhow = packages
        .iter()
        .filter(|p| p.get("name").and_then(serde_json::Value::as_str) == Some("anyhow"))
        .collect::<Vec<_>>();
    let [anyhow] = anyhow.as_slice() else {
        return None;
    };
    if anyhow.get("version")?.as_str()? != "1.0.100" || anyhow.get("source")?.as_str()? != SOURCE {
        return None;
    }
    let id = anyhow.get("id")?.as_str()?;
    let owner_id = owner.get("id")?.as_str()?;
    let nodes = metadata.get("resolve")?.get("nodes")?.as_array()?;
    let node = nodes
        .iter()
        .find(|node| node.get("id").and_then(serde_json::Value::as_str) == Some(owner_id))?;
    let edges = node
        .get("deps")?
        .as_array()?
        .iter()
        .filter(|edge| edge.get("name").and_then(serde_json::Value::as_str) == Some("anyhow"))
        .collect::<Vec<_>>();
    let [edge] = edges.as_slice() else {
        return None;
    };
    if edge.get("pkg")?.as_str()? != id {
        return None;
    }
    let kinds = edge.get("dep_kinds")?.as_array()?;
    if kinds.len() != 1
        || !kinds.iter().all(|kind| {
            kind.get("kind").is_some_and(serde_json::Value::is_null)
                && kind.get("target").is_some_and(serde_json::Value::is_null)
        })
    {
        return None;
    }
    let libs = owner
        .get("targets")?
        .as_array()?
        .iter()
        .filter(|t| {
            t.get("kind")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|k| k.len() == 1 && k.iter().all(|v| v.as_str() == Some("lib")))
        })
        .collect::<Vec<_>>();
    let [lib] = libs.as_slice() else {
        return None;
    };
    if !lib.get("test")?.as_bool()? {
        return None;
    }
    Some((
        PathBuf::from(lib.get("src_path")?.as_str()?)
            .canonicalize()
            .ok()?,
        id.into(),
    ))
}

/// Operational outcomes of the bounded Cargo probe, not provider eligibility.
/// In particular, exit 101 does not identify a missing package or toolchain.
/// No raw stderr, environment value or filesystem path is retained here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MetadataProbeFailure {
    /// Cargo succeeded, but its capture was not a JSON document.
    InvalidJson,
    ToolchainPathPin,
    CaptureCreate(std::io::ErrorKind),
    Launch(std::io::ErrorKind),
    CaptureInspect(std::io::ErrorKind),
    OutputLimit,
    TimedOut,
    Wait(std::io::ErrorKind),
    UnsuccessfulExit(Option<i32>),
    CaptureRead(std::io::ErrorKind),
}

impl std::fmt::Display for MetadataProbeFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidJson => formatter.write_str(
                "Offline Cargo metadata succeeded but did not return valid JSON",
            ),
            Self::ToolchainPathPin => formatter.write_str(
                "Offline Cargo metadata was not started: a repository-local toolchain path was refused",
            ),
            Self::CaptureCreate(kind) => {
                write!(formatter, "Offline Cargo metadata capture could not be created ({kind:?})")
            }
            Self::Launch(kind) => {
                write!(formatter, "Offline Cargo metadata could not be launched ({kind:?})")
            }
            Self::CaptureInspect(kind) => {
                write!(
                    formatter,
                    "Offline Cargo metadata capture could not be inspected ({kind:?})"
                )
            }
            Self::OutputLimit => {
                formatter.write_str("Offline Cargo metadata exceeded its output limit")
            }
            Self::TimedOut => formatter.write_str("Offline Cargo metadata exceeded its time limit"),
            Self::Wait(kind) => {
                write!(formatter, "Offline Cargo metadata process could not be observed ({kind:?})")
            }
            Self::UnsuccessfulExit(Some(code)) => {
                write!(formatter, "Offline Cargo metadata exited unsuccessfully (status {code})")
            }
            Self::UnsuccessfulExit(None) => {
                formatter.write_str("Offline Cargo metadata terminated without an exit code")
            }
            Self::CaptureRead(kind) => {
                write!(formatter, "Offline Cargo metadata capture could not be read ({kind:?})")
            }
        }
    }
}

/// Compatibility boundary: existing identity consumers remain fail-closed.
/// A diagnostic consumer must use the typed result of this same probe, not
/// launch a second probe or infer an operational cause from absent identity.
fn metadata_probe(root: &Path) -> Option<Vec<u8>> {
    metadata_probe_result(root).ok()
}

/// The one full-metadata argv. `platform` narrows the resolved graph to one
/// target triple and changes nothing else.
fn metadata_command(
    root: &Path,
    platform: Option<&str>,
    output: std::fs::File,
) -> std::process::Command {
    let mut command = cargo_command(root, output);
    command.args([
        "metadata",
        "--offline",
        "--locked",
        "--format-version",
        "1",
        "--manifest-path",
        "Cargo.toml",
    ]);
    if let Some(platform) = platform {
        command.args(["--filter-platform", platform]);
    }
    command
}

fn cargo_command(root: &Path, output: std::fs::File) -> std::process::Command {
    let mut command = std::process::Command::new("cargo");
    crate::process_owner::program_path::drop_relative_path_entries(&mut command);
    command
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .stdout(output)
        .stderr(std::process::Stdio::null());
    crate::process_owner::forbid_rustup_auto_install(&mut command);
    command
}

fn metadata_probe_budget(
    output_bytes: u64,
    elapsed: std::time::Duration,
) -> Result<(), MetadataProbeFailure> {
    if output_bytes > BUDGET {
        return Err(MetadataProbeFailure::OutputLimit);
    }
    if elapsed >= std::time::Duration::from_mins(2) {
        return Err(MetadataProbeFailure::TimedOut);
    }
    Ok(())
}

fn metadata_probe_poll(
    observed: std::io::Result<Option<std::process::ExitStatus>>,
) -> Result<bool, MetadataProbeFailure> {
    match observed {
        Ok(Some(status)) if status.success() => Ok(true),
        Ok(Some(status)) => Err(MetadataProbeFailure::UnsuccessfulExit(status.code())),
        Ok(None) => Ok(false),
        Err(error) => Err(MetadataProbeFailure::Wait(error.kind())),
    }
}

fn read_metadata_probe_output(path: &Path) -> Result<Vec<u8>, MetadataProbeFailure> {
    let mut bytes = Vec::new();
    // Preserve the same accepted byte budget without an unbounded final read.
    // Complete bytes are not yet parsed metadata or a provider receipt.
    std::fs::File::open(path)
        .map_err(|error| MetadataProbeFailure::CaptureRead(error.kind()))?
        .take(BUDGET + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| MetadataProbeFailure::CaptureRead(error.kind()))?;
    if bytes.len() as u64 > BUDGET {
        return Err(MetadataProbeFailure::OutputLimit);
    }
    Ok(bytes)
}

fn metadata_probe_result(root: &Path) -> Result<Vec<u8>, MetadataProbeFailure> {
    metadata_probe_answer(root).map(|answer| answer.bytes)
}

/// A resolved graph and the platform it was narrowed to, if any. A confirming
/// probe repeats exactly this question, so equal bytes confirm the answer.
#[derive(Debug, PartialEq, Eq)]
struct MetadataAnswer {
    bytes: Vec<u8>,
    platform: Option<String>,
}

fn metadata_probe_answer(root: &Path) -> Result<MetadataAnswer, MetadataProbeFailure> {
    metadata_with_host_fallback(
        |platform| platform_metadata_probe(root, platform),
        || {
            let version = cargo_probe(root, |root, output| {
                let mut command = cargo_command(root, output);
                command.arg("-vV");
                command
            })
            .ok()?;
            host_platform(&version)
        },
    )
}

/// The resolved graph for one platform, or for every platform, with no
/// fallback.
fn platform_metadata_probe(
    root: &Path,
    platform: Option<&str>,
) -> Result<Vec<u8>, MetadataProbeFailure> {
    cargo_probe(root, |root, output| {
        metadata_command(root, platform, output)
    })
}

/// The workspace members alone: their manifests, read by Cargo, with no
/// resolved graph and so no need for any downloaded package.
fn workspace_metadata_probe(root: &Path) -> Result<Vec<u8>, MetadataProbeFailure> {
    cargo_probe(root, |root, output| {
        let mut command = metadata_command(root, None, output);
        command.arg("--no-deps");
        command
    })
}

/// Ask for every platform first, then for the host alone when Cargo itself
/// refuses. Unfiltered offline metadata needs each locked package on disk,
/// including those only another platform uses, and a build never downloads
/// them. So a project that builds and tests offline can still be refused.
///
/// The narrower graph drops only edges and packages no host build uses. The
/// identity checks that follow are unchanged: the lockfile entry and checksum,
/// the owner's own declarations (listed for every platform either way, and
/// refused when conditional) and its resolved edge. When the host answer is
/// missing too, the first refusal is the one reported.
fn metadata_with_host_fallback(
    mut probe: impl FnMut(Option<&str>) -> Result<Vec<u8>, MetadataProbeFailure>,
    host: impl FnOnce() -> Option<String>,
) -> Result<MetadataAnswer, MetadataProbeFailure> {
    let refused = match probe(None) {
        Err(failure @ MetadataProbeFailure::UnsuccessfulExit(Some(_))) => failure,
        settled => {
            return settled.map(|bytes| MetadataAnswer {
                bytes,
                platform: None,
            });
        }
    };
    host()
        .and_then(|host| {
            Some(MetadataAnswer {
                bytes: probe(Some(&host)).ok()?,
                platform: Some(host),
            })
        })
        .ok_or(refused)
}

/// The `host:` line of `cargo -vV`, when it reads as one target triple.
fn host_platform(version: &[u8]) -> Option<String> {
    let host = std::str::from_utf8(version)
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("host: "))?
        .trim();
    (host.starts_with(|first: char| first.is_ascii_alphanumeric())
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
    .then(|| host.to_string())
}

/// Run one bounded Cargo query for `root` and return its captured stdout. The
/// query runs where the manifests of the analysed snapshot are.
fn cargo_probe(
    root: &Path,
    command: impl FnOnce(&Path, std::fs::File) -> std::process::Command,
) -> Result<Vec<u8>, MetadataProbeFailure> {
    let head = match cargo_metadata_root(root) {
        CargoMetadataRoot::Worktree
            if crate::config::repository_toolchain_path_pin(root).is_some() =>
        {
            return Err(MetadataProbeFailure::ToolchainPathPin);
        }
        CargoMetadataRoot::Worktree => None,
        CargoMetadataRoot::Head(head) => Some(head),
        CargoMetadataRoot::Unknown => {
            return Err(MetadataProbeFailure::Launch(
                std::io::ErrorKind::Unsupported,
            ));
        }
    };
    let probed = head.as_ref().map_or(root, |head| head.path());
    let path = std::env::temp_dir().join(format!(
        "ripr-assertion-metadata-{}-{}.json",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| MetadataProbeFailure::CaptureCreate(error.kind()))?;
    let result = (|| {
        let mut child = crate::process_owner::OwnedProcess::spawn(command(probed, output))
            .map_err(|error| MetadataProbeFailure::Launch(error.kind()))?;
        let start = std::time::Instant::now();
        loop {
            let output_bytes = std::fs::metadata(&path)
                .map_err(|error| MetadataProbeFailure::CaptureInspect(error.kind()))?
                .len();
            if let Err(failure) = metadata_probe_budget(output_bytes, start.elapsed()) {
                let _ = child.terminate_tree();
                return Err(failure);
            }
            match metadata_probe_poll(child.try_wait()) {
                Ok(true) => break,
                Ok(false) => std::thread::sleep(std::time::Duration::from_millis(20)),
                Err(failure) => {
                    let _ = child.terminate_tree();
                    return Err(failure);
                }
            }
        }
        read_metadata_probe_output(&path)
    })();
    let _ = std::fs::remove_file(path);
    let bytes = result?;
    // Cargo's version text is not JSON and names no path.
    let Some((head, mut value)) = head.zip(serde_json::from_slice(&bytes).ok()) else {
        return Ok(bytes);
    };
    head.relocate(&mut value);
    serde_json::to_vec(&value)
        .map_err(|error| MetadataProbeFailure::CaptureRead(std::io::Error::from(error).kind()))
}

#[cfg(test)]
mod metadata_probe_tests;

#[cfg(test)]
mod discovered_config_tests;

pub(crate) fn verified_anyhow_identity(package_root: &Path) -> Option<AnyhowIdentity> {
    let root = package_root.canonicalize().ok()?;
    if !eligible_manifest(&root) {
        return None;
    }
    let before = snapshot(&root)?;
    let bytes = metadata_probe(&root)?;
    let metadata = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
    let workspace = Path::new(metadata.get("workspace_root")?.as_str()?)
        .canonicalize()
        .ok()?;
    if !root.starts_with(&workspace) {
        return None;
    }
    let lock = read_optional(&workspace.join("Cargo.lock"))??;
    if !valid_lock(&lock) {
        return None;
    }
    let (library_root, package_id) = resolved_library(&metadata, &root)?;
    let after = snapshot(&root)?;
    if before != after {
        return None;
    }
    Some(AnyhowIdentity {
        semantic_digest: digest(format!("SPEC-0197-7a:{package_id}:{CHECKSUM}").as_bytes()),
        config_digest: digest(&serde_json::to_vec(&after).ok()?),
        validation_digest: digest(&serde_json::to_vec(&(after, digest(&bytes))).ok()?),
        library_root,
    })
}

#[cfg(test)]
mod tests;
