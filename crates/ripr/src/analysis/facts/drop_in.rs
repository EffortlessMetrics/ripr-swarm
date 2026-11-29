//! Manifest authority for drop-in assertion crates.
//!
//! `use pretty_assertions::assert_eq;` keeps the standard assertion's meaning
//! only when the `pretty_assertions` crate name resolves to the crates.io
//! package. Cargo can bind that name to any package: a dependency key with
//! `package = ..`, a `path`, `git` or `registry` source, or a `[patch]` /
//! `[replace]` entry. None of those leaves a trace in Rust source, so the
//! macro-binding scan asks this authority before it trusts the import.
//!
//! A file is verified only when the nearest `Cargo.toml` at or below the
//! analysis root declares the crate, every declaration is a plain registry
//! requirement (resolved through `[workspace.dependencies]` for
//! `workspace = true`), and no manifest or `.cargo/config` between the file
//! and the root can substitute it (RIPR-SPEC-0197). Anything unread,
//! unparsable or unexpected is unverified. Cargo configuration outside the
//! analysis root (`$CARGO_HOME`, directories above the root) is not read,
//! and a file compiled by a sibling package's target `path` is judged by its
//! nearest manifest.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const DEPENDENCY_TABLES: &[&str] = &[
    "dependencies",
    "dev-dependencies",
    "dev_dependencies",
    "build-dependencies",
    "build_dependencies",
];

/// Keys a plain registry requirement may carry. Any other key (`package`,
/// `path`, `git`, `registry`, `artifact`, ..) can change which package the
/// name resolves to, or is unknown, so it fails closed.
const PLAIN_KEYS: &[&str] = &[
    "version",
    "features",
    "default-features",
    "default_features",
    "optional",
    "public",
];

/// RIPR-SPEC-0369 audit table: `(source crate name, Cargo.lock package name,
/// audited versions)` for the verification-prelude crates whose published
/// export lists were read and found to hold no trusted assertion macro. The
/// trust is these exact versions, not the crate name. To audit a new release,
/// re-read the published crate's prelude exports (no macro named like a trusted
/// assertion), then append its exact version string here; the spec table is checked against
/// this const by `spec_audited_version_table_matches_the_code_authority`.
const AUDITED_PRELUDE_VERSIONS: &[(&str, &str, &[&str])] = &[
    ("creusot_std", "creusot-std", &["0.14.0"]),
    ("vstd", "vstd", &["0.0.0-2026-10-25-0158"]),
    ("prusti_contracts", "prusti-contracts", &["0.3.3"]),
    ("proptest", "proptest", &["1.12.0"]),
    ("rayon", "rayon", &["1.12.0"]),
];

/// RIPR-SPEC-0369 wrapper audit table: `(source crate name, Cargo.lock package
/// name, audited versions)` for crates whose pass-through wrapper macro was
/// read and found to place every caller token in an expression, pattern or
/// block fragment, so a mention in its arguments binds nothing outside the
/// call. tokio 1.54.1 `src/macros/select.rs`: `select!` captures `pat`,
/// `expr` and `block` fragments only, and the `mod __tokio_select_util` it
/// emits receives only the branch count. The trust is these exact versions:
/// to audit a new release, re-read that macro and append its version here and
/// in the spec table, which `spec_wrapper_version_table_matches_the_code_authority`
/// checks against this const.
const AUDITED_WRAPPER_VERSIONS: &[(&str, &str, &[&str])] = &[("tokio", "tokio", &["1.54.1"])];

/// #10357 logging audit table: `(source crate name, Cargo.lock package name,
/// audited versions)` for crates whose leveled logging macros (`trace!`,
/// `debug!`, `info!`, `warn!`, `error!`) were read in `src/macros.rs` and
/// found to expand to no `return`, `break`, `continue` or `?` of their own, so
/// a helper wrapper that calls one path-qualified (`tracing::info!(..)`)
/// still forwards its helper result. The trust is these exact versions: to
/// audit a new release, re-read those macros and the internal macros they
/// call, then append its version here.
const AUDITED_LOGGING_VERSIONS: &[(&str, &str, &[&str])] = &[
    ("tracing", "tracing", &["0.1.44"]),
    ("log", "log", &["0.4.29", "0.4.30", "0.4.34"]),
];

/// #10357 value-macro audit table: `(source crate name, Cargo.lock package
/// name, audited versions)` for crates whose value-building macro was read in
/// `src/macros.rs` and found to expand to no `return`, `break`, `continue` or
/// `?` of its own: anyhow's `anyhow!` (and the `__anyhow!` it shares arms
/// with) and serde_json's `json!` (with `json_internal!`,
/// `json_unexpected!` and `json_expect_expr_comma!`). A helper wrapper that
/// calls one path-qualified (`serde_json::json!(..)`) still forwards its
/// helper result. anyhow's `bail!` and `ensure!` return and are not covered.
/// The trust is these exact versions: to audit a new release, re-read those
/// macros, then append its version here.
const AUDITED_VALUE_MACRO_VERSIONS: &[(&str, &str, &[&str])] = &[
    ("anyhow", "anyhow", &["1.0.100", "1.0.102", "1.0.104"]),
    (
        "serde_json",
        "serde_json",
        &["1.0.150", "1.0.151", "1.0.154"],
    ),
];

