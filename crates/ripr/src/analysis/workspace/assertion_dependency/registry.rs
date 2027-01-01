//! Resolved registry-edge receipts for audited external semantics.

use super::{
    MetadataProbeFailure, SOURCE, digest, metadata_probe_answer, parse, platform_metadata_probe,
    read_optional, resolved_input, snapshot, workspace_metadata_probe,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// serde_json releases whose `json!` expansion is audited for the closed
/// literal grammar (RIPR-SPEC-0197): `src/macros.rs` is byte-identical across
/// them. Each version is bound to its crates.io checksum.
const AUDITED_JSON_RELEASES: &[(&str, &str)] = &[
    (
        "1.0.151",
        "c841b55ecdae098c80dcae9cf767f6f8a0c2cdb3416bbef72181df4d0fe73f14",
    ),
    (
        "1.0.154",
        "e7e9cc8b1b85264074fbcc02a88680c4096b1e47df8f739dceb03bf482f04bd6",
    ),
    (
        "1.0.157",
        "debc07d7854b58dfc9e9b75c1ed833dbc8fa7e5a1458fc0c7e33d217567eb9cc",
    ),
];

/// An audited registry implementation under ordinary Cargo/cache integrity
/// assumptions. The resolved dependency edge, not its spelling in a lockfile,
/// binds each importing file's package to this implementation.
#[derive(Clone, Debug)]
pub(crate) struct RegistryIdentity {
    crate_name: &'static str,
    input_snapshot: BTreeMap<String, String>,
    metadata: serde_json::Value,
    package_id: String,
    manifest_digests: BTreeMap<PathBuf, String>,
    /// Each metadata package's `manifest_path`, canonicalized once when the
    /// identity is built, in `packages` order. `admits_manifest` used to
    /// canonicalize every package path on every call; on a workspace whose
    /// metadata lists hundreds of registry packages that made each per-file
    /// question hundreds of syscalls (#14116).
    canonical_manifest_paths: Vec<Option<PathBuf>>,
    proptest_target_configs: BTreeMap<PathBuf, String>,
    /// Workspace manifests whose edge to the crate the lockfile proves, when
    /// Cargo had no resolved graph to offer. `None` reads the graph.
    lock_edges: Option<BTreeSet<PathBuf>>,
    pub(crate) validation_digest: String,
}

pub(crate) type LiteralJsonIdentity = RegistryIdentity;

const PROPTEST_CHECKSUM: &str = "4b45fcc2344c680f5025fe57779faef368840d0bd1f42f216291f0dc4ace4744";
const BOLERO_CHECKSUM: &str = "327b100d52fa36bfa0008774e7ccfd6cce310fb9fcd7d05e90b0ef03a87dfa0a";

pub(crate) fn eligible_proptest_root(root: &Path) -> bool {
    if !eligible_root(root, "proptest") {
        return false;
    }
    // Cheap refusal keeps unaudited/default-newer proptest users off the
    // full metadata path. A lockfile only selects a candidate for proof.
    let Some(packages) = locked_packages(root, "proptest") else {
        return false;
    };
    let [package] = packages.as_slice() else {
        return false;
    };
    package.get("version").and_then(toml::Value::as_str) == Some("1.11.0")
        && package.get("source").and_then(toml::Value::as_str) == Some(SOURCE)
        && package.get("checksum").and_then(toml::Value::as_str) == Some(PROPTEST_CHECKSUM)
}

/// The `[[package]]` entries named `name` in the nearest `Cargo.lock` at or
/// above `root`. `None` is no readable lockfile; an empty list is a lockfile
/// that does not lock the crate. This is the one lockfile reader of the audited
/// registry profiles.
fn locked_packages(root: &Path, name: &str) -> Option<Vec<toml::Value>> {
    static LAST_LOCKFILE: LastLockfile = LastLockfile::new();
    locked_packages_with(&LAST_LOCKFILE, root, name)
}

fn locked_packages_with(last: &LastLockfile, root: &Path, name: &str) -> Option<Vec<toml::Value>> {
    let bytes = root
        .ancestors()
        .map(|directory| directory.join("Cargo.lock"))
        .find(|path| crate::analysis::committed_source::is_file_at(path))
        .and_then(|path| read_optional(&path).flatten())?;
    let lock = last.parsed(bytes);
    let packages = lock.as_ref().as_ref()?.get("package")?.as_array()?;
    Some(
        packages
            .iter()
            .filter(|package| package.get("name").and_then(toml::Value::as_str) == Some(name))
            .cloned()
            .collect(),
    )
}

/// The lockfile parsed last, under its exact bytes (#11613). A check asks
/// about each directory and crate name of a workspace, and parsed the same
/// lockfile, half a megabyte in zed, for every one. The file is still read
/// for each question, so an edited lockfile never gets the old answer.
struct LastLockfile(Mutex<Option<ParsedLockfile>>);

struct ParsedLockfile {
    bytes: Vec<u8>,
    /// `None` when the bytes are no TOML document.
    lock: Arc<Option<toml::Value>>,
}

impl LastLockfile {
    const fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn parsed(&self, bytes: Vec<u8>) -> Arc<Option<toml::Value>> {
        // Held over the parse, which waits for no other lock: the workers of
        // one check ask together, and one parse then answers all of them.
        let mut last = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(parsed) = last.as_ref()
            && parsed.bytes == bytes
        {
            return Arc::clone(&parsed.lock);
        }
        #[cfg(test)]
        LOCKFILE_PARSES.with(|count| count.set(count.get() + 1));
        let lock = Arc::new(parse(&bytes));
        *last = Some(ParsedLockfile {
            bytes,
            lock: Arc::clone(&lock),
        });
        lock
    }
}

#[cfg(test)]
thread_local! {
    /// How many lockfiles this thread parsed.
    static LOCKFILE_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// RIPR-SPEC-0369: whether the lockfile locks `name` exactly once, from the
/// crates.io registry, at one of the `audited` versions. An unlocked, repeated,
/// path, git, other-registry or unaudited-version package is not audited.
#[cfg(test)]
pub(crate) fn locked_at_audited_version(root: &Path, name: &str, audited: &[&str]) -> bool {
    locked_audited_version(root, name, audited).is_some()
}

/// The audited version [`locked_at_audited_version`] admits, so a caller can
/// also judge it against the manifest requirements (#16334).
pub(crate) fn locked_audited_version(root: &Path, name: &str, audited: &[&str]) -> Option<String> {
    let packages = locked_packages(root, name)?;
    let [package] = packages.as_slice() else {
        return None;
    };
    if package.get("source").and_then(toml::Value::as_str) != Some(SOURCE) {
        return None;
    }
    package
        .get("version")
        .and_then(toml::Value::as_str)
        .filter(|version| audited.contains(version))
        .map(str::to_string)
}

/// Every locked version of `name`, when each of them comes from the crates.io
/// registry and is one of the `audited` versions (#23214). A workspace that
/// locks two majors side by side is judged by both.
pub(crate) fn locked_audited_versions(root: &Path, name: &str, audited: &[&str]) -> Vec<String> {
    locked_packages(root, name)
        .unwrap_or_default()
        .iter()
        .map(|package| {
            let text = |key| package.get(key).and_then(toml::Value::as_str);
            (text("source") == Some(SOURCE))
                .then(|| text("version"))
                .flatten()
                .filter(|version| audited.contains(version))
                .map(str::to_string)
        })
        .collect::<Option<_>>()
        .unwrap_or_default()
}

/// The function macro, Just strategy and assertion failure path audited in
/// proptest 1.11.0. Cargo/cache integrity has the same instrument assumptions
/// as the other registry receipts; a matching spelling is never authority.
#[cfg(test)]
pub(crate) fn verified_proptest_identity(root: &Path) -> Option<RegistryIdentity> {
    verified_proptest_identity_result(root).ok().flatten()
}

/// `Ok(None)` is a refused admission premise, not a failed metadata command.
/// `Err` retains only the operational failure observed during this verification.
/// No error grants provider, target, execution or assertion authority.
pub(crate) fn verified_proptest_identity_result(
    root: &Path,
) -> Result<Option<RegistryIdentity>, MetadataProbeFailure> {
    if !eligible_proptest_root(root) || !proptest_configuration_allowed(root) {
        return Ok(None);
    }
    let Some(mut identity) =
        verified_registry_identity_result(root, "proptest", "1.11.0", PROPTEST_CHECKSUM)?
    else {
        return Ok(None);
    };
    Ok((|| {
        let configurations = proptest_target_configurations(root, &identity.metadata)?;
        if !proptest_configuration_allowed(root)
            || snapshot(root).as_ref() != Some(&identity.input_snapshot)
            || proptest_target_configurations(root, &identity.metadata).as_ref()
                != Some(&configurations)
        {
            return None;
        }
        // Preserve the existing target/configuration receipt exactly.
        identity.validation_digest =
            digest(&serde_json::to_vec(&(&identity.validation_digest, &configurations)).ok()?);
        identity.proptest_target_configs = configurations;
        Some(identity)
    })())
}

pub(crate) fn eligible_bolero_root(root: &Path) -> bool {
    if !eligible_root(root, "bolero") {
        return false;
    }
    let Some(packages) = locked_packages(root, "bolero") else {
        return false;
    };
    let [package] = packages.as_slice() else {
        return false;
    };
    package.get("version").and_then(toml::Value::as_str) == Some("0.13.7")
        && package.get("source").and_then(toml::Value::as_str) == Some(SOURCE)
        && package.get("checksum").and_then(toml::Value::as_str) == Some(BOLERO_CHECKSUM)
}

#[cfg(test)]
pub(crate) fn verified_bolero_identity(root: &Path) -> Option<RegistryIdentity> {
    verified_bolero_identity_result(root).ok().flatten()
}

pub(crate) fn verified_bolero_identity_result(
    root: &Path,
) -> Result<Option<RegistryIdentity>, MetadataProbeFailure> {
    if !eligible_bolero_root(root) {
        return Ok(None);
    }
    verified_registry_identity_result(root, "bolero", "0.13.7", BOLERO_CHECKSUM)
}

fn proptest_target_configurations(
    root: &Path,
    metadata: &serde_json::Value,
) -> Option<BTreeMap<PathBuf, String>> {
    let root = root.canonicalize().ok()?;
    let mut configurations = BTreeMap::new();
    for package in metadata.get("packages")?.as_array()? {
        let manifest = resolved_input(Path::new(package.get("manifest_path")?.as_str()?))?;
        if !manifest.starts_with(&root) {
            continue;
        }
        for target in package.get("targets")?.as_array()? {
            if !target
                .get("kind")?
                .as_array()?
                .iter()
                .any(|kind| matches!(kind.as_str(), Some("lib" | "test")))
            {
                continue;
            }
            let source = resolved_input(Path::new(target.get("src_path")?.as_str()?))?;
            let directory = source.parent()?;
            if !directory.starts_with(&root) || !proptest_configuration_allowed(directory) {
                return None;
            }
            configurations.insert(
                directory.to_path_buf(),
                super::config_snapshot_identity(directory)?,
            );
        }
    }
    Some(configurations)
}

/// Function-form proptest! contextualizes even an explicit Config, so an
/// environment override can make a default property execute zero cases.
/// The initial profile accepts no PROPTEST_* override, including Cargo [env].
/// Absence is checked before/after resolution and again at file admission.
fn proptest_configuration_allowed(root: &Path) -> bool {
    let is_property = |name: &std::ffi::OsStr| {
        let bytes = if cfg!(windows) {
            name.as_encoded_bytes().to_ascii_uppercase()
        } else {
            name.as_encoded_bytes().to_vec()
        };
        bytes.starts_with(b"PROPTEST_")
    };
    if std::env::vars_os().any(|(name, _)| is_property(&name)) {
        return false;
    }
    let Ok(root) = root.canonicalize() else {
        return false;
    };
    let Ok(home) = home::env::cargo_home_with_cwd_env(&home::env::OS_ENV, &root) else {
        return false;
    };
    let home = if home.is_absolute() {
        home
    } else {
        root.join(home)
    };
    let mut configs = vec![home.join("config"), home.join("config.toml")];
    for directory in root.ancestors() {
        configs.extend([
            directory.join(".cargo/config"),
            directory.join(".cargo/config.toml"),
        ]);
    }
    configs.iter().all(|path| match read_optional(path) {
        Some(None) => true,
        Some(Some(bytes)) => parse(&bytes).is_some_and(|value| {
            value.get("env").is_none_or(|env| {
                env.as_table().is_some_and(|table| {
                    table
                        .keys()
                        .all(|name| !is_property(std::ffi::OsStr::new(name)))
                })
            })
        }),
        None => false,
    })
}

impl RegistryIdentity {
    /// The empty-String profile depends on the consumer's standard crate
    /// names as well as the provider identity: provider macro expansions use
    /// `extern crate alloc` and `::core`. Reuse the resolved consumer metadata;
    /// a canonical proptest edge cannot authorize a substituted standard root.
    pub(crate) fn proptest_standard_crates_unshadowed(&self, root: &Path, file: &Path) -> bool {
        let Some(file) = resolved_input(&root.join(file)) else {
            return false;
        };
        let Some(packages) = self
            .metadata
            .get("packages")
            .and_then(serde_json::Value::as_array)
        else {
            return false;
        };
        let owners = packages
            .iter()
            .filter(|package| {
                package
                    .get("targets")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|targets| {
                        targets.iter().any(|target| {
                            target
                                .get("src_path")
                                .and_then(serde_json::Value::as_str)
                                .and_then(|path| resolved_input(Path::new(path)))
                                .as_ref()
                                == Some(&file)
                        })
                    })
            })
            .collect::<Vec<_>>();
        let [owner] = owners.as_slice() else {
            return false;
        };
        let ordinary_name = |name: &serde_json::Value| {
            name.as_str().is_some_and(|name| {
                !matches!(name.replace('-', "_").as_str(), "std" | "core" | "alloc")
            })
        };
        // Declarations catch renamed, optional and inactive dependencies;
        // resolved edge names additionally catch a dependency's [lib] name.
        if !owner
            .get("dependencies")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|dependencies| {
                dependencies.iter().all(|dependency| {
                    dependency
                        .get("rename")
                        .filter(|rename| !rename.is_null())
                        .or_else(|| dependency.get("name"))
                        .is_some_and(ordinary_name)
                })
            })
            || !owner
                .get("targets")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|targets| {
                    // An integration test also receives its own package's library as
                    // an extern crate, even though it is absent from resolve.deps.
                    targets
                        .iter()
                        .all(|target| target.get("name").is_some_and(ordinary_name))
                })
        {
            return false;
        }
        let Some(owner_id) = owner.get("id").and_then(serde_json::Value::as_str) else {
            return false;
        };
        let Some(nodes) = self
            .metadata
            .pointer("/resolve/nodes")
            .and_then(serde_json::Value::as_array)
        else {
            return false;
        };
        let nodes = nodes
            .iter()
            .filter(|node| node.get("id").and_then(serde_json::Value::as_str) == Some(owner_id))
            .collect::<Vec<_>>();
        let [node] = nodes.as_slice() else {
            return false;
        };
        node.get("deps")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|edges| {
                edges
                    .iter()
                    .all(|edge| edge.get("name").is_some_and(ordinary_name))
            })
    }

    /// This first property profile covers a real lib/test target root, not a
    /// file that merely looks like a test or a configured harness subject.
    pub(crate) fn admits_proptest_target(&self, root: &Path, file: &Path) -> bool {
        if self.crate_name != "proptest"
            || snapshot(root).as_ref() != Some(&self.input_snapshot)
            || !self.admits_file(root, file)
        {
            return false;
        }
        let default_features = [
            "default",
            "std",
            "fork",
            "timeout",
            "bit-set",
            "regex-syntax",
            "rusty-fork",
            "tempfile",
        ];
        if !self
            .metadata
            .pointer("/resolve/nodes")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|nodes| {
                nodes
                    .iter()
                    .find(|node| {
                        node.get("id").and_then(serde_json::Value::as_str)
                            == Some(self.package_id.as_str())
                    })
                    .and_then(|node| node.get("features"))
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|features| {
                        features
                            .iter()
                            .any(|feature| feature.as_str() == Some("std"))
                            && features.iter().all(|feature| {
                                feature
                                    .as_str()
                                    .is_some_and(|name| default_features.contains(&name))
                            })
                    })
            })
        {
            return false;
        }
        let Some(file) = resolved_input(&root.join(file)) else {
            return false;
        };
        let Some(directory) = file.parent() else {
            return false;
        };
        let Some(expected_config) = self.proptest_target_configs.get(directory) else {
            return false;
        };
        if !proptest_configuration_allowed(directory)
            || super::config_snapshot_identity(directory).as_ref() != Some(expected_config)
        {
            return false;
        }
        let Some(packages) = self
            .metadata
            .get("packages")
            .and_then(serde_json::Value::as_array)
        else {
            return false;
        };
        packages.iter().any(|package| {
            let Some(manifest) = package
                .get("manifest_path")
                .and_then(serde_json::Value::as_str)
            else {
                return false;
            };
            let Some(manifest_path) = resolved_input(Path::new(manifest)) else {
                return false;
            };
            if !self.admits_manifest(&manifest_path)
                || package
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|name| name.replace('-', "_") == "proptest")
            {
                return false;
            }
            // Only the audited default feature declaration. A renamed,
            // optional or conditional dependency has already failed the
            // shared resolved-edge check.
            if !package
                .get("dependencies")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|dependencies| {
                    dependencies
                        .iter()
                        .filter(|dependency| {
                            dependency.get("name").and_then(serde_json::Value::as_str)
                                == Some("proptest")
                        })
                        .all(|dependency| {
                            dependency
                                .get("uses_default_features")
                                .and_then(serde_json::Value::as_bool)
                                == Some(true)
                                && dependency
                                    .get("features")
                                    .and_then(serde_json::Value::as_array)
                                    .is_some_and(Vec::is_empty)
                        })
                })
            {
                return false;
            }
            let Some(bytes) = read_optional(Path::new(manifest)).flatten() else {
                return false;
            };
            let Some(manifest_value) = parse(&bytes) else {
                return false;
            };
            // A custom libtest replacement or conditionally supplied target is
            // outside the profile even when metadata says test=true.
            let standard_target = |target: &toml::Value| {
                ["harness", "test"].iter().all(|key| {
                    target
                        .get(key)
                        .is_none_or(|value| value.as_bool() == Some(true))
                })
            };
            if manifest_value.get("target").is_some()
                || manifest_value
                    .get("lib")
                    .is_some_and(|target| !standard_target(target))
                || manifest_value.get("test").is_some_and(|tests| {
                    !tests
                        .as_array()
                        .is_some_and(|tests| tests.iter().all(standard_target))
                })
            {
                return false;
            }
            package
                .get("targets")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|targets| {
                    targets.iter().any(|target| {
                        target
                            .get("src_path")
                            .and_then(serde_json::Value::as_str)
                            .and_then(|path| resolved_input(Path::new(path)))
                            .as_ref()
                            == Some(&file)
                            && target.get("test").and_then(serde_json::Value::as_bool) == Some(true)
                            && target.get("name").and_then(serde_json::Value::as_str)
                                != Some("proptest")
                            && target
                                .get("edition")
                                .and_then(serde_json::Value::as_str)
                                .is_some_and(|edition| matches!(edition, "2018" | "2021" | "2024"))
                            && target
                                .get("kind")
                                .and_then(serde_json::Value::as_array)
                                .is_some_and(|kinds| {
                                    kinds.len() == 1
                                        && kinds.iter().all(|kind| {
                                            matches!(kind.as_str(), Some("lib" | "test"))
                                        })
                                })
                            && target.get("required-features").is_none_or(|features| {
                                features.as_array().is_some_and(Vec::is_empty)
                            })
                    })
                })
        })
    }

    pub(crate) fn admits_bolero_target(&self, root: &Path, file: &Path) -> bool {
        self.crate_name == "bolero"
            && snapshot(root).as_ref() == Some(&self.input_snapshot)
            && self.admits_file(root, file)
    }

    pub(crate) fn snapshot_matches(&self, root: &Path) -> bool {
        snapshot(root).as_ref() == Some(&self.input_snapshot)
    }

    pub(crate) fn admits_file(&self, root: &Path, file: &Path) -> bool {
        let file = root.join(file);
        let Some(owner_manifest) = file
            .parent()
            .and_then(|parent| {
                parent
                    .ancestors()
                    .take_while(|dir| dir.starts_with(root))
                    .map(|dir| dir.join("Cargo.toml"))
                    .find(|path| crate::analysis::committed_source::is_file_at(path))
            })
            .and_then(|path| resolved_input(&path))
        else {
            return false;
        };
        self.manifest_digests
            .get(&owner_manifest)
            .is_some_and(|expected| {
                read_optional(&owner_manifest)
                    .flatten()
                    .is_some_and(|bytes| digest(&bytes) == *expected)
            })
            && self.admits_manifest(&owner_manifest)
    }

    fn admits_manifest(&self, manifest: &Path) -> bool {
        let Some(packages) = self
            .metadata
            .get("packages")
            .and_then(serde_json::Value::as_array)
        else {
            return false;
        };
        let owners: Vec<_> = packages
            .iter()
            .zip(&self.canonical_manifest_paths)
            .filter(|(_, path)| path.as_deref() == Some(manifest))
            .map(|(package, _)| package)
            .collect();
        let [owner] = owners.as_slice() else {
            return false;
        };
        let Some(deps) = owner
            .get("dependencies")
            .and_then(serde_json::Value::as_array)
        else {
            return false;
        };
        let deps: Vec<_> = deps
            .iter()
            .filter(|d| d.get("name").and_then(serde_json::Value::as_str) == Some(self.crate_name))
            .collect();
        // Normal and dev declarations may share one canonical package edge.
        // Every declaration and every edge-kind must agree; build, renamed,
        // conditional, optional and duplicate contexts remain unsupported.
        if deps.is_empty()
            || deps.len() > 2
            || deps.iter().any(|dep| {
                dep.get("source").and_then(serde_json::Value::as_str) != Some(SOURCE)
                    || dep.get("optional").and_then(serde_json::Value::as_bool) != Some(false)
                    || !dep.get("rename").is_some_and(serde_json::Value::is_null)
                    || !dep.get("target").is_some_and(serde_json::Value::is_null)
                    || !dep
                        .get("kind")
                        .is_some_and(|k| k.is_null() || k.as_str() == Some("dev"))
            })
        {
            return false;
        }
        let contexts: std::collections::BTreeSet<_> = deps
            .iter()
            .map(|dep| dep.get("kind").and_then(serde_json::Value::as_str))
            .collect();
        if contexts.len() != deps.len() {
            return false;
        }
        if let Some(settled) = &self.lock_edges {
            return settled.contains(manifest);
        }
        let Some(nodes) = self
            .metadata
            .pointer("/resolve/nodes")
            .and_then(serde_json::Value::as_array)
        else {
            return false;
        };
        let Some(owner_id) = owner.get("id").and_then(serde_json::Value::as_str) else {
            return false;
        };
        let Some(node) = nodes
            .iter()
            .find(|node| node.get("id").and_then(serde_json::Value::as_str) == Some(owner_id))
        else {
            return false;
        };
        let Some(edges) = node.get("deps").and_then(serde_json::Value::as_array) else {
            return false;
        };
        let edges: Vec<_> = edges
            .iter()
            .filter(|d| d.get("name").and_then(serde_json::Value::as_str) == Some(self.crate_name))
            .collect();
        let [edge] = edges.as_slice() else {
            return false;
        };
        edge.get("pkg").and_then(serde_json::Value::as_str) == Some(self.package_id.as_str())
            && edge
                .get("dep_kinds")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|kinds| {
                    kinds.len() == contexts.len()
                        && kinds.iter().all(|kind| {
                            kind.get("kind")
                                .is_some_and(|k| k.is_null() || k.as_str() == Some("dev"))
                                && kind.get("target").is_some_and(serde_json::Value::is_null)
                        })
                        && kinds
                            .iter()
                            .map(|kind| kind.get("kind").and_then(serde_json::Value::as_str))
                            .collect::<std::collections::BTreeSet<_>>()
                            == contexts
                })
    }
}

