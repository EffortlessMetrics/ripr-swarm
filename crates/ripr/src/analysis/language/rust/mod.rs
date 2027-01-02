//! Reference adapter for Rust.
//!
//! See `docs/specs/RIPR-SPEC-0026-language-adapter-contract.md`.
//!
//! `mod.rs` is the stable `analysis::language::rust` façade. Probe-family
//! lexical extraction lives in [`probes`]; Rust-local oracle/assertion
//! limitations live in [`oracles`]; repository discovery and repo-mode analysis
//! live in [`repo`]. Index construction and diff-pipeline extraction remain
//! here until later RA slices. Call sites keep the
//! `analysis::language::rust` path.
//!
//! This adapter hosts the existing Rust analysis pipeline behind the
//! `LanguageAdapter` seam. The bodies of `analyze_diff` and `analyze_repo`
//! are relocated from `analysis::pipeline` without behavior change; the
//! pipeline module is now a language-neutral orchestrator that loads the
//! diff, dispatches to this adapter, and applies sort + summary on the
//! returned findings.

mod asserted_message;
mod boundary_input;
mod default_build_view;
mod dependent_scope;
pub(crate) mod oracles;
mod partial_scope_narrow;
mod partial_test_tier;
pub(in crate::analysis) use partial_test_tier::is_test_support_path;
mod probe_shape;
mod probe_tasks;
pub(crate) mod probes;
mod program_entry;
mod program_tests;
mod proof_harness;
mod repo;
mod trait_value_tests;

pub(crate) use probe_shape::{
    producer_gap_names_seam_shape, rust_check_gap_file_agnostic_key, rust_check_gap_location,
    rust_gap_id_for_seam_shape, rust_gap_qualified_owner_for_function,
};
pub(crate) use probes::{
    changed_let_binding, mask_rust_char_literals, mask_rust_comments,
    mask_rust_comments_and_strings,
};

use super::super::probes as analysis_probes;
use super::super::{
    AnalysisMode, AnalysisOptions, classifier, classify, diff::ChangedFile, rust_index, workspace,
};
use super::{LanguageAdapter, LanguageDiffResult, LanguageId, LanguageRepoResult, route};
use crate::analysis::cancellation;
use crate::analysis::committed_source::{self, CommittedSourceRead, is_file_at};
use crate::analysis::diagnostic_origin::{
    OriginBuildContext, origin_sources, origins_for_rust_findings,
};
use crate::analysis::facts::RustIndex;
use crate::analysis::path_glob::{path_glob_matches, segment_glob_matches};
use crate::analysis::resource_cost::trace_latency_phase;
use crate::analysis::workspace::limitations_for_absent_changed_files;
use crate::config::OraclePolicy;
use crate::core_error::CoreError;
use crate::domain::{ExposureClass, Finding, Probe, StaticLimitKind, StopReason};
use rayon::prelude::*;

/// Stack of a classify worker; matches the `--budget` analysis thread.
const CLASSIFY_WORKER_STACK_BYTES: usize = 16 * 1024 * 1024;

#[cfg(test)]
thread_local! {
    /// Worker count a test pins for the classify pool on this thread; with
    /// `Some(0)` the pool cannot be built.
    static CLASSIFY_THREADS_FOR_TEST: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
}
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

mod lexical_test_grip;
pub(crate) use lexical_test_grip::LIMITATION_NAME as RUST_LEXICAL_TEST_INDEX_PARTIAL;

/// Default ceiling on the number of Rust files a diff-scoped analysis will
/// load into the index. A large multi-crate diff expands the index far beyond
/// the changed files (`select_rust_files_for_mode` pulls in whole touched
/// packages), and building that working set can exhaust a constrained runner
/// (issue #1023). Above this many files the analysis fails closed with a named
/// `diff_scope_oversized` error rather than exhausting host memory and aborting.
///
/// Raised from 800: this repository's own decomposition waves grew the
/// diff/repo-indexed working set to 802 files (796 at main `1b61c4757`,
/// +6 with the eval-sweep-check module split), so the repo's own dogfood
/// and smoke analyses tripped the default on an in-spec tree. 1200 keeps
/// real headroom for module splits while still failing closed on genuinely
/// oversized external scopes; constrained operators retain the
/// `RIPR_MAX_DIFF_INDEX_FILES` override.
///
/// Raised from 1200 to 10,000 once the dependent-scope narrowing (#5320)
/// moved the speed bound to [`DIFF_NARROW_INDEX_FILES`]. This guard now only
/// protects memory: measured diff runs cost about 0.1 to 0.35 MB per indexed
/// file (wasm-bindgen's 1,781-file `web-sys` selection 183 MB, bevy deep
/// 1,927 files 700 MB, a synthetic 16,000-file crate 493 MB), so 10,000 files
/// stays within a 7 GB hosted runner at the measured worst rate.
const DIFF_INDEX_FILE_LIMIT: usize = 10_000;

/// Default size above which a Draft/Fast selection narrows its dependent
/// packages (`RIPR_DIFF_DEPENDENT_SCOPE=auto`) and at which the on-demand
/// reach widening stops. It bounds time, not memory: on nushell a full
/// 1,838-file selection takes about 4x as long as the narrowed one with the
/// same findings. A selection that stays above it after narrowing (a changed
/// package that alone is larger) runs anyway, up to the hard
/// [`DIFF_INDEX_FILE_LIMIT`] guard.
const DIFF_NARROW_INDEX_FILES: usize = 1200;

/// Env override for [`DIFF_NARROW_INDEX_FILES`]. The effective value never
/// exceeds the effective `RIPR_MAX_DIFF_INDEX_FILES` limit, so lowering the
/// hard limit keeps narrowing below it exactly as before.
const DIFF_NARROW_INDEX_FILES_ENV: &str = "RIPR_DIFF_NARROW_INDEX_FILES";

/// Hard analysis-cost guard for the repo-scoped path (#2109): moved to [`repo`].
/// Diff path caps remain below.
/// Env override for [`DIFF_INDEX_FILE_LIMIT`]. Operators on larger, well-resourced
/// runners raise it; CI can lower it to exercise the guard.
pub(crate) use crate::diff_scope_guard::DIFF_INDEX_FILE_LIMIT_ENV;

/// Default ceiling on the number of added/removed Rust diff lines that may be
/// expanded into probes. Large code-motion PRs can touch only one indexed file
/// but still create thousands of probe/classifier records, exhausting
/// constrained runners before an artifact is written (#1324). Applied to the
/// files a run analyzes: a larger diff degrades into a `limited_partial_scope`
/// partition that leaves out any file over the limit (#13641), and refuses only
/// when no changed file fits.
const DIFF_CHANGED_RUST_LINE_LIMIT: usize = 2_000;

/// Env override for [`DIFF_CHANGED_RUST_LINE_LIMIT`]. Operators can raise it
/// for larger runners or lower it to exercise the guard.
pub(crate) use crate::diff_scope_guard::DIFF_CHANGED_RUST_LINE_LIMIT_ENV;

/// The `diff_scope_oversized` refusal for an index of `files` Rust files.
fn diff_scope_oversized_error(files: usize, scope_limit: usize) -> CoreError {
    CoreError::from(
        crate::diff_scope_guard::DiffScopeOversized::rust_indexed_files(files, scope_limit),
    )
}
const NO_TESTS_INFECTION_SUMMARY: &str =
    "No tests were found, so activation/infection cannot be estimated";
const NO_STATICALLY_REACHABLE_TEST_PATH_INFECTION_SUMMARY: &str =
    "No statically reachable test path was found, so activation/infection cannot be estimated";

fn diff_index_file_limit() -> Result<usize, String> {
    diff_index_file_limit_from_env(diff_limit_env(DIFF_INDEX_FILE_LIMIT_ENV))
}

fn diff_narrow_index_files(hard_limit: usize) -> Result<usize, String> {
    diff_narrow_index_files_from_env(diff_limit_env(DIFF_NARROW_INDEX_FILES_ENV), hard_limit)
}

