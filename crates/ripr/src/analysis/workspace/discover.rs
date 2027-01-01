use crate::analysis::cancellation;
use crate::analysis::committed_source::{is_dir_at, is_file_at};
use crate::analysis::language::{
    LanguageAdapter, LanguageId, RustAdapter, route, unanalyzed_source_language,
};
use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};
use crate::config::language_detection::is_skipped_walk_dir_name;
use std::path::{Path, PathBuf};

mod unreadable;
mod walk_prune;
pub(crate) use unreadable::refuse_unreadable_dir_over_changed_path;
pub(crate) use walk_prune::clear_command_walk_prune_cache;

const DEFAULT_IGNORED_DIRS: &[&str] = &[
    ".git",
    "target",
    ".ripr",
    ".direnv",
    "fixtures",
    "node_modules",
];

/// Whether a directory with this name is excluded by default.
pub(crate) fn is_ignored_dir_name(name: &str) -> bool {
    DEFAULT_IGNORED_DIRS.contains(&name)
}

/// Directories below which Cargo resolves a package's modules.
const SOURCE_TREE_DIRS: [&str; 4] = ["src", "tests", "benches", "examples"];

/// The answer of [`walk_skips_rust_dir`] for a consumer that holds only a
/// path: whether a directory named `target`, with the components `before` it
/// and `next` after it, holds Rust sources rather than Cargo's build output
/// (#23446). It sits in a source tree, or it is a package that owns a `src`
/// (Cargo never writes `target/src`). A consumer with the workspace at hand
/// records [`walk_enters`] in the source-role context instead, which wins.
pub(crate) fn is_source_target_dir(before: &[&str], next: Option<&str>) -> bool {
    next == Some("src")
        || before
            .iter()
            .any(|component| SOURCE_TREE_DIRS.contains(component))
}

/// Whether the Rust source walk skips recursive descent into `dir`, below
/// `root`: an ignored name other than `target`, or a Cargo build directory
/// ([`walk_skips_build_dir`]). The single owner of that rule for every walk
/// that must see the same Rust files as discovery. An exact module declared
/// inside a skipped directory is read separately, never by descending into it.
pub(crate) fn walk_skips_rust_dir(root: &Path, dir: &Path) -> bool {
    walk_skips_build_dir(root, dir)
        || dir
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name != "target" && is_ignored_dir_name(name))
}

/// Whether `dir` holds what Cargo built, judged by position and never by the
/// name `target` alone (#23446). A `target` is build output beside a
/// `Cargo.toml`, beside a source tree ([`holds_build_output`]) or when it
/// carries Cargo's marker files. A `target` with its own `Cargo.toml` is a
/// package of that name and is entered; when Cargo also builds into it, its
/// output directories are not. A fixed number of names is looked up, never a
/// directory listing: the walk asks once per file.
pub(crate) fn walk_skips_build_dir(root: &Path, dir: &Path) -> bool {
    let Some(name) = dir.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let parent = dir.parent().unwrap_or(dir);
    if parent.file_name().is_some_and(|parent| parent == "target")
        && !SOURCE_TREE_DIRS.contains(&name)
        && (matches!(name, "debug" | "release" | "package" | "doc" | "tmp")
            || has_profile_lock(dir)
            || has_profile_lock(&dir.join("debug"))
            || has_profile_lock(&dir.join("release")))
        && has_build_markers(parent)
        && is_file_at(&parent.join("Cargo.toml"))
    {
        return true;
    }
    name == "target"
        && !is_file_at(&dir.join("Cargo.toml"))
        && (is_file_at(&parent.join("Cargo.toml"))
            || holds_build_output(root, parent)
            || has_build_markers(dir))
}

/// Whether a `target` in `parent` is build output without a manifest: `parent`
/// is the analysis root or holds a `src`, and is not itself a source tree.
/// Fixtures and layouts Cargo did not write have no `Cargo.toml` to say so.
fn holds_build_output(root: &Path, parent: &Path) -> bool {
    !parent
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| SOURCE_TREE_DIRS.contains(&name))
        && (parent == root || is_dir_at(&parent.join("src")))
}

/// The markers Cargo writes into a build directory. They are never committed,
/// so they are read from disk even on a committed-history run.
fn has_build_markers(dir: &Path) -> bool {
    dir.join("CACHEDIR.TAG").is_file()
        || dir.join(".rustc_info.json").is_file()
        || has_profile_lock(&dir.join("debug"))
        || has_profile_lock(&dir.join("release"))
}

fn has_profile_lock(dir: &Path) -> bool {
    dir.join(".cargo-lock").is_file()
}