/// Cheap refusal before the metadata process: the analysis root declares
/// serde_json itself or through its workspace dependency table, or (#14116) a
/// workspace member the root manifest names declares it directly. Naming a
/// dependency table grants nothing; the resolved edge of the importing file's
/// own package stays the authority.
pub(crate) fn eligible_json_root(root: &Path) -> bool {
    let Some(bytes) = read_optional(&root.join("Cargo.toml")).flatten() else {
        return false;
    };
    match json_root_declaration(&bytes) {
        JsonRootDeclaration::Declared => true,
        JsonRootDeclaration::Members(members) => {
            json_member_declares(&json_member_manifests(root, &members))
        }
    }
}

/// What the root manifest alone settles for [`eligible_json_root`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum JsonRootDeclaration {
    /// The root names serde_json in a dependency table of its own.
    Declared,
    /// The root does not; these are its supported `workspace.members` entries
    /// as written. Empty for no workspace, or a manifest that does not parse.
    Members(Vec<String>),
}

/// Distinct member directories one eligibility query may read a manifest
/// from. A larger workspace keeps the refusal rather than a partial reading.
pub(super) const JSON_MEMBER_BUDGET: usize = 256;

/// Directory entries one `prefix/*` member entry may list while looking for
/// member directories. Plain files are listed but not charged as members.
const JSON_MEMBER_SCAN_BUDGET: usize = 4096;

