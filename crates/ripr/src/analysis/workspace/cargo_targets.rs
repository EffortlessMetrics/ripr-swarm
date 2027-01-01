//! Cargo target enumeration for source-role confirmation (#3283).
//!
//! ripr never ran Cargo target discovery: `[[test]]` and `[[bench]]`
//! entries were invisible, so an explicit `path = "src/contract_test.rs"`
//! target could not confirm evidence role outside the default `tests/`
//! and `benches/` layouts. This module reads the package manifests that
//! own the analyzed files and extracts exactly the target declarations
//! the source-role model consumes.
//!
//! Bounded scope, stated so the gate does not overclaim:
//!
//! - Only explicit `path = ...` entries on `[[test]]` and `[[bench]]`
//!   targets are extracted. Autodiscovered targets live under `tests/`
//!   and `benches/` by construction, which the layout rules already
//!   classify.
//! - `autotests = false` / `autobenches = false` only suppress
//!   *autodiscovery*; explicit targets remain valid, so the flags are
//!   read but do not change classification.
//! - Malformed manifests never fail analysis: an unreadable or invalid
//!   `Cargo.toml` yields no declared targets for that package, and the
//!   layout rules keep applying (fail-closed toward production, which is
//!   the conservative direction — over-excluding production files is the
//!   named risk of #3283).
//! - Paths are workspace-relative-resolved against the manifest's
//!   directory, then normalized so Windows and POSIX compare equal.
//!
//! ## Metadata-sourced harness validation (#3608, reworked by #3634)
//!
//! The `custom_harness` verdict sources its workspace membership and its
//! test-target inventory from `cargo metadata` itself instead of a
//! manifest TOML emulation: one bounded `cargo metadata --no-deps
//! --offline` probe per batch reports cargo's own member resolution
//! (glob and character-class member patterns, exclude handling, and
//! every path-dependency form including `[workspace.dependencies]`
//! inheritance) and every test target cargo would compile. The `harness`
//! flag is absent from metadata output by construction (verified on the
//! pinned toolchain), so the flag premise still comes from parsing the
//! owning package manifest. Metadata does carry the per-target `test`
//! flag: `[[test]] test = false` stays `kind = ["test"]` but `cargo test`
//! skips it, so the inventory must not treat that target as
//! `HarnessEnabled` (#7265). Metadata also retains `required-features`
//! while `cargo test` skips a target whose required features are not in
//! the analyzed set. That set is cargo's package defaults — the same
//! `cargo metadata --no-deps --offline` probe does not thread
//! `--features` / `--all-features` (#7266) — unified across the workspace:
//! ripr reads a workspace-wide `cargo test`, so a member also gets the
//! features other members' path dependencies on it request (#15079). An unavailable probe — no
//! cargo binary, a workspace cargo rejects, or an unreadable probe
//! output — fails closed to `manifest_unavailable`: a registration
//! grants nothing, never over-credits.

use crate::analysis::committed_source::is_file_at;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::source_role::SourceRoleContext;

/// Declared explicit target paths for one workspace, keyed by nothing —
/// a flat set is all the role model needs.
#[derive(Clone, Debug, Default)]
pub(crate) struct DeclaredCargoTargets {
    pub(crate) tests: BTreeSet<PathBuf>,
    pub(crate) benches: BTreeSet<PathBuf>,
    /// The build script Cargo compiles for this package, if any.
    pub(crate) build_script: Option<PathBuf>,
    /// Explicit `path = ...` entries of the `[lib]` table and the
    /// `[[bin]]` array: production crate roots that may sit outside any
    /// `src` layout (`[lib] path = "lib/foo.rs"`).
    pub(crate) production_roots: BTreeSet<PathBuf>,
    /// An explicit library root whose directory cannot stand in for its modules.
    manifest_side_lib: Option<PathBuf>,
}

/// Read `path = ...` entries from the `[[test]]` and `[[bench]]` arrays
/// of one manifest. `manifest_dir` is the directory containing the
/// `Cargo.toml`; declared paths resolve relative to it.
pub(crate) fn declared_targets_from_manifest(
    manifest_text: &str,
    manifest_dir: &Path,
) -> DeclaredCargoTargets {
    let mut targets = DeclaredCargoTargets::default();
    let Ok(value) = toml::from_str::<toml::Value>(manifest_text) else {
        return targets;
    };
    collect_explicit_paths(value.get("test"), manifest_dir, &mut targets.tests);
    collect_explicit_paths(value.get("bench"), manifest_dir, &mut targets.benches);
    collect_explicit_paths(
        value.get("bin"),
        manifest_dir,
        &mut targets.production_roots,
    );
    if let Some(path) = value
        .get("lib")
        .and_then(|lib| lib.get("path"))
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
    {
        let target = normalize(&manifest_dir.join(path));
        let resolved = lexical(&target);
        let package = lexical(&normalize(manifest_dir));
        if value.get("package").is_some()
            && resolved.parent() == Some(&package)
            && super::module_graph::library_child_path(&package, &package.join(path)).as_deref()
                == Some(resolved.as_path())
        {
            targets.manifest_side_lib = Some(resolved);
        }
        targets.production_roots.insert(target);
    }
    targets.build_script = build_script_from_manifest(&value, manifest_dir);
    targets
}

/// Cargo's build-script resolution for one package manifest: no
/// `[package]` (a virtual workspace) builds nothing; `build = false`
/// disables the script; `build = "path"` names it; otherwise (`build`
/// absent or `true`) Cargo builds `build.rs` when that file exists.
fn build_script_from_manifest(value: &toml::Value, manifest_dir: &Path) -> Option<PathBuf> {
    let package = value.get("package")?;
    let path = match package.get("build") {
        Some(toml::Value::Boolean(false)) => return None,
        Some(toml::Value::String(path)) => manifest_dir.join(path.trim()),
        Some(toml::Value::Boolean(true)) | None => {
            let default = manifest_dir.join("build.rs");
            if !is_file_at(&default) {
                return None;
            }
            default
        }
        Some(_) => return None,
    };
    Some(normalize(&path))
}

pub(super) fn collect_explicit_paths(
    target_entries: Option<&toml::Value>,
    manifest_dir: &Path,
    out: &mut BTreeSet<PathBuf>,
) {
    let Some(entries) = target_entries.and_then(|value| value.as_array()) else {
        return;
    };
    for entry in entries {
        let Some(path) = entry.get("path").and_then(|value| value.as_str()) else {
            continue;
        };
        let path = path.trim();
        if path.is_empty() {
            continue;
        }
        out.insert(normalize(&manifest_dir.join(path)));
    }
}

/// One declared Cargo test target with its effective `harness` flag
/// (#3608): the parsed Cargo target metadata the harness-registry
/// validation consumes. `harness` carries Cargo's default (`true`) when
/// the manifest omits the key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeclaredCargoTestTarget {
    pub(crate) path: PathBuf,
    pub(crate) harness: bool,
    /// The declared target name for a name-only entry. The cargo target
    /// name is the identity that proves cargo retained this entry: a
    /// name-only declaration whose ambiguous dual layout made cargo drop
    /// the target never reaches the flag matcher, even when another
    /// explicit entry claims one of the same layout paths (#3637 review).
    pub(crate) name: Option<String>,
}

/// Enumerate every `[[test]]` target of one manifest with its effective
/// `harness` flag (#3608). Two entry shapes contribute:
///
/// - an explicit `path = ...` entry contributes exactly its resolved path
///   and matches the metadata target by that path;
/// - a name-only entry (no `path`) carries its declared name and matches
///   the metadata target by that name (#3637 review): cargo resolves the
///   entry itself to `tests/<name>.rs` or `tests/<name>/main.rs` — with
///   only the directory layout on disk it reports the directory shape as
///   the entry's source path (verified against `cargo metadata` 1.95.0) —
///   and with both layouts on disk it drops the target entirely, so only
///   the name match can prove cargo retained the entry.
///
/// The flag is the entry's `harness` key when present, Cargo's `true`
/// default otherwise. Entries with neither a name nor a path contribute
/// nothing (fail closed). Malformed manifests yield no targets.
/// Text-taking test form of the parsed-value core; the verdict path
/// parses each manifest once and calls
/// [`declared_test_targets_with_harness_from_value`] directly.
#[cfg(test)]
pub(crate) fn declared_test_targets_with_harness_from_manifest(
    manifest_text: &str,
    manifest_dir: &Path,
) -> Vec<DeclaredCargoTestTarget> {
    match toml::from_str::<toml::Value>(manifest_text) {
        Ok(value) => declared_test_targets_with_harness_from_value(&value, manifest_dir),
        Err(_) => Vec::new(),
    }
}

/// The parsed-manifest core of [`declared_test_targets_with_harness_from_manifest`].
/// The verdict path parses each owning manifest once and reuses the value
/// here (#3608 review): the manifest is only the `harness`-flag source —
/// target identity itself comes from the `cargo metadata` inventory
/// (#3634) — so both explicit `path = ...` entries and name-only entries
/// resolved to their autodiscovery shape contribute.
fn declared_test_targets_with_harness_from_value(
    value: &toml::Value,
    manifest_dir: &Path,
) -> Vec<DeclaredCargoTestTarget> {
    let Some(entries) = value.get("test").and_then(|value| value.as_array()) else {
        return Vec::new();
    };
    let mut targets = Vec::new();
    for entry in entries {
        let harness = entry
            .get("harness")
            .and_then(|value| value.as_bool())
            .unwrap_or(true);
        if let Some(path) = entry.get("path").and_then(|value| value.as_str()) {
            let path = path.trim();
            if path.is_empty() {
                continue;
            }
            targets.push(DeclaredCargoTestTarget {
                path: lexical(&normalize(&manifest_dir.join(path))),
                harness,
                name: None,
            });
            continue;
        }
        let Some(name) = entry.get("name").and_then(|value| value.as_str()) else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        // A name-only entry matches cargo's retained target by NAME, not
        // by a synthesized layout path (#3637 review): cargo resolves the
        // entry to `tests/<name>.rs` or `tests/<name>/main.rs` itself and
        // reports that src_path; with both on disk it drops the target
        // entirely, and only the metadata-side name proves the entry was
        // retained. The path field stays the conventional file layout for
        // display and test ergonomics only.
        targets.push(DeclaredCargoTestTarget {
            path: lexical(&normalize(&manifest_dir.join(format!("tests/{name}.rs")))),
            harness,
            name: Some(name.to_string()),
        });
    }
    targets
}

