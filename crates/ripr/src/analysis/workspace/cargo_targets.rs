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
    if let Some(lib) = value.get("lib") {
        // `[lib]` is a single table; reuse the array walker on it.
        collect_explicit_paths(
            Some(&toml::Value::Array(vec![lib.clone()])),
            manifest_dir,
            &mut targets.production_roots,
        );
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
            if !default.is_file() {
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
}

/// The lazily initialized `cargo metadata` view of the analyzed workspace
/// (#3634). `Failed` records an unavailable probe so the whole batch
/// fails closed instead of re-spawning per verdict.
#[derive(Default)]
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
    Loaded(MetadataInventory),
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
    fn ensure_workspace_metadata(&mut self, workspace_root: &Path) {
        if matches!(self.metadata, MetadataState::Unloaded) {
            self.metadata =
                run_workspace_cargo_metadata(workspace_root).unwrap_or(MetadataState::Failed);
        }
    }

    /// Cargo explicitly rejected the analyzed package as a nonmember of its
    /// enclosing workspace. Ordinary test discovery cannot run this package.
    pub(crate) fn workspace_membership_rejected(&mut self, workspace_root: &Path) -> bool {
        self.ensure_workspace_metadata(workspace_root);
        matches!(self.metadata, MetadataState::WorkspaceMembershipRejected)
    }

    fn manifest_at(&mut self, dir: &Path) -> OwnedManifest {
        if !dir.join("Cargo.toml").is_file() {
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
    let manifest_path = workspace_root.join("Cargo.toml");
    if !manifest_path.is_file() {
        return None;
    }
    // A repository toolchain `path` would make rustup run the repository's
    // own `cargo`; fail closed like any other unavailable metadata.
    if crate::config::repository_toolchain_path_pin(workspace_root).is_some() {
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
            let mut command = cargo_metadata_command(workspace_root);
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
                        .map(|value| MetadataState::Loaded(workspace_target_inventory(&value)))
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
                .filter(|dir| dir.join("Cargo.toml").is_file())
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
            !super::discover::path_enters_ignored_dir(
                &relative.to_string_lossy().replace('\\', "/"),
            ) && indexed(relative)
        })
    })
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
    // Per package: its declared targets and its linked production roots.
    let mut manifests: BTreeMap<PathBuf, (DeclaredCargoTargets, BTreeSet<(PathBuf, PathBuf)>)> =
        BTreeMap::new();
    let mut context = SourceRoleContext::empty();
    // (owning package dir, module dir) for each declared crate root that
    // sits in its own directory, both lexically resolved and anchored.
    let mut module_dirs: BTreeSet<(PathBuf, PathBuf)> = BTreeSet::new();
    for file in &files {
        let anchored = workspace_root.join(file);
        let Some(root) = owning_package_dir(workspace_root, &anchored) else {
            continue;
        };
        if !manifests.contains_key(&root) {
            let text = crate::bounded_input::read_metadata_toml(root.join("Cargo.toml")).ok();
            let targets = text
                .as_deref()
                .map(|text| declared_targets_from_manifest(text, &root))
                .unwrap_or_default();
            let linked = text
                .as_deref()
                .map(|text| linked_production_roots(workspace_root, &root, text))
                .unwrap_or_default();
            manifests.insert(root.clone(), (targets, linked));
        }
        if let Some((targets, linked)) = manifests.get(&root) {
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
            let package_dir = lexical(&normalize(&root));
            module_dirs.extend(
                resolved
                    .iter()
                    .filter_map(|target| target.parent().map(Path::to_path_buf))
                    // A crate root beside its manifest (or above it) would
                    // turn the whole package, or more, into a source tree;
                    // only the root file itself is declared then.
                    .filter(|dir| !package_dir.starts_with(dir))
                    .map(|dir| (package_dir.clone(), dir)),
            );
            // Git reports a change where a symlink lands, while Cargo names
            // the target by the link (#15909, #16045): a `src -> real`
            // directory or a `src/lib.rs -> ../real/lib.rs` root. Declare the
            // root where it lands, and the directory its modules load from
            // (beside the link, resolved), when both stay in the workspace.
            for (physical_root, physical_dir) in linked {
                context.declared_production_sources.extend(strip_root(
                    workspace_root,
                    &BTreeSet::from([physical_root.clone()]),
                ));
                if !package_dir.starts_with(physical_dir) {
                    module_dirs.insert((package_dir.clone(), physical_dir.clone()));
                }
            }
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

/// The nearest ancestor directory of `file` that holds a `Cargo.toml`,
/// bounded by the workspace root so a manifest above the analyzed
/// workspace is never consulted.
pub(super) fn nearest_manifest_dir(workspace_root: &Path, file: &Path) -> Option<PathBuf> {
    file.ancestors()
        .skip(1)
        .take_while(|dir| dir.starts_with(workspace_root))
        .find(|dir| dir.join("Cargo.toml").is_file())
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
                    .is_some_and(|dir| dir.join("Cargo.toml").is_file())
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
mod extraction {
    use super::*;

    /// Crate-root identity extraction (#3533 review): `[lib]` tables and
    /// `[[bin]]`/`[[test]]`/`[[bench]]`/`[[example]]` arrays contribute
    /// package-relative paths; entries without `path` and escaping paths
    /// contribute nothing.
    #[test]
    fn crate_root_paths_cover_lib_table_and_target_arrays() {
        let manifest = "[package]\nname='x'\nversion='0.1.0'\n\
            \n[lib]\npath='source/root.rs'\n\
            \n[[bin]]\nname='tool'\npath='src/tool.rs'\n\
            \n[[bin]]\nname='autodiscovered'\n\
            \n[[test]]\npath='../escaped.rs'\n\
            \n[[bench]]\npath='benches/perf.rs'\n";
        let roots = declared_crate_root_paths_from_manifest(manifest, Path::new("/ws/pkg-a"));
        assert_eq!(
            roots,
            vec![
                PathBuf::from("benches/perf.rs"),
                PathBuf::from("source/root.rs"),
                PathBuf::from("src/tool.rs"),
            ]
        );
        assert!(
            declared_crate_root_paths_from_manifest("not [ valid toml", Path::new("/ws/pkg-a"))
                .is_empty()
        );
    }

    #[test]
    fn explicit_test_and_bench_paths_are_extracted() {
        let manifest = "[package]\nname='x'\nversion='0.1.0'\n\
            \n[[test]]\nname='contract'\npath='src/contract_test.rs'\n\
            \n[[bench]]\nname='perf'\npath='src/perf.rs'\n\
            \n[[test]]\nname='autodiscovered'\n";
        let targets = declared_targets_from_manifest(manifest, Path::new("/ws/pkg-a"));
        assert!(
            targets
                .tests
                .contains(&PathBuf::from("/ws/pkg-a/src/contract_test.rs"))
        );
        assert!(
            targets
                .benches
                .contains(&PathBuf::from("/ws/pkg-a/src/perf.rs"))
        );
        // Entries without an explicit path contribute nothing: their
        // files live under tests/ by autodiscovery, which layout covers.
        assert_eq!(targets.tests.len(), 1);
        assert_eq!(targets.benches.len(), 1);
    }

    #[test]
    fn malformed_manifests_yield_no_targets() {
        let targets = declared_targets_from_manifest("not [ valid toml", Path::new("/ws"));
        assert!(targets.tests.is_empty());
        assert!(targets.benches.is_empty());
    }

    /// #3608: the harness-flag extraction names every `[[test]]` target and
    /// carries the effective flag (absent key = Cargo's `true` default).
    /// The manifest is only the flag source (#3634): target identity comes
    /// from the metadata inventory, so this extraction must list every
    /// entry shape the inventory can resolve back to.
    #[test]
    fn test_targets_with_harness_cover_explicit_name_resolved_and_defaults() {
        let manifest = "[package]\nname='x'\nversion='0.1.0'\n\
        \n[[test]]\nname='contract'\npath='src/contract_test.rs'\nharness=false\n\
        \n[[test]]\nname='plain'\nharness=false\n\
        \n[[test]]\nname='flagged'\nharness=true\n\
        \n[[test]]\nname='defaults_on'\n\
        \n[[test]]\npath='tests/explicit_only.rs'\n";
        let targets =
            declared_test_targets_with_harness_from_manifest(manifest, Path::new("/ws/pkg"));
        let rendered = targets
            .iter()
            .map(|target| {
                (
                    target.path.to_string_lossy().replace('\\', "/"),
                    target.harness,
                    target.name.clone(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            rendered,
            vec![
                ("/ws/pkg/src/contract_test.rs".to_string(), false, None),
                (
                    "/ws/pkg/tests/plain.rs".to_string(),
                    false,
                    Some("plain".to_string()),
                ),
                (
                    "/ws/pkg/tests/flagged.rs".to_string(),
                    true,
                    Some("flagged".to_string()),
                ),
                (
                    "/ws/pkg/tests/defaults_on.rs".to_string(),
                    true,
                    Some("defaults_on".to_string()),
                ),
                ("/ws/pkg/tests/explicit_only.rs".to_string(), true, None,),
            ],
            "explicit entries carry no name (path-matched); name-only entries carry their declared name (name-matched, #3637 review)"
        );
        assert!(
            declared_test_targets_with_harness_from_manifest("not [ valid toml", Path::new("/ws"))
                .is_empty()
        );
    }

    #[test]
    fn autodiscovery_flags_do_not_drop_explicit_targets() {
        let manifest = "[package]\nname='x'\nautotests=false\nautobenches=false\n\
            \n[[test]]\npath='tests/contract.rs'\n[[bench]]\npath='benches/perf.rs'\n";
        let targets = declared_targets_from_manifest(manifest, Path::new("/ws"));
        assert_eq!(targets.tests.len(), 1);
        assert_eq!(targets.benches.len(), 1);
    }

    #[test]
    fn package_root_resolution_covers_source_layouts() {
        assert_eq!(
            package_root_of(Path::new("/ws"), Path::new("/ws/pkg-a/src/lib.rs")),
            Some(PathBuf::from("/ws/pkg-a"))
        );
        assert_eq!(
            package_root_of(Path::new("/ws"), Path::new("/ws/pkg-a/tests/it.rs")),
            Some(PathBuf::from("/ws/pkg-a"))
        );
        assert_eq!(
            package_root_of(Path::new("/ws"), Path::new("/ws/pkg-a/benches/perf.rs")),
            Some(PathBuf::from("/ws/pkg-a"))
        );
        // A file with no Cargo source-layout ancestor has no package root.
        assert_eq!(
            package_root_of(Path::new("/ws"), Path::new("/ws/loose.rs")),
            None
        );
    }

    #[test]
    fn package_root_of_climbs_past_manifestless_target_named_directories() -> Result<(), String> {
        // #6979: `pkg/src/tests/x.rs` belongs to `pkg`, not `pkg/src`; a root
        // that itself sits under a `tests/` directory keeps its own fallback.
        let temp = unique_workspace("package-root-tests-module");
        let pkg = temp.join("pkg");
        std::fs::create_dir_all(pkg.join("src").join("tests")).map_err(|err| err.to_string())?;
        std::fs::create_dir_all(pkg.join("tests")).map_err(|err| err.to_string())?;
        std::fs::write(pkg.join("Cargo.toml"), "[package]\nname = 'pkg'\n")
            .map_err(|err| err.to_string())?;
        let module = package_root_of(&temp, &pkg.join("src").join("tests").join("x.rs"));
        let target = package_root_of(&temp, &pkg.join("tests").join("it.rs"));
        let app = temp.join("tests").join("fixtures").join("app");
        std::fs::create_dir_all(app.join("tests")).map_err(|err| err.to_string())?;
        let bounded = package_root_of(&app, &app.join("tests").join("it.rs"));
        let owned = owning_package_dir(&app, &app.join("tests").join("it.rs"));
        let _ = std::fs::remove_dir_all(&temp);
        assert_eq!(module, Some(pkg.clone()));
        assert_eq!(target, Some(pkg));
        assert_eq!(bounded, Some(app.clone()));
        assert_eq!(owned, Some(app));
        Ok(())
    }

    #[test]
    fn owning_package_dir_stays_inside_a_root_under_a_src_directory() -> Result<(), String> {
        // #6944 review: a root at `<tmp>/src/shop` must not resolve
        // `build.rs` to `<tmp>` through the `src` above the root.
        let temp = unique_workspace("owning-package-src-ancestor");
        let root = temp.join("src").join("shop");
        let nested = root.join("crates").join("a");
        std::fs::create_dir_all(nested.join("src")).map_err(|err| err.to_string())?;
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = 'shop'\n")
            .map_err(|err| err.to_string())?;
        std::fs::write(nested.join("Cargo.toml"), "[package]\nname = 'a'\n")
            .map_err(|err| err.to_string())?;
        let at_root = owning_package_dir(&root, &root.join("build.rs"));
        let nested_script = owning_package_dir(&root, &nested.join("build.rs"));
        // The layout route still wins inside the root.
        let nested_lib = owning_package_dir(&root, &nested.join("src").join("lib.rs"));
        let _ = std::fs::remove_dir_all(&temp);
        assert_eq!(at_root, Some(root));
        assert_eq!(nested_script, Some(nested.clone()));
        assert_eq!(nested_lib, Some(nested));
        Ok(())
    }
}

/// A unique temp directory outside the repo tree for one fixture
/// workspace.
#[cfg(test)]
fn unique_workspace(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "ripr-harness-{tag}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    ))
}

#[cfg(test)]
mod context {
    use super::*;

    #[test]
    fn context_for_files_records_only_build_scripts_cargo_compiles() -> Result<(), String> {
        // Cargo builds `build.rs` by default, `package.build = "path"` by
        // name, nothing under `build = false`, and nothing for a virtual
        // workspace or a directory with no manifest.
        let dir = unique_workspace("build-scripts-ctx");
        let files = [
            (
                "default/Cargo.toml",
                "[package]\nname='d'\nversion='0.1.0'\n",
            ),
            ("default/build.rs", "fn main() {}\n"),
            (
                "custom/Cargo.toml",
                "[package]\nname='c'\nversion='0.1.0'\nbuild='tools/gen.rs'\n",
            ),
            ("custom/src/lib.rs", "pub fn f() {}\n"),
            ("custom/tools/gen.rs", "fn main() {}\n"),
            (
                "disabled/Cargo.toml",
                "[package]\nname='x'\nversion='0.1.0'\nbuild=false\n",
            ),
            ("disabled/build.rs", "compile_error!(\"never built\");\n"),
            ("virtual/Cargo.toml", "[workspace]\nmembers=[]\n"),
            ("virtual/build.rs", "fn main() {}\n"),
            ("loose/build.rs", "fn main() {}\n"),
        ];
        for (path, text) in files {
            let target = dir.join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&target, text).map_err(|e| e.to_string())?;
        }
        let rust_files = [
            "default/build.rs",
            "custom/src/lib.rs",
            "custom/tools/gen.rs",
            "disabled/build.rs",
            "virtual/build.rs",
            "loose/build.rs",
        ]
        .map(PathBuf::from);
        let context = context_for_files(&dir, rust_files.iter().map(PathBuf::as_path));
        assert_eq!(
            context.build_scripts,
            BTreeSet::from([
                PathBuf::from("custom/tools/gen.rs"),
                PathBuf::from("default/build.rs"),
            ])
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn context_for_files_records_declared_lib_and_bin_roots() -> Result<(), String> {
        // `[lib]` is a table and `[[bin]]` an array; both may point outside
        // `src/`. `./` and `..` spellings resolve to the diff's identity.
        // Files below a root in its own directory are admitted only when the
        // same package owns them; a root beside (or above) its manifest
        // declares only itself, never the package directory.
        let dir = unique_workspace("production-roots-ctx");
        let files = [
            (
                "Cargo.toml",
                "[package]\nname='odd'\nversion='0.1.0'\n[lib]\npath='./lib/odd.rs'\n[[bin]]\nname='cli'\npath='tools/x/../cli.rs'\n",
            ),
            ("lib/odd.rs", "pub fn f() {}\n"),
            ("lib/odd/helper.rs", "pub fn g() {}\n"),
            ("tools/cli.rs", "fn main() {}\n"),
            ("scripts/gen.rs", "fn main() {}\n"),
            (
                "lib/nested/Cargo.toml",
                "[package]\nname='nested'\nversion='0.1.0'\nbuild=false\n",
            ),
            ("lib/nested/build.rs", "compile_error!(\"never built\");\n"),
            (
                "flat/Cargo.toml",
                "[package]\nname='flat'\nversion='0.1.0'\n[lib]\npath='lib.rs'\n",
            ),
            ("flat/lib.rs", "pub fn f() {}\n"),
            ("flat/loose.rs", "pub fn f() {}\n"),
            (
                "up/Cargo.toml",
                "[package]\nname='up'\nversion='0.1.0'\n[lib]\npath='../shared.rs'\n",
            ),
            ("shared.rs", "pub fn f() {}\n"),
            ("up/loose.rs", "pub fn f() {}\n"),
            (
                "plain/Cargo.toml",
                "[package]\nname='plain'\nversion='0.1.0'\n",
            ),
            ("plain/src/lib.rs", "pub fn f() {}\n"),
        ];
        for (path, text) in files {
            let target = dir.join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&target, text).map_err(|e| e.to_string())?;
        }
        let rust_files = [
            "lib/odd.rs",
            "lib/odd/helper.rs",
            "lib/nested/build.rs",
            "tools/cli.rs",
            "scripts/gen.rs",
            "flat/lib.rs",
            "flat/loose.rs",
            "up/loose.rs",
            "plain/src/lib.rs",
        ]
        .map(PathBuf::from);
        let context = context_for_files(&dir, rust_files.iter().map(PathBuf::as_path));
        assert_eq!(
            context.declared_production_sources,
            BTreeSet::from([
                PathBuf::from("flat/lib.rs"),
                PathBuf::from("lib/odd.rs"),
                PathBuf::from("lib/odd/helper.rs"),
                PathBuf::from("shared.rs"),
                PathBuf::from("tools/cli.rs"),
            ]),
            "the nested package's build.rs, loose files beside a flat root, and \
             files beside an escaping root stay undeclared"
        );

        // A `.` workspace root (the CLI default) strips to the same identities.
        let relative = context_for_files(Path::new("."), std::iter::empty());
        assert!(relative.declared_production_sources.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn context_for_files_collects_declared_targets_from_disk() -> Result<(), String> {
        // #3283 discriminating test for the aggregation itself: a real
        // manifest on disk contributes its declared targets, workspace
        // relative, while an unrelated package contributes nothing.
        let dir = unique_workspace("targets-ctx");
        std::fs::create_dir_all(dir.join("pkg-a/src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(dir.join("pkg-b/src")).map_err(|e| e.to_string())?;
        std::fs::write(
            dir.join("pkg-a/Cargo.toml"),
            "[package]\nname='a'\nversion='0.1.0'\n\n[[test]]\npath='src/contract_test.rs'\n[[bench]]\npath='src/perf.rs'\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(
            dir.join("pkg-b/Cargo.toml"),
            "[package]\nname='b'\nversion='0.1.0'\n",
        )
        .map_err(|error| error.to_string())?;
        let files = [dir.join("pkg-a/src/lib.rs"), dir.join("pkg-b/src/lib.rs")]
            .iter()
            .map(|path| {
                path.strip_prefix(&dir)
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|_| path.clone())
            })
            .collect::<Vec<_>>();
        let context = context_for_files(
            &dir,
            files.iter().map(|path| path.as_path()).collect::<Vec<_>>(),
        );
        assert!(
            context
                .declared_test_targets
                .contains(&PathBuf::from("pkg-a/src/contract_test.rs"))
        );
        assert!(
            context
                .declared_bench_targets
                .contains(&PathBuf::from("pkg-a/src/perf.rs"))
        );
        assert!(context.production_like_targets.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}

/// Harness-verdict fixtures. Every fixture is a real Cargo workspace:
/// the verdict sources workspace membership and the test-target
/// inventory from `cargo metadata` (#3634), so member packages carry the
/// `src/lib.rs` target file cargo requires and the asserted outcomes are
/// cargo's own resolution, not an emulation of it. Autodiscovered and
/// name-only targets appear in the inventory only when their files exist
/// (verified against `cargo metadata`, #3634), so fixtures write those
/// files; explicit `path = ...` targets are reported regardless.
#[cfg(test)]
mod harness_verdict {
    use super::*;

    /// One member package: a manifest plus the `src/lib.rs` target file
    /// cargo requires of every workspace package.
    fn write_member_package(dir: &Path, relative: &str, manifest: &str) -> Result<(), String> {
        let package_dir = dir.join(relative);
        std::fs::create_dir_all(package_dir.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(package_dir.join("Cargo.toml"), manifest)
            .map_err(|error| error.to_string())?;
        std::fs::write(package_dir.join("src/lib.rs"), "").map_err(|error| error.to_string())
    }

    /// One directory without a manifest or target file (the
    /// broken-workspace shapes).
    fn make_dir(dir: &Path, relative: &str) -> Result<(), String> {
        std::fs::create_dir_all(dir.join(relative)).map_err(|error| error.to_string())
    }

    fn write_file(dir: &Path, relative: &str, contents: &str) -> Result<(), String> {
        let path = dir.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, contents).map_err(|error| error.to_string())
    }

    /// The metadata probe must not let rustup install a toolchain a
    /// `rust-toolchain.toml` pins (#4734): `--offline` binds cargo, not the
    /// rustup proxy in front of it.
    #[test]
    fn cargo_metadata_probe_forbids_rustup_auto_install() {
        let command = super::cargo_metadata_command(Path::new("."));
        let auto_install = command
            .get_envs()
            .find(|(key, _)| *key == "RUSTUP_AUTO_INSTALL")
            .and_then(|(_, value)| value);
        assert_eq!(auto_install, Some(std::ffi::OsStr::new("0")));
    }

    /// #3608: the verdict discriminates declared-harness-false targets from
    /// harness-enabled targets (explicit or autodiscovered), undeclared
    /// paths, and non-test target kinds — sourced from `cargo metadata`'s
    /// own target inventory (#3634).
    #[test]
    fn harness_verdict_discriminates_declared_enabled_and_missing_targets() -> Result<(), String> {
        let dir = unique_workspace("verdict");
        // The analyzed root declares a real workspace whose member is pkg;
        // metadata's member set and target inventory are the authority
        // (review HAkg, #3634).
        write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        make_dir(&dir, "pkg/tests")?;
        write_file(&dir, "pkg/tests/enabled.rs", "")?;
        write_file(&dir, "pkg/tests/discovered.rs", "")?;
        make_dir(&dir, "orphan/src")?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));

        // orphan is not a member: metadata's inventory names no target for
        // the path.
        assert_eq!(
            verdict("orphan/src/mimic.rs"),
            CargoHarnessVerdict::NotDeclared
        );

        // Manifest A: autotests disabled, one explicit harness = false target
        // with a custom path, one explicit harness = true name target.
        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nautotests=false\n\n\
         [[test]]\nname='custom'\npath='src/contract_test.rs'\nharness=false\n\n\
         [[test]]\nname='enabled'\nharness=true\n",
        )?;
        // Explicit [[test]] with harness = false and a custom path: the
        // custom-harness premise holds.
        assert_eq!(
            verdict("pkg/src/contract_test.rs"),
            CargoHarnessVerdict::HarnessDisabled
        );
        // Name-resolved autodiscovery shape with an explicit harness = true
        // entry: the target is known and its harness stays enabled.
        assert_eq!(
            verdict("pkg/tests/enabled.rs"),
            CargoHarnessVerdict::HarnessEnabled
        );
        // Conventional tests/ layout without any entry while autotests =
        // false: cargo's inventory has no such target.
        assert_eq!(
            verdict("pkg/tests/undiscovered.rs"),
            CargoHarnessVerdict::NotDeclared
        );
        // A typo'd or swapped path matches nothing.
        assert_eq!(
            verdict("pkg/src/contract_tset.rs"),
            CargoHarnessVerdict::NotDeclared
        );
        // loose.rs matches no declaration and no autodiscovery shape at
        // the workspace root.
        assert_eq!(verdict("loose.rs"), CargoHarnessVerdict::NotDeclared);
        // The package's lib target is in metadata but is not a test
        // target: kind filtering keeps the registration uncredited.
        assert_eq!(verdict("pkg/src/lib.rs"), CargoHarnessVerdict::NotDeclared);

        // Manifest B: plain package, no [[test]] entries — autodiscovery on.
        write_member_package(&dir, "pkg", "[package]\nname='p'\nversion='0.1.0'\n")?;
        assert_eq!(
            verdict("pkg/tests/discovered.rs"),
            CargoHarnessVerdict::HarnessEnabled
        );
        // Without the explicit entry the custom-path target is no longer declared.
        assert_eq!(
            verdict("pkg/src/contract_test.rs"),
            CargoHarnessVerdict::NotDeclared
        );

        // Manifest C: an explicit harness = false declaration on the
        // conventional layout (name-only entry) confirms the premise.
        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\n\n\
         [[test]]\nname='discovered'\nharness=false\n",
        )?;
        assert_eq!(
            verdict("pkg/tests/discovered.rs"),
            CargoHarnessVerdict::HarnessDisabled
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #7265: cargo metadata still reports `kind = ["test"]` when
    /// `[[test]] test = false`, but `cargo test` skips that target. The
    /// inventory must not return `HarnessEnabled`. Omitted / `test = true`
    /// keep collection. Autodiscovered `tests/<name>.rs` stays enabled so
    /// `ManifestUnavailable` is not the skip signal (#7125).
    #[test]
    fn test_false_target_is_not_harness_enabled() -> Result<(), String> {
        let dir = unique_workspace("test-false");
        write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='gate'\ntest=false\n",
        )?;
        write_file(&dir, "pkg/tests/gate.rs", "")?;
        write_file(&dir, "pkg/tests/live.rs", "")?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
        let skipped =
            |relative: &str| cargo_test_target_collection_skipped(&dir, Path::new(relative));

        assert_ne!(
            verdict("pkg/tests/gate.rs"),
            CargoHarnessVerdict::HarnessEnabled,
            "test=false must not count as libtest collection"
        );
        assert_eq!(
            verdict("pkg/tests/gate.rs"),
            CargoHarnessVerdict::NotDeclared,
            "cargo test skips the target, so it is not a live collection unit"
        );
        assert!(
            skipped("pkg/tests/gate.rs"),
            "sibling query must establish the skip from metadata, not TOML path matching"
        );

        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='gate'\ntest=true\n",
        )?;
        assert_eq!(
            verdict("pkg/tests/gate.rs"),
            CargoHarnessVerdict::HarnessEnabled
        );
        assert!(!skipped("pkg/tests/gate.rs"));

        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='gate'\n",
        )?;
        assert_eq!(
            verdict("pkg/tests/gate.rs"),
            CargoHarnessVerdict::HarnessEnabled
        );
        assert!(!skipped("pkg/tests/gate.rs"));

        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        assert_eq!(
            verdict("pkg/tests/live.rs"),
            CargoHarnessVerdict::HarnessEnabled,
            "autodiscovered tests/<name>.rs stay harness-enabled"
        );
        assert!(
            !skipped("pkg/tests/live.rs"),
            "an autodiscovered target is not an established skip"
        );
        assert!(
            !skipped("pkg/tests/missing.rs"),
            "a path cargo does not list is not an established skip (#6965)"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #14962: `[lib] test = false` and `[[bin]] test = false` skip the
    /// crate root's unit tests; the default and a root a live `[[test]]`
    /// also names do not establish a skip. An example's and a bench's
    /// default `test = false` skip theirs (#14972, #15262).
    #[test]
    fn crate_root_unit_test_skip_follows_metadata_test_flags() -> Result<(), String> {
        let dir = unique_workspace("crate-root-test-false");
        write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
        write_file(&dir, "pkg/src/lib.rs", "")?;
        write_file(&dir, "pkg/src/main.rs", "fn main() {}\n")?;
        write_file(&dir, "pkg/examples/demo.rs", "fn main() {}\n")?;
        write_file(&dir, "pkg/benches/load.rs", "fn main() {}\n")?;
        let package = "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n";
        let skipped = |relative: &str| {
            ManifestInventory::default().crate_root_unit_tests_skipped(&dir, Path::new(relative))
        };

        write_member_package(&dir, "pkg", package)?;
        assert!(!skipped("pkg/src/lib.rs"), "the default runs lib tests");
        assert!(!skipped("pkg/src/main.rs"), "the default runs bin tests");
        assert!(
            skipped("pkg/examples/demo.rs"),
            "#14972: an example's default test = false skips its unit tests"
        );
        let skipped_example = |relative: &str| {
            ManifestInventory::default()
                .crate_root_skipped_example_or_bench(&dir, Path::new(relative))
        };
        assert!(
            skipped_example("pkg/examples/demo.rs"),
            "#14972 review: a skipped example root goes under the mount scan"
        );
        assert!(
            skipped("pkg/benches/load.rs"),
            "#15262: a bench's default test = false skips its unit tests"
        );
        assert!(
            skipped_example("pkg/benches/load.rs"),
            "#15262: a skipped bench root goes under the mount scan"
        );
        assert!(
            !skipped("pkg/src/missing.rs"),
            "an unlisted path is no skip"
        );

        write_member_package(
            &dir,
            "pkg",
            &format!(
                "{package}\n[lib]\ntest = false\n\n[[bin]]\nname = 'p'\npath = 'src/main.rs'\ntest = false\n\n[[test]]\nname = 'gate'\ntest = false\n"
            ),
        )?;
        write_file(&dir, "pkg/tests/gate.rs", "")?;
        assert!(skipped("pkg/src/lib.rs"), "`[lib] test = false` skips");
        assert!(skipped("pkg/src/main.rs"), "`[[bin]] test = false` skips");
        assert!(
            !skipped_example("pkg/src/lib.rs") && !skipped_example("pkg/src/main.rs"),
            "a skipped lib or bin root is no skipped example"
        );
        assert!(
            !skipped("pkg/tests/gate.rs"),
            "a skipped `[[test]]` stays with cargo_test_collection_skipped"
        );

        write_member_package(
            &dir,
            "pkg",
            &format!(
                "{package}\n[lib]\ntest = false\n\n[[test]]\nname = 'self'\npath = 'src/lib.rs'\n"
            ),
        )?;
        assert!(
            !skipped("pkg/src/lib.rs"),
            "a live `[[test]]` compiling the lib root still runs its tests"
        );

        // #14972: `[[example]] test = true` runs the example's tests, and a
        // root cargo did not discover is undiscovered only under a member
        // package cargo lists.
        write_member_package(
            &dir,
            "pkg",
            &format!(
                "{package}autobins = false

[[example]]
name = 'demo'
test = true

[[bench]]
name = 'load'
test = true
"
            ),
        )?;
        assert!(
            !skipped("pkg/examples/demo.rs"),
            "a `test = true` example runs its tests"
        );
        assert!(
            !skipped("pkg/benches/load.rs"),
            "#15262: a `test = true` bench runs its tests"
        );
        let undiscovered = |relative: &str, package_dir: &str| {
            ManifestInventory::default().crate_root_undiscovered(
                &dir,
                Path::new(relative),
                Path::new(package_dir),
            )
        };
        assert!(
            undiscovered("pkg/src/main.rs", "pkg"),
            "`autobins = false` leaves src/main.rs undiscovered"
        );
        assert!(
            !undiscovered("pkg/src/lib.rs", "pkg"),
            "a listed lib root is discovered"
        );
        assert!(
            !undiscovered("pkg/src/main.rs", "other"),
            "a package cargo does not list establishes nothing"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #7265: `path = "tests/../tests/gate.rs"` with `test = false` still
    /// skips. Cargo may normalize metadata `src_path`; the inventory keys
    /// are lexically collapsed, so the skip is not a producer-local `..`
    /// fold against raw TOML components.
    #[test]
    fn test_false_parent_path_spelling_is_not_harness_enabled() -> Result<(), String> {
        let dir = unique_workspace("test-false-dotdot");
        write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='gate'\npath='tests/../tests/gate.rs'\ntest=false\n",
        )?;
        write_file(&dir, "pkg/tests/gate.rs", "")?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
        let skipped =
            |relative: &str| cargo_test_target_collection_skipped(&dir, Path::new(relative));
        assert_ne!(
            verdict("pkg/tests/gate.rs"),
            CargoHarnessVerdict::HarnessEnabled
        );
        assert_eq!(
            verdict("pkg/tests/gate.rs"),
            CargoHarnessVerdict::NotDeclared
        );
        assert!(skipped("pkg/tests/gate.rs"));
        assert_eq!(
            verdict("pkg/tests/../tests/gate.rs"),
            CargoHarnessVerdict::NotDeclared
        );
        assert!(skipped("pkg/tests/../tests/gate.rs"));
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #7266: cargo metadata still reports `kind = ["test"]` and `test =
    /// true` when `[[test]] required-features = ["special"]` and `special`
    /// is off by default, but `cargo test` skips that target. The inventory
    /// must not return `HarnessEnabled`. The same target stays live when
    /// `special` is in the package default set the metadata probe uses
    /// (ripr does not thread `--features` / `--all-features`).
    #[test]
    fn required_features_unmet_target_is_not_harness_enabled() -> Result<(), String> {
        let dir = unique_workspace("req-features");
        write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [features]\ndefault=[]\nspecial=[]\n\n\
             [[test]]\nname='gate'\nrequired-features=['special']\n",
        )?;
        write_file(&dir, "pkg/tests/gate.rs", "")?;
        write_file(&dir, "pkg/tests/live.rs", "")?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
        let skipped =
            |relative: &str| cargo_test_target_collection_skipped(&dir, Path::new(relative));

        assert_ne!(
            verdict("pkg/tests/gate.rs"),
            CargoHarnessVerdict::HarnessEnabled,
            "unmet required-features must not count as libtest collection"
        );
        assert_eq!(
            verdict("pkg/tests/gate.rs"),
            CargoHarnessVerdict::NotDeclared,
            "cargo test skips the target, so it is not a live collection unit"
        );
        assert!(
            skipped("pkg/tests/gate.rs"),
            "sibling query must establish the skip from metadata required-features"
        );
        assert_eq!(
            verdict("pkg/tests/live.rs"),
            CargoHarnessVerdict::HarnessEnabled,
            "autodiscovered tests/<name>.rs stay harness-enabled"
        );
        assert!(
            !skipped("pkg/tests/live.rs"),
            "an autodiscovered target is not an established skip"
        );

        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [features]\ndefault=['special']\nspecial=[]\n\n\
             [[test]]\nname='gate'\nrequired-features=['special']\n",
        )?;
        assert_eq!(
            verdict("pkg/tests/gate.rs"),
            CargoHarnessVerdict::HarnessEnabled,
            "the same target stays live when special is in the analyzed default set"
        );
        assert!(!skipped("pkg/tests/gate.rs"));

        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [features]\ndefault=['mid']\nmid=['special']\nspecial=[]\n\n\
             [[test]]\nname='gate'\nrequired-features=['special']\n",
        )?;
        assert_eq!(
            verdict("pkg/tests/gate.rs"),
            CargoHarnessVerdict::HarnessEnabled,
            "default-enabled features expand transitively"
        );
        assert!(!skipped("pkg/tests/gate.rs"));

        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [features]\ndefault=['special']\nspecial=[]\nextra=[]\n\n\
             [[test]]\nname='gate'\nrequired-features=['special','extra']\n",
        )?;
        assert_eq!(
            verdict("pkg/tests/gate.rs"),
            CargoHarnessVerdict::NotDeclared,
            "every required feature must be in the analyzed default set"
        );
        assert!(skipped("pkg/tests/gate.rs"));
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn default_feature_expansion_is_transitive_and_local_only() {
        let mut features = BTreeMap::new();
        features.insert(
            "default".to_string(),
            vec![
                "mid".to_string(),
                "dep:skip".to_string(),
                "other/feat".to_string(),
            ],
        );
        features.insert("mid".to_string(), vec!["special".to_string()]);
        features.insert("special".to_string(), vec![]);
        let enabled = expand_default_features(&features);
        assert!(enabled.contains("default"));
        assert!(enabled.contains("mid"));
        assert!(enabled.contains("special"));
        assert!(!enabled.contains("skip"));
        assert!(!enabled.contains("other"));
        assert!(!enabled.contains("feat"));
        let empty = expand_default_features(&BTreeMap::new());
        assert!(
            empty.is_empty(),
            "no default table means no enabled features"
        );
    }

    /// #15079: member requests unify into the receiving member's set, and
    /// an unreadable entry that names a member is doubt, not a skip.
    #[test]
    fn workspace_features_unify_member_requests_and_record_doubt() {
        let package = |dir: &str, features: serde_json::Value, deps: serde_json::Value| {
            serde_json::json!({
                "manifest_path": format!("/ws/{dir}/Cargo.toml"),
                "features": features,
                "dependencies": deps,
            })
        };
        let edge = |path: &str, features: serde_json::Value, kind: serde_json::Value| {
            serde_json::json!({
                "name": "a", "rename": null, "path": path, "kind": kind,
                "features": features, "uses_default_features": true, "optional": false,
            })
        };
        let a = package(
            "a",
            serde_json::json!({"special": ["mid"], "mid": [], "other": []}),
            serde_json::json!([]),
        );
        let requests = |deps: serde_json::Value| {
            let b = package("b", serde_json::json!({}), deps);
            let members = workspace_enabled_features(&[a.clone(), b]);
            members.get(Path::new("/ws/a")).cloned().unwrap_or_default()
        };
        let unified = requests(serde_json::json!([edge(
            "/ws/a",
            serde_json::json!(["special"]),
            serde_json::json!("dev")
        )]));
        assert!(unified.enabled.contains("special") && unified.enabled.contains("mid"));
        assert!(!unified.enabled.contains("other") && !unified.doubt);
        let build = requests(serde_json::json!([edge(
            "/ws/a",
            serde_json::json!(["special"]),
            serde_json::json!("build")
        )]));
        assert_eq!(build, MemberFeatures::default());
        let elsewhere = requests(serde_json::json!([edge(
            "/elsewhere/a",
            serde_json::json!(["special"]),
            serde_json::Value::Null
        )]));
        assert_eq!(elsewhere, MemberFeatures::default());
        let unreadable = requests(serde_json::json!([edge(
            "/ws/a",
            serde_json::json!("special"),
            serde_json::Value::Null
        )]));
        assert!(unreadable.doubt && unreadable.enabled.is_empty());
        let target = serde_json::json!({"required-features": ["special"]});
        assert!(required_features_satisfied(&target, &unreadable));
        assert!(required_features_satisfied(&target, &unified));
        assert!(!required_features_satisfied(&target, &build));
        // `c`'s unreadable entry on `b` puts `b` in doubt, and `b` chains
        // `a/special` through a feature, so `a` inherits the doubt.
        let b = package(
            "b",
            serde_json::json!({"x": ["a/special"]}),
            serde_json::json!([edge(
                "/ws/a",
                serde_json::json!([]),
                serde_json::Value::Null
            )]),
        );
        let c = package(
            "c",
            serde_json::json!({}),
            serde_json::json!([{"name": "b", "path": "/ws/b", "kind": null, "features": 7}]),
        );
        let members = workspace_enabled_features(&[a.clone(), b.clone(), c]);
        assert!(members.get(Path::new("/ws/b")).is_some_and(|b| b.doubt));
        assert!(members.get(Path::new("/ws/a")).is_some_and(|a| a.doubt));
        let members = workspace_enabled_features(&[a.clone(), b]);
        assert!(members.get(Path::new("/ws/a")).is_some_and(|a| !a.doubt));
        // A platform-specific edge requests nothing (the cfg is not
        // evaluated).
        let mut platform = edge(
            "/ws/a",
            serde_json::json!(["special"]),
            serde_json::Value::Null,
        );
        platform["target"] = serde_json::json!("cfg(windows)");
        assert_eq!(
            requests(serde_json::json!([platform])),
            MemberFeatures::default()
        );
        // An entry or list that cannot name its member puts every member in
        // doubt; an unreadable feature table puts its own member in doubt.
        let unnamed = requests(serde_json::json!([{"name": "a", "path": 7}]));
        assert!(unnamed.doubt);
        assert!(requests(serde_json::json!({"a": 1})).doubt);
        assert!(!requests(serde_json::json!([{"name": "serde", "path": null}])).doubt);
        let malformed = package(
            "a",
            serde_json::json!({"special": 3}),
            serde_json::json!([]),
        );
        let members = workspace_enabled_features(&[malformed]);
        assert!(members.get(Path::new("/ws/a")).is_some_and(|a| a.doubt));
        // A malformed `required-features` value stays fail-closed even when
        // the member is in doubt.
        for value in [serde_json::json!("special"), serde_json::json!([1])] {
            let target = serde_json::json!({ "required-features": value });
            assert!(!required_features_satisfied(&target, &unnamed));
        }
    }

    /// #3608: a virtual workspace manifest (no `[package]` table) declares no
    /// autodiscovered targets; cargo metadata succeeds on the empty member
    /// set and the inventory is empty.
    #[test]
    fn virtual_manifest_root_declares_no_autodiscovered_targets() -> Result<(), String> {
        let dir = unique_workspace("virtual");
        std::fs::create_dir_all(dir.join("tests")).map_err(|error| error.to_string())?;
        std::fs::write(dir.join("Cargo.toml"), "[workspace]\nmembers = []\n")
            .map_err(|error| error.to_string())?;
        assert_eq!(
            cargo_test_target_harness_verdict(&dir, Path::new("tests/it.rs")),
            CargoHarnessVerdict::NotDeclared
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3634: a virtual manifest carrying a `[[test]]` table is rejected by
    /// cargo itself ("this virtual manifest specifies a `test` section"),
    /// so the metadata probe is unavailable and every verdict fails closed
    /// to ManifestUnavailable — never to a fabricated declaration.
    #[test]
    fn virtual_manifest_with_a_test_section_fails_metadata_closed() -> Result<(), String> {
        let dir = unique_workspace("virtual-decl");
        std::fs::create_dir_all(dir.join("tests")).map_err(|error| error.to_string())?;
        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        std::fs::write(
            dir.join("Cargo.toml"),
            "[workspace]\nmembers = ['pkg']\n\n[[test]]\nname = 'mimic'\nharness = false\n",
        )
        .map_err(|error| error.to_string())?;
        assert_eq!(
            cargo_test_target_harness_verdict(&dir, Path::new("tests/mimic.rs")),
            CargoHarnessVerdict::ManifestUnavailable,
            "cargo rejects the manifest outright: no metadata premise exists"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3634: no workspace manifest at the analysis root means no metadata
    /// probe is possible — every registration fails closed to
    /// ManifestUnavailable instead of guessing from stray manifests.
    #[test]
    fn absent_workspace_manifest_fails_closed() -> Result<(), String> {
        let dir = unique_workspace("no-root");
        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='mimic'\npath='target.rs'\nharness=false\n",
        )?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
        assert_eq!(
            verdict("pkg/target.rs"),
            CargoHarnessVerdict::ManifestUnavailable,
            "no root manifest: the metadata premise cannot be established"
        );
        assert_eq!(
            verdict("pkg/tests/other.rs"),
            CargoHarnessVerdict::ManifestUnavailable
        );
        assert!(
            !cargo_test_target_collection_skipped(&dir, Path::new("pkg/tests/other.rs")),
            "unavailable metadata is not an established test=false skip (#7125)"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review (Fe25): declaration ownership is cargo's own — a
    /// workspace-root package's explicit `[[test]] path = ...` entry claims
    /// its target even when the path sits below a directory containing
    /// another Cargo.toml, and two packages claiming one path with
    /// conflicting `harness` flags stay ambiguous and fail closed (the
    /// inventory lists the path under both owning packages, #3634).
    #[test]
    fn workspace_root_declaration_claims_a_target_below_a_nested_manifest() -> Result<(), String> {
        let dir = unique_workspace("root-decl");
        make_dir(&dir, "below/nested/manifest/dir")?;
        make_dir(&dir, "below/nested/manifest/tests")?;
        write_file(
            &dir,
            "Cargo.toml",
            "[package]\nname='ws'\nversion='0.1.0'\nedition='2024'\n\n[workspace]\nmembers = ['below/nested/manifest']\n\n\
             [[test]]\nname='mimic'\npath='below/nested/manifest/dir/mimic.rs'\nharness=false\n",
        )?;
        // The root package and the nested member both need target files.
        make_dir(&dir, "src")?;
        write_file(&dir, "src/lib.rs", "")?;
        write_member_package(
            &dir,
            "below/nested/manifest",
            "[package]\nname='nested'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write_file(&dir, "below/nested/manifest/tests/other.rs", "")?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));

        // The root declaration wins for the explicit target.
        assert_eq!(
            verdict("below/nested/manifest/dir/mimic.rs"),
            CargoHarnessVerdict::HarnessDisabled
        );
        // Nearest-manifest resolution still governs autodiscovery credit:
        // the nested package's own conventional tests/ file is discovered.
        assert_eq!(
            verdict("below/nested/manifest/tests/other.rs"),
            CargoHarnessVerdict::HarnessEnabled
        );

        // Round 4 (Gajt): two manifests declaring the same path with
        // conflicting `harness` flags is ambiguous ownership — which
        // compilation unit collects the file is not statically decidable —
        // so the verdict fails closed instead of picking a winner.
        write_member_package(
            &dir,
            "below/nested/manifest",
            "[package]\nname='nested'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='mimic'\npath='dir/mimic.rs'\nharness=true\n",
        )?;
        assert_eq!(
            verdict("below/nested/manifest/dir/mimic.rs"),
            CargoHarnessVerdict::ManifestUnavailable,
            "conflicting declarations fail closed"
        );

        // Agreeing declarations remain deterministic.
        write_member_package(
            &dir,
            "below/nested/manifest",
            "[package]\nname='nested'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='mimic'\npath='dir/mimic.rs'\nharness=false\n",
        )?;
        assert_eq!(
            verdict("below/nested/manifest/dir/mimic.rs"),
            CargoHarnessVerdict::HarnessDisabled,
            "agreeing declarations keep the deterministic verdict"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review round four (Gajt): Cargo permits an explicit
    /// `[[test]]` path to resolve outside the declaring package's
    /// directory, so a sibling package's `../shared/mimic.rs`
    /// harness = false declaration claims the shared target even though
    /// the declaring manifest is not an ancestor of it; the metadata
    /// inventory records the target under the declaring package (#3634).
    #[test]
    fn shared_target_declared_from_a_sibling_package_resolves() -> Result<(), String> {
        let dir = unique_workspace("shared");
        write_member_package(
            &dir,
            "crates/a",
            "[package]\nname='a'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=false\n",
        )?;
        write_file(
            &dir,
            "Cargo.toml",
            "[package]\nname='ws'\nversion='0.1.0'\nedition='2024'\n\n[workspace]\nmembers = ['crates/a']\n",
        )?;
        make_dir(&dir, "src")?;
        write_file(&dir, "src/lib.rs", "")?;
        make_dir(&dir, "shared")?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
        // The sibling package's declaration claims the shared target.
        assert_eq!(
            verdict("shared/mimic.rs"),
            CargoHarnessVerdict::HarnessDisabled
        );
        // Undeclared sibling paths keep the ordinary fallback.
        assert_eq!(verdict("shared/other.rs"), CargoHarnessVerdict::NotDeclared);

        // Ambiguity: a second package declaring the same shared path with
        // a conflicting harness flag fails closed. The second package is
        // declared as a member when its manifest appears.
        make_dir(&dir, "crates/b")?;
        write_file(
            &dir,
            "Cargo.toml",
            "[package]\nname='ws'\nversion='0.1.0'\nedition='2024'\n\n[workspace]\nmembers = ['crates/a', 'crates/b']\n",
        )?;
        write_member_package(
            &dir,
            "crates/b",
            "[package]\nname='b'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=true\n",
        )?;
        assert_eq!(
            verdict("shared/mimic.rs"),
            CargoHarnessVerdict::ManifestUnavailable,
            "conflicting declarations of one shared path are ambiguous"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review round four (GalA): declared paths and registration
    /// targets compare on the lexically resolved identity — ParentDir and
    /// CurDir segments collapse without touching the filesystem, and a
    /// leading escape chain stays as spelled. `cargo metadata` keeps `..`
    /// segments in `src_path` as spelled too (verified #3634), so both
    /// sides resolve the same way.
    #[test]
    fn parent_segments_lexically_resolve_on_both_sides() -> Result<(), String> {
        let dir = unique_workspace("lexical");
        make_dir(&dir, "pkg")?;
        make_dir(&dir, "shared")?;
        write_file(
            &dir,
            "Cargo.toml",
            "[package]\nname='ws'\nversion='0.1.0'\nedition='2024'\n\n[workspace]\nmembers = ['pkg']\n",
        )?;
        make_dir(&dir, "src")?;
        write_file(&dir, "src/lib.rs", "")?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));

        // In-package `..` declaration: `generated/../qa/mimic.rs` resolves
        // to `pkg/qa/mimic.rs` (the generated/ directory need not exist;
        // metadata still reports the declared target, verified #3634).
        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='mimic'\npath='generated/../qa/mimic.rs'\nharness=false\n",
        )?;
        assert_eq!(
            verdict("pkg/qa/mimic.rs"),
            CargoHarnessVerdict::HarnessDisabled
        );
        // The un-collapsed spelling of the same target matches too.
        assert_eq!(
            verdict("pkg/generated/../qa/mimic.rs"),
            CargoHarnessVerdict::HarnessDisabled
        );

        // The reviewer's shape: a sibling `../shared/x.rs` declaration
        // matches a target that spells the same location with a `..`
        // segment.
        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='shared'\npath='../shared/x.rs'\nharness=false\n",
        )?;
        assert_eq!(
            verdict("shared/../shared/x.rs"),
            CargoHarnessVerdict::HarnessDisabled
        );
        assert_eq!(verdict("shared/x.rs"), CargoHarnessVerdict::HarnessDisabled);

        // An escape above the workspace root stays outside: the
        // declaration resolves outside and never claims an in-workspace
        // target spelled as if it were inside.
        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='escape'\npath='../../outside/x.rs'\nharness=false\n",
        )?;
        assert_eq!(
            verdict("outside/x.rs"),
            CargoHarnessVerdict::NotDeclared,
            "a root-escaping declaration does not clamp onto an in-workspace path"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review (Fe4d), metadata-sourced (#3634): a member declaring
    /// `edition.workspace = true` autodiscovers through cargo's own
    /// edition resolution — workspace edition 2024 keeps a second
    /// conventional `tests/*.rs` in metadata's target inventory. When the
    /// inherited edition cannot resolve, cargo rejects the manifest and
    /// the whole workspace fails closed instead of approximating a
    /// default.
    #[test]
    fn workspace_inherited_edition_governs_autodiscovery() -> Result<(), String> {
        let dir = unique_workspace("ws-edition");
        make_dir(&dir, "member/tests")?;
        write_file(
            &dir,
            "Cargo.toml",
            "[workspace]\nmembers = ['member']\n\n[workspace.package]\nedition = '2024'\n",
        )?;
        write_member_package(
            &dir,
            "member",
            "[package]\nname='m'\nversion='0.1.0'\nedition.workspace=true\n\n\
             [[test]]\nname='declared'\nharness=false\n",
        )?;
        write_file(&dir, "member/tests/declared.rs", "")?;
        write_file(&dir, "member/tests/other.rs", "")?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
        assert_eq!(
            verdict("member/tests/declared.rs"),
            CargoHarnessVerdict::HarnessDisabled
        );
        assert_eq!(
            verdict("member/tests/other.rs"),
            CargoHarnessVerdict::HarnessEnabled,
            "the member inherits edition 2024, so autodiscovery stays on"
        );

        // Without the workspace edition the member manifest is invalid
        // (`edition.workspace = true` dangles): cargo metadata fails and
        // every verdict fails closed.
        write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['member']\n")?;
        assert_eq!(
            verdict("member/tests/other.rs"),
            CargoHarnessVerdict::ManifestUnavailable,
            "an unresolvable workspace fails closed rather than guessing an edition"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review: edition 2015 with a manual `[[test]]` entry — the
    /// declared entry still matches while the sibling conventional-layout
    /// file is no longer discovered. Cargo's own autodiscovery rule
    /// decides: the sibling is absent from metadata's inventory (#3634).
    #[test]
    fn edition_2015_manual_declaration_keeps_explicit_match_and_drops_discovery()
    -> Result<(), String> {
        let dir = unique_workspace("edition");
        make_dir(&dir, "pkg/tests")?;
        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2015'\n\n[[test]]\nname='declared'\nharness=false\n",
        )?;
        write_file(&dir, "pkg/tests/declared.rs", "")?;
        write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
        assert_eq!(
            verdict("pkg/tests/declared.rs"),
            CargoHarnessVerdict::HarnessDisabled,
            "the explicit declaration matches regardless of the autodiscovery default"
        );
        assert_eq!(
            verdict("pkg/tests/other.rs"),
            CargoHarnessVerdict::NotDeclared,
            "edition 2015 with a manual [[test]] disables autodiscovery of siblings"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review: a readable but malformed owning manifest cannot
    /// establish any premise about its targets — the verdict is
    /// ManifestUnavailable, never a target-typo NotDeclared. With no root
    /// manifest at all the metadata probe is unavailable first (#3634).
    #[test]
    fn malformed_readable_manifest_is_manifest_unavailable() -> Result<(), String> {
        let dir = unique_workspace("malformed");
        make_dir(&dir, "pkg/src")?;
        make_dir(&dir, "pkg/tests")?;
        write_file(&dir, "pkg/Cargo.toml", "not [ valid toml")?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
        assert_eq!(
            verdict("pkg/src/mimic.rs"),
            CargoHarnessVerdict::ManifestUnavailable
        );
        assert_eq!(
            verdict("pkg/tests/mimic.rs"),
            CargoHarnessVerdict::ManifestUnavailable,
            "even the autodiscovery premise cannot be established from a malformed manifest"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3634: ownership follows cargo metadata's member set, not manifest
    /// presence. A `[[test]]` declaration in a manifest that is NOT a
    /// workspace member grants no authority (the pre-#3634 emulation
    /// credited it through a nearest-manifest walk — an over-credit); once
    /// the same package joins the workspace its declaration claims the
    /// target.
    #[test]
    fn metadata_membership_governs_target_ownership() -> Result<(), String> {
        let dir = unique_workspace("nonconventional");
        make_dir(&dir, "crates/a/qa")?;
        make_dir(&dir, "qa_root")?;
        // The empty [workspace] table makes the root package a
        // standalone workspace root: under a test-process temp dir that
        // sits inside an enclosing workspace, cargo would otherwise
        // reject the bare package outright.
        write_file(
            &dir,
            "Cargo.toml",
            "[package]\nname='ws'\nversion='0.1.0'\nedition='2024'\n\n[workspace]\n",
        )?;
        make_dir(&dir, "src")?;
        write_file(&dir, "src/lib.rs", "")?;
        write_member_package(
            &dir,
            "crates/a",
            "[package]\nname='a'\nversion='0.1.0'\nedition='2024'\n\n\
             [[test]]\nname='mimic'\npath='qa/mimic.rs'\nharness=false\n",
        )?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));

        // crates/a is not a member (the root package forms its own
        // single-package workspace): its declaration grants nothing.
        assert_eq!(
            verdict("crates/a/qa/mimic.rs"),
            CargoHarnessVerdict::NotDeclared,
            "a nonmember manifest's declaration grants no harness authority (#3634)"
        );
        // The root package's own nonconventional path matches nothing and
        // is not an autodiscovery shape either.
        assert_eq!(
            verdict("qa_root/mimic.rs"),
            CargoHarnessVerdict::NotDeclared
        );

        // Once crates/a joins the workspace its declaration claims the
        // target, and a root declaration claims the root-level path.
        write_file(
            &dir,
            "Cargo.toml",
            "[package]\nname='ws'\nversion='0.1.0'\nedition='2024'\n\n[workspace]\nmembers = ['crates/a']\n\n\
             [[test]]\nname='root_mimic'\npath='qa_root/mimic.rs'\nharness=false\n",
        )?;
        assert_eq!(
            verdict("crates/a/qa/mimic.rs"),
            CargoHarnessVerdict::HarnessDisabled,
            "the member's declaration is honored through metadata membership"
        );
        assert_eq!(
            verdict("qa_root/mimic.rs"),
            CargoHarnessVerdict::HarnessDisabled,
            "the root package's declaration is honored"
        );

        // Dropping the nested declaration: the member no longer declares
        // the target and the inventory drops it.
        write_member_package(
            &dir,
            "crates/a",
            "[package]\nname='a'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        assert_eq!(
            verdict("crates/a/qa/mimic.rs"),
            CargoHarnessVerdict::NotDeclared
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review: Cargo never autodiscovers tests below `src/tests/`;
    /// cargo's inventory simply has no such target, so the module file
    /// stays uncredited without changing the shared layout predicate's
    /// source-role behavior.
    #[test]
    fn nested_src_tests_module_file_is_not_an_autodiscovered_target() -> Result<(), String> {
        let dir = unique_workspace("nested-tests");
        make_dir(&dir, "pkg/src/tests")?;
        make_dir(&dir, "pkg/tests")?;
        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write_file(&dir, "pkg/tests/case.rs", "")?;
        write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['pkg']\n")?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
        assert_eq!(
            verdict("pkg/src/tests/case.rs"),
            CargoHarnessVerdict::NotDeclared,
            "a module file below src/tests/ is not a package-root test target"
        );
        assert_eq!(
            verdict("pkg/tests/case.rs"),
            CargoHarnessVerdict::HarnessEnabled,
            "the package-root tests/ shape stays autodiscovered"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review round five (HAla), corrected by the #3637 review: a
    /// name-only `[[test]]` entry governs both of cargo's name-only
    /// layouts. With only `tests/<name>.rs` on disk cargo reports that
    /// path; with only `tests/<name>/main.rs` cargo reports the directory
    /// shape as the entry's target (verified against `cargo metadata`
    /// 1.95.0) and it inherits the entry's flag; with both, cargo drops
    /// the ambiguous target from its inventory entirely, so neither
    /// layout is credited.
    #[test]
    fn name_only_entry_credits_both_cargo_layouts() -> Result<(), String> {
        let dir = unique_workspace("name-only");
        make_dir(&dir, "pkg/tests/suite")?;
        write_file(&dir, "pkg/src/lib.rs", "")?;
        write_file(&dir, "pkg/tests/suite/main.rs", "")?;
        write_file(
            &dir,
            "Cargo.toml",
            "[workspace]
members = ['pkg']
",
        )?;
        write_member_package(
            &dir,
            "pkg",
            "[package]
name='p'
version='0.1.0'
edition='2024'

[[test]]
name='suite'
harness=false
",
        )?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));

        // Sole directory layout (#3637 review): cargo reports
        // `tests/suite/main.rs` as the name-only entry's target, so the
        // `harness = false` premise holds for it. The file layout is not
        // in cargo's inventory at all and stays NotDeclared.
        assert_eq!(
            verdict("pkg/tests/suite/main.rs"),
            CargoHarnessVerdict::HarnessDisabled,
            "the sole directory layout is the name-only entry's target and inherits its flag"
        );
        assert_eq!(
            verdict("pkg/tests/suite.rs"),
            CargoHarnessVerdict::NotDeclared,
            "a layout cargo did not compile is not credited even though the entry governs it"
        );

        write_file(&dir, "pkg/tests/suite.rs", "")?;
        assert_eq!(
            verdict("pkg/tests/suite.rs"),
            CargoHarnessVerdict::NotDeclared,
            "with both layouts on disk cargo drops the ambiguous target entirely"
        );

        // With BOTH layouts on disk, cargo's inventory drops the
        // ambiguous `suite` target entirely (verified against
        // `cargo metadata`, #3634): neither layout inherits the flag.
        write_file(&dir, "pkg/tests/suite/main.rs", "")?;
        assert_eq!(
            verdict("pkg/tests/suite.rs"),
            CargoHarnessVerdict::NotDeclared,
            "the dual file/directory shape is cargo-rejected, so nothing is credited"
        );
        assert_eq!(
            verdict("pkg/tests/suite/main.rs"),
            CargoHarnessVerdict::NotDeclared,
            "the directory layout does not inherit the entry's flag"
        );

        // Without the entry, once the conflicting file is gone the
        // directory layout is its own autodiscovered target with no
        // flag to inherit.
        write_member_package(
            &dir,
            "pkg",
            "[package]\nname='p'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        std::fs::remove_file(dir.join("pkg/tests/suite.rs")).map_err(|error| error.to_string())?;
        assert_eq!(
            verdict("pkg/tests/suite/main.rs"),
            CargoHarnessVerdict::HarnessEnabled,
            "without the declaration the autodiscovered directory layout is harness-enabled"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3637 review (devin): with both name-only layouts on disk cargo
    /// drops the ambiguous `suite` target entirely, but an explicit entry
    /// claiming the directory path stays in cargo's inventory. The
    /// dropped declaration must not contribute its flag to the live
    /// target — name-based matching skips it, so the explicit entry's
    /// `harness = true` alone decides and the verdict is HarnessEnabled,
    /// never a false flag conflict.
    #[test]
    fn dropped_dual_declaration_cannot_conflict_with_a_live_explicit_target() -> Result<(), String>
    {
        let dir = unique_workspace("dual-explicit");
        make_dir(&dir, "pkg/tests/suite")?;
        write_file(
            &dir,
            "Cargo.toml",
            "[workspace]
members = ['pkg']
",
        )?;
        write_member_package(
            &dir,
            "pkg",
            "[package]
name='p'
version='0.1.0'
edition='2024'

[[test]]
name='suite'
harness=false

[[test]]
name='suite_main'
path='tests/suite/main.rs'
harness=true
",
        )?;
        write_file(&dir, "pkg/src/lib.rs", "")?;
        write_file(&dir, "pkg/tests/suite.rs", "")?;
        write_file(&dir, "pkg/tests/suite/main.rs", "")?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
        assert_eq!(
            verdict("pkg/tests/suite/main.rs"),
            CargoHarnessVerdict::HarnessEnabled,
            "only the explicit entry cargo retained decides the live target's flag"
        );
        assert_eq!(
            verdict("pkg/tests/suite.rs"),
            CargoHarnessVerdict::NotDeclared,
            "the dropped dual-layout declaration compiles nothing"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3637 review (devin): a relative analysis root must not invalidate
    /// the metadata probe. The probe anchors the child process in the
    /// workspace root, so the manifest path it passes must be resolved in
    /// that root, not re-prefixed with it; the fixture lives under the
    /// test process cwd (`target/`, gitignored) and the verdict is driven
    /// with a purely relative root.
    #[test]
    fn relative_analysis_root_still_resolves_the_workspace() -> Result<(), String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let relative_root = PathBuf::from("target").join(format!("harness-relative-{stamp}"));
        let pkg_tests = relative_root.join("pkg/tests");
        std::fs::create_dir_all(&pkg_tests).map_err(|error| error.to_string())?;
        std::fs::write(
            relative_root.join("Cargo.toml"),
            "[workspace]
members = ['pkg']
",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(
            relative_root.join("pkg/Cargo.toml"),
            "[package]
name='p'
version='0.1.0'
edition='2024'

[[test]]
name='mimic'
harness=false
",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(relative_root.join("pkg/src.rs"), "").map_err(|error| error.to_string())?;
        std::fs::write(pkg_tests.join("mimic.rs"), "").map_err(|error| error.to_string())?;

        let verdict =
            cargo_test_target_harness_verdict(&relative_root, Path::new("pkg/tests/mimic.rs"));
        assert_eq!(
            verdict,
            CargoHarnessVerdict::HarnessDisabled,
            "a relative root resolves the same workspace premise as an absolute one"
        );
        let _ = std::fs::remove_dir_all(&relative_root);
        Ok(())
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn explicit_harness_preserves_the_registered_path_under_an_aliased_ancestor()
    -> Result<(), String> {
        let dir = unique_workspace("explicit-harness-ancestor");
        let container = dir.join("actual");
        let real = container.join("workspace");
        let link = dir.join("link");
        let manifest = "[package]\nname='fixture'\nversion='0.1.0'\nedition='2024'\n\
            [workspace]\n\
            [[test]]\nname='registered'\npath='src/registered.rs'\nharness=false\n\
            [[test]]\nname='enabled'\npath='src/enabled.rs'\nharness=true\n\
            [[test]]\nname='skipped_alias'\npath='alias/enabled.rs'\ntest=false\nharness=false\n";
        write_member_package(&real, "", manifest)?;
        for path in ["src/registered.rs", "src/enabled.rs", "src/undeclared.rs"] {
            write_file(&real, path, "")?;
        }
        create_filesystem_alias(&container, &link).map_err(|error| error.to_string())?;
        create_filesystem_alias(&real.join("src"), &real.join("alias"))
            .map_err(|error| error.to_string())?;
        let results = [real, link.join("workspace")].map(|root| {
            let mut inventory = ManifestInventory::default();
            [
                "src/registered.rs",
                "src/enabled.rs",
                "src/undeclared.rs",
                "alias/registered.rs",
                "alias/enabled.rs",
            ]
            .map(|path| inventory.verdict(&root, Path::new(path)))
        });
        std::fs::remove_dir_all(dir).map_err(|error| error.to_string())?;
        for verdicts in results {
            use CargoHarnessVerdict::{HarnessDisabled, HarnessEnabled, NotDeclared};
            if !matches!(
                verdicts,
                [
                    HarnessDisabled,
                    HarnessEnabled,
                    NotDeclared,
                    HarnessEnabled | NotDeclared,
                    HarnessEnabled | NotDeclared
                ]
            ) {
                return Err(format!(
                    "unexpected explicit-harness classifications: {verdicts:?}"
                ));
            }
        }
        Ok(())
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn explicit_harness_uses_only_the_selected_metadata_key() -> Result<(), String> {
        let dir = unique_workspace("explicit-harness-selected-key");
        let real = dir.join("actual");
        let link = dir.join("link");
        make_dir(&real, "src")?;
        create_filesystem_alias(&real, &link).map_err(|error| error.to_string())?;
        let as_toml_path = |root: &Path| {
            toml::Value::String(root.join("src/runner.rs").to_string_lossy().into_owned())
        };
        let manifest = format!(
            "[package]\nname='fixture'\nversion='0.1.0'\nedition='2024'\n[workspace]\n\
             [[test]]\nname='live'\npath={}\nharness=false\n\
             [[test]]\nname='skipped'\npath={}\ntest=false\nharness=true\n",
            as_toml_path(&link),
            as_toml_path(&real)
        );
        write_member_package(&real, "", &manifest)?;
        write_file(&real, "src/runner.rs", "")?;
        let target = Path::new("src/runner.rs");
        let live = cargo_test_target_harness_verdict(&link, target);
        let skipped = cargo_test_target_harness_verdict(&real, target);
        std::fs::remove_dir_all(dir).map_err(|error| error.to_string())?;
        if (live, skipped)
            != (
                CargoHarnessVerdict::HarnessDisabled,
                CargoHarnessVerdict::NotDeclared,
            )
        {
            return Err(format!(
                "expected only the live key to supply a disabled harness; got {live:?}, {skipped:?}"
            ));
        }
        Ok(())
    }

    /// #3637 review (devin), pinned across both cargo behaviors: cargo
    /// metadata echoes the path family it was given on Windows (a
    /// junction root yields alias-form keys, verified 1.95.0) but
    /// canonicalizes symlinks on Unix (demonstrated by the Linux CI run of the
    /// first version of this pin). The verdict therefore resolves the
    /// anchored target under BOTH forms, and the alias root stays valid
    /// on either host. Canonicalizing unconditionally would break the
    /// Windows side (verbatim \?\ output never matches cargo's plain
    /// echo); skipping canonicalization would break Unix.
    /// Create a directory alias (Windows junction, Unix symlink) for the
    /// alias-form inventory pin. Returns the OS error when aliases are
    /// unavailable on this host so the caller can skip without a false
    /// pass.
    fn create_filesystem_alias(
        real: &std::path::Path,
        alias: &std::path::Path,
    ) -> std::io::Result<()> {
        #[cfg(windows)]
        {
            let status = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(alias)
                .arg(real)
                .status()?;
            if status.success() {
                Ok(())
            } else {
                Err(std::io::Error::other("mklink junction creation failed"))
            }
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(real, alias)
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = (real, alias);
            Err(std::io::Error::other("no filesystem alias support"))
        }
    }

    #[test]
    fn alias_form_roots_still_match_cargo_alias_form_output() -> Result<(), String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let temp = std::env::temp_dir();
        let real = temp.join(format!("harness-alias-real-{stamp}"));
        let alias = temp.join(format!("harness-alias-link-{stamp}"));
        std::fs::create_dir_all(real.join("pkg/tests")).map_err(|error| error.to_string())?;
        std::fs::write(
            real.join("Cargo.toml"),
            "[workspace]
members = ['pkg']
",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(
            real.join("pkg/Cargo.toml"),
            "[package]
name='p'
version='0.1.0'
edition='2024'

[[test]]
name='mimic'
harness=false
",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(real.join("pkg/src.rs"), "").map_err(|error| error.to_string())?;
        std::fs::write(real.join("pkg/tests/mimic.rs"), "").map_err(|error| error.to_string())?;
        let alias_created = create_filesystem_alias(&real, &alias);
        if alias_created.is_err() {
            // Alias creation can be unavailable (no symlink privilege on
            // this host): the invariant is still pinned wherever aliases
            // exist, and skipping is not a pass for the alias path itself.
            let _ = std::fs::remove_dir_all(&real);
            return Ok(());
        }
        let verdict = cargo_test_target_harness_verdict(&alias, Path::new("pkg/tests/mimic.rs"));
        let _ = std::fs::remove_dir_all(&alias);
        let _ = std::fs::remove_dir_all(&real);
        assert_eq!(
            verdict,
            CargoHarnessVerdict::HarnessDisabled,
            "an alias-form root compares against cargo's alias-form inventory output"
        );
        Ok(())
    }

    /// #3608 review round five (HAkg): membership gating. A malformed
    /// manifest that is NOT a workspace member is ignored by cargo
    /// metadata — it neither rejects a valid member registration nor
    /// conflicts with it — while a malformed MEMBER manifest makes the
    /// whole workspace unresolvable and every verdict fails closed.
    #[test]
    fn membership_gates_the_declaration_map() -> Result<(), String> {
        let dir = unique_workspace("membership");
        make_dir(&dir, "member")?;
        make_dir(&dir, "stray")?;
        write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['member']\n")?;
        write_member_package(
            &dir,
            "member",
            "[package]\nname='m'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='target.rs'\nharness=false\n",
        )?;
        // A standalone nested manifest outside the member set is
        // malformed: it is not a member, so cargo metadata ignores it.
        write_file(&dir, "stray/Cargo.toml", "not [ valid toml")?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
        assert_eq!(
            verdict("member/target.rs"),
            CargoHarnessVerdict::HarnessDisabled,
            "a malformed nonmember manifest neither rejects nor conflicts"
        );

        // Even a nonmember declaring the same path with a conflicting
        // flag cannot create ambiguity: it is not part of the workspace.
        write_member_package(
            &dir,
            "stray",
            "[package]\nname='s'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../member/target.rs'\nharness=true\n",
        )?;
        assert_eq!(
            verdict("member/target.rs"),
            CargoHarnessVerdict::HarnessDisabled,
            "nonmember declarations cannot conflict with member targets"
        );

        // A malformed MEMBER manifest leaves the whole workspace
        // unresolvable: cargo metadata rejects it.
        write_file(&dir, "member/Cargo.toml", "not [ valid toml")?;
        assert_eq!(
            verdict("member/target.rs"),
            CargoHarnessVerdict::ManifestUnavailable,
            "a malformed member manifest fails closed"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review round five (HAkg): regular path dependencies of
    /// members join the member set, so a dependency package's shared
    /// harness declaration is honored.
    #[test]
    fn path_dependency_members_join_the_declaration_map() -> Result<(), String> {
        let dir = unique_workspace("pathdep");
        write_member_package(
            &dir,
            "crates/a",
            "[package]\nname='a'\nversion='0.1.0'\nedition='2024'\n\n[dependencies]\nb = { path = '../b' }\n",
        )?;
        write_member_package(
            &dir,
            "crates/b",
            "[package]\nname='b'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=false\n",
        )?;
        make_dir(&dir, "shared")?;
        write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['crates/a']\n")?;
        assert_eq!(
            cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
            CargoHarnessVerdict::HarnessDisabled,
            "the path-dependency member's declaration is honored"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review round five (HAkg): `[workspace.exclude]` removes
    /// members and glob expansion (`crates/*`) honors declared members.
    #[test]
    fn glob_members_honor_excludes() -> Result<(), String> {
        let dir = unique_workspace("glob");
        write_member_package(
            &dir,
            "crates/kept",
            "[package]\nname='kept'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=false\n",
        )?;
        make_dir(&dir, "crates/dropped")?;
        make_dir(&dir, "shared")?;
        write_file(
            &dir,
            "Cargo.toml",
            "[workspace]\nmembers = ['crates/*']\nexclude = ['crates/dropped']\n",
        )?;
        assert_eq!(
            cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
            CargoHarnessVerdict::HarnessDisabled,
            "the glob-kept member's declaration is honored"
        );
        // The excluded package declares the same path with a conflicting
        // flag: excluded from the member set, it cannot create ambiguity.
        write_member_package(
            &dir,
            "crates/dropped",
            "[package]\nname='dropped'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=true\n",
        )?;
        assert_eq!(
            cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
            CargoHarnessVerdict::HarnessDisabled,
            "the excluded member's conflicting declaration is ignored"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review round five (IZb_): a mid-pattern `**` spans
    /// arbitrarily deep directories — a harness-declaring package several
    /// directories below a `crates/**/pkg` member pattern resolves. Cargo
    /// rejects a glob match without a manifest exactly as the
    /// pre-#3634 emulation did: metadata fails closed.
    #[test]
    fn recursive_member_glob_reaches_deep_packages() -> Result<(), String> {
        let dir = unique_workspace("deep-glob");
        write_member_package(
            &dir,
            "crates/x/y/pkg",
            "[package]\nname='deep'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../../../shared/mimic.rs'\nharness=false\n",
        )?;
        make_dir(&dir, "shared")?;
        write_file(
            &dir,
            "Cargo.toml",
            "[workspace]\nmembers = ['crates/**/pkg']\n",
        )?;
        assert_eq!(
            cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
            CargoHarnessVerdict::HarnessDisabled,
            "the deep package's declaration is honored through the recursive glob"
        );
        // A trailing `**` reaches every manifest-carrying directory
        // below its base — including member `src/` directories, which
        // never carry manifests. Cargo rejects the whole shape (verified
        // against `cargo metadata`, #3634), so the verdict fails closed
        // even though `crates/x/y/pkg` itself is a valid declaring
        // member; the pre-#3634 emulation only failed closed once a
        // manifest-less directory was created by hand.
        write_member_package(
            &dir,
            "crates/x",
            "[package]\nname='x'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write_member_package(
            &dir,
            "crates/x/y",
            "[package]\nname='y'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        make_dir(&dir, "crates/x/y/nested")?;
        write_member_package(
            &dir,
            "crates/x/y/nested",
            "[package]\nname='nested'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write_file(
            &dir,
            "Cargo.toml",
            "[workspace]\nmembers = ['crates/x/**']\n",
        )?;
        assert_eq!(
            cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
            CargoHarnessVerdict::ManifestUnavailable,
            "a trailing ** glob over real packages matches manifest-less src/ directories: cargo rejects the shape"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review round five (IZc5): a declared member whose manifest
    /// does not exist is a broken workspace — cargo metadata rejects it
    /// and every custom-harness verdict fails closed, even when another
    /// member declares the registered target.
    #[test]
    fn missing_member_manifest_fails_closed() -> Result<(), String> {
        let dir = unique_workspace("absent-member");
        make_dir(&dir, "ghost")?;
        write_member_package(
            &dir,
            "real",
            "[package]\nname='real'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='target.rs'\nharness=false\n",
        )?;
        write_file(
            &dir,
            "Cargo.toml",
            "[workspace]\nmembers = ['ghost', 'real']\n",
        )?;
        // ghost/ is deliberately left without a Cargo.toml.
        assert_eq!(
            cargo_test_target_harness_verdict(&dir, Path::new("real/target.rs")),
            CargoHarnessVerdict::ManifestUnavailable,
            "the missing member manifest leaves the workspace incomplete"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review round five (IZdo): dev- and build-dependency path
    /// packages join the member set exactly as `cargo metadata` reports,
    /// so their harness declarations are honored even when that
    /// dependency is the only route to the package.
    #[test]
    fn dev_and_build_path_dependencies_join_the_member_set() -> Result<(), String> {
        let dir = unique_workspace("devbuild");
        write_member_package(
            &dir,
            "main",
            "[package]\nname='main'\nversion='0.1.0'\nedition='2024'\n\n[dev-dependencies]\ndevdep = { path = '../devdep' }\n\n[build-dependencies]\nbuilddep = { path = '../builddep' }\n",
        )?;
        write_member_package(
            &dir,
            "devdep",
            "[package]\nname='devdep'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='dev_mimic'\npath='../shared/dev.rs'\nharness=false\n",
        )?;
        write_member_package(
            &dir,
            "builddep",
            "[package]\nname='builddep'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='build_mimic'\npath='../shared/build.rs'\nharness=false\n",
        )?;
        make_dir(&dir, "shared")?;
        write_file(&dir, "Cargo.toml", "[workspace]\nmembers = ['main']\n")?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));
        assert_eq!(
            verdict("shared/dev.rs"),
            CargoHarnessVerdict::HarnessDisabled,
            "the dev-dependency member's declaration is honored"
        );
        assert_eq!(
            verdict("shared/build.rs"),
            CargoHarnessVerdict::HarnessDisabled,
            "the build-dependency member's declaration is honored"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review round six (I4dv), pinned as cargo's own behavior
    /// (#3634; empirically verified on the pinned toolchain against
    /// `cargo metadata`: an excluded direct path dependency stays outside
    /// `workspace_members`). A member depending on an excluded package by
    /// path does not give that package harness authority: its declarations
    /// validate nothing and conflict with nothing. The exclude x path-dep
    /// precedence is contested upstream; cargo's exclude-wins resolution
    /// is also the under-credit direction, so the pin is safe.
    #[test]
    fn excluded_path_dependency_gains_no_harness_authority() -> Result<(), String> {
        let dir = unique_workspace("excl-dep");
        write_member_package(
            &dir,
            "main",
            "[package]\nname='main'\nversion='0.1.0'\nedition='2024'\n\n[dependencies]\ndep = { path = '../dep' }\n",
        )?;
        write_member_package(
            &dir,
            "dep",
            "[package]\nname='dep'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../shared/mimic.rs'\nharness=true\n",
        )?;
        make_dir(&dir, "shared")?;
        write_file(
            &dir,
            "Cargo.toml",
            "[workspace]\nmembers = ['main']\nexclude = ['dep']\n",
        )?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));

        // The excluded dependency's harness = true declaration validates
        // nothing: the shared target matches no member declaration.
        assert_eq!(
            verdict("shared/mimic.rs"),
            CargoHarnessVerdict::NotDeclared,
            "the excluded dependency's declaration grants no authority"
        );

        // And it conflicts with nothing: a member declaration with the
        // opposite flag stays deterministic instead of becoming ambiguous.
        // The root here is a package so its own [[test]] declaration is
        // one a broken exclusion would have to clash with.
        write_file(
            &dir,
            "Cargo.toml",
            "[package]\nname='ws'\nversion='0.1.0'\nedition='2024'\n\n\
             [workspace]\nmembers = ['main']\nexclude = ['dep']\n\n\
             [[test]]\nname='mimic'\npath='shared/mimic.rs'\nharness=false\n",
        )?;
        make_dir(&dir, "src")?;
        write_file(&dir, "src/lib.rs", "")?;
        assert_eq!(
            verdict("shared/mimic.rs"),
            CargoHarnessVerdict::HarnessDisabled,
            "the excluded dependency's conflicting flag creates no ambiguity"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review round seven (Jhjw/Jlb0), pinned as cargo's own
    /// behavior (#3634; empirically verified against `cargo metadata`):
    /// exclusion is directory-prefix aware, so `exclude = ['dep']` keeps a
    /// nested `dep/sub` path dependency outside the member set and its
    /// harness declarations grant no authority.
    #[test]
    fn exclusion_prefix_covers_nested_path_dependencies() -> Result<(), String> {
        let dir = unique_workspace("excl-prefix");
        write_member_package(
            &dir,
            "main",
            "[package]\nname='main'\nversion='0.1.0'\nedition='2024'\n\n[dependencies]\nsub = { path = '../dep/sub' }\n",
        )?;
        write_member_package(
            &dir,
            "dep/sub",
            "[package]\nname='sub'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=true\n",
        )?;
        make_dir(&dir, "shared")?;
        write_file(
            &dir,
            "Cargo.toml",
            "[workspace]\nmembers = ['main']\nexclude = ['dep']\n",
        )?;
        let verdict = |relative: &str| cargo_test_target_harness_verdict(&dir, Path::new(relative));

        // The nested excluded dependency's declaration validates nothing.
        assert_eq!(
            verdict("shared/mimic.rs"),
            CargoHarnessVerdict::NotDeclared,
            "dep/sub is excluded through its parent directory prefix"
        );

        // And it conflicts with nothing: a member declaration with the
        // opposite flag stays deterministic instead of becoming ambiguous.
        write_file(
            &dir,
            "Cargo.toml",
            "[package]\nname='ws'\nversion='0.1.0'\nedition='2024'\n\n\
             [workspace]\nmembers = ['main']\nexclude = ['dep']\n\n\
             [[test]]\nname='mimic'\npath='shared/mimic.rs'\nharness=false\n",
        )?;
        make_dir(&dir, "src")?;
        write_file(&dir, "src/lib.rs", "")?;
        assert_eq!(
            verdict("shared/mimic.rs"),
            CargoHarnessVerdict::HarnessDisabled,
            "the nested excluded dependency's conflicting flag creates no ambiguity"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review round eight, shape A — explicit literal entry:
    /// `dep/sub` stays a member under `exclude = ['dep']` (verified
    /// against `cargo metadata`), so its `harness = false` declaration
    /// claims the target.
    #[test]
    fn explicit_literal_member_beats_parent_prefix_exclusion() -> Result<(), String> {
        let dir = unique_workspace("literal-member");
        write_member_package(
            &dir,
            "main",
            "[package]\nname='main'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write_member_package(
            &dir,
            "dep/sub",
            "[package]\nname='sub'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=false\n",
        )?;
        make_dir(&dir, "shared")?;
        write_file(
            &dir,
            "Cargo.toml",
            "[workspace]\nmembers = ['dep/sub']\nexclude = ['dep']\n",
        )?;
        assert_eq!(
            cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
            CargoHarnessVerdict::HarnessDisabled,
            "the explicit literal member is retained: its declaration claims the target"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3608 review round eight, shape B — glob-discovered member: the
    /// nested package reached through `dep/*` yields to the parent-prefix
    /// exclusion `dep`, so its declaration grants no authority. The
    /// declared path resolves inside the workspace
    /// (`../../shared/mimic.rs`), so the assertion actually discriminates:
    /// a regression that kept the member would surface its harness-enabled
    /// target as HarnessEnabled (round-eight review; fixture path fixed
    /// for #3634).
    #[test]
    fn glob_discovered_member_yields_to_parent_prefix_exclusion() -> Result<(), String> {
        let dir = unique_workspace("glob-member");
        write_member_package(
            &dir,
            "main",
            "[package]\nname='main'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write_member_package(
            &dir,
            "dep/sub",
            "[package]\nname='sub'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=true\n",
        )?;
        make_dir(&dir, "shared")?;
        write_file(
            &dir,
            "Cargo.toml",
            "[workspace]\nmembers = ['dep/*']\nexclude = ['dep']\n",
        )?;
        assert_eq!(
            cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
            CargoHarnessVerdict::NotDeclared,
            "the glob-discovered member is dropped: its declaration grants no authority"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3634 edge case 1: a member depending on a path through
    /// `[workspace.dependencies]` inheritance is a workspace member per
    /// `cargo metadata`, so the inherited dependency's `harness = false`
    /// declaration claims its target. The pre-#3634 emulation left the
    /// inherited dependency unresolved and under-credited the
    /// registration.
    #[test]
    fn workspace_inherited_path_dependency_joins_the_member_set() -> Result<(), String> {
        let dir = unique_workspace("ws-inherited");
        write_member_package(
            &dir,
            "crates/app",
            "[package]\nname='app'\nversion='0.1.0'\nedition='2024'\n\n[dependencies]\ndep = { workspace = true }\n",
        )?;
        write_member_package(
            &dir,
            "dep",
            "[package]\nname='dep'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../shared/mimic.rs'\nharness=false\n",
        )?;
        make_dir(&dir, "shared")?;
        write_file(
            &dir,
            "Cargo.toml",
            "[workspace]\nmembers = ['crates/app']\n\n[workspace.dependencies]\ndep = { path = 'dep' }\n",
        )?;
        assert_eq!(
            cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
            CargoHarnessVerdict::HarnessDisabled,
            "the workspace-inherited path dependency is a member: its declaration claims the target"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3634 edge case 2 (round-eight review): cargo treats
    /// `[workspace.exclude]` patterns as literal path prefixes — a
    /// wildcard component matches no member directory, verified against
    /// `cargo metadata` on the pinned toolchain. `exclude = ['dep/*']`
    /// therefore excludes nothing: the glob-matched member keeps its
    /// harness authority (shape: `members = ['dep/*']`), and so does the
    /// literal member under the same exclusion (shape:
    /// `members = ['dep/sub']`). The pre-#3634 emulation glob-matched
    /// exclude patterns and wrongly dropped both.
    #[test]
    fn exclude_wildcard_pattern_excludes_no_member() -> Result<(), String> {
        let dir = unique_workspace("exclude-wildcard");
        write_member_package(
            &dir,
            "main",
            "[package]\nname='main'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write_member_package(
            &dir,
            "dep/sub",
            "[package]\nname='sub'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=false\n",
        )?;
        make_dir(&dir, "shared")?;
        write_file(
            &dir,
            "Cargo.toml",
            "[workspace]\nmembers = ['dep/*']\nexclude = ['dep/*']\n",
        )?;
        assert_eq!(
            cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
            CargoHarnessVerdict::HarnessDisabled,
            "exclude = dep/* matches no member: dep/sub keeps its harness authority"
        );

        // The same holds for a literal member entry under the wildcard
        // exclusion: a literal prefix `dep/*` does not cover `dep/sub`.
        write_file(
            &dir,
            "Cargo.toml",
            "[workspace]\nmembers = ['dep/sub']\nexclude = ['dep/*']\n",
        )?;
        assert_eq!(
            cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
            CargoHarnessVerdict::HarnessDisabled,
            "the literal member is retained under the wildcard exclusion"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// #3634 (round-eight review): cargo expands character-class member
    /// globs — `members = ['crates/[ab]']` admits both packages, so the
    /// harness-declaring member's declaration claims the shared target.
    /// The pre-#3634 emulation treated the pattern as a literal
    /// directory, found no manifest there, and failed closed with
    /// ManifestUnavailable.
    #[test]
    fn character_class_member_glob_resolves() -> Result<(), String> {
        let dir = unique_workspace("charclass");
        write_member_package(
            &dir,
            "crates/a",
            "[package]\nname='a'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='mimic'\npath='../../shared/mimic.rs'\nharness=false\n",
        )?;
        write_member_package(
            &dir,
            "crates/b",
            "[package]\nname='b'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        make_dir(&dir, "crates/c")?;
        make_dir(&dir, "shared")?;
        write_file(
            &dir,
            "Cargo.toml",
            "[workspace]\nmembers = ['crates/[ab]']\n",
        )?;
        assert_eq!(
            cargo_test_target_harness_verdict(&dir, Path::new("shared/mimic.rs")),
            CargoHarnessVerdict::HarnessDisabled,
            "the character-class glob expands: member a's declaration claims the target"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