#[cfg(test)]
std::thread_local! {
    // Thread-owned so parallel tests never see each other's limits.
    static FORCED_DIFF_LIMIT_ENV: std::cell::RefCell<Vec<(&'static str, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The diff limit env var `name`, or a value a test forced on this thread.
pub(crate) fn diff_limit_env(name: &'static str) -> Result<String, std::env::VarError> {
    #[cfg(test)]
    {
        let forced = FORCED_DIFF_LIMIT_ENV.with(|forced| {
            forced
                .borrow()
                .iter()
                .find(|(forced_name, _)| *forced_name == name)
                .map(|(_, value)| value.clone())
        });
        if let Some(value) = forced {
            return Ok(value);
        }
    }
    std::env::var(name)
}

/// Run `work` with the diff limit env vars in `values` forced on this
/// thread, so a test drives the real lookups without touching the process
/// environment.
#[cfg(test)]
pub(crate) fn with_forced_diff_limit_env<T>(
    values: &[(&'static str, &str)],
    work: impl FnOnce() -> T,
) -> T {
    FORCED_DIFF_LIMIT_ENV.with(|forced| {
        *forced.borrow_mut() = values
            .iter()
            .map(|(name, value)| (*name, (*value).to_string()))
            .collect();
    });
    let result = work();
    FORCED_DIFF_LIMIT_ENV.with(|forced| forced.borrow_mut().clear());
    result
}

fn diff_narrow_index_files_from_env(
    value: Result<String, std::env::VarError>,
    hard_limit: usize,
) -> Result<usize, String> {
    positive_limit_from_env(DIFF_NARROW_INDEX_FILES_ENV, DIFF_NARROW_INDEX_FILES, value)
        .map(|narrow| narrow.min(hard_limit))
}

/// Admit only Git-tracked open paths. Discovery excludes symlinks and
/// generated surfaces separately; a newly opened untracked file does not
/// enter the index solely because it is open. Inherited mode selection may
/// independently load an untracked source and capture its consumed bytes.
fn tracked_open_rust_index_paths(
    options: &AnalysisOptions,
    discovered: &[PathBuf],
    scope_limit: usize,
) -> Result<BTreeSet<PathBuf>, CoreError> {
    let discovered = discovered.iter().collect::<BTreeSet<_>>();
    let candidates = options
        .open_rust_index_paths
        .iter()
        .filter(|path| discovered.contains(*path))
        .filter_map(|path| path.to_str().map(|text| text.replace('\\', "/")))
        .collect::<BTreeSet<_>>();
    if candidates.len() > scope_limit {
        return Err(CoreError::from(
            crate::diff_scope_guard::DiffScopeOversized::rust_open_files_admitted(
                candidates.len(),
                scope_limit,
            ),
        ));
    }
    let candidates = candidates.into_iter().collect::<Vec<_>>();
    let admitted = candidates.iter().cloned().collect::<BTreeSet<_>>();
    let mut tracked = BTreeSet::new();
    for chunk in candidates.chunks(128) {
        cancellation::checkpoint()?;
        let mut args = vec!["--literal-pathspecs", "ls-files", "-z", "--"];
        args.extend(chunk.iter().map(String::as_str));
        let output = crate::git::run_git_output_with_optional_deadline_and_limit(
            &options.root,
            &args,
            options.git_timeout,
            4 * 1024 * 1024,
        )
        .map_err(|error| {
            CoreError::message(format!("open Rust source tracking probe failed: {error}"))
        })?;
        if !output.status.success() {
            return Err(CoreError::message(format!(
                "open Rust source tracking probe exited with {}",
                output.status
            )));
        }
        tracked.extend(
            output
                .stdout
                .split(|byte| *byte == 0)
                .filter_map(|record| std::str::from_utf8(record).ok())
                .filter(|record| admitted.contains(*record))
                .map(PathBuf::from),
        );
    }
    Ok(tracked)
}

fn diff_index_file_limit_from_env(
    value: Result<String, std::env::VarError>,
) -> Result<usize, String> {
    positive_limit_from_env(DIFF_INDEX_FILE_LIMIT_ENV, DIFF_INDEX_FILE_LIMIT, value)
}

/// How many files the full selection indexes once the admitted open files
/// join it: an open file the selection already holds counts once.
fn selection_with_open_files(selected: &[PathBuf], open: &BTreeSet<PathBuf>) -> usize {
    selected.len() + open.iter().filter(|file| !selected.contains(file)).count()
}

/// Drops the [`unreached_test_files`] from a diff run's loaded files.
fn drop_unreached_test_files(
    root: &Path,
    source_role_context: &workspace::SourceRoleContext,
    changed_rust_paths: &[PathBuf],
    test_harnesses: &[crate::config::TestHarnessRegistration],
    loaded_files: Vec<(PathBuf, Vec<u8>)>,
) -> Vec<(PathBuf, Vec<u8>)> {
    let orphans = unreached_test_files(
        root,
        source_role_context,
        changed_rust_paths,
        test_harnesses,
        &loaded_files,
    );
    if orphans.is_empty() {
        return loaded_files;
    }
    loaded_files
        .into_iter()
        .filter(|(path, _)| !orphans.contains(&workspace::normalize_path(path)))
        .collect()
}

/// The repo-scan form of the diff path's drop (#6979): no file is a changed
/// one, and the index is already built, so the unreached files lose only
/// their tests. Their functions stay, so repo seam seeding is unchanged.
/// A trybuild pass file is loaded by no Cargo target, yet its `main` runs
/// when its runner does, so that registered test follows the runner.
/// `keep` (a targeted rerun's named test file) keeps its tests so the caller
/// can refuse it by name; the result says whether that file is unreached.
pub(in crate::analysis) fn withhold_unreached_tests(
    root: &Path,
    test_harnesses: &[crate::config::TestHarnessRegistration],
    index: &mut RustIndex,
    keep: Option<&Path>,
) -> bool {
    let unreached = {
        let sources = index
            .files()
            .iter()
            .map(|(path, facts)| (path.clone(), facts.data().source.as_bytes()))
            .collect::<Vec<_>>();
        // With no changed path the walk reads nothing from a source-role
        // context, so the default one is enough.
        let context = workspace::SourceRoleContext::default();
        let orphans = unreached_test_files(root, &context, &[], test_harnesses, &sources);
        sources
            .into_iter()
            .map(|(path, _)| path)
            .filter(|path| orphans.contains(&workspace::normalize_path(path)))
            .collect::<BTreeSet<_>>()
    };
    crate::analysis::facts::withhold_unrun_tests(index, &unreached, keep)
}

/// The files that hold tests ripr can show a default `cargo test` does not
/// run, as normalized paths: no Cargo target's module tree reaches them, so
/// rustc never compiles them (#6965), or only a switched-off target does
/// (`test = false`, `harness = false`, unmet `required-features`; #8016,
/// #19999). A changed file is dropped when its own #4435 orphan check already
/// proved it unreached; an unchanged one when the walk below does. A file
/// that spells neither `test` nor the last segment of a built-in test
/// attribute or configured harness marker cannot register one (`#[test]`,
/// `#[quickcheck]`, `proptest!`, a registered `#[myco::spec]`) and is kept.
///
/// The module-tree walk parses every module of a package, so it runs only
/// for suspects: test files whose module name no loaded file of their
/// package declares outside comments/strings, and no loaded file spells as a
/// path, and target roots in a package that turns Cargo's
/// target discovery off. A declaration counts only from a file that is
/// itself a target root or declared the same way (#19651). Anything else
/// keeps its tests without a walk.
///
/// The drop inherits the walk's unmodeled cases (module_graph.rs header): a
/// package outside the analyzed root that reaches in through `#[path]` or a
/// `[[test]] path`, and `mod Foo;` resolving to `foo.rs` on a
/// case-insensitive file system. Either can cost a compiled test its credit.
fn unreached_test_files<B: AsRef<[u8]> + Sync>(
    root: &Path,
    source_role_context: &workspace::SourceRoleContext,
    changed_rust_paths: &[PathBuf],
    test_harnesses: &[crate::config::TestHarnessRegistration],
    loaded_files: &[(PathBuf, B)],
) -> BTreeSet<String> {
    // `#[quickcheck]` or a registered `myco::spec` need not spell `test`
    // (#6984 review), so every test-producing attribute's last segment also
    // marks a test file.
    let mut needles = vec![b"test".as_slice()];
    needles.extend(
        crate::analysis::facts::BUILT_IN_TEST_ATTRIBUTE_PATHS
            .iter()
            .copied()
            .chain(test_harnesses.iter().map(|harness| harness.marker.as_str()))
            .filter_map(|marker| marker.rsplit("::").next())
            .filter(|segment| !segment.is_empty())
            .map(str::as_bytes),
    );
    let needles = needles_no_other_implies(needles);
    let holds_tests = |bytes: &[u8]| needles.iter().any(|needle| contains_bytes(bytes, needle));
    let changed = changed_rust_paths
        .iter()
        .map(|path| workspace::normalize_path(path))
        .collect::<BTreeSet<_>>();
    let mut mentioned = None;
    let mut manifests = BTreeMap::new();
    let mut target_manifests = BTreeMap::new();
    // A shadowed integration-test root and every file its fully resolved
    // module tree loads are asked whatever they hold (#19642): while an
    // unbuilt root stays indexed its `mod` items still claim their children,
    // so a child a built target also loads has two parents.
    let shadowed_trees = workspace::loaded_files_in_shadowed_test_root_trees(
        root,
        loaded_files.iter().map(|(path, _)| path.as_path()),
    );
    let in_shadowed_tree = |path: &Path| shadowed_trees.iter().any(|tree| tree.contains(path));
    // What the walk is asked without the #19642 rule: an unchanged
    // test-holding file nothing visibly declares.
    let mut plain_suspect = |path: &PathBuf, bytes: &[u8]| {
        if changed.contains(&workspace::normalize_path(path)) || !holds_tests(bytes) {
            return false;
        }
        // A mention spares a file the walk, and a spared file stays indexed.
        // What a shadowed tree spells is no declaration any build reads, so
        // it spares nothing: a file only such a tree names is asked like
        // one nothing names.
        let mentioned = mentioned.get_or_insert_with(|| {
            mentioned_module_names(
                root,
                loaded_files
                    .iter()
                    .filter(|(path, _)| !in_shadowed_tree(path)),
                &mut manifests,
            )
        });
        may_be_unreached(root, path, mentioned, &mut manifests, &mut target_manifests)
    };
    // Whether the walk would be asked about a plain suspect if no tree were
    // set aside, that is, with what the trees spell counted as mentions.
    let mut all_mentioned = None;
    let mut all_manifests = BTreeMap::new();
    let mut all_target_manifests = BTreeMap::new();
    let mut asked_without_trees = |path: &PathBuf| {
        shadowed_trees.is_empty() || {
            let mentioned = all_mentioned.get_or_insert_with(|| {
                mentioned_module_names(root, loaded_files.iter(), &mut all_manifests)
            });
            may_be_unreached(
                root,
                path,
                mentioned,
                &mut all_manifests,
                &mut all_target_manifests,
            )
        }
    };
    let mut plain_suspects = BTreeSet::new();
    let mut suspects = Vec::new();
    // Files asked only because a shadowed tree exists: they sit in one, or
    // only a tree names them. Without that root the run would not walk for
    // them, so their walk stays inside the workspace: an input the unbuilt
    // root alone brings in is not read.
    let mut tree_only_suspects = Vec::new();
    for (path, bytes) in loaded_files {
        let plain = plain_suspect(path, bytes.as_ref());
        if plain {
            plain_suspects.insert(workspace::normalize_path(path));
        }
        if plain && asked_without_trees(path) {
            suspects.push(path.as_path());
        } else if plain || in_shadowed_tree(path) {
            tree_only_suspects.push(path.as_path());
        }
    }
    // A changed file the #4435 walk already proved unreached seeds no
    // probe, but its tests would still relate to the other changed files:
    // a new test file whose `mod` was forgotten is the common case.
    let mut orphans = source_role_context
        .module_graph_orphans
        .iter()
        .map(|path| workspace::normalize_path(path))
        .filter(|path| changed.contains(path))
        // The production-like opt-in still seeds probes for an orphan, and
        // those probes need the file's owners in the index (#4586).
        .filter(|path| !workspace::seeds_diff_probes(Path::new(path), source_role_context))
        .filter(|path| {
            loaded_files.iter().any(|(loaded, bytes)| {
                workspace::normalize_path(loaded) == *path && holds_tests(bytes.as_ref())
            })
        })
        .collect::<BTreeSet<_>>();
    if !suspects.is_empty() || !tree_only_suspects.is_empty() {
        let mut probe = source_role_context.clone();
        probe.module_graph_orphans.clear();
        if !suspects.is_empty() {
            workspace::apply_module_graph_evidence(root, &mut probe, suspects);
        }
        if !tree_only_suspects.is_empty() {
            workspace::apply_module_graph_evidence_inside_workspace(
                root,
                &mut probe,
                tree_only_suspects,
            );
        }
        let reached = shadowed_trees
            .iter()
            .flat_map(|tree| workspace::shadowed_tree_files_running_tests_load(root, tree))
            .map(workspace::normalize_path)
            .collect::<BTreeSet<_>>();
        let mut unreached = probe
            .module_graph_orphans
            .iter()
            .map(|path| workspace::normalize_path(path))
            // A changed file is asked only so its tree can be judged.
            .filter(|path| !changed.contains(path))
            .collect::<BTreeSet<_>>();
        // Dropping an unbuilt root also removes the parent of every file it
        // loads, and a test file left indexed without a parent reads as a
        // target of its own. So a shadowed tree is settled only as a whole:
        // each of its files is either dropped here or loaded by a test
        // target `cargo test` runs, which then is its parent. Any other
        // outcome (a changed file, an incomplete walk elsewhere, a loader
        // that is a bench, an example, a library or a switched-off test)
        // leaves the tree as it was before the #19642 rule.
        // Trees can share a file, so a retraction in one can unsettle
        // another: repeat until none moves.
        loop {
            let mut retracted = false;
            for tree in &shadowed_trees {
                let settled = tree.iter().all(|path| {
                    let path = workspace::normalize_path(path);
                    unreached.contains(&path) || orphans.contains(&path) || reached.contains(&path)
                });
                if !settled {
                    for path in tree {
                        let path = workspace::normalize_path(path);
                        if !plain_suspects.contains(&path) {
                            retracted |= unreached.remove(&path);
                        }
                    }
                }
            }
            if !retracted {
                break;
            }
        }
        orphans.extend(unreached);
    }
    orphans.extend(cargo_skipped_test_files(
        root,
        test_harnesses,
        loaded_files,
        &holds_tests,
    ));
    // #19999: a test-holding file in the tree of an integration-test root
    // libtest does not run (a renamed harness-less or switched-off table on
    // a `tests/<name>/main.rs`, discovery off, or a `#![no_main]` root)
    // keeps no credit from that root, even though the switched target's own
    // walk reaches it. A file a running test, library or binary target
    // loads keeps its reading.
    if !shadowed_trees.is_empty() {
        let reached = shadowed_trees
            .iter()
            .flat_map(|tree| workspace::shadowed_tree_files_running_tests_load(root, tree))
            .map(workspace::normalize_path)
            .collect::<BTreeSet<_>>();
        // A registered harness root runs as that harness (#3532), so it
        // keeps its reading here as it does in `cargo_skipped_test_files`.
        // Its modules do not: nothing reads trials out of them.
        let harness_roots = rust_index::validated_file_wide_harness_targets(root, test_harnesses)
            .iter()
            .map(|target| workspace::normalize_path(target))
            .collect::<BTreeSet<_>>();
        for (path, bytes) in loaded_files {
            let normalized = workspace::normalize_path(path);
            if harness_roots.contains(&normalized) {
                continue;
            }
            if shadowed_trees
                .iter()
                .any(|tree| tree.contains(path.as_path()))
                && holds_tests(bytes.as_ref())
                && !reached.contains(&normalized)
            {
                orphans.insert(normalized);
            }
        }
    }
    // A trybuild pass file is loaded by no target, yet its runner builds and
    // runs it (#23047): the word `test` in it (`let latest`, a comment) is no
    // reason to drop it. One that spells a test attribute stays dropped,
    // because trybuild runs its `main` alone. A dropped runner runs nothing.
    if orphans.iter().any(|path| path.contains("tests/ui/")) {
        let kept = loaded_files
            .iter()
            .filter(|(path, _)| !orphans.contains(&workspace::normalize_path(path)));
        let candidates = loaded_files.iter().filter(|(path, bytes)| {
            let bytes: &[u8] = bytes.as_ref();
            orphans.contains(&workspace::normalize_path(path))
                && !spells_test_registration(bytes, &needles)
        });
        let files = kept
            .chain(candidates)
            .map(|(path, bytes)| {
                let bytes: &[u8] = bytes.as_ref();
                (path.as_path(), bytes)
            })
            .collect::<Vec<_>>();
        for path in crate::analysis::facts::trybuild_pass::runner_selected_pass_files(root, &files)
        {
            orphans.remove(&workspace::normalize_path(&path));
        }
    }
    // The mentions above scanned every loaded file.
    workspace::keep_module_tree_scans(root);
    orphans
}

/// Whether `bytes` has one of `needles` inside an attribute or in front of a
/// macro's `!`, the two ways to register a test (`#[test]`, `proptest!`). A
/// commented one counts too: the answer only ever keeps a file dropped.
fn spells_test_registration(bytes: &[u8], needles: &[&[u8]]) -> bool {
    let spells = |text: &[u8]| needles.iter().any(|needle| contains_bytes(text, needle));
    let attribute = bytes
        .split(|byte| *byte == b'#')
        .skip(1)
        .any(|rest| spells(rest.split(|byte| *byte == b']').next().unwrap_or_default()));
    attribute
        || bytes.split(|byte| *byte == b'!').any(|before| {
            let name = before
                .rsplit(|byte| !byte.is_ascii_alphanumeric() && *byte != b'_')
                .next();
            name.is_some_and(spells)
        })
}

/// Test-holding files that a declared `[[test]]` target keeps out of
/// `cargo test` (#8016): `test = false`, unmet default-feature
/// `required-features` (both established by cargo metadata), or `harness =
/// false` when no registration names the file as a custom harness, so
/// nothing but libtest could have run its `#[test]` functions. Only packages
/// whose manifest spells `[[test]]` are asked, because only a declaration can
/// switch these keys. Unavailable metadata is not a skip. In a
/// committed-history check the metadata answers for `HEAD` (#21936). A crate root or a file another file declares as a module
/// is shared with a live target, so it keeps its tests.
fn cargo_skipped_test_files<B: AsRef<[u8]> + Sync>(
    root: &Path,
    test_harnesses: &[crate::config::TestHarnessRegistration],
    loaded_files: &[(PathBuf, B)],
    holds_tests: &dyn Fn(&[u8]) -> bool,
) -> BTreeSet<String> {
    let mut skipped = BTreeSet::new();
    let mut manifests = BTreeMap::new();
    let mut declares_tests: BTreeMap<PathBuf, bool> = BTreeMap::new();
    let mut inventory = workspace::ManifestInventory::default();
    let mut mentioned = None;
    let mut package_manifests = BTreeMap::new();
    for (path, bytes) in loaded_files {
        if !holds_tests(bytes.as_ref()) {
            continue;
        }
        let Some(package) = owning_manifest_dir(root, path, &mut manifests) else {
            continue;
        };
        let declares = *declares_tests.entry(package.clone()).or_insert_with(|| {
            committed_source::read_source_bytes(root, &package.join("Cargo.toml"))
                .ok()
                .flatten()
                .is_some_and(|bytes| contains_bytes(&bytes, b"[[test]]"))
        });
        if !declares {
            continue;
        }
        let normalized = workspace::normalize_path(path);
        let harness_off = !test_harnesses.iter().any(|harness| {
            harness.file_wide_harness_evidence()
                && workspace::normalize_path(&harness.target) == normalized
        }) && matches!(
            inventory.verdict(root, path),
            workspace::CargoHarnessVerdict::HarnessDisabled
        );
        if !(harness_off || inventory.cargo_test_collection_skipped(root, path)) {
            continue;
        }
        let relative = path.strip_prefix(&package).unwrap_or(path);
        let crate_root = matches!(
            relative.to_str(),
            Some("src/lib.rs" | "src/main.rs" | "build.rs")
        ) || relative.starts_with("src/bin");
        let stem = path.file_stem().and_then(|stem| stem.to_str());
        let declared_module = stem.is_some_and(|stem| {
            mentioned
                .get_or_insert_with(|| {
                    mentioned_module_names(root, loaded_files, &mut package_manifests)
                })
                .mentions(&Some(package.clone()), stem)
        });
        if !crate_root && !declared_module {
            skipped.insert(normalized);
        }
    }
    skipped
}

/// `needles` without repeats and without any needle that contains another:
/// a text holding `rstest` holds `test`, so "holds any of them" has the same
/// answer for the shorter list (#21685). The built-in markers end in `test`
/// a dozen times over, and every file holding none was searched once per
/// entry.
fn needles_no_other_implies(needles: Vec<&[u8]>) -> Vec<&[u8]> {
    let mut kept: Vec<&[u8]> = Vec::new();
    for needle in &needles {
        let implied = needles
            .iter()
            .any(|other| other.len() < needle.len() && contains_bytes(needle, other));
        if !implied && !kept.contains(needle) {
            kept.push(needle);
        }
    }
    kept
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    // Every haystack contains the empty needle.
    let Some((first, rest)) = needle.split_first() else {
        return true;
    };
    // Step from one occurrence of the first byte to the next; comparing
    // the needle at every offset made this the largest single-thread cost
    // of a large workspace's test-file pass (#21685).
    let mut from = 0;
    while let Some(at) = haystack
        .get(from..)
        .and_then(|tail| tail.iter().position(|byte| byte == first))
    {
        let after = from + at + 1;
        if haystack
            .get(after..)
            .is_some_and(|tail| tail.starts_with(rest))
        {
            return true;
        }
        from = after;
    }
    false
}

/// The module names the loaded files mention: `mod <name>` declarations,
/// keyed by the declaring file's package, and every file stem spelled
/// before `.rs` in a string (`#[path]`, `include!`), which may cross
/// packages. A textual over-approximation: it only decides which files
/// skip the walk, so a miss costs a walk and never a verdict.
///
/// It also holds the exact files each loaded file's module-tree scan
/// resolves to (#19984): a name or stem alone no longer spares a file,
/// because `mod strong;` inside an inline module and a literal
/// `#[path = "Q/strong.rs"]` both name a different `strong.rs` than the
/// one beside the declaring file.
#[derive(Default)]
struct MentionedModules {
    /// Per package, each declared module name and the files declaring it.
    declared: BTreeMap<Option<PathBuf>, BTreeMap<String, BTreeSet<PathBuf>>>,
    path_stems: BTreeSet<String>,
    /// Resolved module-tree targets, by normalized target path, with the
    /// files declaring them.
    path_targets: BTreeMap<PathBuf, BTreeSet<PathBuf>>,
}

impl MentionedModules {
    fn mentions(&self, package: &Option<PathBuf>, name: &str) -> bool {
        self.path_stems.contains(name)
            || self
                .declared
                .get(package)
                .is_some_and(|names| names.contains_key(name))
    }

    /// Whether a mention that a built file could make spares the file at
    /// `candidate`: some loaded file's module-tree scan resolves a module
    /// edge to exactly that file, and the declaring file is itself a target
    /// root or is spared the same way. A mention only from files nothing
    /// mentions in turn (`tests/common/mod.rs` with no `mod common;`, a
    /// stray `notes/x.rs`) spares nothing (#19651): rustc never loads such
    /// a declarer, so its `mod` text cannot keep a test file built. A cycle
    /// spares nothing; the walk then decides, which costs a parse and never
    /// a verdict.
    ///
    /// The match is on the resolved target, not the declared name or the
    /// literal's stem (#19984): `mod wrapper { #[path = "Q/strong.rs"] mod
    /// strong; }` in `tests/real.rs` loads `tests/wrapper/Q/strong.rs`, so
    /// it spares neither `tests/Q/strong.rs` nor an unloaded
    /// `tests/N/strong.rs` that merely shares the stem.
    fn spared_by_reachable_mention(
        &self,
        root: &Path,
        candidate: &Path,
        manifests: &mut BTreeMap<PathBuf, bool>,
        visiting: &mut BTreeSet<(Option<PathBuf>, String)>,
    ) -> bool {
        let candidate = PathBuf::from(workspace::normalize_path(candidate));
        let Some(declarers) = self.path_targets.get(&candidate) else {
            return false;
        };
        declarers.iter().any(|declarer| {
            let Some(declarer_name) = non_root_module_name(root, declarer, manifests) else {
                return true;
            };
            // Every `mod.rs` shares the stem `mod`, so a `"x/mod.rs"` literal
            // names no particular declarer; the walk resolves real paths.
            let stem = declarer.file_stem().and_then(|stem| stem.to_str());
            stem.is_some_and(|stem| stem != "mod" && self.path_stems.contains(stem))
                || self.declarer_is_reachable(
                    root,
                    &owning_manifest_dir(root, declarer, manifests),
                    &declarer_name,
                    manifests,
                    visiting,
                )
        })
    }

    /// Whether a `mod name` mention of `name` comes from a file that is
    /// itself a target root or is spared the same way (the #19651
    /// reachable-declarer recursion, keyed by name as before).
    fn declarer_is_reachable(
        &self,
        root: &Path,
        package: &Option<PathBuf>,
        name: &str,
        manifests: &mut BTreeMap<PathBuf, bool>,
        visiting: &mut BTreeSet<(Option<PathBuf>, String)>,
    ) -> bool {
        if self.path_stems.contains(name) {
            return true;
        }
        let Some(declarers) = self.declared.get(package).and_then(|names| names.get(name)) else {
            return false;
        };
        if !visiting.insert((package.clone(), name.to_string())) {
            return false;
        }
        declarers.iter().any(|declarer| {
            let Some(declarer_name) = non_root_module_name(root, declarer, manifests) else {
                return true;
            };
            let stem = declarer.file_stem().and_then(|stem| stem.to_str());
            stem.is_some_and(|stem| stem != "mod" && self.path_stems.contains(stem))
                || self.declarer_is_reachable(
                    root,
                    &owning_manifest_dir(root, declarer, manifests),
                    &declarer_name,
                    manifests,
                    visiting,
                )
        })
    }
}

/// The module name a `mod` must spell to load `path`, or `None` when `path`
/// may be a target root that rustc loads without one: a `lib.rs`,
/// `main.rs` or `build.rs`, a file directly in `src/bin/`, or a file
/// directly in a `tests/`, `benches/` or `examples/` directory beside a
/// manifest. Reading too many files as roots only spares a file the walk,
/// as before #19651.
fn non_root_module_name(
    root: &Path,
    path: &Path,
    manifests: &mut BTreeMap<PathBuf, bool>,
) -> Option<String> {
    let file_name = path.file_name()?.to_str()?;
    if matches!(file_name, "lib.rs" | "main.rs" | "build.rs") {
        return None;
    }
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let parent_name = parent.file_name().and_then(|name| name.to_str());
    let grandparent = parent.parent().unwrap_or_else(|| Path::new(""));
    let grandparent_name = grandparent.file_name().and_then(|name| name.to_str());
    if parent_name == Some("bin") && grandparent_name == Some("src") {
        return None;
    }
    if matches!(parent_name, Some("tests" | "benches" | "examples"))
        && *manifests
            .entry(grandparent.to_path_buf())
            .or_insert_with(|| is_file_at(&root.join(grandparent).join("Cargo.toml")))
    {
        return None;
    }
    Some(match file_name {
        "mod.rs" => parent_name?.to_string(),
        _ => file_name.trim_end_matches(".rs").to_string(),
    })
}

/// The nearest directory at or above `path`'s parent that holds a
/// `Cargo.toml`, relative to `root`; `None` when none does.
fn owning_manifest_dir(
    root: &Path,
    path: &Path,
    manifests: &mut BTreeMap<PathBuf, bool>,
) -> Option<PathBuf> {
    path.ancestors().skip(1).find_map(|dir| {
        let has_manifest = *manifests
            .entry(dir.to_path_buf())
            .or_insert_with(|| is_file_at(&root.join(dir).join("Cargo.toml")));
        has_manifest.then(|| dir.to_path_buf())
    })
}

/// Below this many loaded files the mention reads run in line: a handful of
/// small scans is cheaper than waking the pool.
const MENTION_FAN_OUT_MIN_FILES: usize = 32;

/// What one loaded file mentions, read from its path and bytes alone: the
/// names its `mod` items declare, the file stems it spells before `.rs` in
/// a string, and the files its module-tree edges resolve to. Each is in
/// source order and may repeat; the merge keeps sets.
#[derive(Debug, Default, PartialEq, Eq)]
struct FileMentions {
    declared: Vec<String>,
    path_stems: Vec<String>,
    targets: Vec<PathBuf>,
}

/// Reads one file's [`FileMentions`]. The answer depends on `path` and `bytes`
/// alone, so the files of one run can be read on any thread in any order;
/// `root` only names the stored scans that may spare a parse (#11613).
fn file_mentions(root: &Path, path: &Path, bytes: &[u8]) -> FileMentions {
    let is_ident = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut declared = Vec::new();
    let mut path_stems = Vec::new();
    // Text inside comments and literals cannot declare a module. Keep
    // path hints on the original bytes below so real #[path]/include!
    // literals still spare their targets the suspect walk.
    let code = crate::analysis::extract::mask_comments_and_strings(&String::from_utf8_lossy(bytes));
    let code = code.as_bytes();
    for (at, _) in code.windows(3).enumerate().filter(|(_, w)| *w == b"mod") {
        if at > 0 && is_ident(code[at - 1]) {
            continue;
        }
        // A `mod` behind a `#[cfg]` no build satisfies (`any()`,
        // `not(all())`) is stripped before rustc loads its file, so it
        // mentions nothing and the file it names stays a suspect
        // (#15877).
        if outer_attributes_before(code, at).iter().any(|attr| {
            crate::analysis::facts::cfg_predicates::attribute_disables_every_build(attr)
        }) {
            continue;
        }
        let rest = &code[at + 3..];
        let skipped = rest
            .iter()
            .take_while(|byte| byte.is_ascii_whitespace())
            .count();
        if skipped == 0 {
            continue;
        }
        let ident = &rest[skipped..];
        let ident = ident.strip_prefix(b"r#").unwrap_or(ident);
        let name = ident
            .iter()
            .take_while(|byte| is_ident(**byte))
            .copied()
            .collect::<Vec<_>>();
        if !name.is_empty() {
            declared.push(String::from_utf8_lossy(&name).into_owned());
        }
    }
    for (at, _) in bytes.windows(4).enumerate().filter(|(_, w)| *w == b".rs\"") {
        let start = bytes[..at]
            .iter()
            .rposition(|byte| matches!(byte, b'/' | b'\\' | b'"'))
            .map_or(0, |position| position + 1);
        path_stems.push(String::from_utf8_lossy(&bytes[start..at]).into_owned());
    }
    // The exact files this file's module edges resolve to (#19984), so
    // the spare above can compare resolved targets instead of names.
    let directory = path.parent().unwrap_or_else(|| Path::new(""));
    let edges = workspace::stored_module_tree_edges(root, &String::from_utf8_lossy(bytes));
    // The directory this file's modules resolve below: its own
    // directory, plus its stem when it is not a root or `mod.rs`
    // (#19984; the landed scan carries the inline prefix on the edge,
    // so the stem is the declaring file's contribution here).
    let module_dir = match path.file_stem() {
        Some(stem)
            if path
                .file_name()
                .is_some_and(|name| name != "mod.rs" && name != "lib.rs" && name != "main.rs") =>
        {
            directory.join(stem)
        }
        _ => directory.to_path_buf(),
    };
    let mut targets: Vec<PathBuf> = Vec::new();
    for edge in &edges {
        use crate::analysis::syntax::RustModuleTreeEdge;
        match edge {
            RustModuleTreeEdge::Path(target) | RustModuleTreeEdge::Include(target) => {
                targets.push(normalized_join(directory, target));
            }
            RustModuleTreeEdge::BlockPath {
                inline,
                path: target,
            }
            | RustModuleTreeEdge::InlinePath {
                inline,
                path: target,
            } => {
                let mut base = module_dir.clone();
                for part in inline {
                    base.push(part);
                }
                targets.push(normalized_join(&base, target));
            }
            RustModuleTreeEdge::Default { inline, name } => {
                let stem_dir = match path.file_stem() {
                    Some(stem) if path.file_name().is_some_and(|n| n != "mod.rs") => {
                        directory.join(stem)
                    }
                    _ => directory.to_path_buf(),
                };
                for base in [directory.to_path_buf(), stem_dir] {
                    let mut dir = base;
                    for part in inline {
                        dir.push(part);
                    }
                    targets.push(dir.join(format!("{name}.rs")));
                    targets.push(dir.join(name).join("mod.rs"));
                }
            }
            RustModuleTreeEdge::UnresolvedPath {
                inline,
                name,
                candidates,
                default_applies,
                ..
            } => {
                for candidate in candidates {
                    targets.push(normalized_join(directory, candidate));
                }
                if *default_applies {
                    let mut dir = directory.to_path_buf();
                    for part in inline {
                        dir.push(part);
                    }
                    targets.push(dir.join(format!("{name}.rs")));
                    targets.push(dir.join(name).join("mod.rs"));
                }
            }
        }
    }
    FileMentions {
        declared,
        path_stems,
        targets,
    }
}

/// Every loaded file's [`FileMentions`], in input order. The module-tree
/// scan parses each file that may spell an edge, and the suspect check asks
/// about every loaded file of the diff scope, so on a large workspace the
/// reads were the longest single-threaded stretch of a warm `check`
/// (#13738). `parallel` maps them over the rayon pool; the result is the
/// same vector either way.
fn read_file_mentions<B: AsRef<[u8]> + Sync>(
    root: &Path,
    files: &[&(PathBuf, B)],
    parallel: bool,
) -> Vec<FileMentions> {
    if parallel {
        files
            .par_iter()
            .map(|(path, bytes)| file_mentions(root, path, bytes.as_ref()))
            .collect()
    } else {
        files
            .iter()
            .map(|(path, bytes)| file_mentions(root, path, bytes.as_ref()))
            .collect()
    }
}

fn mentioned_module_names<'a, B: AsRef<[u8]> + Sync + 'a>(
    root: &Path,
    loaded_files: impl IntoIterator<Item = &'a (PathBuf, B)>,
    manifests: &mut BTreeMap<PathBuf, bool>,
) -> MentionedModules {
    let files: Vec<&(PathBuf, B)> = loaded_files.into_iter().collect();
    // A caller already on a pool worker reads in line: it runs beside its
    // siblings, and a nested fan-out would steal their work onto its stack.
    let parallel =
        files.len() >= MENTION_FAN_OUT_MIN_FILES && rayon::current_thread_index().is_none();
    let parts = read_file_mentions(root, &files, parallel);
    let mut mentioned = MentionedModules::default();
    for ((path, _), part) in files.iter().zip(parts) {
        let package = owning_manifest_dir(root, path, manifests);
        for name in part.declared {
            mentioned
                .declared
                .entry(package.clone())
                .or_default()
                .entry(name)
                .or_default()
                .insert(path.clone());
        }
        mentioned.path_stems.extend(part.path_stems);
        for target in part.targets {
            mentioned
                .path_targets
                .entry(PathBuf::from(workspace::normalize_path(&target)))
                .or_default()
                .insert(path.clone());
        }
    }
    mentioned
}

/// Lexically joins `target` onto `directory`, resolving `.` and `..`
/// segments the way a relative `#[path]` resolution does. A `..` that
/// climbs past the directory's depth is kept, not discarded.
fn normalized_join(directory: &Path, target: &Path) -> PathBuf {
    if target.is_absolute() {
        return target.to_path_buf();
    }
    let mut parts: Vec<std::path::Component> = Vec::new();
    for component in directory.components().chain(target.components()) {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if matches!(parts.last(), Some(std::path::Component::Normal(_))) {
                    parts.pop();
                } else if !matches!(
                    parts.last(),
                    Some(std::path::Component::RootDir | std::path::Component::Prefix(_))
                ) {
                    parts.push(component);
                }
            }
            _ => parts.push(component),
        }
    }
    parts.iter().collect()
}

/// The outer attributes written directly before the item keyword at `at`,
/// read backward over whitespace and an optional visibility (`pub`,
/// `pub(crate)`). Comments and literals are already masked in `code`, so a
/// bracket inside them cannot unbalance the scan. Anything else before the
/// keyword ends the list.
fn outer_attributes_before(code: &[u8], at: usize) -> Vec<String> {
    let skip_space = |mut end: usize| {
        while end > 0 && code[end - 1].is_ascii_whitespace() {
            end -= 1;
        }
        end
    };
    let mut end = skip_space(at);
    if end > 0 && code[end - 1] == b')' {
        let mut depth = 0usize;
        let mut open = None;
        for index in (0..end).rev() {
            match code[index] {
                b')' => depth += 1,
                b'(' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        open = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        if let Some(open) = open {
            let before = skip_space(open);
            if code[..before].ends_with(b"pub") {
                end = skip_space(before - 3);
            }
        }
    } else if code[..end].ends_with(b"pub")
        && (end == 3
            || !((code[end - 4].is_ascii_alphanumeric() || !code[end - 4].is_ascii())
                || code[end - 4] == b'_'))
    {
        end = skip_space(end - 3);
    }
    let mut attributes = Vec::new();
    while end > 0 && code[end - 1] == b']' {
        let mut depth = 0usize;
        let mut open = None;
        for index in (0..end).rev() {
            match code[index] {
                b']' => depth += 1,
                b'[' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        open = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(open) = open else {
            break;
        };
        let hash = skip_space(open);
        if hash == 0 || code[hash - 1] != b'#' {
            break;
        }
        let start = hash - 1;
        attributes.push(String::from_utf8_lossy(&code[start..end]).into_owned());
        end = skip_space(start);
    }
    attributes
}

/// Whether `path` could be a file no target reaches: a module file whose
/// name nothing mentions, a target root (`tests/x.rs`) in a package whose
/// manifest turns `autotests`, `autobenches` or `autoexamples` discovery
/// off, or a binary root (`src/main.rs`, `src/bin/x.rs`) in a package whose
/// manifest turns `autobins` discovery off (#15877).
///
/// One cost cut that changes no verdict: while bin discovery is on,
/// `src/main.rs` and `src/bin/x.rs` are never suspects, because the walk
/// counts them as production roots and could only pay for a parse it cannot
/// turn into a verdict. A file under a `src/tests/` module directory is an
/// ordinary module file: no manifest sits beside that `tests/`, so the
/// module-name check below decides (#6979).
fn may_be_unreached(
    root: &Path,
    path: &Path,
    mentioned: &MentionedModules,
    manifests: &mut BTreeMap<PathBuf, bool>,
    target_manifests: &mut BTreeMap<PathBuf, Option<Option<Rc<TargetManifest>>>>,
) -> bool {
    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let parent_name = parent.file_name().and_then(|name| name.to_str());
    let grandparent_name = parent
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str());
    // `None`: no manifest beside the directory, so it is not a target
    // directory. `Some(None)`: a manifest that does not parse, which leaves
    // the walk nothing to prove. Read through the committed-source overlay,
    // as the walk does, so a committed-history diff sees the committed
    // manifest.
    let mut manifest_at = |package_dir: &Path| {
        target_manifests
            .entry(package_dir.to_path_buf())
            .or_insert_with(|| {
                committed_source::read_source_bytes(root, &package_dir.join("Cargo.toml"))
                    .ok()
                    .flatten()
                    .map(|bytes| {
                        String::from_utf8(bytes)
                            .ok()
                            .and_then(|text| toml::from_str::<toml::Value>(&text).ok())
                            .map(|value| {
                                Rc::new(TargetManifest {
                                    value,
                                    inherited_edition: std::cell::OnceCell::new(),
                                })
                            })
                    })
            })
            .clone()
    };
    let is_target_dir = |name: Option<&str>| matches!(name, Some("tests" | "benches" | "examples"));
    // A target root: `tests/x.rs`, or `tests/x/main.rs` (and the bench and
    // example twins).
    let package_dir = if is_target_dir(parent_name) {
        Some(parent.parent().unwrap_or(Path::new("")))
    } else if file_name == "main.rs" && is_target_dir(grandparent_name) {
        parent.parent().and_then(Path::parent)
    } else {
        None
    };
    // `src/tests/x.rs` sits under a module directory named `tests`, not a
    // target directory: with no manifest beside it, it is an ordinary module
    // file and takes the module-name check below (#6979).
    if let Some(package_dir) = package_dir
        && let Some(manifest) = manifest_at(package_dir)
    {
        // The same reading `evidence_roots` applies: an explicit
        // `auto* = false`, or edition 2015 with a declared target of that
        // kind (#15877), turns discovery off.
        return manifest.is_some_and(|manifest| {
            // A `tests/<name>.rs` that an explicit `[[test]]` of that name
            // with another `path` shadows is never built either (#19189).
            workspace::autodiscovered_test_is_shadowed(&manifest.value, package_dir, path)
                || [
                    ("autotests", "test"),
                    ("autobenches", "bench"),
                    ("autoexamples", "example"),
                ]
                .iter()
                .any(|(key, section)| {
                    !workspace::discovers_targets(
                        &manifest.value,
                        || manifest.inherited_edition(root, package_dir),
                        key,
                        section,
                    )
                })
        });
    }
    // A binary root: `src/main.rs`, `src/bin/x.rs` or `src/bin/x/main.rs`.
    let great_grandparent_name = parent
        .parent()
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .and_then(|name| name.to_str());
    let bin_package_dir = if file_name == "main.rs" && parent_name == Some("src") {
        parent.parent()
    } else if parent_name == Some("bin") && grandparent_name == Some("src") {
        parent.parent().and_then(Path::parent)
    } else if file_name == "main.rs"
        && grandparent_name == Some("bin")
        && great_grandparent_name == Some("src")
    {
        parent
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
    } else {
        None
    };
    if let Some(package_dir) = bin_package_dir {
        // With bin discovery off only declared binaries build; the walk
        // roots every declared one, so a suspect costs a parse and never
        // drops a built binary (#15877).
        return manifest_at(package_dir).flatten().is_some_and(|manifest| {
            !workspace::discovers_targets(
                &manifest.value,
                || manifest.inherited_edition(root, package_dir),
                "autobins",
                "bin",
            )
        });
    }
    // A file below `tests/<name>/` whose `tests/<name>/main.rs` an explicit
    // `[[test]]` shadows: the mention that would keep it may come only from
    // that unbuilt root, so the walk decides (#19212). A built target that
    // declares the file still reaches it there.
    let below_shadowed_main = path.ancestors().skip(1).any(|dir| {
        let Some(tests_dir) = dir.parent() else {
            return false;
        };
        if tests_dir.file_name().and_then(|name| name.to_str()) != Some("tests") {
            return false;
        }
        let package_dir = tests_dir.parent().unwrap_or(Path::new(""));
        manifest_at(package_dir).flatten().is_some_and(|manifest| {
            workspace::autodiscovered_test_is_shadowed(
                &manifest.value,
                package_dir,
                &dir.join("main.rs"),
            )
        })
    });
    if below_shadowed_main {
        return true;
    }
    match file_name {
        "lib.rs" | "main.rs" | "build.rs" => return false,
        _ => {}
    }
    !mentioned.spared_by_reachable_mention(root, path, manifests, &mut BTreeSet::new())
}

/// A package manifest [`may_be_unreached`] asks about for every test file of
/// the package, shared instead of copied (#8629).
struct TargetManifest {
    value: toml::Value,
    /// Read at most once: the lookup parses the workspace manifest.
    inherited_edition: std::cell::OnceCell<Option<u32>>,
}

impl TargetManifest {
    fn inherited_edition(&self, root: &Path, package_dir: &Path) -> Option<u32> {
        *self
            .inherited_edition
            .get_or_init(|| committed_inherited_edition(root, &self.value, package_dir))
    }
}

#[cfg(test)]
thread_local! {
    /// How often this thread looked up an inherited edition.
    static EDITION_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The `[workspace.package] edition` a target manifest inherits, read
/// through the committed-source overlay the suspect check uses (#17260).
fn committed_inherited_edition(
    root: &Path,
    manifest: &toml::Value,
    package_dir: &Path,
) -> Option<u32> {
    #[cfg(test)]
    EDITION_LOOKUPS.with(|count| count.set(count.get() + 1));
    let package = manifest.get("package")?.as_table()?;
    workspace::inherited_workspace_edition(package_dir, package, |dir| {
        let bytes = committed_source::read_source_bytes(root, &dir.join("Cargo.toml")).ok()??;
        String::from_utf8(bytes).ok()?.parse::<toml::Table>().ok()
    })
}

pub(crate) fn diff_changed_rust_line_limit() -> Result<usize, String> {
    diff_changed_rust_line_limit_from_env(diff_limit_env(DIFF_CHANGED_RUST_LINE_LIMIT_ENV))
}

fn diff_changed_rust_line_limit_from_env(
    value: Result<String, std::env::VarError>,
) -> Result<usize, String> {
    positive_limit_from_env(
        DIFF_CHANGED_RUST_LINE_LIMIT_ENV,
        DIFF_CHANGED_RUST_LINE_LIMIT,
        value,
    )
}

/// Shared positive-integer env parser for the diff-scope guard family: a
/// missing var yields `default`; any other value must parse as a positive
/// integer and fails closed naming the var. Used by the Rust guard and the
/// pipeline-level Python/TypeScript guards (#10730) alike.
pub(crate) fn positive_limit_from_env(
    env_name: &str,
    default: usize,
    value: Result<String, std::env::VarError>,
) -> Result<usize, String> {
    match value {
        Ok(raw) => {
            let parsed = raw
                .trim()
                .parse::<usize>()
                .map_err(|err| format!("{env_name} must be a positive integer: {err}; set it to a whole number above zero, or unset it to use the default"))?;
            if parsed == 0 {
                return Err(format!(
                    "{env_name} must be a positive integer; set it to a whole number above zero, or unset it to use the default"
                ));
            }
            Ok(parsed)
        }
        Err(std::env::VarError::NotPresent) => Ok(default),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!(
            "{env_name} must be valid UTF-8; set it to a whole number above zero, or unset it to use the default"
        )),
    }
}

/// Default partial-selection budget on the number of changed-line files a
/// diff-scoped Rust analysis will inspect before returning a bounded
/// `limited_partial_scope` result (RIPR-PROP-0019, #1999). Deliberately
/// smaller than [`DIFF_INDEX_FILE_LIMIT`]: the index guard protects runner
/// memory and still fails closed with `diff_scope_oversized`; this budget is
/// the lower, interactive-cost bound that yields a disclosed partial result
/// instead of an all-or-nothing error.
const PARTIAL_DIFF_FILE_BUDGET_DEFAULT: usize = 200;

/// Env override for [`PARTIAL_DIFF_FILE_BUDGET_DEFAULT`]. This is the only
/// continuation route for a partial run (RIPR-PROP-0019 decision 6); named
/// partition continuation is a deliberate non-goal.
pub(crate) const PARTIAL_DIFF_FILE_BUDGET_ENV: &str = "RIPR_PARTIAL_DIFF_FILE_BUDGET";

/// Default partial-selection budget on added/removed changed lines across the
/// selected partition. Deliberately smaller than
/// [`DIFF_CHANGED_RUST_LINE_LIMIT`] for the same reason as the file budget.
const PARTIAL_DIFF_LINE_BUDGET_DEFAULT: usize = 1_000;

/// Env override for [`PARTIAL_DIFF_LINE_BUDGET_DEFAULT`].
pub(crate) const PARTIAL_DIFF_LINE_BUDGET_ENV: &str = "RIPR_PARTIAL_DIFF_LINE_BUDGET";

/// Selection-algorithm version stamped into the partition identity
/// (RIPR-PROP-0019 decision 7). Bumps only on a contract revision of the
/// selection algorithm.
/// `partial-diff-v3` (#17396): within a language tier, files the language
/// adapter names test files sort after production files.
pub const PARTIAL_DIFF_SELECTION_VERSION: &str = "partial-diff-v3";

/// Language-tier ordering version stamped into the partition identity
/// (RIPR-PROP-0019 decision 7). Bumps if language tiers are added or
/// reordered. `lang-tier-v1`: supported language (Rust) first, then
/// preview-language files carrying changed lines.
pub const PARTIAL_DIFF_LANGUAGE_TIER_VERSION: &str = "lang-tier-v1";

/// Which partial-selection budget bound stopped selection (RIPR-PROP-0019
/// decision 3). Recorded on every `limited_partial_scope` result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartialDiffStopReason {
    /// The file budget bound selection. Also reported when the same file hits
    /// both budgets (the simultaneous-hit rule), with the line count recorded
    /// alongside on the scope record.
    FileBudget,
    /// A later whole file would have exceeded the remaining line budget and
    /// was excluded; selection never overshoots the line budget after the
    /// first selected file.
    LineBudget,
    /// The first selected file alone exceeded the line budget; that single
    /// file was analyzed anyway so the partition is never empty. Always wins
    /// over the simultaneous-hit rule.
    LineBudgetExceededOnFirstFile,
    /// Every file that fits was selected, but one or more changed files each
    /// exceed their own language's changed-line limit on their own and were
    /// left out (#13641): a partition never splits a file, and analyzing such
    /// a file whole would bypass the runner-memory guard. The files are named
    /// on the scope record (`over_limit_files`) and counted as uninspected.
    FileExceedsAnalysisLimit,
}

impl PartialDiffStopReason {
    /// Stable wire string for JSON / human output.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FileBudget => "file_budget",
            Self::LineBudget => "line_budget",
            Self::LineBudgetExceededOnFirstFile => "line_budget_exceeded_on_first_file",
            Self::FileExceedsAnalysisLimit => "file_exceeds_analysis_limit",
        }
    }

    /// The env override that controls the budget which stopped selection:
    /// the only continuation route for a partial run (RIPR-PROP-0019
    /// decision 6). Owned here so every renderer names the same variable for
    /// the same stop reason. For [`Self::FileExceedsAnalysisLimit`] the
    /// language limits that apply are per file
    /// ([`PartialDiffScope::over_limit_envs`]); this names the Rust limit only
    /// as the generic analysis-cost limit.
    pub(crate) fn budget_env(self) -> &'static str {
        match self {
            Self::FileBudget => PARTIAL_DIFF_FILE_BUDGET_ENV,
            Self::LineBudget | Self::LineBudgetExceededOnFirstFile => PARTIAL_DIFF_LINE_BUDGET_ENV,
            Self::FileExceedsAnalysisLimit => DIFF_CHANGED_RUST_LINE_LIMIT_ENV,
        }
    }
}

/// A changed file left out of a `limited_partial_scope` partition because it
/// alone exceeds its own language's changed-line limit (#13641): a partition
/// never splits a file, so analyzing it would bypass the runner-memory guard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverLimitFile {
    /// Normalized, forward-slash, repo-relative path.
    pub path: String,
    /// Added plus removed changed lines in the file.
    pub changed_lines: usize,
    /// The effective changed-line limit for the file's language.
    pub limit: usize,
    /// The env override that sets that limit.
    pub limit_env: &'static str,
}

/// The typed run state of a `limited_partial_scope` diff analysis
/// (RIPR-PROP-0019 decision 4). Carries the exact selected paths in selection
/// order, lower-bound uninspected accounting derived from the diff (never
/// estimates), the named stop reason, and the run-comparable partition
/// identity (decision 7).
///
/// A partial result is advisory only: it is never a gate, baseline, badge, or
/// RIPR Zero input (decision 5), and its identity marks it
/// `gate_eligibility: ineligible` so a downstream consumer fails closed
/// rather than treating a partial denominator as complete.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartialDiffScope {
    /// Stable run-state wire string for this result.
    pub run_status: String,
    /// Content identity of the parsed diff, computed the same way for
    /// full-scope and partial runs (`sha256:`-prefixed lowercase hex).
    pub diff_identity: String,
    /// Effective (post-clamp) changed-line file budget.
    pub file_budget: usize,
    /// Effective (post-clamp) changed-line budget.
    pub line_budget: usize,
    /// Clamp disclosures emitted when an override exceeded its hard guard.
    /// Empty when no clamp occurred.
    pub budget_disclosures: Vec<String>,
    /// Exact selected file paths (normalized, forward-slash, repo-relative),
    /// in deterministic selection order.
    pub selected_files: Vec<String>,
    /// Exact changed file paths (same normalization) that the diff contained
    /// but the selected partition did NOT analyze (#5998). The per-document
    /// LSP status needs the names, not only the lower-bound counts, to report
    /// an opened document outside the partition as `not_analyzed` instead of
    /// silently `clean`/`served`. Mirrors `selected_files` sizing: it holds
    /// only what the parsed diff already retained, and no renderer lists it.
    pub unselected_files: Vec<String>,
    /// Changed-line count across the selected partition.
    pub selected_changed_lines: usize,
    /// Lower-bound count of changed-line files that were NOT inspected.
    pub uninspected_files_lower_bound: usize,
    /// Lower-bound changed-line count that was NOT inspected.
    pub uninspected_changed_lines_lower_bound: usize,
    /// Which budget bound stopped selection.
    pub stop_reason: PartialDiffStopReason,
    /// Changed-line count of the first enabled-language file left out of the
    /// partition, or `None` when every such file was selected. The widen
    /// instruction needs it: a line budget raised only just above its current
    /// value can still reject that file.
    pub next_file_changed_lines: Option<usize>,
    /// The file and line budgets at which this diff selects no partition and
    /// the run analyzes the whole diff, or `None` when either exceeds its
    /// effective analysis-cost limit and so cannot be granted (#10894), or
    /// when the files the whole diff's changed packages index already exceed
    /// the index guard. It selects the whole diff; dependent packages that
    /// join the wider run can still meet that guard, which refuses with its
    /// own repair route.
    pub whole_diff_budgets: Option<(usize, usize)>,
    /// Changed files that each exceed their own language's changed-line limit
    /// on their own and were therefore left out of the partition instead of
    /// refusing the run (#13641), in selector order. Also listed in
    /// `unselected_files` and counted in the uninspected lower bounds.
    pub over_limit_files: Vec<OverLimitFile>,
    /// The distinct changed-line limits (env override, effective value) of the
    /// enabled languages, in selector order. The line budget is clamped to
    /// the smallest, so a widen instruction asking for a larger line budget
    /// must also name every limit below it, or re-running with only the
    /// budget raised would be clamped back to the same partition (#13641
    /// review).
    pub line_budget_limits: Vec<(&'static str, usize)>,
    /// Lowercase hex sha256 of the canonical partition form (decision 7).
    pub partition_identity: String,
}

