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
/// call. tokio `src/macros/select.rs`: `select!` captures `pat`, `expr` and
/// `block` fragments only (since 1.55.0 also the tokens of a branch's
/// `#[cfg(..)]`, which run no expander), and the module it emits (`util`,
/// `__tokio_select_util` since 1.18.0) receives only the branch count. This
/// was read in the published source of every release from 1.0.0 to 1.55.1,
/// which holds 16 different texts of the macro. The trust is these exact versions: to audit a new release, re-read
/// that macro and append its version here and in the spec table, which
/// `spec_wrapper_version_table_matches_the_code_authority` checks against this
/// const.
const AUDITED_WRAPPER_VERSIONS: &[(&str, &str, &[&str])] = &[(
    "tokio",
    "tokio",
    &[
        "1.0.0", "1.0.1", "1.0.2", "1.0.3", "1.1.0", "1.1.1", "1.2.0", "1.3.0", "1.4.0", "1.5.0",
        "1.5.1", "1.6.0", "1.6.1", "1.6.2", "1.6.3", "1.6.4", "1.7.0", "1.7.1", "1.7.2", "1.7.3",
        "1.8.0", "1.8.1", "1.8.2", "1.8.3", "1.8.4", "1.8.5", "1.9.0", "1.10.0", "1.10.1",
        "1.11.0", "1.12.0", "1.13.0", "1.13.1", "1.14.0", "1.14.1", "1.15.0", "1.16.0", "1.16.1",
        "1.17.0", "1.18.0", "1.18.1", "1.18.2", "1.18.3", "1.18.4", "1.18.5", "1.18.6", "1.19.0",
        "1.19.1", "1.19.2", "1.20.0", "1.20.1", "1.20.2", "1.20.3", "1.20.4", "1.20.5", "1.20.6",
        "1.21.0", "1.21.1", "1.21.2", "1.22.0", "1.23.0", "1.23.1", "1.24.0", "1.24.1", "1.24.2",
        "1.25.0", "1.25.1", "1.25.2", "1.25.3", "1.26.0", "1.27.0", "1.28.0", "1.28.1", "1.28.2",
        "1.29.0", "1.29.1", "1.30.0", "1.31.0", "1.32.0", "1.32.1", "1.33.0", "1.34.0", "1.35.0",
        "1.35.1", "1.36.0", "1.37.0", "1.38.0", "1.38.1", "1.38.2", "1.39.0", "1.39.1", "1.39.2",
        "1.39.3", "1.40.0", "1.41.0", "1.41.1", "1.42.0", "1.42.1", "1.43.0", "1.43.1", "1.43.2",
        "1.43.3", "1.43.4", "1.44.0", "1.44.1", "1.44.2", "1.45.0", "1.45.1", "1.46.0", "1.46.1",
        "1.47.0", "1.47.1", "1.47.2", "1.47.3", "1.47.4", "1.47.5", "1.48.0", "1.49.0", "1.50.0",
        "1.51.0", "1.51.1", "1.51.2", "1.51.3", "1.51.4", "1.51.5", "1.51.6", "1.51.7", "1.51.8",
        "1.52.0", "1.52.1", "1.52.2", "1.52.3", "1.52.4", "1.53.0", "1.53.1", "1.53.2", "1.53.3",
        "1.53.4", "1.53.5", "1.54.0", "1.54.1", "1.54.2", "1.55.0", "1.55.1",
    ],
)];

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
        &["1.0.150", "1.0.151", "1.0.154", "1.0.157"],
    ),
];