/// The verdict of one registered harness target against the workspace's
/// Cargo target metadata (#3608; metadata-sourced since #3634).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CargoHarnessVerdict {
    /// The path is a declared `[[test]]` target whose effective
    /// `harness` flag is `false`: the registration's premise holds.
    HarnessDisabled,
    /// The path is a known Cargo test target (explicit entry or package
    /// autodiscovery) whose effective `harness` flag is `true`, whose
    /// metadata `test` flag is not `false`, and whose `required-features`
    /// are met under cargo defaults: the libtest harness still collects
    /// the file, so the `harness = false` premise of a custom-harness
    /// registration does not hold.
    HarnessEnabled,
    /// The workspace's Cargo metadata declares no live test target for
    /// this path: nothing in the workspace compiles the file as a test,
    /// or every matching `kind = ["test"]` target is skipped by
    /// `cargo test` because `test = false` (#7265) or because
    /// `required-features` are unmet under cargo defaults (#7266).
    NotDeclared,
    /// No premise about the target can be established: the metadata
    /// probe was unavailable (no cargo binary, a workspace cargo rejects,
    /// or an unreadable probe output), an owning manifest could not be
    /// read or parsed, or the same path is claimed by manifests with
    /// conflicting `harness` flags.
    ManifestUnavailable,
}

/// One analysis pass's parsed owning manifests plus the metadata probe:
/// `cargo metadata` runs at most once per batch and each manifest is read
/// and parsed at most once, so a batch of registrations in one workspace
/// costs one probe, not one per registration.
#[derive(Default)]
pub(crate) struct ManifestInventory {
    manifests: BTreeMap<PathBuf, OwnedManifest>,
    metadata: MetadataState,
}

/// One `kind = ["test"]` metadata owner for a resolved source path
/// (#3634, `test` flag since #7265).
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct MetadataTestOwner {
    manifest_dir: PathBuf,
    name: String,
    /// Whether `cargo test` collects this owner under the analyzed
    /// feature set. `false` when metadata `test` is false (#7265) or
    /// when `required-features` are unmet under cargo defaults (#7266),
    /// even though `kind` stays `["test"]`.
    test_enabled: bool,
}

/// Lookup of one registration path against the metadata inventory.
enum InventoryLookup<T> {
    Unavailable,
    Missing,
    Present(Vec<T>),
}

/// Whether `cargo test` runs the libtest unit tests a crate root's module
/// tree compiles, for one metadata target whose `src_path` is that root
/// (#14962).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum CrateRootTestRun {
    /// A `lib`-family, `bin`, `example`, `bench` or `test` target that
    /// `cargo test` builds and runs as a libtest binary: metadata `test` is
    /// true and its `required-features` hold under cargo defaults
    /// (`[[example]] test = true` runs the example's tests, #14972, and
    /// `[[bench]] test = true` the bench's, #15262).
    Runs,
    /// A `lib`-family, `bin`, `example` or `bench` target that `cargo test`
    /// does not run as a libtest binary: metadata `test` is false (`[lib]
    /// test = false`, `[[bin]] test = false`, an example's or a bench's
    /// default `test = false`, #14972, #15262) or its `required-features`
    /// are unmet under cargo defaults. `cargo test` still builds such an
    /// example as a plain executable and does not build such a bench at
    /// all, so their `#[test]` functions never run.
    Skipped,
    /// A [`Skipped`](Self::Skipped) target of kind `example` or `bench`
    /// (#14972 review, #15262). Its skip is the same, but a running target
    /// can mount such a root (`mod m { include!("../examples/demo.rs"); }`)
    /// where no indexed edge shows it, so the skip pass puts the root under
    /// the workspace mount scan.
    SkippedStandalone,
    /// Any other owner: a skipped `test` target, whose skip the existing
    /// `cargo_test_collection_skipped` query and the #8016 file drop own
    /// (#7265, #7266), and every `custom-build` target, which runs no
    /// tests. It never establishes a skip.
    Unmodeled,
}

impl CrateRootTestRun {
    /// Both skipped forms: `cargo test` runs no unit test from the root.
    fn is_skipped(self) -> bool {
        matches!(self, Self::Skipped | Self::SkippedStandalone)
    }
}

/// The parsed `cargo metadata` view: the `kind = ["test"]` owner map the
/// harness verdict consumes (#3634) and, keyed the same way, every
/// target's `cargo test` run state for crate-root unit tests (#14962).
#[derive(Default)]
struct MetadataInventory {
    tests: BTreeMap<PathBuf, Vec<MetadataTestOwner>>,
    crate_roots: BTreeMap<PathBuf, Vec<CrateRootTestRun>>,
    /// Every workspace member's package directory, as cargo reports it
    /// (#14962 review: the mount scan reads every member's sources).
    package_dirs: BTreeSet<PathBuf>,
    /// Default-enabled features per member package from the same metadata
    /// document (#15079), retained for committed name-only recovery (#16054).
    member_features: BTreeMap<PathBuf, MemberFeatures>,
}

/// The lazily initialized `cargo metadata` view of the analyzed workspace
/// (#3634). `Failed` records an unavailable probe so the whole batch
/// fails closed instead of re-spawning per verdict. Cheap to clone: one
/// run shares one parsed inventory across its batches (#18102).
#[derive(Clone, Default)]
enum MetadataState {
    #[default]
    Unloaded,
    Failed,
    WorkspaceMembershipRejected,
    /// Workspace test targets keyed by their lexically resolved source
    /// path; each entry lists the owning package manifest directories
    /// with the cargo target name (#3637 review), metadata `test` flag
    /// (#7265), and default-feature `required-features` satisfaction
    /// (#7266).
    Loaded(std::sync::Arc<MetadataInventory>),
}

/// The memoized parse outcome for one owning manifest directory.
#[derive(Clone)]
enum OwnedManifest {
    /// No manifest exists at this directory.
    Absent,
    /// The manifest exists but could not be read or parsed.
    Unresolvable,
    Parsed {
        root: PathBuf,
        value: toml::Value,
    },
}

impl ManifestInventory {
    /// The Cargo target metadata verdict for one registered harness
    /// target path. `workspace_root` anchors the metadata probe; the
    /// registration target is workspace-relative.
    ///
    /// Ownership is cargo's own (#3634): the batch runs one bounded
    /// `cargo metadata --no-deps --offline` probe against the analysis
    /// root, and its `packages[].targets[]` inventory is the authority
    /// for both workspace membership and test-target identity. This
    /// resolves exactly the shapes the previous manifest TOML emulation
    /// approximated — `[workspace.members]` globs including
    /// character classes, `[workspace.exclude]` (cargo treats exclude
    /// patterns as literal path prefixes; a wildcard component matches no
    /// member), `[workspace.dependencies]` inheritance, and dev- and
    /// build-path dependencies. A target missing from the inventory, or
    /// present only with metadata `test = false`, or whose
    /// `required-features` are unmet under cargo defaults, is
    /// `NotDeclared`: `cargo test` does not collect it (#7265, #7266).
    /// A live target resolves its `harness` flag from the owning
    /// manifest's `[[test]]` entries (explicit `path` spellings and
    /// name-only defaults alike), because metadata output omits the
    /// `harness` field by construction. Conflicting flags across owning
    /// manifests — the same path claimed by two packages — are
    /// ambiguous and fail closed.
    pub(crate) fn verdict(
        &mut self,
        workspace_root: &Path,
        registration_target: &Path,
    ) -> CargoHarnessVerdict {
        let (explicit_path, lookup) = self.lookup_test_owners(workspace_root, registration_target);
        let owners = match lookup {
            InventoryLookup::Unavailable => {
                return CargoHarnessVerdict::ManifestUnavailable;
            }
            InventoryLookup::Missing => {
                return CargoHarnessVerdict::NotDeclared;
            }
            InventoryLookup::Present(owners) => owners,
        };
        let live: Vec<MetadataTestOwner> = owners
            .into_iter()
            .filter(|owner| owner.test_enabled)
            .collect();
        if live.is_empty() {
            // Metadata still lists `kind = ["test"]`, but every owner is
            // skipped by cargo test (`test = false` or unmet
            // `required-features`): libtest does not collect the file.
            return CargoHarnessVerdict::NotDeclared;
        }
        let mut flags: Vec<bool> = Vec::new();
        for owner in &live {
            match self.manifest_at(&owner.manifest_dir) {
                OwnedManifest::Parsed { root, value } => {
                    for target in declared_test_targets_with_harness_from_value(&value, &root) {
                        // Identity, not tokens (#3637 review): a
                        // name-only entry matches by its declared name —
                        // the cargo target name proves cargo retained it
                        // — while an explicit-path entry matches by its
                        // exact path (the metadata src_path of an
                        // explicit target is its declared path). A
                        // declaration cargo dropped from the inventory
                        // (ambiguous dual layout) therefore cannot
                        // contribute its flag to a live target that
                        // another entry owns.
                        let matched = match &target.name {
                            Some(name) => name == &owner.name,
                            None => explicit_path.as_ref() == Some(&target.path),
                        };
                        if matched {
                            flags.push(target.harness);
                        }
                    }
                }
                // The owning manifest cannot be read or parsed: the
                // `harness` premise is unestablishable even though
                // metadata names the target.
                OwnedManifest::Absent | OwnedManifest::Unresolvable => {
                    return CargoHarnessVerdict::ManifestUnavailable;
                }
            }
        }
        let Some(first) = flags.first().copied() else {
            // Metadata credits the target through package autodiscovery
            // and no manifest entry names it: the libtest harness default
            // applies, so the `harness = false` premise does not hold.
            return CargoHarnessVerdict::HarnessEnabled;
        };
        if flags.iter().all(|flag| *flag == first) {
            if first {
                CargoHarnessVerdict::HarnessEnabled
            } else {
                CargoHarnessVerdict::HarnessDisabled
            }
        } else {
            // Two owning manifests declare the same path with different
            // `harness` flags; which compilation unit collects the file
            // is not statically decidable here.
            CargoHarnessVerdict::ManifestUnavailable
        }
    }

    /// True only when cargo metadata lists this path as a test target
    /// and every owning package is skipped by `cargo test` (`test =
    /// false` or unmet `required-features` under cargo defaults).
    /// Unavailable metadata and paths cargo does not list are not an
    /// established skip: root autodiscovered `tests/<name>.rs` must not
    /// lose credit when the probe is missing (#7125), and undeclared
    /// unbuilt files stay #6965's drop.
    pub(crate) fn cargo_test_collection_skipped(
        &mut self,
        workspace_root: &Path,
        registration_target: &Path,
    ) -> bool {
        match self
            .lookup_test_owners(workspace_root, registration_target)
            .1
        {
            InventoryLookup::Present(owners) => owners.iter().all(|owner| !owner.test_enabled),
            InventoryLookup::Unavailable | InventoryLookup::Missing => false,
        }
    }