impl PartialDiffScope {
    /// The run-state wire string for every partial result.
    pub const RUN_STATUS: &'static str = "limited_partial_scope";
    /// Gate eligibility marker for every partial result (decision 5): a
    /// downstream consumer must fail closed on this state.
    pub const GATE_ELIGIBILITY: &'static str = "ineligible";
    /// The widen instruction every partial-result surface shares: the
    /// smallest budget values that admit the next file, stopping budget
    /// first, then the CLI-shaped "re-run" tail. See
    /// [`Self::budget_raise_instruction`] for the budget assignment itself.
    pub(crate) fn widen_instruction(&self) -> String {
        format!("{}, then re-run", self.budget_raise_instruction())
    }

    /// The budget-raise instruction every partial-result surface shares: the
    /// smallest budget values that admit the next file, stopping budget
    /// first. Raising a budget only just above its current value can select
    /// the same partition again, so the minimums come from the selector:
    /// one more file than was selected, and the selected line count plus the
    /// next file's lines. When no enabled file was left out (an oversized
    /// first file analyzed alone), the line minimum is the selected line
    /// count, which makes the run complete. When the whole diff fits the
    /// analysis-cost limits, each raise also names the budget that analyzes
    /// all of it (#10894). No run-shape tail: the caller names the route (a
    /// CLI re-run, or an LSP sidecar restart, #5999).
    pub(crate) fn budget_raise_instruction(&self) -> String {
        let next_lines = self.next_file_changed_lines.unwrap_or(0);
        // #13641 review: selection takes whole files in order, so once a
        // raised limit admits an over-limit file it is selected in its place
        // and spends budget before the files after it. Budgets that keep
        // every file the run already selected (plus the next one) and add the
        // over-limit files must cover all of them, not the largest alone;
        // otherwise following the advice trades analyzed files for it.
        let (over_limit_count, over_limit_lines) = self
            .over_limit_files
            .iter()
            .fold((0usize, 0usize), |(count, lines), file| {
                (count + 1, lines.saturating_add(file.changed_lines))
            });
        let file_min = self
            .selected_files
            .len()
            .saturating_add(usize::from(self.next_file_changed_lines.is_some()))
            .saturating_add(over_limit_count);
        let line_min = self
            .selected_changed_lines
            .saturating_add(next_lines)
            .saturating_add(over_limit_lines);
        // The next-file minimum alone can leave the run partial again, so the
        // budget that analyzes the whole diff rides along when it can be
        // granted (#10894).
        let raise = |env: &str, min: usize, whole: Option<usize>, budget: usize| {
            let larger_whole = whole.filter(|value| *value > budget.max(min));
            if min > budget {
                Some(match larger_whole {
                    Some(value) => {
                        format!("{env} to at least {min} ({value} to select the whole diff)")
                    }
                    None => format!("{env} to at least {min}"),
                })
            } else {
                larger_whole.map(|value| format!("{env} to {value} to select the whole diff"))
            }
        };
        let (whole_files, whole_lines) = self.whole_diff_budgets.unzip();
        let file_raise = raise(
            PARTIAL_DIFF_FILE_BUDGET_ENV,
            file_min,
            whole_files,
            self.file_budget,
        );
        let line_raise = raise(
            PARTIAL_DIFF_LINE_BUDGET_ENV,
            line_min,
            whole_lines,
            self.line_budget,
        );
        // #13641 review: the line budget is clamped to the smallest enabled
        // language limit, so a line raise above a limit only takes effect
        // once that limit is raised to the same value; otherwise following
        // the advice re-selects the same partition.
        let line_raised = line_min > self.line_budget;
        let clamp_minimum = |env: &str| {
            self.line_budget_limits
                .iter()
                .find(|(limit_env, _)| *limit_env == env)
                .filter(|(_, limit)| line_raised && *limit < line_min)
                .map_or(0, |_| line_min)
        };
        // #13641: a file over its language limit is admitted only once that
        // limit reaches its size, named per language env.
        let over_limit_envs = self.over_limit_envs();
        let over_limit_raises = over_limit_envs.iter().map(|env| {
            let (count, largest) = self
                .over_limit_files
                .iter()
                .filter(|file| file.limit_env == *env)
                .fold((0usize, 0usize), |(count, largest), file| {
                    (count + 1, largest.max(file.changed_lines))
                });
            // The over-limit env caps the line budget too (its limit is below
            // its largest file, so below `line_min`): it must reach the whole
            // line minimum, not just that file, or the clamp re-selects a
            // partition that trades an analyzed file for it (#13641 review).
            let minimum = largest.max(line_min).max(clamp_minimum(env));
            format!("{env} to at least {minimum} ({count} file(s) exceed it on their own)")
        });
        let clamp_raises: Vec<String> = self
            .line_budget_limits
            .iter()
            .filter(|(env, _)| !over_limit_envs.contains(env) && clamp_minimum(env) > 0)
            .map(|(env, limit)| {
                format!(
                    "{env} to at least {line_min} (it caps the line budget, currently \
                     {limit})"
                )
            })
            .collect();
        let budget_raises: Vec<String> = match self.stop_reason {
            PartialDiffStopReason::FileBudget => [file_raise, line_raise],
            PartialDiffStopReason::LineBudget
            | PartialDiffStopReason::LineBudgetExceededOnFirstFile
            | PartialDiffStopReason::FileExceedsAnalysisLimit => [line_raise, file_raise],
        }
        .into_iter()
        .flatten()
        .collect();
        let raises: Vec<String> = match self.stop_reason {
            PartialDiffStopReason::FileExceedsAnalysisLimit => over_limit_raises
                .chain(budget_raises)
                .chain(clamp_raises)
                .collect(),
            _ => budget_raises
                .into_iter()
                .chain(clamp_raises)
                .chain(over_limit_raises)
                .collect(),
        };
        if raises.is_empty() {
            // Unreachable for a selector-built scope; keep a usable route.
            return format!(
                "raise {} above {}",
                self.stop_reason.budget_env(),
                self.stopping_budget()
            );
        }
        format!("raise {}", raises.join(" and "))
    }

    /// Disclosure naming the only continuation route (decision 6): raise the
    /// explicit budget overrides, starting with the one that stopped
    /// selection. Named partition continuation is not available in this
    /// contract revision.
    pub(crate) fn continuation_disclosure(&self) -> String {
        let narrow = self
            .narrow_diff_route()
            .map_or(String::new(), |route| format!(". {route}"));
        format!(
            "partial result: {}; named partition continuation is not available{narrow}",
            self.widen_instruction()
        )
    }

    /// The effective (post-clamp) size of the budget that stopped selection:
    /// the file budget for [`PartialDiffStopReason::FileBudget`], otherwise
    /// the line budget (for [`PartialDiffStopReason::FileExceedsAnalysisLimit`]
    /// the clamped line budget, at most the analysis-cost limit).
    pub(crate) fn stopping_budget(&self) -> usize {
        match self.stop_reason {
            PartialDiffStopReason::FileBudget => self.file_budget,
            PartialDiffStopReason::LineBudget
            | PartialDiffStopReason::LineBudgetExceededOnFirstFile
            | PartialDiffStopReason::FileExceedsAnalysisLimit => self.line_budget,
        }
    }

    /// The distinct language-limit env overrides of the files left out as over
    /// their language limit (#13641), in first-seen selector order.
    pub(crate) fn over_limit_envs(&self) -> Vec<&'static str> {
        let mut envs: Vec<&'static str> = Vec::new();
        for file in &self.over_limit_files {
            if !envs.contains(&file.limit_env) {
                envs.push(file.limit_env);
            }
        }
        envs
    }

    /// Whether any changed-line file of the diff is known to be outside the
    /// selected partition. `false` only when every changed-line file was
    /// selected (for example a single oversized first file); the run still
    /// stays `limited_partial_scope` and never claims complete findings.
    pub(crate) fn has_known_uninspected_scope(&self) -> bool {
        self.uninspected_files_lower_bound > 0 || self.uninspected_changed_lines_lower_bound > 0
    }

    /// Whether `path` (any spelling) names a selected file.
    pub(crate) fn selects(&self, path: &Path) -> bool {
        let normalized = normalize_changed_path(path);
        self.selected_files.contains(&normalized)
    }

    /// Whether `path` (any spelling) names a changed file the run left
    /// outside the selected partition (#5998): the file has changed lines
    /// this analysis never inspected, so "no diagnostics" for it is not a
    /// clean result. `false` for paths the diff did not change — an opened
    /// unchanged file legitimately has no line-local findings.
    pub(crate) fn changed_outside_partition(&self, path: &Path) -> bool {
        let normalized = normalize_changed_path(path);
        !self.selected_files.contains(&normalized) && self.unselected_files.contains(&normalized)
    }
}

/// Effective partial-selection budgets after env parsing and hard-guard
/// clamping, plus the clamp disclosures (RIPR-PROP-0019 decision 3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PartialDiffBudgets {
    pub(crate) file_budget: usize,
    pub(crate) line_budget: usize,
    pub(crate) disclosures: Vec<String>,
    /// The effective analysis-cost limits the budgets are clamped to. A
    /// whole-diff budget above either one cannot be granted, so the widen
    /// instruction names one only when it fits (#10894).
    pub(crate) file_limit: usize,
    pub(crate) line_limit: usize,
    /// Per-language changed-line limits a single file is judged against
    /// (#13641): Rust under `RIPR_MAX_DIFF_CHANGED_RUST_LINES`, Python and the
    /// TS/JS family under their own limits. A language without an entry is
    /// judged against `line_limit` under the Rust limit's env name.
    pub(crate) language_line_limits: Vec<LanguageLineLimit>,
}

/// One enabled language's effective changed-line limit (#13641).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LanguageLineLimit {
    pub(crate) language: LanguageId,
    pub(crate) limit: usize,
    pub(crate) env: &'static str,
}

impl PartialDiffBudgets {
    /// The changed-line limit (and its env) a single `language` file must fit.
    fn file_line_limit(&self, language: LanguageId) -> LanguageLineLimit {
        self.language_line_limits
            .iter()
            .find(|limit| limit.language == language)
            .copied()
            .unwrap_or(LanguageLineLimit {
                language: LanguageId::Rust,
                limit: self.line_limit,
                env: DIFF_CHANGED_RUST_LINE_LIMIT_ENV,
            })
    }
}

/// Resolve the partial budgets for a run over `enabled_languages` (#13641).
/// Each enabled language contributes its own changed-line limit; the line
/// budget is clamped to the smallest, so a selected partition stays inside
/// every language guard. A limit is read only for an enabled language, so an
/// invalid override for a language the run does not analyze cannot fail it
/// (Perl has no limit of its own and is judged by the Rust limit).
pub(crate) fn partial_diff_budgets(
    enabled_languages: &[LanguageId],
) -> Result<PartialDiffBudgets, String> {
    let enabled = |language| enabled_languages.contains(&language);
    let mut limits = Vec::new();
    if enabled(LanguageId::Rust) || enabled(LanguageId::Perl) {
        let limit = diff_changed_rust_line_limit()?;
        for language in [LanguageId::Rust, LanguageId::Perl] {
            if enabled(language) {
                limits.push(LanguageLineLimit {
                    language,
                    limit,
                    env: DIFF_CHANGED_RUST_LINE_LIMIT_ENV,
                });
            }
        }
    }
    if enabled(LanguageId::Python) {
        limits.push(LanguageLineLimit {
            language: LanguageId::Python,
            limit: crate::analysis::diff_changed_python_line_limit()?,
            env: crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV,
        });
    }
    if enabled(LanguageId::TypeScript) || enabled(LanguageId::JavaScript) {
        limits.push(LanguageLineLimit {
            language: LanguageId::TypeScript,
            limit: crate::analysis::diff_changed_typescript_line_limit()?,
            env: crate::analysis::DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV,
        });
    }
    let effective_line_limit = limits
        .iter()
        .map(|limit| limit.limit)
        .min()
        .unwrap_or(DIFF_CHANGED_RUST_LINE_LIMIT);
    let mut budgets = partial_diff_budgets_from_env(
        diff_limit_env(PARTIAL_DIFF_FILE_BUDGET_ENV),
        diff_limit_env(PARTIAL_DIFF_LINE_BUDGET_ENV),
        diff_index_file_limit()?,
        effective_line_limit,
    )?;
    budgets.language_line_limits = limits;
    Ok(budgets)
}

/// `effective_file_limit` / `effective_line_limit` are the resolved
/// analysis-cost limits (env override or built-in default) the same run's
/// hard guards enforce. Clamping against the *effective* limit — not the
/// built-in default — keeps the budgets coherent when an operator raises a
/// limit: a run that authorizes `RIPR_MAX_DIFF_CHANGED_RUST_LINES=2500` must
/// accept a 2,501+ line-budget override up to that same ceiling instead of
/// silently truncating it back to the default (#3595 review).
fn partial_diff_budgets_from_env(
    file_value: Result<String, std::env::VarError>,
    line_value: Result<String, std::env::VarError>,
    effective_file_limit: usize,
    effective_line_limit: usize,
) -> Result<PartialDiffBudgets, String> {
    let (file_budget, file_disclosure) = partial_budget_from_env(
        PARTIAL_DIFF_FILE_BUDGET_ENV,
        PARTIAL_DIFF_FILE_BUDGET_DEFAULT,
        effective_file_limit,
        file_value,
    )?;
    let (line_budget, line_disclosure) = partial_budget_from_env(
        PARTIAL_DIFF_LINE_BUDGET_ENV,
        PARTIAL_DIFF_LINE_BUDGET_DEFAULT,
        effective_line_limit,
        line_value,
    )?;
    let mut disclosures = Vec::new();
    disclosures.extend(file_disclosure);
    disclosures.extend(line_disclosure);
    Ok(PartialDiffBudgets {
        file_budget,
        line_budget,
        disclosures,
        file_limit: effective_file_limit,
        line_limit: effective_line_limit,
        language_line_limits: Vec::new(),
    })
}

/// Resolve one partial-budget override. Mirrors the env-parse contract of the
/// hard guards (`positive_limit_from_env`): an empty, non-numeric, or
/// overflowing value is a parse failure, and zero is rejected; every failure
/// fails closed as a named `partial_budget_invalid` error — never a silent
/// unlimited or hidden fallback. A valid override above the corresponding
/// effective analysis-cost limit is clamped to that limit and the clamp is
/// disclosed (RIPR-PROP-0019 decision 3).
fn partial_budget_from_env(
    env_name: &str,
    default: usize,
    effective_limit: usize,
    value: Result<String, std::env::VarError>,
) -> Result<(usize, Option<String>), String> {
    let parsed = positive_limit_from_env(env_name, default, value)
        .map_err(|err| format!("partial_budget_invalid: {err}"))?;
    if parsed > effective_limit {
        Ok((
            effective_limit,
            Some(format!(
                "{env_name}={parsed} exceeds the effective analysis-cost limit \
                 ({effective_limit}); clamped to {effective_limit}"
            )),
        ))
    } else {
        Ok((parsed, None))
    }
}

/// One changed-line file eligible for partition selection. Context-only
/// files (no changed lines) are never candidates: they play their existing
/// read-only context role and never consume the partial budget
/// (RIPR-PROP-0019 decision 2).
#[derive(Clone, Debug)]
struct PartitionCandidate {
    normalized_path: String,
    package: String,
    language_tier: usize,
    /// `1` for a file its language adapter names a test file (#17396): it
    /// sorts after the tier's production files, so the budget reaches the
    /// changed behavior first.
    test_tier: usize,
    changed_lines: usize,
    /// Whether the language adapter for this file is enabled for the run.
    /// Disabled-language files are never selected, but still count toward the
    /// uninspected lower bounds so the scope record never hides them
    /// (#2142 review).
    enabled: bool,
    /// Whether this enabled file alone exceeds the effective analysis-cost
    /// line limit (#13641). Such a file is never selected — a partition
    /// never splits a file — but stays counted as uninspected and is named
    /// on the scope record, so the rest of the diff is still analyzed.
    over_limit: bool,
    /// The language budget applied to this file (#13641).
    line_limit: LanguageLineLimit,
}

impl PartitionCandidate {
    fn selectable(&self) -> bool {
        self.enabled && !self.over_limit
    }
}

fn normalize_changed_path(path: &Path) -> String {
    crate::analysis::stable_path_text(path)
        .trim_start_matches("./")
        .to_string()
}

/// Content identity of the parsed diff, computed identically for full-scope
/// and partial runs (RIPR-PROP-0019 decision 7). Canonical rendering: files
/// sorted by normalized path, one `file=` line each, then one line per
/// changed line (`+<new-side line>:<text>` / `-<old-side line>:<text>`) in
/// parser order; LF-separated; `sha256:`-prefixed lowercase hex.
fn diff_identity_from_changed_files(changed_files: &[ChangedFile]) -> String {
    let mut files: Vec<&ChangedFile> = changed_files.iter().collect();
    files.sort_by_key(|file| normalize_changed_path(&file.path));
    let mut lines = Vec::new();
    for file in files {
        lines.push(format!("file={}", normalize_changed_path(&file.path)));
        for added in &file.added_lines {
            lines.push(format!("+{}:{}", added.new_side_line, added.text));
        }
        for removed in &file.removed_lines {
            lines.push(format!("-{}:{}", removed.line, removed.text));
        }
    }
    format!("sha256:{}", sha256_hex(lines.join("\n").as_bytes()))
}

/// Canonical partition form (RIPR-PROP-0019 decision 7): one field per line,
/// LF-separated, UTF-8. Never a generic map serialization — the field order
/// is fixed by construction here.
fn partition_canonical_form(
    diff_identity: &str,
    file_budget: usize,
    line_budget: usize,
    selected_sorted: &[String],
) -> String {
    let mut lines = vec![
        format!("selection_version={PARTIAL_DIFF_SELECTION_VERSION}"),
        format!("language_tier_version={PARTIAL_DIFF_LANGUAGE_TIER_VERSION}"),
        format!("diff_identity={diff_identity}"),
        format!("file_budget={file_budget}"),
        format!("line_budget={line_budget}"),
    ];
    for path in selected_sorted {
        lines.push(format!("selected={path}"));
    }
    lines.join("\n")
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    let mut rendered = String::with_capacity(digest.len() * 2);
    for byte in digest {
        rendered.push_str(&format!("{byte:02x}"));
    }
    rendered
}

/// Select the deterministic bounded partition for a diff that exceeds the
/// partial-selection budget (RIPR-PROP-0019 decisions 1-3). Returns `None`
/// when the diff fits within both budgets (a full-scope run).
///
/// Selection unit: the changed file, whole — files are never split.
/// Selection order is fully deterministic and content-independent:
/// supported-language (Rust) changed-line files first, then preview-language
/// changed-line files; within a tier, package path ascending, then file path
/// ascending. The order does not depend on diff ordering, filesystem
/// enumeration order, mtimes, sizes, or content hashes.
///
/// Stop rules: the first selected file is analyzed even when it alone
/// exceeds the line budget (`line_budget_exceeded_on_first_file` — never an
/// empty partition); a later whole file that would exceed the remaining line
/// budget is excluded with stop reason `line_budget` (never an overshoot);
/// when the same file hits both budgets the stop reason is `file_budget`
/// with the line count recorded on the scope record; the first-file
/// exception always wins over the simultaneous-hit rule. A file that alone
/// exceeds the effective analysis-cost line limit is never selected (not even
/// as the first file) and selection continues past it (#13641); when it is
/// the only reason files were left out, the stop reason is
/// `file_exceeds_analysis_limit`, and when no file is selectable there is no
/// partition at all, so the caller's guard refuses.
#[cfg(test)]
fn select_partial_diff_partition(
    changed_files: &[ChangedFile],
    budgets: &PartialDiffBudgets,
    enabled_languages: &[LanguageId],
) -> Option<PartialDiffScope> {
    match select_partial_diff_partition_with_identity(
        changed_files,
        changed_files,
        budgets,
        enabled_languages,
    ) {
        PartialSelection::Partition(scope) => Some(*scope),
        PartialSelection::Fits | PartialSelection::NothingFits(_) => None,
    }
}

/// The three outcomes of partition selection (#13641). `Fits` and
/// `NothingFits` are deliberately distinct: a diff whose every enabled file
/// is over its own language limit must refuse, never run as full scope.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PartialSelection {
    /// The diff fits both budgets (or has no enabled changed-line file):
    /// a full-scope run.
    Fits,
    /// A bounded partition: a `limited_partial_scope` run.
    Partition(Box<PartialDiffScope>),
    /// Every enabled changed-line file alone exceeds its language limit, so
    /// no file can be analyzed.
    NothingFits(crate::diff_scope_guard::DiffScopeOversized),
}

impl PartialSelection {
    /// The partition for a run, `None` for a full-scope run, or the
    /// `diff_scope_oversized` refusal when no file fits.
    fn into_scope(self) -> Result<Option<PartialDiffScope>, CoreError> {
        match self {
            Self::Fits => Ok(None),
            Self::Partition(scope) => Ok(Some(*scope)),
            Self::NothingFits(guard) => Err(guard.into()),
        }
    }
}

/// Selection under the default language configuration (tests only);
/// production callers pass the run's configuration through
/// [`select_admitted_partial_diff_partition`].
#[cfg(test)]
fn select_partial_diff_partition_with_identity(
    changed_files: &[ChangedFile],
    identity_files: &[ChangedFile],
    budgets: &PartialDiffBudgets,
    enabled_languages: &[LanguageId],
) -> PartialSelection {
    select_admitted_partial_diff_partition(
        changed_files,
        identity_files,
        budgets,
        enabled_languages,
        &crate::config::LanguagesConfig::default(),
    )
}

/// The enabled languages this diff actually contains, for budget resolution
/// (#13641 review). Each file is judged against its own language limit, so
/// the aggregate line-budget clamp and the widen advice only consider limits
/// of languages with an admitted, enabled changed file: lowering the Python
/// limit must not shrink the budget of a Rust-only diff, nor tell the user to
/// raise a limit no file in the diff is under.
fn diff_budget_languages(
    changed_files: &[ChangedFile],
    enabled_languages: &[LanguageId],
    language_config: &crate::config::LanguagesConfig,
) -> Vec<LanguageId> {
    let mut languages = Vec::new();
    for file in changed_files {
        if file.added_lines.is_empty() && file.removed_lines.is_empty() {
            continue;
        }
        let Some(language) = route(&file.path) else {
            continue;
        };
        if languages.contains(&language)
            || !language_adapter_enabled(enabled_languages, language)
            || !crate::analysis::pipeline::language_admits_changed_path(
                &file.path,
                language,
                language_config,
            )
        {
            continue;
        }
        languages.push(language);
    }
    languages
}

/// Whether the enabled set runs the adapter `language` routes to. `route`
/// maps `.js`-family paths to [`LanguageId::TypeScript`], and the TypeScript
/// adapter serves both ids, so a JavaScript-only run enables them (#13641).
fn language_adapter_enabled(enabled_languages: &[LanguageId], language: LanguageId) -> bool {
    match language {
        LanguageId::TypeScript | LanguageId::JavaScript => {
            enabled_languages.contains(&LanguageId::TypeScript)
                || enabled_languages.contains(&LanguageId::JavaScript)
        }
        _ => enabled_languages.contains(&language),
    }
}

fn select_admitted_partial_diff_partition(
    changed_files: &[ChangedFile],
    identity_files: &[ChangedFile],
    budgets: &PartialDiffBudgets,
    enabled_languages: &[LanguageId],
    language_config: &crate::config::LanguagesConfig,
) -> PartialSelection {
    let mut candidates: Vec<PartitionCandidate> = changed_files
        .iter()
        .filter_map(|file| {
            let changed_lines = file
                .added_lines
                .len()
                .saturating_add(file.removed_lines.len());
            if changed_lines == 0 {
                return None;
            }
            let language = route(&file.path)?;
            // A preview file its adapter's generated-name or excluded-directory
            // authority refuses is never counted by that adapter, so it is no
            // partition candidate either — the same way generated Rust is
            // dropped before selection. Otherwise it could consume the budget,
            // or be named over its limit with advice to raise a limit that can
            // never admit it (#13641 review).
            if !crate::analysis::pipeline::language_admits_changed_path(
                &file.path,
                language,
                language_config,
            ) {
                return None;
            }
            let language_tier = if language == LanguageId::Rust { 0 } else { 1 };
            let test_tier = partial_test_tier::partial_selection_test_tier(&file.path, language);
            let normalized_path = normalize_changed_path(&file.path);
            let enabled = language_adapter_enabled(enabled_languages, language);
            let line_limit = budgets.file_line_limit(language);
            Some(PartitionCandidate {
                package: workspace::package_root(&file.path).unwrap_or_default(),
                normalized_path,
                language_tier,
                test_tier,
                changed_lines,
                enabled,
                over_limit: enabled && changed_lines > line_limit.limit,
                line_limit,
            })
        })
        .collect();
    let total_files = candidates.len();
    let total_lines = candidates.iter().fold(0usize, |sum, candidate| {
        sum.saturating_add(candidate.changed_lines)
    });
    if total_files <= budgets.file_budget && total_lines <= budgets.line_budget {
        return PartialSelection::Fits;
    }
    candidates.sort_by(|left, right| {
        left.language_tier
            .cmp(&right.language_tier)
            .then_with(|| left.test_tier.cmp(&right.test_tier))
            .then_with(|| left.package.cmp(&right.package))
            .then_with(|| left.normalized_path.cmp(&right.normalized_path))
    });

    let mut selected: Vec<&PartitionCandidate> = Vec::new();
    let mut selected_lines = 0usize;
    let mut stop_reason = None;
    for candidate in &candidates {
        // A file whose language adapter is not enabled for this run is never
        // selected: selecting it would advertise an inspected path no adapter
        // will inspect (#2142 review). It stays counted in the totals, so the
        // uninspected lower bounds remain honest. A file that alone exceeds
        // the analysis-cost line limit is skipped the same way (#13641) so
        // the files that fit are still analyzed.
        if !candidate.selectable() {
            continue;
        }
        if selected.is_empty()
            && stop_reason.is_none()
            && candidate.changed_lines > budgets.line_budget
        {
            // First-file exception: analyze that single file anyway so the
            // partition is never empty; always wins over simultaneous-hit.
            selected.push(candidate);
            selected_lines = candidate.changed_lines;
            stop_reason = Some(PartialDiffStopReason::LineBudgetExceededOnFirstFile);
            break;
        }
        let would_exceed_file_budget = selected.len().saturating_add(1) > budgets.file_budget;
        let would_exceed_line_budget =
            selected_lines.saturating_add(candidate.changed_lines) > budgets.line_budget;
        if would_exceed_file_budget {
            // Simultaneous-hit included: when the same file hits both budgets
            // the stop reason is the file budget (line count recorded on the
            // scope record via selected_changed_lines).
            stop_reason = Some(PartialDiffStopReason::FileBudget);
            break;
        }
        if would_exceed_line_budget {
            // A later whole file is excluded; never included with overshoot.
            stop_reason = Some(PartialDiffStopReason::LineBudget);
            break;
        }
        selected.push(candidate);
        selected_lines = selected_lines.saturating_add(candidate.changed_lines);
    }
    let over_limit_files: Vec<OverLimitFile> = candidates
        .iter()
        .filter(|candidate| candidate.over_limit)
        .map(|candidate| OverLimitFile {
            path: candidate.normalized_path.clone(),
            changed_lines: candidate.changed_lines,
            limit: candidate.line_limit.limit,
            limit_env: candidate.line_limit.env,
        })
        .collect();
    // A budget-exceeding diff always reaches a stop rule: over the file
    // budget the file rule fires, over the line budget some file must cross
    // the remaining budget (or the first-file exception fired). When the
    // only files left out were over their language limit, that is the stop
    // (#13641). With nothing selected and a file over its limit, nothing
    // fits and the run must refuse; with nothing selected and no such file
    // (only disabled-language files) there is nothing to partition.
    let stop_reason = match stop_reason {
        Some(reason) => reason,
        None if selected.is_empty() => {
            let Some(largest) = candidates
                .iter()
                .filter(|file| file.over_limit)
                .max_by_key(|file| file.changed_lines)
            else {
                return PartialSelection::Fits;
            };
            let mut envs = vec![largest.line_limit.env];
            for file in &over_limit_files {
                if !envs.contains(&file.limit_env) {
                    envs.push(file.limit_env);
                }
            }
            return PartialSelection::NothingFits(
                crate::diff_scope_guard::DiffScopeOversized::no_file_fits(
                    over_limit_files.len(),
                    largest.line_limit.language,
                    largest.changed_lines,
                    largest.line_limit.limit,
                    envs,
                ),
            );
        }
        None if !over_limit_files.is_empty() => PartialDiffStopReason::FileExceedsAnalysisLimit,
        None => return PartialSelection::Fits,
    };
    // Disabled files are never selected and never stop the walk, so budgets
    // that admit every enabled file complete the run (#10894 review).
    let (enabled_files, enabled_lines) = candidates
        .iter()
        .filter(|candidate| candidate.enabled)
        .fold((0usize, 0usize), |(files, lines), candidate| {
            (files + 1, lines.saturating_add(candidate.changed_lines))
        });
    // Selection is a prefix of the enabled candidates, so the next file the
    // widen instruction must admit is the enabled candidate after it.
    let next_file_changed_lines = candidates
        .iter()
        .filter(|candidate| candidate.selectable())
        .nth(selected.len())
        .map(|candidate| candidate.changed_lines);

    let selected_files: Vec<String> = selected
        .iter()
        .map(|candidate| candidate.normalized_path.clone())
        .collect();
    // The complement of the selection over the parsed diff (#5998): every
    // changed file the partition did NOT analyze, by name, so per-document
    // status can report an opened file outside the partition honestly.
    // Selection never duplicates candidates, so a membership test over the
    // selected names yields the exact complement in selector order.
    let selected_set: std::collections::BTreeSet<&str> =
        selected_files.iter().map(|path| path.as_str()).collect();
    let unselected_files: Vec<String> = candidates
        .iter()
        .filter(|candidate| !selected_set.contains(candidate.normalized_path.as_str()))
        .map(|candidate| candidate.normalized_path.clone())
        .collect();
    let mut selected_sorted = selected_files.clone();
    selected_sorted.sort();
    let mut budget_disclosures = budgets.disclosures.clone();
    if let Some(largest) = over_limit_files
        .iter()
        .max_by_key(|file| file.changed_lines)
    {
        budget_disclosures.push(format!(
            "{} changed file(s) each exceed their language's changed-line limit on their own \
             (largest: {} changed lines over {}={}) and were left out of the partition as \
             uninspected; a partition never splits a file",
            over_limit_files.len(),
            largest.changed_lines,
            largest.limit_env,
            largest.limit
        ));
    }
    let diff_identity = diff_identity_from_changed_files(identity_files);
    let canonical = partition_canonical_form(
        &diff_identity,
        budgets.file_budget,
        budgets.line_budget,
        &selected_sorted,
    );
    PartialSelection::Partition(Box::new(PartialDiffScope {
        run_status: PartialDiffScope::RUN_STATUS.to_string(),
        diff_identity,
        file_budget: budgets.file_budget,
        line_budget: budgets.line_budget,
        budget_disclosures,
        selected_files,
        unselected_files,
        selected_changed_lines: selected_lines,
        uninspected_files_lower_bound: total_files.saturating_sub(selected.len()),
        uninspected_changed_lines_lower_bound: total_lines.saturating_sub(selected_lines),
        stop_reason,
        next_file_changed_lines,
        whole_diff_budgets: (enabled_files <= budgets.file_limit
            && enabled_lines <= budgets.line_limit)
            .then_some((enabled_files, enabled_lines)),
        over_limit_files,
        line_budget_limits: budgets.language_line_limits.iter().fold(
            Vec::new(),
            |mut limits: Vec<(&'static str, usize)>, limit| {
                if !limits.iter().any(|(env, _)| *env == limit.env) {
                    limits.push((limit.env, limit.limit));
                }
                limits
            },
        ),
        partition_identity: sha256_hex(canonical.as_bytes()),
    }))
}