/// Pure manifest parse behind [`eligible_json_root`]; callers own the read.
pub(super) fn json_root_declaration(bytes: &[u8]) -> JsonRootDeclaration {
    if eligible_manifest_bytes(bytes, "serde_json") {
        return JsonRootDeclaration::Declared;
    }
    let members = parse(bytes)
        .as_ref()
        .and_then(|manifest| manifest.get("workspace"))
        .and_then(|workspace| workspace.get("members"))
        .and_then(toml::Value::as_array)
        .map(|members| {
            members
                .iter()
                .filter_map(toml::Value::as_str)
                .filter(|member| supported_member_entry(member))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    JsonRootDeclaration::Members(members)
}

/// A member entry the prefilter reads: `/`-separated plain components under
/// the root, optionally ending in one `*` component (`crates/*`). Any other
/// glob, `.` or `..` anywhere, an empty component or an absolute path is left
/// unread.
fn supported_member_entry(member: &str) -> bool {
    let literal = member.strip_suffix("/*").unwrap_or(member);
    // `Path::components` drops interior `.` and repeated separators, so the
    // written segments are checked first.
    literal
        .split('/')
        .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
        && !literal.contains(['*', '?', '[', ']', '{', '}'])
        && Path::new(literal)
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
}

/// Current bytes of each present member manifest, in a stable order. Entries
/// that name the same directory are read once. `None` is an unreadable member
/// directory or manifest, more than [`JSON_MEMBER_BUDGET`] member directories,
/// or a `prefix/*` listing over [`JSON_MEMBER_SCAN_BUDGET`] entries.
pub(super) fn json_member_manifests(root: &Path, members: &[String]) -> Option<Vec<Vec<u8>>> {
    let mut directories = std::collections::BTreeSet::new();
    for member in members {
        let Some(parent) = member.strip_suffix("/*") else {
            directories.insert(root.join(member));
            continue;
        };
        let entries = match crate::analysis::committed_source::read_dir_at(&root.join(parent)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        for (listed, entry) in entries.enumerate() {
            if listed >= JSON_MEMBER_SCAN_BUDGET {
                return None;
            }
            let path = entry.ok()?.path();
            if crate::analysis::committed_source::is_dir_at(&path) {
                directories.insert(path);
            }
        }
    }
    if directories.len() > JSON_MEMBER_BUDGET {
        return None;
    }
    let mut manifests = Vec::new();
    for directory in directories {
        if let Some(bytes) = read_optional(&directory.join("Cargo.toml"))? {
            manifests.push(bytes);
        }
    }
    Some(manifests)
}

/// Whether one of the member manifests read by [`json_member_manifests`]
/// names serde_json in its own normal or dev dependency table.
pub(super) fn json_member_declares(manifests: &Option<Vec<Vec<u8>>>) -> bool {
    manifests.as_ref().is_some_and(|manifests| {
        manifests.iter().any(|bytes| {
            parse(bytes).is_some_and(|manifest| {
                ["dependencies", "dev-dependencies"].iter().any(|table| {
                    manifest
                        .get(table)
                        .and_then(|table| table.get("serde_json"))
                        .is_some()
                })
            })
        })
    })
}

fn eligible_root(root: &Path, crate_name: &str) -> bool {
    read_optional(&root.join("Cargo.toml"))
        .flatten()
        .is_some_and(|b| eligible_manifest_bytes(&b, crate_name))
}

fn eligible_manifest_bytes(bytes: &[u8], crate_name: &str) -> bool {
    parse(bytes).is_some_and(|manifest| {
        ["dependencies", "dev-dependencies", "workspace"]
            .iter()
            .any(|key| {
                let table = if *key == "workspace" {
                    manifest.get(key).and_then(|w| w.get("dependencies"))
                } else {
                    manifest.get(key)
                };
                table.and_then(|t| t.get(crate_name)).is_some()
            })
    })
}

pub(super) fn json_manifest_digests(
    metadata: &serde_json::Value,
    root: &Path,
) -> Option<BTreeMap<PathBuf, String>> {
    let mut digests = BTreeMap::new();
    for package in metadata.get("packages")?.as_array()? {
        let path = resolved_input(Path::new(package.get("manifest_path")?.as_str()?))?;
        if path.starts_with(root) {
            let bytes = read_optional(&path)??;
            digests.insert(path, digest(&bytes));
        }
    }
    Some(digests)
}

/// The canonical `manifest_path` of every metadata package, in order; `None`
/// for one that no longer resolves, which then matches no owner manifest.
fn canonical_manifest_paths(metadata: &serde_json::Value) -> Option<Vec<Option<PathBuf>>> {
    Some(
        metadata
            .get("packages")?
            .as_array()?
            .iter()
            .map(|package| {
                package
                    .get("manifest_path")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|path| resolved_input(Path::new(path)))
            })
            .collect(),
    )
}

pub(crate) fn verified_json_identity(root: &Path) -> Option<LiteralJsonIdentity> {
    // The lockfile only selects which audited release to prove; the resolved
    // metadata edge and checksum checks below remain the authority.
    let packages = locked_packages(root, "serde_json")?;
    let [package] = packages.as_slice() else {
        return None;
    };
    let locked = package.get("version").and_then(toml::Value::as_str)?;
    let (version, checksum) = AUDITED_JSON_RELEASES
        .iter()
        .find(|(version, _)| *version == locked)?;
    verified_registry_identity(root, "serde_json", version, checksum)
}

fn verified_registry_identity(
    root: &Path,
    crate_name: &'static str,
    version: &str,
    checksum: &str,
) -> Option<RegistryIdentity> {
    verified_registry_identity_result(root, crate_name, version, checksum)
        .ok()
        .flatten()
}

fn decode_registry_metadata(bytes: &[u8]) -> Result<serde_json::Value, MetadataProbeFailure> {
    serde_json::from_slice(bytes).map_err(|_error| MetadataProbeFailure::InvalidJson)
}

/// Workspace manifests whose own lockfile entry names `crate_name`, from
/// `--no-deps` metadata and the lockfile alone. Offline Cargo refuses the
/// resolved graph while any locked package is missing from disk, as in a fresh
/// clone or a CI job that only runs ripr.
///
/// The caller has established one locked `crate_name` at an audited version,
/// source and checksum, and refused every patch, replacement and alternate
/// source. A lock Cargo would have to change proves nothing about the version
/// it would then pick, so every member's declarations must already be locked:
/// each by name, and each crates.io requirement by a locked version it admits.
fn lock_proven_edges(
    metadata: &serde_json::Value,
    lock: &toml::Value,
    crate_name: &str,
) -> Option<BTreeSet<PathBuf>> {
    let text = |value: &serde_json::Value, key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    };
    let locked = lock.get("package")?.as_array()?;
    let field = |package: &toml::Value, key: &str| {
        package
            .get(key)
            .and_then(toml::Value::as_str)
            .map(str::to_string)
    };
    let mut settled = BTreeSet::new();
    for package in metadata.get("packages")?.as_array()? {
        let (name, version) = (text(package, "name")?, text(package, "version")?);
        let mut entries = locked.iter().filter(|entry| {
            field(entry, "name").as_ref() == Some(&name)
                && field(entry, "version").as_ref() == Some(&version)
                && entry.get("source").is_none()
        });
        let entry = entries.next()?;
        if entries.next().is_some() {
            return None;
        }
        // `name`, `name version` or `name version (source)`.
        let edges: BTreeSet<&str> = entry
            .get("dependencies")
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|edge| edge.as_str()?.split_whitespace().next())
            .collect();
        for dependency in package.get("dependencies")?.as_array()? {
            let wanted = text(dependency, "name")?;
            if !edges.contains(wanted.as_str()) {
                return None;
            }
            if text(dependency, "source").as_deref() != Some(SOURCE) {
                continue;
            }
            let requirement = semver::VersionReq::parse(&text(dependency, "req")?).ok()?;
            if !locked.iter().any(|entry| {
                field(entry, "name").as_ref() == Some(&wanted)
                    && field(entry, "source").as_deref() == Some(SOURCE)
                    && field(entry, "version")
                        .and_then(|version| semver::Version::parse(&version).ok())
                        .is_some_and(|version| requirement.matches(&version))
            }) {
                return None;
            }
        }
        if edges.contains(crate_name) {
            settled.insert(
                Path::new(&text(package, "manifest_path")?)
                    .canonicalize()
                    .ok()?,
            );
        }
    }
    Some(settled)
}