/// #21534 `#[macro_use] extern crate` audit table: `(source crate name,
/// Cargo.lock package name, audited versions)` for registry crates whose
/// published source was read and found to import no macro named like a
/// trusted one (`assert_eq!`, `vec!`, `format!`, ..). `#[macro_use]` imports
/// the crate's `#[macro_export]` macros and the macros its crate root
/// re-exports with `pub use` (globs included), so an audit lists both. At
/// these versions neither list holds a trusted name (`anyhow` re-exports
/// `format_err`, `serde` its two derives), so `#[macro_use] extern crate
/// anyhow;` cannot rebind a trusted assertion name. Re-exports kept in private
/// modules (`core::concat`, `std::format_args`, ..) are not imported. The
/// trust is these exact versions, kept apart from the other tables because
/// they audit a different property: to audit a new release, list its
/// `#[macro_export]` macros and its crate-root macro re-exports, and append
/// its version here only when none is a trusted name.
const AUDITED_MACRO_USE_VERSIONS: &[(&str, &str, &[&str])] = &[
    (
        "anyhow",
        "anyhow",
        &[
            "1.0.100", "1.0.101", "1.0.102", "1.0.103", "1.0.104", "1.0.105",
        ],
    ),
    // One macro each, `bitflags!` with two hidden helpers.
    ("bitflags", "bitflags", &["1.3.2"]),
    (
        "cfg_if",
        "cfg-if",
        &["0.1.10", "1.0.0", "1.0.1", "1.0.3", "1.0.4", "1.0.5"],
    ),
    (
        "doc_comment",
        "doc-comment",
        &["0.3.1", "0.3.2", "0.3.3", "0.3.4"],
    ),
    ("lazy_static", "lazy_static", &["1.4.0", "1.5.0", "1.5.1"]),
    (
        "log",
        "log",
        &[
            "0.4.29", "0.4.30", "0.4.31", "0.4.32", "0.4.33", "0.4.34", "0.4.35",
        ],
    ),
    (
        "serde",
        "serde",
        &["1.0.225", "1.0.226", "1.0.227", "1.0.228", "1.0.230"],
    ),
    // Its two derives, and no other macro.
    (
        "serde_derive",
        "serde_derive",
        &[
            "1.0.222", "1.0.223", "1.0.224", "1.0.225", "1.0.226", "1.0.227", "1.0.228", "1.0.230",
        ],
    ),
    // Its crate root re-exports the derive `Error`, and no other macro.
    (
        "thiserror",
        "thiserror",
        &[
            "1.0.69", "2.0.15", "2.0.16", "2.0.17", "2.0.18", "2.0.19", "2.0.20", "2.0.21",
            "2.0.22", "2.0.23", "2.0.24", "2.0.25", "2.0.26", "2.0.27", "2.0.28",
        ],
    ),
    // Level, span, event and callsite macros and `instrument`. The `core`
    // macros it re-exports sit in `__macro_support`.
    (
        "tracing",
        "tracing",
        &["0.1.40", "0.1.41", "0.1.43", "0.1.44", "0.1.45"],
    ),
];

/// The key a binding scan passes to its verification callback for a
/// `#[macro_use] extern crate <name>;` (#21534). Like
/// [`ALLOC_MACRO_IMPORT_ROOT`] it holds `::`, so no manifest can claim it;
/// [`DropInManifests::verified_root`] answers it with the plain registry
/// proof and a locked version from [`AUDITED_MACRO_USE_VERSIONS`] only.
pub(crate) fn macro_use_exports_key(krate: &str) -> Option<String> {
    AUDITED_MACRO_USE_VERSIONS
        .iter()
        .any(|(name, _, _)| *name == krate)
        .then(|| format!("{krate}{MACRO_USE_EXPORTS_SUFFIX}"))
}

const MACRO_USE_EXPORTS_SUFFIX: &str = "::<macro_use exports>";

/// Whether every locked version of `krate` is in [`AUDITED_MACRO_USE_VERSIONS`]
/// and one of them satisfies every manifest requirement. Two majors locked
/// side by side (`thiserror` 1 and 2) are both audited or neither counts.
fn macro_use_versions_locked(directory: &Path, krate: &str, requirements: &[String]) -> bool {
    AUDITED_MACRO_USE_VERSIONS
        .iter()
        .find(|(name, _, _)| *name == krate)
        .is_some_and(|(_, lock_name, versions)| {
            crate::analysis::workspace::locked_audited_versions(directory, lock_name, versions)
                .iter()
                .any(|locked| {
                    requirements
                        .iter()
                        .all(|requirement| requirement::satisfies(requirement, locked))
                })
        })
}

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
///
/// The locked version must also satisfy every manifest `requirements` entry
/// for the crate (#16334): a lock not yet refreshed after a manifest edit can
/// still name an audited release the manifest no longer allows.
fn audited_version_locked(directory: &Path, krate: &str, requirements: &[String]) -> bool {
    AUDITED_PRELUDE_VERSIONS
        .iter()
        .chain(AUDITED_WRAPPER_VERSIONS)
        .chain(AUDITED_LOGGING_VERSIONS)
        .chain(AUDITED_VALUE_MACRO_VERSIONS)
        .find(|(name, _, _)| *name == krate)
        .is_none_or(|(_, lock_name, versions)| {
            crate::analysis::workspace::locked_audited_version(directory, lock_name, versions)
                .is_some_and(|locked| {
                    requirements
                        .iter()
                        .all(|requirement| requirement::satisfies(requirement, &locked))
                })
        })
}

use crate::analysis::workspace::ProviderPass;