/// The bounded partition for a run whose enabled-language set leaves the
/// Rust adapter out (#13641). The Rust adapter selects the partition for
/// every language when it runs; without it, a preview-only diff over a
/// changed-line guard still degrades into `limited_partial_scope` through the
/// same selector, budgets, and identity instead of refusing outright. A diff
/// in which no file fits refuses with `diff_scope_oversized`.
pub(crate) fn select_partial_diff_scope(
    changed_files: &[ChangedFile],
    enabled_languages: &[LanguageId],
    language_config: &crate::config::LanguagesConfig,
) -> Result<Option<PartialDiffScope>, CoreError> {
    let budgets = partial_diff_budgets(&diff_budget_languages(
        changed_files,
        enabled_languages,
        language_config,
    ))?;
    select_admitted_partial_diff_partition(
        changed_files,
        changed_files,
        &budgets,
        enabled_languages,
        language_config,
    )
    .into_scope()
}

fn changed_rust_line_count(changed_files: &[ChangedFile]) -> usize {
    changed_files
        .iter()
        .filter(|file| route(&file.path) == Some(LanguageId::Rust))
        .map(|file| {
            file.added_lines
                .len()
                .saturating_add(file.removed_lines.len())
        })
        .sum()
}

fn enforce_changed_rust_line_limit(
    changed_files: &[ChangedFile],
    line_limit: usize,
) -> Result<(), CoreError> {
    let changed_line_count = changed_rust_line_count(changed_files);
    if changed_line_count <= line_limit {
        return Ok(());
    }
    let changed_file_count = changed_files
        .iter()
        .filter(|file| route(&file.path) == Some(LanguageId::Rust))
        .count();
    Err(CoreError::from(
        crate::diff_scope_guard::DiffScopeOversized::changed_lines(
            crate::domain::LanguageId::Rust,
            changed_line_count,
            changed_file_count,
            line_limit,
        ),
    ))
}

/// The changed-Rust-line guard applied to the files this run analyzes
/// (#13641): the selected partition of a `limited_partial_scope` run, or the
/// whole analyzable diff otherwise. Selection clamps its line budget to the
/// same limit and never selects a file that alone exceeds it, so with a
/// partition this is a backstop that should not fire; without one (the diff
/// fits the budgets, or no file fits the limit) it measures the whole diff
/// and refuses exactly when nothing can be analyzed within the limit.
fn enforce_changed_rust_line_limit_on_selection(
    analyzable_changed_files: &[ChangedFile],
    partial_scope: Option<&PartialDiffScope>,
    line_limit: usize,
) -> Result<(), CoreError> {
    match partial_scope {
        Some(scope) => {
            let selected = analyzable_changed_files
                .iter()
                .filter(|file| scope.selects(&file.path))
                .cloned()
                .collect::<Vec<_>>();
            enforce_changed_rust_line_limit(&selected, line_limit)
        }
        None => enforce_changed_rust_line_limit(analyzable_changed_files, line_limit),
    }
}

/// Extract the bare function name from a probe's owner SymbolId for the
/// transitive-reach walk. The SymbolId format is "path::fn_name" or
/// "path::module::fn_name"; we return the last segment.
/// Returns None when the owner id is absent or the name is empty.
fn owner_name_from_id(
    owner: &Option<crate::domain::SymbolId>,
    _file: &std::path::Path,
) -> Option<String> {
    let id = owner.as_ref()?;
    // SymbolId format: "crates/ripr/src/lib.rs::pricing::score" or similar.
    // Take the last "::"-delimited segment.
    let name = id.0.split("::").last().unwrap_or("");
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// Shared post-classify application of the extracted probe and oracle owners.
/// `apply_rust_no_static_path_limit` stays at each pipeline because it is
/// mixed reach/index work owned by later RA slices.
fn apply_probe_and_oracle_limits(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
    binding_relation: Option<&crate::analysis::probes::ChangedBindingPredicateUse>,
    pre_cap_syntax_only: Option<bool>,
    changed: Option<&ChangedFile>,
    workspace_complete: bool,
) {
    // #7089 matches a bare `owner(` call, which for a method owner
    // (`impl Cart::total`) or a trait default method can only be some other
    // item named `total`. Only a parser-established free function counts;
    // the lexical fallback leaves the context unknown, so the limit stays off.
    let free_fn_owner = probe.owner.as_ref().is_some_and(|id| {
        index.functions().iter().any(|function| {
            function.id == *id
                && function.impl_context == crate::analysis::facts::FunctionImplContext::Free
        })
    });
    let owner_name =
        owner_name_from_id(&probe.owner, &probe.location.file).filter(|_| free_fn_owner);
    oracles::apply_rust_macro_wrapped_assertion_limit(finding, index, owner_name.as_deref());
    probes::apply_rust_value_propagation_limit(finding, probe, index);
    let literal_only_related = finding.class == ExposureClass::ReachableUnrevealed
        && related_tests_assert_only_dropped_literals(finding, index);
    oracles::apply_wrapper_error_binding_limit(finding, probe, literal_only_related);
    probes::attach_changed_binding_predicate_evidence(finding, binding_relation);
    // #14951: after every reach-witness limit (an uncalled owner has none) and
    // after the RIPR-SPEC-0150 binding disclosure, which keeps its finding
    // limit-free, whichever related-test roles the finding carries.
    boundary_input::apply_limit(finding, probe, index);
    oracles::apply_cross_language_limit(finding, probe, index);
    // Existing FFI limits own their detail and guidance before this narrower annotation.
    probes::apply_rust_field_match_selector_limit(finding, probe, index);
    // #13702: an async owner whose only reaching tests create its future and
    // drop it unpolled is not reached; name that before any oracle-side limit.
    classify::withhold_unpolled_future_gap(finding, index);
    // #7133: a captured log record the test asserts on is a named limit.
    classify::withhold_log_capture_gap(finding, index, owner_name.as_deref());
    // RIPR-SPEC-0240: a `#[should_panic]` test's panic outcome is an oracle
    // ripr does not resolve, not a missing assertion.
    classify::withhold_should_panic_gap(finding, index);
    // #8051: a `debug_assert_eq!` the owner pin admits discriminates only in
    // a profile with debug assertions, which ripr does not resolve.
    classify::withhold_debug_assertion_gap(finding);
    // #8600: a related test line at the call-fact budget may hide a call, so
    // a negative claim over that test's calls is a named limit.
    classify::withhold_call_budget_gap(finding, index);
    // RIPR-SPEC-0240: a test-framework oracle ripr does not evaluate (an
    // environment-activated branch, a mock closure, an expect-test debug
    // literal, an unredacted insta field) is not a missing assertion.
    classify::withhold_framework_oracle_gap(finding, index);
    // RIPR-SPEC-0240 / #9440: an exact pin on a direct call whose changed
    // tail is a closure, a returned-receiver effect or a let-else exit is a
    // shape the owner pin does not read, not a missing assertion.
    classify::withhold_pinned_shape_gap(finding, index);
    // #9490: an `Err(..)` pin never reaches the `Ok` path of a `Result` collect.
    classify::withhold_result_collect_err_pin(finding, index);
    // RIPR-SPEC-0240: an operator, `Drop`, iterator or dyn call a test makes
    // may run the owner without naming it.
    classify::withhold_destructor_credit(finding, index);
    classify::withhold_implicit_call_gap(finding, index, pre_cap_syntax_only);
    // RIPR-SPEC-0240 / #14935: an owner compiled only under a cfg that also
    // gates a doc example ripr refused to read may be checked by that example.
    classify::withhold_gated_doctest_gap(finding, index);
    // RIPR-SPEC-0240: an owner passed as a function value, generated by an
    // item macro, or called inside an executor helper has no call ripr can
    // pair with the assertion; that is a limit, not a missing assertion.
    classify::withhold_indirect_owner_gap(finding, index, workspace_complete);
    // RIPR-SPEC-0240 / #13843: string-literal text outside every function,
    // related only by file or name token, has no reader ripr follows. After
    // the generated-owner rule above, which names an item macro's own limit.
    classify::withhold_unowned_literal_gap(finding, index, changed);
    // RIPR-SPEC-0352: an inherent receiver blocked only by an unverifiable
    // assertion macro (target placement unavailable) is a named limit.
    classify::withhold_receiver_unestablished_gap(finding, index);
    // RIPR-SPEC-0240 / #22603: a test that compares the object a `&mut self`
    // method changed is not a missing assertion.
    classify::withhold_receiver_state_gap(finding, index);
    // RIPR-SPEC-0240 / #5503: a changed arm fed by a bounded caller loop in an
    // iterator's `next`, checked by a test that collects the iterator, is a
    // selector domain ripr reads but does not run.
    classify::withhold_caller_loop_selector_gap(finding, index);
    // RIPR-SPEC-0240 / #5431: a refused owner-calling `assert_eq!` beside an
    // admitted weaker oracle.
    classify::withhold_mixed_refusal_gap(finding);
    // RIPR-SPEC-0240 runs last so a producer-named limit keeps its finding.
    classify::withhold_unsupported_gap(finding);
    // #15320: after every other named limit; a match input computed inside the
    // owner is why a changed arm stays weak beside an exact pin on the owner.
    probes::apply_rust_computed_arm_input_limit(finding, probe, index, changed);
    // #15237: after every limit and gap decision, so the rewritten row miss
    // never feeds one; it only withdraws a false "has no assertion" claim.
    oracles::name_unread_assertion_macro_rows(finding, index);
}

/// Whether [`apply_rust_no_static_path_limit`] searches for a witness: a
/// `no_static_path` finding with no related test that supplied an oracle row
/// (examined misses are evidence only, #5344) and no limitation yet.
fn needs_no_static_path_limit(finding: &Finding) -> bool {
    finding.class == ExposureClass::NoStaticPath
        && finding.oracle_related_tests().next().is_none()
        && finding.static_limit_kind.is_none()
}

/// #21323: a `no_static_path` finding whose related tests only share its file,
/// module or name. A unit test beside the code says nothing about the tests
/// that run the program.
fn needs_no_static_path_program_limit(finding: &Finding) -> bool {
    finding.class == ExposureClass::NoStaticPath
        && finding.static_limit_kind.is_none()
        && finding.related_tests.iter().all(|test| {
            test.relation_reason.is_some_and(|reason| {
                classify::is_proximity_only(reason)
                    || reason == crate::domain::RelationReason::OwnerNamedTest
            })
        })
}

/// #19011: a `static_unknown` finding with no related test and no limit yet.
/// Its reach stage reads no test path, the same unresolved negative a
/// `no_static_path` finding has, so a transitive witness names the limit.
fn needs_static_unknown_reach_limit(finding: &Finding) -> bool {
    finding.class == ExposureClass::StaticUnknown
        && finding.related_tests.is_empty()
        && finding.static_limit_kind.is_none()
        // #18829: a helper-name clash already names its reason and its
        // definition sites, and a name-only walk cannot tell the same-named
        // functions apart, so that finding keeps its own next step.
        && !finding
            .stop_reasons
            .contains(&StopReason::HelperIdentityUnresolved)
}

/// #21363: a `static_unknown` finding whose related tests only share its file
/// or a name token. No test is seen calling the owner, the same unresolved
/// negative as with no related test at all.
fn needs_static_unknown_proximity_limit(finding: &Finding) -> bool {
    finding.class == ExposureClass::StaticUnknown
        && finding.static_limit_kind.is_none()
        && finding.ripr.reach.state == crate::domain::StageState::Weak
        && !finding.related_tests.is_empty()
        && finding.related_tests.iter().all(|test| {
            test.relation_reason
                .is_some_and(classify::is_proximity_only)
        })
        && !finding
            .stop_reasons
            .contains(&StopReason::HelperIdentityUnresolved)
}

/// Whether a `weakly_exposed`, `reachable_unrevealed` or `infection_unknown`
/// (#11481) finding's only reach is proximity: every
/// related test shares the owner's file, module or a name token, or (except
/// for `reachable_unrevealed`) only names the owner. With reach
/// `weak`, the reach stage has already found no test calling the owner, so
/// the weak reach rests on ripr not tracing a path, the same unresolved
/// negative a `no_static_path` finding has, and a transitive or macro witness
/// names the limit instead of a gap.
fn needs_proximity_reach_limit(finding: &Finding) -> bool {
    matches!(
        finding.class,
        ExposureClass::WeaklyExposed
            | ExposureClass::ReachableUnrevealed
            | ExposureClass::InfectionUnknown
    )
        && finding.static_limit_kind.is_none()
        && finding.ripr.reach.state == crate::domain::StageState::Weak
        && !finding.related_tests.is_empty()
        // The list is capped; reach `weak` was computed from the full
        // relation set, so no dropped row calls the owner.
        && finding.related_tests.iter().all(|test| {
            test.relation_reason.is_some_and(|reason| {
                classify::is_proximity_only(reason)
                    // #11481: a test related to an `infection_unknown`
                    // finding only by naming the owner never has to call it
                    // (RelationReason::establishes_reach is false), so it is
                    // as unresolved as a shared file or token. A
                    // `weakly_exposed` finding is admitted too, under the
                    // rule of `needs_witness_beyond_owner_named`.
                    || (matches!(
                        finding.class,
                        ExposureClass::InfectionUnknown | ExposureClass::WeaklyExposed
                    ) && reason == crate::domain::RelationReason::OwnerNamedTest)
            })
        })
}

/// Whether a witness must be a test that does not name the owner. A
/// `weakly_exposed` finding with an owner-named test claims its gap from that
/// test's weak assertion. While only such tests reach the owner, the gap is
/// about them and stays. Once another test reaches it, that test may already
/// check the change, so the finding must not claim a gap, whichever of them
/// sorts first (#11481).
fn needs_witness_beyond_owner_named(finding: &Finding) -> bool {
    finding.class == ExposureClass::WeaklyExposed
        && finding
            .related_tests
            .iter()
            .any(|test| test.relation_reason == Some(crate::domain::RelationReason::OwnerNamedTest))
}

/// The trait-value half of [`apply_rust_untraced_use_limit`].
fn apply_rust_trait_value_limit(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
    packages: &oracles::PropertyMacroMentionIndex<'_>,
) -> bool {
    let Some(owner) = probe
        .owner
        .as_ref()
        .and_then(|id| index.functions().iter().find(|function| function.id == *id))
    else {
        return false;
    };
    // RIPR-SPEC-0240 names the same kind of test with more care and runs
    // later; where it applies, it keeps the finding.
    if classify::withhold_implicit_call_gap(&mut finding.clone(), index, None) {
        return false;
    }
    let own_reading: Vec<_> = finding
        .related_tests
        .iter()
        .filter(|test| {
            !test
                .relation_reason
                .is_some_and(classify::is_proximity_only)
        })
        .collect();
    let Some(held) = trait_value_tests::test_holding_the_value(
        index,
        owner,
        &probe.location.file,
        packages,
        &own_reading,
    ) else {
        return false;
    };
    // #21495: an assertion ripr cannot read (RIPR-SPEC-0240) withholds the gap
    // itself. This limit keeps the class, so it must not come first.
    if held.is_through_another_trait() {
        let mut withheld = finding.clone();
        classify::withhold_unsupported_gap(&mut withheld);
        if withheld.class != finding.class {
            return false;
        }
    }
    trait_value_tests::apply_limit(finding, &owner.name, &held);
    true
}

/// #21363: a finding no test is seen calling, where a test is named like the
/// owner. That keeps its class's own reading for the package-wide limits
/// (#11481), but a test named `mul_size_hints` says nothing about the
/// `size_hint` of another type.
fn needs_owner_named_trait_limit(finding: &Finding) -> bool {
    matches!(
        finding.class,
        ExposureClass::WeaklyExposed
            | ExposureClass::ReachableUnrevealed
            | ExposureClass::StaticUnknown
    ) && finding.static_limit_kind.is_none()
        && finding.ripr.reach.state == crate::domain::StageState::Weak
        && finding
            .related_tests
            .iter()
            .any(|test| test.relation_reason == Some(crate::domain::RelationReason::OwnerNamedTest))
        && finding.related_tests.iter().all(|test| {
            test.relation_reason.is_some_and(|reason| {
                classify::is_proximity_only(reason)
                    || reason == crate::domain::RelationReason::OwnerNamedTest
            })
        })
}

/// #21363: a trait method no related test reaches. Its reach is `weak` rather
/// than `no`, because formatting, an operator or generic code can run it, so
/// the readings for a missing path never ask about it.
fn needs_untested_trait_method_limit(finding: &Finding) -> bool {
    matches!(
        finding.class,
        ExposureClass::WeaklyExposed
            | ExposureClass::ReachableUnrevealed
            | ExposureClass::InfectionUnknown
            | ExposureClass::PropagationUnknown
    ) && finding.static_limit_kind.is_none()
        && finding.ripr.reach.state == crate::domain::StageState::Weak
        && finding.related_tests.is_empty()
}

/// A recognized weak direct oracle does not rule out an opaque macro path.
/// Examined misses supply no oracle row, and a confirmed discriminator is
/// preserved even when another RIPR stage keeps the classification weak.
fn needs_mixed_macro_reach_limit(finding: &Finding) -> bool {
    finding.class == ExposureClass::WeaklyExposed
        && finding.static_limit_kind.is_none()
        && finding.ripr.reach.state == crate::domain::StageState::Yes
        && finding.ripr.reveal.discriminate.state != crate::domain::StageState::Yes
        && finding.oracle_related_tests().any(|test| {
            test.relation_reason == Some(crate::domain::RelationReason::DirectOwnerCall)
                && test.oracle.is_some()
        })
}

/// Use the same predicate to start a dependent search and to disclose
/// that it stopped before finding a witness (#21975).
fn needs_dependent_reach_search(finding: &Finding) -> bool {
    needs_no_static_path_limit(finding)
        || needs_proximity_reach_limit(finding)
        || needs_mixed_macro_reach_limit(finding)
}

fn apply_rust_no_static_path_limit(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
    property_macro_mentions: &oracles::PropertyMacroMentionIndex<'_>,
    transitive_reach: &classify::TransitiveReachIndex<'_>,
    dependency_edges: Option<&classify::DependencyEdgeContext<'_>>,
) {
    if needs_proximity_reach_limit(finding) && needs_witness_beyond_owner_named(finding) {
        apply_rust_reach_limit_beyond_owner_named(finding, probe, transitive_reach);
        // #21363: a test named `mul_size_hints` says nothing about the
        // `size_hint` of another type.
        if finding.static_limit_kind.is_none() {
            apply_rust_trait_value_limit(finding, probe, index, property_macro_mentions);
        }
        return;
    }
    if needs_proximity_reach_limit(finding) {
        apply_rust_proximity_reach_limit(finding, probe, index, transitive_reach, dependency_edges);
        // Last, so a traced witness is never displaced by this package-wide one.
        if finding.static_limit_kind.is_none() {
            apply_rust_untraced_use_limit(finding, probe, index, property_macro_mentions);
        }
        if may_name_subprocess_binary_limit(finding) {
            maybe_apply_subprocess_binary_limit(finding, probe, index, property_macro_mentions);
        }
        return;
    }
    if needs_owner_named_trait_limit(finding) || needs_untested_trait_method_limit(finding) {
        apply_rust_trait_value_limit(finding, probe, index, property_macro_mentions);
        if may_name_subprocess_binary_limit(finding) {
            maybe_apply_subprocess_binary_limit(finding, probe, index, property_macro_mentions);
        }
        return;
    }
    if needs_mixed_macro_reach_limit(finding) {
        // Direct reach is already known. Search only the unresolved macro
        // route; a lexical helper witness must not broaden this boundary.
        if let Some(owner) = owner_name_from_id(&probe.owner, &probe.location.file)
            && let Some(witness) = transitive_reach.macro_reach_witness(&owner)
        {
            apply_rust_macro_reach_limit(finding, &owner, &witness);
            unresolved_reach_next_step(finding, &witness.test_name, &witness.entry_symbol, &owner);
        }
        return;
    }
    if needs_static_unknown_reach_limit(finding) || needs_static_unknown_proximity_limit(finding) {
        // #19011: a `static_unknown` change with no related test, such as a
        // changed `const` read by a branch condition, names the test a
        // name-only call chain reaches its owner from. The class stays.
        if let Some(owner_name) = owner_name_from_id(&probe.owner, &probe.location.file)
            && let Some(witness) = transitive_reach
                .transitive_witness(&owner_name)
                .or_else(|| transitive_reach.deep_transitive_witness(&owner_name))
        {
            apply_rust_transitive_reach_limit(finding, &owner_name, &witness, transitive_reach);
            transitive_reach_next_step(finding, &witness, &owner_name);
        } else if !apply_rust_untraced_use_limit(finding, probe, index, property_macro_mentions) {
            apply_rust_constant_reader_limit(
                finding,
                probe,
                index,
                property_macro_mentions,
                transitive_reach,
            );
        }
        if may_name_subprocess_binary_limit(finding) {
            maybe_apply_subprocess_binary_limit(finding, probe, index, property_macro_mentions);
        }
        return;
    }
    if !needs_no_static_path_limit(finding) {
        if needs_no_static_path_program_limit(finding)
            && owner_name_from_id(&probe.owner, &probe.location.file).is_some_and(|owner| {
                transitive_reach.transitive_witness(&owner).is_none()
                    && transitive_reach.macro_reach_witness(&owner).is_none()
                    && transitive_reach.deep_transitive_witness(&owner).is_none()
            })
        {
            apply_rust_untraced_use_limit(finding, probe, index, property_macro_mentions);
        }
        if may_name_subprocess_binary_limit(finding) {
            maybe_apply_subprocess_binary_limit(finding, probe, index, property_macro_mentions);
        }
        return;
    }

    let Some(owner_name) = owner_name_from_id(&probe.owner, &probe.location.file) else {
        return;
    };

    if let Some(witness) = transitive_reach.transitive_witness(&owner_name) {
        replace_witnessed_no_path_infection_summary(finding);
        apply_rust_transitive_reach_limit(finding, &owner_name, &witness, transitive_reach);
    } else if let Some(witness) = transitive_reach.macro_reach_witness(&owner_name) {
        replace_witnessed_no_path_infection_summary(finding);
        apply_rust_macro_reach_limit(finding, &owner_name, &witness);
    } else if oracles::apply_unresolved_property_macro_limit(
        finding,
        &owner_name,
        &probe.location.file,
        property_macro_mentions,
    ) {
        replace_witnessed_no_path_infection_summary(finding);
        // #11544: unresolved macro reach is not a ruled-out path.
        classifier::withhold_property_macro_no_path_as_unknown(finding);
    } else if is_binary_source_path(&probe.location.file)
        && let Some(limit) = find_subprocess_binary_test(
            index,
            &probe.location.file,
            property_macro_mentions.subprocess_package_filter(&probe.location.file),
            || property_macro_mentions.always_built(index),
        )
    {
        // A test that only another package or a `cfg` build has is no better
        // than the place where this package's own tests name the program.
        if !limit.always_built
            && apply_rust_program_limit(finding, probe, index, property_macro_mentions)
        {
            replace_witnessed_no_path_infection_summary(finding);
        } else {
            limit.record(finding);
        }
    } else if let Some(witness) = transitive_reach.deep_transitive_witness(&owner_name) {
        // Last: a chain past five hops never displaces a shallower or more
        // specific witness (#8047).
        replace_witnessed_no_path_infection_summary(finding);
        apply_rust_transitive_reach_limit(finding, &owner_name, &witness, transitive_reach);
    } else if let Some(context) = dependency_edges
        && let Some(owner) = probe
            .owner
            .as_ref()
            .and_then(|id| index.functions().iter().find(|function| function.id == *id))
        && let Some(witness) = classify::facade_reach_witness(index, context, owner)
    {
        // #9982: after every other witness, so a traced path is never
        // displaced by this broader structural one.
        replace_witnessed_no_path_infection_summary(finding);
        apply_rust_facade_reach_limit(finding, &owner_name, &witness);
    } else if let Some(harness) = proof_harness::harness_calling_owner(index, &owner_name) {
        // RIPR-SPEC-0367: last, so any traced test path wins. A proof
        // harness is not a test; the finding stays `no_static_path` and says
        // a harness exists that ripr does not evaluate.
        replace_witnessed_no_path_infection_summary(finding);
        proof_harness::apply_limit(finding, &owner_name, &harness);
    } else if let Some(ambiguity) = transitive_reach.trait_dispatch_ambiguity(&owner_name) {
        // #11719: last, so no traced or structural witness is displaced.
        replace_witnessed_no_path_infection_summary(finding);
        apply_rust_trait_dispatch_ambiguity_limit(finding, &owner_name, &ambiguity);
    } else if apply_rust_untraced_use_limit(finding, probe, index, property_macro_mentions) {
        replace_witnessed_no_path_infection_summary(finding);
    } else if !is_binary_source_path(&probe.location.file)
        && record_subprocess_binary_limit_if_present(finding, probe, index, property_macro_mentions)
    {
        // #21526: library owners defer the subprocess note until every witness
        // that names a traced path, macro route, or package program has run.
        replace_witnessed_no_path_infection_summary(finding);
    }
}

/// #21526: subprocess reach is unresolved-reach evidence only; the
/// `no_static_path` witness chain already names it, so this pass covers
/// proximity-like findings. `reachable_unrevealed` keeps the #11481 rule that
/// owner-named tests do not admit [`needs_proximity_reach_limit`], but may still
/// name the subprocess note when every related row is proximity/name-only.
fn may_name_subprocess_binary_limit(finding: &Finding) -> bool {
    needs_static_unknown_reach_limit(finding)
        || needs_static_unknown_proximity_limit(finding)
        || needs_proximity_reach_limit(finding)
        || weak_proximity_only_related_tests(finding)
}

/// Weak reach with only file/module/name-token related rows (#21526).
fn weak_proximity_only_related_tests(finding: &Finding) -> bool {
    finding.static_limit_kind.is_none()
        && finding.ripr.reach.state == crate::domain::StageState::Weak
        && !finding.related_tests.is_empty()
        && finding.related_tests.iter().all(|test| {
            test.relation_reason.is_some_and(|reason| {
                classify::is_proximity_only(reason)
                    || reason == crate::domain::RelationReason::OwnerNamedTest
            })
        })
}

/// Whether a changed owner may receive `rust_subprocess_binary_reach_unresolved`
/// when integration tests spawn the package binary (#21526).
fn subprocess_owner_file(index: &RustIndex, owner_file: &Path) -> bool {
    is_binary_source_path(owner_file)
        || index.member_crates.package_has_invocable_binary(owner_file)
}

fn maybe_apply_subprocess_binary_limit(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
    property_macro_mentions: &oracles::PropertyMacroMentionIndex<'_>,
) {
    if finding.static_limit_kind.is_some() {
        return;
    }
    if record_subprocess_binary_limit_if_present(finding, probe, index, property_macro_mentions) {
        replace_witnessed_no_path_infection_summary(finding);
    }
}

/// Returns whether a subprocess limitation was recorded or a program limit
/// displaced it for an `always_built` inspection test.
fn record_subprocess_binary_limit_if_present(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
    property_macro_mentions: &oracles::PropertyMacroMentionIndex<'_>,
) -> bool {
    let Some(limit) = find_subprocess_binary_test(
        index,
        &probe.location.file,
        property_macro_mentions.subprocess_package_filter(&probe.location.file),
        || property_macro_mentions.always_built(index),
    ) else {
        return false;
    };
    // A test that only another package or a `cfg` build has is no better
    // than the place where this package's own tests name the program.
    if !limit.always_built
        && apply_rust_program_limit(finding, probe, index, property_macro_mentions)
    {
        return true;
    }
    limit.record(finding);
    true
}

/// Names what a test does that ripr does not follow: it holds a value whose
/// trait method changed (#21363), or it runs the package's built program
/// (#21323). Returns whether a limit was named.
fn apply_rust_untraced_use_limit(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
    packages: &oracles::PropertyMacroMentionIndex<'_>,
) -> bool {
    apply_rust_trait_value_limit(finding, probe, index, packages)
        || apply_rust_program_limit(finding, probe, index, packages)
}

/// Names the package's own program that its tests run (#21323). Returns whether
/// the limit was named.
fn apply_rust_program_limit(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
    packages: &oracles::PropertyMacroMentionIndex<'_>,
) -> bool {
    owner_name_from_id(&probe.owner, &probe.location.file)
        .is_some_and(|owner| apply_rust_program_limit_for(finding, &owner, probe, index, packages))
}

fn apply_rust_program_limit_for(
    finding: &mut Finding,
    owner: &str,
    probe: &Probe,
    index: &RustIndex,
    packages: &oracles::PropertyMacroMentionIndex<'_>,
) -> bool {
    // A property macro that names the owner is the nearer test to read.
    if !packages.mentions(owner, &probe.location.file)
        && let Some(run) = packages.program_run(index, &probe.location.file)
    {
        program_tests::apply_limit(finding, owner, run);
        return true;
    }
    false
}

/// #22635: a changed constant belongs to no function. A test that reaches a
/// function of its file that reads it, through callers or by running the
/// program, is named as for a change inside that function. A test that calls
/// the reader itself is already related by the classifier.
fn apply_rust_constant_reader_limit(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
    packages: &oracles::PropertyMacroMentionIndex<'_>,
    transitive_reach: &classify::TransitiveReachIndex<'_>,
) {
    if probe.owner.is_some() {
        return;
    }
    let (Some(constant), Some(file)) = (
        probe.changed_const_name(),
        packages.indexed_path(&probe.location.file),
    ) else {
        return;
    };
    let readers = classify::same_file_const_readers(probe, file, index);
    // The walk follows names, so it finds the callers of any `new`.
    let has_its_own_name = |reader: &rust_index::FunctionSummary| {
        index
            .functions()
            .iter()
            .filter(|function| function.name == reader.name)
            .count()
            == 1
    };
    let witnessed = readers.iter().find_map(|reader| {
        if !has_its_own_name(reader) {
            return None;
        }
        transitive_reach
            .transitive_witness(&reader.name)
            .or_else(|| transitive_reach.deep_transitive_witness(&reader.name))
            .map(|witness| (*reader, witness))
    });
    let reader = if let Some((reader, witness)) = witnessed {
        apply_rust_transitive_reach_limit(finding, &reader.name, &witness, transitive_reach);
        transitive_reach_next_step(finding, &witness, &reader.name);
        reader
    } else if let Some(reader) = readers.first()
        && apply_rust_program_limit_for(finding, &reader.name, probe, index, packages)
    {
        reader
    } else {
        return;
    };
    if let Some(step) = finding.recommended_next_step.as_mut() {
        // Last: renderers read how the step opens.
        step.push_str(&format!(
            " `{}` (line {}) reads the changed `{constant}`.",
            reader.name, reader.start_line
        ));
    }
}

/// Repo-mode post-classify limits shared by [`repo`].
#[expect(
    clippy::too_many_arguments,
    reason = "policy:3745-ra2: mirrors the repo loop seam"
)]
fn apply_repo_classified_finding(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
    property_macro_mentions: &oracles::PropertyMacroMentionIndex<'_>,
    transitive_reach: &classify::TransitiveReachIndex,
    dependency_edges: &classify::DependencyEdgeContext<'_>,
    path: &Path,
    pre_cap_syntax_only: Option<bool>,
) {
    apply_rust_no_static_path_limit(
        finding,
        probe,
        index,
        property_macro_mentions,
        transitive_reach,
        Some(dependency_edges),
    );
    classifier::withhold_proc_macro_no_path_as_unknown(finding, index);
    apply_probe_and_oracle_limits(finding, probe, index, None, pre_cap_syntax_only, None, true);
    probes::apply_verus_macro_region_limit_in_repo_file(finding, probe, index, path);
}

