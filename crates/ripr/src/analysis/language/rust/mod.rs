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

mod boundary_input;
mod dependent_scope;
pub(crate) mod oracles;
mod partial_scope_narrow;
mod probe_shape;
pub(crate) mod probes;
mod proof_harness;
mod repo;

pub(crate) use probe_shape::{producer_gap_names_seam_shape, rust_gap_id_for_seam_shape};
pub(crate) use probes::{
    changed_let_binding, mask_rust_char_literals, mask_rust_comments_and_strings,
};

use super::super::probes as analysis_probes;
use super::super::{
    AnalysisMode, AnalysisOptions, classifier, classify, diff::ChangedFile, rust_index, workspace,
};
use super::{LanguageAdapter, LanguageDiffResult, LanguageId, LanguageRepoResult, route};
use crate::analysis::cancellation;
use crate::analysis::committed_source::{self, CommittedSourceRead};
use crate::analysis::diagnostic_origin::{
    OriginBuildContext, origin_sources, origins_for_rust_findings,
};
use crate::analysis::facts::RustIndex;
use crate::analysis::path_glob::{path_glob_matches, segment_glob_matches};
use crate::analysis::resource_cost::trace_latency_phase;
use crate::analysis::workspace::limitations_for_absent_changed_files;
use crate::config::OraclePolicy;
use crate::domain::{ExposureClass, Finding, Probe, StaticLimitKind, StopReason};
use rayon::prelude::*;

/// Stack of a classify worker; matches the `--budget` analysis thread.
const CLASSIFY_WORKER_STACK_BYTES: usize = 16 * 1024 * 1024;

#[cfg(test)]
thread_local! {
    /// Worker count a test pins for the classify pool on this thread.
    static CLASSIFY_THREADS_FOR_TEST: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
}
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

mod lexical_test_grip;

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
const DIFF_INDEX_FILE_LIMIT_ENV: &str = "RIPR_MAX_DIFF_INDEX_FILES";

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
pub(crate) const DIFF_CHANGED_RUST_LINE_LIMIT_ENV: &str = "RIPR_MAX_DIFF_CHANGED_RUST_LINES";

/// Named, matchable prefix for the diff-scope guard errors (#1023, #1324).
/// The LSP refresh path matches this prefix to convert the fail-closed guard
/// stop into a committed limited snapshot with one workspace-scoped warning
/// diagnostic (#2299); the CLI path keeps the non-zero exit and the unchanged
/// error text. The distinct `repo_scope_oversized` guard (#2109) does NOT
/// share this prefix and never converts on the LSP path.
pub(crate) const DIFF_SCOPE_OVERSIZED_PREFIX: &str = "diff_scope_oversized";

/// True when `error` is the named diff-scope guard error (#2299). Matchable
/// by its existing String-family boundary: only the raw,
/// unwrapped guard error matches — a wrapped error (for example
/// `workspace analysis failed: ...`) does not. The exact tag must be followed
/// immediately by its colon delimiter; lookalike names are different errors.
pub(crate) fn is_diff_scope_oversized(error: &str) -> bool {
    error
        .strip_prefix(DIFF_SCOPE_OVERSIZED_PREFIX)
        .is_some_and(|suffix| suffix.starts_with(':'))
}
const NO_TESTS_INFECTION_SUMMARY: &str =
    "No tests were found, so activation/infection cannot be estimated";
const NO_STATICALLY_REACHABLE_TEST_PATH_INFECTION_SUMMARY: &str =
    "No statically reachable test path was found, so activation/infection cannot be estimated";

/// The `diff_scope_oversized` refusal for an index of `files` Rust files.
fn diff_scope_oversized_error(files: usize, scope_limit: usize) -> String {
    format!(
        "diff_scope_oversized: {files} indexed Rust files exceed the \
         {DIFF_INDEX_FILE_LIMIT_ENV} limit ({scope_limit}); analysis was not run to \
         protect runner memory. Repair route: reduce the diff scope, run a narrower \
         mode, or raise the limit via {DIFF_INDEX_FILE_LIMIT_ENV}=<number>."
    )
}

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
) -> Result<BTreeSet<PathBuf>, String> {
    let discovered = discovered.iter().collect::<BTreeSet<_>>();
    let candidates = options
        .open_rust_index_paths
        .iter()
        .filter(|path| discovered.contains(*path))
        .filter_map(|path| path.to_str().map(|text| text.replace('\\', "/")))
        .collect::<BTreeSet<_>>();
    if candidates.len() > scope_limit {
        return Err(format!(
            "diff_scope_oversized: {} admitted open Rust files exceed the \
             {DIFF_INDEX_FILE_LIMIT_ENV} limit ({scope_limit}) before tracking; \
             reduce the open-file scope or raise the limit",
            candidates.len()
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
        .map_err(|error| format!("open Rust source tracking probe failed: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "open Rust source tracking probe exited with {}",
                output.status
            ));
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

/// Drops the files that hold tests and that no Cargo target's module tree
/// reaches (#6965). rustc never compiles such a file, so its tests never
/// run. A changed file is dropped when its own #4435 orphan check already
/// proved it unreached; an unchanged one when the walk below does. A file
/// that spells neither `test` nor the last segment of a built-in test
/// attribute or configured harness marker cannot register one (`#[test]`,
/// `#[quickcheck]`, `proptest!`, a registered `#[myco::spec]`) and is kept.
///
/// The module-tree walk parses every module of a package, so it runs only
/// for suspects: test files whose module name no loaded file of their
/// package declares outside comments/strings, and no loaded file spells as a
/// path, and target roots in a package that turns Cargo's
/// target discovery off. Anything else keeps its tests without a walk.
///
/// The drop inherits the walk's unmodeled cases (module_graph.rs header): a
/// package outside the analyzed root that reaches in through `#[path]` or a
/// `[[test]] path`, and `mod Foo;` resolving to `foo.rs` on a
/// case-insensitive file system. Either can cost a compiled test its credit.
fn drop_unreached_test_files(
    root: &Path,
    source_role_context: &workspace::SourceRoleContext,
    changed_rust_paths: &[PathBuf],
    test_harnesses: &[crate::config::TestHarnessRegistration],
    loaded_files: Vec<(PathBuf, Vec<u8>)>,
) -> Vec<(PathBuf, Vec<u8>)> {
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
    let holds_tests = |bytes: &[u8]| needles.iter().any(|needle| contains_bytes(bytes, needle));
    let changed = changed_rust_paths
        .iter()
        .map(|path| workspace::normalize_path(path))
        .collect::<BTreeSet<_>>();
    let mut mentioned = None;
    let mut manifests = BTreeMap::new();
    let mut target_manifests = BTreeMap::new();
    let suspects = loaded_files
        .iter()
        .filter(|(path, bytes)| {
            !changed.contains(&workspace::normalize_path(path)) && holds_tests(bytes)
        })
        .filter(|(path, _)| {
            let mentioned = mentioned
                .get_or_insert_with(|| mentioned_module_names(root, &loaded_files, &mut manifests));
            may_be_unreached(root, path, mentioned, &mut manifests, &mut target_manifests)
        })
        .map(|(path, _)| path.as_path())
        .collect::<Vec<_>>();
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
                workspace::normalize_path(loaded) == *path && holds_tests(bytes)
            })
        })
        .collect::<BTreeSet<_>>();
    if !suspects.is_empty() {
        let mut probe = source_role_context.clone();
        probe.module_graph_orphans.clear();
        workspace::apply_module_graph_evidence(root, &mut probe, suspects);
        orphans.extend(
            probe
                .module_graph_orphans
                .iter()
                .map(|path| workspace::normalize_path(path)),
        );
    }
    orphans.extend(cargo_skipped_test_files(
        root,
        test_harnesses,
        &loaded_files,
        &holds_tests,
    ));
    if orphans.is_empty() {
        return loaded_files;
    }
    loaded_files
        .into_iter()
        .filter(|(path, _)| !orphans.contains(&workspace::normalize_path(path)))
        .collect()
}

/// Test-holding files that a declared `[[test]]` target keeps out of
/// `cargo test` (#8016): `test = false`, unmet default-feature
/// `required-features` (both established by cargo metadata), or `harness =
/// false` when no registration names the file as a custom harness, so
/// nothing but libtest could have run its `#[test]` functions. Only packages
/// whose manifest spells `[[test]]` are asked, because only a declaration can
/// switch these keys. Unavailable metadata is not a skip, and the pass stands
/// down entirely while a `Cargo.toml` is dirty in a committed-history check:
/// the metadata probe reads the working tree, not the `HEAD` bytes the files
/// were loaded from. A crate root or a file another file declares as a module
/// is shared with a live target, so it keeps its tests.
fn cargo_skipped_test_files(
    root: &Path,
    test_harnesses: &[crate::config::TestHarnessRegistration],
    loaded_files: &[(PathBuf, Vec<u8>)],
    holds_tests: &dyn Fn(&[u8]) -> bool,
) -> BTreeSet<String> {
    let mut skipped = BTreeSet::new();
    if committed_source::current_overlay().is_some_and(|overlay| {
        overlay
            .dirty_paths()
            .any(|path| path.rsplit('/').next() == Some("Cargo.toml"))
    }) {
        return skipped;
    }
    let mut manifests = BTreeMap::new();
    let mut declares_tests: BTreeMap<PathBuf, bool> = BTreeMap::new();
    let mut inventory = workspace::ManifestInventory::default();
    let mut mentioned = None;
    let mut package_manifests = BTreeMap::new();
    for (path, bytes) in loaded_files {
        if !holds_tests(bytes) {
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

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    // `windows(0)` panics; every haystack contains the empty needle.
    if needle.is_empty() {
        return true;
    }
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// The module names the loaded files mention: `mod <name>` declarations,
/// keyed by the declaring file's package, and every file stem spelled
/// before `.rs` in a string (`#[path]`, `include!`), which may cross
/// packages. A textual over-approximation: it only decides which files
/// skip the walk, so a miss costs a walk and never a verdict.
#[derive(Default)]
struct MentionedModules {
    declared: BTreeMap<Option<PathBuf>, BTreeSet<String>>,
    path_stems: BTreeSet<String>,
}

impl MentionedModules {
    fn mentions(&self, package: &Option<PathBuf>, name: &str) -> bool {
        self.path_stems.contains(name)
            || self
                .declared
                .get(package)
                .is_some_and(|names| names.contains(name))
    }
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
            .or_insert_with(|| root.join(dir).join("Cargo.toml").is_file());
        has_manifest.then(|| dir.to_path_buf())
    })
}

fn mentioned_module_names(
    root: &Path,
    loaded_files: &[(PathBuf, Vec<u8>)],
    manifests: &mut BTreeMap<PathBuf, bool>,
) -> MentionedModules {
    let is_ident = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut mentioned = MentionedModules::default();
    for (path, bytes) in loaded_files {
        let package = owning_manifest_dir(root, path, manifests);
        // Text inside comments and literals cannot declare a module. Keep
        // path hints on the original bytes below so real #[path]/include!
        // literals still spare their targets the suspect walk.
        let code =
            crate::analysis::extract::mask_comments_and_strings(&String::from_utf8_lossy(bytes));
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
                mentioned
                    .declared
                    .entry(package.clone())
                    .or_default()
                    .insert(String::from_utf8_lossy(&name).into_owned());
            }
        }
        for (at, _) in bytes.windows(4).enumerate().filter(|(_, w)| *w == b".rs\"") {
            let start = bytes[..at]
                .iter()
                .rposition(|byte| matches!(byte, b'/' | b'\\' | b'"'))
                .map_or(0, |position| position + 1);
            mentioned
                .path_stems
                .insert(String::from_utf8_lossy(&bytes[start..at]).into_owned());
        }
    }
    mentioned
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
        && (end == 3 || !(code[end - 4].is_ascii_alphanumeric() || code[end - 4] == b'_'))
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
    target_manifests: &mut BTreeMap<PathBuf, Option<Option<toml::Value>>>,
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
            [
                ("autotests", "test"),
                ("autobenches", "bench"),
                ("autoexamples", "example"),
            ]
            .iter()
            .any(|(key, section)| !workspace::discovers_targets(&manifest, key, section))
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
        return manifest_at(package_dir)
            .flatten()
            .is_some_and(|manifest| !workspace::discovers_targets(&manifest, "autobins", "bin"));
    }
    let module_name = match file_name {
        "lib.rs" | "main.rs" | "build.rs" => return false,
        "mod.rs" => parent_name.unwrap_or_default(),
        _ => file_name.trim_end_matches(".rs"),
    };
    !mentioned.mentions(&owning_manifest_dir(root, path, manifests), module_name)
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
pub const PARTIAL_DIFF_SELECTION_VERSION: &str = "partial-diff-v2";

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
    fn file_line_limit(&self, language: LanguageId) -> (usize, &'static str) {
        self.language_line_limits
            .iter()
            .find(|limit| limit.language == language)
            .map_or(
                (self.line_limit, DIFF_CHANGED_RUST_LINE_LIMIT_ENV),
                |limit| (limit.limit, limit.env),
            )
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
    /// The file's own language limit and its env (#13641).
    limit: usize,
    limit_env: &'static str,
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
    NothingFits(Vec<OverLimitFile>),
}

impl PartialSelection {
    /// The partition for a run, `None` for a full-scope run, or the
    /// `diff_scope_oversized` refusal when no file fits.
    fn into_scope(self) -> Result<Option<PartialDiffScope>, String> {
        match self {
            Self::Fits => Ok(None),
            Self::Partition(scope) => Ok(Some(*scope)),
            Self::NothingFits(files) => Err(nothing_fits_error(&files)),
        }
    }
}