    /// True only when cargo metadata lists `crate_root` as the `src_path`
    /// of at least one target and `cargo test` runs none of them (#14962):
    /// every owner is a `lib`-family, `bin`, `example` or `bench` target
    /// with metadata `test = false` or unmet default-feature
    /// `required-features`. The libtest unit tests that root's module tree
    /// compiles then never run (`[lib] test = false` prints `running 0
    /// tests`). Unavailable metadata, a path cargo does not list, and any
    /// `custom-build` owner are not an established skip, and neither is
    /// a skipped `[[test]]` owner: `cargo_test_collection_skipped` owns it.
    pub(crate) fn crate_root_unit_tests_skipped(
        &mut self,
        workspace_root: &Path,
        crate_root: &Path,
    ) -> bool {
        match self
            .lookup_in(workspace_root, crate_root, |inventory| {
                &inventory.crate_roots
            })
            .1
        {
            InventoryLookup::Present(runs) => {
                !runs.is_empty() && runs.iter().all(|run| run.is_skipped())
            }
            InventoryLookup::Unavailable | InventoryLookup::Missing => false,
        }
    }

    /// True when cargo metadata lists `path` as the `src_path` of a target
    /// that is not an established skip (#14962 review): a live or unmodeled
    /// target (a `[[test]] path`, a `build` script, a `test = true` bench or
    /// example) may compile the file's tests. Unavailable metadata is
    /// doubt; a path cargo does not list is no target.
    pub(crate) fn crate_root_may_run(&mut self, workspace_root: &Path, path: &Path) -> bool {
        match self
            .lookup_in(workspace_root, path, |inventory| &inventory.crate_roots)
            .1
        {
            InventoryLookup::Present(runs) => runs.iter().any(|run| !run.is_skipped()),
            InventoryLookup::Unavailable => true,
            InventoryLookup::Missing => false,
        }
    }

    /// True when cargo metadata lists `crate_root` as the `src_path` of a
    /// skipped `example` or `bench` target (#14972 review, #15262). The skip
    /// pass then asks the workspace mount scan about the root, as it does
    /// for an undiscovered one: an example or bench is no target another
    /// crate builds, so a running target that names the file may compile
    /// its tests.
    pub(crate) fn crate_root_skipped_example_or_bench(
        &mut self,
        workspace_root: &Path,
        crate_root: &Path,
    ) -> bool {
        match self
            .lookup_in(workspace_root, crate_root, |inventory| {
                &inventory.crate_roots
            })
            .1
        {
            InventoryLookup::Present(runs) => runs.contains(&CrateRootTestRun::SkippedStandalone),
            InventoryLookup::Unavailable | InventoryLookup::Missing => false,
        }
    }

    /// True when cargo metadata loaded, lists the package at `package_dir`
    /// (workspace-relative) as a workspace member, and lists no target of
    /// any kind whose `src_path` is `crate_root` (#14972). Cargo did not
    /// discover the file as a target (`autobins = false`, `autolib = false`
    /// and kin), so `cargo test` builds no crate from it and the unit tests
    /// its module tree compiles never run through it. Unavailable metadata,
    /// a listed path, and a package cargo does not list are never
    /// undiscovered.
    pub(crate) fn crate_root_undiscovered(
        &mut self,
        workspace_root: &Path,
        crate_root: &Path,
        package_dir: &Path,
    ) -> bool {
        let (_, lookup) = self.lookup_in(workspace_root, crate_root, |inventory| {
            &inventory.crate_roots
        });
        if !matches!(lookup, InventoryLookup::Missing) {
            return false;
        }
        let MetadataState::Loaded(inventory) = &self.metadata else {
            return false;
        };
        let joined = workspace_root.join(package_dir);
        let absolute = std::path::absolute(&joined).unwrap_or(joined);
        let anchored = lexical(&normalize(&crate::analysis::plain_drive_verbatim_path(
            &absolute,
            cfg!(windows),
        )));
        inventory.package_dirs.contains(&anchored)
            || std::fs::canonicalize(&absolute).is_ok_and(|real| {
                inventory.package_dirs.contains(&lexical(&normalize(
                    &crate::analysis::plain_drive_verbatim_path(&real, cfg!(windows)),
                )))
            })
    }

    /// Every workspace member's package directory from cargo metadata
    /// (#14962 review), or `None` when the probe is unavailable. Members are
    /// cargo's own resolution, so a member no index holds is still listed.
    pub(crate) fn workspace_package_dirs(
        &mut self,
        workspace_root: &Path,
    ) -> Option<BTreeSet<PathBuf>> {
        self.ensure_workspace_metadata(workspace_root);
        match &self.metadata {
            MetadataState::Loaded(inventory) => Some(inventory.package_dirs.clone()),
            MetadataState::Unloaded
            | MetadataState::Failed
            | MetadataState::WorkspaceMembershipRejected => None,
        }
    }

    /// Resolve the registration path against cargo's inventory keys.
    /// Two forms are tried: the as-given absolute path, and the real
    /// path behind any symlinks. Cargo echoes the path family it was
    /// given on Windows (a junction root yields alias-form keys,
    /// verified 1.95.0) but canonicalizes symlinks on Unix (#3637
    /// review, demonstrated by the Linux CI run of the alias pin), so
    /// one form alone cannot cover both hosts.
    ///
    /// #7937: both resolved forms go through the shared plain-drive
    /// spelling first. `WorkspaceRootAuthority` canonicalizes its root,
    /// and Windows `fs::canonicalize` returns the verbatim `\\?\` drive
    /// form; carried through here, the anchor's prefix compared as
    /// verbatim against cargo's plain echoed keys, every lookup
    /// missed, and each metadata-owned verdict failed closed (`test =
    /// false` / `required-features` / `harness = false` skips went
    /// unestablished; nested members went uncredited). The two spellings
    /// name the same file, so the anchor compares in the family cargo
    /// echoes — the same rule `finding_location_text` applies to
    /// rendered locations.
    fn lookup_test_owners(
        &mut self,
        workspace_root: &Path,
        registration_target: &Path,
    ) -> (Option<PathBuf>, InventoryLookup<MetadataTestOwner>) {
        self.lookup_in(workspace_root, registration_target, |inventory| {
            &inventory.tests
        })
    }

    fn lookup_in<T: Clone>(
        &mut self,
        workspace_root: &Path,
        registration_target: &Path,
        select: fn(&MetadataInventory) -> &BTreeMap<PathBuf, Vec<T>>,
    ) -> (Option<PathBuf>, InventoryLookup<T>) {
        self.ensure_workspace_metadata(workspace_root);
        let MetadataState::Loaded(inventory) = &self.metadata else {
            return (None, InventoryLookup::Unavailable);
        };
        let key = |path: &Path| {
            lexical(&normalize(&crate::analysis::plain_drive_verbatim_path(
                path,
                cfg!(windows),
            )))
        };
        let joined = workspace_root.join(registration_target);
        let absolute = std::path::absolute(&joined).unwrap_or(joined);
        let anchored = key(&absolute);
        let targets = select(inventory);
        if let Some(owners) = targets.get(&anchored) {
            return (Some(anchored), InventoryLookup::Present(owners.clone()));
        }
        let Some((matched, owners)) = std::fs::canonicalize(&absolute)
            .ok()
            .and_then(|real| targets.get_key_value(&key(&real)))
        else {
            return (None, InventoryLookup::Missing);
        };
        // Only Cargo's selected key may supply the explicit declaration.
        // An alias in the workspace root preserves the configured target
        // suffix. A symlink within that suffix does not.
        let explicit_path = std::fs::canonicalize(workspace_root)
            .ok()
            .map(|root| key(&root.join(registration_target)))
            .filter(|root_anchored| root_anchored == matched);
        (explicit_path, InventoryLookup::Present(owners.clone()))
    }

    /// Initialize the metadata probe once per batch. A failed probe is
    /// recorded as [`MetadataState::Failed`] so every verdict in the
    /// batch fails closed deterministically instead of re-spawning.
    ///
    /// Inside a run-memo scope the probe also runs once per workspace root
    /// for the whole run (#18102): one check builds several indexes, and
    /// each post-processing pass, unreached-file drop and helper gate opened
    /// its own batch, so polkadot-sdk ran the identical `cargo metadata`
    /// seven times (about 0.45 s each plus a 3.5 MB JSON parse). The probe
    /// reads the manifests of the snapshot the installed source overlay
    /// describes, and the loaded inventory also recovers committed name-only test
    /// targets from the current committed-source overlay, so the entry is
    /// keyed by that overlay too (none, or the installed one); a later run
    /// (or LSP refresh) opens a new scope and probes again. On Unix the key is
    /// the root's real path: callers spell one root differently (`.` and the
    /// canonical workspace authority), and cargo reports the same keys from
    /// that directory either way. On Windows cargo echoes the path family it
    /// was given (see [`Self::lookup_in`]), so each spelling keeps its own
    /// probe there.
    fn ensure_workspace_metadata(&mut self, workspace_root: &Path) {
        if matches!(self.metadata, MetadataState::Unloaded) {
            let real_root = if cfg!(windows) {
                workspace_root.to_path_buf()
            } else {
                std::fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.into())
            };
            // Each installed overlay is its own entry: the inventory reads it.
            let overlay = crate::analysis::committed_source::current_overlay()
                .map_or(0, |overlay| std::sync::Arc::as_ptr(&overlay) as usize);
            self.metadata = crate::analysis::syntax::run_memo::memoize(
                crate::analysis::syntax::run_memo::Product::CargoMetadataProbe,
                overlay,
                &format!("{real_root:?}"),
                || run_workspace_cargo_metadata(workspace_root).unwrap_or(MetadataState::Failed),
            );
        }
    }

    /// Cargo explicitly rejected the analyzed package as a nonmember of its
    /// enclosing workspace. Ordinary test discovery cannot run this package.
    pub(crate) fn workspace_membership_rejected(&mut self, workspace_root: &Path) -> bool {
        self.ensure_workspace_metadata(workspace_root);
        matches!(self.metadata, MetadataState::WorkspaceMembershipRejected)
    }

    fn manifest_at(&mut self, dir: &Path) -> OwnedManifest {
        if !is_file_at(&dir.join("Cargo.toml")) {
            return OwnedManifest::Absent;
        }
        if let Some(cached) = self.manifests.get(dir) {
            return cached.clone();
        }
        let parsed = match crate::bounded_input::read_metadata_toml(dir.join("Cargo.toml"))
            .ok()
            .and_then(|text| toml::from_str::<toml::Value>(&text).ok())
        {
            Some(value) => OwnedManifest::Parsed {
                root: dir.to_path_buf(),
                value,
            },
            None => OwnedManifest::Unresolvable,
        };
        self.manifests.insert(dir.to_path_buf(), parsed.clone());
        parsed
    }
}

