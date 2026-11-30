//! Bounded registry identity receipt for SPEC-0197 rule 7a.
//!
//! Cargo's executable and ordinary registry-cache integrity are instrument
//! assumptions. This does not certify arbitrary CLI configuration or a compiler.
mod provider_pass;
pub(crate) use provider_pass::ProviderPass;
mod registry;
#[cfg(test)]
use registry::eligible_json_root;
pub(crate) use registry::locked_at_audited_version;
#[cfg(test)]
pub(crate) use registry::verified_bolero_identity;
#[cfg(test)]
use registry::verified_json_identity;
#[cfg(test)]
use registry::{JSON_MEMBER_BUDGET, json_manifest_digests};
use registry::{
    JsonRootDeclaration, json_member_declares, json_member_manifests, json_root_declaration,
};

#[cfg(test)]
pub(crate) use registry::verified_proptest_identity;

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
                path.canonicalize().ok()?.to_str()?.into(),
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
                path.canonicalize().ok()?.to_str()?.into(),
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

fn metadata_command(root: &Path, output: std::fs::File) -> std::process::Command {
    let mut command = std::process::Command::new("cargo");
    command
        .args([
            "metadata",
            "--offline",
            "--locked",
            "--format-version",
            "1",
            "--manifest-path",
            "Cargo.toml",
        ])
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
    if crate::config::repository_toolchain_path_pin(root).is_some() {
        return Err(MetadataProbeFailure::ToolchainPathPin);
    }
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
        let command = metadata_command(root, output);
        let mut child = crate::process_owner::OwnedProcess::spawn(command)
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
    result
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
mod tests {
    use super::*;

    #[test]
    fn json_member_snapshots_revoke_changed_or_missing_manifests()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!(
            "ripr-json-member-receipt-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("member"))?;
        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            let root = root.canonicalize()?;
            let member = root.join("member/Cargo.toml");
            std::fs::write(&member, "[dependencies]\nserde_json='=1.0.151'\n")?;
            let metadata = serde_json::json!({"packages":[{"manifest_path":member}]});
            let before = json_manifest_digests(&metadata, &root).ok_or("missing snapshot")?;
            assert_eq!(
                before,
                json_manifest_digests(&metadata, &root).ok_or("unstable snapshot")?
            );
            std::fs::write(&member, "[dependencies]\nserde_json={path='../fake'}\n")?;
            assert_ne!(
                before,
                json_manifest_digests(&metadata, &root).ok_or("missing changed snapshot")?
            );
            std::fs::remove_file(&member)?;
            assert!(json_manifest_digests(&metadata, &root).is_none());
            assert!(json_manifest_digests(&serde_json::json!({"packages":[{}]}), &root).is_none());
            Ok(())
        })();
        std::fs::remove_dir_all(&root)?;
        result
    }

    #[test]
    fn windows_environment_names_preserve_registry_and_home_authority() {
        for key in [
            "cargo_source_crates_io_replace_with",
            "Cargo_Registries_Fake_Index",
        ] {
            assert!(relevant_environment_name_with_case(
                std::ffi::OsStr::new(key),
                true
            ));
            assert!(!environment_allowed(&BTreeMap::from([(
                environment_key(key.into(), true),
                "fake".into()
            )])));
        }
        for key in ["cargo_home", "Path", "UserProfile"] {
            assert!(relevant_environment_name_with_case(
                std::ffi::OsStr::new(key),
                true
            ));
            assert_eq!(environment_key(key.into(), true), key.to_ascii_uppercase());
        }
        assert!(!relevant_environment_name_with_case(
            std::ffi::OsStr::new("cargo_home"),
            false
        ));
    }

    #[test]
    fn exact_regular_manifest_and_refusals() -> Result<(), String> {
        let source =
            "[package]\nname='subject'\nversion='0.1.0'\n[dependencies]\nanyhow='=1.0.100'\n";
        let value: toml::Value = toml::from_str(source).map_err(|e| e.to_string())?;
        assert!(manifest_eligible(&value));
        for change in [
            "anyhow={version='=1.0.100',optional=true}",
            "anyhow={version='=1.0.100',path='local'}",
            "anyhow={version='=1.0.100',package='other'}",
            "anyhow={workspace=true}",
            "anyhow='1'",
        ] {
            let changed: toml::Value = toml::from_str(&source.replace("anyhow='=1.0.100'", change))
                .map_err(|e| e.to_string())?;
            assert!(!manifest_eligible(&changed), "{change}");
        }
        for suffix in [
            "[lib]\nharness=false",
            "[lib]\ntest=false",
            "[patch.crates-io]\nanyhow={path='local'}",
            "[replace]\n'anyhow:1.0.100'={path='local'}",
            "[target.'cfg(unix)'.dependencies]\nfoo='1'",
        ] {
            let changed: toml::Value =
                toml::from_str(&format!("{source}{suffix}\n")).map_err(|e| e.to_string())?;
            assert!(!manifest_eligible(&changed), "{suffix}");
        }
        Ok(())
    }

    #[test]
    fn injected_config_and_environment_refusals() -> Result<(), String> {
        for source in [
            "[source.crates-io]\nreplace-with='fake'",
            "paths=['fake']",
            "[patch.crates-io]\nanyhow={path='fake'}",
            "[replace]\n'anyhow:1.0.100'={path='fake'}",
            "[env]\nCARGO_HOME='fake'",
            "[env]\nCARGO_REGISTRIES_TEST_INDEX={value='fake'}",
        ] {
            let value: toml::Value = toml::from_str(source).map_err(|e| e.to_string())?;
            assert!(!config_allowed(&value), "{source}");
        }
        let ordinary: toml::Value =
            toml::from_str("[build]\njobs=2\n[env]\nTMPDIR='target'").map_err(|e| e.to_string())?;
        assert!(config_allowed(&ordinary));
        for key in [
            "CARGO_SOURCE_CRATES_IO_REPLACE_WITH",
            "CARGO_REGISTRIES_FAKE_INDEX",
            "CARGO_REGISTRY_DEFAULT",
        ] {
            assert!(!environment_allowed(&BTreeMap::from([(
                key.into(),
                "fake".into()
            )])));
        }
        assert!(environment_allowed(&BTreeMap::from([
            ("CARGO_HOME".into(), "cache".into()),
            ("CARGO_BUILD_JOBS".into(), "2".into()),
            ("CARGO_TARGET_DIR".into(), "target".into())
        ])));
        Ok(())
    }

    #[derive(Clone)]
    struct HomeEnvironment {
        cargo_home: Option<std::ffi::OsString>,
        home: Option<PathBuf>,
    }

    impl home::env::Env for HomeEnvironment {
        fn home_dir(&self) -> Option<PathBuf> {
            self.home.clone()
        }

        fn current_dir(&self) -> std::io::Result<PathBuf> {
            Err(std::io::Error::other("snapshot must use the metadata cwd"))
        }

        fn var_os(&self, key: &str) -> Option<std::ffi::OsString> {
            (key == "CARGO_HOME")
                .then(|| self.cargo_home.clone())
                .flatten()
        }
    }

    #[test]
    fn assertion_snapshot_uses_cargo_home_fallback_without_home_environment() -> Result<(), String>
    {
        let root = std::env::temp_dir().join(format!(
            "ripr-assertion-home-fallback-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let fallback = root.join("owned-home");
        let cargo_home = fallback.join(".cargo");
        std::fs::create_dir_all(&cargo_home).map_err(|e| e.to_string())?;
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        let config = cargo_home.join("config.toml");
        for cargo_home_value in [None, Some(std::ffi::OsString::new())] {
            let home_env = HomeEnvironment {
                cargo_home: cargo_home_value.clone(),
                home: Some(fallback.clone()),
            };
            let env = if cargo_home_value.is_some() {
                BTreeMap::from([("CARGO_HOME".into(), String::new())])
            } else {
                BTreeMap::new()
            };
            let read = || snapshot_with_environment(&root, &env, &home_env);
            let absent = read().ok_or("OS Cargo-home fallback must be discoverable")?;
            assert_eq!(
                absent.get("effective-home"),
                cargo_home.to_str().map(String::from).as_ref()
            );
            std::fs::write(&config, "[build]\njobs=1\n").map_err(|e| e.to_string())?;
            let configured = read().ok_or("ordinary fallback configuration must qualify")?;
            assert_ne!(configured, absent, "fallback config bytes participate");
            std::fs::write(&config, "[build]\njobs=2\n").map_err(|e| e.to_string())?;
            assert_ne!(
                read(),
                Some(configured.clone()),
                "fallback config edits invalidate"
            );
            std::fs::write(&config, "[source.crates-io]\nreplace-with='fake'\n")
                .map_err(|e| e.to_string())?;
            assert!(read().is_none(), "fallback source replacement must refuse");
            std::fs::write(&config, "[build\n").map_err(|e| e.to_string())?;
            assert!(read().is_none(), "malformed fallback config must refuse");
            std::fs::remove_file(&config).map_err(|e| e.to_string())?;
            assert_eq!(read(), Some(absent), "removing config restores identity");
            let source_override =
                BTreeMap::from([("CARGO_SOURCE_CRATES_IO_REPLACE_WITH".into(), "fake".into())]);
            assert!(snapshot_with_environment(&root, &source_override, &home_env).is_none());
        }
        let undiscoverable = HomeEnvironment {
            cargo_home: None,
            home: None,
        };
        assert!(snapshot_with_environment(&root, &BTreeMap::new(), &undiscoverable).is_none());
        std::fs::remove_dir_all(root).map_err(|e| e.to_string())
    }

    #[test]
    fn assertion_snapshot_resolves_relative_home_at_metadata_root() -> Result<(), String> {
        let root = std::env::temp_dir().join(format!(
            "ripr-assertion-home-relative-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("explicit-home")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("fallback-home/.cargo")).map_err(|e| e.to_string())?;
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        for (cargo_home, home, expected) in [
            (Some("explicit-home"), None, root.join("explicit-home")),
            (
                None,
                Some("fallback-home"),
                root.join("fallback-home/.cargo"),
            ),
        ] {
            let home_env = HomeEnvironment {
                cargo_home: cargo_home.map(std::ffi::OsString::from),
                home: home.map(PathBuf::from),
            };
            let env = cargo_home
                .map(|value| BTreeMap::from([("CARGO_HOME".into(), value.into())]))
                .unwrap_or_default();
            let before = snapshot_with_environment(&root, &env, &home_env)
                .ok_or("relative Cargo-home snapshot")?;
            assert_eq!(
                before.get("effective-home"),
                expected.to_str().map(String::from).as_ref()
            );
            std::fs::write(expected.join("config.toml"), "[build]\njobs=1\n")
                .map_err(|e| e.to_string())?;
            let configured = snapshot_with_environment(&root, &env, &home_env)
                .ok_or("relative Cargo-home configuration")?;
            assert_ne!(before, configured, "relative config binds at metadata root");
        }
        std::fs::remove_dir_all(root).map_err(|e| e.to_string())
    }

    #[test]
    fn flag_identity_changes_are_bound_without_flag_interpretation() {
        let empty = BTreeMap::new();
        for key in ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"] {
            let first = BTreeMap::from([(key.into(), "--cfg harmless_a".into())]);
            let second = BTreeMap::from([(key.into(), "--cfg harmless_b".into())]);
            let identity = environment_identity_inputs(&first);
            assert!(identity.contains_key(&format!("env:{key}")));
            assert_ne!(identity, environment_identity_inputs(&empty));
            assert_ne!(identity, environment_identity_inputs(&second));
            // Hash binding is not an approval or interpretation of the flags.
            assert!(environment_allowed(&first));
        }
    }

    #[test]
    fn canonical_lock_requires_unique_checksum_identity() {
        let source = format!(
            "version=4\n[[package]]\nname='anyhow'\nversion='1.0.100'\nsource='{SOURCE}'\nchecksum='{CHECKSUM}'\n"
        );
        assert!(valid_lock(source.as_bytes()));
        assert!(!valid_lock(source.replace(CHECKSUM, "wrong").as_bytes()));
        assert!(!valid_lock(
            source
                .replace(SOURCE, "registry+https://fake.invalid/index")
                .as_bytes()
        ));
        assert!(!valid_lock(source.replace("1.0.100", "1.0.99").as_bytes()));
        assert!(!valid_lock(
            format!("{source}{}", source.replace("version=4\n", "")).as_bytes()
        ));
    }

    #[test]
    fn resolved_regular_edge_and_library_controls() -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!(
            "ripr-anyhow-identity-test-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root)?;
        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            std::fs::write(root.join("Cargo.toml"), "")?;
            std::fs::write(root.join("lib.rs"), "")?;
            let root = root.canonicalize()?;
            let id = "registry+https://github.com/rust-lang/crates.io-index#anyhow@1.0.100";
            let metadata = serde_json::json!({
                "packages": [
                    {"id":"owner", "manifest_path":root.join("Cargo.toml"), "dependencies":[{"name":"anyhow", "source":SOURCE, "optional":false,"kind":null,"rename":null,"target":null}],
                    "targets":[{"kind":["lib"],"test":true,"src_path":root.join("lib.rs")}]},
                    {"id":id,"name":"anyhow","version":"1.0.100","source":SOURCE}
                ],
                "resolve":{"nodes":[{"id":"owner","deps":[{"name":"anyhow","pkg":id,"dep_kinds":[{"kind":null,"target":null}]}]}]}
            });
            assert!(resolved_library(&metadata, &root).is_some());
            for (pointer, replacement) in [
                (
                    "/packages/0/dependencies/0/optional",
                    serde_json::json!(true),
                ),
                (
                    "/packages/0/dependencies/0/rename",
                    serde_json::json!("other"),
                ),
                ("/packages/0/dependencies/0/kind", serde_json::json!("dev")),
                (
                    "/packages/0/dependencies/0/target",
                    serde_json::json!("cfg(unix)"),
                ),
                ("/packages/0/targets/0/test", serde_json::json!(false)),
                ("/packages/1/source", serde_json::json!("path+file:///fake")),
                ("/resolve/nodes/0/deps/0/pkg", serde_json::json!("other")),
                (
                    "/resolve/nodes/0/deps/0/dep_kinds/0/kind",
                    serde_json::json!("dev"),
                ),
            ] {
                let mut changed = metadata.clone();
                let value = changed
                    .pointer_mut(pointer)
                    .ok_or("missing injected pointer")?;
                *value = replacement;
                assert!(resolved_library(&changed, &root).is_none(), "{pointer}");
            }
            Ok(())
        })();
        std::fs::remove_dir_all(root)?;
        result
    }
}