/// The key a binding scan passes to its verification callback for a plain
/// `use alloc::<macro>;` import (#15263) or a `#[macro_use] extern crate
/// alloc;` (#20652), which imports the macros the `alloc` root exports. It is not a crate name (it holds
/// `::`), so no manifest can claim it; [`DropInManifests::verified_root`]
/// answers it with the `alloc` declaration proof, which a glob or alias over
/// `alloc` (asking for plain `alloc`) does not receive.
pub(crate) const ALLOC_MACRO_IMPORT_ROOT: &str = "alloc::<macro import>";

/// A rustdoc example links normal and dev dependencies, never a build-only or
/// inactive target dependency. Cache this narrower proof separately.
pub(crate) const DOCTEST_CLAIMS_ROOT: &str = "claims::<doc example>";

/// Per-analysis cache of drop-in crate verdicts, keyed by the importing
/// file's directory. Clones share the cache.
#[derive(Clone, Debug, Default)]
pub(crate) struct DropInManifests {
    providers: Option<Arc<ProviderPass>>,
    json_root_eligibility: Arc<crate::analysis::workspace::JsonRootEligibilityMemo>,
    json_verdicts: Arc<Mutex<BTreeMap<PathBuf, bool>>>,
    verdicts: Arc<Mutex<BTreeMap<(PathBuf, String), bool>>>,
    standard_roots: Arc<Mutex<BTreeMap<(PathBuf, String), bool>>>,
    harness_rebindings: Arc<Mutex<HarnessRebindingVerdicts>>,
}

type HarnessRebindingVerdicts = BTreeMap<(PathBuf, String), Option<HarnessRebinding>>;

impl DropInManifests {
    /// The workspace root the manifests are read under, `None` for an index
    /// assembled without one.
    pub(crate) fn root(&self) -> Option<&Path> {
        self.providers.as_deref().map(ProviderPass::root)
    }

    pub(crate) fn new(root: &Path) -> Self {
        Self::with_providers(Arc::new(ProviderPass::new(root)))
    }

    pub(crate) fn with_providers(providers: Arc<ProviderPass>) -> Self {
        Self {
            providers: Some(providers),
            json_root_eligibility: Arc::default(),
            json_verdicts: Arc::default(),
            verdicts: Arc::default(),
            standard_roots: Arc::default(),
            harness_rebindings: Arc::default(),
        }
    }