/// RIPR-SPEC-0114 (#11719): the owner is called from an impl of an
/// implicit-dispatch trait method the crate implements more than once, so ripr names the ambiguity and lists
/// candidate impls instead of guessing one. No witness test, no reach
/// credit, no related-test relation, no class change.
fn apply_rust_trait_dispatch_ambiguity_limit(
    finding: &mut Finding,
    owner_name: &str,
    ambiguity: &classify::TraitDispatchAmbiguity,
) {
    finding.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved);
    finding
        .stop_reasons
        .push(StopReason::TransitiveReachUnresolved);
    finding
        .evidence
        .push(classify::RUST_TRAIT_DISPATCH_AMBIGUITY_MESSAGE.to_string());
    finding
        .evidence
        .push(classify::trait_dispatch_ambiguity_pointer(
            ambiguity, owner_name,
        ));
    finding
        .evidence
        .extend(classify::trait_dispatch_ambiguity_detail_lines(
            ambiguity, owner_name,
        ));
}

/// #9982: the same named limitation a traced integration-test witness gets,
/// for a facade crate whose re-export of the owner's crate ripr does not
/// resolve. No reach credit, no related-test relation, no class change.
fn apply_rust_facade_reach_limit(
    finding: &mut Finding,
    owner_name: &str,
    witness: &classify::FacadeReachWitness,
) {
    finding.static_limit_kind = Some(classify::transitive_reach_limit_kind(&witness.test_file));
    finding
        .stop_reasons
        .push(StopReason::TransitiveReachUnresolved);
    finding
        .evidence
        .push(classify::RUST_FACADE_REACH_MESSAGE.to_string());
    finding
        .evidence
        .push(classify::facade_reach_witness_pointer(witness));
    finding
        .evidence
        .extend(classify::facade_reach_limitation_detail_lines(
            witness, owner_name,
        ));
}

/// RIPR-SPEC-0114/0117 for a proximity-only `weakly_exposed` finding: the
/// class stays, and a transitive or macro witness names the limit. The
/// property-macro limit stays `no_static_path`-only.
fn apply_rust_proximity_reach_limit(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
    transitive_reach: &classify::TransitiveReachIndex<'_>,
    dependency_edges: Option<&classify::DependencyEdgeContext<'_>>,
) {
    let Some(owner_name) = owner_name_from_id(&probe.owner, &probe.location.file) else {
        return;
    };
    // A `reachable_unrevealed` finding names the limit only for a witness in
    // a package that declares the owner's package as a dependency: a
    // same-package chain keeps its inspect-first gap, and so does a witness
    // whose package cannot be tied to the owner (unrelated, unattributable
    // or defining its own function of the owner's name). A test that reaches
    // the owner through a wrapper crate has no helper-transfer chain, so the
    // name-token relation alone must not read as an actionable gap (#10127).
    // #14968: a finding whose every related test asserts only literals
    // (`assert!(true)`) read `weakly_exposed` from that literal alone, and
    // that reading admitted any witness. Dropping the literal's credit
    // lowers the class, never the limitation it named, so such a finding
    // keeps the weak reading's admission.
    let cross_package_only = finding.class == ExposureClass::ReachableUnrevealed
        && !related_tests_assert_only_dropped_literals(finding, index);
    // The owner as the index spells it, the same form a witness's test file
    // has (the probe's own path may carry the checkout root).
    let owner = probe
        .owner
        .as_ref()
        .and_then(|id| index.functions().iter().find(|function| function.id == *id));
    let admission = owner
        .zip(dependency_edges)
        .map(|(owner, context)| classify::DependentPackageAdmission::new(context, owner));
    // Without an owner or its dependency context, nothing is admitted.
    let admitted_witness = |past_bound: bool| {
        admission.as_ref().and_then(|admission| {
            transitive_reach.witness_from_dependents(&owner_name, admission, past_bound)
        })
    };
    // With an admission rule, rank only admitted witnesses: filtering the
    // single best one would let a nearer ineligible witness hide an
    // eligible one and drop the limit (#14970).
    let transitive = if cross_package_only {
        admitted_witness(false)
    } else {
        transitive_reach.transitive_witness(&owner_name)
    };
    if let Some(witness) = transitive {
        apply_rust_transitive_reach_limit(finding, &owner_name, &witness, transitive_reach);
        transitive_reach_next_step(finding, &witness, &owner_name);
    } else if let Some(witness) =
        transitive_reach
            .macro_reach_witness(&owner_name)
            .filter(|witness| {
                !cross_package_only
                    || admission.as_ref().is_some_and(|admission| {
                        admission.admits(&witness.test_file, &witness.entry_symbol)
                    })
            })
    {
        apply_rust_macro_reach_limit(finding, &owner_name, &witness);
        unresolved_reach_next_step(
            finding,
            &witness.test_name,
            &witness.entry_symbol,
            &owner_name,
        );
    } else if let Some(witness) = if cross_package_only {
        admitted_witness(true)
    } else {
        transitive_reach.deep_transitive_witness(&owner_name)
    } {
        apply_rust_transitive_reach_limit(finding, &owner_name, &witness, transitive_reach);
        transitive_reach_next_step(finding, &witness, &owner_name);
    }
}

/// [`apply_rust_proximity_reach_limit`] for a finding
/// [`needs_witness_beyond_owner_named`] selects: the same three searches in the
/// same order, naming only tests that do not name the owner.
fn apply_rust_reach_limit_beyond_owner_named(
    finding: &mut Finding,
    probe: &Probe,
    transitive_reach: &classify::TransitiveReachIndex<'_>,
) {
    let Some(owner_name) = owner_name_from_id(&probe.owner, &probe.location.file) else {
        return;
    };
    // The same containment that relates a test as `owner_named_test`.
    let owner_in_name = owner_name.to_ascii_lowercase();
    let names_other = |test_name: &str| !test_name.to_ascii_lowercase().contains(&owner_in_name);
    // The memoized witness answers unless it is an owner-named test.
    let bounded = match transitive_reach.transitive_witness(&owner_name) {
        Some(witness) if !names_other(&witness.test_name) => {
            transitive_reach.transitive_witness_named(&owner_name, &names_other)
        }
        settled => settled,
    };
    if bounded.is_none()
        && let Some(witness) = transitive_reach.macro_reach_witness_named(&owner_name, &names_other)
    {
        apply_rust_macro_reach_limit(finding, &owner_name, &witness);
        unresolved_reach_next_step(
            finding,
            &witness.test_name,
            &witness.entry_symbol,
            &owner_name,
        );
        return;
    }
    let deep = || match transitive_reach.deep_transitive_witness(&owner_name) {
        Some(witness) if !names_other(&witness.test_name) => {
            transitive_reach.deep_transitive_witness_named(&owner_name, &names_other)
        }
        settled => settled,
    };
    if let Some(witness) = bounded.or_else(deep) {
        apply_rust_transitive_reach_limit(finding, &owner_name, &witness, transitive_reach);
        unresolved_reach_next_step(
            finding,
            &witness.test_name,
            &witness.entry_symbol,
            &owner_name,
        );
    }
}

/// Whether every related test of `finding` supplied no oracle row and is an
/// indexed test whose assertions are all dropped literal-only assertions
/// (#14968). A row the index cannot match, an oracle row, or a list at the
/// render cap (which may hide rows) answers `false`.
fn related_tests_assert_only_dropped_literals(finding: &Finding, index: &RustIndex) -> bool {
    !finding.related_tests.is_empty()
        && finding.related_tests.len() < classify::RELATED_TESTS_RENDER_CAP
        && finding.related_tests.iter().all(|related| {
            let mut matching = index
                .tests()
                .iter()
                .filter(|test| {
                    test.name == related.name
                        && test.start_line == related.line
                        && (test.file == related.file || related.file.ends_with(&test.file))
                })
                .peekable();
            related.oracle.is_none()
                && matching.peek().is_some()
                && matching.all(classify::asserts_only_dropped_literals)
        })
}

/// Shared transitive limitation projection (RIPR-SPEC-0114), for a witness
/// within the bound or past it. No reach credit, no related-test relation.
fn apply_rust_transitive_reach_limit(
    finding: &mut Finding,
    owner_name: &str,
    witness: &classify::TransitiveWitness,
    transitive_reach: &classify::TransitiveReachIndex<'_>,
) {
    finding.static_limit_kind = Some(classify::transitive_reach_limit_kind(&witness.test_file));
    finding
        .stop_reasons
        .push(StopReason::TransitiveReachUnresolved);
    finding
        .evidence
        .push(classify::RUST_TRANSITIVE_REACH_MESSAGE.to_string());
    finding
        .evidence
        .push(classify::transitive_reach_witness_pointer(witness));
    let failing_edge = finding
        .probe
        .owner
        .as_ref()
        .and_then(|owner| transitive_reach.first_failing_edge(owner, &witness.entry_symbol));
    finding
        .evidence
        .extend(classify::transitive_reach_limitation_detail_lines(
            witness,
            owner_name,
            failing_edge.as_deref(),
        ));
    // #18998: a test in the owner's own file can call the owner directly,
    // whatever its visibility. A derive witness names no such test call.
    // A doc example is its own crate and cannot call a private owner.
    if witness.via_derive.is_none()
        && let Some(neighbour) = finding
            .probe
            .owner
            .as_ref()
            .and_then(|owner| transitive_reach.owner_file(owner, owner_name))
            .and_then(|file| transitive_reach.test_beside_owner(file, witness))
    {
        finding.evidence.push(format!(
            "{}`{owner_name}` is declared in {}, where the test `{}` already lives",
            crate::domain::LIMITATION_DIRECT_TEST_ROUTE_PREFIX,
            witness.test_file.display().to_string().replace('\\', "/"),
            neighbour
        ));
    }
    if let Some(boundary) = finding.probe.owner.as_ref().and_then(|owner| {
        transitive_reach.private_helper_boundary(owner, owner_name, &witness.entry_symbol)
    }) {
        finding.evidence.push(format!(
            "{}{boundary}",
            crate::domain::LIMITATION_HELPER_BOUNDARY_PREFIX
        ));
    }
}

/// Shared typed macro limitation projection. It adds neither reach credit
/// nor a related-test relation and leaves every existing RIPR stage intact.
fn apply_rust_macro_reach_limit(
    finding: &mut Finding,
    owner: &str,
    witness: &classify::MacroReachWitness,
) {
    finding.static_limit_kind = Some(classify::macro_reach_limit_kind(&witness.macro_host));
    finding.stop_reasons.push(StopReason::MacroReachUnresolved);
    finding
        .evidence
        .push(classify::RUST_MACRO_REACH_MESSAGE.to_string());
    finding
        .evidence
        .push(classify::macro_reach_witness_pointer(witness));
    finding
        .evidence
        .extend(classify::macro_reach_limitation_detail_lines(
            witness, owner,
        ));
}

/// The advice for an owner a test may reach only through a caller. It opens
/// like the TypeScript and Python sentence (#21293), but claims no lead: the
/// call may be to another item of the entry's or the owner's name (#21363).
fn transitive_reach_next_step(
    finding: &mut Finding,
    witness: &classify::TransitiveWitness,
    owner: &str,
) {
    if witness.via_derive.is_some() {
        // The test's file applies the derive; no test calls the entry.
        unresolved_reach_next_step(finding, &witness.test_name, &witness.entry_symbol, owner);
        return;
    }
    // A doc example's name already ends with its line.
    let line = format!("(line {})", witness.test_line);
    let test = if witness.test_name.ends_with(&line) {
        format!("`{}`", witness.test_name)
    } else {
        format!("`{}` {line}", witness.test_name)
    };
    replace_unresolved_reach_advice(
        finding,
        format!(
            "No test is seen calling `{owner}` directly, but `{}` uses `{}`, and ripr matched calls from `{}` to `{owner}` by name only. ripr cannot tell whether that test would notice this change. Read {test}. If it would not fail when this line is wrong, add a test that would.",
            witness.test_file.display().to_string().replace('\\', "/"),
            witness.entry_symbol,
            witness.entry_symbol,
        ),
    );
}

/// The weak finding's next step and missing lines were the gap's
/// ("replace broad assertions", "no strong discriminator"); with that path
/// unresolved, the next step points at the witness and the gap lines go, as
/// RIPR-SPEC-0240 does for a withheld gap, so repair placement and agent
/// packets never read a gap this limit withheld.
fn unresolved_reach_next_step(finding: &mut Finding, test: &str, entry: &str, owner: &str) {
    replace_unresolved_reach_advice(
        finding,
        format!(
            "Check whether `{test}`, which may reach `{owner}` through `{entry}`, asserts on the changed behavior; ripr does not trace that path, so this limitation does not establish a missing test."
        ),
    );
}

const OMITTED_DEPENDENT_REACH: &str =
    "A test beyond the dependent file search limit may reach the changed owner";

/// No witness was searched in the withheld files. Keep the guidance about
/// that missing search rather than inventing a test or macro edge.
fn record_dependent_search_limit(finding: &mut Finding, probe: &Probe, files: usize, limit: usize) {
    dependent_scope::apply_reach_search_over_limit(finding, probe, files, limit);
    let direct = finding.ripr.reach.state == crate::domain::StageState::Yes;
    let scope = if direct {
        "This limitation does not establish a missing test."
    } else {
        "Reach is not established."
    };
    replace_unresolved_reach_advice(
        finding,
        format!(
            "{scope} Inspect tests in dependent packages. ripr did not search every candidate file. Raise RIPR_DIFF_NARROW_INDEX_FILES to search more files (capped at RIPR_MAX_DIFF_INDEX_FILES)."
        ),
    );
    // A mixed direct oracle retains its existing limitation (#7542).
    if !direct {
        finding.missing = vec![format!(
            "The {limit}-file narrowing threshold left possible callers or tests outside the search."
        )];
    }
}

/// Plain-language index-scope disclosure for #5316 reach abstention.
fn partial_index_reach_scope_note(
    mode: AnalysisMode,
    include_unchanged_tests: bool,
) -> &'static str {
    if matches!(mode, AnalysisMode::Instant) {
        "instant mode indexes changed Rust files and module context, which may omit callers or tests"
    } else if !include_unchanged_tests {
        "the index can omit unchanged callers or tests (--no-unchanged-tests or [analysis] include_unchanged_tests = false)"
    } else {
        "the diff-scoped index did not include every analyzable Rust file"
    }
}

fn replace_unresolved_reach_advice(finding: &mut Finding, next_step: String) {
    finding.recommended_next_step = Some(next_step);
    if let Some(limit) = finding.static_limit_kind {
        finding.missing = vec![limit.describe().to_string()];
    }
    finding.activation.missing_discriminators.clear();
}

struct SubprocessBinaryLimitation<'a> {
    inspection_test: Option<&'a crate::analysis::facts::TestFact>,
    /// The inspection test is in every build of the owner's own package's
    /// tests, so it replaces the advice to add one.
    always_built: bool,
}

impl SubprocessBinaryLimitation<'_> {
    fn record(self, finding: &mut Finding) {
        finding.static_limit_kind = Some(StaticLimitKind::RustSubprocessBinaryReachUnresolved);
        finding.evidence.push(
            "An integration test invokes a Cargo-built binary, but ripr cannot yet map that binary back to the changed owner; no subprocess reach or receipt claim is made.".to_string(),
        );
        let Some(test) = self.inspection_test else {
            return;
        };
        let place = format!("{}:{}", test.file.display(), test.start_line);
        finding
            .evidence
            .push(format!("Where to inspect: {place} ({})", test.name));
        if self.always_built {
            replace_unresolved_reach_advice(
                finding,
                format!(
                    "Check whether `{}` ({}), which runs a built program, checks the changed behavior; ripr does not follow a test into a program it starts, so this limitation does not establish a missing test.",
                    test.name,
                    place.replace('\\', "/")
                ),
            );
        }
    }
}

fn find_subprocess_binary_test<'a>(
    index: &'a RustIndex,
    owner_file: &Path,
    eligible_package: impl Fn(&Path) -> bool,
    always_built: impl FnOnce() -> &'a program_tests::AlwaysBuilt,
) -> Option<SubprocessBinaryLimitation<'a>> {
    if !subprocess_owner_file(index, owner_file) {
        return None;
    }
    let mut tests: Vec<_> = index
        .tests()
        .iter()
        .filter(|test| {
            rust_index::is_test_file(&test.file) && is_cargo_binary_invocation(&test.body)
        })
        .map(|test| (!eligible_package(&test.file), test))
        .collect();
    tests.sort_by_key(|(foreign, test)| (*foreign, &test.file, test.start_line, &test.name));
    let first = tests.first()?;
    let built = always_built();
    let always_built = tests
        .iter()
        .find(|(foreign, test)| !foreign && built.contains(&(test.file.clone(), test.start_line)));
    let (foreign, test) = always_built.unwrap_or(first);
    Some(SubprocessBinaryLimitation {
        inspection_test: (!foreign).then_some(test),
        always_built: always_built.is_some(),
    })
}

fn is_binary_source_path(path: &Path) -> bool {
    let components: Vec<_> = path.components().collect();
    components
        .windows(2)
        .any(|window| window[0].as_os_str() == "src" && window[1].as_os_str() == "main.rs")
        || components
            .windows(2)
            .any(|window| window[0].as_os_str() == "src" && window[1].as_os_str() == "bin")
}

fn is_cargo_binary_invocation(body: &str) -> bool {
    let compact: String = body
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    let has_cargo_bin_env = compact.contains("Command::new(env!(\"CARGO_BIN_EXE_")
        && (compact.contains(".output(") || compact.contains(".status("));
    let has_assert_cmd_binary = compact.contains("cargo_bin(\"")
        && (compact.contains(".assert(")
            || compact.contains(".output(")
            || compact.contains(".status("));
    has_cargo_bin_env || has_assert_cmd_binary
}

fn replace_witnessed_no_path_infection_summary(finding: &mut Finding) {
    if finding.ripr.infect.summary == NO_TESTS_INFECTION_SUMMARY {
        finding.ripr.infect.summary =
            NO_STATICALLY_REACHABLE_TEST_PATH_INFECTION_SUMMARY.to_string();
    }
    for evidence in &mut finding.evidence {
        if evidence == NO_TESTS_INFECTION_SUMMARY {
            *evidence = NO_STATICALLY_REACHABLE_TEST_PATH_INFECTION_SUMMARY.to_string();
        }
    }
}

/// Reference adapter for Rust.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RustAdapter;

/// Whether the first component of a repository-relative path is `target`.
fn is_under_root_target(path: &Path) -> bool {
    path.components().next().is_some_and(
        |component| matches!(component, std::path::Component::Normal(value) if value == "target"),
    )
}

/// Return whether a Rust path is a conventional generated-source surface.
///
/// This is deliberately conservative and always-on. Optional additive
/// patterns from `[languages.rust].generated_file_patterns` are applied separately;
/// the default still avoids analyzing common generated names without requiring
/// a config value.
pub(crate) fn is_generated_rust_file(path: &Path) -> bool {
    if route(path) != Some(LanguageId::Rust) {
        return false;
    }

    let name = path
        .file_name()
        .map(|value| value.to_string_lossy())
        .unwrap_or_default();
    let conventional_name = name == "bindings.rs"
        || name == "generated.rs"
        || name == "schema.rs"
        || name.ends_with(".gen.rs")
        || name.ends_with("_generated.rs")
        || name.starts_with("generated_");
    // A `gen`, `generated` or `out` directory marks generated code only inside
    // a source tree (below a `src` directory). The same names at other depths
    // are ordinary hand-written layout in real workspaces: a test tree such as
    // `regex-automata/tests/gen/`, or a tool crate at `tools/gen/` (#17527).
    // Matching them anywhere silently dropped those tests as evidence and
    // made a crate's verdict depend on which directory the run started from.
    let mut below_source_tree = false;
    let generated_directory = path.components().any(|component| {
        let std::path::Component::Normal(value) = component else {
            return false;
        };
        let value = value.to_string_lossy();
        if below_source_tree && matches!(value.as_ref(), "gen" | "generated" | "out") {
            return true;
        }
        if value == "src" {
            below_source_tree = true;
        }
        false
    });
    // A committed Cargo `target/` at the repository root is build output, not
    // source (#9277). Only the first component counts: a nested `target`
    // module or crate directory is ordinary hand-written layout.
    let build_output_root = is_under_root_target(path);
    conventional_name || generated_directory || build_output_root
}

pub(crate) fn is_generated_rust_file_with_patterns(
    path: &Path,
    generated_file_patterns: &[String],
) -> bool {
    is_generated_rust_file(path)
        || generated_file_patterns
            .iter()
            .any(|pattern| generated_pattern_matches(pattern, path))
}

/// Rust sources that stay outside analysis as generated or vendored code.
///
/// Adds two content signals to the path rules: a generated-file header and a
/// `cargo vendor` crate. Checked-in prost, tonic, Diesel and bindgen output
/// often has an ordinary name (`shop.v1.rs`, `ffi.rs`), and a vendored
/// dependency is third-party code whose changes no test in this repository
/// is meant to discriminate.
///
/// Both signals are read through the committed-source overlay, so a
/// committed-history check classifies the same bytes it indexes. A checksum
/// path retained in the supplied changed-file facts also marks its crate
/// vendored when the marker is unavailable in the worktree. Deleted-only
/// paths are omitted by the diff parser, so this does not establish a marker
/// after its complete deletion.
pub(crate) struct GeneratedRustSources<'a> {
    root: &'a Path,
    config: &'a crate::config::RustLanguageConfig,
    diff_vendored_dirs: BTreeSet<PathBuf>,
}

impl<'a> GeneratedRustSources<'a> {
    /// Classifier for repository files, with no diff context.
    pub(crate) fn for_repo(root: &'a Path, config: &'a crate::config::RustLanguageConfig) -> Self {
        Self {
            root,
            config,
            diff_vendored_dirs: BTreeSet::new(),
        }
    }

    /// Classifier for a diff: checksum paths in the supplied changed-file
    /// facts mark their crate vendored even when unavailable on disk.
    pub(crate) fn for_diff(
        root: &'a Path,
        config: &'a crate::config::RustLanguageConfig,
        changed_files: &[ChangedFile],
    ) -> Self {
        Self::for_changed_paths(
            root,
            config,
            changed_files.iter().map(|file| file.path.as_path()),
        )
    }

    /// The same diff-bound generated policy for consumers retaining path facts.
    pub(crate) fn for_changed_paths<'b>(
        root: &'a Path,
        config: &'a crate::config::RustLanguageConfig,
        changed_paths: impl IntoIterator<Item = &'b Path>,
    ) -> Self {
        let diff_vendored_dirs = changed_paths
            .into_iter()
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name == CARGO_VENDOR_CHECKSUM_FILE)
            })
            .filter_map(|path| path.parent().map(Path::to_path_buf))
            .collect();
        Self {
            root,
            config,
            diff_vendored_dirs,
        }
    }

    /// Whether a repository-relative Rust path is generated or vendored.
    pub(crate) fn contains(&self, path: &Path) -> bool {
        self.is_convention_excluded(path) || self.has_stronger_exclusion(path)
    }

    /// Whether discovery leaves this path out as generated code: by naming
    /// convention, a configured pattern or a generator header. Unlike
    /// [`Self::contains`] a vendored crate does not count: it is third-party
    /// code, not a module of this workspace (#20863).
    pub(crate) fn is_generated_source(&self, path: &Path) -> bool {
        self.is_convention_excluded(path)
            || self.is_configured_pattern_exclusion(path)
            || (route(path) == Some(LanguageId::Rust) && self.has_generated_header(path))
    }

    /// Whether the repository's own `[languages.rust] generated_file_patterns`
    /// excludes this path (#13894). That is scope the operator configured, as
    /// opposed to the built-in naming conventions, generator headers and
    /// vendor markers the operator did not ask for.
    pub(crate) fn is_configured_pattern_exclusion(&self, path: &Path) -> bool {
        route(path) == Some(LanguageId::Rust)
            && self
                .config
                .generated_file_patterns
                .iter()
                .any(|pattern| generated_pattern_matches(pattern, path))
    }

    /// Whether an exact handwritten declaration can recover this skipped path.
    pub(crate) fn is_convention_only_exclusion(&self, path: &Path) -> bool {
        self.is_convention_excluded(path) && !self.has_stronger_exclusion(path)
    }

    fn is_convention_excluded(&self, path: &Path) -> bool {
        is_generated_rust_file(path)
            && !self.is_in_root_target_package(path)
            && !self
                .config
                .handwritten_files
                .iter()
                .any(|declared| Path::new(declared) == path)
    }

    /// Whether the root `target/` is a package of that name and `path` is one
    /// of its sources: the path rules would read it as build output, but the
    /// walk enters it (#23446). The other generated names still apply.
    fn is_in_root_target_package(&self, path: &Path) -> bool {
        is_under_root_target(path)
            && crate::analysis::committed_source::is_file_at(&self.root.join("target/Cargo.toml"))
            && crate::analysis::workspace::walk_enters(self.root, path)
            && path
                .strip_prefix("target")
                .is_ok_and(|inner| !is_generated_rust_file(inner))
    }

    fn has_stronger_exclusion(&self, path: &Path) -> bool {
        self.config
            .generated_file_patterns
            .iter()
            .any(|pattern| generated_pattern_matches(pattern, path))
            || (route(path) == Some(LanguageId::Rust)
                && (self.is_in_vendored_crate(path) || self.has_generated_header(path)))
    }

    fn is_in_vendored_crate(&self, path: &Path) -> bool {
        path.ancestors()
            .skip(1)
            // The empty relative ancestor is the selected root, which may
            // itself be a cargo-vendor crate or have diff-bound checksum metadata.
            .any(|ancestor| {
                self.diff_vendored_dirs.contains(ancestor)
                    || self.subject_file_exists(&ancestor.join(CARGO_VENDOR_CHECKSUM_FILE))
            })
    }

    fn subject_file_exists(&self, relative: &Path) -> bool {
        match committed_source::lookup(self.root, relative) {
            CommittedSourceRead::Worktree => self.root.join(relative).is_file(),
            CommittedSourceRead::Committed(_) => true,
            CommittedSourceRead::AbsentAtHead => false,
        }
    }

    fn has_generated_header(&self, path: &Path) -> bool {
        match committed_source::lookup(self.root, path) {
            CommittedSourceRead::Worktree => std::fs::File::open(self.root.join(path))
                .is_ok_and(|file| has_generated_rust_header(std::io::BufReader::new(file))),
            CommittedSourceRead::Committed(bytes) => has_generated_rust_header(bytes.as_slice()),
            CommittedSourceRead::AbsentAtHead => false,
        }
    }
}

/// Marker file `cargo vendor` writes at the top of every vendored crate.
/// Keyed on it rather than a `vendor/` name so a hand-written `src/vendor/`
/// module (a marketplace seller, say) stays analyzed.
const CARGO_VENDOR_CHECKSUM_FILE: &str = ".cargo-checksum.json";

/// Lines at the top of a file searched for a generated-file marker. rustfmt's
/// `format_generated_files = false` uses the same five-line window. The byte
/// cap bounds a pathological first line without cutting off a marker that
/// follows an ordinary license banner.
const GENERATED_HEADER_LINES: usize = 5;
const GENERATED_HEADER_BYTES: u64 = 64 * 1024;

fn has_generated_rust_header(reader: impl std::io::BufRead) -> bool {
    use std::io::BufRead;

    reader
        .take(GENERATED_HEADER_BYTES)
        .split(b'\n')
        .take(GENERATED_HEADER_LINES)
        .map_while(Result::ok)
        .any(|line| is_generated_header_line(&String::from_utf8_lossy(&line)))
}

/// A comment line carrying a generator's own marker: `@generated` (prost,
/// tonic, Diesel, rustfmt's convention), rust-bindgen's banner, or the
/// `Code generated ... DO NOT EDIT` convention. A code line that merely
/// mentions one is not a header.
fn is_generated_header_line(line: &str) -> bool {
    let line = line.trim_start();
    let is_comment = line.starts_with("//") || line.starts_with("/*") || line.starts_with('*');
    is_comment
        && (line.contains("@generated")
            || line.contains("automatically generated by rust-bindgen")
            || (line.contains("Code generated") && line.contains("DO NOT EDIT")))
}

fn generated_pattern_matches(pattern: &str, path: &Path) -> bool {
    if route(path) != Some(LanguageId::Rust) {
        return false;
    }

    let normalized_path = path.to_string_lossy().replace('\\', "/");
    if pattern.contains('/') {
        path_glob_matches(pattern, &normalized_path)
    } else {
        path.file_name()
            .is_some_and(|name| segment_glob_matches(pattern, &name.to_string_lossy()))
    }
}

/// Instant/Draft/Fast index nothing when the diff has no analyzable Rust
/// file and no open index documents. Deep/Ready still select the whole
/// workspace. Mirrors TypeScript's #10931 skip so a docs-only or
/// generated-only diff does not pay the full discovery floor (#8547).
fn diff_needs_rust_workspace(options: &AnalysisOptions, changed_rust_paths: &[PathBuf]) -> bool {
    !changed_rust_paths.is_empty()
        || !options.open_rust_index_paths.is_empty()
        || matches!(options.mode, AnalysisMode::Deep | AnalysisMode::Ready)
}