/// Whether a skipped directory can also hold a declared Rust module.
fn may_hold_module(dir: &Path) -> bool {
    matches!(
        dir.file_name().and_then(|n| n.to_str()),
        Some("fixtures" | "node_modules" | "target")
    )
}

/// Whether the Rust source walk reaches the file `relative` below `root`.
pub(crate) fn walk_enters(root: &Path, relative: &Path) -> bool {
    let Some(parent) = relative.parent() else {
        return true;
    };
    let mut dir = root.to_path_buf();
    for component in parent.components() {
        dir.push(component);
        if walk_skips_rust_dir(root, &dir) {
            return may_hold_module(&dir)
                && relative.extension().is_some_and(|ext| ext == "rs")
                && dir.strip_prefix(root).is_ok_and(|prefix| {
                    super::module_graph::directory_modules(root, prefix).contains_key(relative)
                });
        }
    }
    true
}

/// Whether any directory component of a repo-relative `/`-separated path is
/// one the workspace walk never enters by name. The single owner of that
/// rule, so a consumer deciding "would the producer have analyzed this file"
/// cannot drift from `visit` (#9599). Only a top-level `fixtures` or
/// `node_modules` rules out a Rust file by name: below a possible crate
/// root the producer checks exact module membership (#23710).
/// A `target` component never decides a `.rs` path:
/// the walk judges that name by position ([`walk_enters`]), which a path
/// cannot show (a workspace member `crates/target/foo/src/lib.rs` and a
/// packaged copy `target/package/foo/src/lib.rs` have the same shape). A
/// consumer holding only the path joins it against the files the producer's
/// walk listed (#23446).
pub(crate) fn path_enters_ignored_dir(path: &str) -> bool {
    let mut components = path.split('/').collect::<Vec<_>>();
    components.pop();
    let rust = path.ends_with(".rs");
    components.iter().enumerate().any(|(index, component)| {
        DEFAULT_IGNORED_DIRS.contains(component)
            && !(rust
                && (*component == "target"
                    || (index > 0 && matches!(*component, "fixtures" | "node_modules"))))
    })
}

/// Changed source files that are not regular files in the working tree.
///
/// Sparse checkout, local deletes and symlinks drop these from disk walks, so the
/// owner never enters the index. Callers must disclose that as a named
/// limitation instead of classifying the missing owner as
/// `no_static_path` (#4586). Non-source paths (docs, manifests) are
/// ignored: they are not analysis subjects.
pub(crate) fn changed_source_files_absent_from_worktree<'a>(
    root: &Path,
    changed_paths: impl IntoIterator<Item = &'a Path>,
) -> Vec<PathBuf> {
    let mut absent = Vec::new();
    for path in changed_paths {
        if route(path).is_none() {
            continue;
        }
        if worktree_contains_regular_source_file(root, path) {
            continue;
        }
        absent.push(PathBuf::from(super::classify::normalize_path(path)));
    }
    absent.sort();
    absent.dedup();
    absent
}

/// Shared admission disclosure for a changed source path with no regular worktree file.
pub(crate) fn limitations_for_absent_changed_files(
    root: &Path,
    paths: &[PathBuf],
) -> Result<Vec<AnalysisLimitation>, String> {
    paths
        .iter()
        .map(|path| {
            let display = super::classify::normalize_path(path);
            let (recovery, detail) = match unread_side_prefix(root, path) {
                Some(prefix) => (
                    format!(
                        "If the patch was written with a custom side prefix{prefix}, ripr does not read it: write the patch with `git diff --src-prefix=a/ --dst-prefix=b/` (or `--no-prefix`). Otherwise check out the missing file or disable sparse checkout for it. Then re-run the analysis."
                    ),
                    format!(
                        "changed file is absent from the working tree under the name the patch gives, but the same path without its first component{prefix} is a regular source file under the selected root, which a custom patch side prefix would explain; probes for this file were withheld"
                    ),
                ),
                None => (
                    "Check out the missing file, disable sparse checkout for it, or restore a regular source file under real directories below the selected root, then re-run the analysis.".to_string(),
                    "changed file is absent from the working tree or is not a discoverable regular source file (sparse checkout, local delete, or symlink); probes for this file were withheld".to_string(),
                ),
            };
            AnalysisLimitation::new(
                AnalysisLimitationKind::ChangedFileAbsentFromWorktree,
                AnalysisStage::LanguageAdapter,
                AnalysisRecovery::new(AnalysisRecoveryKind::Retry, recovery)?,
            )
            .with_path(&display)?
            .with_affected_items(1)?
            .with_detail(detail)
        })
        .collect()
}

