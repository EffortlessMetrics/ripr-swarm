//! A directory name shared by a tool and a Rust module (#23710). Only the
//! exact files declared from a Cargo root may cross a directory exclusion.
//! Neither a nearby module nor a co-located Cargo cache grants a subtree.
use super::{
    declared_modules, declared_test_entry_points_at_file, declared_test_entry_runs,
    integration_test_roots, lexical, nearest_manifest_dir, normalize, production_roots_with_legacy,
    read_manifest,
};
use crate::analysis::syntax::{ModuleBuild, run_memo};
use crate::analysis::workspace::{SourceRole, is_regular_source_below_root};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// A test-only path to an existing member may preserve a registered test.
/// Only an ordinary declaration lets us select the file or propose a test.
#[derive(Clone, Copy, PartialEq)]
enum TestRoute {
    Absent,
    ExistingOnly,
    Ordinary,
}

#[derive(Clone, Copy)]
pub(in crate::analysis::workspace) struct Member {
    pub(in crate::analysis::workspace) role: SourceRole,
    test: TestRoute,
}

impl Member {
    pub(in crate::analysis::workspace) fn ordinary_test_route(&self) -> bool {
        self.test == TestRoute::Ordinary
    }
}

/// Directory components that can mask a Rust source role. Ordinary Cargo
/// targets and package roots keep their existing layout rules.
pub(in crate::analysis::workspace) fn is_directory_layout(dir: &Path) -> bool {
    matches!(
        dir.file_name().and_then(|name| name.to_str()),
        Some("fixtures" | "node_modules" | "examples" | "benches" | "target")
    ) || crate::analysis::language::is_generated_directory(dir)
}

/// A proposed test needs its own ordinary test route even for a deeper
/// file or a source target/ that the walk already enters.
pub(crate) fn excludes_new_tests(root: &Path, file: &Path) -> bool {
    file.ancestors().skip(1).any(|dir| {
        is_directory_layout(dir)
            && directory_modules(root, dir)
                .get(file)
                .is_some_and(|member| !member.ordinary_test_route())
    })
}

/// Each exclusion must be crossed separately. A test in an examples/
/// directory cannot authorize a surrounding fixtures/ directory.
pub(crate) fn excludes_existing_tests(root: &Path, file: &Path) -> bool {
    file.ancestors().skip(1).any(|dir| {
        let excluded = match dir.file_name().and_then(|name| name.to_str()) {
            Some("target") => {
                crate::analysis::workspace::walk_skips_build_dir(root, &root.join(dir))
            }
            // Deeper paths already participate as ordinary source. Keep
            // their existing routes, including an explicit test-only path.
            Some(name @ ("examples" | "benches")) => {
                super::super::source_role::cargo_discoverable_under(
                    &file.components().collect::<Vec<_>>(),
                    name,
                )
            }
            _ => is_directory_layout(dir),
        };
        excluded
            && directory_modules(root, dir)
                .get(file)
                .is_some_and(|member| member.test == TestRoute::Absent)
    })
}

/// Whether the relative Rust file has an ordinary module route through this
/// exact directory. A sibling dependency or nested package cannot opt it in.
pub(crate) fn is_declared_directory_module(root: &Path, file: &Path, dir: &Path) -> bool {
    directory_modules(root, dir).contains_key(file)
}

/// Workspace-relative members of a source directory, under the run's
/// committed-source view. Unlike the syntax facts, membership depends on
/// which files exist, so it must not survive the run.
pub(in crate::analysis::workspace) fn directory_modules(
    root: &Path,
    relative: &Path,
) -> Arc<BTreeMap<PathBuf, Member>> {
    run_memo::memoize_with(
        run_memo::Product::DirectoryModules,
        0,
        &format!("{root:?}"),
        &format!("{relative:?}"),
        || Arc::new(collect(root, relative)),
    )
}

fn hidden_target(directory: &Path, entry: &Path) -> bool {
    entry
        .strip_prefix(directory)
        .ok()
        .and_then(|path| path.components().next())
        .is_some_and(|name| name.as_os_str().to_string_lossy().starts_with('.'))
}

/// Look up each target once. A manifest can list hundreds of disabled
/// suite members alongside one active integration root.
fn test_settings(manifest: &toml::Value, package: &Path) -> BTreeMap<PathBuf, bool> {
    let mut settings = BTreeMap::new();
    for test in manifest
        .get("test")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
    {
        for path in super::declared_test_entry_paths(test, package) {
            let runs = declared_test_entry_runs(manifest, test)
                && declared_test_entry_points_at_file(test, package, &path);
            *settings.entry(path).or_default() |= runs;
        }
    }
    settings
}

/// The orphan check can over-collect candidate roots. A positive module
/// exception needs a live root and a separate decision for its test build.
#[derive(Clone, Copy)]
enum Root {
    ProductionOnly,
    WithUnitTests,
}