#[cfg(test)]
thread_local! {
    /// Probes this thread started, for the run-memo pin (#18102).
    static METADATA_PROBE_RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Process-wide probe sequence: parallel batches (test suites, LSP
/// refreshes) must never share a stdout capture file even when their
/// timestamps land in the same clock tick.
static METADATA_PROBE_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The deadline for the one bounded `cargo metadata` probe per batch.
/// `--no-deps --offline` parses workspace manifests only — no network,
/// no dependency resolution, no build scripts — so the deadline exists
/// to fail closed instead of stalling an interactive refresh on a
/// pathological workspace.
const CARGO_METADATA_PROBE_DEADLINE: std::time::Duration = std::time::Duration::from_mins(2);

/// The bounded `cargo metadata` probe command for `workspace_root`, before
/// its output wiring. Split out so its environment is testable (#4734).
fn cargo_metadata_command(workspace_root: &Path) -> std::process::Command {
    let mut command = std::process::Command::new("cargo");
    crate::process_owner::program_path::drop_relative_path_entries(&mut command);
    command
        .args([
            "metadata",
            // The membership refusal below reads Cargo's diagnostic even when
            // the parent process requests color for interactive output.
            "--color",
            "never",
            "--no-deps",
            "--format-version",
            "1",
            "--offline",
        ])
        .arg("--manifest-path")
        // Bare `Cargo.toml`: the process directory below is the
        // workspace root, and a root-prefixed `manifest_path`
        // would be re-resolved against that new directory — a
        // relative analysis root (`some/dir`) would probe
        // `some/dir/some/dir/Cargo.toml` and fail every
        // registration's premise (#3637 review). An absolute path
        // would work, but canonicalize emits `\\?\` verbatim
        // paths on Windows that would leak into the inventory
        // keys.
        .arg("Cargo.toml")
        // Cargo resolves the workspace from the process directory
        // too: without this anchor, a probe for a bare-package
        // root inherits the caller's enclosing workspace and cargo
        // rejects the manifest as "believes it's in a workspace
        // when it's not" (#3634).
        .current_dir(workspace_root)
        .stdin(std::process::Stdio::null());
    // `--offline` is a cargo flag; it does not stop the rustup proxy from
    // downloading a toolchain a `rust-toolchain.toml` pins (#4734).
    crate::process_owner::forbid_rustup_auto_install(&mut command);
    command
}

/// Run `cargo metadata --no-deps --offline` against the analysis root and
/// extract the workspace test-target inventory (#3634). `None` on any
/// unresolvable state: no root manifest, a cargo binary that cannot be
/// spawned, a workspace cargo rejects, a probe that outlives the
/// deadline (terminated and reaped by the shared deadline-aware wait),
/// or output that cannot be read or parsed. Stdout is captured through a
/// temp file rather than a pipe so a large workspace cannot fill the OS
/// pipe buffer and deadlock against the poll; the file is removed on
/// every path.
fn run_workspace_cargo_metadata(workspace_root: &Path) -> Option<MetadataState> {
    use crate::analysis::committed_source::{CargoMetadataRoot, cargo_metadata_root};
    #[cfg(test)]
    METADATA_PROBE_RUNS.with(|runs| runs.set(runs.get() + 1));
    let CargoMetadataRoot::Head(head) = cargo_metadata_root(workspace_root) else {
        // An unknown target keeps its tests' credit, so where the committed
        // manifests cannot be laid out the ones on disk are the better answer.
        return probe_cargo_metadata(workspace_root, None);
    };
    // A toolchain chosen for this directory does not reach the copy, so Cargo
    // can refuse it there and answer here.
    probe_cargo_metadata(workspace_root, Some(&head))
        .or_else(|| probe_cargo_metadata(workspace_root, None))
}

/// The probe behind [`run_workspace_cargo_metadata`], in the copy `head` or in
/// the working tree.
fn probe_cargo_metadata(
    workspace_root: &Path,
    head: Option<&crate::analysis::committed_source::HeadCargoRoot>,
) -> Option<MetadataState> {
    // A repository toolchain `path` would make rustup run the repository's own
    // `cargo`; fail closed like any other unavailable metadata.
    if head.is_none() && crate::config::repository_toolchain_path_pin(workspace_root).is_some() {
        return None;
    }
    let probed = head.map_or(workspace_root, |head| head.path());
    let manifest_path = probed.join("Cargo.toml");
    if !manifest_path.is_file() {
        return None;
    }
    let stdout_path = std::env::temp_dir().join(format!(
        "ripr-cargo-metadata-{}-{}-{}.json",
        std::process::id(),
        METADATA_PROBE_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    ));
    let stderr_path = stdout_path.with_extension("stderr");
    let stderr_file = std::fs::File::create_new(&stderr_path).ok()?;
    let parsed = std::fs::File::create(&stdout_path)
        .ok()
        .and_then(|stdout_file| {
            let mut command = cargo_metadata_command(probed);
            command
                .stdout(std::process::Stdio::from(stdout_file))
                .stderr(stderr_file);
            // The owned-subprocess authority (#3803) keeps the bounded
            // probe's tree termination Job-Object-backed on Windows.
            crate::process_owner::OwnedProcess::spawn(command).ok()
        })
        .and_then(|mut child| {
            let outcome = crate::git::poll_child(
                &mut child,
                Some(CARGO_METADATA_PROBE_DEADLINE),
                "cargo metadata",
            );
            match outcome {
                crate::git::ChildWait::Exited(status) if status.success() => {
                    std::fs::read(&stdout_path)
                        .ok()
                        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                        .map(|mut value| {
                            if let Some(head) = head {
                                head.relocate(&mut value);
                            }
                            let mut inventory = workspace_target_inventory(&value);
                            recover_committed_name_only_tests(workspace_root, &mut inventory);
                            MetadataState::Loaded(std::sync::Arc::new(inventory))
                        })
                }
                crate::git::ChildWait::Exited(status) if status.code() == Some(101) => {
                    // The rejected manifest must be the analysis root. An
                    // unrelated failure is not evidence about this package.
                    use std::io::Read;
                    let mut diagnostic = String::new();
                    std::fs::File::open(&stderr_path)
                        .ok()?
                        .take(8192)
                        .read_to_string(&mut diagnostic)
                        .ok()?;
                    let mut lines = diagnostic.lines().skip_while(|line| {
                        *line
                            != "error: current package believes it's in a workspace when it's not:"
                    });
                    lines.next()?;
                    let rejected = Path::new(lines.next()?.strip_prefix("current:")?.trim());
                    (std::fs::canonicalize(rejected).ok()?
                        == std::fs::canonicalize(&manifest_path).ok()?)
                    .then_some(MetadataState::WorkspaceMembershipRejected)
                }
                // Tree cleanup could not be confirmed after the probe
                // ended abnormally: the wait contract only guarantees a
                // terminated tree for the other non-Exited arms, so the
                // probe result is unusable either way.
                crate::git::ChildWait::CleanupFailed(_) => None,
                _ => None,
            }
        });
    let _ = std::fs::remove_file(&stderr_path);
    let _ = std::fs::remove_file(&stdout_path);
    parsed
}

/// One package's metadata `features` table (name to enables), and whether
/// any part of it could not be read: a present non-object table, a
/// non-array entry, or a non-string item. Unreadable parts are left out.
fn feature_table_with_doubt(package: &serde_json::Value) -> (BTreeMap<String, Vec<String>>, bool) {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let features = match package.get("features") {
        None | Some(serde_json::Value::Null) => return (map, false),
        Some(serde_json::Value::Object(features)) => features,
        Some(_) => return (map, true),
    };
    let mut doubt = false;
    for (name, enables) in features {
        let Some(items) = enables.as_array() else {
            doubt = true;
            continue;
        };
        doubt |= items.iter().any(|item| !item.is_string());
        map.insert(
            name.clone(),
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_string)
                .collect(),
        );
    }
    // Cargo activates a same-named local feature for a strong request on an
    // optional dependency. A required dependency can share a feature's name
    // without enabling it. Metadata uses the rename as the manifest key.
    let optional_keys: BTreeSet<&str> = package["dependencies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|dep| dep["optional"].as_bool() == Some(true))
        .filter_map(|dep| dep["rename"].as_str().or_else(|| dep["name"].as_str()))
        .filter(|key| map.contains_key(*key))
        .collect();
    for enables in map.values_mut() {
        let implicit: Vec<String> = enables
            .iter()
            .filter_map(|item| item.split_once('/'))
            .filter(|(key, _)| optional_keys.contains(key))
            .map(|(key, _)| key.to_string())
            .collect();
        enables.extend(implicit);
    }
    (map, doubt)
}

/// The features a workspace member has under a workspace-wide `cargo test`,
/// or doubt (#15079).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct MemberFeatures {
    enabled: BTreeSet<String>,
    /// A dependency entry that names this member could not be read, so
    /// its requested features are unknown. A `required-features` check
    /// then does not establish a skip.
    doubt: bool,
}

/// One dependency edge from a workspace member to another member, by
/// metadata `path` (#15079).
struct MemberDependency {
    /// The key the dependent's feature table uses for this edge: the
    /// rename when present, otherwise the package name.
    key: String,
    target_dir: PathBuf,
    features: Vec<String>,
    uses_default_features: bool,
    optional: bool,
}

/// Each workspace member's enabled features under one workspace-wide
/// `cargo test`, keyed by lexically resolved manifest directory (#7266,
/// #15079).
///
/// A workspace `cargo test` builds every member with its default features
/// and unifies each package's features across the members it builds. So a
/// member starts from its own `default` closure, then gains every feature
/// that an active normal or dev dependency of another member (or of
/// itself) on it requests: the listed `features`, `default` unless the
/// edge sets `default-features = false`, and `key/feature` or
/// `key?/feature` enables from the dependent's own enabled features. An
/// optional edge is active only when the dependent enables it (`dep:key`,
/// which metadata lists as the implicit `key = ["dep:key"]` feature when no
/// `dep:` syntax hides it, or a `key/feature` enable). An explicit feature
/// that merely shares the dependency's name does not activate it. Requests expand
/// through the receiving member's feature table, and the pass repeats until
/// no set grows, so chains through several members resolve.
///
/// An edge into a proc-macro member is left out: cargo builds a
/// proc-macro for the host, so what another member requests on it (and
/// what those features chain onward) does not reach the tested build. A
/// proc-macro member's own default features still chain to its
/// dependencies, since `cargo test` builds it as a tested root.
///
/// Build dependencies are left out: under resolver 2 a build dependency's
/// features do not unify with the target build that runs the tests (a
/// resolver 1 workspace keeps the under-credit #7266 already had). A
/// platform-specific (`[target.'cfg(..)'.dependencies]`) edge is left out
/// too, because ripr does not evaluate the cfg: a matching platform keeps
/// the base under-credit, and a non-matching one is not re-admitted.
///
/// Doubt fails toward no skip. A dependency entry whose `path` names a
/// member but whose other fields cannot be read, or an unreadable `features`
/// table, marks that member as doubt; an unreadable `dependencies` list or
/// a non-string `path` marks every member, since its target is unknown. The
/// doubt carries over an edge whose request depends on the doubtful
/// member's features (an optional edge, or one its feature table chains
/// through).
fn workspace_enabled_features(packages: &[serde_json::Value]) -> BTreeMap<PathBuf, MemberFeatures> {
    let mut tables: BTreeMap<PathBuf, BTreeMap<String, Vec<String>>> = BTreeMap::new();
    let mut members: BTreeMap<PathBuf, MemberFeatures> = BTreeMap::new();
    let mut proc_macros: BTreeSet<PathBuf> = BTreeSet::new();
    for package in packages {
        if let Some(dir) = package_manifest_dir(package) {
            if is_proc_macro_package(package) {
                proc_macros.insert(lexical(&dir));
            }
            let (table, doubt) = feature_table_with_doubt(package);
            let features = MemberFeatures {
                enabled: expand_default_features(&table),
                doubt,
            };
            members.insert(lexical(&dir), features);
            tables.insert(lexical(&dir), table);
        }
    }
    // Set when a dependency list or entry cannot say which member it names.
    let mut unknown_targets = false;
    let mut edges: Vec<(PathBuf, MemberDependency)> = Vec::new();
    for package in packages {
        let Some(dependent) = package_manifest_dir(package).map(|dir| lexical(&dir)) else {
            continue;
        };
        let dependencies = match package.get("dependencies") {
            None | Some(serde_json::Value::Null) => continue,
            Some(serde_json::Value::Array(dependencies)) => dependencies,
            // Any member could be on the other end of an unreadable list.
            Some(_) => {
                unknown_targets = true;
                continue;
            }
        };
        for dependency in dependencies {
            let target_dir = match dependency.get("path") {
                // A registry or git dependency: no member edge.
                None | Some(serde_json::Value::Null) => continue,
                Some(serde_json::Value::String(path)) => lexical(&normalize(Path::new(path))),
                Some(_) => {
                    unknown_targets = true;
                    continue;
                }
            };
            let Some(target) = members.get_mut(&target_dir) else {
                continue;
            };
            match member_dependency(dependency, target_dir.clone()) {
                // Another member's edge into a proc-macro builds it for the
                // host, apart from the tested build (#15079 review).
                Some(Some(edge)) if proc_macros.contains(&edge.target_dir) => {}
                Some(Some(edge)) => edges.push((dependent.clone(), edge)),
                Some(None) => {}
                None => target.doubt = true,
            }
        }
    }
    if unknown_targets {
        for features in members.values_mut() {
            features.doubt = true;
        }
    }
    loop {
        let mut grew = false;
        for (dependent, edge) in &edges {
            // A dependent in doubt may enable any of its own features, so an
            // edge whose request depends on them carries the doubt over.
            let inherits_doubt = members
                .get(dependent)
                .is_some_and(|features| features.doubt)
                && tables
                    .get(dependent)
                    .is_some_and(|table| edge.optional || mentions_edge(table, &edge.key));
            if inherits_doubt && let Some(target) = members.get_mut(&edge.target_dir) {
                grew |= !target.doubt;
                target.doubt = true;
            }
            let Some(requests) = members
                .get(dependent)
                .and_then(|features| tables.get(dependent).map(|table| (features, table)))
                .and_then(|(features, table)| edge_requests(edge, &features.enabled, table))
            else {
                continue;
            };
            let Some(table) = tables.get(&edge.target_dir) else {
                continue;
            };
            let Some(target) = members.get_mut(&edge.target_dir) else {
                continue;
            };
            let before = target.enabled.len();
            expand_features_into(table, requests, &mut target.enabled);
            grew |= target.enabled.len() != before;
        }
        if !grew {
            break;
        }
    }
    members
}

/// Whether metadata lists a `proc-macro` target for `package`.
fn is_proc_macro_package(package: &serde_json::Value) -> bool {
    package
        .get("targets")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|targets| {
            targets.iter().any(|target| {
                target
                    .get("kind")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|kinds| kinds.iter().any(|kind| kind == "proc-macro"))
            })
        })
}