/// The source crate names with an audit row, for the cross-check against the
/// trusted prelude globs in `syntax/owner_pin.rs`.
#[cfg(test)]
pub(crate) fn audited_prelude_crates() -> Vec<&'static str> {
    AUDITED_PRELUDE_VERSIONS
        .iter()
        .map(|(name, _, _)| *name)
        .collect()
}

/// Whether `krate` needs an audited locked version beyond the manifest proof,
/// and if so whether the lockfile has one. The lockfile is the nearest one
/// above the importing package's directory, so a nested workspace with its own
/// `Cargo.lock` is judged by that lock and never by an outer one.
fn audited_version_locked(directory: &Path, krate: &str) -> bool {
    AUDITED_PRELUDE_VERSIONS
        .iter()
        .chain(AUDITED_WRAPPER_VERSIONS)
        .chain(AUDITED_LOGGING_VERSIONS)
        .chain(AUDITED_VALUE_MACRO_VERSIONS)
        .find(|(name, _, _)| *name == krate)
        .is_none_or(|(_, lock_name, versions)| {
            crate::analysis::workspace::locked_at_audited_version(directory, lock_name, versions)
        })
}

type LiteralJsonMemo = Option<(
    String,
    Option<crate::analysis::workspace::LiteralJsonIdentity>,
)>;

/// The key a binding scan passes to its verification callback for a plain
/// `use alloc::<macro>;` import (#15263). It is not a crate name (it holds
/// `::`), so no manifest can claim it; [`DropInManifests::verified_root`]
/// answers it with the `alloc` declaration proof, which a glob or alias over
/// `alloc` (asking for plain `alloc`) does not receive.
pub(crate) const ALLOC_MACRO_IMPORT_ROOT: &str = "alloc::<macro import>";

/// Per-analysis cache of drop-in crate verdicts, keyed by the importing
/// file's directory. Clones share the cache.
#[derive(Clone, Debug, Default)]
pub(crate) struct DropInManifests {
    root: Option<PathBuf>,
    json_root_eligibility: Arc<crate::analysis::workspace::JsonRootEligibilityMemo>,
    json: Arc<Mutex<LiteralJsonMemo>>,
    json_verdicts: Arc<Mutex<BTreeMap<PathBuf, bool>>>,
    verdicts: Arc<Mutex<BTreeMap<(PathBuf, String), bool>>>,
    standard_roots: Arc<Mutex<BTreeMap<(PathBuf, String), bool>>>,
    #[cfg(test)]
    before_standard_lock: Arc<Mutex<Option<std::sync::mpsc::SyncSender<()>>>>,
}

impl DropInManifests {
    /// Whether two snapshots share the same cached manifest authority.
    pub(crate) fn same_authority(&self, other: &Self) -> bool {
        self.root == other.root
            && Arc::ptr_eq(&self.verdicts, &other.verdicts)
            && Arc::ptr_eq(&self.standard_roots, &other.standard_roots)
    }

    /// Run a short outer-memo operation only while both verdict tables are
    /// locked and unpoisoned. Never call a manifest scan inside this closure.
    pub(crate) fn with_healthy_verdict_caches<T>(&self, action: impl FnOnce() -> T) -> Option<T> {
        let _verdicts = self.verdicts.lock().ok()?;
        #[cfg(test)]
        if let Some(notify) = self
            .before_standard_lock
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
        {
            let _ = notify.send(());
        }
        let _standard_roots = self.standard_roots.lock().ok()?;
        Some(action())
    }