/// The first component of an absent changed path, as a parenthesized quote
/// for display (or empty when it is not echoed), when the path without it is a regular source file under `root` (#15103). A
/// patch written with custom side prefixes (`--src-prefix=old/
/// --dst-prefix=new/`) keeps the prefix in every path ripr reads; git's
/// default and mnemonic prefixes are already stripped by the diff parser.
/// A long first component, or one with a backtick or control character, is
/// not echoed, so the hint never carries unbounded or markup-breaking text.
fn unread_side_prefix(root: &Path, path: &Path) -> Option<String> {
    let mut components = path.components();
    let first = match components.next()? {
        std::path::Component::Normal(first) => first.to_str()?,
        _ => return None,
    };
    let rest = components.as_path();
    // The exact stripped path only: the crate-subdirectory suffix matching
    // of `worktree_regular_source_file` would let a real directory pass.
    if rest.as_os_str().is_empty() || !is_regular_source_below_root(root, rest) {
        return None;
    }
    let echoable =
        first.chars().count() <= 32 && !first.chars().any(|c| c == '`' || c.is_control());
    Some(if echoable {
        format!(" (`{first}/`)")
    } else {
        String::new()
    })
}

/// Absent-file disclosure for a consumer that keeps earlier evidence, such as
/// the pilot supplement (`classify_seams_in_files_at_with_config`): a name the
/// portable limitation path refuses (for example a drive-like `C:missing.rs`
/// changed file on Unix) must not discard the whole report. Returns the
/// canonical per-file limitations, or one bounded, path-less limitation
/// naming the refusal so the withheld coverage stays disclosed.
pub(crate) fn supplement_absent_file_limitations(
    root: &Path,
    paths: &[PathBuf],
) -> Result<Vec<AnalysisLimitation>, String> {
    match limitations_for_absent_changed_files(root, paths) {
        Ok(limitations) => Ok(limitations),
        Err(error) => {
            // `bounded_detail` rejects over-long text instead of truncating,
            // and the refusal embeds the refused path, so bound it here.
            let error = error.chars().take(256).collect::<String>();
            Ok(vec![AnalysisLimitation::new(
                AnalysisLimitationKind::ChangedFileAbsentFromWorktree,
                AnalysisStage::LanguageAdapter,
                AnalysisRecovery::new(
                    AnalysisRecoveryKind::Retry,
                    "Check out the missing file, disable sparse checkout for it, or restore a regular source file under real directories below the selected root, then re-run the analysis.",
                )?,
            )
            .with_affected_items(paths.len() as u64)?
            .with_detail(format!(
                "the absent changed-file disclosure was refused by the portable path ({error}); named coverage for these absent files was withheld and other changed files keep their classified seams"
            ))?])
        }
    }
}

pub(crate) fn worktree_contains_regular_source_file(root: &Path, relative: &Path) -> bool {
    worktree_regular_source_file(root, relative).is_some()
}

/// Where the changed path `relative` is on disk as a regular file reached
/// through real directories below `root`, when it is.
pub(crate) fn worktree_regular_source_file(root: &Path, relative: &Path) -> Option<PathBuf> {
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return None;
    }
    if is_regular_source_below_root(root, relative) {
        return Some(root.join(relative));
    }
    // A name that is not valid UTF-8 has no lossless string form: match the
    // crate-subroot suffix by raw components, or a raw name would be looked
    // up as its U+FFFD twin (#17008).
    if relative.to_str().is_none() {
        return raw_suffix_below_root(root, relative);
    }
    // Git diffs keep the repository-relative path. `--root` is often a
    // crate subdirectory, so `root.join(diff_path)` misses a file that
    // is on disk as the matching suffix (`src/lib.rs` under
    // `examples/sample` while the diff names
    // `crates/ripr/examples/sample/src/lib.rs`). Accept a suffix only
    // when the stripped prefix is a trailing component sequence of
    // `root`; a sibling crate's `src/lib.rs` must not count.
    let normalized = super::classify::normalize_path(relative);
    let root_norm = super::classify::normalize_path(root);
    for (prefix, suffix) in path_prefix_suffix_pairs(&normalized) {
        // A one-component prefix (`src`) matching only the root
        // basename would map `src/lib.rs` onto a root-level `lib.rs`
        // when `--root` itself is named `src`. Require a multi-segment
        // crate/repo prefix, as in `crates/ripr/examples/sample`.
        if !prefix.contains('/') || !root_ends_with_prefix(&root_norm, prefix) {
            continue;
        }
        if is_regular_source_below_root(root, Path::new(suffix)) {
            return Some(root.join(suffix));
        }
    }
    None
}