/// Whether any feature of `table` enables `key` (`dep:key`, `key/feature`
/// or `key?/feature`).
fn mentions_edge(table: &BTreeMap<String, Vec<String>>, key: &str) -> bool {
    table.values().flatten().any(|item| {
        let item = item.trim();
        item.strip_prefix("dep:") == Some(key)
            || item
                .split_once('/')
                .is_some_and(|(dep, _)| dep.trim_end_matches('?') == key)
    })
}

fn package_manifest_dir(package: &serde_json::Value) -> Option<PathBuf> {
    package
        .get("manifest_path")
        .and_then(serde_json::Value::as_str)
        .map(|manifest_path| normalize(Path::new(manifest_path)))
        .and_then(|manifest_path| manifest_path.parent().map(Path::to_path_buf))
}

/// Parse one metadata dependency entry whose `path` is a member. `None` is
/// an unreadable entry (doubt); `Some(None)` is a build dependency, which
/// does not unify into the tested build, or a platform-specific edge.
fn member_dependency(
    dependency: &serde_json::Value,
    target_dir: PathBuf,
) -> Option<Option<MemberDependency>> {
    match dependency.get("kind") {
        None | Some(serde_json::Value::Null) => {}
        Some(serde_json::Value::String(kind)) if kind == "dev" => {}
        Some(serde_json::Value::String(kind)) if kind == "build" => return Some(None),
        Some(_) => return None,
    }
    // A platform-specific edge applies only where its cfg holds, which ripr
    // does not evaluate: it requests nothing (the base reading).
    match dependency.get("target") {
        None | Some(serde_json::Value::Null) => {}
        Some(_) => return Some(None),
    }
    let name = dependency.get("name")?.as_str()?;
    let key = match dependency.get("rename") {
        None | Some(serde_json::Value::Null) => name,
        Some(rename) => rename.as_str()?,
    };
    let features = dependency
        .get("features")?
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_string))
        .collect::<Option<Vec<_>>>()?;
    Some(Some(MemberDependency {
        key: key.to_string(),
        target_dir,
        features,
        uses_default_features: dependency.get("uses_default_features")?.as_bool()?,
        optional: dependency.get("optional")?.as_bool()?,
    }))
}

/// The features `edge` requests on its member under the dependent's
/// `enabled` set, or `None` when the optional edge is not active.
fn edge_requests(
    edge: &MemberDependency,
    enabled: &BTreeSet<String>,
    table: &BTreeMap<String, Vec<String>>,
) -> Option<Vec<String>> {
    let items: Vec<&str> = enabled
        .iter()
        .filter_map(|name| table.get(name))
        .flatten()
        .map(|item| item.trim())
        .collect();
    let mut chained = Vec::new();
    let mut strong_chain = false;
    for item in &items {
        let Some((dep, feature)) = item.split_once('/') else {
            continue;
        };
        if let Some(weak) = dep.strip_suffix('?') {
            if weak == edge.key {
                chained.push(feature.to_string());
            }
        } else if dep == edge.key {
            chained.push(feature.to_string());
            strong_chain = true;
        }
    }
    let active = !edge.optional
        || strong_chain
        || items
            .iter()
            .any(|item| item.strip_prefix("dep:") == Some(edge.key.as_str()));
    if !active {
        return None;
    }
    let mut requests = edge.features.clone();
    if edge.uses_default_features {
        requests.push("default".to_string());
    }
    requests.extend(chained);
    Some(requests)
}

/// Insert `requests` and the local features they transitively enable.
fn expand_features_into(
    table: &BTreeMap<String, Vec<String>>,
    requests: Vec<String>,
    enabled: &mut BTreeSet<String>,
) {
    let mut stack: Vec<String> = requests
        .iter()
        .filter_map(|request| local_feature_enable(request))
        .filter(|request| request != "default" || table.contains_key("default"))
        .collect();
    while let Some(name) = stack.pop() {
        if !enabled.insert(name.clone()) {
            continue;
        }
        if let Some(enables) = table.get(&name) {
            stack.extend(enables.iter().filter_map(|item| local_feature_enable(item)));
        }
    }
}

/// Transitively enable `default` and the local features it names.
/// `dep:` and `dep/feature` enables are not local feature names.
fn expand_default_features(features: &BTreeMap<String, Vec<String>>) -> BTreeSet<String> {
    let mut enabled = BTreeSet::new();
    expand_features_into(features, vec!["default".into()], &mut enabled);
    enabled
}

/// A plain local feature name in the expanded metadata table.
fn local_feature_enable(item: &str) -> Option<String> {
    let item = item.trim();
    (!item.is_empty() && !item.starts_with("dep:") && !item.contains('/')).then(|| item.to_string())
}

/// Whether every `required-features` name is in the member's analyzed
/// set: its own defaults plus what other members request (#7266, #15079).
/// A missing field is no requirement, and a member in doubt establishes no
/// skip. A malformed field fails closed.
fn required_features_satisfied(target: &serde_json::Value, features: &MemberFeatures) -> bool {
    let names: Vec<&str> = match target.get("required-features") {
        None => return true,
        Some(serde_json::Value::Array(items)) => {
            let Some(names) = items
                .iter()
                .map(serde_json::Value::as_str)
                .collect::<Option<Vec<_>>>()
            else {
                return false;
            };
            names
        }
        Some(_) => return false,
    };
    features.doubt || names.iter().all(|name| features.enabled.contains(*name))
}