/// How much of the diff the changed files handed to this adapter cover.
/// The default claims nothing.
#[derive(Clone, Debug, Default)]
pub(crate) struct DiffCoverage {
    /// Every section of the diff is there (#18826).
    pub(crate) whole: bool,
    /// Every edit of a source file or manifest that still exists is there
    /// (#21350).
    pub(crate) every_source_edit: bool,
    /// The old and the new path of each renamed file.
    pub(crate) renames: Vec<(std::path::PathBuf, std::path::PathBuf)>,
}

/// The changed files with every function end that Git matched with appended
/// code read as unchanged, in the order given (#21997). Deciding that can need
/// a file's whole old side parsed, so several files are read side by side.
fn with_function_ends_realigned(files: &[ChangedFile], index: &RustIndex) -> Vec<ChangedFile> {
    let realigned =
        |file: &ChangedFile| analysis_probes::realign_function_ends(file, index).into_owned();
    let every_file: Vec<usize> = (0..files.len()).collect();
    let mut read_ahead = files_read_ahead(&every_file, |file| realigned(&files[file]));
    files
        .iter()
        .enumerate()
        .map(|(at, file)| read_ahead.remove(&at).unwrap_or_else(|| realigned(file)))
        .collect()
}

/// What `read` answers for each of `files` (indices into the changed files),
/// read on a pool of workers. Empty, so the caller reads each file in line,
/// for fewer than two files or when the pool cannot be built. A cancelled run
/// leaves out the files it did not reach.
fn files_read_ahead<T: Send>(
    files: &[usize],
    read: impl Fn(usize) -> T + Sync,
) -> BTreeMap<usize, T> {
    if files.len() < 2 {
        return BTreeMap::new();
    }
    let token = cancellation::current_token();
    let overlay = committed_source::current_overlay();
    let read_one = |&file: &usize| {
        cancellation::with_optional_token(token.as_ref(), || {
            committed_source::with_overlay(overlay.clone(), || {
                cancellation::checkpoint()
                    .is_ok()
                    .then(|| (file, read(file)))
            })
        })
    };
    // Reading recurses over source nesting, as classification does.
    rayon::ThreadPoolBuilder::new()
        .stack_size(CLASSIFY_WORKER_STACK_BYTES)
        .thread_name(|worker| format!("ripr-probes-{worker}"))
        .build()
        .map(|pool| pool.install(|| files.par_iter().filter_map(read_one).collect()))
        .unwrap_or_default()
}

impl RustAdapter {
    /// Diff analysis with the enabled-language set the pipeline will
    /// dispatch, so the partial-diff partition (RIPR-PROP-0019) never selects
    /// a file no enabled adapter will inspect (#2142 review).
    pub(crate) fn analyze_diff_for_languages(
        &self,
        options: &AnalysisOptions,
        oracle_policy: &OraclePolicy,
        changed_files: &[ChangedFile],
        enabled_languages: &[LanguageId],
    ) -> Result<LanguageDiffResult, CoreError> {
        self.analyze_diff_for_languages_with_rust_config(
            options,
            oracle_policy,
            changed_files,
            false,
            // #18826: this entry cannot tell whether `changed_files` is the
            // whole diff, so it does not claim so (no rendering credit).
            &DiffCoverage::default(),
            &|| None,
            &[],
            enabled_languages,
            &crate::config::RustLanguageConfig::default(),
            &crate::config::LanguagesConfig::default(),
            None,
        )
    }