    pub(crate) fn providers_for(&self, root: &Path) -> Arc<ProviderPass> {
        self.providers
            .as_ref()
            .filter(|pass| {
                pass.root() == root
                    || pass
                        .root()
                        .canonicalize()
                        .is_ok_and(|canonical| canonical == root)
            })
            .cloned()
            .unwrap_or_else(|| Arc::new(ProviderPass::new(root)))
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
        let Some(root) = self.root() else {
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
        let Some(providers) = &self.providers else {
            return false;
        };
        providers
            .json()
            .result()
            .ok()
            .flatten()
            .is_some_and(|identity| {
                identity.snapshot_matches(root)
                    && crate::analysis::workspace::config_snapshot_identity(&directory).is_some()
                    && identity.admits_file(root, file)
            })
    }

    /// Whether `krate`, imported by `file`, is the plain registry package of
    /// that name. `file` is root-relative, as index and dependent-scope paths
    /// are; an absolute path is used as is.
    pub(crate) fn verified(&self, file: &Path, krate: &str) -> bool {
        let Some(root) = self.root() else {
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
        let verdict = verify(root, directory, krate)
            .is_some_and(|requirements| audited_version_locked(directory, krate, &requirements));
        if let Ok(mut verdicts) = self.verdicts.lock() {
            verdicts.insert(key, verdict);
        }
        verdict
    }

    /// [`harness_rebinding`] for the manifests above `file`; `None` for an
    /// index assembled without a workspace root, which has no manifests.
    /// Kept per directory like [`Self::verified`]: every assertion of a
    /// harness test asks, and each answer reads the whole manifest chain.
    pub(crate) fn harness_rebinding(&self, file: &Path, krate: &str) -> Option<HarnessRebinding> {
        let root = self.root()?;
        let file = root.join(file);
        let directory = file.parent()?;
        let key = (directory.to_path_buf(), krate.to_string());
        if let Some(verdict) = self
            .harness_rebindings
            .lock()
            .ok()
            .and_then(|verdicts| verdicts.get(&key).cloned())
        {
            return verdict;
        }
        let verdict = harness_rebinding(root, directory, krate);
        if let Ok(mut verdicts) = self.harness_rebindings.lock() {
            verdicts.insert(key, verdict.clone());
        }
        verdict
    }

    /// Whether `krate`, named by a `#[macro_use] extern crate` in `file`, is
    /// the plain registry package at a version whose exported macros were
    /// audited ([`AUDITED_MACRO_USE_VERSIONS`]). Only that table answers: an
    /// audit row of another table never stands in for this one.
    fn verified_macro_use_exports(&self, file: &Path, krate: &str) -> bool {
        let Some(root) = self.root() else {
            return false;
        };
        let file = root.join(file);
        let Some(directory) = file.parent() else {
            return false;
        };
        let key = (
            directory.to_path_buf(),
            format!("{krate}{MACRO_USE_EXPORTS_SUFFIX}"),
        );
        if let Some(verdict) = self
            .verdicts
            .lock()
            .ok()
            .and_then(|verdicts| verdicts.get(&key).copied())
        {
            return verdict;
        }
        let verdict = verify(root, directory, krate)
            .is_some_and(|requirements| macro_use_versions_locked(directory, krate, &requirements));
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
        if let Some(name) = krate.strip_suffix(MACRO_USE_EXPORTS_SUFFIX) {
            self.verified_macro_use_exports(file, name)
        } else if krate == ALLOC_MACRO_IMPORT_ROOT {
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
        let Some(root) = self.root() else {
            return false;
        };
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
    if directory
        .ancestors()
        .take_while(|candidate| candidate.starts_with(root))
        .any(|dir| config_mentions(dir, krate))
    {
        return None;
    }
    read_manifests(root, directory)
}

/// Every `Cargo.toml` from `directory` up to `root`, nearest first; `None` for
/// a directory outside the root or a manifest that cannot be read and parsed.
fn read_manifests(root: &Path, directory: &Path) -> Option<Vec<toml::Table>> {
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
        match crate::bounded_input::read_metadata_toml(dir.join("Cargo.toml")) {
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

/// What the manifests above a test say about the name of its async harness
/// crate, when they do not leave it to that crate (#5040).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HarnessRebinding {
    /// `krate = { package = "..", .. }`: the name is this other package.
    OtherPackage(String),
    /// A manifest on the chain could not be read and parsed.
    UnreadManifest,
}

/// Whether a manifest binds the extern name `krate` to another package. Unlike
/// [`verify`] this asks only for positive evidence of a rename: a path, git or
/// patched source keeps the package name, and an undeclared name or an
/// inherited entry whose workspace is above the root is left as it was.
fn harness_rebinding(root: &Path, directory: &Path, krate: &str) -> Option<HarnessRebinding> {
    let Some(manifests) = read_manifests(root, directory) else {
        return Some(HarnessRebinding::UnreadManifest);
    };
    let own = manifests.first()?;
    let inherited = manifests
        .iter()
        .find_map(|manifest| manifest.get("workspace")?.get("dependencies")?.as_table());
    // Build dependencies never reach a test. Every `[target.*]` table counts:
    // ripr does not know which platform runs the tests.
    dependency_scopes(own)
        .flat_map(|scope| {
            ["dependencies", "dev-dependencies", "dev_dependencies"]
                .iter()
                .filter_map(|name| scope.get(*name)?.as_table())
        })
        .flatten()
        .filter(|(key, _)| normalized(key) == krate)
        .filter_map(|(key, spec)| {
            let spec = match spec.get("workspace").and_then(toml::Value::as_bool) {
                Some(true) => inherited?.get(key)?,
                _ => spec,
            };
            spec.get("package")?.as_str()
        })
        .find(|package| normalized(package) != krate)
        .map(|package| HarnessRebinding::OtherPackage(package.to_string()))
}

/// The version requirements of every declaration of `krate` when each is a
/// plain registry requirement; `None` is unverified (undeclared, substituted,
/// or anything unread or unexpected).
fn verify(root: &Path, directory: &Path, requested: &str) -> Option<Vec<String>> {
    let doctest_claims = requested == DOCTEST_CLAIMS_ROOT;
    let krate = if doctest_claims { "claims" } else { requested };
    let manifests = manifests(root, directory, krate)?;
    let own = manifests.first()?;
    // `package.workspace` can name a workspace off the ancestor chain, whose
    // dependencies and patches ripr did not read.
    if own
        .get("package")
        .and_then(|package| package.get("workspace"))
        .is_some()
    {
        return None;
    }
    if manifests.iter().any(|manifest| patches(manifest, krate)) {
        return None;
    }
    let workspace = manifests
        .iter()
        .find_map(|manifest| manifest.get("workspace").and_then(toml::Value::as_table));
    let mut requirements = Vec::new();
    for table in dependency_tables(own) {
        for (key, spec) in table {
            if normalized(key) != krate {
                continue;
            }
            if doctest_claims && !doctest_claims_requirement(spec, workspace) {
                return None;
            }
            requirements.push(plain(spec, krate, workspace)?);
        }
    }
    (!requirements.is_empty() && (!doctest_claims || doctest_claims_dependency(own, workspace)))
        .then_some(requirements)
}

/// Cargo prefers the hyphenated dev table when both spellings exist. Legacy
/// underscored sections, including those under `target`, are errors in 2024.
fn doctest_claims_dependency(own: &toml::Table, workspace: Option<&toml::Table>) -> bool {
    if !standard_manifest_shape(own) {
        return false;
    }
    let has_legacy = dependency_scopes(own).any(|scope| {
        scope.contains_key("dev_dependencies") || scope.contains_key("build_dependencies")
    });
    if has_legacy {
        let edition = own
            .get("package")
            .and_then(|package| package.get("edition"));
        let year = match edition {
            None => Some("2015"), // Cargo's default when the edition is omitted.
            Some(value) if value.get("workspace").and_then(toml::Value::as_bool) == Some(true) => {
                workspace.and_then(|ws| ws.get("package")?.get("edition")?.as_str())
            }
            Some(value) => value.as_str(),
        };
        if !matches!(year, Some("2015" | "2018" | "2021")) {
            return false;
        }
    }
    [
        own.get("dependencies"),
        own.get("dev-dependencies")
            .or_else(|| own.get("dev_dependencies")),
    ]
    .into_iter()
    .flatten()
    .any(|table| table.get("claims").is_some())
}

/// Read Cargo's version requirement in an unconditional declaration. Keep
/// optional/feature-dependent or otherwise unfamiliar declarations opaque.
fn doctest_claims_requirement(spec: &toml::Value, workspace: Option<&toml::Table>) -> bool {
    let version = match spec {
        toml::Value::String(version) => version.as_str(),
        toml::Value::Table(table) if table.len() == 1 => {
            if table.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
                return workspace
                    .and_then(|ws| ws.get("dependencies")?.get("claims"))
                    .is_some_and(|inherited| doctest_claims_requirement(inherited, None));
            }
            let Some(version) = table.get("version").and_then(toml::Value::as_str) else {
                return false;
            };
            version
        }
        _ => return false,
    };
    semver::VersionReq::parse(version).is_ok()
}

/// Every dependency table of one manifest, including `[target.*]` ones.
fn dependency_tables(manifest: &toml::Table) -> Vec<&toml::Table> {
    dependency_scopes(manifest)
        .flat_map(|scope| {
            DEPENDENCY_TABLES
                .iter()
                .filter_map(|name| scope.get(*name)?.as_table())
        })
        .collect()
}

fn dependency_scopes(manifest: &toml::Table) -> impl Iterator<Item = &toml::Table> {
    let targets = manifest
        .get("target")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flat_map(|targets| targets.values())
        .filter_map(toml::Value::as_table);
    std::iter::once(manifest).chain(targets)
}

/// A plain registry declaration's version requirement, or `None` when the
/// declaration is not plain. A table without `version` is Cargo's `*`; a
/// non-string `version` is not plain.
fn plain(spec: &toml::Value, krate: &str, workspace: Option<&toml::Table>) -> Option<String> {
    match spec {
        toml::Value::String(requirement) => Some(requirement.clone()),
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
                if !table
                    .keys()
                    .all(|key| key == "workspace" || PLAIN_KEYS.contains(&key.as_str()))
                {
                    return None;
                }
                return plain(inherited?, krate, None);
            }
            if !table.keys().all(|key| PLAIN_KEYS.contains(&key.as_str())) {
                return None;
            }
            match table.get("version") {
                None => Some("*".to_string()),
                Some(version) => version.as_str().map(str::to_string),
            }
        }
        _ => None,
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
/// unreadable or unparsable config fails closed too, and so does one that is
/// not a regular file or exceeds the metadata TOML cap: a FIFO blocked the
/// read and a link to `/dev/zero` grew it without bound (#17514).
pub(super) fn config_mentions(directory: &Path, krate: &str) -> bool {
    let hyphenated = krate.replace('_', "-");
    ["config.toml", "config"].iter().any(|name| {
        match crate::bounded_input::read_metadata_toml(directory.join(".cargo").join(name)) {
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
    crate::testing::checkout_temp_dir().join(format!(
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

mod requirement;
#[cfg(test)]
mod tests;