fn required_features_satisfied_toml(entry: &toml::Value, features: &MemberFeatures) -> bool {
    let names: Vec<&str> = match entry.get("required-features") {
        None => return true,
        Some(toml::Value::Array(items)) => {
            let Some(names) = items
                .iter()
                .map(toml::Value::as_str)
                .collect::<Option<Vec<_>>>()
            else {
                return false;
            };
            names
        }
        Some(_) => return false,
    };
    features.doubt || names.iter().all(|name| features.enabled.contains(*name))
}

/// Restore name-only `[[test]]` targets that `cargo metadata` dropped
/// because the worktree holds both default layouts while `HEAD` holds one
/// (#16054). Cargo reads the worktree; a committed-history run judges target
/// identity from `HEAD`, so a staged or untracked `tests/<name>/main.rs`
/// beside a committed `tests/<name>.rs` (or the reverse) must not take the
/// committed target out of the inventory. Every inventory consumer (harness
/// verdict, collection skip, crate-root run state) then sees the target cargo
/// would list at `HEAD`. Only runs under an installed committed-source
/// overlay. A layout whose `HEAD` presence cannot be read, a name that both
/// or neither layout holds at `HEAD`, and a name metadata already lists for
/// the package are left as cargo reported them.
fn recover_committed_name_only_tests(workspace_root: &Path, inventory: &mut MetadataInventory) {
    use crate::analysis::committed_source;
    if committed_source::current_overlay().is_none() {
        return;
    }
    // Metadata keys are absolute; the analysis root may be relative (`.`).
    let joined = workspace_root.to_path_buf();
    let absolute_root = lexical(&normalize(&crate::analysis::plain_drive_verbatim_path(
        &std::path::absolute(&joined).unwrap_or(joined),
        cfg!(windows),
    )));
    let canonical_root = std::fs::canonicalize(workspace_root).ok().map(|real| {
        lexical(&normalize(&crate::analysis::plain_drive_verbatim_path(
            &real,
            cfg!(windows),
        )))
    });
    let package_dirs: Vec<PathBuf> = inventory.package_dirs.iter().cloned().collect();
    for package_dir in package_dirs {
        let Some(relative) = package_dir
            .strip_prefix(&absolute_root)
            .ok()
            .or_else(|| package_dir.strip_prefix(canonical_root.as_ref()?).ok())
            .map(Path::to_path_buf)
        else {
            continue;
        };
        let Some(text) =
            committed_source::read_cargo_manifest(workspace_root, &relative.join("Cargo.toml"))
                .ok()
                .flatten()
                .and_then(|bytes| String::from_utf8(bytes).ok())
        else {
            continue;
        };
        let Ok(value) = toml::from_str::<toml::Value>(&text) else {
            continue;
        };
        let Some(entries) = value.get("test").and_then(toml::Value::as_array) else {
            continue;
        };
        let features = inventory
            .member_features
            .get(&package_dir)
            .cloned()
            .unwrap_or_default();
        for entry in entries {
            if entry.get("path").is_some() {
                continue;
            }
            let Some(name) = entry
                .get("name")
                .and_then(toml::Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
            else {
                continue;
            };
            let already_listed = inventory
                .tests
                .values()
                .flatten()
                .any(|owner| lexical(&owner.manifest_dir) == package_dir && owner.name == name);
            if already_listed {
                continue;
            }
            let present = |layout: &str| {
                committed_source::head_regular_file_present(
                    workspace_root,
                    &workspace_root.join(&relative).join(layout),
                )
            };
            let resolved = match (
                present(&format!("tests/{name}.rs")),
                present(&format!("tests/{name}/main.rs")),
            ) {
                (Some(true), Some(false)) => package_dir.join(format!("tests/{name}.rs")),
                (Some(false), Some(true)) => package_dir.join("tests").join(name).join("main.rs"),
                _ => continue,
            };
            let key = lexical(&normalize(&resolved));
            let metadata_test = entry
                .get("test")
                .and_then(toml::Value::as_bool)
                .unwrap_or(true);
            let test_enabled = metadata_test && required_features_satisfied_toml(entry, &features);
            inventory
                .crate_roots
                .entry(key.clone())
                .or_default()
                .push(crate_root_test_run(&["test"], test_enabled));
            inventory
                .tests
                .entry(key)
                .or_default()
                .push(MetadataTestOwner {
                    manifest_dir: package_dir.clone(),
                    name: name.to_string(),
                    test_enabled,
                });
        }
    }
}

/// The workspace test-target inventory from parsed `cargo metadata`
/// (#3634). With `--no-deps`, `packages` is exactly the workspace member
/// set — cargo's own membership resolution. Each `kind: ["test"]` target
/// contributes its lexically resolved `src_path` (Cargo 1.95 may
/// normalize declared `..` segments in `src_path`; lexical collapse on
/// both sides covers either spelling) mapped to the owning package's
/// manifest directory, the cargo target name, and the metadata `test`
/// flag (#7265). The name is the identity that ties a metadata target
/// back to the manifest entry cargo retained, so a declaration cargo
/// dropped from its inventory cannot contribute its flag to a live
/// target (#3637 review). `required-features` is compared against the
/// package's default-enabled features from the same metadata document
/// (#7266), unified with what other members request
/// ([`workspace_enabled_features`], #15079): the probe does not pass
/// `--features` / `--all-features`.
/// Every target, of any kind, also records its crate-root unit-test run
/// state under the same key form (#14962).
fn workspace_target_inventory(value: &serde_json::Value) -> MetadataInventory {
    let mut owners: BTreeMap<PathBuf, Vec<MetadataTestOwner>> = BTreeMap::new();
    let mut crate_roots: BTreeMap<PathBuf, Vec<CrateRootTestRun>> = BTreeMap::new();
    let mut package_dirs: BTreeSet<PathBuf> = BTreeSet::new();
    let Some(packages) = value.get("packages").and_then(serde_json::Value::as_array) else {
        return MetadataInventory::default();
    };
    let member_features = workspace_enabled_features(packages);
    for package in packages {
        let Some(manifest_dir) = package_manifest_dir(package) else {
            continue;
        };
        package_dirs.insert(lexical(&manifest_dir));
        let Some(targets) = package.get("targets").and_then(serde_json::Value::as_array) else {
            continue;
        };
        let features = member_features
            .get(&lexical(&manifest_dir))
            .cloned()
            .unwrap_or_default();
        for target in targets {
            let kinds: Vec<&str> = target
                .get("kind")
                .and_then(serde_json::Value::as_array)
                .map(|kinds| kinds.iter().filter_map(serde_json::Value::as_str).collect())
                .unwrap_or_default();
            let Some(src_path) = target.get("src_path").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let metadata_test = target
                .get("test")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true);
            let test_enabled = metadata_test && required_features_satisfied(target, &features);
            let key = lexical(&normalize(Path::new(src_path)));
            crate_roots
                .entry(key.clone())
                .or_default()
                .push(crate_root_test_run(&kinds, test_enabled));
            if !kinds.contains(&"test") {
                continue;
            }
            let Some(name) = target.get("name").and_then(serde_json::Value::as_str) else {
                continue;
            };
            owners.entry(key).or_default().push(MetadataTestOwner {
                manifest_dir: manifest_dir.clone(),
                name: name.to_string(),
                test_enabled,
            });
        }
    }
    for entry in owners.values_mut() {
        entry.sort();
        entry.dedup();
    }
    MetadataInventory {
        tests: owners,
        crate_roots,
        package_dirs,
        member_features,
    }
}

/// The crate-root unit-test run state of one metadata target (#14962).
/// `cargo test` builds a `lib`-family, `bin`, `example`, `bench` or `test` target as
/// a libtest binary exactly when its effective `test` flag holds, so a live
/// one of those kinds `Runs`. Only `lib`-family, `bin`, `example` and `bench`
/// targets establish a skip: a skipped `test` target already has its owner
/// (#7265, #8016). An example defaults to `test = false`, and plain `cargo
/// test` then builds it without its tests (#14972); `cargo test --examples`
/// is an explicit opt-in, as `cargo test --lib` is for a `test = false`
/// library. A bench defaults to `test = false` too, and plain `cargo test`
/// does not build it, so its `#[test]` functions never run there (#15262);
/// `cargo bench` and `cargo test --benches` are other commands. A build
/// script runs no tests, so that kind never establishes a skip.
fn crate_root_test_run(kinds: &[&str], test_enabled: bool) -> CrateRootTestRun {
    let unit = |kind: &&str| {
        matches!(
            *kind,
            "lib"
                | "rlib"
                | "dylib"
                | "cdylib"
                | "staticlib"
                | "proc-macro"
                | "bin"
                | "example"
                | "bench"
        )
    };
    let runs_when_enabled = |kind: &&str| unit(kind) || *kind == "test";
    if kinds.is_empty() || !kinds.iter().all(runs_when_enabled) {
        CrateRootTestRun::Unmodeled
    } else if test_enabled {
        CrateRootTestRun::Runs
    } else if kinds.iter().all(unit) {
        if kinds
            .iter()
            .any(|kind| matches!(*kind, "example" | "bench"))
        {
            CrateRootTestRun::SkippedStandalone
        } else {
            CrateRootTestRun::Skipped
        }
    } else {
        CrateRootTestRun::Unmodeled
    }
}

/// Resolve the Cargo target metadata verdict for one registered harness
/// target path (#3608). Single-target form: constructs a throwaway
/// [`ManifestInventory`]. Batch callers (the registry, the role-grant
/// filter) reuse one inventory so a registration set in one package
/// parses its manifest once. Test-only: production consumers go through
/// [`ManifestInventory`].
#[cfg(test)]
pub(crate) fn cargo_test_target_harness_verdict(
    workspace_root: &Path,
    registration_target: &Path,
) -> CargoHarnessVerdict {
    ManifestInventory::default().verdict(workspace_root, registration_target)
}

#[cfg(test)]
fn cargo_test_target_collection_skipped(workspace_root: &Path, registration_target: &Path) -> bool {
    ManifestInventory::default().cargo_test_collection_skipped(workspace_root, registration_target)
}