    /// `language_config` carries the preview adapters' generated-name and
    /// excluded-directory authorities, so the partition never budgets, selects
    /// or names over-limit a preview file no adapter would count (#13641).
    #[expect(
        clippy::too_many_arguments,
        reason = "policy:11550: the complete patch is known before language filtering"
    )]
    pub(crate) fn analyze_diff_for_languages_with_rust_config(
        &self,
        options: &AnalysisOptions,
        oracle_policy: &OraclePolicy,
        changed_files: &[ChangedFile],
        single_file_patch: bool,
        diff_coverage: &DiffCoverage,
        // Every file of the diff, those the run sets aside included, or `None`
        // when some Rust code in it is unread. Read to know where a
        // test's imports led before.
        every_changed_file: &dyn Fn() -> Option<Vec<ChangedFile>>,
        deleted_paths: &[PathBuf],
        enabled_languages: &[LanguageId],
        rust_config: &crate::config::RustLanguageConfig,
        language_config: &crate::config::LanguagesConfig,
        on_workspace_index_ready: Option<
            &mut dyn crate::analysis::workspace_prep_progress::WorkspaceIndexReadyHook,
        >,
    ) -> Result<LanguageDiffResult, CoreError> {
        let _syntax_memo = crate::analysis::syntax::run_memo::enter();
        let _shared_parses = crate::analysis::syntax::share_parses();
        // Exclude conventional generated surfaces before hard line limits and
        // partial-diff budgeting so machine output cannot consume the budget
        // that protects actionable source analysis.
        let generated_sources =
            GeneratedRustSources::for_diff(&options.root, rust_config, changed_files);
        let analyzable_changed_files = changed_files
            .iter()
            .filter(|file| !generated_sources.contains(&file.path))
            .cloned()
            .collect::<Vec<_>>();
        // RIPR-PROP-0019 (#1999): a diff that exceeds the smaller
        // partial-selection budget is analyzed as a deterministic bounded
        // partition and reported as `limited_partial_scope` instead of
        // failing closed with zero findings. A malformed override fails closed
        // as `partial_budget_invalid`.
        let partial_budgets = partial_diff_budgets(&diff_budget_languages(
            &analyzable_changed_files,
            enabled_languages,
            language_config,
        ))?;
        let mut partial_scope = select_admitted_partial_diff_partition(
            &analyzable_changed_files,
            changed_files,
            &partial_budgets,
            enabled_languages,
            language_config,
        )
        .into_scope()?;
        // #13641: the changed-Rust-line guard measures what this run will
        // actually analyze. A diff over the guard degrades into the bounded
        // partition above (its line budget is clamped to the same limit)
        // instead of refusing outright. A file that alone exceeds the limit
        // is left out of the partition and named on the scope record, so the
        // guard refuses only when no file fits (no partition) and otherwise
        // stays a backstop on the selected partition.
        enforce_changed_rust_line_limit_on_selection(
            &analyzable_changed_files,
            partial_scope.as_ref(),
            diff_changed_rust_line_limit()?,
        )?;
        let changed_rust_paths = analyzable_changed_files
            .iter()
            .filter(|file| self.accepts_path(&file.path))
            .filter(|file| {
                partial_scope
                    .as_ref()
                    .is_none_or(|scope| scope.selects(&file.path))
            })
            .map(|file| file.path.clone())
            .collect::<Vec<_>>();
        // #17008: a changed Rust file whose name is not valid UTF-8 (git
        // spells it C-quoted, `"src/bad\377.rs"`) can never be compiled:
        // `mod`, `#[path]` and Cargo target paths are all UTF-8. The source
        // role and module-graph keys are lossy text, so such a file matched
        // no orphan verdict and silently seeded nothing. It is refused here,
        // by its raw identity, and named by a typed limitation instead.
        let non_utf8_changed_rust_paths = changed_rust_paths
            .iter()
            .filter(|path| path.to_str().is_none())
            .cloned()
            .collect::<BTreeSet<_>>();
        // Instant/Draft/Fast index nothing without a changed Rust file or an
        // open index document. Walking the workspace is then a fixed cost
        // with no findings (#8547 remaining discovery floor). Deep/Ready
        // still select every file. TypeScript already skips this walk
        // (#10931); generated skip counts stay on the changed paths.
        if !diff_needs_rust_workspace(options, &changed_rust_paths) {
            let skipped_files = changed_files
                .iter()
                .filter(|file| self.accepts_path(&file.path))
                .filter(|file| generated_sources.contains(&file.path))
                .count();
            // Registered harnesses keep their identities (no subjects were
            // indexed), exactly as an index with no harness facts projects.
            let harness_projections = options
                .test_harnesses
                .iter()
                .map(super::super::harness_projection::TestHarnessProjection::from_registration)
                .collect();
            return Ok(LanguageDiffResult {
                skipped_files,
                partial_scope,
                harness_projections,
                ..LanguageDiffResult::default()
            });
        }
        let (rust_files, unreadable_dirs) =
            workspace::discover_rust_files_tolerating_unreadable(&options.root)?;
        let changed_paths = changed_files
            .iter()
            .map(|file| file.path.clone())
            .collect::<BTreeSet<_>>();
        workspace::refuse_unreadable_dir_over_changed_path(&unreadable_dirs, &changed_paths)?;
        let mut unreadable_unchanged_paths = unreadable_dirs
            .into_iter()
            .map(|(path, _)| path)
            .collect::<Vec<_>>();
        let (rust_files, unreadable_files) =
            workspace::split_unreadable_unchanged_files(&options.root, rust_files, &changed_paths);
        unreadable_unchanged_paths.extend(unreadable_files);
        unreadable_unchanged_paths.sort();
        let discovered_rust_file_count = rust_files.len();
        let analyzable_rust_files = rust_files
            .into_iter()
            .filter(|path| !generated_sources.contains(path))
            .collect::<Vec<_>>();
        // #10894 review: a whole-diff retry indexes at least every file the
        // mode selects for all changed Rust files, before any dependent
        // package joins. When that floor is over the index guard the retry
        // is refused, so the hint names no whole-diff figure.
        if let Some(scope) = partial_scope.as_mut()
            && scope.whole_diff_budgets.is_some()
        {
            let whole_diff_rust_paths = analyzable_changed_files
                .iter()
                .filter(|file| self.accepts_path(&file.path))
                .map(|file| file.path.clone())
                .collect::<Vec<_>>();
            let floor = workspace::select_rust_files_for_mode_with_dependent_packages(
                &analyzable_rust_files,
                &whole_diff_rust_paths,
                options.mode,
                options.include_unchanged_tests,
                &BTreeSet::new(),
                &[],
            );
            if floor.len() > diff_index_file_limit()? {
                scope.whole_diff_budgets = None;
            }
        }
        // Authoritative source-role context (#3283): declared Cargo
        // test/bench targets confirm evidence role outside the default
        // layouts, and the repository opt-in restores production-like
        // analysis for selected targets.
        let mut source_role_context = workspace::context_for_files(
            &options.root,
            analyzable_rust_files.iter().map(|path| path.as_path()),
        );
        // A changed file in a build directory is not among the indexed files.
        source_role_context.record_target_dirs(
            &options.root,
            changed_rust_paths.iter().map(|path| path.as_path()),
        );
        source_role_context.production_like_targets = options.production_like_targets.clone();
        // Cargo-validated file-wide harness evidence (#3608): only
        // registrations whose manifest declares `harness = false` keep
        // the grant.
        source_role_context.harness_targets =
            rust_index::validated_file_wide_harness_targets(&options.root, &options.test_harnesses);
        // #4435: a changed file seeds only when a Cargo target's module
        // tree reaches it. The walk covers the changed files' packages only.
        // Only a file the layout rule would seed loses anything to an
        // orphan verdict; an unreached fixture or `tests/data` file was
        // evidence before and stays silent, so it earns no limitation.
        let layout_seeded_rust_paths = changed_rust_paths
            .iter()
            .filter(|path| workspace::seeds_diff_probes(path, &source_role_context))
            .cloned()
            .collect::<std::collections::BTreeSet<_>>();
        let external_module_packages = workspace::apply_module_graph_evidence(
            &options.root,
            &mut source_role_context,
            changed_rust_paths.iter().map(|path| path.as_path()),
        );

        // #2970 slice C: in the modes whose selection narrows to changed
        // packages (Draft/Fast with unchanged tests), a behavior change in a
        // path dependency can surface in every crate that depends on it, so
        // the reverse path-dependency adjacency contributes the dependent
        // package roots to the scope decision. Expansion only ever adds
        // packages; every other selection contract (Instant changed-files-
        // only, Deep/Ready whole-workspace, include_unchanged_tests=false)
        // ignores the roots. The manifest scan runs only when package
        // narrowing can apply, so non-narrowing paths pay nothing. A
        // `limited`/`unavailable` graph is disclosed, never silently treated
        // as a complete reach.
        let mut scope_graph_limitation = None;
        let (dependent_package_roots, manifest_dir_prefixes) =
            if matches!(options.mode, AnalysisMode::Draft | AnalysisMode::Fast)
                && options.include_unchanged_tests
            {
                // A module an external crate root reaches (#4435) belongs to
                // the declaring package, whose tests must stay in scope.
                let changed_package_roots = changed_rust_paths
                    .iter()
                    .flat_map(|path| match external_module_packages.get(path) {
                        Some(prefixes) => prefixes.iter().cloned().collect::<Vec<_>>(),
                        None => workspace::package_root(path).into_iter().collect(),
                    })
                    .collect::<std::collections::BTreeSet<_>>();
                // Files the layout heuristics cannot place (custom Cargo
                // target paths, #3616 review) would previously drop out of
                // the seed set entirely; they go to the expansion for
                // attribution against the discovered manifest inventory.
                let unattributed_changed_files = changed_rust_paths
                    .iter()
                    .filter(|path| {
                        !external_module_packages.contains_key(*path)
                            && workspace::package_root(path).is_none()
                    })
                    .map(|path| workspace::normalize_path(path))
                    .collect::<std::collections::BTreeSet<_>>();
                if changed_package_roots.is_empty() && unattributed_changed_files.is_empty() {
                    (std::collections::BTreeSet::new(), Vec::new())
                } else {
                    let expansion = workspace::reverse_dependent_scope_expansion(
                        &options.root,
                        &changed_package_roots,
                        &unattributed_changed_files,
                    );
                    if let Some(disclosure) = expansion.scope_disclosure() {
                        eprintln!("{disclosure}");
                    }
                    // #10182: stderr is not a consumer; the report carries it.
                    scope_graph_limitation = expansion.scope_limitation()?;
                    let manifest_dir_prefixes = expansion.manifest_dir_prefixes().to_vec();
                    let mut dependent_package_roots = expansion.into_dependent_package_roots();
                    dependent_package_roots
                        .extend(external_module_packages.values().flatten().cloned());
                    (dependent_package_roots, manifest_dir_prefixes)
                }
            } else {
                (std::collections::BTreeSet::new(), Vec::new())
            };
        let mut index_files = workspace::select_rust_files_for_mode_with_dependent_packages(
            &analyzable_rust_files,
            &changed_rust_paths,
            options.mode,
            options.include_unchanged_tests,
            &dependent_package_roots,
            &manifest_dir_prefixes,
        );
        // #5320: when the whole reverse closure would exceed the index limit
        // (or the scope mode says so), dependent packages enter the index by
        // name, not whole. The changed packages stay whole; a dependent file
        // is admitted when it can change a whole-index scan (see
        // `dependent_scope`). A changed probe
        // file without a package prefix keeps the full selection: the
        // related-test package guard does not apply to it. A selection that
        // already spans the workspace keeps it too, so the
        // workspace-complete admits stay on.
        let mut rust_consumed_sources =
            crate::analysis::consumed_source::ConsumedRustSources::default();
        let mut dependent_scope = None;
        // #8547: the admission probe's core index, reused as the main
        // index below instead of building the same files a second time.
        let mut admission_core: Option<crate::analysis::facts::CachedRustIndex> = None;
        let mut withheld_macro_bindings = classify::WithheldMacroBindings::default();
        let scope_limit = diff_index_file_limit()?;
        let narrow_limit = diff_narrow_index_files(scope_limit)?;
        // Open saved Rust documents are index-only inputs. They do not seed
        // changed-file probes, package expansion, or findings. Admit only
        // discovered, analyzable files, then apply the ordinary index budget.
        let open_index_files = if options.open_rust_index_paths.is_empty() {
            BTreeSet::new()
        } else {
            tracked_open_rust_index_paths(options, &analyzable_rust_files, scope_limit)?
        };
        // With the open files the full selection can already span the
        // workspace, which turns on the workspace-complete admits.
        let dependent_selection = index_files.len();
        let full_selection = selection_with_open_files(&index_files, &open_index_files);
        // Parsed before any guard so an invalid override always names itself.
        let scope_mode = dependent_scope::DependentScopeMode::from_env()?;
        if !dependent_package_roots.is_empty()
            && full_selection < analyzable_rust_files.len()
            && scope_mode.narrows(full_selection, narrow_limit)
        {
            let seeded_changed_files = analyzable_changed_files
                .iter()
                .filter(|file| changed_rust_paths.contains(&file.path))
                .filter(|file| workspace::seeds_diff_probes(&file.path, &source_role_context))
                .collect::<Vec<_>>();
            if seeded_changed_files
                .iter()
                .all(|file| classify::package_prefix(&file.path).is_some())
            {
                let core_roots = external_module_packages
                    .values()
                    .flatten()
                    .cloned()
                    .collect::<BTreeSet<_>>();
                let core_files = workspace::select_rust_files_for_mode_with_dependent_packages(
                    &analyzable_rust_files,
                    &changed_rust_paths,
                    options.mode,
                    options.include_unchanged_tests,
                    &core_roots,
                    &manifest_dir_prefixes,
                );
                // Narrowing keeps the changed packages whole, so a core over
                // the hard limit is refused before its index is built.
                if core_files.len() > scope_limit {
                    return Err(diff_scope_oversized_error(core_files.len(), scope_limit));
                }
                if core_files.len() < index_files.len() {
                    let admission_started = std::time::Instant::now();
                    let (query, core_index) = dependent_scope::admission_query(
                        &options.root,
                        &core_files,
                        &seeded_changed_files,
                        &options.test_harnesses,
                        &mut rust_consumed_sources,
                    )?;
                    trace_latency_phase(
                        "diff_admission_query",
                        &format!("core_files_{}", core_files.len()),
                        admission_started.elapsed(),
                    );
                    admission_core = Some(core_index);
                    let admit_started = std::time::Instant::now();
                    let admission = dependent_scope::admit_dependents(
                        &options.root,
                        &analyzable_rust_files,
                        core_files,
                        &index_files,
                        &query,
                        &options.test_harnesses,
                        &mut rust_consumed_sources,
                    )?;
                    trace_latency_phase(
                        "diff_admit_dependents",
                        &format!("main_files_{}", admission.main_files.len()),
                        admit_started.elapsed(),
                    );
                    index_files = admission.main_files;
                    dependent_scope = admission.narrowed;
                    withheld_macro_bindings = admission.withheld_macro_bindings;
                }
            }
        }
        if !open_index_files.is_empty() {
            index_files.extend(open_index_files);
            index_files.sort();
            index_files.dedup();
        }
        // Fail closed before the working-set build that can exhaust a
        // constrained runner's memory (#1023): a too-large index is a named
        // limited state with a repair route, not an analysis result.
        if index_files.len() > scope_limit {
            return Err(diff_scope_oversized_error(index_files.len(), scope_limit));
        }
        crate::analysis::workspace_prep_progress::disclose_large_workspace_index(index_files.len());
        // Load files into memory and use the content-addressed per-file fact
        // cache. This avoids re-parsing unchanged files with ra_ap_syntax on
        // every ripr check / LSP save (#1912). The cache is keyed on a
        // content hash; unchanged files hit the cache and skip the parse.
        let loaded_files = index_files
            .iter()
            .map(|file| {
                // Cooperative cancellation (#1972): a superseded or
                // deadline-expired LSP refresh stops the load loop instead
                // of reading the whole working set. No-op without a token
                // (CLI path).
                cancellation::checkpoint()?;
                // Committed-history diffs read HEAD content for dirty
                // tracked files; a path with no content at HEAD is skipped.
                crate::analysis::committed_source::read_source_bytes(&options.root, file)
                    .map(|bytes| {
                        rust_consumed_sources.record(file, bytes.as_deref());
                        bytes.map(|bytes| (file.clone(), bytes))
                    })
                    .map_err(|err| {
                        format!(
                            "failed to read {}: {err}",
                            options.root.join(file).display()
                        )
                    })
            })
            .filter_map(Result::transpose)
            .collect::<Result<Vec<_>, String>>()?;
        // #6965: a file holding tests that no Cargo target's module tree
        // reaches is never compiled, so its tests are not evidence. Only a complete walk proves a file unreached (#4435);
        // anything less keeps the file.
        let unreached_started = std::time::Instant::now();
        let loaded_files = drop_unreached_test_files(
            &options.root,
            &source_role_context,
            &changed_rust_paths,
            &options.test_harnesses,
            loaded_files,
        );
        trace_latency_phase(
            "diff_drop_unreached_test_files",
            &format!("loaded_files_{}", loaded_files.len()),
            unreached_started.elapsed(),
        );
        // #19134: integration-test sources are read the way a plain
        // `cargo test` compiles them for a declared custom `cfg` nothing sets.
        let loaded_files = default_build_view::apply(&options.root, loaded_files);
        // #8547: when the dependent-scope admission probe already built
        // the changed packages' index, reuse it as the main index: only
        // the admitted extras (and any file whose bytes moved since the
        // probe read them) are parsed, through the same fact cache, and
        // post-processing runs once over the merged parsed index. Without an
        // admission probe the main build is the only build, as before.
        let main_index_started = std::time::Instant::now();
        let admission_reused = admission_core.is_some();
        let cached = match admission_core {
            Some(core) => rust_index::reuse_cached_index_in_run(
                core,
                &options.root,
                &loaded_files,
                &options.test_harnesses,
            )?,
            None => rust_index::build_analysis_index_from_loaded_files(
                &options.root,
                &loaded_files,
                &options.test_harnesses,
            )?,
        };
        trace_latency_phase(
            "diff_main_index",
            if admission_reused {
                "reused_admission_core"
            } else {
                "built"
            },
            main_index_started.elapsed(),
        );
        if let Some(hook) = on_workspace_index_ready {
            hook.emit_rust_workspace_index_ready_boundary();
        }
        rust_consumed_sources.file_fact_cache = Some(cached.file_fact_cache.clone());
        let mut index = cached.index;
        // #14700: within one `ripr check`, this index owns each limitation
        // family; a scoped inventory index built later stays silent.
        rust_index::eprint_index_limit_disclosures(&index);
        rust_index::apply_oracle_policy(&mut index, oracle_policy);
        // #13703: keep raw bytes only for files whose indexed text differs;
        // origin capture borrows the rest from the index.
        let loaded_files = origin_sources(loaded_files, &index);
        // #21287: a helper chain inside a package that is indexed whole does
        // not need the rest of the workspace, only its declared names.
        if index_files.len() != analyzable_rust_files.len()
            && unreadable_unchanged_paths.is_empty()
            && options.include_unchanged_tests
            && !matches!(options.mode, AnalysisMode::Instant)
        {
            let indexed: BTreeSet<&PathBuf> = index_files.iter().collect();
            index.package_scope = Some(std::sync::Arc::new(
                crate::analysis::facts::PackageScope::new(
                    &options.root,
                    analyzable_rust_files
                        .iter()
                        .filter(|file| !indexed.contains(file))
                        .cloned()
                        .collect(),
                ),
            ));
        }
        let property_macro_mentions =
            oracles::PropertyMacroMentionIndex::new(&index, &options.root);
        // #21997: code appended after an edited function can take that
        // function's unchanged end as its own in Git's diff. Every line-level
        // reader below sees the function's end as unchanged instead.
        let analyzable_changed_files =
            with_function_ends_realigned(&analyzable_changed_files, &index);
        // #8387: tests this diff adds or changes lead their relation tier.
        // Ranking only; nothing is admitted or lifted.
        let diff_touched = classify::DiffTouchedTests::from_changed_files(
            &analyzable_changed_files,
            index.tests().iter(),
        )
        .with_helpers(&analyzable_changed_files, index.functions().iter());
        let transitive_reach = classify::TransitiveReachIndex::new(&index);
        // #20854: what else the diff changes may be what a test expects.
        let moved_expectations = classify::MovedExpectations::new(
            crate::analysis::diff::moved_declarations::MovedDeclarations::read(
                &analyzable_changed_files,
                |file| {
                    rust_index::find_file_facts(&index, file)
                        .map(|facts| facts.data().source.to_string())
                },
            ),
        );
        // #9278: the scope's shared full-selection index and the lookups
        // derived from it, built once for every finding that searches it.
        let shared_reach_index: std::sync::OnceLock<std::sync::Arc<RustIndex>> =
            std::sync::OnceLock::new();
        let shared_reach_lookups: std::sync::OnceLock<(
            oracles::PropertyMacroMentionIndex<'_>,
            classify::TransitiveReachIndex<'_>,
        )> = std::sync::OnceLock::new();
        // #5464: two replaceable widened slots (same LRU capacity as dependent scope).
        let mut widened_0_files: Option<Vec<std::path::PathBuf>> = None;
        let mut widened_0_index: std::sync::OnceLock<std::sync::Arc<RustIndex>> =
            std::sync::OnceLock::new();
        let mut widened_0_lookups: std::sync::OnceLock<(
            oracles::PropertyMacroMentionIndex<'_>,
            classify::TransitiveReachIndex<'_>,
        )> = std::sync::OnceLock::new();
        let mut widened_1_files: Option<Vec<std::path::PathBuf>> = None;
        let mut widened_1_index: std::sync::OnceLock<std::sync::Arc<RustIndex>> =
            std::sync::OnceLock::new();
        let mut widened_1_lookups: std::sync::OnceLock<(
            oracles::PropertyMacroMentionIndex<'_>,
            classify::TransitiveReachIndex<'_>,
        )> = std::sync::OnceLock::new();
        let mut widened_slot_use_order: Vec<u8> = Vec::new();

        let rust_changed_for_presence = analyzable_changed_files
            .iter()
            .filter(|file| self.accepts_path(&file.path))
            .filter(|file| {
                partial_scope
                    .as_ref()
                    .is_none_or(|scope| scope.selects(&file.path))
            })
            // #17008: the shared absent set is keyed by lossy text, so a raw
            // non-UTF-8 name there would collide with a UTF-8 sibling spelled
            // with a literal U+FFFD and withhold that sibling's probes. Raw
            // names are refused before seeding anyway; their absence is
            // decided by raw identity below.
            .filter(|file| file.path.to_str().is_some())
            .map(|file| file.path.as_path());
        let absent_changed_files = workspace::changed_source_files_absent_from_worktree(
            &options.root,
            rust_changed_for_presence,
        );
        let absent_changed_set = absent_changed_files
            .iter()
            .map(|path| workspace::normalize_path(path))
            .collect::<BTreeSet<_>>();

        let mut findings = Vec::new();
        let value_origins = std::sync::Mutex::new(crate::value_origins::ValueOrigins::default());
        let mut parser_spans = BTreeMap::new();
        let mut changed_rust_files = 0usize;
        let mut candidate_lines = BTreeSet::new();

        // #2971: The cross-crate calls_owner bypass in find_related_tests
        // requires a workspace-complete function index. In Instant/Draft/Fast
        // mode, index.functions() is scoped to changed files or changed packages,
        // so a same-named function in an unchanged file would be absent from
        // the uniqueness count — fail-closed by treating the index as
        // incomplete for those modes.
        //
        // The mode alone does not decide this. `select_rust_files_for_mode`
        // returns the changed files only whenever `include_unchanged_tests` is
        // false, including under Deep and Ready, so keying on the mode would
        // still mark a changed-files-only index complete. Ask the selection
        // that actually built the index instead: it is a deduplicated subset
        // of `analyzable_rust_files`, so an equal length means nothing was
        // dropped. Any narrower selection leaves the index partial.
        //
        // #2970 slice C: path-dependency scope expansion folds into the same
        // derivation without special-casing. When the dependent roots happen
        // to cover every analyzable file, the equality genuinely holds and
        // the index really does span the workspace; when an unrelated crate
        // stays out, the index stays partial and the bypass stays off.
        let workspace_index_complete = workspace_index_spans_workspace(
            index_files.len(),
            analyzable_rust_files.len(),
            !unreadable_unchanged_paths.is_empty(),
        );
        // A runnable test can be missing from the index when a harness or cfg
        // is unsupported. Offer a first test only when the files themselves
        // also give no reason to look for an existing one.
        let first_rust_test = workspace_index_complete
            && index.tests().is_empty()
            && options.test_harnesses.is_empty()
            && discovered_rust_file_count == analyzable_rust_files.len()
            && index.non_utf8_sources.is_empty()
            && index.include_limitations.is_empty()
            && analyzable_rust_files.iter().all(|path| {
                workspace::seeds_repo_seams(path, &source_role_context)
                    && !rust_index::path_may_hold_unindexed_rust_tests(path)
                    && index.files().get(path).is_some_and(|file| {
                        !file.used_lexical_fallback
                            && file.unresolved_property_macros.is_empty()
                            && !rust_index::mentions_rust_test_marker(&file.source)
                    })
            });
        // #20826: a test in a package this run did not read may reach the
        // change, so neither an absence of tests nor a new one comes first.
        let packages_unread = workspace::enclosing_workspace(&options.root).is_some();
        let index_file_set: std::collections::BTreeSet<&PathBuf> = index_files.iter().collect();
        // #5316: instant (and any run with unchanged tests excluded) must not
        // emit definite `no_static_path` without searching omitted test files.
        // Name-admitted dependents are handled separately after widening.
        let partial_index_from_selection =
            matches!(options.mode, AnalysisMode::Instant) || !options.include_unchanged_tests;
        let unindexed_test_reach_possible =
            dependent_scope.is_none() && partial_index_from_selection && !workspace_index_complete;
        // An unchanged source file with an inline `#[cfg(test)]` module is the
        // common Rust layout, so names alone cannot decide. Unindexed files
        // are read for test attributes only when a finding would otherwise
        // read a definite no-path. A default example or bench root whose
        // tests `cargo test` never runs is no such file (#14972, #15262).
        let mut unindexed_tests_present: Option<bool> = None;
        let partial_index_reach_scope_note =
            partial_index_reach_scope_note(options.mode, options.include_unchanged_tests);

        // #2972: one path-dependency edge context per classification pass,
        // consumed by the cross-crate owner-call admit in
        // `find_related_tests`. Only a whole-workspace index can admit (the
        // same precondition as the #2971 uniqueness bypass), so narrower
        // passes skip the manifest scan entirely.
        //
        // #6617: a package-narrowed index that took in dependent packages
        // can still hold a dependent crate's test of an inherent owner, and
        // the inherent type-path admit needs only the owner's whole package
        // indexed. The context then names the packages the index left
        // partial; every other admit still requires the complete index.
        let dependency_context_applies =
            workspace_index_complete || !dependent_package_roots.is_empty();
        let (manifest_dir_prefixes, dependency_adjacency) = if dependency_context_applies {
            let manifest_dir_prefixes =
                crate::analysis::seam_cache::workspace_manifest_dir_prefixes(&options.root);
            let dependency_adjacency = workspace::PathDependencyAdjacency::build(
                &crate::analysis::seam_cache::path_dependencies::workspace_graph_provenance(
                    &options.root,
                ),
            );
            (manifest_dir_prefixes, Some(dependency_adjacency))
        } else {
            (Vec::new(), None)
        };
        let unindexed_manifests = if workspace_index_complete || dependency_adjacency.is_none() {
            BTreeSet::new()
        } else {
            classify::manifests_with_unindexed_files(
                &manifest_dir_prefixes,
                &analyzable_rust_files,
                &index_files,
            )
        };
        let scip_bindings = match (&options.scip_index_path, &options.scip_manifest_path) {
            (Some(index_path), Some(manifest_path)) => Some(std::sync::Arc::new(
                crate::analysis::scip::ScipReferenceBindings::from_admitted_index(
                    &options.root,
                    index_path,
                    manifest_path,
                    &rust_consumed_sources,
                    index
                        .files()
                        .iter()
                        .map(|(path, facts)| (path.as_path(), facts.data().source.as_ref())),
                )
                .map_err(|error| format!("scip reference bindings: {}", error.reason()))?,
            )),
            (None, None) => None,
            _ => {
                return Err(
                    "scip index and manifest must be supplied together for semantic references; pass both paths or neither"
                        .into(),
                );
            }
        };
        let dependency_edges =
            dependency_adjacency
                .as_ref()
                .map(|adjacency| classify::DependencyEdgeContext {
                    test_host_manifests: Default::default(),
                    functions_by_name: Default::default(),
                    adjacency,
                    manifest_dir_prefixes: &manifest_dir_prefixes,
                    index: &index,
                    unindexed_manifests: &unindexed_manifests,
                    root: &options.root,
                    scip_bindings: scip_bindings.as_deref(),
                });

        // #4722: a changed file the reference parser refused was indexed
        // through lexical fallback, which loses its probe shapes and its own
        // tests. The findings it still yields are not a complete analysis of
        // that file, so the run discloses a typed producer limitation instead
        // of presenting the degraded result as complete.
        let mut limitations = lexical_fallback_limitations(
            &index,
            analyzable_changed_files
                .iter()
                .filter(|file| self.accepts_path(&file.path))
                .filter(|file| {
                    partial_scope
                        .as_ref()
                        .is_none_or(|scope| scope.selects(&file.path))
                })
                .map(|file| file.path.as_path()),
        )?;
        // #9308: a file outside the diff that a parse budget declined also
        // loses its probe shapes and its tests, so the related-test search for
        // the changed code can miss evidence there. One aggregate limitation
        // keeps the run from reading complete by omission.
        limitations.extend(scope_graph_limitation);
        limitations.extend(declined_unchanged_file_limitation(
            &index,
            analyzable_changed_files
                .iter()
                .map(|file| file.path.as_path()),
        )?);

        // Files whose probes became findings: only their evidence can be
        // missing a related test, so only they earn an unresolved-route
        // limitation.
        let mut files_with_findings = std::collections::BTreeSet::new();
        let mut seeded_probes = Vec::new();
        // Index of each seeded probe's changed file in `analyzable_changed_files`.
        let mut seeded_file_indices: Vec<usize> = Vec::new();
        let mut verification_only_files: Vec<(String, usize)> = Vec::new();
        // #18038: changed files that seed no probe because of their source
        // role (tests, benches, examples, loose files outside `src`), and
        // whether any other changed file was in scope (seeded, orphaned,
        // absent or unnameable). When every changed file is evidence by role,
        // the run names them instead of reading "no changed behavior" with no
        // reason.
        let mut evidence_only_files: Vec<(String, EvidenceOnlyRole)> = Vec::new();
        // A bounded partition left changed files out, and a generated file is
        // skipped before this loop: either way a changed Rust file is not
        // seen here, so "every changed file is evidence" cannot be claimed.
        let mut any_non_evidence_file = partial_scope.is_some()
            || changed_files.iter().any(|file| {
                self.accepts_path(&file.path) && generated_sources.contains(&file.path)
            });
        let mut panicked_files: BTreeSet<PathBuf> = BTreeSet::new();
        let in_scope = |file: &ChangedFile| {
            self.accepts_path(&file.path)
                && partial_scope
                    .as_ref()
                    .is_none_or(|scope| scope.selects(&file.path))
        };
        // Reading a changed file's two sides costs the same whatever the
        // other files hold, so a diff over several files reads them on every
        // core first (#11613). The loop below still decides what each file
        // reports, in diff order, and reads any file this skipped itself.
        let seeding: Vec<usize> = analyzable_changed_files
            .iter()
            .enumerate()
            .filter(|(_, changed)| {
                in_scope(changed)
                    && !non_utf8_changed_rust_paths.contains(&changed.path)
                    && !absent_changed_set.contains(&workspace::normalize_path(&changed.path))
                    && workspace::seeds_diff_probes(&changed.path, &source_role_context)
            })
            .map(|(changed_index, _)| changed_index)
            .collect();
        let mut read_ahead = files_read_ahead(&seeding, |changed_index| {
            analysis_probes::probes_for_file_with_relations(
                &options.root,
                &analyzable_changed_files[changed_index],
                &index,
                &options.test_harnesses,
            )
        });
        for (changed_index, changed) in analyzable_changed_files
            .iter()
            .enumerate()
            .filter(|(_, file)| in_scope(file))
        {
            changed_rust_files += 1;
            // Producer-owned source role (#3283): production subjects and
            // opted-in production-like targets seed diff probes; Cargo
            // benches, examples, integration tests, and confirmed
            // test-target files stay indexed evidence without
            // harness-plumbing obligations. Changed automation (`xtask/`)
            // and Cargo build scripts (`build.rs`) are reviewed behavior
            // and seed too. `seeds_diff_probes` is shared with
            // the LSP scope partition so the editor keeps what this loop
            // reports.
            if non_utf8_changed_rust_paths.contains(&changed.path) {
                any_non_evidence_file = true;
                continue;
            }
            // #4586: a changed file the working tree does not contain has no
            // owner in the disk-built index. Building a probe from the diff
            // text alone yields a false `no_static_path`.
            let absent = absent_changed_set.contains(&workspace::normalize_path(&changed.path));
            if !workspace::seeds_diff_probes(&changed.path, &source_role_context) {
                // An orphan the layout would seed keeps its own incomplete
                // `language_scope_unsupported` record, and an absent file its
                // absent-file record; neither is evidence by role.
                let orphan = layout_seeded_rust_paths.contains(&changed.path)
                    && source_role_context
                        .module_graph_orphans
                        .contains(&changed.path);
                if orphan || absent {
                    any_non_evidence_file = true;
                } else {
                    evidence_only_files.push((
                        changed.path.to_string_lossy().replace('\\', "/"),
                        EvidenceOnlyRole::File(workspace::classify_with(
                            &changed.path,
                            &source_role_context,
                        )),
                    ));
                }
                continue;
            }
            if absent {
                any_non_evidence_file = true;
                continue;
            }
            // RIPR-SPEC-0367: lines changed inside a proof harness seed no
            // production probe; the run names them instead of reading clean.
            limitations.extend(proof_harness::edit_limitations(
                std::iter::once(changed),
                &index,
            )?);
            // Cooperative cancellation (#1972): check once per changed file
            // and once per probe so a superseded or deadline-expired refresh
            // exits the classify loop promptly.
            cancellation::checkpoint()?;
            // RIPR-SPEC-0368: contract attributes and ghost/proof text seed no
            // probe; count them so the run discloses them instead of reading
            // as "no behavior changed".
            let verification_lines =
                analysis_probes::changed_verification_only_lines(&index, changed);
            if verification_lines > 0 {
                verification_only_files.push((
                    changed.path.to_string_lossy().replace('\\', "/"),
                    verification_lines,
                ));
            }
            // #21700: an edited attribute seeds no probe; name it rather
            // than read the run as having nothing to check.
            let attributes = attribute_edit_limitation(&index, changed)?;
            if attributes.is_some() {
                any_non_evidence_file = true;
                limitations.extend(attributes);
            }
            if single_file_patch
                && classify::reversed_integer_guard(&options.root, changed, &index).is_some()
            {
                any_non_evidence_file = true;
                continue;
            }
            let probes = read_ahead.remove(&changed_index).unwrap_or_else(|| {
                analysis_probes::probes_for_file_with_relations(
                    &options.root,
                    changed,
                    &index,
                    &options.test_harnesses,
                )
            });
            if !probes.is_empty() {
                files_with_findings.insert(changed.path.clone());
            }
            // #18055: a production file whose changed lines all sit in inline
            // test code (`#[cfg(test)]` modules, `#[test]` fns) seeds nothing
            // for the same reason a test file does; name it beside them.
            match (probes.is_empty() && verification_lines == 0)
                .then(|| analysis_probes::changed_lines_only_in_test_code(&index, changed))
                .flatten()
            {
                Some(lines) => evidence_only_files.push((
                    changed.path.to_string_lossy().replace('\\', "/"),
                    EvidenceOnlyRole::InlineTestLines(lines),
                )),
                None => any_non_evidence_file = true,
            }
            for seeded in probes {
                seeded.record_span(&mut parser_spans);
                candidate_lines.insert((
                    seeded.probe.location.file.clone(),
                    seeded.probe.location.line,
                ));
                cancellation::checkpoint()?;
                seeded_probes.push((changed, seeded));
                seeded_file_indices.push(changed_index);
            }
        }

        limitations.extend(verification_only_limitation(&verification_only_files)?);
        if !any_non_evidence_file {
            limitations.extend(evidence_only_limitation(&evidence_only_files)?);
        }

        // Classifying a probe reads the immutable index and the run-shared
        // candidate index, whose memos are thread-safe and pure in their keys
        // (#8756), so the probes of every changed file are classified on the
        // rayon pool. The order-dependent steps below (reach widening,
        // limits, retention) then run serially in the original probe order.
        // Workers inherit this thread's cancellation token and
        // committed-source overlay; a cancelled worker drops its probe and the
        // checkpoint after the pass discards the partial result.
        let classified: Vec<ClassifiedProbe> = if seeded_probes.is_empty() {
            Vec::new()
        } else {
            // #15037: a scoped index leaves package files out, and a gated
            // re-export in one of them can swap the owner a test reaches.
            let omitted_gates = crate::analysis::diff::OmittedGateSources::read(
                &options.root,
                &index_files,
                &analyzable_rust_files,
                &mut rust_consumed_sources,
            )?;
            let related_test_candidate_index = classify::RelatedTestCandidateIndex::new(&index)
                .with_analysis_root(&options.root)
                .with_withheld_macro_bindings(std::mem::take(&mut withheld_macro_bindings))
                .with_moved_expectations(moved_expectations.clone())
                .with_diff_touched(diff_touched.clone())
                .with_changed_files(classify::ChangedRustFiles::from_changed_files(
                    changed_files,
                ))
                // #18826: every changed file, for the Display rendering gate.
                // `None` when the pipeline set a section aside before this
                // adapter ran: its per-file counts would read that file as
                // unchanged.
                .with_changed_line_counts(
                    diff_coverage
                        .whole
                        .then(|| classify::ChangedLineCounts::from_changed_files(changed_files)),
                )
                // #21350: generated files too; a re-export may stand in one.
                .with_edited_files(classify::EditedFiles::from_changed_files(
                    changed_files,
                    diff_coverage.every_source_edit,
                    &diff_coverage.renames,
                ))
                .with_changed_consts(
                    classify::ChangedConsts::from_changed_files(&analyzable_changed_files)
                        .with_old_build(
                            &options.root,
                            every_changed_file,
                            deleted_paths,
                            &diff_coverage.renames,
                        ),
                )
                // #14852: every changed file, generated ones included, since
                // a removed binding anywhere may have rebound `vec`.
                .with_base_may_rebind_trusted_macros(classify::base_side_may_rebind_trusted_macros(
                    changed_files,
                    &index,
                ))
                // #14852: every `mod` declaration the index holds, and every
                // changed file's declarations on both sides, for the shared
                // base-owner identity. #14952: also every file that may hold
                // a gated `use`, an `include!` or a module-emitting macro.
                .with_module_declarations(
                    crate::analysis::diff::ModuleDeclarations::read_with_omitted_stored(
                        index
                            .files()
                            .iter()
                            .filter(|(_, facts)| {
                                // The facts list every parsed declaration; the
                                // lexical test keeps a file the index could not
                                // parse, which then reads as unreadable. A gate
                                // outside a declaration has its own lexical
                                // superset, owned beside the scanner.
                                !facts.module_declarations.is_empty()
                                || crate::analysis::diff::may_declare_module(&facts.source)
                                || crate::analysis::diff::ModuleDeclarations::may_hold_outside_gate(
                                    &facts.source,
                                )
                            })
                            .map(|(path, facts)| (path.as_path(), facts.data().source.as_ref())),
                        changed_files.iter().map(|changed| {
                            (
                                changed,
                                crate::analysis::rust_index::find_file_facts(&index, &changed.path)
                                    .map(|facts| facts.data().source.as_ref()),
                            )
                        }),
                        &omitted_gates,
                        &options.root,
                    )
                    .with_renames(&diff_coverage.renames, |path| {
                        crate::analysis::rust_index::find_file_facts(&index, path)
                            .map(|facts| facts.data().source.clone())
                    }),
                );
            let token = cancellation::current_token();
            let overlay = committed_source::current_overlay();
            let cache_base_answers = crate::analysis::seam_cache::current_cache_base_answer_scope();
            let graph_counter = classify::InheritedGraphCounter::capture();
            let classify_one = |(changed, seeded): &(
                &ChangedFile,
                crate::analysis::probes::SeededProbe,
            )| {
                cancellation::with_optional_token(token.as_ref(), || {
                    committed_source::with_overlay(overlay.clone(), || {
                        graph_counter.run(|| {
                                if cancellation::checkpoint().is_err() {
                                    return ClassifiedProbe::Dropped;
                                }
                                // #11116: one probe's internal failure must not
                                // unwind the pool and abort every other file's
                                // result. The payload is not kept in findings: it can
                                // quote repository text. A panic hook may
                                // still report it separately.
                                let contained =
                                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                        #[cfg(test)]
                                        injected_classify_panic::fire(
                                            &options.root,
                                            &seeded.probe.location.file,
                                        );
                                        let (finding, pre_cap_syntax_only) =
                                            classifier::classify_probe_with_candidate_index_and_origins_with_direct_rows(
                                                &seeded.probe,
                                                &index,
                                                workspace_index_complete,
                                                dependency_edges.as_ref(),
                                                &related_test_candidate_index,
                                                &transitive_reach,
                                                seeded.propagation_origin.as_ref(),
                                                Some(&value_origins),
                                                scip_bindings.as_deref(),
                                                &options.root,
                                                seeded.whole_function_arm,
                                                Some(changed),
                                            );
                                        // Carry the primary index's answer through widening.
                                        // An admitted witness takes precedence (#10127).
                                        let missing_entry = !workspace_index_complete
                                            && classifier::unrevealed_without_indexed_entry(
                                                &finding, &index, &related_test_candidate_index,
                                            );
                                        (finding, pre_cap_syntax_only, missing_entry)
                                    }));
                                match contained {
                                    Ok(reading) => ClassifiedProbe::Classified(Box::new(reading)),
                                    Err(_payload) => ClassifiedProbe::Panicked,
                                }
                            })
                    })
                })
            };
            // Classification recurses over source nesting, so it runs on a
            // pool with the stack the `--budget` analysis thread gets, not
            // the 2 MiB default of the global pool's workers. If the pool
            // cannot be built, the probes run in line on this thread.
            let builder = rayon::ThreadPoolBuilder::new()
                .stack_size(CLASSIFY_WORKER_STACK_BYTES)
                .thread_name(|worker| format!("ripr-classify-{worker}"));
            #[cfg(test)]
            let builder = match CLASSIFY_THREADS_FOR_TEST.with(std::cell::Cell::get) {
                // No system hands a thread this much stack.
                Some(0) => builder.stack_size(1 << (usize::BITS - 2)),
                Some(threads) => builder.num_threads(threads),
                None => builder,
            };
            // Each worker keeps one syntax memo for the whole pass. rayon
            // starts `map_init` afresh for every split of the probe list, so
            // a scope entered there alone forgets each file's products
            // between splits and parses them again (#19968).
            let worker = |thread: rayon::ThreadBuilder| {
                let _run_memo = crate::analysis::syntax::run_memo::enter();
                crate::analysis::seam_cache::with_cache_base_answer_scope(
                    &cache_base_answers,
                    || thread.run(),
                );
            };
            let classified = builder.build_scoped(worker, |pool| {
                pool.install(|| {
                    // #9211: the first probe to need the workspace macro-site
                    // scan would run it in line on one worker while the rest
                    // sleep on the memo lock. Pay it here, before any probe
                    // is queued, so it fans out over this pool.
                    let primed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        cancellation::with_optional_token(token.as_ref(), || {
                            committed_source::with_overlay(overlay.clone(), || {
                                #[cfg(test)]
                                injected_classify_panic::fire(&options.root, &options.root);
                                related_test_candidate_index.prime_workspace_macro_scan(&index);
                                // The call-identity shape scan has the same
                                // shape: one worker scans, the rest wait. A
                                // run cancelled by now drops every probe, so
                                // it skips the scan.
                                if !seeded_probes.is_empty() && cancellation::checkpoint().is_ok() {
                                    classify::prime_call_identity_shapes(&index);
                                    // #21592: so do the assertion-macro
                                    // rebound scans every probe asks first.
                                    classify::prime_rebound_scans(&index);
                                    related_test_candidate_index
                                        .changed_consts()
                                        .prime_old_build(&index);
                                }
                            });
                        });
                    }));
                    if primed.is_err() {
                        // The shared scan may have left its memo incomplete or
                        // poisoned. Do not classify against it: every queued
                        // probe depends on the same workspace scan.
                        seeded_probes
                            .iter()
                            .map(|_| ClassifiedProbe::Panicked)
                            .collect()
                    } else {
                        probe_tasks::classify_each(&seeded_probes, classify_one)
                    }
                })
            });
            match classified {
                Ok(classified) => classified,
                Err(_) => {
                    let _run_memo = crate::analysis::syntax::run_memo::enter();
                    // The other scans above run when a probe first asks. This
                    // one does not, and answers no until it has run.
                    let primed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        #[cfg(test)]
                        injected_classify_panic::fire(&options.root, &options.root);
                        if !seeded_probes.is_empty() && cancellation::checkpoint().is_ok() {
                            related_test_candidate_index
                                .changed_consts()
                                .prime_old_build(&index);
                        }
                    }));
                    if primed.is_err() {
                        // As in the pool: every probe depends on this scan.
                        seeded_probes
                            .iter()
                            .map(|_| ClassifiedProbe::Panicked)
                            .collect()
                    } else {
                        seeded_probes.iter().map(classify_one).collect()
                    }
                }
            }
        };
        cancellation::checkpoint()?;

        {
            // #18014: identical-text removed lines of one run are named by
            // probe order, per file/family/coordinate/text group. This relies
            // on the seeder emitting at most one probe per removed line per
            // family, so a group's probe count equals its identical-line
            // count exactly when position determines the pairing; otherwise
            // `resolve_probe_base_line` withholds `base_line`.
            let mut twin_totals: BTreeMap<(usize, String, usize, String), usize> = BTreeMap::new();
            let twin_key = |file_index: usize, seeded: &analysis_probes::SeededProbe| {
                let probe = &seeded.probe;
                match (&probe.after, &probe.before) {
                    (None, Some(before)) => Some((
                        file_index,
                        probe.family.as_str().to_string(),
                        probe.location.line,
                        before.trim().to_string(),
                    )),
                    _ => None,
                }
            };
            for (file_index, (_, seeded)) in seeded_file_indices.iter().zip(&seeded_probes) {
                if let Some(key) = twin_key(*file_index, seeded) {
                    *twin_totals.entry(key).or_default() += 1;
                }
            }
            let mut twin_ranks: BTreeMap<(usize, String, usize, String), usize> = BTreeMap::new();
            let positions: Vec<(usize, usize)> = seeded_file_indices
                .iter()
                .zip(&seeded_probes)
                .map(
                    |(file_index, (_, seeded))| match twin_key(*file_index, seeded) {
                        Some(key) => {
                            let total = twin_totals.get(&key).copied().unwrap_or(1);
                            let rank = twin_ranks.entry(key).or_default();
                            let at = *rank;
                            *rank += 1;
                            (at, total)
                        }
                        None => (0, 1),
                    },
                )
                .collect();
            for (((changed, seeded), classified), (rank, twins)) in
                seeded_probes.into_iter().zip(classified).zip(positions)
            {
                let (mut finding, pre_cap_syntax_only, missing_entry) = match classified {
                    ClassifiedProbe::Classified(finding) => *finding,
                    ClassifiedProbe::Dropped => {
                        // A worker only drops its probe when the run was
                        // cancelled, which the checkpoint above has reported.
                        cancellation::checkpoint()?;
                        continue;
                    }
                    ClassifiedProbe::Panicked => {
                        // #11116: fail closed. The probe keeps a
                        // `static_unknown` stand-in with no gap, no related
                        // test and no repair signal, and none of the
                        // reach/limit shaping below runs on it, so it can
                        // never be promoted to `exposed` or actionable.
                        let mut finding =
                            classifier::classification_incomplete_finding(&seeded.probe);
                        finding.language = Some(LanguageId::Rust);
                        finding.source_currentness =
                            analysis_probes::resolve_probe_source_currentness(
                                changed,
                                &seeded.probe,
                            );
                        finding.base_line = analysis_probes::resolve_probe_base_line(
                            changed,
                            &seeded.probe,
                            rank,
                            twins,
                        );
                        panicked_files.insert(changed.path.clone());
                        findings.push(finding);
                        continue;
                    }
                };
                let probe = seeded.probe;
                let binding_relation = seeded.binding_relation;
                let binding_return = seeded.binding_return;
                let enclosing_unsafe_obligation = seeded.enclosing_unsafe_obligation;
                finding.language = Some(LanguageId::Rust);
                // Producer-owned source currentness (#3280): resolved from the diff
                // evidence that seeded the probe, before any limitation shaping.
                finding.source_currentness =
                    analysis_probes::resolve_probe_source_currentness(changed, &probe);
                // #15335: the old-file line of a removed line, read from the diff.
                finding.base_line =
                    analysis_probes::resolve_probe_base_line(changed, &probe, rank, twins);
                // `language_status` is omitted for Rust per RIPR-SPEC-0026.
                // RIPR-SPEC-0114: when the direct-call classifier finds no related
                // test (no_static_path + empty related_tests), run the bounded
                // transitive-reach walk. If a candidate path is found, name the
                // limitation without promoting the classification.
                // RIPR-SPEC-0115: the walk returns the witnessing test so the
                // limitation can name something concrete to open (file:line +
                // entry symbol). The witness is NOT added to related_tests.
                // RIPR-SPEC-0117: when no lexical transitive path is available,
                // name a macro-reach limitation only when a same-repo macro
                // definition lexically mentions the changed owner.
                // #5320: with dependent files withheld, the witnesses search
                // the owner's caller closure, widened on demand. #7071: the
                // same search runs for a proximity-only weakly_exposed
                // finding. #7542 also widens for an admitted weak direct
                // discriminator before searching only its macro witness.
                let mut depth_limited = false;
                let reach = match dependent_scope.as_mut() {
                    Some(scope) if needs_dependent_reach_search(&finding) => {
                        match owner_name_from_id(&probe.owner, &probe.location.file) {
                            Some(owner) => {
                                let reach =
                                    scope.reach_index(&owner, &index, narrow_limit, scope_limit)?;
                                depth_limited = scope.depth_limited(&owner);
                                reach
                            }
                            None => dependent_scope::ReachIndex::Main,
                        }
                    }
                    _ => dependent_scope::ReachIndex::Main,
                };
                // A lexical fixed point can miss an alias. If the full
                // selection was over budget, withhold a bare negative while
                // files remain outside the search. A widened index uses the
                // original dependent selection, without extra open documents.
                let omitted_dependents = dependent_scope.is_some()
                    && (depth_limited
                        || (full_selection > narrow_limit && needs_no_static_path_limit(&finding)))
                    && match &reach {
                        dependent_scope::ReachIndex::Main => index_files.len() < full_selection,
                        dependent_scope::ReachIndex::Widened { files, .. } => {
                            files.len() < dependent_selection
                        }
                        _ => false,
                    };
                let mut stopped_no_path = false;
                let mut stopped_proximity = None;
                match reach {
                    dependent_scope::ReachIndex::Main => apply_rust_no_static_path_limit(
                        &mut finding,
                        &probe,
                        &index,
                        &property_macro_mentions,
                        &transitive_reach,
                        dependency_edges.as_ref(),
                    ),
                    dependent_scope::ReachIndex::Shared => {
                        if let Some(shared) = dependent_scope
                            .as_ref()
                            .and_then(dependent_scope::NarrowedScope::shared_reach)
                        {
                            widened_0_files = None;
                            widened_0_index = std::sync::OnceLock::new();
                            widened_0_lookups = std::sync::OnceLock::new();
                            widened_1_files = None;
                            widened_1_index = std::sync::OnceLock::new();
                            widened_1_lookups = std::sync::OnceLock::new();
                            widened_slot_use_order.clear();
                            let shared = shared_reach_index.get_or_init(|| shared);
                            let (mentions, reach) = shared_reach_lookups.get_or_init(|| {
                                (
                                    oracles::PropertyMacroMentionIndex::new(shared, &options.root),
                                    classify::TransitiveReachIndex::new(shared),
                                )
                            });
                            apply_rust_no_static_path_limit(
                                &mut finding,
                                &probe,
                                shared,
                                mentions,
                                reach,
                                dependency_edges.as_ref(),
                            );
                        } else {
                            return Err(CoreError::message(
                                "shared reach index reported but not held",
                            ));
                        }
                    }
                    dependent_scope::ReachIndex::Widened { index, files } => {
                        let slot = if widened_0_files.as_deref() == Some(files.as_slice()) {
                            0u8
                        } else if widened_1_files.as_deref() == Some(files.as_slice()) {
                            1
                        } else if widened_0_files.is_none() {
                            0
                        } else if widened_1_files.is_none() {
                            1
                        } else {
                            widened_slot_use_order.first().copied().unwrap_or(0)
                        };
                        if widened_0_files.is_some()
                            && widened_1_files.is_some()
                            && widened_0_files.as_deref() != Some(files.as_slice())
                            && widened_1_files.as_deref() != Some(files.as_slice())
                        {
                            if slot == 0 {
                                widened_0_files = None;
                                widened_0_index = std::sync::OnceLock::new();
                                widened_0_lookups = std::sync::OnceLock::new();
                            } else {
                                widened_1_files = None;
                                widened_1_index = std::sync::OnceLock::new();
                                widened_1_lookups = std::sync::OnceLock::new();
                            }
                            widened_slot_use_order.retain(|held| *held != slot);
                        }
                        if slot == 0 {
                            if widened_0_files.is_none() {
                                widened_0_files = Some(files);
                            }
                            let held = widened_0_index.get_or_init(|| index);
                            let (mentions, reach) = widened_0_lookups.get_or_init(|| {
                                (
                                    oracles::PropertyMacroMentionIndex::new(held, &options.root),
                                    classify::TransitiveReachIndex::new(held),
                                )
                            });
                            widened_slot_use_order.retain(|held| *held != slot);
                            widened_slot_use_order.push(slot);
                            apply_rust_no_static_path_limit(
                                &mut finding,
                                &probe,
                                held,
                                mentions,
                                reach,
                                dependency_edges.as_ref(),
                            );
                        } else {
                            if widened_1_files.is_none() {
                                widened_1_files = Some(files);
                            }
                            let held = widened_1_index.get_or_init(|| index);
                            let (mentions, reach) = widened_1_lookups.get_or_init(|| {
                                (
                                    oracles::PropertyMacroMentionIndex::new(held, &options.root),
                                    classify::TransitiveReachIndex::new(held),
                                )
                            });
                            widened_slot_use_order.retain(|held| *held != slot);
                            widened_slot_use_order.push(slot);
                            apply_rust_no_static_path_limit(
                                &mut finding,
                                &probe,
                                held,
                                mentions,
                                reach,
                                dependency_edges.as_ref(),
                            );
                        }
                    }
                    dependent_scope::ReachIndex::OverLimit { files, limit } => {
                        // A witness the main index proves is a searched
                        // result; only an owner it leaves unresolved reads
                        // as unsearched.
                        apply_rust_no_static_path_limit(
                            &mut finding,
                            &probe,
                            &index,
                            &property_macro_mentions,
                            &transitive_reach,
                            dependency_edges.as_ref(),
                        );
                        if needs_dependent_reach_search(&finding) {
                            if needs_proximity_reach_limit(&finding) {
                                // An indexed test can still supply an assertion
                                // macro site. Let the oracle pass name it first.
                                stopped_proximity = Some((files, limit));
                            } else {
                                stopped_no_path = finding.class == ExposureClass::NoStaticPath;
                                record_dependent_search_limit(&mut finding, &probe, files, limit);
                            }
                        }
                    }
                }
                // #8999: after the witness searches, so a concrete pointer
                // they found stays; proc-macro `no_static_path` is unknown.
                classifier::withhold_proc_macro_no_path_as_unknown(&mut finding, &index);
                if stopped_no_path && finding.class == ExposureClass::NoStaticPath {
                    classifier::withhold_unsearched_reach(&mut finding, OMITTED_DEPENDENT_REACH);
                }
                let budget_note;
                let scope_note = if omitted_dependents && depth_limited {
                    "the bounded caller search reached its depth limit with dependent files outside the index"
                } else if omitted_dependents {
                    budget_note = format!(
                        "the full selection of {full_selection} Rust files exceeded the {narrow_limit}-file narrowing threshold and some dependent files were not searched"
                    );
                    &budget_note
                } else {
                    partial_index_reach_scope_note
                };
                // Even an indexed test may call through unindexed production
                // files. Only look for omitted tests when none was indexed.
                if (unindexed_test_reach_possible || omitted_dependents)
                    && needs_no_static_path_limit(&finding)
                    && (omitted_dependents
                        || !index.tests().is_empty()
                        || *unindexed_tests_present.get_or_insert_with(|| {
                            let holders: Vec<&PathBuf> = analyzable_rust_files
                                .iter()
                                .filter(|path| !index_file_set.contains(path))
                                .filter(|path| {
                                    rust_index::unindexed_file_may_hold_rust_tests(
                                        &options.root,
                                        path,
                                    )
                                })
                                .collect();
                            let skipped =
                                crate::analysis::facts::unindexed_files_in_skipped_targets(
                                    &options.root,
                                    holders.iter().copied(),
                                );
                            holders.iter().any(|path| !skipped.contains(*path))
                        }))
                {
                    classifier::withhold_unindexed_test_reach_as_unknown(&mut finding, scope_note);
                }
                // Name unresolved custom assertion macros only after reach has
                // already been established and no recognized oracle observes
                // the seam. This is an oracle limitation, not macro expansion
                // or promotion.
                // #3294: a retargeted changed-binding probe keeps its
                // predicate-shaped classification, but the finding still
                // discloses the operand-value limitation it inherited from the
                // changed initializer.
                // Fail closed on cross-language seams: when the probe owner
                // carries an FFI/binding attribute, replace any Rust-gap
                // static_limit_kind with the cross-language limitation so
                // downstream consumers know to verify the external oracle
                // rather than acting on a Rust repair packet. (#910)
                apply_probe_and_oracle_limits(
                    &mut finding,
                    &probe,
                    &index,
                    binding_relation.as_ref(),
                    pre_cap_syntax_only,
                    Some(changed),
                    workspace_index_complete,
                );
                // #16302: the enclosing unsafe boundary this probe replaced on
                // its line hands over its `unsafe_obligation` note.
                if enclosing_unsafe_obligation {
                    crate::analysis::classify::carry_enclosing_unsafe_obligation(&mut finding);
                }
                // RIPR-SPEC-0369: name a `verus!` region by the changed file's
                // own index key; the probe's file is root-joined.
                probes::apply_verus_macro_region_limit(&mut finding, &probe, &index, changed);
                probes::attach_changed_binding_return_evidence(
                    &mut finding,
                    binding_return.as_ref(),
                );
                // A concrete witness or a named oracle limit takes precedence
                // over selection uncertainty (#21975). Keep the scope when
                // no such evidence resolved the proximity-only finding.
                if let Some((files, limit)) = stopped_proximity
                    && needs_proximity_reach_limit(&finding)
                {
                    record_dependent_search_limit(&mut finding, &probe, files, limit);
                    if missing_entry && finding.class == ExposureClass::ReachableUnrevealed {
                        classifier::withhold_unsearched_reach(
                            &mut finding,
                            OMITTED_DEPENDENT_REACH,
                        );
                    }
                } else if missing_entry && finding.static_limit_kind.is_none() {
                    classifier::withhold_unindexed_test_reach_as_unknown(&mut finding, scope_note);
                } else if (unindexed_test_reach_possible || omitted_dependents)
                    && needs_proximity_reach_limit(&finding)
                {
                    finding
                        .evidence
                        .push(format!("Reach remains undecided because {scope_note}."));
                }
                // #5268: the producer names the canonical gap identity from
                // the changed-line evidence it already holds, after the
                // finding's typed static limitation is settled (mirroring the
                // Python producer's `static_limit.is_none()` gate). A
                // static-limited finding keeps `canonical_gap: None`, so the
                // MCP readiness refusal stays `static_limitation`; a finding
                // without a derivable discriminator keeps the typed refusal
                // too — no evidence is manufactured here.
                // #11545: verified generator stimulus is visible uncertainty,
                // not a canonical product-test gap. Preserve the classifier's
                // refusal through the public pipeline using producer identity.
                if finding.static_limit_kind.is_none()
                    && !(probe.after.is_some()
                        && crate::analysis::facts::is_generator_subject(
                            &index,
                            &changed.path,
                            probe.location.line,
                        ))
                {
                    finding.canonical_gap = probe_shape::canonical_rust_gap_for(
                        &changed.path,
                        probe.owner.as_ref(),
                        &probe.family,
                        &probe.expression,
                    );
                }
                // #22620: the test already checks the error by its message.
                asserted_message::point_at_the_test(&mut finding, &probe, &index);
                classify::name_test_calling_removed_function(
                    &mut finding,
                    &index,
                    changed,
                    workspace_index_complete,
                );
                if let Some(edges) = &dependency_edges {
                    edges.disclose_dependent_test_host(&mut finding, &changed.path);
                }
                if (first_rust_test || packages_unread)
                    && finding.class == crate::domain::ExposureClass::NoStaticPath
                    && finding.static_limit_kind.is_none()
                    && finding.is_candidate_actionable()
                    && finding.probe.owner.is_some()
                    && finding.recommended_next_step.as_deref()
                        == Some(crate::domain::NO_STATIC_PATH_NEXT_STEP)
                {
                    let next_step = if packages_unread {
                        crate::domain::UNREAD_WORKSPACE_PACKAGES_NEXT_STEP
                    } else {
                        crate::domain::NO_INDEXED_RUST_TESTS_NEXT_STEP
                    };
                    finding.recommended_next_step = Some(next_step.to_string());
                }
                program_entry::name_the_program_step(&mut finding, &changed.path);
                findings.push(finding);
            }
        }

        crate::analysis::witness::retain_finding_projections(&findings);

        // #11116: a file whose probe classification panicked is incomplete
        // even though its stand-in finding is retained.
        limitations.extend(classification_panic_limitations(&panicked_files)?);

        // #4775: unchanged lexical-fallback test files are a separate
        // language-scope limitation. Compose with #4722 rather than
        // replacing producer_failure when both apply.
        if let Some(limitation) =
            lexical_test_grip::limitation_for_consulted_unchanged_lexical_tests(
                &index,
                &findings,
                &changed_rust_paths,
                &options.root,
            )?
        {
            limitations.push(limitation);
        }
        limitations.extend(
            crate::analysis::facts::trybuild_pass::analysis_limitations_from(
                &index.trybuild_pass_limitations,
            )?,
        );

        if let Some(scope) = dependent_scope {
            rust_consumed_sources.absorb(scope.into_consumed());
        }

        let rust_diagnostic_origins = origins_for_rust_findings(
            &findings,
            &OriginBuildContext {
                root: &options.root,
                loaded_files: &loaded_files,
                index: &index,
                parser_spans: &parser_spans,
            },
        );
        // #13819: the changed owner's own `#[mutants::skip]` is an explicit
        // opt-out; the app layer withholds and discloses these findings.
        let owner_opt_outs = crate::analysis::owner_opt_out::rust_owner_opt_outs(&index, &findings);

        Ok(LanguageDiffResult {
            value_origins: value_origins.into_inner().unwrap_or_default(),
            findings,
            harness_projections: super::super::harness_projection::projections_from_index(
                &index,
                &options.test_harnesses,
            ),
            changed_files: changed_rust_files,
            candidate_line_count: candidate_lines.len(),
            changed_files_by_language: Vec::new(),
            partial_scope,
            skipped_files: changed_files
                .iter()
                .filter(|file| self.accepts_path(&file.path))
                .filter(|file| generated_sources.contains(&file.path))
                .count(),
            limitations: limitations
                .into_iter()
                .chain(limitations_for_absent_changed_files(
                    &options.root,
                    &absent_changed_files,
                )?)
                .chain(workspace::limitations_for_unreadable_unchanged_paths(
                    &unreadable_unchanged_paths,
                )?)
                .chain(unreached_module_limitations(
                    changed_rust_paths.iter().filter(|path| {
                        // An absent file keeps only its absent-file record; a
                        // lossy orphan key from a raw sibling must not also
                        // name it (#17008).
                        !non_utf8_changed_rust_paths.contains(*path)
                            && !absent_changed_set.contains(&workspace::normalize_path(path))
                            && layout_seeded_rust_paths.contains(*path)
                            && source_role_context.module_graph_orphans.contains(*path)
                    }),
                )?)
                .chain(non_utf8_name_limitations(
                    // Presence by raw identity: the shared absent set is keyed
                    // by lossy text, so distinct raw names (and a UTF-8 name
                    // spelled with a literal U+FFFD) collapse there.
                    non_utf8_changed_rust_paths.iter().map(|path| {
                        (
                            path,
                            workspace::worktree_contains_regular_source_file(&options.root, path),
                        )
                    }),
                )?)
                .chain(unresolved_route_limitations(
                    files_with_findings.iter().filter_map(|path| {
                        source_role_context
                            .module_graph_unresolved_routes
                            .get(path)
                            .map(|route| (path, route))
                    }),
                )?)
                .collect(),
            rust_diagnostic_origins,
            rust_consumed_sources,
            preview_fact_cache: Default::default(),
            owner_opt_outs,
        })
    }
}