fn active_root(
    manifest: &toml::Value,
    package: &Path,
    entry: &Path,
    explicit: bool,
    legacy_names: Option<&BTreeSet<String>>,
) -> Option<Root> {
    let src = package.join("src");
    if entry == src.join("lib.rs")
        && manifest.get("lib").is_none()
        && super::uses_default_library_path(manifest)
    {
        return Some(Root::WithUnitTests);
    }
    let bin_dir = src.join("bin");
    let bin_name = if entry == src.join("main.rs") {
        manifest
            .get("package")?
            .get("name")
            .and_then(toml::Value::as_str)
    } else {
        super::inferred_target_name(&bin_dir, entry)
    };
    if !explicit
        && legacy_names.is_none()
        && (hidden_target(&bin_dir, entry)
            || bin_name.is_some_and(|name| {
                super::target_path_overridden(manifest.get("bin"), package, entry, name)
            }))
    {
        return None;
    }
    let declared_path = |row: &toml::Value| {
        row.get("path")
            .and_then(toml::Value::as_str)
            .map(|path| lexical(&package.join(path.trim())))
    };
    let library = manifest
        .get("lib")
        .filter(|lib| declared_path(lib).unwrap_or_else(|| src.join("lib.rs")) == entry);
    let bins = manifest
        .get("bin")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|bin| {
            declared_path(bin).map_or_else(
                || {
                    bin.get("name")
                        .and_then(toml::Value::as_str)
                        .is_some_and(|name| {
                            bin_name == Some(name)
                                || legacy_names.is_some_and(|names| names.contains(name))
                        })
                },
                |path| path == entry,
            )
        });
    let mut targets = library.into_iter().chain(bins).peekable();
    if targets.peek().is_none() {
        return Some(Root::WithUnitTests);
    }
    let mut enabled = None;
    for target in targets {
        if super::required_features_met(manifest, target) {
            if super::target_runs_libtest(target) {
                return Some(Root::WithUnitTests);
            }
            enabled = Some(Root::ProductionOnly);
        }
    }
    enabled
}

fn collect(root: &Path, relative: &Path) -> BTreeMap<PathBuf, Member> {
    let mut files = BTreeMap::new();
    if !relative
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
    {
        return files;
    }
    let floor = lexical(&normalize(root));
    let dir = floor.join(relative);
    let Some(package) = nearest_manifest_dir(&floor, &dir) else {
        return files;
    };
    // Keep ordinary package-level fixtures, dependencies and Cargo targets
    // out. A flat library can share its own target/ with Cargo's cache.
    if dir.parent() == Some(package.as_path()) && !dir.ends_with("target") {
        return files;
    }
    let regular = |file: &Path| {
        file.strip_prefix(&floor)
            .is_ok_and(|path| is_regular_source_below_root(root, path))
    };
    if !regular(&package.join("Cargo.toml")) {
        return files;
    }
    let Ok((text, manifest)) = read_manifest(root, &package) else {
        return files;
    };
    let mut test_roots = BTreeSet::new();
    let mut endpoints = BTreeSet::new();
    let relevant = |entry: &Path| {
        entry.starts_with(&package)
            && (entry.starts_with(&dir) || entry.parent().is_some_and(|base| dir.starts_with(base)))
    };
    let mut extend = |entry: &Path, build| {
        if entry.starts_with(&dir) {
            if matches!(build, ModuleBuild::Test) {
                endpoints.insert(entry.to_path_buf());
            }
            return;
        }
        let reached = declared_modules(root, entry, None, regular, Some(&dir), build);
        // Only a root whose test attributes and entry point passed the
        // ordinary walk can confirm an existing test below.
        if matches!(build, ModuleBuild::Test) && reached.contains(entry) {
            test_roots.insert(entry.to_path_buf());
        }
        for file in reached.iter().filter(|file| file.starts_with(&dir)) {
            let Ok(relative) = file.strip_prefix(&floor) else {
                continue;
            };
            let member = files.entry(relative.to_path_buf()).or_insert(Member {
                role: SourceRole::TestEvidence,
                test: TestRoute::Absent,
            });
            if matches!(build, ModuleBuild::Production) {
                member.role = SourceRole::ProductionSubject;
            } else {
                member.test = TestRoute::Ordinary;
            }
        }
    };
    let declared = super::declared_targets_from_manifest(&text, &package);
    let explicit = declared
        .production_roots
        .iter()
        .map(|path| lexical(path))
        .collect::<BTreeSet<_>>();
    // Ask about target presence with the overlay's original workspace
    // root. Its lexical spelling can be empty for a check run from ".".
    let Ok(local_package) = package.strip_prefix(&floor) else {
        return files;
    };
    let mut legacy = BTreeMap::<PathBuf, BTreeSet<String>>::new();
    let roots =
        production_roots_with_legacy(root, &manifest, &root.join(local_package), |file, name| {
            legacy
                .entry(lexical(file))
                .or_default()
                .insert(name.to_owned());
        });
    for entry in roots {
        let entry = lexical(&entry);
        if !relevant(&entry) {
            continue;
        }
        let Some(active) = active_root(
            &manifest,
            &package,
            &entry,
            explicit.contains(&entry),
            legacy.get(&entry),
        ) else {
            continue;
        };
        // Never splice part of a test build into a production route.
        extend(&entry, ModuleBuild::Production);
        if matches!(active, Root::WithUnitTests) {
            extend(&entry, ModuleBuild::Test);
        }
    }
    // Custom integration roots can live outside tests/. Look at those
    // paths directly unless this directory can belong to an inferred test.
    let tests = if dir.starts_with(package.join("tests")) {
        integration_test_roots(root, &manifest, &text, &package)
    } else {
        declared.tests
    };
    let mut settings = None;
    for entry in tests {
        let entry = lexical(&entry);
        if !relevant(&entry) {
            continue;
        }
        let runs = settings
            .get_or_insert_with(|| test_settings(&manifest, &package))
            .get(&entry)
            .copied()
            .unwrap_or_else(|| !hidden_target(&package.join("tests"), &entry));
        if runs {
            extend(&entry, ModuleBuild::Test);
        }
    }
    preserve_existing_tests(root, &floor, &dir, endpoints, test_roots, &mut files);
    // Explicit tests and benches already win in classify_with. A layout
    // exception must not turn an explicit example into a production target.
    let mut examples = BTreeSet::new();
    super::collect_explicit_paths(manifest.get("example"), &package, &mut examples);
    for example in examples {
        if let Ok(relative) = lexical(&example).strip_prefix(&floor)
            && let Some(member) = files.get_mut(relative)
        {
            member.role = SourceRole::ExampleEvidence;
        }
    }
    files
}