/// [`worktree_regular_source_file`]'s crate-subroot suffix rule by raw path
/// components: the stripped prefix must be at least two components and the
/// trailing components of `root`.
fn raw_suffix_below_root(root: &Path, relative: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(name) => parts.push(name),
            Component::CurDir => {}
            _ => return None,
        }
    }
    let root_parts = root
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect::<Vec<_>>();
    (2..parts.len()).find_map(|split| {
        let (prefix, suffix) = parts.split_at(split);
        if !root_parts.ends_with(prefix) {
            return None;
        }
        let suffix = suffix.iter().collect::<PathBuf>();
        is_regular_source_below_root(root, &suffix).then(|| root.join(suffix))
    })
}

pub(crate) fn is_regular_source_below_root(root: &Path, relative: &Path) -> bool {
    // A committed-history run asks about `HEAD`, which holds a file the
    // working tree deleted (#21936).
    if let Some(present) = crate::analysis::committed_source::file_presence_at(&root.join(relative))
    {
        return present;
    }
    // The selected root may itself be an alias. Below that boundary, match
    // discovery's no-follow semantics for both directory and source entries.
    // Inspecting only the leaf would still follow a symlinked parent directory.
    let mut components = relative
        .components()
        .filter(|component| !matches!(component, std::path::Component::CurDir))
        .peekable();
    let mut path = root.to_path_buf();
    while let Some(component) = components.next() {
        let std::path::Component::Normal(name) = component else {
            return false;
        };
        path.push(name);
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            return false;
        };
        if components.peek().is_none() {
            return metadata.is_file();
        }
        if !metadata.is_dir() {
            return false;
        }
    }
    false
}

fn path_prefix_suffix_pairs(normalized: &str) -> impl Iterator<Item = (&str, &str)> {
    let bytes = normalized.as_bytes();
    (0..normalized.len()).filter_map(move |idx| {
        if idx == 0 || bytes.get(idx) != Some(&b'/') {
            return None;
        }
        let prefix = normalized.get(..idx)?;
        let suffix = normalized.get(idx + 1..)?;
        if prefix.is_empty() || suffix.is_empty() {
            return None;
        }
        Some((prefix, suffix))
    })
}

fn root_ends_with_prefix(root_norm: &str, prefix: &str) -> bool {
    root_norm == prefix || root_norm.ends_with(&format!("/{prefix}"))
}

/// Test-only count of `discover_rust_files` walks on the observing thread
/// (#8547 remaining discovery-floor proof). Thread local so parallel tests
/// never pollute each other's counts.
#[cfg(test)]
#[path = "discover/discover_probe_tests.rs"]
pub(crate) mod discover_probe;

pub fn discover_rust_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let (files, unreadable) = discover_rust_files_tolerating_unreadable(root)?;
    match unreadable.into_iter().next() {
        Some((_, message)) => Err(message),
        None => Ok(files),
    }
}

/// A directory the Rust walk could not read: its repo-relative path and the
/// refusal message `discover_rust_files` reports for it.
pub(crate) type UnreadableDir = (PathBuf, String);

/// [`discover_rust_files`] that skips a below-root directory it cannot read
/// and returns it, so a caller that can disclose the gap keeps analyzing (an
/// unreadable unchanged directory must not abort the run). An unreadable root
/// is still an error.
pub(crate) fn discover_rust_files_tolerating_unreadable(
    root: &Path,
) -> Result<(Vec<PathBuf>, Vec<UnreadableDir>), String> {
    #[cfg(test)]
    discover_probe::record();
    let mut out = Vec::new();
    let mut unreadable = Vec::new();
    let adapter = RustAdapter;
    let prune = walk_prune::WalkPrune::shared(root);
    visit(
        root,
        root,
        &adapter,
        &mut out,
        &mut unreadable,
        prune.as_ref(),
    )?;
    out.sort();
    unreadable.sort();
    Ok((out, unreadable))
}

/// Splits discovered Rust files into those that open for reading and those
/// that do not, never dropping a path in `keep` (a changed file): an
/// unreadable changed file must keep failing the run as before.
pub(crate) fn split_unreadable_unchanged_files(
    root: &Path,
    files: Vec<PathBuf>,
    keep: &std::collections::BTreeSet<PathBuf>,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    files.into_iter().partition(|file| {
        let path = root.join(file);
        keep.contains(file)
            || crate::analysis::committed_source::file_presence_at(&path) == Some(true)
            || std::fs::File::open(path).is_ok()
    })
}

/// Readable Rust files plus the sorted repo-relative paths (unreadable
/// directories and unopenable files) the walk skipped. Never drops a path in
/// `keep`; an unreadable root is still an error. The one tolerant discovery
/// the repo-wide callers share, so each discloses the same skipped set.
pub(crate) fn discover_readable_rust_files(
    root: &Path,
    keep: &std::collections::BTreeSet<PathBuf>,
) -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
    let (files, unreadable_dirs) = discover_rust_files_tolerating_unreadable(root)?;
    unreadable::refuse_unreadable_dir_over_changed_path(&unreadable_dirs, keep)?;
    let (files, unreadable_files) = split_unreadable_unchanged_files(root, files, keep);
    Ok((
        files,
        merge_unreadable_paths(unreadable_dirs, unreadable_files),
    ))
}