/// Crate-root paths declared by one manifest, relative to `manifest_dir`
/// (#3533 review): `path = ...` on `[lib]`, `[[bin]]`, `[[test]]`,
/// `[[bench]]`, and `[[example]]` targets. Rust resolves out-of-line
/// `mod name;` in these files relative to the file's containing directory
/// regardless of its filename, so module composition needs this identity.
/// Entries whose declared path escapes the package directory are dropped
/// rather than trusted. Malformed manifests yield no declared roots.
pub(crate) fn declared_crate_root_paths_from_manifest(
    manifest_text: &str,
    manifest_dir: &Path,
) -> Vec<PathBuf> {
    let Ok(value) = toml::from_str::<toml::Value>(manifest_text) else {
        return Vec::new();
    };
    let normalized_dir = normalize(manifest_dir);
    explicit_crate_root_paths(&value, manifest_dir)
        .into_iter()
        .filter_map(|target| {
            target
                .strip_prefix(&normalized_dir)
                .ok()
                .map(|relative| relative.to_path_buf())
        })
        .filter(|relative| {
            // ParentDir (or absolute/prefix) components escape the package
            // directory: drop the target rather than trust it.
            relative.components().all(|component| {
                matches!(
                    component,
                    std::path::Component::Normal(_) | std::path::Component::CurDir
                )
            })
        })
        .collect()
}

fn explicit_crate_root_paths(value: &toml::Value, manifest_dir: &Path) -> BTreeSet<PathBuf> {
    explicit_crate_root_spellings(value)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(|path| normalize(&manifest_dir.join(path)))
        .collect()
}

fn explicit_crate_root_spellings(value: &toml::Value) -> impl Iterator<Item = &str> {
    ["lib", "bin", "test", "bench", "example"]
        .into_iter()
        .flat_map(|key| {
            let entries: &[toml::Value] = match value.get(key) {
                Some(toml::Value::Array(entries)) => entries,
                Some(table @ toml::Value::Table(_)) => std::slice::from_ref(table),
                _ => &[],
            };
            entries
                .iter()
                .filter_map(|entry| entry.get("path")?.as_str())
        })
}

/// Match Cargo's native path spelling against files actually read. Display
/// normalization can conflate distinct filenames on a case-sensitive host.
pub(in crate::analysis) fn manifest_targets_scanned(
    text: &str,
    dir: &Path,
    scanned: &BTreeSet<PathBuf>,
) -> Option<bool> {
    let value = toml::from_str::<toml::Value>(text).ok()?;
    let build = value
        .get("package")
        .or_else(|| value.get("project"))
        .and_then(|package| package.get("build"))
        .and_then(toml::Value::as_str);
    let covered = explicit_crate_root_spellings(&value)
        .chain(build)
        .all(|path| scanned.contains(&dir.join(path)));
    Some(covered)
}

/// Workspace-relative crate roots that the owning packages' manifests name
/// with `path = ...` (`[lib]`, `[[bin]]`, `[[test]]`, `[[bench]]`,
/// `[[example]]`) for the packages that own `files` (#10298). Macro
/// visibility reads them as crate roots beside the layout roots. An
/// unreadable or malformed manifest names none, which leaves such a file
/// with no confirmed crate.
pub(crate) fn declared_crate_roots_for_files<'a, I>(
    workspace_root: &Path,
    files: I,
) -> BTreeSet<PathBuf>
where
    I: IntoIterator<Item = &'a Path>,
{
    // The owner depends only on the file's directory (both lookups start
    // at its parent), so each directory is walked once, not each file.
    let mut owners: BTreeMap<PathBuf, Option<PathBuf>> = BTreeMap::new();
    for file in files {
        let directory = file.parent().map(Path::to_path_buf).unwrap_or_default();
        owners.entry(directory).or_insert_with(|| {
            // A layout guess without a manifest (`engine/src/` with no
            // `engine/Cargo.toml`) names no targets; the manifest that
            // does is the nearest one above.
            let anchored = workspace_root.join(file);
            owning_package_dir(workspace_root, &anchored)
                .filter(|dir| is_file_at(&dir.join("Cargo.toml")))
                .or_else(|| nearest_manifest_dir(workspace_root, &anchored))
        });
    }
    let packages: BTreeSet<PathBuf> = owners.into_values().flatten().collect();
    let mut roots = BTreeSet::new();
    for package in packages {
        let Ok(text) = crate::bounded_input::read_metadata_toml(package.join("Cargo.toml")) else {
            continue;
        };
        let anchored = declared_crate_root_paths_from_manifest(&text, &package)
            .into_iter()
            .map(|relative| package.join(relative))
            .collect::<BTreeSet<_>>();
        roots.extend(strip_root(workspace_root, &anchored));
    }
    roots
}

/// Check named target roots even where source discovery skips their directory.
/// A root outside the indexed inventory leaves its module edges unknown.
pub(crate) fn explicit_target_roots_are_covered(
    manifest: &toml::Value,
    manifest_dir: &Path,
    analysis_root: &Path,
    indexed: impl Fn(&Path) -> bool,
) -> bool {
    let Ok(root) = std::path::absolute(analysis_root) else {
        return false;
    };
    let root = lexical(&normalize(&root));
    let directory = root.join(manifest_dir);
    let mut roots = explicit_crate_root_paths(manifest, &directory);
    if let Some(build) = manifest
        .get("package")
        .and_then(|package| package.get("build"))
        .and_then(toml::Value::as_str)
    {
        roots.insert(normalize(&directory.join(build.trim())));
    }
    roots.into_iter().all(|target| {
        lexical(&target).strip_prefix(&root).is_ok_and(|relative| {
            super::discover::walk_enters(&root, relative) && indexed(relative)
        })
    })
}

/// Declare the targets of the package in `root` in `context`, and in
/// `module_dirs` the directories its crate roots load modules from. Returns
/// the package's manifest-side library. Asked once per package, not per file:
/// a package can declare hundreds of targets (#8629).
fn declare_package_targets(
    workspace_root: &Path,
    root: &Path,
    context: &mut SourceRoleContext,
    module_dirs: &mut BTreeSet<(PathBuf, PathBuf)>,
) -> Option<PathBuf> {
    #[cfg(test)]
    PACKAGE_DECLARATIONS.with(|count| count.set(count.get() + 1));
    let text = crate::bounded_input::read_metadata_toml(root.join("Cargo.toml")).ok()?;
    let targets = declared_targets_from_manifest(&text, root);
    let linked = linked_production_roots(workspace_root, root, &text);
    context
        .declared_test_targets
        .extend(strip_root(workspace_root, &targets.tests));
    context
        .declared_bench_targets
        .extend(strip_root(workspace_root, &targets.benches));
    context.build_scripts.extend(strip_root(
        workspace_root,
        &targets.build_script.iter().cloned().collect(),
    ));
    // `path = "./lib/foo.rs"` or `"sub/../lib.rs"` must compare
    // equal to the diff's identity, so resolve `.`/`..` first.
    let resolved = targets
        .production_roots
        .iter()
        .map(|path| lexical(&normalize(path)))
        .collect::<BTreeSet<_>>();
    context
        .declared_production_sources
        .extend(strip_root(workspace_root, &resolved));
    let package_dir = lexical(&normalize(root));
    module_dirs.extend(
        resolved
            .iter()
            .filter_map(|target| target.parent().map(Path::to_path_buf))
            // A crate root beside its manifest (or above it) would
            // turn the whole package, or more, into a source tree;
            // use declared module edges for a manifest-side library.
            .filter(|dir| !package_dir.starts_with(dir))
            .map(|dir| (package_dir.clone(), dir)),
    );
    // Git reports a change where a symlink lands, while Cargo names
    // the target by the link (#15909, #16045): a `src -> real`
    // directory or a `src/lib.rs -> ../real/lib.rs` root. Declare the
    // root where it lands, and the directory its modules load from
    // (beside the link, resolved), when both stay in the workspace.
    for (physical_root, physical_dir) in &linked {
        context.declared_production_sources.extend(strip_root(
            workspace_root,
            &BTreeSet::from([physical_root.clone()]),
        ));
        if !package_dir.starts_with(physical_dir) {
            module_dirs.insert((package_dir.clone(), physical_dir.clone()));
        }
    }
    targets.manifest_side_lib
}