/// Include route decisions that can move without a change to a listed
/// file. A marker switches the walk at a source target, and a secondary
/// test path can depend on an omitted root or an otherwise empty directory.
pub(crate) fn directory_cache_paths(root: &Path, dir: &Path) -> Vec<PathBuf> {
    if !is_directory_layout(dir) {
        return Vec::new();
    }
    let members = directory_modules(root, dir);
    let mut paths: Vec<_> = members
        .iter()
        .filter(|(_, member)| member.test == TestRoute::ExistingOnly)
        .map(|(file, _)| file.clone())
        .collect();
    if !members.is_empty()
        && dir.ends_with("target")
        && super::super::walk_skips_build_dir(root, &root.join(dir))
    {
        paths.push(dir.to_path_buf());
    }
    paths
}

/// A second route can preserve an already indexed test. It can neither
/// grant a file membership nor authorize a new test in it.
fn preserve_existing_tests(
    root: &Path,
    floor: &Path,
    dir: &Path,
    endpoints: BTreeSet<PathBuf>,
    roots: BTreeSet<PathBuf>,
    files: &mut BTreeMap<PathBuf, Member>,
) {
    let regular = |file: &Path| {
        file.strip_prefix(floor)
            .is_ok_and(|path| is_regular_source_below_root(root, path))
    };
    let mut confirm = |entries: BTreeSet<PathBuf>, build, eligible: &dyn Fn(&Path) -> bool| {
        if entries.is_empty() {
            return;
        }
        let mut known: BTreeSet<_> = files
            .iter()
            .filter(|(file, member)| {
                member.test == TestRoute::Absent
                    && member.role.seeds_production_findings()
                    && eligible(file)
            })
            .map(|(file, _)| floor.join(file))
            .collect();
        let limit = matches!(build, ModuleBuild::Test).then_some(dir);
        for entry in entries {
            if known.is_empty() {
                break;
            }
            for path in declared_modules(root, &entry, Some(&known), regular, limit, build) {
                known.remove(&path);
                if let Ok(relative) = path.strip_prefix(floor)
                    && let Some(member) = files.get_mut(relative)
                {
                    member.test = TestRoute::ExistingOnly;
                }
            }
        }
    };
    // A running target inside the directory can test its own root and
    // ordinary children. Check its crate attributes even for the root.
    confirm(endpoints, ModuleBuild::Test, &|_| true);
    // Only files already indexed as example or bench evidence can keep
    // a test through a path override, possibly through an excluded helper.
    if let Some(name @ ("examples" | "benches")) = dir.file_name().and_then(|n| n.to_str()) {
        confirm(roots, ModuleBuild::ExistingTest, &|file| {
            super::super::source_role::cargo_discoverable_under(
                &file.components().collect::<Vec<_>>(),
                name,
            )
        });
    }
}