fn merge_unreadable_paths(dirs: Vec<UnreadableDir>, files: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut paths = dirs
        .into_iter()
        .map(|(path, _)| path)
        .chain(files)
        .collect::<Vec<_>>();
    paths.sort();
    paths.dedup();
    paths
}

/// One bounded partial-run sentence naming the unreadable paths, for a
/// surface whose existing disclosure is a single partial reason string.
/// `None` when nothing was skipped.
pub(crate) fn unreadable_paths_partial_reason(paths: &[PathBuf]) -> Option<String> {
    if paths.is_empty() {
        return None;
    }
    let mut listed = paths
        .iter()
        .take(3)
        .map(|path| super::classify::normalize_path(path))
        .collect::<Vec<_>>()
        .join(", ");
    if paths.len() > 3 {
        listed.push_str(&format!(" and {} more", paths.len() - 3));
    }
    if listed.chars().count() > 200 {
        listed = format!("{}…", listed.chars().take(199).collect::<String>());
    }
    Some(format!(
        "{} Rust path(s) could not be read (permissions) and were skipped, so tests and owners in them are not considered: {listed}; restore read access and re-run",
        paths.len()
    ))
}

/// One typed limitation per unchanged path the walk could not read, sharing
/// the `language_scope_unsupported` kind the preview adapters use for
/// unreadable unchanged sources. The run completes but never reads complete.
pub(crate) fn limitations_for_unreadable_unchanged_paths(
    paths: &[PathBuf],
) -> Result<Vec<AnalysisLimitation>, String> {
    let recovery = || {
        AnalysisRecovery::new(
            AnalysisRecoveryKind::Retry,
            "This unchanged path could not be read; restore read access to it, then re-run the analysis.",
        )
    };
    let detail = "unchanged Rust path could not be read (permissions) and is not part of the evidence; a test or owner in it is not considered";
    paths
        .iter()
        .map(|path| {
            let display = super::classify::normalize_path(path);
            let limitation = AnalysisLimitation::new(
                AnalysisLimitationKind::LanguageScopeUnsupported,
                AnalysisStage::LanguageAdapter,
                recovery()?,
            );
            // The portable path refuses some legal Unix names (for example a
            // drive-like `C:locked.rs`); degrade to a bounded pathless
            // disclosure instead of aborting the check.
            match limitation.clone().with_path(&display) {
                Ok(named) => named.with_affected_items(1)?.with_detail(detail),
                Err(error) => {
                    let error = error.chars().take(256).collect::<String>();
                    limitation.with_affected_items(1)?.with_detail(format!(
                        "an unchanged Rust path could not be read and its name was refused by the portable path ({error}); it is not part of the evidence"
                    ))
                }
            }
        })
        .collect()
}