    #[cfg(test)]
    pub(crate) fn notify_before_standard_lock_for_test(
        &self,
        sender: std::sync::mpsc::SyncSender<()>,
    ) -> bool {
        if let Ok(mut slot) = self.before_standard_lock.lock() {
            *slot = Some(sender);
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    pub(crate) fn poison_verdict_cache_for_test(&self) {
        let _ = std::panic::catch_unwind(|| {
            let _guard = self.verdicts.lock().ok();
            std::panic::resume_unwind(Box::new("injected manifest-verdict poison"));
        });
        let _ = std::panic::catch_unwind(|| {
            let _guard = self.standard_roots.lock().ok();
            std::panic::resume_unwind(Box::new("injected standard-root poison"));
        });
    }

    #[cfg(test)]
    pub(crate) fn hold_and_poison_standard_root_for_test(
        &self,
        entered: std::sync::mpsc::SyncSender<()>,
        release: std::sync::mpsc::Receiver<()>,
    ) {
        let _guard = self.standard_roots.lock().ok();
        if entered.send(()).is_err() || release.recv().is_err() {
            return;
        }
        std::panic::resume_unwind(Box::new("injected concurrent standard-root poison"));
    }

    /// The workspace root the manifests are read under, `None` for an index
    /// assembled without one.
    pub(crate) fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub(crate) fn new(root: &Path) -> Self {
        Self {
            root: Some(root.to_path_buf()),
            json_root_eligibility: Arc::default(),
            json: Arc::default(),
            json_verdicts: Arc::default(),
            verdicts: Arc::default(),
            standard_roots: Arc::default(),
            #[cfg(test)]
            before_standard_lock: Arc::default(),
        }
    }

    /// Closed literal json! admission requires a fresh resolved registry edge
    /// and the same strict ambient/source-replacement snapshot as rule 7a.
    ///
    /// The verdict is kept per file for the life of this authority (one
    /// analysis), as [`Self::verified`] keeps drop-in verdicts. The binding
    /// scan asks once per macro call site, and recomputing the strict
    /// snapshot for each question made a check of ripr's own tree ten times
    /// slower (#16038).
    pub(crate) fn verified_literal_json(&self, file: &Path) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let key = root.join(file);
        if let Some(verdict) = self
            .json_verdicts
            .lock()
            .ok()
            .and_then(|verdicts| verdicts.get(&key).copied())
        {
            return verdict;
        }
        let verdict = self.verify_literal_json(root, file);
        if let Ok(mut verdicts) = self.json_verdicts.lock() {
            verdicts.insert(key, verdict);
        }
        verdict
    }

    fn verify_literal_json(&self, root: &Path, file: &Path) -> bool {
        if !self.json_root_eligibility.eligible(root) {
            return false;
        }
        let directory = root.join(file).parent().map(Path::to_path_buf);
        let Some(directory) = directory else {
            return false;
        };
        let Some(snapshot) = crate::analysis::workspace::config_snapshot_identity(root) else {
            return false;
        };
        let Ok(mut memo) = self.json.lock() else {
            return false;
        };
        if memo
            .as_ref()
            .is_none_or(|(previous, _)| *previous != snapshot)
        {
            let identity = crate::analysis::workspace::verified_json_identity(root);
            if crate::analysis::workspace::config_snapshot_identity(root).as_ref()
                != Some(&snapshot)
            {
                return false;
            }
            *memo = Some((snapshot, identity));
        }
        if crate::analysis::workspace::config_snapshot_identity(&directory).is_none() {
            return false;
        }
        memo.as_ref()
            .and_then(|(_, identity)| identity.as_ref())
            .is_some_and(|identity| identity.admits_file(root, file))
    }

    /// Whether `krate`, imported by `file`, is the plain registry package of
    /// that name. `file` is root-relative, as index and dependent-scope paths
    /// are; an absolute path is used as is.
    pub(crate) fn verified(&self, file: &Path, krate: &str) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        let file = root.join(file);
        let Some(directory) = file.parent() else {
            return false;
        };
        let key = (directory.to_path_buf(), krate.to_string());
        if let Some(verdict) = self
            .verdicts
            .lock()
            .ok()
            .and_then(|verdicts| verdicts.get(&key).copied())
        {
            return verdict;
        }
        let verdict = verify(root, directory, krate) && audited_version_locked(directory, krate);
        if let Ok(mut verdicts) = self.verdicts.lock() {
            verdicts.insert(key, verdict);
        }
        verdict
    }

    /// [`Self::verified`] for a crate-qualified or glob root, routing the
    /// standard roots (`std`, `core`, `alloc`) to their own proof; plain
    /// `alloc` has none and stays unverified, and only the
    /// [`ALLOC_MACRO_IMPORT_ROOT`] key gets the `alloc` declaration proof.
    pub(crate) fn verified_root(&self, file: &Path, krate: &str) -> bool {
        if krate == ALLOC_MACRO_IMPORT_ROOT {
            self.unbound_standard_macro_root(file, "alloc")
        } else if matches!(krate, "std" | "core" | "alloc") {
            self.unbound_standard_root(file, krate)
        } else {
            self.verified(file, krate)
        }
    }

    /// Closed declaration proof for an implicit std/core root, not a
    /// registry-package verdict or general standard-library identity.
    pub(crate) fn unbound_standard_root(&self, file: &Path, krate: &str) -> bool {
        matches!(krate, "std" | "core") && self.manifest_unbound_root(file, krate)
    }