fn verified_registry_identity_result(
    root: &Path,
    crate_name: &'static str,
    version: &str,
    checksum: &str,
) -> Result<Option<RegistryIdentity>, MetadataProbeFailure> {
    // serde_json alone may be declared by a member of the analysis root.
    let eligible = if crate_name == "serde_json" {
        eligible_json_root(root)
    } else {
        eligible_root(root, crate_name)
    };
    if !eligible {
        return Ok(None);
    }
    let Ok(root) = root.canonicalize() else {
        return Ok(None);
    };
    let Some(before) = snapshot(&root) else {
        return Ok(None);
    };
    // `json!` needs the edge alone, which the lockfile can prove when Cargo
    // has no graph. The other providers read resolved features and targets.
    let mut from_lock = false;
    let mut platform = None;
    let bytes = if crate_name == "serde_json" {
        match platform_metadata_probe(&root, None) {
            Err(MetadataProbeFailure::UnsuccessfulExit(Some(_))) => {
                from_lock = true;
                workspace_metadata_probe(&root)?
            }
            settled => settled?,
        }
    } else {
        let answer = metadata_probe_answer(&root)?;
        platform = answer.platform;
        answer.bytes
    };
    let metadata = decode_registry_metadata(&bytes)?;
    // All existing identity checks still refuse admission. A refused provider
    // must not be redescribed as a missing dependency or failed Cargo process.
    let Some((package_id, manifest_digests, lock_edges)) = (|| {
        let workspace = Path::new(metadata.get("workspace_root")?.as_str()?)
            .canonicalize()
            .ok()?;
        if !root.starts_with(&workspace) {
            return None;
        }
        let lock = parse(&read_optional(&workspace.join("Cargo.lock"))??)?;
        let packages = lock.get("package")?.as_array()?;
        let found: Vec<_> = packages
            .iter()
            .filter(|p| p.get("name").and_then(toml::Value::as_str) == Some(crate_name))
            .collect();
        let [package] = found.as_slice() else {
            return None;
        };
        if package.get("version")?.as_str()? != version
            || package.get("source")?.as_str()? != SOURCE
            || package.get("checksum")?.as_str()? != checksum
        {
            return None;
        }
        if from_lock {
            let edges = lock_proven_edges(&metadata, &lock, crate_name)?;
            let package_id = format!("{SOURCE}#{crate_name}@{version}");
            return Some((
                package_id,
                json_manifest_digests(&metadata, &root)?,
                Some(edges),
            ));
        }
        let packages = metadata.get("packages")?.as_array()?;
        let found: Vec<_> = packages
            .iter()
            .filter(|p| p.get("name").and_then(serde_json::Value::as_str) == Some(crate_name))
            .collect();
        let [package] = found.as_slice() else {
            return None;
        };
        if package.get("version")?.as_str()? != version
            || package.get("source")?.as_str()? != SOURCE
        {
            return None;
        }
        let package_id = package.get("id")?.as_str()?.to_string();
        let manifest_digests = json_manifest_digests(&metadata, &root)?;
        Some((package_id, manifest_digests, None))
    })() else {
        return Ok(None);
    };
    // Preserve the existing confirming probe. This is not an added diagnostic
    // retry: either original probe may supply the observed operational failure.
    // It repeats the question that was answered, so one passing refusal cannot
    // make a full graph and a host-only graph disagree.
    let confirmed_bytes = if from_lock {
        workspace_metadata_probe(&root)?
    } else {
        platform_metadata_probe(&root, platform.as_deref())?
    };
    Ok((|| {
        if bytes != confirmed_bytes || manifest_digests != json_manifest_digests(&metadata, &root)?
        {
            return None;
        }
        let after = snapshot(&root)?;
        if before != after {
            return None;
        }
        let canonical_manifest_paths = canonical_manifest_paths(&metadata)?;
        Some(RegistryIdentity {
            crate_name,
            input_snapshot: after.clone(),
            canonical_manifest_paths,
            metadata,
            package_id,
            manifest_digests: manifest_digests.clone(),
            proptest_target_configs: BTreeMap::new(),
            lock_edges: lock_edges.clone(),
            validation_digest: digest(
                &serde_json::to_vec(&(
                    after,
                    manifest_digests,
                    digest(&bytes),
                    crate_name,
                    version,
                    checksum,
                ))
                .ok()?,
            ),
        })
    })())
}

#[cfg(test)]
mod metadata_diagnostic_tests;

#[cfg(test)]
mod lock_proof_tests;