/// Discover files in the workspace that route to a preview-language
/// adapter (TypeScript/JavaScript, Python, or Perl), by path extension only.
///
/// Routing is `analysis::language::route`, the same predicate adapter dispatch
/// uses. This does not require the adapter to be enabled; it is used so the
/// repo pipeline can disclose preview-language files in scope even when the
/// adapter is not enabled (RIPR-SPEC-0082, #1111). Only `DEFAULT_IGNORED_DIRS` are skipped; test,
/// vendor, example and generated files are counted, so a result is a presence
/// signal and may include non-production files (fail-closed).
pub(crate) fn discover_preview_language_files(root: &Path) -> Vec<(LanguageId, PathBuf)> {
    let prune = walk_prune::WalkPrune::shared(root);
    let mut out: Vec<(LanguageId, PathBuf)> = Vec::new();
    visit_classified(root, root, &mut out, &route, false, prune.as_ref());
    out.retain(|(language, _)| *language != LanguageId::Rust);
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// Every file in the workspace that routes to any adapter language, Rust
/// included, from one walk. [`discover_preview_language_files`] is this walk
/// without Rust; the repo pipeline uses this form so a Rust tree the language
/// set did not select is disclosed instead of vanishing. Only
/// `DEFAULT_IGNORED_DIRS` are skipped: test, vendor, example and generated
/// files (Rust included) are counted, so the Rust count is a presence signal
/// that may include non-production files (fail-closed).
pub(crate) fn discover_routed_language_files(root: &Path) -> Vec<(LanguageId, PathBuf)> {
    let prune = walk_prune::WalkPrune::shared(root);
    let mut out: Vec<(LanguageId, PathBuf)> = Vec::new();
    visit_classified(root, root, &mut out, &route, false, prune.as_ref());
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// Python test files a Rust diff cannot be linked to (#6340): the count and one
/// repository-relative native example. `at_least` is set when the bounded walk hit its
/// entry cap, so the count is a lower bound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UnlinkedPythonTests {
    pub(crate) count: usize,
    pub(crate) example: PathBuf,
    pub(crate) at_least: bool,
}

/// Directories holding installed third-party Python packages or tool caches,
/// whose files are not the repository's own source. Skipped by
/// [`discover_python_test_files`] and [`discover_unanalyzed_source_files_bounded`].
const PYTHON_VENDOR_DIRS: &[&str] = &[
    ".venv",
    "venv",
    ".tox",
    ".nox",
    "site-packages",
    "__pycache__",
    ".mypy_cache",
    ".pytest_cache",
];

/// Whether a directory holds installed dependencies or tool caches rather than
/// repository source: a known vendor name, or any virtualenv (a `pyvenv.cfg`
/// marker, which also covers custom names such as `env/` or `.uv-venv/`).
fn is_vendored_dir(path: &Path, name: &str) -> bool {
    PYTHON_VENDOR_DIRS.contains(&name) || path.join("pyvenv.cfg").is_file()
}

/// Upper bound on directory entries inspected by [`discover_python_test_files`].
const PYTHON_TEST_WALK_ENTRY_CAP: usize = 50_000;

/// Whether a repository-relative path is a Python test file: `test_*.py`,
/// `*_test.py`, a bare `tests.py` or `test.py` module (the Django
/// `startapp` convention), or any `.py` below a `tests/` or `test/`
/// directory.
pub(crate) fn is_python_test_path(relative: &Path) -> bool {
    let Some(name) = relative.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let Some(stem) = name.strip_suffix(".py") else {
        return false;
    };
    if has_python_test_name(stem) {
        return true;
    }
    relative
        .parent()
        .into_iter()
        .flat_map(|parent| parent.components())
        .any(|component| {
            matches!(component, std::path::Component::Normal(dir)
                if dir == "tests" || dir == "test")
        })
}

/// Whether the file name itself says the file holds Python tests. A `.py`
/// below `tests/` with another name can be a helper, a data file or a corpus.
fn is_named_python_test(path: &Path) -> bool {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(has_python_test_name)
}

fn has_python_test_name(stem: &str) -> bool {
    stem.starts_with("test_") || stem.ends_with("_test") || stem == "tests" || stem == "test"
}

/// Count Python test files in the workspace with a bounded, no-follow walk that
/// skips the same directories as the other discovery walks. `Ok(None)` when no
/// Python test was seen, including when the entry cap stopped the walk before
/// one was found: the note only names tests ripr saw, so an absent note is not
/// a claim that none exist. A directory or entry the walk could not read makes
/// the count a lower bound, like the cap. A cancelled walk is an error, not a
/// partial count.
///
/// Files named as tests are counted alone when any were seen: `tests/` can hold
/// thousands of corpus or helper modules that are not tests (#22546). A repository
/// with no such name keeps the count of every `.py` below `tests/` or `test/`.
/// Used only to name, in human output, that a Rust change may be covered by
/// tests ripr does not link to Rust.
pub(crate) fn discover_python_test_files(
    root: &Path,
) -> Result<Option<UnlinkedPythonTests>, String> {
    let mut named = 0usize;
    let mut unnamed = 0usize;
    let mut example: Option<PathBuf> = None;
    let mut visited = 0usize;
    let prune = walk_prune::WalkPrune::shared(root);
    let mut stack = vec![root.to_path_buf()];
    let mut capped = false;
    'walk: while let Some(dir) = stack.pop() {
        cancellation::checkpoint()?;
        let Ok(entries) = std::fs::read_dir(&dir) else {
            // An unreadable directory means part of the tree was not inspected,
            // so a count found elsewhere is only a lower bound.
            capped = true;
            continue;
        };
        for entry in entries {
            cancellation::checkpoint()?;
            let Ok(entry) = entry else {
                capped = true;
                continue;
            };
            visited += 1;
            if visited > PYTHON_TEST_WALK_ENTRY_CAP {
                capped = true;
                break 'walk;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                capped = true;
                continue;
            };
            if kind.is_dir() {
                let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
                let relative = path.strip_prefix(root).unwrap_or(&path);
                if !DEFAULT_IGNORED_DIRS.contains(&name)
                    && !PYTHON_VENDOR_DIRS.contains(&name)
                    && !prune.skip_directory(relative, &path)
                {
                    stack.push(path);
                }
            } else if kind.is_file() {
                let relative = path.strip_prefix(root).unwrap_or(&path);
                if is_python_test_path(relative) {
                    if is_named_python_test(relative) {
                        named += 1;
                    } else {
                        unnamed += 1;
                    }
                    // Prefer an example named as a test over a helper
                    // such as `tests/__init__.py`, then the smallest path.
                    let better = example.as_ref().is_none_or(|current| {
                        (!is_named_python_test(relative), relative)
                            < (!is_named_python_test(current), current.as_path())
                    });
                    if better {
                        example = Some(relative.to_path_buf());
                    }
                }
            }
        }
    }
    let Some(example) = example else {
        return Ok(None);
    };
    Ok(Some(UnlinkedPythonTests {
        count: if named > 0 { named } else { unnamed },
        example,
        at_least: capped,
    }))
}