    /// The same closed declaration proof for a plain standard-macro import
    /// (`use alloc::vec;`, #15263). `alloc` is admitted only here: the import
    /// names one macro the crate root exports, so the proof that no manifest,
    /// patch or package takes the `alloc` name is enough, while a glob or
    /// facade over `alloc` keeps its stricter refusal.
    pub(crate) fn unbound_standard_macro_root(&self, file: &Path, krate: &str) -> bool {
        matches!(krate, "std" | "core" | "alloc") && self.manifest_unbound_root(file, krate)
    }

    fn manifest_unbound_root(&self, file: &Path, krate: &str) -> bool {
        let Some(root) = &self.root else { return false };
        let file = root.join(file);
        let Some(directory) = file.parent() else {
            return false;
        };
        let key = (directory.to_path_buf(), krate.to_string());
        if let Some(verdict) = self
            .standard_roots
            .lock()
            .ok()
            .and_then(|verdicts| verdicts.get(&key).copied())
        {
            return verdict;
        }
        let verdict = manifests(root, directory, krate).is_some_and(|manifests| {
            manifests.first().is_some_and(|own| {
                own.get("package")
                    .and_then(|p| p.get("name"))
                    .and_then(toml::Value::as_str)
                    .is_some()
                    && own
                        .get("package")
                        .and_then(|p| p.get("workspace"))
                        .is_none()
            }) && manifests.iter().all(|manifest| {
                standard_manifest_shape(manifest)
                    && !patches(manifest, krate)
                    && ["package", "lib"].iter().all(|kind| {
                        manifest
                            .get(*kind)
                            .and_then(|table| table.get("name"))
                            .and_then(toml::Value::as_str)
                            .is_none_or(|name| normalized(name) != krate)
                    })
                    && dependency_tables(manifest)
                        .iter()
                        .all(|table| table.keys().all(|name| normalized(name) != krate))
                    && manifest
                        .get("workspace")
                        .and_then(|w| w.get("dependencies"))
                        .and_then(toml::Value::as_table)
                        .is_none_or(|table| table.keys().all(|name| normalized(name) != krate))
            })
        });
        if let Ok(mut verdicts) = self.standard_roots.lock() {
            verdicts.insert(key, verdict);
        }
        verdict
    }
}

fn standard_manifest_shape(manifest: &toml::Table) -> bool {
    let dependency_shape = |table: &toml::Table| {
        DEPENDENCY_TABLES.iter().all(|key| {
            table
                .get(*key)
                .is_none_or(|value| value.as_table().is_some())
        })
    };
    ["package", "lib"].iter().all(|key| {
        manifest.get(*key).is_none_or(|value| {
            value
                .as_table()
                .is_some_and(|table| table.get("name").is_none_or(|name| name.as_str().is_some()))
        })
    }) && dependency_shape(manifest)
        && manifest.get("target").is_none_or(|value| {
            value.as_table().is_some_and(|targets| {
                targets
                    .values()
                    .all(|target| target.as_table().is_some_and(dependency_shape))
            })
        })
        && manifest.get("workspace").is_none_or(|value| {
            value.as_table().is_some_and(|workspace| {
                workspace
                    .get("dependencies")
                    .is_none_or(|value| value.as_table().is_some())
            })
        })
}