#[cfg(test)]
thread_local! {
    /// How often this thread listed the declared targets of a package.
    static PACKAGE_DECLARATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Build the source-role context for a set of analyzed files: read each
/// distinct owning package manifest once. `files` are workspace-relative
/// discovery identities; `workspace_root` anchors the package-root walk
/// (a relative path alone has no anchor, and reading a bare
/// `Cargo.toml` would consult the process working directory instead of
/// the analyzed workspace). Declared target paths are normalized back to
/// workspace-relative so they compare against discovery identities.
pub(crate) fn context_for_files<'a, I>(workspace_root: &Path, files: I) -> SourceRoleContext
where
    I: IntoIterator<Item = &'a Path>,
{
    let files = files.into_iter().collect::<Vec<_>>();
    // Per package already declared: its manifest-side library, if any.
    let mut packages: BTreeMap<PathBuf, Option<PathBuf>> = BTreeMap::new();
    let mut context = SourceRoleContext::empty();
    // (owning package dir, module dir) for each declared crate root that
    // sits in its own directory, both lexically resolved and anchored.
    let mut module_dirs: BTreeSet<(PathBuf, PathBuf)> = BTreeSet::new();
    context.record_directory_layouts(workspace_root, files.iter().copied());
    for file in &files {
        let anchored = workspace_root.join(file);
        let Some(root) = owning_package_dir(workspace_root, &anchored) else {
            continue;
        };
        let manifest_side_lib = packages.entry(root).or_insert_with_key(|root| {
            declare_package_targets(workspace_root, root, &mut context, &mut module_dirs)
        });
        if let Some(lib) = manifest_side_lib {
            context
                .manifest_side_files
                .entry(lib.clone())
                .or_default()
                .insert(lexical(&normalize(&anchored)));
        }
    }
    // Rust resolves a declared root's out-of-line modules below the root's
    // directory. Admit exactly the analyzed files there that the same
    // package owns: a nested package inside that directory keeps its own
    // roles, and no directory prefix can widen the set.
    if !module_dirs.is_empty() {
        for file in &files {
            let anchored = lexical(&normalize(&workspace_root.join(file)));
            let owner = owning_package_dir(workspace_root, &workspace_root.join(file))
                .map(|dir| lexical(&normalize(&dir)));
            let declared = module_dirs.iter().any(|(package_dir, dir)| {
                anchored.starts_with(dir) && owner.as_ref() == Some(package_dir)
            });
            if declared {
                context
                    .declared_production_sources
                    .extend(strip_root(workspace_root, &BTreeSet::from([anchored])));
            }
        }
    }
    context
}

impl SourceRoleContext {
    /// Inventory callers can ask about a single changed file or the full corpus.
    /// In both cases follow only module declarations from its owning library.
    pub(crate) fn resolve_manifest_side_modules(
        &mut self,
        workspace_root: &Path,
        rust_config: &crate::config::RustLanguageConfig,
    ) {
        for (lib, requested) in std::mem::take(&mut self.manifest_side_files) {
            let modules =
                self.manifest_side_modules(workspace_root, rust_config, &lib, Some(&requested));
            self.declared_production_sources
                .extend(strip_root(workspace_root, &modules));
        }
    }

    fn manifest_side_modules(
        &self,
        workspace_root: &Path,
        rust_config: &crate::config::RustLanguageConfig,
        lib: &Path,
        requested: Option<&BTreeSet<PathBuf>>,
    ) -> BTreeSet<PathBuf> {
        let generated =
            crate::analysis::language::GeneratedRustSources::for_repo(workspace_root, rust_config);
        let Some(package) = lib.parent() else {
            return BTreeSet::new();
        };
        let floor = lexical(&normalize(workspace_root));
        let eligible = |path: &Path| {
            let (Ok(relative), Ok(local)) = (path.strip_prefix(&floor), path.strip_prefix(package))
            else {
                return false;
            };
            path.extension().is_some_and(|ext| ext == "rs")
                && !["tests", "benches", "examples"]
                    .iter()
                    .any(|dir| local.starts_with(dir))
                && super::discover::walk_enters(workspace_root, relative)
                && super::discover::is_regular_source_below_root(workspace_root, relative)
                && !self.build_scripts.contains(relative)
                && !self.declared_test_targets.contains(relative)
                && !self.declared_bench_targets.contains(relative)
                && !generated.contains(relative)
                && owning_package_dir(workspace_root, &workspace_root.join(relative))
                    .is_some_and(|owner| lexical(&normalize(&owner)) == package)
        };
        super::module_graph::declared_library_modules(workspace_root, lib, requested, eligible)
    }
}

/// Recompute only a manifest-side library's declared reach for aggregate
/// cache identity. An empty directory or competing symlink can change module
/// resolution without changing any discovered Rust file or manifest bytes.
pub(crate) fn manifest_side_module_identity(
    root: &Path,
    package: &Path,
    manifest: &str,
    config: &crate::config::RustLanguageConfig,
) -> Option<BTreeSet<PathBuf>> {
    let targets = declared_targets_from_manifest(manifest, package);
    let lib = targets.manifest_side_lib?;
    let relative = lib.strip_prefix(lexical(&normalize(root))).ok()?;
    let context = context_for_files(root, std::iter::once(relative));
    Some(context.manifest_side_modules(root, config, &lib, None))
}

/// The production roots Cargo builds for the package in `package_dir`
/// (anchored), by the shared manifest target rules (`autobins`, `autolib`,
/// a `[lib] path` replacing `src/lib.rs`), that reach their file through a
/// symlink: each as [`linked_target`] lands it. A root Cargo does not build
/// is never resolved, so a stale link beside it adds nothing (#16045
/// review). The seam cache keys on this set, since a link can move without
/// any file content changing.
pub(crate) fn linked_production_roots(
    workspace_root: &Path,
    package_dir: &Path,
    manifest_text: &str,
) -> BTreeSet<(PathBuf, PathBuf)> {
    super::module_graph::manifest_production_roots(workspace_root, manifest_text, package_dir)
        .iter()
        .filter_map(|root| linked_target(workspace_root, &lexical(&normalize(root))))
        .collect()
}

/// Where a Cargo target path lands through symlinks, as (root file, module
/// directory), both lexical under `workspace_root`. `None` when nothing on
/// the path is a link, the path does not resolve, or it leaves the
/// workspace.
fn linked_target(workspace_root: &Path, target: &Path) -> Option<(PathBuf, PathBuf)> {
    let canonical_root = std::fs::canonicalize(workspace_root).ok()?;
    let land = |path: &Path| -> Option<PathBuf> {
        let relative = std::fs::canonicalize(path)
            .ok()?
            .strip_prefix(&canonical_root)
            .ok()?
            .to_path_buf();
        Some(lexical(&normalize(&workspace_root.join(relative))))
    };
    let lexical_target = lexical(&normalize(target));
    let lexical_dir = lexical_target.parent()?.to_path_buf();
    let root = land(target)?;
    let dir = land(&lexical_dir)?;
    (root != lexical_target || dir != lexical_dir).then_some((root, dir))
}

/// The package directory that owns `anchored`: the Cargo source-layout
/// parent (`src/`, `tests/`, ...) when there is one, else the nearest
/// ancestor manifest inside the workspace. Files outside every source
/// layout (a build script beside its manifest, a declared `[lib] path =
/// "lib/foo.rs"` root) take the second route. A layout parent above the
/// workspace root (a root at `~/src/shop` has `src` among its own
/// ancestors) is not the owner either: like the manifest search, the
/// layout search never leaves the analyzed workspace.
pub(super) fn owning_package_dir(workspace_root: &Path, anchored: &Path) -> Option<PathBuf> {
    package_root_of(workspace_root, anchored)
        .filter(|dir| dir.starts_with(workspace_root))
        .or_else(|| nearest_manifest_dir(workspace_root, anchored))
}

/// Normalize absolute declared-target paths back to workspace-relative
/// identities (forward-slashed), dropping anything that escapes the
/// workspace root rather than trusting it.
fn strip_root(workspace_root: &Path, targets: &BTreeSet<PathBuf>) -> BTreeSet<PathBuf> {
    targets
        .iter()
        .filter_map(|target| {
            // Resolve `.`/`..` on both sides: a `.` workspace root and a
            // `./lib/foo.rs` target must still strip to `lib/foo.rs`.
            lexical(&normalize(target))
                .strip_prefix(lexical(&normalize(workspace_root)))
                .ok()
                .map(normalize)
        })
        .collect()
}

/// One declared Cargo target path as a workspace-relative `/` key, or
/// `None` when the target resolves outside the workspace root.
pub(crate) fn workspace_relative_target_key(
    workspace_root: &Path,
    target: &Path,
) -> Option<String> {
    strip_root(workspace_root, &BTreeSet::from([target.to_path_buf()]))
        .into_iter()
        .next()
        .and_then(|relative| {
            let key = super::classify::normalize_path(relative.as_path());
            (!key.is_empty()).then_some(key)
        })
}

/// The nearest ancestor directory of `file` that holds a `Cargo.toml`,
/// bounded by the workspace root so a manifest above the analyzed
/// workspace is never consulted.
pub(super) fn nearest_manifest_dir(workspace_root: &Path, file: &Path) -> Option<PathBuf> {
    file.ancestors()
        .skip(1)
        .take_while(|dir| dir.starts_with(workspace_root))
        .find(|dir| is_file_at(&dir.join("Cargo.toml")))
        .map(Path::to_path_buf)
}

/// The package root owning `file`: the nearest ancestor directory that
/// starts a Cargo source layout (`src/`, `tests/`, `benches/`,
/// `examples/`; `workspace::classify::package_root` is the path-only twin).
///
/// A `tests/`, `benches/` or `examples/` directory only starts a layout when
/// a manifest sits beside it (checked on disk; the overlay-aware twin is in
/// `may_be_unreached`). Without one it is an ordinary module
/// directory (`src/tests/` holds `#[cfg(test)] mod tests;`, #6979), so the
/// search keeps climbing to the real package. If nothing better is found the
/// first such candidate is kept, so a tree with no manifests at all resolves
/// as it did before. The climb never leaves `floor` (the analyzed root): a
/// root such as `<tmp>/tests/fixtures/app` has `tests` among its own
/// ancestors, which must not become the owner or hide the fallback inside it.
fn package_root_of(floor: &Path, file: &Path) -> Option<PathBuf> {
    let mut parent = file.parent()?;
    let mut manifestless: Option<PathBuf> = None;
    loop {
        if !parent.starts_with(floor) {
            return manifestless;
        }
        // Under a custom crate root such as my_src/lib.rs an ordinary
        // my_src/benches/ module must not invent a package at my_src.
        if manifestless.is_some() && is_file_at(&parent.join("Cargo.toml")) {
            return Some(parent.to_path_buf());
        }
        let name = parent
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        if matches!(name.as_str(), "src" | "tests" | "benches" | "examples") {
            let owner = parent.parent().map(Path::to_path_buf);
            let target_dir = name != "src";
            if !target_dir
                || owner
                    .as_ref()
                    .is_some_and(|dir| is_file_at(&dir.join("Cargo.toml")))
            {
                return owner;
            }
            manifestless = manifestless.or(owner);
        }
        match parent.parent() {
            Some(next) => parent = next,
            None => return manifestless,
        }
    }
}

pub(super) fn normalize(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().replace('\\', "/"))
}

/// Lexically resolve one normalized path (#3608 review): collapse CurDir
/// components and ParentDir/preceding-segment pairs without touching the
/// filesystem, so a declared path like `generated/../qa/mimic.rs` (or a
/// `../shared/x.rs` sibling declaration) compares equal to its
/// registration spelling. A leading ParentDir chain — the path escaping
/// above its base — is kept as spelled, so outside-root declarations
/// resolve consistently without being silently clamped into the root.
pub(super) fn lexical(path: &Path) -> PathBuf {
    let mut resolved: Vec<std::path::Component> = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => match resolved.last() {
                Some(std::path::Component::Normal(_)) => {
                    resolved.pop();
                }
                // Nothing to pop (base root or a leading `..` chain): keep
                // the escape as spelled; only a prefix/root below it is
                // dropped, since `..` cannot rise above a filesystem root.
                Some(std::path::Component::Prefix(_) | std::path::Component::RootDir) => {}
                _ => resolved.push(component),
            },
            other => resolved.push(other),
        }
    }
    resolved.into_iter().collect()
}

#[cfg(test)]
#[path = "cargo_targets/extraction_tests.rs"]
mod extraction;

/// A unique temp directory outside the repo tree for one fixture
/// workspace.
#[cfg(test)]
fn unique_workspace(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "ripr-harness-{tag}-{}",
        crate::testing::unique_temp_suffix()
    ))
}

#[cfg(test)]
#[path = "cargo_targets/context_tests.rs"]
mod context;

/// Harness-verdict fixtures. Every fixture is a real Cargo workspace:
/// the verdict sources workspace membership and the test-target
/// inventory from `cargo metadata` (#3634), so member packages carry the
/// `src/lib.rs` target file cargo requires and the asserted outcomes are
/// cargo's own resolution, not an emulation of it. Autodiscovered and
/// name-only targets appear in the inventory only when their files exist
/// (verified against `cargo metadata`, #3634), so fixtures write those
/// files; explicit `path = ...` targets are reported regardless.
#[cfg(test)]
#[path = "cargo_targets/harness_verdict_tests.rs"]
mod harness_verdict;