/// Discover source files in languages no ripr adapter reads (Go, Java, C,
/// shell, ...), with their language names, skipping the same directories as
/// the other discovery walks plus virtualenv and tool-cache directories (a
/// `.venv`'s `activate.ps1` is not repository source). Pilot uses it so a
/// repository written in such a language gets a named non-claim instead of an
/// empty "complete" ranking.
///
/// The walk shares a visited-entry budget with language detection (#16387).
/// The second return value is `true` when the walk stopped at the budget, so
/// callers can disclose that the counts are a lower bound instead of
/// presenting a partial scan as complete.
pub(crate) fn discover_unanalyzed_source_files_bounded(
    root: &Path,
    max_entries: usize,
) -> (Vec<(&'static str, PathBuf)>, bool) {
    let prune = walk_prune::WalkPrune::shared(root);
    let mut out: Vec<(&'static str, PathBuf)> = Vec::new();
    let mut budget = EntryBudget::new(max_entries);
    visit_bounded(
        root,
        root,
        &mut out,
        &unanalyzed_source_language,
        &|_| false,
        &mut budget,
        prune.as_ref(),
    );
    out.sort_by(|a, b| a.1.cmp(&b.1));
    (out, budget.partial)
}

/// [`discover_preview_language_files`] with a visited-entry budget, not
/// entering vendored directories, nor the hidden, dependency and build-output
/// directories language detection skips, so they spend none of the budget.
/// `ripr init` uses it to read which preview languages a Rust-free repository
/// holds (#20301). Files past the budget are not seen.
pub(crate) fn discover_preview_language_files_bounded(
    root: &Path,
    max_entries: usize,
) -> Vec<(LanguageId, PathBuf)> {
    let prune = walk_prune::WalkPrune::shared(root);
    let mut out: Vec<(LanguageId, PathBuf)> = Vec::new();
    let mut budget = EntryBudget::new(max_entries);
    visit_bounded(
        root,
        root,
        &mut out,
        &route,
        &is_skipped_walk_dir_name,
        &mut budget,
        prune.as_ref(),
    );
    out.retain(|(language, _)| *language != LanguageId::Rust);
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// Entries [`visit_bounded`] has visited against its cap.
struct EntryBudget {
    visited: usize,
    max_entries: usize,
    partial: bool,
}

impl EntryBudget {
    fn new(max_entries: usize) -> Self {
        Self {
            visited: 0,
            max_entries,
            partial: false,
        }
    }
}

/// The budgeted walk behind the two functions above: skips
/// `DEFAULT_IGNORED_DIRS`, vendored directories and the names `skip_dir`
/// accepts, and marks `budget` partial when it stops at its cap.
fn visit_bounded<T>(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(T, PathBuf)>,
    classify: &dyn Fn(&Path) -> Option<T>,
    skip_dir: &dyn Fn(&str) -> bool,
    budget: &mut EntryBudget,
    prune: &walk_prune::WalkPrune,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if budget.partial {
            return;
        }
        if cancellation::checkpoint().is_err() {
            return;
        }
        budget.visited += 1;
        if budget.visited > budget.max_entries {
            budget.partial = true;
            return;
        }
        let path = entry.path();
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            let relative = path.strip_prefix(root).unwrap_or(&path);
            if DEFAULT_IGNORED_DIRS.contains(&name)
                || skip_dir(name)
                || is_vendored_dir(&path, name)
                || prune.skip_directory(relative, &path)
            {
                continue;
            }
            visit_bounded(root, &path, out, classify, skip_dir, budget, prune);
        } else if let Some(class) = classify(&path) {
            let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            out.push((class, relative));
        }
    }
}

/// Whether the workspace holds any regular source file ripr reads (Rust),
/// routes to a preview-language adapter, or names as an unanalyzed language.
/// One short-circuiting walk with the same ignored directories as the other
/// discovery walks; only regular files count, so a dangling link or FIFO
/// named like a source file does not make a root look inspectable (#9922).
/// Inside virtualenv and tool-cache directories an unanalyzed-language file
/// does not count, matching [`discover_unanalyzed_source_files_bounded`] (#15283); a
/// Rust or preview-language file there still counts, as routed discovery
/// still reads it.
pub(crate) fn has_inspectable_source_file(root: &Path) -> bool {
    let prune = walk_prune::WalkPrune::shared(root);
    fn inspectable(path: &Path, in_vendored: bool) -> bool {
        RustAdapter.accepts_path(path)
            || route(path).is_some_and(|language| {
                matches!(
                    language,
                    LanguageId::TypeScript
                        | LanguageId::JavaScript
                        | LanguageId::Python
                        | LanguageId::Perl
                )
            })
            || (!in_vendored && unanalyzed_source_language(path).is_some())
    }
    fn walk(root: &Path, dir: &Path, in_vendored: bool, prune: &walk_prune::WalkPrune) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        for entry in entries.flatten() {
            if cancellation::checkpoint().is_err() {
                return false;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
                let relative = path.strip_prefix(root).unwrap_or(&path);
                if !DEFAULT_IGNORED_DIRS.contains(&name)
                    && !prune.skip_directory(relative, &path)
                    && walk(
                        root,
                        &path,
                        in_vendored || is_vendored_dir(&path, name),
                        prune,
                    )
                {
                    return true;
                }
            } else if kind.is_file() && inspectable(&path, in_vendored) {
                return true;
            }
        }
        false
    }
    walk(root, root, false, prune.as_ref())
}