fn manifests(root: &Path, directory: &Path, krate: &str) -> Option<Vec<toml::Table>> {
    // The directories from the file's own up to the root, inclusive. A file
    // outside the root has no readable crate manifest.
    let directories: Vec<&Path> = directory
        .ancestors()
        .take_while(|candidate| candidate.starts_with(root))
        .collect();
    if directories.is_empty() {
        return None;
    }
    let mut manifests = Vec::new();
    for dir in &directories {
        if config_mentions(dir, krate) {
            return None;
        }
        match std::fs::read_to_string(dir.join("Cargo.toml")) {
            Ok(text) => match text.parse::<toml::Table>() {
                Ok(manifest) => manifests.push(manifest),
                Err(_) => return None,
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    Some(manifests)
}

fn verify(root: &Path, directory: &Path, krate: &str) -> bool {
    let Some(manifests) = manifests(root, directory, krate) else {
        return false;
    };
    let Some(own) = manifests.first() else {
        return false;
    };
    // `package.workspace` can name a workspace off the ancestor chain, whose
    // dependencies and patches ripr did not read.
    if own
        .get("package")
        .and_then(|package| package.get("workspace"))
        .is_some()
    {
        return false;
    }
    if manifests.iter().any(|manifest| patches(manifest, krate)) {
        return false;
    }
    let workspace = manifests
        .iter()
        .find_map(|manifest| manifest.get("workspace").and_then(toml::Value::as_table));
    let mut declared = false;
    for table in dependency_tables(own) {
        for (key, spec) in table {
            if normalized(key) != krate {
                continue;
            }
            declared = true;
            if !plain(spec, krate, workspace) {
                return false;
            }
        }
    }
    declared
}

/// Every dependency table of one manifest, including `[target.*]` ones.
fn dependency_tables(manifest: &toml::Table) -> Vec<&toml::Table> {
    let direct = DEPENDENCY_TABLES
        .iter()
        .filter_map(|name| manifest.get(*name).and_then(toml::Value::as_table));
    let targets = manifest
        .get("target")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flat_map(|targets| targets.values())
        .filter_map(toml::Value::as_table)
        .flat_map(|target| {
            DEPENDENCY_TABLES
                .iter()
                .filter_map(|name| target.get(*name).and_then(toml::Value::as_table))
        });
    direct.chain(targets).collect()
}

fn plain(spec: &toml::Value, krate: &str, workspace: Option<&toml::Table>) -> bool {
    match spec {
        toml::Value::String(_) => true,
        toml::Value::Table(table) => {
            if table.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
                let inherited = workspace
                    .and_then(|workspace| workspace.get("dependencies"))
                    .and_then(toml::Value::as_table)
                    .and_then(|dependencies| {
                        dependencies
                            .iter()
                            .find(|(key, _)| normalized(key) == krate)
                            .map(|(_, spec)| spec)
                    });
                return table
                    .keys()
                    .all(|key| key == "workspace" || PLAIN_KEYS.contains(&key.as_str()))
                    && inherited.is_some_and(|inherited| plain(inherited, krate, None));
            }
            table.keys().all(|key| PLAIN_KEYS.contains(&key.as_str()))
        }
        _ => false,
    }
}

/// A `[patch.<source>]` entry Cargo may match to the crate (by key, or by a
/// `package =` rename, which Cargo matches on), or any `[replace]` entry:
/// its package-ID specs (`name@version`, `url#name@version`) are not worth
/// parsing for a deprecated table.
pub(super) fn patches(manifest: &toml::Table, krate: &str) -> bool {
    let patched = manifest
        .get("patch")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flat_map(|sources| sources.values())
        .filter_map(toml::Value::as_table)
        .flat_map(|entries| entries.iter())
        .any(|(key, spec)| {
            normalized(key) == krate
                || spec
                    .get("package")
                    .and_then(toml::Value::as_str)
                    .is_some_and(|package| normalized(package) == krate)
        });
    let replaced = manifest
        .get("replace")
        .and_then(toml::Value::as_table)
        .is_some_and(|entries| !entries.is_empty());
    patched || replaced
}

/// A `.cargo/config` that can substitute a package without naming it in a
/// way ripr resolves: a `paths` override, a `[patch]` or `[source]` table,
/// an `include` of another config, or any mention of the crate. An
/// unreadable or unparsable config fails closed too.
pub(super) fn config_mentions(directory: &Path, krate: &str) -> bool {
    let hyphenated = krate.replace('_', "-");
    ["config.toml", "config"].iter().any(|name| {
        match std::fs::read_to_string(directory.join(".cargo").join(name)) {
            Ok(text) => {
                text.contains(krate)
                    || text.contains(&hyphenated)
                    || text.parse::<toml::Table>().map_or(true, |config| {
                        ["paths", "patch", "source", "include"]
                            .iter()
                            .any(|key| config.contains_key(*key))
                    })
            }
            Err(error) => error.kind() != std::io::ErrorKind::NotFound,
        }
    })
}

pub(super) fn normalized(name: &str) -> String {
    name.replace('-', "_")
}

/// Names a fixture root. Darwin's clock reports microseconds, so parallel
/// tests with the same label could read one timestamp, share a directory and
/// remove each other's fixture (#16104); the serial keeps names distinct.
#[cfg(test)]
fn temp_workspace_root(label: &str, nanos: u128) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "ripr-drop-in-{label}-{}-{nanos}-{serial}",
        std::process::id()
    ))
}