/// Whether the index spans the whole workspace. A skipped unreadable path may
/// hold a competing owner or a test, so the inventory is never complete then:
/// the uniqueness-based related-test admits must stay off (fail closed).
fn workspace_index_spans_workspace(
    indexed: usize,
    analyzable: usize,
    skipped_unreadable: bool,
) -> bool {
    indexed == analyzable && !skipped_unreadable
}

/// Bounds a path to `max_chars` for a recovery sentence, whose length is
/// capped: a long path shortens the sentence, never fails the analysis.
fn bounded_path_display(path: &Path, max_chars: usize) -> String {
    bounded_display_text(&path.to_string_lossy().replace('\\', "/"), max_chars)
}

/// [`bounded_path_display`] over already-rendered path text.
fn bounded_display_text(text: &str, max_chars: usize) -> String {
    // Recovery prose stays on one line for a name with a line break (#16455).
    let display = crate::terminal_text::prose_path_text(text);
    if display.chars().count() > max_chars {
        let kept = max_chars.saturating_sub(1);
        let shown = display.chars().take(kept).collect::<String>();
        // A cut must not leave half of a `\n` escape behind (#16455).
        format!("{}…", shown.trim_end_matches('\\'))
    } else {
        display
    }
}

/// One typed limitation per changed Rust file whose only route into its
/// crate is a `mod` with an unresolved `#[path]` target (#4435). The file
/// still seeds, but ripr composes no module context for it, so related
/// tests can be missed; the run names the declaration instead of reading as
/// complete.
fn unresolved_route_limitations<'a>(
    routes: impl Iterator<Item = (&'a std::path::PathBuf, &'a (std::path::PathBuf, usize))>,
) -> Result<Vec<crate::analysis_outcome::AnalysisLimitation>, String> {
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    routes
        .map(|(path, (declaring_file, line))| {
            let display = path.to_string_lossy().replace('\\', "/");
            // Two paths share the recovery sentence's character budget.
            let named = bounded_path_display(path, 100);
            let declaration = format!("{}:{line}", bounded_path_display(declaring_file, 100));
            let limitation = AnalysisLimitation::new(
                AnalysisLimitationKind::LanguageScopeUnsupported,
                AnalysisStage::LanguageAdapter,
                AnalysisRecovery::new(
                    AnalysisRecoveryKind::EditSource,
                    format!(
                        "{named} is reached only through the `mod` at {declaration}, whose \
                         `#[path]` target ripr cannot resolve (a `cfg_attr` or non-literal \
                         path), so its related tests may be missing from these findings. \
                         A plain `#[path = \"...\"]` declaration, or `#[cfg]`-gated \
                         declarations per target, resolve."
                    ),
                )?,
            );
            // A path the portable form rejects drops the field, never the run;
            // the recovery text still names the file.
            limitation
                .clone()
                .with_path(&display)
                .unwrap_or(limitation)
                .with_affected_items(1)?
                .with_detail(
                    "No resolved `mod`, `#[path]` or `include!` edge reaches this changed \
                     Rust file; a `mod` with an unresolved `#[path]` target names it, so ripr \
                     composes no module context for it and its findings may miss related \
                     tests.",
                )
        })
        .collect()
}

/// One typed limitation per changed Rust file that no Cargo target's module
/// tree reaches (#4435). rustc never compiles such a file, so its change
/// seeds no finding; the run says so instead of reading as complete.
fn unreached_module_limitations<'a>(
    paths: impl Iterator<Item = &'a std::path::PathBuf>,
) -> Result<Vec<crate::analysis_outcome::AnalysisLimitation>, String> {
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    paths
        .map(|path| {
            let display = path.to_string_lossy().replace('\\', "/");
            let named = bounded_path_display(path, 160);
            let limitation = AnalysisLimitation::new(
                AnalysisLimitationKind::LanguageScopeUnsupported,
                AnalysisStage::LanguageAdapter,
                AnalysisRecovery::new(
                    AnalysisRecoveryKind::EditSource,
                    format!(
                        "No `mod`, `#[path]` or `include!` from a Cargo target reaches \
                         {named}, so rustc does not compile it and its change was not \
                         analyzed. Declare it from a module its crate compiles, or delete it \
                         if it is dead code."
                    ),
                )?,
            );
            // A path the portable form rejects drops the field, never the run;
            // the recovery text still names the file.
            limitation
                .clone()
                .with_path(&display)
                .unwrap_or(limitation)
                .with_affected_items(1)?
                .with_detail(
                    "No Cargo target's module tree reaches this changed Rust file: no `mod`, \
                 `#[path]` or `include!` names it, so rustc does not compile it and its \
                 change seeds no finding.",
                )
        })
        .collect()
}

/// One typed limitation per changed Rust file whose name is not valid UTF-8
/// (#17008). No `mod`, `#[path]` or Cargo target can name such a file, so
/// rustc never compiles it and ripr analyzes nothing in it; the run names it
/// instead of reading as complete. The path is spelled in the injective
/// stable form (each invalid byte as `%XX`), never lossy text that could
/// merge two distinct names.
fn non_utf8_name_limitations<'a>(
    paths: impl Iterator<Item = (&'a std::path::PathBuf, bool)>,
) -> Result<Vec<crate::analysis_outcome::AnalysisLimitation>, String> {
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage, MAX_ANALYSIS_LIMITATION_DETAIL_CHARS,
    };
    const ESCAPES: &str =
        "each invalid byte shown as %XX, a literal % as %25 and a literal backslash as %5C";
    paths
        .map(|(path, present)| {
            // No `path` field: every other limitation producer spells a UTF-8
            // name as plain text, so `src/bad%FF.rs` there is an ordinary file
            // literally named that, and the shared absent-file producer's
            // lossy spelling `src/bad\u{FFFD}.rs` is a UTF-8 name too. Either
            // spelling in the same field would make two files
            // indistinguishable; the escaped name stays in the recovery prose.
            let (kind, recovery_kind, template, detail) = if present {
                (
                    AnalysisLimitationKind::LanguageScopeUnsupported,
                    AnalysisRecoveryKind::EditSource,
                    "The changed Rust file {name} has a name that is not valid UTF-8 \
                     ({escapes}), so no `mod`, `#[path]` or Cargo target can compile it \
                     and its change was not analyzed. Rename the file to a UTF-8 name and \
                     re-run (`git mv` and commit for a tracked file).",
                    "This changed Rust file's name is not valid UTF-8, so no Cargo target \
                     can compile it and its change seeds no finding; it was not analyzed.",
                )
            } else {
                (
                    AnalysisLimitationKind::ChangedFileAbsentFromWorktree,
                    AnalysisRecoveryKind::Retry,
                    "The changed Rust file {name} (its name is not valid UTF-8; \
                     {escapes}) is not a regular file in the working tree. Check it out \
                     or restore it, then re-run the analysis.",
                    "changed file is absent from the working tree or is not a discoverable \
                     regular source file (sparse checkout, local delete, or symlink); probes \
                     for this file were withheld",
                )
            };
            let frame = template.replace("{escapes}", ESCAPES);
            // Bound the whole message, not just the name: the name gets what
            // the fixed frame leaves under the contract cap.
            let room = MAX_ANALYSIS_LIMITATION_DETAIL_CHARS
                .saturating_sub(frame.chars().count() - "{name}".len());
            let name = non_utf8_disclosure_name(path, room);
            AnalysisLimitation::new(
                kind,
                AnalysisStage::LanguageAdapter,
                AnalysisRecovery::new(recovery_kind, frame.replace("{name}", &name))?,
            )
            .with_affected_items(1)?
            .with_detail(detail)
        })
        .collect()
}

/// The injective escaped name of a non-UTF-8 path, at most `max_chars`
/// characters. A name that does not fit is cut and tagged with a digest of
/// its raw bytes, so two long names that differ only past the cut still read
/// as two files (#17008).
fn non_utf8_disclosure_name(path: &std::path::Path, max_chars: usize) -> String {
    use sha2::{Digest, Sha256};
    let full = crate::terminal_text::prose_path_text(&crate::analysis::stable_path_text(path));
    if full.chars().count() <= max_chars {
        return full;
    }
    let digest = Sha256::digest(path.as_os_str().as_encoded_bytes());
    let tag = format!(
        "… [name sha256 {}]",
        digest
            .iter()
            .take(8)
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    let kept = max_chars.saturating_sub(tag.chars().count());
    let shown = full.chars().take(kept).collect::<String>();
    // A cut must not leave half of an escape behind.
    let shown = match shown.rfind(['%', '\\']) {
        Some(at) if shown.len() - at < 3 => shown[..at].to_string(),
        _ => shown,
    };
    format!("{shown}{tag}")
}

/// Outcome of classifying one seeded probe on the classify pool (#11116).
enum ClassifiedProbe {
    Classified(Box<(Finding, Option<bool>, bool)>),
    /// The run was cancelled before this probe was classified.
    Dropped,
    /// Classification panicked; contained to this probe.
    Panicked,
}

/// One `producer_failure` limitation per changed Rust file whose probe
/// classification panicked (#11116), so the run reads incomplete and names the
/// file instead of presenting the stand-in `static_unknown` rows as complete.
fn classification_panic_limitations(
    files: &BTreeSet<PathBuf>,
) -> Result<Vec<crate::analysis_outcome::AnalysisLimitation>, String> {
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let mut limitations = Vec::new();
    for path in files {
        let portable = path.to_string_lossy().replace('\\', "/");
        let limitation = AnalysisLimitation::new(
            AnalysisLimitationKind::ProducerFailure,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::InspectFailure,
                "Report the failure with the file and diff, then re-run; the affected findings are static_unknown until it is fixed.",
            )?,
        )
        .with_detail(
            format!(
                "{portable}: classification stopped on an internal error (classification_incomplete); \
                 the affected findings are static_unknown stand-ins that make no exposure claim."
            )
            .chars()
            .take(crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS)
            .collect::<String>(),
        )?;
        let limitation = match limitation.clone().with_path(&portable) {
            Ok(with_path) => with_path,
            Err(_) => limitation,
        };
        limitations.push(limitation);
    }
    Ok(limitations)
}

/// Test-only fault injection for the classify pool (#11116): raise a panic
/// while classifying a probe in an armed `(root, file)`, so tests drive the
/// production containment. Keyed by root and file so concurrent tests never
/// see each other's arming.
#[cfg(test)]
#[path = "injected_classify_panic_tests.rs"]
pub(crate) mod injected_classify_panic;

/// One aggregate disclosure for changed lines that are verification-erased
/// text (RIPR-SPEC-0368): contract attributes and Creusot/Prusti ghost items.
/// A test cannot observe them, so they seed no probe; the disclosure keeps a
/// contract-only diff from reading as "no behavior changed" and names the
/// verifier as the authority. It is not an incomplete analysis.
fn verification_only_limitation(
    files: &[(String, usize)],
) -> Result<Option<crate::analysis_outcome::AnalysisLimitation>, String> {
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    if files.is_empty() {
        return Ok(None);
    }
    let lines = files.iter().map(|(_, lines)| lines).sum::<usize>();
    let paths = files
        .iter()
        .map(|(path, _)| path.clone())
        .collect::<Vec<_>>();
    let listed = crate::analysis::pipeline::bounded_path_listing(&paths);
    Ok(Some(
        AnalysisLimitation::new(
            AnalysisLimitationKind::VerificationOnlyChange,
            AnalysisStage::ProbeGeneration,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::VerifySeparately,
                "Verification contract or proof text changed. ripr does not evaluate contracts, \
                 proofs or ghost code and a test cannot observe them; re-run the verifier \
                 (for example cargo kani, cargo creusot or cargo prusti) on the affected items.",
            )?,
        )
        .with_affected_items(files.len() as u64)?
        .with_detail(
            format!(
                "{lines} changed line(s) in {} file(s) are verification-only text (contract \
                 attribute, logic/ghost item or proof macro) and were not probed: {listed}",
                files.len()
            )
            .chars()
            .take(crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS)
            .collect::<String>(),
        )?,
    ))
}

/// One limitation per changed file with attribute edits ripr cannot judge
/// (#21700): derive helpers, `derive`, `cfg` and any other attribute outside
/// the inert set can change what the program does, and no probe covers them.
/// Files whose facts came from the lexical fallback are already incomplete.
fn attribute_edit_limitation(
    index: &RustIndex,
    changed: &ChangedFile,
) -> Result<Option<crate::analysis_outcome::AnalysisLimitation>, String> {
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let Some(facts) = rust_index::find_file_facts(index, &changed.path) else {
        return Ok(None);
    };
    if facts.used_lexical_fallback
        || analysis_probes::file_is_composed_test_evidence(index, &changed.path)
    {
        return Ok(None);
    }
    let added = changed.added_lines.iter().map(|line| line.line).collect();
    let removed = changed.removed_lines.iter().map(|line| line.line).collect();
    // Without a readable old side every attribute on an added line counts.
    let old_source =
        crate::analysis::diff::reconstruct_old_source(&facts.source, changed).unwrap_or_default();
    let found =
        analysis_probes::unjudged_attribute_edits(&facts.source, &old_source, &added, &removed);
    if found.is_empty() {
        return Ok(None);
    }
    let display = changed.path.to_string_lossy().replace('\\', "/");
    let listed = found
        .iter()
        .map(|attribute| {
            let side = if attribute.removed {
                " removed, old line"
            } else {
                " line"
            };
            format!("`{}`{side} {}", attribute.name, attribute.line)
        })
        .collect::<Vec<_>>();
    let limitation = AnalysisLimitation::new(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        AnalysisStage::ProbeGeneration,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::VerifySeparately,
            "attribute_change_not_judged: ripr does not expand attributes, so whether a test \
             notices this edit is unknown. Run the tests that observe what the attribute \
             produces (for example an error message, a serialized name, a command-line flag \
             or a feature-gated build).",
        )?,
    );
    Ok(Some(
        limitation
            .clone()
            .with_path(&display)
            .unwrap_or(limitation)
            .with_affected_items(found.len() as u64)?
            .with_detail(bounded_entry_listing(
                &format!(
                    "attribute_change_not_judged: changed attribute(s) in {display} can change \
                     behavior and were not judged: "
                ),
                &listed,
            ))?,
    ))
}

/// `head` and as many whole `entries` as a limitation detail holds, with the
/// rest counted.
fn bounded_entry_listing(head: &str, entries: &[String]) -> String {
    let limit = crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS;
    let mut detail = head.to_string();
    for (at, entry) in entries.iter().enumerate() {
        let separator = if at == 0 { "" } else { ", " };
        let after = entries.len() - at - 1;
        let tail = if after == 0 {
            0
        } else {
            format!(" and {after} more").len()
        };
        if detail.chars().count() + separator.len() + entry.chars().count() + tail > limit {
            detail.push_str(&format!(" and {} more", entries.len() - at));
            break;
        }
        detail.push_str(separator);
        detail.push_str(entry);
    }
    // A very long path can leave no room at all.
    detail.chars().take(limit).collect()
}

/// Why a changed Rust file seeded no probe and reads as test evidence
/// (#18038, #18055).
enum EvidenceOnlyRole {
    /// The whole file is test, bench, example or loose evidence by role.
    File(workspace::SourceRole),
    /// A production file whose changed lines all sit in inline test code;
    /// carries how many changed lines that was.
    InlineTestLines(usize),
}

/// One aggregate disclosure for a run whose changed Rust files are all test,
/// bench or example code, loose files outside any `src` layout (#18038), or
/// production files whose edit stayed inside inline test code (#18055).
/// ripr reads those as test evidence for production code and seeds no probe
/// from them, so the run checked no behavior. The disclosure says so and
/// names the files, so the empty result does not read as "checked and
/// clean". It is not an incomplete analysis: the whole changed scope was read.
fn evidence_only_limitation(
    files: &[(String, EvidenceOnlyRole)],
) -> Result<Option<crate::analysis_outcome::AnalysisLimitation>, String> {
    use workspace::SourceRole;
    let role_count = |role: SourceRole| {
        files
            .iter()
            .filter(|(_, file)| matches!(file, EvidenceOnlyRole::File(found) if *found == role))
            .count()
    };
    let inline_files = files
        .iter()
        .filter(|(_, file)| matches!(file, EvidenceOnlyRole::InlineTestLines(_)))
        .count();
    let inline_lines: usize = files
        .iter()
        .map(|(_, file)| match file {
            EvidenceOnlyRole::InlineTestLines(lines) => *lines,
            EvidenceOnlyRole::File(_) => 0,
        })
        .sum();
    let mut kinds = Vec::new();
    for (label, count) in [
        ("test", role_count(SourceRole::TestEvidence)),
        ("bench", role_count(SourceRole::BenchEvidence)),
        ("example", role_count(SourceRole::ExampleEvidence)),
        (
            "outside a Cargo source layout",
            role_count(SourceRole::FixtureOrReceiptEvidence),
        ),
    ] {
        if count > 0 {
            kinds.push(format!("{label}: {count}"));
        }
    }
    if inline_files > 0 {
        kinds.push(format!(
            "inline test code: {inline_files} file(s), {inline_lines} line(s)"
        ));
    }
    let wording = if inline_files > 0 {
        crate::analysis::evidence_only::EvidenceOnlyWording {
            language: "Rust",
            every_file_is: "is test, bench or example code, sits outside a Cargo source \
                            layout, or changed only inside inline test code (`#[cfg(test)]` \
                            modules or `#[test]` functions)",
            files_are: "are test, bench or example code, sit outside a Cargo source layout, \
                        or changed only inside inline test code",
        }
    } else {
        crate::analysis::evidence_only::EvidenceOnlyWording {
            language: "Rust",
            every_file_is: "is test, bench or example code, or sits outside a Cargo source \
                            layout",
            files_are: "are test, bench or example code or sit outside a Cargo source layout",
        }
    };
    let paths = files
        .iter()
        .map(|(path, _)| path.clone())
        .collect::<Vec<_>>();
    crate::analysis::evidence_only::evidence_only_limitation(&wording, &paths, &kinds)
}

/// One typed limitation per changed Rust file whose facts came from the
/// lexical fallback adapter (#4722). The detail names the nesting budget
/// when that refused the parse, otherwise the parse failure.
fn lexical_fallback_limitations<'a>(
    index: &RustIndex,
    changed_paths: impl Iterator<Item = &'a Path>,
) -> Result<Vec<crate::analysis_outcome::AnalysisLimitation>, String> {
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let mut limitations = Vec::new();
    for path in changed_paths {
        let Some(facts) =
            rust_index::find_file_facts(index, path).filter(|facts| facts.used_lexical_fallback)
        else {
            continue;
        };
        let portable = path.to_string_lossy().replace('\\', "/");
        // A file that is not UTF-8 always takes lexical fallback; its fix is
        // re-encoding, not syntax, so name that cause and recovery instead.
        let (reason, recovery) = if index.non_utf8_sources.contains(&facts.path) {
            (
                crate::analysis::facts::RUST_SOURCE_NOT_UTF8_REASON.to_string(),
                crate::analysis_outcome::RUST_NOT_UTF8_RECOVERY,
            )
        } else {
            match crate::analysis::syntax::rust_nesting_refusal(&facts.source) {
                // A typed static-limit decline of valid Rust is not a syntax
                // error: its recovery names the budget, not a parse fix (#13660).
                Some(reason) => (
                    reason,
                    crate::analysis_outcome::RUST_NESTING_BUDGET_RECOVERY,
                ),
                None => (
                    "the Rust parser reported syntax errors, so the file was read lexically"
                        .to_string(),
                    crate::analysis_outcome::RUST_PARSE_FAILURE_RECOVERY,
                ),
            }
        };
        let limitation = AnalysisLimitation::new(
            AnalysisLimitationKind::ProducerFailure,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(AnalysisRecoveryKind::InspectFailure, recovery)?,
        )
        .with_detail(
            format!(
                "{}: {reason}; lexical fallback emits no probe shapes and can lose \
                 this file's related tests, so its findings are incomplete.",
                // The detail is one line of prose; the path field keeps the raw name.
                crate::terminal_text::prose_path_text(&portable)
            )
            .chars()
            .take(crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS)
            .collect::<String>(),
        )?;
        // A path the portable-path rules reject still gets the limitation;
        // the detail already names it.
        let limitation = match limitation.clone().with_path(&portable) {
            Ok(with_path) => with_path,
            Err(_) => limitation,
        };
        limitations.push(limitation);
    }
    Ok(limitations)
}

/// One aggregate limitation for Rust files outside the diff that a typed
/// static limit declined (#9308). Changed files already carry their own
/// per-file limitation from [`lexical_fallback_limitations`].
fn declined_unchanged_file_limitation<'a>(
    index: &RustIndex,
    changed_paths: impl Iterator<Item = &'a Path>,
) -> Result<Option<crate::analysis_outcome::AnalysisLimitation>, String> {
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let portable = |path: &Path| path.to_string_lossy().replace('\\', "/");
    let changed = changed_paths
        .map(portable)
        .collect::<std::collections::BTreeSet<_>>();
    let declined = rust_index::declined_rust_files(index)
        .into_iter()
        .filter(|file| !changed.contains(&portable(&file.path)))
        .collect::<Vec<_>>();
    if declined.is_empty() {
        return Ok(None);
    }
    const MAX_NAMED: usize = 3;
    let mut listed = declined
        .iter()
        .take(MAX_NAMED)
        .map(|file| {
            let token = file
                .reason
                .strip_prefix("static limit ")
                .and_then(|reason| reason.split(':').next())
                .unwrap_or("parse_declined");
            format!(
                "{} ({token})",
                file.path.to_string_lossy().replace('\\', "/")
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    if declined.len() > MAX_NAMED {
        listed.push_str(&format!(" and {} more", declined.len() - MAX_NAMED));
    }
    let detail = format!(
        "{} Rust file(s) outside the diff were declined by a parse limit and read lexically: \
         {listed}; lexical fallback emits no probe shapes and can lose these files' tests, so \
         related-test evidence for the changed code may be incomplete.",
        declined.len()
    )
    .chars()
    .take(crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS)
    .collect::<String>();
    Ok(Some(
        AnalysisLimitation::new(
            AnalysisLimitationKind::ProducerFailure,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::InspectFailure,
                "Split the listed file(s) below the parse budget, or save them as UTF-8, then re-run the analysis.",
            )?,
        )
        .with_affected_items(declined.len() as u64)?
        .with_detail(detail)?,
    ))
}

impl LanguageAdapter for RustAdapter {
    fn accepts_path(&self, path: &Path) -> bool {
        matches!(route(path), Some(LanguageId::Rust))
    }

    /// Direct adapter calls (tests, non-pipeline callers) analyze with every
    /// language selectable; the pipeline uses
    /// [`RustAdapter::analyze_diff_for_languages`] with the real enabled set
    /// so the partial partition never selects an uninspected file.
    fn analyze_diff(
        &self,
        options: &AnalysisOptions,
        oracle_policy: &OraclePolicy,
        changed_files: &[ChangedFile],
    ) -> Result<LanguageDiffResult, String> {
        self.analyze_diff_for_languages(
            options,
            oracle_policy,
            changed_files,
            &[
                LanguageId::Rust,
                LanguageId::TypeScript,
                LanguageId::JavaScript,
                LanguageId::Python,
                LanguageId::Perl,
            ],
        )
        .map_err(|error| error.to_string())
    }

    fn analyze_repo(
        &self,
        options: &AnalysisOptions,
        oracle_policy: &OraclePolicy,
    ) -> Result<LanguageRepoResult, String> {
        self.analyze_repo_with_rust_config(
            options,
            oracle_policy,
            &crate::config::RustLanguageConfig::default(),
        )
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod cfg_kani_module_tests;
#[cfg(test)]
mod classify_panic_tests;
#[cfg(test)]
mod diff_workspace_skip_tests;
#[cfg(test)]
mod facade_reach_tests;
#[cfg(test)]
mod handwritten_files_tests;
#[cfg(all(test, unix))]
mod non_utf8_name_tests;
#[cfg(test)]
mod proximity_reach_tests;
#[cfg(test)]
mod subprocess_built_program_note_tests;