fn visit_classified<T>(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(T, PathBuf)>,
    classify: &dyn Fn(&Path) -> Option<T>,
    skip_vendored: bool,
    prune: &walk_prune::WalkPrune,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        // Cooperative cancellation (#1972): the preview walk cannot
        // propagate an error, so a cancelled refresh stops the traversal
        // early instead of walking the whole tree. No-op without a token.
        if cancellation::checkpoint().is_err() {
            return;
        }
        let path = entry.path();
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            let relative = path.strip_prefix(root).unwrap_or(&path);
            if DEFAULT_IGNORED_DIRS.contains(&name)
                || (skip_vendored && is_vendored_dir(&path, name))
                || prune.skip_directory(relative, &path)
            {
                continue;
            }
            visit_classified(root, &path, out, classify, skip_vendored, prune);
        } else if let Some(class) = classify(&path) {
            let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            out.push((class, relative));
        }
    }
}

fn visit(
    root: &Path,
    dir: &Path,
    adapter: &RustAdapter,
    out: &mut Vec<PathBuf>,
    unreadable: &mut Vec<UnreadableDir>,
    prune: &walk_prune::WalkPrune,
) -> Result<(), String> {
    let entries = match crate::analysis::committed_source::read_dir_at(dir) {
        Ok(entries) => entries,
        Err(err) => {
            let message = format!(
                "failed to read {}: {err}; check the directory is readable, or narrow the scan with --root",
                dir.display()
            );
            // The root itself is the selected scope: failing to read it is
            // not a skippable gap.
            if dir == root {
                return Err(message);
            }
            unreadable.push((dir.strip_prefix(root).unwrap_or(dir).to_path_buf(), message));
            return Ok(());
        }
    };
    for entry in entries {
        cancellation::checkpoint()?;
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                let message = format!(
                    "failed to read dir entry: {err}; check the workspace directories are readable and retry"
                );
                unreadable.push((dir.strip_prefix(root).unwrap_or(dir).to_path_buf(), message));
                continue;
            }
        };
        let path = entry.path();
        // `file_type` does not follow links. A committed `src/x.rs` symlink
        // can name `/dev/zero`, a FIFO or a file outside the checkout, so only
        // regular files are sources, as in the Python and TypeScript reads.
        let file_type = entry.file_type().ok();
        if file_type.is_some_and(|kind| kind.is_dir()) {
            let relative = path.strip_prefix(root).unwrap_or(&path);
            if walk_skips_rust_dir(root, &path) {
                // Do not list a dependency or Cargo build tree. Follow only
                // ordinary declarations, retaining nested-repository pruning.
                if may_hold_module(&path) {
                    for file in super::module_graph::directory_modules(root, relative).keys() {
                        if !file
                            .ancestors()
                            .skip(1)
                            .take_while(|dir| dir.starts_with(relative))
                            .any(|dir| prune.skip_directory(dir, &root.join(dir)))
                        {
                            out.push(file.clone());
                        }
                    }
                }
                continue;
            }
            if !prune.skip_directory(relative, &path) {
                visit(root, &path, adapter, out, unreadable, prune)?;
            }
        } else if file_type.is_some_and(|kind| kind.is_file()) && adapter.accepts_path(&path) {
            let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            out.push(relative);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "discover/walk_prune_tests.rs"]
mod walk_prune_tests;