#[cfg(test)]
pub(crate) fn temp_workspace(label: &str, files: &[(&str, &str)]) -> Result<PathBuf, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let root = temp_workspace_root(label, nanos);
    for (path, text) in files {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KRATE: &str = "pretty_assertions";
    const FILE: &str = "src/lib.rs";

    /// Two fixtures that read the same clock value still get distinct roots,
    /// whatever the host's clock resolution (#16104).
    #[test]
    fn temp_workspace_roots_stay_distinct_for_one_timestamp() {
        let first = temp_workspace_root("same-label", 1_000);
        let second = temp_workspace_root("same-label", 1_000);
        assert_ne!(first, second);
    }

    /// The spec's audited-version table is a view of `AUDITED_PRELUDE_VERSIONS`:
    /// the code const is the one authority and this test fails on any drift in
    /// crate, lock package or version (RIPR-SPEC-0369).
    #[test]
    fn spec_audited_version_table_matches_the_code_authority() -> Result<(), String> {
        let spec = include_str!(
            "../../../../../docs/specs/RIPR-SPEC-0369-verus-macro-region-and-verification-prelude-globs.md"
        );
        let mut from_spec: Vec<(String, String, String)> = Vec::new();
        for line in spec.lines().filter(|line| line.starts_with("| `")) {
            let cells = line.split('|').map(str::trim).collect::<Vec<_>>();
            let (Some(glob), Some(audited)) = (cells.get(1), cells.get(2)) else {
                continue;
            };
            let krate = glob
                .trim_matches('`')
                .split("::")
                .next()
                .unwrap_or_default();
            let (lock_name, version) = audited
                .split_once(' ')
                .ok_or_else(|| format!("table cell without a version: {audited}"))?;
            from_spec.push((
                krate.to_string(),
                lock_name.to_string(),
                version.to_string(),
            ));
        }
        let mut from_code: Vec<(String, String, String)> = AUDITED_PRELUDE_VERSIONS
            .iter()
            .flat_map(|(krate, lock, versions)| {
                versions
                    .iter()
                    .map(move |v| (krate.to_string(), lock.to_string(), v.to_string()))
            })
            .collect();
        from_spec.sort();
        from_code.sort();
        assert!(!from_code.is_empty(), "the audit table must not be empty");
        assert_eq!(
            from_spec, from_code,
            "spec table and code authority drifted"
        );
        Ok(())
    }

    /// The spec's audited-wrapper table is a view of `AUDITED_WRAPPER_VERSIONS`
    /// (RIPR-SPEC-0369): rows whose first cell names a macro (`tokio::select!`).
    #[test]
    fn spec_wrapper_version_table_matches_the_code_authority() -> Result<(), String> {
        let spec = include_str!(
            "../../../../../docs/specs/RIPR-SPEC-0369-verus-macro-region-and-verification-prelude-globs.md"
        );
        let mut from_spec: Vec<(String, String, String)> = Vec::new();
        for line in spec.lines().filter(|line| line.starts_with("| ")) {
            let cells = line.split('|').map(str::trim).collect::<Vec<_>>();
            let (Some(wrapper), Some(audited)) = (cells.get(1), cells.get(2)) else {
                continue;
            };
            let Some(wrapper) = wrapper.strip_suffix('!') else {
                continue;
            };
            let krate = wrapper.split("::").next().unwrap_or_default();
            let (lock_name, version) = audited
                .split_once(' ')
                .ok_or_else(|| format!("table cell without a version: {audited}"))?;
            from_spec.push((
                krate.to_string(),
                lock_name.to_string(),
                version.to_string(),
            ));
        }
        let mut from_code: Vec<(String, String, String)> = AUDITED_WRAPPER_VERSIONS
            .iter()
            .flat_map(|(krate, lock, versions)| {
                versions
                    .iter()
                    .map(move |v| (krate.to_string(), lock.to_string(), v.to_string()))
            })
            .collect();
        from_spec.sort();
        from_code.sort();
        assert!(
            !from_code.is_empty(),
            "the wrapper audit table must not be empty"
        );
        assert_eq!(
            from_spec, from_code,
            "spec wrapper table and code authority drifted"
        );
        Ok(())
    }

    /// #14116: `tokio` is trusted as a pass-through root only at an audited
    /// locked version, on top of the plain-registry manifest proof.
    #[test]
    fn tokio_is_verified_only_at_an_audited_locked_version() -> Result<(), String> {
        let lock = |version: &str| {
            format!(
                "version = 3\n\n[[package]]\nname = \"tokio\"\nversion = \"{version}\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
            )
        };
        let manifest =
            manifest("[dependencies]\ntokio = { version = \"1\", features = [\"macros\"] }");
        for (label, version, expected) in [
            ("tokio-audited", "1.54.1", true),
            ("tokio-older", "1.54.0", false),
            ("tokio-newer", "1.55.0", false),
        ] {
            let root = temp_workspace(
                label,
                &[("Cargo.toml", &manifest), ("Cargo.lock", &lock(version))],
            )?;
            let verdict = DropInManifests::new(&root).verified(Path::new(FILE), "tokio");
            let _ = std::fs::remove_dir_all(&root);
            assert_eq!(verdict, expected, "{label}");
        }
        Ok(())
    }

    fn verified(label: &str, files: &[(&str, &str)], file: &str) -> Result<bool, String> {
        let root = temp_workspace(label, files)?;
        let verdict = DropInManifests::new(&root).verified(Path::new(file), KRATE);
        // Relative and root-joined spellings of one file agree.
        let joined = DropInManifests::new(&root).verified(&root.join(file), KRATE);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(verdict, joined, "{label}");
        Ok(verdict)
    }

    #[test]
    fn a_nested_workspace_is_judged_by_its_own_lockfile() -> Result<(), String> {
        let lock = |version: &str| {
            format!(
                "version = 3\n\n[[package]]\nname = \"vstd\"\nversion = \"{version}\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
            )
        };
        let dependent = "[package]\nname = \"inner\"\nversion = \"0.1.0\"\n\n[workspace]\n\n[dependencies]\nvstd = \"0\"\n";
        let audited = lock("0.0.0-2026-10-25-0158");
        let unaudited = lock("9.9.9");
        for (label, outer, inner, expected) in [
            // The inner lock decides: audited inner beats unaudited outer, and the reverse.
            ("inner-audited", &unaudited, &audited, true),
            ("inner-unaudited", &audited, &unaudited, false),
        ] {
            let root = temp_workspace(
                label,
                &[
                    ("Cargo.lock", outer),
                    ("inner/Cargo.toml", dependent),
                    ("inner/Cargo.lock", inner),
                ],
            )?;
            let verdict =
                DropInManifests::new(&root).verified(Path::new("inner/src/lib.rs"), "vstd");
            let _ = std::fs::remove_dir_all(&root);
            assert_eq!(verdict, expected, "{label}");
        }
        Ok(())
    }

    fn manifest(dependencies: &str) -> String {
        format!("[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n{dependencies}\n")
    }

    #[test]
    fn a_plain_registry_requirement_is_verified() -> Result<(), String> {
        for dependencies in [
            "[dev-dependencies]\npretty_assertions = \"1\"",
            "[dev-dependencies]\npretty_assertions = { version = \"1\", default-features = false }",
            "[dependencies]\npretty_assertions = { version = \"1\", optional = true }",
            "[target.'cfg(unix)'.dev-dependencies]\npretty_assertions = \"1\"",
        ] {
            assert!(
                verified("plain", &[("Cargo.toml", &manifest(dependencies))], FILE)?,
                "{dependencies}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_crate_name_cargo_may_bind_elsewhere_is_unverified() -> Result<(), String> {
        for dependencies in [
            // Not declared at all, or declared under another source.
            "[dev-dependencies]\nsimilar = \"2\"",
            "[dev-dependencies]\npretty_assertions = { package = \"fake-assertions\", version = \"1\" }",
            "[dev-dependencies]\npretty-assertions = { package = \"fake-assertions\", version = \"1\" }",
            "[dev-dependencies]\npretty_assertions = { path = \"../fake\" }",
            "[dev-dependencies]\npretty_assertions = { git = \"https://example.invalid/fake\" }",
            "[dev-dependencies]\npretty_assertions = { version = \"1\", registry = \"internal\" }",
            "[dev-dependencies]\npretty_assertions = \"1\"\n[target.'cfg(unix)'.dev-dependencies]\npretty_assertions = { path = \"../fake\" }",
            "[dev-dependencies]\npretty_assertions = \"1\"\n[patch.crates-io]\npretty_assertions = { path = \"../fake\" }",
            "[dev-dependencies]\npretty_assertions = \"1\"\n[replace]\n\"pretty_assertions:1.4.0\" = { path = \"../fake\" }",
            "[dev-dependencies]\npretty_assertions = { workspace = true }",
            // Cargo matches a patch on its `package`, whatever the key.
            "[dev-dependencies]\npretty_assertions = \"1\"\n[patch.crates-io]\nanything = { path = \"fake\", package = \"pretty_assertions\" }",
            // Package-ID-spec `[replace]` keys.
            "[dev-dependencies]\npretty_assertions = \"1\"\n[replace]\n\"pretty_assertions@1.4.1\" = { path = \"fake\" }",
            "[dev-dependencies]\npretty_assertions = \"1\"\n[replace]\n\"https://github.com/rust-lang/crates.io-index#pretty_assertions@1.4.1\" = { path = \"fake\" }",
        ] {
            assert!(
                !verified("aliased", &[("Cargo.toml", &manifest(dependencies))], FILE)?,
                "{dependencies}"
            );
        }
        assert!(!verified("unparsed", &[("Cargo.toml", "[package")], FILE)?);
        assert!(!verified("no-manifest", &[], FILE)?);
        Ok(())
    }

    #[test]
    fn a_member_reads_its_own_manifest_and_the_workspace_above_it() -> Result<(), String> {
        let member = "crates/a/src/lib.rs";
        let plain_member = manifest("[dev-dependencies]\npretty_assertions = { workspace = true }");
        let workspace = |dependency: &str| {
            format!(
                "[workspace]\nmembers = [\"crates/a\"]\n\n[workspace.dependencies]\n{dependency}\n"
            )
        };
        assert!(verified(
            "inherited",
            &[
                ("Cargo.toml", &workspace("pretty_assertions = \"1\"")),
                ("crates/a/Cargo.toml", &plain_member),
            ],
            member,
        )?);
        assert!(!verified(
            "inherited-alias",
            &[
                (
                    "Cargo.toml",
                    &workspace("pretty_assertions = { package = \"fake\", version = \"1\" }"),
                ),
                ("crates/a/Cargo.toml", &plain_member),
            ],
            member,
        )?);
        // The root declares it plainly, but the member's own manifest decides.
        assert!(!verified(
            "member-alias",
            &[
                (
                    "Cargo.toml",
                    &manifest("[dev-dependencies]\npretty_assertions = \"1\"")
                ),
                (
                    "crates/a/Cargo.toml",
                    &manifest("[dev-dependencies]\npretty_assertions = { path = \"../fake\" }"),
                ),
            ],
            member,
        )?);
        // A root patch applies to every member.
        assert!(!verified(
            "root-patch",
            &[
                (
                    "Cargo.toml",
                    &format!(
                        "{}\n[patch.crates-io]\npretty-assertions = {{ path = \"fake\" }}\n",
                        workspace("pretty_assertions = \"1\"")
                    ),
                ),
                ("crates/a/Cargo.toml", &plain_member),
            ],
            member,
        )?);
        // `package.workspace` names a workspace off the ancestor chain.
        assert!(!verified(
            "foreign-workspace",
            &[
                ("Cargo.toml", &workspace("pretty_assertions = \"1\"")),
                (
                    "crates/a/Cargo.toml",
                    "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nworkspace = \"../../ws2\"\n\n[dev-dependencies]\npretty_assertions = { workspace = true }\n",
                ),
            ],
            member,
        )?);
        // A `paths` override substitutes a same-named package unnamed.
        assert!(!verified(
            "config-paths",
            &[
                (
                    "Cargo.toml",
                    &manifest("[dev-dependencies]\npretty_assertions = \"1\"")
                ),
                (".cargo/config.toml", "paths = [\"vendorx\"]\n"),
            ],
            FILE,
        )?);
        // An unrelated config setting leaves the verdict alone.
        assert!(verified(
            "config-unrelated",
            &[
                (
                    "Cargo.toml",
                    &manifest("[dev-dependencies]\npretty_assertions = \"1\"")
                ),
                (".cargo/config.toml", "[build]\njobs = 2\n"),
            ],
            FILE,
        )?);
        assert!(!verified(
            "config-patch",
            &[
                (
                    "Cargo.toml",
                    &manifest("[dev-dependencies]\npretty_assertions = \"1\"")
                ),
                (
                    ".cargo/config.toml",
                    "[patch.crates-io]\npretty_assertions = { path = \"fake\" }\n",
                ),
            ],
            FILE,
        )?);
        Ok(())
    }

    #[test]
    fn a_file_outside_the_root_is_unverified() -> Result<(), String> {
        let root = temp_workspace(
            "outside",
            &[(
                "Cargo.toml",
                &manifest("[dev-dependencies]\npretty_assertions = \"1\""),
            )],
        )?;
        let outside = std::env::temp_dir().join("elsewhere/src/lib.rs");
        let verdict = DropInManifests::new(&root).verified(&outside, KRATE);
        let unrooted = DropInManifests::default().verified(Path::new(FILE), KRATE);
        let _ = std::fs::remove_dir_all(&root);
        assert!(!verdict);
        assert!(!unrooted);
        Ok(())
    }

    #[test]
    fn standard_roots_require_closed_manifest_and_fresh_index() -> Result<(), String> {
        for (extra, admitted) in [
            ("", true),
            (
                "[dependencies]\nstd={package='alternate',path='alias'}",
                false,
            ),
            ("[target.'cfg(unix)'.dependencies]\ncore='1'", false),
            ("[workspace.dependencies]\nstd='1'", false),
            ("dependencies='opaque'", false),
            ("[lib]\nname=17", false),
            ("target='opaque'", false),
            ("workspace='opaque'", false),
        ] {
            let text = if !extra.is_empty() && !extra.starts_with('[') {
                format!("{extra}\n{}", manifest(""))
            } else {
                manifest(extra)
            };
            let root = temp_workspace("standard-root", &[("Cargo.toml", &text)])?;
            let subject = if extra.contains("core=") {
                "core"
            } else {
                "std"
            };
            assert_eq!(
                DropInManifests::new(&root).unbound_standard_root(Path::new(FILE), subject),
                admitted,
                "{extra}"
            );
            std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        }
        let root = temp_workspace("standard-currentness", &[("Cargo.toml", &manifest(""))])?;
        let first = DropInManifests::new(&root);
        assert!(first.unbound_standard_root(Path::new(FILE), "std"));
        std::fs::write(root.join("Cargo.toml"), manifest("[dependencies]\nstd='1'"))
            .map_err(|error| error.to_string())?;
        assert!(
            first.unbound_standard_root(Path::new(FILE), "std"),
            "same index snapshot cache"
        );
        assert!(
            !DropInManifests::new(&root).unbound_standard_root(Path::new(FILE), "std"),
            "new index declaration invalidation"
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        Ok(())
    }
}