/// The refusal for a diff in which no changed file fits its language limit
/// (#13641). It names the limit env of the largest file first — the limited
/// `--json` artifact's basis follows the env named earliest in the message —
/// then every other limit that refused a file, and it never echoes a diff
/// path into the terminal-facing message.
fn nothing_fits_error(files: &[OverLimitFile]) -> String {
    let Some(largest) = files.iter().max_by_key(|file| file.changed_lines) else {
        return format!(
            "{DIFF_SCOPE_OVERSIZED_PREFIX}: no changed file fits its changed-line limit; \
             analysis was not run"
        );
    };
    let envs = files
        .iter()
        .fold(vec![largest.limit_env], |mut envs, file| {
            if !envs.contains(&file.limit_env) {
                envs.push(file.limit_env);
            }
            envs
        });
    format!(
        "{DIFF_SCOPE_OVERSIZED_PREFIX}: every one of the {} changed file(s) ripr's enabled \
         adapters read exceeds its language's changed-line limit on its own (largest: {} \
         changed lines over the {} limit ({})); a partition never splits a file, so analysis \
         was not run to protect runner memory before probe expansion. Repair route: reduce the \
         diff scope, split the extraction PR, run a narrower diff, or raise the limit via {}. \
         To analyze a subset, pass `--path <glob>` and/or `--exclude <glob>` to `ripr check` \
         (repeatable, repository-relative; files left out are reported as not analyzed). From \
         a pre-commit hook, set those flags in the hook's `args:`, or skip this hook for one \
         commit with `SKIP=ripr git commit ...`.",
        files.len(),
        largest.changed_lines,
        largest.limit_env,
        largest.limit,
        envs.iter()
            .map(|env| format!("{env}=<number>"))
            .collect::<Vec<_>>()
            .join(" / ")
    )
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
            let normalized_path = normalize_changed_path(&file.path);
            let enabled = language_adapter_enabled(enabled_languages, language);
            let (limit, limit_env) = budgets.file_line_limit(language);
            Some(PartitionCandidate {
                package: workspace::package_root(&file.path).unwrap_or_default(),
                normalized_path,
                language_tier,
                changed_lines,
                enabled,
                over_limit: enabled && changed_lines > limit,
                limit,
                limit_env,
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
            limit: candidate.limit,
            limit_env: candidate.limit_env,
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
        None if selected.is_empty() && !over_limit_files.is_empty() => {
            return PartialSelection::NothingFits(over_limit_files);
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
) -> Result<Option<PartialDiffScope>, String> {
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
) -> Result<(), String> {
    let changed_line_count = changed_rust_line_count(changed_files);
    if changed_line_count <= line_limit {
        return Ok(());
    }
    let changed_file_count = changed_files
        .iter()
        .filter(|file| route(&file.path) == Some(LanguageId::Rust))
        .count();
    Err(format!(
        "diff_scope_oversized: {changed_line_count} changed Rust lines across \
         {changed_file_count} Rust files exceed the {DIFF_CHANGED_RUST_LINE_LIMIT_ENV} \
         limit ({line_limit}); analysis was not run to protect runner memory before \
         probe expansion. Repair route: reduce the diff scope, split the extraction \
         PR, run a narrower diff, or raise the limit via \
         {DIFF_CHANGED_RUST_LINE_LIMIT_ENV}=<number>. To analyze a subset, pass \
         `--path <glob>` and/or `--exclude <glob>` to `ripr check` (repeatable, \
         repository-relative; files left out are reported as not analyzed). From a \
         pre-commit hook, set those flags in the hook's `args:`, or skip this hook for one \
         commit with `SKIP=ripr git commit ...`."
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
) -> Result<(), String> {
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

fn push_retained_finding(findings: &mut Vec<Finding>, finding: Finding) {
    crate::analysis::witness::retain_finding_projection(&finding);
    findings.push(finding);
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
    classify::withhold_indirect_owner_gap(finding, index);
    // RIPR-SPEC-0240 / #13843: string-literal text outside every function,
    // related only by file or name token, has no reader ripr follows. After
    // the generated-owner rule above, which names an item macro's own limit.
    classify::withhold_unowned_literal_gap(finding, index, changed);
    // RIPR-SPEC-0352: an inherent receiver blocked only by an unverifiable
    // assertion macro (target placement unavailable) is a named limit.
    classify::withhold_receiver_unestablished_gap(finding, index);
    // RIPR-SPEC-0240 / #5503: a changed arm fed by a bounded caller loop in an
    // iterator's `next`, checked by a test that collects the iterator, is a
    // selector domain ripr reads but does not run.
    classify::withhold_caller_loop_selector_gap(finding, index);
    // RIPR-SPEC-0240 / #5431: a refused owner-calling `assert_eq!` beside an
    // admitted weaker oracle.
    classify::withhold_mixed_refusal_gap(finding);
    // RIPR-SPEC-0240 runs last so a producer-named limit keeps its finding.
    classify::withhold_unsupported_gap(finding);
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

/// Whether a `weakly_exposed`, `reachable_unrevealed` or `infection_unknown`
/// (#11481) finding's only reach is proximity: every
/// related test shares the owner's file, module or a name token (an
/// owner-named test counts only for `infection_unknown`). With reach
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
                    // as unresolved as a shared file or token. Only that
                    // class: a `weakly_exposed` owner-named test holds a real
                    // weak assertion the repo-wide witness cannot replace
                    // (decided under #11481).
                    || (finding.class == ExposureClass::InfectionUnknown
                        && reason == crate::domain::RelationReason::OwnerNamedTest)
            })
        })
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

fn apply_rust_no_static_path_limit(
    finding: &mut Finding,
    probe: &Probe,
    index: &RustIndex,
    property_macro_mentions: &oracles::PropertyMacroMentionIndex<'_>,
    transitive_reach: &classify::TransitiveReachIndex<'_>,
    dependency_edges: Option<&classify::DependencyEdgeContext<'_>>,
) {
    if needs_proximity_reach_limit(finding) {
        apply_rust_proximity_reach_limit(finding, probe, index, transitive_reach, dependency_edges);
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
    if !needs_no_static_path_limit(finding) {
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
    } else if let Some(limit) = find_subprocess_binary_test(
        index,
        &probe.location.file,
        property_macro_mentions.subprocess_package_filter(&probe.location.file),
    ) {
        limit.record(finding);
    } else if oracles::apply_unresolved_property_macro_limit(
        finding,
        &owner_name,
        &probe.location.file,
        property_macro_mentions,
    ) {
        replace_witnessed_no_path_infection_summary(finding);
        // #11544: unresolved macro reach is not a ruled-out path.
        classifier::withhold_property_macro_no_path_as_unknown(finding);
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
    apply_probe_and_oracle_limits(finding, probe, index, None, pre_cap_syntax_only, None);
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
/// subprocess and property-macro limits stay `no_static_path`-only.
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
    let admits = |test_file: &Path, entry_symbol: &str| {
        !cross_package_only
            || owner.zip(dependency_edges).is_some_and(|(owner, context)| {
                classify::declared_dependent_package_calls_owner(
                    context,
                    owner,
                    test_file,
                    entry_symbol,
                )
            })
    };
    // With an admission rule, rank only admitted witnesses: filtering the
    // single best one would let a nearer ineligible witness hide an
    // eligible one and drop the limit (#14970).
    let transitive = if cross_package_only {
        transitive_reach.transitive_witness_admitted(&owner_name, &admits)
    } else {
        transitive_reach.transitive_witness(&owner_name)
    };
    if let Some(witness) = transitive {
        apply_rust_transitive_reach_limit(finding, &owner_name, &witness, transitive_reach);
        unresolved_reach_next_step(
            finding,
            &witness.test_name,
            &witness.entry_symbol,
            &owner_name,
        );
    } else if let Some(witness) = transitive_reach
        .macro_reach_witness(&owner_name)
        .filter(|witness| admits(&witness.test_file, &witness.entry_symbol))
    {
        apply_rust_macro_reach_limit(finding, &owner_name, &witness);
        unresolved_reach_next_step(
            finding,
            &witness.test_name,
            &witness.entry_symbol,
            &owner_name,
        );
    } else if let Some(witness) = if cross_package_only {
        transitive_reach.deep_transitive_witness_admitted(&owner_name, &admits)
    } else {
        transitive_reach.deep_transitive_witness(&owner_name)
    } {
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
    finding
        .evidence
        .extend(classify::transitive_reach_limitation_detail_lines(
            witness, owner_name,
        ));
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

/// No witness was searched in the withheld files. Keep the guidance about
/// that missing search rather than inventing a test or macro edge.
fn unsearched_reach_next_step(finding: &mut Finding) {
    replace_unresolved_reach_advice(finding,
        "Inspect tests in dependent packages before judging this change; ripr did not search those files, so this limitation does not establish a missing test. Raise RIPR_DIFF_NARROW_INDEX_FILES to search them (it is capped at RIPR_MAX_DIFF_INDEX_FILES).".to_string(),
    );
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
}

impl SubprocessBinaryLimitation<'_> {
    fn record(self, finding: &mut Finding) {
        finding.static_limit_kind = Some(StaticLimitKind::RustSubprocessBinaryReachUnresolved);
        finding.evidence.push(
            "An integration test invokes a Cargo-built binary, but ripr cannot yet map that binary back to the changed owner; no subprocess reach or receipt claim is made.".to_string(),
        );
        if let Some(test) = self.inspection_test {
            finding.evidence.push(format!(
                "Where to inspect: {}:{} ({})",
                test.file.display(),
                test.start_line,
                test.name
            ));
        }
    }
}

fn find_subprocess_binary_test<'a>(
    index: &'a RustIndex,
    owner_file: &Path,
    eligible_package: impl Fn(&Path) -> bool,
) -> Option<SubprocessBinaryLimitation<'a>> {
    if !is_binary_source_path(owner_file) {
        return None;
    }
    index
        .tests()
        .iter()
        .filter(|test| {
            rust_index::is_test_file(&test.file) && is_cargo_binary_invocation(&test.body)
        })
        .map(|test| (!eligible_package(&test.file), test))
        .min_by_key(|(foreign, test)| (*foreign, &test.file, test.start_line, &test.name))
        .map(|(foreign, test)| SubprocessBinaryLimitation {
            inspection_test: (!foreign).then_some(test),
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
    let generated_directory = path.components().any(|component| {
        let std::path::Component::Normal(value) = component else {
            return false;
        };
        matches!(
            value.to_string_lossy().as_ref(),
            "gen" | "generated" | "out"
        )
    });
    // A committed Cargo `target/` at the repository root is build output, not
    // source (#9277). Only the first component counts: a nested `target`
    // module or crate directory is ordinary hand-written layout.
    let build_output_root = path.components().next().is_some_and(
        |component| matches!(component, std::path::Component::Normal(value) if value == "target"),
    );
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
            && !self
                .config
                .handwritten_files
                .iter()
                .any(|declared| Path::new(declared) == path)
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
    ) -> Result<LanguageDiffResult, String> {
        self.analyze_diff_for_languages_with_rust_config(
            options,
            oracle_policy,
            changed_files,
            enabled_languages,
            &crate::config::RustLanguageConfig::default(),
            &crate::config::LanguagesConfig::default(),
        )
    }

    /// `language_config` carries the preview adapters' generated-name and
    /// excluded-directory authorities, so the partition never budgets, selects
    /// or names over-limit a preview file no adapter would count (#13641).
    pub(crate) fn analyze_diff_for_languages_with_rust_config(
        &self,
        options: &AnalysisOptions,
        oracle_policy: &OraclePolicy,
        changed_files: &[ChangedFile],
        enabled_languages: &[LanguageId],
        rust_config: &crate::config::RustLanguageConfig,
        language_config: &crate::config::LanguagesConfig,
    ) -> Result<LanguageDiffResult, String> {
        let _syntax_memo = crate::analysis::syntax::run_memo::enter();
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
                rust_match_arm_scope: None,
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
        // #8547: when the dependent-scope admission probe already built
        // the changed packages' index, reuse it as the main index: only
        // the admitted extras (and any file whose bytes moved since the
        // probe read them) are parsed, through the same fact cache, and
        // post-processing re-runs once over the merged index. Without an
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
        rust_consumed_sources.file_fact_cache = Some(cached.file_fact_cache.clone());
        let mut index = cached.index;
        // #14700: within one `ripr check`, this index owns each limitation
        // family; a scoped inventory index built later stays silent.
        rust_index::eprint_index_limit_disclosures(&index);
        rust_index::apply_oracle_policy(&mut index, oracle_policy);
        // #13703: keep raw bytes only for files whose indexed text differs;
        // origin capture borrows the rest from the index.
        let loaded_files = origin_sources(loaded_files, &index);
        let property_macro_mentions =
            oracles::PropertyMacroMentionIndex::new(&index, &options.root);
        // #8387: tests this diff adds or changes lead their relation tier.
        // Ranking only; nothing is admitted or lifted.
        let diff_touched = classify::DiffTouchedTests::from_changed_files(
            &analyzable_changed_files,
            index.tests().iter(),
        );
        let transitive_reach = classify::TransitiveReachIndex::new(&index);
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
        let dependency_edges =
            dependency_adjacency
                .as_ref()
                .map(|adjacency| classify::DependencyEdgeContext {
                    test_host_manifests: Default::default(),
                    adjacency,
                    manifest_dir_prefixes: &manifest_dir_prefixes,
                    index: &index,
                    unindexed_manifests: &unindexed_manifests,
                    root: &options.root,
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
        let mut verification_only_files: Vec<(String, usize)> = Vec::new();
        let mut panicked_files: BTreeSet<PathBuf> = BTreeSet::new();
        for changed in analyzable_changed_files
            .iter()
            .filter(|file| self.accepts_path(&file.path))
            .filter(|file| {
                partial_scope
                    .as_ref()
                    .is_none_or(|scope| scope.selects(&file.path))
            })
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
            if !workspace::seeds_diff_probes(&changed.path, &source_role_context) {
                continue;
            }
            // #4586: a changed file the working tree does not contain has no
            // owner in the disk-built index. Building a probe from the diff
            // text alone yields a false `no_static_path`.
            if absent_changed_set.contains(&workspace::normalize_path(&changed.path)) {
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
            let probes = analysis_probes::probes_for_file_with_relations(
                &options.root,
                changed,
                &index,
                &options.test_harnesses,
            );
            if !probes.is_empty() {
                files_with_findings.insert(changed.path.clone());
            }
            for seeded in probes {
                seeded.record_span(&mut parser_spans);
                candidate_lines.insert((
                    seeded.probe.location.file.clone(),
                    seeded.probe.location.line,
                ));
                cancellation::checkpoint()?;
                seeded_probes.push((changed, seeded));
            }
        }

        limitations.extend(verification_only_limitation(&verification_only_files)?);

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
            let related_test_candidate_index = classify::RelatedTestCandidateIndex::new(&index)
                .with_analysis_root(&options.root)
                .with_withheld_macro_bindings(std::mem::take(&mut withheld_macro_bindings))
                .with_diff_touched(diff_touched.clone())
                .with_changed_consts(classify::ChangedConsts::from_changed_files(
                    &analyzable_changed_files,
                ))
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
                .with_module_declarations(crate::analysis::diff::ModuleDeclarations::read(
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
                ));
            let token = cancellation::current_token();
            let overlay = committed_source::current_overlay();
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
                                        classifier::classify_probe_with_candidate_index_and_origins_with_direct_rows(
                                            &seeded.probe,
                                            &index,
                                            workspace_index_complete,
                                            dependency_edges.as_ref(),
                                            &related_test_candidate_index,
                                            &transitive_reach,
                                            seeded.propagation_origin.as_ref(),
                                            Some(&value_origins),
                                            Some(changed),
                                        )
                                    }));
                                match contained {
                                    Ok((finding, pre_cap_syntax_only)) => ClassifiedProbe::Classified(Box::new((finding, pre_cap_syntax_only))),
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
                Some(threads) => builder.num_threads(threads),
                None => builder,
            };
            match builder.build() {
                Ok(pool) => pool.install(|| {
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
                        seeded_probes
                            .par_iter()
                            .map_init(crate::analysis::syntax::run_memo::enter, |_, probe| {
                                classify_one(probe)
                            })
                            .collect()
                    }
                }),
                Err(_) => {
                    let _run_memo = crate::analysis::syntax::run_memo::enter();
                    seeded_probes.iter().map(classify_one).collect()
                }
            }
        };
        cancellation::checkpoint()?;

        {
            for ((changed, seeded), classified) in seeded_probes.into_iter().zip(classified) {
                let (mut finding, pre_cap_syntax_only) = match classified {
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
                        finding.base_line =
                            analysis_probes::resolve_probe_base_line(changed, &seeded.probe);
                        panicked_files.insert(changed.path.clone());
                        push_retained_finding(&mut findings, finding);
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
                finding.base_line = analysis_probes::resolve_probe_base_line(changed, &probe);
                // `language_status` is omitted for Rust per RIPR-SPEC-0026.
                // RIPR-SPEC-0114: when the direct-call classifier finds no related
                // test (no_static_path + empty related_tests), run the bounded
                // transitive-reach walk. If a candidate path is found, name the
                // limitation. Classification NEVER changes (fail-closed).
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
                let reach = match dependent_scope.as_mut() {
                    Some(scope)
                        if needs_no_static_path_limit(&finding)
                            || needs_proximity_reach_limit(&finding)
                            || needs_mixed_macro_reach_limit(&finding) =>
                    {
                        match owner_name_from_id(&probe.owner, &probe.location.file) {
                            Some(owner) => {
                                scope.reach_index(&owner, &index, narrow_limit, scope_limit)?
                            }
                            None => dependent_scope::ReachIndex::Main,
                        }
                    }
                    _ => dependent_scope::ReachIndex::Main,
                };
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
                            return Err("shared reach index reported but not held".to_string());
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
                        let mixed = needs_mixed_macro_reach_limit(&finding);
                        if needs_no_static_path_limit(&finding) || mixed {
                            dependent_scope::apply_reach_search_over_limit(
                                &mut finding,
                                &probe,
                                files,
                                limit,
                            );
                            if mixed {
                                unsearched_reach_next_step(&mut finding);
                            }
                        }
                    }
                }
                // #8999: after the witness searches, so a concrete pointer
                // they found stays; proc-macro `no_static_path` is unknown.
                classifier::withhold_proc_macro_no_path_as_unknown(&mut finding, &index);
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
                if let Some(edges) = &dependency_edges {
                    edges.disclose_dependent_test_host(&mut finding, &changed.path);
                }
                push_retained_finding(&mut findings, finding);
            }
        }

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

        let rust_match_arm_scope = crate::analysis::match_arm_scope::RustMatchArmScope::from_index(
            &options.root,
            &index,
            workspace_index_complete,
            &findings,
            &rust_consumed_sources,
        );
        Ok(LanguageDiffResult {
            rust_match_arm_scope,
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
                        layout_seeded_rust_paths.contains(*path)
                            && source_role_context.module_graph_orphans.contains(*path)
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
    // Recovery prose stays on one line for a name with a line break (#16455).
    let display = crate::terminal_text::prose_path_text(&path.to_string_lossy().replace('\\', "/"));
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
                    AnalysisRecoveryKind::InspectFailure,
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
                    AnalysisRecoveryKind::InspectFailure,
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

/// Outcome of classifying one seeded probe on the classify pool (#11116).
enum ClassifiedProbe {
    Classified(Box<(Finding, Option<bool>)>),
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
pub(crate) mod injected_classify_panic {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    static ARMED: Mutex<BTreeSet<(PathBuf, PathBuf)>> = Mutex::new(BTreeSet::new());

    /// Disarms on drop.
    pub(crate) struct Armed(PathBuf, PathBuf);

    impl Drop for Armed {
        fn drop(&mut self) {
            if let Ok(mut armed) = ARMED.lock() {
                armed.remove(&(self.0.clone(), self.1.clone()));
            }
        }
    }

    pub(crate) fn arm(root: &Path, file: &Path) -> Armed {
        let key = (root.to_path_buf(), file.to_path_buf());
        if let Ok(mut armed) = ARMED.lock() {
            armed.insert(key.clone());
        }
        Armed(key.0, key.1)
    }

    pub(super) fn fire(root: &Path, file: &Path) {
        let due = ARMED
            .lock()
            .map(|armed| armed.contains(&(root.to_path_buf(), file.to_path_buf())))
            .unwrap_or(false);
        if due {
            std::panic::resume_unwind(Box::new("injected classify panic (#11116)"));
        }
    }
}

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
                AnalysisRecoveryKind::InspectFailure,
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
                "{portable}: {reason}; lexical fallback emits no probe shapes and can lose \
                 this file's related tests, so its findings are incomplete."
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
mod tests {
    #[test]
    fn skipped_unreadable_path_keeps_the_workspace_index_incomplete() {
        use super::workspace_index_spans_workspace as spans;
        assert!(spans(3, 3, false));
        assert!(!spans(3, 3, true), "an unreadable competitor may exist");
        assert!(!spans(2, 3, false));
    }

    use super::{
        DIFF_CHANGED_RUST_LINE_LIMIT, DIFF_CHANGED_RUST_LINE_LIMIT_ENV, DIFF_INDEX_FILE_LIMIT,
        DIFF_INDEX_FILE_LIMIT_ENV, DIFF_NARROW_INDEX_FILES, DIFF_NARROW_INDEX_FILES_ENV,
        GeneratedRustSources, LanguageLineLimit, OverLimitFile, PARTIAL_DIFF_FILE_BUDGET_DEFAULT,
        PARTIAL_DIFF_FILE_BUDGET_ENV, PARTIAL_DIFF_LANGUAGE_TIER_VERSION,
        PARTIAL_DIFF_LINE_BUDGET_DEFAULT, PARTIAL_DIFF_LINE_BUDGET_ENV,
        PARTIAL_DIFF_SELECTION_VERSION, PartialDiffBudgets, PartialDiffScope,
        PartialDiffStopReason, PartialSelection, RustAdapter, apply_probe_and_oracle_limits,
        changed_rust_line_count, dependent_scope, diff_budget_languages,
        diff_changed_rust_line_limit_from_env, diff_identity_from_changed_files,
        diff_index_file_limit_from_env, diff_narrow_index_files_from_env,
        enforce_changed_rust_line_limit, enforce_changed_rust_line_limit_on_selection,
        is_binary_source_path, is_cargo_binary_invocation, is_diff_scope_oversized,
        is_generated_rust_file, is_generated_rust_file_with_patterns,
        limitations_for_absent_changed_files, partial_diff_budgets, partial_diff_budgets_from_env,
        partition_canonical_form, replace_witnessed_no_path_infection_summary,
        select_partial_diff_partition, select_partial_diff_partition_with_identity,
        select_partial_diff_scope, selection_with_open_files, sha256_hex,
        with_forced_diff_limit_env,
    };
    use crate::analysis::cancellation;
    use crate::analysis::diff::{ChangedFile, ChangedLine};
    use crate::analysis::facts::{FunctionSourceRole, FunctionSummary, RustIndex, TestFact};
    use crate::analysis::language::{LanguageAdapter, LanguageId};
    use crate::analysis::{AnalysisMode, AnalysisOptions, classify, diff, rust_index};
    use crate::config::OraclePolicy;
    use crate::domain::{
        ActivationEvidence, Confidence, DeltaKind, ExposureClass, Finding, OracleKind,
        OracleStrength, Probe, ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence,
        SourceLocation, StageEvidence, StageState, StaticLimitKind, SymbolId,
    };
    use std::env::VarError;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(name: &str) -> Result<PathBuf, String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("ripr-rust-adapter-{name}-{stamp}"));
        fs::create_dir_all(&root).map_err(|err| format!("create temp root failed: {err}"))?;
        Ok(root)
    }

    fn write(path: &Path, text: &str) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| format!("create parent failed: {err}"))?;
        }
        fs::write(path, text).map_err(|err| format!("write {} failed: {err}", path.display()))
    }

    #[test]
    fn diff_analysis_indexes_changed_tests_without_probing_them() -> Result<(), String> {
        assert!(!crate::analysis::rust_index::is_test_file(Path::new(
            "src/test_helper.rs"
        )));

        let root = temp_root("changed-tests-are-evidence")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='probe-authority'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write(
            &root.join("src/lib.rs"),
            "pub fn gate_state(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n\n#[cfg(test)]\nmod tests;\n",
        )?;
        // Declared, so cargo compiles the changed test file (#6979).
        write(&root.join("src/tests/mod.rs"), "mod gate_state_tests;\n")?;
        write(
            &root.join("src/tests/gate_state_tests.rs"),
            "#[test]\nfn exact_gate_state() {\n    assert_eq!(gate_state(true), true);\n}\n",
        )?;
        let changed_files = diff::parse_unified_diff(
            "diff --git a/src/lib.rs b/src/lib.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/src/lib.rs\n\
             @@ -0,0 +1,6 @@\n\
             +pub fn gate_state(flag: bool) -> bool {\n\
             +    if flag { true } else { false }\n\
             +}\n\
             +\n\
             +#[cfg(test)]\n\
             +mod tests;\n\
             diff --git a/src/tests/gate_state_tests.rs b/src/tests/gate_state_tests.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/src/tests/gate_state_tests.rs\n\
             @@ -0,0 +1,4 @@\n\
             +#[test]\n\
             +fn exact_gate_state() {\n\
             +    assert_eq!(gate_state(true), true);\n\
             +}\n",
        );

        let result = RustAdapter.analyze_diff(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &changed_files,
        )?;

        assert_eq!(
            result.changed_files, 2,
            "changed-file accounting must retain the test file"
        );
        assert!(
            result.findings.iter().all(|finding| {
                !finding
                    .probe
                    .location
                    .file
                    .to_string_lossy()
                    .replace('\\', "/")
                    .contains("/tests/")
            }),
            "test code must not become a production probe: {:?}",
            result.findings
        );
        assert!(
            result.findings.iter().any(|finding| {
                finding.related_tests.iter().any(|test| {
                    test.file
                        .to_string_lossy()
                        .replace('\\', "/")
                        .ends_with("src/tests/gate_state_tests.rs")
                })
            }),
            "changed test must remain indexed as related evidence: {:?}",
            result.findings
        );
        Ok(())
    }

    fn pricing_threshold_diff() -> &'static str {
        "diff --git a/src/lib.rs b/src/lib.rs\n\
         --- a/src/lib.rs\n\
         +++ b/src/lib.rs\n\
         @@ -1,3 +1,3 @@\n\
          pub fn discount(total: i32) -> i32 {\n\
         -    if total > 100 { total / 10 } else { 0 }\n\
         +    if total >= 100 { total / 10 } else { 0 }\n\
          }\n"
    }

    fn write_pricing_crate(root: &Path, include_lib: bool) -> Result<(), String> {
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='pricing'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write(
            &root.join("tests/t.rs"),
            "#[test]\nfn high_total_gets_discount() {\n    assert_eq!(pricing::discount(200), 20);\n}\n",
        )?;
        if include_lib {
            write(
                &root.join("src/lib.rs"),
                "pub fn discount(total: i32) -> i32 {\n    if total >= 100 { total / 10 } else { 0 }\n}\n",
            )?;
        }
        Ok(())
    }

    // #5268: the diff producer names the canonical gap identity from the
    // changed-line evidence it already holds, behind the finding's typed
    // static-limitation gate.
    #[test]
    fn diff_analysis_populates_the_canonical_gap_identity() -> Result<(), String> {
        let root = temp_root("canonical-gap-diff")?;
        write_pricing_crate(&root, true)?;
        let changed_files = diff::parse_unified_diff(pricing_threshold_diff());
        let result = RustAdapter.analyze_diff(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &changed_files,
        )?;
        let finding = result
            .findings
            .iter()
            .find(|finding| {
                finding.probe.owner.is_some() && finding.probe.family == ProbeFamily::Predicate
            })
            .ok_or_else(|| format!("missing owned predicate finding: {:?}", result.findings))?;
        let gap = finding
            .canonical_gap
            .as_ref()
            .ok_or_else(|| "the diff producer must populate the canonical gap".to_string())?;
        assert_eq!(gap.language, "rust");
        assert_eq!(gap.file, "src/lib.rs");
        assert_eq!(gap.owner, "discount");
        assert_eq!(gap.behavior_kind, "predicate_boundary");
        assert_eq!(gap.probe_kind, "predicate");
        // The changed comparison renders its equality boundary: the same
        // discriminator text the classifier's missing-discriminator
        // statement renders for the seam.
        assert_eq!(gap.normalized_discriminator, "total==100");
        assert_eq!(
            gap.id,
            "gap:rust:src/lib.rs:discount:predicate_boundary:predicate:total==100"
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn static_limited_finding_keeps_canonical_gap_none() -> Result<(), String> {
        // The macro-guarded value-propagation limitation is a typed static
        // limitation on the finding itself, so the canonical gap stays
        // withheld exactly like the Python producer withholds it — the MCP
        // readiness refusal stays `static_limitation`, not a language gap.
        let (root, result) = binding_value_crate(
            "canonical-gap-static-limited",
            3,
            "    let end = input.rfind(delim).map_or(0, |idx| idx);",
            "    let end = input.rfind(delim).map_or(1, |idx| idx);",
            "    ensure!(end == start);",
        )?;
        let finding = result
            .findings
            .iter()
            .find(|finding| finding.static_limit_kind.is_some())
            .ok_or_else(|| format!("missing static-limited finding: {:?}", result.findings))?;
        assert_eq!(
            finding
                .static_limit_kind
                .as_ref()
                .map(StaticLimitKind::as_str),
            Some("rust_value_propagation_unresolved")
        );
        assert!(
            finding.canonical_gap.is_none(),
            "a static-limited finding must keep canonical_gap None: {:?}",
            finding.canonical_gap
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn repo_operator_cap_uses_uncapped_direct_relations() -> Result<(), String> {
        for (label, named, ignored, call, lift) in [
            (
                "hidden-named",
                true,
                false,
                "let result = Money::add(Money(1), Money(1));\n        assert_eq!(result.0, 2);",
                true,
            ),
            ("operator-only", false, false, "", false),
            (
                "ignored-named",
                true,
                true,
                "let result = Money::add(Money(1), Money(1));\n        assert_eq!(result.0, 2);",
                false,
            ),
            (
                "foreign",
                true,
                false,
                "let n = 1i64.add(1);\n        assert_eq!(n, 2);",
                false,
            ),
            (
                "constructor",
                true,
                false,
                "let result = Money(1).add(Money(1));\n        assert_eq!(result.0, 2);",
                true,
            ),
            (
                "binding",
                true,
                false,
                "let money = Money(1);\n        let result = money.add(Money(1));\n        assert_eq!(result.0, 2);",
                true,
            ),
            (
                "mixed",
                true,
                false,
                "let n = 1i64.add(1);\n        let result = Money(1).add(Money(1));\n        assert_eq!(n, 2);\n        assert_eq!(result.0, 2);",
                true,
            ),
            (
                "type-path",
                true,
                false,
                "let result = Money::add(Money(1), Money(1));\n        assert_eq!(result.0, 2);",
                true,
            ),
        ] {
            let root = temp_root(label)?;
            fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
            fs::write(
                root.join("Cargo.toml"),
                "[package]\nname = \"repo-operator-cap\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
            ).map_err(|error| error.to_string())?;
            let mut source = "use std::ops::*;\n#[derive(Debug, Clone, Copy, PartialEq)]\npub struct Money(pub i64);\nimpl Add for Money {\n    type Output = Money;\n    fn add(self, other: Money) -> Money {\n        Self(other.0 + self.0)\n    }\n}\n#[cfg(test)] mod tests {\n    use super::*;\n".to_string();
            let count = if named && !ignored { 8 } else { 9 };
            // Each crowd row also calls a foreign `add`, so it ranks as near the
            // owner by name just like `zz_named` (#15026). The tie keeps name
            // order, and `zz_named` stays behind the cap.
            for n in 0..count {
                source.push_str(&format!("    #[test]\n    fn a{n:02}_operator() {{\n        let sum = Money(1) + Money(1);\n        let one = 0i64.add(1);\n        assert_eq!(sum.0, 2);\n        assert_eq!(one, 1);\n    }}\n"));
            }
            if named {
                source.push_str("    #[test]\n");
                if ignored {
                    source.push_str("    #[ignore]\n");
                }
                source.push_str(&format!("    fn zz_named() {{\n        let sum = Money(1) + Money(1);\n        {call}\n        assert_eq!(sum.0, 2);\n    }}\n"));
            }
            source.push_str("}\n");
            fs::write(root.join("src/lib.rs"), &source).map_err(|error| error.to_string())?;
            let options = AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            };
            let result = RustAdapter.analyze_repo(&options, &OraclePolicy::default())?;
            let findings: Vec<_> = result
                .findings
                .iter()
                .filter(|finding| finding.probe.expression == "Self(other.0 + self.0)")
                .collect();
            assert!(!findings.is_empty(), "{label}: expected operator findings");
            let files = vec![(PathBuf::from("src/lib.rs"), source.into_bytes())];
            let mut index =
                rust_index::build_analysis_index_from_loaded_files(&root, &files, &[])?.index;
            rust_index::apply_oracle_policy(&mut index, &OraclePolicy::default());
            for finding in findings {
                assert!(
                    finding
                        .related_tests_matched_total
                        .is_some_and(|total| total > 8),
                    "{label}"
                );
                assert_eq!(finding.related_tests.len(), 8, "{label}");
                assert!(
                    finding
                        .related_tests
                        .iter()
                        .all(|test| test.name != "zz_named"),
                    "{label}"
                );
                if lift {
                    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
                    assert!(finding.static_limit_kind.is_none(), "{label}");
                    let mut fallback = finding.clone();
                    assert!(
                        classify::withhold_implicit_call_gap(&mut fallback, &index, None),
                        "{label}"
                    );
                    assert_eq!(fallback.class, ExposureClass::StaticUnknown, "{label}");
                } else {
                    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{label}");
                    assert_eq!(
                        finding.static_limit_kind.map(|kind| kind.as_str()),
                        Some("rust_implicit_call_unresolved"),
                        "{label}"
                    );
                }
            }
            fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    #[test]
    fn repo_analysis_populates_the_canonical_gap_identity() -> Result<(), String> {
        let root = temp_root("canonical-gap-repo")?;
        write_pricing_crate(&root, true)?;
        let result = RustAdapter.analyze_repo(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
        )?;
        let finding = result
            .findings
            .iter()
            .find(|finding| finding.probe.owner.is_some())
            .ok_or_else(|| format!("missing owned repo finding: {:?}", result.findings))?;
        let gap = finding
            .canonical_gap
            .as_ref()
            .ok_or_else(|| "the repo producer must populate the canonical gap".to_string())?;
        assert_eq!(gap.language, "rust");
        assert_eq!(gap.file, "src/lib.rs");
        assert_eq!(gap.owner, "discount");
        assert_eq!(
            gap.id, "gap:rust:src/lib.rs:discount:predicate_boundary:predicate:total==100",
            "diff and repo producers must derive the same identity for the same seam"
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn repo_omits_generator_stimulus_but_keeps_product_gap() -> Result<(), String> {
        crate::testing::compiler_environment::plain(
            module_path!(),
            "repo_omits_generator_stimulus_but_keeps_product_gap",
            || {
                let root = temp_root("generator-repo-gap")?;
                write(
                    &root.join("Cargo.toml"),
                    "[package]\nname='generator'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nquickcheck='1'\n",
                )?;
                write(
                    &root.join("src/lib.rs"),
                    "use quickcheck::Arbitrary;\nstruct Pair(u8);\nimpl quickcheck::Arbitrary for Pair {\n    fn arbitrary(g: &mut quickcheck::Gen) -> Self {\n        Pair(u8::arbitrary(g).wrapping_add(2))\n    }\n}\npub fn product(a: u8) -> u8 {\n    a.wrapping_add(2)\n}\n",
                )?;
                let result =
                    RustAdapter.analyze_repo(&repo_options(&root), &OraclePolicy::default())?;
                assert!(
                    result.findings.iter().all(|f| f.probe.location.line != 5),
                    "generator evidence is not a repo-wide production subject: {:?}",
                    result.findings
                );
                let product: Vec<_> = result
                    .findings
                    .iter()
                    .filter(|f| f.probe.location.line == 9)
                    .collect();
                assert!(
                    !product.is_empty(),
                    "product subject must be seeded: {:?}",
                    result.findings
                );
                assert!(
                    product.iter().any(|f| f.canonical_gap.is_some()),
                    "ordinary product retains a canonical gap: {product:?}"
                );
                // The same source must be probeable when provider identity is not verified.
                write(
                    &root.join("Cargo.toml"),
                    "[package]\nname='generator'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nquickcheck={version='1',optional=true}\n",
                )?;
                let unverified =
                    RustAdapter.analyze_repo(&repo_options(&root), &OraclePolicy::default())?;
                assert!(
                    unverified
                        .findings
                        .iter()
                        .any(|f| f.probe.location.line == 5),
                    "unverified generator expression must be probeable: {:?}",
                    unverified.findings
                );
                fs::remove_dir_all(root).map_err(|error| error.to_string())?;
                Ok(())
            },
        )
    }

    fn repo_options(root: &Path) -> AnalysisOptions {
        AnalysisOptions {
            root: root.to_path_buf(),
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
        }
    }

    /// RIPR-SPEC-0369 (#12006): repository mode over a file with a `verus!`
    /// region names the limitation, as the diff path does, instead of
    /// reporting nothing. The finding stays non-actionable and credits no
    /// test; a file without the macro gets no such finding.
    #[test]
    fn repo_analysis_names_a_verus_region_limitation() -> Result<(), String> {
        let root = temp_root("verus-repo")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='vcrate'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write(
            &root.join("src/lib.rs"),
            "use vstd::prelude::*;\nverus! {\nfn inc(x: u32) -> (r: u32)\n    requires x < 100,\n    ensures r <= 200,\n{\n    x + 2\n}\n}\n",
        )?;
        write(
            &root.join("src/plain.rs"),
            "pub fn plain(x: u32) -> u32 {\n    x + 1\n}\n",
        )?;
        // An admitted guard fact (#10747) names the region instead of the generic
        // limitation line; either spelling is the verus disclosure.
        let names_verus = |line: &String| {
            line.contains("verus_macro_region_unsupported") || line.contains("verus_guard_fact:")
        };
        let result = RustAdapter.analyze_repo(&repo_options(&root), &OraclePolicy::default())?;
        let verus: Vec<&Finding> = result
            .findings
            .iter()
            .filter(|finding| finding.evidence.iter().any(&names_verus))
            .collect();
        assert_eq!(verus.len(), 1, "{:?}", result.findings);
        let finding = verus[0];
        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        assert_eq!(
            finding.static_limit_kind,
            Some(StaticLimitKind::UnsupportedSyntax)
        );
        assert_eq!(finding.probe.location.line, 2);
        assert!(finding.related_tests.is_empty(), "no test is credited");
        assert!(finding.canonical_gap.is_none(), "no repair target is named");
        assert!(
            finding
                .evidence
                .iter()
                .any(|line| line.contains("verus_guard_fact: owner=inc")),
            "{:?}",
            finding.evidence
        );
        assert!(
            finding
                .recommended_next_step
                .as_deref()
                .is_some_and(
                    |step| step.contains("Verus verifier") && step.contains("no test is requested")
                ),
            "{:?}",
            finding.recommended_next_step
        );
        // Negative control: the plain file gets no verus finding.
        assert!(
            result
                .findings
                .iter()
                .filter(|finding| finding.probe.location.file.ends_with("src/plain.rs"))
                .all(|finding| !finding.evidence.iter().any(&names_verus))
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    /// RIPR-SPEC-0369: repository mode yields no expression finding for text
    /// inside `verus! { .. }`; the macro token tree is not indexed as Rust.
    #[test]
    fn repo_analysis_excludes_verus_region_and_keeps_sibling_fn() -> Result<(), String> {
        let root = temp_root("verus-region-repo")?;
        fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"verus-repo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .map_err(|error| error.to_string())?;
        fs::write(
            root.join("src/lib.rs"),
            "use vstd::prelude::*;\nverus! {\nfn f(x: u32) -> (r: u32)\n    ensures r == x,\n{\n    if x > 5 { x } else { x }\n}\n}\nfn ordinary(n: usize) -> bool {\n    n >= 4\n}\n",
        )
        .map_err(|error| error.to_string())?;
        let result = RustAdapter.analyze_repo(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
        )?;
        fs::remove_dir_all(&root).map_err(|error| format!("remove fixture: {error}"))?;
        // Positive control: the ordinary fn after the block (line 10) proves the
        // file was indexed and probed, so the absence of region findings is
        // attributable to region exclusion (lines 2-8) and not a no-finding path.
        assert!(
            result.findings.iter().any(|f| f.probe.location.line == 10),
            "ordinary fn must still produce a finding: {:?}",
            result.findings
        );
        // The region may carry exactly the named StaticUnknown limitation
        // (#12006); no expression finding may come from the macro text.
        assert!(
            result
                .findings
                .iter()
                .filter(|f| (2..=8).contains(&f.probe.location.line))
                .all(|f| f.probe.family == ProbeFamily::StaticUnknown),
            "no expression finding inside the verus! region: {:?}",
            result.findings
        );
        Ok(())
    }

    /// #4586: a changed production file missing from the working tree
    /// (sparse checkout / local delete) must not become a clean
    /// `no_static_path`. The adapter withholds probes and names the file.
    #[test]
    fn analyze_diff_discloses_changed_file_absent_from_worktree() -> Result<(), String> {
        let root = temp_root("absent-worktree-lib")?;
        write_pricing_crate(&root, false)?;
        let changed_files = diff::parse_unified_diff(pricing_threshold_diff());
        assert_eq!(
            changed_files.len(),
            1,
            "fixture must parse the changed production file"
        );

        let result = RustAdapter.analyze_diff(
            &diff_options(root, AnalysisMode::Draft),
            &OraclePolicy::default(),
            &changed_files,
        )?;

        assert_eq!(
            result.changed_files, 1,
            "the absent file is still a changed Rust subject"
        );
        assert!(
            result.findings.iter().all(|finding| {
                finding.class != ExposureClass::NoStaticPath
                    && finding.class != ExposureClass::StaticUnknown
            }),
            "probes for the absent file must be withheld, not classified: {:?}",
            result.findings
        );
        let limitation = result
            .limitations
            .iter()
            .find(|limitation| {
                limitation.kind
                    == crate::analysis_outcome::AnalysisLimitationKind::ChangedFileAbsentFromWorktree
            })
            .ok_or_else(|| {
                format!(
                    "expected changed_file_absent_from_worktree, got {:?}",
                    result.limitations
                )
            })?;
        assert_eq!(limitation.path.as_deref(), Some("src/lib.rs"));
        assert_eq!(limitation.affected_items, Some(1));
        let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
        assert!(
            detail.contains("absent from the working tree"),
            "detail must name the limitation, got {detail:?}"
        );
        assert!(
            limitation.recovery.detail.contains("sparse checkout")
                && limitation.recovery.detail.contains("Check out"),
            "recovery must tell the operator to restore the file: {}",
            limitation.recovery.detail
        );
        Ok(())
    }

    /// #4586: a deep absent path must still produce the typed limitation.
    /// Embedding the path in `bounded_detail` would exceed 512 characters
    /// and abort the run.
    #[test]
    fn absent_file_limitation_survives_a_detail_over_budget_path() -> Result<(), String> {
        let deep = format!("src/{}missing.rs", "deep/".repeat(90));
        assert!(
            format!(
                "changed file `{deep}` is absent from the working tree (sparse checkout or local delete); probes for this file were withheld"
            )
            .chars()
            .count()
                > crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS,
            "fixture must exceed the detail budget when the path is interpolated"
        );
        let limitations = limitations_for_absent_changed_files(
            std::path::Path::new("/nonexistent-ripr-root"),
            &[std::path::PathBuf::from(&deep)],
        )?;
        assert_eq!(limitations.len(), 1);
        assert_eq!(limitations[0].path.as_deref(), Some(deep.as_str()));
        let detail = limitations[0].bounded_detail.as_deref().unwrap_or_default();
        assert!(
            detail.chars().count() <= crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS,
            "detail must stay bounded, got {} chars",
            detail.chars().count()
        );
        assert!(
            detail.contains("absent from the working tree"),
            "detail must still name the limitation: {detail}"
        );
        Ok(())
    }

    /// #4586 negative: the same change on disk is ordinary analysis,
    /// not an absent-worktree limitation.
    #[test]
    fn analyze_diff_does_not_name_absent_worktree_when_the_file_is_present() -> Result<(), String> {
        let root = temp_root("present-worktree-lib")?;
        write_pricing_crate(&root, true)?;
        let result = RustAdapter.analyze_diff(
            &diff_options(root, AnalysisMode::Draft),
            &OraclePolicy::default(),
            &diff::parse_unified_diff(pricing_threshold_diff()),
        )?;
        assert!(
            result.limitations.iter().all(|limitation| {
                limitation.kind
                    != crate::analysis_outcome::AnalysisLimitationKind::ChangedFileAbsentFromWorktree
            }),
            "present file must not emit the absent-worktree limitation: {:?}",
            result.limitations
        );
        assert!(
            !result.findings.is_empty(),
            "present changed production file must still produce findings"
        );
        Ok(())
    }

    /// #4586 mixed: analyze the file that is on disk; disclose only the
    /// sibling that is not.
    #[test]
    fn analyze_diff_keeps_present_files_when_a_sibling_is_absent() -> Result<(), String> {
        let root = temp_root("mixed-absent-sibling")?;
        write_pricing_crate(&root, true)?;
        write(
            &root.join("src/present.rs"),
            "pub fn present(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n",
        )?;
        let changed_files = diff::parse_unified_diff(
            "diff --git a/src/lib.rs b/src/lib.rs\n\
             --- a/src/lib.rs\n\
             +++ b/src/lib.rs\n\
             @@ -1,3 +1,3 @@\n\
              pub fn discount(total: i32) -> i32 {\n\
             -    if total > 100 { total / 10 } else { 0 }\n\
             +    if total >= 100 { total / 10 } else { 0 }\n\
              }\n\
             diff --git a/src/missing.rs b/src/missing.rs\n\
             --- a/src/missing.rs\n\
             +++ b/src/missing.rs\n\
             @@ -1,3 +1,3 @@\n\
              pub fn extra(flag: bool) -> bool {\n\
             -    if flag { true } else { false }\n\
             +    if flag { false } else { true }\n\
              }\n",
        );
        let result = RustAdapter.analyze_diff(
            &diff_options(root, AnalysisMode::Draft),
            &OraclePolicy::default(),
            &changed_files,
        )?;
        assert_eq!(result.changed_files, 2);
        assert_eq!(
            result
                .limitations
                .iter()
                .filter(|limitation| {
                    limitation.kind
                        == crate::analysis_outcome::AnalysisLimitationKind::ChangedFileAbsentFromWorktree
                })
                .count(),
            1
        );
        assert_eq!(
            result.limitations[0].path.as_deref(),
            Some("src/missing.rs")
        );
        assert!(
            result.findings.iter().any(|finding| {
                finding
                    .probe
                    .location
                    .file
                    .to_string_lossy()
                    .replace('\\', "/")
                    .ends_with("src/lib.rs")
            }),
            "the present sibling must still be classified: {:?}",
            result.findings
        );
        assert!(
            result.findings.iter().all(|finding| {
                !finding
                    .probe
                    .location
                    .file
                    .to_string_lossy()
                    .replace('\\', "/")
                    .ends_with("src/missing.rs")
            }),
            "the absent sibling must not receive a probe: {:?}",
            result.findings
        );
        Ok(())
    }

    // --- #2970 slice C: path-dependency diff-scope expansion ---

    fn diff_options(root: PathBuf, mode: AnalysisMode) -> AnalysisOptions {
        AnalysisOptions {
            root,
            base: None,
            diff_file: None,
            mode,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
        }
    }

    /// Writes the a <- b <- c path-dep workspace: `b` declares a path
    /// dependency on `a`, `c` declares one on `b`, and `b`'s integration test
    /// calls `a`'s changed owner. `with_edge = false` removes `b`'s edge and
    /// is the over-reach discriminator: scope must then stay `a`-only.
    fn write_path_dep_workspace(root: &Path, with_edge: bool) -> Result<(), String> {
        write(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"a\", \"b\", \"c\"]\nresolver = \"2\"\n",
        )?;
        write(
            &root.join("a/Cargo.toml"),
            "[package]\nname = \"scope_a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        let b_dependencies = if with_edge {
            "\n[dependencies]\nscope_a = { path = \"../a\" }\n"
        } else {
            ""
        };
        write(
            &root.join("b/Cargo.toml"),
            &format!(
                "[package]\nname = \"scope_b\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{b_dependencies}"
            ),
        )?;
        write(
            &root.join("c/Cargo.toml"),
            "[package]\nname = \"scope_c\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\nscope_b = { path = \"../b\" }\n",
        )?;
        write(
            &root.join("a/src/lib.rs"),
            "pub fn quarble_gauge(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n",
        )?;
        write(
            &root.join("b/src/lib.rs"),
            "pub fn relay(flag: bool) -> bool {\n    scope_a::quarble_gauge(flag)\n}\n",
        )?;
        write(
            &root.join("b/tests/quarble_gauge_tests.rs"),
            "#[test]\nfn quarble_gauge_holds() {\n    assert!(scope_a::quarble_gauge(true));\n}\n",
        )?;
        write(
            &root.join("c/src/lib.rs"),
            "pub fn forward(flag: bool) -> bool {\n    scope_b::relay(flag)\n}\n",
        )
    }

    fn changed_a_lib_diff() -> Vec<ChangedFile> {
        diff::parse_unified_diff(
            "diff --git a/a/src/lib.rs b/a/src/lib.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/a/src/lib.rs\n\
             @@ -0,0 +1,4 @@\n\
             +pub fn quarble_gauge(flag: bool) -> bool {\n\
             +    if flag { true } else { false }\n\
             +}\n",
        )
    }

    fn has_related_test(findings: &[Finding], test_file_suffix: &str) -> bool {
        findings.iter().any(|finding| {
            finding.related_tests.iter().any(|test| {
                test.file
                    .to_string_lossy()
                    .replace('\\', "/")
                    .ends_with(test_file_suffix)
            })
        })
    }

    fn has_related_test_in_b(findings: &[Finding]) -> bool {
        has_related_test(findings, "b/tests/quarble_gauge_tests.rs")
    }

    /// The slice C contract end to end: a Draft-mode diff that touches only
    /// crate `a` brings the tests of path-dependents `b` and `c` into scope,
    /// so `b`'s integration test that calls the changed owner is credited as
    /// related evidence. The reach must come from the dependency edge: a
    /// swapped forward/reverse adjacency fails here, because `a` declares no
    /// dependencies, so a forward walk from `a` reaches nothing and `b`'s
    /// test never enters the index.
    #[test]
    fn draft_diff_scope_reaches_path_dependent_tests_through_the_dependency_edge()
    -> Result<(), String> {
        let root = temp_root("path-dep-scope-reach")?;
        write_path_dep_workspace(&root, true)?;
        let changed_files = changed_a_lib_diff();

        let result = RustAdapter.analyze_diff(
            &diff_options(root, AnalysisMode::Draft),
            &OraclePolicy::default(),
            &changed_files,
        )?;

        assert!(
            !result.findings.is_empty(),
            "the changed owner must seed probes: {:?}",
            result.findings
        );
        assert!(
            has_related_test_in_b(&result.findings),
            "the dependent crate's test must become reachable related evidence: {:?}",
            result.findings
        );
        Ok(())
    }

    /// Over-reach discriminator: the same workspace without `b`'s dependency
    /// edge must not reach `b`. The index stays `a`-only, is therefore not
    /// workspace-complete, and the cross-crate test stays out fail-closed.
    #[test]
    fn draft_diff_scope_stays_narrow_without_the_path_dependency_edge() -> Result<(), String> {
        let root = temp_root("path-dep-scope-no-edge")?;
        write_path_dep_workspace(&root, false)?;
        let changed_files = changed_a_lib_diff();

        let result = RustAdapter.analyze_diff(
            &diff_options(root, AnalysisMode::Draft),
            &OraclePolicy::default(),
            &changed_files,
        )?;

        assert!(
            !result.findings.is_empty(),
            "the changed owner must seed probes: {:?}",
            result.findings
        );
        assert!(
            !has_related_test_in_b(&result.findings),
            "without the dependency edge the dependent test stays out of scope: {:?}",
            result.findings
        );
        Ok(())
    }

    /// Instant stays changed-files-only even with the dependency edge: the
    /// expansion participates only in the package-narrowing selections.
    #[test]
    fn instant_mode_does_not_expand_scope_through_path_dependencies() -> Result<(), String> {
        let root = temp_root("path-dep-scope-instant")?;
        write_path_dep_workspace(&root, true)?;
        let changed_files = changed_a_lib_diff();

        let result = RustAdapter.analyze_diff(
            &diff_options(root, AnalysisMode::Instant),
            &OraclePolicy::default(),
            &changed_files,
        )?;

        assert!(
            !result.findings.is_empty(),
            "the changed owner must seed probes: {:?}",
            result.findings
        );
        assert!(
            !has_related_test_in_b(&result.findings),
            "Instant stays changed-files-only; the dependent test stays out: {:?}",
            result.findings
        );
        Ok(())
    }

    /// #3616 review fix 1 end to end: a Draft diff that touches only a
    /// custom-target file (`[lib] path = "lib/core.rs"`, no heuristic
    /// package root) still expands its crate's path dependents. The
    /// manifest-inventory attribution seeds the owning package, the index
    /// spans the whole two-crate workspace, and the dependent's integration
    /// test is credited as related evidence through the #2971 uniqueness
    /// bypass. Without the attribution the index stays at the changed file
    /// alone and the dependent test stays out fail-closed. The supported
    /// production-like opt-in (#3283) is what makes the custom-target file
    /// seed probes at all.
    #[test]
    fn draft_diff_scope_expands_custom_target_files_to_their_path_dependents() -> Result<(), String>
    {
        let root = temp_root("path-dep-scope-custom-target")?;
        write(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"t\", \"u\"]\nresolver = \"2\"\n",
        )?;
        write(
            &root.join("t/Cargo.toml"),
            "[package]\nname = \"scope_t\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [lib]\npath = \"lib/core.rs\"\n",
        )?;
        write(
            &root.join("u/Cargo.toml"),
            "[package]\nname = \"scope_u\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\nscope_t = { path = \"../t\" }\n",
        )?;
        write(
            &root.join("t/lib/core.rs"),
            "pub fn quarble_gauge(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n",
        )?;
        write(
            &root.join("u/src/lib.rs"),
            "pub fn relay(flag: bool) -> bool {\n    scope_t::quarble_gauge(flag)\n}\n",
        )?;
        write(
            &root.join("u/tests/quarble_gauge_tests.rs"),
            "#[test]\nfn quarble_gauge_holds() {\n    assert!(scope_t::quarble_gauge(true));\n}\n",
        )?;
        let changed_files = diff::parse_unified_diff(
            "diff --git a/t/lib/core.rs b/t/lib/core.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/t/lib/core.rs\n\
             @@ -0,0 +1,4 @@\n\
             +pub fn quarble_gauge(flag: bool) -> bool {\n\
             +    if flag { true } else { false }\n\
             +}\n",
        );
        let mut production_like_targets = std::collections::BTreeSet::new();
        production_like_targets.insert(PathBuf::from("t/lib/core.rs"));
        let options = AnalysisOptions {
            production_like_targets,
            ..diff_options(root, AnalysisMode::Draft)
        };

        let result =
            RustAdapter.analyze_diff(&options, &OraclePolicy::default(), &changed_files)?;

        assert!(
            !result.findings.is_empty(),
            "the opted-in custom-target owner must seed probes: {:?}",
            result.findings
        );
        assert!(
            has_related_test(&result.findings, "u/tests/quarble_gauge_tests.rs"),
            "the dependent crate's test must become reachable through the attributed scope: {:?}",
            result.findings
        );
        Ok(())
    }

    /// The #5320 scope fixture: `a` holds the changed owner; `b` relays it
    /// and `c` relays `b`, each with an integration test, so the transitive
    /// witness runs through two dependent packages. `e` depends on `a` and
    /// carries `e_source`. `d` depends on nothing, so the full selection
    /// stays short of the workspace and narrowing applies.
    const GAUGE_TRAIT_SOURCE: &str = "pub trait Gauge {\n    fn base(&self) -> usize;\n\n    \
                                      fn tally(&self) -> usize {\n        self.base() + 1\n    }\n}\n\n\
                                      pub struct Meter;\n\nimpl Meter {\n    pub fn new() -> Self {\n        \
                                      Meter\n    }\n}\n\nimpl Gauge for Meter {\n    \
                                      fn base(&self) -> usize {\n        0\n    }\n}\n";

    fn write_dependent_scope_workspace(root: &Path, e_source: &str) -> Result<(), String> {
        let manifest = |name: &str, deps: &[&str]| {
            let mut text = format!(
                "[package]\nname = \"scope_{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"
            );
            if !deps.is_empty() {
                text.push_str("\n[dependencies]\n");
                for dep in deps {
                    text.push_str(&format!("scope_{dep} = {{ path = \"../{dep}\" }}\n"));
                }
            }
            text
        };
        write(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"a\", \"b\", \"c\", \"d\", \"e\"]\nresolver = \"2\"\n",
        )?;
        write(&root.join("a/Cargo.toml"), &manifest("a", &[]))?;
        write(&root.join("b/Cargo.toml"), &manifest("b", &["a"]))?;
        write(&root.join("c/Cargo.toml"), &manifest("c", &["b"]))?;
        write(&root.join("d/Cargo.toml"), &manifest("d", &[]))?;
        write(&root.join("e/Cargo.toml"), &manifest("e", &["a"]))?;
        write(
            &root.join("a/src/lib.rs"),
            "pub fn quarble_gauge(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n",
        )?;
        write(
            &root.join("b/src/lib.rs"),
            "pub fn relay(flag: bool) -> bool {\n    scope_a::quarble_gauge(flag)\n}\n",
        )?;
        write(
            &root.join("b/tests/relay_tests.rs"),
            "#[test]\nfn relay_holds() {\n    assert!(scope_b::relay(true));\n}\n",
        )?;
        write(
            &root.join("c/src/lib.rs"),
            "pub fn forward(flag: bool) -> bool {\n    scope_b::relay(flag)\n}\n",
        )?;
        write(
            &root.join("c/tests/forward_tests.rs"),
            "#[test]\nfn forward_holds() {\n    assert!(scope_c::forward(true));\n}\n",
        )?;
        write(
            &root.join("d/src/lib.rs"),
            "pub fn island() -> u8 {\n    2\n}\n",
        )?;
        write(&root.join("e/src/lib.rs"), e_source)?;
        write(
            &root.join("e/tests/e_tests.rs"),
            "#[test]\nfn e_holds() {\n    assert_eq!(scope_e::unrelated(), 1);\n}\n",
        )
    }

    /// #9278: past the reach-index cache capacity the run shares one
    /// full-selection index, so four owners with distinct caller closures
    /// build three indexes instead of four, with the findings unchanged.
    #[test]
    fn distinct_owner_closures_share_one_full_index_past_the_cache() -> Result<(), String> {
        use dependent_scope::DependentScopeMode;
        let root = temp_root("dependent-scope-shared-reach")?;
        let manifest = |name: &str, dep: Option<&str>| {
            let mut text = format!(
                "[package]\nname = \"scope_{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"
            );
            if let Some(dep) = dep {
                text.push_str(&format!(
                    "\n[dependencies]\nscope_{dep} = {{ path = \"../{dep}\" }}\n"
                ));
            }
            text
        };
        write(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"a\", \"b1\", \"b2\", \"b3\", \"b4\", \"d\"]\nresolver = \"2\"\n",
        )?;
        write(&root.join("a/Cargo.toml"), &manifest("a", None))?;
        write(&root.join("d/Cargo.toml"), &manifest("d", None))?;
        write(
            &root.join("d/src/lib.rs"),
            "pub fn island() -> u8 {\n    2\n}\n",
        )?;
        let mut owners = String::new();
        let mut diff = String::from(
            "diff --git a/a/src/lib.rs b/a/src/lib.rs\nnew file mode 100644\n--- /dev/null\n+++ b/a/src/lib.rs\n@@ -0,0 +1,12 @@\n",
        );
        for n in 1..=4 {
            let body = format!(
                "pub fn gauge_{n}(flag: bool) -> bool {{\n    if flag {{ true }} else {{ false }}\n}}\n"
            );
            for line in body.lines() {
                diff.push_str(&format!("+{line}\n"));
            }
            owners.push_str(&body);
            let dependent = format!("b{n}");
            write(
                &root.join(&dependent).join("Cargo.toml"),
                &manifest(&dependent, Some("a")),
            )?;
            write(
                &root.join(&dependent).join("src/lib.rs"),
                &format!(
                    "pub fn relay_{n}(flag: bool) -> bool {{\n    scope_a::gauge_{n}(flag)\n}}\n"
                ),
            )?;
            write(
                &root.join(&dependent).join("tests/relay_tests.rs"),
                &format!(
                    "#[test]\nfn relay_{n}_holds() {{\n    assert!(scope_{dependent}::relay_{n}(true));\n}}\n"
                ),
            )?;
        }
        write(&root.join("a/src/lib.rs"), &owners)?;
        let changed = diff::parse_unified_diff(&diff);
        let run = |mode| {
            dependent_scope::with_forced_mode(mode, || {
                let result = RustAdapter.analyze_diff(
                    &diff_options(root.clone(), AnalysisMode::Draft),
                    &OraclePolicy::default(),
                    &changed,
                )?;
                let unreached = result
                    .findings
                    .iter()
                    .filter(|finding| finding.class == ExposureClass::NoStaticPath)
                    .count();
                if unreached < 4 {
                    return Err(format!(
                        "every changed owner must be a no_static_path finding, got {unreached}"
                    ));
                }
                Ok::<_, String>((
                    format!("{:?}", result.findings),
                    dependent_scope::observed_reach_builds(),
                ))
            })
        };
        let (full, _) = run(DependentScopeMode::Full)?;
        // A full selection past the hard index limit keeps the bounded
        // per-closure cache: four closure builds, no shared index.
        let (capped, capped_builds) =
            dependent_scope::with_forced_hard_limit(1, || run(DependentScopeMode::NameAdmitted))?;
        assert_eq!(
            capped, full,
            "the hard-limit fallback must not change a finding"
        );
        assert_eq!(
            capped_builds, 4,
            "an oversized selection must not be indexed whole"
        );
        let (named, builds) = run(DependentScopeMode::NameAdmitted)?;
        assert_eq!(named, full, "the shared index must not change a finding");
        assert_eq!(
            builds, 3,
            "two cached closure indexes plus one shared full index, not one build per owner"
        );
        fs::remove_dir_all(&root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    /// Same-run reuse of the admission core (`reuse_cached_index_in_run`): a
    /// core that carries an unresolved property macro is rebuilt by ordinary
    /// reuse, so when the main files equal the core files the diff pipeline
    /// must serve the core as built (one index build), while an admitted
    /// dependent takes the ordinary path (more builds). Removing the same-run
    /// reuse makes the equal-files case build more than once.
    #[test]
    fn diff_pipeline_serves_the_admission_core_when_main_files_equal_core_files()
    -> Result<(), String> {
        use crate::analysis::facts::index_build_probe;
        use dependent_scope::DependentScopeMode;
        let builds_for = |name: &str, relay_mentions_changed: bool| -> Result<usize, String> {
            let root = temp_root(name)?;
            write(
                &root.join("Cargo.toml"),
                "[workspace]\nmembers = [\"a\", \"b\", \"d\"]\nresolver = \"2\"\n",
            )?;
            write(
                &root.join("a/Cargo.toml"),
                "[package]\nname = \"scope_a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            )?;
            write(
                &root.join("b/Cargo.toml"),
                "[package]\nname = \"scope_b\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
                 [dependencies]\nscope_a = { path = \"../a\" }\n",
            )?;
            write(
                &root.join("d/Cargo.toml"),
                "[package]\nname = \"scope_d\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            )?;
            write(
                &root.join("d/src/lib.rs"),
                "pub fn island() -> u8 {\n    2\n}\n",
            )?;
            write(
                &root.join("a/src/lib.rs"),
                "pub fn gauge_one(flag: bool) -> bool {\n    if flag { false } else { true }\n}\n",
            )?;
            // The unresolved property macro forces ordinary reuse to rebuild.
            write(
                &root.join("a/tests/props.rs"),
                "proptest::proptest! {\n    #[test]\n    fn gauge_holds(flag in proptest::bool::ANY) {\n        assert_eq!(scope_a::gauge_one(flag), !flag);\n    }\n}\n",
            )?;
            let relay = if relay_mentions_changed {
                "pub fn relay(flag: bool) -> bool {\n    scope_a::gauge_one(flag)\n}\n"
            } else {
                "pub fn relay(flag: bool) -> bool {\n    flag\n}\n"
            };
            write(&root.join("b/src/lib.rs"), relay)?;
            write(
                &root.join("b/tests/relay_tests.rs"),
                "#[test]\nfn relay_holds() {\n    assert!(scope_b::relay(true));\n}\n",
            )?;
            let changed = diff::parse_unified_diff(
                "diff --git a/a/src/lib.rs b/a/src/lib.rs\n\
                 --- a/a/src/lib.rs\n\
                 +++ b/a/src/lib.rs\n\
                 @@ -1,3 +1,3 @@\n\
                  pub fn gauge_one(flag: bool) -> bool {\n\
                 -    if flag { true } else { false }\n\
                 +    if flag { false } else { true }\n\
                  }\n",
            );
            let (result, builds) = index_build_probe::observe(|| {
                dependent_scope::with_forced_mode(DependentScopeMode::NameAdmitted, || {
                    RustAdapter.analyze_diff(
                        &diff_options(root.clone(), AnalysisMode::Draft),
                        &OraclePolicy::default(),
                        &changed,
                    )
                })
            });
            result?;
            fs::remove_dir_all(&root).map_err(|error| format!("remove fixture: {error}"))?;
            Ok(builds)
        };
        let equal = builds_for("same-run-core-equal", false)?;
        let widened = builds_for("same-run-core-widened", true)?;
        assert_eq!(
            equal, 1,
            "main files equal to the core files must serve the core as built"
        );
        assert!(
            widened > equal,
            "an admitted dependent must take the ordinary rebuild path, got {widened} builds"
        );
        Ok(())
    }

    /// #5464: two `no_static_path` findings that share one widened file set
    /// must build the reach graph once, not once per finding.
    #[test]
    fn widened_reach_structures_build_once_per_file_set() -> Result<(), String> {
        use crate::analysis::classify::TransitiveReachIndex;
        use dependent_scope::DependentScopeMode;
        let root = temp_root("5464-widened-reach-lookups")?;
        write(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"a\", \"b\"]\nresolver = \"2\"\n",
        )?;
        write(
            &root.join("a/Cargo.toml"),
            "[package]\nname = \"scope_a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write(
            &root.join("b/Cargo.toml"),
            "[package]\nname = \"scope_b\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\nscope_a = { path = \"../a\" }\n",
        )?;
        write(
            &root.join("a/src/lib.rs"),
            "pub fn gauge_one(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n\
             pub fn gauge_two(flag: bool) -> bool {\n    if flag { false } else { true }\n}\n",
        )?;
        write(
            &root.join("b/src/lib.rs"),
            "pub fn relay_one(flag: bool) -> bool {\n    scope_a::gauge_one(flag)\n}\n\
             pub fn relay_two(flag: bool) -> bool {\n    scope_a::gauge_two(flag)\n}\n",
        )?;
        write(
            &root.join("b/tests/unrelated.rs"),
            "#[test]\nfn unrelated_holds() {\n    assert!(scope_b::relay_one(false) && scope_b::relay_two(true));\n}\n",
        )?;
        let changed = diff::parse_unified_diff(
            "diff --git a/a/src/lib.rs b/a/src/lib.rs\n\
             --- a/a/src/lib.rs\n\
             +++ b/a/src/lib.rs\n\
             @@ -1,6 +1,6 @@\n\
              pub fn gauge_one(flag: bool) -> bool {\n\
             -    if flag { true } else { false }\n\
             +    if flag { false } else { true }\n\
              }\n\
              pub fn gauge_two(flag: bool) -> bool {\n\
             -    if flag { false } else { true }\n\
             +    if flag { true } else { false }\n\
              }\n",
        );
        let run = |mode: DependentScopeMode| {
            dependent_scope::with_forced_mode(mode, || {
                RustAdapter.analyze_diff(
                    &diff_options(root.clone(), AnalysisMode::Draft),
                    &OraclePolicy::default(),
                    &changed,
                )
            })
        };
        let full = run(DependentScopeMode::Full)?;
        let start = TransitiveReachIndex::graph_build_count();
        let named = run(DependentScopeMode::NameAdmitted)?;
        let no_static = named
            .findings
            .iter()
            .filter(|finding| finding.class == ExposureClass::NoStaticPath)
            .count();
        assert!(
            no_static >= 2,
            "expected at least two no_static_path findings for the changed branches, got {no_static}"
        );
        assert_eq!(
            format!("{:?}", named.findings),
            format!("{:?}", full.findings),
            "widened lookup caching must not change findings versus full selection"
        );
        assert_eq!(
            TransitiveReachIndex::graph_build_count() - start,
            1,
            "one widened file set must build one reach graph"
        );
        fs::remove_dir_all(&root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    const UNRELATED_E_SOURCE: &str = "pub fn unrelated() -> u8 {\n    1\n}\n";

    /// Debug-rendered findings, the narrowed main-index files (`None` when
    /// the run did not narrow) and the reach-widened files.
    type ScopedRun = (String, Option<Vec<PathBuf>>, Vec<PathBuf>);

    fn scoped_findings(
        root: &Path,
        mode: dependent_scope::DependentScopeMode,
    ) -> Result<ScopedRun, String> {
        dependent_scope::with_forced_mode(mode, || {
            let result = RustAdapter.analyze_diff(
                &diff_options(root.to_path_buf(), AnalysisMode::Draft),
                &OraclePolicy::default(),
                &changed_a_lib_diff(),
            )?;
            if result.findings.is_empty() {
                return Err("the changed owner must seed probes".to_string());
            }
            Ok((
                format!("{:?}", result.findings),
                dependent_scope::observed_main_files(),
                dependent_scope::observed_reach_files(),
            ))
        })
    }

    fn slash_paths(paths: &[PathBuf]) -> Vec<String> {
        paths
            .iter()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .collect()
    }

    /// #10191: exercise the real name-admission path, with a nonempty
    /// withheld binary, instead of only Ready's whole-workspace index.
    /// Credit agrees even when narrowed composition is an analyzer limit,
    /// while the full index establishes a real shadow (RIPR-SPEC-0240).
    #[test]
    fn binary_macro_boundaries_preserve_credit_with_withheld_binary() -> Result<(), String> {
        use dependent_scope::DependentScopeMode;
        for shared in [false, true] {
            let root = temp_root("binary-macro-dependent-scope")?;
            for (path, source) in [
                (
                    "Cargo.toml",
                    "[workspace]\nmembers=['a','b','island']\nresolver='2'\n",
                ),
                (
                    "a/Cargo.toml",
                    "[package]\nname='scope_a'\nversion='0.0.0'\nedition='2024'\n",
                ),
                ("a/src/lib.rs", "pub fn answer() -> u8 {\n    7\n}\n"),
                (
                    "b/Cargo.toml",
                    "[package]\nname='macro_binary'\nversion='0.0.0'\nedition='2024'\n[[bin]]\nname='parse'\npath='parse.rs'\n[dependencies]\nscope_a={path='../a'}\n",
                ),
                (
                    "b/parse.rs",
                    "#[macro_export]\nmacro_rules! assert_eq { ($($t:tt)*) => {} }\nfn main() {}\n",
                ),
                (
                    "island/Cargo.toml",
                    "[package]\nname='island'\nversion='0.0.0'\n",
                ),
                ("island/src/lib.rs", "pub fn unrelated() {}\n"),
            ] {
                write(&root.join(path), source)?;
            }
            let prefix = if shared {
                "#[macro_use]\n#[path = \"../../b/parse.rs\"]\nmod shadow;\n"
            } else {
                ""
            };
            write(
                &root.join("a/tests/pin.rs"),
                &format!(
                    "{prefix}use scope_a::answer;\n#[test]\nfn pin() {{ assert_eq!(answer(), 7); }}\n"
                ),
            )?;
            let changed = diff::parse_unified_diff(
                "diff --git a/a/src/lib.rs b/a/src/lib.rs\n--- a/a/src/lib.rs\n+++ b/a/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn answer() -> u8 {\n-    6\n+    7\n }\n",
            );
            let run = |mode| {
                dependent_scope::with_forced_mode(mode, || {
                    let result = RustAdapter.analyze_diff(
                        &diff_options(root.clone(), AnalysisMode::Draft),
                        &OraclePolicy::default(),
                        &changed,
                    )?;
                    let mut findings = result.findings.into_iter().filter(|finding| {
                        finding.probe.family == ProbeFamily::ReturnValue
                            && finding.probe.expression == "7"
                    });
                    let finding = findings.next().ok_or("missing changed return")?;
                    assert!(findings.next().is_none(), "one changed return");
                    Ok::<_, String>((finding, dependent_scope::observed_main_files()))
                })
            };
            let (full, full_main) = run(DependentScopeMode::Full)?;
            let (named, main) = run(DependentScopeMode::NameAdmitted)?;
            assert!(full_main.is_none(), "full control must not narrow");
            let main = slash_paths(&main.ok_or("named control must actually narrow")?);
            assert!(main.contains(&"a/tests/pin.rs".to_string()), "{main:?}");
            assert!(
                !main.contains(&"b/parse.rs".to_string()),
                "binary must be withheld: {main:?}"
            );
            assert_eq!(named.related_tests.len(), 1);
            assert_eq!(full.related_tests.len(), 1);
            if shared {
                assert_eq!(full.class, ExposureClass::ReachableUnrevealed);
                assert_eq!(named.class, ExposureClass::StaticUnknown);
                assert_eq!(
                    named.static_limit_kind,
                    Some(StaticLimitKind::RustAssertionContextUnresolved)
                );
                assert!(full.static_limit_kind.is_none());
                for finding in [&full, &named] {
                    assert_eq!(finding.ripr.reveal.observe.state, StageState::No);
                    assert_eq!(finding.ripr.reveal.discriminate.state, StageState::No);
                    let test = &finding.related_tests[0];
                    assert!(test.oracle.is_none());
                    assert_eq!(test.oracle_kind, OracleKind::Unknown);
                    assert_eq!(test.oracle_strength, OracleStrength::None);
                    // The full scope resolves the shadowing macro (inert); the
                    // name-admitted scope cannot read it, an analyzer limit
                    // (RIPR-SPEC-0221).
                    let expected_miss = if std::ptr::eq(finding, &full) {
                        crate::domain::RelatedTestMiss::AssertionInert
                    } else {
                        crate::domain::RelatedTestMiss::AssertionAdmissionUnproven
                    };
                    assert_eq!(test.miss, Some(expected_miss));
                }
            } else {
                for finding in [&full, &named] {
                    assert_eq!(finding.class, ExposureClass::Exposed);
                    assert_eq!(finding.ripr.reveal.observe.state, StageState::Yes);
                    assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Yes);
                    assert_eq!(
                        finding.related_tests[0].oracle_strength,
                        OracleStrength::Strong
                    );
                }
            }
            fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    /// #5320: the name-admitted scope indexes `a` plus the one dependent file
    /// that spells the owner, widens to the relay chain only for the
    /// no-static-path witness, and never loads `e`. Its findings equal the
    /// full reverse closure's. The core-only control (no admission, no
    /// widening) loses the witness, so the widening is load-bearing.
    #[test]
    fn dependent_scope_admits_callers_and_keeps_the_full_witness() -> Result<(), String> {
        use dependent_scope::DependentScopeMode;
        let root = temp_root("dependent-scope-witness")?;
        write_dependent_scope_workspace(&root, UNRELATED_E_SOURCE)?;

        let (full, full_main, _) = scoped_findings(&root, DependentScopeMode::Full)?;
        // Under the index limit the default keeps the full selection.
        let (auto, auto_main, _) = scoped_findings(&root, DependentScopeMode::Auto)?;
        assert_eq!(
            auto, full,
            "auto under the limit must equal the full closure"
        );
        assert!(auto_main.is_none(), "auto must not narrow under the limit");
        let (named, named_main, named_reach) =
            scoped_findings(&root, DependentScopeMode::NameAdmitted)?;
        let (core, _, _) = scoped_findings(&root, DependentScopeMode::CoreOnly)?;

        assert_eq!(full_main, None, "the full mode must not narrow");
        assert!(
            full.contains("relay_holds") && full.contains("RustIntegrationPublicApiPathUnresolved"),
            "fixture premise: the full index names the dependent witness: {full}"
        );
        assert_eq!(
            named, full,
            "name-admitted findings must equal the full closure's"
        );
        assert_ne!(core, full, "without widening the witness must be lost");

        let main = slash_paths(&named_main.ok_or("the named mode must narrow")?);
        assert_eq!(main, ["a/src/lib.rs", "b/src/lib.rs"], "main index");
        let reach = slash_paths(&named_reach);
        assert_eq!(
            reach,
            [
                "b/tests/relay_tests.rs",
                "c/src/lib.rs",
                "c/tests/forward_tests.rs"
            ],
            "reach widening follows the callers and their tests only"
        );
        Ok(())
    }

    /// #7542: a weak direct test in the changed package keeps reach Yes,
    /// but its dependent macro witness still needs the same narrowed-index
    /// widening as the full selection. CoreOnly is the load-bearing refusal.
    #[test]
    fn mixed_macro_witness_survives_dependent_scope_narrowing() -> Result<(), String> {
        use dependent_scope::DependentScopeMode;
        let root = temp_root("mixed-macro-scope")?;
        write_dependent_scope_workspace(&root, UNRELATED_E_SOURCE)?;
        write(
            &root.join("a/src/lib.rs"),
            "pub fn inner(x: i64) -> i64 {\n    3 * x\n}\n#[cfg(test)] mod tests { use super::*; #[test] fn inner_is_positive() { assert!(inner(2) > 0); } }\n",
        )?;
        write(
            &root.join("b/src/lib.rs"),
            "macro_rules! call_inner { ($x:expr) => { scope_a::inner($x) }; }\npub fn relay(x: i64) -> i64 { call_inner!(x) }\n",
        )?;
        write(
            &root.join("b/tests/relay_tests.rs"),
            "#[test] fn relay_triples() { assert_eq!(scope_b::relay(4), 12); }\n",
        )?;
        write(
            &root.join("c/src/lib.rs"),
            "pub fn forward(x: i64) -> i64 { scope_b::relay(x) }\n",
        )?;
        write(
            &root.join("c/tests/forward_tests.rs"),
            "#[test] fn forward_triples() { assert_eq!(scope_c::forward(4), 12); }\n",
        )?;
        let changed = diff::parse_unified_diff(
            "diff --git a/a/src/lib.rs b/a/src/lib.rs\n--- a/a/src/lib.rs\n+++ b/a/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn inner(x: i64) -> i64 {\n-    x * 3\n+    3 * x\n }\n",
        );
        let run = |mode| {
            dependent_scope::with_forced_mode(mode, || {
                let result = RustAdapter.analyze_diff(
                    &diff_options(root.clone(), AnalysisMode::Draft),
                    &OraclePolicy::default(),
                    &changed,
                )?;
                let finding = result
                    .findings
                    .into_iter()
                    .find(|f| f.probe.location.line == 2)
                    .ok_or("expected the changed inner return")?;
                Ok::<_, String>((
                    finding,
                    dependent_scope::observed_main_files(),
                    dependent_scope::observed_reach_files(),
                ))
            })
        };
        let (full, _, _) = run(DependentScopeMode::Full)?;
        assert_eq!(full.class, ExposureClass::WeaklyExposed);
        assert_eq!(full.ripr.reach.state, StageState::Yes);
        assert_eq!(
            full.static_limit_kind,
            Some(StaticLimitKind::RustMacroReachUnresolved)
        );
        let (named, main, widened) = run(DependentScopeMode::NameAdmitted)?;
        assert_eq!(format!("{named:?}"), format!("{full:?}"));
        let main = slash_paths(&main.ok_or("the named run must narrow")?);
        assert!(!main.iter().any(|p| p == "b/tests/relay_tests.rs"));
        assert!(
            slash_paths(&widened)
                .iter()
                .any(|p| p == "b/tests/relay_tests.rs")
        );
        let (core, _, _) = run(DependentScopeMode::CoreOnly)?;
        assert_eq!(core.ripr.reach.state, StageState::Yes);
        assert_eq!(core.static_limit_kind, None);

        // A budget refusal is not an empty macro search. No withheld file
        // was parsed, so name only the existing unsearched-route limit.
        let (over, _, _) =
            dependent_scope::with_forced_reach_limit(1, || run(DependentScopeMode::NameAdmitted))?;
        assert_eq!(dependent_scope::observed_reach_parses(), 0);
        assert_eq!(over.class, ExposureClass::WeaklyExposed);
        assert_eq!(format!("{:?}", over.ripr), format!("{:?}", core.ripr));
        assert_eq!(
            format!("{:?}", over.related_tests),
            format!("{:?}", core.related_tests)
        );
        assert!(!over.related_tests.is_empty());
        assert_eq!(
            over.static_limit_kind,
            Some(StaticLimitKind::RustTransitiveReachUnresolved)
        );
        assert!(
            over.stop_reasons
                .contains(&crate::domain::StopReason::TransitiveReachUnresolved)
        );
        assert!(
            over.evidence
                .iter()
                .any(|line| line.contains("did not search dependent packages"))
        );
        assert_eq!(
            over.missing,
            vec![
                StaticLimitKind::RustTransitiveReachUnresolved
                    .describe()
                    .to_string()
            ]
        );
        assert!(over.activation.missing_discriminators.is_empty());
        assert!(over.canonical_gap.is_none());
        let next = over.recommended_next_step.as_deref().unwrap_or("");
        assert!(
            next.contains("did not search") && next.contains("does not establish a missing test"),
            "{next}"
        );
        assert!(
            !next.contains("relay_triples") && !next.contains("Replace broad assertions"),
            "{next}"
        );

        // A concrete witness already in the main index keeps its macro
        // detail even when the dependent closure cannot be searched.
        let local = "pub fn inner(x: i64) -> i64 {\n    3 * x\n}\nmacro_rules! call_local { ($x:expr) => { inner($x) }; }\npub fn local_outer(x: i64) -> i64 { call_local!(x) }\n#[cfg(test)] mod tests { use super::*; #[test] fn inner_is_positive() { assert!(inner(2) > 0); } #[test] fn local_triples() { assert_eq!(local_outer(4), 12); } }\n";
        write(&root.join("a/src/lib.rs"), local)?;
        let (witnessed, _, _) =
            dependent_scope::with_forced_reach_limit(1, || run(DependentScopeMode::NameAdmitted))?;
        assert_eq!(dependent_scope::observed_reach_parses(), 0);
        assert_eq!(witnessed.class, ExposureClass::WeaklyExposed);
        assert_eq!(
            witnessed.static_limit_kind,
            Some(StaticLimitKind::RustMacroReachUnresolved)
        );
        assert!(
            witnessed
                .evidence
                .iter()
                .any(|line| line.contains("local_triples"))
        );
        assert!(
            !witnessed
                .evidence
                .iter()
                .any(|line| line.contains("did not search dependent packages"))
        );
        assert!(
            !witnessed
                .stop_reasons
                .contains(&crate::domain::StopReason::TransitiveReachUnresolved)
        );
        assert!(witnessed.canonical_gap.is_none());

        // A confirmed direct oracle never requests this missing search.
        write(
            &root.join("a/src/lib.rs"),
            &local.replace("assert!(inner(2) > 0)", "assert_eq!(inner(4), 12)"),
        )?;
        let (confirmed, _, _) =
            dependent_scope::with_forced_reach_limit(1, || run(DependentScopeMode::NameAdmitted))?;
        assert_eq!(confirmed.class, ExposureClass::Exposed);
        assert_eq!(confirmed.ripr.reveal.discriminate.state, StageState::Yes);
        assert_eq!(confirmed.static_limit_kind, None);

        // #7089 owns a direct call without a recognized oracle beside a
        // proximity-only oracle. Our mixed gate must leave the concrete
        // main-index assertion witness available at either reach budget.
        write(
            &root.join("a/src/lib.rs"),
            "pub fn inner(x: i64) -> i64 {\n    3 * x\n}\npub fn other(x: i64) -> i64 { x + 1 }\n#[cfg(test)] mod tests { use super::*; macro_rules! assert_rate { ($actual:expr, $expected:expr) => { if $actual != $expected { panic!(\"rate mismatch\"); } }; } #[test] fn rate_triples() { assert_rate!(inner(4), 12); } #[test] fn other_is_positive() { assert!(other(1) > 0); } }\n",
        )?;
        write(
            &root.join("b/src/lib.rs"),
            "pub fn relay(x: i64) -> i64 { scope_a::inner(x) }\n",
        )?;
        let (assertion, _, _) = run(DependentScopeMode::NameAdmitted)?;
        let (assertion_over, _, _) =
            dependent_scope::with_forced_reach_limit(1, || run(DependentScopeMode::NameAdmitted))?;
        for finding in [&assertion, &assertion_over] {
            let direct = finding
                .related_tests
                .iter()
                .find(|test| test.name == "rate_triples")
                .ok_or("the custom assertion must retain its direct test")?;
            assert_eq!(
                direct.relation_reason,
                Some(crate::domain::RelationReason::DirectOwnerCall)
            );
            assert!(direct.oracle.is_none());
            assert!(
                finding
                    .related_tests
                    .iter()
                    .any(|test| test.name == "other_is_positive" && test.oracle.is_some())
            );
            assert_eq!(finding.class, ExposureClass::WeaklyExposed);
            assert_eq!(
                finding.static_limit_kind,
                Some(StaticLimitKind::RustMacroWrappedAssertionUnresolved)
            );
            assert!(
                finding
                    .evidence
                    .iter()
                    .any(|line| line.contains("assert_rate!") && line.contains("rate_triples"))
            );
            assert!(
                !finding
                    .evidence
                    .iter()
                    .any(|line| line.contains("did not search dependent packages"))
            );
            assert!(finding.canonical_gap.is_none());
        }
        assert_eq!(dependent_scope::observed_reach_parses(), 0);
        assert_eq!(
            format!("{:?}", assertion.ripr),
            format!("{:?}", assertion_over.ripr)
        );
        assert_eq!(
            format!("{:?}", assertion.related_tests),
            format!("{:?}", assertion_over.related_tests)
        );
        fs::remove_dir_all(root).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// #5320: a dependent file that only names the owner (a function
    /// pointer, no call) keeps reach undecided in the full index. The
    /// name-admitted scope admits it and matches; the core-only control
    /// would drop it.
    #[test]
    fn dependent_scope_admits_a_bare_owner_mention() -> Result<(), String> {
        use dependent_scope::DependentScopeMode;
        let root = temp_root("dependent-scope-mention")?;
        write_dependent_scope_workspace(
            &root,
            "pub fn unrelated() -> u8 {\n    1\n}\n\npub fn pick() -> fn(bool) -> bool {\n    scope_a::quarble_gauge\n}\n",
        )?;

        let (full, _, _) = scoped_findings(&root, DependentScopeMode::Full)?;
        let (named, named_main, _) = scoped_findings(&root, DependentScopeMode::NameAdmitted)?;

        assert_eq!(
            named, full,
            "name-admitted findings must equal the full closure's"
        );
        let main = slash_paths(&named_main.ok_or("the named mode must narrow")?);
        assert!(
            main.contains(&"e/src/lib.rs".to_string()),
            "the mentioning file must be indexed: {main:?}"
        );
        assert!(
            !main.contains(&"e/tests/e_tests.rs".to_string()),
            "its unrelated test must stay out: {main:?}"
        );
        Ok(())
    }

    /// #5320: each owner's reach closure takes caller facts from every file
    /// it reaches, including files an earlier owner's closure admitted. Here
    /// `alpha`'s closure admits `c/src/lib.rs` first; `beta`'s witness runs
    /// through `hub_beta` in that same file to the test in `d`.
    #[test]
    fn dependent_scope_reach_closures_are_per_owner() -> Result<(), String> {
        use dependent_scope::DependentScopeMode;
        let root = temp_root("dependent-scope-per-owner")?;
        let manifest = |name: &str, dep: Option<&str>| {
            let mut text = format!(
                "[package]\nname = \"scope_{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"
            );
            if let Some(dep) = dep {
                text.push_str(&format!(
                    "\n[dependencies]\nscope_{dep} = {{ path = \"../{dep}\" }}\n"
                ));
            }
            text
        };
        write(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"a\", \"b\", \"c\", \"d\", \"e\"]\nresolver = \"2\"\n",
        )?;
        // `e` does not depend on `a`, so the selection is not the whole
        // workspace and narrowing applies.
        write(&root.join("e/Cargo.toml"), &manifest("e", None))?;
        write(&root.join("e/src/lib.rs"), UNRELATED_E_SOURCE)?;
        write(&root.join("a/Cargo.toml"), &manifest("a", None))?;
        write(&root.join("b/Cargo.toml"), &manifest("b", Some("a")))?;
        write(&root.join("c/Cargo.toml"), &manifest("c", Some("b")))?;
        write(&root.join("d/Cargo.toml"), &manifest("d", Some("c")))?;
        let a_source = "pub fn alpha(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n\n\
                        pub fn beta(flag: bool) -> bool {\n    if flag { false } else { true }\n}\n";
        write(&root.join("a/src/lib.rs"), a_source)?;
        write(
            &root.join("b/src/lib.rs"),
            "pub fn relay_alpha(flag: bool) -> bool {\n    scope_a::alpha(flag)\n}\n\n\
             pub fn relay_beta(flag: bool) -> bool {\n    scope_a::beta(flag)\n}\n",
        )?;
        write(
            &root.join("c/src/lib.rs"),
            "pub fn hub(flag: bool) -> bool {\n    scope_b::relay_alpha(flag)\n}\n\n\
             pub fn hub_beta(flag: bool) -> bool {\n    scope_b::relay_beta(flag)\n}\n",
        )?;
        write(
            &root.join("d/tests/hub_tests.rs"),
            "#[test]\nfn hub_beta_holds() {\n    assert!(scope_c::hub_beta(true) || true);\n}\n",
        )?;
        write(
            &root.join("d/src/lib.rs"),
            "pub fn island() -> u8 {\n    2\n}\n",
        )?;
        let diff = diff::parse_unified_diff(&format!(
            "diff --git a/a/src/lib.rs b/a/src/lib.rs\nnew file mode 100644\n--- /dev/null\n\
             +++ b/a/src/lib.rs\n@@ -0,0 +1,7 @@\n{}",
            a_source
                .lines()
                .map(|line| format!("+{line}\n"))
                .collect::<String>()
        ));
        let run = |mode| {
            dependent_scope::with_forced_mode(mode, || {
                RustAdapter
                    .analyze_diff(
                        &diff_options(root.clone(), AnalysisMode::Draft),
                        &OraclePolicy::default(),
                        &diff,
                    )
                    .map(|result| format!("{:?}", result.findings))
            })
        };
        let full = run(DependentScopeMode::Full)?;
        assert!(
            full.contains("hub_beta_holds"),
            "fixture premise: the full index names the beta witness: {full}"
        );
        let named = run(DependentScopeMode::NameAdmitted)?;
        assert_eq!(
            named, full,
            "name-admitted findings must equal the full closure's"
        );
        Ok(())
    }

    /// #5320: a default trait method's receivers come from every
    /// `impl <trait> for` block, and a test binding `let x = T::new()` pins
    /// `T` only when exactly one inherent `T::new` exists (see
    /// `a_trait_receiver_pins_only_through_its_one_constructor`). `c`
    /// declares a second `Meter::new` without spelling the trait or the
    /// owner, so only the trait receiver `Meter` admits it.
    #[test]
    fn dependent_scope_admits_trait_receiver_constructors() -> Result<(), String> {
        use dependent_scope::DependentScopeMode;
        let write_workspace = |root: &Path| -> Result<(), String> {
            let manifest = |name: &str, dep: Option<&str>| {
                let mut text = format!(
                    "[package]\nname = \"scope_{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"
                );
                if let Some(dep) = dep {
                    text.push_str(&format!(
                        "\n[dependencies]\nscope_{dep} = {{ path = \"../{dep}\" }}\n"
                    ));
                }
                text
            };
            write(
                &root.join("Cargo.toml"),
                "[workspace]\nmembers = [\"a\", \"b\", \"c\", \"e\"]\nresolver = \"2\"\n",
            )?;
            write(&root.join("a/Cargo.toml"), &manifest("a", None))?;
            write(&root.join("b/Cargo.toml"), &manifest("b", Some("a")))?;
            write(&root.join("c/Cargo.toml"), &manifest("c", Some("a")))?;
            write(&root.join("e/Cargo.toml"), &manifest("e", None))?;
            write(&root.join("e/src/lib.rs"), UNRELATED_E_SOURCE)?;
            write(&root.join("a/src/lib.rs"), GAUGE_TRAIT_SOURCE)?;
            write(
                &root.join("b/src/lib.rs"),
                "pub fn island() -> u8 {\n    2\n}\n",
            )?;
            write(
                &root.join("a/tests/meter_tests.rs"),
                "use scope_a::{Gauge, Meter};\n\n#[test]\nfn meter_tallies() {\n    \
                 let meter = Meter::new();\n    assert_eq!(meter.tally(), 1);\n}\n",
            )?;
            write(
                &root.join("c/src/lib.rs"),
                "pub struct Meter;\n\nimpl Meter {\n    pub fn new() -> Self {\n        Meter\n    }\n}\n",
            )
        };
        let diff = diff::parse_unified_diff(&format!(
            "diff --git a/a/src/lib.rs b/a/src/lib.rs\nnew file mode 100644\n--- /dev/null\n\
             +++ b/a/src/lib.rs\n@@ -0,0 +1,{} @@\n{}",
            GAUGE_TRAIT_SOURCE.lines().count(),
            GAUGE_TRAIT_SOURCE
                .lines()
                .map(|line| format!("+{line}\n"))
                .collect::<String>()
        ));
        let run = |root: &Path, mode| {
            dependent_scope::with_forced_mode(mode, || {
                RustAdapter
                    .analyze_diff(
                        &diff_options(root.to_path_buf(), AnalysisMode::Draft),
                        &OraclePolicy::default(),
                        &diff,
                    )
                    .map(|result| {
                        (
                            format!("{:?}", result.findings),
                            dependent_scope::observed_main_files(),
                        )
                    })
            })
        };

        let root = temp_root("dependent-scope-trait-receiver")?;
        write_workspace(&root)?;
        let (full, _) = run(&root, DependentScopeMode::Full)?;
        let (named, named_main) = run(&root, DependentScopeMode::NameAdmitted)?;
        assert_eq!(
            named, full,
            "name-admitted findings must equal the full closure's"
        );
        let main = slash_paths(&named_main.ok_or("the named mode must narrow")?);
        assert!(
            main.contains(&"c/src/lib.rs".to_string()),
            "the colliding constructor must be admitted: {main:?}"
        );
        assert!(
            !main.contains(&"b/src/lib.rs".to_string()),
            "a dependent file without the receiver stays withheld: {main:?}"
        );
        Ok(())
    }

    /// #5320: the reach scan reads a name next to a non-ASCII byte (a
    /// typographic-quoted doc mention) as a whole word, which keeps reach
    /// undecided in the full index. The admission spelling must agree, or
    /// the narrowed run would rule reach out and report `no_static_path`.
    #[test]
    fn dependent_scope_admits_a_typographic_quoted_mention() -> Result<(), String> {
        use dependent_scope::DependentScopeMode;
        let root = temp_root("dependent-scope-quoted-mention")?;
        write_dependent_scope_workspace(
            &root,
            "/// Wraps “quarble_gauge” for callers.\npub fn unrelated() -> u8 {\n    1\n}\n",
        )?;
        let (full, _, _) = scoped_findings(&root, DependentScopeMode::Full)?;
        let (named, named_main, _) = scoped_findings(&root, DependentScopeMode::NameAdmitted)?;
        assert_eq!(
            named, full,
            "name-admitted findings must equal the full closure's"
        );
        let main = slash_paths(&named_main.ok_or("the named mode must narrow")?);
        assert!(
            main.contains(&"e/src/lib.rs".to_string()),
            "the typographic-quoted mention must be admitted: {main:?}"
        );
        Ok(())
    }

    /// The narrowing threshold, not the memory guard, decides when Auto
    /// narrows and how far reach widening searches, and both values arrive
    /// through the real env lookups. A threshold of 2 under a generous
    /// guard narrows and names the 2-file threshold; the same threshold
    /// under a 1-file guard is clamped and the run is refused.
    #[test]
    fn auto_narrows_at_the_threshold_and_refuses_at_the_guard() -> Result<(), String> {
        use dependent_scope::DependentScopeMode;
        let root = temp_root("dependent-scope-narrow-threshold")?;
        write_dependent_scope_workspace(&root, UNRELATED_E_SOURCE)?;

        let (findings, main, _) = with_forced_diff_limit_env(
            &[
                (DIFF_INDEX_FILE_LIMIT_ENV, "100"),
                (DIFF_NARROW_INDEX_FILES_ENV, "2"),
            ],
            || scoped_findings(&root, DependentScopeMode::Auto),
        )?;
        let main = slash_paths(&main.ok_or("auto must narrow over the threshold")?);
        assert_eq!(main, ["a/src/lib.rs", "b/src/lib.rs"], "main index");
        assert!(
            findings.contains("over the 2-file narrowing threshold"),
            "reach search must stop at the narrowing threshold: {findings}"
        );

        let (unforced, unforced_main, _) =
            with_forced_diff_limit_env(&[(DIFF_INDEX_FILE_LIMIT_ENV, "100")], || {
                scoped_findings(&root, DependentScopeMode::Auto)
            })?;
        assert!(
            unforced_main.is_none(),
            "control: the default threshold keeps the full selection"
        );
        assert!(!unforced.contains("narrowing threshold"), "{unforced}");

        let refused = with_forced_diff_limit_env(
            &[
                (DIFF_INDEX_FILE_LIMIT_ENV, "1"),
                (DIFF_NARROW_INDEX_FILES_ENV, "2"),
            ],
            || scoped_findings(&root, DependentScopeMode::Auto),
        );
        match refused {
            Err(error) => assert!(is_diff_scope_oversized(&error), "{error}"),
            Ok(_) => return Err("a 1-file guard must refuse the run".to_string()),
        }
        Ok(())
    }

    /// A changed package over the memory guard is refused before narrowing
    /// builds its core index: narrowing keeps the changed packages whole, so
    /// no admission can make them fit.
    #[test]
    fn auto_refuses_a_core_over_the_guard_before_building_it() -> Result<(), String> {
        use dependent_scope::DependentScopeMode;
        let root = temp_root("dependent-scope-core-over-guard")?;
        write_dependent_scope_workspace(&root, UNRELATED_E_SOURCE)?;
        write(
            &root.join("a/src/extra.rs"),
            "pub fn extra() -> u8 {\n    2\n}\n",
        )?;

        let refused = with_forced_diff_limit_env(&[(DIFF_INDEX_FILE_LIMIT_ENV, "1")], || {
            scoped_findings(&root, DependentScopeMode::Auto)
        });
        match refused {
            Err(error) => assert!(
                is_diff_scope_oversized(&error) && error.starts_with("diff_scope_oversized: 2 "),
                "{error}"
            ),
            Ok(_) => return Err("a two-file core must not fit a 1-file guard".to_string()),
        }
        assert_eq!(
            dependent_scope::observed_main_files(),
            None,
            "the refusal must come before dependent admission runs"
        );
        Ok(())
    }

    /// #5320: an owner whose caller closure exceeds the limit names the
    /// unsearched reach only when the main index finds no witness itself,
    /// and (#5450) the closure stops before parsing past the limit. A
    /// test in the changed package that reaches the owner through a helper
    /// is a searched result and keeps its named witness; without that test
    /// the finding carries the over-limit note.
    #[test]
    fn dependent_scope_over_limit_keeps_a_main_index_witness() -> Result<(), String> {
        use dependent_scope::DependentScopeMode;
        let over_limit = |root: &Path| {
            dependent_scope::with_forced_reach_limit(1, || {
                scoped_findings(root, DependentScopeMode::NameAdmitted)
            })
            .map(|(findings, _, _)| findings)
        };
        let unsearched = "did not search dependent packages";

        let root = temp_root("dependent-scope-over-limit")?;
        write_dependent_scope_workspace(&root, UNRELATED_E_SOURCE)?;
        let plain = over_limit(&root)?;
        assert!(
            plain.contains(unsearched),
            "fixture premise: the closure is over the forced limit: {plain}"
        );
        // #5450: the closure stops at the first caller level that would pass
        // the limit, before parsing it, so no withheld file is indexed.
        assert_eq!(
            dependent_scope::observed_reach_parses(),
            0,
            "an over-limit closure must not parse its caller levels"
        );
        let searched = dependent_scope::with_forced_reach_limit(100, || {
            scoped_findings(&root, DependentScopeMode::NameAdmitted)
        })?;
        let full_parses = dependent_scope::observed_reach_parses();
        assert!(
            full_parses > 0 && !searched.0.contains(unsearched),
            "control: under a roomy limit the same closure admits and searches files"
        );
        // A limit one file short of the whole closure falls on a later caller
        // level: the levels before it are parsed, the crossing one is not.
        let main_files = searched.1.ok_or("the named mode must narrow")?.len();
        let between =
            dependent_scope::with_forced_reach_limit(main_files + full_parses - 1, || {
                scoped_findings(&root, DependentScopeMode::NameAdmitted)
            })?;
        let partial = dependent_scope::observed_reach_parses();
        assert!(
            between.0.contains(unsearched) && partial > 0 && partial < full_parses,
            "a later-level crossing parses only the levels before it: {partial} of {full_parses}"
        );

        let witnessed_root = temp_root("dependent-scope-over-limit-witnessed")?;
        write_dependent_scope_workspace(&witnessed_root, UNRELATED_E_SOURCE)?;
        write(
            &witnessed_root.join("a/src/lib.rs"),
            "pub fn quarble_gauge(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n\n\
             pub fn wrap(flag: bool) -> bool {\n    quarble_gauge(flag)\n}\n",
        )?;
        write(
            &witnessed_root.join("a/tests/wrap_tests.rs"),
            "#[test]\nfn wrap_holds() {\n    assert!(scope_a::wrap(true));\n}\n",
        )?;
        let witnessed = over_limit(&witnessed_root)?;
        assert!(
            witnessed.contains("wrap_holds"),
            "the main-index witness must be named: {witnessed}"
        );
        assert!(
            !witnessed.contains(unsearched),
            "a searched witness must not read as unsearched: {witnessed}"
        );
        Ok(())
    }

    /// #5450: the admission count includes the module parents the widened
    /// index loads. `c`'s caller sits in `c/src/hop.rs`, whose parent
    /// `c/src/lib.rs` spells no caller name, so only the module context
    /// brings it in. A limit equal to the raw closure is one short of the
    /// loaded files: the crossing level must stop before it is parsed.
    #[test]
    fn dependent_scope_over_limit_counts_module_parents() -> Result<(), String> {
        use dependent_scope::DependentScopeMode;
        let root = temp_root("dependent-scope-over-limit-module-parent")?;
        write_dependent_scope_workspace(&root, UNRELATED_E_SOURCE)?;
        write(&root.join("c/src/lib.rs"), "pub mod hop;\n")?;
        write(
            &root.join("c/src/hop.rs"),
            "pub fn forward(flag: bool) -> bool {\n    scope_b::relay(flag)\n}\n",
        )?;
        write(
            &root.join("c/tests/forward_tests.rs"),
            "#[test]\nfn forward_holds() {\n    assert!(scope_c::hop::forward(true));\n}\n",
        )?;
        let unsearched = "did not search dependent packages";

        let searched = dependent_scope::with_forced_reach_limit(100, || {
            scoped_findings(&root, DependentScopeMode::NameAdmitted)
        })?;
        let full_parses = dependent_scope::observed_reach_parses();
        let reach = slash_paths(&searched.2);
        assert!(
            !searched.0.contains(unsearched)
                && reach.contains(&"c/src/hop.rs".to_string())
                && !reach.contains(&"c/src/lib.rs".to_string()),
            "fixture premise: the closure reaches hop.rs but not its parent: {reach:?}"
        );
        let main = slash_paths(&searched.1.ok_or("the named mode must narrow")?);
        assert!(
            full_parses == reach.len() && !main.contains(&"c/src/lib.rs".to_string()),
            "fixture premise: one closure parsed once, the parent outside the main index: \
             {full_parses} parses, {reach:?}, {main:?}"
        );
        let main_files = main.len();
        let raw = dependent_scope::with_forced_reach_limit(main_files + full_parses, || {
            scoped_findings(&root, DependentScopeMode::NameAdmitted)
        })?;
        let partial = dependent_scope::observed_reach_parses();
        assert!(
            raw.0.contains(unsearched) && partial < full_parses,
            "the module parent must count before the crossing level is parsed: \
             {partial} of {full_parses}"
        );
        Ok(())
    }

    #[test]
    fn open_files_already_selected_count_once() {
        use std::collections::BTreeSet;
        let selected = [PathBuf::from("a/src/lib.rs"), PathBuf::from("b/src/lib.rs")];
        let open = [PathBuf::from("b/src/lib.rs"), PathBuf::from("c/src/lib.rs")]
            .into_iter()
            .collect::<BTreeSet<_>>();
        assert_eq!(selection_with_open_files(&selected, &open), 3);
        assert_eq!(selection_with_open_files(&selected, &BTreeSet::new()), 2);
    }

    /// #5320: the owner-pin macro-binding union spans every indexed file, so
    /// a dependent file's foreign glob import makes `vec!` ambiguous
    /// for the changed package's tests too. The narrowed scope withholds that
    /// file but folds its bindings in, so the equality-assertion decision
    /// matches the full closure's. The glob is load-bearing: without it the
    /// full closure decides differently.
    #[test]
    fn dependent_scope_folds_in_withheld_macro_bindings() -> Result<(), String> {
        use dependent_scope::DependentScopeMode;
        // `vec!` is a name a glob can bind; a glob cannot rebind the bare
        // `assert_eq!` (#16060).
        let gauge_test = "#[test]\nfn gauge_pins_both_arms() {\n    \
                          let _ = vec![0u8];\n    \
                          assert_eq!(scope_a::quarble_gauge(true), true);\n    \
                          assert_eq!(scope_a::quarble_gauge(false), false);\n}\n";
        // A re-exported glob is workspace-wide; a private one at a crate
        // root reaches only that crate (#5352), checked below.
        let glob_e = "pub use proptest::prelude::*;\n\npub fn unrelated() -> u8 {\n    1\n}\n";

        let root = temp_root("dependent-scope-macro-bindings")?;
        write_dependent_scope_workspace(&root, glob_e)?;
        write(&root.join("a/tests/gauge_tests.rs"), gauge_test)?;
        let (full, _, _) = scoped_findings(&root, DependentScopeMode::Full)?;
        let (named, named_main, _) = scoped_findings(&root, DependentScopeMode::NameAdmitted)?;
        assert_eq!(
            named, full,
            "name-admitted findings must equal the full closure's"
        );
        let main = slash_paths(&named_main.ok_or("the named mode must narrow")?);
        assert!(
            !main.contains(&"e/src/lib.rs".to_string()),
            "the glob file must stay withheld: {main:?}"
        );

        let plain_root = temp_root("dependent-scope-macro-bindings-plain")?;
        write_dependent_scope_workspace(&plain_root, UNRELATED_E_SOURCE)?;
        write(&plain_root.join("a/tests/gauge_tests.rs"), gauge_test)?;
        let (plain_full, _, _) = scoped_findings(&plain_root, DependentScopeMode::Full)?;
        // `scoped_findings` Debug-renders paths, so on Windows the text holds
        // the root with escaped (`\\`) separators that the raw `display()`
        // spelling never matches; normalize both spellings (#6983).
        let rooted = |text: &str, root: &Path| {
            let raw = root.display().to_string();
            let escaped = raw.replace('\\', "\\\\");
            text.replace(&escaped, "<root>").replace(&raw, "<root>")
        };
        assert_ne!(
            rooted(&plain_full, &plain_root),
            rooted(&full, &root),
            "the withheld glob must change the full closure's decision"
        );

        // #16060: a withheld foreign glob binds every name but the core
        // prelude macros, so the fold continues past it and a later withheld
        // import of `assert_eq` still reaches a plain `assert_eq!` test.
        let plain_test = gauge_test.replace("let _ = vec![0u8];\n    ", "");
        assert!(!plain_test.contains("vec!"), "{plain_test}");
        let later_root = temp_root("dependent-scope-macro-bindings-later")?;
        write_dependent_scope_workspace(
            &later_root,
            "pub use proptest::prelude::*;\nmod z;\n\npub fn unrelated() -> u8 {\n    1\n}\n",
        )?;
        write(
            &later_root.join("e/src/z.rs"),
            "pub use other::assert_eq;\n",
        )?;
        write(&later_root.join("a/tests/gauge_tests.rs"), &plain_test)?;
        let (later_full, _, _) = scoped_findings(&later_root, DependentScopeMode::Full)?;
        let (later_named, later_main, _) =
            scoped_findings(&later_root, DependentScopeMode::NameAdmitted)?;
        let later_main = slash_paths(&later_main.ok_or("the named mode must narrow")?);
        assert!(
            !later_main.contains(&"e/src/lib.rs".to_string())
                && !later_main.contains(&"e/src/z.rs".to_string()),
            "both e files must stay withheld: {later_main:?}"
        );
        assert_eq!(
            later_named, later_full,
            "a later withheld binding must count past the glob"
        );
        // Without the later import the glob alone leaves the plain
        // assertion credited, so the import is what decides.
        let glob_root = temp_root("dependent-scope-macro-bindings-glob-only")?;
        write_dependent_scope_workspace(&glob_root, glob_e)?;
        write(&glob_root.join("a/tests/gauge_tests.rs"), &plain_test)?;
        let (glob_full, _, _) = scoped_findings(&glob_root, DependentScopeMode::Full)?;
        let (glob_named, _, _) = scoped_findings(&glob_root, DependentScopeMode::NameAdmitted)?;
        assert_eq!(glob_named, glob_full);
        assert_ne!(
            rooted(&glob_full, &glob_root),
            rooted(&later_full, &later_root),
            "the later import must change the decision"
        );

        let private_root = temp_root("dependent-scope-macro-bindings-private")?;
        write_dependent_scope_workspace(
            &private_root,
            "use proptest::prelude::*;\n\npub fn unrelated() -> u8 {\n    1\n}\n",
        )?;
        write(&private_root.join("a/tests/gauge_tests.rs"), gauge_test)?;
        let (private_full, _, _) = scoped_findings(&private_root, DependentScopeMode::Full)?;
        let (private_named, private_main, _) =
            scoped_findings(&private_root, DependentScopeMode::NameAdmitted)?;
        let private_main = slash_paths(&private_main.ok_or("the named mode must narrow")?);
        assert!(
            !private_main.contains(&"e/src/lib.rs".to_string()),
            "the private glob's crate root must stay withheld: {private_main:?}"
        );
        assert_eq!(
            private_named, private_full,
            "a withheld crate root's private glob must be routed like the full closure's"
        );
        assert_eq!(
            rooted(&private_full, &private_root),
            rooted(&plain_full, &plain_root),
            "a private glob in another crate's root must not refuse this crate's tests"
        );

        // #6909: a `cfg_attr` path has no static target, so the full index
        // stops routing crate-local sites; the named mode must admit the
        // file rather than route its private glob from the withheld side.
        let path_root = temp_root("dependent-scope-macro-bindings-cfg-attr-path")?;
        write_dependent_scope_workspace(
            &path_root,
            "use proptest::prelude::*;\n\n#[cfg_attr(unix, path = \"unix.rs\")]\nmod platform;\n\n\
             pub fn unrelated() -> u8 {\n    1\n}\n",
        )?;
        write(&path_root.join("a/tests/gauge_tests.rs"), gauge_test)?;
        let (path_full, _, _) = scoped_findings(&path_root, DependentScopeMode::Full)?;
        let (path_named, path_main, _) =
            scoped_findings(&path_root, DependentScopeMode::NameAdmitted)?;
        let path_main = slash_paths(&path_main.ok_or("the named mode must narrow")?);
        assert!(
            path_main.contains(&"e/src/lib.rs".to_string()),
            "a `cfg_attr` path must admit its file: {path_main:?}"
        );
        assert_ne!(
            rooted(&path_full, &path_root),
            rooted(&plain_full, &plain_root),
            "fixture premise: the unresolvable path keeps the private glob workspace-wide"
        );
        assert_eq!(
            path_named, path_full,
            "a crate root with a `cfg_attr` path must be decided like the full closure"
        );
        Ok(())
    }

    /// #6919: withheld signals that disable crate-root routing in the full index
    /// must not leave named mode routing a withheld crate root by path alone.
    #[test]
    fn dependent_scope_named_routing_matches_full_for_withheld_gaps() -> Result<(), String> {
        use dependent_scope::DependentScopeMode;
        let gauge_test = "#[test]\nfn gauge_pins_both_arms() {\n    \
                          assert_eq!(scope_a::quarble_gauge(true), true);\n    \
                          assert_eq!(scope_a::quarble_gauge(false), false);\n}\n";
        let private_glob = "use proptest::prelude::*;\n\npub fn unrelated() -> u8 {\n    1\n}\n";

        let assert_named_equals_full =
            |e_source: &str, extra: &[(&str, &str)]| -> Result<(), String> {
                let root = temp_root("dependent-scope-6919")?;
                write_dependent_scope_workspace(&root, e_source)?;
                for (path, source) in extra {
                    write(&root.join(path), source)?;
                }
                write(&root.join("a/tests/gauge_tests.rs"), gauge_test)?;
                let (full, _, _) = scoped_findings(&root, DependentScopeMode::Full)?;
                let (named, _, _) = scoped_findings(&root, DependentScopeMode::NameAdmitted)?;
                assert_eq!(
                    named, full,
                    "name-admitted findings must equal the full closure's for {e_source:?}"
                );
                Ok(())
            };

        assert_named_equals_full(private_glob, &[("e/src/broken.rs", "fn broken( {")])?;
        assert_named_equals_full(
            &format!(
                "{private_glob}\n#[/*c*/ cfg_attr(unix, path = \"unix.rs\")]\nmod platform;\n"
            ),
            &[],
        )?;
        assert_named_equals_full(
            &format!("{private_glob}\n#[\u{00a0}path = \"unix.rs\"]\nmod platform;\n"),
            &[],
        )?;
        Ok(())
    }

    /// #5320: a changed root-package file has no package prefix, so the
    /// related-test package guard does not apply and any indexed test may
    /// relate by name. The full selection stays.
    #[test]
    fn dependent_scope_keeps_full_selection_for_a_root_package_owner() -> Result<(), String> {
        use dependent_scope::DependentScopeMode;
        let root = temp_root("dependent-scope-root-package")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname = \"scope_root\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [workspace]\nmembers = [\"b\", \"d\"]\n",
        )?;
        write(
            &root.join("b/Cargo.toml"),
            "[package]\nname = \"scope_b\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\nscope_root = { path = \"..\" }\n",
        )?;
        write(
            &root.join("d/Cargo.toml"),
            "[package]\nname = \"scope_d\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write(
            &root.join("src/lib.rs"),
            "pub fn quarble_gauge(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n",
        )?;
        write(
            &root.join("b/tests/quarble_gauge_tests.rs"),
            "#[test]\nfn quarble_gauge_holds() {\n    assert!(scope_root::quarble_gauge(true));\n}\n",
        )?;
        write(
            &root.join("d/src/lib.rs"),
            "pub fn island() -> u8 {\n    2\n}\n",
        )?;
        let diff = diff::parse_unified_diff(
            "diff --git a/src/lib.rs b/src/lib.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/src/lib.rs\n\
             @@ -0,0 +1,4 @@\n\
             +pub fn quarble_gauge(flag: bool) -> bool {\n\
             +    if flag { true } else { false }\n\
             +}\n",
        );

        dependent_scope::with_forced_mode(DependentScopeMode::NameAdmitted, || {
            RustAdapter.analyze_diff(
                &diff_options(root.clone(), AnalysisMode::Draft),
                &OraclePolicy::default(),
                &diff,
            )
        })?;
        assert_eq!(
            dependent_scope::observed_main_files(),
            None,
            "a root-package owner must keep the full selection"
        );
        Ok(())
    }

    #[test]
    fn diff_analysis_skips_direct_cfg_helpers_and_keeps_production_controls() -> Result<(), String>
    {
        let root = temp_root("direct-cfg-helper-role")?;
        let source = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/source-role-corpus/cases/direct_cfg_helpers/src/lib.rs"
        ));
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='direct-cfg-role'\nversion='0.1.0'\nedition='2021'\n",
        )?;
        write(&root.join("src/lib.rs"), source)?;
        let added = source
            .lines()
            .map(|line| format!("+{line}\n"))
            .collect::<String>();
        let patch = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/lib.rs\n@@ -0,0 +1,{} @@\n{added}",
            source.lines().count()
        );
        let changed = diff::parse_unified_diff(&patch);
        let result = RustAdapter.analyze_diff(
            &diff_options(root, AnalysisMode::Draft),
            &OraclePolicy::default(),
            &changed,
        )?;
        for name in [
            "production_lease",
            "alternative_control",
            "nontest_control",
            "lookalike_control",
        ] {
            assert!(
                result.findings.iter().any(|finding| finding
                    .probe
                    .owner
                    .as_ref()
                    .is_some_and(|owner| owner.0.ends_with(&format!("::{name}")))),
                "production control missing: {name}"
            );
        }
        for name in ["standalone_helper", "conjunct_helper", "inline_helper"] {
            assert!(
                result.findings.iter().all(|finding| finding
                    .probe
                    .owner
                    .as_ref()
                    .is_none_or(|owner| !owner.0.ends_with(&format!("::{name}")))),
                "test-only helper leaked into production findings: {name}"
            );
        }
        Ok(())
    }

    #[test]
    fn diff_analysis_skips_inline_cfg_test_helpers_but_keeps_production_controls()
    -> Result<(), String> {
        let root = temp_root("inline-cfg-test-second-role")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='inline-cfg-test-role'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write(
            &root.join("src/lib.rs"),
            "pub fn production_control(value: i32) -> Result<i32, String> {\n    if value < 0 { return Err(\"negative\".to_string()); }\n    Ok(value)\n}\n\n#[cfg(all(feature = \"slow\", test))]\nmod tests {\n    fn helper_returns_result(value: i32) -> Result<(), String> {\n        if value < 0 { return Err(\"negative\".to_string()); }\n        Ok(())\n    }\n\n    #[test]\n    fn equivalent_assertion() {\n        if helper_returns_result(1).is_err() { return; }\n    }\n}\npub mod test_helper;\n",
        )?;
        write(
            &root.join("src/test_helper.rs"),
            "pub fn production_helper(value: i32) -> i32 {\n    if value < 0 { 0 } else { value }\n}\n",
        )?;
        let changed_files = diff::parse_unified_diff(
            "diff --git a/src/lib.rs b/src/lib.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/lib.rs\n@@ -0,0 +1,18 @@\n+pub fn production_control(value: i32) -> Result<i32, String> {\n+    if value < 0 { return Err(\"negative\".to_string()); }\n+    Ok(value)\n+}\n+\n+#[cfg(all(feature = \"slow\", test))]\n+mod tests {\n+    fn helper_returns_result(value: i32) -> Result<(), String> {\n+        if value < 0 { return Err(\"negative\".to_string()); }\n+        Ok(())\n+    }\n+\n+    #[test]\n+    fn equivalent_assertion() {\n+        if helper_returns_result(1).is_err() { return; }\n+    }\n+}\n\n diff --git a/src/test_helper.rs b/src/test_helper.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/test_helper.rs\n@@ -0,0 +1,3 @@\n+pub fn production_helper(value: i32) -> i32 {\n+    if value < 0 { 0 } else { value }\n+}\n",
        );

        let result = RustAdapter.analyze_diff(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &changed_files,
        )?;

        assert!(
            result.findings.iter().any(|finding| {
                finding
                    .probe
                    .owner
                    .as_ref()
                    .is_some_and(|owner| owner.0.contains("production_control"))
            }),
            "production control must remain a finding: {:?}",
            result.findings
        );
        assert!(
            result.findings.iter().any(|finding| {
                finding
                    .probe
                    .owner
                    .as_ref()
                    .is_some_and(|owner| owner.0.contains("production_helper"))
            }),
            "src/test_helper.rs must remain production by semantic role: {:?}",
            result.findings
        );
        assert!(
            result.findings.iter().all(|finding| {
                !finding
                    .probe
                    .owner
                    .as_ref()
                    .is_some_and(|owner| owner.0.contains("tests::helper_returns_result"))
            }),
            "test-second cfg(all(...)) helper must not become a production finding: {:?}",
            result.findings
        );
        Ok(())
    }

    // RIPR-SPEC-0153 / #3695: exercise the composer and the production diff
    // adapter together, with an eligible field in every input diff.
    #[test]
    fn diff_analysis_ownerless_fields_follow_resolved_context() -> Result<(), String> {
        for (name, declarations, child_path, test_only, extra_source) in [
            (
                "module",
                "#[cfg(test)] mod support;\n",
                "src/support.rs",
                true,
                None,
            ),
            (
                "literal-path",
                "#[cfg(test)] #[path = \"support/shared.rs\"] mod support;\n",
                "src/support/shared.rs",
                true,
                None,
            ),
            (
                "transitive",
                "#[cfg(test)] mod outer;\n",
                "src/outer/support.rs",
                true,
                Some(("src/outer.rs", "mod support;\n")),
            ),
            (
                "production",
                "mod support;\n",
                "src/support.rs",
                false,
                None,
            ),
            (
                "mixed",
                "#[cfg(test)] mod support;\ninclude!(\"support.rs\");\n",
                "src/support.rs",
                false,
                None,
            ),
            ("missing-parent", "", "src/support.rs", false, None),
            (
                "lexical-fallback",
                "#[cfg(test)] mod support;\n",
                "src/support.rs",
                false,
                None,
            ),
            (
                "unresolved-ancestor",
                "mod outer;\n#[path = \"outer.rs\"] mod other;\n",
                "src/outer/support.rs",
                false,
                Some(("src/outer.rs", "#[cfg(test)] mod support;\n")),
            ),
        ] {
            let root = temp_root(&format!("ownerless-fields-{name}"))?;
            write(
                &root.join("Cargo.toml"),
                "[package]\nname='ownerless-fields'\nversion='0.1.0'\nedition='2024'\n",
            )?;
            write(
                &root.join("src/lib.rs"),
                &format!("{declarations}mod production;\n"),
            )?;
            if let Some((path, source)) = extra_source {
                write(&root.join(path), source)?;
            }
            let mut diff_text = String::new();
            for path in [child_path, "src/production.rs"] {
                let source = if name == "lexical-fallback" && path == child_path {
                    "struct Counter {\n    allowed: usize,\n}\nfn incomplete(\n"
                } else {
                    "struct Counter {\n    allowed: usize,\n}\n"
                };
                if name == "lexical-fallback"
                    && path == child_path
                    && crate::analysis::rust_index::RustSyntaxAdapter::summarize_file(
                        &crate::analysis::rust_index::RaRustSyntaxAdapter,
                        &root.join(path),
                        source,
                    )
                    .is_ok()
                {
                    return Err("fallback fixture unexpectedly parsed".to_string());
                }
                write(&root.join(path), source)?;
                diff_text.push_str(&format!(
                    "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,2 +1,3 @@\n struct Counter {{\n+    allowed: usize,\n }}\n"
                ));
            }
            let changed_files = diff::parse_unified_diff(&diff_text);
            if changed_files.len() != 2
                || changed_files.iter().any(|file| file.added_lines.len() != 1)
            {
                return Err(format!("{name}: expected two changed field inputs"));
            }
            let result = RustAdapter.analyze_diff(
                &AnalysisOptions {
                    root: root.clone(),
                    base: None,
                    diff_file: None,
                    mode: AnalysisMode::Ready,
                    resolved_subject_identity: None,
                    open_rust_index_paths: Default::default(),
                    include_unchanged_tests: true,
                    resolve_tsconfig_paths: false,
                    perl_facts_path: None,
                    perl_producer_failure: None,
                    git_timeout: None,
                    git_candidate: None,
                    production_like_targets: Default::default(),
                    test_harnesses: Vec::new(),
                },
                &OraclePolicy::default(),
                &changed_files,
            )?;
            // Source-role eligibility and syntax family are independent.
            // Valid declarations stay visible as unknown; malformed source
            // must retain the existing lexical field-construction fallback.
            let child_family = if name == "lexical-fallback" {
                ProbeFamily::FieldConstruction
            } else {
                ProbeFamily::StaticUnknown
            };
            for (path, expected_count, expected_family) in [
                ("src/production.rs", 1, ProbeFamily::StaticUnknown),
                // #4435: with no declaring module, rustc never compiles the
                // child, so it seeds nothing at all.
                (
                    child_path,
                    usize::from(!test_only && name != "missing-parent"),
                    child_family,
                ),
            ] {
                let expected_path = root.join(path);
                let findings = result
                    .findings
                    .iter()
                    .filter(|finding| finding.probe.location.file == expected_path)
                    .collect::<Vec<_>>();
                if findings.len() != expected_count {
                    return Err(format!(
                        "{name}: expected {expected_count} findings for {path}: {findings:?}"
                    ));
                }
                for finding in findings {
                    if finding.probe.family != expected_family
                        || finding.probe.location.line != 2
                        || finding.probe.expression != "allowed: usize,"
                    {
                        return Err(format!(
                            "{name}: wrong retained field identity for {path}: {finding:?}"
                        ));
                    }
                    if expected_family == ProbeFamily::StaticUnknown
                        && finding.class != ExposureClass::StaticUnknown
                    {
                        return Err(format!(
                            "{name}: declaration received exposure credit: {finding:?}"
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    // Shared end-to-end shape for the #3271/#3294 binding-value family:
    // a small crate whose changed `let` initializer feeds an equality
    // predicate in the same function, with exact-value tests touching
    // the boundary from both sides.
    fn binding_value_crate(
        name: &str,
        changed_line_number: usize,
        old_line: &str,
        changed_line: &str,
        predicate_line: &str,
    ) -> Result<
        (
            std::path::PathBuf,
            super::super::adapter::LanguageDiffResult,
        ),
        String,
    > {
        let root = temp_root(name)?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='value-propagation'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        let start_line = if changed_line_number == 2 {
            changed_line
        } else {
            "    let start = delim.chars().next().map_or(0, |ch| ch.len_utf8());"
        };
        let end_line = if changed_line_number == 3 {
            changed_line
        } else {
            "    let end = input.rfind(delim).map_or(0, |idx| idx);"
        };
        let source = format!(
            "pub fn split(input: &str, delim: &str) -> usize {{\n{start_line}\n{end_line}\n{predicate_line}\n    0\n}}\n"
        );
        write(&root.join("src/lib.rs"), &source)?;
        write(
            &root.join("tests/split.rs"),
            "#[test]\nfn empty_delimiter_splits_at_start() {\n    assert_eq!(split(\"abc\", \"\"), 1);\n}\n#[test]\nfn nonempty_delimiter_splits() {\n    assert_eq!(split(\"abc\", \"b\"), 0);\n}\n",
        )?;
        let diff_text = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{changed_line_number},1 +{changed_line_number},1 @@\n-{old_line}\n+{changed_line}\n"
        );
        let changed_files = diff::parse_unified_diff(&diff_text);
        let result = RustAdapter.analyze_diff(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &changed_files,
        )?;
        Ok((root, result))
    }

    // #3294: a changed binding that reaches its same-function equality
    // predicate directly retargets the probe to the predicate. The
    // finding is predicate-shaped and the generic changed-syntax limitation
    // is gone. These bare integration-test calls have no admitted import,
    // so operand provenance and its earliest-operation disclosure stay unknown.
    #[test]
    fn diff_analysis_retargets_changed_binding_to_predicate_use() -> Result<(), String> {
        let (root, result) = binding_value_crate(
            "rfind-binding-predicate",
            3,
            "    let end = input.rfind(delim).map_or(0, |idx| idx);",
            "    let end = input.rfind(delim).map_or(1, |idx| idx);",
            "    if end == start { return 1; }",
        )?;
        let finding = result
            .findings
            .iter()
            .find(|finding| {
                finding.probe.family == ProbeFamily::Predicate
                    && finding.probe.expression.contains("end == start")
            })
            .ok_or_else(|| format!("missing retargeted finding: {:?}", result.findings))?;
        assert_eq!(finding.probe.location.line, 4, "probe sits on the use");
        assert_ne!(finding.class, ExposureClass::StaticUnknown);
        assert!(finding.static_limit_kind.is_none());
        assert!(
            finding.evidence.iter().any(|line| line
                .contains("binding_predicate_relation: changed binding `end` initializer")),
            "relation evidence missing: {:?}",
            finding.evidence
        );
        assert_eq!(
            finding.ripr.infect.state,
            crate::domain::StageState::Unknown
        );
        assert!(
            finding.evidence.iter().any(|line| line.contains(
                "binding_predicate_value_unresolved: operand value of `end` unresolved at earliest initializer operation `.rfind(`"
            )),
            "earliest operation evidence missing: {:?}",
            finding.evidence
        );
        assert!(
            !result.findings.iter().any(|finding| finding
                .evidence
                .iter()
                .any(|line| line.contains("not mapped to a high-confidence probe family"))),
            "the generic changed-syntax limitation must be absent: {:?}",
            result.findings
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    // #3294: the same retarget for the `len_utf8` operand binding.
    #[test]
    fn diff_analysis_retargets_len_utf8_binding_to_predicate_use() -> Result<(), String> {
        let (root, result) = binding_value_crate(
            "len-utf8-binding-predicate",
            2,
            "    let start = delim.chars().next().map_or(0, |ch| ch.len_utf8());",
            "    let start = delim.chars().next().map_or(1, |ch| ch.len_utf8());",
            "    if end == start { return 1; }",
        )?;
        let finding = result
            .findings
            .iter()
            .find(|finding| {
                finding.probe.family == ProbeFamily::Predicate
                    && finding.probe.expression.contains("end == start")
            })
            .ok_or_else(|| format!("missing retargeted finding: {:?}", result.findings))?;
        assert_eq!(
            finding.ripr.infect.state,
            crate::domain::StageState::Unknown
        );
        assert!(
            finding
                .evidence
                .iter()
                .any(|line| line.starts_with("binding_predicate_relation:"))
        );
        assert!(
            finding.evidence.iter().any(|line| line.contains(
                "binding_predicate_value_unresolved: operand value of `start` unresolved at earliest initializer operation `.chars(`"
            )),
            "earliest operation evidence missing: {:?}",
            finding.evidence
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    // #3294: an initializer ripr cannot evaluate at all (`input.len()`)
    // still retargets — the predicate is named, the operand value stays
    // unresolved at the earliest call.
    #[test]
    fn diff_analysis_retargets_unbounded_initializer_naming_earliest_call() -> Result<(), String> {
        let (root, result) = binding_value_crate(
            "unbounded-binding-predicate",
            3,
            "    let end = input.rfind(delim).map_or(0, |idx| idx);",
            "    let end = input.len();",
            "    if end == start { return 1; }",
        )?;
        let finding = result
            .findings
            .iter()
            .find(|finding| {
                finding.probe.family == ProbeFamily::Predicate
                    && finding.probe.expression.contains("end == start")
            })
            .ok_or_else(|| format!("missing retargeted finding: {:?}", result.findings))?;
        assert!(
            finding.evidence.iter().any(|line| line.contains(
                "binding_predicate_value_unresolved: operand value of `end` unresolved at earliest initializer operation `input.len(`"
            )),
            "earliest call evidence missing: {:?}",
            finding.evidence
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    // #3295: the exact test inputs evaluate the changed and sibling
    // bindings, so the equality boundary is observed (infection yes at
    // the changed boundary) instead of `observed end values: unknown`.
    #[test]
    fn diff_analysis_evaluates_exact_boundary_from_test_inputs() -> Result<(), String> {
        let root = temp_root("exact-boundary-evaluation")?;
        write(
            &root.join("Cargo.toml"),
            "[package]
name='value-propagation'
version='0.1.0'
edition='2024'
",
        )?;
        write(
            &root.join("src/lib.rs"),
            "pub fn split_after(input: &str, delim: char) -> &str {
    let end = input.rfind(delim).map_or(1, |idx| idx);
    let start = delim.len_utf8();
    if end == start {
        &input[..end]
    } else {
        input
    }
}
",
        )?;
        write(
            &root.join("tests/split.rs"),
            "use value_propagation::split_after;
#[test]
fn absent_delimiter_boundary_returns_head() {
    assert_eq!(split_after(\"ab\", 'x'), \"a\");
}
",
        )?;
        let diff_text = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -2,1 +2,1 @@
-    let end = input.rfind(delim).map_or(0, |idx| idx);
+    let end = input.rfind(delim).map_or(1, |idx| idx);
";
        let changed_files = diff::parse_unified_diff(diff_text);
        let result = RustAdapter.analyze_diff(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &changed_files,
        )?;
        let finding = result
            .findings
            .iter()
            .find(|finding| {
                finding.probe.family == ProbeFamily::Predicate
                    && finding.probe.expression.contains("end == start")
            })
            .ok_or_else(|| format!("missing retargeted finding: {:?}", result.findings))?;
        assert_eq!(
            finding.ripr.infect.state,
            StageState::Yes,
            "the exact inputs end=1, start=1 observe the boundary: {finding:?}"
        );
        assert!(
            finding
                .activation
                .observed_values
                .iter()
                .any(|fact| fact.value == "end == start"),
            "the boundary equality must be an observed value: {:?}",
            finding.activation.observed_values
        );
        assert!(
            finding
                .activation
                .missing_discriminators
                .iter()
                .all(|fact| fact.value != "end == start"),
            "the boundary discriminator is no longer missing: {:?}",
            finding.activation.missing_discriminators
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    // #3271 stays the fallback for shapes #3294 cannot relate: a
    // predicate use behind a macro invocation is blocked by the
    // relation, so the generic static-unknown finding keeps the
    // value-propagation limitation.
    #[test]
    fn diff_analysis_keeps_value_propagation_limitation_for_macro_guarded_use() -> Result<(), String>
    {
        let (root, result) = binding_value_crate(
            "macro-guarded-value-limit",
            3,
            "    let end = input.rfind(delim).map_or(0, |idx| idx);",
            "    let end = input.rfind(delim).map_or(1, |idx| idx);",
            "    ensure!(end == start);",
        )?;
        let finding = result
            .findings
            .iter()
            .find(|finding| finding.probe.expression.contains("let end"))
            .ok_or_else(|| format!("missing changed binding finding: {:?}", result.findings))?;
        assert_eq!(finding.class, ExposureClass::StaticUnknown);
        assert_eq!(
            finding
                .static_limit_kind
                .as_ref()
                .map(StaticLimitKind::as_str),
            Some("rust_value_propagation_unresolved")
        );
        assert!(
            finding
                .evidence
                .iter()
                .any(|line| line.contains("analysis/rust-value-propagation"))
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn diff_index_file_limit_defaults_when_unset() {
        // Independent decision pin: the memory guard is 10,000 files and the
        // time-bounding narrowing threshold stays at the measured 1200. A
        // revert that folds them back together must fail here.
        assert_eq!(DIFF_INDEX_FILE_LIMIT, 10_000);
        assert_eq!(DIFF_NARROW_INDEX_FILES, 1200);
        assert_eq!(
            diff_index_file_limit_from_env(Err(VarError::NotPresent)),
            Ok(DIFF_INDEX_FILE_LIMIT)
        );
        assert_eq!(
            diff_narrow_index_files_from_env(Err(VarError::NotPresent), DIFF_INDEX_FILE_LIMIT),
            Ok(DIFF_NARROW_INDEX_FILES)
        );
    }

    #[test]
    fn diff_narrow_index_files_never_exceeds_the_hard_limit() {
        // A lowered hard limit keeps narrowing at or below it, as before
        // the split; a raised threshold is honoured up to the hard limit.
        assert_eq!(
            diff_narrow_index_files_from_env(Err(VarError::NotPresent), 40),
            Ok(40)
        );
        assert_eq!(
            diff_narrow_index_files_from_env(Ok("3000".to_string()), 2000),
            Ok(2000)
        );
        assert_eq!(
            diff_narrow_index_files_from_env(Ok(" 300 ".to_string()), 2000),
            Ok(300)
        );
        for bad in ["0", "lots"] {
            let result = diff_narrow_index_files_from_env(Ok(bad.to_string()), 2000);
            assert!(
                matches!(&result, Err(err) if err.contains(DIFF_NARROW_INDEX_FILES_ENV)
                    && err.contains("positive integer")),
                "{bad:?} must be rejected by name, got {result:?}"
            );
        }
    }

    #[test]
    fn diff_index_file_limit_parses_positive_override() {
        assert_eq!(
            diff_index_file_limit_from_env(Ok("  50 ".to_string())),
            Ok(50)
        );
    }

    fn rejection_message(value: &str) -> String {
        match diff_index_file_limit_from_env(Ok(value.to_string())) {
            Ok(parsed) => format!("expected rejection of {value:?}, got Ok({parsed})"),
            Err(message) => message,
        }
    }

    #[test]
    fn diff_index_file_limit_rejects_zero() {
        let message = rejection_message("0");
        assert!(message.contains("positive integer"), "got: {message}");
    }

    #[test]
    fn diff_index_file_limit_rejects_non_numeric() {
        let message = rejection_message("lots");
        assert!(message.contains("positive integer"), "got: {message}");
    }

    #[test]
    fn diff_index_file_limit_rejects_non_unicode() {
        let result = diff_index_file_limit_from_env(Err(VarError::NotUnicode("x".into())));
        assert!(
            matches!(&result, Err(err) if err.contains("valid UTF-8")),
            "non-unicode must error with a UTF-8 message, got {result:?}"
        );
    }

    #[test]
    fn diff_changed_rust_line_limit_defaults_when_unset() -> Result<(), String> {
        let parsed = diff_changed_rust_line_limit_from_env(Err(VarError::NotPresent))?;
        if parsed != DIFF_CHANGED_RUST_LINE_LIMIT {
            return Err(format!(
                "expected default {DIFF_CHANGED_RUST_LINE_LIMIT}, got {parsed}"
            ));
        }
        Ok(())
    }

    #[test]
    fn diff_changed_rust_line_limit_parses_positive_override() -> Result<(), String> {
        let parsed = diff_changed_rust_line_limit_from_env(Ok("  1500 ".to_string()))?;
        if parsed != 1500 {
            return Err(format!("expected parsed limit 1500, got {parsed}"));
        }
        Ok(())
    }

    #[test]
    fn changed_rust_line_count_ignores_non_rust_paths() -> Result<(), String> {
        let files = vec![
            changed_file("src/lib.rs", 2, 1),
            changed_file("tests/example.test.ts", 30, 30),
        ];

        let count = changed_rust_line_count(&files);
        if count != 3 {
            return Err(format!(
                "expected only Rust changed lines to count, got {count}"
            ));
        }
        Ok(())
    }

    #[test]
    fn changed_rust_line_guard_measures_the_selected_partition() -> Result<(), String> {
        // #13641: three 2-line files (6 lines) exceed a 4-line guard, but the
        // budgets clamped to that guard select a partition within it, so the
        // run degrades into limited_partial_scope instead of refusing.
        let files = vec![
            changed_file("src/a.rs", 1, 1),
            changed_file("src/b.rs", 1, 1),
            changed_file("src/c.rs", 1, 1),
        ];
        assert!(enforce_changed_rust_line_limit(&files, 4).is_err());
        let clamped = partial_diff_budgets_from_env(
            Err(std::env::VarError::NotPresent),
            Err(std::env::VarError::NotPresent),
            DIFF_INDEX_FILE_LIMIT,
            4,
        )?;
        assert_eq!(clamped.line_budget, 4);
        assert_eq!(clamped.disclosures.len(), 1, "{:?}", clamped.disclosures);
        let scope = select_partial_diff_partition(&files, &clamped, ALL_LANGUAGES)
            .ok_or("an over-guard diff must select a partition")?;
        assert_eq!(scope.selected_files, vec!["src/a.rs", "src/b.rs"]);
        assert_eq!(scope.uninspected_files_lower_bound, 1);
        assert_eq!(scope.uninspected_changed_lines_lower_bound, 2);
        enforce_changed_rust_line_limit_on_selection(&files, Some(&scope), 4)?;
        // Without a partition the guard still measures the whole diff.
        assert!(enforce_changed_rust_line_limit_on_selection(&files, None, 4).is_err());

        // A first-sorting file that alone exceeds the guard is left out
        // instead of refusing, and the files that fit are still selected.
        let oversized_first = vec![
            changed_file("src/a.rs", 3, 2),
            changed_file("src/b.rs", 1, 0),
        ];
        let scope = select_partial_diff_partition(&oversized_first, &clamped, ALL_LANGUAGES)
            .ok_or("a fitting file beside an over-limit one must select a partition")?;
        assert_eq!(
            scope.stop_reason,
            PartialDiffStopReason::FileExceedsAnalysisLimit
        );
        assert_eq!(scope.stop_reason.as_str(), "file_exceeds_analysis_limit");
        assert_eq!(scope.selected_files, vec!["src/b.rs"]);
        assert_eq!(
            scope.over_limit_files,
            vec![OverLimitFile {
                path: "src/a.rs".to_string(),
                changed_lines: 5,
                limit: 4,
                limit_env: DIFF_CHANGED_RUST_LINE_LIMIT_ENV,
            }]
        );
        assert_eq!(scope.unselected_files, vec!["src/a.rs"]);
        assert_eq!(scope.uninspected_files_lower_bound, 1);
        assert_eq!(scope.uninspected_changed_lines_lower_bound, 5);
        assert_eq!(scope.whole_diff_budgets, None);
        assert!(
            scope
                .budget_disclosures
                .iter()
                .any(|disclosure| disclosure.starts_with(
                    "1 changed file(s) each exceed their language's changed-line limit on their \
                     own (largest: 5 changed lines over RIPR_MAX_DIFF_CHANGED_RUST_LINES=4)"
                )),
            "{:?}",
            scope.budget_disclosures
        );
        assert_eq!(
            scope.widen_instruction(),
            "raise RIPR_MAX_DIFF_CHANGED_RUST_LINES to at least 6 (1 file(s) exceed it on their \
             own) and RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 6, then re-run"
        );
        // The partial line budget is named once even when a budget stop and
        // an over-limit file both need it (#13641 review).
        let both = vec![
            changed_file("src/a.rs", 3, 2),
            changed_file("src/b.rs", 2, 0),
            changed_file("src/c.rs", 3, 0),
        ];
        let scope = select_partial_diff_partition(&both, &clamped, ALL_LANGUAGES)
            .ok_or("a budget stop beside an over-limit file must select a partition")?;
        assert_eq!(scope.stop_reason, PartialDiffStopReason::LineBudget);
        assert_eq!(
            scope
                .widen_instruction()
                .matches(PARTIAL_DIFF_LINE_BUDGET_ENV)
                .count(),
            1,
            "{}",
            scope.widen_instruction()
        );
        enforce_changed_rust_line_limit_on_selection(&oversized_first, Some(&scope), 4)?;

        // Nothing fits — one over-limit file alone, or several, all over —
        // is its own outcome and refuses explicitly; it never reads as a
        // full-scope run (#13641 review).
        for (label, nothing_fits) in [
            ("alone", vec![changed_file("src/a.rs", 3, 2)]),
            (
                "several",
                vec![
                    changed_file("src/a.rs", 3, 2),
                    changed_file("src/b.rs", 6, 0),
                    changed_file("src/c.rs", 5, 0),
                ],
            ),
        ] {
            let selection = select_partial_diff_partition_with_identity(
                &nothing_fits,
                &nothing_fits,
                &clamped,
                ALL_LANGUAGES,
            );
            let PartialSelection::NothingFits(files) = &selection else {
                return Err(format!("{label}: expected NothingFits, got {selection:?}"));
            };
            assert_eq!(files.len(), nothing_fits.len(), "{label}");
            let refusal = match selection.into_scope() {
                Ok(scope) => return Err(format!("{label}: must refuse, got {scope:?}")),
                Err(refusal) => refusal,
            };
            assert!(is_diff_scope_oversized(&refusal), "{label}: {refusal}");
            for needle in [
                "exceeds its language's changed-line limit on its own",
                "over the RIPR_MAX_DIFF_CHANGED_RUST_LINES limit (4)",
                "RIPR_MAX_DIFF_CHANGED_RUST_LINES=<number>",
                "--path <glob>",
            ] {
                assert!(refusal.contains(needle), "{label}: `{needle}` in {refusal}");
            }
            assert!(
                !refusal.contains("src/"),
                "{label}: no diff path echoed: {refusal}"
            );
        }

        // A file over the soft budget but within the limit keeps the
        // first-file exception: it is analyzed whole, never skipped.
        let roomy = PartialDiffBudgets {
            line_budget: 2,
            ..clamped
        };
        let within_limit = vec![
            changed_file("src/a.rs", 2, 1),
            changed_file("src/b.rs", 1, 0),
        ];
        let scope = select_partial_diff_partition(&within_limit, &roomy, ALL_LANGUAGES)
            .ok_or("an over-budget diff must select a partition")?;
        assert_eq!(
            scope.stop_reason,
            PartialDiffStopReason::LineBudgetExceededOnFirstFile
        );
        assert_eq!(scope.selected_files, vec!["src/a.rs"]);
        assert!(scope.over_limit_files.is_empty());
        Ok(())
    }

    #[test]
    fn a_lowered_limit_only_clamps_diffs_that_contain_its_language() -> Result<(), String> {
        // #13641 review: with Rust and Python enabled and the Python limit
        // lowered to 500, an 800-line Rust-only diff stays within every limit
        // that applies to it, so it must run at full scope. The same Rust
        // change beside a small Python file is clamped by the Python limit.
        let languages = [LanguageId::Rust, LanguageId::Python];
        let config = crate::config::LanguagesConfig::default();
        let rust_only = vec![changed_file("src/a.rs", 800, 0)];
        assert_eq!(
            diff_budget_languages(&rust_only, &languages, &config),
            vec![LanguageId::Rust]
        );
        let full = with_forced_diff_limit_env(
            &[(crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV, "500")],
            || select_partial_diff_scope(&rust_only, &languages, &config),
        )?;
        assert!(
            full.is_none(),
            "a Rust-only diff must not be partitioned by the Python limit: {full:?}"
        );
        let mixed = vec![
            changed_file("src/a.rs", 800, 0),
            changed_file("pkg/mod.py", 10, 0),
        ];
        let partial = with_forced_diff_limit_env(
            &[(crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV, "500")],
            || select_partial_diff_scope(&mixed, &languages, &config),
        )?
        .ok_or("a diff with a Python file is clamped by the Python limit")?;
        assert_eq!(partial.line_budget, 500);
        assert!(
            partial
                .widen_instruction()
                .contains(crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV),
            "{}",
            partial.widen_instruction()
        );
        Ok(())
    }

    #[test]
    fn each_file_is_judged_against_its_own_language_limit() -> Result<(), String> {
        // #13641 review: with the Python limit lowered to 500, an 800-line
        // `.py` beside small Rust files is over its own limit (not the Rust
        // one), left out, and named under the Python env.
        let budgets = with_forced_diff_limit_env(
            &[(crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV, "500")],
            || partial_diff_budgets(&[LanguageId::Rust, LanguageId::Python]),
        )?;
        assert_eq!(
            budgets.line_limit, 500,
            "clamped to the smallest language limit"
        );
        assert_eq!(budgets.line_budget, 500);
        let files = vec![
            changed_file("src/a.rs", 10, 0),
            changed_file("src/b.rs", 10, 0),
            changed_file("pkg/mod.py", 800, 0),
        ];
        let scope = select_partial_diff_partition(
            &files,
            &budgets,
            &[LanguageId::Rust, LanguageId::Python],
        )
        .ok_or("the over-limit Python file must leave a partial scope")?;
        assert_eq!(scope.selected_files, vec!["src/a.rs", "src/b.rs"]);
        assert_eq!(
            scope.stop_reason,
            PartialDiffStopReason::FileExceedsAnalysisLimit
        );
        assert_eq!(
            scope.over_limit_files,
            vec![OverLimitFile {
                path: "pkg/mod.py".to_string(),
                changed_lines: 800,
                limit: 500,
                limit_env: crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV,
            }]
        );
        assert!(
            scope
                .widen_instruction()
                .starts_with("raise RIPR_MAX_DIFF_CHANGED_PYTHON_LINES to at least 820"),
            "{}",
            scope.widen_instruction()
        );
        assert!(
            !scope
                .widen_instruction()
                .contains(DIFF_CHANGED_RUST_LINE_LIMIT_ENV),
            "{}",
            scope.widen_instruction()
        );
        // The same 800-line file is within the default 2,000-line Rust
        // limit, so judging it by the Rust limit (the pre-review behavior)
        // would have selected it.

        // A raised TypeScript limit admits a file over the Rust limit: it is
        // judged by its own limit and analyzed alone, never full scope.
        let raised = with_forced_diff_limit_env(
            &[(
                crate::analysis::DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV,
                "5000",
            )],
            || partial_diff_budgets(&[LanguageId::Rust, LanguageId::TypeScript]),
        )?;
        let ts = vec![
            changed_file("web/a.ts", 2_100, 0),
            changed_file("web/b.ts", 2_100, 0),
        ];
        let scope = select_partial_diff_partition(
            &ts,
            &raised,
            &[LanguageId::Rust, LanguageId::TypeScript],
        )
        .ok_or("two raised-limit TS files over the budget must be partial, not full scope")?;
        assert_eq!(scope.selected_files, vec!["web/a.ts"]);
        assert!(scope.over_limit_files.is_empty());
        // Under the default TS limit both are over it: nothing fits.
        let default_ts = partial_diff_budgets(&[LanguageId::Rust, LanguageId::TypeScript])?;
        assert!(matches!(
            select_partial_diff_partition_with_identity(
                &ts,
                &ts,
                &default_ts,
                &[LanguageId::Rust, LanguageId::TypeScript],
            ),
            PartialSelection::NothingFits(_)
        ));
        Ok(())
    }

    #[test]
    fn partial_budgets_read_only_enabled_language_limits() -> Result<(), String> {
        // #13641 review (F6): an invalid limit for a language the run does
        // not analyze cannot fail it; an enabled language's still does.
        let python_only = with_forced_diff_limit_env(
            &[(DIFF_CHANGED_RUST_LINE_LIMIT_ENV, "not-a-number")],
            || partial_diff_budgets(&[LanguageId::Python]),
        )?;
        assert_eq!(
            python_only.language_line_limits,
            vec![LanguageLineLimit {
                language: LanguageId::Python,
                limit: 2_000,
                env: crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV,
            }]
        );
        let rust_only = with_forced_diff_limit_env(
            &[(crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV, "0")],
            || partial_diff_budgets(&[LanguageId::Rust]),
        )?;
        assert_eq!(rust_only.line_limit, DIFF_CHANGED_RUST_LINE_LIMIT);
        if let Ok(budgets) = with_forced_diff_limit_env(
            &[(DIFF_CHANGED_RUST_LINE_LIMIT_ENV, "not-a-number")],
            || partial_diff_budgets(&[LanguageId::Rust]),
        ) {
            return Err(format!(
                "an invalid enabled-language limit must fail closed, got {budgets:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn generated_preview_files_are_never_partition_candidates() -> Result<(), String> {
        // #13641 review (N1): a preview file its adapter's generated-name
        // authority refuses is never counted by that adapter, so it neither
        // consumes the budget nor is named over its limit (advice to raise a
        // limit that can never admit it). Generated-only: the run proceeds.
        let languages = [LanguageId::Rust, LanguageId::Python];
        let budgets = partial_diff_budgets(&languages)?;
        let generated_only = vec![changed_file("pkg/generated_models.py", 2_001, 0)];
        let selection = select_partial_diff_partition_with_identity(
            &generated_only,
            &generated_only,
            &budgets,
            &languages,
        );
        assert_eq!(selection, PartialSelection::Fits);
        // Beside admitted files over the budget, it is still no candidate:
        // never selected, never over-limit, never counted as uninspected.
        let mixed = vec![
            changed_file("pkg/generated_models.py", 2_001, 0),
            changed_file("pkg/a.py", 800, 0),
            changed_file("pkg/b.py", 800, 0),
        ];
        let scope = select_partial_diff_partition(&mixed, &budgets, &languages)
            .ok_or("two admitted 800-line files over the budget must be partial")?;
        assert_eq!(scope.selected_files, vec!["pkg/a.py"]);
        assert!(scope.over_limit_files.is_empty(), "{scope:?}");
        assert_eq!(scope.uninspected_files_lower_bound, 1);
        assert!(
            !scope
                .unselected_files
                .contains(&"pkg/generated_models.py".to_string())
        );
        Ok(())
    }

    #[test]
    fn javascript_only_enablement_selects_javascript_files() -> Result<(), String> {
        // #13641 review (N2): `route` maps `.js` to the TypeScript adapter's
        // id, which a JavaScript-only run enables; its files are selectable.
        let languages = [LanguageId::JavaScript];
        let budgets = partial_diff_budgets(&languages)?;
        let files = vec![
            changed_file("web/a.js", 800, 0),
            changed_file("web/b.js", 800, 0),
            changed_file("web/c.js", 800, 0),
        ];
        let scope = select_partial_diff_partition(&files, &budgets, &languages)
            .ok_or("a JavaScript-only diff over the budget must be partial")?;
        assert_eq!(scope.selected_files, vec!["web/a.js"]);
        assert_eq!(scope.stop_reason, PartialDiffStopReason::LineBudget);
        Ok(())
    }

    /// The `{env} to at least {N}` minimum a widen instruction names.
    fn advised_minimum(instruction: &str, env: &str) -> Option<String> {
        let tail = instruction.split(&format!("{env} to at least ")).nth(1)?;
        Some(tail.chars().take_while(char::is_ascii_digit).collect())
    }

    #[test]
    fn widen_advice_raises_the_language_limit_that_clamps_the_line_budget() -> Result<(), String> {
        // #13641 review (N3): with the Python limit at 500 the line budget is
        // clamped to 500. Advice naming only a larger line budget would be
        // clamped back to the same partition on re-run; it must also name
        // the Python limit, and following it must widen the partition.
        let languages = [LanguageId::Rust, LanguageId::Python];
        let python_env = crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV;
        let files = vec![
            changed_file("src/a.rs", 300, 0),
            changed_file("pkg/a.py", 400, 0),
            changed_file("pkg/b.py", 400, 0),
        ];
        let budgets = with_forced_diff_limit_env(&[(python_env, "500")], || {
            partial_diff_budgets(&languages)
        })?;
        let scope = select_partial_diff_partition(&files, &budgets, &languages)
            .ok_or("the clamped run must be partial")?;
        assert_eq!(scope.selected_files, vec!["src/a.rs"]);
        let advice = scope.widen_instruction();
        let line = advised_minimum(&advice, PARTIAL_DIFF_LINE_BUDGET_ENV)
            .ok_or_else(|| format!("line budget raise missing: {advice}"))?;
        let python = advised_minimum(&advice, python_env)
            .ok_or_else(|| format!("the clamping Python limit must be named: {advice}"))?;
        assert_eq!((line.as_str(), python.as_str()), ("700", "700"), "{advice}");
        assert!(advice.contains("currently 500"), "{advice}");
        assert!(
            !advice.contains(DIFF_CHANGED_RUST_LINE_LIMIT_ENV),
            "the Rust limit does not clamp below 700: {advice}"
        );
        // The line budget raise alone re-selects the same partition...
        let budget_only = with_forced_diff_limit_env(
            &[(python_env, "500"), (PARTIAL_DIFF_LINE_BUDGET_ENV, &line)],
            || partial_diff_budgets(&languages),
        )?;
        let same = select_partial_diff_partition(&files, &budget_only, &languages)
            .ok_or("still partial")?;
        assert_eq!(same.selected_files, scope.selected_files);
        // ...while following the whole advice widens it.
        let followed = with_forced_diff_limit_env(
            &[(python_env, &python), (PARTIAL_DIFF_LINE_BUDGET_ENV, &line)],
            || partial_diff_budgets(&languages),
        )?;
        let wider = select_partial_diff_partition(&files, &followed, &languages)
            .ok_or("one 400-line file is still left out")?;
        assert_eq!(wider.selected_files, vec!["src/a.rs", "pkg/a.py"]);
        Ok(())
    }

    #[test]
    fn following_over_limit_advice_analyzes_the_whole_diff() -> Result<(), String> {
        // #13641 review: a 10-line file beside a 2,100-line one, in both
        // orders. Selection takes whole files in order, so advice naming only
        // the large file's own size (2,100) either leaves it out again (small
        // file first) or trades the analyzed small file for it (large file
        // first). The advice must cover both files.
        let languages = [LanguageId::Rust];
        for (label, files, selected) in [
            (
                "small-first",
                vec![
                    changed_file("src/a.rs", 10, 0),
                    changed_file("src/b.rs", 2_100, 0),
                ],
                "src/a.rs",
            ),
            (
                "large-first",
                vec![
                    changed_file("src/a.rs", 2_100, 0),
                    changed_file("src/b.rs", 10, 0),
                ],
                "src/b.rs",
            ),
        ] {
            let budgets = partial_diff_budgets(&languages)?;
            let scope = select_partial_diff_partition(&files, &budgets, &languages)
                .ok_or_else(|| format!("{label}: must be partial"))?;
            assert_eq!(scope.selected_files, vec![selected], "{label}");
            assert_eq!(
                scope.stop_reason,
                PartialDiffStopReason::FileExceedsAnalysisLimit,
                "{label}"
            );
            let advice = scope.widen_instruction();
            let rust = advised_minimum(&advice, DIFF_CHANGED_RUST_LINE_LIMIT_ENV)
                .ok_or_else(|| format!("{label}: the Rust limit raise is missing: {advice}"))?;
            let line = advised_minimum(&advice, PARTIAL_DIFF_LINE_BUDGET_ENV)
                .ok_or_else(|| format!("{label}: the line budget raise is missing: {advice}"))?;
            assert_eq!(
                (rust.as_str(), line.as_str()),
                ("2110", "2110"),
                "{label}: {advice}"
            );
            // The large file's own size alone does not analyze both files...
            let own_size = with_forced_diff_limit_env(
                &[
                    (DIFF_CHANGED_RUST_LINE_LIMIT_ENV, "2100"),
                    (PARTIAL_DIFF_LINE_BUDGET_ENV, "2100"),
                ],
                || partial_diff_budgets(&languages),
            )?;
            let short = select_partial_diff_partition(&files, &own_size, &languages)
                .ok_or_else(|| format!("{label}: 2,100 cannot hold both files"))?;
            assert_eq!(short.selected_files.len(), 1, "{label}");
            // ...while following the advice analyzes the whole diff.
            let followed = with_forced_diff_limit_env(
                &[
                    (DIFF_CHANGED_RUST_LINE_LIMIT_ENV, &rust),
                    (PARTIAL_DIFF_LINE_BUDGET_ENV, &line),
                ],
                || partial_diff_budgets(&languages),
            )?;
            assert_eq!(
                select_partial_diff_partition_with_identity(&files, &files, &followed, &languages,),
                PartialSelection::Fits,
                "{label}: following the advice must select both files"
            );
        }
        Ok(())
    }

    #[test]
    fn changed_rust_line_limit_rejects_oversized_diff_before_probe_expansion() -> Result<(), String>
    {
        let files = vec![changed_file("src/lib.rs", 2, 1)];

        let message = match enforce_changed_rust_line_limit(&files, 2) {
            Ok(()) => return Err("three changed Rust lines should exceed limit two".to_string()),
            Err(message) => message,
        };

        for needle in [
            "diff_scope_oversized",
            "3 changed Rust lines across 1 Rust files",
            "RIPR_MAX_DIFF_CHANGED_RUST_LINES",
            "split the extraction PR",
            "--path <glob>",
            "--exclude <glob>",
        ] {
            if !message.contains(needle) {
                return Err(format!("missing `{needle}` in message: {message}"));
            }
        }
        Ok(())
    }

    #[test]
    fn changed_rust_line_limit_accepts_at_limit() -> Result<(), String> {
        let files = vec![changed_file("src/lib.rs", 1, 1)];
        enforce_changed_rust_line_limit(&files, 2)
    }

    // --- Partial diff-scope partition tests (RIPR-PROP-0019, #1999) ---

    /// Every language selectable: the default for selection-unit tests that
    /// do not exercise the enabled-language filter.
    const ALL_LANGUAGES: &[LanguageId] = &[
        LanguageId::Rust,
        LanguageId::TypeScript,
        LanguageId::JavaScript,
        LanguageId::Python,
        LanguageId::Perl,
    ];

    fn budgets(file_budget: usize, line_budget: usize) -> PartialDiffBudgets {
        PartialDiffBudgets {
            file_budget,
            line_budget,
            disclosures: Vec::new(),
            file_limit: usize::MAX,
            line_limit: usize::MAX,
            language_line_limits: Vec::new(),
        }
    }

    fn require_partial(
        scope: Option<PartialDiffScope>,
        label: &str,
    ) -> Result<PartialDiffScope, String> {
        scope.ok_or_else(|| format!("expected a partial partition for {label}"))
    }

    #[test]
    fn partial_selection_is_deterministic_across_diff_orderings() -> Result<(), String> {
        // Same changed files, two different diff orderings: the partition and
        // its identity must not depend on diff ordering.
        let forward = vec![
            changed_file("crates/b/src/x.rs", 5, 0),
            changed_file("src/a.rs", 5, 0),
            changed_file("crates/a/src/y.rs", 5, 0),
        ];
        let reversed = vec![
            changed_file("crates/a/src/y.rs", 5, 0),
            changed_file("src/a.rs", 5, 0),
            changed_file("crates/b/src/x.rs", 5, 0),
        ];

        let first = require_partial(
            select_partial_diff_partition(&forward, &budgets(2, 100), ALL_LANGUAGES),
            "forward ordering",
        )?;
        let second = require_partial(
            select_partial_diff_partition(&reversed, &budgets(2, 100), ALL_LANGUAGES),
            "reversed ordering",
        )?;

        assert_eq!(first, second, "partition must be ordering-independent");
        assert_eq!(
            first.selected_files,
            vec!["src/a.rs".to_string(), "crates/a/src/y.rs".to_string()],
            "selection order: package path ascending, then file path ascending"
        );
        Ok(())
    }

    #[test]
    fn partial_selection_orders_rust_before_preview_then_package_then_path() -> Result<(), String> {
        let files = vec![
            changed_file("app/z.ts", 4, 0),
            changed_file("crates/b/src/x.rs", 4, 0),
            changed_file("app/a.ts", 4, 0),
            changed_file("crates/a/src/y.rs", 4, 0),
            changed_file("src/a.rs", 4, 0),
        ];

        let scope = require_partial(
            select_partial_diff_partition(&files, &budgets(3, 1_000), ALL_LANGUAGES),
            "tier ordering",
        )?;

        assert_eq!(
            scope.selected_files,
            vec![
                "src/a.rs".to_string(),
                "crates/a/src/y.rs".to_string(),
                "crates/b/src/x.rs".to_string(),
            ],
            "supported-language files first (package then path ascending); preview files after"
        );
        assert_eq!(scope.stop_reason, PartialDiffStopReason::FileBudget);
        assert_eq!(scope.uninspected_files_lower_bound, 2);
        assert_eq!(scope.uninspected_changed_lines_lower_bound, 8);
        Ok(())
    }

    #[test]
    fn partial_file_budget_stop_reports_exact_paths_and_lower_bounds() -> Result<(), String> {
        let files = vec![
            changed_file("src/d.rs", 10, 0),
            changed_file("src/a.rs", 10, 0),
            changed_file("src/c.rs", 10, 0),
            changed_file("src/b.rs", 10, 0),
        ];

        let scope = require_partial(
            select_partial_diff_partition(&files, &budgets(2, 1_000), ALL_LANGUAGES),
            "file budget stop",
        )?;

        assert_eq!(
            scope.selected_files,
            vec!["src/a.rs".to_string(), "src/b.rs".to_string()]
        );
        assert_eq!(scope.selected_changed_lines, 20);
        assert_eq!(scope.stop_reason, PartialDiffStopReason::FileBudget);
        assert_eq!(scope.uninspected_files_lower_bound, 2);
        assert_eq!(scope.uninspected_changed_lines_lower_bound, 20);
        assert_eq!(scope.file_budget, 2);
        assert_eq!(scope.line_budget, 1_000);
        assert_eq!(scope.run_status, PartialDiffScope::RUN_STATUS);
        Ok(())
    }

    #[test]
    fn partial_line_budget_stop_excludes_later_file_without_overshoot() -> Result<(), String> {
        let files = vec![
            changed_file("src/a.rs", 60, 0),
            changed_file("src/b.rs", 50, 0),
            changed_file("src/c.rs", 10, 0),
        ];

        let scope = require_partial(
            select_partial_diff_partition(&files, &budgets(10, 100), ALL_LANGUAGES),
            "line budget stop",
        )?;

        assert_eq!(scope.selected_files, vec!["src/a.rs".to_string()]);
        assert_eq!(scope.selected_changed_lines, 60);
        assert!(
            scope.selected_changed_lines <= scope.line_budget,
            "a later whole file must be excluded, never included with overshoot"
        );
        assert_eq!(scope.stop_reason, PartialDiffStopReason::LineBudget);
        assert_eq!(scope.uninspected_files_lower_bound, 2);
        assert_eq!(scope.uninspected_changed_lines_lower_bound, 60);
        Ok(())
    }

    #[test]
    fn partial_first_file_oversized_exception_analyzes_exactly_one_file() -> Result<(), String> {
        let files = vec![
            changed_file("src/a.rs", 150, 0),
            changed_file("src/b.rs", 10, 0),
        ];

        let scope = require_partial(
            select_partial_diff_partition(&files, &budgets(5, 100), ALL_LANGUAGES),
            "first-file exception",
        )?;

        assert_eq!(
            scope.selected_files,
            vec!["src/a.rs".to_string()],
            "the first oversized file is analyzed anyway — never an empty partition"
        );
        assert_eq!(scope.selected_changed_lines, 150);
        assert_eq!(
            scope.stop_reason,
            PartialDiffStopReason::LineBudgetExceededOnFirstFile
        );
        assert_eq!(scope.uninspected_files_lower_bound, 1);
        assert_eq!(scope.uninspected_changed_lines_lower_bound, 10);
        Ok(())
    }

    #[test]
    fn partial_simultaneous_hit_reports_file_budget_with_line_count() -> Result<(), String> {
        // Selecting the second file would both exceed the file budget and
        // overshoot the remaining line budget: the stop reason is the file
        // budget, with the line count recorded on the scope record.
        let files = vec![
            changed_file("src/a.rs", 60, 0),
            changed_file("src/b.rs", 60, 0),
        ];

        let scope = require_partial(
            select_partial_diff_partition(&files, &budgets(1, 100), ALL_LANGUAGES),
            "simultaneous hit",
        )?;

        assert_eq!(scope.selected_files, vec!["src/a.rs".to_string()]);
        assert_eq!(scope.stop_reason, PartialDiffStopReason::FileBudget);
        assert_eq!(scope.selected_changed_lines, 60);
        assert_eq!(scope.uninspected_files_lower_bound, 1);
        assert_eq!(scope.uninspected_changed_lines_lower_bound, 60);
        Ok(())
    }

    /// The human partial-scope disclosure tests hand-build scope records; this
    /// pins that the real selector produces those shapes, including a
    /// first-file stop with a changed non-source file beside it: the file is
    /// never a candidate, so no uninspected scope is known and the disclosure
    /// may only claim that every file ripr's adapters read was selected.
    #[test]
    fn partial_stop_reason_shapes_match_the_human_disclosure_fixtures() -> Result<(), String> {
        let file_stop = require_partial(
            select_partial_diff_partition(
                &[
                    changed_file("src/a.rs", 30, 0),
                    changed_file("src/b.rs", 30, 0),
                ],
                &budgets(1, 40),
                ALL_LANGUAGES,
            ),
            "file-budget stop",
        )?;
        assert_eq!(file_stop.stop_reason, PartialDiffStopReason::FileBudget);
        assert_eq!(file_stop.selected_changed_lines, 30);
        assert!(file_stop.has_known_uninspected_scope());
        assert_eq!(file_stop.stopping_budget(), 1);
        assert_eq!(
            file_stop.stop_reason.budget_env(),
            PARTIAL_DIFF_FILE_BUDGET_ENV
        );

        let line_stop = require_partial(
            select_partial_diff_partition(
                &[
                    changed_file("src/a.rs", 35, 0),
                    changed_file("src/b.rs", 30, 0),
                ],
                &budgets(7, 40),
                ALL_LANGUAGES,
            ),
            "line-budget stop",
        )?;
        assert_eq!(line_stop.stop_reason, PartialDiffStopReason::LineBudget);
        assert_eq!(line_stop.selected_changed_lines, 35);
        assert!(line_stop.has_known_uninspected_scope());
        assert_eq!(line_stop.stopping_budget(), 40);
        assert_eq!(
            line_stop.stop_reason.budget_env(),
            PARTIAL_DIFF_LINE_BUDGET_ENV
        );
        // Every surface (human, JSON continuation, LSP, limitation recovery)
        // shares this wording. It names the minimum values that admit the next
        // file, stopping budget first: "above 40" alone would still reject a
        // 30-line next file after 35 selected lines.
        assert_eq!(file_stop.next_file_changed_lines, Some(30));
        assert_eq!(
            file_stop.widen_instruction(),
            "raise RIPR_PARTIAL_DIFF_FILE_BUDGET to at least 2 and \
             RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 60, then re-run"
        );
        assert_eq!(line_stop.next_file_changed_lines, Some(30));
        assert_eq!(
            line_stop.widen_instruction(),
            "raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 65, then re-run"
        );
        assert_eq!(
            line_stop.continuation_disclosure(),
            "partial result: raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 65, then re-run; \
             named partition continuation is not available"
        );

        let first_file_stop = require_partial(
            select_partial_diff_partition(
                &[
                    changed_file("src/a.rs", 60, 0),
                    changed_file("README.md", 1, 0),
                ],
                &budgets(7, 40),
                ALL_LANGUAGES,
            ),
            "first-file stop beside a non-source file",
        )?;
        assert_eq!(
            first_file_stop.stop_reason,
            PartialDiffStopReason::LineBudgetExceededOnFirstFile
        );
        assert_eq!(first_file_stop.selected_changed_lines, 60);
        assert!(
            !first_file_stop.has_known_uninspected_scope(),
            "README.md is never a partition candidate, so no uninspected scope is known"
        );
        assert_eq!(first_file_stop.stopping_budget(), 40);
        assert_eq!(first_file_stop.next_file_changed_lines, None);
        assert_eq!(
            first_file_stop.widen_instruction(),
            "raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 60, then re-run"
        );
        Ok(())
    }

    /// The printed minimums must actually widen the partition when the run
    /// is repeated with them, and one less must not (Codex review on #4870).
    #[test]
    fn partial_widen_minimums_admit_the_next_file_and_one_less_does_not() -> Result<(), String> {
        let files = [
            changed_file("src/a.rs", 35, 0),
            changed_file("src/b.rs", 30, 0),
            changed_file("src/c.rs", 30, 0),
        ];
        let stopped = require_partial(
            select_partial_diff_partition(&files, &budgets(7, 40), ALL_LANGUAGES),
            "line-budget stop",
        )?;
        assert_eq!(stopped.selected_files, vec!["src/a.rs"]);
        assert_eq!(
            stopped.widen_instruction(),
            "raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 65 (95 to select the whole diff), then re-run"
        );
        let widened = require_partial(
            select_partial_diff_partition(&files, &budgets(7, 65), ALL_LANGUAGES),
            "rerun at the printed minimum",
        )?;
        assert_eq!(widened.selected_files, vec!["src/a.rs", "src/b.rs"]);
        let same = require_partial(
            select_partial_diff_partition(&files, &budgets(7, 64), ALL_LANGUAGES),
            "rerun one below the printed minimum",
        )?;
        assert_eq!(same.selected_files, stopped.selected_files);

        let file_stopped = require_partial(
            select_partial_diff_partition(&files, &budgets(1, 40), ALL_LANGUAGES),
            "file-budget stop",
        )?;
        assert_eq!(
            file_stopped.widen_instruction(),
            "raise RIPR_PARTIAL_DIFF_FILE_BUDGET to at least 2 (3 to select the whole diff) and \
             RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 65 (95 to select the whole diff), then re-run"
        );
        let file_widened = require_partial(
            select_partial_diff_partition(&files, &budgets(2, 65), ALL_LANGUAGES),
            "rerun at both printed minimums",
        )?;
        assert_eq!(file_widened.selected_files, vec!["src/a.rs", "src/b.rs"]);
        // #10894: the whole-diff budgets the hint names select no partition,
        // so one re-run at them analyzes the whole diff; one line less does not.
        assert!(select_partial_diff_partition(&files, &budgets(3, 95), ALL_LANGUAGES).is_none());
        assert!(select_partial_diff_partition(&files, &budgets(3, 94), ALL_LANGUAGES).is_some());
        Ok(())
    }

    #[test]
    fn partial_widen_names_the_whole_diff_only_when_its_limits_can_grant_it() -> Result<(), String>
    {
        // #10894: a whole-diff budget above the effective analysis-cost limit
        // would be clamped back and stay partial, so the hint omits it.
        let files = [
            changed_file("src/a.rs", 35, 0),
            changed_file("src/b.rs", 30, 0),
            changed_file("src/c.rs", 30, 0),
        ];
        let capped = |line_limit| PartialDiffBudgets {
            line_limit,
            ..budgets(7, 40)
        };
        let over = require_partial(
            select_partial_diff_partition(&files, &capped(94), ALL_LANGUAGES),
            "whole diff over the line limit",
        )?;
        assert_eq!(over.whole_diff_budgets, None);
        assert_eq!(
            over.widen_instruction(),
            "raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 65, then re-run"
        );
        let fits = require_partial(
            select_partial_diff_partition(&files, &capped(95), ALL_LANGUAGES),
            "whole diff at the line limit",
        )?;
        assert_eq!(fits.whole_diff_budgets, Some((3, 95)));
        // A budget the next file fits under but the whole diff does not is
        // still raised, to its whole-diff value.
        let file_stop = require_partial(
            select_partial_diff_partition(&files, &budgets(1, 70), ALL_LANGUAGES),
            "file stop under a roomy line budget",
        )?;
        assert_eq!(
            file_stop.widen_instruction(),
            "raise RIPR_PARTIAL_DIFF_FILE_BUDGET to at least 2 (3 to select the whole diff) and \
             RIPR_PARTIAL_DIFF_LINE_BUDGET to 95 to select the whole diff, then re-run"
        );
        // The next file already completes the run: no separate whole-diff
        // figure, and a raise the next file does not need is still named.
        let two = [
            changed_file("src/a.rs", 35, 0),
            changed_file("src/b.rs", 30, 0),
        ];
        let last = require_partial(
            select_partial_diff_partition(&two, &budgets(7, 40), ALL_LANGUAGES),
            "next file is the last file",
        )?;
        assert_eq!(
            last.widen_instruction(),
            "raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 65, then re-run"
        );
        Ok(())
    }

    #[test]
    fn partial_widen_counts_every_language_against_the_line_clamp() -> Result<(), String> {
        // #10894 review: the partial line budget is one aggregate over every
        // routed language, clamped to the Rust line limit. A mixed diff whose
        // Rust lines fit that limit but whose total does not cannot complete
        // by raising the budget: the raised budget is clamped and the run
        // stays partial, so no whole-diff figure is named.
        let files = [
            changed_file("src/a.rs", 35, 0),
            changed_file("pkg/b.py", 30, 0),
            changed_file("web/c.ts", 30, 0),
        ];
        let raised = partial_diff_budgets_from_env(
            Err(std::env::VarError::NotPresent),
            Ok("95".to_string()),
            10_000,
            94,
        )?;
        assert_eq!(raised.line_budget, 94);
        let clamped = require_partial(
            select_partial_diff_partition(&files, &raised, ALL_LANGUAGES),
            "a whole-diff line budget above the Rust line limit",
        )?;
        assert_eq!(clamped.whole_diff_budgets, None);
        let within = PartialDiffBudgets {
            line_limit: 95,
            ..budgets(7, 40)
        };
        let fits = require_partial(
            select_partial_diff_partition(&files, &within, ALL_LANGUAGES),
            "a mixed whole diff at the line limit",
        )?;
        assert_eq!(fits.whole_diff_budgets, Some((3, 95)));
        // Files of a disabled language are never selected and never stop
        // the walk, so the whole-diff figure counts enabled files only, and
        // budgets equal to it complete the run.
        let rust_files = [
            changed_file("src/a.rs", 35, 0),
            changed_file("src/b.rs", 30, 0),
            changed_file("pkg/c.py", 30, 0),
        ];
        let rust_only = require_partial(
            select_partial_diff_partition(&rust_files, &budgets(1, 40), &[LanguageId::Rust]),
            "a diff with disabled preview files",
        )?;
        assert_eq!(rust_only.whole_diff_budgets, Some((2, 65)));
        assert_eq!(
            select_partial_diff_partition(&rust_files, &budgets(2, 65), &[LanguageId::Rust]),
            None
        );
        assert!(
            select_partial_diff_partition(&rust_files, &budgets(2, 64), &[LanguageId::Rust])
                .is_some()
        );
        Ok(())
    }

    /// #10894 review: three crates of five files, one changed file each.
    /// The partial run indexes one crate; the whole diff would index all
    /// fifteen files, so under a 7-file guard the hint names no whole-diff
    /// figure, and under a 15-file guard it names the figure that completes.
    #[test]
    fn partial_widen_omits_the_whole_diff_when_its_packages_exceed_the_index_guard()
    -> Result<(), String> {
        let root = temp_root("partial-widen-index-guard")?;
        let members = ["p0", "p1", "p2"];
        write(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"p0\", \"p1\", \"p2\"]\nresolver = \"2\"\n",
        )?;
        let mut diff_text = String::new();
        for member in members {
            write(
                &root.join(format!("{member}/Cargo.toml")),
                &format!(
                    "[package]\nname = \"{member}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"
                ),
            )?;
            let mut lib = String::new();
            for module in 1..=4 {
                lib.push_str(&format!("mod m{module};\n"));
                write(
                    &root.join(format!("{member}/src/m{module}.rs")),
                    &format!("pub fn f{module}() -> u8 {{\n    {module}\n}}\n"),
                )?;
            }
            lib.push_str("pub fn gate(flag: bool) -> bool {\n    flag\n}\n");
            write(&root.join(format!("{member}/src/lib.rs")), &lib)?;
            diff_text.push_str(&format!(
                "diff --git a/{member}/src/lib.rs b/{member}/src/lib.rs\n\
                 --- a/{member}/src/lib.rs\n\
                 +++ b/{member}/src/lib.rs\n\
                 @@ -5,3 +5,3 @@\n\
                 \x20pub fn gate(flag: bool) -> bool {{\n\
                 -    !flag\n\
                 +    flag\n\
                 \x20}}\n"
            ));
        }
        let changed = diff::parse_unified_diff(&diff_text);
        assert_eq!(changed.len(), 3, "three changed files: {changed:?}");
        let run = |index_limit: &str| {
            with_forced_diff_limit_env(
                &[
                    (DIFF_INDEX_FILE_LIMIT_ENV, index_limit),
                    (PARTIAL_DIFF_FILE_BUDGET_ENV, "1"),
                    (PARTIAL_DIFF_LINE_BUDGET_ENV, "3"),
                ],
                || {
                    RustAdapter.analyze_diff(
                        &diff_options(root.clone(), AnalysisMode::Draft),
                        &OraclePolicy::default(),
                        &changed,
                    )
                },
            )
        };
        let guarded = require_partial(run("7")?.partial_scope, "a 7-file index guard")?;
        assert_eq!(guarded.selected_files.len(), 1, "{guarded:?}");
        assert_eq!(guarded.whole_diff_budgets, None);
        let roomy = require_partial(run("15")?.partial_scope, "a 15-file index guard")?;
        assert_eq!(roomy.whole_diff_budgets, Some((3, 6)));
        Ok(())
    }

    #[test]
    fn partial_first_file_exception_wins_over_simultaneous_hit() -> Result<(), String> {
        // file_budget=1 means the second file would hit both budgets, but the
        // FIRST file alone exceeds the line budget: the exception always wins.
        let files = vec![
            changed_file("src/a.rs", 60, 0),
            changed_file("src/b.rs", 10, 0),
        ];

        let scope = require_partial(
            select_partial_diff_partition(&files, &budgets(1, 50), ALL_LANGUAGES),
            "first-file exception precedence",
        )?;

        assert_eq!(scope.selected_files, vec!["src/a.rs".to_string()]);
        assert_eq!(
            scope.stop_reason,
            PartialDiffStopReason::LineBudgetExceededOnFirstFile,
            "first-file overshoot wins regardless of the file-budget state"
        );
        Ok(())
    }

    #[test]
    fn partial_context_only_files_are_never_selected_or_budgeted() -> Result<(), String> {
        let files = vec![
            changed_file("src/context.rs", 0, 0),
            changed_file("src/a.rs", 10, 0),
            changed_file("src/b.rs", 10, 0),
        ];

        let scope = require_partial(
            select_partial_diff_partition(&files, &budgets(1, 1_000), ALL_LANGUAGES),
            "context-only exclusion",
        )?;

        assert_eq!(scope.selected_files, vec!["src/a.rs".to_string()]);
        assert_eq!(
            scope.uninspected_files_lower_bound, 1,
            "the context-only file is not counted as uninspected changed-line scope"
        );
        assert_eq!(scope.uninspected_changed_lines_lower_bound, 10);

        // A diff with only context-only files fits every budget: no partial.
        let context_only = vec![changed_file("src/context.rs", 0, 0)];
        assert!(
            select_partial_diff_partition(&context_only, &budgets(1, 1), ALL_LANGUAGES).is_none()
        );
        Ok(())
    }

    #[test]
    fn partial_selection_never_selects_disabled_preview_files() -> Result<(), String> {
        // Enabled set is Rust-only: a preview-only over-budget diff must not
        // fabricate a limited_partial_scope run advertising inspected paths
        // no enabled adapter will inspect (#2142 review).
        let files = vec![
            changed_file("app/a.ts", 4, 0),
            changed_file("app/b.ts", 4, 0),
            changed_file("app/c.ts", 4, 0),
        ];
        assert!(
            select_partial_diff_partition(&files, &budgets(2, 1_000), &[LanguageId::Rust])
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn partial_selection_counts_disabled_preview_files_as_uninspected() -> Result<(), String> {
        // Rust enabled, TypeScript disabled: the partition selects only Rust
        // files, but the disabled preview files stay counted in the
        // uninspected lower bounds so the scope record never hides them.
        let files = vec![
            changed_file("src/a.rs", 4, 0),
            changed_file("src/b.rs", 4, 0),
            changed_file("src/c.rs", 4, 0),
            changed_file("app/a.ts", 4, 0),
            changed_file("app/b.ts", 4, 0),
            changed_file("app/c.ts", 4, 0),
        ];
        let scope = require_partial(
            select_partial_diff_partition(&files, &budgets(2, 1_000), &[LanguageId::Rust]),
            "rust-only enabled set",
        )?;
        assert_eq!(scope.selected_files.len(), 2);
        assert!(
            scope
                .selected_files
                .iter()
                .all(|path| path.ends_with(".rs"))
        );
        assert_eq!(scope.uninspected_files_lower_bound, 4);
        Ok(())
    }

    #[test]
    fn partial_simultaneous_hit_on_later_file_reports_file_budget() -> Result<(), String> {
        // The first file fits and is selected; the second file would cross
        // BOTH budgets. The simultaneous-hit rule reports file_budget — the
        // first-file exception does not apply because a file was already
        // selected (#2142 review).
        let files = vec![
            changed_file("src/a.rs", 5, 0),
            changed_file("src/b.rs", 200, 0),
        ];
        let scope = require_partial(
            select_partial_diff_partition(&files, &budgets(1, 100), ALL_LANGUAGES),
            "simultaneous hit on second file",
        )?;
        assert_eq!(scope.selected_files, vec!["src/a.rs".to_string()]);
        assert_eq!(scope.stop_reason, PartialDiffStopReason::FileBudget);
        assert_eq!(scope.selected_changed_lines, 5);
        Ok(())
    }

    #[test]
    fn partial_selection_returns_none_when_diff_fits_budgets() {
        let files = vec![
            changed_file("src/a.rs", 10, 5),
            changed_file("src/b.rs", 4, 0),
        ];
        assert!(select_partial_diff_partition(&files, &budgets(2, 19), ALL_LANGUAGES).is_none());
        assert!(
            select_partial_diff_partition(&files, &budgets(200, 1_000), ALL_LANGUAGES).is_none()
        );
    }

    #[test]
    fn partial_budget_env_defaults_when_unset() -> Result<(), String> {
        let resolved = partial_diff_budgets_from_env(
            Err(VarError::NotPresent),
            Err(VarError::NotPresent),
            DIFF_INDEX_FILE_LIMIT,
            DIFF_CHANGED_RUST_LINE_LIMIT,
        )?;
        assert_eq!(resolved.file_budget, PARTIAL_DIFF_FILE_BUDGET_DEFAULT);
        assert_eq!(resolved.line_budget, PARTIAL_DIFF_LINE_BUDGET_DEFAULT);
        assert!(resolved.disclosures.is_empty());
        assert!(
            resolved.file_budget <= DIFF_INDEX_FILE_LIMIT
                && resolved.line_budget <= DIFF_CHANGED_RUST_LINE_LIMIT,
            "defaults must sit inside the hard analysis-cost guards"
        );
        Ok(())
    }

    fn invalid_budget_message(file: &str, line: &str) -> String {
        match partial_diff_budgets_from_env(
            Ok(file.to_string()),
            Ok(line.to_string()),
            DIFF_INDEX_FILE_LIMIT,
            DIFF_CHANGED_RUST_LINE_LIMIT,
        ) {
            Ok(resolved) => format!(
                "expected partial_budget_invalid for file={file:?} line={line:?}, got {resolved:?}"
            ),
            Err(message) => message,
        }
    }

    #[test]
    fn partial_budget_env_rejects_invalid_overrides() -> Result<(), String> {
        for (file, line, label) in [
            ("", "100", "empty file budget"),
            ("100", "  ", "whitespace-only line budget"),
            ("lots", "100", "non-numeric file budget"),
            ("100", "1.5", "non-integer line budget"),
            ("0", "100", "zero file budget"),
            ("100", "0", "zero line budget"),
            ("-5", "100", "negative file budget"),
            ("100", "-1", "negative line budget"),
            (
                "99999999999999999999999999",
                "100",
                "overflowing file budget",
            ),
        ] {
            let message = invalid_budget_message(file, line);
            if !message.starts_with("partial_budget_invalid:") {
                return Err(format!(
                    "{label}: override must fail closed as partial_budget_invalid, got: {message}"
                ));
            }
            if !message.contains(PARTIAL_DIFF_FILE_BUDGET_ENV)
                && !message.contains(PARTIAL_DIFF_LINE_BUDGET_ENV)
            {
                return Err(format!(
                    "{label}: error must name the offending env var, got: {message}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn partial_budget_env_rejects_non_unicode() {
        let result = partial_diff_budgets_from_env(
            Err(VarError::NotUnicode("x".into())),
            Err(VarError::NotPresent),
            DIFF_INDEX_FILE_LIMIT,
            DIFF_CHANGED_RUST_LINE_LIMIT,
        );
        assert!(
            matches!(&result, Err(message) if message.starts_with("partial_budget_invalid:")),
            "non-unicode override must fail closed as partial_budget_invalid, got {result:?}"
        );
    }

    #[test]
    fn partial_budget_env_clamps_above_guard_with_disclosure() -> Result<(), String> {
        let resolved = partial_diff_budgets_from_env(
            Ok((DIFF_INDEX_FILE_LIMIT + 1).to_string()),
            Ok((DIFF_CHANGED_RUST_LINE_LIMIT + 1).to_string()),
            DIFF_INDEX_FILE_LIMIT,
            DIFF_CHANGED_RUST_LINE_LIMIT,
        )?;

        assert_eq!(resolved.file_budget, DIFF_INDEX_FILE_LIMIT);
        assert_eq!(resolved.line_budget, DIFF_CHANGED_RUST_LINE_LIMIT);
        assert_eq!(resolved.disclosures.len(), 2);
        for disclosure in &resolved.disclosures {
            assert!(
                disclosure.contains("clamped"),
                "clamp must be disclosed: {disclosure}"
            );
        }
        assert!(resolved.disclosures[0].contains(PARTIAL_DIFF_FILE_BUDGET_ENV));
        assert!(resolved.disclosures[1].contains(PARTIAL_DIFF_LINE_BUDGET_ENV));

        // A valid in-range override applies without disclosure.
        let resolved = partial_diff_budgets_from_env(
            Ok(" 50 ".to_string()),
            Ok("250".to_string()),
            DIFF_INDEX_FILE_LIMIT,
            DIFF_CHANGED_RUST_LINE_LIMIT,
        )?;
        assert_eq!(resolved.file_budget, 50);
        assert_eq!(resolved.line_budget, 250);
        assert!(resolved.disclosures.is_empty());
        Ok(())
    }

    #[test]
    fn partial_budget_clamp_bounds_against_effective_limit_not_default() -> Result<(), String> {
        // When RIPR_MAX_DIFF_CHANGED_RUST_LINES raises the analysis-cost
        // limit, the partial-budget clamp must follow the effective limit,
        // not the built-in 2000 default (#3595 review): otherwise a CI runner
        // that raises the limit and the budget together still truncates the
        // partition back to the default ceiling and loses full-scope
        // evidence.
        let effective_max = diff_changed_rust_line_limit_from_env(Ok("2500".to_string()))?;
        assert_eq!(effective_max, 2500);

        // 2001 exceeds the 2000 default but sits inside the raised limit, so
        // it applies verbatim with no clamp disclosure.
        let resolved = partial_diff_budgets_from_env(
            Err(VarError::NotPresent),
            Ok((DIFF_CHANGED_RUST_LINE_LIMIT + 1).to_string()),
            DIFF_INDEX_FILE_LIMIT,
            effective_max,
        )?;
        assert_eq!(
            resolved.line_budget,
            DIFF_CHANGED_RUST_LINE_LIMIT + 1,
            "an override inside the raised limit must not clamp to the 2000 default"
        );
        assert!(resolved.disclosures.is_empty());

        // An override above the raised limit still clamps, to the raised
        // limit — never to the default.
        let clamped = partial_diff_budgets_from_env(
            Err(VarError::NotPresent),
            Ok("3000".to_string()),
            DIFF_INDEX_FILE_LIMIT,
            effective_max,
        )?;
        assert_eq!(clamped.line_budget, 2500);
        assert_eq!(clamped.disclosures.len(), 1);
        assert!(
            clamped.disclosures[0].contains("2500"),
            "clamp must bound against the raised limit: {:?}",
            clamped.disclosures[0]
        );
        Ok(())
    }

    #[test]
    fn partition_identity_is_stable_for_same_inputs() -> Result<(), String> {
        let files = vec![
            changed_file("src/a.rs", 60, 0),
            changed_file("src/b.rs", 60, 0),
        ];
        let first = require_partial(
            select_partial_diff_partition(&files, &budgets(1, 100), ALL_LANGUAGES),
            "identity stability (first)",
        )?;
        let second = require_partial(
            select_partial_diff_partition(&files, &budgets(1, 100), ALL_LANGUAGES),
            "identity stability (second)",
        )?;

        assert_eq!(first.partition_identity, second.partition_identity);
        assert_eq!(first.diff_identity, second.diff_identity);
        assert!(
            first.partition_identity.len() == 64
                && first
                    .partition_identity
                    .chars()
                    .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase()),
            "partition identity must be lowercase hex sha256: {}",
            first.partition_identity
        );
        Ok(())
    }

    #[test]
    fn partition_identity_discriminates_budget_diff_and_version() -> Result<(), String> {
        let files = vec![
            changed_file("src/a.rs", 60, 0),
            changed_file("src/b.rs", 60, 0),
        ];
        let baseline = require_partial(
            select_partial_diff_partition(&files, &budgets(1, 100), ALL_LANGUAGES),
            "identity discrimination baseline",
        )?;

        let other_budget = require_partial(
            select_partial_diff_partition(&files, &budgets(1, 101), ALL_LANGUAGES),
            "different line budget",
        )?;
        assert_ne!(
            baseline.partition_identity, other_budget.partition_identity,
            "a different budget must produce a different identity"
        );

        let mut changed = files.clone();
        changed[0].added_lines[0].text = "let value = input + 2;".to_string();
        let other_diff = require_partial(
            select_partial_diff_partition(&changed, &budgets(1, 100), ALL_LANGUAGES),
            "different diff",
        )?;
        assert_ne!(
            baseline.partition_identity, other_diff.partition_identity,
            "a different diff must produce a different identity"
        );
        assert_ne!(
            baseline.diff_identity, other_diff.diff_identity,
            "diff identity must track diff content"
        );

        // A selection-version bump must produce a different identity even for
        // the same remaining inputs (canonical form, not a generic map
        // serialization whose key order is not guaranteed).
        let selected_sorted = baseline.selected_files.clone();
        let canonical = partition_canonical_form(
            &baseline.diff_identity,
            baseline.file_budget,
            baseline.line_budget,
            &selected_sorted,
        );
        assert_eq!(
            sha256_hex(canonical.as_bytes()),
            baseline.partition_identity,
            "the identity must be the sha256 of the canonical form"
        );
        let bumped = canonical.replacen(PARTIAL_DIFF_SELECTION_VERSION, "partial-diff-v3", 1);
        assert_ne!(
            sha256_hex(bumped.as_bytes()),
            baseline.partition_identity,
            "a selection-version bump must change the identity"
        );
        Ok(())
    }

    #[test]
    fn partition_canonical_form_is_field_per_line_not_map_json() -> Result<(), String> {
        let canonical = partition_canonical_form(
            "sha256:abc",
            2,
            100,
            &["src/a.rs".to_string(), "src/b.rs".to_string()],
        );

        let lines: Vec<&str> = canonical.lines().collect();
        let expected = vec![
            format!("selection_version={PARTIAL_DIFF_SELECTION_VERSION}"),
            format!("language_tier_version={PARTIAL_DIFF_LANGUAGE_TIER_VERSION}"),
            "diff_identity=sha256:abc".to_string(),
            "file_budget=2".to_string(),
            "line_budget=100".to_string(),
            "selected=src/a.rs".to_string(),
            "selected=src/b.rs".to_string(),
        ];
        assert_eq!(lines, expected, "canonical form must be field-per-line");
        assert!(!canonical.contains('{') && !canonical.contains('['));
        assert!(!canonical.contains('\r'), "canonical form is LF-separated");
        Ok(())
    }

    #[test]
    fn diff_identity_tracks_parsed_diff_content() -> Result<(), String> {
        let files = vec![changed_file("src/a.rs", 2, 1)];
        let identity = diff_identity_from_changed_files(&files);
        assert!(identity.starts_with("sha256:"), "got: {identity}");
        assert_eq!(identity, diff_identity_from_changed_files(&files));

        // File ordering in the diff does not change the identity.
        let multi_forward = vec![
            changed_file("src/a.rs", 1, 0),
            changed_file("src/b.rs", 1, 0),
        ];
        let multi_reversed = vec![
            changed_file("src/b.rs", 1, 0),
            changed_file("src/a.rs", 1, 0),
        ];
        assert_eq!(
            diff_identity_from_changed_files(&multi_forward),
            diff_identity_from_changed_files(&multi_reversed),
            "diff identity must not depend on diff file ordering"
        );
        Ok(())
    }

    #[test]
    fn partial_scope_selects_matches_normalized_paths() -> Result<(), String> {
        let files = vec![
            changed_file("src/a.rs", 60, 0),
            changed_file("src/b.rs", 60, 0),
        ];
        let scope = require_partial(
            select_partial_diff_partition(&files, &budgets(1, 100), ALL_LANGUAGES),
            "selects helper",
        )?;

        assert!(scope.selects(Path::new("src/a.rs")));
        assert!(scope.selects(Path::new("./src/a.rs")));
        // A backslash is a separator on Windows only; on Unix `src\a.rs` is a
        // different file that this scope does not select (#15908).
        assert_eq!(scope.selects(Path::new("src\\a.rs")), !cfg!(unix));
        assert!(!scope.selects(Path::new("src/b.rs")));
        Ok(())
    }

    /// End-to-end: a diff over the default partial line budget but inside the
    /// hard guards returns a `limited_partial_scope` result whose findings
    /// cover exactly the selected partition — never a silent subset.
    #[test]
    fn analyze_diff_returns_limited_partial_scope_for_over_budget_diff() -> Result<(), String> {
        // Default line budget is 1_000; two 600-changed-line files exceed it
        // (1_200) while staying under the 2_000 hard guard.
        fn source(lines: usize, name: &str) -> String {
            let mut out = format!("pub fn {name}(x: i32) -> i32 {{\n    if x > 0 {{\n");
            for index in 0..lines.saturating_sub(7) {
                out.push_str(&format!("        let v{index} = x + {index};\n"));
            }
            out.push_str("        1\n    } else {\n        0\n    }\n}\n");
            out
        }
        fn new_file_diff(path: &str, content: &str) -> String {
            let mut out = format!(
                "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n",
                content.lines().count()
            );
            for line in content.lines() {
                out.push_str(&format!("+{line}\n"));
            }
            out
        }

        let root = temp_root("partial-scope-end-to-end")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='partial-scope'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        let a_source = source(600, "alpha");
        let b_source = source(600, "beta");
        write(&root.join("src/a.rs"), &a_source)?;
        write(&root.join("src/b.rs"), &b_source)?;
        let diff_text = format!(
            "{}{}",
            new_file_diff("src/a.rs", &a_source),
            new_file_diff("src/b.rs", &b_source)
        );
        let changed_files = diff::parse_unified_diff(&diff_text);

        let result = RustAdapter.analyze_diff(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: None,
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &changed_files,
        )?;

        let scope = result
            .partial_scope
            .ok_or("over-budget diff must return a partial partition")?;
        let per_file_lines = a_source.lines().count();
        assert_eq!(scope.run_status, PartialDiffScope::RUN_STATUS);
        assert_eq!(scope.selected_files, vec!["src/a.rs".to_string()]);
        assert_eq!(scope.stop_reason, PartialDiffStopReason::LineBudget);
        assert_eq!(scope.selected_changed_lines, per_file_lines);
        assert_eq!(scope.uninspected_files_lower_bound, 1);
        assert_eq!(scope.uninspected_changed_lines_lower_bound, per_file_lines);
        assert_eq!(result.changed_files, 1);
        assert!(
            result.findings.iter().all(|finding| {
                finding
                    .probe
                    .location
                    .file
                    .to_string_lossy()
                    .replace('\\', "/")
                    .ends_with("src/a.rs")
            }),
            "findings must cover the selected partition only: {:?}",
            result.findings
        );
        Ok(())
    }

    #[test]
    fn witnessed_no_path_limitation_does_not_claim_no_tests_found() {
        let mut finding = no_path_finding_with_infection_summary(
            super::NO_TESTS_INFECTION_SUMMARY,
            vec![
                "first evidence".to_string(),
                super::NO_TESTS_INFECTION_SUMMARY.to_string(),
            ],
        );

        replace_witnessed_no_path_infection_summary(&mut finding);

        assert_eq!(
            finding.ripr.infect.summary,
            super::NO_STATICALLY_REACHABLE_TEST_PATH_INFECTION_SUMMARY
        );
        assert!(
            finding
                .evidence
                .iter()
                .all(|line| line != super::NO_TESTS_INFECTION_SUMMARY),
            "witnessed limitations must not say no tests were found: {:?}",
            finding.evidence
        );
        assert!(
            finding
                .evidence
                .iter()
                .any(|line| line == super::NO_STATICALLY_REACHABLE_TEST_PATH_INFECTION_SUMMARY),
            "replacement evidence line should be preserved for renderers"
        );
    }

    #[test]
    fn witnessed_no_path_limitation_preserves_other_infection_summaries() {
        let summary = "No reachable tests were found, so infection cannot be established";
        let mut finding =
            no_path_finding_with_infection_summary(summary, vec![summary.to_string()]);

        replace_witnessed_no_path_infection_summary(&mut finding);

        assert_eq!(finding.ripr.infect.summary, summary);
        assert_eq!(finding.evidence, vec![summary.to_string()]);
    }

    #[test]
    fn cargo_binary_invocation_shape_is_conservative_and_deterministic() {
        assert!(is_cargo_binary_invocation(
            r#"let output = Command::new(env!("CARGO_BIN_EXE_worker"))
                .output().expect("binary output");
            assert!(output.status.success());"#
        ));
        assert!(is_cargo_binary_invocation(
            r#"Command::cargo_bin("worker").unwrap().assert().success();"#
        ));
        assert!(!is_cargo_binary_invocation(
            r#"Command::new("sh").arg("-c").output().unwrap();"#
        ));
        assert!(!is_cargo_binary_invocation(
            r#"let _binary = env!("CARGO_BIN_EXE_worker");
            Command::new("sh").status().unwrap();"#
        ));
        assert!(!is_cargo_binary_invocation(
            r#"assert!(output.stdout.contains("receipt:"));"#
        ));
    }

    #[test]
    fn subprocess_limit_only_applies_to_binary_source_paths_and_integration_tests()
    -> Result<(), String> {
        let mut index = RustIndex::default();
        index.push_test(TestFact {
            name: "cli_receipt".to_string(),
            file: PathBuf::from("tests/cli.rs"),
            start_line: 12,
            end_line: 18,
            body: r#"Command::new(env!("CARGO_BIN_EXE_worker")).output().unwrap();"#.into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        });
        let root = temp_root("subprocess-package")?;
        let paths = [
            "src/main.rs",
            "tests/cli.rs",
            "sibling/src/main.rs",
            "sibling/tests/cli.rs",
        ]
        .map(PathBuf::from);
        for path in &paths {
            write(&root.join(path), "")?;
        }
        for (path, name) in [("Cargo.toml", "worker"), ("sibling/Cargo.toml", "sibling")] {
            write(
                &root.join(path),
                &format!("[package]\nname='{name}'\nversion='0.1.0'\n"),
            )?;
        }
        index.workspace_authority = Some(
            crate::analysis::facts::WorkspaceRootAuthority::from_sources(
                &root,
                paths.iter().map(|p| (p, "")),
            ),
        );
        let report = |index: &RustIndex, path: &str| {
            let owner = root.join(path);
            let mentions = super::oracles::PropertyMacroMentionIndex::new(index, &root);
            let mut finding = no_path_finding_with_infection_summary("", Vec::new());
            if let Some(limit) = super::find_subprocess_binary_test(
                index,
                &owner,
                mentions.subprocess_package_filter(&owner),
            ) {
                limit.record(&mut finding);
            }
            (finding.static_limit_kind, finding.evidence)
        };
        let limit = Some(StaticLimitKind::RustSubprocessBinaryReachUnresolved);
        let (kind, local) = report(&index, "src/main.rs");
        assert_eq!(kind, limit);
        let pointer = format!(
            "Where to inspect: {}:12 (cli_receipt)",
            Path::new("tests/cli.rs").display()
        );
        assert_eq!(local.last(), Some(&pointer));
        let (kind, foreign) = report(&index, "sibling/src/main.rs");
        assert_eq!(kind, limit);
        assert_eq!(foreign, local[..local.len() - 1]);
        assert!(is_binary_source_path(Path::new("src/main.rs")));
        assert_eq!(report(&index, "src/lib.rs").0, None);

        // The sibling's path sorts before tests/cli.rs. A local witness
        // retains its pointer even in the presence of the earlier foreign test.
        let mut sibling = index.tests()[0].clone();
        sibling.file = PathBuf::from("sibling/tests/cli.rs");
        index.push_test(sibling);
        assert_eq!(report(&index, "src/main.rs"), (limit, local));

        for i in 0..2 {
            index.test_at_mut(i).file = PathBuf::from("src/lib.rs");
        }
        assert_eq!(report(&index, "src/main.rs").0, None);
        fs::remove_dir_all(root).map_err(|err| err.to_string())
    }

    fn changed_file(path: &str, added: usize, removed: usize) -> ChangedFile {
        ChangedFile {
            path: PathBuf::from(path),
            added_lines: changed_lines(added),
            removed_lines: changed_lines(removed),
        }
    }

    #[test]
    fn generated_rust_paths_use_conservative_name_and_directory_rules() {
        for path in [
            "src/proto/generated.rs",
            "src/model.gen.rs",
            "src/model_generated.rs",
            "src/generated_model.rs",
            "src/bindings.rs",
            "src/schema.rs",
            "src/generated/model.rs",
            "src/gen/model.rs",
            "target/out/model.rs",
        ] {
            assert!(
                is_generated_rust_file(Path::new(path)),
                "expected generated Rust path: {path}"
            );
        }
        for path in [
            "src/lib.rs",
            "src/engine.rs",
            "tests/behavior.rs",
            "src/proto/generated/data.ts",
            "out/data.py",
        ] {
            assert!(
                !is_generated_rust_file(Path::new(path)),
                "unexpected generated Rust path: {path}"
            );
        }
    }

    #[test]
    fn custom_generated_rust_patterns_match_names_and_repository_paths() {
        let patterns = vec!["*.gen.rs".to_string(), "src/generated/**/*.rs".to_string()];
        for path in [
            "src/proto/messages.gen.rs",
            "src/generated/model.rs",
            "src/generated/nested/model.rs",
        ] {
            assert!(
                is_generated_rust_file_with_patterns(Path::new(path), &patterns),
                "expected custom generated Rust path: {path}"
            );
        }
        for path in ["src/model.rs", "generated/model.py", "src/not-generated.rs"] {
            assert!(
                !is_generated_rust_file_with_patterns(Path::new(path), &patterns),
                "unexpected custom generated Rust path: {path}"
            );
        }
    }

    #[test]
    fn generator_headers_and_cargo_vendor_crates_mark_rust_source_generated() -> Result<(), String>
    {
        let root = temp_root("generated-rust-source")?;
        let write = |path: &str, text: &str| -> Result<(), String> {
            let path = root.join(path);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|err| err.to_string())?;
            }
            fs::write(path, text).map_err(|err| err.to_string())
        };
        write(
            "src/pb/shop.v1.rs",
            "// This file is @generated by prost-build.\npub struct Order;\n",
        )?;
        write(
            "src/ffi.rs",
            "/* automatically generated by rust-bindgen 0.69.4 */\npub const A: u32 = 1;\n",
        )?;
        write(
            "src/api.rs",
            "#![allow(clippy::all)]\n// Code generated by protoc-gen-rust. DO NOT EDIT.\npub fn a() {}\n",
        )?;
        // A marker after a first line longer than a small read buffer.
        write(
            "src/licensed.rs",
            &format!("// {}\n// @generated\npub fn a() {{}}\n", "x".repeat(8192)),
        )?;
        write("vendor/serde/.cargo-checksum.json", "{}")?;
        write("vendor/serde/src/de/mod.rs", "pub fn f() {}\n")?;
        // Near misses stay analyzed: a marker in code or below the header
        // window, a `vendor` module without a checksum file.
        write(
            "src/marker.rs",
            "pub const MARKER: &str = \"@generated\";\n",
        )?;
        write(
            "src/late.rs",
            "//! Lint rules.\n\n\n\n\npub fn a() {}\n// @generated\n",
        )?;
        write("src/vendor/mod.rs", "pub fn seller() {}\n")?;
        write("src/lib.rs", "pub fn a() {}\n")?;

        let config = crate::config::RustLanguageConfig::default();
        let generated = GeneratedRustSources::for_repo(&root, &config);
        for path in [
            "src/pb/shop.v1.rs",
            "src/ffi.rs",
            "src/api.rs",
            "src/licensed.rs",
            "vendor/serde/src/de/mod.rs",
        ] {
            assert!(
                generated.contains(Path::new(path)),
                "expected generated or vendored Rust source: {path}"
            );
        }
        for path in [
            "src/marker.rs",
            "src/late.rs",
            "src/vendor/mod.rs",
            "src/lib.rs",
            "src/missing.rs",
        ] {
            assert!(
                !generated.contains(Path::new(path)),
                "unexpected generated Rust source: {path}"
            );
        }

        // A crate `cargo vendor` deleted is gone from disk; the diff's own
        // checksum change still marks its removed files vendored.
        let removed = |path: &str| ChangedFile {
            path: PathBuf::from(path),
            added_lines: Vec::new(),
            removed_lines: Vec::new(),
        };
        let diff = [
            removed("vendor/gone/.cargo-checksum.json"),
            removed("vendor/gone/src/lib.rs"),
        ];
        assert!(
            GeneratedRustSources::for_diff(
                &root,
                &crate::config::RustLanguageConfig::default(),
                &diff
            )
            .contains(Path::new("vendor/gone/src/lib.rs"))
        );
        assert!(
            !GeneratedRustSources::for_repo(&root, &crate::config::RustLanguageConfig::default())
                .contains(Path::new("vendor/gone/src/lib.rs"))
        );
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    /// A committed-history check indexes HEAD bytes, so the header decision
    /// must read HEAD bytes too: a marker added or removed only in the
    /// working tree must not change which committed files are analyzed.
    #[test]
    fn generator_header_reads_the_committed_source_overlay() -> Result<(), String> {
        use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
        use std::sync::Arc;

        let root = temp_root("generated-rust-overlay")?;
        fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
        fs::write(root.join("src/pb.rs"), "pub fn edited() {}\n").map_err(|err| err.to_string())?;
        fs::write(root.join("src/hand.rs"), "// @generated\npub fn a() {}\n")
            .map_err(|err| err.to_string())?;
        let overlay = CommittedSourceOverlay::from_entries(
            &root,
            [
                ("src/pb.rs", Some(&b"// @generated\npub fn a() {}\n"[..])),
                ("src/hand.rs", Some(&b"pub fn a() {}\n"[..])),
            ],
        );
        with_overlay(Some(Arc::new(overlay)), || {
            let config = crate::config::RustLanguageConfig::default();
            let generated = GeneratedRustSources::for_repo(&root, &config);
            assert!(generated.contains(Path::new("src/pb.rs")));
            assert!(!generated.contains(Path::new("src/hand.rs")));
        });
        let _ = fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn committed_root_target_is_build_output_but_a_nested_target_module_is_not() {
        // #9277: only the repository-root `target/` is Cargo build output.
        assert!(is_generated_rust_file(Path::new(
            "target/debug/build/x/out.rs"
        )));
        assert!(is_generated_rust_file(Path::new("target/lib.rs")));
        assert!(!is_generated_rust_file(Path::new("src/target/mod.rs")));
        assert!(!is_generated_rust_file(Path::new(
            "crates/target/src/lib.rs"
        )));
        assert!(!is_generated_rust_file(Path::new("targets/lib.rs")));
    }

    #[test]
    fn custom_generated_rust_patterns_are_additive_to_builtin_rules() {
        let patterns = vec!["src/custom/**/*.rs".to_string()];
        assert!(is_generated_rust_file_with_patterns(
            Path::new("src/schema.rs"),
            &patterns
        ));
        assert!(is_generated_rust_file_with_patterns(
            Path::new("src/custom/model.rs"),
            &patterns
        ));
    }

    #[test]
    fn custom_generated_rust_patterns_bound_wildcard_backtracking() {
        let patterns = vec![
            "src/**/**/**/**/**/**/**/**/**/**/generated/*.gen.rs".to_string(),
            "*?*?*?*?*?*?*?*?*?*?*?*?*?*?*?*?*.rs".to_string(),
        ];
        assert!(is_generated_rust_file_with_patterns(
            Path::new("src/a/b/c/d/e/f/g/h/i/j/generated/messages.gen.rs"),
            &patterns
        ));
        assert!(is_generated_rust_file_with_patterns(
            Path::new("src/this_is_a_long_generated_file_name.rs"),
            &patterns
        ));
    }

    #[test]
    fn partial_scope_identity_includes_skipped_generated_files() -> Result<(), String> {
        let analyzable = vec![
            changed_file("src/a.rs", 1, 0),
            changed_file("src/b.rs", 1, 0),
        ];
        let mut identity_a = analyzable.clone();
        identity_a.push(changed_file("src/generated.rs", 1, 0));
        let mut identity_b = analyzable.clone();
        identity_b.push(changed_file("src/schema.rs", 1, 0));

        let first = select_partial_diff_partition_with_identity(
            &analyzable,
            &identity_a,
            &budgets(1, 1),
            ALL_LANGUAGES,
        )
        .into_scope()?
        .ok_or_else(|| "two changed files exceed the partial budget".to_string())?;
        let second = select_partial_diff_partition_with_identity(
            &analyzable,
            &identity_b,
            &budgets(1, 1),
            ALL_LANGUAGES,
        )
        .into_scope()?
        .ok_or_else(|| "two changed files exceed the partial budget".to_string())?;

        assert_ne!(first.diff_identity, second.diff_identity);
        assert_ne!(first.partition_identity, second.partition_identity);
        Ok(())
    }

    fn changed_lines(count: usize) -> Vec<ChangedLine> {
        (1..=count)
            .map(|line| ChangedLine {
                line,
                text: "let value = input + 1;".to_string(),
                new_side_line: line,
            })
            .collect()
    }

    fn no_path_finding_with_infection_summary(summary: &str, evidence: Vec<String>) -> Finding {
        let stage = |state| StageEvidence::new(state, Confidence::Low, "stage");
        Finding {
            analysis_scope: crate::domain::AnalysisScope::Diff,
            confidence_basis: Vec::new(),
            id: "probe:src_lib.rs:predicate:test".to_string(),
            canonical_gap: None,
            probe: Probe {
                before_condition: None,
                id: ProbeId("probe:src_lib.rs:predicate:test".to_string()),
                location: SourceLocation::new("src/lib.rs", 2, 1),
                owner: Some(SymbolId("src/lib.rs::inner".to_string())),
                family: ProbeFamily::Predicate,
                delta: DeltaKind::Control,
                before: None,
                after: Some("if a >= b {".to_string()),
                expression: "if a >= b {".to_string(),
                expected_sinks: Vec::new(),
                required_oracles: Vec::new(),
            },
            class: ExposureClass::NoStaticPath,
            ripr: RiprEvidence {
                reach: stage(StageState::No),
                infect: StageEvidence::new(StageState::Unknown, Confidence::Low, summary),
                propagate: stage(StageState::Yes),
                reveal: RevealEvidence {
                    observe: stage(StageState::No),
                    discriminate: stage(StageState::No),
                },
            },
            confidence: 0.48,
            evidence,
            missing: Vec::new(),
            flow_sinks: Vec::new(),
            activation: ActivationEvidence::default(),
            stop_reasons: Vec::new(),
            related_tests_matched_total: None,
            related_tests: Vec::new(),
            recommended_next_step: None,
            language: None,
            language_status: None,
            owner_kind: None,
            static_limit_kind: None,
            changed_sink: None,
            observed_sink: None,
            oracle_alignment: None,
            alignment_reason: None,
            source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
            base_line: None,
        }
    }

    fn changed_lib_rs_diff() -> Vec<ChangedFile> {
        diff::parse_unified_diff(
            "diff --git a/src/lib.rs b/src/lib.rs\n\
             --- a/src/lib.rs\n\
             +++ b/src/lib.rs\n\
             @@ -1,3 +1,3 @@\n\
             pub fn gate_state(flag: bool) -> bool {\n\
             -    if flag { true } else { false }\n\
             +    if flag { false } else { true }\n\
             }\n",
        )
    }

    fn analyze_diff_error_with_cancelled_token(root: PathBuf) -> Result<String, String> {
        // #1972: a token cancelled before analysis starts (e.g. an expired
        // physical refresh deadline) must surface as a prompt cooperative
        // cancellation error, not a completed or partial result.
        let token = cancellation::AnalysisCancellationToken::new();
        if !token.cancel(cancellation::AnalysisAbortKind::DeadlineExceeded) {
            return Err("test setup: deadline cancel must win on a fresh token".to_string());
        }
        let changed_files = changed_lib_rs_diff();
        let options = AnalysisOptions {
            root,
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
        };
        let policy = OraclePolicy::default();
        let result = cancellation::with_token(&token, || {
            RustAdapter.analyze_diff(&options, &policy, &changed_files)
        });
        match result {
            Err(error) => Ok(error),
            Ok(_) => Err("a pre-cancelled token must not produce a result".to_string()),
        }
    }

    #[test]
    fn pre_cancelled_token_stops_the_diff_file_load_loop() -> Result<(), String> {
        // The changed file exists on disk, so it is selected into the index
        // working set; the load loop's per-file checkpoint is the first
        // checkpoint in program order and must surface the cancellation.
        let root = temp_root("cancel-load-loop")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='cancel-load'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write(
            &root.join("src/lib.rs"),
            "pub fn gate_state(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n",
        )?;
        let error = analyze_diff_error_with_cancelled_token(root)?;
        if !error.contains("DeadlineExceeded") {
            return Err(format!(
                "expected a deadline-exceeded cancellation from the load loop, got: {error}"
            ));
        }
        Ok(())
    }

    #[test]
    fn pre_cancelled_token_stops_the_classify_loop() -> Result<(), String> {
        // The changed file is absent from the on-disk workspace, so the index
        // working set is empty and the load loop never iterates; the first
        // checkpoint hit is the classify loop's per-file checkpoint.
        let root = temp_root("cancel-classify-loop")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='cancel-classify'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        let error = analyze_diff_error_with_cancelled_token(root)?;
        if !error.contains("DeadlineExceeded") {
            return Err(format!(
                "expected a deadline-exceeded cancellation from the classify loop, got: {error}"
            ));
        }
        Ok(())
    }

    #[test]
    fn diff_analysis_treats_cargo_benches_as_evidence_not_production() -> Result<(), String> {
        // #3283: benches/** is excluded from the repo production set today,
        // but the diff path seeds production probes from changed bench files
        // — harness plumbing (`iter!`, black_box, Ok(()) returns) generates
        // recursive obligations. A changed bench must stay indexed evidence
        // without seeding production findings, exactly like tests/**.
        let root = temp_root("benches-are-evidence")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='bench-role'\nversion='0.1.0'\nedition='2024'\n\n[[bench]]\nname='exposure'\nharness = false\n",
        )?;
        write(
            &root.join("src/lib.rs"),
            "pub fn price(amount: i32) -> i32 {\n    if amount > 100 { amount - 10 } else { amount }\n}\n",
        )?;
        write(
            &root.join("benches/exposure.rs"),
            "use criterion::Criterion;\nfn bench_price(c: &mut Criterion) {\n    c.bench_function(\"price\", |b| b.iter(|| price(120)));\n}\ncriterion_group!(benches, bench_price);\ncriterion_main!(benches);\n",
        )?;
        let changed_files = diff::parse_unified_diff(
            "diff --git a/src/lib.rs b/src/lib.rs\n\
         new file mode 100644\n\
         --- /dev/null\n\
         +++ b/src/lib.rs\n\
         @@ -0,0 +1,3 @@\n\
         +pub fn price(amount: i32) -> i32 {\n\
         +    if amount > 100 { amount - 10 } else { amount }\n\
         +}\n\
         diff --git a/benches/exposure.rs b/benches/exposure.rs\n\
         new file mode 100644\n\
         --- /dev/null\n\
         +++ b/benches/exposure.rs\n\
         @@ -0,0 +1,6 @@\n\
         +use criterion::Criterion;\n\
         +fn bench_price(c: &mut Criterion) {\n\
         +    c.bench_function(\"price\", |b| b.iter(|| price(120)));\n\
         +}\n\
         +criterion_group!(benches, bench_price);\n\
         +criterion_main!(benches);\n",
        );

        let result = RustAdapter.analyze_diff(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &changed_files,
        )?;

        assert_eq!(
            result.changed_files, 2,
            "changed-file accounting must retain the bench file"
        );
        assert!(
            result.findings.iter().all(|finding| !finding
                .probe
                .location
                .file
                .to_string_lossy()
                .replace('\\', "/")
                .contains("benches/")),
            "bench harness plumbing must not become production probes: {:?}",
            result.findings
        );
        Ok(())
    }

    #[test]
    fn diff_analysis_seeds_probes_for_changed_repo_automation_files() -> Result<(), String> {
        // `xtask/` is evidence role for repo-mode indexing, but a changed
        // automation file is reviewed behavior. Without the automation
        // exemption the whole diff counted as a changed Rust file yet
        // produced zero candidate lines and no disclosure (the 0.11 Rust
        // challenge p1745 case: 329 changed xtask lines, 0 probes). The
        // exemption must not reach xtask's own integration tests: an
        // unannotated helper under `xtask/tests/` stays evidence.
        let root = temp_root("xtask-automation-seeds")?;
        write(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers = ['xtask']\nresolver = '2'\n",
        )?;
        write(
            &root.join("xtask/Cargo.toml"),
            "[package]\nname='xtask'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write(
            &root.join("xtask/src/main.rs"),
            "fn wedged(stuck: usize, limit: usize) -> bool {\n    stuck > limit\n}\nfn main() {\n    let _ = wedged(1, 0);\n}\n",
        )?;
        write(
            &root.join("xtask/tests/help.rs"),
            "fn rendered(ok: bool) -> &'static str {\n    if ok { \"out\" } else { \"err\" }\n}\n#[test]\nfn help_renders() {\n    assert_eq!(rendered(true), \"out\");\n}\n",
        )?;
        let changed_files = diff::parse_unified_diff(
            "diff --git a/xtask/src/main.rs b/xtask/src/main.rs\n\
         new file mode 100644\n\
         --- /dev/null\n\
         +++ b/xtask/src/main.rs\n\
         @@ -0,0 +1,6 @@\n\
         +fn wedged(stuck: usize, limit: usize) -> bool {\n\
         +    stuck > limit\n\
         +}\n\
         +fn main() {\n\
         +    let _ = wedged(1, 0);\n\
         +}\n\
         diff --git a/xtask/tests/help.rs b/xtask/tests/help.rs\n\
         new file mode 100644\n\
         --- /dev/null\n\
         +++ b/xtask/tests/help.rs\n\
         @@ -0,0 +1,7 @@\n\
         +fn rendered(ok: bool) -> &'static str {\n\
         +    if ok { \"out\" } else { \"err\" }\n\
         +}\n\
         +#[test]\n\
         +fn help_renders() {\n\
         +    assert_eq!(rendered(true), \"out\");\n\
         +}\n",
        );

        let result = RustAdapter.analyze_diff(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &changed_files,
        )?;

        assert_eq!(result.changed_files, 2);
        assert!(
            result.candidate_line_count > 0,
            "a changed automation file must seed candidate lines"
        );
        assert!(
            result.findings.iter().any(|finding| finding
                .probe
                .location
                .file
                .to_string_lossy()
                .replace('\\', "/")
                .ends_with("xtask/src/main.rs")
                && finding.probe.location.line == 2),
            "the changed xtask predicate must become a probe: {:?}",
            result.findings
        );
        assert!(
            result.findings.iter().all(|finding| !finding
                .probe
                .location
                .file
                .to_string_lossy()
                .replace('\\', "/")
                .contains("xtask/tests/")),
            "xtask integration-test helpers must stay evidence: {:?}",
            result.findings
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn diff_analysis_seeds_probes_for_changed_build_scripts() -> Result<(), String> {
        // A root `build.rs` has no `src` component, so repo mode keeps it
        // out of the production set. A changed one used to count as a
        // changed Rust file with zero candidate lines and no disclosure.
        let root = temp_root("build-script-seeds")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='sample'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write(&root.join("src/lib.rs"), "pub fn value() -> u32 { 1 }\n")?;
        write(
            &root.join("build.rs"),
            "fn wants_rerun(stamp: u64, limit: u64) -> bool {\n    stamp > limit\n}\nfn main() {\n    let _ = wants_rerun(1, 0);\n}\n",
        )?;
        let changed_files = diff::parse_unified_diff(
            "diff --git a/build.rs b/build.rs\n\
         new file mode 100644\n\
         --- /dev/null\n\
         +++ b/build.rs\n\
         @@ -0,0 +1,6 @@\n\
         +fn wants_rerun(stamp: u64, limit: u64) -> bool {\n\
         +    stamp > limit\n\
         +}\n\
         +fn main() {\n\
         +    let _ = wants_rerun(1, 0);\n\
         +}\n",
        );

        let result = RustAdapter.analyze_diff(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &changed_files,
        )?;

        assert_eq!(result.changed_files, 1);
        assert!(
            result.findings.iter().any(|finding| finding
                .probe
                .location
                .file
                .to_string_lossy()
                .replace('\\', "/")
                .ends_with("build.rs")
                && finding.probe.location.line == 2),
            "the changed build-script predicate must become a probe: {:?}",
            result.findings
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn diff_analysis_seeds_declared_lib_root_outside_src_with_its_tests() -> Result<(), String> {
        // `[lib] path = "lib/odd.rs"` has no `src` component. A change there
        // used to report one changed file, zero candidate lines and a
        // complete analysis; Draft narrowing also dropped the package's
        // tests, so even a seeded probe read as `no_static_path`.
        let root = temp_root("declared-lib-root")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='odd'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='lib/odd.rs'\n",
        )?;
        write(
            &root.join("lib/odd.rs"),
            "pub fn discount(total: u32) -> u32 {\n    if total > 100 { total - 10 } else { total }\n}\n",
        )?;
        write(
            &root.join("tests/t.rs"),
            "#[test]\nfn discount_applies() {\n    assert_eq!(odd::discount(150), 140);\n}\n",
        )?;
        let changed_files = diff::parse_unified_diff(
            "diff --git a/lib/odd.rs b/lib/odd.rs\n\
         --- a/lib/odd.rs\n\
         +++ b/lib/odd.rs\n\
         @@ -1,3 +1,3 @@\n\
          pub fn discount(total: u32) -> u32 {\n\
         -    if total >= 100 { total - 10 } else { total }\n\
         +    if total > 100 { total - 10 } else { total }\n\
          }\n",
        );

        let result = RustAdapter.analyze_diff(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: None,
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &changed_files,
        )?;

        assert_eq!(result.changed_files, 1);
        let finding = result
            .findings
            .iter()
            .find(|finding| {
                finding
                    .probe
                    .location
                    .file
                    .to_string_lossy()
                    .replace('\\', "/")
                    .ends_with("lib/odd.rs")
            })
            .ok_or_else(|| {
                format!(
                    "the changed lib-root predicate must become a probe: {:?}",
                    result.findings
                )
            })?;
        assert!(
            finding
                .related_tests
                .iter()
                .any(|test| test.name == "discount_applies"),
            "the package's integration test must stay in the Draft index: {:?}",
            finding.related_tests
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    /// Runs a Draft diff analysis over `diff` in `root` (#4435 fixtures).
    fn module_graph_diff(
        root: &Path,
        diff: &str,
    ) -> Result<crate::analysis::language::LanguageDiffResult, String> {
        RustAdapter.analyze_diff(
            &AnalysisOptions {
                root: root.to_path_buf(),
                base: None,
                diff_file: None,
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &diff::parse_unified_diff(diff),
        )
    }

    /// A one-line predicate change in `path`, from `>=` to `>`.
    fn predicate_change_diff(path: &str) -> String {
        format!(
            "diff --git a/{path} b/{path}\n\
             --- a/{path}\n\
             +++ b/{path}\n\
             @@ -1,3 +1,3 @@\n \
             pub fn discount(total: u32) -> u32 {{\n\
             -    if total >= 100 {{ total - 10 }} else {{ total }}\n\
             +    if total > 100 {{ total - 10 }} else {{ total }}\n \
             }}\n"
        )
    }

    const DISCOUNT_SOURCE: &str = "pub fn discount(total: u32) -> u32 {\n    if total > 100 { total - 10 } else { total }\n}\n";

    /// Root-relative finding anchors (the adapter reports them anchored).
    fn finding_files(
        root: &Path,
        result: &crate::analysis::language::LanguageDiffResult,
    ) -> Vec<String> {
        result
            .findings
            .iter()
            .map(|finding| {
                let file = &finding.probe.location.file;
                file.strip_prefix(root)
                    .unwrap_or(file)
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect()
    }

    fn orphan_limitation_paths(
        result: &crate::analysis::language::LanguageDiffResult,
    ) -> Vec<String> {
        result
            .limitations
            .iter()
            .filter(|limitation| {
                limitation
                    .bounded_detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("No Cargo target's module tree"))
            })
            .filter_map(|limitation| limitation.path.clone())
            .collect()
    }

    #[test]
    fn diff_analysis_skips_src_file_no_module_declares() -> Result<(), String> {
        // #4435: `src/unused.rs` sits in the source layout, but no `mod`
        // names it, so rustc never compiles it. The declared sibling in the
        // same diff is the positive control.
        let root = temp_root("module-graph-src-orphan")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
        )?;
        write(&root.join("src/lib.rs"), "pub mod used;\n")?;
        write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
        write(&root.join("src/unused.rs"), DISCOUNT_SOURCE)?;
        let diff = format!(
            "{}{}",
            predicate_change_diff("src/used.rs"),
            predicate_change_diff("src/unused.rs")
        );

        let result = module_graph_diff(&root, &diff)?;

        let files = finding_files(&root, &result);
        assert!(
            files.iter().any(|file| file == "src/used.rs"),
            "the declared module must seed: {files:?}"
        );
        assert!(
            !files.iter().any(|file| file == "src/unused.rs"),
            "an undeclared src file must not seed: {files:?}"
        );
        assert_eq!(orphan_limitation_paths(&result), vec!["src/unused.rs"]);
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    /// The related test names of the finding anchored in `file`.
    fn related_test_names(
        root: &Path,
        result: &crate::analysis::language::LanguageDiffResult,
        file: &str,
    ) -> Vec<String> {
        result
            .findings
            .iter()
            .filter(|finding| {
                let path = &finding.probe.location.file;
                path.strip_prefix(root)
                    .unwrap_or(path)
                    .to_string_lossy()
                    .replace('\\', "/")
                    == file
            })
            .flat_map(|finding| finding.related_tests.iter().map(|test| test.name.clone()))
            .collect()
    }

    const ORPHAN_TEST_SOURCE: &str = "use crate::used::discount;\n\n#[test]\nfn discount_applies() {\n    assert_eq!(discount(150), 140);\n}\n";

    #[test]
    fn diff_analysis_ignores_tests_in_a_file_no_module_declares() -> Result<(), String> {
        // #6965: `src/used_tests.rs` pins the changed function, but no `mod`
        // names it, so rustc never compiles it and its test never runs.
        // Declaring the same file (the control) restores the relation.
        for declared in [false, true] {
            let root = temp_root(if declared {
                "module-graph-declared-test-file"
            } else {
                "module-graph-orphan-test-file"
            })?;
            write(
                &root.join("Cargo.toml"),
                "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
            )?;
            // The orphan's lib spells the declaration only in a comment,
            // which must not spare it the walk (#6984 review).
            let lib = if declared {
                "pub mod used;\n\n#[cfg(test)]\nmod used_tests;\n"
            } else {
                "pub mod used;\n\n// #[cfg(test)]\n// mod used_tests;\n"
            };
            write(&root.join("src/lib.rs"), lib)?;
            write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
            write(&root.join("src/used_tests.rs"), ORPHAN_TEST_SOURCE)?;

            let result = module_graph_diff(&root, &predicate_change_diff("src/used.rs"))?;

            let related = related_test_names(&root, &result, "src/used.rs");
            assert_eq!(
                related.iter().any(|name| name == "discount_applies"),
                declared,
                "declared={declared}: {related:?}"
            );
            fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        }
        Ok(())
    }

    #[test]
    fn diff_analysis_ignores_an_orphan_under_a_src_tests_module_directory() -> Result<(), String> {
        // #6979: `src/tests/` is a module directory, not a Cargo test target.
        // `src/tests/mod.rs` never declares `used_tests`, so rustc never
        // compiles `src/tests/used_tests.rs`. The layout owner must be the
        // package (manifest beside `src/`), not `src/` itself, or the walk
        // finds no manifest there and fails closed. Declaring the file in
        // `src/tests/mod.rs` (the control) restores the relation.
        for declared in [false, true] {
            let root = temp_root(if declared {
                "module-graph-declared-src-tests-file"
            } else {
                "module-graph-orphan-src-tests-file"
            })?;
            write(
                &root.join("Cargo.toml"),
                "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
            )?;
            write(
                &root.join("src/lib.rs"),
                "pub mod used;\n\n#[cfg(test)]\nmod tests;\n",
            )?;
            write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
            let tests_mod = if declared { "mod used_tests;\n" } else { "" };
            write(&root.join("src/tests/mod.rs"), tests_mod)?;
            write(&root.join("src/tests/used_tests.rs"), ORPHAN_TEST_SOURCE)?;

            let result = module_graph_diff(&root, &predicate_change_diff("src/used.rs"))?;

            let related = related_test_names(&root, &result, "src/used.rs");
            assert_eq!(
                related.iter().any(|name| name == "discount_applies"),
                declared,
                "declared={declared}: {related:?}"
            );
            fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        }
        Ok(())
    }

    #[test]
    fn diff_analysis_ignores_tests_in_a_declared_test_target_cargo_skips() -> Result<(), String> {
        // #8016: `tests/x.rs` pins the changed function, but its `[[test]]`
        // entry keeps `cargo test` from running it. The empty entry (the
        // control) is a normal target and keeps the relation.
        let test_source = "use shop::used::discount;\n\n#[test]\nfn discount_applies() {\n    assert_eq!(discount(150), 140);\n}\n\nfn main() {}\n";
        for (label, key, runs) in [
            ("control", "", true),
            ("test-false", "test = false\n", false),
            ("harness-false", "harness = false\n", false),
            (
                "required-features",
                "required-features = [\"never\"]\n",
                false,
            ),
        ] {
            let root = temp_root(&format!("skipped-test-target-{label}"))?;
            write(
                &root.join("Cargo.toml"),
                &format!(
                    "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n\n[workspace]\n\n[features]\nnever = []\n\n[[test]]\nname = \"x\"\n{key}"
                ),
            )?;
            write(&root.join("src/lib.rs"), "pub mod used;\n")?;
            write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
            write(&root.join("tests/x.rs"), test_source)?;

            let result = module_graph_diff(&root, &predicate_change_diff("src/used.rs"))?;

            let related = related_test_names(&root, &result, "src/used.rs");
            assert_eq!(
                related.iter().any(|name| name == "discount_applies"),
                runs,
                "{label}: {related:?}"
            );
            fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        }
        Ok(())
    }

    fn skipped_target_fixture(name: &str, key: &str, test_path: &str) -> Result<PathBuf, String> {
        let root = temp_root(name)?;
        write(
            &root.join("Cargo.toml"),
            &format!(
                "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n\n[workspace]\n\n[[test]]\nname = \"old\"\npath = \"{test_path}\"\n{key}"
            ),
        )?;
        write(
            &root.join("src/lib.rs"),
            "pub mod used;\n\n#[cfg(test)]\nmod unit {\n    #[test]\n    fn lib_test() {}\n}\n",
        )?;
        write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
        write(
            &root.join("tests/old.rs"),
            "#[test]\nfn old_test() {}\n\nfn main() {}\n",
        )?;
        Ok(root)
    }

    use super::{cargo_skipped_test_files, contains_bytes};
    use std::collections::BTreeSet;

    fn skipped_files(
        root: &Path,
        harnesses: &[crate::config::TestHarnessRegistration],
    ) -> Result<BTreeSet<String>, String> {
        let loaded = [
            "src/lib.rs",
            "tests/old.rs",
            "src/main.rs",
            "build.rs",
            "src/bin/tool.rs",
        ]
        .iter()
        .filter(|file| root.join(file).is_file())
        .map(|file| {
            fs::read(root.join(file))
                .map(|bytes| (PathBuf::from(file), bytes))
                .map_err(|err| err.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
        Ok(cargo_skipped_test_files(
            root,
            harnesses,
            &loaded,
            &|bytes| contains_bytes(bytes, b"test"),
        ))
    }

    #[test]
    fn skipped_target_sharing_a_live_library_source_keeps_the_library_tests() -> Result<(), String>
    {
        // #8016 review: `[[test]] path = "src/lib.rs"; test = false` is
        // skipped, but `cargo test --lib` still runs the library's tests.
        let root =
            skipped_target_fixture("skipped-target-shares-lib", "test = false\n", "src/lib.rs")?;
        assert!(skipped_files(&root, &[])?.is_empty());
        for crate_root in ["src/main.rs", "build.rs", "src/bin/tool.rs"] {
            let name = format!("skipped-target-shares-{}", crate_root.replace('/', "-"));
            let shared = skipped_target_fixture(&name, "test = false\n", crate_root)?;
            write(
                &shared.join(crate_root),
                "#[test]\nfn root_test() {}\n\nfn main() {}\n",
            )?;
            assert!(skipped_files(&shared, &[])?.is_empty(), "{crate_root}");
            fs::remove_dir_all(shared).map_err(|error| format!("remove fixture: {error}"))?;
        }
        let own =
            skipped_target_fixture("skipped-target-own-file", "test = false\n", "tests/old.rs")?;
        assert_eq!(
            skipped_files(&own, &[])?,
            BTreeSet::from(["tests/old.rs".to_string()])
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        fs::remove_dir_all(own).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn an_unrelated_harness_registration_does_not_spare_a_harness_off_target() -> Result<(), String>
    {
        use crate::config::{TestHarnessAdapter, TestHarnessKind, TestHarnessRegistration};
        let root = skipped_target_fixture(
            "skipped-target-registration",
            "harness = false\n",
            "tests/old.rs",
        )?;
        let registration = |target: &str| TestHarnessRegistration {
            registration_id: "mimic".to_string(),
            target: PathBuf::from(target),
            kind: TestHarnessKind::CustomHarnessTarget,
            adapter: TestHarnessAdapter::LibtestMimicV1,
            marker: "trial".to_string(),
        };
        let skipped = BTreeSet::from(["tests/old.rs".to_string()]);
        assert_eq!(
            skipped_files(&root, &[registration("tests/mimic.rs")])?,
            skipped
        );
        assert!(skipped_files(&root, &[registration("tests/old.rs")])?.is_empty());
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn a_dirty_manifest_stands_the_skip_pass_down() -> Result<(), String> {
        use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
        use std::sync::Arc;
        let root =
            skipped_target_fixture("skipped-target-dirty", "test = false\n", "tests/old.rs")?;
        let overlay = CommittedSourceOverlay::from_entries(
            &root,
            [("Cargo.toml", Some(&b"[package]\nname='shop'\n"[..]))],
        );
        let stood_down = with_overlay(Some(Arc::new(overlay)), || skipped_files(&root, &[]))?;
        assert!(stood_down.is_empty(), "{stood_down:?}");
        assert_eq!(skipped_files(&root, &[])?.len(), 1);
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn diff_analysis_ignores_a_new_test_file_whose_mod_was_forgotten() -> Result<(), String> {
        // #6984 review: the diff adds `src/used_tests.rs` beside the changed
        // function but no `mod` declares it, so it never compiles. Its own
        // orphan check stops its probes; its tests must not relate to
        // `src/used.rs` either. Declaring it (the control) relates them.
        for declared in [false, true] {
            let root = temp_root(if declared {
                "module-graph-declared-new-test-file"
            } else {
                "module-graph-orphan-new-test-file"
            })?;
            write(
                &root.join("Cargo.toml"),
                "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
            )?;
            let lib = if declared {
                "pub mod used;\n\n#[cfg(test)]\nmod used_tests;\n"
            } else {
                "pub mod used;\n"
            };
            write(&root.join("src/lib.rs"), lib)?;
            write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
            write(&root.join("src/used_tests.rs"), ORPHAN_TEST_SOURCE)?;
            let added = ORPHAN_TEST_SOURCE
                .lines()
                .map(|line| format!("+{line}\n"))
                .collect::<String>();
            let diff = format!(
                "{}diff --git a/src/used_tests.rs b/src/used_tests.rs\n\
                 new file mode 100644\n\
                 --- /dev/null\n\
                 +++ b/src/used_tests.rs\n\
                 @@ -0,0 +1,{} @@\n{added}",
                predicate_change_diff("src/used.rs"),
                ORPHAN_TEST_SOURCE.lines().count(),
            );

            let result = module_graph_diff(&root, &diff)?;

            let related = related_test_names(&root, &result, "src/used.rs");
            assert_eq!(
                related.iter().any(|name| name == "discount_applies"),
                declared,
                "declared={declared}: {related:?}"
            );
            fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        }
        Ok(())
    }

    #[test]
    fn a_changed_orphan_opted_in_as_production_like_stays_indexed() {
        // #6984 review: an opted-in target seeds probes even when no module
        // tree reaches it, so dropping it would leave those probes without
        // owners (a false `no_static_path`). Without the opt-in it drops.
        let file = PathBuf::from("src/support.rs");
        let loaded = vec![(file.clone(), b"#[test]\nfn check() {}\n".to_vec())];
        for opted_in in [false, true] {
            let mut context = crate::analysis::workspace::SourceRoleContext::empty();
            context.module_graph_orphans.insert(file.clone());
            if opted_in {
                context.production_like_targets.insert(file.clone());
            }
            let kept = super::drop_unreached_test_files(
                Path::new("/nonexistent-ripr-root"),
                &context,
                std::slice::from_ref(&file),
                &[],
                loaded.clone(),
            );
            assert_eq!(kept.len(), usize::from(opted_in), "opted_in={opted_in}");
        }
    }

    #[test]
    fn an_unreached_file_of_quickcheck_tests_drops() {
        // #6984 review: `#[quickcheck]` is a built-in test attribute that
        // never spells `test`. A file without any test attribute stays.
        let file = PathBuf::from("src/props.rs");
        let mut context = crate::analysis::workspace::SourceRoleContext::empty();
        context.module_graph_orphans.insert(file.clone());
        for (source, kept) in [
            (
                &b"#[quickcheck]\nfn holds(x: u32) -> bool { x == x }\n"[..],
                0,
            ),
            (&b"#[inline]\nfn holds(x: u32) -> bool { x == x }\n"[..], 1),
        ] {
            let loaded = vec![(file.clone(), source.to_vec())];
            let remaining = super::drop_unreached_test_files(
                Path::new("/nonexistent-ripr-root"),
                &context,
                std::slice::from_ref(&file),
                &[],
                loaded,
            );
            assert_eq!(remaining.len(), kept);
        }
    }

    #[test]
    fn an_unreached_file_of_registered_attribute_tests_drops() {
        // #6984 review: a registered marker that never spells `test` still
        // marks the file as holding tests. Without the registration the
        // file holds no tests and stays.
        let file = PathBuf::from("tests/contracts.rs");
        let loaded = vec![(file.clone(), b"#[myco::spec]\nfn check() {}\n".to_vec())];
        let harness = crate::config::TestHarnessRegistration {
            registration_id: "contracts".to_string(),
            target: file.clone(),
            kind: crate::config::TestHarnessKind::RegisteredAttribute,
            adapter: crate::config::TestHarnessAdapter::ExactAttributeV1,
            marker: "myco::spec".to_string(),
        };
        let mut context = crate::analysis::workspace::SourceRoleContext::empty();
        context.module_graph_orphans.insert(file.clone());
        for registered in [false, true] {
            let harnesses = if registered {
                vec![harness.clone()]
            } else {
                Vec::new()
            };
            let kept = super::drop_unreached_test_files(
                Path::new("/nonexistent-ripr-root"),
                &context,
                std::slice::from_ref(&file),
                &harnesses,
                loaded.clone(),
            );
            assert_eq!(
                kept.len(),
                usize::from(!registered),
                "registered={registered}"
            );
        }
    }

    #[test]
    fn diff_analysis_ignores_integration_tests_autotests_false_leaves_unbuilt() -> Result<(), String>
    {
        // #6965: with `autotests = false` Cargo builds only declared test
        // targets. `tests/unbuilt.rs` is never built; `tests/registered.rs`
        // is declared by name alone and keeps its default path.
        let root = temp_root("module-graph-autotests-off")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\nautotests=false\n\n[[test]]\nname='registered'\n",
        )?;
        write(&root.join("src/lib.rs"), "pub mod used;\n")?;
        write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
        write(
            &root.join("tests/unbuilt.rs"),
            "use shop::used::discount;\n\n#[test]\nfn discount_applies_unbuilt() {\n    assert_eq!(discount(150), 140);\n}\n",
        )?;
        write(
            &root.join("tests/registered.rs"),
            "use shop::used::discount;\n\n#[test]\nfn discount_applies_registered() {\n    assert_eq!(discount(150), 140);\n}\n",
        )?;

        let result = module_graph_diff(&root, &predicate_change_diff("src/used.rs"))?;

        let related = related_test_names(&root, &result, "src/used.rs");
        assert!(
            related
                .iter()
                .any(|name| name == "discount_applies_registered"),
            "the declared test target must relate: {related:?}"
        );
        assert!(
            !related
                .iter()
                .any(|name| name == "discount_applies_unbuilt"),
            "a test autotests=false leaves unbuilt must not relate: {related:?}"
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn diff_analysis_discloses_an_unchanged_file_a_parse_limit_declined() -> Result<(), String> {
        // #9308: `src/deep.rs` is over the nesting budget and outside the
        // diff. The changed file analyzes normally, but the run must not read
        // complete: lexical fallback gave the declined file no probe shapes.
        let root = temp_root("declined-unchanged-file")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
        )?;
        write(&root.join("src/lib.rs"), "pub mod used;\npub mod deep;\n")?;
        write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
        write(
            &root.join("src/deep.rs"),
            &format!(
                "pub fn deep() -> i32 {{ {}1{} }}\n",
                "(".repeat(5_000),
                ")".repeat(5_000)
            ),
        )?;

        let result = module_graph_diff(&root, &predicate_change_diff("src/used.rs"))?;

        let declined = result
            .limitations
            .iter()
            .filter(|limitation| {
                limitation
                    .bounded_detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("declined by a parse limit"))
            })
            .collect::<Vec<_>>();
        assert_eq!(declined.len(), 1, "{:?}", result.limitations);
        let detail = declined[0].bounded_detail.as_deref().unwrap_or_default();
        assert!(
            detail.contains("src/deep.rs (rust_nesting_budget)"),
            "{detail}"
        );
        assert!(!detail.contains("src/used.rs"), "{detail}");
        assert_eq!(
            declined[0].kind,
            crate::analysis_outcome::AnalysisLimitationKind::ProducerFailure
        );
        Ok(())
    }

    #[test]
    fn diff_analysis_gives_a_declined_changed_file_only_its_own_limitation() -> Result<(), String> {
        // The changed declined file already carries the per-file #4722
        // limitation, so the unchanged-file aggregate must not name it again.
        let root = temp_root("declined-changed-file")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
        )?;
        write(&root.join("src/lib.rs"), "pub mod deep;\n")?;
        let deep = format!(
            "pub fn deep(total: u32) -> u32 {{\n    if total > 100 {{ {}1{} }} else {{ 0 }}\n}}\n",
            "(".repeat(5_000),
            ")".repeat(5_000)
        );
        write(&root.join("src/deep.rs"), &deep)?;
        let diff = "diff --git a/src/deep.rs b/src/deep.rs\n\
                    --- a/src/deep.rs\n\
                    +++ b/src/deep.rs\n\
                    @@ -2,1 +2,1 @@\n\
                    -    if total >= 100 { 1 } else { 0 }\n\
                    +    if total > 100 { 1 } else { 0 }\n";

        let result = module_graph_diff(&root, diff)?;

        assert!(
            !result.limitations.iter().any(|limitation| limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("outside the diff"))),
            "{:?}",
            result.limitations
        );
        Ok(())
    }

    #[test]
    fn diff_analysis_names_the_unresolved_path_a_changed_file_is_reached_through()
    -> Result<(), String> {
        // #4435 follow-up: `src/platform/unix_impl.rs` enters the crate only
        // through `#[cfg_attr(unix, path = ...)] mod sys;`, which ripr cannot
        // resolve, so it gets no module context and its findings can miss
        // related tests. It still seeds, and the run names the declaration.
        // `src/used.rs` is reached by a resolved `mod` and earns nothing;
        // `src/sys.rs` (the default resolution) changes only a comment, so
        // it has no finding to qualify.
        let root = temp_root("module-graph-unresolved-route")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
        )?;
        write(
            &root.join("src/lib.rs"),
            "pub mod used;\n#[cfg_attr(unix, path = \"platform/unix_impl.rs\")]\nmod sys;\n",
        )?;
        write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
        write(&root.join("src/platform/unix_impl.rs"), DISCOUNT_SOURCE)?;
        write(
            &root.join("src/sys.rs"),
            "// fallback\npub fn fallback() {}\n",
        )?;
        let diff = format!(
            "{}{}diff --git a/src/sys.rs b/src/sys.rs\n\
             --- a/src/sys.rs\n\
             +++ b/src/sys.rs\n\
             @@ -1,2 +1,2 @@\n\
             -// old fallback\n\
             +// fallback\n \
             pub fn fallback() {{}}\n",
            predicate_change_diff("src/used.rs"),
            predicate_change_diff("src/platform/unix_impl.rs"),
        );

        let result = module_graph_diff(&root, &diff)?;

        let files = finding_files(&root, &result);
        for seeded in ["src/used.rs", "src/platform/unix_impl.rs"] {
            assert!(
                files.iter().any(|file| file == seeded),
                "{seeded} must still seed: {files:?}"
            );
        }
        let routes = result
            .limitations
            .iter()
            .filter(|limitation| {
                limitation
                    .bounded_detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("unresolved `#[path]` target"))
            })
            .collect::<Vec<_>>();
        assert_eq!(
            routes
                .iter()
                .filter_map(|limitation| limitation.path.clone())
                .collect::<Vec<_>>(),
            vec!["src/platform/unix_impl.rs"]
        );
        let recovery = routes
            .first()
            .map(|limitation| limitation.recovery.detail.clone())
            .unwrap_or_default();
        assert!(
            recovery.contains("the `mod` at src/lib.rs:3"),
            "the limitation must name the declaration: {recovery}"
        );
        assert!(orphan_limitation_paths(&result).is_empty());
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn unresolved_route_limitation_bounds_long_paths() -> Result<(), String> {
        let long = PathBuf::from(format!("src/{}.rs", "deep/".repeat(80)));
        let route = (
            PathBuf::from(format!("src/{}/lib.rs", "x".repeat(300))),
            usize::MAX,
        );
        let limitations = super::unresolved_route_limitations(std::iter::once((&long, &route)))?;
        let recovery = limitations
            .first()
            .map(|limitation| limitation.recovery.detail.clone())
            .unwrap_or_default();
        assert!(
            recovery.contains('…') && recovery.contains(&format!(":{}", usize::MAX)),
            "{recovery}"
        );
        Ok(())
    }

    #[test]
    fn diff_analysis_limits_only_orphans_the_layout_rule_would_seed() -> Result<(), String> {
        // #4802 review: an unreached fixture or `tests/data` source was
        // evidence under the layout rule and never seeded, so the module
        // tree takes nothing from it and it earns no limitation. The
        // undeclared `src` file is the control that still does.
        let root = temp_root("module-graph-evidence-orphans")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
        )?;
        write(&root.join("src/lib.rs"), "pub mod used;\n")?;
        write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
        write(&root.join("src/unused.rs"), DISCOUNT_SOURCE)?;
        write(&root.join("fixtures/case/input.rs"), DISCOUNT_SOURCE)?;
        write(&root.join("tests/data/sample.rs"), DISCOUNT_SOURCE)?;
        let diff = format!(
            "{}{}{}",
            predicate_change_diff("src/unused.rs"),
            predicate_change_diff("fixtures/case/input.rs"),
            predicate_change_diff("tests/data/sample.rs")
        );

        let result = module_graph_diff(&root, &diff)?;

        assert_eq!(orphan_limitation_paths(&result), vec!["src/unused.rs"]);
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn diff_analysis_skips_orphan_beside_declared_root_outside_src() -> Result<(), String> {
        // #4435 / #4422 review: below `[lib] path = "lib/odd.rs"` the layout
        // rule granted every file the package owns. `lib/helper.rs` is
        // declared by the root and seeds; `lib/stray.rs` is not and must not.
        let root = temp_root("module-graph-lib-orphan")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='odd'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='lib/odd.rs'\n",
        )?;
        write(&root.join("lib/odd.rs"), "pub mod helper;\n")?;
        write(&root.join("lib/helper.rs"), DISCOUNT_SOURCE)?;
        write(&root.join("lib/stray.rs"), DISCOUNT_SOURCE)?;
        let diff = format!(
            "{}{}",
            predicate_change_diff("lib/helper.rs"),
            predicate_change_diff("lib/stray.rs")
        );

        let result = module_graph_diff(&root, &diff)?;

        let files = finding_files(&root, &result);
        assert!(
            files.iter().any(|file| file == "lib/helper.rs"),
            "the root's declared module must seed: {files:?}"
        );
        assert!(
            !files.iter().any(|file| file == "lib/stray.rs"),
            "an undeclared file beside the root must not seed: {files:?}"
        );
        assert_eq!(orphan_limitation_paths(&result), vec!["lib/stray.rs"]);
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn diff_analysis_seeds_external_root_module_with_its_package_tests() -> Result<(), String> {
        // #4435 / #4422 review: `[lib] path = "../shared/lib.rs"` resolves the
        // root's `mod helper;` to `shared/helper.rs`, whose nearest manifest
        // is not the declaring package. The module seeds and the declaring
        // package's integration test relates to it.
        let root = temp_root("module-graph-external-root")?;
        write(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers=['pkg']\nresolver='2'\n",
        )?;
        write(
            &root.join("pkg/Cargo.toml"),
            "[package]\nname='pkg'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='../shared/lib.rs'\n",
        )?;
        write(
            &root.join("shared/lib.rs"),
            "mod helper;\npub use helper::discount;\n#[path = \"../other/redirected.rs\"]\npub mod redirected;\n",
        )?;
        write(&root.join("shared/helper.rs"), DISCOUNT_SOURCE)?;
        write(&root.join("shared/stray.rs"), DISCOUNT_SOURCE)?;
        // A `#[path]` edge from the external root may leave its directory
        // entirely; that file is declared by `pkg` too.
        write(&root.join("other/redirected.rs"), DISCOUNT_SOURCE)?;
        write(
            &root.join("pkg/tests/t.rs"),
            "#[test]\nfn discount_applies() {\n    assert_eq!(pkg::discount(150), 140);\n}\n",
        )?;
        let diff = format!(
            "{}{}",
            predicate_change_diff("shared/helper.rs"),
            predicate_change_diff("shared/stray.rs")
        );
        let diff = format!("{diff}{}", predicate_change_diff("other/redirected.rs"));

        let result = module_graph_diff(&root, &diff)?;

        let finding = result
            .findings
            .iter()
            .find(|finding| finding.probe.location.file.ends_with("shared/helper.rs"))
            .ok_or_else(|| {
                format!(
                    "the external root's module must seed: {:?}",
                    finding_files(&root, &result)
                )
            })?;
        assert!(
            finding
                .related_tests
                .iter()
                .any(|test| test.name == "discount_applies"),
            "the declaring package's test must relate: {:?}",
            finding.related_tests
        );
        assert!(
            !finding_files(&root, &result)
                .iter()
                .any(|file| file == "shared/stray.rs"),
            "an undeclared file beside the external root must not seed"
        );
        assert!(
            finding_files(&root, &result)
                .iter()
                .any(|file| file == "other/redirected.rs"),
            "a `#[path]` module outside the external root's directory must seed: {:?}",
            finding_files(&root, &result)
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn diff_analysis_keeps_every_package_sharing_an_external_root_in_scope() -> Result<(), String> {
        // #4802 review: two packages compile the same external root. Only
        // the second holds the discriminating test, so keeping just the
        // first declaring package would drop the test that relates.
        let root = temp_root("module-graph-shared-external-root")?;
        write(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers=['first','second']\nresolver='2'\n",
        )?;
        for name in ["first", "second"] {
            write(
                &root.join(format!("{name}/Cargo.toml")),
                &format!(
                    "[package]\nname='{name}'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='../shared/lib.rs'\n"
                ),
            )?;
        }
        write(
            &root.join("shared/lib.rs"),
            "mod helper;\npub use helper::discount;\n",
        )?;
        write(&root.join("shared/helper.rs"), DISCOUNT_SOURCE)?;
        write(
            &root.join("second/tests/t.rs"),
            "#[test]\nfn discount_applies() {\n    assert_eq!(second::discount(150), 140);\n}\n",
        )?;
        let diff = predicate_change_diff("shared/helper.rs");

        let result = module_graph_diff(&root, &diff)?;

        let finding = result
            .findings
            .iter()
            .find(|finding| finding.probe.location.file.ends_with("shared/helper.rs"))
            .ok_or_else(|| {
                format!(
                    "the shared root's module must seed: {:?}",
                    finding_files(&root, &result)
                )
            })?;
        assert!(
            finding
                .related_tests
                .iter()
                .any(|test| test.name == "discount_applies"),
            "the second declaring package's test must relate: {:?}",
            finding.related_tests
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn diff_analysis_skips_children_of_a_replaced_default_lib_root() -> Result<(), String> {
        // #4802 review: `[lib] path = "lib/real.rs"` replaces `src/lib.rs` as
        // the library root, so a module only the unused `src/lib.rs`
        // declares is never compiled. The real root's module is the control.
        let root = temp_root("module-graph-replaced-lib-root")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='real'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='lib/real.rs'\n",
        )?;
        write(&root.join("lib/real.rs"), "pub mod declared;\n")?;
        write(&root.join("lib/declared.rs"), DISCOUNT_SOURCE)?;
        write(&root.join("src/lib.rs"), "pub mod orphan;\n")?;
        write(&root.join("src/orphan.rs"), DISCOUNT_SOURCE)?;
        let diff = format!(
            "{}{}",
            predicate_change_diff("lib/declared.rs"),
            predicate_change_diff("src/orphan.rs")
        );

        let result = module_graph_diff(&root, &diff)?;

        let files = finding_files(&root, &result);
        assert!(
            files.iter().any(|file| file == "lib/declared.rs"),
            "the declared library root's module must seed: {files:?}"
        );
        assert!(
            !files.iter().any(|file| file == "src/orphan.rs"),
            "a module only the replaced src/lib.rs declares must not seed: {files:?}"
        );
        assert_eq!(orphan_limitation_paths(&result), vec!["src/orphan.rs"]);
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn diff_analysis_follows_path_include_and_nested_module_edges() -> Result<(), String> {
        // #4435: `#[path]`, literal `include!`, an out-of-line module nested
        // in an inline one, and a raw-identifier module (`mod r#type;` loads
        // `type.rs`) are all module-tree evidence.
        let root = temp_root("module-graph-edges")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='edges'\nversion='0.1.0'\nedition='2021'\n",
        )?;
        write(
            &root.join("src/lib.rs"),
            "#[path = \"elsewhere/placed.rs\"]\npub mod placed;\n\
             pub mod outer { pub mod inner; }\n\
             pub mod r#type;\n\
             include!(\"fragment.rs\");\n",
        )?;
        write(&root.join("src/elsewhere/placed.rs"), DISCOUNT_SOURCE)?;
        write(&root.join("src/outer/inner.rs"), DISCOUNT_SOURCE)?;
        write(&root.join("src/fragment.rs"), DISCOUNT_SOURCE)?;
        write(&root.join("src/type.rs"), DISCOUNT_SOURCE)?;
        let diff = format!(
            "{}{}{}{}",
            predicate_change_diff("src/elsewhere/placed.rs"),
            predicate_change_diff("src/outer/inner.rs"),
            predicate_change_diff("src/fragment.rs"),
            predicate_change_diff("src/type.rs")
        );

        let result = module_graph_diff(&root, &diff)?;

        let files = finding_files(&root, &result);
        for expected in [
            "src/elsewhere/placed.rs",
            "src/outer/inner.rs",
            "src/fragment.rs",
            "src/type.rs",
        ] {
            assert!(
                files.iter().any(|file| file == expected),
                "`{expected}` is in the module tree and must seed: {files:?}"
            );
        }
        assert!(orphan_limitation_paths(&result).is_empty());
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn diff_analysis_keeps_layout_rule_when_module_tree_is_unknown() -> Result<(), String> {
        // #4435: a `cfg_if!`-wrapped declaration only exists after macro
        // expansion. The walk cannot prove the file unreached, so the
        // layout rule still seeds it rather than dropping a real change.
        let root = temp_root("module-graph-unknown")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='plat'\nversion='0.1.0'\nedition='2021'\n",
        )?;
        write(
            &root.join("src/lib.rs"),
            "cfg_if::cfg_if! {\n    if #[cfg(unix)] { mod unix; }\n}\n",
        )?;
        write(&root.join("src/unix.rs"), DISCOUNT_SOURCE)?;

        let result = module_graph_diff(&root, &predicate_change_diff("src/unix.rs"))?;

        assert!(
            finding_files(&root, &result)
                .iter()
                .any(|file| file == "src/unix.rs"),
            "an unresolvable module tree must keep the layout rule: {:?}",
            finding_files(&root, &result)
        );
        assert!(orphan_limitation_paths(&result).is_empty());
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn diff_analysis_skips_build_scripts_cargo_never_compiles() -> Result<(), String> {
        // `package.build = false`: Cargo never compiles this `build.rs`
        // (it may not even type-check), so it must not seed findings.
        let root = temp_root("build-script-disabled")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='sample'\nversion='0.1.0'\nedition='2024'\nbuild=false\n",
        )?;
        write(&root.join("src/lib.rs"), "pub fn value() -> u32 { 1 }\n")?;
        write(
            &root.join("build.rs"),
            "fn wants_rerun(stamp: u64, limit: u64) -> bool {\n    stamp > limit\n}\nfn main() {\n    let _ = wants_rerun(1, 0);\n}\n",
        )?;
        let changed_files = diff::parse_unified_diff(
            "diff --git a/build.rs b/build.rs\n\
         new file mode 100644\n\
         --- /dev/null\n\
         +++ b/build.rs\n\
         @@ -0,0 +1,6 @@\n\
         +fn wants_rerun(stamp: u64, limit: u64) -> bool {\n\
         +    stamp > limit\n\
         +}\n\
         +fn main() {\n\
         +    let _ = wants_rerun(1, 0);\n\
         +}\n",
        );

        let result = RustAdapter.analyze_diff(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &changed_files,
        )?;

        assert_eq!(result.changed_files, 1);
        assert!(
            result.findings.is_empty(),
            "a disabled build script must not seed probes: {:?}",
            result.findings
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(())
    }

    #[test]
    fn diff_analysis_confirms_declared_test_targets_but_not_unconfirmed_names() -> Result<(), String>
    {
        // #3283: a `[[test]]` target with an explicit path confirms
        // evidence role outside tests/; the same filename without a
        // declaration stays a production subject.
        let root = temp_root("declared-test-target")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='declared-target'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='contract'\npath='src/contract_test.rs'\n",
        )?;
        write(
            &root.join("src/lib.rs"),
            // #4435: the declarations keep the files in the module tree;
            // the diff below covers only the first three lines.
            "pub fn price(amount: i32) -> i32 {\n    if amount > 100 { amount - 10 } else { amount }\n}\nmod unconfirmed_test;\n",
        )?;
        write(
            &root.join("src/contract_test.rs"),
            "fn setup_price(amount: i32) -> i32 {\n    if amount < 0 { 0 } else { price(amount) }\n}\n\n#[test]\nfn price_at_boundary() {\n    assert_eq!(setup_price(100), 90);\n}\n",
        )?;
        write(
            &root.join("src/unconfirmed_test.rs"),
            "pub fn helper_path(amount: i32) -> i32 {\n    if amount < 0 { 0 } else { amount }\n}\n",
        )?;
        let changed_files = diff::parse_unified_diff(
            "diff --git a/src/lib.rs b/src/lib.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/src/lib.rs\n\
             @@ -0,0 +1,3 @@\n\
             +pub fn price(amount: i32) -> i32 {\n\
             +    if amount > 100 { amount - 10 } else { amount }\n\
             +}\n\
             diff --git a/src/contract_test.rs b/src/contract_test.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/src/contract_test.rs\n\
             @@ -0,0 +1,8 @@\n\
             +fn setup_price(amount: i32) -> i32 {\n\
             +    if amount < 0 { 0 } else { price(amount) }\n\
             +}\n\
             +\n\
             +#[test]\n\
             +fn price_at_boundary() {\n\
             +    assert_eq!(setup_price(100), 90);\n\
             +}\n\
             diff --git a/src/unconfirmed_test.rs b/src/unconfirmed_test.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/src/unconfirmed_test.rs\n\
             @@ -0,0 +1,3 @@\n\
             +pub fn helper_path(amount: i32) -> i32 {\n\
             +    if amount < 0 { 0 } else { amount }\n\
             +}\n",
        );
        let result = RustAdapter.analyze_diff(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &changed_files,
        )?;
        let path_text = |finding: &crate::domain::Finding| {
            finding
                .probe
                .location
                .file
                .to_string_lossy()
                .replace('\\', "/")
        };
        assert!(
            result
                .findings
                .iter()
                .all(|finding| !path_text(finding).ends_with("src/contract_test.rs")),
            "a declared [[test]] target must not seed production probes: {:?}",
            result.findings
        );
        assert!(
            result
                .findings
                .iter()
                .any(|finding| path_text(finding).ends_with("src/unconfirmed_test.rs")),
            "an unconfirmed *_test.rs filename stays a production subject: {:?}",
            result.findings
        );
        // The confirmed target's test still relates to the changed owner:
        // evidence stays indexed and usable.
        assert!(
            result
                .findings
                .iter()
                .any(|finding| path_text(finding).ends_with("src/lib.rs")
                    && finding
                        .related_tests
                        .iter()
                        .any(|test| test.name == "price_at_boundary")),
            "the declared target's test must remain usable evidence: {:?}",
            result.findings
        );
        Ok(())
    }

    #[test]
    fn diff_analysis_registered_harness_target_never_seeds_production_probes() -> Result<(), String>
    {
        // #3532: an exact `[analysis.test_harnesses]` registration makes a
        // `harness = false` custom target evidence role outside tests/ —
        // its inert `#[test]` attributes and helper plumbing seed no
        // production probes, while an unregistered sibling does.
        let root = temp_root("registered-harness-diff")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='registered-harness'\nversion='0.1.0'\nedition='2024'\n\n\
             [workspace]\n\n\
             [[test]]\nname='price_mimic'\npath='src/price_mimic.rs'\nharness=false\n",
        )?;
        write(
            &root.join("src/lib.rs"),
            // #4435: the declarations keep the files in the module tree;
            // the diff below covers only the first three lines.
            "pub fn price(amount: i32) -> i32 {\n    if amount > 100 { amount - 10 } else { amount }\n}\nmod unregistered_helper;\n",
        )?;
        write(
            &root.join("src/price_mimic.rs"),
            "use libtest_mimic::Trial;\n\nfn setup_price(amount: i32) -> i32 {\n    if amount < 0 { 0 } else { price(amount) }\n}\n\n#[test]\nfn inert_without_the_harness() {\n    assert_eq!(setup_price(100), 90);\n}\n\nfn trials() -> Vec<Trial> {\n    vec![Trial::test(\"price_at_boundary\", || {\n        assert_eq!(setup_price(100), 90);\n    })]\n}\n",
        )?;
        write(
            &root.join("src/unregistered_helper.rs"),
            "pub fn helper_path(amount: i32) -> i32 {\n    if amount < 0 { 0 } else { amount }\n}\n",
        )?;
        let mut diff_text = String::new();
        let mut add_file = |path: &str, lines: &[&str]| {
            diff_text.push_str(&format!("diff --git a{path} b{path}\n"));
            diff_text.push_str("new file mode 100644\n");
            diff_text.push_str("--- /dev/null\n");
            diff_text.push_str(&format!("+++ b{path}\n"));
            diff_text.push_str(&format!("@@ -0,0 +1,{} @@\n", lines.len()));
            for line in lines {
                diff_text.push_str(&format!("+{line}\n"));
            }
        };
        add_file(
            "/src/lib.rs",
            &[
                "pub fn price(amount: i32) -> i32 {",
                "    if amount > 100 { amount - 10 } else { amount }",
                "}",
            ],
        );
        add_file(
            "/src/price_mimic.rs",
            &[
                "use libtest_mimic::Trial;",
                "",
                "fn setup_price(amount: i32) -> i32 {",
                "    if amount < 0 { 0 } else { price(amount) }",
                "}",
                "",
                "#[test]",
                "fn inert_without_the_harness() {",
                "    assert_eq!(setup_price(100), 90);",
                "}",
                "",
                "fn trials() -> Vec<Trial> {",
                "    vec![Trial::test(\"price_at_boundary\", || {",
                "        assert_eq!(setup_price(100), 90);",
                "    })]",
                "}",
            ],
        );
        add_file(
            "/src/unregistered_helper.rs",
            &[
                "pub fn helper_path(amount: i32) -> i32 {",
                "    if amount < 0 { 0 } else { amount }",
                "}",
            ],
        );
        let changed_files = diff::parse_unified_diff(&diff_text);
        let result = RustAdapter.analyze_diff(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: vec![crate::config::TestHarnessRegistration {
                    registration_id: "mimic-suite".to_string(),
                    target: std::path::PathBuf::from("src/price_mimic.rs"),
                    kind: crate::config::TestHarnessKind::CustomHarnessTarget,
                    adapter: crate::config::TestHarnessAdapter::LibtestMimicV1,
                    marker: "libtest_mimic".to_string(),
                }],
            },
            &OraclePolicy::default(),
            &changed_files,
        )?;
        let finding_files = result
            .findings
            .iter()
            .map(|finding| {
                finding
                    .probe
                    .location
                    .file
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect::<Vec<_>>();
        assert!(
            finding_files
                .iter()
                .all(|file| !file.ends_with("src/price_mimic.rs")),
            "a registered harness target must not seed production probes: {finding_files:?}"
        );
        assert!(
            finding_files
                .iter()
                .any(|file| file.ends_with("src/unregistered_helper.rs")),
            "an unregistered sibling stays a production subject: {finding_files:?}"
        );
        // The harness registry's subject facts ride on the diff result.
        assert_eq!(result.harness_projections.len(), 1);
        assert_eq!(result.harness_projections[0].registration_id, "mimic-suite");
        assert!(
            result.harness_projections[0]
                .subjects
                .iter()
                .any(|subject| subject.name == "price_at_boundary"),
            "the exact trial registration is a projected subject"
        );
        Ok(())
    }

    #[test]
    fn diff_analysis_misdeclared_harness_target_keeps_seeding_and_records_the_conflict()
    -> Result<(), String> {
        // #3608: a `custom_harness` registration whose target does not
        // match any Cargo `[[test]]` target keeps seeding production
        // seams (no file-wide evidence role on an unverified premise) and
        // records the conflict as a typed limitation.
        let root = temp_root("misdeclared-harness-diff")?;
        write(
            &root.join("Cargo.toml"),
            // The manifest carries a [workspace] table so the fixture is a
            // standalone workspace root, and deliberately declares nothing
            // for src/price_mimic.rs: the registration below is misdeclared.
            "[package]\nname='registered-harness'\nversion='0.1.0'\nedition='2024'\n\n[workspace]\n",
        )?;
        write(
            &root.join("src/lib.rs"),
            // #4435: the declarations keep the files in the module tree;
            // the diff below covers only the first three lines.
            "pub fn price(amount: i32) -> i32 {\n    if amount > 100 { amount - 10 } else { amount }\n}\nmod price_mimic;\nmod unregistered_helper;\n",
        )?;
        write(
            &root.join("src/price_mimic.rs"),
            "use libtest_mimic::Trial;\n\nfn setup_price(amount: i32) -> i32 {\n    if amount < 0 { 0 } else { price(amount) }\n}\n\nfn trials() -> Vec<Trial> {\n    vec![Trial::test(\"price_at_boundary\", || {\n        assert_eq!(setup_price(100), 90);\n    })]\n}\n",
        )?;
        write(
            &root.join("src/unregistered_helper.rs"),
            "pub fn helper_path(amount: i32) -> i32 {\n    if amount < 0 { 0 } else { amount }\n}\n",
        )?;
        let mut diff_text = String::new();
        let mut add_file = |path: &str, lines: &[&str]| {
            diff_text.push_str(&format!("diff --git a{path} b{path}\n"));
            diff_text.push_str("new file mode 100644\n");
            diff_text.push_str("--- /dev/null\n");
            diff_text.push_str(&format!("+++ b{path}\n"));
            diff_text.push_str(&format!("@@ -0,0 +1,{} @@\n", lines.len()));
            for line in lines {
                diff_text.push_str(&format!("+{line}\n"));
            }
        };
        add_file(
            "/src/lib.rs",
            &[
                "pub fn price(amount: i32) -> i32 {",
                "    if amount > 100 { amount - 10 } else { amount }",
                "}",
            ],
        );
        add_file(
            "/src/price_mimic.rs",
            &[
                "use libtest_mimic::Trial;",
                "",
                "fn setup_price(amount: i32) -> i32 {",
                "    if amount < 0 { 0 } else { price(amount) }",
                "}",
                "",
                "fn trials() -> Vec<Trial> {",
                "    vec![Trial::test(\"price_at_boundary\", || {",
                "        assert_eq!(setup_price(100), 90);",
                "    })]",
                "}",
            ],
        );
        add_file(
            "/src/unregistered_helper.rs",
            &[
                "pub fn helper_path(amount: i32) -> i32 {",
                "    if amount < 0 { 0 } else { amount }",
                "}",
            ],
        );
        let changed_files = diff::parse_unified_diff(&diff_text);
        let result = RustAdapter.analyze_diff(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: vec![crate::config::TestHarnessRegistration {
                    registration_id: "mimic-suite".to_string(),
                    target: std::path::PathBuf::from("src/price_mimic.rs"),
                    kind: crate::config::TestHarnessKind::CustomHarnessTarget,
                    adapter: crate::config::TestHarnessAdapter::LibtestMimicV1,
                    marker: "libtest_mimic".to_string(),
                }],
            },
            &OraclePolicy::default(),
            &changed_files,
        )?;
        let finding_files = result
            .findings
            .iter()
            .map(|finding| {
                finding
                    .probe
                    .location
                    .file
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect::<Vec<_>>();
        assert!(
            finding_files
                .iter()
                .any(|file| file.ends_with("src/price_mimic.rs")),
            "the misdeclared target keeps seeding production seams: {finding_files:?}"
        );
        let projection = result
            .harness_projections
            .iter()
            .find(|projection| projection.registration_id == "mimic-suite")
            .ok_or("missing harness projection")?;
        assert!(
            projection.subjects.is_empty(),
            "a misdeclared target establishes no trial subjects: {:?}",
            projection.subjects
        );
        assert!(
            projection.limitations.iter().any(|limitation| {
                limitation.code == "target_not_declared"
                    && limitation.detail.contains("src/price_mimic.rs")
            }),
            "the conflict is recorded with the target named: {:?}",
            projection.limitations
        );
        Ok(())
    }

    #[test]
    fn diff_analysis_opt_in_restores_production_like_analysis() -> Result<(), String> {
        // #3283: `production_like_targets` restores ordinary production
        // analysis for the selected target only.
        let root = temp_root("production-like-opt-in")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='opt-in'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write(
            &root.join("src/lib.rs"),
            "pub fn price(amount: i32) -> i32 {\n    if amount > 100 { amount - 10 } else { amount }\n}\n",
        )?;
        write(
            &root.join("tests/api_contract.rs"),
            "pub fn contract_helper(amount: i32) -> i32 {\n    if amount < 0 { 0 } else { amount }\n}\n",
        )?;
        write(
            &root.join("tests/other.rs"),
            "pub fn other_helper(amount: i32) -> i32 {\n    if amount < 0 { 0 } else { amount }\n}\n",
        )?;
        let changed_files = diff::parse_unified_diff(
            "diff --git a/src/lib.rs b/src/lib.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/src/lib.rs\n\
             @@ -0,0 +1,3 @@\n\
             +pub fn price(amount: i32) -> i32 {\n\
             +    if amount > 100 { amount - 10 } else { amount }\n\
             +}\n\
             diff --git a/tests/api_contract.rs b/tests/api_contract.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/tests/api_contract.rs\n\
             @@ -0,0 +1,3 @@\n\
             +pub fn contract_helper(amount: i32) -> i32 {\n\
             +    if amount < 0 { 0 } else { amount }\n\
             +}\n\
             diff --git a/tests/other.rs b/tests/other.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/tests/other.rs\n\
             @@ -0,0 +1,3 @@\n\
             +pub fn other_helper(amount: i32) -> i32 {\n\
             +    if amount < 0 { 0 } else { amount }\n\
             +}\n",
        );
        let mut production_like = std::collections::BTreeSet::new();
        production_like.insert(std::path::PathBuf::from("tests/api_contract.rs"));
        let result = RustAdapter.analyze_diff(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: production_like,
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &changed_files,
        )?;
        let path_text = |finding: &crate::domain::Finding| {
            finding
                .probe
                .location
                .file
                .to_string_lossy()
                .replace('\\', "/")
        };
        assert!(
            result
                .findings
                .iter()
                .any(|finding| path_text(finding).ends_with("tests/api_contract.rs")),
            "the opted-in target is analyzed as production-like: {:?}",
            result.findings
        );
        assert!(
            result
                .findings
                .iter()
                .all(|finding| !path_text(finding).ends_with("tests/other.rs")),
            "sibling test targets stay evidence-only: {:?}",
            result.findings
        );
        Ok(())
    }

    #[test]
    fn façade_reexports_lexical_helpers_owned_by_probes() {
        assert_eq!(
            super::changed_let_binding("let end = input.len();"),
            Some(("end", "input.len()"))
        );
        assert_eq!(
            super::changed_let_binding("let end = input.len();"),
            super::probes::changed_let_binding("let end = input.len();"),
            "the façade must not keep a second changed_let_binding implementation"
        );
        let source = "// hidden\nkeep();";
        let masked = super::mask_rust_comments_and_strings(source);
        assert_eq!(
            masked,
            super::probes::mask_rust_comments_and_strings(source)
        );
        assert!(masked.contains("keep();"));
        assert!(!masked.contains("hidden"));
        assert_eq!(masked.len(), source.len());
    }

    #[test]
    fn probe_and_oracle_limit_sequence_lets_ffi_replace_wrapper_error() {
        let mut finding = no_path_finding_with_infection_summary("stage", Vec::new());
        finding.class = ExposureClass::WeaklyExposed;
        finding.probe.family = ProbeFamily::ErrorPath;
        finding.probe.expression = "try_parse(raw).map_err(Into::into)".to_string();
        finding.probe.owner = Some(SymbolId("src/lib.rs::exported_fn".to_string()));
        finding.related_tests = vec![RelatedTest {
            name: "covers".to_string(),
            file: PathBuf::from("tests/it.rs"),
            line: 4,
            oracle: None,
            oracle_kind: OracleKind::Unknown,
            oracle_strength: OracleStrength::None,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }];

        let rust_owner = FunctionSummary {
            id: SymbolId("src/lib.rs::exported_fn".to_string()),
            name: "exported_fn".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 5,
            body: "pub fn exported_fn(raw: &str) -> Result<(), Box<dyn std::error::Error>> { try_parse(raw).map_err(Into::into) }".into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            impl_context: Default::default(),
            item: Default::default(),
        };
        let rust_index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![rust_owner.clone()],
            ..Default::default()
        });
        let probe = finding.probe.clone();
        apply_probe_and_oracle_limits(&mut finding, &probe, &rust_index, None, None, None);
        assert_eq!(
            finding.static_limit_kind,
            Some(StaticLimitKind::WrapperErrorBindingUnresolved),
            "without FFI attrs the wrapper-error owner must win"
        );

        let mut ffi_finding = finding.clone();
        ffi_finding.static_limit_kind = None;
        ffi_finding.evidence.clear();
        let mut ffi_owner = rust_owner;
        ffi_owner.attrs = vec!["#[no_mangle]".to_string()].into();
        let ffi_index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![ffi_owner],
            ..Default::default()
        });
        let probe = ffi_finding.probe.clone();
        apply_probe_and_oracle_limits(&mut ffi_finding, &probe, &ffi_index, None, None, None);
        assert_eq!(
            ffi_finding.static_limit_kind,
            Some(StaticLimitKind::CrossLanguageOracleVisibilityUnresolved),
            "cross-language must replace a Rust-gap wrapper-error limitation"
        );
    }
}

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
#[cfg(test)]
mod proximity_reach_tests;
